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

'standalone gateway inventory: synthetic offline tests passed'
