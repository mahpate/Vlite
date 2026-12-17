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
$run = '1' * 32
$plan = @{
    run = $run; lineage = 'a' * 16; domain = 'fixture.synthetic.azurecontainerapps.io'
    pins = @{ writer = @{ deployment = 'ha-si-test' }; gateway = @{ deployment = 'ha-si-test' } }
}
foreach ($role in 'writer','gateway') {
    $pin = $plan.pins[$role]
    $pin.app = "ha-si-test-$role"
    $pin.revision = "$($pin.app)--v1"
    $pin.role = $role
    $pin.generation = 1
    $pin.server_sha256 = 'e' * 64
}
$inputs = @{
    DeploymentId = 'ha-si-test'
    SessionId = 'aaaaaaaa-1111-2222-3333-444444444444'
    Location = 'synthetic-region'
    EnvironmentId = "$group/providers/Microsoft.App/managedEnvironments/synthetic-env"
    Image = 'synthetic.azurecr.io/vlite/fixture@sha256:' + ('a' * 64)
    RegistryIdentityId = "$group/providers/Microsoft.ManagedIdentity/userAssignedIdentities/synthetic-acr"
    PlanJson = ($plan | ConvertTo-Json -Depth 10) + "`r`n"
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
$controller = [Text.Encoding]::UTF8.GetBytes([IO.File]::ReadAllText((Join-Path $fixture 'collect.py')).Replace("`r`n", "`n"))
Assert (-not $secrets[0].value.Contains("`r")) 'canonical LF controller projection'
Assert ($expected.name -ceq $name -and $expected.tags.'vlite-session' -ceq $inputs.SessionId -and
    $expected.tags.vliteHaRole -ceq 'collector' -and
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
$provider.App.id = $appId.Replace('/containerApps/', '/containerapps/')
$provider.App.location = 'Synthetic-Region'
$providerApp.customDomainVerificationId = 'B' * 64
$providerApp.delegatedIdentities = @()
$providerApp.configuration.service = $null
$providerApp.Remove('managedEnvironmentId')
$providerApp.environmentId = $inputs.EnvironmentId
$providerApp.runningStatus = 'Running'
$providerApp.configuration.ingress = $null
$providerApp.configuration.maxInactiveRevisions = 100
$providerApp.configuration.secrets = @($providerApp.configuration.secrets[2, 0, 1])
$provider.App.identity.userAssignedIdentities = @{
    $inputs.RegistryIdentityId.Replace('/resourceGroups/', '/resourcegroups/') = @{clientId = $subscription}
}
$provider.Revisions.value[0].properties.template.revisionSuffix = $null
foreach ($template in @($providerApp.template, $provider.Revisions.value[0].properties.template)) {
    $template.terminationGracePeriodSeconds = $null
    $template.serviceBinds = $null
    $template.initContainers = @()
    $template.scale.rules = $null
    $template.containers[0].resources.ephemeralStorage = '1Gi'
}
$providerResult = Test-VLiteHaCollectorInventory -ExpectedApp $expected -Snapshot $provider
Assert ($providerResult.replica -ceq $replicaName -and $providerApp.configuration.Contains('ingress') -and
    $providerApp.template.Contains('initContainers')) 'benign ARM readback defaults without input mutation'
$regional = Copy-Document $expected
$regional.location = 'westus2'
$provider.App.location = 'West US 2'
$regionResult = Test-VLiteHaCollectorInventory -ExpectedApp $regional -Snapshot $provider
Assert ($regionResult.replica -ceq $replicaName) 'ARM display region with spaces'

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
Assert-Refused 'wrong region' { param($e, $s) $s.App.location = 'Different Region' }
Assert-Refused 'region array' { param($e, $s) $s.App.location = @($e.location) }
Assert-Refused 'domain verification id shape' { param($e, $s) $s.App.properties.customDomainVerificationId = @(('B' * 64)) }
Assert-Refused 'null delegated identities' { param($e, $s) $s.App.properties.delegatedIdentities = $null }
Assert-Refused 'delegated identity' { param($e, $s) $s.App.properties.delegatedIdentities = @('another') }
Assert-Refused 'unobserved identity casing' {
    param($e, $s)
    $s.App.identity.userAssignedIdentities = @{ $inputs.RegistryIdentityId.Replace('/resourceGroups/', '/RESOURCEGROUPS/') = @{} }
}
Assert-Refused 'service' { param($e, $s) $s.App.properties.configuration.service = @{} }
Assert-Refused 'termination override' { param($e, $s) $s.Revisions.value[0].properties.template.terminationGracePeriodSeconds = 1 }
Assert-Refused 'service binding' { param($e, $s) $s.App.properties.template.serviceBinds = @(@{ name = 'other' }) }
Assert-Refused 'missing app suffix' { param($e, $s) $s.App.properties.template.revisionSuffix = $null }
Assert-Refused 'different revision suffix' { param($e, $s) $s.Revisions.value[0].properties.template.revisionSuffix = 'other' }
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

$wrapped = Copy-Document $plan
$wrapped.pins.writer = @($wrapped.pins.writer)
$extraRole = Copy-Document $plan
$extraRole.pins.extra = @{}
foreach ($bad in @(
    @{ Image = 'synthetic.azurecr.io/vlite:latest' },
    @{ SessionId = @($inputs.SessionId) },
    @{ DeploymentId = 'ha-si--bad' },
    @{ PlanJson = $inputs.PlanJson.Replace('ha-si-test','ha-si-other') },
    @{ PlanJson = ($wrapped | ConvertTo-Json -Depth 10) },
    @{ PlanJson = ($extraRole | ConvertTo-Json -Depth 10) },
    @{ PlanJson = $inputs.PlanJson.Replace('"writer"', '"Writer"') },
    @{ PlanJson = $inputs.PlanJson.Replace('"deployment"', '"Deployment"') },
    @{ PlanJson = $inputs.PlanJson.Replace('"run"', '"Run"') },
    @{ PlanJson = $inputs.PlanJson.Replace('"run"', '"run":"other","run"') },
    @{ RegistryIdentityId = 'system' },
    @{ RegistryIdentityId = $inputs.RegistryIdentityId.Replace('synthetic-group','other-group') },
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

. (Join-Path $fixture 'collector-operator.ps1')
$hostName = 'synthetic-region.azurecontainerapps.dev'
$route = "$hostName$group/containerApps/$name/revisions/$revisionName/replicas/$replicaName/containers/collector"
$container = $replica.properties.containers[0]
$container.logStreamEndpoint = "https://$route/logstream"
$container.execEndpoint = "wss://$route/exec"
$trace = [Collections.Generic.List[string]]::new()
$world = @{ reply = 'ready'; auth = '{"properties":{"token":"test-only"}}'; change = $false }
$readFake = $get
$transport = @{
    Get = {
        param($path)
        $trace.Add('GET')
        $body = & $readFake "https://management.azure.com$path"
        @{ StatusCode = 200; Body = (ConvertTo-Json -InputObject $body -Depth 40 -Compress) }
    }
    ExecToken = {
        param($path)
        $trace.Add('AUTH')
        Assert ($path -ceq "$appId/getAuthToken?api-version=2026-07-01") 'auth bound to collector'
        @{ StatusCode = 200; Body = $world.auth }
    }
    Exec = {
        param([Uri]$uri, $token)
        Assert ($token -ceq 'test-only' -and $uri.GetLeftPart('Path') -ceq "wss://$route/exec") 'targeted exec'
        $query = [Uri]::UnescapeDataString($uri.Query)
        $prefix = "?command=/usr/bin/python3 -I -B /run/vlite-collector/collect.py $run "
        Assert ($query.StartsWith($prefix, [StringComparison]::Ordinal)) 'fixed command'
        $op = $query.Substring($prefix.Length)
        $trace.Add($op)
        if ($world.change) { $container.containerId = 'changed' }
        if ($world.drop) { throw 'test-only lost acknowledgement' }
        $text = $world.reply
        if ($op -cmatch '\Achunk ([0-9]+)\z') {
            $offset = [int]$Matches[1]
            $text = [Convert]::ToBase64String($world.bytes, $offset, [Math]::Min(24576, $world.bytes.Length - $offset))
        }
        $frame = [byte[]](@(0,1) + [Text.Encoding]::ASCII.GetBytes("vlite.collector/1 $run $text`r`n"))
        return ,([byte[][]]@(,$frame))
    }
}
$params = @{ SubscriptionId = $subscription; ResourceGroup = 'synthetic-group'; ExpectedApp = $expected
             Run = $run; Transport = $transport }
$ready = Invoke-VLiteHaCollectorCommand @params -Arguments @('status')
Assert ($ready.reply -ceq 'ready' -and $ready.qualified -eq $false -and $ready.target.containerId -ceq $containerId) 'initial target'
Assert ($ready.target.registryIdentity -ceq $inputs.RegistryIdentityId -and $ready.target.environment -ceq $inputs.EnvironmentId) 'pin identity and environment across calls'
Assert (($trace -join ' ') -ceq 'GET GET GET GET AUTH status GET GET GET GET') 'bracketed status'
$params.Target = $ready.target
$world.reply = 'submitted'
$argsManual = @('begin-manual','123',('a' * 32),('b' * 32))
$submitted = Invoke-VLiteHaCollectorCommand @params -Arguments $argsManual
Assert ($submitted.reply -ceq 'submitted' -and $trace[-5] -ceq ($argsManual -join ' ')) 'freeze binding'

function Assert-OperatorRefused($Label, $Call, $ExpectedAuth = 0) {
    $trace.Clear()
    $out = @()
    $failure = $null
    try { $out = @(& $Call *>&1) } catch { $failure = $_.Exception.Message }
    Assert ($failure -like 'collector_*' -and -not $failure.Contains('test-only') -and
            $out.Count -eq 0 -and @($trace | Where-Object { $_ -eq 'AUTH' }).Count -eq $ExpectedAuth) $Label
}
$status = { Invoke-VLiteHaCollectorCommand @params -Arguments @('status') }
$params.Run = '0' * 32
Assert-OperatorRefused 'run mismatch' $status
$params.Run = $run
$params.ResourceGroup = 'wrong'
Assert-OperatorRefused 'group mismatch' $status
Assert ($trace.Count -eq 0) 'do not contact another group'
$params.ResourceGroup = 'synthetic-group'
$originalEnvironment = $app.properties.managedEnvironmentId
try {
    $app.properties.managedEnvironmentId = $expected.properties.managedEnvironmentId = "$originalEnvironment-other"
    Assert-OperatorRefused 'changed render and live environment' $status
} finally { $app.properties.managedEnvironmentId = $expected.properties.managedEnvironmentId = $originalEnvironment }
$container.restartCount = 1
Assert-OperatorRefused 'restarted' $status
$container.restartCount = 0
$container.logStreamEndpoint += '?wrong'
Assert-OperatorRefused 'unexpected endpoint' $status
$container.logStreamEndpoint = "https://$route/logstream"
$container.execEndpoint = "wss://$route/exec/wrong"
Assert-OperatorRefused 'contradictory endpoint' $status
$container.execEndpoint = "wss://$route/exec"
$world.change = $true
Assert-OperatorRefused 'changed during exec' { Invoke-VLiteHaCollectorCommand @params -Arguments $argsManual } 1
$world.change = $false
Assert-OperatorRefused 'subsequent replica drift' $status
$container.containerId = $containerId
$world.drop = $true
Assert-OperatorRefused 'lost acknowledgement' { Invoke-VLiteHaCollectorCommand @params -Arguments $argsManual } 1
Assert (@($trace | Where-Object { $_ -like 'begin-manual*' }).Count -eq 1) 'no mutation retry'
$world.drop = $false
$world.reply = 'failed'
Assert-OperatorRefused 'terminal failure' $status 1
$world.auth = '{"properties":{"token":"test-only","token":"ambiguous"}}'
Assert-OperatorRefused 'ambiguous auth' $status 1
Assert ($trace[-1] -eq 'AUTH') 'no exec on invalid token'
$world.auth = '{"properties":{"token":"test-only"}}'
$world.bytes = [byte[]]::new(24577)
$world.bytes[-1] = 7
$world.reply = "closed 24577 $(Digest $world.bytes)"
$dir = Join-Path ([IO.Path]::GetTempPath()) ('vlite-test-' + [guid]::NewGuid().ToString('N'))
$file = Join-Path $dir 'closed.json.gz'
$operatorFile = Join-Path $dir 'operator.json'
$exportArgs = @{
    ExportDirectory = $dir
    Snapshots = @{ writer = @(@{ 'writer-a' = 1 }); gateway = @(@{ 'gateway-b' = 2 }) }
    Records = @{ manual = @{ expected_revision = 'a' * 32 }; scheduled = @{ high_water = @(2,19) } }
}
try {
    Assert-OperatorRefused 'case-sensitive role names' {
        Invoke-VLiteHaCollectorCommand @params -ExportDirectory $dir -Records $exportArgs.Records `
            -Snapshots @{Writer=$exportArgs.Snapshots.writer; gateway=$exportArgs.Snapshots.gateway}
    }
    Assert-OperatorRefused 'case-sensitive phase names' {
        Invoke-VLiteHaCollectorCommand @params -ExportDirectory $dir -Snapshots $exportArgs.Snapshots `
            -Records @{Manual=$exportArgs.Records.manual; scheduled=$exportArgs.Records.scheduled}
    }
    $trace.Clear()
    $saved = Invoke-VLiteHaCollectorCommand @params @exportArgs
    Assert (($trace -join ' ') -ceq 'GET GET GET GET AUTH status chunk 0 chunk 24576 status GET GET GET GET') 'bracketed export'
    Assert ($saved.sha256 -ceq (Digest $world.bytes) -and $saved.qualified -eq $false -and
        (Digest ([IO.File]::ReadAllBytes($file))) -ceq $saved.sha256 -and -not $saved.Contains('archive')) 'private readback'
    $bytes = [IO.File]::ReadAllBytes($operatorFile)
    $json = [Text.Encoding]::UTF8.GetString($bytes)
    $sidecar = ConvertFrom-VLiteHaCollectionJson $json 'bad sidecar'
    Assert ($saved.operatorSha256 -ceq (Digest $bytes) -and $sidecar.sha256 -ceq $saved.sha256 -and
        -not $json.Contains($inputs.ReaderToken) -and -not $json.Contains('test-only') -and
        (Test-VLiteGatewayInventoryEqual $sidecar.target $ready.target) -and
        (Test-VLiteGatewayInventoryEqual $sidecar.planJson $inputs.PlanJson) -and
        (Test-VLiteGatewayInventoryEqual $sidecar.records $exportArgs.Records) -and
        (Test-VLiteGatewayInventoryEqual $sidecar.snapshots $exportArgs.Snapshots)) 'independent operator record'
    Assert-OperatorRefused 'no overwrite' { Invoke-VLiteHaCollectorCommand @params @exportArgs }
} finally {
    if ([IO.File]::Exists($file)) { [IO.File]::Delete($file) }
    if ([IO.File]::Exists($operatorFile)) { [IO.File]::Delete($operatorFile) }
    if ([IO.Directory]::Exists($dir)) { [IO.Directory]::Delete($dir) }
}
$world.change = $true
Assert-OperatorRefused 'post-export drift' { Invoke-VLiteHaCollectorCommand @params @exportArgs } 1
Assert (-not (Test-Path -LiteralPath $dir)) 'no file on failed observation'
'standalone collector operator tests passed'
