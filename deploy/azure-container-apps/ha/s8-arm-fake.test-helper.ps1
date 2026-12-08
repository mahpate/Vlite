#Requires -Version 5.1
<#
Offline Azure Resource Manager stand-in for the DD-009 S8 suites. Dot-source it after
qualify-disposable-writer.ps1. New-VLiteS8FakeArm returns a stateful fake whose Send answers the
requests s8-arm-transport.ps1 makes and nothing else: any other method, path or api-version
throws, so an unexpected request fails the test that made it. Nothing here reaches Azure.

Like ARM, it spells IDs with "resourcegroups" and one resource type in lower case, pages lists
through nextLink, returns inherited management-group and subscription grants from the group-scope
assignment list, reports creates and deletes in progress for a few reads, answers 404 with the
provider's code, and removes children with their parent. An app's or job's readback keeps its
identity, each user-assigned identity keyed in that spelling with its principal and client IDs.

Jobs start (item 5): a POST to a job's start, with no template, adds one execution and answers 202
with no body, like the Location-only response (or 200 naming it, with StartStatus 200). The
execution reads Running for ExecutionPolls exact reads, then ExecutionOutcome. Its template is the
job's containers without their mounts, as JobExecutionContainer has none, and ARM's ephemeral
storage. The reused environment's usages list its consumption-core quota (Usages).
Faults answer instead of a request; an applied fault answers after the request took effect, like a
create whose response was lost. Hooks run an action before a request is answered, or after it
took effect, so a suite can change ARM's state at an exact point.

Its defaults are the live shapes the coordinator's shape probe found (2026-12-08, Q:\Temp\shape-probe-report.md), so every
phase-2, rehearsal and cleanup case runs on them: Microsoft.App spells its systemData times with no offset (M3); an
identity's create answers 201 naming its own path, relative, as its Location (M2); a job's create answers 201 with an
Azure-AsyncOperation whose first poll answers its end (M2, the coordinator's review of 6b82a7a4); a job carries no ETag
(M7), reads back without an env it was created with empty (M5), and its first GET after its delete answers 404
ContainerAppsJobNotFound (M4); the usages carry no unit (M1). AppTimeSuffix, IdentityCreateLocation, JobCreateAsync,
JobEtag and JobDeletedNotFound give the other spellings back, for the cases that pin them.
#>

# The directory every fake identity reports as its tenantId: the run actor's token names the same one (C3's
# directory_id), so a suite's actor probe answers with it.
$script:VLiteS8FakeArmTenant = '72f988bf-86f1-41af-91ab-2d7cd011db47'
$script:VLiteS8FakeArmTypes = [ordered]@{
    'Microsoft.Authorization/roleAssignments' = '/providers/Microsoft\.Authorization/roleAssignments/[^/]+\z'
    'Microsoft.Storage/storageAccounts/blobServices/containers' = '/providers/Microsoft\.Storage/storageAccounts/[^/]+/blobServices/default/containers/[^/]+\z'
    'Microsoft.Storage/storageAccounts' = '/providers/Microsoft\.Storage/storageAccounts/[^/]+\z'
    'Microsoft.App/containerApps' = '/providers/Microsoft\.App/containerApps/[^/]+\z'
    'Microsoft.App/jobs' = '/providers/Microsoft\.App/jobs/[^/]+\z'
    'Microsoft.App/managedEnvironments' = '/providers/Microsoft\.App/managedEnvironments/[^/]+\z'
    'Microsoft.ManagedIdentity/userAssignedIdentities' = '/providers/Microsoft\.ManagedIdentity/userAssignedIdentities/[^/]+\z'
    'Microsoft.ContainerRegistry/registries' = '/providers/Microsoft\.ContainerRegistry/registries/[^/]+\z'
    'Microsoft.Network/networkSecurityGroups' = '/providers/Microsoft\.Network/networkSecurityGroups/[^/]+\z'
    'Microsoft.Network/virtualNetworks' = '/providers/Microsoft\.Network/virtualNetworks/[^/]+\z'
    'Microsoft.OperationalInsights/workspaces' = '/providers/Microsoft\.OperationalInsights/workspaces/[^/]+\z'
}
# The api-versions the transport must use, pinned here independently of s8-arm-transport.ps1.
$script:VLiteS8FakeArmApi = @{
    'Microsoft.App/containerApps' = '2024-03-01'; 'Microsoft.App/jobs' = '2024-03-01'
    'Microsoft.App/managedEnvironments' = '2024-03-01'; 'Microsoft.ManagedIdentity/userAssignedIdentities' = '2023-01-31'
    'Microsoft.Storage/storageAccounts' = '2023-05-01'; 'Microsoft.Storage/storageAccounts/blobServices/containers' = '2023-05-01'
    'Microsoft.ContainerRegistry/registries' = '2023-07-01'; 'Microsoft.Authorization/roleAssignments' = '2022-04-01'
    'Microsoft.Network/networkSecurityGroups' = '2024-05-01'; 'Microsoft.Network/virtualNetworks' = '2024-05-01'
    'Microsoft.OperationalInsights/workspaces' = '2023-09-01'
}
$script:VLiteS8FakeArmAsync = @('Microsoft.App/containerApps', 'Microsoft.App/jobs', 'Microsoft.Storage/storageAccounts',
    'Microsoft.ContainerRegistry/registries')
# The original workspace's customer ID: synthetic (the repository never names the real one), and the qualify
# suite's logWorkspaceCustomerId.
$script:VLiteS8FakeArmWorkspaceCustomer = '3c9f2a7e-5b1d-4e8a-9f06-2d7b4c1e8a53'

function New-VLiteS8FakeArmGuid([string]$Text) {
    $algorithm = [Security.Cryptography.SHA256]::Create()
    try { $hash = $algorithm.ComputeHash([Text.Encoding]::UTF8.GetBytes($Text)) } finally { $algorithm.Dispose() }
    ([guid]::new([byte[]]$hash[0..15])).ToString()
}

function Copy-VLiteS8FakeArmValue($Value) { ConvertFrom-VLiteS8Json (ConvertTo-Json -InputObject $Value -Depth 50) }

function Add-VLiteS8FakeArmItem($Arm, [string]$Id, [string]$Type, $Document) {
    $Arm.Serial++
    $moment = [DateTimeOffset]::Parse('2026-12-03T00:00:00Z').AddSeconds($Arm.Serial)
    # Live, Microsoft.App's systemData times carry no offset (M3), as "2026-12-08T01:36:08.2306127"; AppTimeSuffix 'Z' or
    # '+00:00' gives the other spellings. Every other provider's keep theirs.
    $stamp = $moment.ToString('o')
    if ($Type.StartsWith('Microsoft.App/', [StringComparison]::Ordinal)) {
        $stamp = $moment.UtcDateTime.ToString("yyyy'-'MM'-'dd'T'HH':'mm':'ss'.'fffffff", [Globalization.CultureInfo]::InvariantCulture) + $Arm.AppTimeSuffix
    }
    # Live, a job carries no ETag in its PUT, GET or list (M7); JobEtag gives it one, as a Failed create's retry needs.
    if ($Type -cne 'Microsoft.App/jobs' -or $Arm.JobEtag) { $Document.etag = '"fake-' + $Arm.Serial + '"' }
    $Document.systemData = @{ createdAt = $stamp; lastModifiedAt = $stamp
        createdBy = 'fake-creator'; lastModifiedBy = 'fake-creator'; createdByType = 'Application'; lastModifiedByType = 'Application' }
    $Arm.Items[$Id] = @{ id = $Id; type = $Type; doc = $Document; pending = 0; deleting = -1; outcome = 'Succeeded' }
}

function New-VLiteS8FakeArm {
    $subscription = $script:VLiteS8Subscription
    $managedName = $script:VLiteS8ManagedGroupId.Substring($script:VLiteS8ManagedGroupId.LastIndexOf('/') + 1)
    $arm = @{
        Root = $script:VLiteS8Root
        Items = [Collections.Generic.Dictionary[string, object]]::new([StringComparer]::OrdinalIgnoreCase)
        Groups = [Collections.Generic.List[object]]::new()
        Inherited = [Collections.Generic.List[object]]::new()
        Routes = [Collections.Generic.List[object]]::new()
        Storages = [Collections.Generic.List[object]]::new()
        Dapr = [Collections.Generic.List[object]]::new()
        Requests = [Collections.Generic.List[object]]::new()
        # @{ method; path (-clike pattern); status; body; times; apply (optional) }
        Faults = [Collections.Generic.List[object]]::new()
        # @{ method; path (-clike pattern); times; skip (optional); after (optional); action = { param($Arm) } }
        Hooks = [Collections.Generic.List[object]]::new()
        Usages = [Collections.Generic.List[object]]::new()
        Diagnostics = [Collections.Generic.List[object]]::new()
        ExecutionPolls = 2
        ExecutionOutcome = 'Succeeded'
        ExecutionCount = 0
        StartStatus = 202
        PageSize = 3
        PutDelay = 2
        DeleteDelay = 2
        Outcome = 'Succeeded'
        JobCreateFailures = 0
        JobCreateOperationKind = 'AzureAsyncOperation'
        DeleteOutcome = 'Succeeded'
        # Owner review S1: Container Apps and Jobs deletes answer 202 with a Location header (the
        # Container Apps Delete REST reference); the other async types answer Azure-AsyncOperation.
        DeleteOperationKind = @{ 'Microsoft.App/containerApps' = 'Location'; 'Microsoft.App/jobs' = 'Location' }
        OperationSerial = 0
        ForeignNextLink = $false
        Serial = 0
        EnforceCreate = @{}
        EnforceProbeMatch = @{}
        EnforceDelete = @{}
        OmitSystemData = @{}
        Operations = @{}
        # The live shapes (the header): '' for Microsoft.App's offset-less times; 'self' for an identity create's
        # relative Location naming itself (any other text is sent as it is; nothing sends none); a job create's
        # Azure-AsyncOperation; no job ETag; and how many GETs of a deleted job answer ContainerAppsJobNotFound before
        # ResourceNotFound.
        AppTimeSuffix = ''
        IdentityCreateLocation = 'self'
        JobCreateAsync = $true
        JobEtag = $false
        JobDeletedNotFound = 1
        JobsGone = [Collections.Hashtable]::new([StringComparer]::OrdinalIgnoreCase)
    }
    foreach ($type in $script:VLiteS8FakeArmTypes.Keys) {
        $arm.EnforceCreate[$type] = $true; $arm.EnforceDelete[$type] = $true; $arm.EnforceProbeMatch[$type] = $true
    }
    foreach ($original in $script:VLiteS8Originals) {
        $properties = @{}
        if ($original.type -ceq 'Microsoft.App/managedEnvironments') {
            $qual = $original.id -ceq $script:VLiteS8EnvironmentId
            $properties = @{
                infrastructureResourceGroup = $(if ($qual) { $managedName } else { $null })
                vnetConfiguration = $(if ($qual) { @{ internal = $false; infrastructureSubnetId = "$($script:VLiteS8Root)/providers/Microsoft.Network/virtualNetworks/vlitehaqualvnet1128/subnets/aca-infra" } } else { $null })
                workloadProfiles = @(@{ name = 'Consumption'; workloadProfileType = 'Consumption' })
                # The coordinator's live probe (s8-log-channel.ps1, fact 1): azure-monitor, with no workspace of its own.
                appLogsConfiguration = @{ destination = 'azure-monitor'; logAnalyticsConfiguration = $null }
                zoneRedundant = $false
                peerAuthentication = @{ mtls = @{ enabled = $false } }
            }
        } elseif ($original.type -ceq 'Microsoft.App/containerApps') {
            $properties = @{
                managedEnvironmentId = "$($script:VLiteS8Root)/providers/Microsoft.App/managedEnvironments/vlite-ha-test-env-20261126"
                latestRevisionName = 'vlite-ha-test-20261126--r7'
                template = @{ containers = @(@{ name = 'vlite'; image = "ghcr.io/example/vlite@sha256:$('1' * 64)" }) }
                configuration = @{ activeRevisionsMode = 'Single'; secrets = @(@{ name = 'admin-token' }) }
            }
        } elseif ($original.type -ceq 'Microsoft.Network/networkSecurityGroups') {
            $properties = @{ securityRules = @() }
        } elseif ($original.type -ceq 'Microsoft.Network/virtualNetworks') {
            $properties = @{ addressSpace = @{ addressPrefixes = @('10.0.0.0/16') }
                subnets = @(@{ name = 'aca-infra'; properties = @{ addressPrefix = '10.0.0.0/23'
                    delegations = @(); networkSecurityGroup = @{ id = $script:VLiteS8Originals[3].id } } }) }
        } elseif ($original.type -ceq 'Microsoft.OperationalInsights/workspaces') {
            $properties = @{ sku = @{ name = 'PerGB2018' }; retentionInDays = 30; customerId = $script:VLiteS8FakeArmWorkspaceCustomer }
        }
        Add-VLiteS8FakeArmItem $arm $original.id $original.type @{ name = $original.name; location = 'westus2'
            tags = @{ owner = 'ha' }; properties = $properties }
    }
    $arm.Groups.Add(@{ id = $script:VLiteS8Root; name = $script:VLiteS8Group; location = 'westus2'; tags = @{} })
    $arm.Groups.Add(@{ id = $script:VLiteS8ManagedGroupId; name = $managedName; location = 'westus2'; tags = @{} })
    $arm.Groups.Add(@{ id = "/subscriptions/$subscription/resourceGroups/rg-unrelated"; name = 'rg-unrelated'; location = 'eastus'; tags = @{} })
    $managementGroup = '/providers/Microsoft.Management/managementGroups/mg-fake'
    $arm.Inherited.Add(@{ id = "$managementGroup/providers/Microsoft.Authorization/roleAssignments/11111111-1111-4111-8111-111111111111"
        name = '11111111-1111-4111-8111-111111111111'; type = 'Microsoft.Authorization/roleAssignments'
        properties = @{ scope = $managementGroup; principalId = '22222222-2222-4222-8222-222222222222'; principalType = 'Group'
            roleDefinitionId = "/providers/Microsoft.Authorization/roleDefinitions/acdd72a7-3385-48ef-bd42-f606fba81ae7" } })
    $arm.Inherited.Add(@{ id = "/subscriptions/$subscription/providers/Microsoft.Authorization/roleAssignments/33333333-3333-4333-8333-333333333333"
        name = '33333333-3333-4333-8333-333333333333'; type = 'Microsoft.Authorization/roleAssignments'
        properties = @{ scope = "/subscriptions/$subscription"; principalId = '44444444-4444-4444-8444-444444444444'; principalType = 'User'
            roleDefinitionId = "/subscriptions/$subscription/providers/Microsoft.Authorization/roleDefinitions/b24988ac-6180-42a0-ab88-20f7382dd24c" } })
    $arm.Storages.Add(@{ id = "$($script:VLiteS8EnvironmentId)/storages/qual-share"; name = 'qual-share'
        properties = @{ azureFile = @{ accountName = 'vlitehaqualfiles'; shareName = 'share'; accessMode = 'ReadOnly' } } })
    # The qual environment's one diagnostic setting (s8-log-channel.ps1, fact 1): console logs to the original workspace.
    $workspace = @($script:VLiteS8Originals | Where-Object { $_.type -ceq 'Microsoft.OperationalInsights/workspaces' })[0].id
    $arm.Diagnostics.Add(@{ id = "$($script:VLiteS8EnvironmentId)/providers/microsoft.insights/diagnosticSettings/vlite-ha-qual-env-20261128"
        name = 'vlite-ha-qual-env-20261128'; properties = @{ workspaceId = $workspace
            logs = @(@{ category = 'ContainerAppConsoleLogs'; enabled = $true }, @{ category = 'ContainerAppSystemLogs'; enabled = $true }) } })
    # The Jobs spec's ManagedEnvironmentUsages_List example (api-version 2024-03-01), without its unit: the live service
    # omits it (go-1b's usages-diagnosis.txt, M1).
    $arm.Usages.Add(@{ name = @{ value = 'ManagedEnvironmentConsumptionCores'; localizedValue = 'Managed Environment Consumption Cores' }
        currentValue = 0.5; limit = 10 })
    $arm.Send = { param($Method, $Path, $Body, $Headers) Invoke-VLiteS8FakeArm $arm $Method $Path $Body $Headers }.GetNewClosure()
    return $arm
}

function Get-VLiteS8FakeArmDocument($Item, [string]$State) {
    $doc = Copy-VLiteS8FakeArmValue $Item.doc
    $doc.id = $Item.id -replace '/resourceGroups/', '/resourcegroups/'
    $doc.type = $Item.type
    if ($Item.type -ceq 'Microsoft.ManagedIdentity/userAssignedIdentities') {
        if ($State) { $doc.properties.Remove('principalId'); $doc.properties.Remove('clientId') }
    } elseif ($Item.type -cnotin @('Microsoft.Authorization/roleAssignments', 'Microsoft.Storage/storageAccounts/blobServices/containers')) {
        $doc.properties.provisioningState = $(if ($State) { $State } else { $Item.outcome })
    }
    # Like ACA, responses name an app's or job's secrets but never return their values.
    if ($Item.type -cin @('Microsoft.App/containerApps', 'Microsoft.App/jobs') -and
        $doc.properties.configuration -is [Collections.IDictionary]) {
        foreach ($secret in @($doc.properties.configuration.secrets)) {
            if ($secret -is [Collections.IDictionary]) { $secret.Remove('value') }
        }
    }
    # A job's readback also carries what ARM derives: each container's ephemeral storage and an endpoint. Live, a
    # container created with "env": [] reads back with no env (M5).
    if ($Item.type -ceq 'Microsoft.App/jobs' -and $doc.properties.template -is [Collections.IDictionary]) {
        foreach ($container in @($doc.properties.template.containers)) {
            if ($container -is [Collections.IDictionary] -and $container.resources -is [Collections.IDictionary]) {
                $container.resources.ephemeralStorage = '2Gi'
            }
            Remove-VLiteS8FakeArmEmptyEnv $container
        }
        $doc.properties.eventStreamEndpoint = 'https://westus2.azurecontainerapps.dev/fake/eventstream'
    }
    if ($Item.type -ceq 'Microsoft.App/jobs' -and $Item.outcome -ceq 'Failed' -and $Item.skeleton) {
        $doc.properties.Remove('template')
        if ($doc.properties.configuration -isnot [Collections.IDictionary]) { $doc.properties.configuration = @{} }
        $doc.properties.configuration.triggerType = 'Schedule'
        $doc.properties.configuration.manualTriggerConfig = $null
        $doc.properties.configuration.replicaTimeout = 0
    }
    return $doc
}

function Remove-VLiteS8FakeArmEmptyEnv($Container) {
    if ($Container -is [Collections.IDictionary] -and $Container.Contains('env') -and $Container['env'] -is [array] -and
        $Container['env'].Count -eq 0) { $Container.Remove('env') }
}

function New-VLiteS8FakeArmResponse([int]$Status, $Value) {
    $text = if ($null -eq $Value) { '' } else { ConvertTo-Json -InputObject $Value -Depth 50 -Compress }
    return @{ StatusCode = $Status; Body = $text }
}

function New-VLiteS8FakeArmAbsent($Arm, [string]$Id, [string]$Type) {
    $code = 'ResourceNotFound'
    if ($Type -ceq 'Microsoft.Storage/storageAccounts/blobServices/containers') {
        $account = $Id.Substring(0, $Id.IndexOf('/blobServices/', [StringComparison]::OrdinalIgnoreCase))
        $code = $(if ($Arm.Items.ContainsKey($account)) { 'ContainerNotFound' } else { 'ParentResourceNotFound' })
    } elseif ($Type -ceq 'Microsoft.Authorization/roleAssignments') {
        $scope = $Id.Substring(0, $Id.LastIndexOf('/providers/Microsoft.Authorization/', [StringComparison]::OrdinalIgnoreCase))
        $code = $(if ($Arm.Items.ContainsKey($scope)) { 'RoleAssignmentNotFound' } else { 'ResourceNotFound' })
    }
    return (New-VLiteS8FakeArmResponse 404 @{ error = @{ code = $code; message = "fake ARM: $Id was not found" } })
}

function Remove-VLiteS8FakeArmTree($Arm, [string]$Id) {
    foreach ($key in @($Arm.Items.Keys)) {
        if ($key -ieq $Id -or $key.StartsWith("$Id/", [StringComparison]::OrdinalIgnoreCase)) {
            # Live, a deleted job's first GET answers 404 ContainerAppsJobNotFound, and a later one ResourceNotFound (M4).
            if ($Arm.Items[$key].type -ceq 'Microsoft.App/jobs' -and $Arm.JobDeletedNotFound -gt 0 -and $null -ne $Arm.JobsGone) {
                $Arm.JobsGone[$key] = [int]$Arm.JobDeletedNotFound
            }
            $null = $Arm.Items.Remove($key)
        }
    }
}

function New-VLiteS8FakeArmPage($Arm, [string]$Resource, [string]$Api, [object[]]$Items, [int]$Skip) {
    $page = @($Items | Select-Object -Skip $Skip -First $Arm.PageSize)
    $body = @{ value = $page }
    if ($Skip + $Arm.PageSize -lt $Items.Count) {
        $base = $(if ($Arm.ForeignNextLink) { $Resource -replace '/subscriptions/[^/]+', '/subscriptions/00000000-0000-0000-0000-000000000000' } else { $Resource })
        $body.nextLink = "https://management.azure.com$base" + "?api-version=$Api&%24skiptoken=$($Skip + $Arm.PageSize)"
    }
    return (New-VLiteS8FakeArmResponse 200 $body)
}

function Get-VLiteS8FakeArmAssignment($Item) {
    # One assignment as every list returns it: the document, its scope spelled like its ID.
    $doc = Get-VLiteS8FakeArmDocument $Item $null
    $doc.properties.scope = $doc.properties.scope -replace '/resourceGroups/', '/resourcegroups/'
    return $doc
}

# Built-in role definitions the fake answers by GUID (Role Definitions - Get), with their documented permissions.
$script:VLiteS8FakeArmRoles = @{
    '7f951dda-4ed3-4680-a7ca-43fe172d538d' = @('AcrPull', @('Microsoft.ContainerRegistry/registries/pull/read'), @(), @(), @())
    'ba92f5b4-2d11-453d-a403-e96b0029c9fe' = @('Storage Blob Data Contributor', @('Microsoft.Storage/storageAccounts/blobServices/containers/delete',
        'Microsoft.Storage/storageAccounts/blobServices/containers/read', 'Microsoft.Storage/storageAccounts/blobServices/containers/write',
        'Microsoft.Storage/storageAccounts/blobServices/generateUserDelegationKey/action'), @(),
        @('Microsoft.Storage/storageAccounts/blobServices/containers/blobs/delete', 'Microsoft.Storage/storageAccounts/blobServices/containers/blobs/read',
            'Microsoft.Storage/storageAccounts/blobServices/containers/blobs/write', 'Microsoft.Storage/storageAccounts/blobServices/containers/blobs/move/action',
            'Microsoft.Storage/storageAccounts/blobServices/containers/blobs/add/action'), @())
    '2a2b9908-6ea1-4ae2-8e65-a410df84e7d1' = @('Storage Blob Data Reader', @('Microsoft.Storage/storageAccounts/blobServices/containers/read',
        'Microsoft.Storage/storageAccounts/blobServices/generateUserDelegationKey/action'), @(),
        @('Microsoft.Storage/storageAccounts/blobServices/containers/blobs/read'), @())
    'acdd72a7-3385-48ef-bd42-f606fba81ae7' = @('Reader', @('*/read'), @(), @(), @())
    'b24988ac-6180-42a0-ab88-20f7382dd24c' = @('Contributor', @('*'), @('Microsoft.Authorization/*/Delete', 'Microsoft.Authorization/*/Write',
        'Microsoft.Authorization/elevateAccess/Action'), @(), @())
}

function Get-VLiteS8FakeArmList($Arm, [string]$Resource, $Query = @{}) {
    $environment = $script:VLiteS8EnvironmentId
    if ($Resource -ceq "$($Arm.Root)/resources") {
        return @('2021-04-01', @(foreach ($item in @($Arm.Items.Values)) {
            if ($item.type -cnotin @('Microsoft.Authorization/roleAssignments', 'Microsoft.Storage/storageAccounts/blobServices/containers')) {
                $type = $(if ($item.type -ceq 'Microsoft.OperationalInsights/workspaces') { $item.type.ToLowerInvariant() } else { $item.type })
                @{ id = ($item.id -replace '/resourceGroups/', '/resourcegroups/'); name = $item.doc.name; type = $type
                    location = $item.doc.location; tags = $item.doc.tags }
            }
        }))
    }
    if ($Resource -ceq "/subscriptions/$($script:VLiteS8Subscription)/resourcegroups") {
        return @('2021-04-01', @(foreach ($group in $Arm.Groups) {
            @{ id = ($group.id -replace '/resourceGroups/', '/resourcegroups/'); name = $group.name; location = $group.location; tags = $group.tags }
        }))
    }
    if ($Resource -ceq "$($Arm.Root)/providers/Microsoft.Authorization/roleAssignments") {
        $own = @(foreach ($item in @($Arm.Items.Values)) {
            if ($item.type -ceq 'Microsoft.Authorization/roleAssignments') { Get-VLiteS8FakeArmAssignment $item }
        })
        return @('2022-04-01', @(@($Arm.Inherited) + $own))
    }
    foreach ($pair in @(@('httpRouteConfigs', '2026-07-01', 'Routes'), @('storages', '2024-03-01', 'Storages'),
        @('daprComponents', '2024-03-01', 'Dapr'), @('usages', '2024-03-01', 'Usages'),
        @('providers/Microsoft.Insights/diagnosticSettings', '2021-05-01-preview', 'Diagnostics'))) {
        if ($Resource -ceq "$environment/$($pair[0])") { return @($pair[1], @($Arm[$pair[2]])) }
    }
    # The C4 request matrix (dd009-s8-c4-evidence.md, Requests): the group's workloads, an app's revisions (one per
    # app, on its template), an account's containers and local users, a container's assignments at or above it, an
    # identity's federated credentials and the group's eligible assignments (none). The collector reads workload IDs
    # in the group's own spelling (Get-VLiteS8ArmType), so the workload lists keep it.
    foreach ($kind in @(@('containerApps', 'Microsoft.App/containerApps'), @('jobs', 'Microsoft.App/jobs'))) {
        if ($Resource -ceq "$($Arm.Root)/providers/Microsoft.App/$($kind[0])") {
            return @('2024-03-01', @(foreach ($item in @($Arm.Items.Values)) {
                if ($item.type -ceq $kind[1]) { $doc = Get-VLiteS8FakeArmDocument $item $null; $doc.id = $item.id; $doc }
            }))
        }
    }
    if ($Resource -cmatch '\A(?<app>.+/providers/Microsoft\.App/containerApps/[^/]+)/revisions\z' -and $Arm.Items.ContainsKey($Matches['app'])) {
        $appId = $Matches['app']
        $app = Get-VLiteS8FakeArmDocument $Arm.Items[$appId] $null
        return @('2024-03-01', @(@{ id = "$appId/revisions/$($app.name)--fake1"; name = "$($app.name)--fake1"
            type = 'Microsoft.App/containerApps/revisions'; properties = @{ active = $true; template = $app.properties.template } }))
    }
    if ($Resource -cmatch '\A(?<account>.+/providers/Microsoft\.Storage/storageAccounts/[^/]+)/(?<rest>blobServices/default/containers|localUsers)\z') {
        $account = $Matches['account']
        if ($Matches['rest'] -ceq 'localUsers') { return @('2023-05-01', @()) }
        return @('2023-05-01', @(foreach ($item in @($Arm.Items.Values)) {
            if ($item.type -ceq 'Microsoft.Storage/storageAccounts/blobServices/containers' -and
                $item.id.StartsWith("$account/blobServices/default/containers/", [StringComparison]::OrdinalIgnoreCase)) { Get-VLiteS8FakeArmDocument $item $null }
        }))
    }
    if ($Resource -cmatch '\A(?<scope>.+/providers/Microsoft\.Storage/storageAccounts/[^/]+/blobServices/default/containers/[^/]+)/providers/Microsoft\.Authorization/roleAssignments\z') {
        if ($Query['$filter'] -cne 'atScope()') { throw "fake ARM: a container's assignments are listed atScope(): $Resource" }
        $scope = $Matches['scope']
        $own = @(foreach ($item in @($Arm.Items.Values)) {
            if ($item.type -ceq 'Microsoft.Authorization/roleAssignments') {
                $at = $item.doc.properties.scope
                if ($scope -ieq $at -or $scope.StartsWith("$at/", [StringComparison]::OrdinalIgnoreCase)) { Get-VLiteS8FakeArmAssignment $item }
            }
        })
        return @('2022-04-01', @(@($Arm.Inherited) + $own))
    }
    if ($Resource -ceq "$($Arm.Root)/providers/Microsoft.Authorization/roleEligibilityScheduleInstances") {
        if ($Query['$filter'] -cne 'atScope()') { throw 'fake ARM: eligibility is listed atScope()' }
        return @('2020-10-01', @())
    }
    if ($Resource -cmatch '\A.+/providers/Microsoft\.ManagedIdentity/userAssignedIdentities/[^/]+/federatedIdentityCredentials\z') { return @('2023-01-31', @()) }
    return $null
}

function Invoke-VLiteS8FakeArmHooks($Arm, [string]$Method, [string]$Path, [bool]$After) {
    foreach ($hook in @($Arm.Hooks)) {
        if ([bool]$hook.after -ne $After -or $hook.method -cne $Method -or $Path -cnotlike $hook.path) { continue }
        if ($hook.skip -gt 0) { $hook.skip--; continue }
        if ($hook.times -gt 0) {
            $hook.times--
            $null = & $hook.action $Arm
        }
    }
}

function Invoke-VLiteS8FakeArm($Arm, [string]$Method, [string]$Path, [string]$Body, $Headers = @{}) {
    if ($null -eq $Headers) { $Headers = @{} }
    $Arm.Requests.Add([ordered]@{ method = $Method; path = $Path; body = $Body; headers = $Headers })
    Invoke-VLiteS8FakeArmHooks $Arm $Method $Path $false
    $response = $null
    foreach ($fault in $Arm.Faults) {
        if ($fault.times -gt 0 -and $fault.method -ceq $Method -and $Path -clike $fault.path) {
            $fault.times--
            # An applied fault answers after the request took effect, like a lost response.
            if ($fault.apply) { $null = Invoke-VLiteS8FakeArmRequest $Arm $Method $Path $Body $Headers }
            $response = @{ StatusCode = $fault.status; Body = $fault.body }
            # A fault may name its answer's headers (an operation URL, say), as a live answer carries them.
            if ($fault.headers -is [Collections.IDictionary]) { $response.Headers = $fault.headers }
            break
        }
    }
    if ($null -eq $response) { $response = Invoke-VLiteS8FakeArmRequest $Arm $Method $Path $Body $Headers }
    Invoke-VLiteS8FakeArmHooks $Arm $Method $Path $true
    return $response
}

function Get-VLiteS8FakeArmExecution($Execution) {
    return [ordered]@{ name = $Execution.name; id = $Execution.id; type = 'Microsoft.App/jobs/executions'
        properties = [ordered]@{ status = $Execution.status; startTime = $Execution.startTime; endTime = $Execution.endTime
            template = (Copy-VLiteS8FakeArmValue $Execution.template) } }
}

function Invoke-VLiteS8FakeArmJob($Arm, [string]$Method, [string]$Job, [string]$Rest, $Query, [string]$Body) {
    # A job's start, its executions list and one execution (Jobs_Start, JobsExecutions_List, JobExecution).
    if ($Query['api-version'] -cne $script:VLiteS8FakeArmApi['Microsoft.App/jobs']) {
        throw "fake ARM: wrong api-version $($Query['api-version']) for a job's $Rest"
    }
    if (-not $Arm.Items.ContainsKey($Job)) { return (New-VLiteS8FakeArmAbsent $Arm $Job 'Microsoft.App/jobs') }
    $item = $Arm.Items[$Job]
    if (-not $item.ContainsKey('executions')) { $item.executions = [Collections.Generic.List[object]]::new() }
    $prefix = $item.id -replace '/resourceGroups/', '/resourcegroups/'
    if ($Rest -ceq 'start') {
        if ($Method -cne 'POST') { throw "fake ARM: unexpected method $Method for a job's start" }
        if (-not [string]::IsNullOrEmpty($Body)) { throw 'fake ARM: a job start here carries no template override' }
        $Arm.ExecutionCount++
        $name = '{0}-{1:x7}' -f $item.doc.name, $Arm.ExecutionCount
        # An execution's containers show no mounts or probes (JobExecutionContainer), and ARM adds ephemeral storage.
        $containers = [Collections.Generic.List[object]]::new()
        foreach ($container in @($item.doc.properties.template.containers)) {
            $copy = Copy-VLiteS8FakeArmValue $container
            $copy.Remove('volumeMounts')
            $copy.Remove('probes')
            if ($copy.resources -is [Collections.IDictionary]) { $copy.resources.ephemeralStorage = '2Gi' }
            # Live, an execution of a job created with "env": [] shows no env either (the shape probe's job 1).
            Remove-VLiteS8FakeArmEmptyEnv $copy
            $containers.Add($copy)
        }
        $item.executions.Add(@{ name = $name; id = "$prefix/executions/$name"; reads = $Arm.ExecutionPolls; status = 'Running'
            startTime = '2026-12-03T00:00:00Z'; endTime = $null; template = @{ containers = $containers.ToArray(); initContainers = $null } })
        if ($Arm.StartStatus -eq 200) { return (New-VLiteS8FakeArmResponse 200 @{ name = $name; id = "$prefix/executions/$name" }) }
        return (New-VLiteS8FakeArmResponse 202 $null)
    }
    if ($Method -cne 'GET') { throw "fake ARM: unexpected method $Method for a job's $Rest" }
    if ($Rest -ceq 'executions') {
        $skip = $(if ($Query.ContainsKey('$skiptoken')) { [int]$Query['$skiptoken'] } else { 0 })
        $executions = @(foreach ($execution in $item.executions) { Get-VLiteS8FakeArmExecution $execution })
        return (New-VLiteS8FakeArmPage $Arm "$Job/executions" $script:VLiteS8FakeArmApi['Microsoft.App/jobs'] $executions $skip)
    }
    $name = $Rest.Substring('executions/'.Length)
    $found = @($item.executions | Where-Object { $_.name -ceq $name })
    if ($found.Count -ne 1) {
        return (New-VLiteS8FakeArmResponse 404 @{ error = @{ code = 'ResourceNotFound'; message = "fake ARM: execution $name was not found" } })
    }
    $execution = $found[0]
    if ($execution.status -ceq 'Running') {
        if ($execution.reads -gt 0) { $execution.reads-- }
        else {
            $execution.status = $Arm.ExecutionOutcome
            $execution.endTime = '2026-12-03T00:05:00Z'
        }
    }
    return (New-VLiteS8FakeArmResponse 200 (Get-VLiteS8FakeArmExecution $execution))
}

function Invoke-VLiteS8FakeArmRequest($Arm, [string]$Method, [string]$Path, [string]$Body, $Headers = @{}) {
    if ($null -eq $Headers) { $Headers = @{} }
    $mark = $Path.IndexOf('?')
    if ($mark -lt 0) { throw "fake ARM: request without a query: $Method $Path" }
    $resource = $Path.Substring(0, $mark)
    $query = @{}
    foreach ($pair in $Path.Substring($mark + 1).Split([char]'&')) {
        $parts = $pair.Split([char]'=', 2)
        $query[[Uri]::UnescapeDataString($parts[0])] = [Uri]::UnescapeDataString($parts[1])
    }
    if ($Method -ceq 'GET') {
        if ($Arm.Operations.ContainsKey($Path)) {
            $operation = $Arm.Operations[$Path]
            if ($operation.kind -ceq 'Location') {
                # A Location URL: 202 with no body while running, then 204, or the failure's status.
                if ($operation.remaining -gt 0) { $operation.remaining--; return @{ StatusCode = 202; Body = ''; Headers = @{} } }
                if ($operation.action -ceq 'create') {
                    $Arm.Items[$operation.id].pending = 0
                    return @{ StatusCode = 200; Body = 'operation complete'; Headers = @{} }
                }
                if ($operation.outcome -ceq 'Succeeded') {
                    Remove-VLiteS8FakeArmTree $Arm $operation.id
                    return @{ StatusCode = 204; Body = ''; Headers = @{} }
                }
                return (New-VLiteS8FakeArmResponse 500 @{ error = @{ code = 'OperationFailed' } })
            }
            if ($operation.remaining -gt 0) { $operation.remaining--; return (New-VLiteS8FakeArmResponse 200 @{ status = 'InProgress' }) }
            if ($operation.action -ceq 'create') { $Arm.Items[$operation.id].pending = 0 }
            elseif ($operation.outcome -ceq 'Succeeded') { Remove-VLiteS8FakeArmTree $Arm $operation.id }
            return (New-VLiteS8FakeArmResponse 200 @{ status = $operation.outcome })
        }
        if ($resource -ceq "/subscriptions/$script:VLiteS8Subscription/providers/Microsoft.Authorization/roleAssignments") {
            if ($query['api-version'] -cne '2022-04-01' -or
                $query['$filter'] -cnotmatch "\AprincipalId eq '([0-9a-f]{8}-(?:[0-9a-f]{4}-){3}[0-9a-f]{12})'\z") {
                throw 'fake ARM: invalid principal-scoped list'
            }
            $principal = $Matches[1]
            $all = @($Arm.Inherited) + @(foreach ($item in $Arm.Items.Values) {
                if ($item.type -ceq 'Microsoft.Authorization/roleAssignments') { Get-VLiteS8FakeArmAssignment $item }
            })
            $values = @($all | Where-Object { $_.properties.principalId -ceq $principal })
            $skip = $(if ($query.ContainsKey('$skiptoken')) { [int]$query['$skiptoken'] } else { 0 })
            $page = New-VLiteS8FakeArmPage $Arm $resource '2022-04-01' $values $skip
            if ($page.Body -match 'nextLink') {
                $d = ConvertFrom-VLiteS8Json $page.Body
                $d.nextLink += '&%24filter=' + (ConvertTo-VLiteS8PercentEncoded $query['$filter'])
                $page.Body = ConvertTo-Json -InputObject $d -Depth 50 -Compress
            }
            return $page
        }
        $list = Get-VLiteS8FakeArmList $Arm $resource $query
        if ($null -ne $list) {
            if ($query['api-version'] -cne $list[0]) { throw "fake ARM: wrong api-version $($query['api-version']) for $resource" }
            $skip = $(if ($query.ContainsKey('$skiptoken')) { [int]$query['$skiptoken'] } else { 0 })
            $page = New-VLiteS8FakeArmPage $Arm $resource $list[0] @($list[1]) $skip
            # Like the principal-scoped list, a filtered list's nextLink keeps its filter.
            if ($query.ContainsKey('$filter') -and $page.Body -match 'nextLink') {
                $d = ConvertFrom-VLiteS8Json $page.Body
                $d.nextLink += '&%24filter=' + (ConvertTo-VLiteS8PercentEncoded $query['$filter'])
                $page.Body = ConvertTo-Json -InputObject $d -Depth 50 -Compress
            }
            return $page
        }
        $roleRoot = "/subscriptions/$script:VLiteS8Subscription/providers/Microsoft.Authorization/roleDefinitions/"
        if ($resource.StartsWith($roleRoot, [StringComparison]::Ordinal)) {
            if ($query['api-version'] -cne '2022-04-01') { throw "fake ARM: wrong api-version $($query['api-version']) for a role definition" }
            $guid = $resource.Substring($roleRoot.Length)
            if (-not $script:VLiteS8FakeArmRoles.ContainsKey($guid)) {
                return (New-VLiteS8FakeArmResponse 404 @{ error = @{ code = 'RoleDefinitionDoesNotExist'; message = 'fake ARM: no such role' } })
            }
            $role = $script:VLiteS8FakeArmRoles[$guid]
            return (New-VLiteS8FakeArmResponse 200 @{ id = $resource; name = $guid; type = 'Microsoft.Authorization/roleDefinitions'
                properties = @{ roleName = $role[0]; type = 'BuiltInRole'; assignableScopes = @('/')
                    permissions = @(@{ actions = @($role[1]); notActions = @($role[2]); dataActions = @($role[3]); notDataActions = @($role[4]) }) } })
        }
    }
    $type = $null
    if ($resource -imatch '\A(?<job>.+/providers/Microsoft\.App/jobs/[^/]+)/(?<rest>start|executions(?:/[^/]+)?)\z') {
        $job = $Matches['job']
        $rest = $Matches['rest']
        if ($job.StartsWith("$($Arm.Root)/providers/", [StringComparison]::OrdinalIgnoreCase)) {
            return (Invoke-VLiteS8FakeArmJob $Arm $Method $job $rest $query $Body)
        }
    }
    if ($resource.StartsWith("$($Arm.Root)/providers/", [StringComparison]::OrdinalIgnoreCase)) {
        foreach ($candidate in $script:VLiteS8FakeArmTypes.Keys) {
            if ($resource -imatch $script:VLiteS8FakeArmTypes[$candidate]) { $type = $candidate; break }
        }
    }
    if ($null -eq $type -or -not $script:VLiteS8FakeArmApi.ContainsKey($type)) { throw "fake ARM: unexpected request $Method $Path" }
    if ($query['api-version'] -cne $script:VLiteS8FakeArmApi[$type]) {
        throw "fake ARM: wrong api-version $($query['api-version']) for $type"
    }
    if ($Method -ceq 'GET') {
        if (-not $Arm.Items.ContainsKey($resource)) {
            if ($type -ceq 'Microsoft.App/jobs' -and $null -ne $Arm.JobsGone -and $Arm.JobsGone.ContainsKey($resource) -and $Arm.JobsGone[$resource] -gt 0) {
                $Arm.JobsGone[$resource] = $Arm.JobsGone[$resource] - 1
                $name = $resource.Substring($resource.LastIndexOf('/') + 1)
                return (New-VLiteS8FakeArmResponse 404 @{ error = @{ code = 'ContainerAppsJobNotFound'; message = "Container apps job '$name' was not found." } })
            }
            return (New-VLiteS8FakeArmAbsent $Arm $resource $type)
        }
        $item = $Arm.Items[$resource]
        $state = $null
        if ($item.deleting -gt 0) {
            $item.deleting--
            if ($item.deleting -eq 0) { Remove-VLiteS8FakeArmTree $Arm $item.id }
            $state = 'Deleting'
        } elseif ($item.pending -gt 0) {
            $item.pending--
            $state = 'InProgress'
        }
        $doc = Get-VLiteS8FakeArmDocument $item $state
        if ($Arm.OmitSystemData[$type]) { $doc.Remove('systemData') }
        return (New-VLiteS8FakeArmResponse 200 $doc)
    }
    if ($Method -ceq 'PUT') {
        if ($Arm.Items.ContainsKey($resource) -and $Arm.EnforceProbeMatch[$type] -and $Headers['If-Match'] -and
            -not [string]::Equals($Headers['If-Match'], $Arm.Items[$resource].doc.etag, [StringComparison]::Ordinal)) {
            return (New-VLiteS8FakeArmResponse 412 @{ error = @{ code = 'PreconditionFailed' } })
        }
        if ($Arm.Items.ContainsKey($resource) -and $Arm.EnforceCreate[$type] -and $Headers['If-None-Match'] -ceq '*') {
            return (New-VLiteS8FakeArmResponse 412 @{ error = @{ code = 'PreconditionFailed' } })
        }
        if ([string]::IsNullOrEmpty($Body)) { throw 'fake ARM: PUT without a body' }
        $request = ConvertFrom-VLiteS8Json $Body
        if ($request -isnot [Collections.IDictionary]) { throw 'fake ARM: PUT body is not an object' }
        $name = $resource.Substring($resource.LastIndexOf('/') + 1)
        $properties = $(if ($request.properties -is [Collections.IDictionary]) { $request.properties } else { @{} })
        $tags = $(if ($request.tags -is [Collections.IDictionary]) { $request.tags } else { @{} })
        $pending = $(if ($type -cin $script:VLiteS8FakeArmAsync) { $Arm.PutDelay } else { 0 })
        if ($type -ceq 'Microsoft.ManagedIdentity/userAssignedIdentities') {
            $properties.principalId = New-VLiteS8FakeArmGuid "principal|$name"
            $properties.clientId = New-VLiteS8FakeArmGuid "client|$name"
            $properties.tenantId = $script:VLiteS8FakeArmTenant
            $pending = $Arm.PutDelay
        } elseif ($type -ceq 'Microsoft.Authorization/roleAssignments') {
            $properties.scope = $resource.Substring(0, $resource.LastIndexOf('/providers/Microsoft.Authorization/', [StringComparison]::OrdinalIgnoreCase))
        }
        $existed = $Arm.Items.ContainsKey($resource)
        if ($null -ne $Arm.JobsGone) { $Arm.JobsGone.Remove($resource) }
        $oldStamp = if ($existed) { Copy-VLiteS8FakeArmValue $Arm.Items[$resource].doc.systemData } else { $null }
        $doc = @{ name = $name; location = $request.location; tags = $tags; properties = $properties }
        if ($type -cin @('Microsoft.App/containerApps', 'Microsoft.App/jobs') -and $request.identity -is [Collections.IDictionary]) {
            $identity = @{ type = $request.identity.type }
            if ($request.identity.userAssignedIdentities -is [Collections.IDictionary]) {
                $assigned = @{}
                foreach ($key in @($request.identity.userAssignedIdentities.Keys)) {
                    $leaf = ([string]$key).Substring(([string]$key).LastIndexOf('/') + 1)
                    $assigned[([string]$key -replace '/resourceGroups/', '/resourcegroups/')] = @{
                        principalId = (New-VLiteS8FakeArmGuid "principal|$leaf"); clientId = (New-VLiteS8FakeArmGuid "client|$leaf") }
                }
                $identity.userAssignedIdentities = $assigned
            }
            $doc.identity = $identity
        }
        Add-VLiteS8FakeArmItem $Arm $resource $type $doc
        if ($existed) {
            foreach ($field in @('createdAt', 'createdBy', 'createdByType')) { $Arm.Items[$resource].doc.systemData[$field] = $oldStamp[$field] }
        }
        $Arm.Items[$resource].pending = $pending
        $Arm.Items[$resource].outcome = $Arm.Outcome
        if ($type -ceq 'Microsoft.App/jobs' -and $Arm.JobCreateFailures -gt 0) {
            $Arm.JobCreateFailures--
            $Arm.Items[$resource].outcome = 'Failed'
            $Arm.Items[$resource].skeleton = $true
            $Arm.OperationSerial++
            $operationPath = "/subscriptions/$script:VLiteS8Subscription/providers/Microsoft.Test/operations/$($Arm.OperationSerial)?api-version=2024-01-01"
            $Arm.Operations[$operationPath] = @{ id = $resource; remaining = $pending; outcome = 'Failed'; kind = $Arm.JobCreateOperationKind; action = 'create' }
            $header = if ($Arm.JobCreateOperationKind -ceq 'Location') { 'Location' } else { 'Azure-AsyncOperation' }
            return @{ StatusCode = 202; Body = ''; Headers = @{ $header = "https://management.azure.com$operationPath" } }
        }
        $state = $(if ($pending -gt 0) { 'InProgress' } else { $null })
        $response = New-VLiteS8FakeArmResponse $(if ($existed) { 200 } else { 201 }) (Get-VLiteS8FakeArmDocument $Arm.Items[$resource] $state)
        # Live, a job's create answers 201 with an Azure-AsyncOperation, its body InProgress, and the operation's first
        # poll answers its end (samples\job-put.json and job-op-poll1.json; M2, the coordinator's review of 6b82a7a4).
        if ($type -ceq 'Microsoft.App/jobs' -and -not $existed -and $Arm.JobCreateAsync) {
            $Arm.OperationSerial++
            $operationPath = "/subscriptions/$script:VLiteS8Subscription/providers/Microsoft.Test/operations/$($Arm.OperationSerial)?api-version=2024-01-01"
            $Arm.Operations[$operationPath] = @{ id = $resource; remaining = 0; outcome = $Arm.Items[$resource].outcome; kind = 'AzureAsyncOperation'; action = 'create' }
            $response.Headers = @{ 'Azure-AsyncOperation' = "https://management.azure.com$operationPath" }
        }
        # Live, an identity's create answers 201 with its own path, relative, as its Location and no Azure-AsyncOperation;
        # its re-PUT answers 200 with neither (M2).
        if ($type -ceq 'Microsoft.ManagedIdentity/userAssignedIdentities' -and -not $existed -and $Arm.IdentityCreateLocation) {
            $location = [string]$Arm.IdentityCreateLocation
            if ($location -ceq 'self') { $location = $resource -replace '/resourceGroups/', '/resourcegroups/' }
            $response.Headers = @{ Location = $location }
        }
        return $response
    }
    if ($Method -ceq 'DELETE') {
        if (-not $Arm.Items.ContainsKey($resource)) { return (New-VLiteS8FakeArmResponse 204 $null) }
        $item = $Arm.Items[$resource]
        if ($Arm.EnforceDelete[$type] -and $Headers['If-Match'] -and $Headers['If-Match'] -cne $item.doc.etag) {
            return (New-VLiteS8FakeArmResponse 412 @{ error = @{ code = 'PreconditionFailed' } })
        }
        if ($type -cnotin $script:VLiteS8FakeArmAsync -or $Arm.DeleteDelay -le 0) {
            Remove-VLiteS8FakeArmTree $Arm $item.id
            return (New-VLiteS8FakeArmResponse 200 $null)
        }
        $Arm.OperationSerial++
        $operationPath = "/subscriptions/$script:VLiteS8Subscription/providers/Microsoft.Test/operations/$($Arm.OperationSerial)?api-version=2024-01-01"
        $kind = $(if ($Arm.DeleteOperationKind[$type]) { $Arm.DeleteOperationKind[$type] } else { 'AzureAsyncOperation' })
        $Arm.Operations[$operationPath] = @{ id = $resource; remaining = $Arm.DeleteDelay; outcome = $Arm.DeleteOutcome; kind = $kind }
        $response = New-VLiteS8FakeArmResponse 202 $null
        $header = $(if ($kind -ceq 'Location') { 'Location' } else { 'Azure-AsyncOperation' })
        $response.Headers = @{ $header = "https://management.azure.com$operationPath"; 'Retry-After' = '1' }
        return $response
    }
    throw "fake ARM: unexpected method $Method"
}
