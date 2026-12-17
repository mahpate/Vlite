#Requires -Version 7.2
# Renders the standalone ACA writer/reader maintenance fixture (TEST-ONLY) from
# the production HA templates. Performs no Azure call. Writes into a NEW private
# OutDir (it contains ACA secret values; delete it after the run):
#   driver.psd1      maintenance-driver.ps1 -ConfigPath input (same names/targets)
#   writer.json, reader.json, gateway.json   containerapp create --yaml manifests
#   boot-init.json, boot-route.json          bootstrap Job manifests (bootstrap.sh)
#   fixture.json     non-secret summary (names, URLs, prefixes, revision)
# Secrets follow deploy.ps1's generation assembly, except the one documented
# fixture shortcut: the reader's control target is the operator ControlTarget
# bound to the reader client, not a store-bound control projection (no store
# archive binding exists for a standalone fixture). All roles share the one
# owned test UAMI.
# -Encrypted (opt-in; default plaintext): one fresh random 32-byte database key
# per render, given only to the writer, the reader and boot-init as their ACA
# secret encryption-key-g<SecretGeneration>, read through a secretRef
# VLITE_ENCRYPTION_KEY_HEX (never argv, a literal value or a file), and
# Config.WriterEncrypted = $true in driver.psd1. No other file or output holds it.
# Config.PlannedMaintenanceCut (opt-in, encrypted only): an actual [bool] $true is
# accepted only with -Encrypted and copied into driver.psd1 so freeze and the
# scheduled Job run the encrypted-v1 planned cut; key custody is unchanged.
# Absent or $false renders as before; any other value is refused before output.
# -ReaderOnlyQualification: disable writer fallback on this synthetic gateway only.
# -ObservationStorageName: use the cutover-measure image with a separate receipt share.
# -LaunchLedgerStorageName: require collector permission on a separate read-only mapping.
# -CausalWriter: read sampler challenges from that share around the writer lifetime.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Image,
    [Parameter(Mandatory)][string]$Location,
    [Parameter(Mandatory)][string]$SubnetId,
    [Parameter(Mandatory)][string]$EnvironmentDomain,
    [Parameter(Mandatory)][string]$SigningKeyFile,
    [Parameter(Mandatory)][string]$PublicKeyBundleFile,
    [Parameter(Mandatory)][string]$OutDir,
    # The fixture's own NFS share (in Config.StorageAccount) and its environment
    # storage mapping, provisioned for this fixture alone and deleted after it.
    [Parameter(Mandatory)][string]$NfsShareName,
    [Parameter(Mandatory)][string]$NfsStorageName,
    [switch]$Encrypted,
    [switch]$ReaderOnlyQualification,
    $ObservationStorageName,
    $LaunchLedgerStorageName,
    [switch]$CausalWriter,
    [string]$RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot '..\..\..\..')).Path,
    [string]$ConfigPath = (Join-Path $PSScriptRoot 'config.psd1')
)
$ErrorActionPreference = 'Stop'
# deploy.ps1 declares its own parameters; dot-sourcing it resets same-named locals.
$fixtureArgs = @{} + $PSBoundParameters
$fixtureArgs.ConfigPath = $ConfigPath
$fixtureScriptRoot = $PSScriptRoot
. (Join-Path $RepoRoot 'deploy\azure-container-apps\ha\deploy.ps1')
. (Join-Path $fixtureScriptRoot 'process-observation.ps1')
$Image = $fixtureArgs.Image; $Location = $fixtureArgs.Location; $SubnetId = $fixtureArgs.SubnetId
$EnvironmentDomain = $fixtureArgs.EnvironmentDomain; $SigningKeyFile = $fixtureArgs.SigningKeyFile
$PublicKeyBundleFile = $fixtureArgs.PublicKeyBundleFile; $OutDir = $fixtureArgs.OutDir; $ConfigPath = $fixtureArgs.ConfigPath
$NfsShareName = $fixtureArgs.NfsShareName; $NfsStorageName = $fixtureArgs.NfsStorageName
$Encrypted = $fixtureArgs.ContainsKey('Encrypted') -and $fixtureArgs.Encrypted.IsPresent
$ErrorActionPreference = 'Stop'

if ($EnvironmentDomain -cnotmatch '^[a-z0-9-]+(?:\.[a-z0-9-]+)+\z') { throw 'EnvironmentDomain must be the environment defaultDomain.' }
if ($NfsShareName -cnotmatch '^[a-z0-9](?:[a-z0-9]|-(?!-)){1,61}[a-z0-9]\z' -or
    $NfsStorageName -cnotmatch '^[a-z0-9](?:[a-z0-9]|-(?!-)){0,30}[a-z0-9]\z') {
    throw 'NfsShareName and NfsStorageName must be lowercase Azure Files share / ACA storage names.'
}
# The retained NFS maintenance qualification share and mapping are not the
# fixture's: bootstrap writes the share root and cleanup deletes the share.
if ($NfsShareName -ieq 'maintenance-qualification' -or $NfsStorageName -ieq 'maintenance-nfs') {
    throw 'Use the fixture''s own NFS share and mapping, never maintenance-qualification / maintenance-nfs.'
}
if (Test-Path -LiteralPath $OutDir) { throw "OutDir $OutDir already exists; use a new private directory." }
$fixture = Import-PowerShellDataFile -LiteralPath $ConfigPath
if ($fixture.ReaderAudience -cne $fixture.WriterAudience) {
    throw 'ReaderAudience must equal WriterAudience: the gateway signs reader reads for the route audience, and a reader serves only records naming its own audience.'
}
# The driver mirrors the writer's key only when Config.WriterEncrypted says so;
# the config may only restate the mode -Encrypted selects.
if ($fixture.ContainsKey('WriterEncrypted') -and
    ($fixture.WriterEncrypted -isnot [bool] -or $fixture.WriterEncrypted -ne $Encrypted)) {
    throw 'Config.WriterEncrypted must be omitted or equal the render mode ($true only with -Encrypted).'
}
# Planned encrypted compaction is opt-in: an actual [bool] $true only with
# -Encrypted; absent or $false renders as before.
$plannedCut = $false
if ($fixture.ContainsKey('PlannedMaintenanceCut')) {
    if ($fixture.PlannedMaintenanceCut -isnot [bool]) { throw 'Config.PlannedMaintenanceCut must be omitted, $true or $false.' }
    if ($fixture.PlannedMaintenanceCut -and -not $Encrypted) {
        throw 'Config.PlannedMaintenanceCut = $true requires -Encrypted (the encrypted-v1 cut).'
    }
    $plannedCut = $fixture.PlannedMaintenanceCut
}
$fixtureKeys = @('BootstrapJobName', 'IdentityName', 'IdentityClientId', 'BlobAccount', 'ArchiveContainer',
    'ArchiveCoordinationContainer', 'ArchivePrefix', 'ControlContainer', 'ControlCoordinationContainer', 'ControlPrefix')
$config = $fixture.Clone()
foreach ($key in $fixtureKeys) { $config.Remove($key) }
$config.Image = $Image
$config.Location = $Location
$config.SubnetId = $SubnetId
$config.ShareName = $NfsShareName
$config.WriterStorageName = $NfsStorageName
if ($CausalWriter -and -not $ObservationStorageName) { throw 'Causal writer observation requires -ObservationStorageName.' }
if ($fixtureArgs.ContainsKey('ObservationStorageName')) {
    if (-not $ReaderOnlyQualification) { throw 'Process observation requires -ReaderOnlyQualification.' }
    Assert-VLiteObservationStorage $config $ObservationStorageName
}
if ($fixtureArgs.ContainsKey('LaunchLedgerStorageName')) {
    if (-not $ObservationStorageName) { throw 'Launch ledger requires -ObservationStorageName.' }
    Assert-VLiteLaunchLedgerStorage $config $LaunchLedgerStorageName
}
if ($Encrypted) { $config.WriterEncrypted = $true }
foreach ($protected in @('asendme-rg', 'asendmeops96997023', 'vlite-app')) {
    if (@($config.Values + $fixture.Values | Where-Object { $_ -is [string] -and $_ -ceq $protected }).Count) {
        throw "The fixture config names the protected production resource $protected."
    }
}
$identityId = "/subscriptions/$($config.SubscriptionId)/resourceGroups/$($config.ResourceGroup)/providers/Microsoft.ManagedIdentity/userAssignedIdentities/$($fixture.IdentityName)"
foreach ($role in @('Gateway', 'Writer', 'Reader')) {
    $config["${role}IdentityId"] = $identityId
    $config["${role}Cpu"] = 0.25
    $config["${role}Memory"] = '0.5Gi'
}
$clientId = $fixture.IdentityClientId
$config.ControlTarget = @{
    account = $fixture.BlobAccount; container = $fixture.ControlContainer
    coordination_container = $fixture.ControlCoordinationContainer; prefix = $fixture.ControlPrefix
    auth = 'managed_identity'; client_id = $clientId
}
$config.ArchiveTarget = @{
    account = $fixture.BlobAccount; container = $fixture.ArchiveContainer
    coordination_container = $fixture.ArchiveCoordinationContainer; prefix = $fixture.ArchivePrefix
    auth = 'managed_identity'; client_id = $clientId
}
if ($fixture.ArchivePrefix -ceq $fixture.ControlPrefix -or -not $fixture.ArchivePrefix.StartsWith('ha/standalone/') -or
    -not $fixture.ControlPrefix.StartsWith('ha/standalone/')) { throw 'Archive and control prefixes must differ and stay under ha/standalone/.' }
Test-VLiteHaParameters -Config $config | Out-Null
if ((Test-VLiteHaPlannedMaintenanceCut $config) -ne $plannedCut) { throw 'Config.PlannedMaintenanceCut does not match the render mode.' }

$environmentId = "/subscriptions/$($config.SubscriptionId)/resourceGroups/$($config.ResourceGroup)/providers/Microsoft.App/managedEnvironments/$($config.Environment)"
$g = "g$($config.SecretGeneration)"
$json = { param($v) ConvertTo-VLiteHaOrderedValue $v | ConvertTo-Json -Depth 30 -Compress }
$secrets = @{
    "gw-seed-$g" = [IO.File]::ReadAllText($SigningKeyFile)
    "verify-$g" = [IO.File]::ReadAllText($PublicKeyBundleFile)
    "backend-token-$g" = New-VLiteHaBackendToken
    "gateway-config-$g" = & $json (New-VLiteHaGatewayConfig -Config $config -ReaderOnlyQualification:$ReaderOnlyQualification)
    "control-target-$g" = & $json $config.ControlTarget
}
foreach ($role in @('writer', 'reader')) {
    $backend = $config.Clone(); $backend.Audience = $config["${role}Audience"]
    $secrets["$role-trust-$g"] = & $json (New-VLiteHaTrustConfig -Config $backend)
    $secrets["$role-control-target-$g"] = & $json $config.ControlTarget
    $secrets["$role-archive-target-$g"] = & $json (New-VLiteHaBoundArchiveTarget $config.ArchiveTarget $clientId)
}
$secrets["writer-archive-policy-$g"] = & $json (New-VLiteHaWriterArchivePolicy -Config $config)
$secrets["reader-config-$g"] = & $json (New-VLiteHaReaderApplyConfig -Config $config)

$revision = "$g-$([Guid]::NewGuid().ToString('N').Substring(0, 12))"
$keySecret = "encryption-key-$g"
$encryptionKey = $null
if ($Encrypted) {
    $keyBytes = [Security.Cryptography.RandomNumberGenerator]::GetBytes(32)
    try { $encryptionKey = [Convert]::ToHexString($keyBytes).ToLowerInvariant() } finally { [Array]::Clear($keyBytes) }
}
# Adds the key to one rendered app or Job: an ACA secret plus a secretRef variable
# on its single vlite container, refusing any manifest that already carries key custody.
function Add-FixtureEncryptionKey([hashtable]$Manifest) {
    $containers = @($Manifest.properties.template.containers)
    if ($containers.Count -ne 1 -or -not [string]::Equals([string]$containers[0].name, 'vlite', [StringComparison]::Ordinal)) {
        throw "$($Manifest.name) has no single vlite container; its database key was not added."
    }
    $container = $containers[0]
    $configuration = $Manifest.properties.configuration
    if (@($configuration.secrets | Where-Object { [string]::Equals([string]$_.name, $keySecret, [StringComparison]::OrdinalIgnoreCase) }).Count -or
        @($container.env | Where-Object { ([string]$_.name).IndexOf('ENCRYPTION', [StringComparison]::OrdinalIgnoreCase) -ge 0 }).Count -or
        @(@($container.args) + @($container.command) | Where-Object { ([string]$_).IndexOf('--encryption-key-file', [StringComparison]::OrdinalIgnoreCase) -ge 0 }).Count) {
        throw "$($Manifest.name) already carries database key custody; its key was not added."
    }
    $configuration.secrets = @($configuration.secrets) + @(@{ name = $keySecret; value = $encryptionKey })
    $container.env = @($container.env) + @(@{ name = 'VLITE_ENCRYPTION_KEY_HEX'; secretRef = $keySecret })
}
Set-VLitePrivateDirectory $OutDir
$manifests = @{}
foreach ($role in @('writer', 'reader', 'gateway')) {
    $roleConfig = $config.Clone()
    $roleSecrets = @{ "verify-$g" = $secrets["verify-$g"] }
    switch ($role) {
        'writer' {
            $roleConfig.Audience = $config.WriterAudience
            $roleSecrets["control-target-$g"] = $secrets["writer-control-target-$g"]
            $roleSecrets["backend-trust-$g"] = $secrets["writer-trust-$g"]
            $roleSecrets["archive-target-$g"] = $secrets["writer-archive-target-$g"]
            $roleSecrets["archive-policy-$g"] = $secrets["writer-archive-policy-$g"]
            $roleSecrets["backend-token-$g"] = $secrets["backend-token-$g"]
            $template = New-VLiteHaWriterTemplate -Config $roleConfig -EnvironmentId $environmentId -Secrets $roleSecrets -Revision $revision
        }
        'reader' {
            $roleConfig.Audience = $config.ReaderAudience
            $roleSecrets["control-target-$g"] = $secrets["reader-control-target-$g"]
            $roleSecrets["backend-trust-$g"] = $secrets["reader-trust-$g"]
            $roleSecrets["archive-target-$g"] = $secrets["reader-archive-target-$g"]
            $roleSecrets["reader-config-$g"] = $secrets["reader-config-$g"]
            $roleSecrets["backend-token-$g"] = $secrets["backend-token-$g"]
            $template = New-VLiteHaReaderTemplate -Config $roleConfig -EnvironmentId $environmentId -Secrets $roleSecrets -Revision $revision
        }
        'gateway' {
            $roleSecrets["control-target-$g"] = $secrets["control-target-$g"]
            $roleSecrets["gw-seed-$g"] = $secrets["gw-seed-$g"]
            $roleSecrets["gateway-config-$g"] = $secrets["gateway-config-$g"]
            $template = New-VLiteHaGatewayTemplate -Config $roleConfig -EnvironmentId $environmentId -Secrets $roleSecrets -Revision $revision `
                -ReaderOnlyQualification:$ReaderOnlyQualification
        }
    }
    $template.tags.vliteHaDeployment = $config.DeploymentId
    $template.tags.vliteHaRole = $role
    $template.tags.vliteHaQualification = 'nonproduction-unqualified-writer-storage'
    $template.tags.vliteHaFixture = 'standalone-aca'
    if ($Encrypted -and $role -ne 'gateway') { Add-FixtureEncryptionKey $template }
    if ($ObservationStorageName -and $role -in 'writer', 'gateway') {
        Add-VLiteProcessObservation $template.properties.template $ObservationStorageName $LaunchLedgerStorageName
        if ($CausalWriter -and $role -eq 'writer') { $template.properties.template.containers[0].command += '--causal-writer' }
    }
    $manifests[$role] = $template
    Write-VLiteHaPrivateJson (Join-Path $OutDir "$role.json") $template
}

# Bootstrap Jobs: the maintenance Job's shape (manual, no retry, writer identity,
# /data share) running bootstrap.sh from its own Secret volume.
$script = [IO.File]::ReadAllText((Join-Path $fixtureScriptRoot 'bootstrap.sh')).Replace("`r`n", "`n")
$writerUrl = "https://$($config.WriterName).internal.$EnvironmentDomain"
$readerUrl = "https://$($config.ReaderName).internal.$EnvironmentDomain"
foreach ($mode in @('init', 'route')) {
    $name = "$($fixture.BootstrapJobName)-$mode"
    $jobArgs = if ($mode -eq 'init') { @('/run/vlite/bootstrap.sh', 'init') }
        else { @('/run/vlite/bootstrap.sh', 'route', $writerUrl, $config.WriterAudience, $readerUrl, '1') }
    $configuration = @{
        triggerType = 'Manual'; replicaTimeout = 1800; replicaRetryLimit = 0
        manualTriggerConfig = @{ parallelism = 1; replicaCompletionCount = 1 }
        secrets = @(
            @{ name = "archive-target-$g"; value = $secrets["writer-archive-target-$g"] }
            @{ name = "control-target-$g"; value = $secrets["writer-control-target-$g"] }
            @{ name = 'bootstrap-script'; value = $script }
        )
    }
    Add-VLiteHaImageRegistry $config $configuration $identityId
    $job = @{
        name = $name; location = $config.Location
        tags = @{ vliteHaDeployment = $config.DeploymentId; vliteHaRole = 'bootstrap'; vliteHaProduction = 'false'; vliteHaFixture = 'standalone-aca' }
        identity = @{ type = 'UserAssigned'; userAssignedIdentities = @{ $identityId = @{} } }
        properties = @{
            environmentId = $environmentId; workloadProfileName = $config.WorkloadProfileName
            configuration = $configuration
            template = @{
                volumes = @(
                    @{ name = 'vlite-config'; storageType = 'Secret'; secrets = @(
                        @{ secretRef = "archive-target-$g"; path = 'archive-target.json' }
                        @{ secretRef = "control-target-$g"; path = 'control-target.json' }
                        @{ secretRef = 'bootstrap-script'; path = 'bootstrap.sh' }
                    ) }
                    (New-VLiteHaWriterDataVolume $config)
                )
                containers = @(@{
                    name = 'vlite'; image = $config.Image
                    command = @('/bin/bash'); args = $jobArgs
                    env = @(
                        @{ name = 'VLITE_FIXTURE_CONTROL_OBJECT'; value = $config.ControlObject }
                        @{ name = 'VLITE_FIXTURE_SCOPE'; value = $config.DeploymentId }
                    )
                    resources = @{ cpu = 0.5; memory = '1Gi' }
                    volumeMounts = @(
                        @{ volumeName = 'vlite-config'; mountPath = '/run/vlite' }
                        @{ volumeName = 'vlite-data'; mountPath = '/data' }
                    )
                })
            }
        }
    }
    if ($mode -eq 'init' -and $config.ContainsKey('WriterAuthorityBinding')) {
        $job.properties.template.containers[0].env += @{
            name = 'VLITE_FIXTURE_AUTHORITY_BINDING'; value = $config.WriterAuthorityBinding
        }
    }
    # Only init starts a server (it creates the database); route reads no data.
    if ($Encrypted -and $mode -eq 'init') { Add-FixtureEncryptionKey $job }
    Write-VLiteHaPrivateJson (Join-Path $OutDir "boot-$mode.json") $job
}
# Drop every key reference before the driver config and summary are written.
$encryptionKey = $null; $manifests = $null; $job = $null; $template = $null

# Driver config: the same validated config as a data file.
function ConvertTo-Psd1($Value, [int]$Indent = 0) {
    $pad = ' ' * $Indent
    if ($Value -is [Collections.IDictionary]) {
        $lines = foreach ($key in @($Value.Keys | Sort-Object -CaseSensitive)) {
            "$pad    $key = $(ConvertTo-Psd1 $Value[$key] ($Indent + 4))"
        }
        return "@{`n$($lines -join "`n")`n$pad}"
    }
    if ($Value -is [bool]) { return $(if ($Value) { '$true' } else { '$false' }) }
    if ($Value -is [int] -or $Value -is [long]) { return [string]$Value }
    if ($Value -is [double]) { return $Value.ToString([Globalization.CultureInfo]::InvariantCulture) }
    "'$(([string]$Value).Replace("'", "''"))'"
}
Set-Content -LiteralPath (Join-Path $OutDir 'driver.psd1') -Value (ConvertTo-Psd1 $config) -Encoding utf8NoBOM
$reloaded = Import-PowerShellDataFile -LiteralPath (Join-Path $OutDir 'driver.psd1')
Test-VLiteHaParameters -Config $reloaded | Out-Null
if (($reloaded.ContainsKey('WriterEncrypted') -and $reloaded.WriterEncrypted -is [bool] -and $reloaded.WriterEncrypted) -ne $Encrypted) {
    throw 'driver.psd1 WriterEncrypted does not match the rendered writer key custody.'
}
if ($reloaded.ContainsKey('PlannedMaintenanceCut') -ne $fixture.ContainsKey('PlannedMaintenanceCut') -or
    (Test-VLiteHaPlannedMaintenanceCut $reloaded) -ne $plannedCut) {
    throw 'driver.psd1 PlannedMaintenanceCut does not match the rendered planned-cut opt-in.'
}

$summary = [ordered]@{
    image = $config.Image; revision = $revision; deploymentId = $config.DeploymentId
    environmentId = $environmentId; identityId = $identityId
    apps = [ordered]@{ writer = $config.WriterName; reader = $config.ReaderName; gateway = $config.GatewayName }
    jobs = [ordered]@{
        bootInit = "$($fixture.BootstrapJobName)-init"; bootRoute = "$($fixture.BootstrapJobName)-route"
        maintenance = $config.MaintenanceJobName; scheduled = (Get-VLiteHaScheduledMaintenanceJobName $config.MaintenanceJobName)
    }
    writerUrl = $writerUrl; readerUrl = $readerUrl
    gatewayUrl = "https://$($config.GatewayName).$EnvironmentDomain"
    archive = $config.ArchiveTarget; control = $config.ControlTarget; controlObject = $config.ControlObject
    nfs = [ordered]@{ storage = $config.WriterStorageName; account = $config.StorageAccount; share = $config.ShareName }
}
# Value-free key custody only; the key itself stays in the three manifests.
if ($ObservationStorageName) { $summary.observationStorageName = $ObservationStorageName }
if ($LaunchLedgerStorageName) { $summary.launchLedgerStorageName = $LaunchLedgerStorageName }
if ($CausalWriter) { $summary.causalWriter = $true }
if ($Encrypted) {
    $summary.encryption = [ordered]@{ secret = $keySecret; variable = 'VLITE_ENCRYPTION_KEY_HEX'; roles = @('writer', 'reader', 'boot-init') }
}
Set-Content -LiteralPath (Join-Path $OutDir 'fixture.json') -Value ($summary | ConvertTo-Json -Depth 10) -Encoding utf8NoBOM
Write-Host "Rendered fixture revision $revision into $OutDir (private; contains ACA secret values)."
if ($Encrypted) { Write-Host "Encrypted: writer, reader and boot-init read their secret $keySecret as VLITE_ENCRYPTION_KEY_HEX; driver.psd1 sets WriterEncrypted." }
