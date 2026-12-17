#Requires -Version 7.4
# Offline only. Checks caller-supplied ARM recordings of the instrumented,
# synthetic encrypted standalone writer (prepare.ps1 -Encrypted -CausalWriter
# -ObservationStorageName -LaunchLedgerStorageName) and its one expected active
# revision. Not a production proof: it does not collect, nor prove a complete
# revision/replica inventory or the exclusion of other writers. No secret value
# or raw error is returned. -HoldAfterWriterExit is the caller's explicit claim
# that prepare.ps1 rendered the opt-in synthetic hold; it is never inferred.
. (Join-Path $PSScriptRoot 'gateway-inventory.ps1')
. (Join-Path $PSScriptRoot '..\tenant-installer-profile.ps1')

$script:VLiteWriterInventoryCommand = @('/usr/bin/python3', '-I', '-B', '/usr/local/bin/observe_process.py',
    '--require-launch-ledger', '--causal-writer')
$script:VLiteWriterInventoryHoldCommand = $script:VLiteWriterInventoryCommand + '--hold-after-writer-exit'

# Explicit installed variant: both inputs are supplied independently of the
# recording. Secret names are recomputed with tenant-installer-profile.ps1's
# operation-bound naming, never read from the recording.
function New-VLiteWriterInstalledBinding($OperationId, $SessionId) {
    if ($OperationId -isnot [string] -or $OperationId -cnotmatch '\A[0-9a-f]{32}\z' -or
        -not (Test-VLiteStandaloneSessionId $SessionId)) { throw 'installed input' }
    return @{
        operation = $OperationId
        session = $SessionId
        keyName = 's' + (Get-VLiteHaTenantTextDigest "vlite.seed-key/1`0$OperationId").Substring(0, 16) + '-g1'
        bundleName = 'b' + (Get-VLiteHaTenantTextDigest "vlite.seed-bundle/1`0$OperationId").Substring(0, 16) + '-g1'
    }
}

# Rebuilds the writer manifest exactly as prepare.ps1 renders it for this mode
# and, with $Installed, as the installed seed-install contract transforms it.
function New-VLiteWriterInventoryExpected($Render, [hashtable]$Config, [string]$Suffix, [string]$Observation, [string]$Ledger, $Installed,
    [switch]$HoldAfterWriterExit) {
    $g = "g$([int]$Config.SecretGeneration)"
    $keySecret = if ($null -ne $Installed) { $Installed.keyName } else { "encryption-key-$g" }
    # Custody names match ordinally: a culture-equal variant is an ordinary secret.
    $custody = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    $custody.Add($keySecret) | Out-Null
    if ($null -ne $Installed) { $custody.Add($Installed.bundleName) | Out-Null }
    if ($Render.properties.configuration.secrets -isnot [Collections.IList]) { throw 'render secrets' }
    $secrets = @{}
    $extracted = @{}
    foreach ($secret in $Render.properties.configuration.secrets) {
        # Both tables compare names case-insensitively, so no name may shadow another.
        if ($secret -isnot [Collections.IDictionary] -or $secret.PSBase.Count -ne 2 -or $secret.name -isnot [string] -or
            $secret.value -isnot [string] -or $secrets.ContainsKey($secret.name) -or $extracted.ContainsKey($secret.name)) { throw 'render secrets' }
        if ($custody.Contains($secret.name)) { $extracted[$secret.name] = $secret.value; continue }
        $secrets[$secret.name] = $secret.value
    }
    $key = $extracted[$keySecret]
    if ($key -isnot [string] -or $key -cnotmatch '\A[0-9a-f]{64}\z') { throw 'render key' }
    if ($null -ne $Installed) {
        # The runtime accepts 1..64 KiB bundles. Contents are not interpreted here.
        $bundle = $extracted[$Installed.bundleName]
        if ($bundle -isnot [string] -or $bundle.Length -eq 0 -or [Text.Encoding]::UTF8.GetByteCount($bundle) -gt 65536) { throw 'render bundle' }
    }
    $roleConfig = $Config.Clone()
    $roleConfig.Audience = $Config.WriterAudience
    $expected = New-VLiteHaWriterTemplate -Config $roleConfig -EnvironmentId $Render.properties.managedEnvironmentId `
        -Secrets $secrets -Revision $Suffix
    Set-VLiteStandaloneFixtureTags $expected
    $configuration = $expected.properties.configuration
    $container = $expected.properties.template.containers[0]
    $configuration.secrets = @($configuration.secrets) + @(@{ name = $keySecret; value = $key })
    $container.env = @($container.env) + @(@{ name = 'VLITE_ENCRYPTION_KEY_HEX'; secretRef = $keySecret })
    Add-VLiteProcessObservation $expected.properties.template $Observation $Ledger
    $container.command += '--causal-writer'
    if ($HoldAfterWriterExit) { $container.command += '--hold-after-writer-exit' }
    Assert-VLiteWriterCommand $expected.properties.template -HoldAfterWriterExit:$HoldAfterWriterExit
    if ($null -ne $Installed) {
        # tenant-installer-profile.ps1's seed-install contract: session tag; the
        # bundle projected only into one init container pinned to the main image,
        # sharing the main resources, operation-bound key and data mount. The
        # template check binds the main resources and admits only ACA's paired
        # ephemeralStorage default (Assert-VLiteGatewayInventoryTemplate).
        $template = $expected.properties.template
        $data = @($container.volumeMounts | Where-Object { Test-VLiteGatewayInventoryEqual $_.mountPath '/data' })
        if ($data.Count -ne 1 -or -not (Test-VLiteGatewayInventoryEqual $data[0].volumeName 'vlite-data') -or
            $null -ne $template.initContainers) { throw 'installed shape' }
        $expected.tags['vlite-session'] = $Installed.session
        $configuration.secrets = @($configuration.secrets) + @(@{ name = $Installed.bundleName; value = $bundle })
        $template.volumes = @($template.volumes) + @(@{
                name = 'seed-install'; storageType = 'Secret'; secrets = @(@{ secretRef = $Installed.bundleName; path = 'bundle.json' })
            })
        $template.initContainers = @(@{
                name = 'seed-install'; image = $container.image; command = @('/usr/local/bin/vlite-server')
                args = @('tenant-deployment', 'seed-install', '--operation', $Installed.operation)
                resources = (ConvertTo-VLiteGatewayInventoryObject $container.resources)
                env = @(@{ name = 'VLITE_ENCRYPTION_KEY_HEX'; secretRef = $keySecret })
                volumeMounts = @((ConvertTo-VLiteGatewayInventoryObject $data[0]), @{ volumeName = 'seed-install'; mountPath = '/run/vlite-seed' })
            })
    }
    return $expected
}

# The writer observer's exact launch for the stated mode: the hold flag is
# present, last and once with -HoldAfterWriterExit, and absent otherwise.
function Assert-VLiteWriterCommand($Template, [switch]$HoldAfterWriterExit) {
    $command = if ($HoldAfterWriterExit) { $script:VLiteWriterInventoryHoldCommand } else { $script:VLiteWriterInventoryCommand }
    if ($Template -isnot [Collections.IDictionary] -or $Template.containers -isnot [Collections.IList] -or
        $Template.containers.Count -ne 1 -or $Template.containers[0] -isnot [Collections.IDictionary] -or
        -not (Test-VLiteGatewayInventoryEqual $Template.containers[0].command $command)) { throw 'command binding' }
}

# ACA's ARM readback can add the unused credential pair to the one generated
# managed-identity registry, both exactly empty strings. Only that pair is admitted;
# the expectation is not modified.
function Test-VLiteWriterRegistryReadback($Actual, $Expected) {
    if (Test-VLiteGatewayInventoryEqual $Actual $Expected) { return $true }
    if ($Expected -isnot [Collections.IList] -or $Expected.Count -ne 1) { return $false }
    $server = $Expected[0].server; $identity = $Expected[0].identity
    if ($server -isnot [string] -or $identity -isnot [string] -or
        -not (Test-VLiteGatewayInventoryEqual $Expected[0] @{ server = $server; identity = $identity })) { return $false }
    return Test-VLiteGatewayInventoryEqual $Actual @(@{ server = $server; identity = $identity; username = ''; passwordSecretRef = '' })
}

function Assert-VLiteWriterInventoryCore {
    param($App, $Revisions, $ReplicaInventories, $Render, $Config, $ExpectedImage, $ExpectedRevision, $ObservationStorageName, $LaunchLedgerStorageName, $Installed,
        [switch]$HoldAfterWriterExit)
    if ($Config -isnot [hashtable] -or $Render -isnot [Collections.IDictionary] -or
        $App -isnot [Collections.IDictionary] -or $App.identity -isnot [Collections.IDictionary] -or
        $Config.WriterEncrypted -isnot [bool] -or -not $Config.WriterEncrypted -or
        $Config.WriterName -isnot [string] -or
        ($null -ne $Installed -and -not (Test-VLiteGatewayInventoryEqual $Config.SecretGeneration 1)) -or
        $ExpectedImage -isnot [string] -or $ExpectedImage -cnotmatch '\A[a-z0-9][a-z0-9.-]*(?::[0-9]+)?/[a-z0-9][a-z0-9._/-]*@sha256:[0-9a-f]{64}\z' -or
        $ExpectedRevision -isnot [string] -or $ExpectedRevision -cnotmatch '\A[a-z0-9][a-z0-9-]{0,62}\z') { throw 'input shape' }
    Assert-VLiteObservationStorage $Config $ObservationStorageName
    Assert-VLiteLaunchLedgerStorage $Config $LaunchLedgerStorageName
    $prefix = "$($Config.WriterName)--"
    if (-not $ExpectedRevision.StartsWith($prefix, [StringComparison]::Ordinal)) { throw 'revision binding' }
    $generated = New-VLiteWriterInventoryExpected $Render $Config $ExpectedRevision.Substring($prefix.Length) `
        $ObservationStorageName $LaunchLedgerStorageName $Installed -HoldAfterWriterExit:$HoldAfterWriterExit
    Assert-VLiteWriterCommand $Render.properties.template -HoldAfterWriterExit:$HoldAfterWriterExit
    if (-not (Test-VLiteGatewayInventoryEqual $Config.Image $ExpectedImage) -or
        -not (Test-VLiteGatewayInventoryEqual $Render $generated)) { throw 'render binding' }

    # ARM adds clientId and principalId inside the assignment. Bind its resource ID, not that metadata.
    $assignments = $App.identity.userAssignedIdentities
    if (-not (Test-VLiteGatewayInventoryEqual $App.identity.type 'UserAssigned') -or
        $assignments -isnot [Collections.IDictionary] -or $assignments.PSBase.Count -ne 1 -or
        -not $assignments.Contains($Config.WriterIdentityId) -or
        $assignments[$Config.WriterIdentityId] -isnot [Collections.IDictionary]) { throw 'writer identity' }
    $p = $App.properties
    if ($p -isnot [Collections.IDictionary] -or $App.id -isnot [string] -or
        -not $App.id.Equals("/subscriptions/$($Config.SubscriptionId)/resourceGroups/$($Config.ResourceGroup)/providers/Microsoft.App/containerApps/$($generated.name)", [StringComparison]::OrdinalIgnoreCase) -or
        -not (Test-VLiteGatewayInventoryEqual $App.name $generated.name) -or
        -not (Test-VLiteGatewayInventoryEqual $App.tags $generated.tags) -or
        -not (Test-VLiteGatewayInventoryEqual $p.provisioningState 'Succeeded') -or
        -not (Test-VLiteGatewayInventoryEqual $p.latestRevisionName $ExpectedRevision) -or
        -not (Test-VLiteGatewayInventoryEqual $p.latestReadyRevisionName $ExpectedRevision) -or
        $p.configuration -isnot [Collections.IDictionary] -or
        -not (Test-VLiteGatewayInventoryEqual $p.configuration.activeRevisionsMode 'Single')) { throw 'app binding' }
    if (-not (Test-VLiteWriterRegistryReadback $p.configuration.registries $generated.properties.configuration.registries)) {
        throw 'registry binding'
    }
    $envId = if ($null -ne $p.managedEnvironmentId) { $p.managedEnvironmentId } else { $p.environmentId }
    if (-not (Test-VLiteGatewayInventoryEqual $envId $generated.properties.managedEnvironmentId) -or
        ($null -ne $p.environmentId -and -not (Test-VLiteGatewayInventoryEqual $p.environmentId $generated.properties.managedEnvironmentId))) {
        throw 'environment binding'
    }
    $ingress = $p.configuration.ingress
    if ($ingress -isnot [Collections.IDictionary]) { throw 'ingress binding' }
    foreach ($field in @('external', 'targetPort', 'transport', 'allowInsecure')) {
        if ($field -eq 'transport' -and (Test-VLiteGatewayInventoryEqual $ingress.transport 'Http')) { continue }
        if (-not (Test-VLiteGatewayInventoryEqual $ingress[$field] $generated.properties.configuration.ingress[$field])) { throw 'ingress binding' }
    }
    if ($null -ne $ingress.additionalPortMappings -and
        ($ingress.additionalPortMappings -isnot [Collections.IList] -or $ingress.additionalPortMappings.Count -ne 0)) { throw 'ingress binding' }
    $traffic = $ingress.traffic
    if ($traffic -isnot [Collections.IList] -or $traffic.Count -ne 1 -or $traffic[0] -isnot [Collections.IDictionary] -or
        ($traffic[0].weight -isnot [int] -and $traffic[0].weight -isnot [long]) -or $traffic[0].weight -ne 100 -or
        ($traffic[0].Contains('latestRevision') -and $traffic[0].latestRevision -isnot [bool]) -or
        ($null -ne $traffic[0].revisionName -and -not (Test-VLiteGatewayInventoryEqual $traffic[0].revisionName $ExpectedRevision)) -or
        ($null -eq $traffic[0].revisionName -and $traffic[0].latestRevision -cne $true)) { throw 'traffic' }
    $appSecrets = $p.configuration.secrets
    $expectedSecrets = $generated.properties.configuration.secrets
    if ($appSecrets -isnot [Collections.IList] -or $appSecrets.Count -ne $expectedSecrets.Count) { throw 'secret names' }
    $names = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    foreach ($s in $appSecrets) {
        if ($s -isnot [Collections.IDictionary] -or $s.name -isnot [string] -or -not $names.Add($s.name)) { throw 'secret names' }
    }
    foreach ($s in $expectedSecrets) { if (-not $names.Contains($s.name)) { throw 'secret names' } }
    $installedSeedInit = $null -ne $Installed
    Assert-VLiteGatewayInventoryTemplate $p.template $generated.properties.template $ExpectedImage -InstalledSeedInit:$installedSeedInit

    $minimumLaunches = Assert-VLiteStandaloneReplicas $App $Revisions $ReplicaInventories $generated `
        $ExpectedImage $ExpectedRevision $ObservationStorageName -InstalledSeedInit:$installedSeedInit
    $active = $Revisions.value | Where-Object { $_.properties.active }
    $suffix = $generated.properties.template.revisionSuffix
    # ACA can return an explicit null on the revision after the full name and ID were verified above.
    $template = $active.properties.template
    if ($minimumLaunches.Count -ne 1 -or
        -not (Test-VLiteGatewayInventoryEqual $p.template.revisionSuffix $suffix) -or
        [Array]::IndexOf(@($template.PSBase.Keys), 'revisionSuffix') -lt 0 -or
        ($null -ne $template.revisionSuffix -and -not (Test-VLiteGatewayInventoryEqual $template.revisionSuffix $suffix))) {
        throw 'writer revision'
    }
    # Hold presence or absence, independently of the equality checks above.
    Assert-VLiteWriterCommand $p.template -HoldAfterWriterExit:$HoldAfterWriterExit
    Assert-VLiteWriterCommand $template -HoldAfterWriterExit:$HoldAfterWriterExit
    $result = [ordered]@{
        status = $(if ($installedSeedInit) { 'InstalledWriterSnapshotMatchesRender' } else { 'WriterSnapshotMatchesRender' })
        revision = $ExpectedRevision
        replicas = 1
        minimumLaunches = $minimumLaunches
        encryptionKeySecretRef = $true
        causalWriter = $true
        launchLedger = $true
        completeInventoryProven = $false
        qualified = $false
    }
    # The caller's explicit opt-in, now bound to every writer command; not a
    # proof that a hold ran, nor of its timing.
    if ($HoldAfterWriterExit) { $result.holdAfterWriterExit = $true }
    if ($installedSeedInit) {
        # ARM readback names secrets but returns no values, and init container
        # state is not interpreted: neither contents nor execution are proven.
        $result.installedSeedInit = $true
        $result.sessionTagBound = $true
        $result.secretContentsProven = $false
        $result.seedInstallExecutionProven = $false
    }
    return $result
}

function Test-VLiteHaStandaloneWriterInventory {
    <#
    .SYNOPSIS
    Validates one synthetic encrypted writer snapshot without I/O.
    .DESCRIPTION
    Accepts dictionaries or PSCustomObjects. Render is prepare.ps1's writer.json
    for -Encrypted -CausalWriter with both observation and launch ledger mappings;
    Config is its driver.psd1. The expected manifest is rebuilt from Config and
    the render's secrets and must equal Render. Supply all revision and replica
    list envelopes as for the gateway. Only the latest ready revision may be
    active, with one ready replica. The app's one registry may also carry ACA's
    username and passwordSecretRef together, both exactly empty strings. Does
    not prove a complete inventory, the absence of other writers, or
    qualification. Throws one value-free error.
    Supplying ExpectedOperationId (32 lowercase hex) or ExpectedSessionId
    (canonical lowercase UUID) selects the installed seed-install variant and
    requires both, independently of the recording. Render is then that same
    writer.json after the installed transform: tags exactly the generated ones
    plus vlite-session; the operation-bound key in place of encryption-key-g1;
    the operation-bound bundle (1..64 KiB) projected only into exactly one pinned
    seed-install init container in the app and active revision. There the main
    resources must also equal the render's, except that ACA's documented
    ephemeralStorage default may be reported on both the main and init container
    together, each at the size for its stated cpu (0.25 vCPU 1Gi, 0.5 2Gi, 1 4Gi,
    more 8Gi; none otherwise), as the Rust custody check. Replicas may list
    that init container by name only. This does not prove secret contents, bundle
    bytes, or that seed-install ran or succeeded.
    -HoldAfterWriterExit states that the render used prepare.ps1
    -HoldAfterWriterExit: the render, the app and the active revision writer
    command must then end with --hold-after-writer-exit, and without it none may
    carry it. The recording never selects the mode. Proves neither that a hold
    ran nor its timing.
    #>
    [CmdletBinding()]
    param($App, $Revisions, $ReplicaInventories, $Render, $Config, $ExpectedImage, $ExpectedRevision, $ObservationStorageName, $LaunchLedgerStorageName,
        $ExpectedOperationId, $ExpectedSessionId, [switch]$HoldAfterWriterExit)
    try {
        $binding = $null
        if ($PSBoundParameters.ContainsKey('ExpectedOperationId') -or $PSBoundParameters.ContainsKey('ExpectedSessionId')) {
            $binding = New-VLiteWriterInstalledBinding $ExpectedOperationId $ExpectedSessionId
        }
        Assert-VLiteWriterInventoryCore -App (ConvertTo-VLiteGatewayInventoryObject $App) `
            -Revisions (ConvertTo-VLiteGatewayInventoryObject $Revisions) `
            -ReplicaInventories (ConvertTo-VLiteGatewayInventoryObject $ReplicaInventories) `
            -Render (ConvertTo-VLiteGatewayInventoryObject $Render) -Config (ConvertTo-VLiteGatewayInventoryObject $Config) `
            -ExpectedImage $ExpectedImage -ExpectedRevision $ExpectedRevision `
            -ObservationStorageName $ObservationStorageName -LaunchLedgerStorageName $LaunchLedgerStorageName -Installed $binding `
            -HoldAfterWriterExit:$HoldAfterWriterExit
    } catch {
        throw 'writer_inventory_refused: invalid, incomplete, or contradictory evidence; details withheld.'
    }
}
