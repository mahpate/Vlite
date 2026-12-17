#Requires -Version 7.4
# Synthetic, offline recordings only; no Azure commands or external state.
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'standalone-fixture\gateway-inventory.ps1')
. (Join-Path $PSScriptRoot 'standalone-fixture\gateway-snapshot.ps1')
function Assert($Condition, [string]$Message) { if (-not $Condition) { throw $Message } }
function Copy-Recording($Value) { return , (ConvertFrom-Json -AsHashtable -InputObject (ConvertTo-Json -InputObject $Value -Depth 100)) }
function Assert-Refused([string]$Label, [scriptblock]$Change, $Source = $script:recording) {
    $args = Copy-Recording $Source
    & $Change $args
    $errorText = $null
    try { Test-VLiteHaStandaloneGatewayInventory @args | Out-Null } catch { $errorText = $_.Exception.Message }
    Assert ($errorText -ceq 'gateway_inventory_refused: invalid, incomplete, or contradictory evidence; details withheld.') "Expected safe refusal: $Label"
}

$config = @{
    EnableHa = $true; AllowUnqualifiedWriterStorage = $true; EnableReaders = $true
    SubscriptionId = '11111111-2222-3333-4444-555555555555'; ResourceGroup = 'synthetic-group'; Location = 'synthetic-region'
    DeploymentId = 'synthetic-ha'; Environment = 'synthetic-env'
    GatewayName = 'synthetic-gateway'; WriterName = 'synthetic-writer'; ReaderName = 'synthetic-reader'
    ShareName = 'synthetic-share'; WriterStorageName = 'synthetic-storage'
    Image = ('example.invalid/vlite@sha256:' + ('a' * 64)); WorkloadProfileName = 'Consumption'
    GatewayMinReplicas = 2; GatewayMaxReplicas = 4; GatewayHttpConcurrency = 5
    ReaderMinReplicas = 1; ReaderMaxReplicas = 3; ReaderHttpConcurrency = 5
    ReaderCapacityBytes = 1048576; ReaderStalenessBoundMs = 10000; ReaderPollIntervalMs = 100
    SCtlMs = 5000; PollIntervalMs = 100; EnvelopeLifetimeMs = 1000; MaxLifetimeMs = 1000
    SkewMs = 100; ReadinessPropagationMs = 1000; DrainTimeoutMs = 1000; SafetyMarginMs = 1000
    GatewayTerminationGracePeriodSeconds = 4; WriterTerminationGracePeriodSeconds = 4; ReaderTerminationGracePeriodSeconds = 4
    GatewayStartupBudgetSeconds = 100; WriterStartupBudgetSeconds = 100; ReaderStartupBudgetSeconds = 100
    WriterStopBudgetMs = 1000; ReaderStopBudgetMs = 1000
    MaxRequestBytes = 1024; MaxInFlight = 10; UpstreamTimeoutMs = 1000; MaxBuckets = 10
    SecretGeneration = 1; ActiveKid = 'synthetic-key'; WriterAudience = 'synthetic-writer'; ReaderAudience = 'synthetic-reader'
    ControlTargetFile = '/run/vlite/control-target.json'; ControlObject = 'control.json'
    SigningKeyFile = '/run/vlite/signing-key'; PublicKeyBundleFile = '/run/vlite/public-keys.json'
    ReaderTargetFile = '/run/vlite/archive-target.json'; FollowerDir = '/data'
}
$group = "/subscriptions/$($config.SubscriptionId)/resourceGroups/$($config.ResourceGroup)"
foreach ($role in @('Gateway', 'Writer', 'Reader')) {
    $config["${role}IdentityId"] = "$group/providers/Microsoft.ManagedIdentity/userAssignedIdentities/test-$($role.ToLowerInvariant())"
    $config["${role}Cpu"] = 0.25
    $config["${role}Memory"] = '0.5Gi'
}
$environment = "$group/providers/Microsoft.App/managedEnvironments/$($config.Environment)"
$secrets = @{
    'control-target-g1' = 'synthetic-control'
    'gateway-config-g1' = (ConvertTo-Json -Compress -Depth 20 (New-VLiteHaGatewayConfig $config -ReaderOnlyQualification))
    'gw-seed-g1' = 'synthetic-secret-never-print'
    'verify-g1' = 'synthetic-verification'
}
$render = New-VLiteHaGatewayTemplate $config $environment $secrets 'g1' -ReaderOnlyQualification
Assert ([string]::Equals(($render.properties.template.containers[0].args -join ' '),
    'gateway --config /run/vlite/gateway.json --require-reader-only-qualification',
    [StringComparison]::Ordinal)) 'Qualification requires an immutable strict gateway launch.'
$revisionName = "$($config.GatewayName)--g1"
$appId = "$group/providers/Microsoft.App/containerApps/$($config.GatewayName)"
$revisionId = "$appId/revisions/$revisionName"
$fqdn = 'synthetic.example.invalid'
$app = Copy-Recording $render
$app.id = $appId
$app.properties.provisioningState = 'Succeeded'
$app.properties.latestRevisionName = $revisionName
$app.properties.latestReadyRevisionName = $revisionName
$app.properties.configuration.ingress.fqdn = $fqdn
$app.properties.configuration.ingress.traffic = @(@{ revisionName = $revisionName; weight = 100 })
$app.properties.configuration.secrets = @($render.properties.configuration.secrets | ForEach-Object { @{ name = $_.name } })
$revision = @{ id = $revisionId; name = $revisionName; properties = @{
        active = $true; replicas = 2; healthState = 'Healthy'; runningState = 'Running'
        provisioningState = 'Provisioned'; template = (Copy-Recording $render.properties.template)
    } }
$replicas = @(
    foreach ($n in 1, 2) {
        $name = "$revisionName-replica$n"
        @{ name = $name; id = "$revisionId/replicas/$name"; properties = @{
                runningState = 'Running'; containers = @(@{ name = 'vlite'; runningState = 'Running'; ready = $true; started = $true })
            } }
    }
)
$script:recording = @{
    App = $app; Revisions = @{ value = @($revision) }
    ReplicaInventories = @(@{ revisionName = $revisionName; inventory = @{ value = $replicas } })
    Render = $render; Config = $config; ExpectedImage = $config.Image
    ExpectedRevision = $revisionName; ExpectedFqdn = $fqdn
}
$partial = Test-VLiteHaStandaloneGatewayInventory @recording
Assert ($partial.status -ceq 'PartialConfigurationUnverified' -and -not $partial.configurationAttestedByCaller -and
    -not $partial.fleetFallbackCounterProven -and -not $partial.qualified) 'Missing attestation must remain partial.'
$attested = Test-VLiteHaStandaloneGatewayInventory @recording -ConfigurationAttested $true
Assert ($attested.status -ceq 'InventoryValidatedConfigurationAttested' -and $attested.configurationAttestedByCaller -and
    -not $attested.fleetFallbackCounterProven -and -not $attested.qualified) 'Attestation must not imply qualification or fleet counters.'
Assert ((ConvertTo-Json $attested) -cnotmatch 'synthetic-secret-never-print') 'Result disclosed a secret.'
$instrumented = Copy-Recording $recording
$instrumented.ObservationStorageName = 'synthetic-ha-obs'
foreach ($template in @($instrumented.Render.properties.template, $instrumented.App.properties.template,
        $instrumented.Revisions.value[0].properties.template)) {
    $template.containers[0].command = @('/usr/bin/python3', '-I', '-B', '/usr/local/bin/observe_process.py')
    $template.volumes += @{ name = 'cutover-receipts'; storageType = 'NfsAzureFile'; storageName = 'synthetic-ha-obs' }
    $template.containers[0].volumeMounts += @{ volumeName = 'cutover-receipts'; mountPath = '/measurement/cutover' }
}
$instrumented.ReplicaInventories[0].inventory.value[0].properties.containers[0].restartCount = 0
$instrumented.ReplicaInventories[0].inventory.value[1].properties.containers[0].restartCount = 2
$observed = Test-VLiteHaStandaloneGatewayInventory @instrumented
Assert (-not $observed.qualified -and -not $observed.fleetFallbackCounterProven) 'An observed launch cannot establish complete coverage.'
Assert ($observed.minimumLaunches.Count -eq 2 -and $observed.minimumLaunches["$revisionName-replica1"] -eq 1 -and
    $observed.minimumLaunches["$revisionName-replica2"] -eq 3) 'Count the initial start and every observed restart per replica.'
Assert (-not $partial.Contains('minimumLaunches')) 'Do not infer launch counts for the ordinary render.'
$atLimit = Copy-Recording $instrumented
$atLimit.ReplicaInventories[0].inventory.value[0].properties.containers[0].restartCount = [long]4092
$bounded = Test-VLiteHaStandaloneGatewayInventory @atLimit
Assert ($bounded.minimumLaunches["$revisionName-replica1"] -eq 4093 -and
    $bounded.minimumLaunches["$revisionName-replica2"] -eq 3) 'Accept exactly 4096 observed launches.'
Assert-Refused 'missing restart counter' { param($a) $a.ReplicaInventories[0].inventory.value[0].properties.containers[0].Remove('restartCount') } $instrumented
foreach ($badCount in @($null, -1, '2', $true, 1.25, 4096, [long]::MaxValue, @(1))) {
    Assert-Refused 'invalid restart counter' { param($a) $a.ReplicaInventories[0].inventory.value[1].properties.containers[0].restartCount = $badCount } $instrumented
}
Assert-Refused 'aggregate launch limit' { param($a) $a.ReplicaInventories[0].inventory.value[0].properties.containers[0].restartCount = 4093 } $instrumented
Assert-Refused 'noncanonical replica suffix' {
    param($a)
    $rep = $a.ReplicaInventories[0].inventory.value[0]
    $rep.name += '!'
    $rep.id += '!'
} $instrumented
Assert-Refused 'observer not explicitly selected' { param($a) $a.Remove('ObservationStorageName') } $instrumented
Assert-Refused 'observer command changed' { param($a) $a.Revisions.value[0].properties.template.containers[0].command = @('/usr/local/bin/vlite-server') } $instrumented
Assert-Refused 'unknown storage' { param($a) $a.App.properties.template.volumes[-1].storageName = 'other' } $instrumented
Assert-Refused 'unobserved strict launch' { param($a) $a.ObservationStorageName = 'synthetic-ha-obs' }
$gated = Copy-Recording $instrumented
$gated.LaunchLedgerStorageName = 'synthetic-ha-starts'
foreach ($template in @($gated.Render.properties.template, $gated.App.properties.template, $gated.Revisions.value[0].properties.template)) {
    $template.containers[0].command += '--require-launch-ledger'
    $template.volumes += @{ name = 'cutover-starts'; storageType = 'NfsAzureFile'; storageName = 'synthetic-ha-starts' }
    $template.containers[0].volumeMounts += @{ volumeName = 'cutover-starts'; mountPath = '/measurement/starts' }
}
$result = Test-VLiteHaStandaloneGatewayInventory @gated
Assert (-not $result.qualified -and -not $result.fleetFallbackCounterProven -and
    $result.minimumLaunches["$revisionName-replica2"] -eq 3) 'A ledger mapping is not a closed roster.'
Assert-Refused 'ledger not selected' { param($a) $a.Remove('LaunchLedgerStorageName') } $gated
Assert-Refused 'ledger without receipts' { param($a) $a.LaunchLedgerStorageName = 'synthetic-ha-starts' }
Assert-Refused 'writer storage collision' { param($a) $a.Config.WriterStorageName = 'synthetic-ha-starts' } $gated
Assert-Refused 'ledger missing in deployed revision' { param($a) $a.Revisions.value[0].properties.template.containers[0].command = $instrumented.Render.properties.template.containers[0].command } $gated
Assert-Refused 'wrong ledger volume' { param($a) $a.App.properties.template.volumes[-1].storageName = 'synthetic-ha-obs' } $gated
Assert-Refused 'wrong ledger path' { param($a) $a.Render.properties.template.containers[0].volumeMounts[-1].mountPath = '/measurement/cutover' } $gated
foreach ($bad in @('', $null, @('synthetic-ha-starts'), 'synthetic-ha-obs', "synthetic-ha-starts`u{200d}")) {
    Assert-Refused 'invalid ledger name' { param($a) $a.LaunchLedgerStorageName = $bad } $gated
}
# ITEM-010 opt-in gateway configuration pin, selected only by -PinGatewayConfig and never
# inferred from the recording, over a ledger-gated observed render only. The render, app
# and active revision must then each carry exactly the trailing flag and the plain
# lowercase SHA-256 of the exact UTF-8 bytes of the render's own gateway-config secret.
$pinFlag = '--require-gateway-config-pin'; $pinName = 'VLITE_GATEWAY_CONFIG_SHA256'
function Get-Sha256Hex([string]$Text) {
    (Get-FileHash -Algorithm SHA256 -InputStream ([IO.MemoryStream]::new([Text.Encoding]::UTF8.GetBytes($Text)))).Hash.ToLowerInvariant()
}
function Add-Pin($Recording, [string]$Value) {
    foreach ($template in @($Recording.Render.properties.template, $Recording.App.properties.template, $Recording.Revisions.value[0].properties.template)) {
        $template.containers[0].args += $pinFlag
        $template.containers[0].env += @{ name = $pinName; value = $Value }
    }
}
$pinValue = Get-Sha256Hex $secrets['gateway-config-g1']
$otherPin = $pinValue.Substring(0, 63) + $(if ($pinValue[63] -ceq '0') { '1' } else { '0' })
$pinnedRecording = Copy-Recording $gated
Add-Pin $pinnedRecording $pinValue
$pinnedRecording.PinGatewayConfig = $true
$pinned = Test-VLiteHaStandaloneGatewayInventory @pinnedRecording
Assert ($pinned.status -ceq 'PartialConfigurationUnverified' -and -not $pinned.qualified -and -not $pinned.fleetFallbackCounterProven -and
    $pinned.minimumLaunches["$revisionName-replica2"] -eq 3 -and (@($pinned.Keys) -join ',') -ceq (@($result.Keys) -join ',')) 'A pinned gated recording must validate unqualified.'
$pinnedAttested = Test-VLiteHaStandaloneGatewayInventory @pinnedRecording -ConfigurationAttested $true
Assert ($pinnedAttested.status -ceq 'InventoryValidatedConfigurationAttested' -and -not $pinnedAttested.qualified) 'A pin must not imply qualification.'
Assert ((ConvertTo-Json @($pinned, $pinnedAttested) -Depth 10).IndexOf($pinValue, [StringComparison]::OrdinalIgnoreCase) -lt 0) 'The result disclosed the pin.'
$pinnedRaw = ConvertFrom-Json -InputObject (ConvertTo-Json -InputObject $pinnedRecording -Depth 100)
$pinnedRawArgs = @{}
foreach ($property in $pinnedRaw.PSObject.Properties) { $pinnedRawArgs[$property.Name] = $property.Value }
Assert ((Test-VLiteHaStandaloneGatewayInventory @pinnedRawArgs).minimumLaunches.Count -eq 2) 'A raw pinned recording should be accepted.'
# The pin covers the projected bytes as rendered, never a reserialization: equivalent
# but differently formatted configuration bytes need their own digest.
$reformatted = Copy-Recording $gated
$pretty = ConvertTo-Json -Depth 20 (ConvertFrom-Json $secrets['gateway-config-g1'])
Assert ($pretty -cne $secrets['gateway-config-g1']) 'The reformatted configuration must differ in bytes.'
@($reformatted.Render.properties.configuration.secrets | Where-Object name -CEQ 'gateway-config-g1')[0].value = $pretty
Assert ((Test-VLiteHaStandaloneGatewayInventory @reformatted).minimumLaunches.Count -eq 2) 'Equivalent formatting is an unpinned render.'
Add-Pin $reformatted (Get-Sha256Hex $pretty)
$reformatted.PinGatewayConfig = $true
Assert ((Test-VLiteHaStandaloneGatewayInventory @reformatted).minimumLaunches.Count -eq 2) 'A reformatted pinned render binds its own bytes.'
Assert-Refused 'pin of the compact bytes over reformatted bytes' {
    param($a) foreach ($t in @($a.Render, $a.App, $a.Revisions.value[0])) { $t.properties.template.containers[0].env[-1].value = $pinValue }
} $reformatted
Assert-Refused 'pinned recording without the switch' { param($a) $a.Remove('PinGatewayConfig') } $pinnedRecording
Assert-Refused 'pinned recording with a false switch' { param($a) $a.PinGatewayConfig = $false } $pinnedRecording
Assert-Refused 'switch on the unpinned recording' { param($a) $a.PinGatewayConfig = $true } $gated
Assert-Refused 'pin without a launch ledger' { param($a) Add-Pin $a $pinValue; $a.PinGatewayConfig = $true } $instrumented
Assert-Refused 'pin without observation' { param($a) Add-Pin $a $pinValue; $a.PinGatewayConfig = $true } $recording
Assert-Refused 'consistent stale pin' { param($a) foreach ($t in @($a.Render, $a.App, $a.Revisions.value[0])) { $t.properties.template.containers[0].env[-1].value = $otherPin } } $pinnedRecording
foreach ($target in 'Render', 'App', 'Revision') {
    $select = [scriptblock]::Create($(if ($target -ceq 'Revision') { 'param($a) $a.Revisions.value[0].properties.template.containers[0]' } else { "param(`$a) `$a.$target.properties.template.containers[0]" }))
    foreach ($case in @(
            @{ Label = 'pin value drift'; Change = { param($c) $c.env[-1].value = $otherPin } },
            @{ Label = 'uppercase pin'; Change = { param($c) $c.env[-1].value = $pinValue.ToUpperInvariant() } },
            @{ Label = 'non-scalar pin'; Change = { param($c) $c.env[-1].value = @($pinValue) } },
            @{ Label = 'pin from a secret'; Change = { param($c) $c.env[-1] = @{ name = $pinName; secretRef = 'gateway-config-g1' } } },
            @{ Label = 'extra pin field'; Change = { param($c) $c.env[-1].secretRef = 'gateway-config-g1' } },
            @{ Label = 'mis-cased pin name'; Change = { param($c) $c.env[-1].name = $pinName.ToLowerInvariant() } },
            @{ Label = 'extra pin entry'; Change = { param($c) $c.env += @{ name = $pinName; value = $pinValue } } },
            @{ Label = 'missing pin entry'; Change = { param($c) $c.env = @($c.env[0..($c.env.Count - 2)]) } },
            @{ Label = 'missing pin flag'; Change = { param($c) $c.args = @($c.args[0..3]) } },
            @{ Label = 'duplicate pin flag'; Change = { param($c) $c.args += $pinFlag } },
            @{ Label = 'mis-cased pin flag'; Change = { param($c) $c.args[4] = '--Require-Gateway-Config-Pin' } },
            @{ Label = 'misordered pin flag'; Change = { param($c) $c.args[3] = $pinFlag; $c.args[4] = '--require-reader-only-qualification' } })) {
        Assert-Refused "$target $($case.Label)" { param($a) & $case.Change (& $select $a) } $pinnedRecording
    }
}
# The one shared helper: exact raw UTF-8 bytes (independent vectors), the strict gateway once.
$strictArgs = @('gateway', '--config', '/run/vlite/gateway.json', '--require-reader-only-qualification')
function New-StrictTemplate { return , @{ containers = @(@{ args = @($strictArgs); env = @(@{ name = 'VLITE_HA_PROJECTION_X'; value = 'x' }) }) } }
foreach ($vector in @(
        @{ Text = 'abc'; Digest = 'ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad' },
        @{ Text = "$([char]0xe9)`n"; Digest = 'edd3a863872a04239eb29ad4bc12fc892b3d4ae57cc7e786a3697816f8e141c2' })) {
    $t = New-StrictTemplate
    Add-VLiteGatewayConfigPin $t $vector.Text
    $c = $t.containers[0]
    Assert (($c.args -join ' ') -ceq "$($strictArgs -join ' ') $pinFlag" -and $c.env.Count -eq 2 -and $c.env[0].name -ceq 'VLITE_HA_PROJECTION_X' -and
        $c.env[1].Count -eq 2 -and $c.env[1].name -ceq $pinName -and $c.env[1].value -ceq $vector.Digest) 'The helper must pin the exact UTF-8 bytes once.'
}
foreach ($case in @(
        @{ Label = 'null configuration'; Json = $null }, @{ Label = 'empty configuration'; Json = '' },
        @{ Label = 'non-string configuration'; Json = 7 }, @{ Label = 'array configuration'; Json = @('abc') },
        @{ Label = 'lone surrogate'; Json = "$([char]0xd800)" },
        @{ Label = 'unstrict gateway'; Json = 'abc'; Change = { param($c) $c.args = @($strictArgs[0..2]) } },
        @{ Label = 'already pinned'; Json = 'abc'; Change = { param($c) $c.args = $strictArgs + $pinFlag } },
        @{ Label = 'mis-cased strict flag'; Json = 'abc'; Change = { param($c) $c.args = @($strictArgs[0..2]) + '--Require-Reader-Only-Qualification' } },
        @{ Label = 'existing pin variable'; Json = 'abc'; Change = { param($c) $c.env += @{ name = $pinName.ToLowerInvariant(); value = 'x' } } })) {
    $t = New-StrictTemplate
    if ($case.Change) { & $case.Change $t.containers[0] }
    $before = ConvertTo-Json $t -Depth 10 -Compress
    $failure = $null
    try { Add-VLiteGatewayConfigPin $t $case.Json } catch { $failure = $_.Exception.Message }
    Assert ($null -ne $failure -and $failure -cnotmatch '[0-9a-fA-F]{64}' -and (ConvertTo-Json $t -Depth 10 -Compress) -ceq $before) "The helper must refuse unchanged: $($case.Label)"
}
$json = ConvertTo-Json -InputObject $recording -Depth 100
$raw = ConvertFrom-Json -InputObject $json
$rawArgs = @{}
foreach ($property in $raw.PSObject.Properties) { $rawArgs[$property.Name] = $property.Value }
Assert ((Test-VLiteHaStandaloneGatewayInventory @rawArgs).status -ceq 'PartialConfigurationUnverified') 'Raw PSCustomObject recording should be accepted.'
$latest = Copy-Recording $recording
$latest.App.properties.configuration.ingress.traffic = @(@{ latestRevision = $true; weight = 100 })
$latest.App.properties.environmentId = $latest.App.properties.managedEnvironmentId
$latest.App.properties.Remove('managedEnvironmentId')
Assert ((Test-VLiteHaStandaloneGatewayInventory @latest).status -ceq 'PartialConfigurationUnverified') 'Latest traffic and environmentId readback should be accepted.'
$provider = Copy-Recording $recording
$provider.App.properties.configuration.ingress.transport = 'Http'
foreach ($template in @($provider.App.properties.template, $provider.Revisions.value[0].properties.template)) {
    [array]::Reverse($template.containers[0].probes)
}
$provider.Revisions.value[0].properties.runningState = 'RunningAtMaxScale'
$provider.Revisions.value[0].properties.replicas = 4
foreach ($n in 3, 4) {
    $replica = Copy-Recording $replicas[0]
    $replica.name = "$revisionName-replica$n"
    $replica.id = "$revisionId/replicas/$($replica.name)"
    $provider.ReplicaInventories[0].inventory.value += $replica
}
Assert ((Test-VLiteHaStandaloneGatewayInventory @provider).status -ceq 'PartialConfigurationUnverified') 'Expected ACA HTTP, reordered probes and healthy maximum scale.'
Assert-Refused 'unready at maximum' { param($a) $a.ReplicaInventories[0].inventory.value[3].properties.containers[0].ready = $false } $provider
Assert-Refused 'unhealthy at maximum' { param($a) $a.Revisions.value[0].properties.healthState = 'Degraded' } $provider
Assert-Refused 'unknown state at maximum' { param($a) $a.Revisions.value[0].properties.runningState = 'Scaling' } $provider
Assert-Refused 'above maximum' {
    param($a)
    $a.Revisions.value[0].properties.replicas = 5
    $extra = Copy-Recording $a.ReplicaInventories[0].inventory.value[0]
    $extra.name += 'extra'; $extra.id += 'extra'
    $a.ReplicaInventories[0].inventory.value += $extra
} $provider
Assert-Refused 'changed reordered probe' { param($a) $a.Revisions.value[0].properties.template.containers[0].probes[0].failureThreshold = 99 } $provider
$old = Copy-Recording $recording
$oldName = "$($config.GatewayName)--old"
$oldId = "$appId/revisions/$oldName"
$old.Revisions.value += @{ id = $oldId; name = $oldName; properties = @{ active = $false; replicas = 0 } }
$old.ReplicaInventories += @{ revisionName = $oldName; inventory = @{ value = @() } }
Assert ((Test-VLiteHaStandaloneGatewayInventory @old).status -ceq 'PartialConfigurationUnverified') 'A completely inventoried inactive empty revision should be accepted.'
$responses = [Collections.Generic.Queue[object]]::new()
foreach ($response in @($old.App, $old.Revisions, $old.ReplicaInventories[0].inventory, $old.ReplicaInventories[1].inventory, $old.App)) {
    $responses.Enqueue($response)
}
$snapshot = Get-VLiteHaStandaloneGatewaySnapshot -SubscriptionId $config.SubscriptionId -ResourceGroup $config.ResourceGroup `
    -GatewayName $config.GatewayName -Get { param($Url) $responses.Dequeue() }
$collected = Test-VLiteHaStandaloneGatewayInventory @snapshot -Render $render -Config $config -ExpectedImage $config.Image `
    -ExpectedRevision $revisionName -ExpectedFqdn $fqdn
Assert ($responses.Count -eq 0 -and $collected.status -ceq 'PartialConfigurationUnverified' -and
    -not $collected.qualified -and -not $collected.fleetFallbackCounterProven) 'Collection must preserve the full inventory without qualifying it.'

Assert-Refused 'wrong digest' { param($a) $a.App.properties.template.containers[0].image = 'example.invalid/vlite@sha256:' + ('b' * 64) }
Assert-Refused 'revision digest' { param($a) $a.Revisions.value[0].properties.template.containers[0].image = 'example.invalid/vlite@sha256:' + ('b' * 64) }
Assert-Refused 'tag image' { param($a) $a.ExpectedImage = 'example.invalid/vlite:latest' }
Assert-Refused 'traffic weight' { param($a) $a.App.properties.configuration.ingress.traffic[0].weight = 99 }
Assert-Refused 'traffic revision' { param($a) $a.App.properties.configuration.ingress.traffic[0].revisionName += 'x' }
Assert-Refused 'additional traffic target' { param($a) $a.App.properties.configuration.ingress.traffic += @{ revisionName = 'other'; weight = 0 } }
Assert-Refused 'extra serving revision' {
    param($a)
    $r = Copy-Recording $a.Revisions.value[0]
    $r.name += 'extra'; $r.id = "$($a.App.id)/revisions/$($r.name)"
    $a.Revisions.value += $r
    $a.ReplicaInventories += @{ revisionName = $r.name; inventory = @{ value = @() } }
}
Assert-Refused 'inactive revision with replicas' {
    param($a)
    $r = Copy-Recording $a.Revisions.value[0]
    $r.name += 'old'; $r.id = "$($a.App.id)/revisions/$($r.name)"; $r.properties.active = $false
    $a.Revisions.value += $r
    $a.ReplicaInventories += @{ revisionName = $r.name; inventory = @{ value = @() } }
}
Assert-Refused 'missing replica' { param($a) $a.ReplicaInventories[0].inventory.value = @($a.ReplicaInventories[0].inventory.value[0]) }
Assert-Refused 'duplicate replicas' { param($a) $a.ReplicaInventories[0].inventory.value[1] = $a.ReplicaInventories[0].inventory.value[0] }
Assert-Refused 'unready replica' { param($a) $a.ReplicaInventories[0].inventory.value[0].properties.containers[0].ready = $false }
Assert-Refused 'wrong replica id' { param($a) $a.ReplicaInventories[0].inventory.value[0].id += 'x' }
Assert-Refused 'projection change' { param($a) $a.Revisions.value[0].properties.template.volumes[0].secrets[0].path = 'other' }
Assert-Refused 'render change' { param($a) $a.Render.properties.template.scale.minReplicas = 1 }
Assert-Refused 'mount change' { param($a) $a.App.properties.template.containers[0].volumeMounts[0].mountPath = '/other' }
Assert-Refused 'probe change' { param($a) $a.App.properties.template.containers[0].probes[1].httpGet.path = '/health' }
Assert-Refused 'duplicate probe' { param($a) $p = $a.Revisions.value[0].properties.template.containers[0].probes; $p[0] = $p[1] }
Assert-Refused 'missing probe' { param($a) $c = $a.App.properties.template.containers[0]; $c.probes = $c.probes[0..1] }
Assert-Refused 'malformed probe list' { param($a) $a.App.properties.template.containers[0].probes = 'Startup' }
Assert-Refused 'transport drift' { param($a) $a.App.properties.configuration.ingress.transport = 'Http2' }
Assert-Refused 'non-ordinal HTTP' { param($a) $a.App.properties.configuration.ingress.transport = "Ht`u{ad}tp" }
Assert-Refused 'false max scale' { param($a) $a.Revisions.value[0].properties.runningState = 'RunningAtMaxScale' }
Assert-Refused 'replica limit drift' { param($a) $a.Revisions.value[0].properties.template.scale.maxReplicas = 3 }
Assert-Refused 'ingress change' { param($a) $a.App.properties.configuration.ingress.targetPort = 9999 }
Assert-Refused 'role change' { param($a) $a.App.tags.vliteHaRole = 'writer' }
Assert-Refused 'launch change' { param($a) $a.App.properties.template.containers[0].args[0] = 'writer' }
Assert-Refused 'omitted policy requirement' { param($a) $a.App.properties.template.containers[0].args = @('gateway', '--config', '/run/vlite/gateway.json') }
Assert-Refused 'revision lost policy requirement' { param($a) $a.Revisions.value[0].properties.template.containers[0].args = @('gateway', '--config', '/run/vlite/gateway.json') }
Assert-Refused 'policy default' {
    param($a)
    $s = @($a.Render.properties.configuration.secrets | Where-Object name -CEQ 'gateway-config-g1')[0]
    $doc = ConvertFrom-Json -AsHashtable $s.value
    $doc.Remove('read_policy'); $s.value = ConvertTo-Json -Compress -Depth 20 $doc
}
Assert-Refused 'duplicate config keys' {
    param($a)
    $s = @($a.Render.properties.configuration.secrets | Where-Object name -CEQ 'gateway-config-g1')[0]
    $s.value = $s.value.Insert(1, '"read_policy":"default",')
}
Assert-Refused 'wrong expected FQDN' { param($a) $a.ExpectedFqdn = 'other.example.invalid' }
Assert-Refused 'wrong environment' { param($a) $a.App.properties.managedEnvironmentId += 'x' }
Assert-Refused 'partial fixture tags' { param($a) $a.App.tags.vliteHaFixture = 'standalone-aca' }
Assert-Refused 'contradictory fixture qualification' {
    param($a)
    foreach ($tags in $a.Render.tags, $a.App.tags) {
        $tags.vliteHaFixture = 'standalone-aca'
        $tags.vliteHaQualification = 'other'
    }
}
Assert-Refused 'unknown pagination' { param($a) $a.Revisions.nextLink = 'next' }
Assert-Refused 'malformed bool' { param($a) $a.Revisions.value[0].properties.active = 'true' }
Assert-Refused 'malformed replica list' { param($a) $a.ReplicaInventories[0].inventory.value = 'not-an-array' }
Assert-Refused 'malformed attestation' { param($a) $a.ConfigurationAttested = 'true' }
Assert-Refused 'non-ordinal revision' { param($a) $a.ExpectedRevision = $a.ExpectedRevision.ToUpperInvariant() }
Assert-Refused 'non-ordinal FQDN' { param($a) $a.App.properties.configuration.ingress.fqdn = $a.ExpectedFqdn.ToUpperInvariant() }
Assert-Refused 'non-ordinal command' { param($a) $a.App.properties.template.containers[0].args[0] = 'GATEWAY' }
Assert-Refused 'non-ordinal role' { param($a) $a.App.tags.vliteHaRole = 'GATEWAY' }
Assert-Refused 'non-ordinal replica role' { param($a) $a.ReplicaInventories[0].inventory.value[0].properties.containers[0].name = "vli`u{200d}te" }
Assert-Refused 'non-ordinal replica inventory' { param($a) $a.ReplicaInventories[0].revisionName += "`u{ad}" }
Assert-Refused 'non-ordinal revision id' { param($a) $a.Revisions.value[0].id += "`u{200d}" }
Assert-Refused 'non-ordinal replica state' { param($a) $a.ReplicaInventories[0].inventory.value[0].properties.runningState = "Running`u{ad}" }
Assert-Refused 'unknown secret name' { param($a) $a.App.properties.configuration.secrets[0].name += 'x' }
Assert-Refused 'unhealthy revision' { param($a) $a.Revisions.value[0].properties.healthState = 'Degraded' }
Assert-Refused 'one replica' { param($a) $a.Revisions.value[0].properties.replicas = 1; $a.ReplicaInventories[0].inventory.value = @($a.ReplicaInventories[0].inventory.value[0]) }

# Init containers stay refused for the gateway in every mode.
Assert-Refused 'gateway init container' { param($a) $a.Revisions.value[0].properties.template.initContainers = @(@{ name = 'seed-install'; image = $a.ExpectedImage }) }
Assert-Refused 'gateway replica init' { param($a) $a.ReplicaInventories[0].inventory.value[0].properties.initContainers = @(@{ name = 'seed-install' }) }

# Optional session binding of an installed gateway: exactly the two fixture tags and one
# canonical vlite-session tag equal to the independently supplied -ExpectedSessionId.
$session = '0f8fad5b-d9cb-469f-a165-70867728950e'
$otherSession = 'c56a4180-65aa-42ec-a945-5fd21dec0538'
$script:sessionRecording = Copy-Recording $recording
foreach ($m in $sessionRecording.Render, $sessionRecording.App) { Set-VLiteStandaloneFixtureTags $m; $m.tags['vlite-session'] = $session }
$sessionRecording.ExpectedSessionId = $session
$bound = Test-VLiteHaStandaloneGatewayInventory @sessionRecording
Assert ($bound.status -ceq 'PartialConfigurationUnverified' -and $bound.sessionTagBound -is [bool] -and $bound.sessionTagBound -and
    -not $bound.qualified -and -not $bound.fleetFallbackCounterProven) 'A session binding must not imply attestation or qualification.'
Assert (-not $partial.Contains('sessionTagBound')) 'Do not report a session binding without the explicit session.'
$boundObjects = @{} + $sessionRecording
foreach ($name in 'App', 'Revisions', 'ReplicaInventories', 'Render') {
    $boundObjects[$name] = ConvertFrom-Json -InputObject (ConvertTo-Json -InputObject $sessionRecording[$name] -Depth 100) -NoEnumerate
}
Assert ((Test-VLiteHaStandaloneGatewayInventory @boundObjects).sessionTagBound) 'Session-bound object input must validate.'
$boundAttested = Test-VLiteHaStandaloneGatewayInventory @sessionRecording -ConfigurationAttested $true
Assert ($boundAttested.status -ceq 'InventoryValidatedConfigurationAttested' -and $boundAttested.sessionTagBound) 'Attestation and session binding are independent.'
Assert-Refused 'session tag without explicit session' { param($a) $a.Remove('ExpectedSessionId') } $sessionRecording
Assert-Refused 'explicit session on untagged recording' { param($a) $a.ExpectedSessionId = $session }
Assert-Refused 'session tag on base recording' { param($a) $a.App.tags['vlite-session'] = $session }
Assert-Refused 'session tag on base render and app' { param($a) foreach ($m in $a.Render, $a.App) { $m.tags['vlite-session'] = $session } }
Assert-Refused 'explicit session on fixture without session tag' { param($a) foreach ($m in $a.Render, $a.App) { $m.tags.Remove('vlite-session') } } $sessionRecording
Assert-Refused 'session without fixture tags' { param($a) foreach ($m in $a.Render, $a.App) { $m.tags.Remove('vliteHaFixture'); $m.tags.Remove('vliteHaQualification') } } $sessionRecording
Assert-Refused 'session without one fixture tag' { param($a) foreach ($m in $a.Render, $a.App) { $m.tags.Remove('vliteHaQualification') } } $sessionRecording
Assert-Refused 'other expected session' { param($a) $a.ExpectedSessionId = $otherSession } $sessionRecording
Assert-Refused 'consistent other session tag' { param($a) foreach ($m in $a.Render, $a.App) { $m.tags['vlite-session'] = $otherSession } } $sessionRecording
Assert-Refused 'app session drift' { param($a) $a.App.tags['vlite-session'] = $otherSession } $sessionRecording
Assert-Refused 'render session drift' { param($a) $a.Render.tags['vlite-session'] = $otherSession } $sessionRecording
Assert-Refused 'session tag key case' { param($a) foreach ($m in $a.Render, $a.App) { $m.tags.Remove('vlite-session'); $m.tags['VLITE-SESSION'] = $session } } $sessionRecording
Assert-Refused 'extra tag' { param($a) foreach ($m in $a.Render, $a.App) { $m.tags.owner = 'synthetic' } } $sessionRecording
Assert-Refused 'app extra tag' { param($a) $a.App.tags.owner = 'synthetic' } $sessionRecording
Assert-Refused 'session role tag' { param($a) $a.App.tags.vliteHaRole = 'writer' } $sessionRecording
Assert-Refused 'session init container' { param($a) $a.App.properties.template.initContainers = @(@{ name = 'seed-install'; image = $a.ExpectedImage }) } $sessionRecording
foreach ($bad in @($null, '', $session.ToUpperInvariant(), "{$session}", $session.Replace('-', ''), "$session`n", " $session",
        $session.Substring(1), @($session), [guid]$session, 7)) {
    Assert-Refused 'malformed expected session' { param($a) $a.ExpectedSessionId = $bad } $sessionRecording
}
foreach ($bad in @($session.ToUpperInvariant(), "$session`n", $session.Replace('-', ''))) {
    Assert-Refused 'malformed session tag' { param($a) foreach ($m in $a.Render, $a.App) { $m.tags['vlite-session'] = $bad }; $a.ExpectedSessionId = $bad } $sessionRecording
}

# Tag entries named Keys or Count never hide an added tag, in hashtable or PSCustomObject form,
# for the base render, prepare.ps1's fixture tags, and the session binding.
function Assert-RefusedForms([string]$Label, [scriptblock]$Change, $Source) {
    Assert-Refused $Label $Change $Source
    $a = Copy-Recording $Source
    & $Change $a
    foreach ($name in 'App', 'Revisions', 'ReplicaInventories', 'Render') {
        $a[$name] = ConvertFrom-Json -InputObject (ConvertTo-Json -InputObject $a[$name] -Depth 100) -NoEnumerate
    }
    $errorText = $null
    try { Test-VLiteHaStandaloneGatewayInventory @a | Out-Null } catch { $errorText = $_.Exception.Message }
    Assert ($errorText -ceq 'gateway_inventory_refused: invalid, incomplete, or contradictory evidence; details withheld.') "Expected safe object refusal: $Label"
}
$script:fixtureRecording = Copy-Recording $recording
foreach ($m in $fixtureRecording.Render, $fixtureRecording.App) { Set-VLiteStandaloneFixtureTags $m }
$fixture = Test-VLiteHaStandaloneGatewayInventory @fixtureRecording
Assert ($fixture.status -ceq 'PartialConfigurationUnverified' -and -not $fixture.Contains('sessionTagBound')) 'The fixture-tagged gateway must validate.'
$shadows = [ordered]@{
    'Keys' = { param($d) $names = @($d.PSBase.Keys); $d['owner'] = 'synthetic'; $d['Keys'] = $names }
    'Count' = { param($d) $n = $d.PSBase.Count; $d['owner'] = 'synthetic'; $d['Count'] = $n }
    'Keys and Count' = { param($d) $names = @($d.PSBase.Keys); $n = $d.PSBase.Count; $d['owner'] = 'synthetic'; $d['Keys'] = $names; $d['Count'] = $n }
}
foreach ($shadow in $shadows.PSBase.Keys) {
    $hide = $shadows[$shadow]
    Assert-RefusedForms "base render tags hidden by $shadow" { param($a) & $hide $a.Render.tags } $recording
    Assert-RefusedForms "base tags hidden by $shadow" { param($a) & $hide $a.Render.tags; & $hide $a.App.tags } $recording
    Assert-RefusedForms "fixture render tags hidden by $shadow" { param($a) & $hide $a.Render.tags } $fixtureRecording
    Assert-RefusedForms "fixture app tags hidden by $shadow" { param($a) & $hide $a.App.tags } $fixtureRecording
    Assert-RefusedForms "fixture tags hidden by $shadow" { param($a) & $hide $a.Render.tags; & $hide $a.App.tags } $fixtureRecording
    Assert-RefusedForms "session render tags hidden by $shadow" { param($a) & $hide $a.Render.tags } $sessionRecording
    Assert-RefusedForms "session app tags hidden by $shadow" { param($a) & $hide $a.App.tags } $sessionRecording
    Assert-RefusedForms "session tags hidden by $shadow" { param($a) & $hide $a.Render.tags; & $hide $a.App.tags } $sessionRecording
}
Assert-Refused 'base tags PSBase entry' { param($a) $a.Render.tags['PSBase'] = @{ Count = $a.Render.tags.PSBase.Count } }
Assert-Refused 'session generic dictionary tags hidden by Keys and Count' {
    param($a)
    $d = [Collections.Generic.Dictionary[string, object]]::new([StringComparer]::Ordinal)
    foreach ($k in $a.App.tags.PSBase.Keys) { $d[$k] = $a.App.tags[$k] }
    & $shadows['Keys and Count'] $d
    $a.App.tags = $d
} $sessionRecording
Assert-Refused 'session wrapped tags hidden by Keys and Count' { param($a) & $shadows['Keys and Count'] $a.App.tags; $a.App.tags = [psobject]$a.App.tags } $sessionRecording
# A render secret named Count cannot pass as the builder's secret count.
foreach ($n in 0..6) {
    Assert-Refused "secret named Count ($n)" {
        param($a)
        $a.Render.properties.configuration.secrets += @{ name = 'Count'; value = "$n" }
        $a.App.properties.configuration.secrets += @{ name = 'Count' }
    }
}

# Main resources bind in each template on its own: exactly as rendered, or with only ACA's
# documented ephemeralStorage default for the rendered cpu added (0.25 vCPU: 1Gi). Live
# readback reports that default on the app and not on the active revision.
$gatewayTemplates = [ordered]@{
    app = { param($a) $a.App.properties.template }
    revision = { param($a) $a.Revisions.value[0].properties.template }
    both = { param($a) $a.App.properties.template; $a.Revisions.value[0].properties.template }
}
function Assert-Accepted([string]$Label, [scriptblock]$Change, $Source) {
    $a = Copy-Recording $Source
    & $Change $a
    Assert ((Test-VLiteHaStandaloneGatewayInventory @a).status -ceq 'PartialConfigurationUnverified') "Expected acceptance: $Label"
    foreach ($name in 'App', 'Revisions', 'ReplicaInventories', 'Render') {
        $a[$name] = ConvertFrom-Json -InputObject (ConvertTo-Json -InputObject $a[$name] -Depth 100) -NoEnumerate
    }
    Assert ((Test-VLiteHaStandaloneGatewayInventory @a).status -ceq 'PartialConfigurationUnverified') "Expected object acceptance: $Label"
}
Assert-Accepted 'live app ephemeral default' { param($a) $a.App.properties.template.containers[0].resources.ephemeralStorage = '1Gi' } $provider
foreach ($where in $gatewayTemplates.Keys) {
    $select = $gatewayTemplates[$where]
    Assert-Accepted "ephemeral default ($where)" { param($a) foreach ($t in & $select $a) { $t.containers[0].resources.ephemeralStorage = '1Gi' } } $recording
}
$gatewayResourceDrifts = [ordered]@{
    'resources missing' = { param($t) $t.containers[0].Remove('resources') }
    'resources null' = { param($t) $t.containers[0].resources = $null }
    'resources empty' = { param($t) $t.containers[0].resources = @{} }
    'resources list' = { param($t) $t.containers[0].resources = @($t.containers[0].resources) }
    'resources key case' = { param($t) $c = $t.containers[0]; $r = $c.resources; $c.Remove('resources'); $c['Resources'] = $r }
    'cpu' = { param($t) $t.containers[0].resources.cpu = 0.5 }
    'cpu with its default' = { param($t) $r = $t.containers[0].resources; $r.cpu = 0.5; $r.ephemeralStorage = '2Gi' }
    'cpu text' = { param($t) $t.containers[0].resources.cpu = '0.25' }
    'cpu missing' = { param($t) $t.containers[0].resources.Remove('cpu') }
    'cpu key case' = { param($t) $r = $t.containers[0].resources; $r.Remove('cpu'); $r['CPU'] = 0.25 }
    'memory' = { param($t) $t.containers[0].resources.memory = '1Gi' }
    'memory text case' = { param($t) $t.containers[0].resources.memory = '0.5gi' }
    'memory missing with default' = { param($t) $r = $t.containers[0].resources; $r.Remove('memory'); $r.ephemeralStorage = '1Gi' }
    'ephemeral size' = { param($t) $t.containers[0].resources.ephemeralStorage = '2Gi' }
    'ephemeral text case' = { param($t) $t.containers[0].resources.ephemeralStorage = '1gi' }
    'ephemeral spacing' = { param($t) $t.containers[0].resources.ephemeralStorage = '1Gi ' }
    'ephemeral empty' = { param($t) $t.containers[0].resources.ephemeralStorage = '' }
    'ephemeral number' = { param($t) $t.containers[0].resources.ephemeralStorage = 1 }
    'ephemeral null' = { param($t) $t.containers[0].resources.ephemeralStorage = $null }
    'ephemeral list' = { param($t) $t.containers[0].resources.ephemeralStorage = @('1Gi') }
    'ephemeral key case' = { param($t) $t.containers[0].resources['EphemeralStorage'] = '1Gi' }
    'ephemeral only' = { param($t) $t.containers[0].resources = @{ ephemeralStorage = '1Gi' } }
    'extra resource' = { param($t) $t.containers[0].resources.gpu = 0 }
    'extra resource with default' = { param($t) $r = $t.containers[0].resources; $r.ephemeralStorage = '1Gi'; $r.gpu = 0 }
}
# Scale binds whole in each template: the replica limits, exactly the rendered HTTP rule with its
# name and concurrentRequests threshold, and no other field.
$gatewayScaleDrifts = [ordered]@{
    'scale threshold' = { param($t) $t.scale.rules[0].http.metadata.concurrentRequests = '6' }
    'scale threshold number' = { param($t) $t.scale.rules[0].http.metadata.concurrentRequests = 5 }
    'scale threshold spacing' = { param($t) $t.scale.rules[0].http.metadata.concurrentRequests = ' 5' }
    'scale threshold missing' = { param($t) $t.scale.rules[0].http.metadata.Remove('concurrentRequests') }
    'scale threshold key case' = { param($t) $m = $t.scale.rules[0].http.metadata; $m.Remove('concurrentRequests'); $m['ConcurrentRequests'] = '5' }
    'scale metadata field' = { param($t) $t.scale.rules[0].http.metadata.owner = '5' }
    'scale metadata null' = { param($t) $t.scale.rules[0].http.metadata = $null }
    'scale rule name' = { param($t) $t.scale.rules[0].name = 'gateway-http-2' }
    'scale rule name case' = { param($t) $t.scale.rules[0].name = 'Gateway-http' }
    'scale rule type' = { param($t) $r = $t.scale.rules[0]; $r.tcp = $r.http; $r.Remove('http') }
    'scale rule second type' = { param($t) $r = $t.scale.rules[0]; $r.tcp = Copy-Recording $r.http }
    'scale rule auth' = { param($t) $t.scale.rules[0].http.auth = @() }
    'scale extra rule' = { param($t) $r = Copy-Recording $t.scale.rules[0]; $r.name = 'gateway-http-2'; $t.scale.rules += $r }
    'scale duplicate rule' = { param($t) $t.scale.rules = @($t.scale.rules[0], $t.scale.rules[0]) }
    'scale rules missing' = { param($t) $t.scale.Remove('rules') }
    'scale rules null' = { param($t) $t.scale.rules = $null }
    'scale rules empty' = { param($t) $t.scale.rules = @() }
    'scale rules scalar' = { param($t) $t.scale.rules = $t.scale.rules[0] }
    'scale rules key case' = { param($t) $r = $t.scale.rules; $t.scale.Remove('rules'); $t.scale['Rules'] = $r }
    'scale cooldown' = { param($t) $t.scale.cooldownPeriod = 300 }
    'scale polling' = { param($t) $t.scale.pollingInterval = 30 }
    'scale null field' = { param($t) $t.scale.pollingInterval = $null }
    'scale minimum' = { param($t) $t.scale.minReplicas = 1 }
    'scale minimum text' = { param($t) $t.scale.minReplicas = '2' }
    'scale null' = { param($t) $t.scale = $null }
    'scale missing' = { param($t) $t.Remove('scale') }
    'scale key case' = { param($t) $s = $t.scale; $t.Remove('scale'); $t['Scale'] = $s }
}
foreach ($where in $gatewayTemplates.Keys) {
    $select = $gatewayTemplates[$where]
    foreach ($drifts in $gatewayResourceDrifts, $gatewayScaleDrifts) {
        foreach ($label in $drifts.Keys) {
            $drift = $drifts[$label]
            Assert-RefusedForms "$label ($where)" { param($a) foreach ($t in & $select $a) { & $drift $t } } $recording
        }
    }
}
Assert-Refused 'render ephemeral default' { param($a) $a.Render.properties.template.containers[0].resources.ephemeralStorage = '1Gi' }
Assert-Refused 'render scale threshold' { param($a) $a.Render.properties.template.scale.rules[0].http.metadata.concurrentRequests = '6' }
Assert-Refused 'render and templates scale threshold' {
    param($a)
    foreach ($t in $a.Render.properties.template, $a.App.properties.template, $a.Revisions.value[0].properties.template) {
        $t.scale.rules[0].http.metadata.concurrentRequests = '6'
    }
}
# Entries named Keys or Count never hide an added resource or scale field.
$gatewayShadowTargets = [ordered]@{
    'main resources' = { param($t) $t.containers[0].resources }
    'scale' = { param($t) $t.scale }
    'scale rule' = { param($t) $t.scale.rules[0] }
    'scale rule metadata' = { param($t) $t.scale.rules[0].http.metadata }
}
foreach ($shadow in $shadows.PSBase.Keys) {
    $hide = $shadows[$shadow]
    foreach ($target in $gatewayShadowTargets.Keys) {
        $pick = $gatewayShadowTargets[$target]
        foreach ($where in $gatewayTemplates.Keys) {
            $select = $gatewayTemplates[$where]
            Assert-RefusedForms "$target hidden by $shadow ($where)" { param($a) foreach ($t in & $select $a) { & $hide (& $pick $t) } } $recording
        }
    }
}
# Direct PowerShell inputs, with no JSON round trip after the change: an enumerable other than a
# string, dictionary, PSCustomObject or list is refused, not unrolled, so a one-item Queue or
# HashSet cannot stand in for its item. Supported shapes still bind.
$gatewayEnumerableDrifts = [ordered]@{
    'memory queue' = { param($t) $q = [Collections.Generic.Queue[string]]::new(); $q.Enqueue('0.5Gi'); $t.containers[0].resources.memory = $q }
    'memory set' = { param($t) $t.containers[0].resources.memory = [Collections.Generic.HashSet[string]]::new([string[]]@('0.5Gi')) }
    'cpu queue' = { param($t) $q = [Collections.Generic.Queue[object]]::new(); $q.Enqueue(0.25); $t.containers[0].resources.cpu = $q }
    'resources queue' = { param($t) $q = [Collections.Generic.Queue[object]]::new(); $q.Enqueue($t.containers[0].resources); $t.containers[0].resources = $q }
    'threshold queue' = { param($t) $q = [Collections.Generic.Queue[string]]::new(); $q.Enqueue('5'); $t.scale.rules[0].http.metadata.concurrentRequests = $q }
    'rules queue' = { param($t) $t.scale.rules = [Collections.Generic.Queue[object]]::new([object[]]$t.scale.rules) }
    'null rules queue' = { param($t) $q = [Collections.Generic.Queue[object]]::new(); $q.Enqueue($null); $t.scale.rules = $q }
    'scale queue' = { param($t) $q = [Collections.Generic.Queue[object]]::new(); $q.Enqueue($t.scale); $t.scale = $q }
}
$gatewaySupportedShapes = [ordered]@{
    'rules list' = { param($t) $t.scale.rules = [Collections.Generic.List[object]]::new([object[]]$t.scale.rules) }
    'rule metadata object' = { param($t) $t.scale.rules[0].http.metadata = [pscustomobject]@{ concurrentRequests = '5' } }
    'resources object' = { param($t) $r = $t.containers[0].resources; $t.containers[0].resources = [pscustomobject]@{ cpu = $r.cpu; memory = $r.memory } }
    'resources dictionary' = {
        param($t) $d = [Collections.Generic.Dictionary[string, object]]::new()
        foreach ($k in 'cpu', 'memory') { $d[$k] = $t.containers[0].resources[$k] }
        $t.containers[0].resources = $d
    }
}
foreach ($where in $gatewayTemplates.Keys) {
    $select = $gatewayTemplates[$where]
    foreach ($label in $gatewayEnumerableDrifts.Keys) {
        $drift = $gatewayEnumerableDrifts[$label]
        Assert-Refused "direct $label ($where)" { param($a) foreach ($t in & $select $a) { & $drift $t } } $recording
    }
    foreach ($label in $gatewaySupportedShapes.Keys) {
        $drift = $gatewaySupportedShapes[$label]
        Assert-Accepted "direct $label ($where)" { param($a) foreach ($t in & $select $a) { & $drift $t } } $recording
    }
}

'standalone gateway inventory: synthetic offline tests passed'
