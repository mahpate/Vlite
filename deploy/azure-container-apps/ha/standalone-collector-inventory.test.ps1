#Requires -Version 7.4
$ErrorActionPreference = 'Stop'
$fixture = Join-Path $PSScriptRoot 'standalone-fixture'
. (Join-Path $fixture 'gateway-snapshot.ps1')
. (Join-Path $fixture 'collector-inventory.ps1')

function Assert($Condition, $Label) { if (-not $Condition) { throw "Collector test failed: $Label" } }
function Copy-Document($Value) {
    return ,(ConvertFrom-Json -AsHashtable -InputObject (ConvertTo-Json -InputObject $Value -Depth 30))
}
function Digest([byte[]]$Bytes) {
    [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($Bytes)).ToLowerInvariant()
}

$subscription = '11111111-2222-3333-4444-555555555555'
$group = "/subscriptions/$subscription/resourceGroups/synthetic-group"
$inputs = @{
    DeploymentId = 'ha-si-test'
    Location = 'synthetic-region'
    EnvironmentId = "$group/providers/Microsoft.App/managedEnvironments/synthetic-env"
    Image = 'synthetic.azurecr.io/vlite/fixture@sha256:' + ('a' * 64)
    RegistryIdentityId = "$group/providers/Microsoft.ManagedIdentity/userAssignedIdentities/synthetic-acr"
    PlanJson = "{`r`n  `"run`": `"$('1' * 32)`"`r`n}`n"
    ReaderToken = "vlk_$('a' * 12)_$('b' * 43)"
}
$rendered = @(New-VLiteHaCollectorApp @inputs)
Assert ($rendered.Count -eq 1 -and $rendered[0] -is [Collections.IDictionary]) 'one manifest'
$expected = $rendered[0]
$name = 'ha-si-test-collector'
$revisionName = "$name--collector"
$replicaName = "$revisionName-abc-123"
$appId = "$group/providers/Microsoft.App/containerApps/$name"
$revisionId = "$appId/revisions/$revisionName"
$containerId = 'containerd://' + ('c' * 64)
$createdTime = '2026-12-10T00:00:00.1234567Z'
$p = $expected.properties
$t = $p.template
$c = $t.containers[0]
$secrets = $p.configuration.secrets
$controller = [IO.File]::ReadAllBytes((Join-Path $fixture 'collect.py'))
Assert ($expected.name -ceq $name -and $expected.tags.vliteHaRole -ceq 'collector' -and
    $expected.tags.vliteHaProduction -ceq 'false' -and
    $p.managedEnvironmentId -ceq $inputs.EnvironmentId -and $null -eq $p.configuration.ingress -and
    $p.configuration.activeRevisionsMode -ceq 'Single' -and $t.scale.minReplicas -eq 1 -and
    $t.scale.maxReplicas -eq 1 -and $t.containers.Count -eq 1 -and -not $t.initContainers) 'isolated singleton'
Assert ($expected.identity.type -ceq 'UserAssigned' -and
    @($expected.identity.userAssignedIdentities.Keys)[0] -ceq $inputs.RegistryIdentityId -and
    $p.configuration.registries[0].identity -ceq $inputs.RegistryIdentityId -and
    $p.configuration.registries[0].server -ceq 'synthetic.azurecr.io' -and $c.image -ceq $inputs.Image) 'image and identity'
Assert ($c.name -ceq 'collector' -and ($c.command -join '|') -ceq
    '/usr/bin/python3|-I|-B|/run/vlite-collector/collect.py' -and -not $c.args) 'direct command without operator arguments'
Assert ($t.volumes.Count -eq 4 -and $t.volumes[0].storageType -ceq 'Secret' -and
    ($t.volumes[0].secrets.path -join '|') -ceq 'collect.py|plan.json|reader.token' -and
    ($t.volumes[1..3].storageName -join '|') -ceq 'ha-si-test-obs|ha-si-test-collector|ha-si-test-evidence' -and
    ($c.volumeMounts.mountPath -join '|') -ceq '/run/vlite-collector|/measurement/cutover|/measurement/starts|/independent') 'exact projections and mounts'
$values = @{}
foreach ($s in $secrets) { $values[$s.name] = $s.value }
$projected = @($t.volumes[0].secrets | ForEach-Object { $values[$_.secretRef] })
Assert ((Digest ([Text.Encoding]::UTF8.GetBytes($projected[0]))) -ceq (Digest $controller) -and
    $projected[1] -ceq $inputs.PlanJson -and $projected[2] -ceq $inputs.ReaderToken) 'exact projected bytes'
$pins = @{}
foreach ($e in $c.env) { $pins[$e.name] = $e.value }
Assert ($pins.Count -eq 2 -and $pins.VLITE_COLLECTOR_SHA256 -ceq (Digest $controller) -and
    $pins.VLITE_COLLECTOR_PLAN_SHA256 -ceq (Digest ([Text.Encoding]::UTF8.GetBytes($inputs.PlanJson)))) 'exact digest pins'

$app = Copy-Document $expected
$app.id = $appId
$app.type = 'Microsoft.App/containerApps'
$app.properties.provisioningState = 'Succeeded'
$app.properties.latestRevisionName = $revisionName
$app.properties.latestReadyRevisionName = $revisionName
$app.properties.configuration.secrets = @($secrets | ForEach-Object { @{ name = $_.name } })
$revision = @{ id = $revisionId; name = $revisionName; properties = @{
    active = $true; replicas = 1; healthState = 'Healthy'; runningState = 'RunningAtMaxScale'
    provisioningState = 'Provisioned'; template = Copy-Document $t
} }
$replica = @{ name = $replicaName; id = "$revisionId/replicas/$replicaName"; properties = @{
    createdTime = $createdTime; runningState = 'Running'; containers = @(@{
        name = 'collector'; containerId = $containerId; runningState = 'Running'; ready = $true; started = $true; restartCount = 0
    })
} }
$get = {
    param($url)
    $base = "https://management.azure.com$appId"
    switch -CaseSensitive ($url) {
        "$base`?api-version=2024-03-01" { $app }
        "$base/revisions?api-version=2024-03-01" { @{ value = @($revision) } }
        "$base/revisions/$revisionName/replicas?api-version=2024-03-01" { @{ value = @($replica) } }
        default { throw 'Unexpected fake ARM URL.' }
    }
}
$snapshot = Get-VLiteHaStandaloneGatewaySnapshot -SubscriptionId $subscription -ResourceGroup 'synthetic-group' -GatewayName $name -Get $get
$result = @(Test-VLiteHaCollectorInventory -ExpectedApp $expected -Snapshot $snapshot *>&1)
Assert ($result.Count -eq 1 -and $result[0] -is [Collections.IDictionary] -and $result[0].Count -eq 6 -and
    $result[0].app -ceq $name -and $result[0].revision -ceq $revisionName -and $result[0].replica -ceq $replicaName -and
    $result[0].containerId -ceq $containerId -and $result[0].createdTime -ceq $createdTime -and
    $result[0].qualified -is [bool] -and -not $result[0].qualified) 'value-free singleton output'

function Copy-Snapshot {
    $copy = Copy-Document $snapshot
    # ConvertFrom-Json can coerce ISO timestamps on recent pwsh versions.
    $copy.ReplicaInventories[0].inventory.value[0].properties.createdTime = $createdTime
    return $copy
}

$provider = Copy-Snapshot
$providerApp = $provider.App.properties
$providerApp.Remove('managedEnvironmentId')
$providerApp.environmentId = $inputs.EnvironmentId
$providerApp.runningStatus = 'Running'
$providerApp.configuration.ingress = $null
$providerApp.configuration.maxInactiveRevisions = 100
$providerApp.configuration.secrets = @($providerApp.configuration.secrets[2, 0, 1])
$provider.App.identity.userAssignedIdentities[$inputs.RegistryIdentityId].clientId = $subscription
foreach ($template in @($providerApp.template, $provider.Revisions.value[0].properties.template)) {
    $template.initContainers = @()
    $template.scale.rules = $null
    $template.containers[0].resources.ephemeralStorage = '1Gi'
}
$providerResult = Test-VLiteHaCollectorInventory -ExpectedApp $expected -Snapshot $provider
Assert ($providerResult.replica -ceq $replicaName -and $providerApp.configuration.Contains('ingress') -and
    $providerApp.template.Contains('initContainers')) 'benign ARM readback defaults without input mutation'

function Assert-Refused($Label, [scriptblock]$Change) {
    $e = Copy-Document $expected
    $s = Copy-Snapshot
    & $Change $e $s
    $errorText = $null
    try { Test-VLiteHaCollectorInventory -ExpectedApp $e -Snapshot $s | Out-Null } catch { $errorText = $_.Exception.Message }
    Assert ($errorText -ceq 'collector_inventory_refused: invalid, incomplete, or contradictory evidence; details withheld.') $Label
}
Assert-Refused 'ingress even if internal' { param($e, $s) $s.App.properties.configuration.ingress = @{ external = $false } }
Assert-Refused 'ordinal tag key' { param($e, $s) $s.App.tags.Remove('vliteHaRole'); $s.App.tags['vliteharole'] = 'collector' }
Assert-Refused 'environment array' { param($e, $s) $s.App.properties.managedEnvironmentId = @($inputs.EnvironmentId) }
Assert-Refused 'contradictory environment alias' { param($e, $s) $s.App.properties.environmentId = "$($inputs.EnvironmentId)-other" }
Assert-Refused 'stopped app' { param($e, $s) $s.App.properties.runningStatus = 'Stopped' }
Assert-Refused 'app id case drift' { param($e, $s) $s.App.id = $appId.ToUpperInvariant() }
Assert-Refused 'second assignment' { param($e, $s) $s.App.identity.userAssignedIdentities['other'] = @{} }
Assert-Refused 'registry credential' { param($e, $s) $s.App.properties.configuration.registries[0].passwordSecretRef = 'other' }
Assert-Refused 'secret names cannot carry values' { param($e, $s) $s.App.properties.configuration.secrets[0].value = $inputs.ReaderToken }
Assert-Refused 'plan bytes drift' { param($e, $s) $e.properties.configuration.secrets[1].value += ' ' }
Assert-Refused 'app template sidecar' { param($e, $s) $s.App.properties.template.containers += @{ name = 'extra' } }
Assert-Refused 'both templates agree on invalid scale' {
    param($e, $s)
    foreach ($t in @($e.properties.template, $s.App.properties.template, $s.Revisions.value[0].properties.template)) {
        $t.scale.minReplicas = 0
    }
}
Assert-Refused 'app template digest case' { param($e, $s) $s.App.properties.template.containers[0].env[0].value = 'A' * 64 }
Assert-Refused 'revision command drift' { param($e, $s) $s.Revisions.value[0].properties.template.containers[0].command[1] = '-i' }
Assert-Refused 'revision projection path drift' { param($e, $s) $s.Revisions.value[0].properties.template.volumes[0].secrets[0].path = 'Collect.py' }
Assert-Refused 'revision unexpected mount' { param($e, $s) $s.Revisions.value[0].properties.template.containers[0].volumeMounts[0].subPath = 'other' }
Assert-Refused 'revision malformed init' { param($e, $s) $s.Revisions.value[0].properties.template.initContainers = @($null) }
Assert-Refused 'revision unhealthy' { param($e, $s) $s.Revisions.value[0].properties.healthState = 'Unhealthy' }
Assert-Refused 'another revision' { param($e, $s) $s.Revisions.value += @{ name = "$name--other"; properties = @{ active = $false; replicas = 0 } } }
Assert-Refused 'revision page' { param($e, $s) $s.Revisions.nextLink = 'next' }
Assert-Refused 'replica page' { param($e, $s) $s.ReplicaInventories[0].inventory.nextLink = @('') }
Assert-Refused 'replica scalar' { param($e, $s) $s.ReplicaInventories[0].inventory.value = $s.ReplicaInventories[0].inventory.value[0] }
Assert-Refused 'replica multidimensional singleton' {
    param($e, $s)
    $array = [object[,]]::new(1, 1)
    $array[0, 0] = $s.ReplicaInventories[0].inventory.value[0]
    $s.ReplicaInventories[0].inventory.value = $array
}
Assert-Refused 'replica malformed container' { param($e, $s) $s.ReplicaInventories[0].inventory.value[0].properties.containers = ,$s.ReplicaInventories[0].inventory.value[0].properties.containers }
Assert-Refused 'not started' { param($e, $s) $s.ReplicaInventories[0].inventory.value[0].properties.containers[0].started = $false }
Assert-Refused 'not ready' { param($e, $s) $s.ReplicaInventories[0].inventory.value[0].properties.containers[0].ready = @( $true ) }
Assert-Refused 'restart' { param($e, $s) $s.ReplicaInventories[0].inventory.value[0].properties.containers[0].restartCount = 1 }
Assert-Refused 'restart type' { param($e, $s) $s.ReplicaInventories[0].inventory.value[0].properties.containers[0].restartCount = '0' }
Assert-Refused 'container id missing' { param($e, $s) $s.ReplicaInventories[0].inventory.value[0].properties.containers[0].Remove('containerId') }
Assert-Refused 'created time array' { param($e, $s) $s.ReplicaInventories[0].inventory.value[0].properties.createdTime = @($createdTime) }

foreach ($bad in @(
    @{ Image = 'synthetic.azurecr.io/vlite:latest' },
    @{ RegistryIdentityId = 'system' },
    @{ ReaderToken = "$($inputs.ReaderToken)`n" },
    @{ DeploymentId = @($inputs.DeploymentId) }
)) {
    $invalid = $inputs.Clone()
    foreach ($key in $bad.Keys) { $invalid[$key] = $bad[$key] }
    $errorText = $null
    try { New-VLiteHaCollectorApp @invalid | Out-Null } catch { $errorText = $_.Exception.Message }
    Assert ($errorText -ceq 'collector_render_refused: invalid synthetic collector inputs; details withheld.') 'unsafe render input'
}
'standalone collector inventory tests passed'
