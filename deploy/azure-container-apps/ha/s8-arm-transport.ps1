#Requires -Version 5.1
<#
DD-009 S8 Azure transport (coordinator decisions 20(e) and 21, gaps G9 and G10).

The harness asks for four exact operations: Inventory, GetExact(id), CreateExact(id, body) and
DeleteExact(id). New-VLiteS8ArmTransport maps them to ARM requests through an injected
Send(method, path, body) that returns @{ StatusCode = <int>; Body = <string> }, so the suites run
it against a fake and never reach Azure. The live Send (New-VLiteS8ArmSender) follows the
repository's existing way (secret-projection-collection.ps1): an Azure CLI token for the explicit
S8 subscription, then bounded HttpClient requests to management.azure.com. Request bodies, and
any secret values in them, stay in memory: they never reach a command line or a file.

Every path is under the S8 subscription; PUT and DELETE only reach the exact plan-owned IDs the
transport was built with, never an original or the reused environment. Inventory follows
decision 20(e):
- resources: every resource in the group (the seven originals at baseline);
- groups: the target group plus every ME_ group in the subscription;
- assignments: the role assignments at or under the group, as `az role assignment list
  --resource-group` reports them. The group-scope list also returns inherited management-group
  and subscription grants; they are out of scope, so they are dropped;
- routes, storages and Dapr components of the reused environment. A storage or component that
  names a run resource is a shared reference; all of them, with both original environments and
  the original app, form the safety projection that cleanup and postflight compare.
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
}
$script:VLiteS8ArmListApi = '2021-04-01'
# route-inventory-collection.ps1 reads httpRouteConfigs with this version.
$script:VLiteS8ArmRouteApi = '2026-07-01'
# A 404 with one of these codes is an absence; ResourceGroupNotFound and any other code refuse.
$script:VLiteS8ArmAbsentCodes = @('ResourceNotFound', 'ParentResourceNotFound', 'ContainerNotFound', 'RoleAssignmentNotFound')
$script:VLiteS8ArmMaxPages = 50
$script:VLiteS8ArmMaxBytes = 16MB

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
    return "$($Id)?api-version=$($script:VLiteS8ArmApi[(Get-VLiteS8ArmType $Id)])"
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
    # The originals an Inventory reads one by one after its lists: both environments, then the app.
    return @(@($script:VLiteS8Originals | Where-Object { $_.type -ceq 'Microsoft.App/managedEnvironments' }) +
        @($script:VLiteS8Originals | Where-Object { $_.type -ceq 'Microsoft.App/containerApps' }) | ForEach-Object { $_.id })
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

function Invoke-VLiteS8Arm($State, [string]$Method, [string]$Path, [string]$Body) {
    if ($Method -cnotin @('GET', 'PUT', 'DELETE')) { throw 'unsupported ARM method' }
    if (-not $Path.StartsWith("/subscriptions/$script:VLiteS8Subscription/", [StringComparison]::Ordinal) -or
        $Path -match '[\s#\\]') { throw 'ARM path outside the S8 subscription' }
    if ($Method -cne 'GET' -and -not $Path.StartsWith("$script:VLiteS8Root/providers/", [StringComparison]::Ordinal)) {
        throw 'ARM write outside the S8 resource group'
    }
    if (($Method -ceq 'PUT') -ne ($null -ne $Body -and $Body.Length -gt 0)) { throw 'only a PUT carries a body' }
    $response = & $State.Send $Method $Path $Body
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

function Get-VLiteS8ArmList($State, [string]$Path) {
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
            if ($item -isnot [Collections.IDictionary] -or $item.id -isnot [string]) { throw 'malformed ARM list item' }
            $items.Add($item)
        }
        $next = $null
        if ($document.Contains('nextLink') -and $null -ne $document.nextLink) {
            $link = [string]$document.nextLink
            if (-not $link.StartsWith("$script:VLiteS8ArmHost/subscriptions/$script:VLiteS8Subscription/", [StringComparison]::Ordinal)) {
                throw 'ARM nextLink outside the S8 subscription'
            }
            $next = $link.Substring($script:VLiteS8ArmHost.Length)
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

function Get-VLiteS8ArmProjection($Value) {
    return (Get-VLiteS8Sha256 ([Text.Encoding]::UTF8.GetBytes((ConvertTo-VLiteS8Canonical $Value))))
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
        @{ id = $id; type = $type; name = [string]$item.name; tags = (ConvertTo-VLiteS8ArmTags $item.tags) }
    })
    $groups = @(foreach ($item in (Get-VLiteS8ArmList $State $lists[1])) {
        if ([string]$item.name -ieq $script:VLiteS8Group -or [string]$item.name -clike 'ME_*') {
            @{ id = (Resolve-VLiteS8ArmId $State $item.id); name = [string]$item.name; tags = (ConvertTo-VLiteS8ArmTags $item.tags) }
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
    return [ordered]@{ complete = $true; resources = $resources; groups = $groups; assignments = $assignments
        routes = $routes; sharedReferences = $shared.ToArray()
        safety = [ordered]@{ environments = $environments; environmentAttachments = $sortedAttached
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

function Get-VLiteS8ArmExact($State, [string]$Id) {
    $type = Get-VLiteS8ArmType $Id
    $response = Invoke-VLiteS8Arm $State 'GET' (Get-VLiteS8ArmExactPath $Id) $null
    if ($response.StatusCode -eq 404) {
        $code = Get-VLiteS8ArmErrorCode $response.Body
        if ($code -cin $script:VLiteS8ArmAbsentCodes) { return [ordered]@{ id = $Id; status = 'Absent'; settled = $true } }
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
    return [ordered]@{ id = $Id; status = 'Present'; settled = $settled; provisioningState = $state
        operationId = $markers.operationId; planSha256 = $markers.planSha256; bodySha256 = $markers.bodySha256; tags = $tags
        principalId = $properties.principalId; clientId = $properties.clientId
        roleDefinitionId = $properties.roleDefinitionId; scope = $properties.scope }
}

function Wait-VLiteS8ArmState($State, [string]$Id, [string]$Want) {
    $polls = [Math]::Max(1, [int][Math]::Ceiling($State.DeadlineSeconds / $State.PollSeconds))
    for ($attempt = 0; $attempt -le $polls; $attempt++) {
        $readback = Get-VLiteS8ArmExact $State $Id
        if ($readback.status -ceq $Want -and $readback.settled -eq $true) { return $readback }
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

function Invoke-VLiteS8ArmCreate($State, [string]$Id, [string]$Body) {
    $type = Assert-VLiteS8ArmOwned $State $Id
    if ([string]::IsNullOrEmpty($Body)) { throw 'CreateExact needs a body' }
    $response = Invoke-VLiteS8Arm $State 'PUT' (Get-VLiteS8ArmExactPath $Id) $Body
    if ($response.StatusCode -notin @(200, 201, 202)) {
        throw "CreateExact failed: HTTP $($response.StatusCode) $(Get-VLiteS8ArmErrorCode $response.Body)"
    }
    return (Wait-VLiteS8ArmState $State $Id 'Present')
}

function Invoke-VLiteS8ArmDelete($State, [string]$Id) {
    $type = Assert-VLiteS8ArmOwned $State $Id
    $response = Invoke-VLiteS8Arm $State 'DELETE' (Get-VLiteS8ArmExactPath $Id) $null
    $absent = $response.StatusCode -eq 404 -and (Get-VLiteS8ArmErrorCode $response.Body) -cin $script:VLiteS8ArmAbsentCodes
    if ($response.StatusCode -notin @(200, 202, 204) -and -not $absent) {
        throw "DeleteExact failed: HTTP $($response.StatusCode) $(Get-VLiteS8ArmErrorCode $response.Body)"
    }
    return (Wait-VLiteS8ArmState $State $Id 'Absent')
}

function New-VLiteS8ArmTransport {
    # OwnedIds are the plan's exact resource and grant IDs: the only IDs PUT or DELETE may reach,
    # and, with the originals and both groups, the spellings readback IDs are mapped back to.
    param(
        [Parameter(Mandatory)][scriptblock]$Send,
        [Parameter(Mandatory)][string[]]$OwnedIds,
        [string[]]$RunTokens = @(),
        [scriptblock]$Sleep = { param($Seconds) Start-Sleep -Seconds $Seconds },
        [ValidateRange(1, 300)][int]$PollSeconds = 10,
        [ValidateRange(1, 7200)][int]$DeadlineSeconds = 1800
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
    $state = @{ Send = $Send; Owned = $owned; Known = $known; KnownTypes = $knownTypes; RunTokens = @($RunTokens); Sleep = $Sleep
        PollSeconds = $PollSeconds; DeadlineSeconds = $DeadlineSeconds }
    return {
        param([Collections.IDictionary]$Request)
        if ($Request.action -ceq 'Inventory') { return (Get-VLiteS8ArmInventory $state $Request.environmentId) }
        if ($Request.action -ceq 'GetExact') { return (Get-VLiteS8ArmExact $state $Request.id) }
        if ($Request.action -ceq 'CreateExact') { return (Invoke-VLiteS8ArmCreate $state $Request.id $Request.body) }
        if ($Request.action -ceq 'DeleteExact') { return (Invoke-VLiteS8ArmDelete $state $Request.id) }
        throw 'unsupported transport request'
    }.GetNewClosure()
}

function New-VLiteS8ArmSender {
    # The live Send: an Azure CLI token for the S8 subscription (refreshed every four minutes) and
    # one bounded HttpClient request without redirects, as secret-projection-collection.ps1 does.
    param([ValidateRange(5, 300)][int]$TimeoutSeconds = 60)
    $limits = @{ Subscription = $script:VLiteS8Subscription; ArmHost = $script:VLiteS8ArmHost; TokenArguments = (Get-VLiteS8ArmTokenArguments)
        MaxBytes = $script:VLiteS8ArmMaxBytes; Timeout = $TimeoutSeconds; Token = $null; TokenAt = [DateTime]::MinValue }
    return {
        param([string]$Method, [string]$Path, [string]$Body)
        if ($PSVersionTable.PSEdition -ceq 'Desktop') { Add-Type -AssemblyName System.Net.Http }
        if ($null -eq $limits.Token -or ([DateTime]::UtcNow - $limits.TokenAt).TotalMinutes -gt 4) {
            $output = & az @($limits.TokenArguments) 2>$null
            if ($LASTEXITCODE -ne 0 -or [string]::IsNullOrWhiteSpace(($output -join ''))) { throw 'no ARM token for the S8 subscription' }
            $limits.Token = ($output -join '').Trim()
            $limits.TokenAt = [DateTime]::UtcNow
        }
        $handler = [Net.Http.HttpClientHandler]::new()
        $handler.AllowAutoRedirect = $false
        $client = [Net.Http.HttpClient]::new($handler)
        $client.Timeout = [TimeSpan]::FromSeconds($limits.Timeout)
        try {
            $request = [Net.Http.HttpRequestMessage]::new([Net.Http.HttpMethod]::new($Method), [Uri]::new($limits.ArmHost + $Path))
            $request.Headers.Authorization = [Net.Http.Headers.AuthenticationHeaderValue]::new('Bearer', $limits.Token)
            $request.Headers.Accept.ParseAdd('application/json')
            if (-not [string]::IsNullOrEmpty($Body)) {
                $request.Content = [Net.Http.StringContent]::new($Body, [Text.UTF8Encoding]::new($false), 'application/json')
            }
            $response = $client.SendAsync($request, [Net.Http.HttpCompletionOption]::ResponseHeadersRead).GetAwaiter().GetResult()
            try {
                $length = $response.Content.Headers.ContentLength
                if ($null -ne $length -and $length -gt $limits.MaxBytes) { throw 'oversized ARM response' }
                $stream = $response.Content.ReadAsStreamAsync().GetAwaiter().GetResult()
                $memory = [IO.MemoryStream]::new()
                $buffer = New-Object byte[] 8192
                try {
                    while ($true) {
                        $read = $stream.Read($buffer, 0, $buffer.Length)
                        if ($read -eq 0) { break }
                        if ($memory.Length + $read -gt $limits.MaxBytes) { throw 'oversized ARM response' }
                        $memory.Write($buffer, 0, $read)
                    }
                    return @{ StatusCode = [int]$response.StatusCode; Body = [Text.Encoding]::UTF8.GetString($memory.ToArray()) }
                } finally { $memory.Dispose(); $stream.Dispose() }
            } finally { $response.Dispose() }
        } finally { $client.Dispose(); $handler.Dispose() }
    }.GetNewClosure()
}
