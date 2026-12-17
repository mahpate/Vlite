#Requires -Version 7.4
# Offline only. Checks caller-supplied ARM recordings of the instrumented,
# synthetic encrypted standalone writer (prepare.ps1 -Encrypted -CausalWriter
# -ObservationStorageName -LaunchLedgerStorageName) and its one expected active
# revision. Not a production proof: it does not collect, nor prove a complete
# revision/replica inventory or the exclusion of other writers. No secret value
# or raw error is returned.
. (Join-Path $PSScriptRoot 'gateway-inventory.ps1')

$script:VLiteWriterInventoryCommand = @('/usr/bin/python3', '-I', '-B', '/usr/local/bin/observe_process.py',
    '--require-launch-ledger', '--causal-writer')

# Rebuilds the writer manifest exactly as prepare.ps1 renders it for this mode.
function New-VLiteWriterInventoryExpected($Render, [hashtable]$Config, [string]$Suffix, [string]$Observation, [string]$Ledger) {
    $g = "g$([int]$Config.SecretGeneration)"
    $keySecret = "encryption-key-$g"
    if ($Render.properties.configuration.secrets -isnot [Collections.IList]) { throw 'render secrets' }
    $secrets = @{}
    $key = $null
    foreach ($secret in $Render.properties.configuration.secrets) {
        if ($secret -isnot [Collections.IDictionary] -or $secret.Count -ne 2 -or $secret.name -isnot [string] -or
            $secret.value -isnot [string] -or $secrets.ContainsKey($secret.name) -or
            ($null -ne $key -and [string]::Equals($secret.name, $keySecret, [StringComparison]::OrdinalIgnoreCase))) { throw 'render secrets' }
        if ([string]::Equals($secret.name, $keySecret, [StringComparison]::Ordinal)) { $key = $secret.value; continue }
        $secrets[$secret.name] = $secret.value
    }
    if ($key -isnot [string] -or $key -cnotmatch '\A[0-9a-f]{64}\z') { throw 'render key' }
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
    if (-not (Test-VLiteGatewayInventoryEqual $container.command $script:VLiteWriterInventoryCommand)) { throw 'command binding' }
    return $expected
}

function Assert-VLiteWriterInventoryCore {
    param($App, $Revisions, $ReplicaInventories, $Render, $Config, $ExpectedImage, $ExpectedRevision, $ObservationStorageName, $LaunchLedgerStorageName)
    if ($Config -isnot [hashtable] -or $Render -isnot [Collections.IDictionary] -or
        $App -isnot [Collections.IDictionary] -or $App.identity -isnot [Collections.IDictionary] -or
        $Config.WriterEncrypted -isnot [bool] -or -not $Config.WriterEncrypted -or
        $Config.WriterName -isnot [string] -or
        $ExpectedImage -isnot [string] -or $ExpectedImage -cnotmatch '\A[a-z0-9][a-z0-9.-]*(?::[0-9]+)?/[a-z0-9][a-z0-9._/-]*@sha256:[0-9a-f]{64}\z' -or
        $ExpectedRevision -isnot [string] -or $ExpectedRevision -cnotmatch '\A[a-z0-9][a-z0-9-]{0,62}\z') { throw 'input shape' }
    Assert-VLiteObservationStorage $Config $ObservationStorageName
    Assert-VLiteLaunchLedgerStorage $Config $LaunchLedgerStorageName
    $prefix = "$($Config.WriterName)--"
    if (-not $ExpectedRevision.StartsWith($prefix, [StringComparison]::Ordinal)) { throw 'revision binding' }
    $generated = New-VLiteWriterInventoryExpected $Render $Config $ExpectedRevision.Substring($prefix.Length) `
        $ObservationStorageName $LaunchLedgerStorageName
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
    if (-not (Test-VLiteGatewayInventoryEqual $p.configuration.registries $generated.properties.configuration.registries)) {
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
    Assert-VLiteGatewayInventoryTemplate $p.template $generated.properties.template $ExpectedImage

    $minimumLaunches = Assert-VLiteStandaloneReplicas $App $Revisions $ReplicaInventories $generated `
        $ExpectedImage $ExpectedRevision $ObservationStorageName
    $active = $Revisions.value | Where-Object { $_.properties.active }
    $suffix = $generated.properties.template.revisionSuffix
    if ($minimumLaunches.Count -ne 1 -or
        -not (Test-VLiteGatewayInventoryEqual $p.template.revisionSuffix $suffix) -or
        -not (Test-VLiteGatewayInventoryEqual $active.properties.template.revisionSuffix $suffix)) { throw 'writer revision' }
    return [ordered]@{
        status = 'WriterSnapshotMatchesRender'
        revision = $ExpectedRevision
        replicas = 1
        minimumLaunches = $minimumLaunches
        encryptionKeySecretRef = $true
        causalWriter = $true
        launchLedger = $true
        completeInventoryProven = $false
        qualified = $false
    }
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
    active, with one ready replica. Does not prove a complete inventory, the
    absence of other writers, or qualification. Throws one value-free error.
    #>
    [CmdletBinding()]
    param($App, $Revisions, $ReplicaInventories, $Render, $Config, $ExpectedImage, $ExpectedRevision, $ObservationStorageName, $LaunchLedgerStorageName)
    try {
        Assert-VLiteWriterInventoryCore -App (ConvertTo-VLiteGatewayInventoryObject $App) `
            -Revisions (ConvertTo-VLiteGatewayInventoryObject $Revisions) `
            -ReplicaInventories (ConvertTo-VLiteGatewayInventoryObject $ReplicaInventories) `
            -Render (ConvertTo-VLiteGatewayInventoryObject $Render) -Config (ConvertTo-VLiteGatewayInventoryObject $Config) `
            -ExpectedImage $ExpectedImage -ExpectedRevision $ExpectedRevision `
            -ObservationStorageName $ObservationStorageName -LaunchLedgerStorageName $LaunchLedgerStorageName
    } catch {
        throw 'writer_inventory_refused: invalid, incomplete, or contradictory evidence; details withheld.'
    }
}
