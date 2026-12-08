#Requires -Version 5.1
# DD-009 S8 cleanup and phase 1's postflight (s8-cleanup.ps1; the coordinator's rehearsal rulings 5, 12 and 13), offline
# over the fake ARM: phase 1's and phase 2's ledgers; creates left Planned, Dispatched and Unknown, present, absent and
# foreign; an accepted create whose operation failed or whose poll answers 404 or 403; a create settled absent that
# appears later; an interrupted delete; jobs a stop left mid-step; the export rule, the
# exporter's result and directory, and the local export that decides every rerun; each observation and the derived
# pinsSettled; a foreign unledgered resource; the removed IDs in delete order; and the postflight counts. The cases call
# the core functions as the command line does (Invoke-VLiteS8Cleanup, Test-VLiteS8ImagePostflight and
# Test-VLiteS8EvidenceExportRequired); one covers the wrappers over the inputs. Phase 2's plan is a stand-in with
# New-VLiteS8Plan's shape, built from QDW's own resource and grant tables, since New-VLiteS8Plan needs the full s8-inputs
# fixture of qualify-disposable-writer.test.ps1; any other s8-inputs reach the real New-VLiteS8Plan. Every case stands
# alone. -Mutation <name> runs the suite against one mutant, stopping at the first failed case; -Mutants runs every
# mutant in its own process.
param([string]$Mutation = '', [switch]$Mutants)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 's8-az-guard.test-helper.ps1')
$azGuard = Enter-VLiteS8AzGuard
$modulePath = Join-Path $PSScriptRoot 's8-cleanup.ps1'
# name -> exact text, found once in the module, and its replacement.
$mutantTable = [ordered]@{
    control = @("DD-009 S8 cleanup and phase 1's postflight (the coordinator's", "DD-009 S8 cleanup and phase 1's postflight (comment-only control; the coordinator's")
    phaseGuard = @(' -and -not $actor) { return ''image'' }', ') { return ''image'' }')
    phaseImage = @('{ return ''image'' }', '{ return ''run'' }')
    phaseMarked = @('if (-not $marked -and $actor', 'if ($actor')
    phaseLimits = @(' -and [Array]::IndexOf($keys, ''limits'') -ge 0) { return ''run'' }', ') { return ''run'' }')
    imageFields = @('if (-not [string]::Equals((Get-VLiteS8SortedKeys $Inputs), ($fields -join '',''), [StringComparison]::Ordinal) -or', 'if ($false -or')
    observation = @('if ($missing.Count) { Stop-VLiteS8Cleanup ''attestation''', 'if ($false) { Stop-VLiteS8Cleanup ''attestation''')
    observationHandles = @('@(''handlesClosed'', $HandlesClosed.IsPresent)', '@(''handlesClosed'', $true)')
    pinsResource = @('foreach ($entry in @($Plan.resources)) { if ([string]::Equals([string]$entry.role, ''rd'', [StringComparison]::Ordinal)) { return $false } }', '')
    pinsGrant = @('foreach ($grant in @($Plan.grants)) { if ([string]::Equals([string]$grant.assigneeRole, ''rd'', [StringComparison]::Ordinal)) { return $false } }', '')
    pinsRefusal = @('if (-not $pins) { Stop-VLiteS8Cleanup ''pins''', 'if ($false) { Stop-VLiteS8Cleanup ''pins''')
    pinsPrecondition = @('pinsSettled = $pins', 'pinsSettled = $false')
    transportCore = @('if ($null -eq $Transport) { Stop-VLiteS8Cleanup ''transport'' ''no Azure transport'' }', '')
    transportNeither = @('if ($null -eq $Transport) { Stop-VLiteS8Cleanup ''transport'' ''neither -Transport nor -Send'' }', '')
    transportBoth = @('if ($null -ne $Transport -and $null -ne $Send) { Stop-VLiteS8Cleanup ''transport'' ''both -Transport and -Send'' }', '')
    planGrants = @('$owned = [string[]]@(foreach ($entry in @($Plan.resources) + @($Plan.grants)) { $entry.id })', '$owned = [string[]]@(foreach ($entry in @($Plan.resources)) { $entry.id })')
    wrapperCount = @('-Transport (New-VLiteS8CountingTransport $base $counter)', '-Transport $base')
    directoryMissing = @('if ([string]::IsNullOrWhiteSpace($Path)) { Stop-VLiteS8Cleanup ''evidence-directory'' ''missing'' }', '')
    directoryInside = @('Stop-VLiteS8Cleanup ''evidence-directory'' ''inside the checkout''', '$null = $lower')
    requiredImage = @('if ([string]::Equals($phase, ''image'', [StringComparison]::Ordinal)) { return $false }', '')
    requiredLocal = @('if (Test-Path -LiteralPath ([IO.Path]::Combine($folder, (Get-VLiteS8LocalExportName $phase)))) { return $false }', '')
    requiredFolder = @('$folder = Assert-VLiteS8CleanupDirectory $EvidenceDirectory', '$folder = $EvidenceDirectory')
    requiredSingle = @('if ($grants.Count -ne 1) { Stop-VLiteS8Cleanup ''plan'' ''phase 2''''s plan has no single run actor grant'' }', '')
    requiredPath = @('if ($Ledger -is [string]) { $Ledger = Read-VLiteS8Ledger $Ledger $Plan }', '')
    requiredGrant = @('if ([string]::Equals([string]$intent.resourceId, $grants[0].id, [StringComparison]::Ordinal) -and', 'if ($false -and')
    requiredProof = @('([string]::Equals($proof, ''systemData'', [StringComparison]::Ordinal) -or [string]::Equals($proof, ''markers-only'', [StringComparison]::Ordinal))) {', '($null -ne $intent.ownershipProof)) {')
    requiredWired = @('if (Test-VLiteS8EvidenceExportRequired -Plan $Plan -Ledger $ledger -EvidenceDirectory $directory) {', 'if ($false) {')
    exportMissing = @('if ($null -eq $Export) {', 'if ($false) {')
    exportUnexpected = @('} elseif ($null -ne $Export) {', '} elseif ($false) {')
    resultKeys = @('$exact = [string]::Equals($keys, ''blobs,bytes,classes,manifestPath,manifestSha256'', [StringComparison]::Ordinal)', '$exact = $true')
    resultFolderKey = @('$withFolder = [string]::Equals($keys, ''blobs,bytes,classes,folder,manifestPath,manifestSha256'', [StringComparison]::Ordinal)', '$withFolder = $false')
    resultPath = @('$Export[''manifestPath''] -isnot [string] -or [string]::IsNullOrWhiteSpace($Export[''manifestPath''])) {', '$false) {')
    resultFile = @('if (-not [string]::Equals([IO.Path]::GetFileName($manifestPath), ''manifest.json'', [StringComparison]::Ordinal) -or', 'if ($false -or')
    resultDirectory = @('-not [string]::Equals([IO.Path]::GetFileName($root), ''s8-evidence-export'', [StringComparison]::Ordinal)) {', '$false) {')
    resultInside = @('if (-not [string]::Equals($parent, $folder, [StringComparison]::Ordinal) -and', 'if ($false -and')
    resultSame = @('if (-not [string]::Equals($parent, $folder, [StringComparison]::Ordinal) -and', 'if ($true -and')
    resultSeparator = @('-not $parent.StartsWith($folder + [IO.Path]::DirectorySeparatorChar, [StringComparison]::Ordinal)) {', '-not $parent.StartsWith($folder, [StringComparison]::Ordinal)) {')
    folderChecked = @('if ($withFolder) {', 'if ($false) {')
    folderBase = @('[IO.Path]::GetFullPath([IO.Path]::Combine($Directory, $given))', '[IO.Path]::GetFullPath($given)')
    resultExists = @('if (-not [IO.File]::Exists($manifestPath)) { Stop-VLiteS8Cleanup ''export-manifest'' ''no manifest.json: a partial export is never export evidence'' }', '')
    resultLink = @('try { $null = Assert-VLiteS8NoLink $root } catch { Stop-VLiteS8Cleanup ''export-result'' ''a link on its path'' }', '')
    resultHash = @('if (-not [string]::Equals([string]$Export[''manifestSha256''], $checked.manifestSha256, [StringComparison]::Ordinal)) {', 'if ($false) {')
    resultCounts = @('Stop-VLiteS8Cleanup ''export-result'' ''its counts are not its manifest''''s''', '$null = $counts')
    canonical = @('if ($value -isnot [Collections.IDictionary] -or -not [string]::Equals((ConvertTo-VLiteS8Canonical $value), $text, [StringComparison]::Ordinal)) {', 'if ($value -isnot [Collections.IDictionary]) {')
    manifestKeys = @('if (-not [string]::Equals((Get-VLiteS8SortedKeys $manifest), ''account,blobs,container,counts,prefix,schema'', [StringComparison]::Ordinal) -or', 'if ($false -or')
    manifestTarget = @('Stop-VLiteS8Cleanup ''export-manifest'' "another evidence target''s $field"', '$null = $field')
    entryKeys = @('Stop-VLiteS8Cleanup ''export-manifest'' ''a blob entry is not the exporter''''s''', '$null = $blob')
    blobName = @('Stop-VLiteS8Cleanup ''export-manifest'' "blob name $name"', '$null = $segment')
    blobOrder = @('if ($null -ne $previous -and [string]::CompareOrdinal($previous, $name) -ge 0) {', 'if ($false) {')
    blobClass = @('if (-not [string]::Equals([string]$blob[''class''], $class, [StringComparison]::Ordinal)) { Stop-VLiteS8Cleanup ''export-manifest'' "blob $name is not class $($blob[''class''])" }', '')
    selfHash = @('if ([string]::Equals($class, ''content'', [StringComparison]::Ordinal) -and -not [string]::Equals($sha256, $name.Substring(11), [StringComparison]::Ordinal)) {', 'if ($false) {')
    blobMissing = @('if (-not [IO.File]::Exists($path)) { Stop-VLiteS8Cleanup ''export-manifest'' "blob $name is missing" }', '')
    blobBytes = @('-not [string]::Equals((Get-VLiteS8FileSha256 $path), $sha256, [StringComparison]::Ordinal)) {', '$false) {')
    unlisted = @('if (-not $listed.Contains($file)) { Stop-VLiteS8Cleanup ''export-manifest'' "an unlisted file $file" }', '')
    counts = @('Stop-VLiteS8Cleanup ''export-manifest'' ''its counts do not match its blobs''', '$null = $counts')
    localName = @('return "s8-local-export-$Phase"', 'return ''s8-local-export''')
    localTree = @('Stop-VLiteS8Cleanup ''local-export'' "not exactly $($names -join '', '')"', '$null = $names')
    localBinding = @('-not [string]::Equals([string]$manifest[''planSha256''], $Plan.planSha256, [StringComparison]::Ordinal) -or', '')
    localListed = @('Stop-VLiteS8Cleanup ''local-export'' "$($file.name) is not its listed bytes"', '$null = $file')
    localPrefix = @('if (-not (Test-VLiteS8EvidenceSameBytes $bytes $head)) { Stop-VLiteS8Cleanup ''local-export'' ''its ledger is not a prefix of the ledger'' }', '')
    localGiven = @('} elseif (-not (Test-VLiteS8EvidenceSameBytes $bytes $file.bytes)) {', '} elseif ($false) {')
    localReuse = @('if (Test-Path -LiteralPath $root) { $sha256 = Test-VLiteS8LocalExport $Directory $Phase $Plan $Files }', 'if ($false) { $sha256 = Test-VLiteS8LocalExport $Directory $Phase $Plan $Files }')
    renameWired = @('Move-VLiteS8LocalExport $partial $final', '[IO.Directory]::Move($partial, $final)')
    renameRetry = @('-or $try -ge [decimal]$Tries) { throw }', '-or $true) { throw }')
    renameBound = @('-or $try -ge [decimal]$Tries) { throw }', '-or $try -ge 1000) { throw }')
    renameKinds = @('($cause -isnot [UnauthorizedAccessException] -and $cause -isnot [IO.IOException]) -or ', '')
    renameUnwrap = @('if ($cause -is [Management.Automation.MethodInvocationException] -and $null -ne $cause.InnerException) { $cause = $cause.InnerException }', '')
    renameTries = @('$script:VLiteS8CleanupRenameTries = 50', '$script:VLiteS8CleanupRenameTries = 1')
    receiptPhase = @('Stop-VLiteS8Cleanup ''receipt'' ''phase 2 reads its receipt from its inputs''', '$null = $phase')
    receiptFields = @('Stop-VLiteS8Cleanup ''receipt'' "its $($check[0]) is not this run''s"', '$null = $check')
    receiptRegistry = @('Stop-VLiteS8Cleanup ''receipt'' ''it binds another registry create''', '$null = $registry')
    foreign = @('if ([string]::Equals([string]$intent.ownershipProof, ''foreign'', [StringComparison]::Ordinal)) {', 'if ($false) {')
    planned = @('$never = [string]::Equals($result, ''Planned'', [StringComparison]::Ordinal)', '$never = $false')
    failedSettles = @('$never = [string]::Equals($result, ''Planned'', [StringComparison]::Ordinal)', '$never = [string]::Equals($result, ''Planned'', [StringComparison]::Ordinal) -or [string]::Equals([string]$observed.operationOutcome, ''Failed'', [StringComparison]::Ordinal)')
    unresolved = @('if (-not ($never -or $vouched)) {', 'if ($false) {')
    vouched = @('$vouched = $null -ne $Attested -and $Attested.Contains([string]$intent.operationId)', '$vouched = $false')
    attestNames = @('if ([string]::IsNullOrEmpty($operation) -or -not $open.Contains($operation) -or -not $named.Add($operation)) {', '$null = $named.Add($operation); if ($false) {')
    settleWrite = @('Update-VLiteS8LedgerOperation $intent $changes $Persist', 'foreach ($key in @($changes.Keys)) { $intent[$key] = $changes[$key] }')
    waitedRead = @('$null = Resolve-VLiteS8Operation $Plan $intent (New-VLiteS8WaitedReadTransport $Transport $intent.resourceId) $Persist -Settle', '$null = Resolve-VLiteS8Operation $Plan $intent $Transport $Persist -Settle')
    readsUnknown = @('Stop-VLiteS8Cleanup ''unresolved'' "$($intent.operationId) reads $($intent.result)"', '$null = $intent')
    removedWired = @('Remove-VLiteS8Run $Plan $ledger $baseline $Transport $preconditions $recorder', 'Remove-VLiteS8Run $Plan $ledger $baseline $Transport $preconditions $persist')
    removedResolution = @('$resolved = Resolve-VLiteS8CleanupLedger $Plan $ledger $Transport $persist $attested', '$resolved = Resolve-VLiteS8CleanupLedger $Plan $ledger $Transport $recorder $attested')
    removedState = @('if ([string]::Equals([string]$Entry.cleanupState, ''Confirmed'', [StringComparison]::Ordinal)) { $Removed.Add(', 'if ($true) { $Removed.Add(')
    absencesChecked = @('Assert-VLiteS8CleanupAbsences $ledger $Transport', '$null = $ledger')
    absenceStatus = @('if (-not [string]::Equals([string]$observed.status, ''Absent'', [StringComparison]::Ordinal)) {', 'if ($false) {')
    allowancePlan = @('if ($Plan -is [Collections.IDictionary] -and $Plan[''limits''] -is [Collections.IDictionary]) { $value = $Plan[''limits''][''cleanupSeconds''] }', '')
    allowanceTypes = @('if (($value -is [int] -or $value -is [long] -or $value -is [decimal] -or $value -is [double]) -and', 'if (($value -is [int] -or $value -is [long]) -and')
    allowanceEdge = @('withinAllowance = ([double]$elapsed -le [double]$allowance)', 'withinAllowance = ([double]$elapsed -lt [double]$allowance)')
    allowanceExact = @('withinAllowance = ([double]$elapsed -le [double]$allowance)', 'withinAllowance = ([double][Math]::Floor($elapsed) -le [double]$allowance)')
    postflightPhase = @('Stop-VLiteS8Cleanup ''plan'' ''phase 1''''s postflight takes phase 1''''s plan; phase 2''''s is -Mode Postflight''', '$null = $Plan')
    postflightTransport = @('if ($null -eq $Transport) { Stop-VLiteS8Cleanup ''transport'' ''no Azure transport for phase 1''''s postflight'' }', '')
    postflightReceipt = @('if (-not [string]::IsNullOrEmpty($ReceiptPath)) { $null = Read-VLiteS8CleanupReceipt $ReceiptPath $Plan $baselineBytes $ledger }', '')
    postflightCount = @('(New-VLiteS8ReadOnlyTransport $Transport $Counter)', '$Transport')
}
if ($Mutants) {
    # Each mutant runs the whole suite in a new process of this shell; the comment-only control must survive. A
    # child's stderr is data here: under Stop, Windows PowerShell 5.1 would turn it into a terminating error.
    $ErrorActionPreference = 'Continue'
    $shell = (Get-Process -Id $PID).Path
    $failures = [Collections.Generic.List[string]]::new()
    foreach ($name in @($mutantTable.Keys)) {
        $output = @(& $shell -NoProfile -NonInteractive -ExecutionPolicy Bypass -File $PSCommandPath -Mutation $name 2>&1 | ForEach-Object { [string]$_ })
        $code = $LASTEXITCODE
        $text = $output -join "`n"
        if ($name -ceq 'control') {
            if ($code -ne 0) { $failures.Add("control did not survive: $($output | Select-Object -Last 3)") }
            Write-Output "control SURVIVED ($($output | Select-Object -Last 1))"
        } elseif ($code -eq 0) { $failures.Add("$name survived"); Write-Output "$name SURVIVED" }
        elseif ($text -match 'ParserError|Unexpected token|Missing closing|Mutant anchor') { $failures.Add("$name did not load: $($output | Select-Object -Last 2)"); Write-Output "$name BROKEN" }
        else { Write-Output "$name KILLED ($(@($output | Where-Object { $_ -match '\AFAIL ' }) | Select-Object -First 1))" }
    }
    if ($failures.Count -gt 0) { throw ("s8-cleanup mutants: " + ($failures -join '; ')) }
    Exit-VLiteS8AzGuard $azGuard
    Write-Output "s8-cleanup mutants: $($mutantTable.Count - 1) killed, the control survives"
    return
}
. (Join-Path $PSScriptRoot 'qualify-disposable-writer.ps1')
. (Join-Path $PSScriptRoot 's8-arm-fake.test-helper.ps1')
if ($Mutation) {
    if (-not $mutantTable.Contains($Mutation)) { throw "Unknown mutant $Mutation" }
    $source = [IO.File]::ReadAllText($modulePath)
    $pair = $mutantTable[$Mutation]
    $at = $source.IndexOf($pair[0], [StringComparison]::Ordinal)
    if ($at -lt 0 -or $source.IndexOf($pair[0], $at + 1, [StringComparison]::Ordinal) -ge 0) { throw "Mutant anchor must match exactly once: $Mutation" }
    $source = $source.Replace($pair[0], $pair[1])
    # A dynamically compiled block has no script filename, hence no automatic PSScriptRoot.
    $source = $source.Replace('$PSScriptRoot', ("'" + $PSScriptRoot.Replace("'", "''") + "'"))
    . ([scriptblock]::Create($source))
} else { . $modulePath }

$script:Checks = 0
$script:Cases = 0
$script:Failed = [Collections.Generic.List[string]]::new()
function Assert($Value, [string]$Message) {
    $script:Checks++
    if (-not $Value) { throw $Message }
}
function Case([string]$Name, [scriptblock]$Body) {
    # A failed case is recorded and the next one runs; under a mutant the first failure ends the suite.
    $script:Cases++
    try { $null = & $Body }
    catch {
        $script:Failed.Add($Name)
        Write-Output "FAIL ${Name}: $($_.Exception.Message)"
        if ($Mutation) { throw "killed by $Name" }
    }
}
function Refusal([string]$Code, [string]$Detail) { return "s8_cleanup_refused: $Code ($Detail)" }
function Assert-Done($Result, [string]$What) {
    Assert ([string]::Equals([string]$Result.status, 'S8_CLEANUP_DONE', [StringComparison]::Ordinal) -and @($Result.reasons).Count -eq 0) "$What did not finish: $(@($Result.reasons) -join '; ')"
}
function Assert-Refused($Result, [string]$Reason, [string]$What, $Calls = $null) {
    $got = @($Result.reasons) -join '; '
    Assert ([string]::Equals([string]$Result.status, 'S8_REFUSED', [StringComparison]::Ordinal) -and @($Result.reasons).Count -eq 1 -and
        [string]::Equals($got, $Reason, [StringComparison]::Ordinal)) "${What}: expected '$Reason', got '$got'"
    if ($null -ne $Calls) { Assert ($Result.azureCalls -eq $Calls) "$What made $($Result.azureCalls) ARM calls, not $Calls" }
}
function Assert-Clean($Result, [string]$What) {
    Assert ([string]::Equals([string]$Result.status, 'S8_POSTFLIGHT_CLEAN', [StringComparison]::Ordinal) -and
        [string]::Equals((ConvertTo-VLiteS8Canonical $Result.postflight), '{"managedGroups":1,"resources":7,"roleAssignments":0,"tagged":0}', [StringComparison]::Ordinal)) "$What is not 7/0/1/0: $($Result.status) $(@($Result.reasons) -join '; ')"
}
function Assert-Tree([string]$Root, [string]$Expected, [string]$What) {
    $names = [string[]]@(Get-ChildItem -LiteralPath $Root -Recurse -Force -File | ForEach-Object { $_.FullName.Substring($Root.Length + 1).Replace('\', '/') })
    [Array]::Sort($names, [StringComparer]::Ordinal)
    Assert ([string]::Equals(($names -join ','), $Expected, [StringComparison]::Ordinal)) "$What holds $($names -join ','), not $Expected"
}
function Get-WritesSince($Arm, [int]$From) { return @(@($Arm.Requests) | Select-Object -Skip $From | Where-Object { $_.method -cne 'GET' }).Count }
function Get-Deleted($Arm, [int]$From) {
    # The resources a DELETE went to since From, in order.
    return ,[string[]]@(@($Arm.Requests) | Select-Object -Skip $From | Where-Object { $_.method -ceq 'DELETE' } | ForEach-Object { $_.path.Substring(0, $_.path.IndexOf('?')) })
}
function Copy-Map($Map) {
    $copy = [ordered]@{}
    foreach ($key in @($Map.Keys)) { $copy[$key] = $Map[$key] }
    return $copy
}

$utf8 = [Text.UTF8Encoding]::new($false)
$noSleep = { param($Seconds) }
$runId = '5a5a5a5a5a5a'
$ids = Get-VLiteS8RunIds $runId
$originals = @(foreach ($original in $script:VLiteS8Originals) { @{ id = $original.id; type = $original.type; name = $original.name; tags = @{} } })
# Days old: cleanup and postflight never apply the input window, nor the checkout check.
$imageInputs = @{ schema = 's8-image-inputs'; version = 1; createdAt = '2026-12-05T00:00:00Z'; runId = $runId
    candidateSha = ('c' * 40); harnessSha = ('c' * 40)
    infrastructure = @{ subscriptionId = $script:VLiteS8Subscription; resourceGroup = $script:VLiteS8Group; originals = $originals
        managedGroupId = $script:VLiteS8ManagedGroupId; environmentId = $script:VLiteS8EnvironmentId } }
$phase1Plan = New-VLiteS8ImagePlan $imageInputs
$registryId = $phase1Plan.image.registryId
$runActor = @{ objectId = (New-VLiteS8Guid 's8-cleanup-run-actor'); principalType = 'User' }
$neither = 'neither phase 1''s plan (New-VLiteS8ImagePlan) nor phase 2''s (New-VLiteS8Plan)'

# Phase 2's stand-in plans, by their inputs' hash; any other inputs reach the real New-VLiteS8Plan.
$script:RealNewPlan = ${function:New-VLiteS8Plan}
$script:StandIns = @{}
function New-VLiteS8Plan($Inputs, [string]$InputRoot) {
    $key = Get-VLiteS8Sha256 ([Text.Encoding]::UTF8.GetBytes((ConvertTo-VLiteS8Canonical $Inputs)))
    if ($script:StandIns.ContainsKey($key)) { return $script:StandIns[$key] }
    return (& $script:RealNewPlan $Inputs $InputRoot)
}

function New-Transport($Plan, [scriptblock]$Send) {
    # A new process's transport over the plan's exact IDs; the fake's operations settle without sleeping.
    $owned = [string[]]@(foreach ($entry in @($Plan.resources) + @($Plan.grants)) { $entry.id })
    return (New-VLiteS8ArmTransport -Send $Send -OwnedIds $owned -RunTokens @($Plan.runId) -Sleep $noSleep -PollSeconds 1 -DeadlineSeconds 10)
}
function New-PhaseOne {
    # Phase 1 to its registry create (s8-image.ps1): the baseline, then the ACR through the ledgered create path, and a
    # receipt when asked. Persist wraps the ledger writer, and Before changes ARM, before the create.
    param([string]$Name, [scriptblock]$Persist, [scriptblock]$Before, [switch]$Receipt)
    $dir = Join-Path $scratch $Name
    $null = [IO.Directory]::CreateDirectory($dir)
    $arm = New-VLiteS8FakeArm
    $arm.PutDelay = 0
    $arm.DeleteDelay = 0
    $world = @{ Name = $Name; Dir = $dir; Arm = $arm; Plan = $phase1Plan; Inputs = $imageInputs; ReceiptPath = ''
        LedgerPath = (Join-Path $dir 'ledger-image.jsonl'); BaselinePath = (Join-Path $dir 'baseline.json') }
    $world.ImageLedgerPath = $world.LedgerPath
    $transport = New-Transport $phase1Plan $arm.Send
    $world.BaselineSha256 = Save-VLiteS8Baseline $world.BaselinePath $phase1Plan (Read-VLiteS8Baseline $phase1Plan $transport)
    $writer = New-VLiteS8LedgerWriter $world.LedgerPath
    if ($null -ne $Persist) { $writer = & $Persist $writer }
    if ($null -ne $Before) { $null = & $Before $arm }
    $ledger = [Collections.Generic.List[object]]::new()
    try { $world.Intent = Invoke-VLiteS8Create $phase1Plan $ledger $phase1Plan.resources[0] $transport $writer }
    catch { $world.Stopped = $_.Exception.Message }
    $world.Operation = (Read-VLiteS8Ledger $world.LedgerPath $phase1Plan)[0].operationId
    if ($Receipt) {
        $world.ReceiptPath = Join-Path $dir 'receipt.json'
        [IO.File]::WriteAllBytes($world.ReceiptPath, (New-ReceiptBytes $world $world.Intent $world.BaselineSha256))
    }
    return $world
}
function New-ReceiptBytes($World, $Intent, [string]$BaselineSha256) {
    $build = @{ digest = "sha256:$('b' * 64)"; buildRunId = 'ca1'; builtAt = '2026-12-05T00:30:00Z'; binary_sha256 = ('b7' * 32); binary_run_id = 'cb2' }
    return (ConvertTo-VLiteS8ImageReceiptBytes (New-VLiteS8ImageReceipt $phase1Plan $Intent $build $BaselineSha256))
}
function New-StandIn($World, $CleanupSeconds = 5400) {
    # New-VLiteS8Plan's shape for phase 2 of this world's run: its imports bind phase 1's registry create and its baseline,
    # as the receipt does, and its limits carry cleanup's allowance, as its inputs give it.
    $inputs = [ordered]@{ schema = 's8-inputs'; version = 9; runId = $runId; limits = [ordered]@{ cleanupSeconds = $CleanupSeconds }
        standIn = [ordered]@{ world = $World.Name; baselineSha256 = $World.BaselineSha256 } }
    $imports = @{}
    $imports[$registryId] = @{ planSha256 = $phase1Plan.planSha256; operationId = $World.Intent.operationId
        bodySha256 = $World.Intent.desiredBodySha256; tagsExpected = $World.Intent.tagsExpected }
    $plan = @{ runId = $runId; planSha256 = (Get-VLiteS8Sha256 ([Text.Encoding]::UTF8.GetBytes((ConvertTo-VLiteS8Canonical $inputs))))
        subscriptionId = $script:VLiteS8Subscription; resourceGroup = $script:VLiteS8Group; location = $script:VLiteS8Location
        originals = $originals; managedGroupId = $script:VLiteS8ManagedGroupId; environmentId = $script:VLiteS8EnvironmentId
        resources = (Get-VLiteS8PlanResources $runId); grants = (Get-VLiteS8PlanGrants $runId $runActor); imports = $imports
        runActor = $runActor; limits = @{ cleanupSeconds = $CleanupSeconds }; image = @{ registryId = $registryId; loginServer = $ids.loginServer }
        baseline = @{ planSha256 = $phase1Plan.planSha256; sha256 = $World.BaselineSha256 }; expires = '2026-12-06T00:00:00Z' }
    $script:StandIns[$plan.planSha256] = $plan
    return @{ Inputs = $inputs; Plan = $plan }
}
function New-PhaseTwo {
    # Phase 1, then phase 2's provisioning under the stand-in plan (Invoke-VLiteS8Provision): the registry import, the
    # identities, the account, its containers and the grants, the run actor's last. Send wraps ARM's sender for phase 2, and
    # Before changes ARM, before the provisioning. CleanupSeconds is its inputs' limits.cleanupSeconds.
    param([string]$Name, [scriptblock]$Send, [scriptblock]$Before, $CleanupSeconds = 5400)
    $world = New-PhaseOne $Name
    $standIn = New-StandIn $world $CleanupSeconds
    $world.Inputs = $standIn.Inputs
    $world.Plan = $standIn.Plan
    $world.LedgerPath = Join-Path $world.Dir 'ledger-run.jsonl'
    $world.RunGrant = @($world.Plan.grants | Where-Object { $_.assigneeRole -ceq 'run' })[0]
    $sender = $world.Arm.Send
    if ($null -ne $Send) { $sender = & $Send $world.Arm $sender }
    if ($null -ne $Before) { $null = & $Before $world }
    $ledger = [Collections.Generic.List[object]]::new()
    try { Invoke-VLiteS8Provision $world.Plan $ledger (New-Transport $world.Plan $sender) (New-VLiteS8LedgerWriter $world.LedgerPath) }
    catch { $world.Stopped = $_.Exception.Message }
    $world.Ledger = $ledger
    return $world
}
function Get-Operation($World, [string]$Id) { return @($World.Ledger | Where-Object { $_.resourceId -ceq $Id })[0].operationId }
function Invoke-Cleanup($World, [hashtable]$With = @{}) {
    # The command line's call: Invoke-VLiteS8Cleanup over the world's plan and files, from the files alone, with a new
    # transport whose calls are counted. Returns the status, the refusal, the ARM calls and the core's result.
    $made = @{ calls = 0 }
    $parameters = @{ Plan = $World.Plan; Transport = (New-Transport $World.Plan $World.Arm.Send); LedgerPath = $World.LedgerPath
        BaselinePath = $World.BaselinePath; EvidenceDirectory = $World.Dir; ProcessesStopped = $true; HandlesClosed = $true }
    if (-not [string]::IsNullOrEmpty($World.ReceiptPath)) { $parameters.ReceiptPath = $World.ReceiptPath }
    foreach ($key in @($With.Keys)) { $parameters[$key] = $With[$key] }
    if ($null -ne $parameters.Transport) {
        $inner = $parameters.Transport
        $parameters.Transport = { param([Collections.IDictionary]$Request) $made.calls++; & $inner $Request }.GetNewClosure()
    }
    $result = @{ status = 'S8_REFUSED'; reasons = @(); azureCalls = 0; cleanup = $null }
    try { $result.cleanup = Invoke-VLiteS8Cleanup @parameters; $result.status = 'S8_CLEANUP_DONE' }
    catch { $result.reasons = @($_.Exception.Message) }
    $result.azureCalls = $made.calls
    return $result
}
function Invoke-ImagePostflight($World, [hashtable]$With = @{}) {
    # Phase 1's postflight as the command line calls it (Test-VLiteS8ImagePostflight), which only reads; -Counter counts
    # every read its read-only transport passes.
    $from = $World.Arm.Requests.Count
    $made = @{ calls = 0 }
    $counter = @{ calls = 0 }
    $inner = New-Transport $phase1Plan $World.Arm.Send
    $counted = { param([Collections.IDictionary]$Request) $made.calls++; & $inner $Request }.GetNewClosure()
    $parameters = @{ Plan = $phase1Plan; Transport = $counted; LedgerPath = $World.ImageLedgerPath; BaselinePath = $World.BaselinePath; Counter = $counter }
    if (-not [string]::IsNullOrEmpty($World.ReceiptPath)) { $parameters.ReceiptPath = $World.ReceiptPath }
    foreach ($key in @($With.Keys)) { $parameters[$key] = $With[$key] }
    $result = @{ status = 'S8_REFUSED'; reasons = @(); azureCalls = 0; postflight = $null }
    try { $result.postflight = Test-VLiteS8ImagePostflight @parameters; $result.status = 'S8_POSTFLIGHT_CLEAN' }
    catch { $result.reasons = @($_.Exception.Message) }
    $result.azureCalls = $counter.calls
    Assert ((Get-WritesSince $World.Arm $from) -eq 0) "phase 1's postflight wrote to ARM ($($World.Name))"
    if ([object]::ReferenceEquals($parameters.Transport, $counted)) {
        Assert ($counter.calls -eq $made.calls) "phase 1's postflight counted $($counter.calls) reads, not $($made.calls) ($($World.Name))"
    }
    return $result
}
function Invoke-CleanupMode($World, [hashtable]$With = @{}) {
    # The wrapper over the inputs (Invoke-VLiteS8CleanupMode).
    $parameters = @{ Inputs = $World.Inputs; InputRoot = $World.Dir; Transport = (New-Transport $World.Plan $World.Arm.Send)
        LedgerPath = $World.LedgerPath; BaselinePath = $World.BaselinePath; EvidenceDirectory = $World.Dir; ProcessesStopped = $true; HandlesClosed = $true }
    foreach ($key in @($With.Keys)) { $parameters[$key] = $With[$key] }
    return (Invoke-VLiteS8CleanupMode @parameters)
}
function Invoke-ImagePostflightMode($World, [hashtable]$With = @{}) {
    # The wrapper over phase 1's inputs (Invoke-VLiteS8ImagePostflightMode).
    $parameters = @{ Inputs = $imageInputs; InputRoot = $World.Dir; Transport = (New-Transport $phase1Plan $World.Arm.Send)
        LedgerPath = $World.ImageLedgerPath; BaselinePath = $World.BaselinePath }
    foreach ($key in @($With.Keys)) { $parameters[$key] = $With[$key] }
    return (Invoke-VLiteS8ImagePostflightMode @parameters)
}
function Invoke-RunPostflight($World) {
    # Phase 2's postflight (QDW's -Mode Postflight) over the stand-in plan.
    $from = $World.Arm.Requests.Count
    $result = Invoke-VLiteS8PostflightMode $World.Inputs $World.Dir (New-Transport $World.Plan $World.Arm.Send) $World.LedgerPath $World.BaselinePath
    Assert ((Get-WritesSince $World.Arm $from) -eq 0) "phase 2's postflight wrote to ARM ($($World.Name))"
    return $result
}
function New-Clock([double]$Seconds) {
    # Cleanup reads the clock at its start and at its end.
    $times = [Collections.Generic.Queue[DateTimeOffset]]::new()
    $start = [DateTimeOffset]::Parse('2026-12-05T01:00:00Z', [Globalization.CultureInfo]::InvariantCulture)
    $times.Enqueue($start)
    $times.Enqueue($start.AddSeconds($Seconds))
    return { $times.Dequeue() }.GetNewClosure()
}

# The run's evidence, as the exporter at d59fedab lays it out: one blob of each of its classes.
$objectBytes = $utf8.GetBytes('{"object":"evidence"}')
$blobs = @{}
$blobs["s8/objects/$(Get-VLiteS8Sha256 $objectBytes)"] = @{ bytes = $objectBytes; type = 'application/octet-stream'; class = 'content' }
$blobs['s8/control/v1/state.json'] = @{ bytes = $utf8.GetBytes('{"generation":1}'); type = 'application/json'; class = 'fixed' }
$blobs['s8/requests/v1/xfer/0.json'] = @{ bytes = $utf8.GetBytes('{"request":0}'); type = 'application/json'; class = 'request' }
$blobs['s8/logs/seed.txt'] = @{ bytes = $utf8.GetBytes("seed`n"); type = 'text/plain'; class = 'other' }
$blobNames = [string[]]@($blobs.Keys)
[Array]::Sort($blobNames, [StringComparer]::Ordinal)
function Write-ExporterExport([string]$OutputRoot, $Plan, [scriptblock]$Change) {
    # Export-VLiteS8Evidence's output at d59fedab under OutputRoot: OutputRoot\s8-evidence-export\blobs\<name>, then
    # manifest.json, the canonical vlite.s8-evidence-export/1 for the run's evidence target. Change edits the manifest
    # before it is written. Returns the exporter's result: manifestPath, manifestSha256 and the manifest's counts.
    $root = Join-Path $OutputRoot 's8-evidence-export'
    $target = Get-VLiteS8EvidenceTarget $Plan
    $classes = [ordered]@{ content = 0; fixed = 0; request = 0; other = 0 }
    $entries = [Collections.Generic.List[object]]::new()
    $total = [long]0
    foreach ($name in $blobNames) {
        $blob = $blobs[$name]
        $path = Join-Path $root 'blobs'
        foreach ($segment in $name.Split([char]'/')) { $path = Join-Path $path $segment }
        $null = [IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($path))
        [IO.File]::WriteAllBytes($path, $blob.bytes)
        $classes[$blob.class]++
        $total += $blob.bytes.Length
        $entries.Add([ordered]@{ name = $name; class = $blob.class; byte_length = [long]$blob.bytes.Length; content_type = $blob.type
            etag = ('"0x8DD' + $entries.Count + '"'); sha256 = (Get-VLiteS8Sha256 $blob.bytes) })
    }
    $manifest = [ordered]@{ schema = 'vlite.s8-evidence-export/1'; account = $target.account; container = $target.container
        prefix = $target.prefix; blobs = $entries.ToArray(); counts = [ordered]@{ blobs = $entries.Count; bytes = $total; classes = $classes } }
    if ($null -ne $Change) { $null = & $Change $manifest }
    $bytes = $utf8.GetBytes((ConvertTo-VLiteS8C4Canonical $manifest))
    $manifestPath = Join-Path $root 'manifest.json'
    [IO.File]::WriteAllBytes($manifestPath, $bytes)
    return [ordered]@{ manifestPath = $manifestPath; manifestSha256 = (Get-VLiteS8Sha256 $bytes)
        blobs = $manifest.counts.blobs; bytes = $manifest.counts.bytes; classes = $manifest.counts.classes }
}
function Get-Entry($Manifest, [string]$Name) { return @($Manifest.blobs | Where-Object { $_.name -ceq $Name })[0] }
function Set-LocalExport([string]$Root, [string]$File, [byte[]]$Bytes, [switch]$Listed) {
    # One file of a local export replaced; Listed lists the new bytes in its manifest too, which stays canonical.
    [IO.File]::WriteAllBytes((Join-Path $Root $File), $Bytes)
    if ($Listed) {
        $manifest = ConvertFrom-VLiteS8Json ([IO.File]::ReadAllText((Join-Path $Root 'manifest.json')))
        foreach ($entry in $manifest.files) {
            if ($entry.name -ceq $File) { $entry.byte_length = [long]$Bytes.Length; $entry.sha256 = Get-VLiteS8Sha256 $Bytes }
        }
        [IO.File]::WriteAllBytes((Join-Path $Root 'manifest.json'), $utf8.GetBytes((ConvertTo-VLiteS8Canonical $manifest)))
    }
}
function Get-LocalExportSha256($World, [string]$Phase) {
    return (Get-VLiteS8Sha256 ([IO.File]::ReadAllBytes((Join-Path $World.Dir "s8-local-export-$Phase\manifest.json"))))
}
function Copy-Directory([string]$From, [string]$To) {
    if (Test-Path -LiteralPath $To) { Remove-Item -LiteralPath $To -Recurse -Force }
    Copy-Item -LiteralPath $From -Destination $To -Recurse
}
function New-FailedCreateSender($Arm, [scriptblock]$Inner, [bool]$Present) {
    # The account's create accepted (202 with an Azure-AsyncOperation URL) and then Failed: its resource left Failed, or
    # never there.
    $account = $ids.account
    $operations = "/subscriptions/$($script:VLiteS8Subscription)/providers/Microsoft.Test/operations/"
    return {
        param($Method, $Target, $Body, $Headers)
        if ([string]::Equals([string]$Method, 'PUT', [StringComparison]::Ordinal) -and $Target.StartsWith($account + '?', [StringComparison]::Ordinal)) {
            $action = $null
            if ($Present) {
                $null = & $Inner $Method $Target $Body $Headers
                $Arm.Items[$account].outcome = 'Failed'
                $Arm.Items[$account].pending = 0
                $action = 'create'
            }
            $Arm.OperationSerial++
            $operation = $operations + $Arm.OperationSerial + '?api-version=2024-01-01'
            $Arm.Operations[$operation] = @{ id = $account; remaining = 0; outcome = 'Failed'; kind = 'AzureAsyncOperation'; action = $action }
            return @{ StatusCode = 202; Body = ''; Headers = @{ 'Azure-AsyncOperation' = "https://management.azure.com$operation" } }
        }
        return (& $Inner $Method $Target $Body $Headers)
    }.GetNewClosure()
}
function New-LostOperationSender($Arm, [scriptblock]$Inner, [int]$Status) {
    # The account's create accepted (202 with an Azure-AsyncOperation URL) whose operation ARM never answers for: every
    # poll gets Status, 404 (an operation the provider no longer knows) or 403 (a forbidden poll), and the account never
    # appears. Reconciliation reports either as Failed, which proves nothing about the create.
    $account = $ids.account
    $operations = "/subscriptions/$($script:VLiteS8Subscription)/providers/Microsoft.Test/operations/"
    $code = $(if ($Status -eq 404) { 'OperationNotFound' } else { 'AuthorizationFailed' })
    return {
        param($Method, $Target, $Body, $Headers)
        if ([string]::Equals([string]$Method, 'PUT', [StringComparison]::Ordinal) -and $Target.StartsWith($account + '?', [StringComparison]::Ordinal)) {
            $Arm.OperationSerial++
            $operation = $operations + $Arm.OperationSerial + '?api-version=2024-01-01'
            $Arm.Faults.Add(@{ method = 'GET'; path = $operation; status = $Status; body = ('{"error":{"code":"' + $code + '","message":"fake"}}'); times = 10 })
            return @{ StatusCode = 202; Body = ''; Headers = @{ 'Azure-AsyncOperation' = "https://management.azure.com$operation" } }
        }
        return (& $Inner $Method $Target $Body $Headers)
    }.GetNewClosure()
}
function Add-LeftJob($World, $Entry, [string]$Result) {
    # A job a stop left behind (s8-driver-steps.ps1), in ARM with the run's tags and its create's markers, and in the
    # ledger as the run last wrote it: Planned, then Confirmed with its one execution Running (a driver step stopped before
    # its own delete), or Unknown (a create whose response was lost). Both lines are the drv identity's record with the
    # job's identity, appended through the ledger writer, which checks each.
    $operation = Get-VLiteS8OperationId $Entry
    $tags = [ordered]@{ vliteMeasurement = $runId; vliteMeasurementOwner = 'ha-harness'; vliteMeasurementExpires = $World.Plan.expires }
    $bodySha256 = Get-VLiteS8Sha256 ($utf8.GetBytes("left job $operation"))
    $document = @{ name = $Entry.name; location = $script:VLiteS8Location; properties = @{ provisioningState = 'Succeeded' }
        tags = @{ vliteMeasurementOperation = $operation; vliteMeasurementPlan = $World.Plan.planSha256; vliteMeasurementBody = $bodySha256 } }
    foreach ($key in @($tags.Keys)) { $document.tags[$key] = $tags[$key] }
    Add-VLiteS8FakeArmItem $World.Arm $Entry.id 'Microsoft.App/jobs' $document
    $records = Read-VLiteS8Ledger $World.LedgerPath $World.Plan
    $identity = @($records | Where-Object { $_.resourceId -ceq $ids.identities.drv })[0]
    $planned = ConvertFrom-VLiteS8Json (ConvertTo-Json $identity -Depth 50)
    $planned.sequence = [long]$records.Count + 1
    $planned.operationId = $operation; $planned.resourceId = $Entry.id; $planned.resourceType = 'Microsoft.App/jobs'
    $planned.parentId = $Entry.parentId; $planned.exactName = $Entry.name; $planned.tagsExpected = $tags; $planned.desiredBodySha256 = $bodySha256
    foreach ($field in 'principalId', 'clientId', 'etag', 'createdAt', 'ownershipProof', 'endedAtUtc', 'responseStatus', 'apiVersion',
        'operationUrl', 'operationKind', 'executionName', 'executionStatus', 'stepValues') { $planned[$field] = $null }
    $planned.result = 'Planned'
    if ($null -ne $Entry.step) { $planned.stepValues = @{} }
    $planned.jobCreate = [ordered]@{ matched = $false; operationBody = $null; operationSha256 = $null; outcome = $null; provisioningState = $null
        readbackBody = $null; readbackSha256 = $null }
    $state = ConvertFrom-VLiteS8Json (ConvertTo-Json $planned -Depth 50)
    $state.result = $Result
    $state.apiVersion = $script:VLiteS8ArmApi['Microsoft.App/jobs']
    $state.endedAtUtc = '2026-12-05T02:00:00.0000000+00:00'
    if ([string]::Equals($Result, 'Confirmed', [StringComparison]::Ordinal)) {
        $item = $World.Arm.Items[$Entry.id]
        $readback = '{"id":"' + $Entry.id + '","name":"' + $Entry.name + '"}'
        $state.etag = $item.doc.etag
        $state.createdAt = ConvertTo-VLiteS8OwnershipTime $item.doc.systemData.createdAt
        $state.ownershipProof = 'systemData'
        $state.jobCreate = [ordered]@{ matched = $true; operationBody = $null; operationSha256 = $null; outcome = 'Succeeded'
            provisioningState = 'Succeeded'; readbackBody = $readback; readbackSha256 = (Get-VLiteS8Sha256 ($utf8.GetBytes($readback))) }
        $state.executionName = "$($Entry.name)-x7k2p"
        $state.executionStatus = 'Running'
    }
    $writer = New-VLiteS8LedgerWriter $World.LedgerPath
    $null = & $writer $planned
    $null = & $writer $state
    return $operation
}
$crashBefore = { param($Writer) { param($Entry) if ([string]::Equals([string]$Entry.result, 'Dispatched', [StringComparison]::Ordinal)) { throw 'simulated crash before Dispatched was flushed' }; & $Writer $Entry }.GetNewClosure() }
$crashAfter = { param($Writer) { param($Entry) & $Writer $Entry; if ([string]::Equals([string]$Entry.result, 'Dispatched', [StringComparison]::Ordinal)) { throw 'simulated crash after Dispatched was flushed' } }.GetNewClosure() }
$applied = { param($Arm) $Arm.Faults.Add(@{ method = 'PUT'; path = "$($registryId)?*"; status = 500; body = '{"error":{"code":"InternalServerError","message":"fake"}}'; times = 1; apply = $true }) }

$scratch = Join-Path ([IO.Path]::GetTempPath()) ('vlite-s8-cleanup-' + [guid]::NewGuid().ToString('N'))
$null = [IO.Directory]::CreateDirectory($scratch)
try {
    Case 'phase 1: cleanup after the registry create, its result, its postflight, and a rerun' {
        $w = New-PhaseOne 'p1-done'
        Assert ($null -eq $w.Stopped -and $w.Arm.Items.ContainsKey($registryId)) "phase 1 did not create the registry: $($w.Stopped)"
        Assert ((Test-VLiteS8EvidenceExportRequired -Plan $phase1Plan -Ledger $w.LedgerPath -EvidenceDirectory $w.Dir) -eq $false) 'phase 1 requires the exporter''s export'
        $from = $w.Arm.Requests.Count
        $r = Invoke-Cleanup $w
        Assert-Done $r 'phase 1 cleanup'
        Assert ((@($r.cleanup.Keys) -join ',') -ceq 'phase,runId,planSha256,export,preconditions,resolved,records,removed,allowanceSeconds,elapsedSeconds,withinAllowance') "the result's fields: $(@($r.cleanup.Keys) -join ',')"
        $local = Join-Path $w.Dir 's8-local-export-image'
        Assert-Tree $local 'baseline.json,ledger.jsonl,manifest.json' 'phase 1''s local export'
        $manifestBytes = [IO.File]::ReadAllBytes((Join-Path $local 'manifest.json'))
        $manifest = ConvertFrom-VLiteS8Json ($utf8.GetString($manifestBytes))
        Assert ($manifest.schema -ceq 'vlite.s8-local-export/1' -and $manifest.phase -ceq 'image' -and $manifest.runId -ceq $runId -and
            $manifest.planSha256 -ceq $phase1Plan.planSha256 -and (ConvertTo-VLiteS8Canonical $manifest) -ceq $utf8.GetString($manifestBytes)) 'phase 1''s local export manifest is not canonical for its plan'
        $sha256 = Get-VLiteS8Sha256 $manifestBytes
        $export = [ordered]@{ kind = 'local'; manifestPath = (Join-Path $local 'manifest.json'); manifestSha256 = $sha256 }
        Assert ((ConvertTo-VLiteS8Canonical $r.cleanup.export) -ceq (ConvertTo-VLiteS8Canonical $export)) "phase 1's export is not its local manifest: $(ConvertTo-VLiteS8Canonical $r.cleanup.export)"
        $preconditions = [ordered]@{ planSha256 = $phase1Plan.planSha256; evidenceExported = $true; evidenceManifestSha256 = $sha256
            processesStopped = $true; handlesClosed = $true; pinsSettled = $true; operationsSettled = $true }
        Assert ((ConvertTo-VLiteS8Canonical $r.cleanup.preconditions) -ceq (ConvertTo-VLiteS8Canonical $preconditions)) "phase 1's preconditions: $(ConvertTo-VLiteS8Canonical $r.cleanup.preconditions)"
        Assert ((ConvertTo-VLiteS8Canonical $r.cleanup.resolved) -ceq '{"attestedAbsent":[],"confirmed":0,"settledAbsent":0}' -and $r.cleanup.records -eq 1 -and
            $r.cleanup.phase -ceq 'image' -and $r.cleanup.runId -ceq $runId -and $r.cleanup.planSha256 -ceq $phase1Plan.planSha256) "phase 1's cleanup record: $(ConvertTo-Json $r.cleanup -Depth 5 -Compress)"
        Assert ($r.cleanup.allowanceSeconds -eq 7200 -and $r.cleanup.withinAllowance -eq $true) 'phase 1''s allowance is not protocol section 9''s 2 h'
        $deleted = Get-Deleted $w.Arm $from
        Assert (($deleted -join ',') -ceq $registryId -and (@($r.cleanup.removed) -join ',') -ceq $registryId -and (Get-WritesSince $w.Arm $from) -eq 1 -and
            -not $w.Arm.Items.ContainsKey($registryId)) "phase 1 cleanup removed $(@($r.cleanup.removed) -join ','), deleting $($deleted -join ',')"
        Assert-Clean (Invoke-ImagePostflight $w) 'phase 1''s postflight'
        $again = Invoke-Cleanup $w
        Assert-Done $again 'a rerun of phase 1''s cleanup'
        # The rerun's calls: the inventory, then the registry's record, Absent, read again.
        Assert ($again.azureCalls -eq 2 -and @($again.cleanup.removed).Count -eq 0 -and $again.cleanup.export.manifestSha256 -ceq $sha256) "a rerun did not reuse the export, stop at the inventory and read the absence again: $($again.azureCalls) calls"
    }

    Case 'phase 1: with its receipt' {
        $w = New-PhaseOne 'p1-receipt' -Receipt
        $r = Invoke-Cleanup $w
        Assert-Done $r 'phase 1 cleanup with its receipt'
        Assert-Tree (Join-Path $w.Dir 's8-local-export-image') 'baseline.json,ledger.jsonl,manifest.json,receipt.json' 'phase 1''s local export with its receipt'
        Assert-Clean (Invoke-ImagePostflight $w) 'phase 1''s postflight with its receipt'
    }

    Case 'phase 1: a receipt that is not this run''s refuses before Azure' {
        $w = New-PhaseOne 'p1-receipt-bad' -Receipt
        $other = Join-Path $w.Dir 'receipt-baseline.json'
        [IO.File]::WriteAllBytes($other, (New-ReceiptBytes $w $w.Intent ('d' * 64)))
        $registry = ConvertFrom-VLiteS8Json (ConvertTo-Json $w.Intent -Depth 50)
        $registry.operationId = 'create-registry-other'
        $otherCreate = Join-Path $w.Dir 'receipt-registry.json'
        [IO.File]::WriteAllBytes($otherCreate, (New-ReceiptBytes $w $registry $w.BaselineSha256))
        $loose = Join-Path $w.Dir 'receipt-newline.json'
        [IO.File]::WriteAllBytes($loose, [byte[]](@([IO.File]::ReadAllBytes($w.ReceiptPath)) + @([byte]10)))
        foreach ($case in @(@($other, 'its baselineSha256 is not this run''s'), @($otherCreate, 'it binds another registry create'),
            @($loose, 'not the canonical bytes of an image receipt'))) {
            Assert-Refused (Invoke-Cleanup $w @{ ReceiptPath = $case[0] }) (Refusal 'receipt' $case[1]) "cleanup with $([IO.Path]::GetFileName($case[0]))" 0
            Assert-Refused (Invoke-ImagePostflight $w @{ ReceiptPath = $case[0] }) (Refusal 'receipt' $case[1]) "postflight with $([IO.Path]::GetFileName($case[0]))" 0
        }
        Assert ($w.Arm.Items.ContainsKey($registryId) -and -not (Test-Path -LiteralPath (Join-Path $w.Dir 's8-local-export-image'))) 'a refused receipt still exported or deleted'
    }

    Case 'refusals before any Azure call: the plan, the observations, pins, the transport, -AttestAbsent, -Export and the folder' {
        $w = New-PhaseOne 'p1-refusals'
        $ledgerBytes = [IO.File]::ReadAllBytes($w.LedgerPath)
        $standIn = (New-StandIn $w).Plan
        $imageActor = Copy-Map $phase1Plan
        $imageActor.runActor = $runActor
        $marked = Copy-Map $standIn
        $marked.phase = 'run'
        $unlimited = Copy-Map $standIn
        $unlimited.Remove('limits')
        $readerApp = Copy-Map $standIn
        $readerApp.resources = @($standIn.resources) + @(@{ id = "$($script:VLiteS8Root)/providers/Microsoft.App/containerApps/vha-s8-$runId-rd"
            type = 'Microsoft.App/containerApps'; name = "vha-s8-$runId-rd"; parentId = $script:VLiteS8Root; role = 'rd' })
        $readerGrant = Copy-Map $standIn
        $readerGrant.grants = @($standIn.grants) + @(@{ id = "$($ids.containers['s8-authority'])/providers/Microsoft.Authorization/roleAssignments/$(New-VLiteS8Guid 'rd')"
            type = 'Microsoft.Authorization/roleAssignments'; assigneeRole = 'rd' })
        $pins = Refusal 'pins' 'the plan has a reader, whose pins cleanup cannot settle; decision 32 plans none'
        foreach ($case in @(
            @(@{ Plan = 'plan' }, (Refusal 'plan' 'not a plan')),
            @(@{ Plan = $imageActor }, (Refusal 'plan' $neither)),
            @(@{ Plan = $marked }, (Refusal 'plan' $neither)),
            @(@{ Plan = $unlimited }, (Refusal 'plan' $neither)),
            @(@{ ProcessesStopped = $false }, (Refusal 'attestation' 'processesStopped: each is given only once it is checked')),
            @(@{ HandlesClosed = $false }, (Refusal 'attestation' 'handlesClosed: each is given only once it is checked')),
            @(@{ ProcessesStopped = $false; HandlesClosed = $false }, (Refusal 'attestation' 'processesStopped, handlesClosed: each is given only once it is checked')),
            @(@{ Plan = $readerApp }, $pins),
            @(@{ Plan = $readerGrant }, $pins),
            @(@{ Transport = $null }, (Refusal 'transport' 'no Azure transport')),
            @(@{ AttestAbsent = @($w.Operation) }, (Refusal 'attestation' "-AttestAbsent $($w.Operation) names no Dispatched or Unknown create of this ledger, once")),
            @(@{ Export = [ordered]@{ manifestPath = 'x' } }, (Refusal 'export-unexpected' 'nothing could have written s8-evidence, so the local export stands for it: -Export is passed only when Test-VLiteS8EvidenceExportRequired holds')),
            @(@{ EvidenceDirectory = '' }, (Refusal 'evidence-directory' 'missing')),
            @(@{ EvidenceDirectory = (Join-Path $scratch 'absent') }, (Refusal 'evidence-directory' 'not an existing directory')),
            # Inside the checkout, with no ledger: only the directory check refuses before the ledger's.
            @(@{ EvidenceDirectory = $PSScriptRoot; LedgerPath = (Join-Path $scratch 'absent.jsonl') }, (Refusal 'evidence-directory' 'inside the checkout'))
        )) {
            Assert-Refused (Invoke-Cleanup $w $case[0]) $case[1] "cleanup with $(@($case[0].Keys) -join ',')" 0
        }
        foreach ($case in @(
            @(@{ Plan = $standIn }, (Refusal 'plan' 'phase 1''s postflight takes phase 1''s plan; phase 2''s is -Mode Postflight')),
            @(@{ Transport = $null }, (Refusal 'transport' 'no Azure transport for phase 1''s postflight'))
        )) {
            Assert-Refused (Invoke-ImagePostflight $w $case[0]) $case[1] "postflight with $(@($case[0].Keys) -join ',')" 0
        }
        $kept = @(Get-ChildItem -LiteralPath $w.Dir -Force | ForEach-Object { $_.Name }) -join ','
        Assert ([string]::Equals($kept, 'baseline.json,ledger-image.jsonl', [StringComparison]::Ordinal) -and
            (Test-VLiteS8EvidenceSameBytes $ledgerBytes ([IO.File]::ReadAllBytes($w.LedgerPath)))) "a refused cleanup wrote a file: $kept"
        Assert ($w.Arm.Items.ContainsKey($registryId)) 'a refused cleanup deleted the registry'
    }

    Case 'the wrappers over the inputs: refusals, their ARM calls, and both phases over -Send' {
        $w = New-PhaseOne 'p1-wrappers'
        $extra = ConvertFrom-VLiteS8Json (ConvertTo-Json $imageInputs -Depth 50)
        $extra.note = 'x'
        $version = ConvertFrom-VLiteS8Json (ConvertTo-Json $imageInputs -Depth 50)
        $version.version = 2
        $schema = ConvertFrom-VLiteS8Json (ConvertTo-Json $imageInputs -Depth 50)
        $schema.schema = 's8-other'
        $unknownRun = @{ schema = 's8-inputs'; version = 9; runId = $runId }
        foreach ($case in @(
            @(@{ Inputs = 'inputs' }, (Refusal 'inputs' 'not a JSON object')),
            @(@{ Inputs = $schema }, (Refusal 'inputs' 'neither s8-image-inputs nor s8-inputs')),
            @(@{ Inputs = $extra }, (Refusal 'inputs' 's8-image-inputs version 1 with exactly its fields')),
            @(@{ Inputs = $version }, (Refusal 'inputs' 's8-image-inputs version 1 with exactly its fields')),
            @(@{ Inputs = $unknownRun }, 'plan subscription/RG mismatch'),
            @(@{ Transport = $null }, (Refusal 'transport' 'neither -Transport nor -Send')),
            @(@{ Send = $w.Arm.Send }, (Refusal 'transport' 'both -Transport and -Send'))
        )) {
            $r = Invoke-CleanupMode $w $case[0]
            Assert-Refused $r $case[1] "the cleanup wrapper with $(@($case[0].Keys) -join ',')" 0
            Assert ($r.qualification -ceq 'INCOMPLETE') 'a refused cleanup wrapper is not INCOMPLETE'
            $p = Invoke-ImagePostflightMode $w $case[0]
            Assert-Refused $p $case[1] "the postflight wrapper with $(@($case[0].Keys) -join ',')" 0
        }
        Assert-Refused (Invoke-ImagePostflightMode $w @{ Inputs = (New-StandIn $w).Inputs }) (Refusal 'plan' 'phase 1''s postflight takes phase 1''s plan; phase 2''s is -Mode Postflight') 'the postflight wrapper over phase 2''s inputs' 0
        $made = @{ calls = 0 }
        $inner = New-Transport $phase1Plan $w.Arm.Send
        $counted = { param([Collections.IDictionary]$Request) $made.calls++; & $inner $Request }.GetNewClosure()
        $r = Invoke-CleanupMode $w @{ Transport = $counted }
        Assert ($r.status -ceq 'S8_CLEANUP_DONE' -and $r.qualification -ceq 'INCOMPLETE' -and @($r.reasons).Count -eq 0 -and $r.cleanup.phase -ceq 'image' -and
            (@($r.cleanup.removed) -join ',') -ceq $registryId) "the cleanup wrapper did not clean phase 1: $(@($r.reasons) -join '; ')"
        Assert ($made.calls -gt 0 -and $r.azureCalls -eq $made.calls) "the cleanup wrapper counted $($r.azureCalls) ARM calls, not $($made.calls)"
        $p = Invoke-ImagePostflightMode $w @{ Transport = $null; Send = $w.Arm.Send }
        Assert-Clean $p 'the postflight wrapper over -Send'
        Assert ($p.qualification -ceq 'INCOMPLETE' -and $p.azureCalls -gt 0) "the postflight wrapper counted $($p.azureCalls) ARM calls"
        $two = New-PhaseTwo 'p2-wrappers'
        $export = Write-ExporterExport (Join-Path $two.Dir 'export-1') $two.Plan $null
        $r = Invoke-CleanupMode $two @{ Transport = $null; Send = $two.Arm.Send; Export = $export }
        Assert ($r.status -ceq 'S8_CLEANUP_DONE' -and $r.cleanup.phase -ceq 'run' -and @($r.cleanup.removed).Count -eq 21) "the cleanup wrapper did not clean phase 2 over -Send: $(@($r.reasons) -join '; ')"
        Assert-Clean (Invoke-RunPostflight $two) 'phase 2''s postflight after the wrapper'
    }

    Case 'phase 1: a create left Planned settles absent' {
        $w = New-PhaseOne 'p1-planned' -Persist $crashBefore
        Assert ($w.Stopped -ceq 'simulated crash before Dispatched was flushed' -and -not $w.Arm.Items.ContainsKey($registryId)) "the crash did not stop phase 1 before its PUT: $($w.Stopped)"
        $r = Invoke-Cleanup $w
        Assert-Done $r 'cleanup of a Planned create'
        Assert ((ConvertTo-VLiteS8Canonical $r.cleanup.resolved) -ceq '{"attestedAbsent":[],"confirmed":0,"settledAbsent":1}' -and @($r.cleanup.removed).Count -eq 0) "a Planned create did not settle absent, unremoved: $(ConvertTo-VLiteS8Canonical $r.cleanup.resolved) $(@($r.cleanup.removed) -join ',')"
        $record = (Read-VLiteS8Ledger $w.LedgerPath $phase1Plan)[0]
        Assert ($record.result -ceq 'Absent' -and $record.cleanupState -ceq 'Confirmed' -and $record.cleanupReceiptHash -cmatch '\A[0-9a-f]{64}\z') 'the settled record is not Absent and Confirmed with its receipt hash'
        Assert-Clean (Invoke-ImagePostflight $w) 'postflight after a Planned create'
    }

    Case 'phase 1: an Unknown create present and owned is deleted' {
        $w = New-PhaseOne 'p1-unknown' -Before $applied
        Assert ($w.Stopped -cmatch 'is Unknown; no retry: CreateExact failed: HTTP 500' -and $w.Arm.Items.ContainsKey($registryId)) "the lost response did not leave the create Unknown: $($w.Stopped)"
        $r = Invoke-Cleanup $w
        Assert-Done $r 'cleanup of an Unknown create'
        Assert ((ConvertTo-VLiteS8Canonical $r.cleanup.resolved) -ceq '{"attestedAbsent":[],"confirmed":1,"settledAbsent":0}' -and (@($r.cleanup.removed) -join ',') -ceq $registryId -and
            -not $w.Arm.Items.ContainsKey($registryId)) 'an Unknown create that is present was not confirmed and deleted'
        Assert-Clean (Invoke-ImagePostflight $w) 'postflight after an Unknown create'
    }

    Case 'phase 1: a Dispatched create read absent waits for the operator' {
        $w = New-PhaseOne 'p1-dispatched' -Persist $crashAfter
        Assert ($w.Stopped -ceq 'simulated crash after Dispatched was flushed' -and -not $w.Arm.Items.ContainsKey($registryId)) "the crash did not stop phase 1 before its PUT: $($w.Stopped)"
        $op = $w.Operation
        Assert-Refused (Invoke-Cleanup $w) (Refusal 'unresolved' "$op is Dispatched and reads absent, but nothing shows its create never took effect: a bare 404 cannot exclude a delayed create. Once ARM's activity log shows no create of it took effect, rerun with -AttestAbsent $op") 'cleanup of a Dispatched create' 1
        Assert-Refused (Invoke-Cleanup $w @{ AttestAbsent = @('create-registry-other') }) (Refusal 'attestation' '-AttestAbsent create-registry-other names no Dispatched or Unknown create of this ledger, once') 'an attestation naming no create' 0
        Assert-Refused (Invoke-Cleanup $w @{ AttestAbsent = @($op, $op) }) (Refusal 'attestation' "-AttestAbsent $op names no Dispatched or Unknown create of this ledger, once") 'an attestation naming a create twice' 0
        $r = Invoke-Cleanup $w @{ AttestAbsent = @($op) }
        Assert-Done $r 'cleanup with the operator''s attestation'
        Assert ((ConvertTo-VLiteS8Canonical $r.cleanup.resolved) -ceq "{`"attestedAbsent`":[`"$op`"],`"confirmed`":0,`"settledAbsent`":0}" -and @($r.cleanup.removed).Count -eq 0) "the attested create was not recorded: $(ConvertTo-VLiteS8Canonical $r.cleanup.resolved)"
        Assert-Clean (Invoke-ImagePostflight $w) 'postflight after an attested create'
    }

    Case 'phase 1: a create settled absent that appears later makes a rerun refuse, never done' {
        # The operator attested a Dispatched create absent, and it materialized later: Remove-VLiteS8Run skips an Absent
        # record and its inventory admits a ledgered ID, so only cleanup's reading of every Absent record again stops it.
        $w = New-PhaseOne 'p1-appears' -Persist $crashAfter
        $op = $w.Operation
        $r = Invoke-Cleanup $w @{ AttestAbsent = @($op) }
        Assert-Done $r 'cleanup with the operator''s attestation'
        $record = (Read-VLiteS8Ledger $w.LedgerPath $phase1Plan)[0]
        Assert ($record.result -ceq 'Absent' -and $record.cleanupState -ceq 'Confirmed') 'the attested create was not settled Absent'
        Add-VLiteS8FakeArmItem $w.Arm $registryId 'Microsoft.ContainerRegistry/registries' @{ name = "vhas8${runId}acr"; location = $script:VLiteS8Location
            tags = $record.tagsExpected; properties = @{ loginServer = $ids.loginServer } }
        $from = $w.Arm.Requests.Count
        $refusal = Refusal 'unresolved' "$op was settled Absent but reads present"
        Assert-Refused (Invoke-Cleanup $w) $refusal 'a rerun over a create settled absent that appeared' 2
        $mode = Invoke-CleanupMode $w
        Assert ($mode.status -ceq 'S8_REFUSED' -and (@($mode.reasons) -join '; ') -ceq $refusal) "the wrapper's rerun is not refused: $($mode.status) $(@($mode.reasons) -join '; ')"
        Assert ((Get-WritesSince $w.Arm $from) -eq 0 -and $w.Arm.Items.ContainsKey($registryId)) 'a rerun wrote to ARM or deleted the registry that appeared'
    }

    Case 'phase 1: a create that vanishes between its reads stays unresolved' {
        $w = New-PhaseOne 'p1-vanish' -Before $applied
        $id = $registryId
        $w.Arm.Hooks.Add(@{ method = 'GET'; path = "$($id)?*"; times = 1; after = $true; action = { param($Arm) Remove-VLiteS8FakeArmTree $Arm $id }.GetNewClosure() })
        Assert-Refused (Invoke-Cleanup $w) (Refusal 'unresolved' "$($w.Operation) reads Unknown") 'cleanup of a create that vanished' 2
    }

    Case 'phase 1: an interrupted delete is reconciled, and counts as removed' {
        $w = New-PhaseOne 'p1-interrupted'
        $w.Arm.DeleteDelay = 2
        $inner = New-Transport $phase1Plan $w.Arm.Send
        $crashing = {
            param([Collections.IDictionary]$Request)
            if ([string]::Equals([string]$Request.action, 'DeleteExact', [StringComparison]::Ordinal)) {
                $accepted = $Request.onAccepted
                $Request.onAccepted = { param($Url, $Kind) $null = & $accepted $Url $Kind; throw 'simulated crash after the delete was accepted' }.GetNewClosure()
            }
            & $inner $Request
        }.GetNewClosure()
        Assert-Refused (Invoke-Cleanup $w @{ Transport = $crashing }) 'simulated crash after the delete was accepted' 'a cleanup that crashed'
        $record = (Read-VLiteS8Ledger $w.LedgerPath $phase1Plan)[0]
        Assert ($record.result -ceq 'Confirmed' -and $record.cleanupState -ceq 'Unknown' -and $record.deleteAccepted -eq $true -and $null -ne $record.deleteOperationUrl) 'the interrupted delete is not journaled as accepted and Unknown'
        $from = $w.Arm.Requests.Count
        $r = Invoke-Cleanup $w
        Assert-Done $r 'the cleanup after the crash'
        Assert (-not $w.Arm.Items.ContainsKey($registryId) -and (@($r.cleanup.removed) -join ',') -ceq $registryId -and (Get-Deleted $w.Arm $from).Count -eq 0) "the interrupted delete was not reconciled and removed without a second DELETE: $(@($r.cleanup.removed) -join ',')"
        Assert-Clean (Invoke-ImagePostflight $w) 'postflight after an interrupted delete'
    }

    Case 'phase 1: a foreign unledgered resource refuses and is left alone; the local export is kept and checked' {
        $w = New-PhaseOne 'p1-foreign'
        $stray = "$($script:VLiteS8Root)/providers/Microsoft.Storage/storageAccounts/vliteforeign1"
        Add-VLiteS8FakeArmItem $w.Arm $stray 'Microsoft.Storage/storageAccounts' @{ name = 'vliteforeign1'; location = 'westus2'; tags = @{}; properties = @{} }
        $from = $w.Arm.Requests.Count
        Assert-Refused (Invoke-Cleanup $w) 'foreign cleanup resource left untouched' 'cleanup beside a foreign resource'
        Assert ((Get-WritesSince $w.Arm $from) -eq 0 -and $w.Arm.Items.ContainsKey($stray) -and $w.Arm.Items.ContainsKey($registryId)) 'a refused cleanup wrote to ARM'
        $sha256 = Get-LocalExportSha256 $w 'image'
        $local = Join-Path $w.Dir 's8-local-export-image'
        $pristine = Join-Path $scratch 'p1-foreign-export'
        Copy-Directory $local $pristine
        $baselineBytes = [IO.File]::ReadAllBytes($w.BaselinePath)
        $ledgerBytes = [IO.File]::ReadAllBytes($w.LedgerPath)
        $changedLedger = [byte[]]$ledgerBytes.Clone()
        $changedLedger[1] = [byte][char]'X'
        $loose = [byte[]](@([IO.File]::ReadAllBytes((Join-Path $pristine 'manifest.json'))) + @([byte]10))
        $otherPlan = ConvertFrom-VLiteS8Json ([IO.File]::ReadAllText((Join-Path $pristine 'manifest.json')))
        $otherPlan.planSha256 = 'e' * 64
        foreach ($case in @(
            @('a baseline listed but not the one given now', { Set-LocalExport $local 'baseline.json' ([byte[]](@($baselineBytes) + @([byte]32))) -Listed }, 'its baseline.json is not the one given now'),
            @('a ledger that is not a prefix', { Set-LocalExport $local 'ledger.jsonl' $changedLedger -Listed }, 'its ledger is not a prefix of the ledger'),
            @('another plan''s manifest', { [IO.File]::WriteAllBytes((Join-Path $local 'manifest.json'), $utf8.GetBytes((ConvertTo-VLiteS8Canonical $otherPlan))) }, 'another phase, run or plan'),
            @('an extra file', { [IO.File]::WriteAllBytes((Join-Path $local 'extra.txt'), [byte[]]@(1)) }, 'not exactly baseline.json, ledger.jsonl, manifest.json'),
            @('an unlisted change', { Set-LocalExport $local 'baseline.json' ([byte[]](@($baselineBytes) + @([byte]32))) }, 'baseline.json is not its listed bytes'),
            @('a manifest that is not canonical', { [IO.File]::WriteAllBytes((Join-Path $local 'manifest.json'), $loose) }, 'not the canonical bytes of a local export manifest')
        )) {
            Copy-Directory $pristine $local
            $null = & $case[1]
            Assert-Refused (Invoke-Cleanup $w) (Refusal 'local-export' $case[2]) "a local export with $($case[0])" 0
        }
        Copy-Directory $pristine $local
        $null = $w.Arm.Items.Remove($stray)
        $r = Invoke-Cleanup $w
        Assert-Done $r 'the cleanup after the foreign resource went'
        Assert ($r.cleanup.export.manifestSha256 -ceq $sha256) 'the rerun did not keep the first local export'
        Assert-Clean (Invoke-ImagePostflight $w) 'postflight after the foreign resource went'
    }

    Case 'the local export''s rename is tried again while something holds its files, and only then' {
        # A refused rename as .NET raises one: a Move whose target's parent is missing (an IOException, wrapped as
        # PowerShell wraps any failed method call), as a scanner holding a file just written refuses one on Windows.
        $root = Join-Path $scratch 'rename'
        $absent = Join-Path $root 'absent\target'
        $from = Join-Path $root 'from'
        $to = Join-Path $root 'to'
        $null = [IO.Directory]::CreateDirectory($from)
        [IO.File]::WriteAllBytes((Join-Path $from 'f'), [byte[]]@(1))
        $count = @{ n = 0 }
        $twice = { param($From, $To) $count.n++; if ($count.n -le 2) { [IO.Directory]::Move($From, $absent) } else { [IO.Directory]::Move($From, $To) } }.GetNewClosure()
        Move-VLiteS8LocalExport $from $to $twice 3 0
        Assert ($count.n -eq 3 -and [IO.Directory]::Exists($to) -and -not [IO.Directory]::Exists($from)) "a rename refused twice was not tried a third time: $($count.n)"
        foreach ($case in @(
            @('refused every time', { param($From, $To) $count.n++; [IO.Directory]::Move($From, $absent) }.GetNewClosure(), 3),
            @('failing for another reason', { param($From, $To) $count.n++; $null = [int]::Parse('x') }.GetNewClosure(), 1)
        )) {
            $count.n = 0
            $threw = $false
            try { Move-VLiteS8LocalExport $to $from $case[1] 3 0 } catch { $threw = $true }
            Assert ($threw -and $count.n -eq $case[2] -and [IO.Directory]::Exists($to) -and -not [IO.Directory]::Exists($from)) "a rename $($case[0]) was tried $($count.n) times, not $($case[2]), or did not stop cleanup"
        }
        $w = New-PhaseOne 'p1-rename'
        $count.n = 0
        $saved = @($script:VLiteS8CleanupRename, $script:VLiteS8CleanupRenamePauseMs)
        $script:VLiteS8CleanupRename = { param($From, $To) $count.n++; if ($count.n -le 1) { [IO.Directory]::Move($From, $absent) } else { [IO.Directory]::Move($From, $To) } }.GetNewClosure()
        $script:VLiteS8CleanupRenamePauseMs = 0
        try { $r = Invoke-Cleanup $w } finally { $script:VLiteS8CleanupRename, $script:VLiteS8CleanupRenamePauseMs = $saved }
        Assert-Done $r 'cleanup whose local export''s rename was refused once'
        Assert ($count.n -eq 2) "cleanup's local export was renamed in $($count.n) tries, not 2"
        Assert-Tree (Join-Path $w.Dir 's8-local-export-image') 'baseline.json,ledger.jsonl,manifest.json' 'the local export after a refused rename'
        $left = @(Get-ChildItem -LiteralPath $w.Dir -Force -Directory | Where-Object { $_.Name.StartsWith('s8-local-export-image.partial-', [StringComparison]::Ordinal) })
        Assert ($left.Count -eq 0) 'a partial local export was left after its rename went through'
    }

    Case 'phase 2: the exporter''s export is required once the run actor''s grant read back, and checked as a whole' {
        $w = New-PhaseTwo 'p2-export'
        Assert ($null -eq $w.Stopped -and $w.Ledger.Count -eq 21 -and @($w.Ledger | Where-Object { $_.result -cne 'Confirmed' }).Count -eq 0) "phase 2 did not provision its 21 records: $($w.Stopped)"
        Assert-Refused (Invoke-Cleanup $w) (Refusal 'export-missing' 'the run actor''s evidence grant read back, so s8-evidence may hold evidence: export it into the evidence folder first (Export-VLiteS8Evidence) and pass its result as -Export') 'phase 2 without an export' 0
        Assert-Refused (Invoke-Cleanup $w @{ ReceiptPath = (Join-Path $w.Dir 'receipt.json') }) (Refusal 'receipt' 'phase 2 reads its receipt from its inputs') 'phase 2 with a receipt' 0
        Assert (-not (Test-Path -LiteralPath (Join-Path $w.Dir 's8-local-export-run'))) 'phase 2 wrote a local export while its evidence container may hold evidence'
        $out = Join-Path $w.Dir 'export-1'
        $root = Join-Path $out 's8-evidence-export'
        $content = [string]$blobNames[2]
        foreach ($case in @(
            @('a partial export', $null, { Remove-Item -LiteralPath (Join-Path $root 'manifest.json') }, 'no manifest.json: a partial export is never export evidence'),
            @('a manifest that is not canonical', $null, { [IO.File]::AppendAllText((Join-Path $root 'manifest.json'), "`n") }, 'not the canonical bytes of the exporter''s manifest'),
            @('another schema', { param($m) $m.schema = 'vlite.s8-evidence-export/2' }, $null, 'not vlite.s8-evidence-export/1'),
            @('an extra field', { param($m) $m.exporter = 'other' }, $null, 'not vlite.s8-evidence-export/1'),
            @('another run''s account', { param($m) $m.account = 'vhas8aaaaaaaaaaaa' }, $null, 'another evidence target''s account'),
            @('an entry''s extra field', { param($m) $m.blobs[0].extra = 'x' }, $null, 'a blob entry is not the exporter''s'),
            @('a name outside the grammar', { param($m) $m.blobs[0].name = 's8/a:b' }, $null, 'blob name s8/a:b'),
            @('names out of order', { param($m) $first = $m.blobs[0]; $m.blobs[0] = $m.blobs[1]; $m.blobs[1] = $first }, $null, 'blob names are not in ordinal order, each once'),
            @('another class', { param($m) (Get-Entry $m 's8/logs/seed.txt').class = 'fixed' }, $null, 'blob s8/logs/seed.txt is not class fixed'),
            @('a content object not named by its hash', { param($m) (Get-Entry $m $content).sha256 = '0' * 64 }, $null, "content object $content is not its own hash"),
            @('a missing blob', $null, { Remove-Item -LiteralPath (Join-Path $root 'blobs\s8\logs\seed.txt') }, 'blob s8/logs/seed.txt is missing'),
            @('changed bytes', $null, { [IO.File]::WriteAllBytes((Join-Path $root 'blobs\s8\requests\v1\xfer\0.json'), $utf8.GetBytes('{"request":1}')) }, 'blob s8/requests/v1/xfer/0.json is not its listed bytes'),
            @('an unlisted file', $null, { [IO.File]::WriteAllBytes((Join-Path $root 'blobs\s8\extra.txt'), [byte[]]@(1)) }, 'an unlisted file blobs/s8/extra.txt'),
            @('counts that do not match its blobs', { param($m) $m.counts.bytes = $m.counts.bytes + 1 }, $null, 'its counts do not match its blobs')
        )) {
            if (Test-Path -LiteralPath $out) { Remove-Item -LiteralPath $out -Recurse -Force }
            $result = Write-ExporterExport $out $w.Plan $case[1]
            if ($null -ne $case[2]) { $null = & $case[2] }
            Assert-Refused (Invoke-Cleanup $w @{ Export = $result }) (Refusal 'export-manifest' $case[3]) "an export with $($case[0])" 0
        }
        Remove-Item -LiteralPath $out -Recurse -Force
        $export = Write-ExporterExport $out $w.Plan $null
        $elsewhere = Write-ExporterExport (Join-Path $scratch 'p2-export-elsewhere') $w.Plan $null
        $sibling = Write-ExporterExport ($w.Dir + 'x') $w.Plan $null
        $target = Join-Path $scratch 'p2-export-linked'
        $linked = Write-ExporterExport $target $w.Plan $null
        $junction = Join-Path $w.Dir 'export-j'
        $null = New-Item -ItemType Junction -Path $junction -Target $target
        $throughLink = Copy-Map $linked
        $throughLink.manifestPath = Join-Path $junction 's8-evidence-export\manifest.json'
        $extraKey = Copy-Map $export
        $extraKey.exporter = 'other'
        $noClasses = Copy-Map $export
        $noClasses.Remove('classes')
        $noPath = Copy-Map $export
        $noPath.manifestPath = $null
        $otherFile = Copy-Map $export
        $otherFile.manifestPath = Join-Path $root 'manifest.txt'
        $otherDirectory = Copy-Map $export
        $otherDirectory.manifestPath = Join-Path $out 'manifest.json'
        $otherHash = Copy-Map $export
        $otherHash.manifestSha256 = 'f' * 64
        $otherCounts = Copy-Map $export
        $otherCounts.blobs = $export.blobs + 1
        # R2a's call: the exporter's result and the folder it had the exporter write into, by its name under the
        # evidence folder or its path.
        $named = Copy-Map $export
        $named.folder = 'export-1'
        $rooted = Copy-Map $export
        $rooted.folder = $out
        $otherFolder = Copy-Map $export
        $otherFolder.folder = 'export-2'
        $noFolder = Copy-Map $export
        $noFolder.folder = $null
        $notResult = 'not the exporter''s result: exactly manifestPath, manifestSha256, blobs, bytes and classes, and optionally folder'
        $notManifest = 'its manifestPath is not an export''s s8-evidence-export\manifest.json'
        $outside = 'its export is outside the run''s evidence folder'
        $notFolder = 'its folder is not the one its export is in'
        foreach ($case in @(@('a string', 'x', $notResult), @('an extra field', $extraKey, $notResult), @('no classes', $noClasses, $notResult),
            @('no manifestPath', $noPath, $notResult), @('another file', $otherFile, $notManifest), @('another directory', $otherDirectory, $notManifest),
            @('an export elsewhere', $elsewhere, $outside), @('an export in a folder named like the evidence folder', $sibling, $outside),
            @('an export through a link', $throughLink, 'a link on its path'), @('another hash', $otherHash, 'its manifestSha256 is not its manifest''s'),
            @('other counts', $otherCounts, 'its counts are not its manifest''s'), @('another folder', $otherFolder, $notFolder),
            @('a null folder', $noFolder, $notFolder))) {
            Assert-Refused (Invoke-Cleanup $w @{ Export = $case[1] }) (Refusal 'export-result' $case[2]) "an exporter's result with $($case[0])" 0
        }
        [IO.Directory]::Delete($junction)
        $from = $w.Arm.Requests.Count
        $r = Invoke-Cleanup $w @{ Export = $named; Clock = (New-Clock 5400) }
        Assert-Done $r 'phase 2 cleanup over the exporter''s export'
        $expected = [ordered]@{ kind = 'exporter'; manifestPath = $export.manifestPath; manifestSha256 = $export.manifestSha256 }
        Assert ((ConvertTo-VLiteS8Canonical $r.cleanup.export) -ceq (ConvertTo-VLiteS8Canonical $expected) -and $r.cleanup.preconditions.evidenceManifestSha256 -ceq $export.manifestSha256) "phase 2's export is not the exporter's manifest: $(ConvertTo-VLiteS8Canonical $r.cleanup.export)"
        Assert ($r.cleanup.phase -ceq 'run' -and $r.cleanup.records -eq 21 -and
            (ConvertTo-VLiteS8Canonical $r.cleanup.resolved) -ceq '{"attestedAbsent":[],"confirmed":0,"settledAbsent":0}') "phase 2's cleanup record: $(ConvertTo-Json $r.cleanup -Depth 5 -Compress)"
        $deleted = Get-Deleted $w.Arm $from
        $grants = @($deleted | Select-Object -First 12 | Where-Object { $_.Contains('/providers/Microsoft.Authorization/roleAssignments/') })
        Assert ((@($r.cleanup.removed) -join ',') -ceq ($deleted -join ',') -and $deleted.Count -eq 21 -and $grants.Count -eq 12 -and $deleted[20] -ceq $ids.account) "phase 2 removed $(@($r.cleanup.removed) -join ','), deleting $($deleted -join ',')"
        Assert ($r.cleanup.allowanceSeconds -eq 5400 -and $r.cleanup.elapsedSeconds -eq 5400 -and $r.cleanup.withinAllowance -eq $true) 'phase 2''s allowance is not its plan''s limits.cleanupSeconds, inclusive'
        $left = @(foreach ($entry in @($w.Plan.resources) + @($w.Plan.grants)) { if ($w.Arm.Items.ContainsKey($entry.id)) { $entry.id } })
        Assert ($left.Count -eq 0) "phase 2's cleanup left $($left -join ', ')"
        Assert-Clean (Invoke-RunPostflight $w) 'phase 2''s postflight'
        $again = Invoke-Cleanup $w @{ Export = $rooted; Clock = (New-Clock 5401) }
        Assert-Done $again 'a rerun of phase 2''s cleanup'
        # The inventory, then each of the 21 records, all Absent, read again.
        Assert ($again.azureCalls -eq 22 -and @($again.cleanup.removed).Count -eq 0 -and $again.cleanup.withinAllowance -eq $false) "a rerun made $($again.azureCalls) calls, not 22, or past the allowance is not recorded as past it"
    }

    Case 'phase 2: an export in the evidence folder itself, under a decimal allowance' {
        $w = New-PhaseTwo 'p2-decimal' -CleanupSeconds ([decimal]5400.5)
        $export = Write-ExporterExport $w.Dir $w.Plan $null
        $r = Invoke-Cleanup $w @{ Export = $export; Clock = (New-Clock 5400.75) }
        Assert-Done $r 'cleanup over an export in the evidence folder itself'
        Assert ($r.cleanup.export.kind -ceq 'exporter' -and $r.cleanup.export.manifestSha256 -ceq $export.manifestSha256) 'the export is not the one in the evidence folder'
        # New-VLiteS8Plan admits a decimal limit; 5400.75 s is past 5400.5 s, though its whole seconds are not.
        Assert ($r.cleanup.allowanceSeconds -eq 5400.5 -and $r.cleanup.elapsedSeconds -eq 5400 -and $r.cleanup.withinAllowance -eq $false) "a decimal allowance is not the plan's, compared with the exact time: $(ConvertTo-Json $r.cleanup -Depth 5 -Compress)"
    }

    Case 'phase 2: an accepted create whose operation failed or went unanswered: absent waits for the operator, present is deleted' {
        # The operation's outcome proves nothing about the create: reconciliation reports Failed for a failed operation
        # and for any 4xx poll but 408 and 429. So an absent one settles only on -AttestAbsent; a present one is judged by
        # its readback and deleted.
        foreach ($variant in @(
            @('failed', { param($Arm, $Inner) New-FailedCreateSender $Arm $Inner $false }, 'ARM operation Failed; refusing', $false),
            @('poll-404', { param($Arm, $Inner) New-LostOperationSender $Arm $Inner 404 }, 'ARM operation poll failed: HTTP 404 OperationNotFound', $false),
            @('poll-403', { param($Arm, $Inner) New-LostOperationSender $Arm $Inner 403 }, 'ARM operation poll failed: HTTP 403 AuthorizationFailed', $false),
            @('failed-present', { param($Arm, $Inner) New-FailedCreateSender $Arm $Inner $true }, 'ARM operation Failed; refusing', $true)
        )) {
            $name = $variant[0]
            $present = $variant[3]
            $w = New-PhaseTwo "p2-$name" -Send $variant[1]
            $record = @($w.Ledger | Where-Object { $_.resourceId -ceq $ids.account })[0]
            $op = $record.operationId
            Assert ($w.Stopped -cmatch [regex]::Escape($variant[2]) -and $record.result -ceq 'Unknown' -and $null -ne $record.operationUrl) "the account's create is not Unknown with its operation ($name): $($w.Stopped)"
            Assert ($w.Arm.Items.ContainsKey($ids.account) -eq $present) "the account is not $(if ($present) { 'left Failed' } else { 'gone' }) ($name)"
            if ($present) {
                $r = Invoke-Cleanup $w
                Assert-Done $r "cleanup of a failed create left present ($name)"
                $resolved = '{"attestedAbsent":[],"confirmed":1,"settledAbsent":0}'
            } else {
                Assert-Refused (Invoke-Cleanup $w) (Refusal 'unresolved' "$op is Unknown and reads absent, but nothing shows its create never took effect: a bare 404 cannot exclude a delayed create. Once ARM's activity log shows no create of it took effect, rerun with -AttestAbsent $op") "cleanup of an absent create whose operation proves nothing ($name)" 1
                # Read-VLiteS8Ledger returns its list whole; the parentheses enumerate it.
                $after = @((Read-VLiteS8Ledger $w.LedgerPath $w.Plan) | Where-Object { $_.operationId -ceq $op })
                Assert ($after.Count -eq 1 -and $after[0].result -ceq 'Unknown') "a refused cleanup settled the account ($name): $(@($after | ForEach-Object { $_.result }) -join ',')"
                $r = Invoke-Cleanup $w @{ AttestAbsent = @($op) }
                Assert-Done $r "cleanup with the operator's attestation ($name)"
                $resolved = "{`"attestedAbsent`":[`"$op`"],`"confirmed`":0,`"settledAbsent`":0}"
            }
            Assert ((ConvertTo-VLiteS8Canonical $r.cleanup.resolved) -ceq $resolved -and $r.cleanup.export.kind -ceq 'local' -and -not $w.Arm.Items.ContainsKey($ids.account)) "the account ($name) was not settled: $(ConvertTo-VLiteS8Canonical $r.cleanup.resolved)"
            Assert ((@($r.cleanup.removed) -ccontains $ids.account) -eq $present) "the account is $(if ($present) { 'not' } else { '' }) among the removed ($name)"
            Assert-Clean (Invoke-RunPostflight $w) "postflight after the account's create ($name)"
        }
    }

    Case 'phase 2: a foreign run actor grant refuses before any Azure call and is left alone' {
        $w = New-PhaseTwo 'p2-foreign' -Before {
            param($World)
            $grant = $World.RunGrant
            $World.Arm.Hooks.Add(@{ method = 'PUT'; path = "$($grant.id)*"; times = 1; action = {
                param($Arm) Add-VLiteS8FakeArmItem $Arm $grant.id 'Microsoft.Authorization/roleAssignments' @{ name = $grant.name; tags = @{}
                    properties = @{ scope = $grant.scope; principalId = '77777777-7777-4777-8777-777777777777'; roleDefinitionId = $grant.roleDefinitionId } } }.GetNewClosure() })
        }
        $op = Get-Operation $w $w.RunGrant.id
        Assert ($w.Stopped -cmatch 'HTTP 412' -and @($w.Ledger | Where-Object { $_.operationId -ceq $op })[0].ownershipProof -ceq 'foreign') "the run actor's grant is not foreign: $($w.Stopped)"
        Assert ((Test-VLiteS8EvidenceExportRequired -Plan $w.Plan -Ledger $w.LedgerPath -EvidenceDirectory $w.Dir) -eq $false) 'a foreign run actor grant requires the exporter''s export'
        $from = $w.Arm.Requests.Count
        Assert-Refused (Invoke-Cleanup $w) (Refusal 'foreign' "${op}: a foreign or conflicting operation is never adopted or deleted; reconcile it by hand") 'cleanup beside a foreign grant' 0
        Assert ((Get-WritesSince $w.Arm $from) -eq 0 -and $w.Arm.Items.ContainsKey($w.RunGrant.id)) 'the foreign grant was touched'
        Assert ((Test-Path -LiteralPath (Join-Path $w.Dir 's8-local-export-run')) -and -not (Test-Path -LiteralPath (Join-Path $w.Dir 's8-evidence-export'))) 'a foreign grant, never read back as the run''s, did not leave the local export'
    }

    Case 'phase 2: a cleanup tried under phase 1''s files first, then phase 2''s with an attested absence' {
        $w = New-PhaseTwo 'p2-attest' -Before {
            param($World)
            $World.Arm.Faults.Add(@{ method = 'PUT'; path = "$($World.RunGrant.id)*"; status = 500; body = '{"error":{"code":"InternalServerError","message":"fake"}}'; times = 1 })
        }
        $op = Get-Operation $w $w.RunGrant.id
        Assert ($w.Stopped -cmatch 'is Unknown; no retry: CreateExact failed: HTTP 500' -and -not $w.Arm.Items.ContainsKey($w.RunGrant.id)) "the run actor's grant is not an absent Unknown create: $($w.Stopped)"
        $from = $w.Arm.Requests.Count
        $wrong = Invoke-Cleanup $w @{ Plan = $phase1Plan; Transport = (New-Transport $phase1Plan $w.Arm.Send); LedgerPath = $w.ImageLedgerPath }
        Assert-Refused $wrong 'foreign cleanup resource left untouched' 'phase 1''s cleanup after phase 2 started'
        Assert ((Get-WritesSince $w.Arm $from) -eq 0 -and (Test-Path -LiteralPath (Join-Path $w.Dir 's8-local-export-image'))) 'phase 1''s cleanup after phase 2 started wrote to ARM or exported nothing'
        $unasked = Write-ExporterExport (Join-Path $w.Dir 'export-1') $w.Plan $null
        Assert-Refused (Invoke-Cleanup $w @{ Export = $unasked }) (Refusal 'export-unexpected' 'nothing could have written s8-evidence, so the local export stands for it: -Export is passed only when Test-VLiteS8EvidenceExportRequired holds') 'phase 2 with an export it does not take' 0
        Assert-Refused (Invoke-Cleanup $w) (Refusal 'unresolved' "$op is Unknown and reads absent, but nothing shows its create never took effect: a bare 404 cannot exclude a delayed create. Once ARM's activity log shows no create of it took effect, rerun with -AttestAbsent $op") 'phase 2''s cleanup of an absent Unknown grant' 1
        $sha256 = Get-LocalExportSha256 $w 'run'
        $r = Invoke-Cleanup $w @{ AttestAbsent = @($op) }
        Assert-Done $r 'phase 2''s cleanup with the operator''s attestation'
        Assert ($r.cleanup.export.kind -ceq 'local' -and $r.cleanup.export.manifestSha256 -ceq $sha256 -and
            (ConvertTo-VLiteS8Canonical $r.cleanup.resolved) -ceq "{`"attestedAbsent`":[`"$op`"],`"confirmed`":0,`"settledAbsent`":0}") "phase 2's attested cleanup: $(ConvertTo-Json $r.cleanup -Depth 5 -Compress)"
        Assert (@($r.cleanup.removed).Count -eq 20 -and -not (@($r.cleanup.removed) -ccontains $w.RunGrant.id)) "phase 2's attested cleanup removed $(@($r.cleanup.removed).Count): the attested grant is no delete"
        Assert-Tree (Join-Path $w.Dir 's8-local-export-run') 'baseline.json,ledger.jsonl,manifest.json' 'phase 2''s local export'
        Assert-Clean (Invoke-RunPostflight $w) 'phase 2''s postflight after an attested absence'
    }

    Case 'Test-VLiteS8EvidenceExportRequired, and the local export that decides every rerun' {
        $two = New-PhaseTwo 'p2-required'
        $records = Read-VLiteS8Ledger $two.LedgerPath $two.Plan
        Assert ((Test-VLiteS8EvidenceExportRequired -Plan $two.Plan -Ledger $two.LedgerPath -EvidenceDirectory $two.Dir) -eq $true -and
            (Test-VLiteS8EvidenceExportRequired -Plan $two.Plan -Ledger $records -EvidenceDirectory $two.Dir) -eq $true) 'a proved run actor grant does not require the exporter''s export, by path and by records'
        $ungranted = Copy-Map $two.Plan
        $ungranted.grants = @($two.Plan.grants | Where-Object { $_.assigneeRole -cne 'run' })
        foreach ($case in @(
            @(@{ Plan = $ungranted; Ledger = $records; EvidenceDirectory = $two.Dir }, (Refusal 'plan' 'phase 2''s plan has no single run actor grant')),
            @(@{ Plan = $two.Plan; Ledger = $records; EvidenceDirectory = '' }, (Refusal 'evidence-directory' 'missing')),
            # Without the evidence folder, which holds the local export that decides every rerun, the rule is not asked.
            @(@{ Plan = $two.Plan; Ledger = $records }, (Refusal 'evidence-directory' 'missing')),
            @(@{ Plan = 'plan'; Ledger = $records; EvidenceDirectory = $two.Dir }, (Refusal 'plan' 'not a plan'))
        )) {
            $parameters = $case[0]
            $got = $null
            try { $null = Test-VLiteS8EvidenceExportRequired @parameters } catch { $got = $_.Exception.Message }
            Assert ([string]::Equals($got, $case[1], [StringComparison]::Ordinal)) "the export rule with $(@($parameters.Keys) -join ','): expected '$($case[1])', got '$got'"
        }
        # The run actor's create applied but its answer lost: Unknown, so phase 2 never wrote evidence, and present.
        $w = New-PhaseTwo 'p2-decided' -Before {
            param($World)
            $World.Arm.Faults.Add(@{ method = 'PUT'; path = "$($World.RunGrant.id)*"; status = 500; body = '{"error":{"code":"InternalServerError","message":"fake"}}'; times = 1; apply = $true })
        }
        $op = Get-Operation $w $w.RunGrant.id
        Assert ($w.Stopped -cmatch 'is Unknown; no retry: CreateExact failed: HTTP 500' -and $w.Arm.Items.ContainsKey($w.RunGrant.id)) "the run actor's grant is not a present Unknown create: $($w.Stopped)"
        Assert ((Test-VLiteS8EvidenceExportRequired -Plan $w.Plan -Ledger $w.LedgerPath -EvidenceDirectory $w.Dir) -eq $false) 'an Unknown run actor grant requires the exporter''s export'
        $stray = "$($script:VLiteS8Root)/providers/Microsoft.Storage/storageAccounts/vliteforeign2"
        Add-VLiteS8FakeArmItem $w.Arm $stray 'Microsoft.Storage/storageAccounts' @{ name = 'vliteforeign2'; location = 'westus2'; tags = @{}; properties = @{} }
        Assert-Refused (Invoke-Cleanup $w) 'foreign cleanup resource left untouched' 'cleanup beside a foreign resource, after resolving the grant'
        $grant = @((Read-VLiteS8Ledger $w.LedgerPath $w.Plan) | Where-Object { $_.operationId -ceq $op })
        Assert ($grant.Count -eq 1 -and $grant[0].result -ceq 'Confirmed' -and $grant[0].ownershipProof -ceq 'systemData') "the run actor's grant did not resolve proved: $(@($grant | ForEach-Object { "$($_.result) $($_.ownershipProof)" }) -join ',')"
        $fresh = Join-Path $scratch 'p2-decided-fresh'
        $null = [IO.Directory]::CreateDirectory($fresh)
        Assert ((Test-VLiteS8EvidenceExportRequired -Plan $w.Plan -Ledger $w.LedgerPath -EvidenceDirectory $fresh) -eq $true -and
            (Test-VLiteS8EvidenceExportRequired -Plan $w.Plan -Ledger $w.LedgerPath -EvidenceDirectory $w.Dir) -eq $false) 'the local export did not decide the rerun, now that the ledger shows the grant proved'
        $sha256 = Get-LocalExportSha256 $w 'run'
        $null = $w.Arm.Items.Remove($stray)
        $r = Invoke-Cleanup $w
        Assert-Done $r 'the rerun after the foreign resource went'
        Assert ($r.cleanup.export.kind -ceq 'local' -and $r.cleanup.export.manifestSha256 -ceq $sha256 -and @($r.cleanup.removed) -ccontains $w.RunGrant.id) 'the rerun did not keep the first local export and remove the grant'
        Assert-Clean (Invoke-RunPostflight $w) 'phase 2''s postflight after the decided rerun'
    }

    Case 'phase 2: jobs a stop left mid-step, N5''s control job and a request step''s, go after the grants and before the identities' {
        $w = New-PhaseTwo 'p2-jobs'
        # N5's control step job, which its step creates, starts and deletes, as the seed's and the binding's do.
        $driver = @($w.Plan.resources | Where-Object { $_.type -ceq 'Microsoft.App/jobs' -and [string]::Equals([string]$_.step, 'control', [StringComparison]::Ordinal) })[0]
        Assert ($null -ne $driver -and $driver.name -ceq "vha-s8-$runId-drv-control") "the plan has no control step job: $($driver.name)"
        $request = @($w.Plan.resources | Where-Object { $_.type -ceq 'Microsoft.App/jobs' -and $null -ne $_.requestStep })[0]
        $started = Add-LeftJob $w $driver 'Confirmed'
        $lost = Add-LeftJob $w $request 'Unknown'
        $records = Read-VLiteS8Ledger $w.LedgerPath $w.Plan
        $running = @($records | Where-Object { $_.operationId -ceq $started })[0]
        Assert ($records.Count -eq 23 -and $running.executionStatus -ceq 'Running' -and @($records | Where-Object { $_.operationId -ceq $lost })[0].result -ceq 'Unknown') 'the left jobs are not in the ledger as a stop leaves them'
        $export = Write-ExporterExport (Join-Path $w.Dir 'export-1') $w.Plan $null
        $from = $w.Arm.Requests.Count
        $r = Invoke-Cleanup $w @{ Export = $export }
        Assert-Done $r 'cleanup of the jobs a stop left'
        $deleted = Get-Deleted $w.Arm $from
        Assert ((@($r.cleanup.removed) -join ',') -ceq ($deleted -join ',') -and $deleted.Count -eq 23 -and $deleted[12] -ceq $driver.id -and $deleted[13] -ceq $request.id -and
            $deleted[14].Contains('/userAssignedIdentities/')) "the jobs were not deleted after the 12 grants and before the identities: $($deleted -join ',')"
        Assert ((ConvertTo-VLiteS8Canonical $r.cleanup.resolved) -ceq '{"attestedAbsent":[],"confirmed":1,"settledAbsent":0}' -and
            -not $w.Arm.Items.ContainsKey($driver.id) -and -not $w.Arm.Items.ContainsKey($request.id)) "the left jobs were not settled and deleted: $(ConvertTo-VLiteS8Canonical $r.cleanup.resolved)"
        Assert-Clean (Invoke-RunPostflight $w) 'phase 2''s postflight after the left jobs'
    }
} finally {
    if ([IO.Directory]::Exists($scratch)) { [IO.Directory]::Delete($scratch, $true) }
}
if ($script:Failed.Count -gt 0) { throw "s8-cleanup: $($script:Failed.Count) of $script:Cases cases failed: $($script:Failed -join '; ')" }
Exit-VLiteS8AzGuard $azGuard
Write-Output "s8-cleanup: $script:Cases cases, $script:Checks checks passed"
