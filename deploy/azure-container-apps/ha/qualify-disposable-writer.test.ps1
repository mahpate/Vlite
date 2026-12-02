$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'qualify-disposable-writer.ps1')
$script:Checks = 0
function Assert($Value, [string]$Message) {
    $script:Checks++
    if (-not $Value) { throw $Message }
}
function Refuses([scriptblock]$Action, [string]$Pattern) {
    $message = ''
    try { & $Action | Out-Null } catch { $message = $_.Exception.Message }
    Assert ($message -match $Pattern) "Expected $Pattern, got '$message'"
}
function Copy-Doc($Value) { ConvertFrom-VLiteS8Json ($Value | ConvertTo-Json -Depth 50) }
$scratch = Join-Path $env:TEMP ("vlite-s8-inputs-" + [guid]::NewGuid().ToString('N'))
$null = New-Item -ItemType Directory $scratch
try {
    $sha = (& git rev-parse HEAD).Trim()
    $artifactPath = 'deploy/azure-container-apps/ha/measure-gateway.ps1'
    $record = Join-Path $scratch 'record.txt'
    [IO.File]::WriteAllText($record, 'offline fixture only')
    $hash = (Get-FileHash $record -Algorithm SHA256).Hash.ToLowerInvariant()
    $artifactHash = Get-VLiteS8GitHash $sha $artifactPath
    $rg = '/subscriptions/82506e98-9fdb-41f5-ab67-031005041a26/resourceGroups/vlite-ha-test-20261126'
    $types = @('Microsoft.App/containerApps', 'Microsoft.App/managedEnvironments', 'Microsoft.App/managedEnvironments',
        'Microsoft.Network/networkSecurityGroups', 'Microsoft.Network/networkSecurityGroups',
        'Microsoft.Network/virtualNetworks', 'Microsoft.OperationalInsights/workspaces')
    $originals = @(for ($i = 0; $i -lt 7; $i++) {
        @{ id = "$rg/providers/$($types[$i])/original$i"; type = $types[$i]; name = "original$i"; tags = @{} }
    })
    $managed = '/subscriptions/82506e98-9fdb-41f5-ab67-031005041a26/resourceGroups/ME_reviewed'
    $manifest = @{
        schema = 's8-inputs'; version = 1; runId = '123456abcdef'; createdAt = [DateTimeOffset]::UtcNow.ToString('o')
        candidateSha = $sha; harnessSha = $sha
        image = @{ reference = "example.invalid/vlite@sha256:$('b' * 64)"; platform = 'linux/amd64'
            provenance = @{ path = 'record.txt'; sha256 = $hash }; buildContextSha256 = $hash }
        collector = @{ name = 'fixture'; version = '1'; path = 'record.txt'; sha256 = $hash }
        protocolVersion = 'p/1'; profileVersion = 'private/1'
        flags = @('--serve-mode', '--gateway-trust-file', '--authority-target-file', '--archive-policy-file', '--reader-apply-file')
        slices = @{}; configurations = @{}
        identity = @{ deploymentId = 'deployment-1'; tenantId = 'synthetic-1'; incarnationId = 'incarnation-1'
            authorityId = 'authority-1'; lineage = 'lineage-1'; profileSha256 = $hash }
        testHook = @{ path = $artifactPath; symbol = 'approved-test-seam'; sha = $sha; sha256 = $artifactHash
            isolated = $true; productionMutation = $false; mintsStoppedProof = $false }
        infrastructure = @{ subscriptionId = '82506e98-9fdb-41f5-ab67-031005041a26'
            resourceGroup = 'vlite-ha-test-20261126'; originals = $originals; managedGroupId = $managed
            environmentId = $originals[1].id; resources = @(
                @{ id = "$rg/providers/Microsoft.App/containerApps/vha-s8-123456abcdef-w0"
                    type = 'Microsoft.App/containerApps'; name = 'vha-s8-123456abcdef-w0'; parentId = $rg }
            ); grants = @() }
        limits = @{ commitBudget = 8; byteBudget = 1024; reserveBytes = 512; maxReplicas = 2
            costUsd = 50; activeSeconds = 28800; cleanupSeconds = 7200 }
        retention = @{ location = 'external-reviewed-store'; durationDays = 30; acl = 'private'; reviewer = 'reviewer-1' }
        approvals = @{ path = 'record.txt'; sha256 = $hash }
    }
    $requiredArtifacts = @{
        S1 = @('property', 'interleavings')
        S2 = @('preparedImage', 'privateRoot', 'profileDescriptor', 'bootstrapReceipt', 'cli')
        S3 = @('archiveAuthorization', 'dataAdmission', 'budgetAccounting')
        S4 = @('readerEnrollment', 'routing')
        S5 = @('lifecycleHold', 'operationReconciliation', 'regressions')
        S6 = @('quarantine')
        S7 = @('twoProcess', 'template', 'integration')
    }
    foreach ($slice in 1..7) {
        $artifactIds = $requiredArtifacts["S$slice"]
        $manifest.slices["S$slice"] = @{ sha = $sha; artifacts = @(
            foreach ($id in $artifactIds) {
                @{ id = $id; path = $artifactPath; symbol = 'fixture-symbol'; sha = $sha; sha256 = $artifactHash }
            }
        ); tests = @(@{ selector = "slice-$slice"; artifactIds = $artifactIds; expected = 1; passed = 1; ignored = 0
            record = @{ path = 'record.txt'; sha256 = $hash } })
            failingFirst = @{ path = 'record.txt'; sha256 = $hash } }
    }
    foreach ($name in 'profile', 'writer', 'archiveAuthority', 'trustGateway', 'reader', 'lifecycleFault', 'capacity', 'budget', 'localImageHelp') {
        $manifest.configurations[$name] = @{ path = 'record.txt'; sha256 = $hash }
    }
    $local = @{ head = $sha; dirty = $false }
    $valid = Test-VLiteS8Inputs $manifest $scratch $local
    Assert $valid.Valid ($valid.Reasons -join '; ')
    $roundTrip = Test-VLiteS8Inputs (Copy-Doc $manifest) $scratch $local
    Assert $roundTrip.Valid ("JSON round trip invalid: " + ($roundTrip.Reasons -join '; '))
    foreach ($mutation in @(
        { param($m) $m.Remove('slices') },
        { param($m) $m.slices.Remove('S7') },
        { param($m) $m.version = 2 },
        { param($m) $m.candidateSha = 'main' },
        { param($m) $m.harnessSha = 'abc' },
        { param($m) $m.image.reference = "repo:tag" },
        { param($m) $m.image.reference = "https://repo/image@sha256:$('b' * 64)" },
        { param($m) $m.image.reference = "repo//image@sha256:$('b' * 64)" },
        { param($m) $m.image.reference = "repo:tag@sha256:$('b' * 64)" },
        { param($m) $m.image.reference = "repo@sha256:$('B' * 64)" },
        { param($m) $m.collector.sha256 = 'TODO' },
        { param($m) $m.identity.tenantId = '<tenant>' },
        { param($m) $m.testHook.isolated = $false },
        { param($m) $m.testHook.mintsStoppedProof = $true },
        { param($m) $m.flags = @('--serve-mode') },
        { param($m) $m.configurations.profile.sha256 = 'c' * 64 },
        { param($m) $m.slices.S2.artifacts[0].sha = 'd' * 40 },
        { param($m) $m.slices.S3.tests[0].ignored = 1 },
        { param($m) $m.slices.S2.artifacts = @($m.slices.S2.artifacts[0]) },
        { param($m) $m.slices.S2.tests[0].artifactIds = @('preparedImage') },
        { param($m) $m.createdAt = [DateTimeOffset]::UtcNow.AddHours(-2).ToString('o') },
        { param($m) $m.createdAt = [DateTimeOffset]::UtcNow.AddMinutes(6).ToString('o') },
        { param($m) $m.createdAt = '2026-12-01T00:00:00' },
        { param($m) $m.collector.sha256 = 'c' * 64 },
        { param($m) $m.infrastructure.originals = @($m.infrastructure.originals[0..5]) },
        { param($m) $m.limits.Remove('byteBudget') }
    )) {
        $copy = Copy-Doc $manifest
        & $mutation $copy | Out-Null
        Assert (-not (Test-VLiteS8Inputs $copy $scratch $local).Valid) 'Manifest mutation admitted'
    }
    Assert (-not (Test-VLiteS8Inputs $manifest $scratch @{ head = $sha; dirty = $true }).Valid) 'Dirty checkout admitted'
    Assert (-not (Test-VLiteS8Inputs $manifest $scratch @{ head = ('e' * 40); dirty = $false }).Valid) 'Wrong HEAD admitted'
    $script:Calls = [Collections.Generic.List[object]]::new()
    $deny = { param($request) $script:Calls.Add($request); throw 'transport forbidden' }
    foreach ($mode in 'ValidateInputs', 'Plan') {
        $result = Invoke-VLiteS8Qualification $mode $manifest $scratch $local $deny
        Assert ($result.azureCalls -eq 0 -and $result.qualification -ceq 'INCOMPLETE') "$mode claimed qualification"
    }
    Assert ($script:Calls.Count -eq 0) 'Offline mode called transport'
    Refuses { Invoke-VLiteS8Transport ValidateInputs $deny @{ action = 'Inventory' } } 'offline'
    Refuses { Invoke-VLiteS8Transport Plan $deny @{ action = 'Inventory' } } 'offline'
    Assert ($script:Calls.Count -eq 0) 'Offline dispatcher reached injected transport'
    $run = Invoke-VLiteS8Qualification Run $manifest $scratch $local $deny
    Assert ($run.reasons -contains 'scenario driver not implemented (needs S2-S7 barrier interface)') 'Run did not refuse'
    Assert ($script:Calls.Count -eq 0 -and $run.azureCalls -eq 0 -and $run.status -ceq 'S8_REFUSED') 'Run touched transport or did not refuse'
    $hostExecutable = (Get-Process -Id $PID).Path
    $entryPoint = Join-Path $PSScriptRoot 'qualify-disposable-writer.ps1'
    $cliLines = @(& $hostExecutable -NoProfile -ExecutionPolicy Bypass -File $entryPoint -Mode Run)
    $cliExit = $LASTEXITCODE
    Assert ($cliExit -eq 1) 'CLI refusal did not exit nonzero'
    Assert (($cliLines[0..2] -join "`n") -ceq "S8_REFUSED`nqualification=INCOMPLETE`nazureCalls=0") 'CLI refusal format changed'
    Assert (($cliLines -join "`n").Contains('scenario driver not implemented (needs S2-S7 barrier interface)')) 'CLI Run hid missing driver'
    $bad = Copy-Doc $manifest; $bad.Remove('candidateSha')
    $refusal = Invoke-VLiteS8Qualification ValidateInputs $bad $scratch $local $deny
    $lines = @(Format-VLiteS8Result $refusal)
    Assert (($lines[0..2] -join "`n") -ceq "S8_REFUSED`nqualification=INCOMPLETE`nazureCalls=0") 'Wrong refusal format'
    Assert ($lines[3] -match '^reasons=\[.*candidateSha.*\]$') 'No explicit refusal reason'

    $script:Inventory = @{ complete = $true; resources = $originals
        groups = @(@{ id = $managed; name = 'ME_reviewed'; tags = @{} }, @{ id = $rg; name = 'vlite-ha-test-20261126'; tags = @{} })
        assignments = @(); routes = @(); safety = @{ environment = 'unchanged' }; sharedReferences = @() }
    $script:Remote = @{}
    $script:DeleteFails = $false
    $transport = {
        param($request)
        $script:Calls.Add($request)
        if ($request.subscriptionId -cne '82506e98-9fdb-41f5-ab67-031005041a26') { throw 'unscoped request' }
        switch ($request.action) {
            Inventory { return (Copy-Doc $script:Inventory) }
            GetExact {
                if ($script:Remote.ContainsKey($request.id)) { return $script:Remote[$request.id] }
                return @{ status = 'Absent'; id = $request.id; settled = $true }
            }
            DeleteExact {
                if ($script:DeleteFails) { throw 'delete failed' }
                $script:Remote.Remove($request.id)
                return @{ status = 'Absent'; id = $request.id; settled = $true }
            }
            default { throw "Unexpected operation $($request.action)" }
        }
    }
    $plan = New-VLiteS8Plan $manifest
    Assert ((ConvertTo-VLiteS8Canonical $plan) -ceq (ConvertTo-VLiteS8Canonical (New-VLiteS8Plan $manifest))) 'Plan not deterministic'
    $accountId = "$rg/providers/Microsoft.Storage/storageAccounts/vhas8$($plan.runId)"
    $containerId = "$accountId/blobServices/default/containers/s8-data"
    $withContainer = Copy-Doc $manifest
    $withContainer.infrastructure.resources += @(
        @{ id = $accountId; type = 'Microsoft.Storage/storageAccounts'; name = "vhas8$($plan.runId)"; parentId = $rg },
        @{ id = $containerId; type = 'Microsoft.Storage/storageAccounts/blobServices/containers'
            name = "vhas8$($plan.runId)/default/s8-data"; parentId = "$accountId/blobServices/default" }
    )
    $withContainer.infrastructure.grants = @(@{
        id = "$containerId/providers/Microsoft.Authorization/roleAssignments/00000000-0000-0000-0000-000000000001"
        scope = $containerId; principalId = '00000000-0000-0000-0000-000000000002'
        roleDefinitionId = '/subscriptions/82506e98-9fdb-41f5-ab67-031005041a26/providers/Microsoft.Authorization/roleDefinitions/00000000-0000-0000-0000-000000000003'
        conditionSha256 = $hash
    })
    Assert ((New-VLiteS8Plan $withContainer).resources.Count -eq 3) 'Exact child-container plan refused'
    $withContainer.infrastructure.grants[0].scope = $rg
    Refuses { New-VLiteS8Plan $withContainer } 'grant|scope'
    Refuses { Invoke-VLiteS8Transport Transport $transport @{ action = 'DeleteExact'; id = $originals[0].id } } 'ledger|owned'
    Refuses { Invoke-VLiteS8Transport Transport $transport @{ action = 'DeleteGroup'; id = $rg } } 'broad|unsupported'
    $baseline = Read-VLiteS8Baseline $plan $transport
    Assert ($baseline.resources.Count -eq 7) 'Baseline not retained'
    $cleanInventory = Copy-Doc $script:Inventory
    foreach ($mutation in @(
        { $script:Inventory.resources = @($script:Inventory.resources[0..5]) },
        { $script:Inventory.resources += @{ id = "$rg/providers/Microsoft.App/jobs/foreign"; type = 'Microsoft.App/jobs'; name = 'foreign'; tags = @{} } },
        { $script:Inventory.resources[0].id += '-foreign'; $script:Inventory.resources[0].name += '-foreign' },
        { $script:Inventory.groups[0].id += '-foreign' },
        { $script:Inventory.resources[0].tags.vliteMeasurement = '' },
        { $script:Inventory.groups[1].tags.vliteMeasurement = 'other' },
        { $script:Inventory.assignments = @(@{ id = "$rg/providers/Microsoft.Authorization/roleAssignments/00000000-0000-0000-0000-000000000001"; scope = $rg }) },
        { $script:Inventory.assignments = @(@{ id = "$($originals[0].id)/providers/Microsoft.Authorization/roleAssignments/00000000-0000-0000-0000-000000000001"; scope = $originals[0].id }) },
        { $script:Inventory.resources[1] = $script:Inventory.resources[0] },
        { $script:Inventory.complete = $false },
        { $script:Inventory.assignments = @(@{ id = "$rg/providers/Microsoft.Authorization/roleAssignments/1"; scope = '/subscriptions/82506e98-9fdb-41f5-ab67-031005041a26' }) },
        { $script:Inventory.routes = @(@{ name = 'route' }) }
    )) {
        $script:Inventory = Copy-Doc $cleanInventory
        & $mutation
        Refuses { Read-VLiteS8Baseline $plan $transport } 'baseline|inventory|original|tag|grant|duplicate|route|managed'
    }
    $script:Inventory = Copy-Doc $cleanInventory
    $ledger = [Collections.Generic.List[object]]::new()
    $journal = Join-Path $scratch 'ledger.jsonl'
    $persist = {
        param($entry)
        $stream = [IO.File]::Open($journal, [IO.FileMode]::Append, [IO.FileAccess]::Write, [IO.FileShare]::Read)
        try {
            $bytes = [Text.Encoding]::UTF8.GetBytes((ConvertTo-VLiteS8Canonical $entry) + "`n")
            $stream.Write($bytes, 0, $bytes.Length)
            $stream.Flush($true)
        } finally { $stream.Dispose() }
    }
    Refuses { Add-VLiteS8LedgerIntent $plan $ledger $plan.resources[0].id 'unflushed' ('f' * 64) $transport } 'flush|persist'
    Assert ($ledger.Count -eq 0) 'Unflushed intent entered ledger'
    $intent = Add-VLiteS8LedgerIntent $plan $ledger $plan.resources[0].id 'op-1' ('f' * 64) $transport $persist
    Assert ($intent.result -ceq 'Planned' -and $ledger.Count -eq 1) 'Intent not recorded'
    Assert ((Get-Content -LiteralPath $journal).Length -gt 0) 'Intent not persisted'
    $script:GuardCalls = [Collections.Generic.List[object]]::new()
    $recordOnly = {
        param($request)
        $script:GuardCalls.Add($request)
        return @{ status = 'Absent'; id = $request.id; settled = $true }
    }
    $baselineIntent = Copy-Doc $intent
    $baselineIntent.result = 'Confirmed'
    $baselineIntent.cleanupState = 'Dispatched'
    $baselineIntent.baseline = $true
    Refuses {
        Invoke-VLiteS8Transport Transport $recordOnly @{ action = 'DeleteExact'; id = $baselineIntent.resourceId } $plan $baselineIntent
    } 'delete is not a dispatched ledger-owned exact ID'
    Assert ($script:GuardCalls.Count -eq 0) 'Baseline intent reached delete transport'
    foreach ($id in @($rg, $managed, '/subscriptions/82506e98-9fdb-41f5-ab67-031005041a26',
        '/subscriptions/82506e98-9fdb-41f5-ab67-031005041a26/resourceGroups/foreign/providers/Microsoft.App/jobs/foreign')) {
        foreach ($operation in 'GetExact', 'DeleteExact') {
            Refuses { Invoke-VLiteS8Transport Transport $recordOnly @{ action = $operation; id = $id } $plan $intent } 'exact resource ID required; group/broad operations refused'
            Assert ($script:GuardCalls.Count -eq 0) "$operation reached transport for broad/foreign ID $id"
        }
    }
    Refuses { Add-VLiteS8LedgerIntent $plan $ledger $originals[0].id 'op-2' ('f' * 64) $transport } 'plan|original|owned'
    $intent.result = 'Unknown'
    $script:Remote[$intent.resourceId] = @{ status = 'Unknown'; id = $intent.resourceId; settled = $false }
    $resolved = Resolve-VLiteS8Operation $plan $intent $transport $persist
    Assert ($resolved.result -ceq 'Unknown') 'Unknown create became absent or confirmed'
    $script:Remote.Remove($intent.resourceId)
    $null = Resolve-VLiteS8Operation $plan $intent $transport $persist
    Assert ($intent.result -ceq 'Unknown') '404 after unknown create was treated as settled absence'
    $cleanup = @{ evidenceExported = $true; processesStopped = $true; handlesClosed = $true; pinsSettled = $true
        operationsSettled = $true; evidenceManifestSha256 = $hash; planSha256 = $plan.planSha256 }
    Refuses { Remove-VLiteS8Run $plan $ledger $baseline $transport $cleanup $persist } 'pending|Unknown|unresolved'
    Assert (@($script:Calls | Where-Object { $_.action -eq 'DeleteExact' }).Count -eq 0) 'Deleted during Unknown'
    $script:Remote[$intent.resourceId] = @{ status = 'Present'; id = $intent.resourceId; settled = $true
        operationId = 'op-1'; planSha256 = $plan.planSha256; bodySha256 = ('f' * 64)
        tags = @{ vliteMeasurement = $plan.runId; vliteMeasurementOwner = 'ha-harness'; vliteMeasurementExpires = $plan.expires } }
    $null = Resolve-VLiteS8Operation $plan $intent $transport $persist
    Assert ($intent.result -ceq 'Confirmed') 'Exact readback not confirmed'
    Refuses { Remove-VLiteS8Run $plan $ledger $baseline $transport $null $persist } 'cleanup.*precondition|export'
    foreach ($field in 'evidenceExported', 'processesStopped', 'handlesClosed', 'pinsSettled', 'operationsSettled') {
        $badCleanup = Copy-Doc $cleanup; $badCleanup[$field] = $false
        Refuses { Remove-VLiteS8Run $plan $ledger $baseline $transport $badCleanup $persist } 'cleanup.*precondition|export'
    }
    $script:Inventory.resources += @{ id = "$rg/providers/Microsoft.App/jobs/foreign"; type = 'Microsoft.App/jobs'; name = 'foreign'; tags = @{} }
    Refuses { Remove-VLiteS8Run $plan $ledger $baseline $transport $cleanup $persist } 'foreign'
    $script:Inventory = Copy-Doc $cleanInventory
    $script:Inventory.safety.environment = 'changed'
    $beforeDeletes = @($script:Calls | Where-Object { $_.action -ceq 'DeleteExact' }).Count
    Refuses { Remove-VLiteS8Run $plan $ledger $baseline $transport $cleanup $persist } 'safety|projection'
    Assert (@($script:Calls | Where-Object { $_.action -ceq 'DeleteExact' }).Count -eq $beforeDeletes) 'Deleted through baseline drift'
    $script:Inventory = Copy-Doc $cleanInventory
    $script:Inventory.groups += @{ id = "$managed-foreign"; name = 'ME_reviewed-foreign'; tags = @{} }
    Refuses { Remove-VLiteS8Run $plan $ledger $baseline $transport $cleanup $persist } 'managed|group'
    $script:Inventory = Copy-Doc $cleanInventory
    $script:DeleteFails = $true
    Refuses { Remove-VLiteS8Run $plan $ledger $baseline $transport $cleanup $persist } 'delete failed'
    Assert ($intent.cleanupState -ceq 'Unknown') 'Failed delete was not retained pending'
    Refuses { Remove-VLiteS8Run $plan $ledger $baseline $transport $cleanup $persist } 'pending|Unknown|unresolved'
    # A separate, known-settled fixture operation is used for successful teardown.
    # No retry of the ambiguous delete above is authorized by a GET alone.
    $intent.cleanupState = 'NotStarted'
    $script:DeleteFails = $false
    $script:Remote[$intent.resourceId].id = $originals[0].id
    Refuses { Remove-VLiteS8Run $plan $ledger $baseline $transport $cleanup $persist } 'foreign|identity'
    $script:Remote[$intent.resourceId].id = $intent.resourceId
    Remove-VLiteS8Run $plan $ledger $baseline $transport $cleanup $persist
    Assert ($intent.result -ceq 'Absent') 'Deletion not read-verified'
    Assert (Test-VLiteS8Postflight $plan $baseline $ledger $transport) 'Exact restoration refused'
    $unledgered = $plan.resources[0].id + '-unledgered'
    $plan.resources += @{ id = $unledgered; type = 'Microsoft.App/containerApps'; name = 'unledgered'; parentId = $rg }
    $script:Remote[$unledgered] = @{ status = 'Present'; id = $unledgered; settled = $true }
    Refuses { Test-VLiteS8Postflight $plan $baseline $ledger $transport } 'absent|unledgered'
    $plan.resources = @($plan.resources[0]); $script:Remote.Remove($unledgered)
    $script:Inventory.safety.environment = 'changed'
    Refuses { Test-VLiteS8Postflight $plan $baseline $ledger $transport } 'safety|projection'
    $script:Inventory = Copy-Doc $cleanInventory
    $script:Inventory.resources += @{ id = "$rg/providers/Microsoft.App/jobs/foreign"; type = 'Microsoft.App/jobs'; name = 'foreign'; tags = @{} }
    Refuses { Test-VLiteS8Postflight $plan $baseline $ledger $transport } 'original|baseline'
    foreach ($call in $script:Calls) {
        Assert ($call.action -cin @('Inventory', 'GetExact', 'DeleteExact')) 'Broad operation dispatched'
        if ($call.action -ceq 'DeleteExact') { Assert ($call.id -ceq $plan.resources[0].id) 'Broad or foreign delete' }
    }
    $dependentManifest = Copy-Doc $withContainer
    $dependentManifest.infrastructure.grants[0].scope = $containerId
    $dependentPlan = New-VLiteS8Plan $dependentManifest
    $dependentLedger = [Collections.Generic.List[object]]::new()
    $dependentCleanup = Copy-Doc $cleanup
    $dependentCleanup.planSha256 = $dependentPlan.planSha256
    $script:Inventory = Copy-Doc $cleanInventory
    $script:Remote = @{}
    $script:DependentCalls = [Collections.Generic.List[object]]::new()
    $script:DependentInnerTransport = $transport
    $dependentTransport = {
        param($request)
        $script:DependentCalls.Add($request)
        & $script:DependentInnerTransport $request
    }
    foreach ($id in $accountId, $containerId) {
        $parentIntent = Add-VLiteS8LedgerIntent $dependentPlan $dependentLedger $id ("dependent-" + $dependentLedger.Count) $hash $dependentTransport $persist
        $script:Remote[$id] = @{ status = 'Present'; id = $id; settled = $true
            operationId = $parentIntent.operationId; planSha256 = $dependentPlan.planSha256
            bodySha256 = $hash; tags = Copy-Doc $parentIntent.tagsExpected }
        $null = Resolve-VLiteS8Operation $dependentPlan $parentIntent $dependentTransport $persist
    }
    $grantId = $dependentPlan.grants[0].id
    $script:Remote[$grantId] = @{ status = 'Present'; id = $grantId; settled = $true }
    Refuses {
        Remove-VLiteS8Run $dependentPlan $dependentLedger $baseline $dependentTransport $dependentCleanup $persist
    } 'cleanup dependent not confirmed absent; parent retained'
    Assert (@($script:DependentCalls | Where-Object { $_.action -ceq 'GetExact' -and $_.id -ceq $grantId }).Count -gt 0) 'Cleanup did not observe the present dependent grant'
    Assert (@($script:DependentCalls | Where-Object { $_.action -ceq 'DeleteExact' -and $_.id -ceq $containerId }).Count -eq 0) 'Deleted parent container while dependent grant remained present'
    Write-Output "qualify-disposable-writer: $script:Checks checks passed"
} finally {
    Remove-Item -LiteralPath $scratch -Recurse -Force
}
