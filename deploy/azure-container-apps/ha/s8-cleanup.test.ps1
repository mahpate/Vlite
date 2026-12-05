#Requires -Version 5.1
# DD-009 S8 cleanup and phase 1's postflight (s8-cleanup.ps1; the coordinator's rehearsal rulings 5, 12 and 13), offline
# over the fake ARM: phase 1's and phase 2's ledgers; creates left Planned, Dispatched and Unknown, present, absent and
# foreign; a create accepted and then Failed; an interrupted delete; the export rule, the exporter's manifest and the
# local export; each attestation; a foreign unledgered resource; and the postflight counts. Phase 2's plan is a stand-in
# with New-VLiteS8Plan's shape, built from QDW's own resource and grant tables, since New-VLiteS8Plan needs the full
# s8-inputs fixture of qualify-disposable-writer.test.ps1; any other s8-inputs reach the real New-VLiteS8Plan. Every case
# stands alone. -Mutation <name> runs the suite against one mutant, stopping at the first failed case; -Mutants runs every
# mutant in its own process.
param([string]$Mutation = '', [switch]$Mutants)
$ErrorActionPreference = 'Stop'
$modulePath = Join-Path $PSScriptRoot 's8-cleanup.ps1'
# name -> exact text, found once in the module, and its replacement.
$mutantTable = [ordered]@{
    control = @("DD-009 S8 cleanup and phase 1's postflight (the coordinator's", "DD-009 S8 cleanup and phase 1's postflight (comment-only control; the coordinator's")
    imageFields = @('if (-not [string]::Equals((Get-VLiteS8SortedKeys $Inputs), ($fields -join '',''), [StringComparison]::Ordinal) -or', 'if ($false -or')
    attestation = @('if ($missing.Count) { Stop-VLiteS8Cleanup ''attestation''', 'if ($false) { Stop-VLiteS8Cleanup ''attestation''')
    transportBoth = @('if ($null -ne $Transport -and $null -ne $Send) { Stop-VLiteS8Cleanup ''transport'' ''both -Transport and -Send'' }', '')
    planGrants = @('$owned = [string[]]@(foreach ($entry in @($Plan.resources) + @($Plan.grants)) { $entry.id })', '$owned = [string[]]@(foreach ($entry in @($Plan.resources)) { $entry.id })')
    directoryInside = @('Stop-VLiteS8Cleanup ''evidence-directory'' ''inside the checkout''', '$null = $lower')
    writable = @('if ([string]::Equals([string]$intent.resourceId, $grants[0].id, [StringComparison]::Ordinal) -and', 'if ($false -and')
    writableProof = @('([string]::Equals($proof, ''systemData'', [StringComparison]::Ordinal) -or [string]::Equals($proof, ''markers-only'', [StringComparison]::Ordinal))) {', '($null -ne $intent.ownershipProof)) {')
    exportMissing = @('if ($null -eq $Export) {', 'if ($false) {')
    exporterWroteNothing = @('if (-not (Test-Path -LiteralPath $exporter)) { Stop-VLiteS8Cleanup ''export-missing'' ''the exporter wrote no export'' }', '')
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
    partial = @('if (-not [IO.File]::Exists($manifestPath)) { Stop-VLiteS8Cleanup ''export-manifest'' ''no manifest.json: a partial export is never export evidence'' }', '')
    localName = @('return "s8-local-export-$Phase"', 'return ''s8-local-export''')
    localTree = @('Stop-VLiteS8Cleanup ''local-export'' "not exactly $($names -join '', '')"', '$null = $names')
    localBinding = @('-not [string]::Equals([string]$manifest[''planSha256''], $Plan.planSha256, [StringComparison]::Ordinal) -or', '')
    localListed = @('Stop-VLiteS8Cleanup ''local-export'' "$($file.name) is not its listed bytes"', '$null = $file')
    localPrefix = @('if (-not (Test-VLiteS8EvidenceSameBytes $bytes $head)) { Stop-VLiteS8Cleanup ''local-export'' ''its ledger is not a prefix of the ledger'' }', '')
    localGiven = @('} elseif (-not (Test-VLiteS8EvidenceSameBytes $bytes $file.bytes)) {', '} elseif ($false) {')
    renameWired = @('Move-VLiteS8LocalExport $partial $final', '[IO.Directory]::Move($partial, $final)')
    renameRetry = @('-or $try -ge [decimal]$Tries) { throw }', '-or $true) { throw }')
    renameBound = @('-or $try -ge [decimal]$Tries) { throw }', '-or $try -ge 1000) { throw }')
    renameKinds = @('($cause -isnot [UnauthorizedAccessException] -and $cause -isnot [IO.IOException]) -or ', '')
    renameUnwrap = @('if ($cause -is [Management.Automation.MethodInvocationException] -and $null -ne $cause.InnerException) { $cause = $cause.InnerException }', '')
    renameTries = @('$script:VLiteS8CleanupRenameTries = 50', '$script:VLiteS8CleanupRenameTries = 1')
    receiptPhase = @('Stop-VLiteS8Cleanup ''receipt'' ''phase 2 reads its receipt from its inputs''', '$null = $derived')
    receiptFields = @('Stop-VLiteS8Cleanup ''receipt'' "its $($check[0]) is not this run''s"', '$null = $check')
    receiptRegistry = @('Stop-VLiteS8Cleanup ''receipt'' ''it binds another registry create''', '$null = $registry')
    foreign = @('if ([string]::Equals([string]$intent.ownershipProof, ''foreign'', [StringComparison]::Ordinal)) {', 'if ($false) {')
    planned = @('$never = [string]::Equals($result, ''Planned'', [StringComparison]::Ordinal)', '$never = $false')
    failed = @('$failed = $null -ne $intent.operationUrl -and [string]::Equals([string]$observed.operationOutcome, ''Failed'', [StringComparison]::Ordinal)', '$failed = $false')
    unresolved = @('if (-not ($never -or $failed -or $vouched)) {', 'if ($false) {')
    vouched = @('$vouched = $null -ne $Attested -and $Attested.Contains([string]$intent.operationId)', '$vouched = $false')
    attestNames = @('if ([string]::IsNullOrEmpty($operation) -or -not $open.Contains($operation) -or -not $named.Add($operation)) {', '$null = $named.Add($operation); if ($false) {')
    settleWrite = @('Update-VLiteS8LedgerOperation $intent $changes $Persist', 'foreach ($key in @($changes.Keys)) { $intent[$key] = $changes[$key] }')
    waitedRead = @('$null = Resolve-VLiteS8Operation $Plan $intent (New-VLiteS8WaitedReadTransport $Transport $intent.resourceId) $Persist -Settle', '$null = Resolve-VLiteS8Operation $Plan $intent $Transport $Persist -Settle')
    readsUnknown = @('Stop-VLiteS8Cleanup ''unresolved'' "$($intent.operationId) reads $($intent.result)"', '$null = $intent')
    allowancePlan = @('if ($Plan -is [Collections.IDictionary] -and $Plan[''limits''] -is [Collections.IDictionary]) { $value = $Plan[''limits''][''cleanupSeconds''] }', '')
    allowanceTypes = @('if (($value -is [int] -or $value -is [long] -or $value -is [decimal] -or $value -is [double]) -and', 'if (($value -is [int] -or $value -is [long]) -and')
    allowanceEdge = @('[double]$elapsed -le [double]$cleanup.allowanceSeconds', '[double]$elapsed -lt [double]$cleanup.allowanceSeconds')
    allowanceExact = @('[double]$elapsed -le [double]$cleanup.allowanceSeconds', '[double]$cleanup.elapsedSeconds -le [double]$cleanup.allowanceSeconds')
    postflightPhase = @('Stop-VLiteS8Cleanup ''inputs'' ''phase 1''''s postflight takes s8-image-inputs; phase 2''''s is -Mode Postflight''', '$null = $derived')
    postflightReceipt = @('if (-not [string]::IsNullOrEmpty($ReceiptPath)) { $null = Read-VLiteS8CleanupReceipt $ReceiptPath $plan $baselineBytes $ledger }', '')
    postflightCount = @('(New-VLiteS8ReadOnlyTransport $base $counter)', '$base')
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
    Assert ([string]::Equals([string]$Result.status, 'S8_CLEANUP_DONE', [StringComparison]::Ordinal) -and @($Result.reasons).Count -eq 0 -and
        [string]::Equals([string]$Result.qualification, 'INCOMPLETE', [StringComparison]::Ordinal)) "$What did not finish: $(@($Result.reasons) -join '; ')"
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
    $inputs = [ordered]@{ schema = 's8-inputs'; version = 8; runId = $runId; limits = [ordered]@{ cleanupSeconds = $CleanupSeconds }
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
    # The command line's cleanup, from the files alone, with a new transport.
    $parameters = @{ Inputs = $World.Inputs; InputRoot = $World.Dir; Transport = (New-Transport $World.Plan $World.Arm.Send)
        LedgerPath = $World.LedgerPath; BaselinePath = $World.BaselinePath; EvidenceDirectory = $World.Dir
        AttestProcessesStopped = $true; AttestHandlesClosed = $true; AttestPinsSettled = $true }
    if (-not [string]::IsNullOrEmpty($World.ReceiptPath)) { $parameters.ReceiptPath = $World.ReceiptPath }
    foreach ($key in @($With.Keys)) { $parameters[$key] = $With[$key] }
    return (Invoke-VLiteS8CleanupMode @parameters)
}
function Invoke-ImagePostflight($World, [hashtable]$With = @{}) {
    # Phase 1's postflight, which only reads, and counts each transport call it makes.
    $from = $World.Arm.Requests.Count
    $made = @{ calls = 0 }
    $inner = New-Transport $phase1Plan $World.Arm.Send
    $counted = { param([Collections.IDictionary]$Request) $made.calls++; & $inner $Request }.GetNewClosure()
    $parameters = @{ Inputs = $imageInputs; InputRoot = $World.Dir; Transport = $counted; LedgerPath = $World.ImageLedgerPath
        BaselinePath = $World.BaselinePath }
    if (-not [string]::IsNullOrEmpty($World.ReceiptPath)) { $parameters.ReceiptPath = $World.ReceiptPath }
    foreach ($key in @($With.Keys)) { $parameters[$key] = $With[$key] }
    $result = Invoke-VLiteS8ImagePostflightMode @parameters
    Assert ((Get-WritesSince $World.Arm $from) -eq 0) "phase 1's postflight wrote to ARM ($($World.Name))"
    if ([object]::ReferenceEquals($parameters.Transport, $counted)) {
        Assert ($result.azureCalls -eq $made.calls) "phase 1's postflight counted $($result.azureCalls) ARM calls, not $($made.calls) ($($World.Name))"
    }
    return $result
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

# The run's evidence, as the exporter at ef815667 lays it out: one blob of each of its classes.
$objectBytes = $utf8.GetBytes('{"object":"evidence"}')
$blobs = @{}
$blobs["s8/objects/$(Get-VLiteS8Sha256 $objectBytes)"] = @{ bytes = $objectBytes; type = 'application/octet-stream'; class = 'content' }
$blobs['s8/control/v1/state.json'] = @{ bytes = $utf8.GetBytes('{"generation":1}'); type = 'application/json'; class = 'fixed' }
$blobs['s8/requests/v1/xfer/0.json'] = @{ bytes = $utf8.GetBytes('{"request":0}'); type = 'application/json'; class = 'request' }
$blobs['s8/logs/seed.txt'] = @{ bytes = $utf8.GetBytes("seed`n"); type = 'text/plain'; class = 'other' }
$blobNames = [string[]]@($blobs.Keys)
[Array]::Sort($blobNames, [StringComparer]::Ordinal)
function Write-ExporterExport([string]$Directory, $Plan, [scriptblock]$Change) {
    # Export-VLiteS8Evidence's output at ef815667: <dir>\s8-evidence-export\blobs\<name>, then manifest.json, the
    # canonical vlite.s8-evidence-export/1 for the run's evidence target. Change edits the manifest before it is written.
    # Returns the manifest's SHA-256.
    $root = Join-Path $Directory 's8-evidence-export'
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
    [IO.File]::WriteAllBytes((Join-Path $root 'manifest.json'), $bytes)
    return (Get-VLiteS8Sha256 $bytes)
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
$crashBefore = { param($Writer) { param($Entry) if ([string]::Equals([string]$Entry.result, 'Dispatched', [StringComparison]::Ordinal)) { throw 'simulated crash before Dispatched was flushed' }; & $Writer $Entry }.GetNewClosure() }
$crashAfter = { param($Writer) { param($Entry) & $Writer $Entry; if ([string]::Equals([string]$Entry.result, 'Dispatched', [StringComparison]::Ordinal)) { throw 'simulated crash after Dispatched was flushed' } }.GetNewClosure() }
$applied = { param($Arm) $Arm.Faults.Add(@{ method = 'PUT'; path = "$($registryId)?*"; status = 500; body = '{"error":{"code":"InternalServerError","message":"fake"}}'; times = 1; apply = $true }) }

$scratch = Join-Path ([IO.Path]::GetTempPath()) ('vlite-s8-cleanup-' + [guid]::NewGuid().ToString('N'))
$null = [IO.Directory]::CreateDirectory($scratch)
try {
    Case 'phase 1: cleanup after the registry create, its postflight, and a rerun' {
        $w = New-PhaseOne 'p1-done'
        Assert ($null -eq $w.Stopped -and $w.Arm.Items.ContainsKey($registryId)) "phase 1 did not create the registry: $($w.Stopped)"
        $from = $w.Arm.Requests.Count
        $r = Invoke-Cleanup $w
        Assert-Done $r 'phase 1 cleanup'
        $local = Join-Path $w.Dir 's8-local-export-image'
        Assert-Tree $local 'baseline.json,ledger.jsonl,manifest.json' 'phase 1''s local export'
        $manifestBytes = [IO.File]::ReadAllBytes((Join-Path $local 'manifest.json'))
        $manifest = ConvertFrom-VLiteS8Json ($utf8.GetString($manifestBytes))
        Assert ($manifest.schema -ceq 'vlite.s8-local-export/1' -and $manifest.phase -ceq 'image' -and $manifest.runId -ceq $runId -and
            $manifest.planSha256 -ceq $phase1Plan.planSha256 -and (ConvertTo-VLiteS8Canonical $manifest) -ceq $utf8.GetString($manifestBytes)) 'phase 1''s local export manifest is not canonical for its plan'
        Assert ($r.cleanup.export.kind -ceq 'local' -and $r.cleanup.export.manifestSha256 -ceq (Get-VLiteS8Sha256 $manifestBytes)) 'phase 1''s export is not its local manifest'
        Assert ((ConvertTo-VLiteS8Canonical $r.cleanup.resolved) -ceq '{"attestedAbsent":[],"confirmed":0,"settledAbsent":0}' -and
            $r.cleanup.records -eq 1 -and $r.cleanup.removed -eq 1 -and $r.cleanup.phase -ceq 'image' -and $r.cleanup.runId -ceq $runId) "phase 1's cleanup record: $(ConvertTo-Json $r.cleanup -Depth 5 -Compress)"
        Assert ($r.cleanup.allowanceSeconds -eq 7200 -and $r.cleanup.withinAllowance -eq $true) 'phase 1''s allowance is not protocol section 9''s 2 h'
        $deletes = @(@($w.Arm.Requests) | Select-Object -Skip $from | Where-Object { $_.method -cne 'GET' } | ForEach-Object { "$($_.method) $($_.path.Substring(0, $_.path.IndexOf('?')))" })
        Assert (($deletes -join ',') -ceq "DELETE $registryId" -and -not $w.Arm.Items.ContainsKey($registryId)) "phase 1 cleanup wrote $($deletes -join ',')"
        Assert-Clean (Invoke-ImagePostflight $w) 'phase 1''s postflight'
        $again = Invoke-Cleanup $w
        Assert-Done $again 'a rerun of phase 1''s cleanup'
        Assert ($again.azureCalls -eq 1 -and $again.cleanup.removed -eq 0 -and $again.cleanup.export.manifestSha256 -ceq $r.cleanup.export.manifestSha256) "a rerun did not reuse the export and stop at the inventory: $($again.azureCalls) calls"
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

    Case 'refusals before any Azure call, then cleanup and postflight over -Send' {
        $w = New-PhaseOne 'p1-refusals'
        $ledgerBytes = [IO.File]::ReadAllBytes($w.LedgerPath)
        $extra = ConvertFrom-VLiteS8Json (ConvertTo-Json $imageInputs -Depth 50)
        $extra.note = 'x'
        $version = ConvertFrom-VLiteS8Json (ConvertTo-Json $imageInputs -Depth 50)
        $version.version = 2
        $schema = ConvertFrom-VLiteS8Json (ConvertTo-Json $imageInputs -Depth 50)
        $schema.schema = 's8-other'
        $unknownRun = @{ schema = 's8-inputs'; version = 8; runId = $runId }
        foreach ($case in @(
            @(@{ Inputs = 'inputs' }, (Refusal 'inputs' 'not a JSON object')),
            @(@{ Inputs = $schema }, (Refusal 'inputs' 'neither s8-image-inputs nor s8-inputs')),
            @(@{ Inputs = $extra }, (Refusal 'inputs' 's8-image-inputs version 1 with exactly its fields')),
            @(@{ Inputs = $version }, (Refusal 'inputs' 's8-image-inputs version 1 with exactly its fields')),
            @(@{ Inputs = $unknownRun }, 'plan subscription/RG mismatch'),
            @(@{ AttestProcessesStopped = $false }, (Refusal 'attestation' 'processesStopped: the operator attests each, after checking it')),
            @(@{ AttestHandlesClosed = $false }, (Refusal 'attestation' 'handlesClosed: the operator attests each, after checking it')),
            @(@{ AttestPinsSettled = $false }, (Refusal 'attestation' 'pinsSettled: the operator attests each, after checking it')),
            @(@{ AttestAbsent = @($w.Operation) }, (Refusal 'attestation' "-AttestAbsent $($w.Operation) names no Dispatched or Unknown create of this ledger, once")),
            @(@{ Transport = $null }, (Refusal 'transport' 'no Azure transport')),
            @(@{ Send = $w.Arm.Send }, (Refusal 'transport' 'both -Transport and -Send')),
            @(@{ EvidenceDirectory = '' }, (Refusal 'evidence-directory' 'missing')),
            @(@{ EvidenceDirectory = (Join-Path $scratch 'absent') }, (Refusal 'evidence-directory' 'not an existing directory')),
            # Inside the checkout, with no ledger: only the directory check refuses before the ledger's.
            @(@{ EvidenceDirectory = $PSScriptRoot; LedgerPath = (Join-Path $scratch 'absent.jsonl') }, (Refusal 'evidence-directory' 'inside the checkout'))
        )) {
            Assert-Refused (Invoke-Cleanup $w $case[0]) $case[1] "cleanup with $(@($case[0].Keys) -join ',')" 0
        }
        $kept = @(Get-ChildItem -LiteralPath $w.Dir -Force | ForEach-Object { $_.Name }) -join ','
        Assert ([string]::Equals($kept, 'baseline.json,ledger-image.jsonl', [StringComparison]::Ordinal) -and
            (Test-VLiteS8EvidenceSameBytes $ledgerBytes ([IO.File]::ReadAllBytes($w.LedgerPath)))) "a refused cleanup wrote a file: $kept"
        Assert ($w.Arm.Items.ContainsKey($registryId)) 'a refused cleanup deleted the registry'
        $standIn = New-StandIn $w
        Assert-Refused (Invoke-ImagePostflight $w @{ Inputs = $standIn.Inputs }) (Refusal 'inputs' 'phase 1''s postflight takes s8-image-inputs; phase 2''s is -Mode Postflight') 'phase 1''s postflight of phase 2' 0
        $r = Invoke-Cleanup $w @{ Transport = $null; Send = $w.Arm.Send }
        Assert-Done $r 'cleanup over -Send'
        Assert-Clean (Invoke-ImagePostflight $w @{ Transport = $null; Send = $w.Arm.Send }) 'postflight over -Send'
    }

    Case 'phase 1: a create left Planned settles absent' {
        $w = New-PhaseOne 'p1-planned' -Persist $crashBefore
        Assert ($w.Stopped -ceq 'simulated crash before Dispatched was flushed' -and -not $w.Arm.Items.ContainsKey($registryId)) "the crash did not stop phase 1 before its PUT: $($w.Stopped)"
        $r = Invoke-Cleanup $w
        Assert-Done $r 'cleanup of a Planned create'
        Assert ((ConvertTo-VLiteS8Canonical $r.cleanup.resolved) -ceq '{"attestedAbsent":[],"confirmed":0,"settledAbsent":1}' -and $r.cleanup.removed -eq 0) "a Planned create did not settle absent: $(ConvertTo-VLiteS8Canonical $r.cleanup.resolved)"
        $record = (Read-VLiteS8Ledger $w.LedgerPath $phase1Plan)[0]
        Assert ($record.result -ceq 'Absent' -and $record.cleanupState -ceq 'Confirmed' -and $record.cleanupReceiptHash -cmatch '\A[0-9a-f]{64}\z') 'the settled record is not Absent and Confirmed with its receipt hash'
        Assert-Clean (Invoke-ImagePostflight $w) 'postflight after a Planned create'
    }

    Case 'phase 1: an Unknown create present and owned is deleted' {
        $w = New-PhaseOne 'p1-unknown' -Before $applied
        Assert ($w.Stopped -cmatch 'is Unknown; no retry: CreateExact failed: HTTP 500' -and $w.Arm.Items.ContainsKey($registryId)) "the lost response did not leave the create Unknown: $($w.Stopped)"
        $r = Invoke-Cleanup $w
        Assert-Done $r 'cleanup of an Unknown create'
        Assert ((ConvertTo-VLiteS8Canonical $r.cleanup.resolved) -ceq '{"attestedAbsent":[],"confirmed":1,"settledAbsent":0}' -and $r.cleanup.removed -eq 1 -and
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
        Assert ((ConvertTo-VLiteS8Canonical $r.cleanup.resolved) -ceq "{`"attestedAbsent`":[`"$op`"],`"confirmed`":0,`"settledAbsent`":0}") "the attested create was not recorded: $(ConvertTo-VLiteS8Canonical $r.cleanup.resolved)"
        Assert-Clean (Invoke-ImagePostflight $w) 'postflight after an attested create'
    }

    Case 'phase 1: a create that vanishes between its reads stays unresolved' {
        $w = New-PhaseOne 'p1-vanish' -Before $applied
        $id = $registryId
        $w.Arm.Hooks.Add(@{ method = 'GET'; path = "$($id)?*"; times = 1; after = $true; action = { param($Arm) Remove-VLiteS8FakeArmTree $Arm $id }.GetNewClosure() })
        Assert-Refused (Invoke-Cleanup $w) (Refusal 'unresolved' "$($w.Operation) reads Unknown") 'cleanup of a create that vanished' 2
    }

    Case 'phase 1: an interrupted delete is reconciled' {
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
        $r = Invoke-Cleanup $w
        Assert-Done $r 'the cleanup after the crash'
        Assert (-not $w.Arm.Items.ContainsKey($registryId)) 'the interrupted delete was not reconciled'
        Assert-Clean (Invoke-ImagePostflight $w) 'postflight after an interrupted delete'
    }

    Case 'phase 1: a foreign unledgered resource refuses and is left alone; the local export is kept and checked' {
        $w = New-PhaseOne 'p1-foreign'
        $stray = "$($script:VLiteS8Root)/providers/Microsoft.Storage/storageAccounts/vliteforeign1"
        Add-VLiteS8FakeArmItem $w.Arm $stray 'Microsoft.Storage/storageAccounts' @{ name = 'vliteforeign1'; location = 'westus2'; tags = @{}; properties = @{} }
        $from = $w.Arm.Requests.Count
        $first = Invoke-Cleanup $w
        Assert-Refused $first 'foreign cleanup resource left untouched' 'cleanup beside a foreign resource'
        Assert ((Get-WritesSince $w.Arm $from) -eq 0 -and $w.Arm.Items.ContainsKey($stray) -and $w.Arm.Items.ContainsKey($registryId)) 'a refused cleanup wrote to ARM'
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
        Assert ($r.cleanup.export.manifestSha256 -ceq $first.cleanup.export.manifestSha256) 'the rerun did not keep the first local export'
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
        Assert-Refused (Invoke-Cleanup $w) (Refusal 'export-missing' 'the run actor''s evidence grant read back, so s8-evidence may hold evidence: export it first (Export-VLiteS8Evidence, -OutputRoot the evidence directory)') 'phase 2 without an export' 0
        Assert-Refused (Invoke-Cleanup $w @{ ReceiptPath = (Join-Path $w.Dir 'receipt.json') }) (Refusal 'receipt' 'phase 2 reads its receipt from its inputs') 'phase 2 with a receipt' 0
        Assert (-not (Test-Path -LiteralPath (Join-Path $w.Dir 's8-local-export-run'))) 'phase 2 wrote a local export while its evidence container may hold evidence'
        $root = Join-Path $w.Dir 's8-evidence-export'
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
            if (Test-Path -LiteralPath $root) { Remove-Item -LiteralPath $root -Recurse -Force }
            $null = Write-ExporterExport $w.Dir $w.Plan $case[1]
            if ($null -ne $case[2]) { $null = & $case[2] }
            Assert-Refused (Invoke-Cleanup $w) (Refusal 'export-manifest' $case[3]) "an export with $($case[0])" 0
        }
        Remove-Item -LiteralPath $root -Recurse -Force
        $sha256 = Write-ExporterExport $w.Dir $w.Plan $null
        $r = Invoke-Cleanup $w @{ Transport = $null; Send = $w.Arm.Send; Clock = (New-Clock 5400) }
        Assert-Done $r 'phase 2 cleanup over the exporter''s export'
        Assert ($r.cleanup.export.kind -ceq 'exporter' -and $r.cleanup.export.manifestSha256 -ceq $sha256) 'phase 2''s export is not the exporter''s manifest'
        Assert ($r.cleanup.phase -ceq 'run' -and $r.cleanup.records -eq 21 -and $r.cleanup.removed -eq 21 -and
            (ConvertTo-VLiteS8Canonical $r.cleanup.resolved) -ceq '{"attestedAbsent":[],"confirmed":0,"settledAbsent":0}') "phase 2's cleanup record: $(ConvertTo-Json $r.cleanup -Depth 5 -Compress)"
        Assert ($r.cleanup.allowanceSeconds -eq 5400 -and $r.cleanup.elapsedSeconds -eq 5400 -and $r.cleanup.withinAllowance -eq $true) 'phase 2''s allowance is not its plan''s limits.cleanupSeconds, inclusive'
        $left = @(foreach ($entry in @($w.Plan.resources) + @($w.Plan.grants)) { if ($w.Arm.Items.ContainsKey($entry.id)) { $entry.id } })
        Assert ($left.Count -eq 0) "phase 2's cleanup left $($left -join ', ')"
        Assert-Clean (Invoke-RunPostflight $w) 'phase 2''s postflight'
        $again = Invoke-Cleanup $w @{ Clock = (New-Clock 5401) }
        Assert-Done $again 'a rerun of phase 2''s cleanup'
        Assert ($again.azureCalls -eq 1 -and $again.cleanup.removed -eq 0 -and $again.cleanup.withinAllowance -eq $false) 'a rerun past the allowance is not recorded as past it'
    }

    Case 'phase 2: -Export runs the exporter when no export exists, under a decimal allowance' {
        $w = New-PhaseTwo 'p2-callback' -CleanupSeconds ([decimal]5400.5)
        $calls = [Collections.Generic.List[object]]::new()
        $nothing = { param($Target, $Directory) $calls.Add(@($Target, $Directory)) }.GetNewClosure()
        Assert-Refused (Invoke-Cleanup $w @{ Export = $nothing }) (Refusal 'export-missing' 'the exporter wrote no export') 'an exporter that wrote nothing' 0
        $call = $calls[0]
        Assert ($calls.Count -eq 1 -and $call[0].account -ceq "vhas8$runId" -and $call[0].container -ceq 's8-evidence' -and
            $call[0].prefix -ceq 's8/' -and $call[1] -ceq $w.Dir) 'the exporter was not called once for the run''s evidence target and directory'
        $box = @{ sha256 = $null }
        $exporter = { param($Target, $Directory) $box.sha256 = Write-ExporterExport $Directory $w.Plan $null }.GetNewClosure()
        $r = Invoke-Cleanup $w @{ Export = $exporter; Clock = (New-Clock 5400.75) }
        Assert-Done $r 'cleanup after the exporter ran'
        Assert ($r.cleanup.export.kind -ceq 'exporter' -and $null -ne $box.sha256 -and $r.cleanup.export.manifestSha256 -ceq $box.sha256) 'the export is not the one the exporter wrote'
        # New-VLiteS8Plan admits a decimal limit; 5400.75 s is past 5400.5 s, though its whole seconds are not.
        Assert ($r.cleanup.allowanceSeconds -eq 5400.5 -and $r.cleanup.elapsedSeconds -eq 5400 -and $r.cleanup.withinAllowance -eq $false) "a decimal allowance is not the plan's, compared with the exact time: $(ConvertTo-Json $r.cleanup -Depth 5 -Compress)"
    }

    Case 'phase 2: a create accepted and then Failed, its resource gone or left Failed' {
        foreach ($present in $false, $true) {
            $w = New-PhaseTwo "p2-failed-$present" -Send { param($Arm, $Inner) New-FailedCreateSender $Arm $Inner $present }.GetNewClosure()
            $record = @($w.Ledger | Where-Object { $_.resourceId -ceq $ids.account })[0]
            Assert ($w.Stopped -cmatch 'ARM operation Failed; refusing' -and $record.result -ceq 'Unknown' -and $null -ne $record.operationUrl) "the account's failed create is not Unknown with its operation ($present): $($w.Stopped)"
            Assert ($w.Arm.Items.ContainsKey($ids.account) -eq $present) "the account is not $(if ($present) { 'left Failed' } else { 'gone' })"
            $r = Invoke-Cleanup $w
            Assert-Done $r "cleanup of a failed create ($present)"
            $resolved = $(if ($present) { '{"attestedAbsent":[],"confirmed":1,"settledAbsent":0}' } else { '{"attestedAbsent":[],"confirmed":0,"settledAbsent":1}' })
            Assert ((ConvertTo-VLiteS8Canonical $r.cleanup.resolved) -ceq $resolved -and $r.cleanup.export.kind -ceq 'local' -and -not $w.Arm.Items.ContainsKey($ids.account)) "a failed create ($present) was not settled: $(ConvertTo-VLiteS8Canonical $r.cleanup.resolved)"
            Assert-Clean (Invoke-RunPostflight $w) "postflight after a failed create ($present)"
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
        $wrong = Invoke-VLiteS8CleanupMode -Inputs $imageInputs -InputRoot $w.Dir -Transport (New-Transport $phase1Plan $w.Arm.Send) -LedgerPath $w.ImageLedgerPath `
            -BaselinePath $w.BaselinePath -EvidenceDirectory $w.Dir -AttestProcessesStopped -AttestHandlesClosed -AttestPinsSettled
        Assert-Refused $wrong 'foreign cleanup resource left untouched' 'phase 1''s cleanup after phase 2 started'
        Assert ((Get-WritesSince $w.Arm $from) -eq 0 -and (Test-Path -LiteralPath (Join-Path $w.Dir 's8-local-export-image'))) 'phase 1''s cleanup after phase 2 started wrote to ARM or exported nothing'
        $first = Invoke-Cleanup $w
        Assert-Refused $first (Refusal 'unresolved' "$op is Unknown and reads absent, but nothing shows its create never took effect: a bare 404 cannot exclude a delayed create. Once ARM's activity log shows no create of it took effect, rerun with -AttestAbsent $op") 'phase 2''s cleanup of an absent Unknown grant' 1
        $r = Invoke-Cleanup $w @{ AttestAbsent = @($op) }
        Assert-Done $r 'phase 2''s cleanup with the operator''s attestation'
        Assert ($r.cleanup.export.kind -ceq 'local' -and $r.cleanup.export.manifestSha256 -ceq $first.cleanup.export.manifestSha256 -and
            (ConvertTo-VLiteS8Canonical $r.cleanup.resolved) -ceq "{`"attestedAbsent`":[`"$op`"],`"confirmed`":0,`"settledAbsent`":0}") "phase 2's attested cleanup: $(ConvertTo-Json $r.cleanup -Depth 5 -Compress)"
        Assert-Tree (Join-Path $w.Dir 's8-local-export-run') 'baseline.json,ledger.jsonl,manifest.json' 'phase 2''s local export'
        Assert-Clean (Invoke-RunPostflight $w) 'phase 2''s postflight after an attested absence'
    }
} finally {
    if ([IO.Directory]::Exists($scratch)) { [IO.Directory]::Delete($scratch, $true) }
}
if ($script:Failed.Count -gt 0) { throw "s8-cleanup: $($script:Failed.Count) of $script:Cases cases failed: $($script:Failed -join '; ')" }
Write-Output "s8-cleanup: $script:Cases cases, $script:Checks checks passed"
