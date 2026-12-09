#Requires -Version 5.1
param([switch]$Mutants, [switch]$WriteVectors, [string[]]$MutantIds = @())
$ErrorActionPreference = 'Stop'
# A mutant's run prints the failure that ended it, so each kill is seen to be an assertion's or the module's own.
trap { if ($env:VLITE_S8_C4_MUTANT -ceq '1') { [Console]::Out.WriteLine('DECIDING :: ' + ($_.Exception.Message -replace '\s+', ' ')) }; break }
. (Join-Path $PSScriptRoot 's8-az-guard.test-helper.ps1')
$azGuard = Enter-VLiteS8AzGuard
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
function ConvertTo-LedgerBytes($Records) {
    # The run ledger's form: New-VLiteS8LedgerWriter appends each record as canonical JSON and LF.
    $text = -join @(foreach ($record in $Records) { (ConvertTo-VLiteS8Canonical $record) + "`n" })
    return ,([Text.UTF8Encoding]::new($false).GetBytes($text))
}
function New-JobLines($Fixture) {
    # A driver step job's Planned then Confirmed lines: two ledger lines, one latest record.
    $job = $Fixture.Expected.jobs[0]
    return @(@{ resourceId = $job; resourceType = 'Microsoft.App/jobs'; result = 'Planned' }, @{ resourceId = $job; resourceType = 'Microsoft.App/jobs'; result = 'Confirmed' })
}
# S5's frozen first line (src/server/tenant_provisioning/campaign_binding.rs at 20952d5d,
# amendment2_the_two_lines_are_frozen). The fixture renames its account to the run's.
$script:GoldenProduct = 'vlite.dd009-product-binding/1 {"archive":{"account":"vhas8run","container":"s8-data","endpoint":"https://vhas8run.blob.core.windows.net","prefix":"seed/","resolver_id":"vlite.trusted-store/1"},"archive_target_digest":{"protocol":"vlite.archive-target-sha256/1","value":"2b7cea3d1053aafae79f7368e6c7a4e651104616f90f2c3696db660a488e7533"},"schema":"vlite.dd009-product-binding/1","scope":{"authority":{"account":"vhas8run","container":"s8-authority","endpoint":"https://vhas8run.blob.core.windows.net","prefix":"seed/","resolver_id":"vlite.trusted-store/1"},"installation_id":"installation","lineage":"0123456789abcdef","operations":{"account":"vhas8run","container":"s8-control","endpoint":"https://vhas8run.blob.core.windows.net","prefix":"control/tenant-operations/","resolver_id":"vlite.trusted-store/1"},"scope_id":"scope","tenant_id":"11111111111111111111111111111111"}}'
$script:AuthorizationBytes = [Text.Encoding]::UTF8.GetBytes('{"schema":"vlite.seed-no-readers-authorization/1"}')
function New-AuthorizationLine([byte[]]$Bytes, [string]$Tenant = ('1' * 32)) {
    'vlite.dd009-seed-authorization/1 ' + (ConvertTo-VLiteS8Canonical @{ schema = 'vlite.dd009-seed-authorization/1'; tenant_id = $Tenant
        name = "seed/seed-origins/v1/$Tenant/no-readers-authorization.json"; etag = '"0x8DD0000000000001"'
        raw_sha256 = (Get-VLiteS8Sha256 $Bytes); byte_length = [long]$Bytes.Length; bytes_base64 = [Convert]::ToBase64String($Bytes) })
}
# S5's frozen amendment 3 lines (campaign_binding.rs at 2100cd80, amendment3_the_stage_lines_are_frozen),
# with its TENANT (1 x 32) and operation (2 x 32).
$script:GoldenSeedIntent = 'vlite.dd009-seed-intent/1 {"byte_length":17,"bytes_base64":"eyJzZWVkIjoiaW50ZW50In0=","etag":"\"0x8DD0000000000002\"","name":"seed/seed-origins/v1/11111111111111111111111111111111/seed-intent.json","raw_sha256":"3d9654be9e8c4e28803cced7852796956c352029fee8b20bce2b623d9cf2500c","schema":"vlite.dd009-seed-intent/1","tenant_id":"11111111111111111111111111111111"}'
$script:GoldenSeedReceipt = 'vlite.dd009-seed-receipt/1 {"byte_length":18,"bytes_base64":"eyJzZWVkIjoicmVjZWlwdCJ9","etag":"\"0x8DD0000000000002\"","name":"seed/seed-origins/v1/11111111111111111111111111111111/seed-receipt.json","raw_sha256":"59e66f5cb4f95dabcdda7ff0585bcedaeaef9616b15e3de0a951068fb31855da","schema":"vlite.dd009-seed-receipt/1","tenant_id":"11111111111111111111111111111111"}'
$script:GoldenStage = 'vlite.dd009-c4-stage/1 {"attempt_id":"worker-0123456789abcdef0123456789abcdef","byte_length":17,"bytes_base64":"eyJyZXNlcnZhdGlvbiI6MX0=","etag":"\"0x8DD0000000000002\"","fence":3,"name":"control/tenant-operations/failover/reservation.json","operation_id":"22222222222222222222222222222222","raw_sha256":"a1de9716dddfe0b3cc2753f2f568654ef7b44895eca650a2a956fd86969c7142","schema":"vlite.dd009-c4-stage/1","tenant_id":"11111111111111111111111111111111"}'
function New-ObjectLine([string]$Marker, [string]$Name, [byte[]]$Bytes, $Extra = @{}, [string]$Tenant = ('1' * 32)) {
    # A ProductObject line in S5's form; $Extra adds the stage's fields, or a forged one.
    $value = @{ schema = $Marker; tenant_id = $Tenant; name = $Name; etag = '"0x8DD0000000000002"'; raw_sha256 = (Get-VLiteS8Sha256 $Bytes)
        byte_length = [long]$Bytes.Length; bytes_base64 = [Convert]::ToBase64String($Bytes) }
    foreach ($key in $Extra.Keys) { $value[$key] = $Extra[$key] }
    return "$Marker " + (ConvertTo-VLiteS8Canonical $value)
}
function New-StageLine($Fields = @{}, [string]$Name = 'control/tenant-operations/failover/reservation.json', [byte[]]$Bytes = $null, [string]$Tenant = ('1' * 32)) {
    if ($null -eq $Bytes) { $Bytes = [Text.Encoding]::UTF8.GetBytes('{"reservation":1}') }
    $extra = @{ operation_id = ('2' * 32); attempt_id = 'worker-0123456789abcdef0123456789abcdef'; fence = 3 }
    foreach ($key in $Fields.Keys) { $extra[$key] = $Fields[$key] }
    return (New-ObjectLine 'vlite.dd009-c4-stage/1' $Name $Bytes $extra $Tenant)
}
function Set-Line([string[]]$Lines, [int]$Index, [string]$Value) {
    $copy = [string[]]$Lines.Clone()
    $copy[$Index] = $Value
    return ,$copy
}
function New-Publisher {
    # Create-only, as the evidence container's If-None-Match: * PUT: identical bytes reuse the first ETag,
    # different bytes under one name refuse.
    $store = @{}
    $publish = {
        param([string]$Name, [byte[]]$Bytes, [string]$MediaType)
        if ($store.ContainsKey($Name)) {
            if ((Get-VLiteS8Sha256 $store[$Name].bytes) -cne (Get-VLiteS8Sha256 $Bytes)) { throw 'fixture publisher: different bytes' }
            return $store[$Name].etag
        }
        $etag = '"0x8DD' + (Get-VLiteS8Sha256 $Bytes).Substring(0, 11).ToUpperInvariant() + '"'
        $store[$Name] = @{ bytes = [byte[]]$Bytes.Clone(); etag = $etag; media = $MediaType }
        return $etag
    }.GetNewClosure()
    return @{ Store = $store; Publish = $publish }
}
function New-Fixture([switch]$PlanGrants) {
    $ids = Get-VLiteS8RunIds '0123456789ab'
    $publisher = New-Publisher
    $retention = New-VLiteS8C4Retention $publisher.Publish
    $expected = @{
        runId = '0123456789ab'; subscriptionId = $script:VLiteS8Subscription; resourceGroupId = $script:VLiteS8Root
        directoryId = '11111111-1111-1111-1111-111111111111'; accountId = $ids.account
        evidenceContainerId = $ids.containers['s8-evidence']
        identities = @{ w0 = $ids.identities.w0; gw = $ids.identities.gw; drv = $ids.identities.drv }
        apps = @{ w0 = $ids.apps.w0; gw = $ids.apps.gw }
        jobs = @("$($ids.job)-seed", "$($ids.job)-suffix")
        imageDigest = 'sha256:' + ('a' * 64); binarySha256 = 'b' * 64
        candidateCommit = 'c' * 40; harnessCommit = 'd' * 40; templates = @{}
        runActorObjectId = '22222222-2222-2222-2222-222222222222'
        originals = @($script:VLiteS8Originals | ForEach-Object { $_.id })
        # The batch-62 audit (N2): the original app's template projection, as the phase-1 baseline records it.
        originalTemplates = @{}
        toolSha256 = 'e' * 64; platform = @{ os = 'linux'; architecture = 'x86_64'; filesystem = 'ext4' }
        phase1Plan = (New-VLiteS8C4Artifact ([Text.Encoding]::UTF8.GetBytes('{"phase":1}')) 'application/json' $retention)
        phase2Plan = (New-VLiteS8C4Artifact ([Text.Encoding]::UTF8.GetBytes('{"phase":2}')) 'application/json' $retention)
    }
    # Fixed orders, never a hashtable's: pwsh randomizes string hashing per process, and the
    # worked vectors retain these list bodies byte for byte. The plan's containers end with the
    # evidence container (slice H1), the order the vectors were made with.
    $expected.containerIds = @(foreach ($name in $script:VLiteS8Containers) { $ids.containers[$name] })
    # The scans leave the original app out unless a case adds it (Add-Original), so the worked vectors keep every byte.
    $originalApp = @($script:VLiteS8Originals | Where-Object { $_.type -ceq 'Microsoft.App/containerApps' })[0].id
    $originalTemplate = @{ containers = @(@{ name = 'vlite'; image = "ghcr.io/example/vlite@sha256:$('1' * 64)"; args = @('--serve-mode', 'writer') }) }
    $expected.originalTemplates[$originalApp] = Get-VLiteS8ArmProjection $originalTemplate
    $principals = @{ run = $expected.runActorObjectId }
    $documents = @{}
    $incarnations = @{}
    foreach ($role in @('w0', 'gw', 'drv')) {
        $principals[$role] = New-VLiteS8Guid "principal-$role"
        $documents[$expected.identities[$role]] = @{ id = $expected.identities[$role]; name = "fixture-id-$role"
            properties = @{ principalId = $principals[$role]; clientId = (New-VLiteS8Guid "client-$role"); tenantId = $expected.directoryId } }
        # Each incarnation is the identity's exact readback, retained create-only (decision 36 amendment 1(e)).
        $readback = [Text.Encoding]::UTF8.GetBytes((ConvertTo-VLiteS8Canonical $documents[$expected.identities[$role]]))
        $incarnations[$role] = @{ ref = (New-VLiteS8C4Artifact $readback 'application/json' $retention); bytes = $readback }
    }
    $lines = @($script:GoldenProduct.Replace('vhas8run', $ids.account.Split('/')[-1]), (New-AuthorizationLine $script:AuthorizationBytes),
        $script:GoldenSeedIntent, $script:GoldenSeedReceipt, '{', '  "report": "pretty, not part of the contract"', '}')
    $product = ConvertFrom-VLiteS8C4ProductLines $lines
    $expected.binding = New-VLiteS8C4CampaignBinding $expected $product $incarnations
    $seedAuthorization = New-VLiteS8C4Artifact $product.seed_authorization.bytes 'application/json' $retention
    # The plan issues exactly two evidence grants (decision 36 item 6): drv's Reader and the run
    # actor's Contributor. The worked vectors keep the fixture's own three, under its own IDs and
    # with w0's Reader as test data, so by default the plan's are dropped for those and every
    # vector byte stays; -PlanGrants keeps the plan's real grants instead.
    $grants = Get-VLiteS8PlanGrants $expected.runId @{ objectId = $expected.runActorObjectId; principalType = 'ServicePrincipal' }
    if (-not $PlanGrants) {
        $grants = @($grants | Where-Object { $_.scope -cne $expected.evidenceContainerId })
        foreach ($role in @('w0', 'drv', 'run')) {
            $roleName = 'Storage Blob Data Reader'
            if ($role -ceq 'run') { $roleName = 'Storage Blob Data Contributor' }
            $guid = New-VLiteS8Guid "evidence-$role"
            $grants += @{ id = "$($expected.evidenceContainerId)/providers/Microsoft.Authorization/roleAssignments/$guid"
                scope = $expected.evidenceContainerId; assigneeRole = $role
                roleDefinitionId = "/subscriptions/$script:VLiteS8Subscription/providers/Microsoft.Authorization/roleDefinitions/$($script:VLiteS8BuiltInRoles[$roleName])" }
        }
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
    # The fourth bypass role resolves to a malformed definition: its scan completes, its capability is Unknown.
    $unknownRole = $bypass[3].properties.roleDefinitionId
    $documents[$unknownRole] = @{ id = $unknownRole; properties = @{ permissions = 'not-a-list' } }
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
    $lists[(Get-VLiteS8C4Path 'resources' $expected.resourceGroupId)] = @(foreach ($role in @('w0', 'gw', 'drv')) { $documents[$expected.identities[$role]] }) + $workloads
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
    $lists[(Get-VLiteS8PrincipalAssignmentsPath $principals.run)] = @(@($assignments) + @($bypass) | Where-Object { $_.properties.principalId -eq $principals.run })
    foreach ($workload in $workloads) {
        $kind = 'revisions'
        if ($workload.id -like '*Microsoft.App/jobs*') { $kind = 'executions' }
        $lists[(Get-VLiteS8C4Path $kind $workload.id)] = @(foreach ($n in 1..2) {
            @{ id = "$($workload.id)/$kind/$n"; properties = @{ template = (Copy-Value $workload.properties.template) } }
        })
    }
    $fixture = @{ Expected = $expected; Ledger = $ledger; Documents = $documents; Lists = $lists; Faults = @{}
        Requests = [Collections.Generic.List[object]]::new(); Paged = (Get-VLiteS8C4Path 'rg-assignments' $expected.resourceGroupId)
        Retention = $retention; Published = $publisher.Store; Product = $product; Lines = $lines; Incarnations = $incarnations
        SeedAuthorization = $seedAuthorization; Archive = $ids.containers['s8-data']; Bypass = $bypass
        OriginalApp = $originalApp; OriginalTemplate = $originalTemplate }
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
    $fixture.State = @{ Send = $send; Publish = $publisher.Publish }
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
# Slice H1 (decision 36 item 6), outside the worked vectors: with the plan's real grants, the
# evidence container has exactly drv's Reader and the run actor's Contributor under the plan's
# IDs, and no w0 Reader; the baseline is a candidate, with both grants ledgered and confirmed.
$h1 = New-Fixture -PlanGrants
$h1Plan = Get-VLiteS8PlanGrants $h1.Expected.runId @{ objectId = $h1.Expected.runActorObjectId; principalType = 'ServicePrincipal' }
$h1Evidence = @($h1.Expected.grants | Where-Object { $_.scope -ceq $h1.Expected.evidenceContainerId })
$h1Wanted = @($h1Plan | Where-Object { $_.scope -ceq $h1.Expected.evidenceContainerId })
Assert ((@($h1Evidence | ForEach-Object { "$($_.assigneeRole)|$($_.roleName)|$($_.id)" }) -join "`n") -ceq
    (@($h1Wanted | ForEach-Object { "$($_.assigneeRole)|$($_.roleName)|$($_.id)" }) -join "`n") -and
    (@($h1Evidence | ForEach-Object { "$($_.assigneeRole)|$($_.roleName)" }) -join ',') -ceq 'drv|Storage Blob Data Reader,run|Storage Blob Data Contributor' -and
    @($h1.Expected.grants).Count -eq @($h1Plan).Count) 'The real-grants fixture does not hold exactly the plan''s grants and its two evidence grants'
$h1Evaluation = Evaluate $h1
Assert ($h1Evaluation.result -ceq 'CANDIDATE') "The plan's real evidence grants are not a candidate: $(ConvertTo-VLiteS8Canonical $h1Evaluation.findings)"
foreach ($grant in $h1Evidence) {
    Assert (@($h1.Ledger | Where-Object { $_.resourceId -ceq $grant.id -and $_.result -ceq 'Confirmed' }).Count -eq 1 -and
        @($h1.Lists[(Get-VLiteS8C4Path 'container-assignments' $h1.Expected.evidenceContainerId)] | Where-Object { $_.id -ceq $grant.id }).Count -eq 1) "The plan's evidence grant $($grant.id) is not ledgered and observed"
}
Assert (@($h1Evaluation.findings | Where-Object { $_.code -cin @('c4_ledger_unsettled', 'c4_unledgered_assignment', 'c4_grant_mismatch', 'c4_evidence_writer') }).Count -eq 0) 'The plan''s real evidence grants raised a grant finding'
# Decision 41 section 1.4 amends 35(b): an unledgered writer-capable assignment that applies to the operations container
# (s8-control), where G's acceptance is published, refuses like an archive-applicable one. The collector refuses every
# unledgered assignment at the RG or below, whatever container it applies to; these pin s8-control's cases at the
# container, its account and the RG. drv's own ledgered Contributor there is in the candidate baseline above.
$controlIds = Get-VLiteS8RunIds '0123456789ab'
$controlId = $controlIds.containers['s8-control']
$controlWriterRole = "/subscriptions/$script:VLiteS8Subscription/providers/Microsoft.Authorization/roleDefinitions/$($script:VLiteS8BuiltInRoles['Storage Blob Data Contributor'])"
foreach ($controlScope in @($controlId, $controlIds.account, $script:VLiteS8Root)) {
    $writerScope = $controlScope
    Check-Mutation { param($f)
        $extra = @{ id = "$writerScope/providers/Microsoft.Authorization/roleAssignments/$(New-VLiteS8Guid "control-writer|$writerScope")"
            properties = @{ scope = $writerScope; roleDefinitionId = $controlWriterRole; principalId = (New-VLiteS8Guid 'control-writer'); principalType = 'ServicePrincipal' } }
        $f.Lists[(Get-VLiteS8C4Path 'rg-assignments' $f.Expected.resourceGroupId)] += $extra
        $f.Lists[(Get-VLiteS8C4Path 'container-assignments' $controlId)] += $extra
    } 'c4_unledgered_assignment'
}
# An inherited writer on s8-control (above the RG) is not refused: it is a retained bypass row with write, the
# bypass principals that section 4 records as provenance's residual.
$inherited = New-Fixture
$inheritedScope = "/subscriptions/$script:VLiteS8Subscription"
$inheritedWriter = @{ id = "$inheritedScope/providers/Microsoft.Authorization/roleAssignments/$(New-VLiteS8Guid 'inherited-control-writer')"
    properties = @{ scope = $inheritedScope; roleDefinitionId = $controlWriterRole; principalId = (New-VLiteS8Guid 'inherited-control-writer'); principalType = 'Group' } }
$inherited.Lists[(Get-VLiteS8C4Path 'rg-assignments' $inherited.Expected.resourceGroupId)] += $inheritedWriter
foreach ($id in $inherited.Expected.containerIds) { $inherited.Lists[(Get-VLiteS8C4Path 'container-assignments' $id)] += $inheritedWriter }
$inheritedEvaluation = Evaluate $inherited
Assert ([string]::Equals($inheritedEvaluation.result, 'CANDIDATE', [StringComparison]::Ordinal) -and @($inheritedEvaluation.bypass | Where-Object {
    [string]::Equals($_.principalId, $inheritedWriter.properties.principalId, [StringComparison]::Ordinal) -and $_.write -eq $true -and
    [string]::Equals($_.capability, 'DirectRead', [StringComparison]::Ordinal) }).Count -eq 1) `
    'An inherited writer on the operations container is not a retained bypass row with write, or it was refused'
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
Check-Mutation { param($f) $p = Get-VLiteS8C4Path 'rg-assignments' $f.Expected.resourceGroupId; $f.Lists[$p][0].properties.principalId = $f.Documents[$f.Expected.identities.gw].properties.principalId; $f.Lists[$p][0].properties.scope = $f.Archive } 'c4_gw_archive_grant'
Check-Mutation { param($f) $p = Get-VLiteS8C4Path 'revisions' $f.Expected.apps.w0; $f.Lists[$p][0].properties.template.containers[0].command = @('old-revision-drift') } 'c4_template_drift'
Check-Mutation { param($f) $p = Get-VLiteS8C4Path 'executions' $f.Expected.jobs[0]; $f.Lists[$p][0].properties.template.containers[0].args = @('execution-override') } 'c4_template_drift'
# Batch 73, the live shape probe (M5, coordinator ruling 2026-12-08): a job PUT with "env": [] reads back with no env key
# (samples\job-get-1.json; its container below, as read). The projection drops nulls before it projects env names, so a
# missing env projects as [] and equals the admitted env: [], while an env with names is still compared.
$liveContainer = ConvertFrom-VLiteS8Json '{"image":"mcr.microsoft.com/k8se/quickstart-jobs:latest","name":"probe","imageType":"ContainerImage","resources":{"cpu":0.25,"memory":"0.5Gi","ephemeralStorage":""},"volumeMounts":[{"volumeName":"vlite-data","mountPath":"/data"}]}'
$admittedContainer = Copy-Value $liveContainer
$admittedContainer.env = @()
$liveProjection = Get-VLiteS8C4Projection @{ containers = @($liveContainer) }
Assert ((ConvertTo-VLiteS8C4Canonical @($liveProjection.containers[0].env)) -ceq '[]') "M5: a live container without env projects env $(ConvertTo-VLiteS8C4Canonical @($liveProjection.containers[0].env)), not []"
Assert (Test-VLiteS8C4Projection $liveProjection (Get-VLiteS8C4Projection @{ containers = @($admittedContainer) })) 'M5: the live readback without env is not the admitted env: []'
$namedContainer = Copy-Value $admittedContainer
$namedContainer.env = @(@{ name = 'CONFIG' })
Assert (-not (Test-VLiteS8C4Projection $liveProjection (Get-VLiteS8C4Projection @{ containers = @($namedContainer) }))) 'M5: a readback without env equals an admitted env with a name'
Assert (-not (Test-VLiteS8C4Projection (Get-VLiteS8C4Projection @{ containers = @($namedContainer) }) (Get-VLiteS8C4Projection @{ containers = @($admittedContainer) }))) 'M5: a readback env with a name equals the admitted env: []'
# Through the scan: a job admitted with env: [] that reads back, with its executions, without an env key is a candidate.
$f = New-Fixture
$job = $f.Expected.jobs[0]
$workload = @($f.Lists[(Get-VLiteS8C4Path 'jobs' $f.Expected.resourceGroupId)] | Where-Object { $_.id -ceq $job })[0]
$admitted = Copy-Value $workload.properties.template
$admitted.containers[0].env = @()
$f.Expected.templates[$job] = Get-VLiteS8C4Projection $admitted
$workload.properties.template.containers[0].Remove('env')
foreach ($execution in @($f.Lists[(Get-VLiteS8C4Path 'executions' $job)])) { $execution.properties.template.containers[0].Remove('env') }
$m5 = Evaluate $f
Assert ($m5.result -ceq 'CANDIDATE') "M5: a job admitted with env: [] and read back without env is not a candidate: $(ConvertTo-VLiteS8C4Canonical $m5.findings)"
Check-Mutation { param($f) $p = Get-VLiteS8C4Path 'revisions' $f.Expected.apps.w0; $f.Lists[$p][0].properties.template.containers[0].image = 'foreign/repository@sha256:wrong' } 'c4_image_drift'
Check-Mutation { param($f) $p = Get-VLiteS8C4Path 'apps' $f.Expected.resourceGroupId; $w = Copy-Value $f.Lists[$p][0]; $w.id += '-foreign'; $f.Lists[$p] += $w } 'c4_unadmitted_workload'
Check-Mutation { param($f) $p = Get-VLiteS8C4Path 'resources' $f.Expected.resourceGroupId; $f.Lists[$p] += @{ id = "$($f.Expected.jobs[0])-foreign" } } 'c4_unadmitted_workload'
# The batch-62 audit (N2): an original app keeps its own image and history. With it and two older revisions on other
# images in the group's scans, held to the template projection the phase-1 baseline recorded, the packet is still a
# candidate; a changed original template is drift, and an original revision configured as a reader is still refused.
function Add-Original($Fixture) {
    $name = $Fixture.OriginalApp.Split('/')[-1]
    $Fixture.Lists[(Get-VLiteS8C4Path 'resources' $Fixture.Expected.resourceGroupId)] += @{ id = $Fixture.OriginalApp; name = $name; type = 'Microsoft.App/containerApps' }
    $Fixture.Lists[(Get-VLiteS8C4Path 'apps' $Fixture.Expected.resourceGroupId)] += @{ id = $Fixture.OriginalApp; name = $name
        properties = @{ template = (Copy-Value $Fixture.OriginalTemplate) } }
    $Fixture.Lists[(Get-VLiteS8C4Path 'revisions' $Fixture.OriginalApp)] = @(foreach ($n in 6, 7) {
        $template = Copy-Value $Fixture.OriginalTemplate
        $template.containers[0].image = "ghcr.io/example/vlite@sha256:$([string]$n * 64)"
        @{ id = "$($Fixture.OriginalApp)/revisions/$name--r$n"; properties = @{ template = $template } }
    })
}
$withOriginal = New-Fixture
Add-Original $withOriginal
$originalEvaluation = Evaluate $withOriginal
Assert ($originalEvaluation.result -ceq 'CANDIDATE' -and
    @($withOriginal.Requests | Where-Object { $_.path -ceq (Get-VLiteS8C4Path 'revisions' $withOriginal.OriginalApp) }).Count -eq 1) "An original app on its own image, with its revisions, is not a candidate, or its revisions were not read: $(ConvertTo-VLiteS8Canonical $originalEvaluation.findings)"
Check-Mutation { param($f) Add-Original $f; $p = Get-VLiteS8C4Path 'apps' $f.Expected.resourceGroupId; @($f.Lists[$p])[-1].properties.template.containers[0].image = "ghcr.io/example/vlite@sha256:$('9' * 64)" } 'c4_template_drift'
Check-Mutation { param($f) Add-Original $f; $p = Get-VLiteS8C4Path 'revisions' $f.OriginalApp; $f.Lists[$p][0].properties.template.containers[0].args = @('--serve-mode', 'reader') } 'c4_reader_configuration'
$unrecorded = New-Fixture
$unrecorded.Expected.originalTemplates = @{}
Refuses { Observe $unrecorded } 'expected'
$unrecorded.Expected.originalTemplates = @{ $unrecorded.OriginalApp = 'A' * 64 }
Refuses { Observe $unrecorded } 'expected'
$unrecorded.Expected.originalTemplates = @{ $unrecorded.OriginalApp = 'a' * 64; "$script:VLiteS8Root/providers/Microsoft.App/jobs/other" = 'a' * 64 }
Refuses { Observe $unrecorded } 'expected'
# The batch-62 audit (N3): the census is the stage's, from the retained ledger. A just-in-time job its ledger records as
# deleted (latest line Absent) is not required: gone, the packet is a candidate; still present, it is an unadmitted
# workload. Every other admitted workload stays required.
$deleted = New-Fixture
$deletedJob = $deleted.Expected.jobs[0]
$deleted.Ledger += @{ resourceId = $deletedJob; resourceType = 'Microsoft.App/jobs'; result = 'Absent'; cleanupState = 'Confirmed'; executionStatus = 'Succeeded' }
foreach ($kind in 'resources', 'jobs') {
    $p = Get-VLiteS8C4Path $kind $deleted.Expected.resourceGroupId
    $deleted.Lists[$p] = @($deleted.Lists[$p] | Where-Object { $_.id -cne $deletedJob })
}
$deletedEvaluation = Evaluate $deleted
Assert ($deletedEvaluation.result -ceq 'CANDIDATE') "A deleted just-in-time job is still required: $(ConvertTo-VLiteS8Canonical $deletedEvaluation.findings)"
Check-Mutation { param($f) $f.Ledger += @{ resourceId = $f.Expected.jobs[0]; resourceType = 'Microsoft.App/jobs'; result = 'Absent'; cleanupState = 'Confirmed' } } 'c4_unadmitted_workload'
# Either list alone still shows a deleted job that survives: the group's resources, or its jobs.
foreach ($kind in 'jobs', 'resources') {
    $lagging = $kind
    Check-Mutation { param($f) $f.Ledger += @{ resourceId = $f.Expected.jobs[0]; resourceType = 'Microsoft.App/jobs'; result = 'Absent'; cleanupState = 'Confirmed' }
        $p = Get-VLiteS8C4Path $lagging $f.Expected.resourceGroupId; $f.Lists[$p] = @($f.Lists[$p] | Where-Object { $_.id -cne $f.Expected.jobs[0] }) } 'c4_unadmitted_workload'
}
Check-Mutation { param($f) $p = Get-VLiteS8C4Path 'jobs' $f.Expected.resourceGroupId; $f.Lists[$p] = @($f.Lists[$p] | Where-Object { $_.id -cne $f.Expected.jobs[0] }) } 'c4_template_drift'
# The batch-62 audit (ARM spelling): Azure may spell listed IDs with "resourcegroups" or a namespace in lower case. The
# collector reads identities, revisions and executions at the group's own spelling and retains the lists' bytes as
# sent: the same reads, and the packet is still a candidate.
$plain = New-Fixture
$null = Observe $plain
$spelled = New-Fixture
foreach ($kind in 'resources', 'apps', 'jobs') {
    $p = Get-VLiteS8C4Path $kind $spelled.Expected.resourceGroupId
    $spelled.Lists[$p] = @(foreach ($item in $spelled.Lists[$p]) {
        $copy = Copy-Value $item
        $copy.id = $copy.id.Replace('/resourceGroups/', '/resourcegroups/').Replace('/providers/Microsoft.App/', '/providers/microsoft.app/').Replace(
            '/providers/Microsoft.ManagedIdentity/', '/providers/microsoft.managedidentity/')
        $copy
    })
}
$spelledObservations = Observe $spelled
$spelledEvaluation = Test-VLiteS8C4 $spelledObservations $spelled.Expected $spelled.Ledger
$spelledResources = @($spelledObservations.scans | Where-Object { $_.kind -ceq 'resources' })[0]
$spelledBytes = [Text.Encoding]::UTF8.GetString($spelledObservations.artifacts[$spelledResources.pages[0].response.raw_sha256])
Assert ($spelledEvaluation.result -ceq 'CANDIDATE' -and (@($spelled.Requests | ForEach-Object { $_.path }) -join "`n") -ceq (@($plain.Requests | ForEach-Object { $_.path }) -join "`n") -and
    $spelledBytes.Contains('/resourcegroups/') -and $spelledBytes.Contains('/providers/microsoft.managedidentity/')) "Lists in ARM's other spelling are not read at the group's, or their bytes were not retained as sent: $(ConvertTo-VLiteS8Canonical $spelledEvaluation.findings)"
Check-Mutation { param($f) $p = Get-VLiteS8C4Path 'resources' $f.Expected.resourceGroupId
    $f.Lists[$p] += @{ id = "/subscriptions/$script:VLiteS8Subscription/resourcegroups/rg-unrelated/providers/microsoft.managedidentity/userassignedidentities/foreign"; name = 'foreign' } } 'c4_scan_incomplete' 'pending'
# An identity outside the protocol's three, which only the group's resources list names, is read at the group's
# spelling too.
$extraIdentity = "$script:VLiteS8Root/providers/Microsoft.ManagedIdentity/userAssignedIdentities/fixture-id-extra"
$extraRequests = @(foreach ($respelled in $false, $true) {
    $extraFixture = New-Fixture
    $extraFixture.Documents[$extraIdentity] = @{ id = $extraIdentity; name = 'fixture-id-extra'
        properties = @{ principalId = (New-VLiteS8Guid 'principal-extra'); clientId = (New-VLiteS8Guid 'client-extra'); tenantId = $extraFixture.Expected.directoryId } }
    $extraFixture.Lists[(Get-VLiteS8C4Path 'federation' $extraIdentity)] = @()
    $listed = $extraIdentity
    if ($respelled) { $listed = $extraIdentity.Replace('/resourceGroups/', '/resourcegroups/').Replace('/providers/Microsoft.ManagedIdentity/', '/providers/microsoft.managedidentity/') }
    $extraFixture.Lists[(Get-VLiteS8C4Path 'resources' $extraFixture.Expected.resourceGroupId)] += @{ id = $listed; name = 'fixture-id-extra'; type = 'Microsoft.ManagedIdentity/userAssignedIdentities' }
    $null = Observe $extraFixture
    (@($extraFixture.Requests | ForEach-Object { $_.path }) -join "`n")
})
Assert ($extraRequests.Count -eq 2 -and $extraRequests[1] -ceq $extraRequests[0] -and
    @($extraRequests[0].Split("`n") | Where-Object { $_ -ceq "$extraIdentity`?api-version=2023-01-31" }).Count -eq 1) "An identity only the resources list names, in ARM's other spelling, was not read once at the group's spelling"
Assert ((ConvertTo-VLiteS8C4Spelling "$($script:VLiteS8Root.ToLowerInvariant())/providers/microsoft.app/jobs/x/executions/y") -ceq "$($script:VLiteS8Root.ToLowerInvariant())/providers/microsoft.app/jobs/x/executions/y" -and
    (ConvertTo-VLiteS8C4Spelling "$($script:VLiteS8Root.ToLowerInvariant())/providers/microsoft.app/jobs/x") -ceq "$script:VLiteS8Root/providers/Microsoft.App/jobs/x" -and
    (ConvertTo-VLiteS8C4Spelling $script:VLiteS8Root.ToLowerInvariant()) -ceq $script:VLiteS8Root.ToLowerInvariant()) 'The respelling reached beyond an identity, app or job inside the group, or missed one'
Check-Mutation { param($f) $p = Get-VLiteS8C4Path 'apps' $f.Expected.resourceGroupId; $f.Lists[$p][0].id = '/malformed' } 'c4_scan_incomplete' 'pending'
Check-Mutation { param($f) $p = Get-VLiteS8C4Path 'apps' $f.Expected.resourceGroupId; $f.Lists[$p][0].properties.Remove('template') } 'c4_scan_incomplete' 'pending'
Check-Mutation { param($f) $f.Documents[$f.Expected.accountId].properties.allowSharedKeyAccess = $null } 'c4_storage_posture'
Check-Mutation { param($f) $f.Documents[$f.Expected.accountId].properties.allowBlobPublicAccess = $true } 'c4_storage_posture'
foreach ($flag in @('isLocalUserEnabled', 'isSftpEnabled', 'isHnsEnabled')) {
    $field = $flag
    Check-Mutation { param($f) $f.Documents[$f.Expected.accountId].properties[$field] = $true } 'c4_storage_posture'
}
Check-Mutation { param($f) $p = Get-VLiteS8C4Path 'local-users' $f.Expected.accountId; $f.Lists[$p] = @(@{ id = "$($f.Expected.accountId)/localUsers/user" }) } 'c4_storage_posture'
Check-Mutation { param($f) $f.Documents[$f.Archive].properties.publicAccess = 'Blob' } 'c4_storage_posture'
Check-Mutation { param($f) $p = Get-VLiteS8C4Path 'containers' $f.Expected.accountId; $f.Lists[$p] = @($f.Lists[$p] | Select-Object -Skip 1) } 'c4_storage_posture'
Check-Mutation { param($f) $p = Get-VLiteS8C4Path 'rg-assignments' $f.Expected.resourceGroupId; $a = @($f.Lists[$p] | Where-Object { $_.properties.scope -eq $f.Expected.evidenceContainerId -and $_.properties.principalId -eq $f.Documents[$f.Expected.identities.drv].properties.principalId })[0]; $a.properties.roleDefinitionId = $a.properties.roleDefinitionId.Replace($script:VLiteS8BuiltInRoles['Storage Blob Data Reader'], $script:VLiteS8BuiltInRoles['Storage Blob Data Contributor']) } 'c4_evidence_writer'
foreach ($fault in @(@{ StatusCode = 403; Body = '{"error":{"code":"Forbidden"}}'; Headers = @{} }, @{ StatusCode = 200; Body = '{"value":'; Headers = @{} })) {
    $response = $fault
    Check-Mutation { param($f) $p = Get-VLiteS8C4Path 'local-users' $f.Expected.accountId; $f.Faults[$p] = $response } 'c4_scan_incomplete' 'pending'
}
foreach ($scan in $observations.scans) {
    # Amendment 1(c): an incomplete dynamic scan, a role definition's included, is Pending.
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
$bytes = ConvertTo-LedgerBytes $f.Ledger
$policy = New-VLiteS8C4Artifact ([Text.Encoding]::UTF8.GetBytes('policy')) 'text/plain' $f.Retention
$foundation = New-VLiteS8C4Foundation $f.State $f.Expected $f.Ledger $bytes $policy $f.SeedAuthorization
$parsed = ConvertFrom-VLiteS8C4Packet $foundation.Bytes
Assert ($parsed.result -ceq 'CANDIDATE') 'foundation roundtrip'
foreach ($raw in @('{"schema":"one","schema":"two"}', '{"schema":"one","s\u0063hema":"two"}',
    ([Text.Encoding]::UTF8.GetString($foundation.Bytes) + "`n"))) {
    Refuses { ConvertFrom-VLiteS8C4Packet ([Text.Encoding]::UTF8.GetBytes($raw)) } 'packet-schema'
}
$stage = New-VLiteS8C4SeedPreflightStage $f.Product $f.Retention
$live = New-VLiteS8C4Live $f.State $f.Expected $f.Ledger $bytes $foundation $stage
$live2 = New-VLiteS8C4Live $f.State $f.Expected $f.Ledger $bytes $foundation $stage
$parsedLive = ConvertFrom-VLiteS8C4Packet $live.Bytes $f.Expected.binding
Assert ($parsedLive.schema -ceq 'vlite.s8-c4-live/1') 'live roundtrip'
Assert ($parsedLive.invocation_id -cne (ConvertFrom-VLiteS8C4Packet $live2.Bytes $f.Expected.binding).invocation_id) 'fresh invocation IDs'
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
# The live ledger must byte-extend the foundation's: the same lines reordered, or the last dropped, rewrite it.
$swappedRecords = @($f.Ledger[1], $f.Ledger[0]) + @($f.Ledger | Select-Object -Skip 2)
Refuses { New-VLiteS8C4Live $f.State $f.Expected $swappedRecords (ConvertTo-LedgerBytes $swappedRecords) $foundation $stage } 'c4_ledger_rewritten'
$shorter = @($f.Ledger[0..($f.Ledger.Count - 2)])
Refuses { New-VLiteS8C4Live $f.State $f.Expected $shorter (ConvertTo-LedgerBytes $shorter) $foundation $stage } 'c4_ledger_rewritten'
# A foundation whose ledger_records is not its own ledger's line count is never extended.
$forged = Copy-Value $parsed; $forged.ledger_records = 12
Refuses { New-VLiteS8C4Live $f.State $f.Expected $f.Ledger $bytes @{ Bytes = (Get-VLiteS8C4CanonicalBytes $forged); Artifacts = $foundation.Artifacts } $stage } 'c4_ledger_rewritten'
$suffix = @{ kind = 'suffix-live'; operation_id = 'op'; attempt_id = 'attempt'; fence = 1; reservation = $policy }
$jobLines = New-JobLines $f
$appended = ConvertTo-LedgerBytes (@($f.Ledger) + $jobLines)
$appendedLive = ConvertFrom-VLiteS8C4Packet (New-VLiteS8C4Live $f.State $f.Expected (@($f.Ledger) + @($jobLines[1])) $appended $foundation $suffix).Bytes $f.Expected.binding
Assert ($appendedLive.ledger_records -eq 15 -and $appendedLive.result -ceq 'CANDIDATE') 'an appended ledger and a suffix stage are accepted: 15 lines, 14 latest records'
# The ledger artifact is the run ledger's exact JSONL, read as packet B reads it: ledger_records counts its lines,
# never its latest records, and LedgerRecords must be exactly its latest line per resource, in first-seen order.
Assert ($parsed.ledger_records -eq 13 -and $parsed.ledger.raw_sha256 -ceq (Get-VLiteS8Sha256 $bytes) -and $parsed.ledger.byte_length -eq $bytes.Length -and
    $parsed.ledger.media_type -ceq 'application/x-ndjson') 'the foundation retains the exact 13-line ledger'
$planned = @(foreach ($record in $f.Ledger) { $copy = Copy-Value $record; $copy.result = 'Planned'; $copy })
$history = ConvertTo-LedgerBytes (@($planned) + @($f.Ledger))
$historyPacket = ConvertFrom-VLiteS8C4Packet (New-VLiteS8C4Foundation $f.State $f.Expected $f.Ledger $history $policy $f.SeedAuthorization).Bytes
Assert ($historyPacket.ledger_records -eq 26 -and $historyPacket.result -ceq 'CANDIDATE') 'each grant''s Planned line is counted and its latest line evaluated'
$ledgerText = [Text.Encoding]::UTF8.GetString($bytes)
$utf8 = [Text.UTF8Encoding]::new($false)
$invalid = $utf8.GetBytes($ledgerText + "{`"resourceId`":`"xZy`",`"result`":`"Confirmed`"}`n")
$invalid[[Array]::LastIndexOf($invalid, [byte][char]'Z')] = 0xFF
foreach ($case in @(@{ records = $f.Ledger; bytes = $utf8.GetBytes($ledgerText + '{"resourceId":"torn"') },
    @{ records = $f.Ledger; bytes = $utf8.GetBytes('[' + (ConvertTo-VLiteS8Canonical $f.Ledger[0]) + "]`n" + $ledgerText) },
    @{ records = (@($f.Ledger) + @(@{ resourceId = 5 })); bytes = $utf8.GetBytes($ledgerText + "{`"resourceId`":5}`n") },
    @{ records = (@($f.Ledger) + @(@{ resourceId = "x$([char]0xFFFD)y"; result = 'Confirmed' })); bytes = $invalid },
    @{ records = $planned; bytes = $history }, @{ records = @($f.Ledger | Select-Object -Skip 1); bytes = $bytes },
    @{ records = (@($f.Ledger) + @($jobLines[1])); bytes = $bytes }, @{ records = $swappedRecords; bytes = $bytes })) {
    $candidate = $case
    Refuses { New-VLiteS8C4Foundation $f.State $f.Expected $candidate.records $candidate.bytes $policy $f.SeedAuthorization } 'ledger'
}
# Packet B reads a ledger with a 16 MiB cap, as Read-VLiteS8Ledger does; the bound is a script constant so the
# edge can be tested without parsing 16 MiB.
Assert ($script:VLiteS8C4LedgerLimit -eq 16777216) 'the ledger bound is B''s 16 MiB read cap'
try {
    $script:VLiteS8C4LedgerLimit = $bytes.Length
    $null = New-VLiteS8C4Foundation $f.State $f.Expected $f.Ledger $bytes $policy $f.SeedAuthorization
    Assert ($true) 'a ledger exactly at the bound is read'
    $script:VLiteS8C4LedgerLimit = $bytes.Length - 1
    Refuses { New-VLiteS8C4Foundation $f.State $f.Expected $f.Ledger $bytes $policy $f.SeedAuthorization } 'ledger'
} finally { $script:VLiteS8C4LedgerLimit = 16MB }

# Decision 36 and its amendment 1: the product half, the binding, the tagged digests, pages and retention.
$goldenLines = @($script:GoldenProduct, (New-AuthorizationLine $script:AuthorizationBytes), $script:GoldenSeedIntent, $script:GoldenSeedReceipt, 'pretty report')
$golden = ConvertFrom-VLiteS8C4ProductLines $goldenLines
Assert ((ConvertTo-VLiteS8C4Canonical @{ schema = 'vlite.dd009-product-binding/1'; scope = $golden.scope; archive = $golden.archive
    archive_target_digest = $golden.archive_target_digest }) -ceq $script:GoldenProduct.Substring(30)) 'the golden product half is copied verbatim'
Assert ([Convert]::ToBase64String($golden.seed_authorization.bytes) -ceq [Convert]::ToBase64String($script:AuthorizationBytes)) 'the authorization bytes decode exactly'
$second = $goldenLines[1]
foreach ($lines in @(@($second, $script:GoldenProduct, $goldenLines[2], $goldenLines[3]), @($script:GoldenProduct), (Set-Line $goldenLines 0 ($script:GoldenProduct + ' ')),
    (Set-Line $goldenLines 0 $script:GoldenProduct.Replace('vlite.trusted-store/1', 'vlite.trusted-store/2')),
    (Set-Line $goldenLines 0 $script:GoldenProduct.Replace('vlite.archive-target-sha256/1', 'vlite.archive-target-binding/1')),
    (Set-Line $goldenLines 0 $script:GoldenProduct.Replace('"installation_id"', '"incarnation_id":"pre-amendment","installation_id"')),
    (Set-Line $goldenLines 0 $script:GoldenProduct.Replace('"lineage":"0123456789abcdef"', '"lineage":"0123456789ABCDEF"')),
    (Set-Line $goldenLines 0 $script:GoldenProduct.Replace('/1 {"archive"', '/1 { "archive"')),
    (Set-Line $goldenLines 1 (New-AuthorizationLine $script:AuthorizationBytes ('2' * 32))),
    (Set-Line $goldenLines 1 $second.Replace('"byte_length":', '"byte_length":1')),
    (Set-Line $goldenLines 1 ($second -creplace '"raw_sha256":"[0-9a-f]{64}"', ('"raw_sha256":"' + ('f' * 64) + '"'))),
    # WP-B1 keeps the authorization at {authority prefix}seed-origins/v1/{tenant}/no-readers-authorization.json.
    (Set-Line $goldenLines 1 $second.Replace('"name":"seed/seed-origins/', '"name":"seed/other-origins/')))) {
    $candidate = $lines
    Refuses { ConvertFrom-VLiteS8C4ProductLines $candidate } 'product-half'
}
# Item 0 amendment 3 (2100cd80): the third and fourth lines are ProductObjects at WP-B1's names, decoded to
# their exact bytes; nothing else in them is trusted.
Assert ([Text.Encoding]::UTF8.GetString($golden.seed_intent.bytes) -ceq '{"seed":"intent"}' -and
    [Text.Encoding]::UTF8.GetString($golden.seed_receipt.bytes) -ceq '{"seed":"receipt"}' -and $golden.seed_receipt.etag -ceq '"0x8DD0000000000002"' -and
    $golden.seed_intent.name -ceq "seed/seed-origins/v1/$('1' * 32)/seed-intent.json") 'the seed intent and receipt decode exactly'
Assert ((New-ObjectLine 'vlite.dd009-seed-intent/1' "seed/seed-origins/v1/$('1' * 32)/seed-intent.json" ([Text.Encoding]::UTF8.GetBytes('{"seed":"intent"}'))) -ceq $script:GoldenSeedIntent -and
    (New-ObjectLine 'vlite.dd009-seed-receipt/1' "seed/seed-origins/v1/$('1' * 32)/seed-receipt.json" ([Text.Encoding]::UTF8.GetBytes('{"seed":"receipt"}'))) -ceq $script:GoldenSeedReceipt -and
    (New-StageLine) -ceq $script:GoldenStage) 'this encoder renders S5''s three golden lines byte for byte'
$intent = $goldenLines[2]; $receipt = $goldenLines[3]
foreach ($lines in @(@($goldenLines[0], $goldenLines[1], $intent), (Set-Line $goldenLines 2 $receipt), (Set-Line $goldenLines 3 $intent),
    (Set-Line $goldenLines 2 $intent.Replace('{"byte_length"', '{"attempt_id":"x","byte_length"')),
    (Set-Line $goldenLines 2 $intent.Replace('"tenant_id":"' + ('1' * 32), '"tenant_id":"' + ('2' * 32))),
    (Set-Line $goldenLines 2 $intent.Replace("/v1/$('1' * 32)/", "/v1/$('2' * 32)/")),
    (Set-Line $goldenLines 2 $intent.Replace('"name":"seed/', '"name":"other/')),
    (Set-Line $goldenLines 3 $receipt.Replace('/seed-receipt.json', '/seed-intent.json')),
    (Set-Line $goldenLines 3 ($receipt -creplace '"raw_sha256":"[0-9a-f]{64}"', ('"raw_sha256":"' + ('f' * 64) + '"'))),
    (Set-Line $goldenLines 2 $intent.Replace('"byte_length":17', '"byte_length":18')),
    (Set-Line $goldenLines 2 $intent.Replace('"eyJzZWVkIjoiaW50ZW50In0="', '"eyJzZWVkIjoiaW50 ZW50In0="')),
    (Set-Line $goldenLines 3 $receipt.Replace('"etag":"\"0x8DD0000000000002\""', '"etag":""')),
    (Set-Line $goldenLines 2 $intent.Replace('{"byte_length":17', '{"byte_length": 17')),
    (Set-Line $goldenLines 2 $intent.Replace('vlite.dd009-seed-intent/1 {', 'vlite.dd009-seed-Intent/1 {')),
    (Set-Line $goldenLines 2 $intent.Replace('"schema":"vlite.dd009-seed-intent/1"', '"schema":"vlite.dd009-seed-receipt/1"')))) {
    $candidate = $lines
    Refuses { ConvertFrom-VLiteS8C4ProductLines $candidate } 'product-half'
}
$f = New-Fixture
$b = $f.Expected.binding
Assert ($b.principals.w0.incarnation.raw_sha256 -ceq (Get-VLiteS8Sha256 $f.Incarnations.w0.bytes) -and
    $b.principals.w0.principal.object_id -ceq $f.Documents[$f.Expected.identities.w0].properties.principalId -and
    $b.principals.run.object_id -ceq $f.Expected.runActorObjectId) 'the binding binds each retained incarnation and the run actor'
Assert ((ConvertTo-VLiteS8C4Canonical $b.scope) -ceq (ConvertTo-VLiteS8C4Canonical $f.Product.scope) -and
    (ConvertTo-VLiteS8C4Canonical $b.archive_target_digest) -ceq (ConvertTo-VLiteS8C4Canonical $f.Product.archive_target_digest)) 'the product half is the verb''s'
Refuses { New-VLiteS8C4CampaignBinding $f.Expected $null $f.Incarnations } 'product-half'
$foreignArchive = ConvertFrom-VLiteS8C4ProductLines (Set-Line $f.Lines 0 $script:GoldenProduct)
Refuses { New-VLiteS8C4CampaignBinding $f.Expected $foreignArchive $f.Incarnations } 'c4_binding_mismatch'
$tampered = @{ w0 = $f.Incarnations.w0; gw = $f.Incarnations.gw; drv = @{ ref = $f.Incarnations.drv.ref; bytes = $f.Incarnations.w0.bytes } }
Refuses { New-VLiteS8C4CampaignBinding $f.Expected $f.Product $tampered } 'incarnation'
$swapped = @{ w0 = $f.Incarnations.w0; gw = $f.Incarnations.gw; drv = $f.Incarnations.w0 }
Refuses { New-VLiteS8C4CampaignBinding $f.Expected $f.Product $swapped } 'incarnation'
# The same readback with its keys reordered: equal length, the same document, different retained bytes.
$readback = ConvertFrom-VLiteS8Json ([Text.Encoding]::UTF8.GetString($f.Incarnations.drv.bytes))
$reordered = [Text.Encoding]::UTF8.GetBytes('{"name":' + (ConvertTo-VLiteS8Canonical $readback.name) + ',"id":' + (ConvertTo-VLiteS8Canonical $readback.id) +
    ',"properties":' + (ConvertTo-VLiteS8Canonical $readback.properties) + '}')
Assert ($reordered.Length -eq $f.Incarnations.drv.bytes.Length -and (Get-VLiteS8Sha256 $reordered) -cne $f.Incarnations.drv.ref.raw_sha256) 'the reordered readback keeps its length'
$rebytes = @{ w0 = $f.Incarnations.w0; gw = $f.Incarnations.gw; drv = @{ ref = $f.Incarnations.drv.ref; bytes = $reordered } }
Refuses { New-VLiteS8C4CampaignBinding $f.Expected $f.Product $rebytes } 'incarnation'
$evidenceArchive = ConvertFrom-VLiteS8C4ProductLines (Set-Line $f.Lines 0 $f.Lines[0].Replace('"container":"s8-data"', '"container":"s8-evidence"'))
Refuses { New-VLiteS8C4CampaignBinding $f.Expected $evidenceArchive $f.Incarnations } 'c4_binding_mismatch'
# Amendment 3 P3: transfer-stage's one line names the requested operation, its next attempt and fence, and the
# reservation claim in the operations store's failover journal. A pretty report after it is never read.
$operation = '2' * 32
$parsedStage = ConvertFrom-VLiteS8C4StageLine @($script:GoldenStage, '{', '}') $b $operation
Assert ($parsedStage.operation_id -ceq $operation -and $parsedStage.attempt_id -ceq 'worker-0123456789abcdef0123456789abcdef' -and $parsedStage.fence -eq 3 -and
    [Text.Encoding]::UTF8.GetString($parsedStage.reservation.bytes) -ceq '{"reservation":1}' -and $parsedStage.reservation.etag -ceq '"0x8DD0000000000002"' -and
    $parsedStage.reservation.name -ceq 'control/tenant-operations/failover/reservation.json') 'the golden stage line decodes exactly'
foreach ($case in @(@{ lines = @(); op = $operation }, @{ lines = @($script:GoldenStage); op = ('3' * 32) }, @{ lines = @($script:GoldenStage); op = '' },
    @{ lines = @((New-StageLine @{ fence = 0 })); op = $operation }, @{ lines = @((New-StageLine @{ fence = '3' })); op = $operation },
    @{ lines = @((New-StageLine @{ attempt_id = 'worker:0123456789abcdef0123456789abcdef' })); op = $operation },
    @{ lines = @((New-StageLine @{ attempt_id = ('a' * 129) })); op = $operation },
    @{ lines = @((New-StageLine @{ operation_id = 'a:b' })); op = 'a:b' },
    @{ lines = @((New-StageLine -Tenant ('2' * 32))); op = $operation },
    @{ lines = @((New-StageLine -Name 'control/tenant-operations/reservation.json')); op = $operation },
    @{ lines = @((New-StageLine -Name 'seed/failover/reservation.json')); op = $operation },
    @{ lines = @((New-StageLine -Name 'control/tenant-operations/failover/')); op = $operation },
    @{ lines = @((New-StageLine @{ lease = 1 })); op = $operation }, @{ lines = @($script:GoldenStage.Replace('"fence":3,', '')); op = $operation },
    @{ lines = @($script:GoldenSeedIntent); op = $operation },
    @{ lines = @(($script:GoldenStage -creplace '"raw_sha256":"[0-9a-f]{64}"', ('"raw_sha256":"' + ('f' * 64) + '"'))); op = $operation })) {
    $candidate = $case
    Refuses { ConvertFrom-VLiteS8C4StageLine $candidate.lines $b $candidate.op } 'stage-line'
}
# Each line is at most 16 KiB (MAX_LINE): a product object over about 12 KiB cannot be carried.
$big = New-Object byte[] 11900
$leaf = 'r' * (1 + 16384 - (New-StageLine -Name 'control/tenant-operations/failover/r' -Bytes $big).Length)
$edge = New-StageLine -Name "control/tenant-operations/failover/$leaf" -Bytes $big
Assert ($edge.Length -eq 16384 -and (ConvertFrom-VLiteS8C4StageLine @($edge) $b $operation).reservation.bytes.Length -eq 11900) 'a line of exactly 16 KiB is read'
$overLine = New-StageLine -Name "control/tenant-operations/failover/${leaf}r" -Bytes $big
Refuses { ConvertFrom-VLiteS8C4StageLine @($overLine) $b $operation } 'stage-line'
# The ruling on P3: the harness republishes each object's exact bytes create-only, so every stage reference is an
# ordinary evidence reference whose retention_revision is the evidence ETag, never the product's.
$seedStage = New-VLiteS8C4SeedPreflightStage $f.Product $f.Retention
$suffixStage = New-VLiteS8C4SuffixLiveStage $parsedStage $f.Retention
foreach ($pair in @(@($seedStage.seed_intent, $f.Product.seed_intent), @($seedStage.seed_receipt, $f.Product.seed_receipt), @($suffixStage.reservation, $parsedStage.reservation))) {
    $ref = $pair[0]; $object = $pair[1]; $entry = $f.Published[$ref.name]
    Assert ($null -ne $entry -and [Convert]::ToBase64String($entry.bytes) -ceq [Convert]::ToBase64String($object.bytes) -and
        $ref.name -ceq "objects/$(Get-VLiteS8Sha256 $object.bytes)" -and $ref.byte_length -eq $object.bytes.Length -and $ref.media_type -ceq 'application/json' -and
        $ref.retention_revision -ceq $entry.etag -and $ref.retention_revision -cne $object.etag) "republished create-only under the evidence ETag: $($object.name)"
}
Assert ($seedStage.kind -ceq 'seed-preflight' -and $seedStage.Count -eq 3 -and $suffixStage.kind -ceq 'suffix-live' -and $suffixStage.Count -eq 5 -and
    $suffixStage.operation_id -ceq $operation -and $suffixStage.attempt_id -ceq 'worker-0123456789abcdef0123456789abcdef' -and $suffixStage.fence -eq 3) 'each stage carries the verb''s values'
foreach ($action in @({ New-VLiteS8C4SeedPreflightStage $null $f.Retention }, { New-VLiteS8C4SeedPreflightStage @{ seed_intent = $f.Product.seed_intent } $f.Retention },
    { New-VLiteS8C4SuffixLiveStage $null $f.Retention }, { New-VLiteS8C4SuffixLiveStage @{ operation_id = $operation; attempt_id = 'a'; fence = 0; reservation = $parsedStage.reservation } $f.Retention })) {
    Refuses $action 'stage'
}
# A refused stage publishes nothing: its checks run before the create-only PUT.
$unpublished = [Text.Encoding]::UTF8.GetBytes('{"reservation":2}')
Refuses { New-VLiteS8C4SuffixLiveStage @{ operation_id = $operation; attempt_id = 'a/b'; fence = 3; reservation = @{ bytes = $unpublished; name = 'n'; etag = 'e' } } $f.Retention } 'stage'
Assert (-not $f.Published.ContainsKey("objects/$(Get-VLiteS8Sha256 $unpublished)")) 'a refused stage publishes nothing'
$stage = $seedStage
$policy = New-VLiteS8C4Artifact ([Text.Encoding]::UTF8.GetBytes('policy')) 'text/plain' $f.Retention
$foundation = New-VLiteS8C4Foundation $f.State $f.Expected $f.Ledger $bytes $policy $f.SeedAuthorization
$parsed = ConvertFrom-VLiteS8C4Packet $foundation.Bytes
$bindingBytes = [Text.Encoding]::UTF8.GetBytes((ConvertTo-VLiteS8C4Canonical $b))
Assert ((ConvertTo-VLiteS8C4Canonical $parsed.binding) -ceq (ConvertTo-VLiteS8C4Canonical $b)) 'the packet carries the input binding byte for byte'
Assert ((ConvertTo-VLiteS8C4Canonical $parsed.binding_digest) -ceq (ConvertTo-VLiteS8C4Canonical @{ algorithm = 'sha256'
    domain = 'vlite.s8-c4-binding/1'; value = (Get-VLiteS8C4Digest 'vlite.s8-c4-binding/1' $bindingBytes) })) 'binding_digest is a TaggedDigest'
Assert ($parsed.bypass.digest.algorithm -ceq 'sha256' -and $parsed.bypass.digest.domain -ceq 'vlite.s8-c4-bypass/1' -and
    $parsed.bypass.digest.value -ceq (Get-VLiteS8C4Digest 'vlite.s8-c4-bypass/1' ([Text.Encoding]::UTF8.GetBytes((ConvertTo-VLiteS8C4Canonical @($foundation.Bypass)))))) 'the bypass digest is tagged'
Assert ($foundation.Digest.domain -ceq 'vlite.s8-c4-foundation/1' -and $foundation.Digest.value -ceq (Get-VLiteS8C4Digest 'vlite.s8-c4-foundation/1' $foundation.Bytes)) 'the foundation digest is tagged'
Assert ((ConvertTo-VLiteS8C4Canonical $parsed.seed_authorization) -ceq (ConvertTo-VLiteS8C4Canonical $f.SeedAuthorization) -and
    $parsed.evidence_container_id -ceq $f.Expected.evidenceContainerId.ToLowerInvariant()) 'the foundation carries seed_authorization and evidence_container_id'
$live = New-VLiteS8C4Live $f.State $f.Expected $f.Ledger $bytes $foundation $stage
$parsedLive = ConvertFrom-VLiteS8C4Packet $live.Bytes $f.Expected.binding
Assert ($parsedLive.foundation_digest.domain -ceq 'vlite.s8-c4-foundation/1' -and $parsedLive.foundation_digest.value -ceq $foundation.Digest.value -and
    (ConvertTo-VLiteS8C4Canonical $parsedLive.binding_digest) -ceq (ConvertTo-VLiteS8C4Canonical $parsed.binding_digest) -and
    $live.Digest.domain -ceq 'vlite.s8-c4-live/1' -and $live.Digest.value -ceq (Get-VLiteS8C4Digest 'vlite.s8-c4-live/1' $live.Bytes)) 'the live digests are tagged'
Refuses { ConvertFrom-VLiteS8C4Packet $live.Bytes } 'packet-schema'
$moved = Copy-Value $f.Expected; $moved.toolSha256 = '0' * 64; $moved.binding.tool_sha256 = '0' * 64
Refuses { New-VLiteS8C4Live $f.State $moved $f.Ledger $bytes $foundation $stage } 'c4_binding_mismatch'
$suffixLive = ConvertFrom-VLiteS8C4Packet (New-VLiteS8C4Live $f.State $f.Expected $f.Ledger $bytes $foundation $suffixStage).Bytes $f.Expected.binding
Assert ((ConvertTo-VLiteS8C4Canonical $parsedLive.stage) -ceq (ConvertTo-VLiteS8C4Canonical $seedStage) -and
    (ConvertTo-VLiteS8C4Canonical $suffixLive.stage) -ceq (ConvertTo-VLiteS8C4Canonical $suffixStage)) 'each built stage travels in a live packet unchanged'
function Get-Refs($Value) {
    if ($Value -is [Collections.IDictionary]) {
        if (((Get-VLiteS8C4SortedStrings @($Value.Keys)) -join ',') -ceq 'byte_length,media_type,name,raw_sha256,retention_revision') { ,$Value } else { foreach ($key in $Value.Keys) { Get-Refs $Value[$key] } }
    } elseif ($Value -is [array]) { foreach ($item in $Value) { Get-Refs $item } }
}
$refs = @(Get-Refs $parsed) + @(Get-Refs $parsedLive) + @($foundation.Ref, $live.Ref)
Assert ($refs.Count -gt 100) 'every page, ledger, plan, incarnation and packet is an ArtifactRef'
foreach ($ref in $refs) {
    $entry = $f.Published[$ref.name]
    Assert ($null -ne $entry -and $entry.etag -ceq $ref.retention_revision -and (Get-VLiteS8Sha256 $entry.bytes) -ceq $ref.raw_sha256 -and
        $entry.bytes.Length -eq $ref.byte_length) "retained create-only: $($ref.name)"
}
$noPublisher = New-Fixture; $noPublisher.State = @{ Send = $noPublisher.State.Send }
Refuses { Observe $noPublisher } 'retention'
$blank = New-Fixture; $blank.State = @{ Send = $blank.State.Send; Publish = { param($Name, $Bytes, $MediaType) '' } }
Refuses { Observe $blank } 'retention'
$archiveKey = $f.Archive.ToLowerInvariant()
$static = @('resources', 'account', 'containers', 'rg-assignments', 'eligibility', 'local-users', 'apps', 'jobs', "container:$archiveKey", "container-assignments:$archiveKey",
    "principal-assignments:$($f.Expected.runActorObjectId)")
foreach ($role in @('w0', 'gw', 'drv')) {
    $static += @("identity:$($f.Expected.identities[$role].ToLowerInvariant())", "federation:$($f.Expected.identities[$role].ToLowerInvariant())",
        "principal-assignments:$($f.Documents[$f.Expected.identities[$role]].properties.principalId)")
}
foreach ($kind in $static) { Assert (@($parsed.scans | Where-Object { $_.kind -ceq $kind -and $_.status -ceq 'complete' }).Count -eq 1) "static scan $kind" }
foreach ($scan in $parsed.scans) {
    for ($i = 0; $i -lt $scan.pages.Count; $i++) {
        $page = $scan.pages[$i]
        $request = [Text.Encoding]::UTF8.GetString($foundation.Artifacts[$page.request.raw_sha256])
        Assert ($page.ordinal -eq $i -and $page.status_code -eq 200 -and $request -cmatch '\A\{"method":"GET","path":"/subscriptions/[^"]+"\}\z') "page $i of $($scan.kind)"
    }
    Assert ($scan.status -ceq 'complete' -and $scan.pages[0].request.raw_sha256 -ceq $scan.request_sha256 -and
        $scan.pages[$scan.pages.Count - 1].continuation.kind -ceq 'terminal') "chain of $($scan.kind)"
}
$paged = @($parsed.scans | Where-Object { $_.kind -ceq 'rg-assignments' })[0]
$nextRequest = Get-VLiteS8Sha256 ([Text.Encoding]::UTF8.GetBytes((ConvertTo-VLiteS8Canonical @{ method = 'GET'; path = "$($f.Paged)&%24skiptoken=second" })))
Assert ($paged.pages.Count -eq 2 -and $paged.pages[0].continuation.kind -ceq 'next' -and $paged.pages[0].continuation.request_sha256 -ceq $nextRequest -and
    $paged.pages[1].request.raw_sha256 -ceq $nextRequest) 'a nextLink continuation names the next request exactly'
$denied = New-Fixture
$denied.Faults[(Get-VLiteS8C4Path 'local-users' $denied.Expected.accountId)] = @{ StatusCode = 403; Body = '{"error":{"code":"Forbidden"}}'; Headers = @{} }
$deniedFoundation = New-VLiteS8C4Foundation $denied.State $denied.Expected $denied.Ledger $bytes (New-VLiteS8C4Artifact ([Text.Encoding]::UTF8.GetBytes('policy')) 'text/plain' $denied.Retention) $denied.SeedAuthorization
$deniedScan = @((ConvertFrom-VLiteS8C4Packet $deniedFoundation.Bytes).scans | Where-Object { $_.kind -ceq 'local-users' })[0]
Assert ($deniedScan.status -ceq 'incomplete' -and $deniedScan.pages.Count -eq 1 -and $deniedScan.pages[0].status_code -eq 403 -and
    $deniedScan.pages[0].continuation.kind -ceq 'terminal') 'a 403 page is retained with its status and the scan is incomplete'
Check-Mutation { param($f) $f.Documents[$f.Expected.identities.gw].properties.clientId = New-VLiteS8Guid 'other-client' } 'c4_binding_mismatch'
$replaced = New-Fixture
$replaced.Documents[$replaced.Expected.identities.w0].properties.principalId = New-VLiteS8Guid 'replaced'
Assert ((Evaluate $replaced).result -ceq 'REFUSED') 'a replaced identity refuses'
Check-Mutation { param($f) $p = Get-VLiteS8PrincipalAssignmentsPath $f.Expected.runActorObjectId; $extra = Copy-Value $f.Lists[$p][0]
    $extra.id = "$($f.Expected.resourceGroupId)/providers/Microsoft.Authorization/roleAssignments/$(New-VLiteS8Guid 'run-extra')"
    $extra.properties.scope = $f.Expected.resourceGroupId; $f.Lists[$p] += $extra } 'c4_unledgered_assignment'
$bypassOnly = New-Fixture
$null = $bypassOnly.Documents.Remove($bypassOnly.Bypass[3].properties.roleDefinitionId)
Assert ((Evaluate $bypassOnly).result -ceq 'INCOMPLETE') 'an incomplete role definition is Pending even for a bypass-only role'
$lone = New-Fixture
$lone.Faults[(Get-VLiteS8C4Path 'local-users' $lone.Expected.accountId)] = @{ StatusCode = 200; Body = ('{"value":[{"id":"' + [string][char]0xD800 + '"}]}'); Headers = @{} }
$loneObserved = Observe $lone
$loneScan = @($loneObserved.scans | Where-Object { $_.kind -ceq 'local-users' })[0]
$altered = @($loneObserved.artifacts.Values | Where-Object { ([BitConverter]::ToString([byte[]]$_)).Contains('EF-BF-BD') })
Assert ($loneScan.status -ceq 'incomplete' -and $loneScan.pages.Count -eq 0 -and $altered.Count -eq 0) 'an invalid body is incomplete and nothing altered is retained'
function Add-Scan($Packet, $Scan) {
    $byKind = @{}
    foreach ($s in @($Packet.scans) + @($Scan)) { $byKind[$s.kind] = $s }
    $Packet.scans = @(foreach ($k in (Get-VLiteS8C4SortedStrings @($byKind.Keys))) { $byKind[$k] })
}
function Refuses-Packet([scriptblock]$Change, $Binding = $null) {
    $copy = Copy-Value $parsed
    & $Change $copy
    $wire = [Text.Encoding]::UTF8.GetBytes((ConvertTo-VLiteS8C4Canonical $copy))
    Refuses { ConvertFrom-VLiteS8C4Packet $wire $Binding } 'packet-schema'
}
$rgKey = $f.Expected.resourceGroupId.ToLowerInvariant()
$extraIdentity = Copy-Value @($parsed.scans | Where-Object { $_.kind -clike 'identity:*' })[0]
$extraIdentity.kind = "identity:$rgKey/providers/microsoft.managedidentity/userassignedidentities/extra"
$accepted = Copy-Value $parsed; Add-Scan $accepted $extraIdentity
$null = ConvertFrom-VLiteS8C4Packet ([Text.Encoding]::UTF8.GetBytes((ConvertTo-VLiteS8C4Canonical $accepted)))
Assert ($true) 'a complete dynamic scan of an allowed family in the RG is accepted'
Refuses-Packet { param($p) @($p.scans | Where-Object { $_.kind -ceq 'rg-assignments' })[0].pages[1].ordinal = 2 }
Refuses-Packet { param($p) @($p.scans | Where-Object { $_.kind -ceq 'rg-assignments' })[0].pages[0].continuation.request_sha256 = 'f' * 64 }
Refuses-Packet { param($p) @($p.scans | Where-Object { $_.kind -ceq 'rg-assignments' })[0].pages[1].continuation = @{ kind = 'next'; request_sha256 = 'f' * 64 } }
Refuses-Packet { param($p) $p.scans[0].pages[0].status_code = 404 }
Refuses-Packet { param($p) $p.scans[0].request_sha256 = 'f' * 64 }
Refuses-Packet { param($p) $p.scans = @($p.scans | Where-Object { $_.kind -cne "principal-assignments:$($f.Expected.runActorObjectId)" }) }
foreach ($kind in @("storage-keys:$archiveKey", "container:/subscriptions/$script:VLiteS8Subscription/resourcegroups/other/providers/microsoft.storage/storageaccounts/other/blobservices/default/containers/other",
    "revisions:$rgKey/providers/microsoft.app/jobs/other", "identity:$($rgKey.ToUpperInvariant())/providers/microsoft.managedidentity/userassignedidentities/other")) {
    $bad = Copy-Value $extraIdentity; $bad.kind = $kind
    Refuses-Packet { param($p) Add-Scan $p $bad }
}
Refuses-Packet { param($p) $p.binding_digest = $p.binding_digest.value }
Refuses-Packet { param($p) $p.binding_digest.value = 'f' * 64 }
Refuses-Packet { param($p) $p.bypass.digest.domain = 'vlite.s8-c4-live/1' }
Refuses-Packet { param($p) $null = $p.scans[0].pages[0].request.Remove('retention_revision') }
Refuses-Packet { param($p) $null = $p.Remove('seed_authorization') }
Refuses-Packet { param($p) $p.evidence_container_id = $archiveKey }
Refuses-Packet { param($p) $p.scans[0].status = 'incomplete' }
Refuses-Packet { param($p) $p.binding.scope.lineage = '0' * 16
    $p.binding_digest.value = Get-VLiteS8C4Digest 'vlite.s8-c4-binding/1' ([Text.Encoding]::UTF8.GetBytes((ConvertTo-VLiteS8C4Canonical $p.binding))) } $b
$nested = New-Fixture
$nested.Documents[$nested.Expected.accountId].properties.allowSharedKeyAccess = $null
$nested.Documents[$nested.Archive].properties.publicAccess = 'Blob'
$nestedPacket = ConvertFrom-VLiteS8C4Packet (New-VLiteS8C4Foundation $nested.State $nested.Expected $nested.Ledger $bytes (
    New-VLiteS8C4Artifact ([Text.Encoding]::UTF8.GetBytes('policy')) 'text/plain' $nested.Retention) $nested.SeedAuthorization).Bytes
Assert ($nestedPacket.result -ceq 'REFUSED' -and @($nestedPacket.findings | Where-Object { $_.code -ceq 'c4_storage_posture' }).Count -ge 2) 'an account and its container both refusing order bytewise by subject'
# Worked vectors (docs/.../dd009-s8-c4-vectors): the fixture's packets with a fixed clock and invocation ID,
# every dependent reference and digest recomputed. The committed files must equal a fresh generation.
function New-C4Vectors {
    $v = New-Fixture
    # The foundation retains the fixture ledger's exact JSONL, one Confirmed line per grant; the live ledger
    # byte-extends it with a step job's Planned and Confirmed lines.
    $ledgerBytes = ConvertTo-LedgerBytes $v.Ledger
    $policyRef = New-VLiteS8C4Artifact ([Text.Encoding]::UTF8.GetBytes('policy')) 'text/plain' $v.Retention
    $first = New-VLiteS8C4Foundation $v.State $v.Expected $v.Ledger $ledgerBytes $policyRef $v.SeedAuthorization
    $packet = ConvertFrom-VLiteS8C4Packet $first.Bytes
    $packet.observed_from = '2026-12-01T00:00:00Z'; $packet.observed_to = '2026-12-01T00:00:00Z'
    $foundationBytes = Get-VLiteS8C4CanonicalBytes $packet
    $null = ConvertFrom-VLiteS8C4Packet $foundationBytes $v.Expected.binding
    $stageRef = New-VLiteS8C4Artifact ([Text.Encoding]::UTF8.GetBytes('{"claim":"reservation"}')) 'application/json' $v.Retention
    $suffix = @{ kind = 'suffix-live'; operation_id = 'operation-1'; attempt_id = 'attempt-1'; fence = 7; reservation = $stageRef }
    $jobLines = New-JobLines $v
    $second = New-VLiteS8C4Live $v.State $v.Expected (@($v.Ledger) + @($jobLines[1])) (ConvertTo-LedgerBytes (@($v.Ledger) + $jobLines)) @{ Bytes = $foundationBytes; Artifacts = $first.Artifacts } $suffix
    $packet = ConvertFrom-VLiteS8C4Packet $second.Bytes $v.Expected.binding
    $packet.observed_from = '2026-12-01T00:05:00Z'; $packet.observed_to = '2026-12-01T00:05:00Z'; $packet.invocation_id = '0123456789abcdef0123456789abcdef'
    $liveBytes = Get-VLiteS8C4CanonicalBytes $packet
    $null = ConvertFrom-VLiteS8C4Packet $liveBytes $v.Expected.binding
    $objects = @{}
    foreach ($ref in @(Get-RefsFrom (ConvertFrom-VLiteS8C4Packet $foundationBytes)) + @(Get-RefsFrom $packet)) {
        $entry = $v.Published[$ref.name]
        $objects[$ref.name] = @{ name = $ref.name; media_type = $ref.media_type; retention_revision = $ref.retention_revision
            bytes_base64 = [Convert]::ToBase64String($entry.bytes) }
    }
    return [ordered]@{
        'binding.json' = (Get-VLiteS8C4CanonicalBytes $v.Expected.binding)
        'bypass.json' = (Get-VLiteS8C4CanonicalBytes @($first.Bypass))
        'foundation.json' = $foundationBytes
        'live.json' = $liveBytes
        'objects.json' = (Get-VLiteS8C4CanonicalBytes @(foreach ($name in (Get-VLiteS8C4SortedStrings @($objects.Keys))) { $objects[$name] }))
    }
}
function Get-RefsFrom($Value) { Get-Refs $Value }
$vectorDirectory = Join-Path $PSScriptRoot '..\..\..\docs\projects\feature-aca-ha\design-tenant-provisioning\dd009-s8-c4-vectors'
$vectors = New-C4Vectors
if ($WriteVectors) {
    $null = [IO.Directory]::CreateDirectory($vectorDirectory)
    foreach ($name in $vectors.Keys) { [IO.File]::WriteAllBytes((Join-Path $vectorDirectory $name), $vectors[$name]) }
}
foreach ($name in $vectors.Keys) {
    $path = Join-Path $vectorDirectory $name
    Assert ((Test-Path -LiteralPath $path) -and (Get-VLiteS8Sha256 ([IO.File]::ReadAllBytes($path))) -ceq (Get-VLiteS8Sha256 $vectors[$name])) "worked vector $name matches a fresh generation"
}
# Packet B's ledger rule (no_reader_sources.rs, verify_ledger_prefix) on the vectors themselves: each ledger object
# is exactly ledger_records LF-terminated JSON-object lines, and the live ledger starts with the foundation's bytes.
function Test-BLedger([byte[]]$Bytes, $Records) {
    $text = [Text.UTF8Encoding]::new($false, $true).GetString($Bytes)
    $lines = @($text.Split([char]10))
    return ($text.EndsWith("`n") -and $lines.Count - 1 -eq $Records -and
        @($lines[0..($lines.Count - 2)] | Where-Object { -not $_.StartsWith('{') -or (ConvertFrom-VLiteS8Json $_) -isnot [Collections.IDictionary] }).Count -eq 0)
}
$vectorObjects = @{}
foreach ($object in (ConvertFrom-VLiteS8Json ([Text.Encoding]::UTF8.GetString($vectors['objects.json'])))) { $vectorObjects[$object.name] = [Convert]::FromBase64String($object.bytes_base64) }
$vectorFoundation = ConvertFrom-VLiteS8C4Packet $vectors['foundation.json']
$vectorLive = ConvertFrom-VLiteS8C4Packet $vectors['live.json'] (ConvertFrom-VLiteS8Json ([Text.Encoding]::UTF8.GetString($vectors['binding.json'])))
$foundationLedger = $vectorObjects[$vectorFoundation.ledger.name]
$liveLedger = $vectorObjects[$vectorLive.ledger.name]
Assert ($vectorFoundation.ledger_records -eq 13 -and $vectorLive.ledger_records -eq 15 -and (Test-BLedger $foundationLedger $vectorFoundation.ledger_records) -and
    (Test-BLedger $liveLedger $vectorLive.ledger_records) -and $liveLedger.Length -gt $foundationLedger.Length -and
    [Convert]::ToBase64String($liveLedger, 0, $foundationLedger.Length) -ceq [Convert]::ToBase64String($foundationLedger)) 'the worked vectors satisfy packet B''s ledger rule'
# Item 0 drift guard: once S5's amendment 2 is in this checkout, the golden line and every shared
# type's fields must match its source (decision 36 amendment 1(a)).
$itemZero = 'S5 source absent; the pinned 20952d5d golden line was used'
$rustBinding = Join-Path $PSScriptRoot '..\..\..\src\server\tenant_provisioning\campaign_binding.rs'
$rustTypes = Join-Path $PSScriptRoot '..\..\..\src\server\failover_suffix\qualification.rs'
if ((Test-Path -LiteralPath $rustBinding) -or (Test-Path -LiteralPath $rustTypes)) {
    $itemZero = 'checked against the item 0 source'
    $text = [IO.File]::ReadAllLines($rustBinding)
    $start = [Array]::FindIndex($text, [Predicate[string]]{ param($line) $line.Contains('fn amendment2_the_two_lines_are_frozen') })
    $parts = [Collections.Generic.List[string]]::new()
    for ($i = $start; $i -ge 0 -and $i -lt $text.Count -and $text[$i].Trim() -cne ');'; $i++) {
        if ($text[$i] -cmatch '^\s*"(vlite\.dd009-product-binding/1 )",\s*$') { $parts.Add($Matches[1]) }
        elseif ($text[$i] -cmatch '^\s*r#"(.*)"#,\s*$') { $parts.Add($Matches[1]) }
    }
    Assert (($parts -join '') -ceq $script:GoldenProduct) 'drift: the golden product line is S5''s frozen line'
    $types = [IO.File]::ReadAllText($rustTypes)
    $map = @{ ArtifactRef = 'artifact'; Principal = 'principal'; WorkloadPrincipal = 'workload-principal'; TrustedStoreScope = 'tss'; Scope = 'scope'
        ArchiveTargetDigest = 'archive-digest'; TaggedDigest = 'tagged'; Platform = 'platform'; CampaignPrincipals = 'principals'; CampaignBinding = 'binding' }
    foreach ($type in $map.Keys) {
        $match = [regex]::Match($types, "pub\(in crate::server\) struct $type \{([^}]*)\}")
        $fields = @([regex]::Matches($match.Groups[1].Value, 'pub ([a-z0-9_]+):') | ForEach-Object { $_.Groups[1].Value })
        Assert ($match.Success -and ((Get-VLiteS8C4SortedStrings $fields) -join ',') -ceq ((Get-VLiteS8C4SortedStrings $script:VLiteS8C4Shapes[$map[$type]]) -join ',')) "drift: $type fields"
    }
}
# Amendment 3's drift guard: once S5's amendment 3 is in this checkout (its seed-intent marker exists), the three
# pinned lines must be its frozen test's lines, expanded with that test's own format arguments.
$amendment3 = 'amendment 3 pinned at 2100cd80'
if ((Test-Path -LiteralPath $rustBinding) -and [IO.File]::ReadAllText($rustBinding).Contains('SEED_INTENT_MARKER')) {
    $amendment3 = 'amendment 3 checked against the item 0 source'
    $text = [IO.File]::ReadAllLines($rustBinding)
    $start = [Array]::FindIndex($text, [Predicate[string]]{ param($line) $line.Contains('fn amendment3_the_stage_lines_are_frozen()') })
    $values = @{ TENANT = ('1' * 32); operation = ('2' * 32) }
    Assert ($start -ge 0 -and @($text | Where-Object { $_.Trim() -ceq "const TENANT: &str = `"$($values.TENANT)`";" }).Count -eq 1 -and
        @($text[$start..([Math]::Min($start + 60, $text.Count - 1))] | Where-Object { $_.Trim() -ceq 'let operation = "2".repeat(32);' }).Count -eq 1) 'drift: amendment 3''s frozen test and its arguments'
    $rendered = [Collections.Generic.List[string]]::new()
    $template = $null
    for ($i = $start + 1; $i -lt $text.Count -and $text[$i] -cnotmatch '^\s*(#\[test\]|fn )'; $i++) {
        if ($text[$i] -cmatch '^\s*"(vlite\.dd009-[a-z0-9-]+/1 )",\s*$') { $template = $Matches[1] }
        elseif ($null -ne $template -and $text[$i] -cmatch '^\s*r#"(.*)"#,\s*$') { $template += $Matches[1] }
        elseif ($null -ne $template -and $text[$i].Trim() -ceq '),') {
            # format!'s arguments are the line after concat!'s close: {0}, then {1}.
            $names = @($text[$i + 1].Trim().TrimEnd(',').Split(',') | ForEach-Object { $_.Trim() })
            for ($k = 0; $k -lt $names.Count; $k++) {
                Assert ($values.ContainsKey($names[$k])) "drift: unknown format argument $($names[$k])"
                $template = $template.Replace("{$k}", $values[$names[$k]])
            }
            $rendered.Add($template.Replace('{{', '{').Replace('}}', '}'))
            $template = $null
        }
    }
    Assert ($rendered.Count -eq 3 -and $rendered[0] -ceq $script:GoldenSeedIntent -and $rendered[1] -ceq $script:GoldenSeedReceipt -and
        $rendered[2] -ceq $script:GoldenStage) 'drift: the pinned amendment 3 lines are S5''s frozen lines'
}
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

# --- Batch 80 (coordinator rulings 1 to 3, 2026-12-09): the run's refs cache, a collection's connections, and the check
# of a live packet's age immediately before its request step ------------------------------------------------------------
function New-CountingPublisher([string[]]$Fail = @()) {
    # New-Publisher's create-only store, each call recorded as "<name> <media type>"; a name in Fail throws instead.
    $inner = New-Publisher
    $calls = [Collections.Generic.List[string]]::new()
    $publish = $inner.Publish
    $counted = {
        param([string]$Name, [byte[]]$Bytes, [string]$MediaType)
        $calls.Add("$Name $MediaType")
        if (@($Fail | Where-Object { [string]::Equals($_, $Name, [StringComparison]::Ordinal) }).Count -gt 0) { throw 'fixture publisher: the store did not answer' }
        return (& $publish $Name $Bytes $MediaType)
    }.GetNewClosure()
    return @{ Store = $inner.Store; Calls = $calls; Publish = $counted }
}
function Get-Normalized([byte[]]$Bytes, $Binding) {
    # A live packet without what makes each one new: its invocation and its window.
    $packet = ConvertFrom-VLiteS8C4Packet $Bytes $Binding
    foreach ($field in @('invocation_id', 'observed_from', 'observed_to')) { $packet.Remove($field) }
    return (ConvertTo-VLiteS8C4Canonical $packet)
}
# Ruling 1: one refs cache for the run. Phase 2's retention and its foundation collection fill it; the composition's
# retention and its live collection, given the same cache, take each artifact retained before as that exact ArtifactRef,
# with no store call. The live packet is the one a collection without the cache builds over the same store.
$f = New-Fixture
$ledger80 = ConvertTo-LedgerBytes $f.Ledger
$runCache = New-VLiteS8C4RefsCache
$store80 = New-CountingPublisher
$phase2 = New-VLiteS8C4Retention $store80.Publish $runCache
Assert ([object]::ReferenceEquals($phase2.Cache, $runCache) -and (New-VLiteS8C4Retention $store80.Publish).Cache -is [Collections.Generic.Dictionary[string, object]] -and
    -not [object]::ReferenceEquals((New-VLiteS8C4Retention $store80.Publish).Cache, $runCache)) 'batch 80: a retention keeps the run''s cache, or has its own'
$policy80 = New-VLiteS8C4Artifact ([Text.Encoding]::UTF8.GetBytes('policy')) 'text/plain' $phase2
$authorization80 = New-VLiteS8C4Artifact $f.Product.seed_authorization.bytes 'application/json' $phase2
$foundation80 = New-VLiteS8C4Foundation @{ Send = $f.State.Send; Publish = $phase2.Publish; Cache = $phase2.Cache } $f.Expected $f.Ledger $ledger80 $policy80 $authorization80
$retained80 = [string[]]$store80.Calls.ToArray()
$foundationRefs = @{}
foreach ($ref in @(@(Get-Refs (ConvertFrom-VLiteS8C4Packet $foundation80.Bytes)) + @($foundation80.Ref))) { $foundationRefs[$ref.raw_sha256] = $ref }
$store80.Calls.Clear()
$composition80 = New-VLiteS8C4Retention $store80.Publish $runCache
$stage80 = New-VLiteS8C4SeedPreflightStage $f.Product $composition80
$live80 = New-VLiteS8C4Live @{ Send = $f.State.Send; Publish = $composition80.Publish; Cache = $composition80.Cache } $f.Expected $f.Ledger $ledger80 $foundation80 $stage80
$parsed80 = ConvertFrom-VLiteS8C4Packet $live80.Bytes $f.Expected.binding
$shared = @(@(Get-Refs $parsed80) | Where-Object { $foundationRefs.ContainsKey($_.raw_sha256) })
Assert ($shared.Count -gt 40) "batch 80: the live packet repeats the foundation's artifacts ($($shared.Count))"
foreach ($ref in $shared) {
    Assert ((ConvertTo-VLiteS8C4Canonical $ref) -ceq (ConvertTo-VLiteS8C4Canonical $foundationRefs[$ref.raw_sha256])) "batch 80: a repeated artifact is the foundation's exact ArtifactRef: $($ref.name)"
}
$again = @($store80.Calls | Where-Object { $retained80 -ccontains $_ })
Assert ($again.Count -eq 0 -and $store80.Calls.Count -gt 0) "batch 80: no artifact retained before is sent to the store again ($($again.Count) of $($store80.Calls.Count) calls)"
Assert ($store80.Calls -ccontains "$($live80.Ref.name) application/json") 'batch 80: the live packet itself is new, and sent'
$uncached = New-VLiteS8C4Live @{ Send = $f.State.Send; Publish = $store80.Publish } $f.Expected $f.Ledger $ledger80 $foundation80 $stage80
Assert ((Get-Normalized $live80.Bytes $f.Expected.binding) -ceq (Get-Normalized $uncached.Bytes $f.Expected.binding)) 'batch 80: the packet is the one a collection without the cache builds over the same store'
# The key is the bytes' SHA-256 alone, as a retention's own refs are keyed (the coordinator's clarification of ruling 1,
# 2026-12-09). Across collections, the same bytes of the same type are the first exact ref, and of another type refuse
# artifact-type; neither calls the store. Keyed with the type, a mismatch would be a miss: a create-only PUT on
# objects/<hash>, its readback, then the store's conflict.
$typed = New-CountingPublisher
$typedCache = New-VLiteS8C4RefsCache
$body80 = [Text.Encoding]::UTF8.GetBytes('{"batch":80}')
$asJson = New-VLiteS8C4Artifact $body80 'application/json' (New-VLiteS8C4Retention $typed.Publish $typedCache)
$firstCalls = $typed.Calls.Count
Refuses { New-VLiteS8C4Artifact $body80 'text/plain' (New-VLiteS8C4Retention $typed.Publish $typedCache) } 'artifact-type'
Refuses { New-VLiteS8C4Artifact $body80 'application/x-ndjson' (New-VLiteS8C4Retention $typed.Publish $typedCache) } 'artifact-type'
Assert ($firstCalls -eq 1 -and $typed.Calls.Count -eq 1 -and $typedCache.Count -eq 1) "batch 80: a type mismatch across collections refuses artifact-type with no store call ($($typed.Calls -join '|'))"
$asJsonAgain = New-VLiteS8C4Artifact $body80 'application/json' (New-VLiteS8C4Retention $typed.Publish $typedCache)
Assert ($typed.Calls.Count -eq 1 -and (ConvertTo-VLiteS8C4Canonical $asJsonAgain) -ceq (ConvertTo-VLiteS8C4Canonical $asJson)) "batch 80: the same type across collections is the first exact ref, with no store call ($($typed.Calls -join '|'))"
# A publish that threw, or answered no revision, is never cached: the next retention sends the artifact.
$failCache = New-VLiteS8C4RefsCache
$down = New-CountingPublisher @("objects/$(Get-VLiteS8Sha256 $body80)")
$failed = ''
try { $null = New-VLiteS8C4Artifact $body80 'application/json' (New-VLiteS8C4Retention $down.Publish $failCache) } catch { $failed = $_.Exception.Message }
Refuses { New-VLiteS8C4Artifact $body80 'application/json' (New-VLiteS8C4Retention { param($Name, $Bytes, $MediaType) '' } $failCache) } 'retention'
$up = New-CountingPublisher
$after = New-VLiteS8C4Artifact $body80 'application/json' (New-VLiteS8C4Retention $up.Publish $failCache)
Assert ($failed -ceq 'fixture publisher: the store did not answer' -and $up.Calls.Count -eq 1 -and $after.retention_revision -ceq $up.Store[$after.name].etag -and
    $failCache.Count -eq 1) "batch 80: a failed or refused publish is never cached ('$failed', $($up.Calls.Count) calls)"
Refuses { New-VLiteS8C4Retention $up.Publish @{} } 'retention'
Refuses { Invoke-VLiteS8C4Collect @{ Send = $f.State.Send; Publish = $f.State.Publish; Cache = @{} } $f.Expected } 'retention'
# Ruling 2: a collection's sends share one client per sender, and the collection's end disposes it, on a throw too. The
# send stands in for a live sender: it takes its lease as the live senders do (Get-VLiteS8ConnectionLease).
$connections = $script:VLiteS8Connections
$leaseOf = ${function:Get-VLiteS8ConnectionLease}
$depth = [int]$connections.Depth
$scope = @{ Depths = [Collections.Generic.List[int]]::new(); Made = [Collections.Generic.List[object]]::new(); Owner = @{} }
$fixtureSend = $f.State.Send
$leasing = {
    param($Method, $Path, $Body, $Headers)
    $scope.Depths.Add([int]$connections.Depth)
    $null = & $leaseOf $connections $scope.Owner { $made = @{ Handler = [IO.MemoryStream]::new(); Client = [IO.MemoryStream]::new() }; $scope.Made.Add($made); return $made }
    return (& $fixtureSend $Method $Path $Body $Headers)
}.GetNewClosure()
$null = Invoke-VLiteS8C4Collect @{ Send = $leasing; Publish = $f.State.Publish } $f.Expected
Assert ($scope.Depths.Count -gt 10 -and @($scope.Depths | Where-Object { $_ -ne $depth + 1 }).Count -eq 0) "batch 80: every send of a collection is inside its connection scope ($(@($scope.Depths | Select-Object -Unique) -join ','))"
Assert ($scope.Made.Count -eq 1) "batch 80: one client per sender for a whole collection ($($scope.Made.Count) made)"
Assert ([int]$connections.Depth -eq $depth -and $connections.Leases.Count -eq 0 -and -not $scope.Made[0].Client.CanRead -and -not $scope.Made[0].Handler.CanRead) 'batch 80: the collection''s end disposes its client and handler, and closes the scope'
$scope.Depths.Clear(); $scope.Made.Clear()
$publishes = @{ n = 0 }
$fixturePublish = $f.State.Publish
$failing = {
    param([string]$Name, [byte[]]$Bytes, [string]$MediaType)
    $publishes.n++
    if ($publishes.n -ge 3) { throw 'fixture publisher: the store went away' }
    return (& $fixturePublish $Name $Bytes $MediaType)
}.GetNewClosure()
$thrown = ''
try { $null = Invoke-VLiteS8C4Collect @{ Send = $leasing; Publish = $failing } $f.Expected } catch { $thrown = $_.Exception.Message }
Assert ($thrown -ceq 'fixture publisher: the store went away' -and $scope.Made.Count -eq 1 -and [int]$connections.Depth -eq $depth -and $connections.Leases.Count -eq 0 -and
    -not $scope.Made[0].Client.CanRead -and -not $scope.Made[0].Handler.CanRead) "batch 80: a collection that throws still disposes its client and closes its scope ('$thrown', $($scope.Made.Count) made, depth $($connections.Depth))"
# Ruling 3: the check, from the packet's exact bytes and the consumer's clock in whole UTC seconds, as B measures it.
function ConvertTo-WindowBytes([string]$From, [string]$To) {
    return ,([Text.UTF8Encoding]::new($false).GetBytes('{"invocation_id":"' + ('0' * 32) + '","observed_from":"' + $From + '","observed_to":"' + $To + '","schema":"vlite.s8-c4-live/1"}'))
}
function Show-Check($Check) {
    return "$(@($Check.Keys) -join ',') | $($Check.observed_from) $($Check.observed_to) $($Check.checked_at) $($Check.age_seconds) $($Check.age_seconds.GetType().Name) $($Check.verdict)"
}
$window = ConvertTo-WindowBytes '2026-12-09T10:00:00Z' '2026-12-09T10:00:30Z'
$at = [DateTime]::new(2026, 12, 9, 10, 3, 0, [DateTimeKind]::Utc)
$checked = Show-Check (Get-VLiteS8C4LiveCheck $window $at)
Assert ($checked -ceq 'observed_from,observed_to,checked_at,age_seconds,verdict | 2026-12-09T10:00:00Z 2026-12-09T10:00:30Z 2026-12-09T10:03:00.0000000Z 180 Int64 fresh') "batch 80: 180 s past observed_from is fresh ($checked)"
$checked = Show-Check (Get-VLiteS8C4LiveCheck $window $at.AddTicks(9999999))
Assert ($checked.EndsWith(' 180 Int64 fresh', [StringComparison]::Ordinal)) "batch 80: whole seconds, as B's now_ms / 1000: 180.9999999 s is 180 ($checked)"
$checked = Show-Check (Get-VLiteS8C4LiveCheck $window $at.AddSeconds(1))
Assert ($checked.EndsWith(' 181 Int64 stale', [StringComparison]::Ordinal)) "batch 80: 181 s is stale ($checked)"
$checked = Show-Check (Get-VLiteS8C4LiveCheck $window ([DateTimeOffset]::new(2026, 12, 9, 15, 33, 1, [TimeSpan]::FromMinutes(330))))
Assert ($checked.EndsWith(' 2026-12-09T10:03:01.0000000Z 181 Int64 stale', [StringComparison]::Ordinal)) "batch 80: a DateTimeOffset is its UTC instant ($checked)"
$checked = Show-Check (Get-VLiteS8C4LiveCheck $window $at.AddSeconds(-150))
Assert ($checked.EndsWith(' 30 Int64 fresh', [StringComparison]::Ordinal)) "batch 80: a check at observed_to ($checked)"
foreach ($clock in @($at.AddSeconds(-151), [DateTime]::SpecifyKind($at, [DateTimeKind]::Local), [DateTime]::SpecifyKind($at, [DateTimeKind]::Unspecified),
        '2026-12-09T10:03:00Z', $null, [long]1765274580)) {
    $now80 = $clock
    Refuses { Get-VLiteS8C4LiveCheck $window $now80 } 'live-window'
}
$utf8Strict = [Text.UTF8Encoding]::new($false)
$invalid = ConvertTo-WindowBytes '2026-12-09T10:00:00Z' '2026-12-09T10:00:30Z'
$invalid[3] = 0xFF
foreach ($bytes in @((ConvertTo-WindowBytes '2026-12-09T10:00:31Z' '2026-12-09T10:00:30Z'), (ConvertTo-WindowBytes '2026-12-09T10:00:00.5Z' '2026-12-09T10:00:30Z'),
        (ConvertTo-WindowBytes '2026-12-09T10:00:00+00:00' '2026-12-09T10:00:30Z'), (ConvertTo-WindowBytes '2026-12-09 10:00:00Z' '2026-12-09T10:00:30Z'),
        (ConvertTo-WindowBytes '2026-02-30T10:00:00Z' '2026-12-09T10:00:30Z'), (ConvertTo-WindowBytes '2026-12-09T10:00:00z' '2026-12-09T10:00:30Z'),
        $utf8Strict.GetBytes('{"invocation_id":"x","observed_to":"2026-12-09T10:00:30Z"}'),
        $utf8Strict.GetBytes('{"Observed_from":"2026-12-09T10:00:00Z","observed_to":"2026-12-09T10:00:30Z"}'),
        $utf8Strict.GetBytes('{"observed_from":1765274400,"observed_to":"2026-12-09T10:00:30Z"}'),
        $utf8Strict.GetBytes('[{"observed_from":"2026-12-09T10:00:00Z","observed_to":"2026-12-09T10:00:30Z"}]'),
        $utf8Strict.GetBytes(' {"observed_from":"2026-12-09T10:00:00Z","observed_to":"2026-12-09T10:00:30Z"}'), $invalid, [byte[]]::new(0))) {
    $packet80 = [byte[]]$bytes
    Refuses { Get-VLiteS8C4LiveCheck $packet80 $at } 'live-window'
}
$real = Get-VLiteS8C4LiveCheck $live80.Bytes ([DateTime]::UtcNow)
Assert ($real.verdict -ceq 'fresh' -and $real.observed_from -ceq $parsed80.observed_from -and $real.observed_to -ceq $parsed80.observed_to -and $real.age_seconds -ge 0) 'batch 80: a collected live packet is checked from its own window'
Assert ((Get-VLiteS8C4LiveStaleReason) -ceq ('3 live C4 packets collected, none within 180 s of its observed_from at its request step; B consumes a live packet only ' +
    'within the product''s 300 s window (no_reader_sources.rs), so none was dispatched')) 'batch 80: a consumer''s stop names the product''s 300 s window'
if (-not $Mutants) { Exit-VLiteS8AzGuard $azGuard }
Write-Output "s8-c4-evidence: $script:Checks checks passed ($itemZero; $amendment3)"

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
        # C11 forges a 403 as an empty 200 before its page is recorded. At v0's target, after the recording,
        # v1's page-chain self-check already makes the scan incomplete, so the mutant would be equivalent.
        @('C11', 's8-c4-evidence.ps1', '$response = Invoke-VLiteS8Arm $source $Method $Path $Body $Headers', '$response = Invoke-VLiteS8Arm $source $Method $Path $Body $Headers; if ($response.StatusCode -eq 403) { $response = @{ StatusCode = 200; Body = ''{"value":[]}''; Headers = @{} } }'),
        @('C12', 's8-c4-evidence.ps1', 'Add-VLiteS8C4Finding $findings ''c4_w1_present'' ''refuse'' $item.id', '$null = $item.id'),
        @('C13', 's8-c4-evidence.ps1', "if (`$container.Contains('image') -and `$container.image -cne `$image)", 'if ($false)'),
        @('C14', 's8-c4-evidence.ps1', '$conditional = -not [string]::IsNullOrEmpty($p.condition)', '$conditional = -not [string]::IsNullOrEmpty($p.condition); if ($conditional) { $cap.capability = ''None'' }'),
        @('C15', 's8-c4-evidence.ps1', '$unknown = @{ capability = ''Unknown''; write = $false }', '$unknown = @{ capability = ''None''; write = $false }'),
        @('C16', 's8-c4-evidence.ps1', '$block.dataActions $block.notDataActions', '$block.dataActions @($RoleDefinition.properties.permissions | ForEach-Object { $_.notDataActions })'),
        @('C17', 's8-c4-evidence.ps1', '$stream.Write($length, 0, 8)', ''),
        @('C18', 'qualify-disposable-writer.ps1', '[Array]::Sort($keys, [StringComparer]::Ordinal)', '[Array]::Sort($keys, [StringComparer]::Ordinal); [Array]::Reverse($keys)'),
        @('C19', 's8-c4-evidence.ps1', '$Value -is [int] -or $Value -is [long]', '$Value -is [int] -or $Value -is [long] -or $Value -is [double]'),
        @('C20', 's8-c4-evidence.ps1', 'return ($lines -join "`n")', '$lines += $Evidence.Bypass[0].principalId; return ($lines -join "`n")'),
        @('C21', 's8-c4-evidence.ps1', 'if ((ConvertTo-VLiteS8C4Canonical $foundationPacket.binding_digest) -cne (ConvertTo-VLiteS8C4Canonical $bindingDigest))', 'if ($false)'),
        @('C22', 's8-c4-evidence.ps1', 'Add-VLiteS8C4Finding $findings ''c4_protocol_identity_extra_grant'' ''refuse'' $assignment.id', '$null = $assignment.id'),
        @('C23', 's8-c4-evidence.ps1', 'Add-VLiteS8C4Finding $findings ''c4_protocol_identity_federated'' ''refuse'' $id', '$null = $id'),
        @('C24', 's8-c4-evidence.ps1', 'Add-VLiteS8C4Finding $findings ''c4_evidence_writer'' ''refuse'' $assignment.id', '$null = $assignment.id'),
        @('C25', 's8-c4-evidence.ps1', "if (`$LedgerBytes[`$i] -ne `$original[`$i])", 'if ($false)'),
        # Decision 36 and amendment 1 (the conformance).
        @('D01', 's8-c4-evidence.ps1', '$packet.binding_digest = Get-VLiteS8C4Tagged ''vlite.s8-c4-binding/1''', '$packet.binding_digest = Get-VLiteS8C4Tagged ''vlite.s8-c4-foundation/1'''),
        @('D02', 's8-c4-evidence.ps1', '$continuation = @{ kind = ''next''; request_sha256 = (Get-VLiteS8Sha256 $next) }', '$continuation = @{ kind = ''terminal'' }'),
        @('D03', 's8-c4-evidence.ps1', 'status_code = [long]$response.StatusCode', 'status_code = [long]200'),
        @('D04', 's8-c4-evidence.ps1', 'retention_revision = $revision }', 'retention_revision = ''"0x8DD0000000000000"'' }'),
        @('D05', 's8-c4-evidence.ps1', '$objectIds = @($binding.principals.run.object_id) + @(foreach', '$objectIds = @(foreach'),
        @('D06', 's8-c4-evidence.ps1', '"container:$($id.ToLowerInvariant())" (Get-VLiteS8ArmExactPath $id)', '"container:$id" (Get-VLiteS8ArmExactPath $id)'),
        @('D07', 's8-c4-evidence.ps1', '(ConvertTo-VLiteS8C4Canonical $value) -cne $json -or ', ''),
        @('D08', 's8-c4-evidence.ps1', '$archive.container -ceq $Expected.evidenceContainerId.ToLowerInvariant() -or', '$false -or'),
        @('D09', 's8-c4-evidence.ps1', 'Add-VLiteS8C4Finding $findings ''c4_binding_mismatch'' ''refuse'' $bound.resource_id', '$null = $bound.resource_id'),
        @('D10', 's8-c4-evidence.ps1', 'return ,([Text.UTF8Encoding]::new($false, $true).GetBytes($Text))', 'return ,([Text.UTF8Encoding]::new($false, $false).GetBytes($Text))'),
        @('D11', 's8-c4-evidence.ps1', '(Get-VLiteS8Sha256 $bytes) -cne $incarnation.ref.raw_sha256 -or ', ''),
        @('D12', 's8-c4-evidence.ps1', 'if (-not (Test-VLiteS8C4PageChain $scan)) { throw ''chain'' }', ''),
        @('D13', 's8-c4-evidence.ps1', 'Assert-VLiteS8C4Matrix $packet.scans $Binding', '$null = $Binding'),
        @('D14', 's8-c4-evidence.ps1', 'if ($scan.status -cne ''complete'') { Add-VLiteS8C4Finding', 'if ($scan.status -cne ''complete'' -and $scan.kind -cnotlike ''role-definition:*'') { Add-VLiteS8C4Finding'),
        @('D15', 's8-c4-evidence.ps1', '(Get-VLiteS8Sha256 $bytes) -cne $Object.raw_sha256 -or', '$false -or'),
        @('D16', 's8-c4-evidence.ps1', 'if (@($families | Where-Object { $kind -cmatch $_ }).Count -ne 1) { throw ''s8_c4_refused: packet-schema'' }', ''),
        @('D17', 's8-c4-evidence.ps1', '$escaped = [regex]::Escape($rg)', '$escaped = ''/subscriptions/[0-9a-f-]+/resourcegroups/[a-z0-9._()-]+'''),
        @('D18', 's8-c4-evidence.ps1', '$deduplicated["$($finding.code)|$($finding.subject)"] = $finding', '$deduplicated["$($finding.code)|$($finding.subject)|$($finding.disposition)"] = $finding'),
        @('D19', 's8-c4-evidence.ps1', 'Where-Object { $kind -cmatch $_ }', 'Where-Object { $kind -match $_ }'),
        @('D20', 's8-c4-evidence.ps1', 'if ($packet.binding_digest.value -cne (Get-VLiteS8C4Digest ''vlite.s8-c4-binding/1'' (Get-VLiteS8C4CanonicalBytes $Binding))) { throw ''binding-digest'' }', ''),
        # The ledger correction (lane B round 2): ledger_records counts lines, and the records are the bytes' latest lines.
        @('D21', 's8-c4-evidence.ps1', 'return [long]($lines.Count - 1)', 'return [long]$order.Count'),
        @('D22', 's8-c4-evidence.ps1', 'if ($records.Count -ne $order.Count) { throw ''records'' }', ''),
        @('D23', 's8-c4-evidence.ps1', 'if ((ConvertTo-VLiteS8Canonical $records[$i]) -cne (ConvertTo-VLiteS8Canonical $latest[$order[$i]])) { throw ''records'' }', ''),
        @('D24', 's8-c4-evidence.ps1', 'if ($jsonl.Length -gt 0 -and -not $jsonl.EndsWith("`n")) { throw ''torn'' }', ''),
        @('D25', 's8-c4-evidence.ps1', 'if (-not $lines[$i].StartsWith(''{'', [StringComparison]::Ordinal)) { throw ''line'' }', ''),
        @('D26', 's8-c4-evidence.ps1', ' -or $record.resourceId -isnot [string]', ''),
        @('D27', 's8-c4-evidence.ps1', '$jsonl = [Text.UTF8Encoding]::new($false, $true).GetString($Bytes)', '$jsonl = [Text.UTF8Encoding]::new($false, $false).GetString($Bytes)'),
        @('D28', 's8-c4-evidence.ps1', '$Bytes.Length -gt $script:VLiteS8C4LedgerLimit', '$false'),
        @('D29', 's8-c4-evidence.ps1', '$script:VLiteS8C4LedgerLimit = 16MB', '$script:VLiteS8C4LedgerLimit = 32MB'),
        @('D30', 's8-c4-evidence.ps1', '$foundationLines -ne $foundationPacket.ledger_records', '$false'),
        @('D31', 's8-c4-evidence.ps1', '$Bytes.Length -gt $script:VLiteS8C4LedgerLimit', '$Bytes.Length -ge $script:VLiteS8C4LedgerLimit'),
        # Item 0 amendment 3: the verbs' lines and the stages built from them.
        @('D32', 's8-c4-evidence.ps1', 'if ($object.name -cne "$origins$($entry[3])") { throw ''seed-name'' }', ''),
        @('D33', 's8-c4-evidence.ps1', '$Object.tenant_id -cne $TenantId -or ', ''),
        @('D34', 's8-c4-evidence.ps1', 'Assert-VLiteS8C4Fields $Object (@(''schema'', ''tenant_id'', ''name'', ''etag'', ''raw_sha256'', ''byte_length'', ''bytes_base64'') + $Extra)', ''),
        @('D35', 's8-c4-evidence.ps1', '[Convert]::ToBase64String($bytes) -cne $Object.bytes_base64 -or ', ''),
        @('D36', 's8-c4-evidence.ps1', '$value.operation_id -cne $OperationId -or', '$false -or'),
        @('D37', 's8-c4-evidence.ps1', '-not $reservation.name.StartsWith($journal, [StringComparison]::Ordinal) -or ', ''),
        @('D38', 's8-c4-evidence.ps1', '$reservation.name.Length -le $journal.Length', '$false'),
        @('D39', 's8-c4-evidence.ps1', '$Value.fence -ge 1 -and ', ''),
        @('D40', 's8-c4-evidence.ps1', '$Value.attempt_id -cmatch ''\A[A-Za-z0-9._-]{1,128}\z'' -and', '$true -and'),
        @('D41', 's8-c4-evidence.ps1', '$Value.operation_id -cmatch ''\A[A-Za-z0-9._-]{1,128}\z'' -and', '$true -and'),
        @('D42', 's8-c4-evidence.ps1', '$Line.Length -gt 16384', '$Line.Length -gt 16385'),
        @('D43', 's8-c4-evidence.ps1', '-not $Line.StartsWith("$Marker ", [StringComparison]::Ordinal)', '$false'),
        @('D44', 's8-c4-evidence.ps1', ' -or $value.schema -cne $Marker', ''),
        @('D45', 's8-c4-evidence.ps1', '{ $stage[$field] = New-VLiteS8C4Artifact $Product[$field].bytes ''application/json'' $Retention }', '{ $stage[$field] = New-VLiteS8C4Artifact $Product[$field].bytes ''application/json'' $Retention; $stage[$field].retention_revision = $Product[$field].etag }'),
        @('D46', 's8-c4-evidence.ps1', '$stage[$field] = New-VLiteS8C4Artifact $Product[$field].bytes', '$stage[$field] = New-VLiteS8C4Artifact $Product.seed_intent.bytes'),
        @('D47', 's8-c4-evidence.ps1', '$reservation = New-VLiteS8C4Artifact $Stage.reservation.bytes ''application/json'' $Retention', '$reservation = New-VLiteS8C4Artifact $Stage.reservation.bytes ''application/json'' $Retention; $reservation.retention_revision = $Stage.reservation.etag'),
        @('D48', 's8-c4-evidence.ps1', ' -or -not (Test-VLiteS8C4StageIds $Stage)', ''),
        @('D49', 's8-c4-evidence.ps1', ' -or $Product.seed_receipt.bytes -isnot [byte[]]', ''),
        @('D50', 's8-c4-evidence.ps1', ', @(3, ''vlite.dd009-seed-receipt/1'', ''seed_receipt'', ''seed-receipt.json'')', ''),
        # Decision 41 section 1.4: the operations container's writers.
        @('D51', 's8-c4-evidence.ps1', 'if (-not $latest.ContainsKey($assignment.id) -or $assignment.id -inotIn @($Expected.grants | ForEach-Object { $_.id })) {', 'if ((-not $latest.ContainsKey($assignment.id) -or $assignment.id -inotIn @($Expected.grants | ForEach-Object { $_.id })) -and ((Test-VLiteS8C4Below $p.scope $archive) -or (Test-VLiteS8C4Below $archive $p.scope))) {'),
        @('D52', 's8-c4-evidence.ps1', 'if (-not $latest.ContainsKey($assignment.id) -or $assignment.id -inotIn @($Expected.grants | ForEach-Object { $_.id })) {', 'if ((-not $latest.ContainsKey($assignment.id) -or $assignment.id -inotIn @($Expected.grants | ForEach-Object { $_.id })) -and -not $p.scope.EndsWith(''/containers/s8-control'', [StringComparison]::OrdinalIgnoreCase)) {'),
        @('D53', 's8-c4-evidence.ps1', '$bypass[$key] = @{ principalId = $p.principalId.ToLowerInvariant()', 'if ($cap.write) { Add-VLiteS8C4Finding $findings ''c4_unledgered_assignment'' ''refuse'' $entry.id }; $bypass[$key] = @{ principalId = $p.principalId.ToLowerInvariant()'),
        # The batch-62 audit: N2's originals, N3's census and ARM's other spelling.
        @('D54', 's8-c4-evidence.ps1', 'if (-not $original -and $container.Contains(''image'')', 'if ($container.Contains(''image'')'),
        @('D55', 's8-c4-evidence.ps1', 'if ($recorded.Count -ne 1 -or (Get-VLiteS8ArmProjection $template) -cne $recorded[0]) { Add-VLiteS8C4Finding $findings ''c4_template_drift'' ''refuse'' $item.id }', ''),
        @('D56', 's8-c4-evidence.ps1', '$present = @($admitted | Where-Object { $null -eq $latest[$_] -or $latest[$_].result -cne ''Absent'' })', '$present = $admitted'),
        @('D57', 's8-c4-evidence.ps1', '$resource.id -inotIn $present -and', '$resource.id -inotIn $admitted -and'),
        @('D58', 's8-c4-evidence.ps1', 'foreach ($id in $present) {', 'foreach ($id in $admitted) {'),
        @('D59', 's8-c4-evidence.ps1', 'try { $type = Get-VLiteS8ArmType (ConvertTo-VLiteS8C4Spelling $item.id) }', 'try { $type = Get-VLiteS8ArmType $item.id }'),
        @('D60', 's8-c4-evidence.ps1', 'try { $null = Get-VLiteS8ArmType (ConvertTo-VLiteS8C4Spelling $item.id) }', 'try { $null = Get-VLiteS8ArmType $item.id }'),
        @('D61', 's8-c4-evidence.ps1', '  ForEach-Object { ConvertTo-VLiteS8C4Spelling $_.id })', '  ForEach-Object { $_.id })'),
        @('D62', 's8-c4-evidence.ps1', '$Id.IndexOf(''/'', $prefix.Length, [StringComparison]::Ordinal) -lt 0', '$true'),
        @('D63', 's8-c4-evidence.ps1', '$Id.StartsWith($prefix, [StringComparison]::OrdinalIgnoreCase)', '$Id.StartsWith($prefix, [StringComparison]::Ordinal)'),
        @('D64', 's8-c4-evidence.ps1', 'if (@($Expected.originalTemplates.Keys).Count -ne $originalWorkloads.Count) { throw ''s8_c4_refused: expected'' }', ''),
        @('D65', 's8-c4-evidence.ps1', ' -or $recorded[0] -cnotmatch ''\A[0-9a-f]{64}\z''', ''),
        @('D66', 's8-c4-evidence.ps1', '@($workloads | ForEach-Object { ConvertTo-VLiteS8C4Spelling $_.id })', '@($workloads | ForEach-Object { $_.id })'),
        @('D67', 's8-c4-evidence.ps1', 'if ($id -inotIn $present -and', 'if ($id -inotIn $admitted -and'),
        # Batch 73, the live shape probe (M5): a missing env projects as [], and named envs are still compared.
        @('D68', 's8-c4-evidence.ps1', '@($container.env | Where-Object { $null -ne $_ } | ForEach-Object { $_.name })', '@($container.env | ForEach-Object { $_.name })'),
        @('D69', 's8-c4-evidence.ps1', '@($container.env | Where-Object { $null -ne $_ } | ForEach-Object { $_.name })', '@()'),
        # Batch 80 (coordinator rulings 1 to 3, 2026-12-09): the run's refs cache, the collection's connection scope and the
        # live packet's check. Each anchor is found once in its file.
        @('K01', 's8-c4-evidence.ps1', '    $cache = $State[''Cache'']', '    $cache = New-VLiteS8C4RefsCache'),
        @('K02', 's8-c4-evidence.ps1', '    if ($null -eq $Cache) { $Cache = New-VLiteS8C4RefsCache }', '    $Cache = New-VLiteS8C4RefsCache'),
        @('K03', 's8-c4-evidence.ps1', '    if ($null -ne $cache -and $cache.ContainsKey($hash)) {', '    if ($null -ne $cache -and $cache.ContainsKey($hash) -and [string]::Equals([string]$cache[$hash][''media_type''], $MediaType, [StringComparison]::Ordinal)) {'),
        @('K04', 's8-c4-evidence.ps1', '    $revision = & $Retention.Publish $name ([byte[]]$Bytes.Clone()) $MediaType', '    $revision = & $Retention.Publish $name ([byte[]]$Bytes.Clone()) $MediaType; if ($null -ne $cache) { $cache[$hash] = @{ name = $name; raw_sha256 = $hash; byte_length = [long]$Bytes.Length; media_type = $MediaType; retention_revision = [string]$revision } }'),
        @('K05', 's8-arm-transport.ps1', '    $script:VLiteS8Connections.Depth = [int]$script:VLiteS8Connections.Depth + 1', '    $null = 0'),
        @('K06', 's8-c4-evidence.ps1', '    finally { Close-VLiteS8ConnectionScope }', '    catch { throw }; Close-VLiteS8ConnectionScope'),
        @('K07', 's8-arm-transport.ps1', '    foreach ($lease in $Connections.Leases) { if ([object]::ReferenceEquals($lease.Owner, $Owner)) { return $lease } }', '    $null = 0'),
        @('K08', 's8-arm-transport.ps1', '            if ($disposable -is [IDisposable]) { try { $disposable.Dispose() } catch { $null = $_ } }', '            $null = $disposable'),
        @('K09', 's8-c4-evidence.ps1', '        $verdict = ''stale''', '        $verdict = ''fresh'''),
        @('K10', 's8-c4-evidence.ps1', 'if ($age -le [long]$script:VLiteS8C4LiveFreshSeconds)', 'if ($age -lt [long]$script:VLiteS8C4LiveFreshSeconds)'),
        @('K11', 's8-c4-evidence.ps1', 'if ($age -le [long]$script:VLiteS8C4LiveFreshSeconds)', 'if ($age -le ([long]$script:VLiteS8C4LiveFreshSeconds + 1))'),
        @('K12', 's8-c4-evidence.ps1', '    $age = $clockSeconds - [long]$seconds[''observed_from'']', '    $age = $clockSeconds - [long]$seconds[''observed_to'']'),
        @('K13', 's8-c4-evidence.ps1', '        if ([long]$seconds[''observed_to''] -gt $clockSeconds) { throw ''order'' }', ''),
        @('K14', 's8-c4-evidence.ps1', 'elseif ($Now -is [DateTime] -and [int]$Now.Kind -eq [int][DateTimeKind]::Utc)', 'elseif ($Now -is [DateTime])'),
        @('K15', 's8-c4-evidence.ps1', '        $clockSeconds = [long]$clock.ToUnixTimeSeconds()', '        $clockSeconds = [long][Math]::Round($clock.ToUnixTimeMilliseconds() / 1000.0)'),
        @('K16', 's8-c4-evidence.ps1', '            if (-not $named -or $packet[$field] -isnot [string]) { throw ''time'' }', '            if ($packet[$field] -isnot [string]) { throw ''time'' }'),
        # The coordinator's clarification of ruling 1 (2026-12-09): a cache hit of another media type refuses artifact-type.
        @('K17', 's8-c4-evidence.ps1', '        if (-not [string]::Equals([string]$cache[$hash][''media_type''], $MediaType, [StringComparison]::Ordinal)) { throw ''s8_c4_refused: artifact-type'' }', '')
    )
    $scratch = Join-Path ([IO.Path]::GetTempPath()) ('vlite-c4-mutants-' + [guid]::NewGuid().ToString('N'))
    # From -File, "C01,C02" arrives as one string.
    $MutantIds = @($MutantIds | ForEach-Object { $_ -split ',' } | Where-Object { $_ })
    $unknownIds = @($MutantIds | Where-Object { $_ -cnotin (@('C00') + @($changes | ForEach-Object { $_[0] })) })
    if ($unknownIds.Count -gt 0) { throw "Unknown mutant IDs: $($unknownIds -join ',')" }
    $null = [IO.Directory]::CreateDirectory($scratch)
    try {
        $shell = (Get-Process -Id $PID).Path
        foreach ($change in ((,@('C00', '', '', '')) + $changes)) {
            # -MutantIds runs a subset, so batches can run in parallel; the default runs every mutant.
            if ($MutantIds.Count -gt 0 -and $change[0] -cnotin $MutantIds) { continue }
            $directory = Join-Path (Join-Path $scratch $change[0]) 'deploy\azure-container-apps\ha'
            $null = [IO.Directory]::CreateDirectory($directory)
            Copy-Item -Path (Join-Path $PSScriptRoot '*.ps1') -Destination $directory
            $vectorCopy = Join-Path (Join-Path $scratch $change[0]) 'docs\projects\feature-aca-ha\design-tenant-provisioning\dd009-s8-c4-vectors'
            $null = [IO.Directory]::CreateDirectory($vectorCopy)
            Copy-Item -Path (Join-Path $vectorDirectory '*') -Destination $vectorCopy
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
            $process.StartInfo.EnvironmentVariables['VLITE_S8_C4_MUTANT'] = '1'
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
                # The failure that ended the run, as the suite's trap printed it.
                $deciding = @($stdout.Result -split "`r?`n" | Where-Object { $_.StartsWith('DECIDING :: ', [StringComparison]::Ordinal) })
                $why = ''
                if ($deciding.Count -gt 0) { $why = $deciding[0].Substring(12); if ($why.Length -gt 220) { $why = $why.Substring(0, 220) + '...' } }
                Write-Output "$($change[0]) KILLED :: $why"
            }
        }
    } finally { Remove-Item -LiteralPath $scratch -Recurse -Force }
    Exit-VLiteS8AzGuard $azGuard
}
