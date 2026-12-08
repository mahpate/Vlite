#Requires -Version 5.1
<#
DD-009 S8 Azure transport (coordinator decisions 20(e) and 21, gaps G9 and G10).

The harness asks for Inventory, GetExact(id), CreateExact(id, body), DeleteExact(id) and
PrincipalAssignments(principalId), plus the driver step requests (item 5): StartJob(id),
ListExecutions(id), GetExecution(id, name), WaitExecution(id, name, deadline) and EnvironmentUsages.
New-VLiteS8ArmTransport maps them to ARM requests through an injected Send(method, path, body,
headers) that returns @{ StatusCode = <int>; Body = <string>; Headers = <map> }, so the suites run
it against a fake and never reach Azure. The live Send (New-VLiteS8ArmSender) follows the
repository's existing way (secret-projection-collection.ps1): an Azure CLI token for the explicit
S8 subscription, then bounded HttpClient requests to management.azure.com. Request bodies, and
any secret values in them, stay in memory: they never reach a command line or a file. Each response
body is read within a byte cap and a deadline (Read-VLiteS8BoundedBody, coordinator ruling 5). A body
past its deadline is an unknown outcome: a write is never replayed, a poll counts its GET as one poll
with no answer, within the poll's own bound, and any other read fails. A poll with no answer decides
nothing: it is never a job create's terminal body (ruling 2), and never an absence.

Every path is under the S8 subscription; PUT and DELETE only reach the exact plan-owned IDs the
transport was built with, never an original or the reused environment. One POST is Jobs_Start
on an owned job, with no body, so the job runs its own admitted template; its executions are read
only on owned jobs. EnvironmentUsages reads only the reused environment's usages list. Inventory follows
decision 20(e):
- resources: every resource in the group (the seven originals at baseline);
- groups: the target group plus every ME_ group in the subscription;
- assignments: the role assignments at or under the group, as `az role assignment list
  --resource-group` reports them. The group-scope list also returns inherited management-group
  and subscription grants; they are out of scope, so they are dropped;
- routes, storages and Dapr components of the reused environment. A storage or component that
  names a run resource is a shared reference; all of them, with both original environments and
  the original app, NSG rules, the VNET's address space and subnet configuration (owner review
  S4: configuration fields only, never derived back-references) and workspace SKU/retention, form
  the safety projection that cleanup and postflight compare.
PrincipalAssignments separately lists every scope for each strictly validated run principal.
ReadRaw(path) (h-wiring) is one GET answered as @{ status; bytes; headers }, the exact octets for
strict-UTF-8 evidence, and admits only the LA preflight's reads, the C4 request matrix with its
nextLink continuations, and the identities' exact GETs (Assert-VLiteS8ArmReadPath). It goes through
the same Send as every other request, so it keeps the sender's byte cap and body deadline (ruling 5):
a single read, never repeated, that fails when its body passes the deadline.
ProbePut accepts only the seven probe types on exact owned IDs (no originals or driver step jobs), mandatory
subscription/group pins and one exact conditional header pair. It sends no caller bytes (R2b live-safety review,
findings 1 and 2): only to an ID whose CreateExact this transport saw confirmed in this process, naming that
creation's operation, and only that creation's own body, the same string again. The creation is held in this
process's memory, never written or hashed (an app's or job's body carries secret values), and forgotten when a
DeleteExact of the ID is attempted. One exchange, never replayed; a 2xx that names an operation is waited out
with GETs only before ProbePut returns. ProbeCreation answers that creation's markers, never its body, or nothing.
ProbeList admits only owned app revisions or job executions and same-endpoint, pinned-version continuations.
ReadRaw with an explicit GET method uses the same probe target and pin checks; the four newly admitted exact paths
also require that explicit probe request.
The campaign's requests (batch 73, dd009-s8-campaign-seams.md): the only other POST is RevisionAction, on a transport
built with -RunFaultIds, the run's own w0 and gw (owned, named for a run token, once each). It restarts, deactivates
or activates one revision of one of them, by the app's revision grammar, with no body: one exchange, never replayed.
No other transport admits one, and Invoke-VLiteS8Arm refuses any other revision POST. ReadReplicas is one GET of one
revision's replicas list on an owned container app. RunFaultTargets names the fault apps locally, with no request.
Conditional requests and systemData detect collisions/replacements where the provider supports
them; exclusive write use of the resource group is still required. Accepted async operations are
journaled through onAccepted, URL and kind, before polling a validated ARM operation URL to
terminal success (owner review S1): an Azure-AsyncOperation URL by its status, a Location URL by
202 until 200 or 204. A transport polls an operation it saw succeed only once (S2).
Every list follows nextLink to its end, within a page limit, or the inventory refuses.
#>

$script:VLiteS8ArmHost = 'https://management.azure.com'
$script:VLiteS8ArmApi = @{
    'Microsoft.App/containerApps' = '2024-03-01'
    'Microsoft.App/jobs' = '2024-03-01'
    'Microsoft.App/managedEnvironments' = '2024-03-01'
    'Microsoft.ManagedIdentity/userAssignedIdentities' = '2023-01-31'
    'Microsoft.Storage/storageAccounts' = '2023-05-01'
    'Microsoft.Storage/storageAccounts/blobServices/containers' = '2023-05-01'
    'Microsoft.ContainerRegistry/registries' = '2023-07-01'
    'Microsoft.Authorization/roleAssignments' = '2022-04-01'
    'Microsoft.Network/networkSecurityGroups' = '2024-05-01'
    'Microsoft.Network/virtualNetworks' = '2024-05-01'
    'Microsoft.OperationalInsights/workspaces' = '2023-09-01'
}
$script:VLiteS8ArmListApi = '2021-04-01'
# route-inventory-collection.ps1 reads httpRouteConfigs with this version.
$script:VLiteS8ArmRouteApi = '2026-07-01'
# A 404 with one of these codes is an absence; ResourceGroupNotFound and any other code refuse. Every type takes these
# four; a Microsoft.App type also takes its resource provider's own code for itself (the live shape probe, M4, coordinator
# ruling 2026-12-08: the first GET after a job's DELETE answers ContainerAppsJobNotFound, and ResourceNotFound only 10 to
# 30 seconds later; apps follow the same convention). Each code is compared ordinally (Test-VLiteS8ArmAbsentCode).
$script:VLiteS8ArmAbsentCodes = @('ResourceNotFound', 'ParentResourceNotFound', 'ContainerNotFound', 'RoleAssignmentNotFound')
$script:VLiteS8ArmTypeAbsentCodes = [ordered]@{ 'Microsoft.App/jobs' = 'ContainerAppsJobNotFound'; 'Microsoft.App/containerApps' = 'ContainerAppNotFound' }
$script:VLiteS8ArmMaxPages = 50
$script:VLiteS8ArmMaxBytes = 16MB
# Coordinator ruling 5 (2026-12-04): a live sender reads its body through Read-VLiteS8BoundedBody, within its byte cap
# and a deadline, because HttpClient's Timeout ends once the headers are in (ResponseHeadersRead) and a server that
# then stalls would hold the read. The ARM sender's deadline is its default timeout: a body gets as long after its
# headers as the headers had, so one exchange ends within twice the timeout. A body past its deadline is an unknown
# outcome: a write is never replayed, and a poll counts the GET as one poll with no answer, within its own bound.
$script:VLiteS8ArmBodySeconds = 60
$script:VLiteS8BodyDeadlineError = 'response body not read before its deadline'
# Job executions (Jobs API 2024-03-01): ACA names one <job>-<suffix>; JobExecution's status enum.
$script:VLiteS8ArmExecutionPattern = '\A[A-Za-z0-9_.()-]{1,128}\z'
$script:VLiteS8ArmExecutionStatuses = @('Running', 'Processing', 'Stopped', 'Degraded', 'Failed', 'Unknown', 'Succeeded')
$script:VLiteS8ArmExecutionEnded = @('Succeeded', 'Failed', 'Stopped')

function Get-VLiteS8ArmType([string]$Id) {
    $root = [regex]::Escape($script:VLiteS8Root)
    $guid = '[0-9a-f]{8}-(?:[0-9a-f]{4}-){3}[0-9a-f]{12}'
    $patterns = [ordered]@{
        'Microsoft.Authorization/roleAssignments' = "\A$root/providers/Microsoft\.(?:Storage/storageAccounts/[a-z0-9]{3,24}/blobServices/default/containers/[a-z0-9-]{3,63}|ContainerRegistry/registries/[A-Za-z0-9]{5,50})/providers/Microsoft\.Authorization/roleAssignments/$guid\z"
        'Microsoft.Storage/storageAccounts/blobServices/containers' = "\A$root/providers/Microsoft\.Storage/storageAccounts/[a-z0-9]{3,24}/blobServices/default/containers/[a-z0-9-]{3,63}\z"
        'Microsoft.Storage/storageAccounts' = "\A$root/providers/Microsoft\.Storage/storageAccounts/[a-z0-9]{3,24}\z"
        'Microsoft.App/containerApps' = "\A$root/providers/Microsoft\.App/containerApps/[a-z0-9-]{2,32}\z"
        'Microsoft.App/jobs' = "\A$root/providers/Microsoft\.App/jobs/[a-z0-9-]{2,32}\z"
        'Microsoft.App/managedEnvironments' = "\A$root/providers/Microsoft\.App/managedEnvironments/[a-z0-9-]{2,60}\z"
        'Microsoft.ManagedIdentity/userAssignedIdentities' = "\A$root/providers/Microsoft\.ManagedIdentity/userAssignedIdentities/[A-Za-z0-9_-]{3,128}\z"
        'Microsoft.ContainerRegistry/registries' = "\A$root/providers/Microsoft\.ContainerRegistry/registries/[A-Za-z0-9]{5,50}\z"
    }
    foreach ($type in $patterns.Keys) { if ($Id -cmatch $patterns[$type]) { return $type } }
    throw 'not an exact S8 resource ID'
}

function Get-VLiteS8ArmExactPath([string]$Id) {
    # The one request path for an exact ID, shared by the transport and the planned command list.
    $original = @($script:VLiteS8Originals | Where-Object { $_.id -ceq $Id })
    if ($original.Count -eq 1) { return "$($Id)?api-version=$($script:VLiteS8ArmApi[$original[0].type])" }
    return "$($Id)?api-version=$($script:VLiteS8ArmApi[(Get-VLiteS8ArmType $Id)])"
}

function ConvertTo-VLiteS8PercentEncoded([string]$Value) {
    # RFC 3986: every UTF-8 byte outside the unreserved set becomes %XX (uppercase hex). .NET Framework's
    # EscapeDataString leaves ( ) ' ! * unescaped where .NET's escapes them, so a request must not use it:
    # the same request has to be the same bytes under Windows PowerShell 5.1 and PowerShell 7.
    $builder = [Text.StringBuilder]::new()
    foreach ($byte in [Text.Encoding]::UTF8.GetBytes($Value)) {
        if (($byte -ge 0x30 -and $byte -le 0x39) -or ($byte -ge 0x41 -and $byte -le 0x5A) -or ($byte -ge 0x61 -and $byte -le 0x7A) -or
            $byte -in 0x2D, 0x2E, 0x5F, 0x7E) {
            $null = $builder.Append([char]$byte)
        } else { $null = $builder.Append('%').Append($byte.ToString('X2')) }
    }
    return $builder.ToString()
}

function Get-VLiteS8PrincipalAssignmentsPath([string]$PrincipalId) {
    if ($PrincipalId -cnotmatch '\A[0-9a-f]{8}-(?:[0-9a-f]{4}-){3}[0-9a-f]{12}\z') { throw 'invalid run principal GUID' }
    return "/subscriptions/$script:VLiteS8Subscription/providers/Microsoft.Authorization/roleAssignments?api-version=2022-04-01&%24filter=" +
        (ConvertTo-VLiteS8PercentEncoded "principalId eq '$PrincipalId'")
}

function Get-VLiteS8ArmJobPath([string]$Id, [string]$Suffix) {
    # A job's start, its executions list or one execution, shared with the planned command list.
    if ((Get-VLiteS8ArmType $Id) -cne 'Microsoft.App/jobs') { throw 'not an exact S8 job ID' }
    return "$Id/$($Suffix)?api-version=$($script:VLiteS8ArmApi['Microsoft.App/jobs'])"
}

function Get-VLiteS8ArmUsagesPath {
    # ManagedEnvironmentUsages_List on the reused environment.
    return "$($script:VLiteS8EnvironmentId)/usages?api-version=$($script:VLiteS8ArmApi['Microsoft.App/managedEnvironments'])"
}

function Get-VLiteS8ArmListPaths {
    # The six lists an Inventory reads, in its order; each is read through its nextLink pages.
    $environment = $script:VLiteS8EnvironmentId
    $appApi = $script:VLiteS8ArmApi['Microsoft.App/managedEnvironments']
    return @("$script:VLiteS8Root/resources?api-version=$script:VLiteS8ArmListApi",
        "/subscriptions/$script:VLiteS8Subscription/resourcegroups?api-version=$script:VLiteS8ArmListApi",
        "$script:VLiteS8Root/providers/Microsoft.Authorization/roleAssignments?api-version=$($script:VLiteS8ArmApi['Microsoft.Authorization/roleAssignments'])",
        "$environment/httpRouteConfigs?api-version=$script:VLiteS8ArmRouteApi",
        "$environment/storages?api-version=$appApi",
        "$environment/daprComponents?api-version=$appApi")
}

function Get-VLiteS8ArmProjectionIds {
    # Inventory reads both environments, the app, then each network/workspace original.
    return @(@($script:VLiteS8Originals | Where-Object { $_.type -ceq 'Microsoft.App/managedEnvironments' }) +
        @($script:VLiteS8Originals | Where-Object { $_.type -ceq 'Microsoft.App/containerApps' }) +
        @($script:VLiteS8Originals | Where-Object { $_.type -cnotlike 'Microsoft.App/*' }) | ForEach-Object { $_.id })
}

function Get-VLiteS8ArmTokenArguments {
    # The live sender's token request: the S8 subscription, never the CLI default.
    return @('account', 'get-access-token', '--subscription', $script:VLiteS8Subscription, '--resource',
        'https://management.azure.com/', '--query', 'accessToken', '--output', 'tsv', '--only-show-errors')
}

function Get-VLiteS8ArmErrorCode([string]$Body) {
    try { $document = @(ConvertFrom-VLiteS8Json $Body) } catch { return '' }
    if ($document.Count -eq 1 -and $document[0] -is [Collections.IDictionary] -and
        $document[0].error -is [Collections.IDictionary] -and $document[0].error.code -is [string] -and
        $document[0].error.code -cmatch '\A[A-Za-z][A-Za-z0-9.]{0,99}\z') { return $document[0].error.code }
    return ''
}

function Invoke-VLiteS8Arm($State, [string]$Method, [string]$Path, [string]$Body, $Headers = @{}) {
    if ($Method -cnotin @('GET', 'PUT', 'DELETE', 'POST')) { throw 'unsupported ARM method' }
    if ($Method -ceq 'POST' -and $Path -cnotmatch '/providers/Microsoft\.App/jobs/[a-z0-9-]{2,32}/start\?api-version=\d{4}-\d{2}-\d{2}\z' -and
        -not (Test-VLiteS8ArmRevisionActionPath $State $Path)) {
        throw 'unsupported ARM method: a POST only starts a job or takes a Run fault app''s revision action'
    }
    if (-not $Path.StartsWith("/subscriptions/$script:VLiteS8Subscription/", [StringComparison]::Ordinal) -or
        $Path -match '[\s#\\]') { throw 'ARM path outside the S8 subscription' }
    if ($Method -cne 'GET' -and -not $Path.StartsWith("$script:VLiteS8Root/providers/", [StringComparison]::Ordinal)) {
        throw 'ARM write outside the S8 resource group'
    }
    $principalRoot = "/subscriptions/$script:VLiteS8Subscription/providers/Microsoft.Authorization/roleAssignments"
    if ($Path.StartsWith($principalRoot, [StringComparison]::Ordinal)) {
        if ($Method -cne 'GET' -or -not $Path.StartsWith("$($principalRoot)?", [StringComparison]::Ordinal)) {
            throw 'invalid principal-scoped assignment list path'
        }
        $query = @{}
        foreach ($pair in $Path.Substring($principalRoot.Length + 1).Split([char]'&')) {
            $parts = $pair.Split([char]'=', 2)
            $key = [Uri]::UnescapeDataString($parts[0])
            if ($parts.Count -ne 2 -or $query.ContainsKey($key) -or $key -cnotin @('api-version', '$filter', '$skiptoken')) {
                throw 'invalid principal-scoped assignment list query'
            }
            $query[$key] = [Uri]::UnescapeDataString($parts[1])
        }
        if ($query['api-version'] -cne '2022-04-01' -or
            $query['$filter'] -cnotmatch "\AprincipalId eq '([0-9a-f]{8}-(?:[0-9a-f]{4}-){3}[0-9a-f]{12})'\z") {
            throw 'invalid principal-scoped assignment list filter'
        }
    }
    if (($Method -ceq 'PUT') -ne ($null -ne $Body -and $Body.Length -gt 0)) { throw 'only a PUT carries a body' }
    $response = & $State.Send $Method $Path $Body $Headers
    if ($response -isnot [Collections.IDictionary] -or $response.StatusCode -isnot [int] -or
        ($null -ne $response.Body -and $response.Body -isnot [string])) { throw 'malformed ARM response' }
    return $response
}

function Read-VLiteS8ArmDocument($Response, [string]$Label) {
    # ConvertFrom-VLiteS8Json unwraps a one-element top-level array, so require an object first.
    if ($Response.Body -isnot [string] -or -not $Response.Body.TrimStart().StartsWith('{')) { throw "malformed ARM $Label body" }
    try { $document = @(ConvertFrom-VLiteS8Json $Response.Body) } catch { throw "malformed ARM $Label body" }
    if ($document.Count -ne 1 -or $document[0] -isnot [Collections.IDictionary]) { throw "malformed ARM $Label body" }
    return $document[0]
}

function Get-VLiteS8ArmList($State, [string]$Path, [string]$Key = 'id') {
    # Key is the field every item must carry as a string: an ID, an execution's name, or none (usages).
    $items = [Collections.Generic.List[object]]::new()
    $next = $Path
    for ($page = 0; $null -ne $next; $page++) {
        if ($page -ge $script:VLiteS8ArmMaxPages) { throw 'ARM list exceeds the page limit; inventory incomplete' }
        $response = Invoke-VLiteS8Arm $State 'GET' $next $null
        if ($response.StatusCode -ne 200) {
            throw "ARM list failed: HTTP $($response.StatusCode) $(Get-VLiteS8ArmErrorCode $response.Body)"
        }
        $document = Read-VLiteS8ArmDocument $response 'list'
        if (-not $document.Contains('value') -or $document.value -isnot [array]) { throw 'malformed ARM list page' }
        foreach ($item in $document.value) {
            if ($item -isnot [Collections.IDictionary] -or ($Key -and $item[$Key] -isnot [string])) { throw 'malformed ARM list item' }
            $items.Add($item)
        }
        $next = $null
        if ($document.Contains('nextLink') -and $null -ne $document.nextLink) {
            $link = [string]$document.nextLink
            if (-not $link.StartsWith("$script:VLiteS8ArmHost/subscriptions/$script:VLiteS8Subscription/", [StringComparison]::Ordinal)) {
                throw 'ARM nextLink outside the S8 subscription'
            }
            $next = $link.Substring($script:VLiteS8ArmHost.Length)
            if ($next.Split([char]'?')[0] -cne $Path.Split([char]'?')[0]) { throw 'ARM nextLink changed the list endpoint' }
        }
    }
    return ,$items.ToArray()
}

function ConvertTo-VLiteS8ArmTags($Tags) {
    $map = @{}
    if ($null -eq $Tags) { return $map }
    if ($Tags -isnot [Collections.IDictionary]) { throw 'malformed ARM tags' }
    foreach ($key in @($Tags.Keys)) { $map[[string]$key] = [string]$Tags[$key] }
    return $map
}

function Resolve-VLiteS8ArmId($State, [string]$Id) {
    # ARM IDs are case-insensitive; a known ID keeps the harness's exact spelling.
    if ($State.Known.ContainsKey($Id)) { return $State.Known[$Id] }
    return $Id
}

function Get-VLiteS8ArmOrdinalSorted([object[]]$Items, [scriptblock]$Key) {
    # Ordinal order, the same on both editions (culture-aware Sort-Object orders some text differently).
    $keys = [string[]]@(foreach ($item in $Items) { [string](& $Key $item) })
    $values = [object[]]@($Items)
    [Array]::Sort($keys, $values, [StringComparer]::Ordinal)
    return ,$values
}

function Get-VLiteS8ArmSubnetProjection($Subnet) {
    # Owner review S4 (coordinator, 2026-12-03): a subnet's configuration only, exactly these fields.
    # Derived back-references (ipConfigurations, ipConfigurationProfiles, serviceAssociationLinks,
    # resourceNavigationLinks, privateEndpoints) follow other resources, the run's own environment
    # scale-out among them, so they are not drift.
    if ($Subnet -isnot [Collections.IDictionary]) { throw 'malformed original subnet' }
    $properties = if ($Subnet.properties -is [Collections.IDictionary]) { $Subnet.properties } else { @{} }
    $delegations = [string[]]@(foreach ($delegation in @($properties.delegations)) {
        if ($delegation -is [Collections.IDictionary]) { [string]$delegation.properties.serviceName } })
    [Array]::Sort($delegations, [StringComparer]::Ordinal)
    $endpoints = @(foreach ($endpoint in @($properties.serviceEndpoints)) {
        if ($endpoint -is [Collections.IDictionary]) {
            $locations = [string[]]@(foreach ($location in @($endpoint.locations)) { if ($null -ne $location) { [string]$location } })
            [Array]::Sort($locations, [StringComparer]::Ordinal)
            [ordered]@{ service = [string]$endpoint.service; locations = $locations }
        } })
    return [ordered]@{ name = [string]$Subnet.name; addressPrefix = $properties.addressPrefix
        addressPrefixes = $properties.addressPrefixes; delegations = $delegations
        networkSecurityGroup = $properties.networkSecurityGroup.id; routeTable = $properties.routeTable.id
        natGateway = $properties.natGateway.id; serviceEndpoints = (Get-VLiteS8ArmOrdinalSorted $endpoints { param($x) $x.service })
        privateEndpointNetworkPolicies = $properties.privateEndpointNetworkPolicies
        privateLinkServiceNetworkPolicies = $properties.privateLinkServiceNetworkPolicies
        defaultOutboundAccess = $properties.defaultOutboundAccess }
}

function Get-VLiteS8ArmProjection($Value) {
    return (Get-VLiteS8Sha256 ([Text.Encoding]::UTF8.GetBytes((ConvertTo-VLiteS8Canonical (Remove-VLiteS8ArmVolatile $Value)))))
}

function Remove-VLiteS8ArmVolatile($Value) {
    if ($Value -is [Collections.IDictionary]) {
        $copy = @{}
        foreach ($key in $Value.Keys) {
            # Explicit exclusions only; no wildcard matching of configuration fields.
            if ($key -cin @('etag', 'provisioningState', 'lastModifiedAt', 'lastModifiedBy', 'lastModifiedByType',
                'createdAt', 'createdTime', 'modifiedTime', 'lastModifiedTime', 'timeCreated')) { continue }
            $copy[$key] = Remove-VLiteS8ArmVolatile $Value[$key]
        }
        return $copy
    }
    if ($Value -is [array]) { return ,@(foreach ($item in $Value) { Remove-VLiteS8ArmVolatile $item }) }
    return $Value
}

function Get-VLiteS8ArmInventory($State, [string]$EnvironmentId) {
    if ($EnvironmentId -cne $script:VLiteS8EnvironmentId) { throw 'inventory must name the reused qual environment' }
    $lists = Get-VLiteS8ArmListPaths
    $resources = @(foreach ($item in (Get-VLiteS8ArmList $State $lists[0])) {
        $id = Resolve-VLiteS8ArmId $State $item.id
        if (-not $id.StartsWith("$script:VLiteS8Root/providers/", [StringComparison]::OrdinalIgnoreCase)) {
            throw 'resource list returned an ID outside the group'
        }
        $type = [string]$item.type
        if ($State.KnownTypes.ContainsKey($type)) { $type = $State.KnownTypes[$type] }
        @{ id = $id; type = $type; name = [string]$item.name; location = [string]$item.location; tags = (ConvertTo-VLiteS8ArmTags $item.tags) }
    })
    $groups = @(foreach ($item in (Get-VLiteS8ArmList $State $lists[1])) {
        if ([string]$item.name -ieq $script:VLiteS8Group -or [string]$item.name -clike 'ME_*') {
            @{ id = (Resolve-VLiteS8ArmId $State $item.id); name = [string]$item.name; location = [string]$item.location; tags = (ConvertTo-VLiteS8ArmTags $item.tags) }
        }
    })
    $assignments = @(foreach ($item in (Get-VLiteS8ArmList $State $lists[2])) {
        if ($item.properties -isnot [Collections.IDictionary] -or $item.properties.scope -isnot [string]) {
            throw 'malformed role assignment in inventory'
        }
        $scope = $item.properties.scope
        if ($scope -ieq $script:VLiteS8Root -or $scope.StartsWith("$script:VLiteS8Root/", [StringComparison]::OrdinalIgnoreCase)) {
            @{ id = (Resolve-VLiteS8ArmId $State $item.id); scope = (Resolve-VLiteS8ArmId $State $scope)
                roleDefinitionId = [string]$item.properties.roleDefinitionId; principalId = [string]$item.properties.principalId }
        }
    })
    $routes = @(foreach ($item in (Get-VLiteS8ArmList $State $lists[3])) {
        @{ id = [string]$item.id; name = [string]$item.name }
    })
    $shared = [Collections.Generic.List[object]]::new()
    $attached = [Collections.Generic.List[object]]::new()
    foreach ($pair in @(@('storages', $lists[4]), @('daprComponents', $lists[5]))) {
        $kind = $pair[0]
        foreach ($item in (Get-VLiteS8ArmList $State $pair[1])) {
            $text = ConvertTo-VLiteS8Canonical $item.properties
            $attached.Add([ordered]@{ kind = $kind; name = [string]$item.name; sha256 = (Get-VLiteS8ArmProjection $item.properties) })
            foreach ($token in $State.RunTokens) {
                if ($text.IndexOf($token, [StringComparison]::OrdinalIgnoreCase) -ge 0) {
                    $shared.Add(@{ kind = $kind; id = [string]$item.id; name = [string]$item.name }); break
                }
            }
        }
    }
    $environments = @(foreach ($original in $script:VLiteS8Originals | Where-Object { $_.type -ceq 'Microsoft.App/managedEnvironments' }) {
        $response = Invoke-VLiteS8Arm $State 'GET' (Get-VLiteS8ArmExactPath $original.id) $null
        if ($response.StatusCode -ne 200) { throw "environment projection failed: HTTP $($response.StatusCode)" }
        $document = Read-VLiteS8ArmDocument $response 'environment'
        $properties = $document.properties
        if ($properties -isnot [Collections.IDictionary]) { throw 'malformed environment projection' }
        $profiles = @(@(foreach ($workload in @($properties.workloadProfiles)) {
            if ($workload -is [Collections.IDictionary]) { "$($workload.name)/$($workload.workloadProfileType)" }
        }) | Sort-Object)
        [ordered]@{ id = $original.id; location = [string]$document.location
            infrastructureResourceGroup = [string]$properties.infrastructureResourceGroup
            vnet = (Get-VLiteS8ArmProjection $properties.vnetConfiguration)
            workloadProfiles = $profiles
            logs = (Get-VLiteS8ArmProjection $properties.appLogsConfiguration)
            zoneRedundant = [string]$properties.zoneRedundant
            peerAuthentication = (Get-VLiteS8ArmProjection $properties.peerAuthentication) }
    })
    $app = @($script:VLiteS8Originals | Where-Object { $_.type -ceq 'Microsoft.App/containerApps' })[0]
    $response = Invoke-VLiteS8Arm $State 'GET' (Get-VLiteS8ArmExactPath $app.id) $null
    if ($response.StatusCode -ne 200) { throw "original app projection failed: HTTP $($response.StatusCode)" }
    $document = Read-VLiteS8ArmDocument $response 'app'
    if ($document.properties -isnot [Collections.IDictionary]) { throw 'malformed original app projection' }
    $sortedAttached = @($attached | Sort-Object { "$($_.kind)/$($_.name)" })
    $otherOriginals = @(foreach ($original in $script:VLiteS8Originals | Where-Object { $_.type -cnotlike 'Microsoft.App/*' }) {
        $response = Invoke-VLiteS8Arm $State 'GET' (Get-VLiteS8ArmExactPath $original.id) $null
        if ($response.StatusCode -ne 200) { throw 'original security configuration projection failed' }
        $doc = Read-VLiteS8ArmDocument $response 'original security configuration'
        if ($doc.properties -isnot [Collections.IDictionary]) { throw 'malformed original security configuration' }
        $projection = switch -CaseSensitive ($original.type) {
            'Microsoft.Network/networkSecurityGroups' { @{ securityRules = $doc.properties.securityRules } }
            'Microsoft.Network/virtualNetworks' {
                $subnets = @(foreach ($subnet in @($doc.properties.subnets)) {
                    if ($null -ne $subnet) { Get-VLiteS8ArmSubnetProjection $subnet } })
                @{ addressSpace = $doc.properties.addressSpace; subnets = (Get-VLiteS8ArmOrdinalSorted $subnets { param($x) $x.name }) }
            }
            'Microsoft.OperationalInsights/workspaces' { @{ sku = $doc.properties.sku; retentionInDays = $doc.properties.retentionInDays } }
            default { throw 'unknown original security configuration type' }
        }
        @{ id = $original.id; sha256 = (Get-VLiteS8ArmProjection $projection) }
    })
    return [ordered]@{ complete = $true; resources = $resources; groups = $groups; assignments = $assignments
        routes = $routes; sharedReferences = $shared.ToArray()
        safety = [ordered]@{ environments = $environments; environmentAttachments = $sortedAttached; otherOriginals = $otherOriginals
            originalApp = [ordered]@{ id = $app.id; managedEnvironmentId = [string]$document.properties.managedEnvironmentId
                latestRevisionName = [string]$document.properties.latestRevisionName
                template = (Get-VLiteS8ArmProjection $document.properties.template)
                configuration = (Get-VLiteS8ArmProjection $document.properties.configuration) } } }
}

function Get-VLiteS8ArmMarkers([string]$Type, $Document, $Tags) {
    # Readback markers bind a created resource to its ledger operation, plan and body.
    $markers = @{ operationId = $null; planSha256 = $null; bodySha256 = $null }
    $properties = $Document.properties
    if ($Type -ceq 'Microsoft.Authorization/roleAssignments') {
        if ($properties.description -is [string] -and
            $properties.description -cmatch '\Avlite-s8 operation=([A-Za-z0-9._-]{1,64}) plan=([0-9a-f]{64}) body=([0-9a-f]{64})\z') {
            $markers.operationId = $Matches[1]; $markers.planSha256 = $Matches[2]; $markers.bodySha256 = $Matches[3]
        }
    } elseif ($Type -ceq 'Microsoft.Storage/storageAccounts/blobServices/containers') {
        if ($properties.metadata -is [Collections.IDictionary]) {
            $markers.operationId = $properties.metadata.vliteMeasurementOperation
            $markers.planSha256 = $properties.metadata.vliteMeasurementPlan
            $markers.bodySha256 = $properties.metadata.vliteMeasurementBody
        }
    } else {
        $markers.operationId = $Tags.vliteMeasurementOperation
        $markers.planSha256 = $Tags.vliteMeasurementPlan
        $markers.bodySha256 = $Tags.vliteMeasurementBody
    }
    return $markers
}

function Test-VLiteS8ArmAbsentCode([string]$Type, $Code) {
    # Whether a 404's error code is an absence of a resource of Type: one of the four codes every type takes, or Type's own.
    if ($Code -isnot [string]) { return $false }
    foreach ($known in $script:VLiteS8ArmAbsentCodes) { if ([string]::Equals($Code, $known, [StringComparison]::Ordinal)) { return $true } }
    foreach ($key in @($script:VLiteS8ArmTypeAbsentCodes.Keys)) {
        if ([string]::Equals([string]$key, $Type, [StringComparison]::Ordinal) -and
            [string]::Equals($Code, [string]$script:VLiteS8ArmTypeAbsentCodes[$key], [StringComparison]::Ordinal)) { return $true }
    }
    return $false
}

function Get-VLiteS8ArmExact($State, [string]$Id, [switch]$WithDocument) {
    $type = Get-VLiteS8ArmType $Id
    $response = Invoke-VLiteS8Arm $State 'GET' (Get-VLiteS8ArmExactPath $Id) $null
    if ($response.StatusCode -eq 404) {
        $code = Get-VLiteS8ArmErrorCode $response.Body
        if (Test-VLiteS8ArmAbsentCode $type $code) { return [ordered]@{ id = $Id; status = 'Absent'; settled = $true } }
        throw "GetExact 404 is not an absence ($code)"
    }
    if ($response.StatusCode -ne 200) { throw "GetExact failed: HTTP $($response.StatusCode) $(Get-VLiteS8ArmErrorCode $response.Body)" }
    $document = Read-VLiteS8ArmDocument $response 'resource'
    if ($document.id -isnot [string] -or $document.id -ine $Id) { throw 'foreign readback identity' }
    $properties = if ($document.properties -is [Collections.IDictionary]) { $document.properties } else { @{} }
    $tags = ConvertTo-VLiteS8ArmTags $document.tags
    $markers = Get-VLiteS8ArmMarkers $type $document $tags
    $state = [string]$properties.provisioningState
    if ($type -ceq 'Microsoft.ManagedIdentity/userAssignedIdentities') {
        $settled = [string]$properties.principalId -cmatch '\A[0-9a-f]{8}-(?:[0-9a-f]{4}-){3}[0-9a-f]{12}\z'
    } elseif ($type -cin @('Microsoft.Authorization/roleAssignments', 'Microsoft.Storage/storageAccounts/blobServices/containers')) {
        $settled = $true
    } else {
        $settled = $state -cin @('Succeeded', 'Failed', 'Canceled')
    }
    $etag = $document.etag
    if (-not $etag -and $response.Headers -is [Collections.IDictionary]) { $etag = $response.Headers['ETag'] }
    if ($null -ne $etag -and ($etag -isnot [string] -or $etag.Length -gt 1024 -or $etag -match '[\r\n]')) { throw 'malformed ARM ETag' }
    $readback = [ordered]@{ id = $Id; status = 'Present'; settled = $settled; provisioningState = $state
        etag = $etag; systemData = $document.systemData
        operationId = $markers.operationId; planSha256 = $markers.planSha256; bodySha256 = $markers.bodySha256; tags = $tags
        principalId = $properties.principalId; clientId = $properties.clientId
        roleDefinitionId = $properties.roleDefinitionId; scope = $properties.scope }
    # The whole response document, for a caller that compares it with an admitted body.
    if ($WithDocument) { $readback.document = $document; $readback.rawBody = $response.Body }
    return $readback
}

function Test-VLiteS8ArmNoResponse($ErrorRecord) {
    # Coordinator ruling 5: a GET whose body passed its deadline had no answer. A poll counts it as one poll and reads
    # again within its own bound; a single read fails, and any other failure ends a poll, as before.
    return $ErrorRecord.Exception.Message -ceq $script:VLiteS8BodyDeadlineError
}

function Wait-VLiteS8ArmSettled($State, [string]$Id, [switch]$WithDocument, [string]$Label = 'readback') {
    # An exact readback that waits out a create or delete still in progress: absent, or present and settled.
    $polls = [Math]::Max(1, [int][Math]::Ceiling($State.DeadlineSeconds / $State.PollSeconds))
    for ($attempt = 0; $attempt -le $polls; $attempt++) {
        $readback = $null
        try { $readback = Get-VLiteS8ArmExact $State $Id -WithDocument:$WithDocument } catch { if (-not (Test-VLiteS8ArmNoResponse $_)) { throw } }
        if ($null -ne $readback -and $readback.settled -eq $true) { return $readback }
        if ($attempt -lt $polls) { & $State.Sleep $State.PollSeconds }
    }
    throw "$Label not settled before the deadline"
}

function Wait-VLiteS8ArmState($State, [string]$Id, [string]$Want) {
    $polls = [Math]::Max(1, [int][Math]::Ceiling($State.DeadlineSeconds / $State.PollSeconds))
    for ($attempt = 0; $attempt -le $polls; $attempt++) {
        $readback = $null
        try { $readback = Get-VLiteS8ArmExact $State $Id } catch { if (-not (Test-VLiteS8ArmNoResponse $_)) { throw } }
        if ($null -ne $readback -and $readback.status -ceq $Want -and $readback.settled -eq $true) { return $readback }
        if ($attempt -lt $polls) { & $State.Sleep $State.PollSeconds }
    }
    throw "$Want state not settled before the deadline"
}

function Assert-VLiteS8ArmOwned($State, [string]$Id) {
    $type = Get-VLiteS8ArmType $Id
    if ($type -ceq 'Microsoft.App/managedEnvironments') { throw 'the reused environment is never written' }
    if (-not $State.Owned.Contains($Id)) { throw 'ARM write to an ID that is not exact plan-owned' }
    return $type
}

function Get-VLiteS8ArmOperationPath([string]$Url) {
    $uri = $null
    if (-not [Uri]::TryCreate($Url, [UriKind]::Absolute, [ref]$uri) -or $uri.Scheme -cne 'https' -or
        $uri.Host -cne 'management.azure.com' -or $uri.Port -ne 443 -or $uri.UserInfo -or $uri.Fragment -or
        $Url -match '[\s\\#]' -or $uri.AbsolutePath -match '%|(?:^|/)\.\.?(?:/|$)' -or
        -not $Url.StartsWith("$script:VLiteS8ArmHost/subscriptions/$script:VLiteS8Subscription/", [StringComparison]::Ordinal) -or
        -not $uri.AbsolutePath.StartsWith("/subscriptions/$script:VLiteS8Subscription/", [StringComparison]::Ordinal)) {
        throw 'invalid ARM operation URL'
    }
    return $uri.PathAndQuery
}

function Wait-VLiteS8ArmOperation($State, [string]$Url, [string]$Kind, $Headers = @{}, [switch]$AllowFailure, [switch]$JobCreate) {
    # Owner review S1 (coordinator, 2026-12-03). An Azure-AsyncOperation URL answers a status:
    # Succeeded, Failed and Canceled (or the spelling Cancelled) end it, compared without case, and
    # every other status means running until the deadline. A Location URL answers 202 while running,
    # with any or no body, then 200 or 204 when done, and the exact GET that follows decides; any
    # other answer refuses. Returns Succeeded. AllowFailure (S3, delete reconciliation only) returns
    # Failed instead of refusing for a terminal failure: a failed or canceled status, or a 4xx other
    # than 408 and 429 (the operation's own failure, or an operation the provider no longer knows).
    if ($Kind -cnotin @('AzureAsyncOperation', 'Location')) { throw 'unknown ARM operation kind' }
    $path = Get-VLiteS8ArmOperationPath $Url
    # S2: an operation this transport already saw succeed is not polled again.
    if ($State.Settled.Contains($Url)) { return 'Succeeded' }
    $elapsed = 0
    while ($true) {
        $delay = $State.PollSeconds
        if ($null -ne $Headers -and $Headers['Retry-After']) {
            $seconds = 0
            $at = [DateTimeOffset]::MinValue
            if ([int]::TryParse([string]$Headers['Retry-After'], [ref]$seconds)) { $delay = $seconds }
            elseif ([DateTimeOffset]::TryParse([string]$Headers['Retry-After'], [ref]$at)) {
                $delay = [int][Math]::Ceiling(($at - [DateTimeOffset]::UtcNow).TotalSeconds)
            } else { throw 'invalid ARM operation Retry-After' }
        }
        $delay = [Math]::Max(1, [Math]::Min(300, $delay))
        if ($elapsed + $delay -gt $State.DeadlineSeconds) { throw 'ARM operation not settled before the deadline' }
        & $State.Sleep $delay
        $elapsed += $delay
        $response = $null
        try { $response = Invoke-VLiteS8Arm $State 'GET' $path $null } catch { if (-not (Test-VLiteS8ArmNoResponse $_)) { throw } }
        # No answer: no Retry-After, so the next poll waits the poll interval, and no terminal body is retained.
        if ($null -eq $response) { $Headers = @{}; continue }
        $code = $response.StatusCode
        $Headers = $response.Headers
        if ($Kind -ceq 'Location') {
            if ($code -eq 202) { continue }
            if ($code -eq 200 -or $code -eq 204) {
                if ($JobCreate) { $State.TerminalBodies[$Url] = $response.Body }
                $null = $State.Settled.Add($Url); return 'Succeeded'
            }
        } elseif ($code -eq 200 -or $code -eq 202) {
            $doc = Read-VLiteS8ArmDocument $response 'operation'
            if ($doc.status -isnot [string] -or $doc.status.Length -eq 0) { throw 'malformed ARM operation status' }
            if ($doc.status -ieq 'Succeeded') {
                if ($JobCreate) { $State.TerminalBodies[$Url] = $response.Body }
                $null = $State.Settled.Add($Url); return 'Succeeded'
            }
            if ($doc.status -inotin @('Failed', 'Canceled', 'Cancelled')) { continue }
            if ($JobCreate -and $doc.status -ieq 'Failed') { $State.TerminalBodies[$Url] = $response.Body; return 'Failed' }
            if ($AllowFailure) { return 'Failed' }
            throw "ARM operation $($doc.status); refusing"
        }
        if ($AllowFailure -and $code -ge 400 -and $code -lt 500 -and $code -ne 408 -and $code -ne 429) { return 'Failed' }
        throw "ARM operation poll failed: HTTP $code $(Get-VLiteS8ArmErrorCode $response.Body)".TrimEnd()
    }
}

function Complete-VLiteS8ArmResponse($State, $Response, $Request) {
    # The URL is journaled with its kind (onAccepted) before the first poll (S1). The live shape probe (M2, coordinator
    # ruling 2026-12-08): a 200 or 201 polls only its Azure-AsyncOperation, validated as before, and never its Location, so
    # such a create settles by its exact readback. Live, an identity's create answers 201 with a Location that is its own
    # path, relative, no Azure-AsyncOperation and its final body. A 202, and a DeleteExact 201, still need an
    # Azure-AsyncOperation or a Location, either one an absolute operation URL Get-VLiteS8ArmOperationPath admits.
    $url = $null
    $kind = $null
    $status = $Response.StatusCode
    if ($status -in @(200, 201, 202) -and $Response.Headers -is [Collections.IDictionary]) {
        $location = $status -eq 202 -or ($status -eq 201 -and $Request.action -ceq 'DeleteExact')
        if ($Response.Headers['Azure-AsyncOperation']) { $url = $Response.Headers['Azure-AsyncOperation']; $kind = 'AzureAsyncOperation' }
        elseif ($location -and $Response.Headers['Location']) { $url = $Response.Headers['Location']; $kind = 'Location' }
        if ($url) { $null = Get-VLiteS8ArmOperationPath $url }
    }
    if (-not $url -and ($Response.StatusCode -eq 202 -or
        ($Response.StatusCode -eq 201 -and $Request.action -ceq 'DeleteExact'))) {
        throw 'accepted ARM operation has no operation URL; refusing unsettled outcome'
    }
    if ($Request.onAccepted -is [scriptblock] -and ($url -or $Request.action -ceq 'DeleteExact')) { $null = & $Request.onAccepted $url $kind }
    if ($url) {
        $State.Operations[$Request.id] = @{ url = $url; kind = $kind }
        $job = $Request.action -ceq 'CreateExact' -and (Get-VLiteS8ArmType $Request.id) -ceq 'Microsoft.App/jobs'
        $outcome = Wait-VLiteS8ArmOperation $State $url $kind $Response.Headers -JobCreate:$job
        if ($job) {
            if ($kind -ceq 'AzureAsyncOperation' -and $Request.onTerminal -is [scriptblock]) {
                $null = & $Request.onTerminal $outcome $State.TerminalBodies[$url]
            }
            return $outcome
        }
        $State.Operations.Remove($Request.id)
    }
}

function Invoke-VLiteS8ArmCreate($State, [string]$Id, [string]$Body, $Request) {
    $type = Assert-VLiteS8ArmOwned $State $Id
    if ([string]::IsNullOrEmpty($Body)) { throw 'CreateExact needs a body' }
    $response = Invoke-VLiteS8Arm $State 'PUT' (Get-VLiteS8ArmExactPath $Id) $Body @{ 'If-None-Match' = '*' }
    if ($response.StatusCode -notin @(200, 201, 202)) {
        throw "CreateExact failed: HTTP $($response.StatusCode) $(Get-VLiteS8ArmErrorCode $response.Body)"
    }
    $outcome = Complete-VLiteS8ArmResponse $State $response $Request
    if ($type -cne 'Microsoft.App/jobs') {
        $readback = Wait-VLiteS8ArmState $State $Id 'Present'
        Register-VLiteS8ArmCreation $State $Id $type $Body
        return $readback
    }
    $readback = Wait-VLiteS8ArmSettled $State $Id -WithDocument -Label 'Present state'
    if (-not $outcome) {
        $outcome = $readback.provisioningState
        if ($outcome -cnotin @('Succeeded', 'Failed')) { throw 'job create has no known terminal outcome' }
        if ($Request.onTerminal -is [scriptblock]) { $null = & $Request.onTerminal $outcome $readback.rawBody }
    }
    # A Location's terminal HTTP answer delegates its outcome to the exact resource readback.
    if ($State.Operations.ContainsKey($Id) -and $State.Operations[$Id].kind -ceq 'Location') {
        $outcome = $readback.provisioningState
        if ($outcome -cnotin @('Succeeded', 'Failed')) { throw 'job create has no known terminal outcome' }
        if ($Request.onTerminal -is [scriptblock]) {
            $null = & $Request.onTerminal $outcome $State.TerminalBodies[$State.Operations[$Id].url]
        }
    }
    $State.Operations.Remove($Id)
    $readback.operationOutcome = $outcome
    # A failed job is deleted and created again under a new operation: only a Succeeded create is a creation, and only one
    # that reads present (an operation can end Succeeded while the job reads absent).
    if ([string]::Equals($outcome, 'Succeeded', [StringComparison]::Ordinal) -and [string]::Equals([string]$readback.status, 'Present', [StringComparison]::Ordinal)) { Register-VLiteS8ArmCreation $State $Id $type $Body }
    return $readback
}

function Register-VLiteS8ArmCreation($State, [string]$Id, [string]$Type, [string]$Body) {
    # R2b fix (findings 1 and 2): a create this transport saw confirmed (present and settled; a job's outcome
    # Succeeded), kept for ProbePut: its exact body, the same string, and the markers in it, which bind it to its
    # ledger operation. Memory only: never written, logged or hashed, since an app's or job's body carries secret values.
    $markers = @{ operationId = $null; planSha256 = $null; bodySha256 = $null }
    try {
        $document = @(ConvertFrom-VLiteS8Json $Body)
        if ($document.Count -eq 1 -and $document[0] -is [Collections.IDictionary]) {
            $markers = Get-VLiteS8ArmMarkers $Type $document[0] (ConvertTo-VLiteS8ArmTags $document[0].tags)
        }
    } catch { $markers = @{ operationId = $null; planSha256 = $null; bodySha256 = $null } }
    $State.Created[$Id] = @{ body = $Body; operationId = $markers.operationId; planSha256 = $markers.planSha256
        bodySha256 = $markers.bodySha256 }
}

function Invoke-VLiteS8ArmDelete($State, [string]$Id, $Request) {
    $type = Assert-VLiteS8ArmOwned $State $Id
    # Once its delete is attempted, an ID is never probed again: If-None-Match: * would create it anew.
    $null = $State.Created.Remove($Id)
    $headers = @{}
    if ($Request.etag) { $headers['If-Match'] = $Request.etag }
    $response = Invoke-VLiteS8Arm $State 'DELETE' (Get-VLiteS8ArmExactPath $Id) $null $headers
    $absent = $response.StatusCode -eq 404 -and (Test-VLiteS8ArmAbsentCode $type (Get-VLiteS8ArmErrorCode $response.Body))
    if ($response.StatusCode -notin @(200, 201, 202, 204) -and -not $absent) {
        throw "DeleteExact failed: HTTP $($response.StatusCode) $(Get-VLiteS8ArmErrorCode $response.Body)"
    }
    Complete-VLiteS8ArmResponse $State $response $Request
    return (Wait-VLiteS8ArmState $State $Id 'Absent')
}

function Assert-VLiteS8ArmJob($State, [string]$Id) {
    if ((Get-VLiteS8ArmType $Id) -cne 'Microsoft.App/jobs' -or -not $State.Owned.Contains($Id)) {
        throw 'a job execution request reaches only an exact plan-owned job'
    }
}

function Get-VLiteS8ArmExecutionList($State, [string]$Id) {
    # JobsExecutions_List: each execution's name and status, every page read.
    Assert-VLiteS8ArmJob $State $Id
    $executions = [Collections.Generic.List[object]]::new()
    foreach ($item in (Get-VLiteS8ArmList $State (Get-VLiteS8ArmJobPath $Id 'executions') 'name')) {
        $status = $null
        if ($item.properties -is [Collections.IDictionary]) { $status = $item.properties.status }
        if ($item.name -cnotmatch $script:VLiteS8ArmExecutionPattern -or $status -isnot [string] -or
            $status -cnotin $script:VLiteS8ArmExecutionStatuses) { throw 'malformed ARM execution list item' }
        $executions.Add([ordered]@{ name = $item.name; status = $status })
    }
    return ,$executions.ToArray()
}

function Invoke-VLiteS8ArmStart($State, [string]$Id) {
    # Jobs_Start with no body: the job runs its own admitted template, never an override. A 200
    # names the execution; a 202 carries only a Location, so the job's executions list finds it.
    Assert-VLiteS8ArmJob $State $Id
    $response = Invoke-VLiteS8Arm $State 'POST' (Get-VLiteS8ArmJobPath $Id 'start') $null
    $name = $null
    if ($response.StatusCode -eq 200) {
        $document = Read-VLiteS8ArmDocument $response 'start'
        if ($document.name -isnot [string] -or $document.name -cnotmatch $script:VLiteS8ArmExecutionPattern) { throw 'malformed ARM start body' }
        $name = $document.name
    } elseif ($response.StatusCode -ne 202) {
        throw "StartJob failed: HTTP $($response.StatusCode) $(Get-VLiteS8ArmErrorCode $response.Body)"
    }
    $polls = [Math]::Max(1, [int][Math]::Ceiling($State.DeadlineSeconds / $State.PollSeconds))
    for ($attempt = 0; $attempt -le $polls; $attempt++) {
        $executions = @()
        try { $executions = Get-VLiteS8ArmExecutionList $State $Id } catch { if (-not (Test-VLiteS8ArmNoResponse $_)) { throw } }
        if ($executions.Count) { return [ordered]@{ name = $name; executions = $executions } }
        if ($attempt -lt $polls) { & $State.Sleep $State.PollSeconds }
    }
    throw 'no execution appeared before the deadline'
}

function Get-VLiteS8ArmExecution($State, [string]$Id, [string]$Name) {
    # One execution of an owned job: its status and the template it runs (JobExecution).
    Assert-VLiteS8ArmJob $State $Id
    if ($Name -cnotmatch $script:VLiteS8ArmExecutionPattern) { throw 'not an execution name' }
    $response = Invoke-VLiteS8Arm $State 'GET' (Get-VLiteS8ArmJobPath $Id "executions/$Name") $null
    if ($response.StatusCode -ne 200) { throw "GetExecution failed: HTTP $($response.StatusCode) $(Get-VLiteS8ArmErrorCode $response.Body)" }
    $document = Read-VLiteS8ArmDocument $response 'execution'
    $properties = $document.properties
    if ($document.name -cne $Name -or $document.id -isnot [string] -or $document.id -ine "$Id/executions/$Name" -or
        $properties -isnot [Collections.IDictionary] -or $properties.status -isnot [string] -or
        $properties.status -cnotin $script:VLiteS8ArmExecutionStatuses) { throw 'foreign or malformed execution readback' }
    return [ordered]@{ name = $Name; status = $properties.status; startTime = $properties.startTime; endTime = $properties.endTime
        template = $properties.template }
}

function Wait-VLiteS8ArmExecution($State, [string]$Id, [string]$Name, $DeadlineSeconds) {
    # Polls one execution until it ends: Succeeded, Failed or Stopped.
    if (($DeadlineSeconds -isnot [int] -and $DeadlineSeconds -isnot [long]) -or $DeadlineSeconds -lt 1 -or $DeadlineSeconds -gt 7200) {
        throw 'an execution deadline is 1..7200 seconds'
    }
    $polls = [Math]::Max(1, [int][Math]::Ceiling($DeadlineSeconds / $State.PollSeconds))
    for ($attempt = 0; $attempt -le $polls; $attempt++) {
        $execution = $null
        try { $execution = Get-VLiteS8ArmExecution $State $Id $Name } catch { if (-not (Test-VLiteS8ArmNoResponse $_)) { throw } }
        if ($null -ne $execution -and $execution.status -cin $script:VLiteS8ArmExecutionEnded) { return $execution }
        if ($attempt -lt $polls) { & $State.Sleep $State.PollSeconds }
    }
    throw 'the execution did not end before the deadline'
}

function Get-VLiteS8ArmUsages($State, [string]$EnvironmentId) {
    # ManagedEnvironmentUsages_List: each quota's name, current value and limit, and its unit only when the item carries
    # one, as given (JSON null included). Batch 73 (go-1b, 2026-12-08): the live list carries no unit at any api-version,
    # where the REST spec's Usage.unit is the constant "Count"; an absent unit stays absent, so the evidence shows it.
    if ($EnvironmentId -cne $script:VLiteS8EnvironmentId) { throw 'usages are read only for the reused qual environment' }
    $usages = [Collections.Generic.List[object]]::new()
    foreach ($item in (Get-VLiteS8ArmList $State (Get-VLiteS8ArmUsagesPath) '')) {
        $name = $null
        if ($item.name -is [Collections.IDictionary]) { $name = $item.name.value }
        if ($name -isnot [string]) { throw 'malformed ARM usage' }
        $usage = [ordered]@{ name = $name; currentValue = $item.currentValue; limit = $item.limit }
        if ($item.Contains('unit')) { $usage.unit = $item['unit'] }
        $usages.Add($usage)
    }
    return ,$usages.ToArray()
}

function Assert-VLiteS8ArmReadPath([string]$Path) {
    # ReadRaw's admission (h-wiring): the LA preflight's three reads (the qual environment, its diagnostic settings
    # and the original workspace), the C4 request matrix (dd009-s8-c4-evidence.md, Requests) with its nextLink
    # continuations, and the identities' exact GETs. A continuation keeps its request's path, api-version and
    # $filter, and adds only $skiptoken.
    if ($Path -isnot [string] -or $Path.Length -gt 4096 -or $Path -match '[\s#\\]' -or $Path.IndexOf('?') -lt 1) { throw 'ReadRaw path not admitted' }
    $resource = $Path.Substring(0, $Path.IndexOf('?'))
    $query = @{}
    foreach ($pair in $Path.Substring($Path.IndexOf('?') + 1).Split([char]'&')) {
        $parts = $pair.Split([char]'=', 2)
        $key = ''
        $value = ''
        if ($parts.Count -eq 2) { $key = [Uri]::UnescapeDataString($parts[0]); $value = [Uri]::UnescapeDataString($parts[1]) }
        if ($key -cnotin @('api-version', '$filter', '$skiptoken') -or $query.ContainsKey($key) -or $value.Length -eq 0) {
            throw 'ReadRaw path not admitted'
        }
        $query[$key] = $value
    }
    $guid = '[0-9a-f]{8}-(?:[0-9a-f]{4}-){3}[0-9a-f]{12}'
    $subscription = "/subscriptions/$script:VLiteS8Subscription"
    $workspace = @($script:VLiteS8Originals | Where-Object { $_.type -ceq 'Microsoft.OperationalInsights/workspaces' } | ForEach-Object { $_.id })
    # Each admitted request: its api-version, its exact $filter (or none), and whether it is a list.
    $want = $null
    if ($resource -ceq $script:VLiteS8EnvironmentId) { $want = @('2024-03-01', $null, $false) }
    elseif ($resource -ceq "$script:VLiteS8EnvironmentId/providers/Microsoft.Insights/diagnosticSettings") { $want = @('2021-05-01-preview', $null, $false) }
    elseif ($workspace.Count -eq 1 -and $resource -ceq $workspace[0]) { $want = @('2023-09-01', $null, $false) }
    elseif ($resource -ceq "$script:VLiteS8Root/resources") { $want = @('2021-04-01', $null, $true) }
    elseif ($resource -ceq "$script:VLiteS8Root/providers/Microsoft.Authorization/roleAssignments") { $want = @('2022-04-01', $null, $true) }
    elseif ($resource -ceq "$script:VLiteS8Root/providers/Microsoft.Authorization/roleEligibilityScheduleInstances") { $want = @('2020-10-01', 'atScope()', $true) }
    elseif ($resource -ceq "$script:VLiteS8Root/providers/Microsoft.App/containerApps" -or $resource -ceq "$script:VLiteS8Root/providers/Microsoft.App/jobs") {
        $want = @('2024-03-01', $null, $true)
    } elseif ($resource -ceq "$subscription/providers/Microsoft.Authorization/roleAssignments" -and
        $query['$filter'] -cmatch "\AprincipalId eq '$guid'\z") { $want = @('2022-04-01', $query['$filter'], $true) }
    elseif ($resource -cmatch ('\A' + [regex]::Escape("$subscription/providers/Microsoft.Authorization/roleDefinitions/") + "$guid\z")) {
        $want = @('2022-04-01', $null, $false)
    } else {
        foreach ($row in @(
            @('', 'Microsoft.Storage/storageAccounts', '2023-05-01', $null, $false),
            @('/blobServices/default/containers', 'Microsoft.Storage/storageAccounts', '2023-05-01', $null, $true),
            @('/localUsers', 'Microsoft.Storage/storageAccounts', '2023-05-01', $null, $true),
            @('', 'Microsoft.Storage/storageAccounts/blobServices/containers', '2023-05-01', $null, $false),
            @('/providers/Microsoft.Authorization/roleAssignments', 'Microsoft.Storage/storageAccounts/blobServices/containers', '2022-04-01', 'atScope()', $true),
            @('', 'Microsoft.ManagedIdentity/userAssignedIdentities', '2023-01-31', $null, $false),
            @('', 'Microsoft.ContainerRegistry/registries', '2023-07-01', $null, $false),
            @('', 'Microsoft.Authorization/roleAssignments', '2022-04-01', $null, $false),
            @('', 'Microsoft.App/containerApps', '2024-03-01', $null, $false),
            @('', 'Microsoft.App/jobs', '2024-03-01', $null, $false),
            @('/federatedIdentityCredentials', 'Microsoft.ManagedIdentity/userAssignedIdentities', '2023-01-31', $null, $true),
            @('/revisions', 'Microsoft.App/containerApps', '2024-03-01', $null, $true),
            @('/executions', 'Microsoft.App/jobs', '2024-03-01', $null, $true))) {
            if (-not $resource.EndsWith($row[0], [StringComparison]::Ordinal)) { continue }
            $type = $null
            try { $type = Get-VLiteS8ArmType $resource.Substring(0, $resource.Length - $row[0].Length) } catch { continue }
            if ($type -ceq $row[1]) { $want = @($row[2], $row[3], $row[4]); break }
        }
    }
    if ($null -eq $want -or $query['api-version'] -cne $want[0] -or $query['$filter'] -cne $want[1] -or
        ($query.ContainsKey('$skiptoken') -and -not $want[2])) { throw 'ReadRaw path not admitted' }
}

function Assert-VLiteS8ArmProbeRequest($Request, [string]$Method, [string[]]$Fields) {
    # These definitions are local: the transport is loaded before the safety module. An empty Method is a local
    # request, with no method field. The dictionary's own keys (F3): an entry named Count or Keys never stands in.
    $allowed = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    foreach ($field in $Fields) { $null = $allowed.Add($field) }
    $keys = @($Request.PSBase.Keys)
    if ($keys.Count -ne $allowed.Count) { throw 's8_probe_refused: request fields' }
    foreach ($key in $keys) {
        if ($key -isnot [string] -or -not $allowed.Contains($key)) { throw 's8_probe_refused: request fields' }
    }
    if ($Method.Length -gt 0 -and -not [string]::Equals($Request.method, $Method, [StringComparison]::Ordinal)) { throw 's8_probe_refused: method' }
    if (-not [string]::Equals($Request.subscriptionId, $script:VLiteS8Subscription, [StringComparison]::Ordinal) -or
        -not [string]::Equals($Request.resourceGroup, $script:VLiteS8Group, [StringComparison]::Ordinal)) {
        throw 's8_probe_refused: pins'
    }
}

function Assert-VLiteS8ArmProbeTarget($State, [string]$Id) {
    foreach ($original in $script:VLiteS8Originals) {
        if ([string]::Equals($Id, $original.id, [StringComparison]::OrdinalIgnoreCase)) { throw 's8_probe_refused: original' }
    }
    if (-not $State.Owned.Contains($Id)) { throw 's8_probe_refused: not exact owned' }
    try { $type = Get-VLiteS8ArmType $Id } catch { throw 's8_probe_refused: target' }
    $types = @('Microsoft.ContainerRegistry/registries', 'Microsoft.ManagedIdentity/userAssignedIdentities',
        'Microsoft.Storage/storageAccounts', 'Microsoft.Storage/storageAccounts/blobServices/containers',
        'Microsoft.Authorization/roleAssignments', 'Microsoft.App/containerApps', 'Microsoft.App/jobs')
    if ([Array]::IndexOf($types, $type) -lt 0) { throw 's8_probe_refused: type' }
    if ([string]::Equals($type, 'Microsoft.App/jobs', [StringComparison]::Ordinal) -and
        $Id -cmatch '/vha-s8-[0-9a-f]{12}-drv-[a-z0-9-]+-[0-9]+\z') { throw 's8_probe_refused: driver job' }
    return $type
}

function Get-VLiteS8ArmProbePath($State, [string]$Path, [switch]$List) {
    if ([string]::IsNullOrEmpty($Path) -or $Path.Length -gt 4096 -or $Path -cmatch '[\s#\\]' -or
        $Path.IndexOf('?', [StringComparison]::Ordinal) -lt 1) { throw 's8_probe_refused: path' }
    $offset = $Path.IndexOf('?', [StringComparison]::Ordinal)
    $resource = $Path.Substring(0, $offset)
    $id = $resource
    $suffix = ''
    if ($List) {
        foreach ($candidate in @('/revisions', '/executions')) {
            if ($resource.EndsWith($candidate, [StringComparison]::Ordinal)) {
                $suffix = $candidate; $id = $resource.Substring(0, $resource.Length - $candidate.Length); break
            }
        }
        if ($suffix.Length -eq 0) { throw 's8_probe_refused: list path' }
    }
    $type = Assert-VLiteS8ArmProbeTarget $State $id
    if ($List -and -not (
        ([string]::Equals($type, 'Microsoft.App/containerApps', [StringComparison]::Ordinal) -and [string]::Equals($suffix, '/revisions', [StringComparison]::Ordinal)) -or
        ([string]::Equals($type, 'Microsoft.App/jobs', [StringComparison]::Ordinal) -and [string]::Equals($suffix, '/executions', [StringComparison]::Ordinal)))) {
        throw 's8_probe_refused: list type'
    }
    $query = [Collections.Generic.Dictionary[string,string]]::new([StringComparer]::Ordinal)
    foreach ($pair in $Path.Substring($offset + 1).Split([char]'&')) {
        $parts = $pair.Split([char]'=', 2)
        if ($parts.Count -ne 2 -or $parts[0] -cnotmatch '\A(?:api-version|\$skiptoken|%24skiptoken)\z' -or
            $parts[1] -cnotmatch '\A(?:[A-Za-z0-9._~-]|%[0-9A-Fa-f]{2})+\z') { throw 's8_probe_refused: query' }
        $key = [Uri]::UnescapeDataString($parts[0])
        if ($query.ContainsKey($key)) { throw 's8_probe_refused: duplicate query' }
        $query.Add($key, [Uri]::UnescapeDataString($parts[1]))
    }
    if (-not $query.ContainsKey('api-version') -or
        -not [string]::Equals($query['api-version'], $script:VLiteS8ArmApi[$type], [StringComparison]::Ordinal) -or
        (-not $List -and $query.Count -ne 1)) { throw 's8_probe_refused: api-version' }
    return $resource
}

function ConvertTo-VLiteS8ArmRawReply($Response) {
    $body = ''
    if ($null -ne $Response.Body) { $body = $Response.Body }
    try { $bytes = [Text.UTF8Encoding]::new($false, $true).GetBytes($body) } catch { throw 'ARM response is not valid UTF-8' }
    $headers = @{}
    if ($Response.Headers -is [Collections.IDictionary]) { foreach ($key in @($Response.Headers.Keys)) { $headers[[string]$key] = [string]$Response.Headers[$key] } }
    $errorCode = ''
    try {
        $document = @(ConvertFrom-VLiteS8Json ($body.TrimStart([char]0xfeff)))
        if ($document.Count -eq 1 -and $document[0] -is [Collections.IDictionary] -and
            $document[0].error -is [Collections.IDictionary] -and $document[0].error.code -is [string]) {
            $errorCode = $document[0].error.code
        }
    } catch { }
    return @{ status = $Response.StatusCode; bytes = $bytes; headers = $headers; errorCode = $errorCode }
}

function Get-VLiteS8ArmProbeCreation($State, [string]$Id) {
    # The creation this transport saw confirmed for the exact ID, in this process, or nothing.
    $creation = $null
    if ($State.Created -isnot [Collections.Generic.Dictionary[string, object]] -or -not $State.Created.TryGetValue($Id, [ref]$creation)) { return $null }
    return $creation
}

function Get-VLiteS8ArmProbeCreationMarkers($State, $Request) {
    # ProbeCreation: a local answer, no request to ARM. The markers of the creation ProbePut would send again, for a
    # probe to decide before anything is sent, never the body itself; nothing when this process has none.
    Assert-VLiteS8ArmProbeRequest $Request '' @('action', 'id', 'subscriptionId', 'resourceGroup')
    $null = Assert-VLiteS8ArmProbeTarget $State ([string]$Request.id)
    $creation = Get-VLiteS8ArmProbeCreation $State $Request.id
    if ($null -eq $creation) { return $null }
    return @{ operationId = $creation.operationId; planSha256 = $creation.planSha256; bodySha256 = $creation.bodySha256 }
}

function Wait-VLiteS8ArmProbeOperation($State, $Response) {
    # A 2xx answer is an update ARM took (the conditional ignored). One that names an operation is waited out with
    # GETs only, by Wait-VLiteS8ArmOperation without AllowFailure, so nothing of it still runs when the probe reads the
    # resource after or cleanup comes. A 202 naming none, or a wait that fails for any reason (a foreign or malformed
    # URL is refused before any GET), leaves the outcome unknown, with the reason. Returns nothing for a 200, 201 or
    # 204 that names no operation: it is done.
    $url = $null
    $kind = $null
    if ($Response.Headers -is [Collections.IDictionary]) {
        if ($Response.Headers['Azure-AsyncOperation']) { $url = [string]$Response.Headers['Azure-AsyncOperation']; $kind = 'AzureAsyncOperation' }
        elseif ($Response.Headers['Location']) { $url = [string]$Response.Headers['Location']; $kind = 'Location' }
    }
    if (-not $url) {
        if ($Response.StatusCode -eq 202) { return @{ kind = $null; outcome = 'unknown'; error = 'accepted with no operation header' } }
        return $null
    }
    try { $outcome = Wait-VLiteS8ArmOperation $State $url $kind $Response.Headers }
    catch { return @{ kind = $kind; outcome = 'unknown'; error = $_.Exception.Message } }
    return @{ kind = $kind; outcome = $outcome; error = $null }
}

function Invoke-VLiteS8ArmProbePut($State, $Request) {
    Assert-VLiteS8ArmProbeRequest $Request 'PUT' @('action', 'method', 'id', 'operationId', 'headerName', 'headerValue', 'subscriptionId', 'resourceGroup')
    $null = Assert-VLiteS8ArmProbeTarget $State $Request.id
    $none = [string]::Equals($Request.headerName, 'If-None-Match', [StringComparison]::Ordinal) -and
        [string]::Equals($Request.headerValue, '*', [StringComparison]::Ordinal)
    $match = [string]::Equals($Request.headerName, 'If-Match', [StringComparison]::Ordinal) -and
        [string]::Equals($Request.headerValue, '"vlite-s8-probe-mismatch"', [StringComparison]::Ordinal)
    if (-not ($none -or $match)) { throw 's8_probe_refused: conditional header' }
    # R2b fix (findings 1 and 2): no bytes from the caller. Only an ID this transport created in this process, naming
    # that creation's operation, and only that creation's own body.
    $creation = Get-VLiteS8ArmProbeCreation $State $Request.id
    if ($null -eq $creation) { throw 's8_probe_refused: no creation in this process' }
    if ($Request.operationId -isnot [string] -or $creation.operationId -isnot [string] -or
        -not [string]::Equals($creation.operationId, $Request.operationId, [StringComparison]::Ordinal)) {
        throw 's8_probe_refused: creation operation'
    }
    $headers = @{}; $headers[$Request.headerName] = $Request.headerValue
    # One exchange: never retried or replayed, whatever it answers.
    $response = Invoke-VLiteS8Arm $State 'PUT' (Get-VLiteS8ArmExactPath $Request.id) $creation.body $headers
    $reply = ConvertTo-VLiteS8ArmRawReply $response
    $reply.operation = $null
    if ($response.StatusCode -ge 200 -and $response.StatusCode -le 299) { $reply.operation = Wait-VLiteS8ArmProbeOperation $State $response }
    return $reply
}

function Get-VLiteS8ArmProbeList($State, $Request) {
    Assert-VLiteS8ArmProbeRequest $Request 'GET' @('action', 'method', 'path', 'subscriptionId', 'resourceGroup')
    $endpoint = Get-VLiteS8ArmProbePath $State $Request.path -List
    $next = $Request.path
    $items = [Collections.Generic.List[object]]::new()
    for ($page = 0; $null -ne $next; $page++) {
        if ($page -ge $script:VLiteS8ArmMaxPages) { throw 's8_probe_refused: page limit' }
        $response = Invoke-VLiteS8Arm $State 'GET' $next $null
        if ($response.StatusCode -ne 200) { throw "s8_probe_refused: list HTTP $($response.StatusCode)" }
        $document = Read-VLiteS8ArmDocument $response 'probe list'
        if (-not $document.Contains('value') -or $document.value -isnot [array]) { throw 's8_probe_refused: list page' }
        foreach ($item in $document.value) {
            if ($item -isnot [Collections.IDictionary]) { throw 's8_probe_refused: list item' }
            $items.Add($item)
        }
        $next = $null
        if ($document.Contains('nextLink') -and $null -ne $document.nextLink) {
            $link = $document.nextLink
            if ($link -isnot [string] -or -not $link.StartsWith("$script:VLiteS8ArmHost/", [StringComparison]::Ordinal)) {
                throw 's8_probe_refused: nextLink host'
            }
            $next = $link.Substring($script:VLiteS8ArmHost.Length)
            $nextEndpoint = Get-VLiteS8ArmProbePath $State $next -List
            if (-not [string]::Equals($nextEndpoint, $endpoint, [StringComparison]::Ordinal)) { throw 's8_probe_refused: nextLink endpoint' }
        }
    }
    return $items.ToArray()
}

function Read-VLiteS8ArmRaw($State, [string]$Path) {
    # One admitted GET, answered with its exact bytes: the sender decodes a body strictly
    # (ConvertFrom-VLiteS8ArmBodyBytes), so its strict re-encoding is the octets ARM sent.
    Assert-VLiteS8ArmReadPath $Path
    $response = Invoke-VLiteS8Arm $State 'GET' $Path $null
    $body = ''
    if ($null -ne $response.Body) { $body = $response.Body }
    try { $bytes = [Text.UTF8Encoding]::new($false, $true).GetBytes($body) } catch { throw 'ARM response is not valid UTF-8' }
    $headers = @{}
    if ($response.Headers -is [Collections.IDictionary]) { foreach ($key in @($response.Headers.Keys)) { $headers[[string]$key] = [string]$response.Headers[$key] } }
    return @{ status = $response.StatusCode; bytes = $bytes; headers = $headers }
}

function Test-VLiteS8ArmRevisionActionPath($State, [string]$Path) {
    # Invoke-VLiteS8Arm's own gate for the one other POST: a revision action on a Run fault app's own revision
    # (-RunFaultIds), exactly as Get-VLiteS8ArmRevisionPath writes it. A state with no fault app admits none.
    if ($Path.Length -gt 1024) { return $false }
    foreach ($id in $State['RunFaults']) {
        $name = $id.Substring($id.LastIndexOf([char]'/') + 1)
        $action = '\A' + [regex]::Escape("$id/revisions/$name--") + '[a-z0-9]+(?:-[a-z0-9]+)*/(?:restart|activate|deactivate)\?api-version='
        if ($Path -cmatch ($action + [regex]::Escape($script:VLiteS8ArmApi['Microsoft.App/containerApps']) + '\z')) { return $true }
    }
    return $false
}

function Assert-VLiteS8ArmCampaignRequest($Request, [string[]]$Fields) {
    # The campaign's requests carry exactly these fields, by ordinal name: the dictionary's own keys (F3), so an entry
    # named Count or Keys never stands in for them.
    $allowed = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    foreach ($field in $Fields) { $null = $allowed.Add($field) }
    $names = @($Request.PSBase.Keys)
    if ($names.Count -ne $allowed.Count) { throw 's8_arm_refused: campaign request fields' }
    foreach ($name in $names) {
        if ($name -isnot [string] -or -not $allowed.Contains($name)) { throw 's8_arm_refused: campaign request fields' }
    }
}

function Get-VLiteS8ArmRevisionPath([string]$Id, $Revision, [string]$Suffix) {
    # One revision's action or replicas path on an app: <app ID>/revisions/<revision>/<suffix>, the revision being the
    # app's name, two hyphens and a lower-case suffix, at most 128 characters.
    $name = $Id.Substring($Id.LastIndexOf([char]'/') + 1)
    $grammar = '\A' + [regex]::Escape($name) + '--[a-z0-9]+(?:-[a-z0-9]+)*\z'
    if ($Revision -isnot [string] -or $Revision.Length -gt 128 -or $Revision -cnotmatch $grammar) { throw 's8_arm_refused: revision' }
    return "$Id/revisions/$Revision/$($Suffix)?api-version=$($script:VLiteS8ArmApi['Microsoft.App/containerApps'])"
}

function Invoke-VLiteS8ArmRevisionAction($State, $Request) {
    # RevisionAction: restart, deactivate or activate one revision of a Run fault app. One POST with no body, never
    # replayed; only a transport built with -RunFaultIds takes one.
    Assert-VLiteS8ArmCampaignRequest $Request @('action', 'id', 'revision', 'verb')
    if ($State.RunFaults.Count -eq 0) { throw 's8_arm_refused: revision action: not a Run transport' }
    if ($Request['id'] -isnot [string] -or -not $State.RunFaults.Contains($Request['id'])) { throw 's8_arm_refused: revision action: target' }
    if ($Request['verb'] -isnot [string] -or [Array]::IndexOf([string[]]@('restart', 'activate', 'deactivate'), $Request['verb']) -lt 0) {
        throw 's8_arm_refused: revision action: verb'
    }
    $path = Get-VLiteS8ArmRevisionPath $Request['id'] $Request['revision'] $Request['verb']
    return (ConvertTo-VLiteS8ArmRawReply (Invoke-VLiteS8Arm $State 'POST' $path $null))
}

function Read-VLiteS8ArmReplicas($State, $Request) {
    # ReadReplicas: one GET of one revision's replicas list on an owned container app.
    Assert-VLiteS8ArmCampaignRequest $Request @('action', 'id', 'revision')
    $id = $Request['id']
    if ($id -isnot [string] -or -not $State.Owned.Contains($id) -or
        -not [string]::Equals((Get-VLiteS8ArmType $id), 'Microsoft.App/containerApps', [StringComparison]::Ordinal)) {
        throw 's8_arm_refused: replicas: target'
    }
    $path = Get-VLiteS8ArmRevisionPath $id $Request['revision'] 'replicas'
    return (ConvertTo-VLiteS8ArmRawReply (Invoke-VLiteS8Arm $State 'GET' $path $null))
}

function Get-VLiteS8ArmRunFaultTargets($State, $Request) {
    # RunFaultTargets: the Run fault apps, ordinally sorted, item by item (callers use @()); a local answer.
    Assert-VLiteS8ArmCampaignRequest $Request @('action')
    $targets = [string[]]@($State.RunFaults)
    [Array]::Sort($targets, [StringComparer]::Ordinal)
    return $targets
}

function New-VLiteS8ArmTransport {
    # OwnedIds are the plan's exact resource and grant IDs: the only IDs PUT or DELETE may reach,
    # and, with the originals and both groups, the spellings readback IDs are mapped back to.
    # RunFaultIds (batch 73) are given to Run's transport only: the run's own w0 and gw, the only apps a
    # RevisionAction reaches. Without them, no revision action is admitted.
    param(
        [Parameter(Mandatory)][scriptblock]$Send,
        [Parameter(Mandatory)][string[]]$OwnedIds,
        [string[]]$RunTokens = @(),
        [scriptblock]$Sleep = { param($Seconds) Start-Sleep -Seconds $Seconds },
        [ValidateRange(1, 300)][int]$PollSeconds = 10,
        [ValidateRange(1, 7200)][int]$DeadlineSeconds = 1800,
        [string[]]$RunFaultIds = @()
    )
    $originalIds = @($script:VLiteS8Originals | ForEach-Object { $_.id })
    $owned = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    foreach ($id in $OwnedIds) {
        if ($id -isnot [string] -or -not $id.StartsWith("$script:VLiteS8Root/providers/", [StringComparison]::Ordinal) -or
            $id -cin $originalIds -or -not $owned.Add($id)) { throw 'owned IDs must be distinct run resources under the group' }
        $null = Get-VLiteS8ArmType $id
    }
    $known = @{}
    foreach ($id in @($OwnedIds) + @($script:VLiteS8Root, $script:VLiteS8ManagedGroupId) + $originalIds) {
        $known[$id] = $id
    }
    $knownTypes = @{}
    foreach ($type in @($script:VLiteS8ArmApi.Keys) + @($script:VLiteS8Originals | ForEach-Object { $_.type })) { $knownTypes[$type] = $type }
    foreach ($token in $RunTokens) {
        if ([string]::IsNullOrWhiteSpace($token) -or $token.Length -lt 8) { throw 'run reference tokens must be specific' }
    }
    $runFaults = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    $faultApp = '\A' + [regex]::Escape("$script:VLiteS8Root/providers/Microsoft.App/containerApps/vha-s8-") + '([0-9a-f]{12})-(?:w0|gw)\z'
    foreach ($id in $RunFaultIds) {
        $match = [regex]::Match([string]$id, $faultApp)
        if (-not $match.Success -or -not $owned.Contains($id) -or [Array]::IndexOf([string[]]@($RunTokens), $match.Groups[1].Value) -lt 0 -or
            -not $runFaults.Add($id)) { throw 'run fault IDs must be the run''s own w0 and gw apps' }
    }
    $state = @{ Send = $Send; Owned = $owned; Known = $known; KnownTypes = $knownTypes; RunTokens = @($RunTokens); Sleep = $Sleep
        PollSeconds = $PollSeconds; DeadlineSeconds = $DeadlineSeconds; Operations = @{}; TerminalBodies = @{}
        Settled = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
        Created = [Collections.Generic.Dictionary[string, object]]::new([StringComparer]::Ordinal); RunFaults = $runFaults }
    return {
        param([Collections.IDictionary]$Request)
        if ($Request.action -ceq 'Inventory') { return (Get-VLiteS8ArmInventory $state $Request.environmentId) }
        if ($Request.action -ceq 'PrincipalAssignments') {
            return ,(Get-VLiteS8ArmList $state (Get-VLiteS8PrincipalAssignmentsPath $Request.principalId))
        }
        if ($Request.action -ceq 'GetExact') {
            # A journaled operation (URL and kind) settles before the exact GET. reconcile (S3) reports
            # a terminal failure as operationOutcome = Failed instead of refusing, so the GET decides.
            # settle waits out a create or delete in progress; document adds the response document.
            $url = $Request.operationUrl
            $kind = $Request.operationKind
            if (-not $url -and $state.Operations.ContainsKey($Request.id)) {
                $url = $state.Operations[$Request.id].url; $kind = $state.Operations[$Request.id].kind
            }
            $outcome = $null
            $jobCreate = $Request.jobCreate -eq $true -and (Get-VLiteS8ArmType $Request.id) -ceq 'Microsoft.App/jobs'
            if ($url) {
                $outcome = Wait-VLiteS8ArmOperation $state $url $kind -AllowFailure:($Request.reconcile -eq $true) -JobCreate:$jobCreate
                if ($jobCreate -and $kind -ceq 'AzureAsyncOperation') { $null = & $Request.onTerminal $outcome $state.TerminalBodies[$url] }
                $state.Operations.Remove($Request.id)
            }
            if ($Request.settle -eq $true) { $readback = Wait-VLiteS8ArmSettled $state $Request.id -WithDocument:($Request.document -eq $true) }
            else { $readback = Get-VLiteS8ArmExact $state $Request.id -WithDocument:($Request.document -eq $true) }
            if ($jobCreate -and $url -and $kind -ceq 'Location') {
                $outcome = $readback.provisioningState
                $null = & $Request.onTerminal $outcome $state.TerminalBodies[$url]
            }
            if ($null -ne $outcome) { $readback.operationOutcome = $outcome }
            return $readback
        }
        if ($Request.action -ceq 'CreateExact') { return (Invoke-VLiteS8ArmCreate $state $Request.id $Request.body $Request) }
        if ($Request.action -ceq 'DeleteExact') { return (Invoke-VLiteS8ArmDelete $state $Request.id $Request) }
        if ($Request.action -ceq 'StartJob') { return (Invoke-VLiteS8ArmStart $state $Request.id) }
        if ($Request.action -ceq 'GetExecution') { return (Get-VLiteS8ArmExecution $state $Request.id $Request.name) }
        if ($Request.action -ceq 'WaitExecution') {
            return (Wait-VLiteS8ArmExecution $state $Request.id $Request.name $Request.deadlineSeconds)
        }
        # Lists are returned item by item, so a caller collects them with @().
        if ($Request.action -ceq 'ListExecutions') { return (Get-VLiteS8ArmExecutionList $state $Request.id) }
        if ($Request.action -ceq 'EnvironmentUsages') { return (Get-VLiteS8ArmUsages $state $Request.environmentId) }
        if ([string]::Equals($Request.action, 'ProbePut', [StringComparison]::Ordinal)) { return (Invoke-VLiteS8ArmProbePut $state $Request) }
        if ([string]::Equals($Request.action, 'ProbeCreation', [StringComparison]::Ordinal)) { return (Get-VLiteS8ArmProbeCreationMarkers $state $Request) }
        if ([string]::Equals($Request.action, 'ProbeList', [StringComparison]::Ordinal)) { return (Get-VLiteS8ArmProbeList $state $Request) }
        if ([string]::Equals($Request.action, 'RevisionAction', [StringComparison]::Ordinal)) { return (Invoke-VLiteS8ArmRevisionAction $state $Request) }
        if ([string]::Equals($Request.action, 'ReadReplicas', [StringComparison]::Ordinal)) { return (Read-VLiteS8ArmReplicas $state $Request) }
        if ([string]::Equals($Request.action, 'RunFaultTargets', [StringComparison]::Ordinal)) { return (Get-VLiteS8ArmRunFaultTargets $state $Request) }
        if ($Request.action -ceq 'ReadRaw') {
            $newExact = $Request.path -cmatch '/(?:Microsoft\.ContainerRegistry/registries/[^/?]+|Microsoft\.App/(?:containerApps|jobs)/[^/?]+|Microsoft\.Authorization/roleAssignments/[^/?]+)\?'
            if ($Request.Contains('method') -or $newExact) {
                Assert-VLiteS8ArmProbeRequest $Request 'GET' @('action', 'method', 'path', 'subscriptionId', 'resourceGroup')
                $null = Get-VLiteS8ArmProbePath $state $Request.path
            }
            return (Read-VLiteS8ArmRaw $state $Request.path)
        }
        throw 'unsupported transport request'
    }.GetNewClosure()
}

function ConvertFrom-VLiteS8ArmBodyBytes([byte[]]$Bytes) {
    # Strict UTF-8 (decision 36 amendment 1(f)): invalid bytes refuse instead of decoding to U+FFFD, so a
    # body the C4 collector retains is the exact octets ARM sent. A BOM stays a U+FEFF character.
    try { return [Text.UTF8Encoding]::new($false, $true).GetString($Bytes) } catch { throw 'ARM response is not valid UTF-8' }
}

function Read-VLiteS8BoundedBody($Response, [long]$MaxBytes, [int]$DeadlineMilliseconds, [string]$Oversized) {
    # Coordinator ruling 5 (2026-12-04): the one body read of every live sender (ARM, evidence store, log channel),
    # once its headers are in. The cap is the sender's: a declared length over it refuses with Oversized before any
    # read, and so does the first read past it. The deadline bounds the whole read, the stream's opening included:
    # each step is a task waited on for what is left of the deadline (Task.Wait, the same on both editions). At the
    # deadline the response is disposed, which ends its stream, and the read throws VLiteS8BodyDeadlineError. No
    # message carries a body byte.
    $clock = [Diagnostics.Stopwatch]::StartNew()
    $declared = $Response.Content.Headers.ContentLength
    if ($null -ne $declared -and $declared -gt $MaxBytes) { throw $Oversized }
    $memory = [IO.MemoryStream]::new()
    $buffer = [byte[]]::new(65536)
    $stream = $null
    try {
        $pending = $Response.Content.ReadAsStreamAsync()
        while ($true) {
            # A faulted task is done too: GetResult throws its own exception.
            $done = $true
            try { $done = $pending.Wait([int][Math]::Max(0, $DeadlineMilliseconds - $clock.ElapsedMilliseconds)) } catch { $done = $true }
            if (-not $done) {
                $Response.Dispose()
                throw $script:VLiteS8BodyDeadlineError
            }
            if ($null -eq $stream) { $stream = $pending.GetAwaiter().GetResult() }
            else {
                $read = $pending.GetAwaiter().GetResult()
                if ($read -le 0) { return ,$memory.ToArray() }
                if ($memory.Length + $read -gt $MaxBytes) { throw $Oversized }
                $memory.Write($buffer, 0, $read)
            }
            $pending = $stream.ReadAsync($buffer, 0, $buffer.Length)
        }
    } finally {
        if ($null -ne $stream) { $stream.Dispose() }
        $memory.Dispose()
    }
}

function New-VLiteS8ArmSender {
    # The live Send: an Azure CLI token for the S8 subscription (refreshed every four minutes) and
    # one bounded HttpClient request without redirects, as secret-projection-collection.ps1 does. Its body is read
    # by Read-VLiteS8BoundedBody, within the byte cap and BodyDeadlineMilliseconds (coordinator ruling 5). Handler
    # returns the HttpMessageHandler for one request, and TokenRunner(arguments) returns the token; both exist for the
    # suites, and by default they are the live HttpClientHandler without redirects and the Azure CLI. T2-2 (coordinator,
    # batch 73): a sender missing either seam is a live default, built only under the command line's live switch
    # (Assert-VLiteS8Live, qualify-disposable-writer.ps1). Pre-go lane 1, F1: it is built for exactly one of two uses. -GoMode Image,
    # Rehearsal or Run with the candidate: its first request, before its token, checks the go itself (New-VLiteS8LiveGoCheck,
    # qualify-disposable-writer.ps1). -ReadDelete, for Postflight and Cleanup, which need no go: it sends only GET and
    # DELETE, and refuses anything else before its token. Batch 73 (coordinator ruling 4): only a sender built for the Run
    # go takes a revision action; any other refuses a POST that names a revision, in any case, before its go and token.
    param([ValidateRange(5, 300)][int]$TimeoutSeconds = 60, [scriptblock]$Handler = $null,
        [ValidateRange(1, 300000)][int]$BodyDeadlineMilliseconds = 1000 * $script:VLiteS8ArmBodySeconds,
        [string]$GoMode, [string]$CandidateSha, [switch]$ReadDelete, [scriptblock]$TokenRunner = $null)
    if ([string]::IsNullOrEmpty($GoMode) -eq (-not $ReadDelete)) { throw 's8_arm_refused: a live ARM sender is built either -GoMode or -ReadDelete' }
    if ($ReadDelete) {
        $gate = {
            param([string]$Method, [string]$Path)
            if (-not ([string]::Equals($Method, 'GET', [StringComparison]::Ordinal) -or [string]::Equals($Method, 'DELETE', [StringComparison]::Ordinal))) {
                throw "s8_arm_refused: a read-and-delete sender sends no $Method"
            }
        }
    } else {
        $check = New-VLiteS8LiveGoCheck $GoMode $CandidateSha
        $revisions = [string]::Equals($GoMode, 'Run', [StringComparison]::Ordinal)
        $gate = {
            param([string]$Method, [string]$Path)
            if (-not $revisions -and [string]::Equals($Method, 'POST', [StringComparison]::OrdinalIgnoreCase) -and
                ([string]$Path).IndexOf('/revisions/', [StringComparison]::OrdinalIgnoreCase) -ge 0) {
                throw 's8_arm_refused: a revision action goes only through the Run go''s sender'
            }
            & $check
        }.GetNewClosure()
    }
    if ($null -eq $TokenRunner -or $null -eq $Handler) { Assert-VLiteS8Live 'the ARM sender' }
    if ($null -eq $TokenRunner) {
        $TokenRunner = {
            param([string[]]$Arguments)
            $output = & az @Arguments 2>$null
            if ($LASTEXITCODE -ne 0) { return '' }
            return ($output -join '')
        }
    }
    $limits = @{ Subscription = $script:VLiteS8Subscription; ArmHost = $script:VLiteS8ArmHost; TokenArguments = (Get-VLiteS8ArmTokenArguments)
        MaxBytes = $script:VLiteS8ArmMaxBytes; Timeout = $TimeoutSeconds; Token = $null; TokenAt = [DateTime]::MinValue
        Decode = ${function:ConvertFrom-VLiteS8ArmBodyBytes}; ReadBody = ${function:Read-VLiteS8BoundedBody}
        BodyDeadline = $BodyDeadlineMilliseconds; Handler = $Handler; Gate = $gate; TokenRunner = $TokenRunner }
    return {
        param([string]$Method, [string]$Path, [string]$Body, $Headers = @{})
        & $limits.Gate $Method $Path
        if ($PSVersionTable.PSEdition -ceq 'Desktop') { Add-Type -AssemblyName System.Net.Http }
        if ($null -eq $limits.Token -or ([DateTime]::UtcNow - $limits.TokenAt).TotalMinutes -gt 4) {
            $token = [string](& $limits.TokenRunner $limits.TokenArguments)
            if ([string]::IsNullOrWhiteSpace($token)) { throw 'no ARM token for the S8 subscription' }
            $limits.Token = $token.Trim()
            $limits.TokenAt = [DateTime]::UtcNow
        }
        if ($null -ne $limits.Handler) { $handler = & $limits.Handler }
        else {
            $handler = [Net.Http.HttpClientHandler]::new()
            $handler.AllowAutoRedirect = $false
        }
        $client = [Net.Http.HttpClient]::new($handler)
        $client.Timeout = [TimeSpan]::FromSeconds($limits.Timeout)
        try {
            $request = [Net.Http.HttpRequestMessage]::new([Net.Http.HttpMethod]::new($Method), [Uri]::new($limits.ArmHost + $Path))
            $request.Headers.Authorization = [Net.Http.Headers.AuthenticationHeaderValue]::new('Bearer', $limits.Token)
            $request.Headers.Accept.ParseAdd('application/json')
            foreach ($key in $Headers.Keys) { $null = $request.Headers.TryAddWithoutValidation([string]$key, [string]$Headers[$key]) }
            if (-not [string]::IsNullOrEmpty($Body)) {
                $request.Content = [Net.Http.StringContent]::new($Body, [Text.UTF8Encoding]::new($false), 'application/json')
            } elseif ($Method -ceq 'POST') {
                # A job start has no body; send Content-Length 0, as the Azure CLI's start does.
                $request.Content = [Net.Http.ByteArrayContent]::new([byte[]]::new(0))
            }
            $response = $client.SendAsync($request, [Net.Http.HttpCompletionOption]::ResponseHeadersRead).GetAwaiter().GetResult()
            try {
                $bytes = & $limits.ReadBody $response $limits.MaxBytes $limits.BodyDeadline 'oversized ARM response'
                $responseHeaders = @{}
                foreach ($header in $response.Headers) { $responseHeaders[$header.Key] = $header.Value -join ',' }
                return @{ StatusCode = [int]$response.StatusCode; Body = (& $limits.Decode $bytes); Headers = $responseHeaders }
            } finally { $response.Dispose() }
        } finally { $client.Dispose(); $handler.Dispose() }
    }.GetNewClosure()
}
