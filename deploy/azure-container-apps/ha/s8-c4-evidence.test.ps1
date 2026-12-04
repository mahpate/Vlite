#Requires -Version 5.1
param([switch]$Mutants)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 's8-c4-evidence.ps1')
$script:Checks = 0
function Assert($Value, [string]$Message) {
    $script:Checks++
    if (-not $Value) { throw $Message }
}
function Refuses([scriptblock]$Action, [string]$Rule) {
    $message = ''
    try { & $Action | Out-Null } catch { $message = $_.Exception.Message }
    Assert ($message -ceq "s8_c4_refused: $Rule") "Expected $Rule, got '$message'"
}
function Copy-Value($Value) { ConvertFrom-VLiteS8Json (ConvertTo-VLiteS8Canonical $Value) }
function New-Fixture {
    $ids = Get-VLiteS8RunIds '0123456789ab'
    $expected = @{
        runId = '0123456789ab'; subscriptionId = $script:VLiteS8Subscription; resourceGroupId = $script:VLiteS8Root
        directoryId = '11111111-1111-1111-1111-111111111111'; accountId = $ids.account
        archiveContainerId = $ids.containers['s8-data']; evidenceContainerId = "$($ids.account)/blobServices/default/containers/s8-evidence"
        identities = @{ w0 = $ids.identities.w0; gw = $ids.identities.gw; drv = $ids.identities.drv }
        apps = @{ w0 = $ids.apps.w0; gw = $ids.apps.gw }
        jobs = @("$($ids.job)-seed", "$($ids.job)-suffix")
        imageDigest = 'sha256:' + ('a' * 64); binarySha256 = 'b' * 64
        candidateCommit = 'c' * 40; harnessCommit = 'd' * 40; templates = @{}
        runActorObjectId = '22222222-2222-2222-2222-222222222222'
        originals = @($script:VLiteS8Originals | ForEach-Object { $_.id })
    }
    $expected.containerIds = @($ids.containers.Values) + @($expected.evidenceContainerId)
    $principals = @{ run = $expected.runActorObjectId }
    $documents = @{}
    foreach ($role in @('w0', 'gw', 'drv')) {
        $principals[$role] = New-VLiteS8Guid "principal-$role"
        $documents[$expected.identities[$role]] = @{ id = $expected.identities[$role]; name = "fixture-id-$role"
            properties = @{ principalId = $principals[$role]; clientId = (New-VLiteS8Guid "client-$role"); tenantId = $expected.directoryId } }
    }
    $baseGrants = Get-VLiteS8PlanGrants $expected.runId
    $grants = @($baseGrants | Where-Object { $_.assigneeRole -cne 'w1' })
    foreach ($role in @('w0', 'drv', 'run')) {
        $roleName = 'Storage Blob Data Reader'
        if ($role -ceq 'run') { $roleName = 'Storage Blob Data Contributor' }
        $guid = New-VLiteS8Guid "evidence-$role"
        $grants += @{ id = "$($expected.evidenceContainerId)/providers/Microsoft.Authorization/roleAssignments/$guid"
            scope = $expected.evidenceContainerId; assigneeRole = $role
            roleDefinitionId = "/subscriptions/$script:VLiteS8Subscription/providers/Microsoft.Authorization/roleDefinitions/$($script:VLiteS8BuiltInRoles[$roleName])" }
    }
    $expected.grants = $grants
    $ledger = @(foreach ($grant in $grants) {
        @{ resourceId = $grant.id; principalId = $principals[$grant.assigneeRole]; scope = $grant.scope
            roleDefinitionId = $grant.roleDefinitionId; conditionSha256 = $null; result = 'Confirmed' }
    })
    $assignments = @(foreach ($grant in $grants) {
        @{ id = $grant.id; properties = @{ scope = $grant.scope; roleDefinitionId = $grant.roleDefinitionId
            principalId = $principals[$grant.assigneeRole]; principalType = 'ServicePrincipal' } }
    })
    $bypass = @(foreach ($n in 1..4) {
        $scope = "/subscriptions/$script:VLiteS8Subscription"
        if ($n -eq 2) { $scope = '/providers/Microsoft.Management/managementGroups/fixture' }
        $roleGuid = $script:VLiteS8BuiltInRoles['Storage Blob Data Reader']
        if ($n -eq 2) { $roleGuid = New-VLiteS8Guid 'owner' }
        if ($n -eq 4) { $roleGuid = New-VLiteS8Guid 'unresolved' }
        $p = @{ scope = $scope; principalId = (New-VLiteS8Guid "bypass-$n"); principalType = 'Group'
            roleDefinitionId = "/subscriptions/$script:VLiteS8Subscription/providers/Microsoft.Authorization/roleDefinitions/$roleGuid" }
        if ($n -eq 2) { $p.principalId = $expected.runActorObjectId; $p.principalType = 'ServicePrincipal' }
        if ($n -eq 3) { $p.condition = 'fixture condition'; $p.conditionVersion = '2.0' }
        @{ id = "$scope/providers/Microsoft.Authorization/roleAssignments/$(New-VLiteS8Guid "bypass-assignment-$n")"; properties = $p }
    })
    $blob = 'Microsoft.Storage/storageAccounts/blobServices/containers/blobs/'
    foreach ($pair in @(@('Storage Blob Data Reader', @($blob + 'read')), @('Storage Blob Data Contributor', @(($blob + 'read'), ($blob + 'write'))), @('AcrPull', @()))) {
        $id = "/subscriptions/$script:VLiteS8Subscription/providers/Microsoft.Authorization/roleDefinitions/$($script:VLiteS8BuiltInRoles[$pair[0]])"
        $documents[$id] = @{ id = $id; properties = @{ permissions = @(@{ actions = @(); notActions = @(); dataActions = @($pair[1]); notDataActions = @() }) } }
    }
    $ownerId = $bypass[1].properties.roleDefinitionId
    $documents[$ownerId] = @{ id = $ownerId; properties = @{ permissions = @(@{ actions = @('*'); notActions = @(); dataActions = @(); notDataActions = @() }) } }
    $documents[$ids.account] = @{ id = $ids.account; properties = @{ allowSharedKeyAccess = $false; allowBlobPublicAccess = $false } }
    foreach ($id in $expected.containerIds) { $documents[$id] = @{ id = $id; properties = @{ publicAccess = 'None' } } }
    $workloads = @()
    foreach ($role in @('w0', 'gw', 'drv')) {
        $targets = @($expected.apps[$role])
        if ($role -ceq 'drv') { $targets = $expected.jobs }
        foreach ($id in $targets) {
            $template = @{ containers = @(@{ name = 'main'; image = "$($ids.loginServer)/$script:VLiteS8ImageRepository@$($expected.imageDigest)"
                command = @('vlite'); args = @('--serve-mode', 'writer'); env = @(@{ name = 'CONFIG' })
                volumeMounts = @(@{ volumeName = 'data'; mountPath = '/data' }) })
                initContainers = @(); volumes = @(@{ name = 'data'; storageType = 'EmptyDir' }) }
            $expected.templates[$id] = Get-VLiteS8C4Projection $template
            $workloads += @{ id = $id; name = ($id.Split('/')[-1]); identity = @{ type = 'UserAssigned'; userAssignedIdentities = @{ $expected.identities[$role] = @{} } }
                properties = @{ template = $template } }
        }
    }
    $lists = @{}
    $lists[(Get-VLiteS8C4Path 'resources' $expected.resourceGroupId)] = @($documents.Values | Where-Object { $_.id -like '*userAssignedIdentities*' }) + $workloads
    $lists[(Get-VLiteS8C4Path 'rg-assignments' $expected.resourceGroupId)] = $assignments + $bypass
    $lists[(Get-VLiteS8C4Path 'eligibility' $expected.resourceGroupId)] = @()
    $lists[(Get-VLiteS8C4Path 'containers' $ids.account)] = @($expected.containerIds | ForEach-Object { $documents[$_] })
    $lists[(Get-VLiteS8C4Path 'local-users' $ids.account)] = @()
    $lists[(Get-VLiteS8C4Path 'apps' $expected.resourceGroupId)] = @($workloads | Where-Object { $_.id -like '*containerApps*' })
    $lists[(Get-VLiteS8C4Path 'jobs' $expected.resourceGroupId)] = @($workloads | Where-Object { $_.id -like '*Microsoft.App/jobs*' })
    foreach ($id in $expected.containerIds) {
        $lists[(Get-VLiteS8C4Path 'container-assignments' $id)] = @($assignments | Where-Object { $_.properties.scope -eq $id }) + $bypass
    }
    foreach ($role in @('w0', 'gw', 'drv')) {
        $lists[(Get-VLiteS8PrincipalAssignmentsPath $principals[$role])] = @($assignments | Where-Object { $_.properties.principalId -eq $principals[$role] })
        $lists[(Get-VLiteS8C4Path 'federation' $expected.identities[$role])] = @()
    }
    foreach ($workload in $workloads) {
        $kind = 'revisions'
        if ($workload.id -like '*Microsoft.App/jobs*') { $kind = 'executions' }
        $lists[(Get-VLiteS8C4Path $kind $workload.id)] = @(foreach ($n in 1..2) {
            @{ id = "$($workload.id)/$kind/$n"; properties = @{ template = (Copy-Value $workload.properties.template) } }
        })
    }
    $fixture = @{ Expected = $expected; Ledger = $ledger; Documents = $documents; Lists = $lists; Faults = @{}
        Requests = [Collections.Generic.List[object]]::new(); Paged = (Get-VLiteS8C4Path 'rg-assignments' $expected.resourceGroupId) }
    $armHost = $script:VLiteS8ArmHost
    $send = {
        param($Method, $Path, $Body, $Headers)
        $fixture.Requests.Add(@{ method = $Method; path = $Path })
        if ($fixture.Faults.ContainsKey($Path)) { return $fixture.Faults[$Path] }
        $base = $Path -replace '&%24skiptoken=second$', ''
        if ($fixture.Lists.ContainsKey($base)) {
            $items = @($fixture.Lists[$base])
            $page = @{ value = $items }
            if ($base -ceq $fixture.Paged -and $items.Count -gt 1) {
                if ($base -ceq $Path) {
                    $page.value = @($items[0]); $page.nextLink = "$armHost$base&%24skiptoken=second"
                } else { $page.value = @($items | Select-Object -Skip 1) }
            }
            return @{ StatusCode = 200; Body = (ConvertTo-VLiteS8Canonical $page); Headers = @{} }
        }
        $id = $Path.Split('?')[0]
        if ($fixture.Documents.ContainsKey($id)) {
            return @{ StatusCode = 200; Body = (ConvertTo-VLiteS8Canonical $fixture.Documents[$id]); Headers = @{} }
        }
        return @{ StatusCode = 404; Body = '{"error":{"code":"ResourceNotFound"}}'; Headers = @{} }
    }.GetNewClosure()
    $fixture.State = @{ Send = $send }
    return $fixture
}
function Observe($Fixture) { Invoke-VLiteS8C4Collect $Fixture.State $Fixture.Expected }
function Evaluate($Fixture) { Test-VLiteS8C4 (Observe $Fixture) $Fixture.Expected $Fixture.Ledger }
function Finding($Evaluation, [string]$Code, [string]$Disposition) {
    Assert (@($Evaluation.findings | Where-Object { $_.code -ceq $Code -and $_.disposition -ceq $Disposition }).Count -gt 0) "Missing $Code/$Disposition"
}
function Check-Mutation([scriptblock]$Change, [string]$Code, [string]$Disposition = 'refuse') {
    $f = New-Fixture
    & $Change $f
    Finding (Evaluate $f) $Code $Disposition
}

$f = New-Fixture
$observations = Observe $f
$evaluation = Test-VLiteS8C4 $observations $f.Expected $f.Ledger
Assert ($evaluation.result -ceq 'CANDIDATE') "baseline: $(ConvertTo-VLiteS8Canonical $evaluation.findings)"
Assert ($evaluation.bypass.Count -eq 4) 'retain all bypass principals'
Assert (@($evaluation.bypass | Where-Object { $_.capability -ceq 'Unknown' }).Count -eq 1) 'unresolved bypass role is Unknown'
Assert (@($evaluation.bypass | Where-Object { $_.conditional -and $_.capability -ceq 'DirectRead' }).Count -eq 1) 'condition never lowers capability'
Assert (@($f.Requests | Where-Object { $_.path -like '*skiptoken=second' }).Count -eq 1) 'nextLink consumed'
Assert (@($f.Requests | Where-Object { $_.method -cne 'GET' }).Count -eq 0) 'collector GET only'
$roleRequests = @($f.Requests | Where-Object { $_.path -clike '*roleDefinitions/*' })
Assert (@($roleRequests.path | Select-Object -Unique).Count -eq $roleRequests.Count) 'role definitions fetched once'
$sent = @{ count = 0 }
$guard = New-VLiteS8C4State { param($Method, $Path, $Body, $Headers) $sent.count++; @{ StatusCode = 200; Body = '{}'; Headers = @{} } }.GetNewClosure()
Refuses { & $guard.Send 'DELETE' "$script:VLiteS8Root/resources?api-version=2021-04-01" $null @{} } 'non-GET'
Assert ($sent.count -eq 0) 'non-GET never sent'
foreach ($bad in @([double]1, [decimal]1, -1, [long]9007199254740992, "bad`n", [char]'a', $null, @{ x = $null }, @{ ([string][char]233) = 1 })) {
    Refuses { ConvertTo-VLiteS8C4Canonical $bad } 'canonical-profile'
}
Assert ((ConvertTo-VLiteS8C4Canonical @{ z = 2; a = 1 }) -ceq '{"a":1,"z":2}') 'ordinal sorted canonical keys'
Assert ((ConvertTo-VLiteS8C4Canonical @([long]9007199254740991, $true)) -ceq '[9007199254740991,true]') 'safe integer and bool'
# Independent .NET vector: 8-byte big-endian lengths, ASCII domain "test", bytes "abc".
$vector = [byte[]]@(0,0,0,0,0,0,0,4,116,101,115,116,0,0,0,0,0,0,0,3,97,98,99)
$sha = [Security.Cryptography.SHA256]::Create()
try { $independent = ([BitConverter]::ToString($sha.ComputeHash($vector))).Replace('-', '').ToLowerInvariant() } finally { $sha.Dispose() }
Assert ($independent -ceq 'c47a230abe5a4fb0bb509492d2c8118a4991dc96dfde58dce8a3459621719552') 'independent fixed digest vector'
Assert ((Get-VLiteS8C4Digest 'test' ([Text.Encoding]::UTF8.GetBytes('abc'))) -ceq $independent) 'framed digest vector'
$read = 'Microsoft.Storage/storageAccounts/blobServices/containers/blobs/read'
$definition = @{ properties = @{ permissions = @(
    @{ actions = @(); notActions = @(); dataActions = @('Microsoft.Storage/*'); notDataActions = @($read) },
    @{ actions = @(); notActions = @(); dataActions = @($read); notDataActions = @() }) } }
Assert ((Get-VLiteS8C4Capability $definition).capability -ceq 'DirectRead') 'notDataActions local to block'
Assert ((Get-VLiteS8C4Capability $null).capability -ceq 'Unknown') 'unresolvable role Unknown'
Assert ((Get-VLiteS8C4Capability @{ properties = @{ permissions = @(@{ dataActions = @($read) }) } }).capability -ceq 'Unknown') 'malformed role Unknown'
foreach ($action in @('*', 'Microsoft.Storage/storageAccounts/write', 'Microsoft.Storage/storageAccounts/listKeys/action',
    'Microsoft.Storage/storageAccounts/listAccountSas/action', 'Microsoft.Storage/storageAccounts/listServiceSas/action',
    'Microsoft.Storage/storageAccounts/blobServices/generateUserDelegationKey/action', 'Microsoft.Authorization/roleAssignments/write')) {
    $role = @{ properties = @{ permissions = @(@{ actions = @($action); notActions = @(); dataActions = @(); notDataActions = @() }) } }
    Assert ((Get-VLiteS8C4Capability $role).capability -ceq 'CanObtainRead') "acquisition $action"
    $role.properties.permissions[0].notActions = @($action)
    Assert ((Get-VLiteS8C4Capability $role).capability -ceq 'None') "exclusion $action"
}
Check-Mutation { param($f) $f.Ledger[0].result = 'Unknown' } 'c4_ledger_unsettled' 'pending'
Check-Mutation { param($f) $f.Documents.Remove($f.Expected.grants[0].roleDefinitionId) } 'c4_role_unknown' 'pending'
Check-Mutation { param($f) $p = Get-VLiteS8C4Path 'rg-assignments' $f.Expected.resourceGroupId; $extra = Copy-Value $f.Lists[$p][0]; $extra.id += '-extra'; $f.Lists[$p] += $extra } 'c4_unledgered_assignment'
Check-Mutation { param($f) $f.Ledger[0].principalId = New-VLiteS8Guid 'wrong' } 'c4_grant_mismatch'
Check-Mutation { param($f) $p = Get-VLiteS8C4Path 'eligibility' $f.Expected.resourceGroupId; $f.Lists[$p] = @(@{ id = "$($f.Expected.resourceGroupId)/eligible"; properties = @{ scope = $f.Expected.resourceGroupId; principalId = $f.Expected.runActorObjectId; roleDefinitionId = $f.Expected.grants[0].roleDefinitionId } }) } 'c4_unledgered_eligibility'
foreach ($args in @(@('--reader-apply-file', '/file'), @('--serve-mode', 'reader'), @('--serve-mode=reader'), @('vlite --serve-mode reader'))) {
    $replacement = $args
    Check-Mutation { param($f) $p = Get-VLiteS8C4Path 'revisions' $f.Expected.apps.w0; $f.Lists[$p][0].properties.template.containers[0].args = $replacement } 'c4_reader_configuration'
}
Check-Mutation { param($f) $p = Get-VLiteS8C4Path 'resources' $f.Expected.resourceGroupId; $f.Lists[$p] += @{ id = "$($f.Expected.identities.w0)-w1"; name = 'fixture-id-w1'; type = 'Microsoft.ManagedIdentity/userAssignedIdentities' } } 'c4_w1_present'
Check-Mutation { param($f) $id = $f.Documents[$f.Expected.identities.w0].properties.principalId; $p = Get-VLiteS8PrincipalAssignmentsPath $id; $extra = Copy-Value $f.Lists[$p][0]; $extra.properties.scope = "/subscriptions/$script:VLiteS8Subscription"; $extra.id = "$($extra.properties.scope)/providers/Microsoft.Authorization/roleAssignments/$(New-VLiteS8Guid 'extra')"; $f.Lists[$p] += $extra } 'c4_protocol_identity_extra_grant'
Check-Mutation { param($f) $p = Get-VLiteS8C4Path 'federation' $f.Expected.identities.drv; $f.Lists[$p] = @(@{ id = "$($f.Expected.identities.drv)/federatedIdentityCredentials/extra" }) } 'c4_protocol_identity_federated'
Check-Mutation { param($f) $p = Get-VLiteS8C4Path 'jobs' $f.Expected.resourceGroupId; $f.Lists[$p][0].identity.userAssignedIdentities[$f.Expected.identities.w0] = @{} } 'c4_identity_attachment'
Check-Mutation { param($f) $p = Get-VLiteS8C4Path 'apps' $f.Expected.resourceGroupId; $f.Lists[$p][0].identity.type = 'SystemAssigned, UserAssigned' } 'c4_identity_attachment'
Check-Mutation { param($f) $p = Get-VLiteS8C4Path 'rg-assignments' $f.Expected.resourceGroupId; $f.Lists[$p][0].properties.principalId = $f.Documents[$f.Expected.identities.gw].properties.principalId; $f.Lists[$p][0].properties.scope = $f.Expected.archiveContainerId } 'c4_gw_archive_grant'
Check-Mutation { param($f) $p = Get-VLiteS8C4Path 'revisions' $f.Expected.apps.w0; $f.Lists[$p][0].properties.template.containers[0].command = @('old-revision-drift') } 'c4_template_drift'
Check-Mutation { param($f) $p = Get-VLiteS8C4Path 'executions' $f.Expected.jobs[0]; $f.Lists[$p][0].properties.template.containers[0].args = @('execution-override') } 'c4_template_drift'
Check-Mutation { param($f) $p = Get-VLiteS8C4Path 'revisions' $f.Expected.apps.w0; $f.Lists[$p][0].properties.template.containers[0].image = 'foreign/repository@sha256:wrong' } 'c4_image_drift'
Check-Mutation { param($f) $p = Get-VLiteS8C4Path 'apps' $f.Expected.resourceGroupId; $w = Copy-Value $f.Lists[$p][0]; $w.id += '-foreign'; $f.Lists[$p] += $w } 'c4_unadmitted_workload'
Check-Mutation { param($f) $p = Get-VLiteS8C4Path 'resources' $f.Expected.resourceGroupId; $f.Lists[$p] += @{ id = "$($f.Expected.jobs[0])-foreign" } } 'c4_unadmitted_workload'
Check-Mutation { param($f) $p = Get-VLiteS8C4Path 'apps' $f.Expected.resourceGroupId; $f.Lists[$p][0].id = '/malformed' } 'c4_scan_incomplete' 'pending'
Check-Mutation { param($f) $p = Get-VLiteS8C4Path 'apps' $f.Expected.resourceGroupId; $f.Lists[$p][0].properties.Remove('template') } 'c4_scan_incomplete' 'pending'
Check-Mutation { param($f) $f.Documents[$f.Expected.accountId].properties.allowSharedKeyAccess = $null } 'c4_storage_posture'
Check-Mutation { param($f) $f.Documents[$f.Expected.accountId].properties.allowBlobPublicAccess = $true } 'c4_storage_posture'
foreach ($flag in @('isLocalUserEnabled', 'isSftpEnabled', 'isHnsEnabled')) {
    $field = $flag
    Check-Mutation { param($f) $f.Documents[$f.Expected.accountId].properties[$field] = $true } 'c4_storage_posture'
}
Check-Mutation { param($f) $p = Get-VLiteS8C4Path 'local-users' $f.Expected.accountId; $f.Lists[$p] = @(@{ id = "$($f.Expected.accountId)/localUsers/user" }) } 'c4_storage_posture'
Check-Mutation { param($f) $f.Documents[$f.Expected.archiveContainerId].properties.publicAccess = 'Blob' } 'c4_storage_posture'
Check-Mutation { param($f) $p = Get-VLiteS8C4Path 'containers' $f.Expected.accountId; $f.Lists[$p] = @($f.Lists[$p] | Select-Object -Skip 1) } 'c4_storage_posture'
Check-Mutation { param($f) $p = Get-VLiteS8C4Path 'rg-assignments' $f.Expected.resourceGroupId; $a = @($f.Lists[$p] | Where-Object { $_.properties.scope -eq $f.Expected.evidenceContainerId -and $_.properties.principalId -eq $f.Documents[$f.Expected.identities.drv].properties.principalId })[0]; $a.properties.roleDefinitionId = $a.properties.roleDefinitionId.Replace($script:VLiteS8BuiltInRoles['Storage Blob Data Reader'], $script:VLiteS8BuiltInRoles['Storage Blob Data Contributor']) } 'c4_evidence_writer'
foreach ($fault in @(@{ StatusCode = 403; Body = '{"error":{"code":"Forbidden"}}'; Headers = @{} }, @{ StatusCode = 200; Body = '{"value":'; Headers = @{} })) {
    $response = $fault
    Check-Mutation { param($f) $p = Get-VLiteS8C4Path 'local-users' $f.Expected.accountId; $f.Faults[$p] = $response } 'c4_scan_incomplete' 'pending'
}
foreach ($scan in $observations.scans) {
    if ($scan.kind -clike 'role-definition:*') { continue }
    $request = ConvertFrom-VLiteS8Json ([Text.Encoding]::UTF8.GetString($observations.artifacts[$scan.request_sha256]))
    $blocked = New-Fixture
    $blocked.Faults[$request.path] = @{ StatusCode = 403; Body = '{"error":{"code":"Forbidden"}}'; Headers = @{} }
    $unavailable = Evaluate $blocked
    Assert ($unavailable.result -ceq 'INCOMPLETE') "403 must be INCOMPLETE for $($scan.kind): $(ConvertTo-VLiteS8Canonical $unavailable.findings)"
}
$limited = New-Fixture
$oldLimit = $script:VLiteS8ArmMaxPages
try {
    $script:VLiteS8ArmMaxPages = 1
    Assert ((Evaluate $limited).result -ceq 'INCOMPLETE') 'page-limit truncation must be INCOMPLETE'
} finally { $script:VLiteS8ArmMaxPages = $oldLimit }
$f = New-Fixture
$bytes = [Text.Encoding]::UTF8.GetBytes("ledger-original`n")
$policy = New-VLiteS8C4Artifact ([Text.Encoding]::UTF8.GetBytes('policy')) 'text/plain' @{}
$foundation = New-VLiteS8C4Foundation $f.State $f.Expected $f.Ledger $bytes $policy
$parsed = ConvertFrom-VLiteS8C4Packet $foundation.Bytes
Assert ($parsed.result -ceq 'CANDIDATE') 'foundation roundtrip'
foreach ($raw in @('{"schema":"one","schema":"two"}', '{"schema":"one","s\u0063hema":"two"}',
    ([Text.Encoding]::UTF8.GetString($foundation.Bytes) + "`n"))) {
    Refuses { ConvertFrom-VLiteS8C4Packet ([Text.Encoding]::UTF8.GetBytes($raw)) } 'packet-schema'
}
$stage = @{ kind = 'seed-preflight'; seed_intent = $policy; seed_receipt = $policy }
$live = New-VLiteS8C4Live $f.State $f.Expected $f.Ledger $bytes $foundation $stage
$live2 = New-VLiteS8C4Live $f.State $f.Expected $f.Ledger $bytes $foundation $stage
$parsedLive = ConvertFrom-VLiteS8C4Packet $live.Bytes
Assert ($parsedLive.schema -ceq 'vlite.s8-c4-live/1') 'live roundtrip'
Assert ($parsedLive.invocation_id -cne (ConvertFrom-VLiteS8C4Packet $live2.Bytes).invocation_id) 'fresh invocation IDs'
$unknown = Copy-Value $parsed; $unknown.extra = 1
Refuses { ConvertFrom-VLiteS8C4Packet ([Text.Encoding]::UTF8.GetBytes((ConvertTo-VLiteS8Canonical $unknown))) } 'packet-schema'
$unknown = Copy-Value $parsed; $unknown.binding.principals.run.extra = 1
Refuses { ConvertFrom-VLiteS8C4Packet ([Text.Encoding]::UTF8.GetBytes((ConvertTo-VLiteS8Canonical $unknown))) } 'packet-schema'
$unknown = Copy-Value $parsed; $unknown.ledger.raw_sha256 = @($unknown.ledger.raw_sha256)
Refuses { ConvertFrom-VLiteS8C4Packet ([Text.Encoding]::UTF8.GetBytes((ConvertTo-VLiteS8Canonical $unknown))) } 'packet-schema'
$changed = Copy-Value $f.Expected; $changed.binarySha256 = 'f' * 64
Refuses { New-VLiteS8C4Live $f.State $changed $f.Ledger $bytes $foundation $stage } 'c4_binding_mismatch'
Refuses { New-VLiteS8C4Live $f.State $f.Expected $f.Ledger $bytes $foundation @{ kind = 'suffix-live'; operation_id = 'op'; attempt_id = 'attempt'; reservation = $policy } } 'stage'
Refuses { New-VLiteS8C4Live $f.State $f.Expected $f.Ledger $bytes $foundation @{ kind = 'suffix-live'; operation_id = 'op'; attempt_id = 'attempt'; fence = 0; reservation = $policy } } 'stage'
$rewritten = [byte[]]$bytes.Clone()
$rewritten[0] = [byte][char]'X'
Refuses { New-VLiteS8C4Live $f.State $f.Expected $f.Ledger $rewritten $foundation $stage } 'c4_ledger_rewritten'
$suffix = @{ kind = 'suffix-live'; operation_id = 'op'; attempt_id = 'attempt'; fence = 1; reservation = $policy }
$appended = [Text.Encoding]::UTF8.GetBytes("ledger-original`nappended`n")
$null = New-VLiteS8C4Live $f.State $f.Expected $f.Ledger $appended $foundation $suffix
Assert ($true) 'ledger append and suffix stage accepted'
$summary = Format-VLiteS8C4Summary $foundation
foreach ($b in $evaluation.bypass) {
    Assert (-not $summary.Contains($b.principalId)) 'summary must not contain bypass principal'
    Assert (-not $summary.Contains($b.principalType)) 'summary must not contain bypass type'
}
Assert (-not $summary.Contains('Storage Blob Data Reader') -and -not $summary.Contains('Owner')) 'summary no role names'
$directory = Join-Path ([IO.Path]::GetTempPath()) ('vlite-c4-' + [guid]::NewGuid().ToString('N'))
try {
    Save-VLiteS8C4Evidence $foundation $directory
    Assert ([IO.File]::Exists((Join-Path $directory 'packet.json'))) 'saved packet'
    Assert ([IO.File]::Exists((Join-Path $directory 'bypass.json'))) 'saved protected bypass'
    Refuses { Save-VLiteS8C4Evidence $foundation $PSScriptRoot } 'external-directory'
} finally {
    if ([IO.Directory]::Exists($directory)) { Remove-Item -LiteralPath $directory -Recurse -Force }
}
Write-Output "s8-c4-evidence: $script:Checks checks passed"

if ($Mutants) {
    $changes = @(
        @('C01', 's8-c4-evidence.ps1', "if (`$Method -cne 'GET') { throw 's8_c4_refused: non-GET' }", ''),
        @('C02', 's8-c4-evidence.ps1', 'if (-not $latest.ContainsKey($assignment.id) -or $assignment.id -inotIn @($Expected.grants | ForEach-Object { $_.id }))', 'if ($false)'),
        @('C03', 's8-c4-evidence.ps1', '$conditional = -not [string]::IsNullOrEmpty($p.condition)', 'if ($cap.capability -ceq ''DirectRead'') { Add-VLiteS8C4Finding $findings ''c4_reader_configuration'' ''refuse'' $entry.id }; $conditional = -not [string]::IsNullOrEmpty($p.condition)'),
        @('C04', 's8-c4-evidence.ps1', 'foreach ($item in $data[$key]) {', 'foreach ($item in $(if ($key -clike ''revisions:*'') { @($data[$key] | Select-Object -Last 1) } else { $data[$key] })) {'),
        @('C05', 's8-c4-evidence.ps1', 'foreach ($item in $data[$key]) {', 'if ($key -clike ''executions:*'') { continue }; foreach ($item in $data[$key]) {'),
        @('C06', 's8-c4-evidence.ps1', '$bad = $false', '$attachments = @($attachments | Where-Object { $_ -ine $Expected.identities.w0 -or $role -ceq ''w0'' }); $bad = $false'),
        @('C07', 's8-c4-evidence.ps1', '$p.allowSharedKeyAccess -isnot [bool] -or $p.allowSharedKeyAccess -ne $false', '$p.allowSharedKeyAccess -eq $true'),
        @('C08', 's8-c4-evidence.ps1', '$null = Read-VLiteS8C4Scan $context ''local-users'' (Get-VLiteS8C4Path ''local-users'' $Expected.accountId) -List', '$context.data[''local-users''] = @()'),
        @('C09', 's8-c4-evidence.ps1', "if (`$container.properties.publicAccess -cne 'None')", 'if ($false)'),
        @('C10', 's8-arm-transport.ps1', '$next = $link.Substring($script:VLiteS8ArmHost.Length)', '$next = $null'),
        @('C11', 's8-c4-evidence.ps1', 'return $response', 'if ($response.StatusCode -eq 403) { return @{ StatusCode = 200; Body = ''{"value":[]}''; Headers = @{} } }; return $response'),
        @('C12', 's8-c4-evidence.ps1', 'Add-VLiteS8C4Finding $findings ''c4_w1_present'' ''refuse'' $item.id', '$null = $item.id'),
        @('C13', 's8-c4-evidence.ps1', "if (`$container.Contains('image') -and `$container.image -cne `$image)", 'if ($false)'),
        @('C14', 's8-c4-evidence.ps1', '$conditional = -not [string]::IsNullOrEmpty($p.condition)', '$conditional = -not [string]::IsNullOrEmpty($p.condition); if ($conditional) { $cap.capability = ''None'' }'),
        @('C15', 's8-c4-evidence.ps1', '$unknown = @{ capability = ''Unknown''; write = $false }', '$unknown = @{ capability = ''None''; write = $false }'),
        @('C16', 's8-c4-evidence.ps1', '$block.dataActions $block.notDataActions', '$block.dataActions @($RoleDefinition.properties.permissions | ForEach-Object { $_.notDataActions })'),
        @('C17', 's8-c4-evidence.ps1', '$stream.Write($length, 0, 8)', ''),
        @('C18', 'qualify-disposable-writer.ps1', '[Array]::Sort($keys, [StringComparer]::Ordinal)', '[Array]::Sort($keys, [StringComparer]::Ordinal); [Array]::Reverse($keys)'),
        @('C19', 's8-c4-evidence.ps1', '$Value -is [int] -or $Value -is [long]', '$Value -is [int] -or $Value -is [long] -or $Value -is [double]'),
        @('C20', 's8-c4-evidence.ps1', 'return ($lines -join "`n")', '$lines += $Evidence.Bypass[0].principalId; return ($lines -join "`n")'),
        @('C21', 's8-c4-evidence.ps1', "if (`$bindingDigest -cne `$foundationPacket.binding_digest)", 'if ($false)'),
        @('C22', 's8-c4-evidence.ps1', 'Add-VLiteS8C4Finding $findings ''c4_protocol_identity_extra_grant'' ''refuse'' $assignment.id', '$null = $assignment.id'),
        @('C23', 's8-c4-evidence.ps1', 'Add-VLiteS8C4Finding $findings ''c4_protocol_identity_federated'' ''refuse'' $id', '$null = $id'),
        @('C24', 's8-c4-evidence.ps1', 'Add-VLiteS8C4Finding $findings ''c4_evidence_writer'' ''refuse'' $assignment.id', '$null = $assignment.id'),
        @('C25', 's8-c4-evidence.ps1', "if (`$LedgerBytes[`$i] -ne `$original[`$i])", 'if ($false)')
    )
    $scratch = Join-Path ([IO.Path]::GetTempPath()) ('vlite-c4-mutants-' + [guid]::NewGuid().ToString('N'))
    $null = [IO.Directory]::CreateDirectory($scratch)
    try {
        $shell = (Get-Process -Id $PID).Path
        foreach ($change in ((,@('C00', '', '', '')) + $changes)) {
            $directory = Join-Path (Join-Path $scratch $change[0]) 'deploy\azure-container-apps\ha'
            $null = [IO.Directory]::CreateDirectory($directory)
            Copy-Item -Path (Join-Path $PSScriptRoot '*.ps1') -Destination $directory
            if ($change[0] -cne 'C00') {
                $path = Join-Path $directory $change[1]
                $source = [IO.File]::ReadAllText($path)
                if (-not $source.Contains($change[2])) { throw "Mutant $($change[0]) target missing: $($change[2])" }
                [IO.File]::WriteAllText($path, $source.Replace($change[2], $change[3]), [Text.UTF8Encoding]::new($false))
            }
            $process = [Diagnostics.Process]::new()
            $process.StartInfo.FileName = $shell
            $process.StartInfo.Arguments = '-NoProfile -ExecutionPolicy Bypass -File "' + (Join-Path $directory 's8-c4-evidence.test.ps1') + '"'
            $process.StartInfo.UseShellExecute = $false
            $process.StartInfo.RedirectStandardOutput = $true
            $process.StartInfo.RedirectStandardError = $true
            $null = $process.Start()
            $stdout = $process.StandardOutput.ReadToEndAsync()
            $stderr = $process.StandardError.ReadToEndAsync()
            $process.WaitForExit()
            $output = $stdout.Result + $stderr.Result
            $exitCode = $process.ExitCode
            $process.Dispose()
            if ($change[0] -ceq 'C00') {
                Assert ($exitCode -eq 0) "C00 must survive: $output"
                Write-Output 'C00 SURVIVED'
            } else {
                Assert ($exitCode -ne 0 -and $output -notmatch 'ParserError|Unexpected token|Missing closing') "$($change[0]) must be behaviorally killed: $output"
                Write-Output "$($change[0]) KILLED"
            }
        }
    } finally { Remove-Item -LiteralPath $scratch -Recurse -Force }
}
