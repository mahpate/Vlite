#Requires -Version 7.2
# Offline tests for the read-only route_inventory evidence collector (route-inventory-collection.ps1).
# Every ARM response is synthetic and served by a mock transport; nothing calls Azure and nothing
# is marked qualified.
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'route-inventory-collection.ps1')
. (Join-Path $PSScriptRoot 'qualification-protocol.ps1')

function Assert($Condition, [string]$Message) {
    if (-not $Condition) { throw $Message }
}

function Assert-Refused([scriptblock]$Action, [string]$Code) {
    try { & $Action } catch {
        Assert ($_.Exception.Message.StartsWith("${Code}:", [StringComparison]::Ordinal)) "expected $Code, got: $($_.Exception.Message)"
        return
    }
    throw "expected refusal $Code"
}

$subscription = '00000000-0000-0000-0000-000000000001'
$group = 'rg-test'
$environment = 'test-env'
$deploymentId = 'test-ha'
$image = 'example.azurecr.io/vlite@sha256:' + ('a' * 64)
$now = [DateTimeOffset]::Parse('2026-11-28T10:00:00Z')
$environmentId = "/subscriptions/$subscription/resourceGroups/$group/providers/Microsoft.App/managedEnvironments/$environment"
$expectedPath = "$environmentId/httpRouteConfigs?api-version=2026-07-01"

function New-Transport([int]$Status, [string]$Body) {
    $calls = [Collections.Generic.List[string]]::new()
    @{
        Calls = $calls
        Get = { param([string]$Path) $calls.Add($Path); @{ StatusCode = $Status; Body = $Body } }.GetNewClosure()
    }
}

function Invoke-Collect($Transport, [hashtable]$Overrides = @{}) {
    $arguments = @{
        SubscriptionId = $subscription; ResourceGroup = $group; EnvironmentName = $environment
        DeploymentId = $deploymentId; ImageDigest = $image; Transport = $Transport; Now = $now
    }
    foreach ($key in $Overrides.Keys) { $arguments[$key] = $Overrides[$key] }
    Invoke-VLiteHaRouteInventoryCollection @arguments
}


function Test-Protocol($Envelope) {
    $directory = Join-Path ([IO.Path]::GetTempPath()) ("vlite-route-inventory-" + [Guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory -Path $directory | Out-Null
    try {
        [IO.File]::WriteAllText((Join-Path $directory 'route_inventory.json'), ($Envelope | ConvertTo-Json -Depth 10))
        Test-VLiteHaQualificationEvidence -EvidenceDirectory $directory -DeploymentId $deploymentId -ImageDigest $image -Now $now
    } finally { Remove-Item -LiteralPath $directory -Recurse -Force }
}

# Empty, complete list: one exact GET, protocol envelope, criteria met for this gate only.
$transport = New-Transport 200 '{"value":[]}'
$envelope = Invoke-Collect $transport
Assert ($transport.Calls.Count -eq 1 -and $transport.Calls[0] -ceq $expectedPath) 'collector must issue exactly one GET for the exact environment route list'
Assert ($envelope.schema -ceq 'vlite.ha-qualification-evidence/1' -and $envelope.gate -ceq 'route_inventory') 'envelope schema/gate'
Assert ($envelope.deploymentId -ceq $deploymentId -and $envelope.imageDigest -ceq $image) 'envelope binding'
Assert ($envelope.collectedAt -ceq $now.ToString('o')) 'collectedAt is the explicit collection time'
$scriptHash = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData(
    [IO.File]::ReadAllBytes((Join-Path $PSScriptRoot 'route-inventory-collection.ps1')))).ToLowerInvariant()
Assert ($envelope.collector.name -ceq 'route-inventory-collection' -and $envelope.collector.sha256 -ceq $scriptHash) 'collector bound to script bytes'
Assert ($envelope.observation.httpStatus -eq 200 -and $envelope.observation.routes.Count -eq 0 -and
    $envelope.observation.ContainsKey('nextLink') -and $null -eq $envelope.observation.nextLink) 'empty observation shape'
Assert ($envelope.observation.environmentId -ceq $environmentId) 'observation records the exact environment'
Assert ($envelope.qualified -ne $true -and -not $envelope.Contains('qualified')) 'collector never claims qualification'
$result = Test-Protocol $envelope
$gate = @($result.gates | Where-Object { $_.gate -ceq 'route_inventory' })[0]
Assert ($gate.status -ceq 'CriteriaMetAwaitingGateOwner' -and $gate.reasons.Count -eq 0) "protocol must accept the collected envelope: $($gate.reasons -join ',')"
Assert ($result.result -ceq 'Blocked') 'other gates remain blocked; never qualified'

# An explicit null nextLink is equivalent to absent.
$envelope = Invoke-Collect (New-Transport 200 '{"value":[],"nextLink":null}')
Assert ($envelope.observation.routes.Count -eq 0 -and $null -eq $envelope.observation.nextLink) 'null nextLink accepted'

# Present routes are recorded by name and id only and block the gate.
$routeId = "$environmentId/httpRouteConfigs/route-a"
$body = '{"value":[{"id":"' + $routeId + '","name":"route-a","type":"Microsoft.App/managedEnvironments/httpRouteConfigs","properties":{"rules":[{"targets":[{"containerApp":"other"}]}]}}]}'
$envelope = Invoke-Collect (New-Transport 200 $body)
Assert ($envelope.observation.routes.Count -eq 1) 'route recorded'
$route = $envelope.observation.routes[0]
Assert ((@($route.Keys | Sort-Object) -join ',') -ceq 'id,name' -and $route.name -ceq 'route-a' -and $route.id -ceq $routeId) 'route recorded by name/id only'
$gate = @((Test-Protocol $envelope).gates | Where-Object { $_.gate -ceq 'route_inventory' })[0]
Assert ($gate.status -ceq 'Blocked' -and $gate.reasons -ccontains 'environment_routes_present') 'present routes block the gate'
# ARM may recase resource-ID segments; the route must still sit under this exact environment.
$recased = $routeId.Replace('resourceGroups', 'resourcegroups')
$envelope = Invoke-Collect (New-Transport 200 ('{"value":[{"id":"' + $recased + '","name":"route-a"}]}'))
Assert ($envelope.observation.routes[0].id -ceq $recased) 'recased id recorded verbatim'

# PowerShell 7.2 compatibility regression: date-like strings stay verbatim strings (7.2-7.4
# ConvertFrom-Json coerces ISO-8601 strings to DateTime and lacks -DateKind).
$dateName = '2026-11-28T10:00:00Z'
$dateId = "$environmentId/httpRouteConfigs/$dateName"
$envelope = Invoke-Collect (New-Transport 200 ('{"value":[{"id":"' + $dateId + '","name":"' + $dateName + '"}]}'))
$route = $envelope.observation.routes[0]
Assert ($route.name -is [string] -and $route.name -ceq $dateName -and $route.id -is [string] -and $route.id -ceq $dateId) 'date-like route fields stay exact strings'
Assert ($envelope.observation.routes -is [array]) 'routes is an array'
# Route fields and the continuation link must be JSON strings; other kinds refuse.
foreach ($bad in @(
    '{"value":[{"id":"' + $routeId + '","name":5}]}'
    '{"value":[{"id":"' + $routeId + '","name":null}]}'
    '{"value":[{"id":["' + $routeId + '"],"name":"route-a"}]}'
    '{"value":[{"id":"' + $routeId + '","name":"route-a"}],"nextLink":5}'
    '{"value":[],"nextLink":{}}'
    '{"value":[],"nextLink":false}'
    '{"value":[],"NextLink":"https://management.azure.com/next"}'
    '{"value":null}'
    '{"Value":[]}'
)) {
    Assert-Refused { Invoke-Collect (New-Transport 200 $bad) } 'route_inventory_collection_incomplete'
}
Assert-Refused { Invoke-Collect (New-Transport 200 '{"value":[]} trailing') } 'route_inventory_collection_incomplete'
Assert-Refused { Invoke-Collect (New-Transport 200 '') } 'route_inventory_collection_incomplete'
Assert-Refused { Invoke-Collect @{ Get = { @{ StatusCode = 200; Body = 5 } } } } 'route_inventory_collection_incomplete'

# Every uncertainty refuses; there is no partial observation.
Assert-Refused { Invoke-Collect (New-Transport 200 '{"value":[],"nextLink":"https://management.azure.com/next"}') } 'route_inventory_collection_incomplete'
Assert-Refused { Invoke-Collect (New-Transport 404 '{}') } 'route_inventory_collection_unavailable'
Assert-Refused { Invoke-Collect (New-Transport 200 '{"value":[],"Value":[]}') } 'route_inventory_collection_incomplete'
Assert-Refused { Invoke-Collect (New-Transport 200 '{"value":[{"id":"a","ID":"b","name":"x"}]}') } 'route_inventory_collection_incomplete'
Assert-Refused { Invoke-Collect (New-Transport 200 'not json') } 'route_inventory_collection_incomplete'
Assert-Refused { Invoke-Collect (New-Transport 200 '[]') } 'route_inventory_collection_incomplete'
Assert-Refused { Invoke-Collect (New-Transport 200 '{}') } 'route_inventory_collection_incomplete'
Assert-Refused { Invoke-Collect (New-Transport 200 '{"value":{}}') } 'route_inventory_collection_incomplete'
Assert-Refused { Invoke-Collect (New-Transport 200 '{"value":[1]}') } 'route_inventory_collection_incomplete'
Assert-Refused { Invoke-Collect (New-Transport 200 '{"value":[{"name":"route-a"}]}') } 'route_inventory_collection_incomplete'
Assert-Refused { Invoke-Collect (New-Transport 200 ('{"value":[{"id":"' + $routeId + '"}]}')) } 'route_inventory_collection_incomplete'
$foreign = "/subscriptions/$subscription/resourceGroups/$group/providers/Microsoft.App/managedEnvironments/other-env/httpRouteConfigs/route-a"
Assert-Refused { Invoke-Collect (New-Transport 200 ('{"value":[{"id":"' + $foreign + '","name":"route-a"}]}')) } 'route_inventory_collection_incomplete'
Assert-Refused { Invoke-Collect (New-Transport 200 ('{"value":[{"id":"' + $environmentId + '/httpRouteConfigs/route-b","name":"route-a"}]}')) } 'route_inventory_collection_incomplete'
$oversized = '{"value":[],"pad":"' + ('x' * 1048576) + '"}'
Assert-Refused { Invoke-Collect (New-Transport 200 $oversized) } 'route_inventory_collection_incomplete'
Assert-Refused { Invoke-Collect @{ Get = { throw 'network secret detail' } } } 'route_inventory_collection_unavailable'
Assert-Refused { Invoke-Collect @{ Get = { $null } } } 'route_inventory_collection_unavailable'
Assert-Refused { Invoke-Collect @{} } 'route_inventory_collection_transport_invalid'

# Target and binding inputs are validated before any network call.
foreach ($case in @(
    @{ SubscriptionId = 'not-a-guid' }
    @{ SubscriptionId = 'ABCDEF00-0000-0000-0000-000000000001' }
    @{ ResourceGroup = 'rg/../x' }
    @{ ResourceGroup = 'rg.' }
    @{ EnvironmentName = 'Test-Env' }
    @{ EnvironmentName = 'env/x' }
    @{ DeploymentId = '../x' }
    @{ ImageDigest = 'example.azurecr.io/vlite:latest' }
    @{ ImageDigest = 'vlite@sha256:' + ('a' * 64) }
)) {
    $transport = New-Transport 200 '{"value":[]}'
    Assert-Refused { Invoke-Collect $transport $case } 'route_inventory_collection_target_invalid'
    Assert ($transport.Calls.Count -eq 0) "no network call for invalid input: $($case.Keys)"
}

# Static boundaries: no Azure CLI or REST calls in the collector, unwired from deploy.ps1, and the
# deployment qualification gate and the secret_materialization blocker are unchanged.
$source = Get-Content -Raw -LiteralPath (Join-Path $PSScriptRoot 'route-inventory-collection.ps1')
Assert ($source -notmatch '(?m)^\s*[^#\r\n]*\baz\s' -and $source -notmatch 'Invoke-(RestMethod|WebRequest)|HttpClient') 'collector must not call Azure itself'
# The script declares PowerShell 7.2; ConvertFrom-Json -DateKind exists only from 7.5, and 7.2
# ConvertFrom-Json would coerce date-like strings, so the collector must not use it at all.
Assert ($source -match '(?m)^#Requires -Version 7\.2\r?$') 'collector declares PowerShell 7.2'
Assert ($source -notmatch '(?i)ConvertFrom-Json|-DateKind') 'collector must not depend on ConvertFrom-Json or -DateKind'
$deploy = Get-Content -Raw -LiteralPath (Join-Path $PSScriptRoot 'deploy.ps1')
Assert ($deploy -notmatch 'route-inventory-collection') 'deploy.ps1 must not reference the collector'
Assert ($deploy -match "function Assert-VLiteHaQualification[\s\S]*?throw ") 'Assert-VLiteHaQualification still refuses'
$protocol = Get-Content -Raw -LiteralPath (Join-Path $PSScriptRoot 'qualification-protocol.ps1')
Assert ($protocol -match "secret_materialization = @\('runtime_projection_collection_unproven'\)") 'runtime projection blocker unchanged'

Write-Host 'HA route-inventory collection tests passed.'
