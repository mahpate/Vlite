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
    [string]$RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot '..\..\..\..')).Path,
    [string]$ConfigPath = (Join-Path $PSScriptRoot 'config.psd1')
)
$ErrorActionPreference = 'Stop'
# deploy.ps1 declares its own parameters; dot-sourcing it resets same-named locals.
$fixtureArgs = @{} + $PSBoundParameters
$fixtureArgs.ConfigPath = $ConfigPath
$fixtureScriptRoot = $PSScriptRoot
. (Join-Path $RepoRoot 'deploy\azure-container-apps\ha\deploy.ps1')
$Image = $fixtureArgs.Image; $Location = $fixtureArgs.Location; $SubnetId = $fixtureArgs.SubnetId
$EnvironmentDomain = $fixtureArgs.EnvironmentDomain; $SigningKeyFile = $fixtureArgs.SigningKeyFile
$PublicKeyBundleFile = $fixtureArgs.PublicKeyBundleFile; $OutDir = $fixtureArgs.OutDir; $ConfigPath = $fixtureArgs.ConfigPath
$NfsShareName = $fixtureArgs.NfsShareName; $NfsStorageName = $fixtureArgs.NfsStorageName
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
$fixtureKeys = @('BootstrapJobName', 'IdentityName', 'IdentityClientId', 'BlobAccount', 'ArchiveContainer',
    'ArchiveCoordinationContainer', 'ArchivePrefix', 'ControlContainer', 'ControlCoordinationContainer', 'ControlPrefix')
$config = $fixture.Clone()
foreach ($key in $fixtureKeys) { $config.Remove($key) }
$config.Image = $Image
$config.Location = $Location
$config.SubnetId = $SubnetId
$config.ShareName = $NfsShareName
$config.WriterStorageName = $NfsStorageName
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

$environmentId = "/subscriptions/$($config.SubscriptionId)/resourceGroups/$($config.ResourceGroup)/providers/Microsoft.App/managedEnvironments/$($config.Environment)"
$g = "g$($config.SecretGeneration)"
$json = { param($v) ConvertTo-VLiteHaOrderedValue $v | ConvertTo-Json -Depth 30 -Compress }
$secrets = @{
    "gw-seed-$g" = [IO.File]::ReadAllText($SigningKeyFile)
    "verify-$g" = [IO.File]::ReadAllText($PublicKeyBundleFile)
    "backend-token-$g" = New-VLiteHaBackendToken
    "gateway-config-$g" = & $json (New-VLiteHaGatewayConfig -Config $config)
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
New-Item -ItemType Directory -Path $OutDir | Out-Null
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
            $template = New-VLiteHaGatewayTemplate -Config $roleConfig -EnvironmentId $environmentId -Secrets $roleSecrets -Revision $revision
        }
    }
    $template.tags.vliteHaDeployment = $config.DeploymentId
    $template.tags.vliteHaRole = $role
    $template.tags.vliteHaQualification = 'nonproduction-unqualified-writer-storage'
    $template.tags.vliteHaFixture = 'standalone-aca'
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
    Write-VLiteHaPrivateJson (Join-Path $OutDir "boot-$mode.json") $job
}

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
Set-Content -LiteralPath (Join-Path $OutDir 'fixture.json') -Value ($summary | ConvertTo-Json -Depth 10) -Encoding utf8NoBOM
Write-Host "Rendered fixture revision $revision into $OutDir (private; contains ACA secret values)."
