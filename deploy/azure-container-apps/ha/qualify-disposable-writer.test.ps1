param([switch]$W7Only, [switch]$W7Mutants, [switch]$GitEnvOnly, [switch]$GitEnvMutants, [switch]$D3Only, [switch]$D3Mutants, [switch]$CampaignScopeOnly,
    [switch]$CampaignScopeMutants, [switch]$CapacityOnly, [switch]$CapacityMutants)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'qualify-disposable-writer.ps1')
. (Join-Path $PSScriptRoot 's8-arm-fake.test-helper.ps1')
$script:Checks = 0
# Decision 36 item 6: the live run-actor probe runs the Azure CLI, so no offline case may reach it.
# The suite replaces the default; the probe's own case runs it against a stand-in az.
$liveActorProbe = $script:VLiteS8ActorProbe
$script:LiveActorProbeCalls = 0
$script:VLiteS8ActorProbe = { $script:LiveActorProbeCalls++; throw 'offline: the live run-actor probe is never called' }
# h-wiring: the live log and evidence senders are never built offline; every phase-2 case injects its own. The F1 case
# runs the default with stand-in sender builders.
$defaultPhaseTwoSenders = $script:VLiteS8PhaseTwoSenders
$script:LivePhaseTwoSenders = 0
$script:VLiteS8PhaseTwoSenders = { $script:LivePhaseTwoSenders++; throw 'offline: the live log and evidence senders are never built' }
# Batch 72c: a run's log is read again 15 seconds later until it is complete (Read-VLiteS8CompleteTaskLog); offline each
# wait is recorded, never slept.
$script:TaskLogSleeps = [Collections.Generic.List[object]]::new()
$script:VLiteS8TaskLogSleep = { param($Seconds) $script:TaskLogSleeps.Add($Seconds) }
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
# The s8-inputs admit a createdAt at most an hour old, by the real clock, and on a loaded host this suite runs longer
# than that. A section that runs a freshness-checked mode (ValidateInputs, Plan, Run or phase 2) well after the suite's
# start takes a copy with a fresh createdAt, before anything derives a plan or its hash from it.
function Copy-FreshManifest($Value) { $copy = Copy-Doc $Value; $copy.createdAt = [DateTimeOffset]::UtcNow.ToString('o'); $copy }
# Batch 72c: a fake candidate worktree holds the committed image build task, as git's byte-exact worktree does, and the
# image build is the az acr run of that task (Get-VLiteS8ImageBuildArguments).
function Add-TestImageBuildTask([string]$Worktree, [byte[]]$Bytes = $null) {
    $target = [IO.Path]::Combine($Worktree, $script:VLiteS8ImageBuildTaskPath)
    $null = [IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($target))
    if ($null -eq $Bytes) { $Bytes = [IO.File]::ReadAllBytes([IO.Path]::Combine($script:VLiteS8Repo, $script:VLiteS8ImageBuildTaskPath)) }
    [IO.File]::WriteAllBytes($target, $Bytes)
}
$script:TestImageBuildLine = "az acr run * --file $($script:VLiteS8ImageBuildTaskPath) *"
# T2-1 (batch 73): -Mode Cleanup admits the manifest's directory as the run's private folder (owner-only and named by the
# run ID, Assert-VLiteS8RunFolder). A case that runs it over a manifest staged in another folder makes such a folder under
# a new private root and copies in every file the manifest names that From holds (each {path, sha256} record, at its
# relative path; a slice artifact's path is the repository's, read from git). Returns the folder.
function Copy-RunFolderInputs($Manifest, [string]$From, [string]$Name) {
    $runRoot = New-VLiteS8EvidenceRoot -Parent $scratch -Name $Name
    $runFolder = New-VLiteS8EvidenceDirectory -Root $runRoot -RunId $Manifest.runId
    $pending = [Collections.Generic.Stack[object]]::new()
    $pending.Push($Manifest)
    while ($pending.Count -gt 0) {
        $value = $pending.Pop()
        if ($value -is [Collections.IDictionary]) {
            if ($value.Contains('path') -and $value.Contains('sha256') -and $value['path'] -is [string] -and
                [IO.File]::Exists([IO.Path]::Combine($From, $value['path']))) {
                $target = [IO.Path]::Combine($runFolder, $value['path'])
                $null = [IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($target))
                [IO.File]::WriteAllBytes($target, [IO.File]::ReadAllBytes([IO.Path]::Combine($From, $value['path'])))
            }
            foreach ($item in @($value.Values)) { $pending.Push($item) }
        } elseif ($value -is [Collections.IList]) { foreach ($item in $value) { $pending.Push($item) } }
    }
    return $runFolder
}
# The rehearsal as it was before S3's cleanup core landed: Action runs with the two functions its export check and cleanup
# seams call removed, and they are restored afterwards, where the dot-sources put them. Returns Action's output.
function Invoke-WithoutCleanupCore([scriptblock]$Action) {
    $saved = @{ export = ${function:Test-VLiteS8EvidenceExportRequired}; cleanup = ${function:Invoke-VLiteS8Cleanup} }
    if ($null -eq $saved.export -or $null -eq $saved.cleanup) { throw 'the cleanup core is not loaded' }
    try {
        Remove-Item -LiteralPath 'Function:\Test-VLiteS8EvidenceExportRequired', 'Function:\Invoke-VLiteS8Cleanup'
        & $Action
    } finally {
        ${function:script:Test-VLiteS8EvidenceExportRequired} = $saved.export
        ${function:script:Invoke-VLiteS8Cleanup} = $saved.cleanup
    }
}
$goldenBytes = [IO.File]::ReadAllBytes((Join-Path $script:VLiteS8Repo 'docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-s8-image-receipt-vectors/receipt-v3.json'))
$golden = ConvertFrom-VLiteS8Json ([Text.Encoding]::ASCII.GetString($goldenBytes))
$goldenPlan = @{ runId = $golden.runId; planSha256 = $golden.phase1PlanSha256; image = $golden }
$goldenIntent = @{ operationId = $golden.registryOperationId; desiredBodySha256 = $golden.registryBodySha256; tagsExpected = $golden.registryTags }
$goldenReceipt = New-VLiteS8ImageReceipt $goldenPlan $goldenIntent $golden $golden.baselineSha256
Assert ([string]::Equals((ConvertTo-VLiteS8Canonical $goldenReceipt), [Text.Encoding]::ASCII.GetString($goldenBytes), [StringComparison]::Ordinal)) 'W7 golden receipt differs from the 21-field v3 vector'
Assert ($goldenBytes.Length -eq 1183 -and [string]::Equals((Get-VLiteS8Sha256 $goldenBytes), 'c334a61f7621d7fc5adfe685a678628de291f48ee89a1f15258762a26e1c050e', [StringComparison]::Ordinal)) 'W7 golden bytes/hash differ'
Assert ([string]::Equals([Convert]::ToBase64String((ConvertTo-VLiteS8ImageReceiptBytes $goldenReceipt)), [Convert]::ToBase64String($goldenBytes), [StringComparison]::Ordinal)) 'W7 writer bytes differ from golden'
foreach ($bad in @([char]0xfeff, [char]0x200b, [char]0x1f, [char]0x7f, ('x' * 4097), $true, 1, $null)) {
    $build = Copy-Doc $golden
    $build.builtAt = $bad
    Refuses { New-VLiteS8ImageReceipt $goldenPlan $goldenIntent $build $golden.baselineSha256 } 'restricted profile'
}
$badKey = Copy-Doc $golden
$badKey.registryTags[('x' + [char]0xfeff)] = 'value'
Refuses { ConvertTo-VLiteS8ImageReceiptBytes $badKey } 'restricted profile'
# A real phase-1 plan, from fresh s8-image-inputs over the pinned infrastructure.
function New-W7ImagePlan {
    $imageInputs = @{ schema = 's8-image-inputs'; version = 1; createdAt = [DateTimeOffset]::UtcNow.ToString('o'); runId = $golden.runId
        candidateSha = $golden.candidateSha; harnessSha = $golden.candidateSha
        infrastructure = @{ subscriptionId = $script:VLiteS8Subscription; resourceGroup = $script:VLiteS8Group; managedGroupId = $script:VLiteS8ManagedGroupId
            environmentId = $script:VLiteS8EnvironmentId
            originals = @(foreach ($original in $script:VLiteS8Originals) { @{ id = $original.id; type = $original.type; name = $original.name; tags = @{} } }) } }
    return (New-VLiteS8ImagePlan $imageInputs)
}
function Test-W7ReceiptBehaviour {
    $root = Join-Path ([IO.Path]::GetTempPath()) ('vlite-w7-' + [guid]::NewGuid().ToString('N'))
    $null = [IO.Directory]::CreateDirectory($root)
    try {
        $plan = Copy-Doc $goldenPlan
        $plan.phase = 'image'; $plan.resources = @(); $plan.grants = @(); $plan.imports = @{}
        $plan.image.registryName = 'vhas8' + $golden.runId + 'acr'
        $plan.image.buildArgs = $script:VLiteS8ImageBuildArgs
        $inputs = @{ runId = $golden.runId; candidateSha = $golden.candidateSha
            image = @{ reference = "$($golden.loginServer)/$($golden.repository)@$($golden.digest)" } }
        # Decision 20(b) as amended: phase 2 admits exactly the release arguments, in order. The v3 vector's [] predates the
        # amendment: it still encodes canonically above, but phase 2 now refuses it.
        $admitted = Copy-Doc $golden
        $admitted.buildArgs = @('VLITE_IMAGE_TESTS=0', 'VLITE_IMAGE_BINS=shipped')
        Test-VLiteS8ImageReceipt $admitted $inputs
        foreach ($case in @(
                @('the v3 vector''s empty list, the default before the amendment', @(), 'production api build'),
                @('VLITE_IMAGE_TESTS dropped', @('VLITE_IMAGE_BINS=shipped'), 'production api build'),
                @('VLITE_IMAGE_BINS dropped', @('VLITE_IMAGE_TESTS=0'), 'production api build'),
                @('the in-image tests on', @('VLITE_IMAGE_TESTS=1', 'VLITE_IMAGE_BINS=shipped'), 'production api build'),
                @('every binary', @('VLITE_IMAGE_TESTS=0', 'VLITE_IMAGE_BINS=all'), 'production api build'),
                @('the two swapped', @('VLITE_IMAGE_BINS=shipped', 'VLITE_IMAGE_TESTS=0'), 'production api build'),
                @('a third argument', @('VLITE_IMAGE_TESTS=0', 'VLITE_IMAGE_BINS=shipped', 'CARGO_PROFILE=dev'), 'production api build'),
                @('another case', @('vlite_image_tests=0', 'VLITE_IMAGE_BINS=shipped'), 'production api build'),
                @('one string', 'VLITE_IMAGE_TESTS=0 VLITE_IMAGE_BINS=shipped', 'production api build'),
                @('a number', @('VLITE_IMAGE_TESTS=0', 0), 'restricted profile'),
                @('null', $null, 'restricted profile'),
                @('a zero-width joiner', @('VLITE_IMAGE_TESTS=0', ('VLITE_IMAGE_BINS=shipped' + [char]0x200d)), 'restricted profile'),
                @('a soft hyphen', @('VLITE_IMAGE_TESTS=0', ('VLITE_IMAGE_' + [char]0x00ad + 'BINS=shipped')), 'restricted profile'))) {
            $bad = Copy-Doc $golden
            $bad.buildArgs = $case[1]
            Refuses { Test-VLiteS8ImageReceipt $bad $inputs } $case[2]
        }
        $bad = Copy-Doc $golden; $bad.binary_run_id = $bad.buildRunId
        Refuses { Test-VLiteS8ImageReceipt $bad $inputs } 'binary_run_id'
        foreach ($text in @(([Text.Encoding]::ASCII.GetString($goldenBytes) + "`n"), ([string][char]0xfeff + [Text.Encoding]::ASCII.GetString($goldenBytes)))) {
            $bytes = [Text.UTF8Encoding]::new($false).GetBytes($text)
            [IO.File]::WriteAllBytes((Join-Path $root 'receipt.json'), $bytes)
            Refuses { Read-VLiteS8RecordJson $root @{ path = 'receipt.json'; sha256 = (Get-VLiteS8Sha256 $bytes) } 'image.receipt' } 'canonical|valid JSON'
        }
        $script:W7Status = 'Succeeded'
        # As ACR ends a run's log: a blank line, then the run's whole completion line (trial cc5's 'after 6s').
        $w7Complete = "`r`n`r`nRun ID: cb2 was successful after 6s`r`n"
        $w7Marker = 'VLITE_S8_BINARY_SHA256=' + $golden.binary_sha256
        $script:W7Log = $w7Marker + $w7Complete
        # Batch 72c: -Logs gives one log per read, in order, the last repeated; a read past twice the bound throws.
        $script:W7Logs = $null
        $script:W7LogReads = 0
        $committedTask = [IO.File]::ReadAllBytes([IO.Path]::Combine($script:VLiteS8Repo, $script:VLiteS8ImageBuildTaskPath))
        $script:W7Task = $committedTask
        $script:W7Lines = [Collections.Generic.List[string]]::new()
        $runner = {
            param($File, $Arguments, $WorkingDirectory, $Unset)
            $line = "$File $($Arguments -join ' ')"
            $script:W7Lines.Add($line)
            $output = ''
            if ($line -clike 'git -C * worktree add *') { $null = [IO.Directory]::CreateDirectory($Arguments[-2]); if ($null -ne $script:W7Task) { Add-TestImageBuildTask $Arguments[-2] $script:W7Task } }
            elseif ($line -clike 'git -C * rev-parse HEAD') { $output = $golden.candidateSha }
            elseif ($line -clike 'git -C * worktree remove *') { [IO.Directory]::Delete($Arguments[-1], $true) }
            elseif ($line -clike 'git -C * status *' -or $line -clike 'git -C * worktree prune') { }
            elseif ($line -clike $script:TestImageBuildLine) {
                $output = ConvertTo-Json -Depth 5 @{ runId = 'cb1'; status = 'Succeeded'; outputImages = @(@{
                    registry = $golden.loginServer; repository = $golden.repository; tag = $golden.tag; digest = $golden.digest }) }
            } elseif ($line -clike 'az acr repository show *') { $output = ConvertTo-Json @{ digest = $golden.digest } }
            elseif ($line -clike 'az acr run *') {
                $taskPath = Get-VLiteS8ArgumentValue $Arguments '--file'
                Assert ([string]::Equals([IO.File]::ReadAllText($taskPath), (Get-VLiteS8BinaryHashTask $plan.image.registryName $golden.repository $golden.digest), [StringComparison]::Ordinal)) 'W7 task must hash the DIGEST'
                $output = ConvertTo-Json @{ runId = 'cb2'; status = $script:W7Status }
            } elseif ($line -clike 'az acr task logs *') {
                $script:W7LogReads++
                if ($script:W7LogReads -gt 24) { throw 'W7: the log was read past twice its bound' }
                $output = if ($null -ne $script:W7Logs) { $script:W7Logs[[Math]::Min($script:W7LogReads, $script:W7Logs.Count) - 1] } else { $script:W7Log }
            }
            else { throw "unexpected W7 command $line" }
            return @{ ExitCode = 0; Stdout = $output; Stderr = '' }
        }
        $build = Invoke-VLiteS8ImageBuild -Plan $plan -BuildRoot $root -Runner $runner
        Assert ([string]::Equals($build.binary_sha256, $golden.binary_sha256, [StringComparison]::Ordinal)) 'W7 build lost binary hash'
        Assert (@($script:W7Lines | Where-Object { $_ -clike $script:TestImageBuildLine }).Count -eq 1) 'W7: the image build did not run the BuildKit task exactly once'
        $written = New-VLiteS8ImageReceipt $plan $goldenIntent $build $golden.baselineSha256
        Assert ([string]::Equals((@($written.buildArgs) -join ' '), 'VLITE_IMAGE_TESTS=0 VLITE_IMAGE_BINS=shipped', [StringComparison]::Ordinal)) "W7: the receipt does not record the build's arguments: $(@($written.buildArgs) -join ' ')"
        # Batch 72c: az runs the worktree's own task, so the build runs only when that file is the BuildKit task, byte for byte.
        $taskText = [Text.UTF8Encoding]::new($false).GetString($committedTask)
        foreach ($case in @(
                @('no task', $null),
                @('a task without BuildKit', [Text.UTF8Encoding]::new($false).GetBytes($taskText.Replace("    env:`n      - DOCKER_BUILDKIT=1`n", ''))),
                @('a task with CRLF line ends', [Text.UTF8Encoding]::new($false).GetBytes($taskText.Replace("`n", "`r`n"))),
                @('a task with a BOM', [byte[]](@(0xef, 0xbb, 0xbf) + @($committedTask))))) {
            $script:W7Task = $case[1]
            $script:W7Lines.Clear()
            Refuses { Invoke-VLiteS8ImageBuild -Plan $plan -BuildRoot $root -Runner $runner } '\Athe candidate''s image build task \(deploy/azure-container-apps/ha/s8-image-build\.yaml\) is not the BuildKit task; the run refuses\z'
            Assert (@($script:W7Lines | Where-Object { $_ -clike 'az *' }).Count -eq 0 -and $script:W7Lines[-1] -clike 'git -C * worktree prune') "W7: with $($case[0]) the image build ran az or kept its worktree: $($script:W7Lines -join ' | ')"
        }
        $script:W7Task = $committedTask
        # Batch 72c, the coordinator's ruling 2 (ACR trial cc5: the first az acr task logs printed nothing, exit 0): a binary
        # hash run that did not succeed refuses before its log is read; otherwise the log is read again, 15 seconds later and
        # at most 12 times (batch 73: the bound widened from 6 reads 10 seconds apart, after go-1b), until it holds the run's
        # whole line 'Run ID: cb2 was successful after <duration>', and only that complete log is parsed. Phase 1 lists each
        # log read once, as that bounded read, and the scope admits no other. Every case is recorded before the one
        # assertion, so a run against the pre-change harness lists each one it fails.
        $w7Failed = [Collections.Generic.List[string]]::new()
        $w7Incomplete = 'az acr task logs did not return the run''s complete log in 12 reads, 15 seconds apart; the run refuses'
        $w7Waits = @(for ($i = 1; $i -lt 12; $i++) { '15' }) -join ','
        function Invoke-W7Reads([object[]]$Logs) {
            $script:W7Logs = $Logs
            $script:W7LogReads = 0
            $script:TaskLogSleeps.Clear()
            $script:W7Lines.Clear()
            $outcome = @{ build = $null; refusal = '' }
            try { $outcome.build = Invoke-VLiteS8ImageBuild -Plan $plan -BuildRoot $root -Runner $runner } catch { $outcome.refusal = $_.Exception.Message }
            finally { $script:W7Logs = $null }
            $outcome.reads = $script:W7LogReads
            $outcome.sleeps = @($script:TaskLogSleeps) -join ','
            $outcome.cleaned = $script:W7Lines.Count -gt 0 -and $script:W7Lines[-1] -clike 'git -C * worktree prune'
            return $outcome
        }
        foreach ($case in @(
                @('an empty first read, then the complete log', @('', $script:W7Log)),
                @('a marker without the completion line, then the complete log', @(('VLITE_S8_BINARY_SHA256=' + ('0' * 64)), $script:W7Log)))) {
            $got = Invoke-W7Reads $case[1]
            $hash = if ($null -ne $got.build) { [string]$got.build.binary_sha256 } else { '' }
            if ($got.refusal -cne '' -or $hash -cne $golden.binary_sha256 -or $got.reads -ne 2 -or $got.sleeps -cne '15' -or -not $got.cleaned) {
                $w7Failed.Add("$($case[0]): hash '$hash', $($got.reads) reads, sleeps [$($got.sleeps)], refusal '$($got.refusal)'")
            }
        }
        # The bound's last read: eleven incomplete reads, then the complete log on read 12, is admitted.
        $got = Invoke-W7Reads (@(for ($i = 1; $i -lt 12; $i++) { $w7Marker }) + @($script:W7Log))
        $hash = if ($null -ne $got.build) { [string]$got.build.binary_sha256 } else { '' }
        if ($got.refusal -cne '' -or $hash -cne $golden.binary_sha256 -or $got.reads -ne 12 -or $got.sleeps -cne $w7Waits -or -not $got.cleaned) {
            $w7Failed.Add("the complete log on read 12: hash '$hash', $($got.reads) reads, sleeps [$($got.sleeps)], refusal '$($got.refusal)'")
        }
        # None of these holds this run's whole completion line, so the log never completes and its marker is never parsed.
        foreach ($case in @(
                @('nothing', ''),
                @('the marker alone', $w7Marker),
                @('the build run''s line', ($w7Marker + "`r`nRun ID: cb1 was successful after 6s")),
                @('a longer run ID', ($w7Marker + "`r`nRun ID: cb22 was successful after 6s")),
                @('a prefixed line', ($w7Marker + "`r`n2026/12/07 19:25:18 Run ID: cb2 was successful after 6s")),
                @('a space-prefixed line', ($w7Marker + "`r`n Run ID: cb2 was successful after 6s")),
                @('trailing text', ($w7Marker + "`r`nRun ID: cb2 was successful after 6s.")),
                @('another case', ($w7Marker + "`r`nRun ID: CB2 was successful after 6s")),
                @('no unit', ($w7Marker + "`r`nRun ID: cb2 was successful after 6")),
                @('a soft hyphen', ($w7Marker + "`r`nRun ID: cb2 was success" + [char]0x00ad + 'ful after 6s')),
                @('a failed run''s line', ($w7Marker + "`r`nRun ID: cb2 failed after 6s. Error: failed during run, err: exit status 1")))) {
            $got = Invoke-W7Reads @(, $case[1])
            if ($got.refusal -cne $w7Incomplete -or $got.reads -ne 12 -or $got.sleeps -cne $w7Waits -or -not $got.cleaned) {
                $w7Failed.Add("a log with $($case[0]): $($got.reads) reads, sleeps [$($got.sleeps)], refusal '$($got.refusal)'")
            }
        }
        foreach ($status in @('Failed', ('Succeeded' + [char]0xfeff))) {
            $script:W7Status = $status
            $got = Invoke-W7Reads @(, $script:W7Log)
            if ($got.refusal -cne 's8_capacity_refused: binary hash run status' -or $got.reads -ne 0 -or -not $got.cleaned) {
                $w7Failed.Add("a hash run with status '$status': $($got.reads) reads, refusal '$($got.refusal)'")
            }
        }
        $script:W7Status = 'Succeeded'
        $w7When = 'until the log holds the run''s whole line "Run ID: <run ID> was successful after <duration>": again 15 seconds later, at most 12 reads; a log that never completes refuses'
        $w7Commands = Get-VLiteS8ImageCommands (New-W7ImagePlan)
        $w7Reads = @($w7Commands | Where-Object { $_.method -ceq 'RUN' -and @($_.arguments).Count -ge 3 -and (@($_.arguments)[0..2] -join ' ') -ceq 'acr task logs' })
        $w7Whens = @($w7Commands | Where-Object { $_.method -ceq 'RUN' -and $_.Contains('when') } | ForEach-Object { "$($_.purpose)=$($_.when)" })
        if ((@($w7Reads | ForEach-Object { $_.purpose }) -join ',') -cne 'binary-hash-logs,image-help-logs' -or
            ($w7Whens -join ' | ') -cne "binary-hash-logs=$w7When | image-help-logs=$w7When") {
            $w7Failed.Add("phase 1 does not list its two log reads as the bounded read: $($w7Whens -join ' | ')")
        }
        foreach ($when in @($null, 'once', ($w7When + ' '), $w7When.Replace('at most 12 reads', 'at most 13 reads'))) {
            $other = New-VLiteS8LocalCommand 'image' 'image-build' 'az' @('acr', 'task', 'logs', '--registry', $plan.image.registryName, '--subscription', $script:VLiteS8Subscription) 'binary-hash-logs'
            if ($null -ne $when) { $other.when = $when }
            $refusal = ''
            try { Assert-VLiteS8CommandScope $plan @($other) } catch { $refusal = $_.Exception.Message }
            if (-not $refusal.StartsWith('the command list reads a run''s log other than until it is complete: ', [StringComparison]::Ordinal)) {
                $w7Failed.Add("the scope with the log read's when '$when': refusal '$refusal'")
            }
        }
        Assert ($w7Failed.Count -eq 0) "W7: batch 72c's log reads: $($w7Failed -join ' || ')"
        # The log is read raw: whitespace around the marker at the log's very start or very end refuses.
        foreach ($log in @((' ' + $w7Marker + $w7Complete), ("Run ID: cb2 was successful after 6s`r`n" + $w7Marker + ' '))) {
            $script:W7Log = $log
            Refuses { Invoke-VLiteS8ImageBuild -Plan $plan -BuildRoot $root -Runner $runner } 'binary hash marker'
        }
        $script:W7Log = $w7Marker + $w7Complete
        foreach ($verb in @(@('acr', 'run'), @('acr', 'task', 'logs'))) {
            $command = New-VLiteS8LocalCommand 'image' 'image-build' 'az' (@($verb) + @('--registry', $plan.image.registryName, '--subscription', $script:VLiteS8Subscription)) 'binary-hash'
            if (@($verb).Count -eq 3) { $command.when = $w7When }
            Assert-VLiteS8CommandScope $plan @($command)
            # A phase-2 plan names its run's Log Analytics workspace (h-wiring HW1), which the scope check queries.
            $plan.logWorkspaceCustomerId = '3c9f2a7e-5b1d-4e8a-9f06-2d7b4c1e8a53'
            $plan.phase = 'run'
            Refuses { Assert-VLiteS8CommandScope $plan @($command) } 'runs az beyond'
            $plan.phase = 'image'
        }
    } finally { [IO.Directory]::Delete($root, $true) }
}
# Batch 72c (go-1's Image, ACR run cc1, 2026-12-07: "the --mount option requires BuildKit"): the production Dockerfile is
# BuildKit-only, and az acr build's quick task builds it with the classic builder, which none of its options changes. The
# image build is therefore an az acr run of the BuildKit task, measure-gateway's gateway-build.yaml mechanism: az packs the
# worktree as acr build does and reads --file inside that context (azure-cli 2.94.0 run.py:73-88), so the task is a file
# of the candidate, which the harness pins to the bytes it generates. Each step is checked by what it does, in the
# generated task and in the committed file alike, then both are pinned byte for byte.
function Test-W7BuildKitStep([string]$Text, [string]$Label, $Plan) {
    $lines = $Text.Split("`n")
    $image = "{{.Run.Registry}}/$($Plan.image.repository):{{.Values.tag}}"
    $steps = @(for ($i = 0; $i -lt $lines.Count; $i++) { if ($lines[$i].StartsWith('  - ', [StringComparison]::Ordinal)) { $i } })
    Assert ($lines.Count -ge 2 -and $lines[0] -ceq 'version: v1.1.0' -and $lines[1] -ceq 'steps:' -and $steps.Count -eq 2) "W7: the $Label is not a two-step v1.1.0 task"
    $build = $lines[$steps[0]..($steps[1] - 1)]
    $push = $lines[$steps[1]..($lines.Count - 1)]
    $words = $build[0].Split(' ')
    function Get-W7Flag([string]$Name) { $at = [Array]::IndexOf($words, $Name); if ($at -ge 0 -and $at + 1 -lt $words.Count) { $words[$at + 1] } else { $null } }
    Assert ($build[0].StartsWith('  - build: ', [StringComparison]::Ordinal) -and (Get-W7Flag '-t') -ceq $image -and $words[-1] -ceq '.') "W7: the $Label's first step does not build the run's image from the context: $($build[0])"
    Assert ((Get-W7Flag '--target') -ceq $Plan.image.target) "W7: the $Label's build step does not build the plan's target ($($Plan.image.target)): $($build[0])"
    Assert ((Get-W7Flag '--platform') -ceq $Plan.image.platform -and (Get-W7Flag '--file') -ceq $Plan.image.dockerfile) "W7: the $Label's build step does not build the plan's platform and Dockerfile: $($build[0])"
    # Decision 20(b) as amended (the coordinator, 2026-12-07): exactly the Dockerfile's release-publishing arguments, in order.
    $buildArgs = [Collections.Generic.List[string]]::new()
    for ($i = 0; $i -lt $words.Count; $i++) {
        if ([string]::Equals($words[$i], '--build-arg', [StringComparison]::Ordinal)) { $buildArgs.Add($(if ($i + 1 -lt $words.Count) { $words[$i + 1] } else { '' })) }
    }
    Assert ([string]::Equals(($buildArgs -join ' '), 'VLITE_IMAGE_TESTS=0 VLITE_IMAGE_BINS=shipped', [StringComparison]::Ordinal)) "W7: the $Label's build step does not build with decision 20(b)'s release arguments (--build-arg VLITE_IMAGE_TESTS=0 --build-arg VLITE_IMAGE_BINS=shipped, and no other): $($build[0])"
    $env = [Array]::IndexOf([string[]]$build, '    env:')
    Assert ($env -ge 1 -and $env + 1 -lt $build.Count -and $build[$env + 1] -ceq '      - DOCKER_BUILDKIT=1') "W7: the $Label's build step does not enable BuildKit (env DOCKER_BUILDKIT=1)"
    Assert ([Array]::IndexOf([string[]]$build, "    timeout: $script:VLiteS8ImageBuildTimeout") -ge 1) "W7: the $Label's build step is not bounded by the build timeout"
    Assert ($push.Count -ge 2 -and $push[0] -ceq '  - push:' -and $push[1] -ceq ('      - "' + $image + '"')) "W7: the $Label does not push exactly the image it builds"
}
function Test-W7BuildKitTask {
    $dockerfile = [IO.File]::ReadAllText((Join-Path $script:VLiteS8Repo 'Dockerfile'))
    $needs = @()
    if ($dockerfile.StartsWith('# syntax=', [StringComparison]::Ordinal)) { $needs += '# syntax=' }
    if ($dockerfile -cmatch '(?m)^RUN --mount=') { $needs += 'RUN --mount' }
    Assert ($needs.Count -gt 0) 'W7: the Dockerfile no longer needs BuildKit; revisit the image build task'
    # Decision 20(b) as amended (the coordinator, 2026-12-07): ACR run cc1 of the BuildKit task was OOM-killed compiling the
    # build stage's in-image tests on the default agent, so S8 builds with the Dockerfile's release-publishing arguments. The
    # build stage must still take both, with those values.
    $stage = [regex]::Match($dockerfile, '(?ms)^FROM source AS build\r?$(.*?)^FROM ')
    $stageText = if ($stage.Success) { $stage.Groups[1].Value } else { '' }
    Assert ($stageText -cmatch '(?m)^ARG VLITE_IMAGE_TESTS=' -and $stageText -cmatch '(?m)^ARG VLITE_IMAGE_BINS=' -and
        $stageText.Contains('elif [ "$VLITE_IMAGE_TESTS" != "0" ]') -and $stageText.Contains('shipped) shipped="')) 'W7: the Dockerfile''s build stage no longer takes VLITE_IMAGE_TESTS=0 and VLITE_IMAGE_BINS=shipped; revisit decision 20(b)''s build arguments'
    # The phase-1 plan itself carries them, so the task it generates is the committed one.
    $phase1 = New-W7ImagePlan
    Assert ([string]::Equals((@($phase1.image.buildArgs) -join ' '), 'VLITE_IMAGE_TESTS=0 VLITE_IMAGE_BINS=shipped', [StringComparison]::Ordinal)) "W7: the phase-1 plan does not carry decision 20(b)'s release arguments: $(@($phase1.image.buildArgs) -join ' ')"
    $plan = Copy-Doc $goldenPlan
    $plan.phase = 'image'
    $plan.image.registryName = 'vhas8' + $golden.runId + 'acr'
    $plan.image.buildArgs = $script:VLiteS8ImageBuildArgs
    $context = Join-Path ([IO.Path]::GetTempPath()) 'w7-context'
    $arguments = [string[]]@(Get-VLiteS8ImageBuildArguments $plan $context)
    Assert (($arguments[0..1] -join ' ') -ceq 'acr run') "W7: the Dockerfile needs BuildKit ($($needs -join ', ')), which az acr build's quick task never enables; the image build must run the BuildKit task, not az $($arguments[0..1] -join ' ')"
    $taskPath = 'deploy/azure-container-apps/ha/s8-image-build.yaml'
    Assert (($arguments -join ' ') -ceq ("acr run --registry $($plan.image.registryName) --resource-group vlite-ha-test-20261126 --subscription $script:VLiteS8Subscription " +
        "--platform linux/amd64 --timeout 14400 --no-logs --output json --file $taskPath --set tag=$($plan.image.tag) $context")) "W7: the image build's arguments differ: $($arguments -join ' ')"
    $generated = Get-VLiteS8ImageBuildTask $plan
    Test-W7BuildKitStep $generated 'generated task' $plan
    $committed = [IO.File]::ReadAllBytes((Join-Path $script:VLiteS8Repo $taskPath))
    Test-W7BuildKitStep ([Text.UTF8Encoding]::new($false).GetString($committed)) 'committed task' $plan
    Assert ([Convert]::ToBase64String($committed) -ceq [Convert]::ToBase64String([Text.UTF8Encoding]::new($false).GetBytes($generated))) "W7: the committed task ($taskPath) is not the generated task, byte for byte"
    Assert ($generated -ceq ("version: v1.1.0`nsteps:`n  - build: -t {{.Run.Registry}}/vlite-s8:{{.Values.tag}} --platform linux/amd64 --target api " +
        "--build-arg VLITE_IMAGE_TESTS=0 --build-arg VLITE_IMAGE_BINS=shipped --file Dockerfile .`n" +
        "    env:`n      - DOCKER_BUILDKIT=1`n    timeout: 14400`n  - push:`n      - `"{{.Run.Registry}}/vlite-s8:{{.Values.tag}}`"`n")) "W7: the generated task differs: $generated"
}
Test-W7BuildKitTask
Test-W7ReceiptBehaviour
if ($W7Only) { Write-Output "qualify-disposable-writer W7: $script:Checks checks passed"; return }
if ($W7Mutants) {
    $changes = @(
        @('M01', 's8-image.ps1', "ImageReceiptSchema = 'vlite.s8-image-receipt/3'", "ImageReceiptSchema = 'vlite.s8-image-receipt/2'"),
        @('M02', 's8-image.ps1', 'binary_sha256 = $Build.binary_sha256;', "binary_sha256 = ('00' * 32);"),
        @('M03', 's8-image.ps1', '.GetBytes((ConvertTo-VLiteS8Canonical $Receipt)))', '.GetBytes((ConvertTo-VLiteS8Canonical $Receipt) + "`n"))'),
        @('M04', 's8-image.ps1', "if (`$Value.Length -gt 4096 -or `$Value -cmatch '[^\x20-\x7e]')", 'if ($false)'),
        @('M05', 'qualify-disposable-writer.ps1', 'if (-not [string]::Equals($text, $canonical, [StringComparison]::Ordinal))', 'if ($false)'),
        @('M06', 'qualify-disposable-writer.ps1', '[string]::Equals($Receipt.binary_run_id, $Receipt.buildRunId, [StringComparison]::Ordinal)', '$false'),
        @('M07', 's8-image.ps1', '-Digest $shown.digest', '-Digest $Plan.image.tag'),
        @('M08', 's8-plan-commands.ps1', "`$hash = [string]::Equals(`$Plan.phase, 'image', [StringComparison]::Ordinal)", '$hash = $true'),
        @('M09', 's8-image.ps1', 'Read-VLiteS8BinaryHash -Status $hashRun.status -Log $log', "Read-VLiteS8BinaryHash -Status 'Succeeded' -Log `$log"),
        @('M10', 's8-image.ps1', '$captured.log = $output.Stdout', '$captured.log = $output.Stdout.Trim()'),
        # Batch 72c: the BuildKit task loses BuildKit, its target or its push, in the generator or in the committed file,
        # or the build stops pinning the worktree's task.
        @('M11', 's8-image.ps1', '$buildKit = "    env:`n      - DOCKER_BUILDKIT=1`n"', '$buildKit = ""'),
        @('M12', 's8-image.ps1', ' --target $($Plan.image.target)', ''),
        @('M13', 's8-image.ps1', '+ "    timeout: $script:VLiteS8ImageBuildTimeout`n" + $push)', '+ "    timeout: $script:VLiteS8ImageBuildTimeout`n")'),
        @('M14', 's8-image-build.yaml', "    env:`n      - DOCKER_BUILDKIT=1`n", ''),
        @('M15', 's8-image-build.yaml', ' --target api', ''),
        @('M16', 's8-image-build.yaml', "  - push:`n      - `"{{.Run.Registry}}/vlite-s8:{{.Values.tag}}`"`n", ''),
        @('M17', 's8-image.ps1', 'Assert-VLiteS8ImageBuildTask $Plan $worktree', '$null = $worktree'),
        # Decision 20(b) as amended (2026-12-07): each release argument dropped, altered or reordered, in the constant, the
        # generator or the committed file; the plan, the receipt or phase 2's admission losing them.
        @('M18', 'qualify-disposable-writer.ps1', "@('VLITE_IMAGE_TESTS=0', 'VLITE_IMAGE_BINS=shipped')", "@('VLITE_IMAGE_BINS=shipped')"),
        @('M19', 'qualify-disposable-writer.ps1', "@('VLITE_IMAGE_TESTS=0', 'VLITE_IMAGE_BINS=shipped')", "@('VLITE_IMAGE_TESTS=0')"),
        @('M20', 'qualify-disposable-writer.ps1', "@('VLITE_IMAGE_TESTS=0', 'VLITE_IMAGE_BINS=shipped')", "@('VLITE_IMAGE_TESTS=1', 'VLITE_IMAGE_BINS=shipped')"),
        @('M21', 'qualify-disposable-writer.ps1', "@('VLITE_IMAGE_TESTS=0', 'VLITE_IMAGE_BINS=shipped')", "@('VLITE_IMAGE_TESTS=0', 'VLITE_IMAGE_BINS=all')"),
        @('M30', 'qualify-disposable-writer.ps1', "@('VLITE_IMAGE_TESTS=0', 'VLITE_IMAGE_BINS=shipped')", "@('VLITE_IMAGE_BINS=shipped', 'VLITE_IMAGE_TESTS=0')"),
        @('M22', 's8-image.ps1', '$($Plan.image.target)$buildArgs --file', '$($Plan.image.target) --file'),
        @('M23', 's8-image.ps1', '" --build-arg $argument"', '" --build-arg=$argument"'),
        @('M24', 's8-image-build.yaml', ' --build-arg VLITE_IMAGE_TESTS=0', ''),
        @('M25', 's8-image-build.yaml', 'VLITE_IMAGE_BINS=shipped', 'VLITE_IMAGE_BINS=all'),
        @('M26', 'qualify-disposable-writer.ps1', '$buildArgs = $Receipt.buildArgs[$i] -is [string] -and [string]::Equals($Receipt.buildArgs[$i], $script:VLiteS8ImageBuildArgs[$i], [StringComparison]::Ordinal)', '$buildArgs = $true'),
        @('M27', 'qualify-disposable-writer.ps1', ' -and $Receipt.buildArgs.Count -eq $script:VLiteS8ImageBuildArgs.Count', ''),
        @('M28', 's8-image.ps1', 'buildArgs = @($Plan.image.buildArgs);', 'buildArgs = @();'),
        @('M29', 's8-image.ps1', "; buildArgs = @(`$script:VLiteS8ImageBuildArgs) }", ' }'),
        # Ruling 2 (2026-12-07): the log read loses its retry, its completion check or its bound (the three the coordinator
        # named), its wait, either anchor, its run ID or its case; a failed run's log is read; a log that never completes
        # is parsed; the plan lists a log read without its bound, or the scope admits one.
        @('M31', 's8-image.ps1', '$script:VLiteS8TaskLogReads = 12', '$script:VLiteS8TaskLogReads = 1'),
        @('M32', 's8-image.ps1', 'if (Test-VLiteS8TaskLogComplete $log $RunId) { return $log }', 'if ($log.Length -gt 0) { return $log }'),
        @('M33', 's8-image.ps1', '$read -le [int]$script:VLiteS8TaskLogReads; $read++', '$true; $read++'),
        @('M34', 's8-image.ps1', 'if ($read -gt 1) { & $script:VLiteS8TaskLogSleep', 'if ($false) { & $script:VLiteS8TaskLogSleep'),
        @('M35', 's8-image.ps1', "'\ARun ID: '", "'Run ID: '"),
        @('M36', 's8-image.ps1', "[0-9]+s\z'", "[0-9]+s'"),
        @('M37', 's8-image.ps1', '[regex]::Escape($RunId)', "'[A-Za-z0-9]+'"),
        @('M38', 's8-image.ps1', 'if ($line -cmatch $complete)', 'if ($line -match $complete)'),
        @('M39', 's8-image.ps1', "if (-not [string]::Equals(`$hashRun.status, 'Succeeded', [StringComparison]::Ordinal)) {", 'if ($false) {'),
        @('M40', 's8-image.ps1', 'throw $script:VLiteS8TaskLogIncomplete', 'return $log'),
        @('M41', 's8-plan-commands.ps1', '$hashLogs.when = $script:VLiteS8TaskLogWhen', '$null = $hashLogs'),
        @('M42', 's8-plan-commands.ps1', '$helpLogs.when = $script:VLiteS8TaskLogWhen', '$null = $helpLogs'),
        @('M43', 's8-plan-commands.ps1', '-not ($command.when -is [string] -and [string]::Equals($command.when, $script:VLiteS8TaskLogWhen, [StringComparison]::Ordinal))', '$false'),
        # Batch 73 (the coordinator's ruling after go-1b): the bound one read short or long, or the old 10-second wait.
        @('M44', 's8-image.ps1', '$script:VLiteS8TaskLogReads = 12', '$script:VLiteS8TaskLogReads = 11'),
        @('M45', 's8-image.ps1', '$script:VLiteS8TaskLogReads = 12', '$script:VLiteS8TaskLogReads = 13'),
        @('M46', 's8-image.ps1', '$script:VLiteS8TaskLogDelaySeconds = 15', '$script:VLiteS8TaskLogDelaySeconds = 10')
    )
    $root = Join-Path ([IO.Path]::GetTempPath()) ('vlite-w7-mutants-' + [guid]::NewGuid().ToString('N'))
    try {
        & git clone --quiet --local --no-hardlinks $script:VLiteS8Repo $root
        if ($LASTEXITCODE -ne 0) { throw 'W7 scratch clone failed' }
        $ha = Join-Path $root 'deploy\azure-container-apps\ha'
        Copy-Item -Path (Join-Path $PSScriptRoot '*.ps1') -Destination $ha -Force
        $shell = (Get-Process -Id $PID).Path
        foreach ($change in ((,@('M00', 's8-image.ps1', '', '')) + $changes)) {
            $path = Join-Path $ha $change[1]
            $source = [IO.File]::ReadAllText($path)
            try {
                if ([string]::Equals($change[0], 'M00', [StringComparison]::Ordinal)) { $mutated = $source + "`n# W7 comment-only control.`n" }
                else {
                    if ([regex]::Matches($source, [regex]::Escape($change[2])).Count -ne 1) { throw "W7 mutant $($change[0]) target is not unique" }
                    $mutated = $source.Replace($change[2], $change[3])
                    if ([string]::Equals($change[0], 'M09', [StringComparison]::Ordinal)) {
                        $mutated = $mutated.Replace("if (-not [string]::Equals(`$hashRun.status, 'Succeeded', [StringComparison]::Ordinal))", 'if ($false)')
                    }
                }
                [IO.File]::WriteAllText($path, $mutated, [Text.UTF8Encoding]::new($false))
                $process = [Diagnostics.Process]::new()
                $process.StartInfo.FileName = $shell
                $process.StartInfo.Arguments = '-NoProfile -NonInteractive -ExecutionPolicy Bypass -File "' + (Join-Path $ha 'qualify-disposable-writer.test.ps1') + '" -W7Only'
                $process.StartInfo.UseShellExecute = $false
                $process.StartInfo.RedirectStandardOutput = $true
                $process.StartInfo.RedirectStandardError = $true
                $null = $process.Start()
                $stdout = $process.StandardOutput.ReadToEndAsync()
                $stderr = $process.StandardError.ReadToEndAsync()
                $process.WaitForExit()
                $output = $stdout.Result + $stderr.Result
                $code = $process.ExitCode
                $process.Dispose()
                if ([string]::Equals($change[0], 'M00', [StringComparison]::Ordinal)) {
                    Assert ($code -eq 0) "M00 control failed: $output"
                    Write-Output 'M00 SURVIVED'
                } else {
                    Assert ($code -ne 0 -and $output -notmatch 'ParserError|Unexpected token|Missing closing') "$($change[0]) not behaviourally killed: $output"
                    Write-Output "$($change[0]) KILLED: $($output.Trim())"
                }
            } finally { [IO.File]::WriteAllText($path, $source, [Text.UTF8Encoding]::new($false)) }
        }
    } finally { if ([IO.Directory]::Exists($root)) { [IO.Directory]::Delete($root, $true) } }
    Write-Output "qualify-disposable-writer W7 mutants: $script:Checks checks passed"
    return
}
# h-wiring D3 (decision 35(h)): the seed's stdout is never parsed and nothing reads its staging receipt
# (<seed-id>.seed-publish-receipt.json): the binding step is its check. So no HA module's code names that file: any token
# that is not a comment and matches seed-publish-receipt or seed_publish_receipt fails D3. One pinned exception (the
# coordinator's ruling, 2026-12-06): s8-campaign.ps1 may hold the string token 'vlite.tenant-seed-publish-receipt/2',
# exactly once. That string is the schema of seed-receipt.json, the seed receipt that campaign-binding's product half
# carries and the campaign reads (S2's d511bed0): the binding step's own check, D3's designed path, not the staging file.
# Any other module, any other token, or a second occurrence still fails D3. D3 runs here, early, so -D3Only stops after
# it; -D3Mutants runs it against mutants.
$script:D3ExceptionModule = 's8-campaign.ps1'
$script:D3ExceptionToken = 'vlite.tenant-seed-publish-receipt/2'
function Get-StagingReceiptHits([object[]]$Modules) {
    # Each module is @{ Name; Text }. Returns each module:line that fails D3, in module and token order.
    $hits = [Collections.Generic.List[string]]::new()
    foreach ($module in $Modules) {
        $admitted = [Collections.Generic.List[string]]::new()
        $errors = $null
        foreach ($token in [Management.Automation.PSParser]::Tokenize([string]$module.Text, [ref]$errors)) {
            if ($token.Type -eq [Management.Automation.PSTokenType]::Comment -or $token.Content -notmatch 'seed-publish-receipt|seed_publish_receipt') { continue }
            $at = "$($module.Name):$($token.StartLine)"
            $exception = [string]::Equals($module.Name, $script:D3ExceptionModule, [StringComparison]::Ordinal)
            $exception = $exception -and $token.Type -eq [Management.Automation.PSTokenType]::String
            $exception = $exception -and [string]::Equals($token.Content, $script:D3ExceptionToken, [StringComparison]::Ordinal)
            if ($exception) { $admitted.Add($at) } else { $hits.Add($at) }
        }
        # Exactly once: a second occurrence fails, and so does the first.
        if ($admitted.Count -gt 1) { $hits.AddRange($admitted) }
    }
    return ,$hits.ToArray()
}
function Test-StagingReceiptBehaviour {
    $modules = @(Get-ChildItem -LiteralPath $PSScriptRoot -Filter '*.ps1' | Where-Object { $_.Name -notlike '*.test.ps1' -and $_.Name -notlike '*.test-helper.ps1' })
    Assert (@($modules | Where-Object { $_.Name -ceq 'qualify-disposable-writer.ps1' }).Count -eq 1) 'D3: the scan does not see qualify-disposable-writer.ps1'
    $hits = Get-StagingReceiptHits @(foreach ($module in $modules) { @{ Name = $module.Name; Text = [IO.File]::ReadAllText($module.FullName) } })
    Assert ($hits.Count -eq 0) "D3: an HA module reads the seed's staging receipt: $($hits -join ', ')"
    # The exception's bounds, on fixture modules: each case gives exactly these hits.
    $schema = "`$script:Schema = '$script:D3ExceptionToken'"
    $staging = '$path = "$seed.seed-publish-receipt.json"'
    foreach ($case in @(
        @('the schema in s8-campaign.ps1, once', @(, @('s8-campaign.ps1', $schema)), ''),
        @('a comment naming the staging file', @(, @('s8-cleanup.ps1', '# Nothing reads <seed-id>.seed-publish-receipt.json.')), ''),
        @('another module naming the staging file', @(@('s8-campaign.ps1', $schema), @('s8-cleanup.ps1', "`n$staging")), 's8-cleanup.ps1:2'),
        @('the schema in another module', @(, @('s8-campaign-seams.ps1', $schema)), 's8-campaign-seams.ps1:1'),
        @('the schema twice in s8-campaign.ps1', @(, @('s8-campaign.ps1', "$schema`n$schema")), 's8-campaign.ps1:1,s8-campaign.ps1:2'),
        @('the staging file beside the schema in s8-campaign.ps1', @(, @('s8-campaign.ps1', "$schema`n$staging")), 's8-campaign.ps1:2'),
        @('another receipt string in s8-campaign.ps1', @(, @('s8-campaign.ps1', "`$x = 'vlite.tenant-seed-publish-receipt/3'")), 's8-campaign.ps1:1'),
        @('the schema in capitals', @(, @('s8-campaign.ps1', "`$x = '$($script:D3ExceptionToken.ToUpperInvariant())'")), 's8-campaign.ps1:1'),
        @('the schema as a bare word', @(, @('s8-campaign.ps1', "Write-Output $script:D3ExceptionToken")), 's8-campaign.ps1:1'),
        @('a snake-case name', @(, @('s8-campaign.ps1', '$seed_publish_receipt = 1')), 's8-campaign.ps1:1'),
        @('the schema in a module named S8-Campaign.ps1', @(, @('S8-Campaign.ps1', $schema)), 'S8-Campaign.ps1:1')
    )) {
        $hits = Get-StagingReceiptHits @(foreach ($module in $case[1]) { @{ Name = $module[0]; Text = $module[1] } })
        Assert ([string]::Equals(($hits -join ','), $case[2], [StringComparison]::Ordinal)) "D3: $($case[0]) gives '$($hits -join ',')', not '$($case[2])'"
    }
}
Test-StagingReceiptBehaviour
if ($D3Only) { Write-Output "qualify-disposable-writer D3: $script:Checks checks passed"; return }
if ($D3Mutants) {
    # Each mutant runs -D3Only in a fresh process, in a scratch clone that holds this checkout's scripts. D01-D03 change HA
    # modules, so the real scan must fail; D04-D10 change D3 itself, so a fixture case or the real scan must fail; D00 is a
    # comment-only control, which must survive. Each edit is (file, the text it replaces or <append>, its replacement),
    # written with {D} for a dollar sign, so that no anchor here matches D3's own lines. The module edits stay inert when
    # loaded: D02 splits s8-campaign.ps1's string into two tokens with the same value, and no edit reads a variable.
    $changes = @(
        @('D00', @(, @('s8-campaign-seams.ps1', '<append>', '# D3 control: nothing here reads <seed-id>.seed-publish-receipt.json.'))),
        @('D01', @(, @('s8-campaign-seams.ps1', '<append>', "{D}script:VLiteS8D3Probe = '<seed-id>.seed-publish-receipt.json'"))),
        @('D02', @(@('s8-campaign.ps1', "'vlite.tenant-seed-publish-receipt/2'", "('vlite.tenant-seed' + '-publish-receipt/2')"),
            @('s8-campaign-seams.ps1', '<append>', "{D}script:VLiteS8D3Moved = 'vlite.tenant-seed-publish-receipt/2'"))),
        @('D03', @(, @('s8-campaign.ps1', '<append>', "{D}script:VLiteS8D3Second = 'vlite.tenant-seed-publish-receipt/2'"))),
        # The exception widened to the whole module.
        @('D04', @(, @('qualify-disposable-writer.test.ps1', 'if ({D}exception) { {D}admitted.Add({D}at) }',
            'if ([string]::Equals({D}module.Name, {D}script:D3ExceptionModule, [StringComparison]::Ordinal)) { {D}admitted.Add({D}at) }'))),
        # The exception removed: D3 as it was before the ruling.
        @('D05', @(, @('qualify-disposable-writer.test.ps1', 'if ({D}exception) { {D}admitted.Add({D}at) }', 'if ({D}false) { {D}admitted.Add({D}at) }'))),
        @('D06', @(, @('qualify-disposable-writer.test.ps1', 'if ({D}admitted.Count -gt 1) { {D}hits.AddRange({D}admitted) }', ''))),
        @('D07', @(, @('qualify-disposable-writer.test.ps1', '[string]::Equals({D}token.Content, {D}script:D3ExceptionToken, [StringComparison]::Ordinal)',
            '[string]::Equals({D}token.Content, {D}script:D3ExceptionToken, [StringComparison]::OrdinalIgnoreCase)'))),
        @('D08', @(, @('qualify-disposable-writer.test.ps1', '{D}exception -and {D}token.Type -eq [Management.Automation.PSTokenType]::String', '{D}exception -and {D}true'))),
        @('D09', @(, @('qualify-disposable-writer.test.ps1', '[string]::Equals({D}module.Name, {D}script:D3ExceptionModule, [StringComparison]::Ordinal)',
            '[string]::Equals({D}module.Name, {D}script:D3ExceptionModule, [StringComparison]::OrdinalIgnoreCase)'))),
        # The pattern narrowed, which the ruling forbids.
        @('D10', @(, @('qualify-disposable-writer.test.ps1', "{D}token.Content -notmatch 'seed-publish-receipt|seed_publish_receipt'",
            "{D}token.Content -notmatch 'seed-publish-receipt'")))
    )
    $root = Join-Path ([IO.Path]::GetTempPath()) ('vlite-s8-d3-mutants-' + [guid]::NewGuid().ToString('N'))
    try {
        & git clone --quiet --local --no-hardlinks $script:VLiteS8Repo $root
        if ($LASTEXITCODE -ne 0) { throw 'D3 scratch clone failed' }
        $ha = Join-Path $root 'deploy\azure-container-apps\ha'
        Copy-Item -Path (Join-Path $PSScriptRoot '*.ps1') -Destination $ha -Force
        $shell = (Get-Process -Id $PID).Path
        foreach ($change in $changes) {
            $originals = @{}
            try {
                foreach ($edit in $change[1]) {
                    $path = Join-Path $ha $edit[0]
                    $source = [IO.File]::ReadAllText($path)
                    if (-not $originals.ContainsKey($path)) { $originals[$path] = $source }
                    $find = $edit[1].Replace('{D}', '$')
                    $replace = $edit[2].Replace('{D}', '$')
                    if ([string]::Equals($find, '<append>', [StringComparison]::Ordinal)) { $mutated = $source + "`n" + $replace + "`n" }
                    else {
                        if ([regex]::Matches($source, [regex]::Escape($find)).Count -ne 1) { throw "D3 mutant $($change[0]) target is not unique in $($edit[0])" }
                        $mutated = $source.Replace($find, $replace)
                    }
                    [IO.File]::WriteAllText($path, $mutated, [Text.UTF8Encoding]::new($false))
                }
                # As W7's: a process object, so Windows PowerShell does not turn the child's stderr into a terminating error.
                $process = [Diagnostics.Process]::new()
                $process.StartInfo.FileName = $shell
                $process.StartInfo.Arguments = '-NoProfile -NonInteractive -ExecutionPolicy Bypass -File "' + (Join-Path $ha 'qualify-disposable-writer.test.ps1') + '" -D3Only'
                $process.StartInfo.UseShellExecute = $false
                $process.StartInfo.RedirectStandardOutput = $true
                $process.StartInfo.RedirectStandardError = $true
                $null = $process.Start()
                $stdout = $process.StandardOutput.ReadToEndAsync()
                $stderr = $process.StandardError.ReadToEndAsync()
                $process.WaitForExit()
                $output = $stdout.Result + $stderr.Result
                $code = $process.ExitCode
                $process.Dispose()
                if ([string]::Equals($change[0], 'D00', [StringComparison]::Ordinal)) {
                    Assert ($code -eq 0) "D00 control failed: $output"
                    Write-Output 'D00 SURVIVED'
                } else {
                    Assert ($code -ne 0 -and $output.Contains('D3: ') -and $output -notmatch 'ParserError|Unexpected token|Missing closing') "$($change[0]) not behaviourally killed: $output"
                    Write-Output "$($change[0]) KILLED: $(($output -split 'D3: ')[-1].Trim())"
                }
            } finally { foreach ($path in @($originals.Keys)) { [IO.File]::WriteAllText($path, $originals[$path], [Text.UTF8Encoding]::new($false)) } }
        }
    } finally {
        if ([IO.Directory]::Exists($root)) {
            foreach ($file in [IO.Directory]::EnumerateFiles($root, '*', [IO.SearchOption]::AllDirectories)) {
                [IO.File]::SetAttributes($file, [IO.FileAttributes]::Normal)
            }
            [IO.Directory]::Delete($root, $true)
        }
    }
    Write-Output "qualify-disposable-writer D3 mutants: $script:Checks checks passed"
    return
}
# L1-F2: no inherited GIT_* variable reaches the harness's git (Invoke-VLiteS8Git), and the checkout whose HEAD and status
# Get-VLiteS8LocalState reads is the harness's own. Every case is recorded before the one assertion, so a run against the
# pre-change harness lists each one it fails. -GitEnvOnly stops after these; -GitEnvMutants runs them against mutants.
function Test-GitEnvironmentBehaviour {
    $failures = [Collections.Generic.List[string]]::new()
    function Expect-L1([bool]$Value, [string]$Label) { $script:Checks++; if (-not $Value) { $failures.Add($Label) } }
    function Get-L1Message([scriptblock]$Action) { try { $null = & $Action; return '' } catch { return $_.Exception.Message } }
    function Set-L1Variable([string]$Name, [string]$Value) { [Environment]::SetEnvironmentVariable($Name, $Value, 'Process') }
    function Clear-L1Variable([string]$Name) { [Environment]::SetEnvironmentVariable($Name, [NullString]::Value, 'Process') }
    $windows = [int][Environment]::OSVersion.Platform -eq [int][PlatformID]::Win32NT
    $saved = @{}
    foreach ($entry in @([Environment]::GetEnvironmentVariables('Process').GetEnumerator())) {
        $name = [string]$entry.Key
        if ($name.ToUpperInvariant().StartsWith('GIT_', [StringComparison]::Ordinal)) { $saved[$name] = [string]$entry.Value }
    }
    foreach ($name in @($saved.Keys)) { Clear-L1Variable $name }
    $repo = $script:VLiteS8Repo
    $root = Join-Path ([IO.Path]::GetTempPath()) ('vlite-s8-gitenv-' + [guid]::NewGuid().ToString('N'))
    $null = [IO.Directory]::CreateDirectory($root)
    $junction = Join-Path $root 'junction to the checkout'
    try {
        $own = Get-VLiteS8LocalState
        $foreign = Join-Path $root 'foreign repository'
        & git -c init.defaultBranch=foreign init -q $foreign
        & git -C $foreign -c user.name=s8-foreign -c user.email=s8-foreign@invalid -c commit.gpgsign=false -c "core.hooksPath=$foreign/no-hooks" commit -q --allow-empty --no-verify -m foreign
        $foreignHead = [string](& git -C $foreign rev-parse HEAD)
        Expect-L1 ($foreignHead -cmatch '\A[0-9a-f]{40}\z' -and $foreignHead -cne $own.head) 'the foreign fixture has a HEAD of its own'
        $foreignGit = Join-Path $foreign '.git'
        # The reviewer's reproduction: an inherited GIT_DIR (and GIT_WORK_TREE) names another clean checkout.
        $redirects = [ordered]@{
            'GIT_DIR and GIT_WORK_TREE' = @{ GIT_DIR = $foreignGit; GIT_WORK_TREE = $foreign }
            'GIT_DIR' = @{ GIT_DIR = $foreignGit }
        }
        if ($windows) { $redirects['git_dir, in lower case'] = @{ git_dir = $foreignGit } }
        foreach ($case in $redirects.Keys) {
            $set = $redirects[$case]
            foreach ($name in $set.Keys) { Set-L1Variable $name $set[$name] }
            $script:L1State = $null
            try { $message = Get-L1Message { $script:L1State = Get-VLiteS8LocalState } }
            finally { foreach ($name in $set.Keys) { Clear-L1Variable $name } }
            Expect-L1 ($message -ceq '' -and $script:L1State.head -ceq $own.head -and $script:L1State.dirty -eq $own.dirty) `
                "$case gives another checkout's state ($message$($script:L1State.head))"
        }
        Set-L1Variable 'GIT_ALTERNATE_OBJECT_DIRECTORIES' (Join-Path $foreignGit 'objects')
        try { $message = Get-L1Message { Invoke-VLiteS8Git @('cat-file', '-e', $foreignHead) } }
        finally { Clear-L1Variable 'GIT_ALTERNATE_OBJECT_DIRECTORIES' }
        Expect-L1 ($message -cne '') 'GIT_ALTERNATE_OBJECT_DIRECTORIES lends the harness the foreign objects'
        # Each variable alone, observed in the environment git passes on, as in s8-go.test.ps1: the coordinator's list, git's
        # own (git rev-parse --local-env-vars) and two in other letter cases. A marker in its value must not reach git.
        $gitOwn = @(& git -C $repo rev-parse --local-env-vars)
        Expect-L1 ($LASTEXITCODE -eq 0 -and $gitOwn.Count -gt 0) 'git lists its local environment variables'
        $names = [Collections.Generic.List[string]]::new()
        foreach ($name in (@('GIT_DIR', 'GIT_WORK_TREE', 'GIT_INDEX_FILE', 'GIT_OBJECT_DIRECTORY', 'GIT_ALTERNATE_OBJECT_DIRECTORIES',
                'GIT_COMMON_DIR', 'GIT_NAMESPACE', 'GIT_CEILING_DIRECTORIES', 'GIT_CONFIG', 'GIT_CONFIG_GLOBAL', 'GIT_CONFIG_SYSTEM',
                'GIT_CONFIG_NOSYSTEM', 'GIT_CONFIG_PARAMETERS', 'GIT_CONFIG_COUNT', 'GIT_CONFIG_KEY_0', 'GIT_CONFIG_VALUE_0',
                'GIT_EXEC_PATH', 'GIT_REPLACE_REF_BASE', 'GIT_NO_REPLACE_OBJECTS') + $gitOwn + @('git_dir', 'Git_Config_Parameters'))) {
            if (-not $names.Contains([string]$name)) { $names.Add([string]$name) }
        }
        Set-L1Variable 'S8_L1_PROBE' 'inherited'
        $number = 0
        foreach ($name in $names) {
            $number++
            $marker = 's8l1marker' + $number + 'x' + [guid]::NewGuid().ToString('N')
            Set-L1Variable $name (Join-Path $root $marker)
            $script:L1Dump = ''
            try { $message = Get-L1Message { $script:L1Dump = Invoke-VLiteS8Git @('-c', 'alias.s8env=!env', 's8env') } }
            finally { Clear-L1Variable $name }
            # GIT_PREFIX: git sets it itself for an alias, so this cannot show it inherited (s8-go.test.ps1's unit case does).
            if ([string]::Equals($name, 'GIT_PREFIX', [StringComparison]::Ordinal)) { continue }
            Expect-L1 ($message -ceq '' -and $script:L1Dump.Contains('S8_L1_PROBE=inherited') -and -not $script:L1Dump.Contains($marker)) "$name reaches git"
        }
        # The build runner (s8-build.ps1) starts its steps with this process's environment: a git step's git gets no
        # GIT_* variable either, and each is restored after the step. Its own redirect: GIT_DIR names the foreign
        # repository.
        $number = 0
        foreach ($name in $names) {
            $number++
            if ([string]::Equals($name, 'GIT_PREFIX', [StringComparison]::Ordinal)) { continue }
            $marker = 's8l1build' + $number + 'x' + [guid]::NewGuid().ToString('N')
            Set-L1Variable $name (Join-Path $root $marker)
            $script:L1Build = $null
            try {
                $message = Get-L1Message { $script:L1Build = & $script:VLiteS8BuildRunner 'git' @('-C', $repo, '-c', 'alias.s8env=!env', 's8env') $repo @() }
                $after = [Environment]::GetEnvironmentVariable($name)
            } finally { Clear-L1Variable $name }
            $dump = if ($null -eq $script:L1Build) { '' } else { [string]$script:L1Build.Stdout }
            Expect-L1 ($message -ceq '' -and $script:L1Build.ExitCode -eq 0 -and $dump.Contains('S8_L1_PROBE=inherited') -and -not $dump.Contains($marker)) "$name reaches the build runner's git"
            Expect-L1 ([string]::Equals($after, (Join-Path $root $marker), [StringComparison]::Ordinal)) "$name is not restored after the build runner's git"
        }
        Set-L1Variable 'GIT_DIR' $foreignGit
        $script:L1Build = $null
        try { $message = Get-L1Message { $script:L1Build = & $script:VLiteS8BuildRunner 'git' @('-C', $repo, 'rev-parse', 'HEAD') $repo @() } }
        finally { Clear-L1Variable 'GIT_DIR' }
        $head = if ($null -eq $script:L1Build) { '' } else { ([string]$script:L1Build.Stdout).Trim() }
        Expect-L1 ($message -ceq '' -and $head -ceq $own.head) "GIT_DIR redirects the build runner's git ($message$head)"
        # Any step, not only git's: a tool a step runs may start git itself.
        Set-L1Variable 'GIT_DIR' $foreignGit
        $script:L1Build = $null
        try {
            $message = Get-L1Message { $script:L1Build = & $script:VLiteS8BuildRunner (Get-Process -Id $PID).Path @('-NoProfile', '-NonInteractive', '-Command',
                "[Console]::Out.Write('git_dir=' + [Environment]::GetEnvironmentVariable('GIT_DIR'))") $repo @() }
        } finally { Clear-L1Variable 'GIT_DIR' }
        $dump = if ($null -eq $script:L1Build) { '' } else { ([string]$script:L1Build.Stdout).Trim() }
        Expect-L1 ($message -ceq '' -and $script:L1Build.ExitCode -eq 0 -and $dump -ceq 'git_dir=') "GIT_DIR reaches a build step's tool ($message$dump)"
        Clear-L1Variable 'S8_L1_PROBE'
        # The checkout git reads from the harness's directory is that directory's own: not a checkout above it, nor a link's target.
        try {
            $script:VLiteS8Repo = Join-Path $repo 'deploy'
            $message = Get-L1Message { $null = Get-VLiteS8LocalState }
            Expect-L1 ($message -clike "git's checkout * is not the harness checkout *") "a subdirectory of the checkout gives the checkout's state ($message)"
            $script:VLiteS8Repo = $foreign
            $message = Get-L1Message { $script:L1State = Get-VLiteS8LocalState }
            Expect-L1 ($message -ceq '' -and $script:L1State.head -ceq $foreignHead) "a checkout named as the harness's own is refused ($message)"
            if ($windows) {
                foreach ($spelling in @(($repo + '\'), $repo.ToUpperInvariant())) {
                    $script:VLiteS8Repo = $spelling
                    $message = Get-L1Message { $script:L1State = Get-VLiteS8LocalState }
                    Expect-L1 ($message -ceq '' -and $script:L1State.head -ceq $own.head) "the checkout spelled $spelling is refused ($message)"
                }
                $null = & $env:ComSpec /c "mklink /J `"$junction`" `"$repo`"" 2>&1
                Expect-L1 ($LASTEXITCODE -eq 0) 'the junction fixture exists'
                $script:VLiteS8Repo = $junction
                $message = Get-L1Message { $null = Get-VLiteS8LocalState }
                Expect-L1 ($message -clike "git's checkout * is not the harness checkout *") "a junction to the checkout gives the checkout's state ($message)"
            }
        } finally { $script:VLiteS8Repo = $repo }
    } finally {
        Clear-L1Variable 'S8_L1_PROBE'
        foreach ($name in @($saved.Keys)) { Set-L1Variable $name $saved[$name] }
        if ([IO.Directory]::Exists($junction)) { [IO.Directory]::Delete($junction) }
        foreach ($file in [IO.Directory]::EnumerateFiles($root, '*', [IO.SearchOption]::AllDirectories)) {
            [IO.File]::SetAttributes($file, [IO.FileAttributes]::Normal)
        }
        [IO.Directory]::Delete($root, $true)
    }
    Assert ($failures.Count -eq 0) "L1-F2: $($failures -join '; ')"
}
Test-GitEnvironmentBehaviour
if ($GitEnvOnly) { Write-Output "qualify-disposable-writer git environment: $script:Checks checks passed"; return }
if ($GitEnvMutants) {
    # Each mutant runs -GitEnvOnly in a fresh process, in a scratch clone that holds this checkout's scripts.
    $changes = @(
        @('Q01', 'qualify-disposable-writer.ps1', '    Clear-VLiteS8GitEnvironment $info', ''),
        @('Q02', 'qualify-disposable-writer.ps1', "    if (-not (Test-VLiteS8GitTopLevel `$top `$script:VLiteS8Repo)) { throw `"git's checkout `$top is not the harness checkout `$script:VLiteS8Repo`" }", ''),
        @('Q03', 'qualify-disposable-writer.ps1', 'Test-VLiteS8GitTopLevel $top $script:VLiteS8Repo', 'Test-VLiteS8GitTopLevel $top $top'),
        # The build runner (s8-build.ps1) keeps every inherited GIT_* variable.
        @('Q04', 's8-build.ps1', '{ $names.Add([string]$name) }', '{ }')
    )
    $root = Join-Path ([IO.Path]::GetTempPath()) ('vlite-s8-gitenv-mutants-' + [guid]::NewGuid().ToString('N'))
    try {
        & git clone --quiet --local --no-hardlinks $script:VLiteS8Repo $root
        if ($LASTEXITCODE -ne 0) { throw 'L1-F2 scratch clone failed' }
        $ha = Join-Path $root 'deploy\azure-container-apps\ha'
        Copy-Item -Path (Join-Path $PSScriptRoot '*.ps1') -Destination $ha -Force
        $shell = (Get-Process -Id $PID).Path
        foreach ($change in ((,@('Q00', 'qualify-disposable-writer.ps1', '', '')) + $changes)) {
            $path = Join-Path $ha $change[1]
            $source = [IO.File]::ReadAllText($path)
            try {
                if ([string]::Equals($change[0], 'Q00', [StringComparison]::Ordinal)) { $mutated = $source + "`n# L1-F2 comment-only control.`n" }
                else {
                    if ([regex]::Matches($source, [regex]::Escape($change[2])).Count -ne 1) { throw "L1-F2 mutant $($change[0]) target is not unique" }
                    $mutated = $source.Replace($change[2], $change[3])
                }
                [IO.File]::WriteAllText($path, $mutated, [Text.UTF8Encoding]::new($false))
                # As W7's: a process object, so Windows PowerShell does not turn the child's stderr into a terminating error.
                $process = [Diagnostics.Process]::new()
                $process.StartInfo.FileName = $shell
                $process.StartInfo.Arguments = '-NoProfile -NonInteractive -ExecutionPolicy Bypass -File "' + (Join-Path $ha 'qualify-disposable-writer.test.ps1') + '" -GitEnvOnly'
                $process.StartInfo.UseShellExecute = $false
                $process.StartInfo.RedirectStandardOutput = $true
                $process.StartInfo.RedirectStandardError = $true
                $null = $process.Start()
                $stdout = $process.StandardOutput.ReadToEndAsync()
                $stderr = $process.StandardError.ReadToEndAsync()
                $process.WaitForExit()
                $output = $stdout.Result + $stderr.Result
                $code = $process.ExitCode
                $process.Dispose()
                if ([string]::Equals($change[0], 'Q00', [StringComparison]::Ordinal)) {
                    Assert ($code -eq 0) "Q00 control failed: $output"
                    Write-Output 'Q00 SURVIVED'
                } else {
                    Assert ($code -ne 0 -and $output.Contains('L1-F2: ')) "$($change[0]) not behaviourally killed: $output"
                    Write-Output "$($change[0]) KILLED: $(($output -split 'L1-F2: ')[-1].Trim())"
                }
            } finally { [IO.File]::WriteAllText($path, $source, [Text.UTF8Encoding]::new($false)) }
        }
    } finally {
        if ([IO.Directory]::Exists($root)) {
            foreach ($file in [IO.Directory]::EnumerateFiles($root, '*', [IO.SearchOption]::AllDirectories)) {
                [IO.File]::SetAttributes($file, [IO.FileAttributes]::Normal)
            }
            [IO.Directory]::Delete($root, $true)
        }
    }
    Write-Output "qualify-disposable-writer git environment mutants: $script:Checks checks passed"
    return
}
# Batch 73 (the coordinator's rulings, option A): -Mode Plan lists the campaign's own requests (S2's
# Get-VLiteS8CampaignCommands) under their own scope (Assert-VLiteS8CommandScope -Campaign). It admits exactly the
# campaign's 18 query templates: w0's three console reads and the six xfer and stage refusal lines, which are exactly what
# S3's ReadConsole sends, then the nine work, stage and suffix output reads. It also admits w0's and gw's revision reads,
# and the revision actions of the campaign's faults on w0 only. A template fills in only its timespan and, for a job's
# read, its execution's name, so no run-time value can widen a query; and the scope never takes S2's own templates. These
# cases run over a phase-2 plan built from the run's own tables, as New-VLiteS8Plan builds them; the main suite checks
# that the real Plan output's campaign passes. Every case is recorded before the one assertion, so a run against the
# pre-change harness lists each one it fails. -CampaignScopeOnly stops after these; -CampaignScopeMutants runs them
# against mutants.
function Test-CampaignScopeBehaviour {
    $failures = [Collections.Generic.List[string]]::new()
    function Expect-C73([bool]$Value, [string]$Label) { $script:Checks++; if (-not $Value) { $failures.Add($Label) } }
    function Refuses-C73([scriptblock]$Action, [string]$Pattern, [string]$Label) {
        $message = $null
        try { & $Action | Out-Null } catch { $message = $_.Exception.Message }
        Expect-C73 ($null -ne $message -and $message -cmatch $Pattern) "$Label (wanted /$Pattern/, got '$message')"
    }
    $widen = '\Athe campaign''s query templates could widen a query\z'
    $runId = $golden.runId
    $ids = Get-VLiteS8RunIds $runId
    $actor = @{ objectId = (New-VLiteS8Guid 'c73-run-actor'); principalType = 'User' }
    $plan = @{ runId = $runId; subscriptionId = $script:VLiteS8Subscription; resourceGroup = $script:VLiteS8Group
        environmentId = $script:VLiteS8EnvironmentId; logWorkspaceCustomerId = (New-VLiteS8Guid 'c73-workspace')
        resources = (Get-VLiteS8PlanResources $runId); grants = (Get-VLiteS8PlanGrants $runId $actor); runActor = $actor
        imports = @{ $ids.registry = @{ planSha256 = ('ab' * 32) } }; driverSteps = (Get-VLiteS8DriverSteps $runId)
        requestSteps = (Get-VLiteS8RequestSteps $runId); image = @{ reference = "$($ids.loginServer)/vlite-s8@sha256:$('cd' * 32)"
            digest = "sha256:$('cd' * 32)"; loginServer = $ids.loginServer; registryId = $ids.registry } }
    $phaseOne = New-W7ImagePlan
    $campaign = Get-VLiteS8CampaignCommands $plan
    $named = Get-VLiteS8CampaignQueryUrls $plan
    $urls = @()
    try { $urls = Get-VLiteS8CampaignScopeQueryUrls $plan } catch { $failures.Add("C73 the plan's templates refuse: $($_.Exception.Message)") }
    # The templates: the campaign's 18 (S2's set), ReadConsole's nine first, and the only Log Analytics reads it lists.
    $listed = @($campaign | Where-Object { $_.Contains('url') -and $_.url.StartsWith("$script:VLiteS8LogHost/", [StringComparison]::Ordinal) } | ForEach-Object { $_.url } | Select-Object -Unique)
    Expect-C73 ($urls.Count -eq 18 -and (@($urls | Sort-Object) -join "`n") -ceq (@($named.Values | Sort-Object) -join "`n") -and
        (@($listed | Sort-Object) -join "`n") -ceq (@($urls | Sort-Object) -join "`n")) "C73 the templates are not the campaign's 18 query reads ($($urls.Count))"
    Expect-C73 (((Get-VLiteS8CampaignConsoleQueryUrls $plan) -join "`n") -ceq (@($urls | Select-Object -First 9) -join "`n")) 'C73 ReadConsole''s nine reads are not the first templates'
    for ($index = 0; $index -lt $urls.Count; $index++) {
        $url = [string]$urls[$index]
        $executions = ([regex]::Matches($url, [regex]::Escape($script:VLiteS8ExecutionPlaceholder))).Count
        $rest = $url.Replace($script:VLiteS8ExecutionPlaceholder, '').Replace($script:VLiteS8TimespanPlaceholder, '')
        Expect-C73 ($url.EndsWith("&timespan=$script:VLiteS8TimespanPlaceholder", [StringComparison]::Ordinal) -and
            ([regex]::Matches($url, [regex]::Escape($script:VLiteS8TimespanPlaceholder))).Count -eq 1 -and $executions -eq [int]($index -ge 3) -and
            $rest.IndexOfAny([char[]]@('<', '>')) -lt 0) "C73 template $index has another placeholder than its timespan and, for a job's read, its execution"
    }
    # The scope: the campaign passes only under -Campaign, and a list is the rehearsal's or the campaign's.
    $outcome = 'passed'
    try { Assert-VLiteS8CommandScope $plan $campaign -Campaign } catch { $outcome = $_.Exception.Message }
    Expect-C73 ($outcome -ceq 'passed') "C73 the campaign's $($campaign.Count) commands refuse under -Campaign: $outcome"
    Refuses-C73 { Assert-VLiteS8CommandScope $plan $campaign } 'queries beyond' 'C73 the campaign without -Campaign'
    Refuses-C73 { Assert-VLiteS8CommandScope $plan $campaign -Rehearsal } 'queries beyond' 'C73 the campaign under -Rehearsal'
    Refuses-C73 { Assert-VLiteS8CommandScope $plan $campaign -Rehearsal -Campaign } '\Aa command list is the rehearsal''s or the campaign''s, not both\z' 'C73 both scopes at once'
    $provider = "/subscriptions/$script:VLiteS8Subscription/resourceGroups/$script:VLiteS8Group/providers"
    $w0 = $ids.apps['w0']
    $gw = $ids.apps['gw']
    $xfer = "vha-s8-$runId-drv-xfer-0"
    $work = "vha-s8-$runId-drv-work-0"
    $restart = New-VLiteS8ArmCommand 'run' 'S8-01' 'POST' "$w0/revisions/$script:VLiteS8RevisionPlaceholder/restart?api-version=2024-03-01" 'revision-restart'
    $changed = {
        param([string]$Name, [string]$Old, [string]$New)
        $url = $named[$Name]
        if ($url.IndexOf($Old, [StringComparison]::Ordinal) -lt 0) { throw "fixture: $Name has no '$Old'" }
        New-VLiteS8UrlCommand 'run' 'S8-03' 'GET' $url.Replace($Old, $New) 'console'
    }
    $original = @($script:VLiteS8Originals | Where-Object { $_.type -ceq 'Microsoft.App/containerApps' })[0].id
    foreach ($case in @(
        @($plan, 'w0''s console with markers no read takes', (New-VLiteS8UrlCommand 'run' 'S8-02' 'GET' (Get-VLiteS8CampaignQueryUrl $plan (Get-VLiteS8CampaignConsoleQuery "vha-s8-$runId-w0" @($script:VLiteS8CampaignMarkers.admission, $script:VLiteS8CampaignMarkers.witness)) '') 'console'), 'queries beyond'),
        @($plan, 'gw''s console', (& $changed 'w0-console' "vha-s8-$runId-w0" "vha-s8-$runId-gw"), 'queries beyond'),
        @($plan, 'w0''s console on another workspace', (& $changed 'w0-console' $plan.logWorkspaceCustomerId '00000000-0000-4000-8000-000000000000'), 'queries beyond'),
        @($plan, 'w0''s console with its timespan fixed', (& $changed 'w0-console' $script:VLiteS8TimespanPlaceholder 'P30D'), 'queries beyond'),
        @($plan, 'w0''s console with its app a placeholder', (& $changed 'w0-console' "vha-s8-$runId-w0" $script:VLiteS8ExecutionPlaceholder), 'queries beyond'),
        @($plan, 'xfer''s refusal line on work''s job', (& $changed "$xfer-refusal" $xfer $work), 'queries beyond'),
        @($plan, 'a refusal line of another run''s job', (& $changed "$xfer-refusal" $runId 'ffffffffffff'), 'queries beyond'),
        @($plan, 'a refusal line whose job is a placeholder too', (& $changed "$xfer-refusal" "%27$xfer%27" "%27$($script:VLiteS8ExecutionPlaceholder)%27"), 'queries beyond'),
        @($plan, 'every line of a refusal''s execution', (New-VLiteS8UrlCommand 'run' 'S8-03' 'GET' (Get-VLiteS8CampaignQueryUrl $plan (Get-VLiteS8LogLineQuery $xfer "$xfer-0") "$xfer-0") 'refusal-line'), 'queries beyond'),
        @($plan, 'work''s output read for stage''s line', (New-VLiteS8UrlCommand 'run' 'S8-03' 'GET' (Get-VLiteS8CampaignQueryUrl $plan (Get-VLiteS8LogQuery $work "$work-0" @($script:VLiteS8CampaignStageMarker)) "$work-0") 'output'), 'queries beyond'),
        @($plan, 'work''s output read for two lines', (New-VLiteS8UrlCommand 'run' 'S8-03' 'GET' (Get-VLiteS8CampaignQueryUrl $plan (Get-VLiteS8LogQuery $work "$work-0" @($script:VLiteS8CampaignWorkMarker, $script:VLiteS8CampaignStageMarker)) "$work-0") 'output'), 'queries beyond'),
        @($plan, 'an output read of xfer''s job', (New-VLiteS8UrlCommand 'run' 'S8-03' 'GET' (Get-VLiteS8CampaignQueryUrl $plan (Get-VLiteS8LogQuery $xfer "$xfer-0" @($script:VLiteS8CampaignWorkMarker)) "$xfer-0") 'output'), 'queries beyond'),
        @($plan, 'the revisions of an original app', (New-VLiteS8ArmCommand 'run' 'S8-01' 'GET' "$original/revisions?api-version=2024-03-01" 'revisions'), 'reads beyond'),
        @($plan, 'the reader''s replicas', (New-VLiteS8ArmCommand 'run' 'S8-01' 'GET' "$provider/Microsoft.App/containerApps/vha-s8-$runId-rd/revisions/$script:VLiteS8RevisionPlaceholder/replicas?api-version=2024-03-01" 'replicas'), 'reads beyond'),
        @($plan, 'a named revision''s replicas', (New-VLiteS8ArmCommand 'run' 'S8-01' 'GET' "$w0/revisions/vha-s8-$runId-w0--r1a2b3c/replicas?api-version=2024-03-01" 'replicas'), 'reads beyond'),
        @($plan, 'a revision action on gw', (New-VLiteS8ArmCommand 'run' 'S8-01' 'POST' "$gw/revisions/$script:VLiteS8RevisionPlaceholder/restart?api-version=2024-03-01" 'revision-restart'), 'revision action beyond'),
        @($plan, 'a revision action on a named revision', (New-VLiteS8ArmCommand 'run' 'S8-01' 'POST' "$w0/revisions/vha-s8-$runId-w0--r1a2b3c/restart?api-version=2024-03-01" 'revision-restart'), 'revision action beyond'),
        @($plan, 'a revision action in another case', (New-VLiteS8ArmCommand 'run' 'S8-01' 'POST' "$w0/revisions/$script:VLiteS8RevisionPlaceholder/Restart?api-version=2024-03-01" 'revision-restart'), 'revision action beyond'),
        @($plan, 'a revision action under /Revisions/', (New-VLiteS8ArmCommand 'run' 'S8-01' 'POST' "$w0/Revisions/$script:VLiteS8RevisionPlaceholder/restart?api-version=2024-03-01" 'revision-restart'), 'revision action beyond'),
        @($plan, 'a revision action at another API version', (New-VLiteS8ArmCommand 'run' 'S8-01' 'POST' "$w0/revisions/$script:VLiteS8RevisionPlaceholder/restart?api-version=2023-05-01" 'revision-restart'), 'revision action beyond'),
        @($plan, 'a revision action with a body', (& { $c = ConvertFrom-VLiteS8Json (ConvertTo-VLiteS8Canonical $restart); $c.body = @{ properties = @{} }; $c }), 'revision action beyond'),
        @($phaseOne, 'a revision action in phase 1', $restart, 'revision action beyond')
    )) {
        $base = if ($case[0].phase -ceq 'image') { @() } else { $campaign }
        Refuses-C73 { Assert-VLiteS8CommandScope $case[0] (@($base) + @($case[2])) -Campaign } $case[3] "C73 $($case[1])"
    }
    Refuses-C73 { Assert-VLiteS8CommandScope $plan @($restart) } 'revision action beyond' 'C73 a fault''s action without -Campaign'
    Refuses-C73 { Assert-VLiteS8CommandScope $plan @($restart) -Rehearsal } 'revision action beyond' 'C73 a fault''s action under -Rehearsal'
    # The templates themselves: a builder that would put a run-time value anywhere else refuses the plan.
    & {
        function Get-VLiteS8CampaignStepRefusalQuery($JobName, $ExecutionName) { "x | where a == '$ExecutionName-' or b == '$ExecutionName-'" }
        Refuses-C73 { Get-VLiteS8CampaignScopeQueryUrls $plan } $widen 'C73 a refusal query that names its execution twice'
    }
    & {
        function Get-VLiteS8LogQuery($JobName, $ExecutionName, $Markers) { "x | where a == '$JobName'" }
        Refuses-C73 { Get-VLiteS8CampaignScopeQueryUrls $plan } $widen 'C73 an output query without its execution'
    }
    & {
        function Get-VLiteS8LogUrl($WorkspaceCustomerId, [string]$Query, [string]$Timespan) { "https://api.loganalytics.io/v1/workspaces/$WorkspaceCustomerId/query?query=<$Query>&timespan=$Timespan" }
        Refuses-C73 { Get-VLiteS8CampaignScopeQueryUrls $plan } $widen 'C73 a URL with a placeholder of its own'
    }
    & {
        $real = Get-VLiteS8CampaignConsoleQueryUrls $plan
        function Get-VLiteS8CampaignConsoleQueryUrls($Plan) { return ,[string[]]@($real | Select-Object -First 8) }
        Refuses-C73 { Get-VLiteS8CampaignScopeQueryUrls $plan } '\Athe campaign''s query templates could widen a query: ReadConsole''s reads are not these\z' 'C73 ReadConsole one read short'
    }
    # A console read of another app's: its template refuses before ReadConsole's own URLs are compared.
    $reads = $script:VLiteS8CampaignConsoleReads
    try {
        $script:VLiteS8CampaignConsoleReads = @(,@('gw', @('refusal', 'witness'))) + @($reads[1..($reads.Count - 1)])
        Refuses-C73 { Get-VLiteS8CampaignScopeQueryUrls $plan } $widen 'C73 a console read of gw''s'
    } finally { $script:VLiteS8CampaignConsoleReads = $reads }
    # The scope never takes S2's own templates: a listing whose queries S2's builder widened still refuses.
    & {
        function Get-VLiteS8CampaignQueryUrl($Plan, [string]$Query, [string]$Execution) {
            $url = Get-VLiteS8LogUrl $Plan.logWorkspaceCustomerId $Query 'P30D'
            if ($Execution.Length -gt 0) { $url = $url.Replace("$Execution-", "$script:VLiteS8ExecutionPlaceholder-") }
            return $url
        }
        $widened = Get-VLiteS8CampaignCommands $plan
        Refuses-C73 { Assert-VLiteS8CommandScope $plan $widened -Campaign } 'queries beyond' 'C73 a listing whose queries S2''s builder widened'
    }
    Assert ($failures.Count -eq 0) "C73: $($failures -join '; ')"
}
Test-CampaignScopeBehaviour
if ($CampaignScopeOnly) { Write-Output "qualify-disposable-writer campaign scope: $script:Checks checks passed"; return }
if ($CampaignScopeMutants) {
    # Each mutant runs -CampaignScopeOnly in a fresh process, in a scratch clone that holds this checkout's scripts; CS00
    # is a comment-only control, which must survive. Plan's own call of the scope is the main suite's (its campaign probe).
    $changes = @(
        @('CS01', "if (`$Rehearsal -and `$Campaign) { throw 'a command list", "if (`$false) { throw 'a command list"),
        @('CS02', '$revisionActions.Contains($command.path) -and -not $command.Contains(''body'')) { continue }',
            '$command.path.IndexOf(''/revisions/'', [StringComparison]::OrdinalIgnoreCase) -ge 0 -and -not $command.Contains(''body'')) { continue }'),
        @('CS03', '$revisionActions.Contains($command.path) -and -not $command.Contains(''body'')) { continue }', '$revisionActions.Contains($command.path)) { continue }'),
        @('CS04', 'if ($command.path -is [string] -and $command.path.IndexOf(''/revisions/'', [StringComparison]::OrdinalIgnoreCase) -ge 0) {', 'if ($false) {'),
        @('CS05', 'if ($Campaign) {', 'if ($true) {'),
        @('CS06', 'target = ''w0'' }))) { $null = $revisionActions.Add([string]$action.path) }',
            'target = ''w0'' }))) { $null = $revisionActions.Add([string]$action.path); $null = $revisionActions.Add(([string]$action.path).Replace(''-w0/'', ''-gw/'')) }'),
        @('CS07', '$null = $reads.Add("$($ids.apps[$role])/revisions?api-version=$api")', 'if ($role -ceq ''w0'') { $null = $reads.Add("$($ids.apps[$role])/revisions?api-version=$api") }'),
        @('CS08', 'if ($url.IndexOfAny([char[]]@(''<'', ''>'')) -ge 0) { throw $refusal }', ''),
        @('CS09', 'if ($at -lt 0 -or $url.IndexOf("$Execution-", $at + 1, [StringComparison]::Ordinal) -ge 0) { throw $refusal }', 'if ($at -lt 0) { throw $refusal }'),
        @('CS10', 'if ($at -lt 0 -or $url.IndexOf("$Execution-", $at + 1, [StringComparison]::Ordinal) -ge 0) { throw $refusal }',
            'if ($url.IndexOf("$Execution-", $at + 1, [StringComparison]::Ordinal) -ge 0) { throw $refusal }'),
        @('CS11', 'if (((Get-VLiteS8CampaignConsoleQueryUrls $Plan) -join "`n") -cne ($console -join "`n")) { throw "$refusal`: ReadConsole''s reads are not these" }', ''),
        @('CS12', 'if (-not [string]::Equals([string]$read[0], ''w0'', [StringComparison]::Ordinal)) { throw $refusal }', ''),
        @('CS13', 'return "$url&timespan=$script:VLiteS8TimespanPlaceholder"', 'return "$url&timespan=P1D"'),
        @('CS14', 'foreach ($url in (Get-VLiteS8CampaignScopeQueryUrls $Plan)) { $null = $queries.Add($url) }',
            'foreach ($url in @((Get-VLiteS8CampaignQueryUrls $Plan).Values)) { $null = $queries.Add($url) }'),
        @('CS15', '$revisionActions = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)',
            '$revisionActions = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)'),
        @('CS16', 'if ($command.path -is [string] -and $command.path.IndexOf(''/revisions/'', [StringComparison]::OrdinalIgnoreCase) -ge 0) {',
            'if ($command.path -is [string] -and $command.path.IndexOf(''/revisions/'', [StringComparison]::Ordinal) -ge 0) {')
    )
    $root = Join-Path ([IO.Path]::GetTempPath()) ('vlite-s8-c73-mutants-' + [guid]::NewGuid().ToString('N'))
    try {
        & git clone --quiet --local --no-hardlinks $script:VLiteS8Repo $root
        if ($LASTEXITCODE -ne 0) { throw 'C73 scratch clone failed' }
        $ha = Join-Path $root 'deploy\azure-container-apps\ha'
        Copy-Item -Path (Join-Path $PSScriptRoot '*.ps1') -Destination $ha -Force
        $shell = (Get-Process -Id $PID).Path
        $path = Join-Path $ha 's8-plan-commands.ps1'
        $source = [IO.File]::ReadAllText($path)
        foreach ($change in ((,@('CS00', '', '')) + $changes)) {
            try {
                if ([string]::Equals($change[0], 'CS00', [StringComparison]::Ordinal)) { $mutated = $source + "`n# C73 comment-only control.`n" }
                else {
                    if ([regex]::Matches($source, [regex]::Escape($change[1])).Count -ne 1) { throw "C73 mutant $($change[0]) target is not unique" }
                    $mutated = $source.Replace($change[1], $change[2])
                }
                [IO.File]::WriteAllText($path, $mutated, [Text.UTF8Encoding]::new($false))
                # As W7's: a process object, so Windows PowerShell does not turn the child's stderr into a terminating error.
                $process = [Diagnostics.Process]::new()
                $process.StartInfo.FileName = $shell
                $process.StartInfo.Arguments = '-NoProfile -NonInteractive -ExecutionPolicy Bypass -File "' + (Join-Path $ha 'qualify-disposable-writer.test.ps1') + '" -CampaignScopeOnly'
                $process.StartInfo.UseShellExecute = $false
                $process.StartInfo.RedirectStandardOutput = $true
                $process.StartInfo.RedirectStandardError = $true
                $null = $process.Start()
                $stdout = $process.StandardOutput.ReadToEndAsync()
                $stderr = $process.StandardError.ReadToEndAsync()
                $process.WaitForExit()
                $output = $stdout.Result + $stderr.Result
                $code = $process.ExitCode
                $process.Dispose()
                if ([string]::Equals($change[0], 'CS00', [StringComparison]::Ordinal)) {
                    Assert ($code -eq 0) "CS00 control failed: $output"
                    Write-Output 'CS00 SURVIVED'
                } else {
                    Assert ($code -ne 0 -and $output.Contains('C73: ') -and $output -notmatch 'ParserError|Unexpected token|Missing closing') "$($change[0]) not behaviourally killed: $output"
                    Write-Output "$($change[0]) KILLED: $(($output -split 'C73: ')[-1].Trim())"
                }
            } finally { [IO.File]::WriteAllText($path, $source, [Text.UTF8Encoding]::new($false)) }
        }
    } finally {
        if ([IO.Directory]::Exists($root)) {
            foreach ($file in [IO.Directory]::EnumerateFiles($root, '*', [IO.SearchOption]::AllDirectories)) {
                [IO.File]::SetAttributes($file, [IO.FileAttributes]::Normal)
            }
            [IO.Directory]::Delete($root, $true)
        }
    }
    Write-Output "qualify-disposable-writer campaign scope mutants: $script:Checks checks passed"
    return
}
# Batch 73 (the coordinator's ruling after go-1b, run 56b72561f7e0, 2026-12-08): go-1b's Rehearsal stopped at its capacity
# check because the live ManagedEnvironmentUsages_List carries no unit. Its body (checks\usages-diagnosis.txt, api-version
# 2024-03-01; no api-version from 2024-03-01 to 2026-07-01 returns one) holds four items, each only name {value,
# localizedValue}, currentValue, limit and usage, where the REST spec's Usage.unit is the constant "Count". The transport
# projects unit only when an item carries it, as given; the capacity check takes an absent unit as that constant and
# refuses a present one that is not exactly 'Count', JSON null included. These cases run the real check over the real ARM
# transport and the fake ARM. Every case is recorded before the one assertion, so a run against the pre-change harness
# lists each one it fails. -CapacityOnly stops after these; -CapacityMutants runs them, and the transport suite's
# projection pin, against mutants.
function Test-CapacityBehaviour {
    $failures = [Collections.Generic.List[string]]::new()
    $plan = @{ environmentId = $script:VLiteS8EnvironmentId; capacity = @{ quota = 'ManagedEnvironmentConsumptionCores'; cores = 2.5; stepJobs = 1 } }
    $notCores = 'the environment''s ManagedEnvironmentConsumptionCores is not counted in cores; phase 2 does not start'
    $live = '{"value":[{"currentValue":0,"limit":500,"name":{"localizedValue":"Managed Environment General Purpose Cores","value":"ManagedEnvironmentGeneralPurposeCores"},"usage":0},' +
        '{"currentValue":0,"limit":500,"name":{"localizedValue":"Managed Environment Memory Optimized Cores","value":"ManagedEnvironmentMemoryOptimizedCores"},"usage":0},' +
        '{"currentValue":0,"limit":500,"name":{"localizedValue":"Managed Environment Consumption Cores","value":"ManagedEnvironmentConsumptionCores"},"usage":0},' +
        '{"currentValue":0,"limit":5,"name":{"localizedValue":"Managed Environment Consumption T 4 Gpus","value":"ManagedEnvironmentConsumptionT4Gpus"},"usage":0}]}'
    function Get-CapacityOutcome([scriptblock]$Change) {
        # The fake ARM's usages, changed, then read through the real transport by the real check.
        $arm = New-VLiteS8FakeArm
        & $Change $arm.Usages | Out-Null
        $transport = New-VLiteS8ArmTransport -Send $arm.Send -OwnedIds @((Get-VLiteS8RunIds $golden.runId).registry) -RunTokens @($golden.runId) -Sleep { param($Seconds) } -PollSeconds 1 -DeadlineSeconds 10
        $outcome = @{ evidence = $null; refusal = '' }
        try { $outcome.evidence = Test-VLiteS8EnvironmentCapacity $plan $transport } catch { $outcome.refusal = $_.Exception.Message }
        return $outcome
    }
    $setLive = { param($Usages) $Usages.Clear(); foreach ($item in (ConvertFrom-VLiteS8Json $live).value) { $Usages.Add($item) } }
    $consumption = { param($Usages) @($Usages | Where-Object { $_.name.value -ceq 'ManagedEnvironmentConsumptionCores' })[0] }
    foreach ($case in @(
            @('go-1b''s live body, which carries no unit', $setLive, 500, 0),
            @('the live body with its consumption cores'' unit ''Count''', { param($Usages) & $setLive $Usages; (& $consumption $Usages).unit = 'Count' }, 500, 0),
            @('the spec''s example, unit ''Count''', { param($Usages) }, 10, 0.5))) {
        $got = Get-CapacityOutcome $case[1]
        $evidence = $got.evidence
        $script:Checks++
        if ($got.refusal -cne '' -or $null -eq $evidence -or (Get-VLiteS8SortedKeys $evidence) -cne 'currentValue,demand,limit,quota' -or
            $evidence.quota -cne 'ManagedEnvironmentConsumptionCores' -or $evidence.limit -ne $case[2] -or $evidence.currentValue -ne $case[3] -or $evidence.demand -ne 2.5) {
            $failures.Add("$($case[0]) was not admitted with its limit and use: refusal '$($got.refusal)', evidence $(if ($null -ne $evidence) { ConvertTo-VLiteS8Canonical $evidence })")
        }
    }
    foreach ($case in @(
            @('JSON null', $null), @('''Percent''', 'Percent'), @('a one-item array of ''Count''', @('Count')),
            @('''Count'' with a soft hyphen', ('Cou' + [char]0x00ad + 'nt')), @('''count''', 'count'))) {
        $unit = $case[1]
        $got = Get-CapacityOutcome { param($Usages) & $setLive $Usages; (& $consumption $Usages).unit = $unit }.GetNewClosure()
        $script:Checks++
        if ($got.refusal -cne $notCores) { $failures.Add("a unit of $($case[0]) was not refused as not cores: refusal '$($got.refusal)'") }
    }
    if ($failures.Count -gt 0) { throw "CAP: $($failures -join ' || ')" }
}
Test-CapacityBehaviour
if ($CapacityOnly) { Write-Output "qualify-disposable-writer capacity: $script:Checks checks passed"; return }
if ($CapacityMutants) {
    # Each mutant runs, in a fresh process in a scratch clone that holds this checkout's scripts, -CapacityOnly or (CA04)
    # the transport suite; CA00 is a comment-only control, which must survive. The coordinator's four: the check dropped,
    # an absent unit refused, null admitted, the projection always adding unit; then the exactness of 'Count': its type,
    # its ordinal comparison and its case.
    $check = 'if ($usage.Contains(''unit'') -and ($usage[''unit''] -isnot [string] -or -not [string]::Equals($usage[''unit''], ''Count'', [StringComparison]::Ordinal))) {'
    $lane = @('qualify-disposable-writer.test.ps1', '-CapacityOnly', 'CAP: ')
    $pin = @('s8-arm-transport.test.ps1', '', 'The usages projection')
    $changes = @(
        @('CA01', 's8-driver-steps.ps1', $check, 'if ($false) {', $lane),
        @('CA02', 's8-driver-steps.ps1', 'if ($usage.Contains(''unit'') -and (', 'if ($true -and (', $lane),
        @('CA03', 's8-driver-steps.ps1', 'if ($usage.Contains(''unit'') -and (', 'if ($null -ne $usage[''unit''] -and (', $lane),
        @('CA04', 's8-arm-transport.ps1', 'if ($item.Contains(''unit'')) { $usage.unit = $item[''unit''] }', '$usage.unit = $item[''unit'']', $pin),
        @('CA05', 's8-driver-steps.ps1', '$usage[''unit''] -isnot [string] -or ', '', $lane),
        @('CA06', 's8-driver-steps.ps1', '-not [string]::Equals($usage[''unit''], ''Count'', [StringComparison]::Ordinal)', '$usage[''unit''] -cne ''Count''', $lane),
        @('CA07', 's8-driver-steps.ps1', '[string]::Equals($usage[''unit''], ''Count'', [StringComparison]::Ordinal)', '[string]::Equals($usage[''unit''], ''Count'', [StringComparison]::OrdinalIgnoreCase)', $lane)
    )
    $root = Join-Path ([IO.Path]::GetTempPath()) ('vlite-s8-cap-mutants-' + [guid]::NewGuid().ToString('N'))
    try {
        & git clone --quiet --local --no-hardlinks $script:VLiteS8Repo $root
        if ($LASTEXITCODE -ne 0) { throw 'CAP scratch clone failed' }
        $ha = Join-Path $root 'deploy\azure-container-apps\ha'
        Copy-Item -Path (Join-Path $PSScriptRoot '*.ps1') -Destination $ha -Force
        $shell = (Get-Process -Id $PID).Path
        foreach ($change in ((,@('CA00', 's8-driver-steps.ps1', '', '', $lane)) + $changes)) {
            $path = Join-Path $ha $change[1]
            $source = [IO.File]::ReadAllText($path)
            $suite = $change[4]
            try {
                if ([string]::Equals($change[0], 'CA00', [StringComparison]::Ordinal)) { $mutated = $source + "`n# CAP comment-only control.`n" }
                else {
                    if ([regex]::Matches($source, [regex]::Escape($change[2])).Count -ne 1) { throw "CAP mutant $($change[0]) target is not unique" }
                    $mutated = $source.Replace($change[2], $change[3])
                }
                [IO.File]::WriteAllText($path, $mutated, [Text.UTF8Encoding]::new($false))
                # As W7's: a process object, so Windows PowerShell does not turn the child's stderr into a terminating error.
                $process = [Diagnostics.Process]::new()
                $process.StartInfo.FileName = $shell
                $process.StartInfo.Arguments = ('-NoProfile -NonInteractive -ExecutionPolicy Bypass -File "' + (Join-Path $ha $suite[0]) + '" ' + $suite[1]).TrimEnd()
                $process.StartInfo.UseShellExecute = $false
                $process.StartInfo.RedirectStandardOutput = $true
                $process.StartInfo.RedirectStandardError = $true
                $null = $process.Start()
                $stdout = $process.StandardOutput.ReadToEndAsync()
                $stderr = $process.StandardError.ReadToEndAsync()
                $process.WaitForExit()
                $output = $stdout.Result + $stderr.Result
                $code = $process.ExitCode
                $process.Dispose()
                if ([string]::Equals($change[0], 'CA00', [StringComparison]::Ordinal)) {
                    Assert ($code -eq 0) "CA00 control failed: $output"
                    Write-Output 'CA00 SURVIVED'
                } else {
                    Assert ($code -ne 0 -and $output.Contains($suite[2]) -and $output -notmatch 'ParserError|Unexpected token|Missing closing') "$($change[0]) not behaviourally killed: $output"
                    Write-Output "$($change[0]) KILLED: $(($output -split [regex]::Escape($suite[2]))[-1].Trim())"
                }
            } finally { [IO.File]::WriteAllText($path, $source, [Text.UTF8Encoding]::new($false)) }
        }
    } finally {
        if ([IO.Directory]::Exists($root)) {
            foreach ($file in [IO.Directory]::EnumerateFiles($root, '*', [IO.SearchOption]::AllDirectories)) {
                [IO.File]::SetAttributes($file, [IO.FileAttributes]::Normal)
            }
            [IO.Directory]::Delete($root, $true)
        }
    }
    Write-Output "qualify-disposable-writer capacity mutants: $script:Checks checks passed"
    return
}
$scratch = Join-Path $env:TEMP ("vlite-s8-inputs-" + [guid]::NewGuid().ToString('N'))
$null = New-Item -ItemType Directory $scratch
# No case may run the real Azure CLI, even through a regression that drops an injected seam: the whole suite runs with an
# empty profile (no token to give) and without CLI telemetry (no process left behind), and its last check is that the
# profile is still empty. A batch-72 mutant that dropped the cleanup exporter reached the live exporter's az.
$suiteAzure = @{ config = $env:AZURE_CONFIG_DIR; telemetry = $env:AZURE_CORE_COLLECT_TELEMETRY; empty = (Join-Path $scratch 'no-azure-profile-suite') }
$null = New-Item -ItemType Directory $suiteAzure.empty
$env:AZURE_CONFIG_DIR = $suiteAzure.empty
$env:AZURE_CORE_COLLECT_TELEMETRY = 'false'
try {
    # Every path comes from the suite's own location, never its caller's: started from another
    # repository, a CWD-relative git call resolved that repository (HA-COORD 2026-12-02). So the
    # body runs from a fresh foreign repository, as both PowerShell's location and the process's
    # current directory, and a CWD-relative call fails a case even when CI starts in the checkout.
    $callerDirectory = [Environment]::CurrentDirectory
    $foreign = Join-Path ([IO.Path]::GetTempPath()) ('vlite-s8-foreign-' + [guid]::NewGuid().ToString('N'))
    $null = New-Item -ItemType Directory $foreign
    & git -c init.defaultBranch=foreign init -q $foreign
    if ($LASTEXITCODE -ne 0) { throw 'git init of the foreign repository failed' }
    & git -C $foreign -c user.name=s8-foreign -c user.email=s8-foreign@invalid -c commit.gpgsign=false -c "core.hooksPath=$foreign/no-hooks" commit -q --allow-empty --no-verify -m foreign
    if ($LASTEXITCODE -ne 0) { throw 'the foreign repository''s commit failed' }
    Push-Location -LiteralPath $foreign
    $script:ForeignPushed = $true
    [Environment]::CurrentDirectory = $foreign
    $sha = (& git -C $PSScriptRoot rev-parse HEAD).Trim()
    Assert ($sha -ceq (Invoke-VLiteS8Git @('rev-parse', '--verify', 'HEAD'))) "The suite's commit $sha is not its checkout's HEAD"
    # T2-2 (coordinator, batch 73): the live switch. Only the command line's first statement sets it. No module the harness
    # loads names it anywhere else but here: its definition (off), its check (Assert-VLiteS8Live) and that statement.
    $t2Tokens = $null
    $t2Errors = $null
    $t2Ast = [Management.Automation.Language.Parser]::ParseFile((Join-Path $PSScriptRoot 'qualify-disposable-writer.ps1'), [ref]$t2Tokens, [ref]$t2Errors)
    $t2Cli = @($t2Ast.EndBlock.Statements | Where-Object { $_ -is [Management.Automation.Language.IfStatementAst] -and
            $_.Clauses[0].Item1.Extent.Text -ceq "`$MyInvocation.InvocationName -ne '.'" })
    Assert ($t2Errors.Count -eq 0 -and $t2Cli.Count -eq 1 -and $t2Cli[0].Clauses[0].Item2.Statements[0].Extent.Text -ceq '$script:VLiteS8Live = $true') 'T2-2 the command line''s first statement does not set the live switch'
    $t2Name = '(?i)(?<![\w-])VLiteS8Live(?![\w-])'
    $t2Assignments = @($t2Ast.FindAll({ param($node) $node -is [Management.Automation.Language.AssignmentStatementAst] -and $node.Left.Extent.Text -match $t2Name }.GetNewClosure(), $true))
    $t2Named = [Collections.Generic.List[string]]::new()
    foreach ($t2File in @(Get-ChildItem -LiteralPath $PSScriptRoot -Filter '*.ps1' | Where-Object { -not $_.Name.EndsWith('.test.ps1', [StringComparison]::OrdinalIgnoreCase) -and
                -not $_.Name.EndsWith('.test-helper.ps1', [StringComparison]::OrdinalIgnoreCase) } | Sort-Object Name)) {
        $t2FileTokens = $null
        $t2FileErrors = $null
        $null = [Management.Automation.Language.Parser]::ParseFile($t2File.FullName, [ref]$t2FileTokens, [ref]$t2FileErrors)
        foreach ($t2Token in $t2FileTokens) {
            if ($t2Token.Kind -ne [Management.Automation.Language.TokenKind]::Comment -and $t2Token.Text -match $t2Name) { $t2Named.Add("$($t2File.Name) $($t2Token.Text)") }
        }
    }
    Assert ($t2Named.Count -eq 4 -and @($t2Named | Where-Object { $_ -cne 'qualify-disposable-writer.ps1 $script:VLiteS8Live' }).Count -eq 0 -and $t2Assignments.Count -eq 2 -and
        $t2Assignments[0].Extent.Text -ceq '$script:VLiteS8Live = $false' -and [object]::ReferenceEquals($t2Assignments[0].Parent, $t2Ast.EndBlock) -and
        [object]::ReferenceEquals($t2Assignments[1], $t2Cli[0].Clauses[0].Item2.Statements[0])) "T2-2 the live switch is named or set elsewhere: $($t2Named -join '; ')"
    # In process, every live default refuses once its arguments are admitted, before its go and before az or the network:
    # - the ARM sender, and so the command line's live transport;
    # - the log and evidence senders, and so phase 2's default senders;
    # - the export's reader, which the exporter passes on, and so the command line's cleanup exporter and the rehearsal's;
    # - phase 1's az runner, which still runs the local tools;
    # - the run-actor probe.
    $t2Refusal = { param([string]$Default) '(?-i)\As8_live_refused: ' + [regex]::Escape($Default) + ' \(only the command line runs a live default\)\z' }
    $t2Target = @{ account = 'vhas8123456abcdef'; container = 's8-evidence'; prefix = 's8/' }
    $t2Actor = @{ objectId = (New-VLiteS8Guid 't2-run-actor'); principalType = 'User' }
    $script:T2Log = [Collections.Generic.List[string]]::new()
    & {
        function az { $script:T2Log.Add('az ' + (@($args | ForEach-Object { $_ }) -join ' ')); $global:LASTEXITCODE = 1 }
        function Assert-VLiteS8LiveGo([string]$Mode, [string]$CandidateSha) { $script:T2Log.Add("go $Mode $CandidateSha") }
        foreach ($t2Use in @(@{ ReadDelete = $true }, @{ GoMode = 'Image'; CandidateSha = $sha }, @{ GoMode = 'Run'; CandidateSha = $sha })) {
            Refuses { New-VLiteS8ArmSender @t2Use } (& $t2Refusal 'the ARM sender')
        }
        Refuses { New-VLiteS8LiveTransport '123456abcdef' $t2Actor -ReadDelete } (& $t2Refusal 'the ARM sender')
        Refuses { New-VLiteS8LiveTransport '123456abcdef' $t2Actor -GoMode Run -CandidateSha $sha } (& $t2Refusal 'the ARM sender')
        Refuses { New-VLiteS8LogSender -GoMode Rehearsal -CandidateSha $sha } (& $t2Refusal 'the log sender')
        Refuses { New-VLiteS8EvidenceSender -GoMode Rehearsal -CandidateSha $sha } (& $t2Refusal 'the evidence sender')
        Refuses { & $defaultPhaseTwoSenders 'Rehearsal' $sha } (& $t2Refusal 'the log sender')
        Refuses { New-VLiteS8EvidenceListSender -Target $t2Target } (& $t2Refusal 'the evidence export''s reader')
        foreach ($t2Exporter in @($script:VLiteS8CleanupExporter, (Get-VLiteS8RehearsalSeams $null)['Exporter'])) {
            $t2Out = Join-Path $scratch ('t2-export-' + [guid]::NewGuid().ToString('N'))
            $null = New-Item -ItemType Directory $t2Out
            Refuses { & $t2Exporter $t2Target $t2Out } (& $t2Refusal 'the evidence export''s reader')
        }
        Refuses { & $liveActorProbe 'Rehearsal' $sha } (& $t2Refusal 'the run-actor probe')
        $t2Runner = New-VLiteS8ImageRunner $sha
        Refuses { & $t2Runner 'az' @('version') $scratch @() } (& $t2Refusal 'phase 1''s az runner')
        $t2Git = & $t2Runner 'git' @('--version') $scratch @()
        Assert ($t2Git.ExitCode -eq 0 -and $script:T2Log.Count -eq 0) "T2-2 a live default asked its go or ran az in process, or phase 1's runner refused a local tool: $($script:T2Log -join ',')"
    }
    # With the switch on, as the command line sets it, each default passes its check. The senders and the reader are
    # built, and phase 1's runner and the probe reach their go and then the Azure CLI; stand-ins answer for both. So a
    # switch that never lets a default run fails here, not first in a live run. Only this case sets the switch, and it
    # sets it back.
    & {
        function az { $script:T2Log.Add('az ' + (@($args | ForEach-Object { $_ }) -join ' ')); $global:LASTEXITCODE = 1 }
        function Assert-VLiteS8LiveGo([string]$Mode, [string]$CandidateSha) { $script:T2Log.Add("go $Mode $CandidateSha") }
        $script:VLiteS8Live = $true
        try {
            Assert ((New-VLiteS8ArmSender -ReadDelete) -is [scriptblock] -and (New-VLiteS8ArmSender -GoMode Run -CandidateSha $sha) -is [scriptblock] -and
                (New-VLiteS8LogSender -GoMode Rehearsal -CandidateSha $sha) -is [scriptblock] -and (New-VLiteS8EvidenceSender -GoMode Rehearsal -CandidateSha $sha) -is [scriptblock] -and
                (New-VLiteS8EvidenceListSender -Target $t2Target) -is [scriptblock]) 'T2-2 a live default refused with the switch on'
            $t2Runner = New-VLiteS8ImageRunner $sha
            $t2Az = & $t2Runner 'az' @('version') $scratch @()
            Refuses { & $liveActorProbe 'Image' $sha } '(?-i)\Ano ARM token for the S8 subscription\z'
            Assert ($t2Az.ExitCode -eq 1 -and ($script:T2Log -join ',') -ceq "go Image $sha,az version,go Image $sha,az $((Get-VLiteS8ArmTokenArguments) -join ' ')") "T2-2 with the switch on, phase 1's runner or the probe did not reach its go and then the Azure CLI: $($script:T2Log -join ',')"
        } finally { $script:VLiteS8Live = $false }
    }
    $artifactPath = 'deploy/azure-container-apps/ha/measure-gateway.ps1'
    $utf8 = [Text.UTF8Encoding]::new($false)
    function Write-Record([string]$Name, [string]$Text) {
        $path = Join-Path $scratch $Name
        [IO.File]::WriteAllText($path, $Text, $utf8)
        @{ path = $Name; sha256 = (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash.ToLowerInvariant() }
    }
    function Write-JsonRecord([string]$Name, $Value) { Write-Record $Name (ConvertTo-Json -InputObject $Value -Depth 50) }
    function New-Name([string]$Prefix) { "$Prefix-" + [guid]::NewGuid().ToString('N') + '.json' }
    $record = Write-Record 'record.txt' 'offline fixture only'
    $hash = $record.sha256
    $artifactHash = Get-VLiteS8GitHash $sha $artifactPath
    # h-wiring D4: a landed commit that can never hold the producer policy document, the history's root.
    $policyRootCommit = @((Invoke-VLiteS8Git @('rev-list', '--max-parents=0', 'HEAD')) -split "`n")[-1].Trim()
    $subscription = '82506e98-9fdb-41f5-ab67-031005041a26'
    $rg = "/subscriptions/$subscription/resourceGroups/vlite-ha-test-20261126"
    $provider = "$rg/providers"
    # Decision 20(e): the coordinator's baseline at 2026-12-02T09:14:46Z.
    $originals = @(foreach ($pair in @(
        @('Microsoft.App/containerApps', 'vlite-ha-test-20261126'),
        @('Microsoft.App/managedEnvironments', 'vlite-ha-qual-env-20261128'),
        @('Microsoft.App/managedEnvironments', 'vlite-ha-test-env-20261126'),
        @('Microsoft.Network/networkSecurityGroups', 'NRMS-b6nepfafdkujkvlitehaqualvnet1128'),
        @('Microsoft.Network/networkSecurityGroups', 'NRMS-zflor2ukn6vm4vlitehaqualvnet1128-aca-infra'),
        @('Microsoft.Network/virtualNetworks', 'vlitehaqualvnet1128'),
        @('Microsoft.OperationalInsights/workspaces', 'workspace-vlitehatest202611267IQS')
    )) { @{ id = "$provider/$($pair[0])/$($pair[1])"; type = $pair[0]; name = $pair[1]; tags = @{} } })
    $managedName = 'ME_vlite-ha-qual-env-20261128_vlite-ha-test-20261126_westus2'
    $managed = "/subscriptions/$subscription/resourceGroups/$managedName"
    $environmentId = $originals[1].id
    $runId = '123456abcdef'
    # Decision 36 item 6 (s8-inputs version 6): the run actor, the authenticated deployer, by a
    # generated object ID. It is a User here, so a run actor's grant typed as the identities' are
    # (ServicePrincipal) differs from the plan's.
    $runActor = @{ objectId = (New-VLiteS8Guid 'fixture-run-actor'); principalType = 'User' }
    # C3: the probe answers the token's oid and its tid, the directory the fake ARM's identities report.
    $runActorDirectory = $script:VLiteS8FakeArmTenant
    $runActorProbe = { [ordered]@{ objectId = $runActor.objectId; directoryId = $runActorDirectory } }.GetNewClosure()
    $login = "vhas8${runId}acr.azurecr.io"
    $digest = "sha256:$('b' * 64)"
    $imageReference = "$login/vlite-s8@$digest"
    $registryId = "$provider/Microsoft.ContainerRegistry/registries/vhas8${runId}acr"
    $accountId = "$provider/Microsoft.Storage/storageAccounts/vhas8$runId"
    $containerIds = @{}
    foreach ($container in 's8-data', 's8-authority', 's8-control', 's8-evidence') {
        $containerIds[$container] = "$accountId/blobServices/default/containers/$container"
    }
    $identityId = @{}
    $appId = @{}
    foreach ($role in 'w0', 'gw', 'drv') {
        $identityId[$role] = "$provider/Microsoft.ManagedIdentity/userAssignedIdentities/vha-s8-$runId-id-$role"
    }
    foreach ($role in 'w0', 'gw') { $appId[$role] = "$provider/Microsoft.App/containerApps/vha-s8-$runId-$role" }
    $jobId = "$provider/Microsoft.App/jobs/vha-s8-$runId-drv"
    # Decision 32 and F2e ruling 1: what the plan no longer carries for the absent reader.
    $absentReader = @{ identity = "$provider/Microsoft.ManagedIdentity/userAssignedIdentities/vha-s8-$runId-id-rd"
        app = "$provider/Microsoft.App/containerApps/vha-s8-$runId-rd"; container = "$accountId/blobServices/default/containers/s8-reader-control" }
    # Decision 35(h): what the plan no longer carries for the deferred second writer, and the pinned
    # refusals of its body, app and secrets. The seeded bootstrap is the tenant's only transfer, so
    # no row starts w1; CR-HA-R3 adds it back.
    $deferredWriter = @{ identity = "$provider/Microsoft.ManagedIdentity/userAssignedIdentities/vha-s8-$runId-id-w1"
        app = "$provider/Microsoft.App/containerApps/vha-s8-$runId-w1" }
    $deferredBody = '\Abodies\.w1 is deferred \(decision 35\(h\)\): the seeded bootstrap is the tenant''s only transfer, so the plan has no second writer until CR-HA-R3\z'
    $deferredApp = '\Athe second writer w1 is deferred by decision 35\(h\): the seeded bootstrap is the tenant''s only transfer, so w1 stays refused and uncreated \(boundary CR-HA-R3\)\z'
    $deferredSecrets = '\Athe second writer w1 is deferred by decision 35\(h\): no w1 secrets are projected \(boundary CR-HA-R3\)\z'
    function New-TestBody([string]$Role) {
        $assigned = @{}
        $assigned[$identityId[$Role]] = @{}
        $writer = @('--serve-mode', 'writer', '--bind', '0.0.0.0:8080', '--allow-remote', '--gateway-trust-file',
            '/run/vlite/trust.json', '--durability', 'full', '--authority-target-file', '/run/vlite/archive-target.json',
            '--archive-policy-file', '/run/vlite/archive-policy.json')
        $arguments = switch ($Role) {
            'w0' { @('--writer-profile', 'disposable-v1', '--writer-image-root', '/data/writer-images', '--writer-image-capacity-file',
                '/run/vlite/writer-image-capacity.json') + $writer }
            'gw' { @('gateway', '--config', '/run/vlite/gateway.json') }
            # F2d ruling 1 (section 8): drv's own template is the capacity probe on w0's root.
            'drv' { @('writer-image-probe', '--writer-image-root', '/data/writer-images') }
        }
        # Pre-go review F2: each role's env is templates.ps1's for it, with this run's values. An app carries the four
        # projection-witness variables (templates.ps1:646-652), and the job none (:972).
        $environment = @()
        if ($Role -cne 'drv') {
            $environment = @(@{ name = 'VLITE_HA_PROJECTION_DEPLOYMENT_ID'; value = 'deployment-1' },
                @{ name = 'VLITE_HA_PROJECTION_APP_NAME'; value = "vha-s8-$runId-$Role" },
                @{ name = 'VLITE_HA_PROJECTION_ROLE'; value = $(if ($Role -ceq 'gw') { 'gateway' } else { 'writer' }) },
                @{ name = 'VLITE_HA_PROJECTION_GENERATION'; value = '1' })
        }
        $container = @{ name = 'vlite'; image = $imageReference; command = @('/usr/local/bin/vlite-server'); args = $arguments
            env = $environment; resources = @{ cpu = 0.5; memory = '1Gi' }
            volumeMounts = @(@{ volumeName = 'vlite-config'; mountPath = '/run/vlite' }, @{ volumeName = 'vlite-data'; mountPath = '/data' }) }
        $names = @($script:VLiteS8SecretNames[$Role])
        $template = @{ containers = @($container); volumes = @(
            @{ name = 'vlite-config'; storageType = 'Secret'
                secrets = @(foreach ($name in $names) { @{ secretRef = $name; path = $script:VLiteS8SecretFiles[$name] } }) },
            @{ name = 'vlite-data'; storageType = 'EmptyDir' }) }
        $configuration = @{ secrets = @(foreach ($name in $names) { @{ name = $name } }) }
        # L3-N1: each body is what templates.ps1 generates for its role, with S8's substitutions, field for field: the four
        # tags with this run's derivation, and for an app its full internal ingress, a deploy.ps1 revision suffix, its grace
        # period, scale rules and three probes. The gateway, as templates.ps1's, has no data volume. On pwsh the suite
        # generates each body with templates.ps1 and compares.
        $tags = @{ vliteHaDeployment = 'deployment-1'; vliteHaRole = 'writer'; vliteHaProduction = 'false'; vliteHaStorage = 'unqualified-disposable-local' }
        if ($Role -ceq 'drv') {
            $tags.vliteHaRole = 'worker'; $tags.vliteHaStorage = 'unqualified-azure-files'
            $configuration.triggerType = 'Manual'; $configuration.replicaTimeout = 1800; $configuration.replicaRetryLimit = 0
            $configuration.manualTriggerConfig = @{ parallelism = 1; replicaCompletionCount = 1 }
            $properties = @{ environmentId = $environmentId; workloadProfileName = 'Consumption'
                configuration = $configuration; template = $template }
            $name = "vha-s8-$runId-drv"
        } else {
            $replicas = 1
            $rules = @()
            if ($Role -ceq 'gw') {
                $tags.vliteHaRole = 'gateway'
                $replicas = 2
                $rules = @(@{ name = 'gateway-http'; http = @{ metadata = @{ concurrentRequests = '100' } } })
                $template.volumes = @($template.volumes[0])
                $container.volumeMounts = @($container.volumeMounts[0])
            }
            $configuration.activeRevisionsMode = 'Single'
            $configuration.ingress = @{ external = $false; targetPort = 8080; transport = 'http'; allowInsecure = $false
                additionalPortMappings = @(); stickySessions = @{ affinity = 'none' }; traffic = @(@{ latestRevision = $true; weight = 100 }) }
            $template.revisionSuffix = 'g1-5a3c9e1f7b20'
            $template.terminationGracePeriodSeconds = 30
            $template.scale = @{ minReplicas = $replicas; maxReplicas = $replicas; rules = $rules }
            $container.probes = @(
                @{ type = 'Startup'; httpGet = @{ path = '/ready'; port = 8080 }; periodSeconds = 10; timeoutSeconds = 3; successThreshold = 1; failureThreshold = 6 },
                @{ type = 'Readiness'; httpGet = @{ path = '/ready'; port = 8080 }; periodSeconds = 5; timeoutSeconds = 3; successThreshold = 1; failureThreshold = 3 },
                @{ type = 'Liveness'; httpGet = @{ path = '/health'; port = 8080 }; periodSeconds = 30; timeoutSeconds = 3; successThreshold = 1; failureThreshold = 3 })
            $properties = @{ managedEnvironmentId = $environmentId; workloadProfileName = 'Consumption'
                configuration = $configuration; template = $template }
            $name = "vha-s8-$runId-$Role"
        }
        @{ name = $name; location = 'westus2'; tags = $tags
            identity = @{ type = 'UserAssigned'; userAssignedIdentities = $assigned }; properties = $properties }
    }
    $helpText = "usage: vlite-server [<db>] [--serve-mode writer|reader] [--gateway-trust-file <json>] [--reader-apply-file <json>]`n" +
        'Writer authority: --authority-target-file <json> [--authority-shared-key-file <path>] (explicit files only); ' +
        '[--archive-policy-file <json>] (enabled backup and archive policy); ' +
        "[--writer-profile legacy|disposable-v1 | VLITE_WRITER_PROFILE] [--writer-image-root <dir>] [--writer-image-capacity-file <json>] " +
        "(disposable-v1 only; it requires both: the capacity file is its measured capacity profile, vlite.writer-image-capacity/1, with no environment variable)`n"
    # Decision 35(h) ruling 3: drv projects this policy too, for seed-publish, which admits it only with
    # documents.archive-target's own target (backup_policy::check_writer_target).
    $policy = @{ target = @{ account = "vhas8$runId"; container = 's8-data'; coordination_container = 's8-authority'
            prefix = 'tenants/synthetic-1/'; auth = 'managed_identity' }
        enabled = $true; interval_secs = 3600; retention_enabled = $false
        keep_sets = 3; keep_days = 30; orphan_grace_hours = 24; drill_every = 0; archive = @{ enabled = $true; interval_secs = 300 }
        disposable_writer = @{ max_unarchived_commits = 8; max_unarchived_bytes = 1024 } }
    $readerConfig = @{ target_file = '/run/vlite/archive-target.json'; follower_dir = '/data'; capacity_bytes = 1073741824
        staleness_bound_ms = 60000; poll_interval_ms = 1000; isolated_pins = $true }
    # Phase 1 (slice E): its own manifest and plan; the receipt binds that plan, its registry create
    # and the baseline it captured (a placeholder hash here; the postflight and phase-1 tests bind
    # a real baseline file).
    $imageInputs = @{ schema = 's8-image-inputs'; version = 1; createdAt = [DateTimeOffset]::UtcNow.ToString('o'); runId = $runId
        candidateSha = $sha; harnessSha = $sha
        infrastructure = @{ subscriptionId = $subscription; resourceGroup = 'vlite-ha-test-20261126'; originals = $originals
            managedGroupId = $managed; environmentId = $environmentId } }
    $phase1Plan = New-VLiteS8ImagePlan $imageInputs
    $receipt = @{ schema = 'vlite.s8-image-receipt/3'; runId = $runId; candidateSha = $sha; registryId = $registryId
        loginServer = $login; repository = 'vlite-s8'; tag = $sha; digest = $digest; platform = 'linux/amd64'
        dockerfile = 'Dockerfile'; target = 'api'; buildArgs = @('VLITE_IMAGE_TESTS=0', 'VLITE_IMAGE_BINS=shipped'); buildRunId = 'ca1'
        builtAt = [DateTimeOffset]::UtcNow.AddMinutes(-30).ToString('o'); phase1PlanSha256 = $phase1Plan.planSha256
        registryOperationId = 'create-registry'
        registryBodySha256 = (Get-VLiteS8BodySha256 (Get-VLiteS8DesiredBody $phase1Plan $phase1Plan.resources[0] $null))
        registryTags = @{ vliteMeasurement = $runId; vliteMeasurementOwner = 'ha-harness'; vliteMeasurementExpires = $phase1Plan.expires }
        baselineSha256 = ('d' * 64); binary_sha256 = ('b7' * 32); binary_run_id = 'cb2' }
    $manifest = @{
        schema = 's8-inputs'; version = 9; runId = $runId; createdAt = [DateTimeOffset]::UtcNow.ToString('o')
        candidateSha = $sha; harnessSha = $sha
        runActor = @{ objectId = $runActor.objectId; principalType = $runActor.principalType }
        # h-wiring D5: a synthetic workspace customer ID; the repository never names the real one.
        logWorkspaceCustomerId = '3c9f2a7e-5b1d-4e8a-9f06-2d7b4c1e8a53'
        # Foundation ruling (ii) (version 8): phase 1's own manifest, here as ConvertTo-Json writes it, not canonically.
        image = @{ reference = $imageReference; platform = 'linux/amd64'; receipt = (Write-Record 'receipt.json' (ConvertTo-VLiteS8Canonical $receipt))
            phase1Inputs = (Write-JsonRecord 'phase1-inputs.json' $imageInputs) }
        collector = @{ name = 'fixture'; version = '1'; path = 'record.txt'; sha256 = $hash }
        protocolVersion = 'p/1'
        flags = @('--serve-mode', '--gateway-trust-file', '--authority-target-file', '--archive-policy-file', '--reader-apply-file',
            '--writer-profile', '--writer-image-root', '--writer-image-capacity-file')
        slices = @{}; configurations = @{}; bodies = @{}
        identity = @{ deploymentId = 'deployment-1'; tenantId = 'fedcba9876543210fedcba9876543210'; incarnationId = 'incarnation-1'
            installationId = 'a1b2c3d4e5f60718'; scopeId = 'scope-1'; writerProfile = 'disposable-v1' }
        infrastructure = @{ subscriptionId = $subscription; resourceGroup = 'vlite-ha-test-20261126'; originals = $originals
            managedGroupId = $managed; environmentId = $environmentId }
        limits = @{ commitBudget = 8; byteBudget = 1024; reserveBytes = 512; maxReplicas = 2
            costUsd = 50; activeSeconds = 28800; cleanupSeconds = 7200 }
        retention = @{ location = 'external-reviewed-store'; durationDays = 30; acl = 'private'; reviewer = 'reviewer-1' }
        approvals = @{ path = 'record.txt'; sha256 = $hash }
    }
    $requiredArtifacts = @{
        S1 = @('property', 'interleavings')
        S2 = @('preparedImage', 'privateRoot', 'bootstrapReceipt', 'cli', 'witnessLog')
        S3 = @('archiveAuthorization', 'dataAdmission', 'budgetAccounting')
        S4 = @('readerEnrollment', 'routing')
        S5 = @('lifecycleHold', 'operationReconciliation', 'regressions', 'profileMarker', 'managedTransfer')
        S6 = @('quarantine')
        S7 = @('twoProcess', 'template', 'integration', 'barrierMatrix')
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
    foreach ($name in 'lifecycleFault') {
        $manifest.configurations[$name] = @{ path = 'record.txt'; sha256 = $hash }
    }
    # Section 8: configurations.capacity is the approved capacity record (vlite.s8-capacity-record/1), bound by its
    # approved SHA-256: a budget for 0.5 vCPU writers under a measurement profile no fixture or product test uses.
    $capacityRecord = [ordered]@{ schema = 'vlite.s8-capacity-record/1'; measurement_profile_id = 'vlite-s8-qual-0p5cpu.1'
        budget_bytes = 1073741824; overhead_bytes = 4194304; free_reserve_bytes = 134217728; largest_spool_bytes = 83886080
        restore_envelope = [ordered]@{ max_database_bytes = 67108864; max_bundle_bytes = 16777216; max_replay_segment_bytes = 8388608
            max_restored_bytes = 100663296; additional_peak_bytes = 268435456; additional_peak_inodes = 64 } }
    $capacityRecordText = ConvertTo-Json -InputObject $capacityRecord -Depth 5 -Compress
    $manifest.configurations.capacity = Write-Record 'capacity-record.json' $capacityRecordText
    $manifest.configurations.budget = Write-JsonRecord 'archive-policy.json' $policy
    $manifest.configurations.localImageHelp = Write-Record 'help.txt' $helpText
    # Decision 25: the documents projected as secrets (templates.ps1 shapes) and the keygen tool.
    $controlState = @{ target_file = '/run/vlite/control-target.json'; object = 'control.json' }
    $documentValues = @{
        'gateway-config' = @{ bind = '0.0.0.0:8080'; allow_remote = $true; control_state = $controlState; s_ctl_ms = 30000
            poll_interval_ms = 1000; max_replicas = 2; envelope_lifetime_ms = 60000; public_key_bundle_file = '/run/vlite/public-keys.json'
            signing_key_file = '/run/vlite/signing-key'; active_kid = 's8-kid'; readiness_propagation_ms = 0; drain_timeout_ms = 30000
            max_request_bytes = 1048576; max_in_flight = 64; upstream_timeout_ms = 30000; max_buckets = 1024 }
        'backend-trust' = @{ audience = 'vlite-s8-writer'; public_key_bundle_file = '/run/vlite/public-keys.json'; control_state = $controlState
            s_ctl_ms = 30000; poll_interval_ms = 1000; skew_ms = 1000; max_lifetime_ms = 60000; readiness_propagation_ms = 0 }
        'control-target' = @{ account = "vhas8$runId"; container = 's8-control'; prefix = 'tenants/synthetic-1/'; auth = 'managed_identity' }
        'archive-target' = @{ account = "vhas8$runId"; container = 's8-data'; coordination_container = 's8-authority'
            prefix = 'tenants/synthetic-1/'; auth = 'managed_identity' }
    }
    $manifest.documents = @{}
    foreach ($name in @($documentValues.Keys)) { $manifest.documents[$name] = Write-JsonRecord "document-$name.json" $documentValues[$name] }
    # D3 ruling 1: the harness's own build of candidateSha (Tool mode output layout).
    $toolRelative = "vlite-server-build-$sha"
    $null = New-Item -ItemType Directory (Join-Path $scratch $toolRelative)
    $toolRecord = Write-Record "$toolRelative/vlite-server.exe" 'offline fixture: keygen runs through a fake runner'
    $toolTarget = Join-Path ([IO.Path]::GetTempPath()) "vlite-s8-build-$runId-$('0' * 32)\target"
    # Ruling (b): the receipt names the effective CARGO_HOME and each cargo config file it read.
    $toolCargoHome = Join-Path ([IO.Path]::GetTempPath()) 'vlite-s8-fixture-home\.cargo'
    $toolHomeConfig = (Get-VLiteS8CargoConfigPaths (Join-Path (Split-Path -Parent $toolTarget) 'worktree') $toolCargoHome)[-1]
    $toolBuild = [ordered]@{ schema = 'vlite.s8-tool-build/3'; runId = $runId; candidateSha = $sha; worktreeHead = $sha
        command = @('cargo', 'build', '--locked', '--release', '--features', 'server', '--bin', 'vlite-server', '--target-dir', $toolTarget)
        targetDir = $toolTarget; rustc = 'rustc 1.99.1 (58cf8f9c3 2026-10-13)'; cargo = 'cargo 1.99.1 (5f94df478 2026-08-27)'
        environmentCleared = @(); cargoHome = $toolCargoHome
        cargoConfig = @([ordered]@{ path = $toolHomeConfig; bytes = 321; sha256 = ('c' * 64); roots = @('registries', 'source'); inCandidate = $false })
        binary = 'vlite-server.exe'; binarySha256 = $toolRecord.sha256
        binaryBytes = ([IO.File]::ReadAllBytes((Join-Path $scratch "$toolRelative/vlite-server.exe"))).Length
        binaryToolchain = [ordered]@{ format = 'none' }
        startedAtUtc = [DateTimeOffset]::UtcNow.AddMinutes(-40).ToString('o'); endedAtUtc = [DateTimeOffset]::UtcNow.AddMinutes(-35).ToString('o') }
    $manifest.tools = @{ vliteServer = $toolRecord; vliteServerBuild = (Write-JsonRecord "$toolRelative/build.json" $toolBuild)
        vliteServerCandidateSha = $sha }
    function Set-Document($Manifest, [string]$Name, [scriptblock]$Change) {
        $copy = Copy-Doc $documentValues[$Name]
        & $Change $copy | Out-Null
        $Manifest.documents[$Name] = Write-JsonRecord (New-Name "document-$Name") $copy
    }
    foreach ($role in 'w0', 'gw', 'drv') { $manifest.bodies[$role] = Write-JsonRecord "body-$role.json" (New-TestBody $role) }
    function Set-Body($Manifest, [string]$Role, [scriptblock]$Change) {
        $body = New-TestBody $Role
        & $Change $body | Out-Null
        $Manifest.bodies[$Role] = Write-JsonRecord (New-Name "body-$Role") $body
    }
    function Set-Receipt($Manifest, [scriptblock]$Change) {
        $copy = Copy-Doc $receipt
        & $Change $copy | Out-Null
        $Manifest.image.receipt = Write-Record (New-Name 'receipt') (ConvertTo-VLiteS8Canonical $copy)
    }
    function Set-Policy($Manifest, [scriptblock]$Change) {
        $copy = Copy-Doc $policy
        & $Change $copy | Out-Null
        $Manifest.configurations.budget = Write-JsonRecord (New-Name 'policy') $copy
    }
    function Remove-Artifact($Manifest, [string]$Slice, [string]$Id) {
        $row = $Manifest.slices[$Slice]
        $row.artifacts = @($row.artifacts | Where-Object { $_.id -cne $Id })
        foreach ($test in $row.tests) { $test.artifactIds = @($test.artifactIds | Where-Object { $_ -cne $Id }) }
    }
    $local = @{ head = $sha; dirty = $false }
    $valid = Test-VLiteS8Inputs $manifest $scratch $local
    Assert $valid.Valid ($valid.Reasons -join '; ')
    $roundTrip = Test-VLiteS8Inputs (Copy-Doc $manifest) $scratch $local
    Assert $roundTrip.Valid ("JSON round trip invalid: " + ($roundTrip.Reasons -join '; '))
    $receiptText = ConvertTo-VLiteS8Canonical $receipt
    foreach ($text in @(($receiptText + "`n"), ([string][char]0xfeff + $receiptText), (' ' + $receiptText),
        ('{"schema":"' + $receipt.schema + '",' + $receiptText.Substring(1).Replace(',"schema":"' + $receipt.schema + '"', '')))) {
        $copy = Copy-Doc $manifest
        $copy.image.receipt = Write-Record (New-Name 'noncanonical-receipt') $text
        Refuses { Read-VLiteS8RecordJson $scratch $copy.image.receipt 'image.receipt' } 'canonical|valid JSON'
        Refuses { New-VLiteS8Plan $copy $scratch } 'canonical|valid JSON'
        $invalid = Test-VLiteS8Inputs $copy $scratch $local
        Assert (-not $invalid.Valid) 'Inputs admitted a noncanonical receipt'
    }
    foreach ($variant in @(
        @('zero unarchived budgets (decision 20g)', {
            param($m)
            $m.limits.commitBudget = 0; $m.limits.byteBudget = 0
            Set-Policy $m { param($p) $p.disposable_writer.max_unarchived_commits = 0; $p.disposable_writer.max_unarchived_bytes = 0 }
        }),
        @('originals listed in another order', {
            param($m)
            $reversed = @($m.infrastructure.originals)
            [Array]::Reverse($reversed)
            $m.infrastructure.originals = $reversed
        }),
        @('gateway at one replica', {
            param($m)
            Set-Body $m 'gw' { param($b) $b.properties.template.scale.maxReplicas = 1; $b.properties.template.scale.minReplicas = 1 }
            Set-Document $m 'gateway-config' { param($d) $d.max_replicas = 1 }
        }),
        @('gateway kid of 64 characters', { param($m) Set-Document $m 'gateway-config' { param($d) $d.active_kid = 'k_-0' * 16 } }),
        @('blob prefixes of 200 characters with dotted names', {
            param($m)
            foreach ($name in 'control-target', 'archive-target') {
                Set-Document $m $name { param($d) $d.prefix = ('t' * 191) + '/a.b_c-d/' }
            }
            Set-Policy $m { param($p) $p.target.prefix = ('t' * 191) + '/a.b_c-d/' }
        }),
        # Decision 35(h) ruling 3: the policy's closed schema is backup_policy.rs Policy's, whose other fields default.
        @('archive policy without the fields the product defaults', {
            param($m)
            Set-Policy $m { param($p) foreach ($key in 'interval_secs', 'keep_sets', 'keep_days', 'orphan_grace_hours') { $p.Remove($key) }; $p.archive.Remove('interval_secs') }
        }),
        # Foundation ruling (ii): the phase-1 manifest binds by its canonical bytes, whatever its file's layout.
        @('the phase-1 manifest as its canonical text', {
            param($m)
            $m.image.phase1Inputs = Write-Record (New-Name 'phase1-canonical') (ConvertTo-VLiteS8Canonical $imageInputs)
        }),
        # The capacity rows ruling (2026-12-05): a record whose budget is exactly the binding row's requirement fits.
        @('a capacity record budgeting exactly the binding row', {
            param($m)
            $m.configurations.capacity = Write-Record (New-Name 'capacity') $capacityRecordText.Replace('"budget_bytes":1073741824', '"budget_bytes":791478272')
        })
    )) {
        $copy = Copy-Doc $manifest
        & $variant[1] $copy | Out-Null
        $result = Test-VLiteS8Inputs $copy $scratch $local
        Assert $result.Valid "$($variant[0]) refused: $($result.Reasons -join '; ')"
    }
    foreach ($mutation in @(
        @('missing slices', { param($m) $m.Remove('slices') }, 'missing required input: s8-inputs.slices'),
        @('missing S7', { param($m) $m.slices.Remove('S7') }, 'S7'),
        @('version 1 manifest', { param($m) $m.version = 1 }, 'schema/version'),
        @('unknown top-level field', { param($m) $m.testHook = @{ isolated = $true } }, 'unknown input field: s8-inputs\.testHook'),
        @('symbolic candidate', { param($m) $m.candidateSha = 'main' }, 'candidateSha'),
        @('short harness SHA', { param($m) $m.harnessSha = 'abc' }, 'harnessSha'),
        @('tagged image', { param($m) $m.image.reference = 'repo:tag' }, 'repository@sha256'),
        @('URL image', { param($m) $m.image.reference = "https://repo/image@sha256:$('b' * 64)" }, 'repository@sha256'),
        @('empty path component', { param($m) $m.image.reference = "repo//image@sha256:$('b' * 64)" }, 'repository@sha256'),
        @('tag and digest', { param($m) $m.image.reference = "repo:tag@sha256:$('b' * 64)" }, 'repository@sha256'),
        @('uppercase digest', { param($m) $m.image.reference = "repo@sha256:$('B' * 64)" }, 'repository@sha256'),
        @('placeholder collector hash', { param($m) $m.collector.sha256 = 'TODO' }, 'placeholder'),
        @('placeholder tenant', { param($m) $m.identity.tenantId = '<tenant>' }, 'placeholder'),
        @('changed collector bytes', { param($m) $m.collector.sha256 = 'c' * 64 }, 'collector hash mismatch'),
        @('changed configuration bytes', { param($m) $m.configurations.lifecycleFault.sha256 = 'c' * 64 }, 'configurations\.lifecycleFault hash mismatch'),
        @('artifact from another commit', { param($m) $m.slices.S2.artifacts[0].sha = 'd' * 40 }, 'source SHA mismatch'),
        @('ignored test', { param($m) $m.slices.S3.tests[0].ignored = 1 }, 'count mismatch'),
        @('S2 artifacts trimmed', { param($m) $m.slices.S2.artifacts = @($m.slices.S2.artifacts[0]) }, 'S2 (test refers to unknown|missing logical)'),
        @('S2 tests trimmed', { param($m) $m.slices.S2.tests[0].artifactIds = @('preparedImage') }, 'S2 missing mapped tests'),
        @('stale createdAt', { param($m) $m.createdAt = [DateTimeOffset]::UtcNow.AddHours(-2).ToString('o') }, 'stale/future'),
        @('future createdAt', { param($m) $m.createdAt = [DateTimeOffset]::UtcNow.AddMinutes(6).ToString('o') }, 'stale/future'),
        @('createdAt without offset', { param($m) $m.createdAt = '2026-12-01T00:00:00' }, 'offset'),
        @('missing byte budget', { param($m) $m.limits.Remove('byteBudget') }, 'limits\.byteBudget'),
        # G1 and decision 20(g): budgets are nonnegative integers bound to the archive policy.
        @('negative budget', { param($m) $m.limits.commitBudget = -1 }, 'nonnegative integer budget required: commitBudget'),
        @('fractional budget', { param($m) $m.limits.byteBudget = 10.5 }, 'nonnegative integer budget required: byteBudget'),
        @('zero replica cap', { param($m) $m.limits.maxReplicas = 0 }, 'positive limit required: maxReplicas'),
        @('budget differs from the policy', { param($m) $m.limits.commitBudget = 7 }, 'commitBudget must equal archive policy'),
        @('byte budget differs from the policy', { param($m) Set-Policy $m { param($p) $p.disposable_writer.max_unarchived_bytes = 1025 } }, 'byteBudget must equal archive policy'),
        @('legacy policy without budgets', { param($m) Set-Policy $m { param($p) $p.Remove('disposable_writer') } }, 'disposable_writer'),
        @('policy with backup drills', { param($m) Set-Policy $m { param($p) $p.drill_every = 24 } }, 'drill_every 0'),
        @('policy with retention', { param($m) Set-Policy $m { param($p) $p.retention_enabled = $true } }, 'retention_enabled false'),
        # Decision 35(h) ruling 3: drv projects the archive policy too, so it is schema-checked against backup_policy.rs
        # (each struct denies unknown fields, and cloud_backup.rs Target holds no secret), with the target and the
        # switches seed-publish admits (backup_policy::check_writer_target and read_writer_policy).
        @('policy with a token field', { param($m) Set-Policy $m { param($p) $p.sas_token = 'x' } }, 'configurations\.budget has a field backup_policy\.rs Policy does not: sas_token\z'),
        @('policy with a key file', { param($m) Set-Policy $m { param($p) $p.shared_key_file = '/run/vlite/key' } }, 'configurations\.budget has a field backup_policy\.rs Policy does not: shared_key_file\z'),
        @('policy field in another case', { param($m) Set-Policy $m { param($p) $p.Remove('keep_days'); $p.Keep_Days = 30 } }, 'backup_policy\.rs Policy does not: Keep_Days\z'),
        @('policy archive with a key', { param($m) Set-Policy $m { param($p) $p.archive.key = 'x' } }, 'configurations\.budget archive has a field backup_policy\.rs ArchivePolicy does not: key\z'),
        @('policy archive that is not an object', { param($m) Set-Policy $m { param($p) $p.archive = 'enabled' } }, 'configurations\.budget archive must be an object'),
        @('policy budget with an extra cap', { param($m) Set-Policy $m { param($p) $p.disposable_writer.max_unarchived_seconds = 1 } }, 'configurations\.budget disposable_writer has a field backup_policy\.rs DisposableWriterPolicy does not: max_unarchived_seconds\z'),
        @('policy target with a client ID', { param($m) Set-Policy $m { param($p) $p.target.client_id = $runActor.objectId } }, 'configurations\.budget target must be exactly documents\.archive-target''s account, auth, container, coordination_container and prefix \(backup_policy::check_writer_target\)\z'),
        @('policy target with an account key', { param($m) Set-Policy $m { param($p) $p.target.account_key = 'x' } }, 'configurations\.budget target must be exactly documents\.archive-target'),
        @('policy target with an endpoint', { param($m) Set-Policy $m { param($p) $p.target.endpoint = 'https://vhas8x.blob.core.windows.net' } }, 'configurations\.budget target must be exactly'),
        @('policy target on the control container', { param($m) Set-Policy $m { param($p) $p.target.container = 's8-control' } }, 'configurations\.budget target must be exactly'),
        @('policy target on another prefix', { param($m) Set-Policy $m { param($p) $p.target.prefix = 'tenants/other/' } }, 'configurations\.budget target must be exactly'),
        @('policy target coordinating elsewhere', { param($m) Set-Policy $m { param($p) $p.target.coordination_container = 's8-data' } }, 'configurations\.budget target must be exactly'),
        @('policy target without its coordination container', { param($m) Set-Policy $m { param($p) $p.target.Remove('coordination_container') } }, 'configurations\.budget target must be exactly'),
        @('policy target with a shared key', { param($m) Set-Policy $m { param($p) $p.target.auth = 'emulator_shared_key' } }, 'configurations\.budget target must be exactly'),
        @('policy target in another account', { param($m) Set-Policy $m { param($p) $p.target.account = 'vhas8aaaaaaaaaaaa' } }, 'configurations\.budget target must be exactly'),
        @('policy target account in uppercase', { param($m) Set-Policy $m { param($p) $p.target.account = $p.target.account.ToUpperInvariant() } }, 'configurations\.budget target must be exactly'),
        @('policy target prefix in another case', { param($m) Set-Policy $m { param($p) $p.target.prefix = 'Tenants/synthetic-1/' } }, 'configurations\.budget target must be exactly'),
        @('policy without a target', { param($m) Set-Policy $m { param($p) $p.Remove('target') } }, 'configurations\.budget target must be exactly'),
        @('policy not enabled', { param($m) Set-Policy $m { param($p) $p.enabled = $false } }, 'configurations\.budget must set enabled and archive\.enabled to true \(backup_policy::read_writer_policy\)\z'),
        @('policy enabled by default only', { param($m) Set-Policy $m { param($p) $p.Remove('enabled') } }, 'configurations\.budget must set enabled and archive\.enabled to true'),
        @('policy enabled as text', { param($m) Set-Policy $m { param($p) $p.enabled = 'true' } }, 'configurations\.budget must set enabled and archive\.enabled to true'),
        @('policy without its archive', { param($m) Set-Policy $m { param($p) $p.Remove('archive') } }, 'configurations\.budget must set enabled and archive\.enabled to true'),
        @('policy with its archive off', { param($m) Set-Policy $m { param($p) $p.archive.enabled = $false } }, 'configurations\.budget must set enabled and archive\.enabled to true'),
        # G2: the S2 flags and the frozen help line.
        @('missing --writer-profile', { param($m) $m.flags = @($m.flags | Where-Object { $_ -cne '--writer-profile' }) }, 'missing runtime flag: --writer-profile'),
        @('missing --writer-image-root', { param($m) $m.flags = @($m.flags | Where-Object { $_ -cne '--writer-image-root' }) }, 'missing runtime flag: --writer-image-root'),
        # Section 8 (C2d): the capacity file's flag is a frozen S2 flag, and the help line names it.
        @('missing --writer-image-capacity-file', { param($m) $m.flags = @($m.flags | Where-Object { $_ -cne '--writer-image-capacity-file' }) }, 'missing runtime flag: --writer-image-capacity-file\z'),
        @('only the old flag set', { param($m) $m.flags = @('--serve-mode') }, 'missing runtime flag'),
        @('help without the frozen line', { param($m) $m.configurations.localImageHelp = Write-Record (New-Name 'help') ($helpText.Replace('[--writer-image-capacity-file <json>] ', '')) }, 'frozen S2 help line'),
        @('help of the interface before C2d', { param($m) $m.configurations.localImageHelp = Write-Record (New-Name 'help') ("usage: vlite-server [<db>]`n" +
            "[--writer-profile legacy|disposable-v1 | VLITE_WRITER_PROFILE] [--writer-image-root <dir>] (disposable-v1 only)`n") }, '\Aimage help lacks the frozen S2 help line'),
        @('flag absent from the help', { param($m) $m.flags += '--writer-budget' }, 'runtime flag absent from image help: --writer-budget'),
        # G3 and decision 20(h): the profile comes from the authority marker.
        @('legacy writer profile', { param($m) $m.identity.writerProfile = 'legacy' }, 'writerProfile must be disposable-v1'),
        @('profile file configuration', { param($m) $m.configurations.profile = @{ path = 'record.txt'; sha256 = $hash } }, 'unknown input field: configurations\.profile'),
        @('profile digest identity', { param($m) $m.identity.profileSha256 = $hash }, 'unknown input field: identity\.profileSha256'),
        # Decision 35(h) ruling 3: seed-publish generates the lineage (23(c)), so no input can name it; the run
        # identity takes it from the binding step's product half (scope.lineage).
        @('a lineage input', { param($m) $m.identity.lineage = '0123456789abcdef' }, 'identity\.lineage is retired \(decision 35\(h\) ruling 3\): seed-publish generates the lineage, and the run identity takes it from the binding step''s scope\.lineage\z'),
        @('a malformed lineage input', { param($m) $m.identity.lineage = 'lineage-1' }, 'identity\.lineage is retired \(decision 35\(h\) ruling 3\)'),
        @('installation ID with a slash', { param($m) $m.identity.installationId = 'a/b' }, 'identity\.installationId'),
        # S7a finding 1 (HA batch 45): seed-publish, authority init and the writer start refuse an installation ID
        # that isn't 16 lowercase hex (backup_policy::valid_installation). The seed and binding driver steps pass
        # identity.tenantId as their tenant, which both verbs require as 32 lowercase hex (tenant_provisioning::is_hex).
        @('installation ID the old grammar admitted', { param($m) $m.identity.installationId = 'installation-1' }, 'identity\.installationId must be 16 lowercase hex'),
        @('installation ID in uppercase hex', { param($m) $m.identity.installationId = 'A1B2C3D4E5F60718' }, 'identity\.installationId must be 16 lowercase hex'),
        @('installation ID of 15 hex', { param($m) $m.identity.installationId = 'a1b2c3d4e5f6071' }, 'identity\.installationId must be 16 lowercase hex'),
        @('installation ID of 17 hex', { param($m) $m.identity.installationId = 'a1b2c3d4e5f607180' }, 'identity\.installationId must be 16 lowercase hex'),
        @('tenant ID not hex', { param($m) $m.identity.tenantId = 'synthetic-1' }, 'identity\.tenantId must be 32 lowercase hex'),
        @('tenant ID in uppercase hex', { param($m) $m.identity.tenantId = 'FEDCBA9876543210FEDCBA9876543210' }, 'identity\.tenantId must be 32 lowercase hex'),
        @('tenant ID of 31 hex', { param($m) $m.identity.tenantId = 'fedcba9876543210fedcba987654321' }, 'identity\.tenantId must be 32 lowercase hex'),
        @('tenant ID of 33 hex', { param($m) $m.identity.tenantId = 'fedcba9876543210fedcba98765432100' }, 'identity\.tenantId must be 32 lowercase hex'),
        @('S5 without the profile marker', { param($m) Remove-Artifact $m 'S5' 'profileMarker' }, 'S5 missing logical artifact mapping: profileMarker'),
        @('S5 without the managed transfer', { param($m) Remove-Artifact $m 'S5' 'managedTransfer' }, 'S5 missing logical artifact mapping: managedTransfer'),
        @('S2 without the witness log', { param($m) Remove-Artifact $m 'S2' 'witnessLog' }, 'S2 missing logical artifact mapping: witnessLog'),
        @('S7 without the barrier matrix', { param($m) Remove-Artifact $m 'S7' 'barrierMatrix' }, 'S7 missing logical artifact mapping: barrierMatrix'),
        # G13 and decisions 20(e) and (i): the frozen baseline and the reused environment.
        @('six originals', { param($m) $m.infrastructure.originals = @($m.infrastructure.originals[0..5]) }, 'seven'),
        @('renamed original', { param($m) $m.infrastructure.originals[0].name += 'x'; $m.infrastructure.originals[0].id += 'x' }, 'original'),
        @('original name not matching its ID', { param($m) $m.infrastructure.originals[3].name = 'NRMS-other' }, 'original'),
        @('original with another type', { param($m) $m.infrastructure.originals[6].type = 'Microsoft.App/jobs' }, 'original'),
        @('duplicate original', { param($m) $m.infrastructure.originals[2] = $m.infrastructure.originals[1] }, 'original'),
        @('another ME_ group', { param($m) $m.infrastructure.managedGroupId = "/subscriptions/$subscription/resourceGroups/ME_other" }, 'ME_'),
        @('the test environment', { param($m) $m.infrastructure.environmentId = $originals[2].id }, 'qual environment'),
        @('manifest-listed resources', { param($m) $m.infrastructure.resources = @() }, 'unknown input field: infrastructure\.resources'),
        @('manifest-listed grants', { param($m) $m.infrastructure.grants = @() }, 'unknown input field: infrastructure\.grants'),
        # Decision 26 (amends 20f): no reader input at all. A disposable-v1 reader is strict v2,
        # generated in-run from a VerifiedEnrollment; legacy and v1 configs are refused.
        @('legacy reader config', { param($m) $m.configurations.reader = Write-JsonRecord (New-Name 'reader') $readerConfig }, 'configurations\.reader is retired \(decision 26\)'),
        @('strict reader config', { param($m) $copy = Copy-Doc $readerConfig; $copy.enrollment_target = @{ prefix = 'x' }; $m.configurations.reader = Write-JsonRecord (New-Name 'reader') $copy }, 'configurations\.reader is retired \(decision 26\)'),
        @('reader config by reference only', { param($m) $m.configurations.reader = @{ path = 'record.txt'; sha256 = $hash } }, 'configurations\.reader is retired \(decision 26\)'),
        # D3 ruling 4 (slice F): the hash-only records that the bodies, documents and identity supersede.
        @('retired writer record', { param($m) $m.configurations.writer = @{ path = 'record.txt'; sha256 = $hash } }, 'configurations\.writer is retired \(D3 ruling 4\): bodies\.w0 carries the writer''s command line, and the documents, configurations\.budget and the in-run key bundle every file it reads\z'),
        @('retired archive authority record', { param($m) $m.configurations.archiveAuthority = @{ path = 'record.txt'; sha256 = $hash } }, 'configurations\.archiveAuthority is retired \(D3 ruling 4\): documents\.archive-target and identity'),
        @('retired gateway trust record', { param($m) $m.configurations.trustGateway = @{ path = 'record.txt'; sha256 = $hash } }, 'configurations\.trustGateway is retired \(D3 ruling 4\): documents\.gateway-config and backend-trust'),
        @('a retired record in another case', { param($m) $m.configurations.TrustGateway = @{ path = 'record.txt'; sha256 = $hash } }, 'unknown input field: configurations\.TrustGateway'),
        # Decisions 20(b) and (d): the phase-1 receipt of the production build.
        @('image not the receipt digest', { param($m) $m.image.reference = "$login/vlite-s8@sha256:$('e' * 64)" }, 'receipt digest'),
        @('image outside the run ACR', { param($m) $m.image.reference = "example.invalid/vlite@sha256:$('b' * 64)" }, 'receipt digest'),
        @('barrier build target', { param($m) Set-Receipt $m { param($r) $r.target = 'gateway-measure' } }, 'production api build'),
        @('build arguments', { param($m) Set-Receipt $m { param($r) $r.buildArgs = @('VLITE_IMAGE_BINS=all') } }, 'production api build'),
        # Decision 20(b) as amended (2026-12-07): the default build arguments, which the receipt recorded as [], now refuse.
        @('no build arguments', { param($m) Set-Receipt $m { param($r) $r.buildArgs = @() } }, 'production api build'),
        @('another Dockerfile', { param($m) Set-Receipt $m { param($r) $r.dockerfile = 'bindings/manylinux.Dockerfile' } }, 'production api build'),
        @('receipt for another run', { param($m) Set-Receipt $m { param($r) $r.runId = 'aaaaaaaaaaaa' } }, 'not for this run'),
        @('receipt for another candidate', { param($m) Set-Receipt $m { param($r) $r.candidateSha = 'e' * 40 } }, 'not for this run'),
        @('receipt registry outside the run', { param($m) Set-Receipt $m { param($r) $r.registryId = $registryId.Replace("vhas8${runId}acr", 'foreignacr') } }, 'run-owned ACR'),
        @('receipt with an extra tag', { param($m) Set-Receipt $m { param($r) $r.registryTags.extra = 'x' } }, 'measurement tags'),
        @('receipt for another owner', { param($m) Set-Receipt $m { param($r) $r.registryTags.vliteMeasurementOwner = 'someone' } }, 'measurement tags'),
        @('receipt with an unknown field', { param($m) Set-Receipt $m { param($r) $r.features = 'ha-fault-barriers' } }, 'unknown image receipt field'),
        @('receipt schema 1', { param($m) Set-Receipt $m { param($r) $r.schema = 'vlite.s8-image-receipt/1' } }, 'image receipt schema'),
        @('receipt schema 2', { param($m) Set-Receipt $m { param($r) $r.schema = 'vlite.s8-image-receipt/2' } }, 'image receipt schema'),
        @('missing binary hash', { param($m) Set-Receipt $m { param($r) $r.Remove('binary_sha256') } }, 'image receipt missing binary_sha256'),
        @('missing binary run', { param($m) Set-Receipt $m { param($r) $r.Remove('binary_run_id') } }, 'image receipt missing binary_run_id'),
        @('uppercase binary hash', { param($m) Set-Receipt $m { param($r) $r.binary_sha256 = 'B7' * 32 } }, 'binary_sha256'),
        @('bad binary run', { param($m) Set-Receipt $m { param($r) $r.binary_run_id = 'cb-2' } }, 'binary_run_id'),
        @('same binary run', { param($m) Set-Receipt $m { param($r) $r.binary_run_id = $r.buildRunId } }, 'binary_run_id'),
        @('BOM in schema', { param($m) Set-Receipt $m { param($r) $r.schema += [char]0xfeff } }, 'restricted profile'),
        @('receipt without a plan binding', { param($m) Set-Receipt $m { param($r) $r.phase1PlanSha256 = 'x' } }, 'phase1PlanSha256'),
        # Slice E: phase 2 admits only the baseline phase 1 captured, by the receipt's hash.
        @('receipt without a baseline', { param($m) Set-Receipt $m { param($r) $r.Remove('baselineSha256') } }, 'image receipt missing baselineSha256'),
        @('receipt with a malformed baseline hash', { param($m) Set-Receipt $m { param($r) $r.baselineSha256 = 'D' * 64 } }, 'baselineSha256 must be lowercase SHA-256'),
        @('receipt from another registry operation', { param($m) Set-Receipt $m { param($r) $r.registryOperationId = 'image-registry' } }, 'not the phase-1 registry create'),
        # Body admission: run apps stay inside the plan and the rulings.
        @('missing gateway body', { param($m) $m.bodies.Remove('gw') }, 'bodies\.gw'),
        # Decision 32 and F2e ruling 1: the reader is absent, so its body is a retired input.
        @('a reader body', { param($m) $m.bodies.rd = $m.bodies.gw }, 'bodies\.rd is retired \(decision 32'),
        # Decision 35(h): the seeded bootstrap is the tenant's only transfer, so the plan has no second
        # writer, and its body is a deferred input until CR-HA-R3 adds w1 back.
        @('a second writer body', { param($m) $m.bodies.w1 = $m.bodies.w0 }, $deferredBody),
        @('body in the test environment', { param($m) Set-Body $m 'w0' { param($b) $b.properties.managedEnvironmentId = $originals[2].id } }, 'qual environment'),
        @('body naming both environment fields', { param($m) Set-Body $m 'w0' { param($b) $b.properties.environmentId = $environmentId } }, 'qual environment'),
        @('body with a tag image', { param($m) Set-Body $m 'gw' { param($b) $b.properties.template.containers[0].image = "$login/vlite-s8:latest" } }, 'phase-1 digest'),
        @('body with the S7 hook capability', { param($m) Set-Body $m 'w0' { param($b) $b.properties.template.containers[0].env += @{ name = 'VLITE_HA_CONTROL'; value = '/run/vlite/control' } } }, 'VLITE_HA_CONTROL'),
        @('body with a file share', { param($m) Set-Body $m 'w0' { param($b) $b.properties.template.volumes[1] = @{ name = 'vlite-data'; storageType = 'AzureFile'; storageName = 'share' } } }, 'no file shares'),
        @('body with a secret value', { param($m) Set-Body $m 'drv' { param($b) $b.properties.configuration.secrets[0].value = 'x' } }, 'names only'),
        @('body with a Key Vault secret', { param($m) Set-Body $m 'gw' { param($b) $b.properties.configuration.secrets[0].keyVaultUrl = 'https://vault.invalid/secrets/x' } }, 'names only'),
        @('volume with an undeclared secret', { param($m) Set-Body $m 'w0' { param($b) $b.properties.template.volumes[0].secrets[0].secretRef = 'other-g1' } }, 'undeclared secret'),
        @('body with public ingress', { param($m) Set-Body $m 'gw' { param($b) $b.properties.configuration.ingress.external = $true } }, 'internal'),
        @('disposable writer without its profile', { param($m) Set-Body $m 'w0' { param($b) $a = @($b.properties.template.containers[0].args); $b.properties.template.containers[0].args = @($a[4..($a.Count - 1)]) } }, 'disposable-v1'),
        @('env with an undeclared secret', { param($m) Set-Body $m 'w0' { param($b) $b.properties.template.containers[0].env += @{ name = 'VLITE_TOKEN'; secretRef = 'other-g1' } } }, 'must not read a secret from env'),
        @('env reading a declared secret', { param($m) Set-Body $m 'gw' { param($b) $b.properties.template.containers[0].env += @{ name = 'VLITE_SIGNING_KEY'; secretRef = 'gw-seed-g1' } } }, 'must not read a secret from env'),
        # Decision 25 ruling 1: each role's exact templates.ps1 generation-1 set, projected as files.
        @('writer with a token secret', { param($m) Set-Body $m 'w0' { param($b) $b.properties.configuration.secrets += @{ name = 'admin-token-g1' }; $b.properties.template.volumes[0].secrets += @{ secretRef = 'admin-token-g1'; path = 'admin-token' } } }, 'exactly the w0 set'),
        @('gateway without its signing seed', { param($m) Set-Body $m 'gw' { param($b) $b.properties.configuration.secrets = @($b.properties.configuration.secrets | Where-Object { $_.name -cne 'gw-seed-g1' }); $b.properties.template.volumes[0].secrets = @($b.properties.template.volumes[0].secrets | Where-Object { $_.secretRef -cne 'gw-seed-g1' }) } }, 'exactly the gw set'),
        @('writer with the gateway seed', { param($m) Set-Body $m 'w0' { param($b) $b.properties.configuration.secrets += @{ name = 'gw-seed-g1' }; $b.properties.template.volumes[0].secrets += @{ secretRef = 'gw-seed-g1'; path = 'signing-key' } } }, 'exactly the w0 set'),
        @('gateway with the archive policy', { param($m) Set-Body $m 'gw' { param($b) $b.properties.configuration.secrets += @{ name = 'archive-policy-g1' }; $b.properties.template.volumes[0].secrets += @{ secretRef = 'archive-policy-g1'; path = 'archive-policy.json' } } }, 'exactly the gw set'),
        @('driver with the gateway config', { param($m) Set-Body $m 'drv' { param($b) $b.properties.configuration.secrets += @{ name = 'gateway-config-g1' }; $b.properties.template.volumes[0].secrets += @{ secretRef = 'gateway-config-g1'; path = 'gateway.json' } } }, 'exactly the drv set'),
        # HW4-09: drv's fourth file (decision 41 ruling 1) is part of its exact set.
        @('driver without its evidence target', { param($m) Set-Body $m 'drv' { param($b) $b.properties.configuration.secrets = @($b.properties.configuration.secrets | Where-Object { $_.name -cne 'evidence-target-g1' }); $b.properties.template.volumes[0].secrets = @($b.properties.template.volumes[0].secrets | Where-Object { $_.secretRef -cne 'evidence-target-g1' }) } }, 'exactly the drv set'),
        @('secret projected to another file', { param($m) Set-Body $m 'w0' { param($b) $b.properties.template.volumes[0].secrets[0].path = 'policy.json' } }, 'projects each secret once, to its templates.ps1 file name'),
        @('secrets projected to each other''s files', { param($m) Set-Body $m 'gw' { param($b) $s = $b.properties.template.volumes[0].secrets; $p = $s[0].path; $s[0].path = $s[1].path; $s[1].path = $p } }, 'to its templates.ps1 file name'),
        @('secret projected twice', { param($m) Set-Body $m 'w0' { param($b) $b.properties.template.volumes[0].secrets += @{ secretRef = 'verify-g1'; path = 'public-keys.json' } } }, 'projects each secret once'),
        @('projection with a file mode', { param($m) Set-Body $m 'w0' { param($b) $b.properties.template.volumes[0].secrets[0].mode = 420 } }, 'projects each secret once'),
        @('declared secret not projected', { param($m) Set-Body $m 'w0' { param($b) $b.properties.template.volumes[0].secrets = @($b.properties.template.volumes[0].secrets | Where-Object { $_.secretRef -cne 'verify-g1' }) } }, 'must project every one of its secrets'),
        @('no Secret volume', { param($m) Set-Body $m 'drv' { param($b) $b.properties.template.volumes = @($b.properties.template.volumes[1]); $b.properties.template.containers[0].volumeMounts = @($b.properties.template.containers[0].volumeMounts[1]) } }, 'exactly one Secret volume'),
        @('two Secret volumes', { param($m) Set-Body $m 'gw' { param($b) $b.properties.template.volumes += @{ name = 'vlite-keys'; storageType = 'Secret'; secrets = @(@{ secretRef = 'verify-g1'; path = 'public-keys.json' }) } } }, 'exactly one Secret volume'),
        @('secrets mounted outside /run/vlite', { param($m) Set-Body $m 'drv' { param($b) $b.properties.template.containers[0].volumeMounts[0].mountPath = '/etc/vlite' } }, 'must mount its secrets at /run/vlite'),
        @('secrets mounted twice', { param($m) Set-Body $m 'w0' { param($b) $b.properties.template.containers[0].volumeMounts += @{ volumeName = 'vlite-config'; mountPath = '/data/config' } } }, 'must mount its secrets at /run/vlite'),
        @('secrets not mounted', { param($m) Set-Body $m 'w0' { param($b) $b.properties.template.containers[0].volumeMounts = @($b.properties.template.containers[0].volumeMounts | Where-Object { $_.volumeName -cne 'vlite-config' }) } }, 'must mount its secrets at /run/vlite'),
        # Decision 25 rulings 2 and 3: hashed documents and the pinned keygen tool.
        @('version 2 manifest', { param($m) $m.version = 2 }, 'version 9 required'),
        @('version 3 manifest', { param($m) $m.version = 3 }, 'version 9 required'),
        @('version 4 manifest', { param($m) $m.version = 4 }, 'version 9 required'),
        # Decision 36 item 6 (version 6): runActor is the run actor, exactly its object ID and type.
        @('version 5 manifest', { param($m) $m.version = 5 }, 'version 9 required'),
        # h-wiring D5 (version 7): logWorkspaceCustomerId, and D4's optional producerPolicyApproval.
        @('version 6 manifest', { param($m) $m.version = 6 }, '\Aunknown s8-inputs schema/version \(version 9 required\)\z'),
        @('version 6 manifest without the workspace', { param($m) $m.version = 6; $m.Remove('logWorkspaceCustomerId') }, '\Amissing required input: s8-inputs\.logWorkspaceCustomerId\z'),
        # Foundation ruling (ii) (version 8): image.phase1Inputs, phase 1's own manifest.
        @('version 7 manifest', { param($m) $m.version = 7 }, '(?-i)\Aunknown s8-inputs schema/version \(version 9 required\)\z'),
        @('version 7 manifest without the phase-1 manifest', { param($m) $m.version = 7; $m.image.Remove('phase1Inputs') }, '(?-i)\Aunknown s8-inputs schema/version \(version 9 required\)\z'),
        # Batch 74 (version 9): the optional ciEvidence, which Run requires (the coordinator's ruling Q1).
        @('version 8 manifest', { param($m) $m.version = 8 }, '(?-i)\Aunknown s8-inputs schema/version \(version 9 required\)\z'),
        @('version 10 manifest', { param($m) $m.version = 10 }, '(?-i)\Aunknown s8-inputs schema/version \(version 9 required\)\z'),
        @('version 9 as a string', { param($m) $m.version = '9' }, '(?-i)\Aunknown s8-inputs schema/version \(version 9 required\)\z'),
        @('version 9 as a fraction', { param($m) $m.version = 9.0 }, '(?-i)\Aunknown s8-inputs schema/version \(version 9 required\)\z'),
        @('missing phase-1 manifest', { param($m) $m.image.Remove('phase1Inputs') }, '(?-i)\Amissing required input: image\.phase1Inputs\z'),
        @('phase-1 manifest by path alone', { param($m) $m.image.phase1Inputs = 'phase1-inputs.json' }, '(?-i)\Amissing object: image\.phase1Inputs\z'),
        @('phase-1 manifest changed after hashing', { param($m) $m.image.phase1Inputs = @{ path = $m.image.phase1Inputs.path; sha256 = ('e' * 64) } }, '(?-i)\Aimage\.phase1Inputs hash mismatch\z'),
        @('phase-1 manifest that is not JSON', { param($m) $m.image.phase1Inputs = Write-Record (New-Name 'phase1-text') 'schema=s8-image-inputs' }, '(?-i)\Aimage\.phase1Inputs is not valid JSON'),
        @('phase-1 manifest in an array', { param($m) $m.image.phase1Inputs = Write-Record (New-Name 'phase1-array') ('[' + (ConvertTo-VLiteS8Canonical $imageInputs) + ']') }, '(?-i)\Aimage\.phase1Inputs must be a JSON object\z'),
        @('another phase-1 manifest', { param($m) $copy = Copy-Doc $imageInputs; $copy.createdAt = [DateTimeOffset]::UtcNow.AddMinutes(-1).ToString('o'); $m.image.phase1Inputs = Write-JsonRecord (New-Name 'phase1-other') $copy }, '(?-i)\Aimage\.phase1Inputs is not phase 1''s manifest: its canonical bytes do not hash to the receipt''s phase1PlanSha256\z'),
        @('phase-1 manifest with a field added', { param($m) $copy = Copy-Doc $imageInputs; $copy.note = 'x'; $m.image.phase1Inputs = Write-JsonRecord (New-Name 'phase1-extra') $copy }, '(?-i)\Aimage\.phase1Inputs is not phase 1''s manifest'),
        @('the receipt as the phase-1 manifest', { param($m) $m.image.phase1Inputs = $m.image.receipt }, '(?-i)\Aimage\.phase1Inputs is not phase 1''s manifest'),
        @('phase-1 manifest under another name', { param($m) $m.image.phase1Plan = $m.image.phase1Inputs; $m.image.Remove('phase1Inputs') }, '(?-i)\Amissing required input: image\.phase1Inputs\z'),
        @('an extra image field', { param($m) $m.image.phase1Plan = $m.image.phase1Inputs }, '(?-i)\Aunknown input field: image\.phase1Plan\z'),
        @('missing workspace customer ID', { param($m) $m.Remove('logWorkspaceCustomerId') }, '\Amissing required input: s8-inputs\.logWorkspaceCustomerId\z'),
        @('uppercase workspace customer ID', { param($m) $m.logWorkspaceCustomerId = $m.logWorkspaceCustomerId.ToUpperInvariant() }, '\AlogWorkspaceCustomerId must be the Log Analytics workspace customer ID as a lowercase GUID\z'),
        @('workspace customer ID in braces', { param($m) $m.logWorkspaceCustomerId = '{' + $m.logWorkspaceCustomerId + '}' }, '\AlogWorkspaceCustomerId must be the Log Analytics workspace customer ID as a lowercase GUID\z'),
        @('workspace customer ID without dashes', { param($m) $m.logWorkspaceCustomerId = $m.logWorkspaceCustomerId.Replace('-', '') }, '\AlogWorkspaceCustomerId must be the Log Analytics workspace customer ID as a lowercase GUID\z'),
        @('workspace ARM ID as the customer ID', { param($m) $m.logWorkspaceCustomerId = $originals[6].id }, '\AlogWorkspaceCustomerId must be the Log Analytics workspace customer ID as a lowercase GUID\z'),
        @('workspace customer ID as a number', { param($m) $m.logWorkspaceCustomerId = 7 }, '\AlogWorkspaceCustomerId must be the Log Analytics workspace customer ID as a lowercase GUID\z'),
        @('policy approval as a string', { param($m) $m.producerPolicyApproval = 'approved' }, '\Amissing object: producerPolicyApproval\z'),
        @('policy approval without its commit', { param($m) $m.producerPolicyApproval = @{ path = $script:VLiteS8ProducerPolicyPath; sha256 = ('a' * 64) } }, '\Amissing required input: producerPolicyApproval\.commit\z'),
        @('policy approval with an extra field', { param($m) $m.producerPolicyApproval = @{ path = $script:VLiteS8ProducerPolicyPath; sha256 = ('a' * 64); commit = $sha; approver = 'x' } }, '\Aunknown input field: producerPolicyApproval\.approver\z'),
        @('policy approval with a short commit', { param($m) $m.producerPolicyApproval = @{ path = $script:VLiteS8ProducerPolicyPath; sha256 = ('a' * 64); commit = $sha.Substring(0, 12) } }, '\AproducerPolicyApproval\.commit must be a full lowercase Git SHA\z'),
        @('policy approval at an uppercase commit', { param($m) $m.producerPolicyApproval = @{ path = $script:VLiteS8ProducerPolicyPath; sha256 = ('a' * 64); commit = $sha.ToUpperInvariant() } }, '\AproducerPolicyApproval\.commit must be a full lowercase Git SHA\z'),
        @('policy approval at a commit that is not an ancestor', { param($m) $m.producerPolicyApproval = @{ path = $script:VLiteS8ProducerPolicyPath; sha256 = ('a' * 64); commit = ('0' * 40) } }, '\AproducerPolicyApproval\.commit must be a landed HA commit, an ancestor of candidateSha\z'),
        @('policy approval at another path', { param($m) $m.producerPolicyApproval = @{ path = $artifactPath; sha256 = $artifactHash; commit = $sha } }, '\AproducerPolicyApproval\.path must be src/server/tenant_provisioning/d9_readers/s8-producer-policy\.json\z'),
        @('policy approval before the document lands', { param($m) $m.producerPolicyApproval = @{ path = $script:VLiteS8ProducerPolicyPath; sha256 = ('a' * 64); commit = $policyRootCommit } }, '\AproducerPolicyApproval\.path is not a document at producerPolicyApproval\.commit\z'),
        @('policy approval with an uppercase hash', { param($m) $m.producerPolicyApproval = @{ path = $script:VLiteS8ProducerPolicyPath; sha256 = ('A' * 64); commit = $sha } }, '\AproducerPolicyApproval must name a commit \(40 lowercase hex\) and a sha256 \(64 lowercase hex\)\z'),
        @('missing run actor', { param($m) $m.Remove('runActor') }, 'missing required input: s8-inputs\.runActor'),
        @('run actor as a string', { param($m) $m.runActor = $runActor.objectId }, '\ArunActor must be an object with exactly objectId and principalType\z'),
        @('run actor with an extra field', { param($m) $m.runActor.tenantId = (New-VLiteS8Guid 'fixture-tenant') }, '\Aunknown input field: runActor\.tenantId\z'),
        @('run actor without its object ID', { param($m) $m.runActor.Remove('objectId') }, '\ArunActor\.objectId must be the run actor''s object ID as a lowercase GUID\z'),
        @('run actor with an uppercase GUID', { param($m) $m.runActor.objectId = $runActor.objectId.ToUpperInvariant() }, '\ArunActor\.objectId must be the run actor''s object ID as a lowercase GUID\z'),
        @('run actor that is not a GUID', { param($m) $m.runActor.objectId = 'run-actor-1' }, '\ArunActor\.objectId must be the run actor''s object ID as a lowercase GUID\z'),
        @('run actor GUID in braces', { param($m) $m.runActor.objectId = '{' + $runActor.objectId + '}' }, '\ArunActor\.objectId must be the run actor''s object ID as a lowercase GUID\z'),
        @('run actor without its type', { param($m) $m.runActor.Remove('principalType') }, '\ArunActor\.principalType must be User or ServicePrincipal\z'),
        @('run actor that is a group', { param($m) $m.runActor.principalType = 'Group' }, '\ArunActor\.principalType must be User or ServicePrincipal\z'),
        @('run actor type in lower case', { param($m) $m.runActor.principalType = 'user' }, '\ArunActor\.principalType must be User or ServicePrincipal\z'),
        # Validation reads the run actor among the top-level fields, before any record.
        @('run actor and image both malformed', { param($m) $m.runActor.principalType = 'Group'; $m.image.reference = 'repo:tag' }, '\ArunActor\.principalType must be User or ServicePrincipal\z'),
        @('missing documents', { param($m) $m.Remove('documents') }, 'missing required input: s8-inputs\.documents'),
        @('missing document', { param($m) $m.documents.Remove('backend-trust') }, 'missing required input: documents\.backend-trust'),
        @('unknown document', { param($m) $m.documents['admin-token'] = $m.documents['backend-trust'] }, 'unknown input field: documents\.admin-token'),
        @('document changed after hashing', { param($m) $m.documents['control-target'] = @{ path = $m.documents['control-target'].path; sha256 = ('e' * 64) } }, 'documents\.control-target hash mismatch'),
        @('document that is not JSON', { param($m) $m.documents['backend-trust'] = Write-Record (New-Name 'not-json') 'audience=vlite' }, 'documents\.backend-trust is not valid JSON'),
        @('document with a placeholder', { param($m) Set-Document $m 'backend-trust' { param($d) $d.audience = '<audience>' } }, 'placeholder/empty input: documents\.backend-trust\.audience'),
        @('gateway config that is not an object', { param($m) $m.documents['gateway-config'] = Write-Record (New-Name 'gateway-array') '[1]' }, 'documents\.gateway-config must be a JSON object'),
        @('uppercase gateway kid', { param($m) Set-Document $m 'gateway-config' { param($d) $d.active_kid = 'S8-kid' } }, 'active_kid must be 1-64'),
        @('gateway kid over 64 characters', { param($m) Set-Document $m 'gateway-config' { param($d) $d.active_kid = 'k' * 65 } }, 'active_kid must be 1-64'),
        @('gateway kid that is not a string', { param($m) Set-Document $m 'gateway-config' { param($d) $d.active_kid = 7 } }, 'active_kid must be 1-64'),
        @('gateway signing key elsewhere', { param($m) Set-Document $m 'gateway-config' { param($d) $d.signing_key_file = '/data/signing-key' } }, 'projected signing key and public bundle'),
        @('gateway bundle elsewhere', { param($m) Set-Document $m 'gateway-config' { param($d) $d.public_key_bundle_file = '/run/vlite/keys.json' } }, 'projected signing key and public bundle'),
        @('gateway control state from another file', { param($m) Set-Document $m 'gateway-config' { param($d) $d.control_state.target_file = '/run/vlite/archive-target.json' } }, 'gateway-config control_state must be the projected control target'),
        @('gateway control state with a prefix', { param($m) Set-Document $m 'gateway-config' { param($d) $d.control_state.prefix = 'x/' } }, 'gateway-config control_state must be'),
        @('gateway control object with a path', { param($m) Set-Document $m 'gateway-config' { param($d) $d.control_state.object = 'tenants/control.json' } }, 'gateway-config control_state must be'),
        # Decision 35(h) ruling 3: the binding step passes this object as campaign-binding's --object, so it follows
        # control_state::valid_object_name without a slash: lowercase, not . or .., and none of the protocols' own objects.
        @('uppercase control object', { param($m) foreach ($name in 'gateway-config', 'backend-trust') { Set-Document $m $name { param($d) $d.control_state.object = 'Control.json' } } }, 'documents\.gateway-config control_state must be the projected control target and one object name'),
        @('control object ..', { param($m) foreach ($name in 'gateway-config', 'backend-trust') { Set-Document $m $name { param($d) $d.control_state.object = '..' } } }, 'gateway-config control_state must be'),
        @('control object .', { param($m) foreach ($name in 'gateway-config', 'backend-trust') { Set-Document $m $name { param($d) $d.control_state.object = '.' } } }, 'gateway-config control_state must be'),
        @('control object the owner record', { param($m) foreach ($name in 'gateway-config', 'backend-trust') { Set-Document $m $name { param($d) $d.control_state.object = 'owner.json' } } }, 'gateway-config control_state must be'),
        @('control object the authority record', { param($m) foreach ($name in 'gateway-config', 'backend-trust') { Set-Document $m $name { param($d) $d.control_state.object = 'authority.json' } } }, 'gateway-config control_state must be'),
        @('control object of 129 characters', { param($m) foreach ($name in 'gateway-config', 'backend-trust') { Set-Document $m $name { param($d) $d.control_state.object = 'o' * 129 } } }, 'gateway-config control_state must be'),
        @('gateway replicas below the body', { param($m) Set-Document $m 'gateway-config' { param($d) $d.max_replicas = 1 } }, 'max_replicas must equal the bodies\.gw scale maximum'),
        @('gateway replicas zero', { param($m) Set-Document $m 'gateway-config' { param($d) $d.max_replicas = 0 } }, 'max_replicas must equal'),
        @('gateway replicas as text', { param($m) Set-Document $m 'gateway-config' { param($d) $d.max_replicas = '2' } }, 'max_replicas must equal'),
        @('trust from a control projection', { param($m) Set-Document $m 'backend-trust' { param($d) $d.control_projection = @{ file = '/run/vlite/projection.json' } } }, 'not a projection'),
        @('trust bundle elsewhere', { param($m) Set-Document $m 'backend-trust' { param($d) $d.public_key_bundle_file = '/run/vlite/trust-keys.json' } }, 'projected public bundle'),
        @('trust control state from another file', { param($m) Set-Document $m 'backend-trust' { param($d) $d.control_state.target_file = '/run/vlite/control.json' } }, 'backend-trust control_state must be'),
        @('trust and gateway on different control objects', { param($m) Set-Document $m 'backend-trust' { param($d) $d.control_state.object = 'other.json' } }, 'same control object'),
        @('control target in another account', { param($m) Set-Document $m 'control-target' { param($d) $d.account = 'vhas8aaaaaaaaaaaa' } }, 'control-target must name the run account'),
        @('control target in the data container', { param($m) Set-Document $m 'control-target' { param($d) $d.container = 's8-data' } }, 'control-target must name the run account'),
        @('control target with a shared key', { param($m) Set-Document $m 'control-target' { param($d) $d.auth = 'emulator_shared_key' } }, 'control-target must name the run account'),
        @('control target with its own client ID', { param($m) Set-Document $m 'control-target' { param($d) $d.client_id = '00000000-0000-0000-0000-000000000001' } }, 'harness adds client_id'),
        @('control target with an endpoint', { param($m) Set-Document $m 'control-target' { param($d) $d.endpoint = 'https://example.invalid' } }, 'control-target must hold exactly'),
        @('control target with a coordination container', { param($m) Set-Document $m 'control-target' { param($d) $d.coordination_container = 's8-authority' } }, 'control-target must hold exactly'),
        @('archive target without its coordination container', { param($m) Set-Document $m 'archive-target' { param($d) $d.Remove('coordination_container') } }, 'archive-target must hold exactly'),
        @('archive target coordinating elsewhere', { param($m) Set-Document $m 'archive-target' { param($d) $d.coordination_container = 's8-control' } }, 'archive-target must name the run account'),
        @('archive target in the control container', { param($m) Set-Document $m 'archive-target' { param($d) $d.container = 's8-control' } }, 'archive-target must name the run account'),
        @('missing tools', { param($m) $m.Remove('tools') }, 'missing required input: s8-inputs\.tools'),
        @('keygen tool changed after hashing', { param($m) $m.tools.vliteServer = @{ path = $m.tools.vliteServer.path; sha256 = ('e' * 64) } }, 'tools\.vliteServer hash mismatch'),
        @('keygen tool from another commit', { param($m) $m.tools.vliteServerCandidateSha = ('e' * 40) }, 'built from candidateSha'),
        @('keygen tool with a version claim', { param($m) $m.tools.vliteServer.version = '0.7.9' }, 'unknown input field: tools\.vliteServer\.version'),
        @('a second tool', { param($m) $m.tools.az = $m.tools.vliteServer }, 'unknown input field: tools\.az'),
        # D3 ruling 1: the build receipt beside the harness-built binary.
        @('missing build receipt', { param($m) $m.tools.Remove('vliteServerBuild') }, 'missing required input: tools\.vliteServerBuild'),
        @('build receipt changed after hashing', { param($m) $m.tools.vliteServerBuild = @{ path = $m.tools.vliteServerBuild.path; sha256 = ('e' * 64) } }, 'tools\.vliteServerBuild hash mismatch'),
        @('build receipt record with an extra field', { param($m) $m.tools.vliteServerBuild.signed = 'yes' }, 'unknown input field: tools\.vliteServerBuild\.signed'),
        @('build receipt outside the build outputs', { param($m) $m.tools.vliteServerBuild = Write-JsonRecord (New-Name 'build') $toolBuild }, 'harness build outputs'),
        @('tool outside the build outputs', { param($m) $m.tools.vliteServer = Write-Record (New-Name 'vlite-server') 'offline fixture: keygen runs through a fake runner' }, 'harness build outputs'),
        @('body on another workload profile', { param($m) Set-Body $m 'gw' { param($b) $b.properties.workloadProfileName = 'D4' } }, 'Consumption'),
        # Ruling A: w0 is a disposable-v1 writer too, so its legacy body of decision 20(a) refuses.
        @('legacy seed writer', { param($m) Set-Body $m 'w0' { param($b) $a = @($b.properties.template.containers[0].args); $b.properties.template.containers[0].args = @('/data/vectors.vlite') + @($a[4..($a.Count - 1)]) } }, 'bodies\.w0 must run --writer-profile disposable-v1 .*ruling A'),
        @('w0 with the legacy profile', { param($m) Set-Body $m 'w0' { param($b) $b.properties.template.containers[0].args[1] = 'legacy' } }, 'bodies\.w0 must run --writer-profile disposable-v1'),
        @('w0 root outside /data', { param($m) Set-Body $m 'w0' { param($b) $b.properties.template.containers[0].args[3] = '/tmp/writer-images' } }, 'bodies\.w0 must run --writer-profile disposable-v1'),
        # F2 ruling 4: a disposable-v1 writer serves no memory bindings (decision 27(a)). The product's
        # startup refusal, writer_memory_bindings_unsupported, stays the backstop.
        @('w0 with a memory bindings file', { param($m) Set-Body $m 'w0' { param($b) $b.properties.template.containers[0].args += @('--memory-bindings-file', '/run/vlite/memory-bindings.json') } }, 'bodies\.w0 must not configure memory bindings'),
        @('w0 with memory bindings from env', { param($m) Set-Body $m 'w0' { param($b) $b.properties.template.containers[0].env += @(@{ name = 'VLITE_MEMORY_BINDINGS_FILE'; value = '/run/vlite/memory-bindings.json' }) } }, 'bodies\.w0 must not configure memory bindings'),
        # Every body runs the server binary itself, so the argument checks see its whole command line.
        @('w0 with the bindings flag in its command', { param($m) Set-Body $m 'w0' { param($b) $b.properties.template.containers[0].command = @('/usr/local/bin/vlite-server', '--memory-bindings-file', '/run/vlite/memory-bindings.json') } }, 'bodies\.w0 command must be exactly \["/usr/local/bin/vlite-server"\]'),
        @('gateway under a shell', { param($m) Set-Body $m 'gw' { param($b) $b.properties.template.containers[0].command = @('/bin/sh', '-c') } }, 'bodies\.gw command must be exactly'),
        @('driver job without a command', { param($m) Set-Body $m 'drv' { param($b) $b.properties.template.containers[0].Remove('command') } }, 'bodies\.drv command must be exactly'),
        @('writer command as one string', { param($m) Set-Body $m 'w0' { param($b) $b.properties.template.containers[0].command = '/usr/local/bin/vlite-server' } }, 'bodies\.w0 command must be exactly'),
        @('gateway outside gateway mode', { param($m) Set-Body $m 'gw' { param($b) $b.properties.template.containers[0].args = @('--serve-mode', 'writer') } }, 'gateway'),
        @('writer with two replicas', { param($m) Set-Body $m 'w0' { param($b) $b.properties.template.scale.maxReplicas = 2 } }, 'maxReplicas'),
        @('gateway above the replica cap', { param($m) Set-Body $m 'gw' { param($b) $b.properties.template.scale.maxReplicas = 3 } }, 'maxReplicas'),
        @('body using another role identity', { param($m) Set-Body $m 'gw' { param($b) $assigned = @{}; $assigned[$identityId.w0] = @{}; $b.identity.userAssignedIdentities = $assigned } }, 'run identity'),
        @('body with its own measurement tag', { param($m) Set-Body $m 'w0' { param($b) $b.tags.vliteMeasurement = $runId } }, 'measurement tags'),
        @('body with its own registry', { param($m) Set-Body $m 'w0' { param($b) $b.properties.configuration.registries = @(@{ server = $login; identity = $identityId.w0 }) } }, 'registries'),
        @('driver job with retries', { param($m) Set-Body $m 'drv' { param($b) $b.properties.configuration.replicaRetryLimit = 1 } }, 'one manual execution'),
        @('driver job with ingress', { param($m) Set-Body $m 'drv' { param($b) $b.properties.configuration.ingress = @{ external = $false } } }, 'one manual execution'),
        @('second container', { param($m) Set-Body $m 'w0' { param($b) $b.properties.template.containers += @{ name = 'sidecar'; image = $imageReference } } }, 'single vlite container'),
        @('body in another region', { param($m) Set-Body $m 'w0' { param($b) $b.location = 'eastus' } }, 'location'),
        @('body for another app name', { param($m) Set-Body $m 'w0' { param($b) $b.name = 'vlite-ha-test-20261126' } }, 'planned resource'),
        @('body with an unknown field', { param($m) Set-Body $m 'w0' { param($b) $b.kind = 'workflowapp' } }, 'unsupported field'),
        # Section 8: w0's root is a direct child of /data, whose volume drv's probe measures as the root's parent, and its
        # args name the capacity file phase 2 generates, once, at its projected path.
        @('w0 root nested under /data', { param($m) Set-Body $m 'w0' { param($b) $b.properties.template.containers[0].args[3] = '/data/writer-images/x' } }, '\Abodies\.w0 must run --writer-profile disposable-v1 with --writer-image-root a direct child of /data \(ruling A: no legacy writer runs on a marked record; section 8: drv''s probe measures that root''s parent, the /data volume\)\z'),
        @('w0 root /data/..', { param($m) Set-Body $m 'w0' { param($b) $b.properties.template.containers[0].args[3] = '/data/..' } }, 'bodies\.w0 must run --writer-profile disposable-v1 with --writer-image-root a direct child of /data'),
        @('w0 root given twice', { param($m) Set-Body $m 'w0' { param($b) $b.properties.template.containers[0].args += @('--writer-image-root', '/data/writer-images') } }, 'bodies\.w0 must run --writer-profile disposable-v1 with --writer-image-root a direct child of /data'),
        @('w0 without its capacity file', { param($m) Set-Body $m 'w0' { param($b) $a = @($b.properties.template.containers[0].args); $b.properties.template.containers[0].args = @($a[0..3]) + @($a[6..($a.Count - 1)]) } }, '\Abodies\.w0 must pass --writer-image-capacity-file /run/vlite/writer-image-capacity\.json once: the measured capacity file phase 2 generates \(section 8\)\z'),
        @('w0 capacity file elsewhere', { param($m) Set-Body $m 'w0' { param($b) $b.properties.template.containers[0].args[5] = '/data/writer-image-capacity.json' } }, 'bodies\.w0 must pass --writer-image-capacity-file /run/vlite/writer-image-capacity\.json once'),
        @('w0 capacity file given twice', { param($m) Set-Body $m 'w0' { param($b) $b.properties.template.containers[0].args += @('--writer-image-capacity-file', '/run/vlite/writer-image-capacity.json') } }, 'bodies\.w0 must pass --writer-image-capacity-file /run/vlite/writer-image-capacity\.json once'),
        @('w0 data volume mounted elsewhere', { param($m) Set-Body $m 'w0' { param($b) $b.properties.template.containers[0].volumeMounts[1].mountPath = '/var/lib/vlite' } }, '\Abodies\.w0 must mount one vlite-data EmptyDir at /data and nothing else at or under it: the writers'' volume spec, which drv''s probe measures \(section 8\)\z'),
        @('w0 data volume under another name', { param($m) Set-Body $m 'w0' { param($b) $b.properties.template.volumes[1].name = 'vlite-scratch'; $b.properties.template.containers[0].volumeMounts[1].volumeName = 'vlite-scratch' } }, 'bodies\.w0 must mount one vlite-data EmptyDir at /data'),
        @('w0 with a second volume under /data', { param($m) Set-Body $m 'w0' { param($b) $b.properties.template.volumes += @{ name = 'vlite-cache'; storageType = 'EmptyDir' }; $b.properties.template.containers[0].volumeMounts += @{ volumeName = 'vlite-cache'; mountPath = '/data/cache' } } }, 'bodies\.w0 must mount one vlite-data EmptyDir at /data and nothing else at or under it'),
        @('gateway with the capacity file', { param($m) Set-Body $m 'gw' { param($b) $b.properties.template.containers[0].args += @('--writer-image-capacity-file', '/run/vlite/writer-image-capacity.json') } }, '\Abodies\.gw must not pass --writer-image-capacity-file: only w0 reads the capacity file \(section 8\)\z'),
        # F2d ruling 1: drv's own template is exactly the capacity probe on w0's root, with w0's data volume, mount and resources.
        @('driver job running another verb', { param($m) Set-Body $m 'drv' { param($b) $b.properties.template.containers[0].args = @('authority', 'show', '--target-file', '/run/vlite/archive-target.json') } }, '\Abodies\.drv args must be exactly the capacity probe, writer-image-probe --writer-image-root with w0''s root \(F2d ruling 1\)\z'),
        @('probe on another root', { param($m) Set-Body $m 'drv' { param($b) $b.properties.template.containers[0].args[2] = '/data/other-images' } }, 'bodies\.drv args must be exactly the capacity probe'),
        @('probe with an extra argument', { param($m) Set-Body $m 'drv' { param($b) $b.properties.template.containers[0].args += @('--writer-image-capacity-file', '/run/vlite/writer-image-capacity.json') } }, 'bodies\.drv args must be exactly the capacity probe'),
        @('probe without its root', { param($m) Set-Body $m 'drv' { param($b) $b.properties.template.containers[0].args = @('writer-image-probe') } }, 'bodies\.drv args must be exactly the capacity probe'),
        @('probe volume mounted elsewhere', { param($m) Set-Body $m 'drv' { param($b) $b.properties.template.containers[0].volumeMounts[1].mountPath = '/scratch' } }, '\Abodies\.drv must mount one vlite-data EmptyDir at /data and nothing else at or under it'),
        @('probe volume other than w0''s', { param($m) Set-Body $m 'drv' { param($b) $b.properties.template.volumes[1].mountOptions = 'uid=1000' } }, '\Abodies\.drv vlite-data volume and mount must equal w0''s \(F2d ruling 1\)\z'),
        @('probe mount other than w0''s', { param($m) Set-Body $m 'drv' { param($b) $b.properties.template.containers[0].volumeMounts[1].subPath = 'probe' } }, '\Abodies\.drv vlite-data volume and mount must equal w0''s \(F2d ruling 1\)\z'),
        @('probe on fewer vCPUs', { param($m) Set-Body $m 'drv' { param($b) $b.properties.template.containers[0].resources = @{ cpu = 0.25; memory = '0.5Gi' } } }, '\Abodies\.drv resources must equal w0''s: ACA sizes a replica''s ephemeral storage by its vCPUs \(F2d ruling 1\)\z'),
        @('probe with more memory', { param($m) Set-Body $m 'drv' { param($b) $b.properties.template.containers[0].resources.memory = '2Gi' } }, 'bodies\.drv resources must equal w0''s'),
        # Section 8 (decision 24(d)): configurations.capacity is the approved capacity record, never a fixture or a
        # product test profile, and every bound the generator checks holds.
        @('capacity record that is no record', { param($m) $m.configurations.capacity = @{ path = 'record.txt'; sha256 = $hash } }, '\Aconfigurations\.capacity must be the approved capacity record \(vlite\.s8-capacity-record/1, section 8\): s8_capacity_refused: '),
        @('capacity record of the S7 fixture profile', { param($m) $m.configurations.capacity = Write-Record (New-Name 'capacity') $capacityRecordText.Replace('vlite-s8-qual-0p5cpu.1', 's7-harness-fixture-v1') }, '\Aconfigurations\.capacity must be the approved capacity record \(vlite\.s8-capacity-record/1, section 8\): s8_capacity_refused: measurement_profile_id fixture\z'),
        @('capacity record of a product test profile', { param($m) $m.configurations.capacity = Write-Record (New-Name 'capacity') $capacityRecordText.Replace('vlite-s8-qual-0p5cpu.1', 'measured-profile') }, 's8_capacity_refused: measurement_profile_id product test\z'),
        @('capacity record below the restore permit', { param($m) $m.configurations.capacity = Write-Record (New-Name 'capacity') $capacityRecordText.Replace('"additional_peak_bytes":268435456', '"additional_peak_bytes":234881023') }, 's8_capacity_refused: additional_peak_bytes floor\z'),
        @('capacity record with an extra field', { param($m) $m.configurations.capacity = Write-Record (New-Name 'capacity') $capacityRecordText.Replace('{"schema"', '{"approved_by":"x","schema"') }, 's8_capacity_refused: object fields\z'),
        @('capacity record changed after hashing', { param($m) $m.configurations.capacity = @{ path = $m.configurations.capacity.path; sha256 = ('e' * 64) } }, 'configurations\.capacity hash mismatch'),
        # The capacity rows ruling (2026-12-05): the record must budget every w0 row before any Azure call, and the run
        # may not take more snapshots or checkpoints than the rows charge: at most 8 h active, snapshots at least hourly
        # apart and checkpoints at least 5 min apart. The fixture sits at all three caps, so equality is admitted.
        @('a capacity record one byte short of the binding row', { param($m) $m.configurations.capacity = Write-Record (New-Name 'capacity') $capacityRecordText.Replace('"budget_bytes":1073741824', '"budget_bytes":791478271') },
            '(?-i)\Aconfigurations\.capacity must budget every w0 row of the scenario table \(section 8\): s8_capacity_refused: writer row budget\z'),
        @('an active window a second beyond 8 h', { param($m) $m.limits.activeSeconds = 28801 },
            '(?-i)\Alimits\.activeSeconds must be at most 28800, the window the scenario table''s capacity terms charge one writer attempt for \(section 8\)\z'),
        @('snapshots a second more often than hourly', { param($m) Set-Policy $m { param($p) $p.interval_secs = 3599 } },
            '(?-i)\Aarchive policy needs interval_secs of at least 3600 and archive\.interval_secs of at least 300, the intervals the scenario table''s capacity terms are counted at \(section 8\)\z'),
        @('checkpoints a second more often than every 5 min', { param($m) Set-Policy $m { param($p) $p.archive.interval_secs = 299 } },
            '(?-i)\Aarchive policy needs interval_secs of at least 3600 and archive\.interval_secs of at least 300, '),
        @('a snapshot interval as a string', { param($m) Set-Policy $m { param($p) $p.interval_secs = '3600' } }, '(?-i)\Aarchive policy needs interval_secs of at least 3600 '),
        @('a snapshot interval beyond the product''s', { param($m) Set-Policy $m { param($p) $p.interval_secs = 604801 } }, '(?-i)\Aarchive policy needs interval_secs of at least 3600 '),
        @('a checkpoint interval beyond the product''s', { param($m) Set-Policy $m { param($p) $p.archive.interval_secs = 86401 } }, '(?-i)\Aarchive policy needs interval_secs of at least 3600 ')
    )) {
        $copy = Copy-Doc $manifest
        & $mutation[1] $copy | Out-Null
        $result = Test-VLiteS8Inputs $copy $scratch $local
        Assert (-not $result.Valid) "Manifest mutation admitted: $($mutation[0])"
        Assert (($result.Reasons -join '; ') -match $mutation[2]) "$($mutation[0]) refused for the wrong reason: $($result.Reasons -join '; ')"
    }
    # Batch 74 (s8-inputs version 9; the coordinator's ruling Q1): the optional ciEvidence names the go SHA's CI run (its
    # repository, run ID and attempt) and the capture of that run's bytes, which Run replays (dd009-s8-run-composition.md
    # sections 2.3 and 3). Its members are compared ordinally, and the capture is a record in the run folder, checked by
    # its bytes' SHA-256 alone: its content is the replay's to judge. Every case is recorded before one assertion, so a run
    # against the pre-change module lists each it fails.
    $v9 = [Collections.Generic.List[string]]::new()
    function Expect-V9([bool]$Value, [string]$Label) { $script:Checks++; if (-not $Value) { $v9.Add($Label) } }
    $captureRecord = Write-Record 'github-capture.json' '{"schema":"vlite.s8-github-capture/1","note":"bytes only: the replay judges them"}'
    function New-CiEvidence {
        # Ordinal-keyed, as ConvertFrom-VLiteS8Json's maps are, so a key and its U+00AD twin are two keys on both shells.
        $value = [Collections.Hashtable]::new([StringComparer]::OrdinalIgnoreCase)
        $value['repository'] = 'mahpate/Vlite'
        $value['runId'] = 13579246801
        $value['attempt'] = 1
        $capture = [Collections.Hashtable]::new([StringComparer]::OrdinalIgnoreCase)
        $capture['path'] = $captureRecord.path
        $capture['sha256'] = $captureRecord.sha256
        $value['capture'] = $capture
        return $value
    }
    $soft = [string][char]0x00AD
    foreach ($case in @(
        @('ciEvidence', { param($m) $m['ciEvidence'] = New-CiEvidence }),
        @('ciEvidence at its bounds', { param($m) $e = New-CiEvidence; $e['runId'] = 9007199254740991; $e['attempt'] = 9007199254740991; $m['ciEvidence'] = $e }),
        @('ciEvidence at run 1, attempt 1', { param($m) $e = New-CiEvidence; $e['runId'] = 1; $m['ciEvidence'] = $e }),
        @('ciEvidence for a dotted repository named .github', { param($m) $e = New-CiEvidence; $e['repository'] = 'a.b_c-d/.github'; $m['ciEvidence'] = $e }),
        @('ciEvidence for a repository named ..x', { param($m) $e = New-CiEvidence; $e['repository'] = '..x/x..'; $m['ciEvidence'] = $e })
    )) {
        $copy = Copy-Doc $manifest
        & $case[1] $copy | Out-Null
        $result = Test-VLiteS8Inputs $copy $scratch $local
        Expect-V9 $result.Valid "v9 admits $($case[0]) ($($result.Reasons -join '; '))"
        $trip = Test-VLiteS8Inputs (Copy-Doc $copy) $scratch $local
        Expect-V9 $trip.Valid "v9 admits $($case[0]) after a JSON round trip ($($trip.Reasons -join '; '))"
    }
    $ciRepository = '(?-i)\A' + [regex]::Escape('ciEvidence.repository must be owner/name: two segments of A-Za-z0-9_.- characters, neither . nor ..') + '\z'
    $ciNumber = { param([string]$Member) '(?-i)\A' + [regex]::Escape("ciEvidence.$Member must be a JSON integer from 1 to 2^53-1") + '\z' }
    function Set-Ci($Manifest, [scriptblock]$Change) { $e = New-CiEvidence; & $Change $e; $Manifest['ciEvidence'] = $e }
    function Format-V9Value($Value) {
        if ($null -eq $Value) { return 'null' }
        if ($Value -isnot [string]) { return "[$($Value.GetType().Name)] $Value" }
        return (-join @(foreach ($c in $Value.ToCharArray()) { if ([int]$c -lt 0x20 -or [int]$c -gt 0x7E) { 'U+{0:X4}' -f [int]$c } else { [string]$c } }))
    }
    $ciRefusals = [Collections.Generic.List[object]]::new()
    foreach ($case in @(
        @('ciEvidence as a string', { param($m) $m['ciEvidence'] = 'mahpate/Vlite' }, '(?-i)\Amissing object: ciEvidence\z'),
        @('ciEvidence as a list', { param($m) $m['ciEvidence'] = @(New-CiEvidence) }, '(?-i)\Amissing object: ciEvidence\z'),
        @('ciEvidence as null', { param($m) $m['ciEvidence'] = $null }, '(?-i)\Amissing required input: s8-inputs\.ciEvidence\z'),
        @('ciEvidence named in another case', { param($m) $m['CIEvidence'] = New-CiEvidence }, '(?-i)\Aunknown input field: s8-inputs\.CIEvidence\z'),
        @('ciEvidence named with U+00AD', { param($m) $m["ciEvidence$soft"] = New-CiEvidence }, ('(?-i)\Aunknown input field: s8-inputs\.' + [regex]::Escape("ciEvidence$soft") + '\z')),
        @('ciEvidence and its U+00AD twin', { param($m) $m['ciEvidence'] = New-CiEvidence; $m["ciEvidence$soft"] = New-CiEvidence },
            ('(?-i)\Aunknown input field: s8-inputs\.' + [regex]::Escape("ciEvidence$soft") + '\z')),
        # The top level's fields are now matched ordinally too: a field's U+00AD twin is not that field.
        @('runId and its U+00AD twin', { param($m) $m["runId$soft"] = $m['runId'] }, ('(?-i)\Aunknown input field: s8-inputs\.' + [regex]::Escape("runId$soft") + '\z')),
        @('ciEvidence without its repository', { param($m) Set-Ci $m { param($e) $e.Remove('repository') } }, '(?-i)\Amissing required input: ciEvidence\.repository\z'),
        @('ciEvidence without its run ID', { param($m) Set-Ci $m { param($e) $e.Remove('runId') } }, '(?-i)\Amissing required input: ciEvidence\.runId\z'),
        @('ciEvidence without its attempt', { param($m) Set-Ci $m { param($e) $e.Remove('attempt') } }, '(?-i)\Amissing required input: ciEvidence\.attempt\z'),
        @('ciEvidence without its capture', { param($m) Set-Ci $m { param($e) $e.Remove('capture') } }, '(?-i)\Amissing required input: ciEvidence\.capture\z'),
        @('ciEvidence with another member', { param($m) Set-Ci $m { param($e) $e['workflow'] = 'ci.yml' } }, '(?-i)\Aunknown input field: ciEvidence\.workflow\z'),
        @('ciEvidence with runId in another case', { param($m) Set-Ci $m { param($e) $e.Remove('runId'); $e['RunId'] = 1 } }, '(?-i)\Amissing required input: ciEvidence\.runId\z'),
        @('ciEvidence with runId named with U+00AD', { param($m) Set-Ci $m { param($e) $e.Remove('runId'); $e["runId$soft"] = 1 } }, '(?-i)\Amissing required input: ciEvidence\.runId\z'),
        @('ciEvidence with runId and its U+00AD twin', { param($m) Set-Ci $m { param($e) $e["runId$soft"] = 2 } },
            ('(?-i)\Aunknown input field: ciEvidence\.' + [regex]::Escape("runId$soft") + '\z')),
        @('ciEvidence with capture and its U+00AD twin', { param($m) Set-Ci $m { param($e) $e["capture$soft"] = $e['capture'] } },
            ('(?-i)\Aunknown input field: ciEvidence\.' + [regex]::Escape("capture$soft") + '\z')),
        @('an empty repository', { param($m) Set-Ci $m { param($e) $e['repository'] = '' } }, '(?-i)\Aunresolved placeholder/empty input: s8-inputs\.ciEvidence\.repository\z'),
        @('the capture as a string', { param($m) Set-Ci $m { param($e) $e['capture'] = $captureRecord.path } }, '(?-i)\Amissing object: ciEvidence\.capture\z'),
        @('the capture without its path', { param($m) Set-Ci $m { param($e) $e['capture'].Remove('path') } }, '(?-i)\Amissing required input: ciEvidence\.capture\.path\z'),
        @('the capture without its hash', { param($m) Set-Ci $m { param($e) $e['capture'].Remove('sha256') } }, '(?-i)\Amissing required input: ciEvidence\.capture\.sha256\z'),
        @('the capture with its length', { param($m) Set-Ci $m { param($e) $e['capture']['length'] = 10 } }, '(?-i)\Aunknown input field: ciEvidence\.capture\.length\z'),
        @('the capture with path and its U+00AD twin', { param($m) Set-Ci $m { param($e) $e['capture']["path$soft"] = 'github-capture.json' } },
            ('(?-i)\Aunknown input field: ciEvidence\.capture\.' + [regex]::Escape("path$soft") + '\z')),
        @('the capture with an uppercase hash', { param($m) Set-Ci $m { param($e) $e['capture']['sha256'] = $captureRecord.sha256.ToUpperInvariant() } },
            '(?-i)\AciEvidence\.capture\.sha256 must be lowercase SHA-256\z'),
        @('the capture with the hash of other bytes', { param($m) Set-Ci $m { param($e) $e['capture']['sha256'] = ('e' * 64) } }, '(?-i)\AciEvidence\.capture hash mismatch\z'),
        @('the capture rewritten after its record', {
            param($m)
            $changed = Write-Record (New-Name 'capture-rewritten') '{"capture":"as recorded"}'
            [IO.File]::WriteAllText((Join-Path $scratch $changed.path), '{"capture":"rewritten"}', $utf8)
            Set-Ci $m { param($e) $e['capture']['path'] = $changed.path; $e['capture']['sha256'] = $changed.sha256 }
        }, '(?-i)\AciEvidence\.capture hash mismatch\z'),
        @('the capture outside the run folder', { param($m) Set-Ci $m { param($e) $e['capture']['path'] = '../github-capture.json' } }, '(?-i)\Aunsafe evidence path: \.\./github-capture\.json\z'),
        @('the capture at an absolute path', { param($m) Set-Ci $m { param($e) $e['capture']['path'] = (Join-Path $scratch $captureRecord.path) } }, '(?-i)\Aunsafe evidence path: '),
        @('an absent capture', { param($m) Set-Ci $m { param($e) $e['capture']['path'] = 'absent-capture.json' } }, '(?-i)\Amissing evidence file: absent-capture\.json\z'),
        # ciEvidence is checked with the top-level inputs, right after the producer policy approval: before the image
        # and the records, so its own reason is the one reported.
        @('ciEvidence and the image both refused', { param($m) Set-Ci $m { param($e) $e['runId'] = 0 }; $m.image.reference = 'registry.invalid/vlite:latest' },
            (& $ciNumber 'runId'))
    )) { $ciRefusals.Add($case) }
    # The repository is GitHub's owner/name, as Get-VLiteS8GitHubRoot admits it; run and attempt are JSON integers from 1
    # to 2^53-1, never a string, a fraction or a boolean, which PowerShell would otherwise convert.
    foreach ($value in @('Vlite', 'mahpate/Vlite/extra', '/Vlite', 'mahpate/', './Vlite', 'mahpate/.', '../Vlite', 'mahpate/..', 'mah pate/Vlite',
        'mahpate/Vl:ite', "mahpate/Vl${soft}ite", ('mahpat' + [char]0x00E9 + '/Vlite'), ('mahpate/' + [char]0x212A + 'lite'), "mahpate/Vlite`n", 'mahpate\Vlite', 7,
        @('mahpate/Vlite'), $null)) {
        $ciRefusals.Add(@("the repository $(Format-V9Value $value)", { param($m) Set-Ci $m { param($e) $e['repository'] = $value } }.GetNewClosure(), $ciRepository))
    }
    foreach ($member in 'runId', 'attempt') {
        foreach ($value in @('13579246801', 1.0, 1.5, $true, 0, -1, 9007199254740992, [long]::MaxValue, [decimal]5, @(5), $null)) {
            $ciRefusals.Add(@("the $member $(Format-V9Value $value)", { param($m) Set-Ci $m { param($e) $e[$member] = $value } }.GetNewClosure(), (& $ciNumber $member)))
        }
    }
    foreach ($case in $ciRefusals) {
        $copy = Copy-Doc $manifest
        & $case[1] $copy | Out-Null
        $result = Test-VLiteS8Inputs $copy $scratch $local
        $got = $result.Reasons -join '; '
        Expect-V9 (-not $result.Valid -and $got -cmatch $case[2]) "v9 refuses $($case[0]) (wanted /$($case[2])/, got '$(Format-V9Value $got)')"
    }
    Assert ($v9.Count -eq 0) "v9 admission: $($v9 -join '; ')"
    # The ruling's caps are the fixture's own values, so the admitted fixture is the equality case of each.
    Assert ($manifest.limits.activeSeconds -eq 28800 -and $policy.interval_secs -eq 3600 -and $policy.archive.interval_secs -eq 300) 'The fixture no longer sits at the capacity rows ruling''s caps'
    # Validation budgets the rows it is given: none is no budget, and a row without its terms is the pinned blocker.
    $noRows = Test-VLiteS8Inputs $manifest $scratch $local -CapacityRows { @() }
    Assert (-not $noRows.Valid -and ($noRows.Reasons -join '; ') -ceq $script:VLiteS8CapacityNoWriterRow) "Validation admitted no writer row: $($noRows.Reasons -join '; ')"
    $undeclared = Test-VLiteS8Inputs $manifest $scratch $local -CapacityRows { Get-VLiteS8CapacityRows { , @([ordered]@{ id = 'S8-04'; disposition = 'live'; uses = @('w0'); capacity = $null }) } }
    Assert (-not $undeclared.Valid -and ($undeclared.Reasons -join '; ') -ceq $script:VLiteS8CapacityRowsUndeclared) "Validation admitted a w0 row without its terms: $($undeclared.Reasons -join '; ')"
    # Pre-go review F2 (coordinator rulings R1 and R2): a body's env is exactly what templates.ps1 generates for its role.
    # w0 and gw carry its four projection-witness variables with this run's values, in its order (templates.ps1:646-652):
    # identity.deploymentId, the planned app name, the role in lower case and the secret generation. drv carries none, as
    # templates.ps1's job carries none (:972). Every other variable, value or field refuses, and no refusal echoes a value,
    # so a literal credential in a body never reaches the plan, its output or evidence.
    # templates.ps1 needs PowerShell 7.2, so on both shells the suite reads its env lines rather than running it.
    $templateLines = @([IO.File]::ReadAllLines((Join-Path $script:VLiteS8Repo 'deploy/azure-container-apps/ha/templates.ps1')) | ForEach-Object { $_.Trim() })
    $templateEnv = @("@{ name = 'VLITE_HA_PROJECTION_DEPLOYMENT_ID'; value = `$Config.DeploymentId }",
        "@{ name = 'VLITE_HA_PROJECTION_APP_NAME'; value = `$Config[`"`${Role}Name`"] }",
        "@{ name = 'VLITE_HA_PROJECTION_ROLE'; value = `$Role.ToLowerInvariant() }",
        "@{ name = 'VLITE_HA_PROJECTION_GENERATION'; value = [string][int]`$Config.SecretGeneration }")
    $templateEnvAt = [Array]::IndexOf([string[]]$templateLines, $templateEnv[0])
    Assert ($templateEnvAt -gt 0 -and $templateLines[$templateEnvAt - 1] -ceq 'env = @(' -and $templateLines[$templateEnvAt + 4] -ceq ')' -and
        @(0..3 | Where-Object { $templateLines[$templateEnvAt + $_] -ceq $templateEnv[$_] }).Count -eq 4 -and
        @($templateLines | Where-Object { $_.Contains('VLITE_HA_PROJECTION_') }).Count -eq 4) 'templates.ps1''s app env is no longer the four projection-witness variables S8 admits'
    Assert (@($templateLines | Where-Object { $_ -ceq 'env = @()' }).Count -eq 1 -and @($templateLines | Where-Object { $_ -clike 'env = *' }).Count -eq 2) 'templates.ps1''s job env is no longer empty, or another template carries env'
    # The product's witness reads exactly these variables, and DEPLOYMENT_ID's grammar is the one admission checks.
    $projectionLines = @([IO.File]::ReadAllLines((Join-Path $script:VLiteS8Repo 'src/server/secret_projection.rs')) | ForEach-Object { $_.Trim() })
    foreach ($line in @('pub const ENV_DEPLOYMENT_ID: &str = "VLITE_HA_PROJECTION_DEPLOYMENT_ID";', 'pub const ENV_APP_NAME: &str = "VLITE_HA_PROJECTION_APP_NAME";',
        'pub const ENV_ROLE: &str = "VLITE_HA_PROJECTION_ROLE";', 'pub const ENV_GENERATION: &str = "VLITE_HA_PROJECTION_GENERATION";',
        '"deployment ID must match ^[a-z0-9][a-z0-9-]{0,62}$",')) {
        Assert (@($projectionLines | Where-Object { $_ -ceq $line }).Count -eq 1) "secret_projection.rs no longer has exactly one line: $line"
    }
    function Get-TemplateEnv([string]$Role, [string]$DeploymentId) {
        # templates.ps1's derivation with S8's values: Config.DeploymentId is identity.deploymentId, the app name is the
        # planned app's, the role is its template role's in lower case (w0 is a Writer, gw the Gateway), and the
        # generation is s8-secrets.ps1's. The job's template carries no env.
        if ($Role -ceq 'drv') { return , @() }
        $templateRole = 'Writer'
        if ($Role -ceq 'gw') { $templateRole = 'Gateway' }
        return , @([ordered]@{ name = 'VLITE_HA_PROJECTION_DEPLOYMENT_ID'; value = $DeploymentId },
            [ordered]@{ name = 'VLITE_HA_PROJECTION_APP_NAME'; value = "vha-s8-$runId-$Role" },
            [ordered]@{ name = 'VLITE_HA_PROJECTION_ROLE'; value = $templateRole.ToLowerInvariant() },
            [ordered]@{ name = 'VLITE_HA_PROJECTION_GENERATION'; value = [string][int]$script:VLiteS8SecretGeneration })
    }
    function Get-EnvRefusal([string]$Kind, [string]$Role, [string]$Name, [string]$Derived) {
        $label = "bodies.$Role"
        if ($Kind -ceq 'other') { return "$label env may set only the four VLITE_HA_PROJECTION_* variables templates.ps1 generates for this role: no other variable is admitted, so no credential reaches a body, the plan or evidence (pre-go review F2)" }
        if ($Kind -ceq 'job') { return "$label env must be empty, as templates.ps1's job env is: no variable is admitted, so no credential reaches a body, the plan or evidence (pre-go review F2)" }
        if ($Kind -ceq 'entry') { return "$label env entries must be exactly {name, value} with a string value, as templates.ps1 generates them: no valueFrom or other field (pre-go review F2)" }
        if ($Kind -ceq 'value') { return "$label env $Name must be $Derived, as templates.ps1 derives it for this role and run (pre-go review F2)" }
        if ($Kind -ceq 'order') { return "$label env must set each of the four VLITE_HA_PROJECTION_* variables once, in templates.ps1's order: VLITE_HA_PROJECTION_DEPLOYMENT_ID, VLITE_HA_PROJECTION_APP_NAME, VLITE_HA_PROJECTION_ROLE, VLITE_HA_PROJECTION_GENERATION (pre-go review F2)" }
        if ($Kind -ceq 'deployment') { return "identity.deploymentId must match ^[a-z0-9][a-z0-9-]{0,62}`$, the product's projection-witness grammar (secret_projection.rs): $label env carries it as VLITE_HA_PROJECTION_DEPLOYMENT_ID (pre-go review F2)" }
        throw "unknown env refusal kind $Kind"
    }
    function Set-BodyEnv($Manifest, [string]$Role, $Environment) {
        $body = New-TestBody $Role
        $body.properties.template.containers[0].env = $Environment
        $Manifest.bodies[$Role] = Write-JsonRecord (New-Name "body-$Role") $body
    }
    # The fixture's bodies are each role's template env, and admission takes each of them, rebuilt or with drv's absent.
    foreach ($role in 'w0', 'gw', 'drv') {
        Assert ((ConvertTo-VLiteS8Canonical @((New-TestBody $role).properties.template.containers[0].env)) -ceq
            (ConvertTo-VLiteS8Canonical (Get-TemplateEnv $role $manifest.identity.deploymentId))) "The fixture's $role env is not templates.ps1's for it"
    }
    $longDeployment = 'd' + ('0' * 61) + 'z'
    foreach ($case in @(
        @('each role''s env rebuilt from templates.ps1''s derivation', { param($m) foreach ($role in 'w0', 'gw', 'drv') { Set-BodyEnv $m $role (Get-TemplateEnv $role 'deployment-1') } }),
        @('drv without an env field', { param($m) Set-Body $m 'drv' { param($b) $b.properties.template.containers[0].Remove('env') } }),
        # L3-N1: templates.ps1 derives each body's vliteHaDeployment tag from the same ID.
        @('a 63-character deployment ID that every body carries', { param($m) $m.identity.deploymentId = $longDeployment
            foreach ($role in 'w0', 'gw', 'drv') {
                Set-Body $m $role { param($b)
                    $b.tags.vliteHaDeployment = $longDeployment
                    $b.properties.template.containers[0].env = Get-TemplateEnv $role $longDeployment
                }
            } })
    )) {
        $copy = Copy-Doc $manifest
        & $case[1] $copy | Out-Null
        $result = Test-VLiteS8Inputs $copy $scratch $local
        Assert $result.Valid "Env acceptance '$($case[0])' refused: $($result.Reasons -join '; ')"
    }
    # A synthetic credential: never a real one, and its value must appear in no refusal.
    $envSecret = 'vlite-synthetic-' + [guid]::NewGuid().ToString('N')
    $gwName = "vha-s8-$runId-gw"
    foreach ($case in @(
        @('a literal auth token on w0', { param($m) Set-Body $m 'w0' { param($b) $b.properties.template.containers[0].env += @{ name = 'VLITE_AUTH_TOKEN'; value = $envSecret } } }, (Get-EnvRefusal 'other' 'w0')),
        @('a literal auth token on gw', { param($m) Set-Body $m 'gw' { param($b) $b.properties.template.containers[0].env += @{ name = 'VLITE_AUTH_TOKEN'; value = $envSecret } } }, (Get-EnvRefusal 'other' 'gw')),
        @('a literal auth token on drv', { param($m) Set-BodyEnv $m 'drv' @(@{ name = 'VLITE_AUTH_TOKEN'; value = $envSecret }) }, (Get-EnvRefusal 'job' 'drv')),
        @('an admin token before the witness', { param($m) Set-BodyEnv $m 'w0' (@(@{ name = 'VLITE_ADMIN_TOKEN'; value = $envSecret }) + (Get-TemplateEnv 'w0' 'deployment-1')) }, (Get-EnvRefusal 'other' 'w0')),
        @('an unknown variable', { param($m) Set-Body $m 'gw' { param($b) $b.properties.template.containers[0].env += @{ name = 'RUST_LOG'; value = 'trace' } } }, (Get-EnvRefusal 'other' 'gw')),
        @('memory bindings on gw', { param($m) Set-Body $m 'gw' { param($b) $b.properties.template.containers[0].env += @{ name = 'VLITE_MEMORY_BINDINGS_FILE'; value = '/run/vlite/memory-bindings.json' } } }, (Get-EnvRefusal 'other' 'gw')),
        @('memory bindings on drv', { param($m) Set-BodyEnv $m 'drv' @(@{ name = 'VLITE_MEMORY_BINDINGS_FILE'; value = '/run/vlite/memory-bindings.json' }) }, (Get-EnvRefusal 'job' 'drv')),
        @('a witness name in another case', { param($m) Set-Body $m 'w0' { param($b) $b.properties.template.containers[0].env[2].name = 'vlite_ha_projection_role' } }, (Get-EnvRefusal 'other' 'w0')),
        @('the witness on the job', { param($m) Set-BodyEnv $m 'drv' (Get-TemplateEnv 'gw' 'deployment-1') }, (Get-EnvRefusal 'job' 'drv')),
        @('a credential as the deployment ID', { param($m) Set-Body $m 'gw' { param($b) $b.properties.template.containers[0].env[0].value = $envSecret } }, (Get-EnvRefusal 'value' 'gw' 'VLITE_HA_PROJECTION_DEPLOYMENT_ID' 'identity.deploymentId')),
        @('another app''s name', { param($m) Set-Body $m 'gw' { param($b) $b.properties.template.containers[0].env[1].value = "vha-s8-$runId-w0" } }, (Get-EnvRefusal 'value' 'gw' 'VLITE_HA_PROJECTION_APP_NAME' "the planned app name $gwName")),
        @('the writer role on the gateway', { param($m) Set-Body $m 'gw' { param($b) $b.properties.template.containers[0].env[2].value = 'writer' } }, (Get-EnvRefusal 'value' 'gw' 'VLITE_HA_PROJECTION_ROLE' 'gateway')),
        @('S8''s own role name', { param($m) Set-Body $m 'w0' { param($b) $b.properties.template.containers[0].env[2].value = 'w0' } }, (Get-EnvRefusal 'value' 'w0' 'VLITE_HA_PROJECTION_ROLE' 'writer')),
        @('another generation', { param($m) Set-Body $m 'w0' { param($b) $b.properties.template.containers[0].env[3].value = '2' } }, (Get-EnvRefusal 'value' 'w0' 'VLITE_HA_PROJECTION_GENERATION' '1')),
        @('a noncanonical generation', { param($m) Set-Body $m 'gw' { param($b) $b.properties.template.containers[0].env[3].value = '01' } }, (Get-EnvRefusal 'value' 'gw' 'VLITE_HA_PROJECTION_GENERATION' '1')),
        @('a credential as the generation', { param($m) Set-Body $m 'w0' { param($b) $b.properties.template.containers[0].env[3].value = $envSecret } }, (Get-EnvRefusal 'value' 'w0' 'VLITE_HA_PROJECTION_GENERATION' '1')),
        @('a generation as a number', { param($m) Set-Body $m 'gw' { param($b) $b.properties.template.containers[0].env[3].value = 1 } }, (Get-EnvRefusal 'entry' 'gw')),
        @('a variable from valueFrom', { param($m) Set-Body $m 'gw' { param($b) $b.properties.template.containers[0].env[3] = @{ name = 'VLITE_HA_PROJECTION_GENERATION'; valueFrom = @{ secretKeyRef = @{ name = 'gw-seed-g1'; key = 'seed' } } } } }, (Get-EnvRefusal 'entry' 'gw')),
        @('a value beside valueFrom', { param($m) Set-Body $m 'w0' { param($b) $b.properties.template.containers[0].env[0].valueFrom = @{ fieldRef = @{ fieldPath = 'metadata.name' } } } }, (Get-EnvRefusal 'entry' 'w0')),
        @('a witness without its value', { param($m) Set-Body $m 'w0' { param($b) $b.properties.template.containers[0].env[1].Remove('value') } }, (Get-EnvRefusal 'entry' 'w0')),
        @('a witness with an extra field', { param($m) Set-Body $m 'gw' { param($b) $b.properties.template.containers[0].env[1].note = $envSecret } }, (Get-EnvRefusal 'entry' 'gw')),
        @('a duplicate witness', { param($m) Set-Body $m 'gw' { param($b) $b.properties.template.containers[0].env += @{ name = 'VLITE_HA_PROJECTION_ROLE'; value = 'gateway' } } }, (Get-EnvRefusal 'order' 'gw')),
        @('a missing witness', { param($m) Set-Body $m 'w0' { param($b) $b.properties.template.containers[0].env = @($b.properties.template.containers[0].env[0..2]) } }, (Get-EnvRefusal 'order' 'w0')),
        @('an app without env', { param($m) Set-Body $m 'gw' { param($b) $b.properties.template.containers[0].Remove('env') } }, (Get-EnvRefusal 'order' 'gw')),
        @('the witness out of order', { param($m) Set-Body $m 'w0' { param($b) $e = $b.properties.template.containers[0].env; $b.properties.template.containers[0].env = @($e[1], $e[0], $e[2], $e[3]) } }, (Get-EnvRefusal 'order' 'w0')),
        @('a deployment ID other than the bodies''', { param($m) $m.identity.deploymentId = 'deployment-2' }, (Get-EnvRefusal 'value' 'w0' 'VLITE_HA_PROJECTION_DEPLOYMENT_ID' 'identity.deploymentId')),
        @('an uppercase deployment ID', { param($m) $m.identity.deploymentId = 'Deployment-1' }, (Get-EnvRefusal 'deployment' 'w0')),
        @('a 64-character deployment ID', { param($m) $m.identity.deploymentId = $longDeployment + 'z' }, (Get-EnvRefusal 'deployment' 'w0')),
        @('a deployment ID that starts with a hyphen', { param($m) $m.identity.deploymentId = '-deployment-1' }, (Get-EnvRefusal 'deployment' 'w0')),
        @('a deployment ID with a dot', { param($m) $m.identity.deploymentId = 'deployment.1' }, (Get-EnvRefusal 'deployment' 'w0')),
        @('a deployment ID as a number', { param($m) $m.identity.deploymentId = 7 }, (Get-EnvRefusal 'deployment' 'w0'))
    )) {
        $copy = Copy-Doc $manifest
        & $case[1] $copy | Out-Null
        $result = Test-VLiteS8Inputs $copy $scratch $local
        $reasons = @($result.Reasons) -join '; '
        Assert (-not $result.Valid -and $reasons -ceq $case[2]) "Env case '$($case[0])' refused for the wrong reason: $($reasons.Replace($envSecret, '<synthetic>'))"
        Assert (-not $reasons.Contains($envSecret)) "Env case '$($case[0])' echoed the synthetic value"
    }
    # A refused body reaches no output: ValidateInputs and Plan refuse it without a plan, and phase 2 refuses it before it
    # builds the plan its result (and so the rehearsal's retained phase-2 result) would carry.
    $envDeny = { param($request) throw 'offline: the env cases never reach a transport' }
    $leaky = Copy-FreshManifest $manifest
    Set-Body $leaky 'w0' { param($b) $b.properties.template.containers[0].env += @{ name = 'VLITE_AUTH_TOKEN'; value = $envSecret } }
    foreach ($mode in 'ValidateInputs', 'Plan') {
        $result = Invoke-VLiteS8Qualification $mode $leaky $scratch $local $envDeny
        Assert ($result.status -ceq 'S8_REFUSED' -and -not $result.Contains('plan') -and (@($result.reasons) -join '; ') -ceq (Get-EnvRefusal 'other' 'w0')) "$mode admitted a body with a literal credential"
        Assert (-not (@(Format-VLiteS8Result $result) -join "`n").Contains($envSecret) -and -not (ConvertTo-VLiteS8Canonical $result).Contains($envSecret)) "$mode output carries the synthetic credential"
    }
    $phaseTwoResult = @{}
    Refuses { Invoke-VLiteS8PhaseTwo -Inputs $leaky -InputRoot $scratch -LocalState $local -Transport $envDeny -LedgerPath '' -BaselinePath '' `
        -AllowNoProducerPolicy -Result $phaseTwoResult } ('(?-i)\A' + [regex]::Escape((Get-EnvRefusal 'other' 'w0')) + '\z')
    Assert (-not $phaseTwoResult.Contains('plan') -and -not (ConvertTo-VLiteS8Canonical $phaseTwoResult).Contains($envSecret)) 'Phase 2''s result carries the refused body'
    # Batch 72 lane 3, L3-N1 (coordinator ruling): every object level of a body holds only the fields templates.ps1
    # generates for its role, and each value is templates.ps1's derivation for the role and run, or a number in its
    # bounds. So no literal rides in a field the gate never read (an init container, a probe header, any other field), in
    # a free value (a tag, a revision suffix, a writer root) or in args, and no refusal names a field or a value.
    # The drift guard: templates.ps1's two body literals, which the parser reads on both shells (templates.ps1 needs 7.2
    # to run), hold exactly the gate's fields ($script:VLiteS8BodyFields) plus the three S8 keeps out. Each variable a
    # literal uses resolves through its assignments in the same function: = sets it, += adds a list item, and an index
    # assignment adds a map entry (*).
    $templatesPath = Join-Path $script:VLiteS8Repo 'deploy/azure-container-apps/ha/templates.ps1'
    function Get-TemplateExpression($Node) {
        while ($true) {
            if ($Node -is [Management.Automation.Language.PipelineAst] -and $Node.PipelineElements.Count -eq 1) { $Node = $Node.PipelineElements[0] }
            elseif ($Node -is [Management.Automation.Language.CommandExpressionAst]) { $Node = $Node.Expression }
            elseif ($Node -is [Management.Automation.Language.ParenExpressionAst]) { $Node = $Node.Pipeline }
            elseif ($Node -is [Management.Automation.Language.ConvertExpressionAst] -and $Node.Child -is [Management.Automation.Language.HashtableAst]) { $Node = $Node.Child }
            else { return $Node }
        }
    }
    function Add-TemplateFields($Node, [string]$Path, $Read) {
        $node = Get-TemplateExpression $Node
        if ($node -is [Management.Automation.Language.HashtableAst]) {
            if (-not $Read.fields.Contains($Path)) { $Read.fields[$Path] = [Collections.Generic.SortedSet[string]]::new([StringComparer]::Ordinal) }
            foreach ($pair in $node.KeyValuePairs) {
                $key = Get-TemplateExpression $pair.Item1
                if ($key -isnot [Management.Automation.Language.StringConstantExpressionAst]) { throw "templates.ps1 computes a field name under '$Path'" }
                $null = $Read.fields[$Path].Add($key.Value)
                $child = $key.Value
                if ($Path) { $child = "$Path.$($key.Value)" }
                Add-TemplateFields $pair.Item2 $child $Read
            }
        } elseif ($node -is [Management.Automation.Language.ArrayExpressionAst] -or $node -is [Management.Automation.Language.ArrayLiteralAst]) {
            Add-TemplateItems $node "$Path[]" $Read
        } elseif ($node -is [Management.Automation.Language.VariableExpressionAst] -and $Read.assigned.ContainsKey($node.VariablePath.UserPath)) {
            foreach ($assignment in $Read.assigned[$node.VariablePath.UserPath]) {
                if ($assignment.kind -ceq 'set') { Add-TemplateFields $assignment.value $Path $Read }
                elseif ($assignment.kind -ceq 'append') { Add-TemplateItems $assignment.value "$Path[]" $Read }
                else {
                    if (-not $Read.fields.Contains($Path)) { $Read.fields[$Path] = [Collections.Generic.SortedSet[string]]::new([StringComparer]::Ordinal) }
                    $null = $Read.fields[$Path].Add('*')
                    Add-TemplateFields $assignment.value "$Path.*" $Read
                }
            }
        } elseif (@($node.FindAll({ param($n) $n -is [Management.Automation.Language.HashtableAst] }, $true)).Count) {
            throw "templates.ps1 builds an object under '$Path' that the drift guard cannot place"
        }
    }
    function Add-TemplateItems($Node, [string]$ItemPath, $Read) {
        $node = Get-TemplateExpression $Node
        if ($node -is [Management.Automation.Language.ArrayExpressionAst]) {
            foreach ($statement in $node.SubExpression.Statements) { Add-TemplateItems $statement $ItemPath $Read }
        } elseif ($node -is [Management.Automation.Language.ArrayLiteralAst]) {
            foreach ($element in $node.Elements) { Add-TemplateFields $element $ItemPath $Read }
        } else { Add-TemplateFields $node $ItemPath $Read }
    }
    function Read-TemplateFields([string]$FunctionName) {
        $tokens = $null
        $errors = $null
        $ast = [Management.Automation.Language.Parser]::ParseFile($templatesPath, [ref]$tokens, [ref]$errors)
        if (@($errors).Count) { throw "templates.ps1 does not parse: $(@($errors)[0].Message)" }
        $definitions = @($ast.FindAll({ param($n) $n -is [Management.Automation.Language.FunctionDefinitionAst] -and $n.Name -ceq $FunctionName }, $true))
        if ($definitions.Count -ne 1) { throw "templates.ps1 does not define $FunctionName once" }
        $read = @{ assigned = @{}; fields = @{} }
        foreach ($assignment in @($definitions[0].Body.FindAll({ param($n) $n -is [Management.Automation.Language.AssignmentStatementAst] }, $true))) {
            $left = $assignment.Left
            $kind = 'set'
            if ($assignment.Operator -eq [Management.Automation.Language.TokenKind]::PlusEquals) { $kind = 'append' }
            if ($left -is [Management.Automation.Language.IndexExpressionAst]) { $kind = 'index'; $left = $left.Target }
            if ($left -isnot [Management.Automation.Language.VariableExpressionAst]) { continue }
            $name = $left.VariablePath.UserPath
            if (-not $read.assigned.ContainsKey($name)) { $read.assigned[$name] = [Collections.Generic.List[object]]::new() }
            $read.assigned[$name].Add(@{ kind = $kind; value = $assignment.Right })
        }
        # The body is the function's last statement.
        $statements = $definitions[0].Body.EndBlock.Statements
        Add-TemplateFields $statements[$statements.Count - 1] '' $read
        return $read.fields
    }
    function Format-TemplateFields($Fields, $Extra) {
        $paths = [string[]]@($Fields.Keys)
        [Array]::Sort($paths, [StringComparer]::Ordinal)
        return (@(foreach ($path in $paths) {
            $names = [string[]]@(@($Fields[$path]) + @($Extra[$path]) | Where-Object { $null -ne $_ })
            [Array]::Sort($names, [StringComparer]::Ordinal)
            "$path=$($names -join ',')"
        }) -join "`n")
    }
    # What S8 keeps out of templates.ps1's fields: a secret's value, and the legacy Azure Files writer's volume fields.
    $keptOut = @{
        app = @{ 'properties.configuration.secrets[]' = @('value'); 'properties.template.volumes[]' = @('storageName', 'mountOptions') }
        job = @{ 'properties.configuration.secrets[]' = @('value') }
    }
    foreach ($pair in @(@('app', 'New-VLiteHaAppTemplate'), @('job', 'New-VLiteHaWorkerJobTemplate'))) {
        $read = Read-TemplateFields $pair[1]
        # The identity map: one entry for the role's identity, an empty object, which the gate checks by value.
        Assert ((@($read['identity.userAssignedIdentities']) -join ',') -ceq '*' -and $read.Contains('identity.userAssignedIdentities.*') -and
            @($read['identity.userAssignedIdentities.*']).Count -eq 0) "templates.ps1's $($pair[1]) no longer maps the role's identity to an empty object"
        $read.Remove('identity.userAssignedIdentities')
        $read.Remove('identity.userAssignedIdentities.*')
        $readText = Format-TemplateFields $read @{}
        $gateText = Format-TemplateFields $script:VLiteS8BodyFields[$pair[0]] $keptOut[$pair[0]]
        Assert ($readText -ceq $gateText) "templates.ps1's $($pair[1]) generates other fields than the gate admits for its $($pair[0]) bodies (L3-N1):`n$readText`n--- the gate, with what S8 keeps out:`n$gateText"
    }
    # On pwsh, the suite runs templates.ps1 itself (in a child scope): its w0, gw and drv bodies for this run, with S8's
    # substitutions, are the fixture's field for field, and admission takes them. The substitutions: secrets by name only;
    # the gateway's ingress internal (no public endpoint for run apps); and drv's secret set, its projections and its
    # args, the capacity probe (decisions 25, 35(h) and 41; F2d ruling 1). Windows PowerShell 5.1 cannot run
    # templates.ps1, so there the fixture stands for it.
    if ($PSVersionTable.PSVersion -ge [version]'7.2') {
        $generated = & {
            . $templatesPath
            $archive = @{ account = "vhas8$runId"; container = 's8-data'; coordination_container = 's8-authority'; prefix = 'tenants/synthetic-1/'
                auth = 'managed_identity'; client_id = (New-VLiteS8Guid 'l3n1-writer-client') }
            $control = @{ account = "vhas8$runId"; container = 's8-control'; coordination_container = 's8-control'; prefix = 's8/'
                auth = 'managed_identity'; client_id = (New-VLiteS8Guid 'l3n1-control-client') }
            $config = @{
                EnableHa = $true; WriterProfile = 'disposable-v1'; WriterImageRoot = '/data/writer-images'
                SubscriptionId = $script:VLiteS8Subscription; ResourceGroup = $script:VLiteS8Group; Location = 'westus2'
                DeploymentId = 'deployment-1'; Environment = 'vlite-ha-qual-env-20261128'
                GatewayName = "vha-s8-$runId-gw"; WriterName = "vha-s8-$runId-w0"; WorkerJobName = "vha-s8-$runId-drv"
                Image = $imageReference; WorkloadProfileName = 'Consumption'
                GatewayMinReplicas = 2; GatewayMaxReplicas = 2; GatewayHttpConcurrency = 100
                SCtlMs = 5000; PollIntervalMs = 100; EnvelopeLifetimeMs = 1000; MaxLifetimeMs = 1000
                SkewMs = 100; ReadinessPropagationMs = 1000; DrainTimeoutMs = 1000; SafetyMarginMs = 1000
                GatewayTerminationGracePeriodSeconds = 30; WriterTerminationGracePeriodSeconds = 30
                GatewayStartupBudgetSeconds = 60; WriterStartupBudgetSeconds = 60; WriterStopBudgetMs = 1000
                MaxRequestBytes = 1024; MaxInFlight = 10; UpstreamTimeoutMs = 1000; MaxBuckets = 10
                SecretGeneration = 1; ActiveKid = 's8-kid'; WriterAudience = 'vlite-s8-writer'
                ControlTargetFile = '/run/vlite/control-target.json'; ControlObject = 'control.json'
                SigningKeyFile = '/run/vlite/signing-key'; PublicKeyBundleFile = '/run/vlite/public-keys.json'
                GatewayIdentityId = $identityId.gw; WriterIdentityId = $identityId.w0; WorkerIdentityId = $identityId.drv
                GatewayCpu = 0.5; GatewayMemory = '1Gi'; WriterCpu = 0.5; WriterMemory = '1Gi'; WorkerCpu = 0.5; WorkerMemory = '1Gi'
                WriterMaxUnarchivedCommits = 8; WriterMaxUnarchivedBytes = 1024
                ArchiveTarget = $archive; AuthorityTarget = $archive.Clone(); ControlTarget = $control
            }
            $trust = $config.Clone()
            $trust.Audience = $config.WriterAudience
            $workerTarget = $control.Clone()
            $workerTarget.client_id = New-VLiteS8Guid 'l3n1-worker-client'
            $writerSecrets = @{ 'verify-g1' = '{"test_only":"public-bundle"}'; 'control-target-g1' = '{"test_only":"control"}'
                'backend-trust-g1' = (ConvertTo-Json -InputObject (New-VLiteHaTrustConfig $trust) -Depth 20 -Compress)
                'archive-target-g1' = (ConvertTo-Json -InputObject $archive -Depth 20 -Compress)
                'archive-policy-g1' = (ConvertTo-Json -InputObject (New-VLiteHaWriterArchivePolicy $config) -Depth 20 -Compress)
                'writer-image-capacity-g1' = '{"test_only":"capacity"}' }
            $gatewaySecrets = @{ 'verify-g1' = '{"test_only":"public-bundle"}'; 'control-target-g1' = '{"test_only":"control"}'
                'gw-seed-g1' = 'TEST-ONLY-SEED'; 'gateway-config-g1' = (ConvertTo-Json -InputObject (New-VLiteHaGatewayConfig $config) -Depth 20 -Compress) }
            $jobSecrets = @{ 'control-target-g1' = (ConvertTo-Json -InputObject $workerTarget -Depth 20 -Compress) }
            @{ w0 = (New-VLiteHaWriterTemplate -Config $config -EnvironmentId $script:VLiteS8EnvironmentId -Secrets $writerSecrets -Revision 'g1-5a3c9e1f7b20')
                gw = (New-VLiteHaGatewayTemplate -Config $config -EnvironmentId $script:VLiteS8EnvironmentId -Secrets $gatewaySecrets -Revision 'g1-5a3c9e1f7b20')
                drv = (New-VLiteHaWorkerJobTemplate -Config $config -EnvironmentId $script:VLiteS8EnvironmentId -Secrets $jobSecrets) }
        }
        $generatedCopy = Copy-Doc $manifest
        foreach ($role in 'w0', 'gw', 'drv') {
            $body = Copy-Doc $generated[$role]
            $body.properties.configuration.secrets = @(foreach ($secret in $body.properties.configuration.secrets) { @{ name = $secret.name } })
            if ($role -ceq 'gw') { $body.properties.configuration.ingress.external = $false }
            if ($role -ceq 'drv') {
                $names = @($script:VLiteS8SecretNames.drv)
                $body.properties.configuration.secrets = @(foreach ($name in $names) { @{ name = $name } })
                $body.properties.template.volumes[0].secrets = @(foreach ($name in $names) { @{ secretRef = $name; path = $script:VLiteS8SecretFiles[$name] } })
                $body.properties.template.containers[0].args = @('writer-image-probe', '--writer-image-root', '/data/writer-images')
            }
            $generatedText = ConvertTo-VLiteS8Canonical $body
            $fixtureText = ConvertTo-VLiteS8Canonical (Copy-Doc (New-TestBody $role))
            $at = 0
            while ($at -lt [Math]::Min($generatedText.Length, $fixtureText.Length) -and $generatedText[$at] -ceq $fixtureText[$at]) { $at++ }
            Assert ($generatedText -ceq $fixtureText) "templates.ps1's $role body, with S8's substitutions, is not the fixture's from character $($at): '$($generatedText.Substring($at, [Math]::Min(120, $generatedText.Length - $at)))' against '$($fixtureText.Substring($at, [Math]::Min(120, $fixtureText.Length - $at)))'"
            $generatedCopy.bodies[$role] = Write-JsonRecord (New-Name "generated-body-$role") $body
        }
        $generatedResult = Test-VLiteS8Inputs $generatedCopy $scratch $local
        Assert $generatedResult.Valid "Admission refused templates.ps1's own bodies, with S8's substitutions: $($generatedResult.Reasons -join '; ')"
    }
    # The gate takes every field templates.ps1 generates and leaves each optional one optional, at its bounds.
    foreach ($case in @(
        @('each body without the fields the gate does not require', { param($m)
            foreach ($role in 'w0', 'gw', 'drv') {
                Set-Body $m $role { param($b)
                    $b.Remove('tags')
                    if ($b.properties.Contains('managedEnvironmentId')) {
                        foreach ($field in 'allowInsecure', 'additionalPortMappings', 'stickySessions', 'traffic') { $b.properties.configuration.ingress.Remove($field) }
                        foreach ($field in 'revisionSuffix', 'terminationGracePeriodSeconds') { $b.properties.template.Remove($field) }
                        foreach ($field in 'minReplicas', 'rules') { $b.properties.template.scale.Remove($field) }
                        $b.properties.template.containers[0].Remove('probes')
                    }
                }
            } }),
        @('startup budgets of 10 s and 100 s', { param($m)
            Set-Body $m 'w0' { param($b) $b.properties.template.containers[0].probes[0].failureThreshold = 1 }
            Set-Body $m 'gw' { param($b) $b.properties.template.containers[0].probes[0].failureThreshold = 10 } }),
        @('memory written with a decimal', { param($m) foreach ($role in 'w0', 'drv') { Set-Body $m $role { param($b) $b.properties.template.containers[0].resources.memory = '1.0Gi' } } }),
        @('the gateway''s widest concurrency', { param($m) Set-Body $m 'gw' { param($b) $b.properties.template.scale.rules[0].http.metadata.concurrentRequests = '2147483647' } }),
        @('the grace period''s and replica timeout''s bounds', { param($m)
            Set-Body $m 'w0' { param($b) $b.properties.template.terminationGracePeriodSeconds = 3600 }
            Set-Body $m 'gw' { param($b) $b.properties.template.terminationGracePeriodSeconds = 1 }
            Set-Body $m 'drv' { param($b) $b.properties.configuration.replicaTimeout = 300 } })
    )) {
        $copy = Copy-Doc $manifest
        & $case[1] $copy | Out-Null
        $result = Test-VLiteS8Inputs $copy $scratch $local
        Assert $result.Valid "Shape acceptance '$($case[0])' refused: $($result.Reasons -join '; ')"
    }
    function Get-ShapeRefusal([string]$Kind, [string]$Role, [string]$Where = '', [string]$Detail = '') {
        $label = "bodies.$Role"
        $at = $label
        if ($Where) { $at = "$label $Where" }
        switch -CaseSensitive ($Kind) {
            'field' { return "$at has an unsupported field: templates.ps1 generates only $Detail there for this role, and no other field is admitted, so no literal reaches the plan, its output or evidence (L3-N1)" }
            'top' { return "$label unsupported field: templates.ps1 generates only name, location, tags, identity and properties at a body's top level, and no other field is admitted (L3-N1)" }
            'object' { return "$at must be an object, as templates.ps1 generates it (L3-N1)" }
            'list' { return "$at must be a list, as templates.ps1 generates it (L3-N1)" }
            'init' { return "$label properties.template.initContainers is refused: templates.ps1 generates no init container, and one would run outside the vlite container's image, command, env and args checks (L3-N1)" }
            'binds' { return "$label properties.template.serviceBinds is refused: templates.ps1 binds no service, and a binding would add env the env check never sees (L3-N1)" }
            'probes' { return "$label properties.template.containers[0].probes must be exactly templates.ps1's: Startup and Readiness on httpGet /ready and Liveness on /health, port 8080, with its timings (periods 10, 5 and 30 s; timeout 3 s; success 1; failures 1-10, 3 and 3), and no httpHeaders or other field (L3-N1)" }
            'tag' { return "$label tags.$Where must be $Detail, as templates.ps1 derives it for this role (L3-N1)" }
            'identity' { return "$label identity.userAssignedIdentities must map its run identity to an empty object, as templates.ps1 does (L3-N1)" }
            'timeout' { return "$label properties.configuration.replicaTimeout must be whole seconds from 300 to 14400, as templates.ps1 bounds it (L3-N1)" }
            'revisions' { return "$label properties.configuration.activeRevisionsMode must be Single, as templates.ps1 generates it (L3-N1)" }
            'ingress' { return "$label properties.configuration.ingress must hold templates.ps1's values: targetPort 8080, transport http, allowInsecure false, no additionalPortMappings, stickySessions affinity none, and all traffic to the latest revision (L3-N1)" }
            'suffix' { return "$label properties.template.revisionSuffix must be deploy.ps1's g1-<12 lowercase hex digits>, so it carries no other text (L3-N1)" }
            'grace' { return "$label properties.template.terminationGracePeriodSeconds must be whole seconds from 1 to 3600, as templates.ps1 bounds it (L3-N1)" }
            'minimum' { return "$label properties.template.scale.minReplicas must be a whole number from 1 to its maxReplicas, as templates.ps1 generates it (L3-N1)" }
            'writerRules' { return "$label properties.template.scale.rules must be empty, as templates.ps1's writer's are (L3-N1)" }
            'gatewayRules' { return "$label properties.template.scale.rules must be templates.ps1's one gateway-http rule, its http.metadata.concurrentRequests a count from 1 to 2147483647 in decimal (L3-N1)" }
            'volumes' { return "$label properties.template.volumes must be templates.ps1's for this role: the vlite-config Secret volume (name, storageType and secrets) and, for w0 and drv only, the vlite-data EmptyDir (name and storageType), each once (L3-N1)" }
            'mounts' { return "$label properties.template.containers[0].volumeMounts must be templates.ps1's: vlite-config at /run/vlite and, with its volume, vlite-data at /data, each once (L3-N1)" }
            'resources' { return "$label properties.template.containers[0].resources must be one of templates.ps1's Consumption pairs: cpu 0.25 to 2 in steps of 0.25, and memory twice that in Gi (L3-N1)" }
            'writerArgs' { return "$label args must be exactly templates.ps1's disposable-v1 writer command line, with --writer-image-root /data/writer-images: no other flag or value is admitted, so no literal reaches the plan, its output or evidence (L3-N1)" }
            'gatewayArgs' { return "$label args must be exactly templates.ps1's gateway command line, gateway --config /run/vlite/gateway.json: no other flag or value is admitted, so no literal reaches the plan, its output or evidence (L3-N1)" }
        }
        throw "unknown shape refusal kind $Kind"
    }
    # A synthetic credential: never a real one, and no refusal may carry its 32 hex digits. The suffix token passes
    # templates.ps1's own suffix grammar, and the root token S8's old direct-child-of-/data grammar.
    $shapeSecret = 'vlite-synthetic-' + [guid]::NewGuid().ToString('N')
    $shapeHex = $shapeSecret.Substring(16)
    $suffixToken = 'k' + $shapeHex
    $rootToken = 'ghp_' + $shapeHex + 'ABCD'
    $tagFields = 'vliteHaDeployment, vliteHaRole, vliteHaProduction, vliteHaStorage'
    $appProperties = 'managedEnvironmentId, workloadProfileName, configuration, template'
    $jobProperties = 'environmentId, workloadProfileName, configuration, template'
    $appContainer = 'name, image, command, args, env, resources, volumeMounts, probes'
    $jobContainer = 'name, image, command, args, env, resources, volumeMounts'
    $liveness = @{ type = 'Liveness'; httpGet = @{ path = '/health'; port = 8080 }; periodSeconds = 30; timeoutSeconds = 3; successThreshold = 1; failureThreshold = 3 }
    # The walker itself, whatever the checks before it would say: the fixture's gw and drv bodies hold every path of the
    # gate's two tables and pass, and a field the template lacks, added to a path's first object, refuses at its place
    # with the template's fields there and without its own name.
    foreach ($pair in @(@('app', 'gw'), @('job', 'drv'))) {
        $fields = $script:VLiteS8BodyFields[$pair[0]]
        $label = "bodies.$($pair[1])"
        $walked = ''
        try { Assert-VLiteS8BodyFields (Copy-Doc (New-TestBody $pair[1])) '' '' $fields $label } catch { $walked = $_.Exception.Message }
        Assert ($walked -ceq '') "The walker refused the fixture's $($pair[1]) body: $walked"
        foreach ($path in @($fields.Keys)) {
            $body = Copy-Doc (New-TestBody $pair[1])
            $node = $body
            $place = ''
            if ($path) {
                foreach ($step in $path.Split('.')) {
                    $part = $step
                    if ($step.EndsWith('[]')) {
                        $part = $step.Substring(0, $step.Length - 2)
                        $node = @($node[$part])[0]
                        $part = "$part[0]"
                    } else { $node = $node[$step] }
                    if ($place) { $place = "$place.$part" } else { $place = $part }
                }
            }
            Assert ($node -is [Collections.IDictionary]) "The fixture's $($pair[1]) body has no object at $path"
            $node[$shapeSecret] = $shapeSecret
            Refuses { Assert-VLiteS8BodyFields $body '' '' $fields $label } ('(?-i)\A' + [regex]::Escape((Get-ShapeRefusal 'field' $pair[1] $place ($fields[$path] -join ', '))) + '\z')
        }
    }
    foreach ($case in @(
        # What templates.ps1 never generates: an init container, a service binding, another probe.
        @('an init container with a literal env', { param($m) Set-Body $m 'w0' { param($b) $b.properties.template.initContainers = @(@{ name = 'init'; image = $imageReference; command = @('/usr/local/bin/vlite-server'); args = @('--version'); env = @(@{ name = 'VLITE_AUTH_TOKEN'; value = $shapeSecret }) }) } }, (Get-ShapeRefusal 'init' 'w0')),
        @('an init container on any image', { param($m) Set-Body $m 'gw' { param($b) $b.properties.template.initContainers = @(@{ name = 'init'; image = 'docker.io/library/busybox:latest'; command = @('/bin/true'); args = @($shapeSecret) }) } }, (Get-ShapeRefusal 'init' 'gw')),
        @('an init container running a shell', { param($m) Set-Body $m 'drv' { param($b) $b.properties.template.initContainers = @(@{ name = 'init'; image = $imageReference; command = @('/bin/sh', '-c', "echo $shapeSecret > /run/vlite/token") }) } }, (Get-ShapeRefusal 'init' 'drv')),
        @('an empty init container list', { param($m) Set-Body $m 'w0' { param($b) $b.properties.template.initContainers = @() } }, (Get-ShapeRefusal 'init' 'w0')),
        @('a service binding', { param($m) Set-Body $m 'gw' { param($b) $b.properties.template.serviceBinds = @(@{ name = 'cache'; serviceId = "$provider/Microsoft.App/containerApps/$shapeSecret" }) } }, (Get-ShapeRefusal 'binds' 'gw')),
        @('a probe header with a literal', { param($m) Set-Body $m 'w0' { param($b) $b.properties.template.containers[0].probes[2].httpGet.httpHeaders = @(@{ name = 'Authorization'; value = "Bearer $shapeSecret" }) } }, (Get-ShapeRefusal 'probes' 'w0')),
        @('a startup probe header', { param($m) Set-Body $m 'gw' { param($b) $b.properties.template.containers[0].probes[0].httpGet.httpHeaders = @(@{ name = 'X-Token'; value = $shapeSecret }) } }, (Get-ShapeRefusal 'probes' 'gw')),
        @('a probe on another path', { param($m) Set-Body $m 'w0' { param($b) $b.properties.template.containers[0].probes[1].httpGet.path = "/ready?token=$shapeSecret" } }, (Get-ShapeRefusal 'probes' 'w0')),
        @('a probe to another host', { param($m) Set-Body $m 'gw' { param($b) $b.properties.template.containers[0].probes[1].httpGet.host = $shapeSecret } }, (Get-ShapeRefusal 'probes' 'gw')),
        @('a probe by exec', { param($m) Set-Body $m 'w0' { param($b) $b.properties.template.containers[0].probes[0].Remove('httpGet'); $b.properties.template.containers[0].probes[0].exec = @{ command = @('/bin/sh', '-c', $shapeSecret) } } }, (Get-ShapeRefusal 'probes' 'w0')),
        @('a fourth probe', { param($m) Set-Body $m 'gw' { param($b) $b.properties.template.containers[0].probes += $liveness } }, (Get-ShapeRefusal 'probes' 'gw')),
        @('the probes in another order', { param($m) Set-Body $m 'w0' { param($b) $p = $b.properties.template.containers[0].probes; $b.properties.template.containers[0].probes = @($p[1], $p[0], $p[2]) } }, (Get-ShapeRefusal 'probes' 'w0')),
        @('a probe period as text', { param($m) Set-Body $m 'gw' { param($b) $b.properties.template.containers[0].probes[1].periodSeconds = '5' } }, (Get-ShapeRefusal 'probes' 'gw')),
        @('a startup budget beyond 100 s', { param($m) Set-Body $m 'w0' { param($b) $b.properties.template.containers[0].probes[0].failureThreshold = 11 } }, (Get-ShapeRefusal 'probes' 'w0')),
        @('a probe on another port', { param($m) Set-Body $m 'gw' { param($b) $b.properties.template.containers[0].probes[2].httpGet.port = 9090 } }, (Get-ShapeRefusal 'probes' 'gw')),
        @('two readiness probes', { param($m) Set-Body $m 'w0' { param($b) $b.properties.template.containers[0].probes[0].type = 'Readiness' } }, (Get-ShapeRefusal 'probes' 'w0')),
        @('a probe polled every second', { param($m) Set-Body $m 'gw' { param($b) $b.properties.template.containers[0].probes[1].periodSeconds = 1 } }, (Get-ShapeRefusal 'probes' 'gw')),
        @('a probe timeout of 1 s', { param($m) Set-Body $m 'w0' { param($b) $b.properties.template.containers[0].probes[2].timeoutSeconds = 1 } }, (Get-ShapeRefusal 'probes' 'w0')),
        @('a success threshold of 2', { param($m) Set-Body $m 'gw' { param($b) $b.properties.template.containers[0].probes[1].successThreshold = 2 } }, (Get-ShapeRefusal 'probes' 'gw')),
        @('a probe on the job', { param($m) Set-Body $m 'drv' { param($b) $b.properties.template.containers[0].probes = @($liveness) } }, (Get-ShapeRefusal 'field' 'drv' 'properties.template.containers[0]' $jobContainer)),
        # A field templates.ps1 does not generate, at each object level.
        @('an unknown top-level field', { param($m) Set-Body $m 'w0' { param($b) $b.extendedLocation = @{ name = $shapeSecret } } }, (Get-ShapeRefusal 'top' 'w0')),
        @('a top-level field named by a credential', { param($m) Set-Body $m 'gw' { param($b) $b[$shapeSecret] = 'x' } }, (Get-ShapeRefusal 'top' 'gw')),
        @('a top-level field named keys', { param($m) Set-Body $m 'drv' { param($b) $b['keys'] = @('name', 'location', 'identity', 'properties') } }, (Get-ShapeRefusal 'top' 'drv')),
        @('an unknown tag', { param($m) Set-Body $m 'w0' { param($b) $b.tags.owner = $shapeSecret } }, (Get-ShapeRefusal 'field' 'w0' 'tags' $tagFields)),
        @('a tag named by a credential', { param($m) Set-Body $m 'gw' { param($b) $b.tags[$shapeSecret] = 'x' } }, (Get-ShapeRefusal 'field' 'gw' 'tags' $tagFields)),
        @('a tag named keys', { param($m) Set-Body $m 'drv' { param($b) $b.tags['keys'] = $shapeSecret } }, (Get-ShapeRefusal 'field' 'drv' 'tags' $tagFields)),
        @('an unknown identity field', { param($m) Set-Body $m 'gw' { param($b) $b.identity.principalId = $shapeSecret } }, (Get-ShapeRefusal 'field' 'gw' 'identity' 'type, userAssignedIdentities')),
        @('an identity entry with a field', { param($m) Set-Body $m 'w0' { param($b) $b.identity.userAssignedIdentities[$identityId.w0] = @{ clientSecret = $shapeSecret } } }, (Get-ShapeRefusal 'identity' 'w0')),
        @('an identity entry as text', { param($m) Set-Body $m 'drv' { param($b) $b.identity.userAssignedIdentities[$identityId.drv] = $shapeSecret } }, (Get-ShapeRefusal 'identity' 'drv')),
        @('an unknown app property', { param($m) Set-Body $m 'w0' { param($b) $b.properties.customDomainVerificationId = $shapeSecret } }, (Get-ShapeRefusal 'field' 'w0' 'properties' $appProperties)),
        @('an unknown job property', { param($m) Set-Body $m 'drv' { param($b) $b.properties.eventStreamEndpoint = $shapeSecret } }, (Get-ShapeRefusal 'field' 'drv' 'properties' $jobProperties)),
        @('an app on the job''s environment field', { param($m) Set-Body $m 'gw' { param($b) $b.properties.Remove('managedEnvironmentId'); $b.properties.environmentId = $environmentId } }, (Get-ShapeRefusal 'field' 'gw' 'properties' $appProperties)),
        @('the job on an app''s environment field', { param($m) Set-Body $m 'drv' { param($b) $b.properties.Remove('environmentId'); $b.properties.managedEnvironmentId = $environmentId } }, (Get-ShapeRefusal 'field' 'drv' 'properties' $jobProperties)),
        @('an unknown app configuration field', { param($m) Set-Body $m 'w0' { param($b) $b.properties.configuration.dapr = @{ enabled = $true; appId = $shapeSecret } } }, (Get-ShapeRefusal 'field' 'w0' 'properties.configuration' 'activeRevisionsMode, secrets, ingress')),
        @('an unknown job configuration field', { param($m) Set-Body $m 'drv' { param($b) $b.properties.configuration.eventTriggerConfig = @{ scale = @{ rules = @(@{ name = $shapeSecret }) } } } }, (Get-ShapeRefusal 'field' 'drv' 'properties.configuration' 'triggerType, replicaTimeout, replicaRetryLimit, manualTriggerConfig, secrets')),
        @('a secret with its value', { param($m) Set-Body $m 'gw' { param($b) $b.properties.configuration.secrets[0].value = $shapeSecret } }, 'bodies.gw secrets must be names only (values are injected at dispatch)'),
        @('an unknown ingress field', { param($m) Set-Body $m 'w0' { param($b) $b.properties.configuration.ingress.ipSecurityRestrictions = @(@{ name = $shapeSecret; ipAddressRange = '0.0.0.0/0'; action = 'Allow' }) } }, (Get-ShapeRefusal 'field' 'w0' 'properties.configuration.ingress' 'external, targetPort, transport, allowInsecure, additionalPortMappings, stickySessions, traffic')),
        @('an unknown sticky-session field', { param($m) Set-Body $m 'gw' { param($b) $b.properties.configuration.ingress.stickySessions.cookie = $shapeSecret } }, (Get-ShapeRefusal 'field' 'gw' 'properties.configuration.ingress.stickySessions' 'affinity')),
        @('sticky sessions as text', { param($m) Set-Body $m 'w0' { param($b) $b.properties.configuration.ingress.stickySessions = $shapeSecret } }, (Get-ShapeRefusal 'object' 'w0' 'properties.configuration.ingress.stickySessions')),
        @('an unknown traffic field', { param($m) Set-Body $m 'w0' { param($b) $b.properties.configuration.ingress.traffic[0].label = $shapeSecret } }, (Get-ShapeRefusal 'field' 'w0' 'properties.configuration.ingress.traffic[0]' 'latestRevision, weight')),
        @('traffic as one object', { param($m) Set-Body $m 'gw' { param($b) $b.properties.configuration.ingress.traffic = @{ latestRevision = $true; weight = 100 } } }, (Get-ShapeRefusal 'list' 'gw' 'properties.configuration.ingress.traffic')),
        @('an unknown manual trigger field', { param($m) Set-Body $m 'drv' { param($b) $b.properties.configuration.manualTriggerConfig.note = $shapeSecret } }, (Get-ShapeRefusal 'field' 'drv' 'properties.configuration.manualTriggerConfig' 'parallelism, replicaCompletionCount')),
        @('an unknown app template field', { param($m) Set-Body $m 'w0' { param($b) $b.properties.template.dapr = $shapeSecret } }, (Get-ShapeRefusal 'field' 'w0' 'properties.template' 'revisionSuffix, terminationGracePeriodSeconds, scale, volumes, containers')),
        @('an app template field on the job', { param($m) Set-Body $m 'drv' { param($b) $b.properties.template.revisionSuffix = 'g1-5a3c9e1f7b20' } }, (Get-ShapeRefusal 'field' 'drv' 'properties.template' 'volumes, containers')),
        @('an unknown scale field', { param($m) Set-Body $m 'gw' { param($b) $b.properties.template.scale.cooldownPeriod = $shapeSecret } }, (Get-ShapeRefusal 'field' 'gw' 'properties.template.scale' 'minReplicas, maxReplicas, rules')),
        @('an unknown scale rule field', { param($m) Set-Body $m 'gw' { param($b) $b.properties.template.scale.rules[0].custom = @{ metadata = @{ token = $shapeSecret } } } }, (Get-ShapeRefusal 'field' 'gw' 'properties.template.scale.rules[0]' 'name, http')),
        @('authentication on the scale rule', { param($m) Set-Body $m 'gw' { param($b) $b.properties.template.scale.rules[0].http.auth = @(@{ secretRef = 'gw-seed-g1'; triggerParameter = $shapeSecret }) } }, (Get-ShapeRefusal 'field' 'gw' 'properties.template.scale.rules[0].http' 'metadata')),
        @('an unknown scale rule metadata field', { param($m) Set-Body $m 'gw' { param($b) $b.properties.template.scale.rules[0].http.metadata.token = $shapeSecret } }, (Get-ShapeRefusal 'field' 'gw' 'properties.template.scale.rules[0].http.metadata' 'concurrentRequests')),
        @('mount options on the Secret volume', { param($m) Set-Body $m 'w0' { param($b) $b.properties.template.volumes[0].mountOptions = "password=$shapeSecret" } }, (Get-ShapeRefusal 'field' 'w0' 'properties.template.volumes[0]' 'name, storageType, secrets')),
        @('a projection with a field', { param($m) Set-Body $m 'w0' { param($b) $b.properties.template.volumes[0].secrets[0].mode = $shapeSecret } }, 'bodies.w0 projects each secret once, to its templates.ps1 file name'),
        @('an unknown app container field', { param($m) Set-Body $m 'gw' { param($b) $b.properties.template.containers[0].workingDir = $shapeSecret } }, (Get-ShapeRefusal 'field' 'gw' 'properties.template.containers[0]' $appContainer)),
        @('an unknown job container field', { param($m) Set-Body $m 'drv' { param($b) $b.properties.template.containers[0].stdin = $shapeSecret } }, (Get-ShapeRefusal 'field' 'drv' 'properties.template.containers[0]' $jobContainer)),
        @('an unknown resource field', { param($m) Set-Body $m 'w0' { param($b) $b.properties.template.containers[0].resources.ephemeralStorage = $shapeSecret } }, (Get-ShapeRefusal 'field' 'w0' 'properties.template.containers[0].resources' 'cpu, memory')),
        @('a mount with a sub-path', { param($m) Set-Body $m 'w0' { param($b) $b.properties.template.containers[0].volumeMounts[0].subPath = $shapeSecret } }, (Get-ShapeRefusal 'field' 'w0' 'properties.template.containers[0].volumeMounts[0]' 'volumeName, mountPath')),
        @('an unknown identity field on the job', { param($m) Set-Body $m 'drv' { param($b) $b.identity.principalId = $shapeSecret } }, (Get-ShapeRefusal 'field' 'drv' 'identity' 'type, userAssignedIdentities')),
        @('mount options on the job''s Secret volume', { param($m) Set-Body $m 'drv' { param($b) $b.properties.template.volumes[0].mountOptions = "password=$shapeSecret" } }, (Get-ShapeRefusal 'field' 'drv' 'properties.template.volumes[0]' 'name, storageType, secrets')),
        @('a sub-path on the job''s secrets mount', { param($m) Set-Body $m 'drv' { param($b) $b.properties.template.containers[0].volumeMounts[0].subPath = $shapeSecret } }, (Get-ShapeRefusal 'field' 'drv' 'properties.template.containers[0].volumeMounts[0]' 'volumeName, mountPath')),
        # A field named keys whose value lists only admitted names would stand in for the object's own keys, and a field
        # differing only in case is not templates.ps1's (ARM may read it as its own).
        @('a field named keys that lists admitted fields', { param($m) Set-Body $m 'drv' { param($b) $b.properties.configuration['keys'] = @('triggerType', 'secrets') } }, (Get-ShapeRefusal 'field' 'drv' 'properties.configuration' 'triggerType, replicaTimeout, replicaRetryLimit, manualTriggerConfig, secrets')),
        @('a container field differing only in case', { param($m) Set-Body $m 'gw' { param($b) $c = $b.properties.template.containers[0]; $p = $c.probes; $c.Remove('probes'); $c['Probes'] = $p } }, (Get-ShapeRefusal 'field' 'gw' 'properties.template.containers[0]' $appContainer)),
        @('a top-level field differing only in case', { param($m) Set-Body $m 'w0' { param($b) $t = $b.tags; $b.Remove('tags'); $b['Tags'] = $t } }, (Get-ShapeRefusal 'top' 'w0')),
        # A value other than templates.ps1's derivation for the role and run, or outside its bounds.
        @('a credential as the role tag', { param($m) Set-Body $m 'w0' { param($b) $b.tags.vliteHaRole = $shapeSecret } }, (Get-ShapeRefusal 'tag' 'w0' 'vliteHaRole' 'writer')),
        @('S8''s own role name as the role tag', { param($m) Set-Body $m 'w0' { param($b) $b.tags.vliteHaRole = 'w0' } }, (Get-ShapeRefusal 'tag' 'w0' 'vliteHaRole' 'writer')),
        @('the writer''s role tag on the gateway', { param($m) Set-Body $m 'gw' { param($b) $b.tags.vliteHaRole = 'writer' } }, (Get-ShapeRefusal 'tag' 'gw' 'vliteHaRole' 'gateway')),
        @('a credential as the deployment tag', { param($m) Set-Body $m 'drv' { param($b) $b.tags.vliteHaDeployment = $shapeSecret } }, (Get-ShapeRefusal 'tag' 'drv' 'vliteHaDeployment' 'identity.deploymentId')),
        @('a production claim', { param($m) Set-Body $m 'gw' { param($b) $b.tags.vliteHaProduction = 'true' } }, (Get-ShapeRefusal 'tag' 'gw' 'vliteHaProduction' 'false')),
        @('a production tag as a Boolean', { param($m) Set-Body $m 'w0' { param($b) $b.tags.vliteHaProduction = $false } }, (Get-ShapeRefusal 'tag' 'w0' 'vliteHaProduction' 'false')),
        @('the apps'' storage tag on the job', { param($m) Set-Body $m 'drv' { param($b) $b.tags.vliteHaStorage = 'unqualified-disposable-local' } }, (Get-ShapeRefusal 'tag' 'drv' 'vliteHaStorage' 'unqualified-azure-files')),
        @('multiple active revisions', { param($m) Set-Body $m 'gw' { param($b) $b.properties.configuration.activeRevisionsMode = 'Multiple' } }, (Get-ShapeRefusal 'revisions' 'gw')),
        @('a credential as the transport', { param($m) Set-Body $m 'w0' { param($b) $b.properties.configuration.ingress.transport = $shapeSecret } }, (Get-ShapeRefusal 'ingress' 'w0')),
        @('another target port', { param($m) Set-Body $m 'gw' { param($b) $b.properties.configuration.ingress.targetPort = 9090 } }, (Get-ShapeRefusal 'ingress' 'gw')),
        @('insecure ingress', { param($m) Set-Body $m 'w0' { param($b) $b.properties.configuration.ingress.allowInsecure = $true } }, (Get-ShapeRefusal 'ingress' 'w0')),
        @('an additional port', { param($m) Set-Body $m 'gw' { param($b) $b.properties.configuration.ingress.additionalPortMappings = @(@{ external = $false; targetPort = 9000; exposedPort = 9000 }) } }, (Get-ShapeRefusal 'ingress' 'gw')),
        @('sticky sessions', { param($m) Set-Body $m 'w0' { param($b) $b.properties.configuration.ingress.stickySessions.affinity = 'sticky' } }, (Get-ShapeRefusal 'ingress' 'w0')),
        @('a traffic split', { param($m) Set-Body $m 'gw' { param($b) $b.properties.configuration.ingress.traffic[0].weight = 50 } }, (Get-ShapeRefusal 'ingress' 'gw')),
        @('traffic to a pinned revision', { param($m) Set-Body $m 'w0' { param($b) $b.properties.configuration.ingress.traffic[0].latestRevision = $false } }, (Get-ShapeRefusal 'ingress' 'w0')),
        @('a token as the revision suffix', { param($m) Set-Body $m 'w0' { param($b) $b.properties.template.revisionSuffix = $suffixToken } }, (Get-ShapeRefusal 'suffix' 'w0')),
        @('another generation''s suffix', { param($m) Set-Body $m 'gw' { param($b) $b.properties.template.revisionSuffix = 'g2-5a3c9e1f7b20' } }, (Get-ShapeRefusal 'suffix' 'gw')),
        @('a grace period as text', { param($m) Set-Body $m 'w0' { param($b) $b.properties.template.terminationGracePeriodSeconds = '30' } }, (Get-ShapeRefusal 'grace' 'w0')),
        @('no grace period', { param($m) Set-Body $m 'gw' { param($b) $b.properties.template.terminationGracePeriodSeconds = 0 } }, (Get-ShapeRefusal 'grace' 'gw')),
        @('a replica timeout under 300 s', { param($m) Set-Body $m 'drv' { param($b) $b.properties.configuration.replicaTimeout = 299 } }, (Get-ShapeRefusal 'timeout' 'drv')),
        @('a replica timeout as text', { param($m) Set-Body $m 'drv' { param($b) $b.properties.configuration.replicaTimeout = '1800' } }, (Get-ShapeRefusal 'timeout' 'drv')),
        @('a writer scaled to zero', { param($m) Set-Body $m 'w0' { param($b) $b.properties.template.scale.minReplicas = 0 } }, (Get-ShapeRefusal 'minimum' 'w0')),
        @('a gateway minimum above its maximum', { param($m) Set-Body $m 'gw' { param($b) $b.properties.template.scale.minReplicas = 3 } }, (Get-ShapeRefusal 'minimum' 'gw')),
        @('a scale rule on the writer', { param($m) Set-Body $m 'w0' { param($b) $b.properties.template.scale.rules = @(@{ name = 'writer-http'; http = @{ metadata = @{ concurrentRequests = '10' } } }) } }, (Get-ShapeRefusal 'writerRules' 'w0')),
        @('a credential as the concurrency', { param($m) Set-Body $m 'gw' { param($b) $b.properties.template.scale.rules[0].http.metadata.concurrentRequests = $shapeSecret } }, (Get-ShapeRefusal 'gatewayRules' 'gw')),
        @('a concurrency as a number', { param($m) Set-Body $m 'gw' { param($b) $b.properties.template.scale.rules[0].http.metadata.concurrentRequests = 100 } }, (Get-ShapeRefusal 'gatewayRules' 'gw')),
        @('a concurrency with a leading zero', { param($m) Set-Body $m 'gw' { param($b) $b.properties.template.scale.rules[0].http.metadata.concurrentRequests = '0100' } }, (Get-ShapeRefusal 'gatewayRules' 'gw')),
        @('a concurrency beyond 2147483647', { param($m) Set-Body $m 'gw' { param($b) $b.properties.template.scale.rules[0].http.metadata.concurrentRequests = '2147483648' } }, (Get-ShapeRefusal 'gatewayRules' 'gw')),
        @('a scale rule under another name', { param($m) Set-Body $m 'gw' { param($b) $b.properties.template.scale.rules[0].name = 'http-rule' } }, (Get-ShapeRefusal 'gatewayRules' 'gw')),
        @('no gateway scale rule', { param($m) Set-Body $m 'gw' { param($b) $b.properties.template.scale.rules = @() } }, (Get-ShapeRefusal 'gatewayRules' 'gw')),
        @('two gateway scale rules', { param($m) Set-Body $m 'gw' { param($b) $b.properties.template.scale.rules += @{ name = 'gateway-http'; http = @{ metadata = @{ concurrentRequests = '10' } } } } }, (Get-ShapeRefusal 'gatewayRules' 'gw')),
        @('a data volume on the gateway', { param($m) Set-Body $m 'gw' { param($b) $b.properties.template.volumes += @{ name = 'vlite-data'; storageType = 'EmptyDir' }; $b.properties.template.containers[0].volumeMounts += @{ volumeName = 'vlite-data'; mountPath = '/data' } } }, (Get-ShapeRefusal 'volumes' 'gw')),
        @('a Secret volume named by a credential', { param($m) Set-Body $m 'w0' { param($b) $b.properties.template.volumes[0].name = $shapeSecret; $b.properties.template.containers[0].volumeMounts[0].volumeName = $shapeSecret } }, (Get-ShapeRefusal 'volumes' 'w0')),
        @('an EmptyDir with secrets', { param($m) Set-Body $m 'w0' { param($b) $b.properties.template.volumes[1].secrets = @() } }, (Get-ShapeRefusal 'volumes' 'w0')),
        @('a mount of an undeclared volume', { param($m) Set-Body $m 'gw' { param($b) $b.properties.template.containers[0].volumeMounts += @{ volumeName = 'scratch'; mountPath = '/tmp' } } }, (Get-ShapeRefusal 'mounts' 'gw')),
        @('the gateway mounting a data volume it lacks', { param($m) Set-Body $m 'gw' { param($b) $b.properties.template.containers[0].volumeMounts += @{ volumeName = 'vlite-data'; mountPath = '/data' } } }, (Get-ShapeRefusal 'mounts' 'gw')),
        @('a credential as a second secrets mount path', { param($m) Set-Body $m 'gw' { param($b) $b.properties.template.containers[0].volumeMounts += @{ volumeName = 'vlite-config'; mountPath = "/$shapeSecret" } } }, 'bodies.gw must mount its secrets at /run/vlite'),
        # w0's resources and root with drv's the same, so drv's own check (F2d ruling 1: w0's) admits drv and only the shape pin refuses.
        @('a credential in the memory size', { param($m) foreach ($role in 'w0', 'drv') { Set-Body $m $role { param($b) $b.properties.template.containers[0].resources.memory = "1Gi $shapeSecret" } } }, (Get-ShapeRefusal 'resources' 'w0')),
        @('a vCPU count off the quarter grid', { param($m) foreach ($role in 'w0', 'drv') { Set-Body $m $role { param($b) $b.properties.template.containers[0].resources = @{ cpu = 0.3; memory = '0.6Gi' } } } }, (Get-ShapeRefusal 'resources' 'w0')),
        @('a vCPU count as text', { param($m) Set-Body $m 'w0' { param($b) $b.properties.template.containers[0].resources.cpu = '0.5' } }, (Get-ShapeRefusal 'resources' 'w0')),
        @('memory other than twice the vCPUs', { param($m) foreach ($role in 'w0', 'drv') { Set-Body $m $role { param($b) $b.properties.template.containers[0].resources.memory = '2Gi' } } }, (Get-ShapeRefusal 'resources' 'w0')),
        # args: w0's and gw's are templates.ps1's word for word, and drv's the capacity probe.
        @('a literal after the writer''s flags', { param($m) Set-Body $m 'w0' { param($b) $b.properties.template.containers[0].args += @('--log-filter', $shapeSecret) } }, (Get-ShapeRefusal 'writerArgs' 'w0')),
        @('a token as the writer root', { param($m) Set-Body $m 'w0' { param($b) $b.properties.template.containers[0].args[3] = "/data/$rootToken" }; Set-Body $m 'drv' { param($b) $b.properties.template.containers[0].args[2] = "/data/$rootToken" } }, (Get-ShapeRefusal 'writerArgs' 'w0')),
        @('the writer''s flags in another order', { param($m) Set-Body $m 'w0' { param($b) $a = @($b.properties.template.containers[0].args); $b.properties.template.containers[0].args = @($a[6..($a.Count - 1)]) + @($a[0..5]) } }, (Get-ShapeRefusal 'writerArgs' 'w0')),
        @('a literal after the gateway''s flags', { param($m) Set-Body $m 'gw' { param($b) $b.properties.template.containers[0].args += @('--token', $shapeSecret) } }, (Get-ShapeRefusal 'gatewayArgs' 'gw')),
        @('the gateway on another config file', { param($m) Set-Body $m 'gw' { param($b) $b.properties.template.containers[0].args[2] = '/run/vlite/trust.json' } }, (Get-ShapeRefusal 'gatewayArgs' 'gw')),
        @('a literal after the probe''s flags', { param($m) Set-Body $m 'drv' { param($b) $b.properties.template.containers[0].args += @($shapeSecret) } }, 'bodies.drv args must be exactly the capacity probe, writer-image-probe --writer-image-root with w0''s root (F2d ruling 1)')
    )) {
        $copy = Copy-Doc $manifest
        & $case[1] $copy | Out-Null
        $result = Test-VLiteS8Inputs $copy $scratch $local
        $reasons = @($result.Reasons) -join '; '
        Assert (-not $result.Valid -and $reasons -ceq $case[2]) "Shape case '$($case[0])' refused for the wrong reason: $($reasons.Replace($shapeHex, '<synthetic>'))"
        Assert (-not $reasons.Contains($shapeHex)) "Shape case '$($case[0])' echoed the synthetic value"
    }
    # Batch 72b review (F1-F3, the coordinator's ruling of 2026-12-07). PowerShell's -ceq, -cne, -cin, -cnotin,
    # -ccontains and -cnotcontains compare text by culture, which ignores U+00AD, U+200D, U+2060, U+FEFF and U+0000 on
    # both shells and U+200B on pwsh, and -cne against a one-element list filters the list. So a field named like one of
    # the template's with such a character, or a value carrying an invisible payload or wrapped in a list, passed checks
    # that read as exact. The gate compares names and values ordinally, as strings, and every field name and text value
    # of a body must be printable ASCII (0x20-0x7E). No refusal carries a field's name or a value.
    $ignorable = [char[]]@(0x00AD, 0x200B, 0x200D, 0x2060, 0xFEFF, 0x0000)
    # The synthetic credential as invisible bits, U+200D for 0 and U+2060 for 1: to the invariant culture, no text at all.
    $invisible = -join @(foreach ($byte in [Text.Encoding]::ASCII.GetBytes($shapeSecret)) {
        for ($bit = 7; $bit -ge 0; $bit--) { if ((($byte -shr $bit) -band 1) -eq 1) { [char]0x2060 } else { [char]0x200D } }
    })
    function Get-AsciiRefusal([string]$Role) {
        "bodies.$Role must hold only printable ASCII (0x20-0x7E) in every field name and text value, as templates.ps1 generates it: an invisible or other character could carry a literal past the exact checks (batch 72b review)"
    }
    function Assert-ReviewRefusal([string]$Name, [string]$Got, [string]$Expected) {
        # Ordinal: the suite's own -ceq would take a message with an invisible character for the expected one.
        $shown = [regex]::Replace($Got.Replace($shapeHex, '<synthetic>'), '[^\x20-\x7E]', '?')
        Assert ([string]::Equals($Got, $Expected, [StringComparison]::Ordinal)) "Review case '$Name' refused for the wrong reason: '$shown'"
        Assert ($Got -cmatch '\A[\x20-\x7E]*\z' -and $Got.IndexOf($shapeHex, [StringComparison]::OrdinalIgnoreCase) -lt 0) "Review case '$Name' echoed the synthetic value"
    }
    function Get-ReviewNode($Body, [string]$Path) {
        # A table path's first object in a body, and the place a refusal names for it.
        $node = $Body
        $place = ''
        if ($Path) {
            foreach ($step in $Path.Split('.')) {
                $part = $step
                if ($step.EndsWith('[]')) {
                    $part = $step.Substring(0, $step.Length - 2)
                    $node = @($node[$part])[0]
                    $part = "$part[0]"
                } else { $node = $node[$step] }
                if ($place) { $place = "$place.$part" } else { $place = $part }
            }
        }
        return @{ node = $node; place = $place }
    }
    # The bodies are decoded copies, whose fields compare OrdinalIgnoreCase: Windows PowerShell 5.1's @{} compares by
    # culture, so there a field named location with U+00AD would replace location instead of joining it.
    # F1 through admission: a top-level field named location with each character, holding the synthetic credential.
    for ($i = 0; $i -lt $ignorable.Count; $i++) {
        $role = @('w0', 'gw', 'drv')[$i % 3]
        $code = ([int]$ignorable[$i]).ToString('X4')
        $body = Copy-Doc (New-TestBody $role)
        $body['loca' + $ignorable[$i] + 'tion'] = $shapeSecret
        $copy = Copy-Doc $manifest
        $copy.bodies[$role] = Write-JsonRecord (New-Name "body-$role") $body
        $result = Test-VLiteS8Inputs $copy $scratch $local
        Assert (-not $result.Valid) "Review: bodies.$role admitted a top-level field named location with U+$code"
        Assert-ReviewRefusal "a top-level field named location with U+$code" (@($result.Reasons) -join '; ') (Get-ShapeRefusal 'top' $role)
    }
    # F1 in the walker, at every path of both tables with each character: the path's first field, named with the
    # character after its first letter, refuses there as a field the template lacks, whatever its name resembles.
    foreach ($pair in @(@('app', 'gw'), @('job', 'drv'))) {
        $fields = $script:VLiteS8BodyFields[$pair[0]]
        foreach ($path in @($fields.Keys)) {
            $first = [string]@($fields[$path])[0]
            foreach ($character in $ignorable) {
                $body = Copy-Doc (New-TestBody $pair[1])
                $at = Get-ReviewNode $body $path
                $at.node[$first.Substring(0, 1) + $character + $first.Substring(1)] = $shapeSecret
                $message = ''
                try { Assert-VLiteS8BodyFields $body '' '' $fields "bodies.$($pair[1])" } catch { $message = $_.Exception.Message }
                Assert-ReviewRefusal "the walker at '$path' with U+$(([int]$character).ToString('X4'))" $message (Get-ShapeRefusal 'field' $pair[1] $at.place ($fields[$path] -join ', '))
            }
        }
    }
    # The gate itself, at every path with each character: the top level refuses the field there, and below it the
    # printable-ASCII rule refuses before any later check reads the body.
    $reviewContext = @{ ids = (Get-VLiteS8RunIds $manifest.runId); imageReference = $manifest.image.reference
        maxReplicas = $manifest.limits.maxReplicas; admitted = @{ w0 = (Copy-Doc (New-TestBody 'w0')) }; deploymentId = $manifest.identity.deploymentId }
    foreach ($role in 'w0', 'gw', 'drv') {
        $message = ''
        try { Assert-VLiteS8Body $role (Copy-Doc (New-TestBody $role)) $reviewContext } catch { $message = $_.Exception.Message }
        Assert ($message -ceq '') "The gate refused the fixture's $role body when called directly: $message"
    }
    foreach ($pair in @(@('app', 'gw'), @('job', 'drv'))) {
        $fields = $script:VLiteS8BodyFields[$pair[0]]
        foreach ($path in @($fields.Keys)) {
            $first = [string]@($fields[$path])[0]
            $expected = Get-AsciiRefusal $pair[1]
            if (-not $path) { $expected = Get-ShapeRefusal 'top' $pair[1] }
            foreach ($character in $ignorable) {
                $body = Copy-Doc (New-TestBody $pair[1])
                $at = Get-ReviewNode $body $path
                $at.node[$first.Substring(0, 1) + $character + $first.Substring(1)] = $shapeSecret
                $message = ''
                try { Assert-VLiteS8Body $pair[1] $body $reviewContext } catch { $message = $_.Exception.Message }
                Assert-ReviewRefusal "the gate at '$path' with U+$(([int]$character).ToString('X4'))" $message $expected
            }
        }
    }
    # F3: a vCPU count that is not a finite number in decimal's range refuses as the template's pairs do, never with the
    # cast's error, which repeats the value.
    foreach ($cpu in @([double]::NaN, [double]::PositiveInfinity, [double]::NegativeInfinity, -9.87654321012345e40)) {
        $body = Copy-Doc (New-TestBody 'w0')
        $body.properties.template.containers[0].resources.cpu = $cpu
        $message = ''
        try { Assert-VLiteS8Body 'w0' $body $reviewContext } catch { $message = $_.Exception.Message }
        Assert-ReviewRefusal "a vCPU count of $cpu" $message (Get-ShapeRefusal 'resources' 'w0')
    }
    # The review of 4b4b8443, N1: a volume's storage type is one string, compared ordinally. -cnotin compared a
    # one-element list as its text, so w0's and drv's vlite-data volume with storageType ["EmptyDir"] were admitted, drv's
    # against a w0 with the same list, and the ledger-hashed PUT body carried the list.
    $listedWriter = Copy-Doc (New-TestBody 'w0')
    $listedWriter.properties.template.volumes[1].storageType = @('EmptyDir')
    $listedContext = @{ ids = $reviewContext.ids; imageReference = $reviewContext.imageReference; maxReplicas = $reviewContext.maxReplicas
        admitted = @{ w0 = $listedWriter }; deploymentId = $reviewContext.deploymentId }
    foreach ($role in 'w0', 'drv') {
        $body = Copy-Doc (New-TestBody $role)
        $body.properties.template.volumes[1].storageType = @('EmptyDir')
        $message = ''
        try { Assert-VLiteS8Body $role $body $listedContext } catch { $message = $_.Exception.Message }
        Assert-ReviewRefusal "the $role data volume's storage type in a list" $message "bodies.$role volume storage must be Secret or EmptyDir (no file shares)"
    }
    foreach ($case in @(
        # F2: each exact value is one string, compared ordinally, so it refuses in a list or with the synthetic credential
        # appended as invisible characters. The name, location and identity refuse at their own checks, which come before
        # the printable-ASCII rule; after it, the rule refuses an invisible payload first, and a list still refuses at its check.
        @('a name in a list', { param($m) Set-Body $m 'w0' { param($b) $b.name = @($b.name) } }, 'bodies.w0 name is not the planned resource'),
        @('an empty name in a list', { param($m) Set-Body $m 'gw' { param($b) $b.name = @('') } }, 'bodies.gw name is not the planned resource'),
        @('a name with an invisible payload', { param($m) Set-Body $m 'drv' { param($b) $b.name = $b.name + $invisible } }, 'bodies.drv name is not the planned resource'),
        @('a location in a list', { param($m) Set-Body $m 'w0' { param($b) $b.location = @('westus2') } }, 'bodies.w0 location must be westus2'),
        @('no location in a list', { param($m) Set-Body $m 'gw' { param($b) $b.location = @($null) } }, 'bodies.gw location must be westus2'),
        @('a location with an invisible payload', { param($m) Set-Body $m 'drv' { param($b) $b.location = 'westus2' + $invisible } }, 'bodies.drv location must be westus2'),
        @('an identity type in a list', { param($m) Set-Body $m 'w0' { param($b) $b.identity.type = @('UserAssigned') } }, 'bodies.w0 must use only its run identity'),
        @('an identity type with an invisible payload', { param($m) Set-Body $m 'gw' { param($b) $b.identity.type = 'UserAssigned' + $invisible } }, 'bodies.gw must use only its run identity'),
        @('the run identity with an invisible payload', { param($m) Set-Body $m 'drv' { param($b) $b.identity.userAssignedIdentities = @{ ($identityId.drv + $invisible) = @{} } } }, 'bodies.drv must use only its run identity'),
        @('the run identity under a field named keys', { param($m) Set-Body $m 'w0' { param($b) $b.identity.userAssignedIdentities = @{ keys = @($identityId.w0) } } }, 'bodies.w0 must use only its run identity'),
        @('an environment in a list', { param($m) Set-Body $m 'gw' { param($b) $b.properties.managedEnvironmentId = @($environmentId) } }, 'bodies.gw must target the reused qual environment (decision 20i)'),
        @('the job''s environment in a list', { param($m) Set-Body $m 'drv' { param($b) $b.properties.environmentId = @($environmentId) } }, 'bodies.drv must target the reused qual environment (decision 20i)'),
        @('a workload profile in a list', { param($m) Set-Body $m 'w0' { param($b) $b.properties.workloadProfileName = @('Consumption') } }, 'bodies.w0 must use the environment''s Consumption workload profile'),
        @('a trigger type in a list', { param($m) Set-Body $m 'drv' { param($b) $b.properties.configuration.triggerType = @('Manual') } }, 'bodies.drv must be one manual execution: parallelism 1, completions 1, retries 0, no ingress'),
        @('a container name in a list', { param($m) Set-Body $m 'gw' { param($b) $b.properties.template.containers[0].name = @('vlite') } }, 'bodies.gw must have a single vlite container'),
        @('a container name as false in a list', { param($m) Set-Body $m 'w0' { param($b) $b.properties.template.containers[0].name = @($false) } }, 'bodies.w0 must have a single vlite container'),
        @('an image in a list', { param($m) Set-Body $m 'drv' { param($b) $b.properties.template.containers[0].image = @($imageReference) } }, 'bodies.drv image must be the phase-1 digest'),
        @('the command in a nested list', { param($m) Set-Body $m 'w0' { param($b) $b.properties.template.containers[0].command = ,@('/usr/local/bin/vlite-server') } }, 'bodies.w0 command must be exactly ["/usr/local/bin/vlite-server"]: no shell and no flags outside args'),
        @('a projection path in a list', { param($m) Set-Body $m 'gw' { param($b) $p = $b.properties.template.volumes[0].secrets[0]; $p.path = @($p.path) } }, 'bodies.gw projects each secret once, to its templates.ps1 file name'),
        # The printable-ASCII rule: an invisible payload anywhere below the body's top-level checks, and any other
        # character outside 0x20-0x7E, in a value or a field name.
        @('an image with an invisible payload', { param($m) Set-Body $m 'w0' { param($b) $b.properties.template.containers[0].image = $imageReference + $invisible } }, (Get-AsciiRefusal 'w0')),
        @('the command with an invisible payload', { param($m) Set-Body $m 'gw' { param($b) $b.properties.template.containers[0].command = @('/usr/local/bin/vlite-server' + $invisible) } }, (Get-AsciiRefusal 'gw')),
        @('the job''s environment with an invisible payload', { param($m) Set-Body $m 'drv' { param($b) $b.properties.environmentId = $environmentId + $invisible } }, (Get-AsciiRefusal 'drv')),
        @('a tag with an invisible payload', { param($m) Set-Body $m 'w0' { param($b) $b.tags.vliteHaProduction = 'false' + $invisible } }, (Get-AsciiRefusal 'w0')),
        @('a probe path with an invisible payload', { param($m) Set-Body $m 'gw' { param($b) $b.properties.template.containers[0].probes[1].httpGet.path = '/ready' + $invisible } }, (Get-AsciiRefusal 'gw')),
        @('a projection path with an invisible payload', { param($m) Set-Body $m 'drv' { param($b) $p = $b.properties.template.volumes[0].secrets[0]; $p.path = $p.path + $invisible } }, (Get-AsciiRefusal 'drv')),
        @('an argument with an invisible payload', { param($m) Set-Body $m 'w0' { param($b) $c = $b.properties.template.containers[0]; $c.args[1] = $c.args[1] + $invisible } }, (Get-AsciiRefusal 'w0')),
        @('an env value with an invisible payload', { param($m) Set-Body $m 'gw' { param($b) $e = $b.properties.template.containers[0].env[2]; $e.value = $e.value + $invisible } }, (Get-AsciiRefusal 'gw')),
        @('a revision suffix with an invisible payload', { param($m) Set-Body $m 'w0' { param($b) $b.properties.template.revisionSuffix = $b.properties.template.revisionSuffix + $invisible } }, (Get-AsciiRefusal 'w0')),
        @('a secret name with an invisible payload', { param($m) Set-Body $m 'drv' { param($b) $s = $b.properties.configuration.secrets[0]; $s.name = $s.name + $invisible } }, (Get-AsciiRefusal 'drv')),
        @('a field named with an invisible payload', { param($m) Set-Body $m 'gw' { param($b) $b.properties.template.scale['x' + $invisible] = 1 } }, (Get-AsciiRefusal 'gw')),
        @('a DEL in a tag', { param($m) Set-Body $m 'drv' { param($b) $b.tags.vliteHaRole = 'worker' + [char]0x7F } }, (Get-AsciiRefusal 'drv')),
        @('a tab in a probe path', { param($m) Set-Body $m 'w0' { param($b) $b.properties.template.containers[0].probes[2].httpGet.path = "/health`t" } }, (Get-AsciiRefusal 'w0')),
        @('a letter outside ASCII in the memory size', { param($m) Set-Body $m 'gw' { param($b) $b.properties.template.containers[0].resources.memory = '1G' + [char]0x0131 } }, (Get-AsciiRefusal 'gw')),
        @('a line feed in a field name', { param($m) Set-Body $m 'w0' { param($b) $b.properties.configuration.ingress["x`n"] = 'x' } }, (Get-AsciiRefusal 'w0')),
        # The review of 4b4b8443, X03: a character that case-folds into ASCII refuses too, in a field name or a value, since
        # the rule's range is code points and ignores no case. U+212A (KELVIN SIGN) folds to k and U+017F (LONG S) to s,
        # and U+0130 (capital I with a dot) lowers to i under en-US.
        @('a field named with a KELVIN SIGN for its k', { param($m) Set-Body $m 'w0' { param($b) $p = $b.properties; $p.Remove('workloadProfileName'); $p['wor' + [char]0x212A + 'loadProfileName'] = 'Consumption' } }, (Get-AsciiRefusal 'w0')),
        @('a value with a KELVIN SIGN for its k', { param($m) Set-Body $m 'gw' { param($b) foreach ($p in $b.properties.template.volumes[0].secrets) { if ($p.secretRef -ceq 'verify-g1') { $p.path = 'public-' + [char]0x212A + 'eys.json' } } } }, (Get-AsciiRefusal 'gw')),
        @('a field named with a LONG S for its s', { param($m) Set-Body $m 'drv' { param($b) $c = $b.properties.configuration; $s = $c.secrets; $c.Remove('secrets'); $c[[string][char]0x017F + 'ecrets'] = $s } }, (Get-AsciiRefusal 'drv')),
        @('a value with a LONG S for its s', { param($m) Set-Body $m 'gw' { param($b) $b.properties.workloadProfileName = 'Con' + [char]0x017F + 'umption' } }, (Get-AsciiRefusal 'gw')),
        @('a field named with a capital I with a dot for its I', { param($m) Set-Body $m 'gw' { param($b) $p = $b.properties; $e = $p.managedEnvironmentId; $p.Remove('managedEnvironmentId'); $p['managedEnvironment' + [char]0x0130 + 'd'] = $e } }, (Get-AsciiRefusal 'gw')),
        @('a value with a capital I with a dot for its I', { param($m) Set-Body $m 'w0' { param($b) $e = $b.properties.template.containers[0].env[0]; $e.name = 'VL' + [char]0x0130 + 'TE_HA_PROJECTION_DEPLOYMENT_ID' } }, (Get-AsciiRefusal 'w0')),
        # The review of 4b4b8443, N1: a storage type in a list refuses at the storage check, the writer's and the job's
        # vlite-data list (admitted before, the PUT body carrying it), the job's alone, and the gateway's Secret one.
        @('the data volumes'' storage type in a list', { param($m) foreach ($role in 'w0', 'drv') { Set-Body $m $role { param($b) $b.properties.template.volumes[1].storageType = @('EmptyDir') } } }, 'bodies.w0 volume storage must be Secret or EmptyDir (no file shares)'),
        @('the job''s data volume storage type in a list', { param($m) Set-Body $m 'drv' { param($b) $b.properties.template.volumes[1].storageType = @('EmptyDir') } }, 'bodies.drv volume storage must be Secret or EmptyDir (no file shares)'),
        @('the gateway''s Secret volume storage type in a list', { param($m) Set-Body $m 'gw' { param($b) $b.properties.template.volumes[0].storageType = @('Secret') } }, 'bodies.gw volume storage must be Secret or EmptyDir (no file shares)'),
        # F3: a resource size beyond decimal, and a body or phase-1 manifest that is not JSON, refuse without the value.
        @('a vCPU count beyond decimal', { param($m) Set-Body $m 'w0' { param($b) $b.properties.template.containers[0].resources.cpu = 9.87654321012345e40 } }, (Get-ShapeRefusal 'resources' 'w0')),
        @('a body with a duplicate field named by a credential', { param($m) $m.bodies.gw = Write-Record (New-Name 'body-duplicate') ('{"' + $shapeSecret + '":1,"' + $shapeSecret.ToUpperInvariant() + '":2}') }, 'bodies.gw is not valid JSON'),
        @('a body with a bare credential', { param($m) $m.bodies.drv = Write-Record (New-Name 'body-bare') ('{"name":' + $shapeSecret + '}') }, 'bodies.drv is not valid JSON'),
        @('a phase-1 manifest with a bare credential', { param($m) $m.image.phase1Inputs = Write-Record (New-Name 'phase1-bare') ('{"schema":' + $shapeSecret + '}') }, 'image.phase1Inputs is not valid JSON')
    )) {
        $copy = Copy-Doc $manifest
        & $case[1] $copy | Out-Null
        $result = Test-VLiteS8Inputs $copy $scratch $local
        Assert (-not $result.Valid) "Review case '$($case[0])' was admitted"
        Assert-ReviewRefusal $case[0] (@($result.Reasons) -join '; ') $case[2]
    }
    # A refused body reaches no output: an init container with a literal credential refuses ValidateInputs and Plan
    # without a plan, and phase 2 before the plan its result would carry.
    $shapeLeaky = Copy-FreshManifest $manifest
    Set-Body $shapeLeaky 'w0' { param($b) $b.properties.template.initContainers = @(@{ name = 'init'; image = $imageReference; command = @('/usr/local/bin/vlite-server'); env = @(@{ name = 'VLITE_AUTH_TOKEN'; value = $shapeSecret }) }) }
    foreach ($mode in 'ValidateInputs', 'Plan') {
        $result = Invoke-VLiteS8Qualification $mode $shapeLeaky $scratch $local $envDeny
        Assert ($result.status -ceq 'S8_REFUSED' -and -not $result.Contains('plan') -and (@($result.reasons) -join '; ') -ceq (Get-ShapeRefusal 'init' 'w0')) "$mode admitted a body with an init container"
        Assert (-not (@(Format-VLiteS8Result $result) -join "`n").Contains($shapeHex) -and -not (ConvertTo-VLiteS8Canonical $result).Contains($shapeHex)) "$mode output carries the init container's synthetic credential"
    }
    $shapePhaseTwo = @{}
    Refuses { Invoke-VLiteS8PhaseTwo -Inputs $shapeLeaky -InputRoot $scratch -LocalState $local -Transport $envDeny -LedgerPath '' -BaselinePath '' `
        -AllowNoProducerPolicy -Result $shapePhaseTwo } ('(?-i)\A' + [regex]::Escape((Get-ShapeRefusal 'init' 'w0')) + '\z')
    Assert (-not $shapePhaseTwo.Contains('plan') -and -not (ConvertTo-VLiteS8Canonical $shapePhaseTwo).Contains($shapeHex)) 'Phase 2''s result carries the refused init container'
    # Section 8 (C2d): the frozen help line and the required flags are the candidate's own, so they can't drift from what
    # the image prints: vlite-server.rs's USAGE carries the line, and its SERVER_FLAGS lists each flag.
    $serverSource = [IO.File]::ReadAllText((Join-Path $script:VLiteS8Repo 'src/bin/vlite-server.rs'))
    $serverFlags = [regex]::Match($serverSource, '(?s)const SERVER_FLAGS: &\[&str\] = &\[(.*?)\];')
    Assert ($serverSource.Contains($script:VLiteS8HelpLine) -and $serverFlags.Success) 'The frozen help line is not vlite-server.rs''s USAGE line'
    foreach ($flag in $script:VLiteS8Flags) {
        Assert ($serverFlags.Groups[1].Value.Contains('"' + $flag + '"')) "vlite-server.rs's SERVER_FLAGS lacks the frozen flag $flag"
    }
    # h-wiring D4 and B-POLICY (batch 73): an approval binds the producer policy document's exact bytes at its landed
    # commit, at W1a's one path (s8-producer-policy.ps1), and right after that hash the document must be the running
    # producer's policy (Assert-VLiteS8ProducerPolicy regenerates it from this checkout). So the positive cases approve W1a
    # as this commit holds it, which holds while W1a is regenerated with every change to its closure.
    Assert ($script:VLiteS8ProducerPolicyPath -ceq 'src/server/tenant_provisioning/d9_readers/s8-producer-policy.json') 'the producer policy path is not W1a''s (B-POLICY)'
    $policyApproval = @{ path = $script:VLiteS8ProducerPolicyPath; sha256 = (Get-VLiteS8GitHash $sha $script:VLiteS8ProducerPolicyPath); commit = $sha }
    $copy = Copy-Doc $manifest
    $copy.producerPolicyApproval = Copy-Doc $policyApproval
    $result = Test-VLiteS8Inputs $copy $scratch $local
    Assert ($result.Valid) "A landed producer policy approval was refused: $($result.Reasons -join '; ')"
    $policyBytes = Read-VLiteS8ProducerPolicy $policyApproval
    Assert ($policyBytes -is [byte[]] -and (Get-VLiteS8Sha256 $policyBytes) -ceq $policyApproval.sha256 -and
        [Linq.Enumerable]::SequenceEqual($policyBytes, (Invoke-VLiteS8Git @('cat-file', 'blob', "${sha}:$($policyApproval.path)") -Bytes))) 'The approval is not the document''s bytes at its commit'
    $copy.producerPolicyApproval.sha256 = Get-VLiteS8Sha256 ([Text.Encoding]::UTF8.GetBytes('another document'))
    $result = Test-VLiteS8Inputs $copy $scratch $local
    Assert (-not $result.Valid -and ($result.Reasons -join '; ') -ceq 'producerPolicyApproval.sha256 is not the SHA-256 of the document at producerPolicyApproval.commit') "A changed policy pin was admitted: $($result.Reasons -join '; ')"
    $copy.producerPolicyApproval = Copy-Doc $policyApproval
    $copy.producerPolicyApproval.commit = $policyRootCommit
    $result = Test-VLiteS8Inputs $copy $scratch $local
    Assert (-not $result.Valid -and ($result.Reasons -join '; ') -ceq 'producerPolicyApproval.path is not a document at producerPolicyApproval.commit') "The pin was read at another commit: $($result.Reasons -join '; ')"
    # B-POLICY: a stale approval, W1a's previous version at the commit that landed it, refuses as the policy check's own;
    # with another hash as well, its hash refuses first.
    $policyPrevious = @((Invoke-VLiteS8Git @('log', '-2', '--format=%H', 'HEAD', '--', $script:VLiteS8ProducerPolicyPath)) -split "`n" | ForEach-Object { $_.Trim() } | Where-Object { $_ })[1]
    $copy.producerPolicyApproval = @{ path = $script:VLiteS8ProducerPolicyPath; sha256 = (Get-VLiteS8GitHash $policyPrevious $script:VLiteS8ProducerPolicyPath); commit = $policyPrevious }
    $result = Test-VLiteS8Inputs $copy $scratch $local
    Assert (-not $result.Valid -and @($result.Reasons).Count -eq 1 -and $result.Reasons[0] -cmatch '\As8_producer_policy_refused: ') "B-POLICY: a stale policy approval ($policyPrevious) was not refused as stale: $($result.Reasons -join '; ')"
    $copy.producerPolicyApproval.sha256 = Get-VLiteS8Sha256 ([Text.Encoding]::UTF8.GetBytes('another document'))
    $result = Test-VLiteS8Inputs $copy $scratch $local
    Assert (-not $result.Valid -and ($result.Reasons -join '; ') -ceq 'producerPolicyApproval.sha256 is not the SHA-256 of the document at producerPolicyApproval.commit') "B-POLICY: a stale approval with another hash was not refused on its hash first: $($result.Reasons -join '; ')"
    # cloud_backup.rs prefix rules, for both projected targets.
    foreach ($prefix in @('tenants/a', '/tenants/a/', 'tenants//a/', 'tenants/./a/', 'tenants/../', './', 'Tenants/a/', 'tenants/a b/',
        (('t' * 200) + '/'), 7)) {
        foreach ($target in 'control-target', 'archive-target') {
            $copy = Copy-Doc $manifest
            Set-Document $copy $target { param($d) $d.prefix = $prefix }
            $result = Test-VLiteS8Inputs $copy $scratch $local
            Assert (-not $result.Valid -and ($result.Reasons -join '; ') -match "documents\.$target prefix is not a valid blob prefix") "Prefix '$prefix' admitted for ${target}: $($result.Reasons -join '; ')"
        }
    }
    Assert (-not (Test-VLiteS8Inputs $manifest $scratch @{ head = $sha; dirty = $true }).Valid) 'Dirty checkout admitted'
    Assert (-not (Test-VLiteS8Inputs $manifest $scratch @{ head = ('e' * 40); dirty = $false }).Valid) 'Wrong HEAD admitted'
    # Drift guards: identity.installationId and identity.tenantId follow the product's own checks, read from this checkout.
    function Get-IdentityRustBody([string]$Path, [string]$Signature) {
        # The trimmed body lines, joined by single spaces, of the one function whose whole first line matches
        # $Signature, through its closing brace at the same indentation.
        $lines = [IO.File]::ReadAllLines((Join-Path $script:VLiteS8Repo $Path))
        $starts = @(for ($i = 0; $i -lt $lines.Count; $i++) { if ($lines[$i] -cmatch $Signature) { $i } })
        if ($starts.Count -ne 1) { return "$Path has $($starts.Count) functions matching $Signature" }
        $first = $lines[$starts[0]]
        $close = $first.Substring(0, $first.Length - $first.TrimStart().Length) + '}'
        for ($j = $starts[0] + 1; $j -lt $lines.Count; $j++) {
            if ($lines[$j] -ceq $close) { return (@($lines[($starts[0] + 1)..($j - 1)] | ForEach-Object { $_.Trim() }) -join ' ') }
        }
        return "$Path $Signature does not close"
    }
    $hexRule = ".bytes() .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))"
    Assert ((Get-IdentityRustBody 'src/server/backup_policy.rs' '\A(?:pub\(super\) )?fn valid_installation\(id: &str\) -> bool \{\z') -ceq "id.len() == 16 && id $hexRule") 'backup_policy::valid_installation is no longer 16 lowercase hex, which identity.installationId follows'
    Assert ((Get-IdentityRustBody 'src/server/tenant_provisioning.rs' '\Apub\(super\) fn is_hex\(value: &str, len: usize\) -> bool \{\z') -ceq "value.len() == len && value $hexRule") 'tenant_provisioning::is_hex is no longer lowercase hex of its length, which identity.tenantId follows'
    # The capacity rows ruling reads an absent interval as the product's default and admits none beyond its maximum.
    $policySource = [IO.File]::ReadAllText((Join-Path $script:VLiteS8Repo 'src/server/backup_policy.rs'))
    $snapshotRange = [regex]::Matches($policySource, '(?m)^\s*if !\([0-9_]+\.\.=([0-9_]+)\)\.contains\(&self\.interval_secs\) \{\r?$')
    $checkpointRange = [regex]::Matches($policySource, '(?m)^\s*&& !\([0-9_]+\.\.=([0-9_]+)\)\.contains\(&archive\.interval_secs\)\r?$')
    Assert ((Get-IdentityRustBody 'src/server/backup_policy.rs' '\Afn default_interval\(\) -> u64 \{\z') -ceq [string]$script:VLiteS8PolicySnapshotDefault -and
        (Get-IdentityRustBody 'src/server/backup_policy.rs' '\Afn default_archive_interval\(\) -> u64 \{\z') -ceq [string]$script:VLiteS8PolicyCheckpointDefault -and
        $snapshotRange.Count -eq 1 -and $snapshotRange[0].Groups[1].Value.Replace('_', '') -ceq [string]$script:VLiteS8PolicySnapshotMaximum -and
        $checkpointRange.Count -eq 1 -and $checkpointRange[0].Groups[1].Value.Replace('_', '') -ceq [string]$script:VLiteS8PolicyCheckpointMaximum) 'backup_policy.rs''s interval defaults or maxima are no longer the ones the capacity rows ruling reads'
    $seedLines = @([IO.File]::ReadAllLines((Join-Path $script:VLiteS8Repo 'src/server/writer_authority/seed_publication.rs')) | ForEach-Object { $_.Trim() })
    $tenantAt = @(for ($i = 0; $i -lt $seedLines.Count - 1; $i++) {
        if ($seedLines[$i] -ceq '.filter(|id| tenant_provisioning::is_hex(id, 32))' -and
            $seedLines[$i + 1] -ceq '.ok_or_else(|| usage("--tenant-id must be 32 lowercase hexadecimal characters"))?;') { $i }
    })
    Assert ($tenantAt.Count -eq 1 -and @($seedLines | Where-Object { $_ -ceq 'if !backup_policy::valid_installation(&installation) {' }).Count -eq 1) 'seed-publish no longer checks --installation-id with valid_installation and --tenant-id as 32 lowercase hex'
    # Decision 35(h) ruling 3: nothing before the seed step reads a lineage, because seed-publish generates it. No
    # module the run executes before the seed step names one outside its comments, except the refusal of a retired
    # lineage input, and the evidence module names it only in its post-seed readers: authority show, the
    # writer-image witness events and their run identity. A lineage reader belongs in a post-seed module.
    function Get-LineageTokens([string]$Module) {
        $tokens = $null
        $errors = $null
        $null = [Management.Automation.Language.Parser]::ParseFile((Join-Path $PSScriptRoot $Module), [ref]$tokens, [ref]$errors)
        if (@($errors).Count) { return @("$Module does not parse") }
        return @($tokens | Where-Object { $_.Kind -ne [Management.Automation.Language.TokenKind]::Comment -and $_.Text -match 'lineage' } |
            ForEach-Object { $_.Text })
    }
    $retiredLineage = @("'lineage'", ('"identity.lineage is retired (decision 35(h) ruling 3): seed-publish generates the lineage, ' +
        'and the run identity takes it from the binding step''s scope.lineage"'))
    foreach ($module in 'qualify-disposable-writer.ps1', 's8-arm-transport.ps1', 's8-secrets.ps1', 's8-driver-steps.ps1', 's8-build.ps1',
        's8-image.ps1', 's8-image-help.ps1', 's8-plan-commands.ps1', 's8-scenarios.ps1', 's8-capacity.ps1', 's8-log-channel.ps1', 's8-evidence-store.ps1') {
        $named = @(Get-LineageTokens $module)
        $expected = @()
        if ($module -ceq 'qualify-disposable-writer.ps1') { $expected = $retiredLineage }
        Assert (($named -join "`n") -ceq ($expected -join "`n")) "$module names a lineage before the seed step (decision 35(h) ruling 3): $(@($named | Select-Object -First 3) -join '; ')"
    }
    $evidenceAst = [Management.Automation.Language.Parser]::ParseFile((Join-Path $PSScriptRoot 's8-disposable-writer-evidence.ps1'), [ref]$null, [ref]$null)
    $lineageReaders = @($evidenceAst.FindAll({ param($node) $node -is [Management.Automation.Language.FunctionDefinitionAst] }, $true) |
        Where-Object { $_.Body.Extent.Text -match 'lineage' } | ForEach-Object { $_.Name } | Sort-Object -Unique)
    Assert (($lineageReaders -join ',') -ceq 'Assert-VLiteS8RunIdentity,ConvertFrom-VLiteS8WitnessEvent,Test-VLiteS8AuthorityShow') "The evidence module reads a lineage outside its post-seed readers: $($lineageReaders -join ', ')"
    # h-wiring step 7 adds one post-seed module, the checkpoint (s8-checkpoint.ps1): that is where a reader of the
    # binding's scope lineage belongs. Its incarnations, seed objects, ledger and policy approval need none; since batch
    # 73 its one reader is the report step's check (ConvertFrom-VLiteS8TransferReport), whose target lineage is the
    # binding scope's. The twelve modules above stay the pre-seed list. C3's foundation (s8-foundation.ps1) is the
    # second post-seed module: it binds the run's directory, principals, binary, platform and plans, and needs none.
    # Batch 74: Run's composition (s8-run-composition.ps1) is the third. Its one reader builds the run identity after the
    # binding step, and the lineage it takes is that step's scope.lineage alone, never the manifest's identity.lineage,
    # which stays refused as retired (above).
    foreach ($postSeed in @(@('s8-checkpoint.ps1', 'ConvertFrom-VLiteS8TransferReport'), @('s8-foundation.ps1', ''),
        @('s8-run-composition.ps1', 'Invoke-VLiteS8RunComposition'))) {
        $postSeedAst = [Management.Automation.Language.Parser]::ParseFile((Join-Path $PSScriptRoot $postSeed[0]), [ref]$null, [ref]$null)
        $postSeedFunctions = @($postSeedAst.FindAll({ param($node) $node -is [Management.Automation.Language.FunctionDefinitionAst] }, $true))
        $postSeedReaders = @($postSeedFunctions | Where-Object { $_.Body.Extent.Text -match 'lineage' } | ForEach-Object { $_.Name } | Sort-Object -Unique)
        Assert ($postSeedFunctions.Count -gt 0 -and ($postSeedReaders -join ',') -ceq $postSeed[1]) "$($postSeed[0]) reads a lineage it does not need: $($postSeedReaders -join ', ')"
    }
    $compositionAst = [Management.Automation.Language.Parser]::ParseFile((Join-Path $PSScriptRoot 's8-run-composition.ps1'), [ref]$null, [ref]$null)
    $compositionReads = @($compositionAst.FindAll({ param($node) ($node -is [Management.Automation.Language.MemberExpressionAst] -and
        $node.Member.Extent.Text -match 'lineage') -or ($node -is [Management.Automation.Language.IndexExpressionAst] -and $node.Index.Extent.Text -match 'lineage') }, $true) |
        ForEach-Object { $_.Extent.Text })
    Assert (($compositionReads -join ',') -ceq '$binding.scope.lineage' -and ((Get-LineageTokens 's8-run-composition.ps1') -join ',') -ceq 'lineage,lineage') `
        "Run's lineage is not the binding step's scope.lineage alone: $($compositionReads -join ', ')"
    # The modules Run's mode runs before the composition, the capture's replay and the mode itself, name none.
    foreach ($module in 's8-github-replay.ps1', 's8-run-mode.ps1') {
        $named = @(Get-LineageTokens $module)
        Assert ($named.Count -eq 0) "$module names a lineage (decision 35(h) ruling 3): $(@($named | Select-Object -First 3) -join '; ')"
    }

    # The plan is derived from runId alone (decisions 20(e), (f) and (i)), and the run actor's grant
    # also from runActor (decision 36 item 6).
    $plan = New-VLiteS8Plan $manifest $scratch
    Assert ((ConvertTo-VLiteS8Canonical $plan) -ceq (ConvertTo-VLiteS8Canonical (New-VLiteS8Plan $manifest $scratch))) 'Plan not deterministic'
    # Thirty resources: decision 35(h)'s evidence container s8-evidence is the fourth container, the
    # seed, binding, control and report driver steps (decision 35(h) ruling 3; N5; batch 73) each own a job after the
    # driver job, and decision 41's request steps own one pre-created job per (step, n) after those, in table order.
    $expectedResources = @($registryId) + @(foreach ($role in 'w0', 'gw', 'drv') { $identityId[$role] }) + @($accountId) +
        @(foreach ($container in 's8-data', 's8-authority', 's8-control', 's8-evidence') { $containerIds[$container] }) +
        @(foreach ($role in 'w0', 'gw') { $appId[$role] }) + @($jobId) +
        @(foreach ($step in 'seed', 'binding', 'control', 'report') { "$provider/Microsoft.App/jobs/vha-s8-$runId-drv-$step" }) +
        @(foreach ($slot in 'd9-0', 'd9-1', 'xfer-0', 'xfer-1', 'xfer-2', 'work-0', 'work-1', 'work-2', 'stage-0', 'stage-1', 'stage-2', 'suffix-0', 'suffix-1', 'suffix-2') {
            "$provider/Microsoft.App/jobs/vha-s8-$runId-drv-$slot" })
    Assert ((@($plan.resources | ForEach-Object { $_.id }) -join "`n") -ceq ($expectedResources -join "`n")) 'Plan resources are not the fixed run set in creation order'
    Assert ($plan.resources.Count -eq 30) 'The plan does not have its 30 resources'
    $evidenceEntry = @($plan.resources | Where-Object { $_.id -ceq $containerIds['s8-evidence'] })
    Assert ($evidenceEntry.Count -eq 1 -and $evidenceEntry[0].type -ceq 'Microsoft.Storage/storageAccounts/blobServices/containers' -and
        $evidenceEntry[0].name -ceq "vhas8$runId/default/s8-evidence" -and $evidenceEntry[0].parentId -ceq "$accountId/blobServices/default" -and
        (Get-VLiteS8CleanupRank $evidenceEntry[0].id) -eq 4 -and (Get-VLiteS8OperationId $evidenceEntry[0]) -ceq 'create-s8-evidence') 'The evidence container is not a plan-owned blob container at cleanup rank 4'
    Assert ((ConvertTo-VLiteS8Canonical (Get-VLiteS8DesiredBody $plan $evidenceEntry[0] $null)) -ceq '{"properties":{"publicAccess":"None"}}') 'The evidence container is not created without public access'
    Assert ((ConvertTo-VLiteS8Canonical $plan.runActor) -ceq (ConvertTo-VLiteS8Canonical $runActor)) 'The plan does not carry the manifest''s runActor'
    Assert ($plan.environmentId -ceq $environmentId -and $plan.managedGroupId -ceq $managed) 'Plan does not reuse the frozen environment and ME_ group'
    Assert ($plan.imports[$registryId].planSha256 -ceq $phase1Plan.planSha256 -and $plan.imports[$registryId].operationId -ceq 'create-registry' -and
        $plan.imports[$registryId].bodySha256 -ceq $receipt.registryBodySha256) 'Registry is not bound to its phase-1 creation'
    Assert ($plan.baseline.planSha256 -ceq $phase1Plan.planSha256 -and $plan.baseline.sha256 -ceq ('d' * 64)) 'The plan does not bind the phase-1 baseline'
    $builtIn = @{ '7f951dda-4ed3-4680-a7ca-43fe172d538d' = 'AcrPull'; 'ba92f5b4-2d11-453d-a403-e96b0029c9fe' = 'Contributor'
        '2a2b9908-6ea1-4ae2-8e65-a410df84e7d1' = 'Reader' }
    # Twelve grants: the identities' ten, then decision 36 item 6's two on the evidence container.
    Assert ($plan.grants.Count -eq 12) 'Grant matrix size changed'
    $acr = "vhas8${runId}acr"
    Assert ((@($plan.grants | ForEach-Object { "$($_.roleName)|$($_.scope.Substring($_.scope.LastIndexOf('/') + 1))|$($_.assigneeRole)" }) -join "`n") -ceq (@(
        "AcrPull|$acr|w0", "AcrPull|$acr|gw", "AcrPull|$acr|drv", 'Storage Blob Data Contributor|s8-data|w0',
        'Storage Blob Data Contributor|s8-authority|w0', 'Storage Blob Data Contributor|s8-authority|drv', 'Storage Blob Data Reader|s8-control|w0',
        'Storage Blob Data Reader|s8-control|gw', 'Storage Blob Data Contributor|s8-control|drv', 'Storage Blob Data Contributor|s8-data|drv',
        'Storage Blob Data Reader|s8-evidence|drv', 'Storage Blob Data Contributor|s8-evidence|run') -join "`n")) 'The grant matrix is not decision 36''s, in its order'
    $grantIds = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
    foreach ($grant in $plan.grants) {
        $guid = $grant.roleDefinitionId.Substring($grant.roleDefinitionId.LastIndexOf('/') + 1)
        Assert ($builtIn.ContainsKey($guid) -and $grant.roleDefinitionId -ceq
            "/subscriptions/$subscription/providers/Microsoft.Authorization/roleDefinitions/$guid") 'Custom or malformed role (decision 20f)'
        Assert (@($grant.Keys | Where-Object { $_ -like 'condition*' }).Count -eq 0) 'Grant carries a condition'
        Assert ($grantIds.Add($grant.id) -and $grant.id -cmatch ('\A' + [regex]::Escape($grant.scope) +
            '/providers/Microsoft\.Authorization/roleAssignments/[0-9a-f]{8}-(?:[0-9a-f]{4}-){3}[0-9a-f]{12}\z')) 'Grant ID not exact or duplicated'
        $scopeType = @($plan.resources | Where-Object { $_.id -ceq $grant.scope })[0].type
        if ($builtIn[$guid] -ceq 'AcrPull') { Assert ($scopeType -ceq 'Microsoft.ContainerRegistry/registries') 'AcrPull outside the run ACR' }
        else { Assert ($scopeType -ceq 'Microsoft.Storage/storageAccounts/blobServices/containers') 'Blob role outside a run container' }
        # An identity's grant derives its exact ID from the identity, as before; the run actor's from
        # its object ID, so existing grant IDs do not move.
        if ($grant.assigneeRole -ceq 'run') {
            Assert ($null -eq $grant.assigneeId -and $grant.assigneeObjectId -ceq $runActor.objectId -and $grant.name -ceq
                (New-VLiteS8Guid "vlite-s8-grant|$runId|$($grant.scope)|$guid|$($runActor.objectId)")) 'The run actor''s grant does not name the manifest''s runActor by object ID'
        } else {
            Assert ($grant.assigneeId -ceq $identityId[$grant.assigneeRole] -and $null -eq $grant.assigneeObjectId -and $grant.name -ceq
                (New-VLiteS8Guid "vlite-s8-grant|$runId|$($grant.scope)|$guid|$($grant.assigneeId)")) 'Grant to a principal outside the plan'
        }
    }
    foreach ($role in 'w0', 'gw', 'drv') {
        Assert (@($plan.grants | Where-Object { $_.assigneeId -ceq $identityId[$role] -and $builtIn[$_.roleDefinitionId.Substring($_.roleDefinitionId.LastIndexOf('/') + 1)] -ceq 'AcrPull' }).Count -eq 1) "$role cannot pull the run image"
    }
    # Decision 35(h) and decision 36 item 6: drv reads the evidence container, so packet B can read
    # the packets, and the run actor writes it. No other assignee has evidence access.
    $evidenceId = $containerIds['s8-evidence']
    $evidenceRoles = "/subscriptions/$subscription/providers/Microsoft.Authorization/roleDefinitions"
    $evidenceReader = New-VLiteS8Guid "vlite-s8-grant|$runId|$evidenceId|2a2b9908-6ea1-4ae2-8e65-a410df84e7d1|$($identityId.drv)"
    $evidenceWriter = New-VLiteS8Guid "vlite-s8-grant|$runId|$evidenceId|ba92f5b4-2d11-453d-a403-e96b0029c9fe|$($runActor.objectId)"
    Assert ((@($plan.grants | Where-Object { $_.scope -ceq $evidenceId } | ForEach-Object { "$($_.id)|$($_.roleDefinitionId)|$($_.assigneeRole)|$($_.assigneeId)|$($_.assigneeObjectId)" }) -join "`n") -ceq (@(
        "$evidenceId/providers/Microsoft.Authorization/roleAssignments/$evidenceReader|$evidenceRoles/2a2b9908-6ea1-4ae2-8e65-a410df84e7d1|drv|$($identityId.drv)|",
        "$evidenceId/providers/Microsoft.Authorization/roleAssignments/$evidenceWriter|$evidenceRoles/ba92f5b4-2d11-453d-a403-e96b0029c9fe|run||$($runActor.objectId)") -join "`n")) 'The evidence grants are not exactly drv''s Reader and the run actor''s Contributor'
    Assert (@($plan.grants | Where-Object { $_.scope -ceq $evidenceId -and $_.assigneeRole -cin @('w0', 'gw') }).Count -eq 0) 'w0 or gw has evidence access'
    Assert (@($plan.grants | Where-Object { $_.assigneeRole -ceq 'run' -and $_.scope -cne $evidenceId }).Count -eq 0) 'The run actor has a grant beyond the evidence container'
    $contributor = '/ba92f5b4-2d11-453d-a403-e96b0029c9fe'
    # Decision 32 and F2e ruling 1: readers on seeded tenants are absent, so the plan carries no
    # reader identity, app or grant, and no reader control container; CR-HA-R1 adds back what it needs.
    Assert (@($plan.resources | Where-Object { $_.id -cin @($absentReader.Values) -or $_.role -ceq 'rd' }).Count -eq 0) 'The plan still carries the absent reader''s identity, app or control container'
    Assert (@($plan.grants | Where-Object { $_.assigneeRole -ceq 'rd' -or $_.assigneeId -ceq $absentReader.identity -or $_.scope -ceq $absentReader.container }).Count -eq 0) 'A grant still names the absent reader or its control container'
    # Decision 35(h): the seeded bootstrap is the tenant's only transfer, so the plan carries no
    # second writer: no w1 identity, app or grant (its AcrPull, its two Contributors and its Reader).
    # CR-HA-R3 adds it back.
    Assert (@($plan.resources | Where-Object { $_.id -cin @($deferredWriter.Values) -or $_.role -ceq 'w1' }).Count -eq 0) 'The plan still carries the deferred second writer''s identity or app (decision 35(h))'
    Assert (@($plan.grants | Where-Object { $_.assigneeRole -ceq 'w1' -or $_.assigneeId -ceq $deferredWriter.identity }).Count -eq 0) 'A grant still names the deferred second writer (decision 35(h))'
    Assert (@($plan.resources | Where-Object { $_.name -clike '*pins*' }).Count -eq 0) 'Plan creates a pins container the product never uses'
    # Decisions 23 and 25(b): the driver writes the control state and operations (s8-control), the
    # authority (s8-authority) and archive data for seed-publish (s8-data). Its write to the reader
    # projection went with the reader (F2f). It gets no ARM right (decision on the reader app,
    # option a): every grant is on a run container or the ACR.
    $driverWrites = @($plan.grants | Where-Object { $_.assigneeId -ceq $identityId.drv -and $_.roleDefinitionId.EndsWith($contributor) } | ForEach-Object { $_.scope } | Sort-Object)
    Assert (($driverWrites -join "`n") -ceq ((@('s8-data', 's8-authority', 's8-control') | ForEach-Object { $containerIds[$_] } | Sort-Object) -join "`n")) 'Driver writes are not the decision-23 control, authority and seed-publish data containers'
    Assert (@($plan.grants | Where-Object { $_.assigneeId -ceq $identityId.gw -and $_.roleDefinitionId.EndsWith($contributor) }).Count -eq 0) 'Gateway can write Blob data'
    $otherRun = Copy-Doc $manifest
    $otherRun.runId = 'fedcba654321'
    Refuses { New-VLiteS8Plan $otherRun $scratch } 'not for this run'
    # Postflight derives the plan without Test-VLiteS8Inputs, so the grants check runActor themselves.
    $badActor = Copy-Doc $manifest
    $badActor.runActor.objectId = $runActor.objectId.ToUpperInvariant()
    Refuses { New-VLiteS8Plan $badActor $scratch } '\ArunActor\.objectId must be the run actor''s object ID as a lowercase GUID\z'
    Refuses { Get-VLiteS8PlanGrants $runId $null } '\ArunActor must be an object with exactly objectId and principalType\z'
    # The derived plan is also checked directly, so a future matrix edit cannot widen it.
    foreach ($shape in @(
        { $g = Copy-Doc $plan.grants; $g[0].scope = $rg; $g[0].id = "$rg/providers/Microsoft.Authorization/roleAssignments/$($g[0].name)"; $g },
        { $g = Copy-Doc $plan.grants; $g[0].roleDefinitionId = $g[0].roleDefinitionId.Replace('7f951dda-4ed3-4680-a7ca-43fe172d538d', '8e3af657-a8ff-443c-a75c-2fe8c4bcb635'); $g },
        { $g = Copy-Doc $plan.grants; $g[0].roleName = 'Storage Blob Data Reader'; $g },
        { $g = Copy-Doc $plan.grants; $g[1] = $g[0]; $g },
        { $g = Copy-Doc $plan.grants; $g[0].scope = $accountId; $g[0].id = "$accountId/providers/Microsoft.Authorization/roleAssignments/$($g[0].name)"; $g }
    )) {
        $badGrants = & $shape
        Refuses { Assert-VLiteS8PlanShape $plan.resources $badGrants $originals } 'built-in role|duplicate'
    }
    # A non-AcrPull grant isolates the scope rule from the AcrPull-registry coupling.
    Assert ($plan.grants[5].roleName -cne 'AcrPull') 'Grant matrix order changed: index 5 must not be AcrPull'
    foreach ($wide in $accountId, $rg) {
        $g = Copy-Doc $plan.grants
        $g[5].scope = $wide; $g[5].parentId = $wide
        $g[5].id = "$wide/providers/Microsoft.Authorization/roleAssignments/$($g[5].name)"
        Refuses { Assert-VLiteS8PlanShape $plan.resources $g $originals } 'exact run container or registry scope'
    }
    # An unknown original without a type or name must not compare equal through a missing entry.
    $unknownOriginals = @(Copy-Doc $originals)
    $unknownOriginals[0] = @{ id = "$provider/Microsoft.App/containerApps/not-an-original" }
    Refuses { Assert-VLiteS8Originals $unknownOriginals $managed } 'original ID/type/name'
    $withOriginal = @($plan.resources) + @(@{ id = $originals[0].id; type = $originals[0].type; name = $originals[0].name; parentId = $rg })
    Refuses { Assert-VLiteS8PlanShape $withOriginal $plan.grants $originals } 'original'
    $outside = @($plan.resources) + @(@{ id = "/subscriptions/$subscription/resourceGroups/other/providers/Microsoft.App/jobs/x"; type = 'Microsoft.App/jobs'; name = 'x' })
    Refuses { Assert-VLiteS8PlanShape $outside $plan.grants $originals } 'out-of-group'

    $script:Calls = [Collections.Generic.List[object]]::new()
    $deny = { param($request) $script:Calls.Add($request); throw 'transport forbidden' }
    foreach ($mode in 'ValidateInputs', 'Plan') {
        $result = Invoke-VLiteS8Qualification $mode $manifest $scratch $local $deny
        Assert ($result.azureCalls -eq 0 -and $result.qualification -ceq 'INCOMPLETE') "$mode claimed qualification"
        Assert ($result.status -ceq $(if ($mode -ceq 'Plan') { 'S8_PLAN' } else { 'S8_INPUTS_VALID' })) "$mode refused valid inputs: $($result.reasons -join '; ')"
    }
    Assert ($script:Calls.Count -eq 0) 'Offline mode called transport'
    Refuses { Invoke-VLiteS8Transport ValidateInputs $deny @{ action = 'Inventory' } } 'offline'
    Refuses { Invoke-VLiteS8Transport Plan $deny @{ action = 'Inventory' } } 'offline'
    Assert ($script:Calls.Count -eq 0) 'Offline dispatcher reached injected transport'
    # Batch 74: -Mode Run is S3's Invoke-VLiteS8RunMode (s8-run-mode.ps1; dd009-s8-run-composition.md section 4.2), which
    # refuses at its first failing check, each before any Azure call. Without the attestation it refuses first (R0), as
    # Image and Rehearsal do below; with it, outside the run's private folder (R2).
    $live = Invoke-VLiteS8Qualification Run $manifest $scratch $local $deny
    Assert ((@($live.reasons) -join '|') -ceq 'exclusive resource group write-use attestation required' -and $live.status -ceq 'S8_REFUSED' -and
        $live.azureCalls -eq 0 -and $live.exclusiveResourceGroup -eq $false -and $script:Calls.Count -eq 0) "Run did not refuse first for the attestation: $($live.reasons -join '; ')"
    $live = Invoke-VLiteS8Qualification Run $manifest $scratch $local $deny -AttestExclusiveResourceGroup -LedgerPath (Join-Path $scratch 'run-ledger.jsonl')
    Assert ((@($live.reasons) -join '|') -ceq $script:VLiteS8RunFolderRefusal -and $live.status -ceq 'S8_REFUSED' -and $live.azureCalls -eq 0 -and
        $live.exclusiveResourceGroup -eq $true -and $script:Calls.Count -eq 0) "Run took a folder that is not the run's private folder: $($live.reasons -join '; ')"
    # Every in-process Run case past R2 refuses. Each runs from the run's private folder, made afresh from the manifest's
    # records (Copy-RunFolderInputs; a short name keeps it well inside the export's bound, R2), with a fresh createdAt, the
    # attestation, a new ledger in the folder and a transport that fails the case if called. Returns the result.
    $script:TestRunFolders = 0
    function Invoke-TestRun($Manifest, [Collections.IDictionary]$Seams = @{}) {
        $Manifest = Copy-FreshManifest $Manifest
        $script:TestRunFolders++
        $folder = Copy-RunFolderInputs $Manifest $scratch ('run' + $script:TestRunFolders)
        $ledger = [IO.Path]::Combine($folder, 'ledger.jsonl')
        $calls = [Collections.Generic.List[object]]::new()
        $transport = { param($Request) $calls.Add($Request); throw 'Run called Azure' }.GetNewClosure()
        $result = Invoke-VLiteS8Qualification Run $Manifest $folder $local $transport -LedgerPath $ledger -AttestExclusiveResourceGroup -RunSeams $Seams
        Assert ($calls.Count -eq 0 -and $result.status -ceq 'S8_REFUSED' -and $result.azureCalls -eq 0 -and $result.exclusiveResourceGroup -eq $true -and
            -not [IO.File]::Exists($ledger)) "Run went past a refusal, or called Azure: $($result.reasons -join '; ')"
        return $result
    }
    # W1b (coordinator ruling, 2026-12-05; Q10): Run reads the capacity listing at the candidate (this checkout's HEAD) at
    # R4, once R3 has admitted its inputs, the producer policy approval and ciEvidence, and refuses with the one listing
    # reason HEAD's W1b decides, read here from git as the listing reads it (ordinal key and value). The draft is not
    # approved; the approved W1b (batch 73) is, but does not list this fixture's capacity record. Only Run asks, only past
    # R3, with the candidate, the capacity record's SHA-256 and this checkout; a listing that passes adds nothing.
    $runReady = Copy-Doc $manifest
    $runReady.producerPolicyApproval = @{ path = $script:VLiteS8ProducerPolicyPath; sha256 = (Get-VLiteS8GitHash $sha $script:VLiteS8ProducerPolicyPath); commit = $sha }
    $runReady['ciEvidence'] = New-CiEvidence
    $w1bDocument = ConvertFrom-VLiteS8Json ([Text.UTF8Encoding]::new($false, $true).GetString(
            (Invoke-VLiteS8Git @('cat-file', 'blob', "${sha}:src/server/tenant_provisioning/d9_readers/s8-acceptor-policy.json") -Bytes)))
    $w1bStatus = $null
    foreach ($w1bKey in @($w1bDocument.Keys)) { if ([string]::Equals([string]$w1bKey, 'status', [StringComparison]::Ordinal)) { $w1bStatus = $w1bDocument[$w1bKey] } }
    if ([string]::Equals([string]$w1bStatus, 'draft', [StringComparison]::Ordinal)) { $w1bListing = 's8_capacity_refused: listing: W1b at candidateSha is not approved' }
    elseif ([string]::Equals([string]$w1bStatus, 'approved', [StringComparison]::Ordinal)) {
        $w1bListing = 's8_capacity_refused: listing: W1b at candidateSha does not list the capacity record once'
    } else { throw "W1b at this checkout's HEAD is neither the draft nor approved: $w1bStatus" }
    $live = Invoke-TestRun $runReady
    Assert ((@($live.reasons) -join '|') -ceq $w1bListing) "Run did not check the W1b listing (W1b is $w1bStatus at HEAD): $($live.reasons -join '; ')"
    $listings = [Collections.Generic.List[string]]::new()
    & {
        function Assert-VLiteS8CapacityListed([string]$CandidateSha, [string]$CapacitySha256, [string]$Repository) { $listings.Add("$CandidateSha $CapacitySha256 $Repository") }
        foreach ($mode in 'ValidateInputs', 'Plan', 'Image', 'Rehearsal') { $null = Invoke-VLiteS8Qualification $mode $runReady $scratch $local $deny -AttestExclusiveResourceGroup }
        $runInvalid = Copy-Doc $runReady; $runInvalid.version = 8
        $runNoApproval = Copy-Doc $runReady; $runNoApproval.Remove('producerPolicyApproval')
        $runNoCi = Copy-Doc $runReady; $runNoCi.Remove('ciEvidence')
        foreach ($early in @($runInvalid, $runNoApproval, $runNoCi)) { $null = Invoke-TestRun $early }
        Assert ($listings.Count -eq 0) "A mode other than Run, or Run before R3 admitted its inputs, checked the W1b listing: $($listings -join '; ')"
        # Passed, the listing hands on to W1b's bytes and then the go for Run at the candidate (R5), which this checkout
        # does not hold.
        $listed = Invoke-TestRun $runReady
        Assert ((@($listings) -join '|') -ceq "$sha $($manifest.configurations.capacity.sha256) $script:VLiteS8Repo" -and @($listed.reasons).Count -eq 1 -and
            ([string]@($listed.reasons)[0]).StartsWith('s8_go_refused: ', [StringComparison]::Ordinal)) "Run checked the W1b listing otherwise: $($listings -join '; ') / $($listed.reasons -join '; ')"
    }
    & {
        function Assert-VLiteS8CapacityListed([string]$CandidateSha, [string]$CapacitySha256, [string]$Repository) { throw 's8_capacity_refused: listing: fixture' }
        $listed = Invoke-TestRun $runReady
        Assert ((@($listed.reasons) -join '|') -ceq 's8_capacity_refused: listing: fixture') "Run's start check lost the W1b listing's refusal: $($listed.reasons -join '; ')"
    }
    Assert ($script:Calls.Count -eq 0) 'The W1b listing cases touched transport'
    # Rehearsal rulings 1 and 6: Image and Rehearsal wait for their go, not the campaign's, and without the
    # attestation they refuse before anything else, Azure included.
    foreach ($mode in 'Image', 'Rehearsal') {
        $live = Invoke-VLiteS8Qualification $mode $manifest $scratch $local $deny
        Assert ((@($live.reasons) -join '|') -ceq 'exclusive resource group write-use attestation required') "$mode did not refuse first for the attestation: $($live.reasons -join '; ')"
        Assert ($script:Calls.Count -eq 0 -and $live.azureCalls -eq 0 -and $live.status -ceq 'S8_REFUSED' -and
            $live.exclusiveResourceGroup -eq $false) "$mode touched transport or did not refuse"
    }
    # With the attestation, Rehearsal refuses next unless every default seam finds its live functions: a rehearsal never
    # creates what it can't then export or clean up. Unwired here as it was before S3's cleanup core landed.
    $unwiredRehearsal = 's8_rehearsal_refused: not wired: Test-VLiteS8EvidenceExportRequired, Invoke-VLiteS8Cleanup'
    $live = Invoke-WithoutCleanupCore { Invoke-VLiteS8Qualification Rehearsal $manifest $scratch $local $deny -AttestExclusiveResourceGroup }
    Assert ((@($live.reasons) -join '|') -ceq $unwiredRehearsal -and $live.status -ceq 'S8_REFUSED' -and $live.azureCalls -eq 0 -and
        $script:Calls.Count -eq 0 -and $live.exclusiveResourceGroup -eq $true) "Rehearsal ran unwired: $($live.reasons -join '; ')"
    # Phase 1 runs only when the rehearsal after it can: Image refuses the same way, before its inputs (this manifest is
    # phase 2's), its go and any Azure call. An unknown seam refuses as the rehearsal's own does.
    $live = Invoke-WithoutCleanupCore { Invoke-VLiteS8Qualification Image $manifest $scratch $local $deny -AttestExclusiveResourceGroup }
    Assert ((@($live.reasons) -join '|') -ceq $unwiredRehearsal -and $live.status -ceq 'S8_REFUSED' -and $live.azureCalls -eq 0 -and
        $script:Calls.Count -eq 0 -and $live.exclusiveResourceGroup -eq $true) "Image ran with the rehearsal unwired: $($live.reasons -join '; ')"
    Assert ((Test-Path -LiteralPath 'Function:\Test-VLiteS8EvidenceExportRequired') -and (Test-Path -LiteralPath 'Function:\Invoke-VLiteS8Cleanup')) 'The cleanup core was not restored'
    $live = Invoke-VLiteS8Qualification Image $manifest $scratch $local $deny -AttestExclusiveResourceGroup -RehearsalSeams @{ Bogus = { } }
    Assert ((@($live.reasons) -join '|') -ceq 's8_rehearsal_refused: seam Bogus' -and $script:Calls.Count -eq 0) "Image took an unknown rehearsal seam: $($live.reasons -join '; ')"
    # Wired, each goes on to its own next check, still before any Azure call: the rehearsal to the run's private folder
    # (ruling 11), which this manifest's directory is not, and Image to its inputs, which phase 2's manifest is not.
    $phaseTwoAsImage = 's8-image-inputs must hold exactly candidateSha,createdAt,harnessSha,infrastructure,runId,schema,version'
    $live = Invoke-VLiteS8Qualification Rehearsal $manifest $scratch $local $deny -AttestExclusiveResourceGroup
    Assert ((@($live.reasons) -join '|') -ceq $script:VLiteS8RehearsalFolderRefusal -and $live.status -ceq 'S8_REFUSED' -and $live.azureCalls -eq 0 -and
        $script:Calls.Count -eq 0 -and $live.exclusiveResourceGroup -eq $true) "Wired Rehearsal refused otherwise: $($live.reasons -join '; ')"
    $live = Invoke-VLiteS8Qualification Image $manifest $scratch $local $deny -AttestExclusiveResourceGroup
    Assert ((@($live.reasons) -join '|') -ceq $phaseTwoAsImage -and $live.status -ceq 'S8_REFUSED' -and $live.azureCalls -eq 0 -and
        $script:Calls.Count -eq 0 -and $live.exclusiveResourceGroup -eq $true) "Wired Image refused otherwise: $($live.reasons -join '; ')"
    # Decision 36 item 6: only phase 2 asks who the run actor is, after its start check.
    Assert ($script:LiveActorProbeCalls -eq 0) 'ValidateInputs, Plan, Run, Image or Rehearsal called the run-actor probe'
    $hostExecutable = (Get-Process -Id $PID).Path
    $entryPoint = Join-Path $PSScriptRoot 'qualify-disposable-writer.ps1'
    # No CLI child can reach Azure: an empty Azure CLI profile has no token to give.
    $savedAzureConfig = $env:AZURE_CONFIG_DIR
    $env:AZURE_CONFIG_DIR = Join-Path $scratch 'no-azure-profile'
    $null = New-Item -ItemType Directory $env:AZURE_CONFIG_DIR
    try {
        # Not $mode: dot-sourced, the harness's own -Mode is that variable, with its ValidateSet, so an assignment it does
        # not admit would throw here instead of failing the command line's case.
        foreach ($cliMode in 'Run', 'Image', 'Rehearsal', 'Cleanup', 'Capture') {
            $cliLines = @(& $hostExecutable -NoProfile -ExecutionPolicy Bypass -File $entryPoint -Mode $cliMode)
            Assert ($LASTEXITCODE -eq 1) "CLI $cliMode refusal did not exit nonzero"
            Assert (($cliLines[0..2] -join "`n") -ceq "S8_REFUSED`nqualification=INCOMPLETE`nazureCalls=0") "CLI $cliMode refusal format changed"
            Assert (($cliLines -join "`n").Contains('missing required input: Manifest')) "CLI $cliMode hid the missing manifest"
            # Batch 74: Run waits for nothing else first; the missing manifest is its one reason, as every mode's.
            Assert ($cliLines.Count -eq 4 -and $cliLines[3] -ceq 'reasons=["missing required input: Manifest"]') "CLI $cliMode named more than the missing manifest: $($cliLines -join ' / ')"
        }
        $manifestPath = Join-Path $scratch 'cli-manifest.json'
        [IO.File]::WriteAllText($manifestPath, (ConvertTo-Json -InputObject $manifest -Depth 50), $utf8)
        # With a manifest, still in the mode's own order: the attestation first, even for a manifest phase 1 can't plan.
        foreach ($mode in 'Image', 'Rehearsal', 'Run') {
            $cliLines = @(& $hostExecutable -NoProfile -ExecutionPolicy Bypass -File $entryPoint -Mode $mode -Manifest $manifestPath)
            Assert ($LASTEXITCODE -eq 1) "CLI $mode without the attestation did not exit nonzero"
            Assert (($cliLines -join "`n") -ceq ("S8_REFUSED`nqualification=INCOMPLETE`nazureCalls=0`nreasons=" +
                '["exclusive resource group write-use attestation required"]' + "`nexclusiveResourceGroup=false")) "CLI $mode without the attestation: $($cliLines -join ' / ')"
        }
        # Wired, each refuses at its own next check, as in process: Image on its inputs, the rehearsal and Run on their folder.
        foreach ($mode in 'Image', 'Rehearsal', 'Run') {
            $next = if ($mode -ceq 'Image') { $phaseTwoAsImage } elseif ($mode -ceq 'Rehearsal') { $script:VLiteS8RehearsalFolderRefusal } else { $script:VLiteS8RunFolderRefusal }
            $cliLines = @(& $hostExecutable -NoProfile -ExecutionPolicy Bypass -File $entryPoint -Mode $mode -Manifest $manifestPath -AttestExclusiveResourceGroup)
            Assert ($LASTEXITCODE -eq 1 -and ($cliLines -join "`n") -ceq ("S8_REFUSED`nqualification=INCOMPLETE`nazureCalls=0`nreasons=" +
                (ConvertTo-Json -InputObject @($next) -Compress) + "`nexclusiveResourceGroup=true")) "CLI $mode refused otherwise: $($cliLines -join ' / ')"
        }
        # Batch 74: Capture builds its live GitHub sender, and admits only s8-capture-inputs: phase 2's manifest refuses at its
        # first missing member, before the go or any request. It prints no attestation: Capture makes no Azure call.
        $cliLines = @(& $hostExecutable -NoProfile -ExecutionPolicy Bypass -File $entryPoint -Mode Capture -Manifest $manifestPath)
        Assert ($LASTEXITCODE -eq 1 -and ($cliLines -join "`n") -ceq ("S8_REFUSED`nqualification=INCOMPLETE`nazureCalls=0`nreasons=" +
            '["missing required input: s8-capture-inputs.ciEvidence"]')) "CLI Capture took phase 2's manifest: $($cliLines -join ' / ')"
        $cliLines = @(& $hostExecutable -NoProfile -ExecutionPolicy Bypass -File $entryPoint -Mode Postflight -Manifest $manifestPath)
        Assert ($LASTEXITCODE -eq 1) 'CLI Postflight without a ledger did not refuse'
        Assert (($cliLines[0..2] -join "`n") -ceq "S8_REFUSED`nqualification=INCOMPLETE`nazureCalls=0") 'CLI Postflight refusal format changed'
        Assert (($cliLines -join "`n").Contains('missing required input: ledger')) 'CLI Postflight hid the missing ledger'
        # -Mode Cleanup admits the manifest's directory first (T2-1, batch 73), before any other check: this one is not the
        # run's private folder. It prints how far it got: the plan's phase, run and hash.
        $cliPlan = New-VLiteS8Plan $manifest $scratch
        $cliCleanup = "`ncleanup=" + (ConvertTo-VLiteS8Canonical ([ordered]@{ phase = 'run'; runId = $cliPlan.runId; planSha256 = $cliPlan.planSha256 }))
        $cliLines = @(& $hostExecutable -NoProfile -ExecutionPolicy Bypass -File $entryPoint -Mode Cleanup -Manifest $manifestPath -ProcessesStopped -HandlesClosed)
        Assert ($LASTEXITCODE -eq 1 -and ($cliLines -join "`n") -ceq ("S8_REFUSED`nqualification=INCOMPLETE`nazureCalls=0`nreasons=" +
            (ConvertTo-Json -InputObject @($script:VLiteS8CleanupFolderRefusal) -Compress) + $cliCleanup)) "CLI Cleanup took a folder that is not the run's private folder: $($cliLines -join ' / ')"
        # From the run's private folder it reaches S3's core, which refuses first on the operator's observations, before any
        # Azure call.
        $cliRun = Copy-RunFolderInputs $manifest $scratch 'cli-runs'
        $cliRunManifest = Join-Path $cliRun 'cli-manifest.json'
        [IO.File]::WriteAllText($cliRunManifest, (ConvertTo-Json -InputObject $manifest -Depth 50), $utf8)
        $cliRunPlan = New-VLiteS8Plan $manifest $cliRun
        $cliCleanup = "`ncleanup=" + (ConvertTo-VLiteS8Canonical ([ordered]@{ phase = 'run'; runId = $cliRunPlan.runId; planSha256 = $cliRunPlan.planSha256 }))
        $cliLines = @(& $hostExecutable -NoProfile -ExecutionPolicy Bypass -File $entryPoint -Mode Cleanup -Manifest $cliRunManifest)
        Assert ($LASTEXITCODE -eq 1 -and ($cliLines -join "`n") -ceq ("S8_REFUSED`nqualification=INCOMPLETE`nazureCalls=0`nreasons=" +
            (ConvertTo-Json -InputObject @('s8_cleanup_refused: attestation (processesStopped, handlesClosed: each is given only once it is checked)') -Compress) +
            $cliCleanup)) "CLI Cleanup refused otherwise: $($cliLines -join ' / ')"
        # With both observations, it refuses next on the missing ledger, still before any Azure call.
        $cliLines = @(& $hostExecutable -NoProfile -ExecutionPolicy Bypass -File $entryPoint -Mode Cleanup -Manifest $cliRunManifest -ProcessesStopped -HandlesClosed)
        Assert ($LASTEXITCODE -eq 1 -and ($cliLines[0..2] -join "`n") -ceq "S8_REFUSED`nqualification=INCOMPLETE`nazureCalls=0" -and
            ($cliLines -join "`n").Contains('missing required input: ledger')) "CLI Cleanup without a ledger: $($cliLines -join ' / ')"
        # Batch 74: from the run's private folder, with the attestation, CLI Run goes through its folder checks to the ledger
        # (R2), which must be a new file directly in that folder; one outside it refuses before the inputs, which read the
        # real checkout, and exits 1.
        $cliLines = @(& $hostExecutable -NoProfile -ExecutionPolicy Bypass -File $entryPoint -Mode Run -Manifest $cliRunManifest -AttestExclusiveResourceGroup `
                -Ledger (Join-Path $scratch 'cli-run-ledger.jsonl'))
        Assert ($LASTEXITCODE -eq 1 -and ($cliLines -join "`n") -ceq ("S8_REFUSED`nqualification=INCOMPLETE`nazureCalls=0`nreasons=" +
            (ConvertTo-Json -InputObject @($script:VLiteS8RunLedgerFolderRefusal) -Compress) + "`nexclusiveResourceGroup=true") -and
            -not (Test-Path -LiteralPath (Join-Path $scratch 'cli-run-ledger.jsonl'))) "CLI Run from the run's folder refused otherwise: $($cliLines -join ' / ')"
    } finally { $env:AZURE_CONFIG_DIR = $savedAzureConfig }
    $bad = Copy-Doc $manifest; $bad.Remove('candidateSha')
    $refusal = Invoke-VLiteS8Qualification ValidateInputs $bad $scratch $local $deny
    $lines = @(Format-VLiteS8Result $refusal)
    Assert (($lines[0..2] -join "`n") -ceq "S8_REFUSED`nqualification=INCOMPLETE`nazureCalls=0") 'Wrong refusal format'
    Assert ($lines[3] -match '^reasons=\[.*candidateSha.*\]$') 'No explicit refusal reason'

    $script:Inventory = @{ complete = $true; resources = $originals
        groups = @(@{ id = $managed; name = $managedName; tags = @{} }, @{ id = $rg; name = 'vlite-ha-test-20261126'; tags = @{} })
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
    $w0 = $appId.w0
    Refuses { Invoke-VLiteS8Transport Transport $transport @{ action = 'DeleteExact'; id = $originals[0].id } } 'ledger|owned'
    Refuses { Invoke-VLiteS8Transport Transport $transport @{ action = 'DeleteGroup'; id = $rg } } 'broad|unsupported'
    $baseline = Read-VLiteS8Baseline $plan $transport
    Assert ($baseline.resources.Count -eq 7) 'Baseline not retained'
    $cleanInventory = Copy-Doc $script:Inventory
    foreach ($mutation in @(
        { $script:Inventory.resources = @($script:Inventory.resources[0..5]) },
        { $script:Inventory.resources += @{ id = "$provider/Microsoft.App/jobs/foreign"; type = 'Microsoft.App/jobs'; name = 'foreign'; tags = @{} } },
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
    # Decision 20(e): only grants at or under the group are in scope; an inherited grant in the
    # inventory means the transport broke that contract.
    foreach ($scope in @("/subscriptions/$subscription", '/', '/providers/Microsoft.Management/managementGroups/mg-fake')) {
        $script:Inventory = Copy-Doc $cleanInventory
        $script:Inventory.assignments = @(@{ scope = $scope
            id = "$($scope.TrimEnd('/'))/providers/Microsoft.Authorization/roleAssignments/$(New-VLiteS8Guid $scope)" })
        Refuses { Read-VLiteS8Baseline $plan $transport } 'inventory grant outside the group \(decision 20e'
    }
    # One canonical spelling on both editions, so hashes and ledger lines never depend on the shell.
    Assert ((ConvertTo-VLiteS8Canonical @{ b = "x<y>'&z"; a = $null; c = @($null, 1, $true); d = "q`"b\s`n`t"; "k<`n" = 1 }) -ceq
        '{"a":null,"b":"x<y>''&z","c":[null,1,true],"d":"q\"b\\s\u000a\u0009","k<\u000a":1}') 'Canonical JSON differs from the edition-independent form'
    Assert ((ConvertFrom-VLiteS8Json (ConvertTo-VLiteS8Canonical @{ d = "q`"b\s`n`t<&$([char]0x2028)" })).d -ceq
        "q`"b\s`n`t<&$([char]0x2028)") 'Canonical JSON does not round-trip'
    Assert ((ConvertTo-VLiteS8Canonical $null) -ceq 'null') 'Canonical null is not null'
    $script:Inventory = Copy-Doc $cleanInventory
    $ledger = [Collections.Generic.List[object]]::new()
    $journal = Join-Path $scratch 'ledger.jsonl'
    $persist = New-VLiteS8LedgerWriter $journal
    Refuses { Add-VLiteS8LedgerIntent $plan $ledger $w0 'unflushed' ('f' * 64) $transport } 'flush|persist'
    Assert ($ledger.Count -eq 0) 'Unflushed intent entered ledger'
    $intent = Add-VLiteS8LedgerIntent $plan $ledger $w0 'op-1' ('f' * 64) $transport $persist
    Assert ($intent.result -ceq 'Planned' -and $ledger.Count -eq 1) 'Intent not recorded'
    Assert ((Get-Content -LiteralPath $journal).Length -gt 0) 'Intent not persisted'
    $fields = [string[]]@($intent.Keys)
    [Array]::Sort($fields, [StringComparer]::Ordinal)
    $schemaFields = [string[]]@($script:VLiteS8LedgerFields)
    [Array]::Sort($schemaFields, [StringComparer]::Ordinal)
    Assert (($fields -join ',') -ceq ($schemaFields -join ',')) 'Ledger intent fields and the ledger record schema diverged'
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
    $script:Inventory.resources += @{ id = "$provider/Microsoft.App/jobs/foreign"; type = 'Microsoft.App/jobs'; name = 'foreign'; tags = @{} }
    Refuses { Remove-VLiteS8Run $plan $ledger $baseline $transport $cleanup $persist } 'foreign'
    $script:Inventory = Copy-Doc $cleanInventory
    $script:Inventory.safety.environment = 'changed'
    $beforeDeletes = @($script:Calls | Where-Object { $_.action -ceq 'DeleteExact' }).Count
    Refuses { Remove-VLiteS8Run $plan $ledger $baseline $transport $cleanup $persist } 'safety|projection'
    Assert (@($script:Calls | Where-Object { $_.action -ceq 'DeleteExact' }).Count -eq $beforeDeletes) 'Deleted through baseline drift'
    $script:Inventory = Copy-Doc $cleanInventory
    $script:Inventory.groups += @{ id = "$managed-foreign"; name = "$managedName-foreign"; tags = @{} }
    Refuses { Remove-VLiteS8Run $plan $ledger $baseline $transport $cleanup $persist } 'managed|group'
    $script:Inventory = Copy-Doc $cleanInventory
    $script:DeleteFails = $true
    Refuses { Remove-VLiteS8Run $plan $ledger $baseline $transport $cleanup $persist } 'delete failed'
    Assert ($intent.cleanupState -ceq 'Unknown') 'Failed delete was not retained pending'
    Refuses { Remove-VLiteS8Run $plan $ledger $baseline $transport $cleanup $persist } 'delete failed'
    # A present, still-owned incarnation can be retried; the injected failure still refuses.
    $intent.cleanupState = 'NotStarted'
    $script:DeleteFails = $false
    $script:Remote[$intent.resourceId].id = $originals[0].id
    Refuses { Remove-VLiteS8Run $plan $ledger $baseline $transport $cleanup $persist } 'foreign|identity'
    $script:Remote[$intent.resourceId].id = $intent.resourceId
    Remove-VLiteS8Run $plan $ledger $baseline $transport $cleanup $persist
    Assert ($intent.result -ceq 'Absent') 'Deletion not read-verified'
    $counts = Test-VLiteS8Postflight $plan $baseline $ledger $transport
    Assert ((ConvertTo-VLiteS8Canonical $counts) -ceq '{"managedGroups":1,"resources":7,"roleAssignments":0,"tagged":0}') 'Postflight did not report 7/0/1/0'
    $unledgered = $w0 + '-unledgered'
    $plan.resources += @{ id = $unledgered; type = 'Microsoft.App/containerApps'; name = 'unledgered'; parentId = $rg }
    $script:Remote[$unledgered] = @{ status = 'Present'; id = $unledgered; settled = $true }
    Refuses { Test-VLiteS8Postflight $plan $baseline $ledger $transport } 'absent|unledgered'
    $plan.resources = @($plan.resources | Where-Object { $_.id -cne $unledgered }); $script:Remote.Remove($unledgered)
    $script:Inventory.safety.environment = 'changed'
    Refuses { Test-VLiteS8Postflight $plan $baseline $ledger $transport } 'safety|projection'
    $script:Inventory = Copy-Doc $cleanInventory
    $script:Inventory.resources += @{ id = "$provider/Microsoft.App/jobs/foreign"; type = 'Microsoft.App/jobs'; name = 'foreign'; tags = @{} }
    Refuses { Test-VLiteS8Postflight $plan $baseline $ledger $transport } 'original|baseline'
    # Planned resources are checked even with an empty ledger (a crash before the first intent).
    $script:Inventory = Copy-Doc $cleanInventory
    $emptyLedger = [Collections.Generic.List[object]]::new()
    $script:Remote[$appId.gw] = @{ status = 'Present'; id = $appId.gw; settled = $true }
    Refuses { Test-VLiteS8Postflight $plan $baseline $emptyLedger $transport } 'planned/unledgered resource or assignment not absent'
    $script:Remote.Remove($appId.gw)
    Assert ((Test-VLiteS8Postflight $plan $baseline $emptyLedger $transport).resources -eq 7) 'Clean postflight with an empty ledger refused'
    foreach ($call in $script:Calls) {
        Assert ($call.action -cin @('Inventory', 'GetExact', 'DeleteExact')) 'Broad operation dispatched'
        if ($call.action -ceq 'DeleteExact') { Assert ($call.id -ceq $w0) 'Broad or foreign delete' }
    }
    $dependentPlan = New-VLiteS8Plan $manifest $scratch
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
    $containerId = $containerIds['s8-data']
    foreach ($id in $accountId, $containerId) {
        $parentIntent = Add-VLiteS8LedgerIntent $dependentPlan $dependentLedger $id ("dependent-" + $dependentLedger.Count) $hash $dependentTransport $persist
        $script:Remote[$id] = @{ status = 'Present'; id = $id; settled = $true
            operationId = $parentIntent.operationId; planSha256 = $dependentPlan.planSha256
            bodySha256 = $hash; tags = Copy-Doc $parentIntent.tagsExpected }
        $null = Resolve-VLiteS8Operation $dependentPlan $parentIntent $dependentTransport $persist
    }
    $grantId = @($dependentPlan.grants | Where-Object { $_.scope -ceq $containerId })[0].id
    $script:Remote[$grantId] = @{ status = 'Present'; id = $grantId; settled = $true }
    Refuses {
        Remove-VLiteS8Run $dependentPlan $dependentLedger $baseline $dependentTransport $dependentCleanup $persist
    } 'cleanup dependent not confirmed absent; parent retained'
    Assert (@($script:DependentCalls | Where-Object { $_.action -ceq 'GetExact' -and $_.id -ceq $grantId }).Count -gt 0) 'Cleanup did not observe the present dependent grant'
    Assert (@($script:DependentCalls | Where-Object { $_.action -ceq 'DeleteExact' -and $_.id -ceq $containerId }).Count -eq 0) 'Deleted parent container while dependent grant remained present'

    # Postflight mode: read-only over the ARM transport (the fake ARM here), after the input
    # window, with the ledger bound to the plan and the baseline phase 1 captured, which the
    # image receipt binds by hash (slice E).
    $postPlan = New-VLiteS8Plan $manifest $scratch
    $fakeArm = New-VLiteS8FakeArm
    $postOwned = @(foreach ($entry in @($postPlan.resources) + @($postPlan.grants)) { $entry.id })
    $armTransport = New-VLiteS8ArmTransport -Send $fakeArm.Send -OwnedIds $postOwned -RunTokens @($runId) `
        -Sleep { param($Seconds) } -PollSeconds 1 -DeadlineSeconds 5
    $postBaseline = Join-Path $scratch 'post-baseline.json'
    $postBaselineSha = Save-VLiteS8Baseline $postBaseline $phase1Plan (Read-VLiteS8Baseline $phase1Plan $armTransport)
    $bound = Copy-Doc $manifest
    Set-Receipt $bound { param($r) $r.baselineSha256 = $postBaselineSha }
    $postPlan = New-VLiteS8Plan $bound $scratch
    $postLedger = Join-Path $scratch 'post-ledger.jsonl'
    [IO.File]::WriteAllText($postLedger, '', $utf8)
    $clean = Invoke-VLiteS8Qualification Postflight $bound $scratch $local $armTransport -LedgerPath $postLedger -BaselinePath $postBaseline
    Assert ($clean.status -ceq 'S8_POSTFLIGHT_CLEAN') "Clean postflight refused: $($clean.reasons -join '; ')"
    Assert ($clean.azureCalls -eq $postOwned.Count + 1) "Postflight should read one inventory and GET each planned ID once, made $($clean.azureCalls) calls"
    $postLines = @(Format-VLiteS8Result $clean)
    Assert (($postLines -join "`n") -ceq ("S8_POSTFLIGHT_CLEAN`nqualification=INCOMPLETE`nazureCalls=$($clean.azureCalls)`nreasons=[]`n" +
        'postflight={"managedGroups":1,"resources":7,"roleAssignments":0,"tagged":0}')) "Postflight output wrong: $($postLines -join ' | ')"
    $old = Copy-Doc $bound
    $old.createdAt = [DateTimeOffset]::UtcNow.AddDays(-2).ToString('o')
    Assert (-not (Test-VLiteS8Inputs $old $scratch $local).Valid) 'A two-day-old manifest passed input validation'
    $oldPlan = New-VLiteS8Plan $old $scratch
    $late = Invoke-VLiteS8Qualification Postflight $old $scratch $local $armTransport -LedgerPath $postLedger -BaselinePath $postBaseline
    Assert ($late.status -ceq 'S8_POSTFLIGHT_CLEAN') "Postflight applied the input window: $($late.reasons -join '; ')"
    # Phase 2 never admits a baseline of its own, an edited one or another phase 1's.
    $ownBaseline = Join-Path $scratch 'post-baseline-own.json'
    $null = Save-VLiteS8Baseline $ownBaseline $oldPlan (Read-VLiteS8Baseline $oldPlan $armTransport)
    $editedBaseline = Join-Path $scratch 'post-baseline-edited.json'
    [IO.File]::WriteAllText($editedBaseline, [IO.File]::ReadAllText($postBaseline).Replace('"capturedAtUtc":"', '"capturedAtUtc":"1'), $utf8)
    $otherInputs = Copy-Doc $imageInputs
    $otherInputs.createdAt = [DateTimeOffset]::UtcNow.AddSeconds(-1).ToString('o')
    $otherPhase1 = New-VLiteS8ImagePlan $otherInputs
    $otherBaseline = Join-Path $scratch 'post-baseline-other.json'
    $null = Save-VLiteS8Baseline $otherBaseline $otherPhase1 (Read-VLiteS8Baseline $otherPhase1 $armTransport)
    $otherBound = Copy-Doc $bound
    Set-Receipt $otherBound { param($r) $r.baselineSha256 = (Get-VLiteS8Sha256 ([IO.File]::ReadAllBytes($otherBaseline))) }
    $foreignInputs = Copy-Doc $imageInputs
    $foreignInputs.runId = 'aaaaaaaaaaaa'
    $foreignPhase1 = New-VLiteS8ImagePlan $foreignInputs
    $foreignBaseline = Join-Path $scratch 'post-baseline-foreign.json'
    $null = Save-VLiteS8Baseline $foreignBaseline $foreignPhase1 (Read-VLiteS8Baseline $foreignPhase1 $armTransport)
    foreach ($case in @(
        @($bound, @{ BaselinePath = $postBaseline }, 'missing required input: ledger'),
        @($bound, @{ LedgerPath = $postLedger }, 'missing required input: baseline'),
        @($bound, @{ LedgerPath = $postLedger; BaselinePath = $ownBaseline }, 'baseline file is not the phase-1 baseline the image receipt binds'),
        @($bound, @{ LedgerPath = $postLedger; BaselinePath = $editedBaseline }, 'baseline file is not the phase-1 baseline the image receipt binds'),
        @($bound, @{ LedgerPath = $postLedger; BaselinePath = $otherBaseline }, 'baseline file is not the phase-1 baseline the image receipt binds'),
        @($otherBound, @{ LedgerPath = $postLedger; BaselinePath = $otherBaseline }, 'baseline file is not the phase-1 baseline the image receipt binds'),
        @($bound, @{ LedgerPath = $postLedger; BaselinePath = $foreignBaseline }, 'baseline file is bound to another plan'),
        @($bound, @{ LedgerPath = (Join-Path $scratch 'absent.jsonl'); BaselinePath = $postBaseline }, 'missing ledger file')
    )) {
        $parameters = $case[1]
        $refused = Invoke-VLiteS8Qualification Postflight $case[0] $scratch $local $armTransport @parameters
        Assert ($refused.status -ceq 'S8_REFUSED' -and ($refused.reasons -join '; ') -match $case[2] -and $refused.azureCalls -eq 0) "Postflight did not refuse before Azure: $($case[2])"
    }
    # The phase-1 plan itself reads its own baseline (cleanup after a failed phase 1).
    Assert ((ConvertTo-VLiteS8Canonical (Read-VLiteS8BaselineFile $postBaseline $phase1Plan)) -ceq
        (ConvertTo-VLiteS8Canonical (Read-VLiteS8Baseline $phase1Plan $armTransport))) 'The phase-1 plan does not read its own baseline'
    Refuses { Read-VLiteS8BaselineFile $otherBaseline $phase1Plan } 'baseline file is bound to another plan'
    $pendingLedger = Join-Path $scratch 'post-pending.jsonl'
    $pendingIntents = [Collections.Generic.List[object]]::new()
    $null = Add-VLiteS8LedgerIntent $postPlan $pendingIntents $appId.w0 'post-op-1' ('f' * 64) $armTransport (New-VLiteS8LedgerWriter $pendingLedger)
    $pending = Invoke-VLiteS8Qualification Postflight $bound $scratch $local $armTransport -LedgerPath $pendingLedger -BaselinePath $postBaseline
    Assert ($pending.status -ceq 'S8_REFUSED' -and ($pending.reasons -join '; ') -match 'cleanup ledger not confirmed absent') 'An unresolved ledger passed postflight'
    Add-VLiteS8FakeArmItem $fakeArm $appId.gw 'Microsoft.App/containerApps' @{ name = "vha-s8-$runId-gw"; location = 'westus2'; tags = @{}; properties = @{} }
    $leftover = Invoke-VLiteS8Qualification Postflight $bound $scratch $local $armTransport -LedgerPath $postLedger -BaselinePath $postBaseline
    Assert ($leftover.status -ceq 'S8_REFUSED' -and ($leftover.reasons -join '; ') -match 'not absent' -and $leftover.azureCalls -gt 0) 'A leftover run app passed postflight'
    Assert (@($fakeArm.Requests | Where-Object { $_.method -cne 'GET' }).Count -eq 0) 'Postflight wrote to ARM'

    # Batch 74 (s8-inputs version 9): Run requires ciEvidence, by its exact name, right after the producer policy approval
    # (R3, RunMode's $script:VLiteS8RunCiEvidenceRefusal, which QDW's name for it equals), and names its absence as it
    # names a missing approval; the other modes admit a manifest with or without it. planSha256 hashes the canonical
    # inputs, so it binds ciEvidence and the capture's hash, and every plan derivation (Plan, the rehearsal's,
    # Postflight's and Cleanup's) re-hashes the capture.
    $v9.Clear()
    $withoutCi = Copy-FreshManifest $manifest
    $withCi = Copy-Doc $withoutCi
    $withCi['ciEvidence'] = New-CiEvidence
    $script:Calls.Clear()
    Expect-V9 ([string]::Equals([string]$script:VLiteS8NoCiEvidence, 's8_run_refused: ciEvidence is required for Run', [StringComparison]::Ordinal) -and
        [string]::Equals([string]$script:VLiteS8NoCiEvidence, [string]$script:VLiteS8RunCiEvidenceRefusal, [StringComparison]::Ordinal)) `
        'Run''s ciEvidence reason is not "s8_run_refused: ciEvidence is required for Run", as RunMode names it'
    $runWithout = Copy-Doc $runReady
    $runWithout.Remove('ciEvidence')
    $runWithout = Invoke-TestRun $runWithout
    Expect-V9 ((@($runWithout.reasons) -join '|') -ceq $script:VLiteS8NoCiEvidence) "Run without ciEvidence does not name it: $($runWithout.reasons -join '; ')"
    $runWith = Invoke-TestRun $runReady
    Expect-V9 ((@($runWith.reasons) -join '|') -ceq $w1bListing) "Run with ciEvidence did not go on to W1b's listing (R4): $($runWith.reasons -join '; ')"
    # Present is by its exact name: a member in another case, or named with U+00AD, is not ciEvidence. The inputs refuse it
    # first, as an unknown member (R3), so Run never names ciEvidence missing for it.
    foreach ($name in 'CIEvidence', "ciEvidence$soft") {
        $named = Copy-Doc $runReady
        $named.Remove('ciEvidence')
        $named[$name] = New-CiEvidence
        $runNamed = Invoke-TestRun $named
        Expect-V9 ((@($runNamed.reasons) -join '|') -ceq "unknown input field: s8-inputs.$name") `
            "Run took $(Format-V9Value $name) for ciEvidence: $(Format-V9Value ($runNamed.reasons -join '; '))"
    }
    # A ciEvidence that is present but refused is refused for its own reason, not named missing.
    $badCi = Copy-Doc $runReady
    $badCi['ciEvidence']['capture']['sha256'] = ('e' * 64)
    $runBad = Invoke-TestRun $badCi
    Expect-V9 ((@($runBad.reasons) -join '|') -ceq 'ciEvidence.capture hash mismatch') "Run with a refused ciEvidence: $($runBad.reasons -join '; ')"
    foreach ($mode in 'ValidateInputs', 'Plan') {
        foreach ($pair in @(@('with', $withCi), @('without', $withoutCi))) {
            $r = Invoke-VLiteS8Qualification $mode $pair[1] $scratch $local $deny
            Expect-V9 ($r.status -ceq $(if ($mode -ceq 'Plan') { 'S8_PLAN' } else { 'S8_INPUTS_VALID' }) -and $r.azureCalls -eq 0) `
                "$mode refused a manifest $($pair[0]) ciEvidence: $($r.reasons -join '; ')"
        }
    }
    Expect-V9 ($script:Calls.Count -eq 0) 'The ciEvidence cases called transport'
    $planWith = New-VLiteS8Plan $withCi $scratch
    $planWithout = New-VLiteS8Plan $withoutCi $scratch
    $otherCapture = Write-Record (New-Name 'capture-other') '{"capture":"another attempt"}'
    $otherCi = Copy-Doc $withCi
    $otherCi['ciEvidence']['capture'] = $otherCapture
    $otherAttempt = Copy-Doc $withCi
    $otherAttempt['ciEvidence']['attempt'] = 2
    Expect-V9 ($planWith.planSha256 -ceq (Get-VLiteS8Sha256 $utf8.GetBytes((ConvertTo-VLiteS8Canonical $withCi))) -and
        $planWith.planSha256 -cne $planWithout.planSha256 -and $planWith.planSha256 -cne (New-VLiteS8Plan $otherCi $scratch).planSha256 -and
        $planWith.planSha256 -cne (New-VLiteS8Plan $otherAttempt $scratch).planSha256) 'planSha256 does not bind ciEvidence and its capture''s hash'
    # The rehearsal validates and plans through its default seams.
    $rehearsalSeams = Get-VLiteS8RehearsalSeams @{}
    $rehearsalValid = & $rehearsalSeams['Validate'] $withCi $scratch $local
    Expect-V9 ($rehearsalValid.Valid -and (& $rehearsalSeams['Plan'] $withCi $scratch).planSha256 -ceq $planWith.planSha256) `
        "The rehearsal's seams did not admit ciEvidence: $($rehearsalValid.Reasons -join '; ')"
    # Postflight and Cleanup plan the bound manifest with or without ciEvidence, and re-hash the capture before any Azure call.
    $v9Arm = New-VLiteS8FakeArm
    $v9Transport = New-VLiteS8ArmTransport -Send $v9Arm.Send -OwnedIds $postOwned -RunTokens @($runId) -Sleep { param($Seconds) } -PollSeconds 1 -DeadlineSeconds 5
    $boundWith = Copy-Doc $bound
    $boundWith['ciEvidence'] = New-CiEvidence
    foreach ($pair in @(@('without', $bound), @('with', $boundWith))) {
        $post = Invoke-VLiteS8Qualification Postflight $pair[1] $scratch $local $v9Transport -LedgerPath $postLedger -BaselinePath $postBaseline
        Expect-V9 ($post.status -ceq 'S8_POSTFLIGHT_CLEAN') "Postflight $($pair[0]) ciEvidence: $($post.reasons -join '; ')"
        Expect-V9 ((Get-VLiteS8CleanupPlan $pair[1] $scratch).planSha256 -ceq (New-VLiteS8Plan $pair[1] $scratch).planSha256) "Cleanup did not plan the manifest $($pair[0]) ciEvidence"
    }
    $laterCapture = Write-Record (New-Name 'capture-later') '{"capture":"as planned"}'
    $boundLater = Copy-Doc $boundWith
    $boundLater['ciEvidence']['capture'] = $laterCapture
    $v9Arm.Requests.Clear()
    [IO.File]::WriteAllText((Join-Path $scratch $laterCapture.path), '{"capture":"after the plan"}', $utf8)
    $postLater = Invoke-VLiteS8Qualification Postflight $boundLater $scratch $local $v9Transport -LedgerPath $postLedger -BaselinePath $postBaseline
    Expect-V9 ($postLater.status -ceq 'S8_REFUSED' -and ($postLater.reasons -join '; ') -ceq 'ciEvidence.capture hash mismatch' -and $postLater.azureCalls -eq 0 -and
        $v9Arm.Requests.Count -eq 0) "Postflight did not re-hash the capture before any Azure call: $($postLater.reasons -join '; ')"
    $cleanupLater = ''
    try { $null = Get-VLiteS8CleanupPlan $boundLater $scratch } catch { $cleanupLater = $_.Exception.Message }
    Expect-V9 ($cleanupLater -ceq 'ciEvidence.capture hash mismatch') "Cleanup did not re-hash the capture: $cleanupLater"
    Assert ($v9.Count -eq 0) "v9 modes: $($v9 -join '; ')"

    # Batch 74: Plan's composition (S3's Get-VLiteS8RunCompositionCommands), over the real plan: what Run's composition
    # sends after phase 2 that no list above holds, under the campaign's scope (-Campaign admits d9's four reads). Its live
    # collections read the foundation's C4 scans, which that scope admits only with the producer policy approval, the one
    # Run requires (R3): a plan with it lists the composition, one without it none, as before. A composition that reaches
    # beyond the scope makes Plan refuse.
    $c74Ready = Copy-FreshManifest $runReady
    $c74Plan = Invoke-VLiteS8Qualification Plan $c74Ready $scratch $local $deny
    $c74Composition = @($c74Plan.composition)
    # The generator returns its list as one object: taken directly, not through @(), which would wrap it.
    Assert ($c74Plan.status -ceq 'S8_PLAN' -and $c74Composition.Count -gt 0 -and
        (ConvertTo-VLiteS8Canonical $c74Composition) -ceq (ConvertTo-VLiteS8Canonical (Get-VLiteS8RunCompositionCommands $c74Plan.plan))) `
        "Batch 74: Plan's composition is not Run's composition commands: $($c74Plan.reasons -join '; ')"
    Assert-VLiteS8CommandScope $c74Plan.plan $c74Composition -Campaign
    $c74Printed = @(Format-VLiteS8Result $c74Plan)
    Assert ($c74Printed.Count -eq 10 -and $c74Printed[9] -ceq ('composition=' + (ConvertTo-VLiteS8Canonical $c74Composition))) "Batch 74: Plan prints its composition otherwise: $($c74Printed.Count) lines"
    $c74Without = Invoke-VLiteS8Qualification Plan $withCi $scratch $local $deny
    Assert ($c74Without.status -ceq 'S8_PLAN' -and -not $c74Without.Contains('composition') -and @(Format-VLiteS8Result $c74Without).Count -eq 9 -and
        @(@(Format-VLiteS8Result $c74Without) | Where-Object { $_.StartsWith('composition=', [StringComparison]::Ordinal) }).Count -eq 0) `
        "Batch 74: Plan without the approval lists a composition, or refused: $($c74Without.reasons -join '; ')"
    & {
        $real = ${function:Get-VLiteS8RunCompositionCommands}
        $beyond = Copy-Doc ($c74Composition | Where-Object { $_.Contains('url') -and $_.url.StartsWith("$script:VLiteS8LogHost/", [StringComparison]::Ordinal) } | Select-Object -First 1)
        $beyond.url = $beyond.url.Replace('query=', 'query=widened%20')
        function Get-VLiteS8RunCompositionCommands($Plan) { $list = & $real $Plan; return ,([object[]]@($list) + @($beyond)) }
        $widened = Invoke-VLiteS8Qualification Plan $c74Ready $scratch $local $deny
        Assert ($beyond.url.Contains('query=widened%20') -and $widened.status -ceq 'S8_REFUSED' -and $widened.azureCalls -eq 0 -and
            ($widened.reasons -join '; ') -cmatch 'queries beyond') "Batch 74: Plan took a composition beyond the campaign's scope: $($widened.reasons -join '; ')"
    }

    # Batch 74 (the coordinator's rulings Q2 and Q3; dd009-s8-run-composition.md section 2.3): -Mode Capture. It admits
    # s8-capture-inputs version 1 and the clean checkout at its candidate, the run's private folder, then the go for Run at
    # the candidate and W1b there, all before any GitHub request; then S3's core (Invoke-VLiteS8GitHubCaptureRun) runs W3
    # and W2 over a recorder of the sender with dry publishers, and writes create-only: a refusal writes nothing. It never
    # calls Azure. The GitHub fixture is S3's replay suite's (from s8-d9-prerequisites.test.ps1): P3c's golden run and job
    # (d9_readers/s7_vectors.json) as attempt 2 of run 123 with the four W1b jobs, a draft W1b of fixture jobs, and a
    # resolver.
    $cap = [Collections.Generic.List[string]]::new()
    function Expect-Capture([bool]$Value, [string]$Label) { $script:Checks++; if (-not $Value) { $cap.Add($Label) } }
    $cpGolden = (ConvertFrom-VLiteS8Json ([IO.File]::ReadAllText((Join-Path $script:VLiteS8Repo 'src/server/tenant_provisioning/d9_readers/s7_vectors.json')))).w2
    $cpHead = 'b' * 40
    $cpPrefix = '2026-12-04T12:34:56.1234567Z '
    $cpJobNames = [ordered]@{ 's2-c' = 'ha-s2-c'; 's3-b2' = 'ha-s3-b2'; 'cr-s4-1' = 'ha-cr-s4-1'; 's7' = 'ha-azurite' }
    $cpJobIds = @{ 'ha-s2-c' = 461; 'ha-s3-b2' = 462; 'ha-cr-s4-1' = 463; 'ha-azurite' = 456 }
    $cpProtocols = [ordered]@{ 's2-c' = 'vlite.s2-c/1'; 's3-b2' = 'vlite.s3-b2/1'; 'cr-s4-1' = 'vlite.cr-s4-1/1' }
    $cpCases = @{ 's2-c' = @(@('lib', 'capacity::a_one'), @('server_writer_authority_cli', 'b_cli')); 's3-b2' = @(, @('lib', 'backup::c_three'))
        'cr-s4-1' = @(, @('lib', 'reader::d_four')); 's7' = @(, @('ha_target', 'alpha::one')) }
    $cpResiduals = [ordered]@{ 's2-c' = @('Fresh capacity', 'Seed preflight', 'F11', 'F3', 'RS7-F01-partial'); 's3-b2' = @('RS7-B06-spool', 'D6')
        'cr-s4-1' = @('ReaderEnrollment', "K3's production adapters", 'K4/K5/K6', 'K2-M9', 'Production reader evidence') }
    $cpPolicy = [Text.Encoding]::ASCII.GetBytes((ConvertTo-VLiteS8C4Canonical ([ordered]@{
        capabilities = @(foreach ($kind in $cpProtocols.Keys) {
            [ordered]@{ job_name = $cpJobNames[$kind]; kind = $kind; protocol = $cpProtocols[$kind]
                residuals = @(foreach ($name in $cpResiduals[$kind]) { "${name}: a fixture residual." })
                required_cases = @(foreach ($pair in $cpCases[$kind]) { [ordered]@{ case = $pair[1]; target = $pair[0] } }) } })
        repository = 'mahpate/Vlite'
        s7 = [ordered]@{ job_name = 'ha-azurite'; required_cases = @([ordered]@{ case = 'alpha::one'; target = 'ha_target' }); workflow_path = '.github/workflows/ci.yml' }
        schema = 'vlite.s8-acceptor-policy/1'; status = 'draft' })))
    function New-CpLog([object[]]$Pairs, [string]$Digit) {
        $targets = [Collections.Generic.List[string]]::new()
        foreach ($pair in $Pairs) { if (-not $targets.Contains($pair[0])) { $targets.Add($pair[0]) } }
        $text = [Text.StringBuilder]::new()
        foreach ($target in $targets) {
            $cases = @(foreach ($pair in $Pairs) { if ([string]::Equals($pair[0], $target, [StringComparison]::Ordinal)) { $pair[1] } })
            $group = $target
            if ([string]::Equals($target, 'lib', [StringComparison]::Ordinal)) { $group = "lib ($($cases.Count) named tests)" }
            $null = $text.Append("${cpPrefix}##[group]$group`n")
            foreach ($case in $cases) { $null = $text.Append("${cpPrefix}test $case ... ok`n") }
            $null = $text.Append("${cpPrefix}test result: ok. $($cases.Count) passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.1s`n")
            $null = $text.Append("${cpPrefix}tested-executable $target sha256=$($Digit * 64)`n${cpPrefix}##[endgroup]`n")
        }
        return $text.ToString()
    }
    $cpOrder = [Collections.Generic.List[string]]::new()
    function New-CpGitHub([switch]$NoRun) {
        # Attempt 2 of run 123: its job list holds the four W1b jobs, each with its object, log redirect and log. NoRun
        # answers the run's own read 404, which W3 refuses. Each request joins the cases' one order of events.
        $state = @{ Run = $utf8.GetBytes($cpGolden.run); Calls = [Collections.Generic.List[string]]::new(); Jobs = @{}; Logs = @{}
            NoRun = [bool]$NoRun; Order = $cpOrder }
        $digit = 1
        foreach ($kind in $cpJobNames.Keys) {
            $name = $cpJobNames[$kind]
            $id = [string]$cpJobIds[$name]
            $state.Jobs[$id] = $utf8.GetBytes($cpGolden.job.Replace('"id":456', "`"id`":$id").Replace('"ha-azurite"', "`"$name`""))
            $state.Logs[$id] = $utf8.GetBytes((New-CpLog $cpCases[$kind] ([string]$digit)))
            $digit++
        }
        $state.Send = {
            param([string]$Url, [long]$MaxBytes, [string]$Step, [bool]$Anonymous = $false)
            $state.Calls.Add("$Step $Url $Anonymous")
            $state.Order.Add("send $Step")
            $runRoot = 'https://api.github.com/repos/mahpate/Vlite/actions/runs/123/attempts/2'
            $json = @{ 'Content-Type' = [string[]]@('application/json; charset=utf-8') }
            $jobUrl = [regex]::Match($Url, '\Ahttps://api\.github\.com/repos/mahpate/Vlite/actions/jobs/([0-9]+)(/logs)?\z')
            if ([string]::Equals($Step, 'jobs', [StringComparison]::Ordinal) -and [string]::Equals($Url, "$runRoot/jobs?per_page=100&page=1", [StringComparison]::Ordinal)) {
                $body = '{"total_count":5,"jobs":[{"id":455,"name":"lint"},{"id":456,"name":"ha-azurite"},{"id":461,"name":"ha-s2-c"},{"id":462,"name":"ha-s3-b2"},{"id":463,"name":"ha-cr-s4-1"}]}'
                return @{ StatusCode = 200; Body = $utf8.GetBytes($body); Headers = $json }
            }
            if ([string]::Equals($Step, 'run', [StringComparison]::Ordinal) -and [string]::Equals($Url, $runRoot, [StringComparison]::Ordinal) -and -not $state.NoRun) {
                return @{ StatusCode = 200; Body = [byte[]]$state.Run.Clone(); Headers = $json }
            }
            if ([string]::Equals($Step, 'job', [StringComparison]::Ordinal) -and $jobUrl.Success -and -not $jobUrl.Groups[2].Success) {
                return @{ StatusCode = 200; Body = [byte[]]$state.Jobs[$jobUrl.Groups[1].Value].Clone(); Headers = $json }
            }
            if ([string]::Equals($Step, 'log redirect', [StringComparison]::Ordinal) -and $jobUrl.Success -and $jobUrl.Groups[2].Success) {
                return @{ StatusCode = 302; Body = [byte[]]::new(0)
                    Headers = @{ Location = [string[]]@("https://results-receiver.actions.githubusercontent.com/logs/job-$($jobUrl.Groups[1].Value).txt?sig=fixture") } }
            }
            $logUrl = [regex]::Match($Url, '\Ahttps://results-receiver\.actions\.githubusercontent\.com/logs/job-([0-9]+)\.txt\?sig=fixture\z')
            if ([string]::Equals($Step, 'log', [StringComparison]::Ordinal) -and $logUrl.Success -and $Anonymous) {
                return @{ StatusCode = 200; Body = [byte[]]$state.Logs[$logUrl.Groups[1].Value].Clone(); Headers = @{ 'Content-Type' = [string[]]@('text/plain') } }
            }
            return @{ StatusCode = 404; Body = [byte[]]::new(0); Headers = $json }
        }.GetNewClosure()
        return $state
    }
    $cpRoot = New-VLiteS8EvidenceRoot -Parent $scratch -Name 'capture-runs'
    $cpNext = @{ n = 0 }
    function New-CpRun {
        # A fresh run: its ID and its own private folder.
        $cpNext.n++
        $id = 'c0ffee{0:x6}' -f $cpNext.n
        return @{ Id = $id; Folder = (New-VLiteS8EvidenceDirectory -Root $cpRoot -RunId $id) }
    }
    function New-CaptureInputs([string]$RunId) {
        return (ConvertFrom-VLiteS8Json ('{"schema":"s8-capture-inputs","version":1,"runId":"' + $RunId + '","candidateSha":"' + $cpHead +
            '","ciEvidence":{"repository":"mahpate/Vlite","runId":123,"attempt":2}}'))
    }
    $cpLocal = @{ head = $cpHead; dirty = $false }
    $cpAt = [DateTime]::new(2026, 12, 7, 12, 0, 0, [DateTimeKind]::Utc)
    $cpGoRecord = [ordered]@{ landed = @(); modes = @('Image', 'Rehearsal', 'Run'); reviewed = $cpHead }
    function New-CpOptions([scriptblock]$Go, [scriptblock]$Policy) {
        # The go, W1b and the clock are the cases' own; each records itself in the one order of events.
        $order = $cpOrder
        $record = $cpGoRecord
        $bytes = $cpPolicy
        if ($null -eq $Go) { $Go = { param([string]$Head, $Now) $order.Add("go $Head $($Now.ToString('o'))"); return $record }.GetNewClosure() }
        if ($null -eq $Policy) { $Policy = { param([string]$CandidateSha) $order.Add("policy $CandidateSha"); return ,$bytes }.GetNewClosure() }
        $at = $cpAt
        return @{ Go = $Go; Policy = $Policy; Clock = { $at }.GetNewClosure(); Resolver = { param($Commit, $Path) 'c' * 40 } }
    }
    function Get-CpFiles([string]$Folder) { @(Get-ChildItem -LiteralPath $Folder -Force | ForEach-Object { $_.Name } | Sort-Object) }
    $script:Calls.Clear()
    # The capture: the go and W1b first, then the producers' own requests; the document is the one Run's reader admits
    # with s8-inputs version 9's ciEvidence, and the record printed is its path and the SHA-256 of its bytes.
    $cpOrder.Clear()
    $cpRun = New-CpRun
    $cpGit = New-CpGitHub
    $cpOk = Invoke-VLiteS8Qualification Capture (New-CaptureInputs $cpRun.Id) $cpRun.Folder $cpLocal $deny -GitHubSend $cpGit.Send -CaptureOptions (New-CpOptions)
    $cpDoc = Join-Path $cpRun.Folder 'github-capture.json'
    $cpBytes = [byte[]]::new(0)
    if (Test-Path -LiteralPath $cpDoc) { $cpBytes = [IO.File]::ReadAllBytes($cpDoc) }
    Expect-Capture ($cpOk.status -ceq 'S8_CAPTURED' -and $cpOk.azureCalls -eq 0 -and @($cpOk.reasons).Count -eq 0) "Capture refused: $($cpOk.reasons -join '; ')"
    Expect-Capture ($cpOk['capture'] -is [Collections.IDictionary] -and (ConvertTo-VLiteS8Canonical $cpOk['capture']) -ceq
        (ConvertTo-VLiteS8Canonical ([ordered]@{ path = 'github-capture.json'; sha256 = (Get-VLiteS8Sha256 $cpBytes) }))) 'Capture''s record is not its document''s path and the SHA-256 of its bytes'
    Expect-Capture ($cpOrder.Count -gt 2 -and $cpOrder[0] -ceq "go $cpHead $($cpAt.ToString('o'))" -and $cpOrder[1] -ceq "policy $cpHead" -and
        @($cpOrder | Select-Object -Skip 2 | Where-Object { -not $_.StartsWith('send ', [StringComparison]::Ordinal) }).Count -eq 0) `
        "Capture did not check the go for Run at the candidate, at its clock, and then read W1b there, before its first GitHub request: $($cpOrder -join ', ')"
    $cpPinned = [ordered]@{ repository = 'mahpate/Vlite'; runId = 123; attempt = 2; capture = $cpOk['capture'] }
    $cpRead = $null
    try { $cpRead = Read-VLiteS8GitHubCapture -InputRoot $cpRun.Folder -Record $cpOk['capture'] -CiEvidence $cpPinned -CandidateSha $cpHead } catch { $cpRead = $_.Exception.Message }
    Expect-Capture ($cpRead -is [Collections.IDictionary]) "Run's reader refuses the capture: $cpRead"
    $cpBodies = @(Get-CpFiles $cpRun.Folder | Where-Object { $_ -cne 'github-capture.json' })
    Expect-Capture ($cpBodies.Count -gt 0 -and @($cpBodies | Where-Object { $_ -cnotmatch '\Agithub-capture-[0-9a-f]{64}\.bin\z' }).Count -eq 0) "Capture wrote other files: $($cpBodies -join ', ')"
    $cpPrinted = @(Format-VLiteS8Result $cpOk)
    Expect-Capture (($cpPrinted -join "`n") -ceq ("S8_CAPTURED`nqualification=INCOMPLETE`nazureCalls=0`nreasons=[]`ngo=" + (ConvertTo-VLiteS8Canonical $cpGoRecord) +
        "`ncapture=" + (ConvertTo-VLiteS8Canonical $cpOk['capture']))) "Capture prints otherwise: $($cpPrinted -join ' / ')"
    # Create-only: a second capture into the folder refuses, and the first stays as it was.
    $cpFiles = Get-CpFiles $cpRun.Folder
    $cpAgain = Invoke-VLiteS8Qualification Capture (New-CaptureInputs $cpRun.Id) $cpRun.Folder $cpLocal $deny -GitHubSend (New-CpGitHub).Send -CaptureOptions (New-CpOptions)
    Expect-Capture ($cpAgain.status -ceq 'S8_REFUSED' -and $cpAgain.azureCalls -eq 0 -and (Get-VLiteS8Sha256 ([IO.File]::ReadAllBytes($cpDoc))) -ceq (Get-VLiteS8Sha256 $cpBytes) -and
        ((Get-CpFiles $cpRun.Folder) -join ',') -ceq ($cpFiles -join ',')) "A second capture was not refused, or changed the first: $($cpAgain.reasons -join '; ')"
    # A producer's refusal writes nothing.
    $cpRun = New-CpRun
    $cpGit = New-CpGitHub -NoRun
    $cpNoRun = Invoke-VLiteS8Qualification Capture (New-CaptureInputs $cpRun.Id) $cpRun.Folder $cpLocal $deny -GitHubSend $cpGit.Send -CaptureOptions (New-CpOptions)
    Expect-Capture ($cpNoRun.status -ceq 'S8_REFUSED' -and ($cpNoRun.reasons -join '; ') -cmatch '\As8_[a-z0-9_]+_refused: ' -and $cpGit.Calls.Count -gt 0 -and
        (Get-CpFiles $cpRun.Folder).Count -eq 0) "A producer's refusal wrote a file, or was not refused: $($cpNoRun.reasons -join '; ') / $((Get-CpFiles $cpRun.Folder) -join ', ')"
    # In process, without the command line's sender, the producers' first request refuses: no live GitHub sender here.
    $cpRun = New-CpRun
    $cpOffline = Invoke-VLiteS8Qualification Capture (New-CaptureInputs $cpRun.Id) $cpRun.Folder $cpLocal $deny -CaptureOptions (New-CpOptions)
    Expect-Capture ($cpOffline.status -ceq 'S8_REFUSED' -and ($cpOffline.reasons -join '; ') -cmatch '\As8_[a-z0-9_]+_refused: .*sender' -and
        (Get-CpFiles $cpRun.Folder).Count -eq 0) "Capture in process without a sender: $($cpOffline.reasons -join '; ')"
    # Before any GitHub request: the go's refusal, then W1b's.
    foreach ($case in @(
        @('the go refuses', { param([string]$Head, $Now) $cpOrder.Add('go'); throw 's8_go_refused: record' }, $null, 's8_go_refused: record', 'go'),
        @('W1b is not at the candidate', $null, { param([string]$CandidateSha) $cpOrder.Add('policy'); throw 's8_capture_refused: W1b is not a document at candidateSha' },
            's8_capture_refused: W1b is not a document at candidateSha', "go $cpHead $($cpAt.ToString('o')),policy")
    )) {
        $cpOrder.Clear()
        $cpRun = New-CpRun
        $cpGit = New-CpGitHub
        $r = Invoke-VLiteS8Qualification Capture (New-CaptureInputs $cpRun.Id) $cpRun.Folder $cpLocal $deny -GitHubSend $cpGit.Send -CaptureOptions (New-CpOptions $case[1] $case[2])
        Expect-Capture ($r.status -ceq 'S8_REFUSED' -and ($r.reasons -join '; ') -ceq $case[3] -and $cpGit.Calls.Count -eq 0 -and ($cpOrder -join ',') -ceq $case[4] -and
            (Get-CpFiles $cpRun.Folder).Count -eq 0) "Capture when $($case[0]): $($r.reasons -join '; ') / $($cpOrder -join ',')"
    }
    # The manifest, the checkout and the folder, in that order, before the go: each refusal is the check's own text.
    $cpSoft = [string][char]0x00AD
    function Set-CpMember($Inputs, [string]$Name, $Value) { $Inputs[$Name] = $Value }
    foreach ($case in @(
        @('a list', { param($i) , @($i) }, '(?-i)\As8-capture-inputs must be a JSON object\z'),
        @('no schema', { param($i) $i.Remove('schema'); $i }, '(?-i)\Amissing required input: s8-capture-inputs\.schema\z'),
        @('no version', { param($i) $i.Remove('version'); $i }, '(?-i)\Amissing required input: s8-capture-inputs\.version\z'),
        @('no runId', { param($i) $i.Remove('runId'); $i }, '(?-i)\Amissing required input: s8-capture-inputs\.runId\z'),
        @('no candidateSha', { param($i) $i.Remove('candidateSha'); $i }, '(?-i)\Amissing required input: s8-capture-inputs\.candidateSha\z'),
        @('no ciEvidence', { param($i) $i.Remove('ciEvidence'); $i }, '(?-i)\Amissing required input: s8-capture-inputs\.ciEvidence\z'),
        @('another member', { param($i) $i['createdAt'] = '2026-12-07T12:00:00Z'; $i }, '(?-i)\Aunknown input field: s8-capture-inputs\.createdAt\z'),
        @('runId named with U+00AD only', { param($i) $v = $i['runId']; $i.Remove('runId'); $i["runId$cpSoft"] = $v; $i }, '(?-i)\Amissing required input: s8-capture-inputs\.runId\z'),
        @('runId and its U+00AD twin', { param($i) $i["runId$cpSoft"] = $i['runId']; $i }, "(?-i)\Aunknown input field: s8-capture-inputs\.runId$cpSoft\z"),
        @('RunId for runId', { param($i) $v = $i['runId']; $i.Remove('runId'); $i['RunId'] = $v; $i }, '(?-i)\Amissing required input: s8-capture-inputs\.runId\z'),
        @('schema s8-inputs', { param($i) $i['schema'] = 's8-inputs'; $i }, '(?-i)\Aunknown s8-capture-inputs schema/version \(version 1 required\)\z'),
        @('schema in capitals', { param($i) $i['schema'] = 'S8-CAPTURE-INPUTS'; $i }, '(?-i)\Aunknown s8-capture-inputs schema/version \(version 1 required\)\z'),
        @('schema with U+00AD', { param($i) $i['schema'] = "s8-capture-inputs$cpSoft"; $i }, '(?-i)\Aunknown s8-capture-inputs schema/version \(version 1 required\)\z'),
        @('version 2', { param($i) $i['version'] = 2; $i }, '(?-i)\Aunknown s8-capture-inputs schema/version \(version 1 required\)\z'),
        @('version 0', { param($i) $i['version'] = 0; $i }, '(?-i)\Aunknown s8-capture-inputs schema/version \(version 1 required\)\z'),
        @('version "1"', { param($i) $i['version'] = '1'; $i }, '(?-i)\Aunknown s8-capture-inputs schema/version \(version 1 required\)\z'),
        @('version 1.0', { param($i) $i['version'] = 1.0; $i }, '(?-i)\Aunknown s8-capture-inputs schema/version \(version 1 required\)\z'),
        @('version true', { param($i) $i['version'] = $true; $i }, '(?-i)\Aunknown s8-capture-inputs schema/version \(version 1 required\)\z'),
        @('runId in capitals', { param($i) $i['runId'] = $i['runId'].ToUpperInvariant(); $i }, '(?-i)\ArunId must be 12 lowercase hex characters\z'),
        @('runId of 11', { param($i) $i['runId'] = $i['runId'].Substring(1); $i }, '(?-i)\ArunId must be 12 lowercase hex characters\z'),
        @('runId with U+00AD', { param($i) $i['runId'] = $i['runId'] + $cpSoft; $i }, '(?-i)\ArunId must be 12 lowercase hex characters\z'),
        @('runId a number', { param($i) $i['runId'] = 123456789012; $i }, '(?-i)\ArunId must be 12 lowercase hex characters\z'),
        @('candidateSha in capitals', { param($i) $i['candidateSha'] = 'B' * 40; $i }, '(?-i)\AcandidateSha must be a full lowercase Git SHA\z'),
        @('candidateSha of 39', { param($i) $i['candidateSha'] = 'b' * 39; $i }, '(?-i)\AcandidateSha must be a full lowercase Git SHA\z'),
        @('ciEvidence a string', { param($i) $i['ciEvidence'] = 'mahpate/Vlite'; $i }, '(?-i)\Amissing object: ciEvidence\z'),
        @('ciEvidence pinned', { param($i) $i['ciEvidence']['capture'] = [ordered]@{ path = 'github-capture.json'; sha256 = 'a' * 64 }; $i }, '(?-i)\Aunknown input field: ciEvidence\.capture\z'),
        @('ciEvidence without its attempt', { param($i) $i['ciEvidence'].Remove('attempt'); $i }, '(?-i)\Amissing required input: ciEvidence\.attempt\z'),
        @('ciEvidence repository without an owner', { param($i) $i['ciEvidence']['repository'] = 'Vlite'; $i }, '(?-i)\AciEvidence\.repository must be owner/name: two segments of A-Za-z0-9_\.- characters, neither \. nor \.\.\z'),
        @('ciEvidence run 0', { param($i) $i['ciEvidence']['runId'] = 0; $i }, '(?-i)\AciEvidence\.runId must be a JSON integer from 1 to 2\^53-1\z'),
        @('ciEvidence attempt "2"', { param($i) $i['ciEvidence']['attempt'] = '2'; $i }, '(?-i)\AciEvidence\.attempt must be a JSON integer from 1 to 2\^53-1\z')
    )) {
        $cpOrder.Clear()
        $cpRun = New-CpRun
        $cpGit = New-CpGitHub
        $inputs = & $case[1] (New-CaptureInputs $cpRun.Id)
        $r = Invoke-VLiteS8Qualification Capture $inputs $cpRun.Folder $cpLocal $deny -GitHubSend $cpGit.Send -CaptureOptions (New-CpOptions)
        Expect-Capture ($r.status -ceq 'S8_REFUSED' -and $r.azureCalls -eq 0 -and @($r.reasons).Count -eq 1 -and $r.reasons[0] -cmatch $case[2] -and
            $cpOrder.Count -eq 0 -and $cpGit.Calls.Count -eq 0 -and (Get-CpFiles $cpRun.Folder).Count -eq 0) `
            "Capture took the manifest with $($case[0]), or refused otherwise: $(Format-V9Value ($r.reasons -join '; '))"
    }
    foreach ($case in @(
        @('a dirty checkout', @{ head = $cpHead; dirty = $true }, $null, '(?-i)\Adirty/unverified campaign checkout\z'),
        @('another HEAD', @{ head = 'c' * 40; dirty = $false }, $null, '(?-i)\AcandidateSha does not match local HEAD\z'),
        @('a folder that is not the run''s', $cpLocal, $scratch, ('(?-i)\A' + [regex]::Escape($script:VLiteS8CaptureFolderRefusal) + '\z')),
        @('another run''s folder', $cpLocal, 'other', ('(?-i)\A' + [regex]::Escape($script:VLiteS8CaptureFolderRefusal) + '\z'))
    )) {
        $cpOrder.Clear()
        $cpRun = New-CpRun
        $cpGit = New-CpGitHub
        $folder = $cpRun.Folder
        if ($case[2] -ceq 'other') { $folder = (New-CpRun).Folder } elseif ($null -ne $case[2]) { $folder = $case[2] }
        $r = Invoke-VLiteS8Qualification Capture (New-CaptureInputs $cpRun.Id) $folder $case[1] $deny -GitHubSend $cpGit.Send -CaptureOptions (New-CpOptions)
        Expect-Capture ($r.status -ceq 'S8_REFUSED' -and @($r.reasons).Count -eq 1 -and $r.reasons[0] -cmatch $case[3] -and $cpOrder.Count -eq 0 -and
            $cpGit.Calls.Count -eq 0 -and (Get-CpFiles $cpRun.Folder).Count -eq 0) "Capture from $($case[0]): $($r.reasons -join '; ')"
    }
    # The defaults: the go for Run at the candidate (Q3), and W1b read from git at the candidate, never the working tree.
    Expect-Capture ($script:VLiteS8CaptureGo.ToString().Trim() -ceq "param([string]`$Head, `$Now) Test-VLiteS8Go -Repository `$script:VLiteS8Repo -Head `$Head -Mode 'Run' -Now `$Now") `
        'Capture''s go is not the go for Run at the candidate'
    $cpW1b = Invoke-VLiteS8Git @('cat-file', 'blob', "${sha}:src/server/tenant_provisioning/d9_readers/s8-acceptor-policy.json") -Bytes
    $cpDefault = [byte[]](& $script:VLiteS8CapturePolicy $sha)
    Expect-Capture ($cpW1b.Length -gt 0 -and (Get-VLiteS8Sha256 $cpDefault) -ceq (Get-VLiteS8Sha256 $cpW1b)) 'Capture''s W1b is not the document at the candidate'
    $cpAbsent = ''
    try { $null = & $script:VLiteS8CapturePolicy ('0' * 40) } catch { $cpAbsent = $_.Exception.Message }
    Expect-Capture ($cpAbsent -ceq 's8_capture_refused: W1b is not a document at candidateSha') "Capture read W1b at a commit that is not there: $cpAbsent"
    # A commit's tree resolves the same path, but it is not a commit.
    $cpTree = Invoke-VLiteS8Git @('rev-parse', "${sha}^{tree}")
    $cpTreeRead = ''
    try { $null = & $script:VLiteS8CapturePolicy $cpTree } catch { $cpTreeRead = $_.Exception.Message }
    Expect-Capture ($cpTree -cmatch '\A[0-9a-f]{40}\z' -and $cpTreeRead -ceq 's8_capture_refused: W1b is not a document at candidateSha') `
        "Capture read W1b at a tree: $cpTreeRead"
    # Only the command line builds the live GitHub sender (under its live switch, T2-2), and only for Capture: the
    # harness's one call of New-VLiteS8GitHubSender is the statement the main block's Capture check guards.
    $cpAst = [Management.Automation.Language.Parser]::ParseFile((Join-Path $PSScriptRoot 'qualify-disposable-writer.ps1'), [ref]$null, [ref]$null)
    $cpBuilds = @($cpAst.FindAll({ param($node) $node -is [Management.Automation.Language.CommandAst] -and $node.GetCommandName() -ceq 'New-VLiteS8GitHubSender' }, $true))
    $cpGuards = @()
    if ($cpBuilds.Count -eq 1) {
        for ($node = $cpBuilds[0]; $null -ne $node; $node = $node.Parent) {
            if ($node -is [Management.Automation.Language.IfStatementAst]) { $cpGuards += $node.Clauses[0].Item1.Extent.Text }
        }
    }
    Expect-Capture ($cpBuilds.Count -eq 1 -and ($cpGuards -join ' | ') -ceq "`$Mode -ceq 'Capture' | `$MyInvocation.InvocationName -ne '.'") `
        "The live GitHub sender is built otherwise: $($cpBuilds.Count) builds, under $($cpGuards -join ' | ')"
    Expect-Capture ($script:Calls.Count -eq 0) 'A capture case called the Azure transport'
    Assert ($cap.Count -eq 0) "capture: $($cap -join '; ')"

    # Batch 74 (S3's s8-run-mode.ps1; dd009-s8-run-composition.md sections 4.2, 4.3 and 9.1): -Mode Run is Run's own
    # sequence, Invoke-VLiteS8RunMode. The harness hands it the inputs, the folder, the checkout's state, the transport,
    # the ledger and baseline paths, the attestation and the seams, and returns its outcome as it is: Run's own checks,
    # from its wiring to its go, are S3's suite's (s8-run-mode.test.ps1). The command line prints the outcome, and its
    # exit code is S3's mapping for Run (the coordinator's ruling Q9) and the old rule for every other mode.
    $rm = [Collections.Generic.List[string]]::new()
    function Expect-Run([bool]$Value, [string]$Label) { $script:Checks++; if (-not $Value) { $rm.Add($Label) } }
    & {
        $seen = [ordered]@{}
        $outcome = [ordered]@{ status = 'S8_RUN_DONE'; qualification = 'INCOMPLETE'; azureCalls = 7; reasons = @(); marker = 'as returned' }
        function Invoke-VLiteS8RunMode {
            param($Inputs, [string]$InputRoot, [Collections.IDictionary]$LocalState, [scriptblock]$Transport, [string]$LedgerPath,
                [string]$BaselinePath, [switch]$AttestExclusiveResourceGroup, [Collections.IDictionary]$Seams, [Collections.IDictionary]$Record)
            $seen.Clear()
            foreach ($key in @($PSBoundParameters.Keys)) { $seen[$key] = $PSBoundParameters[$key] }
            return $outcome
        }
        $seams = @{ Go = { 'a seam' } }
        $returned = Invoke-VLiteS8Qualification Run $withCi $scratch $local $deny -LedgerPath 'run-ledger.jsonl' -BaselinePath 'run-baseline.json' `
            -AttestExclusiveResourceGroup -RunSeams $seams
        Expect-Run ([object]::ReferenceEquals($returned, $outcome)) 'Run does not return its outcome as it is'
        $bound = [string[]]@($seen.Keys)
        [Array]::Sort($bound, [StringComparer]::Ordinal)
        Expect-Run (($bound -join ',') -ceq 'AttestExclusiveResourceGroup,BaselinePath,InputRoot,Inputs,LedgerPath,LocalState,Seams,Transport' -and
            [object]::ReferenceEquals($seen.Inputs, $withCi) -and $seen.InputRoot -ceq $scratch -and [object]::ReferenceEquals($seen.LocalState, $local) -and
            [object]::ReferenceEquals($seen.Transport, $deny) -and $seen.LedgerPath -ceq 'run-ledger.jsonl' -and $seen.BaselinePath -ceq 'run-baseline.json' -and
            $seen.AttestExclusiveResourceGroup.IsPresent -and [object]::ReferenceEquals($seen.Seams, $seams)) "Run is not handed what it needs: $($bound -join ',')"
        $null = Invoke-VLiteS8Qualification Run $withCi $scratch $local $deny
        Expect-Run (-not $seen.AttestExclusiveResourceGroup.IsPresent -and $seen.Seams -is [Collections.IDictionary] -and $seen.Seams.Count -eq 0) `
            'Run without the attestation or seams is handed them otherwise'
    }
    # Run's outcome, printed: how it stopped, how far the campaign and cleanup got, the rows each status reached in the
    # campaign's status order, and the three files' SHA-256s. Without rows, rows=null.
    $runDone = [ordered]@{ status = 'S8_RUN_DONE'; qualification = 'INCOMPLETE'; azureCalls = 412; reasons = @(); exclusiveResourceGroup = $true
        stop = 'planned'; campaign = 'done'; rows = [ordered]@{ PASS = 30; FAIL = 2; 'NOT EXECUTED' = 3 }; cleanup = 'done'
        phase2Result = ('a' * 64); campaignRecord = ('b' * 64); run = ('c' * 64) }
    Expect-Run (((Format-VLiteS8Result $runDone) -join "`n") -ceq ("S8_RUN_DONE`nqualification=INCOMPLETE`nazureCalls=412`nreasons=[]`nexclusiveResourceGroup=true" +
        "`nstop=planned`ncampaign=done`ncleanup=done`nrows=" + '[{"count":30,"status":"PASS"},{"count":2,"status":"FAIL"},{"count":3,"status":"NOT EXECUTED"}]' +
        "`nphase2Result=$('a' * 64)`ncampaignRecord=$('b' * 64)`nrun=$('c' * 64)")) "Run's completed outcome prints otherwise: $((Format-VLiteS8Result $runDone) -join ' / ')"
    $runStopped = [ordered]@{ status = 'S8_RUN_STOPPED'; qualification = 'INCOMPLETE'; azureCalls = 9; reasons = @('s8_run_refused: an unplanned stop')
        exclusiveResourceGroup = $true; stop = 'unplanned'; campaign = 'not run'; rows = $null; cleanup = 'phase-1-only'; phase2Result = ''; campaignRecord = ''; run = ('d' * 64) }
    Expect-Run (((Format-VLiteS8Result $runStopped) -join "`n") -ceq ("S8_RUN_STOPPED`nqualification=INCOMPLETE`nazureCalls=9`nreasons=" +
        '["s8_run_refused: an unplanned stop"]' + "`nexclusiveResourceGroup=true`nstop=unplanned`ncampaign=not run`ncleanup=phase-1-only`nrows=null" +
        "`nphase2Result=`ncampaignRecord=`nrun=$('d' * 64)")) "Run's stopped outcome prints otherwise: $((Format-VLiteS8Result $runStopped) -join ' / ')"
    # The exit code: Run's is Get-VLiteS8RunModeExitCode's, whatever the status; the other modes keep theirs.
    & {
        function Get-VLiteS8RunModeExitCode($Outcome) { if ([object]::ReferenceEquals($Outcome, $runDone)) { return 2 } return 7 }
        Expect-Run ((Get-VLiteS8ExitCode 'Run' $runDone) -eq 2 -and (Get-VLiteS8ExitCode 'Run' @{ status = 'S8_REFUSED' }) -eq 7) 'Run''s exit code is not its mapping''s'
    }
    # Through S3's mapping itself (Q9): a campaign with one status prints one row, and completed with no FAIL row exits 0;
    # with FAIL rows, 2; stopped or refused, 1.
    $runPass = [ordered]@{}
    foreach ($key in @($runDone.Keys)) { $runPass[$key] = $runDone[$key] }
    $runPass.rows = [ordered]@{ PASS = 35 }
    Expect-Run (@(Format-VLiteS8Result $runPass)[8] -ceq 'rows=[{"count":35,"status":"PASS"}]') "Run's one row prints otherwise: $(@(Format-VLiteS8Result $runPass)[8])"
    Expect-Run ((Get-VLiteS8ExitCode 'Run' $runPass) -eq 0 -and (Get-VLiteS8ExitCode 'Run' $runDone) -eq 2 -and (Get-VLiteS8ExitCode 'Run' $runStopped) -eq 1 -and
        (Get-VLiteS8ExitCode 'Run' ([ordered]@{ status = 'S8_REFUSED'; qualification = 'INCOMPLETE'; azureCalls = 0; reasons = @('refused') })) -eq 1) `
        "Run's exit codes are not 0, 2 and 1: $(Get-VLiteS8ExitCode 'Run' $runPass) $(Get-VLiteS8ExitCode 'Run' $runDone) $(Get-VLiteS8ExitCode 'Run' $runStopped)"
    Expect-Run ((Get-VLiteS8ExitCode 'Plan' @{ status = 'S8_PLAN' }) -eq 0 -and (Get-VLiteS8ExitCode 'Capture' @{ status = 'S8_REFUSED' }) -eq 1 -and
        (Get-VLiteS8ExitCode 'Capture' @{ status = 'S8_CAPTURED' }) -eq 0 -and (Get-VLiteS8ExitCode 'Rehearsal' @{ status = 'S8_REHEARSAL_STOPPED'; stop = 'unplanned' }) -eq 1) `
        'Another mode''s exit code changed'
    # The command line exits by it, for every mode: the harness's one exit statement, in the main block, is this one. Offline,
    # no command-line Run gets past its refusals, so only this pin holds Run's 0 and 2 there.
    $rmExits = @($cpAst.FindAll({ param($node) $node -is [Management.Automation.Language.ExitStatementAst] }, $true))
    $rmGuards = @()
    if ($rmExits.Count -eq 1) {
        for ($node = $rmExits[0]; $null -ne $node; $node = $node.Parent) {
            if ($node -is [Management.Automation.Language.IfStatementAst]) { $rmGuards += $node.Clauses[0].Item1.Extent.Text }
        }
    }
    Expect-Run ($rmExits.Count -eq 1 -and $rmExits[0].Extent.Text -ceq 'exit (Get-VLiteS8ExitCode $Mode $result)' -and
        ($rmGuards -join ' | ') -ceq "`$MyInvocation.InvocationName -ne '.'") "The command line exits otherwise: $(@($rmExits | ForEach-Object { $_.Extent.Text }) -join ' | ')"
    Assert ($rm.Count -eq 0) "run: $($rm -join '; ')"

    # Slice D2 (G10, decisions 23 and 25(b)): the create dispatcher over the fake ARM. Phase 1 took
    # the run's one baseline before creating its ACR; phase 2 imports that ACR and creates the
    # identities, storage, containers and grants. Each PUT follows a flushed Planned and Dispatched
    # record, its body is derived from the plan alone, and nothing is replayed after a failure.
    $d2Plan = New-VLiteS8Plan $manifest $scratch
    $d2Import = $d2Plan.imports[$registryId]
    $d2Owned = @(foreach ($entry in @($d2Plan.resources) + @($d2Plan.grants)) { $entry.id })
    function New-D2Run([string]$Name) {
        $arm = New-VLiteS8FakeArm
        $path = Join-Path $scratch "$Name.jsonl"
        $puts = [Collections.Generic.List[string]]::new()
        $send = {
            param($Method, $ArmPath, $Body)
            # The ledger file, read before the request leaves; the parameter avoids $path, which
            # PowerShell would resolve case-insensitively to the ARM path.
            if ($Method -ceq 'PUT') {
                $last = ConvertFrom-VLiteS8Json ([IO.File]::ReadAllLines($path)[-1])
                $puts.Add("$($last.result)|$($last.resourceId)|$($ArmPath.Substring(0, $ArmPath.IndexOf('?')))")
            }
            & $arm.Send $Method $ArmPath $Body
        }.GetNewClosure()
        $transport = New-VLiteS8ArmTransport -Send $send -OwnedIds $d2Owned -RunTokens @($runId) -Sleep { param($Seconds) } -PollSeconds 1 -DeadlineSeconds 10
        $baseline = Read-VLiteS8Baseline $d2Plan $transport
        $tags = @{ vliteMeasurementOperation = $d2Import.operationId; vliteMeasurementPlan = $d2Import.planSha256
            vliteMeasurementBody = $d2Import.bodySha256 }
        foreach ($key in @($d2Import.tagsExpected.Keys)) { $tags[$key] = $d2Import.tagsExpected[$key] }
        Add-VLiteS8FakeArmItem $arm $registryId 'Microsoft.ContainerRegistry/registries' @{ name = "vhas8${runId}acr"; location = 'westus2'
            tags = $tags; properties = @{ loginServer = $login } }
        return @{ Arm = $arm; Path = $path; Puts = $puts; Transport = $transport; Baseline = $baseline
            Persist = (New-VLiteS8LedgerWriter $path); Ledger = [Collections.Generic.List[object]]::new() }
    }
    function Get-D2Op($Run, [string]$Id) { @($Run.Ledger | Where-Object { $_.resourceId -ceq $Id })[0] }
    $d2 = New-D2Run 'd2-provision'
    Invoke-VLiteS8Provision $d2Plan $d2.Ledger $d2.Transport $d2.Persist
    # The evidence container is created with the others, and its two grants with the rest (H1).
    $d2Created = @(foreach ($role in 'w0', 'gw', 'drv') { $identityId[$role] }) + @($accountId) +
        @(foreach ($container in 's8-data', 's8-authority', 's8-control', 's8-evidence') { $containerIds[$container] }) +
        @($d2Plan.grants | ForEach-Object { $_.id })
    Assert ((@($d2.Ledger | ForEach-Object { $_.resourceId }) -join "`n") -ceq ((@($registryId) + $d2Created) -join "`n")) 'Provisioning order differs from the plan (registry import, identities, storage, grants)'
    Assert (@($d2.Ledger | Where-Object { $_.result -cne 'Confirmed' -or $_.cleanupState -cne 'NotStarted' }).Count -eq 0) 'Provisioning left an unconfirmed operation'
    Assert (@($d2.Ledger | Where-Object { $_.resourceId -cin @($appId.Values) + @($jobId) }).Count -eq 0) 'D2 created an app or the job (slice D3)'
    Assert (($d2.Puts -join "`n") -ceq (@($d2Created | ForEach-Object { "Dispatched|$_|$_" }) -join "`n")) 'A PUT went out without its flushed Dispatched record, out of order, or twice'
    Assert (@($d2.Arm.Requests | Where-Object { $_.method -cne 'GET' }).Count -eq $d2Created.Count) 'Provisioning sent a write other than one PUT per created resource'
    $d2History = @{}
    foreach ($line in [IO.File]::ReadAllLines($d2.Path)) {
        $entry = ConvertFrom-VLiteS8Json $line
        $d2History[$entry.resourceId] = @($d2History[$entry.resourceId] | Where-Object { $_ }) + @($entry.result)
    }
    Assert (($d2History[$registryId] -join ',') -ceq 'Planned,Confirmed') 'The registry import is not Planned then Confirmed'
    foreach ($id in $d2Created) { Assert (($d2History[$id] -join ',') -ceq 'Planned,Dispatched,Confirmed') "Ledger history of $id is not Planned, Dispatched, Confirmed" }
    $d2Reread = Read-VLiteS8Ledger $d2.Path $d2Plan
    Assert ((ConvertTo-VLiteS8Canonical @($d2Reread)) -ceq (ConvertTo-VLiteS8Canonical @($d2.Ledger))) 'Ledger file differs from the provisioning ledger'
    Assert (@($d2.Ledger | Where-Object { [string]::IsNullOrEmpty([string]$_.endedAtUtc) }).Count -eq 0) 'A confirmed operation has no end time'
    # The ledger never changes an operation's binding: role, scope and method are fixed, and a
    # recorded principal, client or API version stays as recorded.
    $d2Lines = [IO.File]::ReadAllLines($d2.Path)
    foreach ($case in @(
        @($identityId.w0, 'principalId', (New-VLiteS8FakeArmGuid 'principal|tamper')),
        @($identityId.w0, 'clientId', (New-VLiteS8FakeArmGuid 'client|tamper')),
        @($identityId.w0, 'apiVersion', '2099-01-01'),
        @($identityId.w0, 'requestMethod', 'POST'),
        @($d2Plan.grants[0].id, 'principalId', (New-VLiteS8FakeArmGuid 'principal|tamper')),
        @($d2Plan.grants[0].id, 'roleDefinitionId', "$($d2Plan.grants[0].roleDefinitionId)-other"),
        @($d2Plan.grants[0].id, 'scope', "$($d2Plan.grants[0].scope)-other")
    )) {
        $tampered = ConvertFrom-VLiteS8Json (@($d2Lines | Where-Object { (ConvertFrom-VLiteS8Json $_).resourceId -ceq $case[0] })[-1])
        $tampered[$case[1]] = $case[2]
        $tamperPath = Join-Path $scratch ('d2-tamper-' + [guid]::NewGuid().ToString('N') + '.jsonl')
        [IO.File]::WriteAllText($tamperPath, ((@($d2Lines) + @(ConvertTo-VLiteS8Canonical $tampered)) -join "`n") + "`n", $utf8)
        Refuses { Read-VLiteS8Ledger $tamperPath $d2Plan } "changes the operation's $($case[1])"
    }
    Assert ((Get-D2Op $d2 $registryId).requestMethod -ceq 'IMPORT' -and (Get-D2Op $d2 $registryId).operationId -ceq $d2Import.operationId -and
        (Get-D2Op $d2 $registryId).desiredBodySha256 -ceq $d2Import.bodySha256) 'Registry import not bound to its phase-1 identity'
    $principalOf = @{}
    foreach ($role in 'w0', 'gw', 'drv') {
        $op = Get-D2Op $d2 $identityId[$role]
        Assert ($op.principalId -ceq (New-VLiteS8FakeArmGuid "principal|vha-s8-$runId-id-$role") -and
            $op.clientId -ceq (New-VLiteS8FakeArmGuid "client|vha-s8-$runId-id-$role")) "Identity $role principal and client IDs not recorded"
        $principalOf[$identityId[$role]] = $op.principalId
    }
    $markerKeys = @('vliteMeasurementBody', 'vliteMeasurementOperation', 'vliteMeasurementPlan')
    $runTagKeys = 'vliteMeasurement,vliteMeasurementExpires,vliteMeasurementOwner'
    foreach ($request in @($d2.Arm.Requests | Where-Object { $_.method -ceq 'PUT' })) {
        $id = $request.path.Substring(0, $request.path.IndexOf('?'))
        $op = Get-D2Op $d2 $id
        Assert (-not [string]::IsNullOrEmpty([string]$op.apiVersion) -and $request.path -ceq "$($id)?api-version=$($op.apiVersion)") "Ledger API version is not the PUT's: $id"
        $body = ConvertFrom-VLiteS8Json $request.body
        $unmarked = Copy-Doc $body
        switch ($op.resourceType) {
            'Microsoft.Authorization/roleAssignments' {
                $grant = @($d2Plan.grants | Where-Object { $_.id -ceq $id })[0]
                # Decision 36 item 6: the run actor's grant binds the plan's runActor, with its type; an
                # identity's binds the principal its readback recorded, as a ServicePrincipal.
                $assignee = $principalOf[[string]$grant.assigneeId]
                $assigneeType = 'ServicePrincipal'
                if ($grant.assigneeRole -ceq 'run') { $assignee = $runActor.objectId; $assigneeType = $runActor.principalType }
                Assert ((@($body.Keys) -join ',') -ceq 'properties' -and
                    ((@($body.properties.Keys) | Sort-Object) -join ',') -ceq 'description,principalId,principalType,roleDefinitionId') "Grant body shape differs: $id"
                Assert ($null -ne $assignee -and $body.properties.roleDefinitionId -ceq $grant.roleDefinitionId -and $body.properties.principalType -ceq $assigneeType -and
                    $body.properties.principalId -ceq $assignee -and $op.principalId -ceq $assignee -and
                    $op.roleDefinitionId -ceq $grant.roleDefinitionId -and $op.scope -ceq $grant.scope) "Grant $id is not bound to its assignee principal"
                Assert ($body.properties.description -ceq "vlite-s8 operation=$($op.operationId) plan=$($d2Plan.planSha256) body=$($op.desiredBodySha256)") "Grant marker differs: $id"
                $unmarked.properties.Remove('description')
            }
            'Microsoft.Storage/storageAccounts/blobServices/containers' {
                Assert ((@($body.Keys) -join ',') -ceq 'properties' -and $body.properties.publicAccess -ceq 'None' -and
                    ((@($body.properties.Keys) | Sort-Object) -join ',') -ceq 'metadata,publicAccess') "Container body shape differs: $id"
                Assert ($body.properties.metadata.vliteMeasurementOperation -ceq $op.operationId -and
                    $body.properties.metadata.vliteMeasurementPlan -ceq $d2Plan.planSha256 -and
                    $body.properties.metadata.vliteMeasurementBody -ceq $op.desiredBodySha256 -and @($body.properties.metadata.Keys).Count -eq 3) "Container marker differs: $id"
                $unmarked.properties.Remove('metadata')
            }
            default {
                Assert ((((@($body.tags.Keys) | Sort-Object) -join ',') -ceq ((@($markerKeys) + $runTagKeys.Split(',') | Sort-Object) -join ','))) "Tags differ: $id"
                Assert ($body.tags.vliteMeasurement -ceq $runId -and $body.tags.vliteMeasurementOwner -ceq 'ha-harness' -and
                    $body.tags.vliteMeasurementExpires -ceq $d2Plan.expires -and $body.tags.vliteMeasurementOperation -ceq $op.operationId -and
                    $body.tags.vliteMeasurementPlan -ceq $d2Plan.planSha256 -and $body.tags.vliteMeasurementBody -ceq $op.desiredBodySha256) "Tag values differ: $id"
                Assert ($body.location -ceq 'westus2') "Location differs: $id"
                if ($op.resourceType -ceq 'Microsoft.Storage/storageAccounts') {
                    Assert ((((@($body.Keys) | Sort-Object) -join ',') -ceq 'kind,location,properties,sku,tags') -and $body.kind -ceq 'StorageV2' -and
                        $body.sku.name -ceq 'Standard_ZRS' -and @($body.sku.Keys).Count -eq 1) 'Storage account kind or SKU differs'
                    # Decision 35(c)5 and 35(h): the creating PUT also turns off local users, SFTP and the
                    # hierarchical namespace (storage API 2023-05-01).
                    Assert ((ConvertTo-VLiteS8Canonical $body.properties) -ceq
                        '{"allowBlobPublicAccess":false,"allowSharedKeyAccess":false,"isHnsEnabled":false,"isLocalUserEnabled":false,"isSftpEnabled":false,"minimumTlsVersion":"TLS1_2","supportsHttpsTrafficOnly":true}') 'Storage account hardening differs'
                } else {
                    Assert (((@($body.Keys) | Sort-Object) -join ',') -ceq 'location,tags') "Identity body shape differs: $id"
                }
                foreach ($key in $markerKeys) { $unmarked.tags.Remove($key) }
            }
        }
        Assert ($request.body -ceq (ConvertTo-VLiteS8Canonical $body)) "PUT body is not canonical JSON: $id"
        Assert ((Get-VLiteS8Sha256 ($utf8.GetBytes((ConvertTo-VLiteS8Canonical $unmarked)))) -ceq $op.desiredBodySha256) "Ledger body hash is not the unmarked PUT body: $id"
    }
    $d2Cleanup = Copy-Doc $cleanup
    $d2Cleanup.planSha256 = $d2Plan.planSha256
    Remove-VLiteS8Run $d2Plan $d2.Ledger $d2.Baseline $d2.Transport $d2Cleanup $d2.Persist
    Assert (@($d2.Ledger | Where-Object { $_.result -cne 'Absent' -or $_.cleanupState -cne 'Confirmed' }).Count -eq 0) 'Cleanup left a provisioned resource'
    $d2PostStart = $d2.Arm.Requests.Count
    Assert ((ConvertTo-VLiteS8Canonical (Test-VLiteS8Postflight $d2Plan $d2.Baseline $d2.Ledger $d2.Transport)) -ceq
        '{"managedGroups":1,"resources":7,"roleAssignments":0,"tagged":0}') 'Provisioned run did not clean up to 7/0/1/0'
    Assert (@($d2.Arm.Items.Keys | Where-Object { $_ -cin $d2Owned }).Count -eq 0) 'A run resource remains in the fake ARM'
    # H1: cleanup deletes the evidence container and its two grants once each, and postflight reads each absent.
    $d2Evidence = @($containerIds['s8-evidence']) + @($d2Plan.grants | Where-Object { $_.scope -ceq $containerIds['s8-evidence'] } | ForEach-Object { $_.id })
    Assert ($d2Evidence.Count -eq 3) 'The evidence container does not have exactly its two grants'
    foreach ($id in $d2Evidence) {
        Assert (@($d2.Arm.Requests | Where-Object { $_.method -ceq 'DELETE' -and $_.path -ceq "$($id)?api-version=$($script:VLiteS8ArmApi[(Get-VLiteS8ArmType $id)])" }).Count -eq 1 -and
            (Get-D2Op $d2 $id).result -ceq 'Absent' -and (Get-D2Op $d2 $id).cleanupState -ceq 'Confirmed') "Cleanup did not delete $id once and confirm it absent"
        Assert (@($d2.Arm.Requests | Select-Object -Skip $d2PostStart | Where-Object { $_.method -ceq 'GET' -and $_.path -clike "$id`?api-version=*" }).Count -ge 2) "Postflight did not read $id absent as ledgered and as planned"
    }
    # Decision 36 item 6: the run actor holds pre-existing inherited assignments the run never made,
    # so postflight's principal-wide scan leaves out exactly the plan's runActor. Its run grant is read
    # exact-absent with every planned grant, and the baseline covers the group.
    $d2Roles = "/subscriptions/$subscription/providers/Microsoft.Authorization/roleDefinitions"
    $d2Inherited = "/subscriptions/$subscription/providers/Microsoft.Authorization/roleAssignments/$(New-VLiteS8Guid 'fixture-run-actor-inherited')"
    $d2.Arm.Inherited.Add(@{ id = $d2Inherited; properties = @{ scope = "/subscriptions/$subscription"; principalId = $runActor.objectId
        principalType = $runActor.principalType; roleDefinitionId = "$d2Roles/acdd72a7-3385-48ef-bd42-f606fba81ae7" } })
    $d2Scans = $d2.Arm.Requests.Count
    Assert ((ConvertTo-VLiteS8Canonical (Test-VLiteS8Postflight $d2Plan $d2.Baseline $d2.Ledger $d2.Transport)) -ceq
        '{"managedGroups":1,"resources":7,"roleAssignments":0,"tagged":0}') 'The run actor''s inherited assignment failed postflight as a surviving run grant'
    $d2Scanned = @($d2.Arm.Requests | Select-Object -Skip $d2Scans | Where-Object { $_.path -clike '*%24filter=principalId*' })
    Assert (@($d2Scanned | Where-Object { $_.path.Contains($runActor.objectId) }).Count -eq 0) 'Postflight scanned the run actor''s principal-wide assignments'
    foreach ($principal in @($principalOf.Values)) {
        Assert (@($d2Scanned | Where-Object { $_.path.Contains($principal) }).Count -gt 0) "Postflight did not scan run identity principal $principal"
    }
    # A surviving workload identity's assignment still fails postflight, by its ID alone.
    $d2Survivor = "/subscriptions/$subscription/providers/Microsoft.Authorization/roleAssignments/$(New-VLiteS8Guid 'fixture-w0-survivor')"
    $d2.Arm.Inherited.Add(@{ id = $d2Survivor; properties = @{ scope = "/subscriptions/$subscription"; principalId = $principalOf[$identityId.w0]
        principalType = 'ServicePrincipal'; roleDefinitionId = "$d2Roles/acdd72a7-3385-48ef-bd42-f606fba81ae7" } })
    Refuses { Test-VLiteS8Postflight $d2Plan $d2.Baseline $d2.Ledger $d2.Transport } ('\Asurviving run-principal role assignments \(never automatically deleted outside RG\): ' + [regex]::Escape($d2Survivor) + '\z')
    $d2.Arm.Inherited.RemoveAt($d2.Arm.Inherited.Count - 1)
    $d2.Arm.Inherited.RemoveAt($d2.Arm.Inherited.Count - 1)

    # A failed create is Unknown and ends provisioning; nothing replays it, from memory or from the file.
    $d2Fault = New-D2Run 'd2-fault'
    $d2Fault.Arm.Faults.Add(@{ method = 'PUT'; path = "$($identityId.gw)?*"; status = 500; body = '{"error":{"code":"InternalServerError"}}'; times = 1 })
    Refuses { Invoke-VLiteS8Provision $d2Plan $d2Fault.Ledger $d2Fault.Transport $d2Fault.Persist } 'is Unknown; no retry: CreateExact failed: HTTP 500 InternalServerError'
    Assert ((Get-D2Op $d2Fault $identityId.gw).result -ceq 'Unknown' -and
        -not [string]::IsNullOrEmpty([string](Get-D2Op $d2Fault $identityId.gw).endedAtUtc) -and
        (ConvertFrom-VLiteS8Json ([IO.File]::ReadAllLines($d2Fault.Path)[-1])).result -ceq 'Unknown') 'Failed create not recorded Unknown'
    Assert (($d2Fault.Puts -join ',') -ceq ((@('w0', 'gw') | ForEach-Object { "Dispatched|$($identityId[$_])|$($identityId[$_])" }) -join ',')) 'Provisioning continued after an unknown create'
    Refuses { Invoke-VLiteS8Provision $d2Plan $d2Fault.Ledger $d2Fault.Transport $d2Fault.Persist } 'never replays'
    Refuses { Invoke-VLiteS8Provision $d2Plan (Read-VLiteS8Ledger $d2Fault.Path $d2Plan) $d2Fault.Transport $d2Fault.Persist } 'never replays'
    Assert ($d2Fault.Puts.Count -eq 2) 'An unknown create was replayed'
    # A create whose readback is gone afterwards is Unknown (a 404 cannot exclude a delayed create).
    $d2Gone = New-D2Run 'd2-gone'
    $goneGets = [Collections.Generic.List[object]]::new()
    $goneInner = $d2Gone.Transport
    $goneTransport = {
        param($request)
        if ($request.action -ceq 'GetExact' -and $request.id -ceq $identityId.w0) {
            $goneGets.Add($request)
            if ($goneGets.Count -eq 2) { return [ordered]@{ id = $request.id; status = 'Absent'; settled = $true } }
        }
        & $goneInner $request
    }.GetNewClosure()
    Refuses { Invoke-VLiteS8Provision $d2Plan $d2Gone.Ledger $goneTransport $d2Gone.Persist } 'is Unknown; no retry'
    Assert ((Get-D2Op $d2Gone $identityId.w0).result -ceq 'Unknown' -and $d2Gone.Puts.Count -eq 1 -and
        (ConvertFrom-VLiteS8Json ([IO.File]::ReadAllLines($d2Gone.Path)[-1])).result -ceq 'Unknown') 'A create without its readback was not recorded Unknown, or the run went on'
    # The phase-1 registry, gone between admission and confirmation, stops the run before any create.
    $d2Vanish = New-D2Run 'd2-vanish'
    $vanishGets = [Collections.Generic.List[object]]::new()
    $vanishInner = $d2Vanish.Transport
    $vanishTransport = {
        param($request)
        if ($request.action -ceq 'GetExact' -and $request.id -ceq $registryId) {
            $vanishGets.Add($request)
            if ($vanishGets.Count -eq 2) { return [ordered]@{ id = $request.id; status = 'Absent'; settled = $true } }
        }
        & $vanishInner $request
    }.GetNewClosure()
    Refuses { Invoke-VLiteS8Provision $d2Plan $d2Vanish.Ledger $vanishTransport $d2Vanish.Persist } 'registry import not confirmed'
    Assert ($d2Vanish.Ledger.Count -eq 1 -and $d2Vanish.Ledger[0].result -ceq 'Unknown' -and $d2Vanish.Puts.Count -eq 0) 'A vanished registry import went on provisioning'
    # A run stopped between operations resumes from its ledger file: confirmed operations are never
    # sent again, and the rest follow in plan order.
    $d2Resume = New-D2Run 'd2-resume'
    $null = Import-VLiteS8Registry $d2Plan $d2Resume.Ledger $d2Resume.Transport $d2Resume.Persist
    $null = Invoke-VLiteS8Create $d2Plan $d2Resume.Ledger (Get-VLiteS8OwnedEntry $d2Plan $identityId.w0) $d2Resume.Transport $d2Resume.Persist
    Refuses { Import-VLiteS8Registry $d2Plan $d2Resume.Ledger $d2Resume.Transport $d2Resume.Persist } 'already ledgered'
    Invoke-VLiteS8Provision $d2Plan (Read-VLiteS8Ledger $d2Resume.Path $d2Plan) $d2Resume.Transport $d2Resume.Persist
    $d2Resumed = Read-VLiteS8Ledger $d2Resume.Path $d2Plan
    Assert ((@($d2Resumed | ForEach-Object { "$($_.resourceId)|$($_.result)" }) -join "`n") -ceq
        (@(@($registryId) + $d2Created | ForEach-Object { "$_|Confirmed" }) -join "`n")) 'A resumed run did not finish the plan in order'
    Assert (($d2Resume.Puts -join "`n") -ceq (@($d2Created | ForEach-Object { "Dispatched|$_|$_" }) -join "`n")) 'A resumed run sent a confirmed create again'
    # Nothing is provisioned beside an operation whose cleanup has started.
    $d2Cleaning = Read-VLiteS8Ledger $d2Resume.Path $d2Plan
    $d2Cleaning[1].cleanupState = 'Dispatched'
    $resumeWrites = @($d2Resume.Arm.Requests | Where-Object { $_.method -cne 'GET' }).Count
    Refuses { Invoke-VLiteS8Provision $d2Plan $d2Cleaning $d2Resume.Transport $d2Resume.Persist } 'never replays'
    Assert (@($d2Resume.Arm.Requests | Where-Object { $_.method -cne 'GET' }).Count -eq $resumeWrites) 'Provisioning wrote beside an operation under cleanup'
    # A resource that provisions Failed is ours (Confirmed, so cleanup deletes it) and stops the run.
    $d2Failed = New-D2Run 'd2-failed'
    $d2Failed.Arm.Outcome = 'Failed'
    Refuses { Invoke-VLiteS8Provision $d2Plan $d2Failed.Ledger $d2Failed.Transport $d2Failed.Persist } 'provisioned Failed'
    Assert ((Get-D2Op $d2Failed $accountId).result -ceq 'Confirmed' -and
        @($d2Failed.Puts | Where-Object { $_ -clike '*/blobServices/*' }).Count -eq 0) 'A failed storage account did not stop provisioning'
    Remove-VLiteS8Run $d2Plan $d2Failed.Ledger $d2Failed.Baseline $d2Failed.Transport $d2Cleanup $d2Failed.Persist
    Assert ((ConvertTo-VLiteS8Canonical (Test-VLiteS8Postflight $d2Plan $d2Failed.Baseline $d2Failed.Ledger $d2Failed.Transport)) -ceq
        '{"managedGroups":1,"resources":7,"roleAssignments":0,"tagged":0}') 'A stopped run did not clean up to 7/0/1/0'
    # Phase 2 imports only the receipt's registry, exactly as phase 1 left it.
    foreach ($case in @(
        @('absent', { param($item, $arm) $null = $arm.Items.Remove($registryId) }, 'not the phase-1 receipt registry'),
        @('another plan', { param($item) $item.doc.tags.vliteMeasurementPlan = 'e' * 64 }, 'not the phase-1 receipt registry'),
        @('another operation', { param($item) $item.doc.tags.vliteMeasurementOperation = 'other-op' }, 'not the phase-1 receipt registry'),
        @('another body', { param($item) $item.doc.tags.vliteMeasurementBody = 'e' * 64 }, 'not the phase-1 receipt registry'),
        @('failed', { param($item) $item.outcome = 'Failed' }, 'not the phase-1 receipt registry'),
        @('another expiry', { param($item) $item.doc.tags.vliteMeasurementExpires = '2026-12-04T09:00:00Z' }, 'phase-1 receipt tags')
    )) {
        $d2Import1 = New-D2Run ('d2-import-' + [guid]::NewGuid().ToString('N'))
        & $case[1] $d2Import1.Arm.Items[$registryId] $d2Import1.Arm
        Refuses { Invoke-VLiteS8Provision $d2Plan $d2Import1.Ledger $d2Import1.Transport $d2Import1.Persist } $case[2]
        Assert ($d2Import1.Ledger.Count -eq 0 -and @($d2Import1.Arm.Requests | Where-Object { $_.method -cne 'GET' }).Count -eq 0) "Registry import ($($case[0])) wrote or entered the ledger"
    }
    # The import admits only a settled, present readback of the registry itself (scripted readbacks).
    $importOk = [ordered]@{ id = $registryId; status = 'Present'; settled = $true; provisioningState = 'Succeeded'
        operationId = $d2Import.operationId; planSha256 = $d2Import.planSha256; bodySha256 = $d2Import.bodySha256
        tags = (Copy-Doc $d2Import.tagsExpected); principalId = $null; clientId = $null; roleDefinitionId = $null; scope = $null }
    $importPersisted = [Collections.Generic.List[object]]::new()
    $importPersist = { param($entry) $importPersisted.Add($entry) }.GetNewClosure()
    $importScripted = { param($request) $importOk }.GetNewClosure()
    $importLedger = [Collections.Generic.List[object]]::new()
    Assert ((Import-VLiteS8Registry $d2Plan $importLedger $importScripted $importPersist).result -ceq 'Confirmed' -and
        $importPersisted.Count -eq 2) 'The scripted receipt registry was not imported'
    foreach ($case in @(@{ settled = $false }, @{ settled = 'True' }, @{ status = 'Absent' }, @{ id = $identityId.w0 })) {
        $importReadback = Copy-Doc $importOk
        foreach ($key in @($case.Keys)) { $importReadback[$key] = $case[$key] }
        $importScripted = { param($request) $importReadback }.GetNewClosure()
        $importLedger = [Collections.Generic.List[object]]::new()
        Refuses { Import-VLiteS8Registry $d2Plan $importLedger $importScripted $importPersist } 'not the phase-1 receipt registry'
        Assert ($importLedger.Count -eq 0 -and $importPersisted.Count -eq 2) "A scripted registry readback was imported: $(ConvertTo-VLiteS8Canonical $case)"
    }
    # The create gate: only a flushed Dispatched intent for that exact ID, with the plan's own body.
    $gateCalls = [Collections.Generic.List[object]]::new()
    $gateRecord = { param($request) $gateCalls.Add($request); @{ id = $request.id; status = 'Present'; settled = $true } }.GetNewClosure()
    $gateIntent = @{ runId = $runId; planSha256 = $d2Plan.planSha256; resourceId = $identityId.w0; operationId = 'gate-op'; baseline = $false
        result = 'Dispatched'; cleanupState = 'NotStarted'; principalId = $null
        desiredBodySha256 = (Get-VLiteS8BodySha256 (Get-VLiteS8DesiredBody $d2Plan (Get-VLiteS8OwnedEntry $d2Plan $identityId.w0) $null)) }
    $null = Invoke-VLiteS8Transport Transport $gateRecord @{ action = 'CreateExact'; id = $identityId.w0; body = '{"location":"eastus"}' } $d2Plan $gateIntent
    Assert ($gateCalls.Count -eq 1 -and $gateCalls[0].body -is [string] -and
        (ConvertFrom-VLiteS8Json $gateCalls[0].body).tags.vliteMeasurementOperation -ceq 'gate-op' -and
        (ConvertFrom-VLiteS8Json $gateCalls[0].body).location -ceq 'westus2') 'The gate did not send the marked plan body (or kept the caller body)'
    $gateCalls.Clear()
    $grantZero = $d2Plan.grants[0]
    foreach ($case in @(
        @('no ledger intent', $identityId.w0, @{}, 'ledger-owned create authorization required'),
        @('a Planned intent', $identityId.w0, @{ result = 'Planned' }, 'not a dispatched ledger-owned exact ID'),
        @('an Unknown intent', $identityId.w0, @{ result = 'Unknown' }, 'not a dispatched ledger-owned exact ID'),
        @('a cleaned intent', $identityId.w0, @{ cleanupState = 'Dispatched' }, 'not a dispatched ledger-owned exact ID'),
        @('another resource', $identityId.gw, @{}, 'not a dispatched ledger-owned exact ID'),
        @('another plan', $identityId.w0, @{ planSha256 = 'e' * 64 }, 'not a dispatched ledger-owned exact ID'),
        @('another run', $identityId.w0, @{ runId = 'other-run' }, 'not a dispatched ledger-owned exact ID'),
        @('a baseline intent', $identityId.w0, @{ baseline = $true }, 'not a dispatched ledger-owned exact ID'),
        @('an untyped baseline flag', $identityId.w0, @{ baseline = $null }, 'not a dispatched ledger-owned exact ID'),
        @('another body', $identityId.w0, @{ desiredBodySha256 = 'e' * 64 }, 'differs from the ledger desired body'),
        @('a grant without its principal', $grantZero.id, @{ resourceId = $grantZero.id }, 'assignee principal'),
        @('an app', $appId.w0, @{ resourceId = $appId.w0 }, 'per-run secret injection'),
        @('the driver job', $jobId, @{ resourceId = $jobId }, 'per-run secret injection'),
        @('the registry', $registryId, @{ resourceId = $registryId }, 'imported from phase 1'),
        @('an original', $originals[0].id, @{ resourceId = $originals[0].id }, 'not exact plan-owned'),
        @('the environment', $environmentId, @{ resourceId = $environmentId }, 'not exact plan-owned')
    )) {
        $caseIntent = Copy-Doc $gateIntent
        foreach ($key in @($case[2].Keys)) { $caseIntent[$key] = $case[2][$key] }
        if ($case[0] -ceq 'no ledger intent') { $caseIntent = $null }
        Refuses { Invoke-VLiteS8Transport Transport $gateRecord @{ action = 'CreateExact'; id = $case[1] } $d2Plan $caseIntent } $case[3]
    }
    Assert ($gateCalls.Count -eq 0) 'A refused create reached the transport'
    # Slice D2 derives bodies for identities, storage and grants only (the registry's only in phase 1),
    # and binds a principal to grants only.
    foreach ($case in @(
        @($appId.w0, $null, 'no slice-D2 body'),
        @($jobId, $null, 'no slice-D2 body'),
        @($registryId, $null, 'imported from phase 1'),
        @($identityId.w0, (New-VLiteS8FakeArmGuid 'principal|body'), 'only a grant body binds a principal'),
        @($grantZero.id, $null, 'grant body needs the assignee principal'),
        @($grantZero.id, 'not-a-guid', 'grant body needs the assignee principal')
    )) {
        Refuses { Get-VLiteS8DesiredBody $d2Plan (Get-VLiteS8OwnedEntry $d2Plan $case[0]) $case[1] } $case[2]
    }
    # Decision 36 item 6: the run actor's grant body binds the plan's runActor alone, typed as it says.
    $grantRun = @($d2Plan.grants | Where-Object { $_.assigneeRole -ceq 'run' })[0]
    Assert ((ConvertTo-VLiteS8Canonical (Get-VLiteS8DesiredBody $d2Plan $grantRun $runActor.objectId)) -ceq
        ('{"properties":{"principalId":"' + $runActor.objectId + '","principalType":"User","roleDefinitionId":"' + $grantRun.roleDefinitionId + '"}}')) 'The run actor''s grant body is not its runActor''s'
    foreach ($principal in @((New-VLiteS8Guid 'fixture-another-actor'), $principalOf[$identityId.drv])) {
        Refuses { Get-VLiteS8DesiredBody $d2Plan $grantRun $principal } '(?-i)\Athe run actor''s grant binds the plan''s runActor alone\z'
    }
    # A grant binds only to its own assignee identity, confirmed with a principal and not being cleaned up.
    $grantW0 = @($d2Plan.grants | Where-Object { $_.assigneeId -ceq $identityId.w0 })[0]
    $principalW0 = New-VLiteS8FakeArmGuid 'principal|direct-w0'
    $d2Persisted = [Collections.Generic.List[object]]::new()
    $recordPersist = { param($entry) $d2Persisted.Add($entry) }.GetNewClosure()
    foreach ($identityRecord in @(
        $null,
        @{ resourceId = $identityId.w0; result = 'Confirmed'; cleanupState = 'Dispatched'; principalId = $principalW0 },
        @{ resourceId = $identityId.w0; result = 'Unknown'; cleanupState = 'NotStarted'; principalId = $principalW0 },
        @{ resourceId = $identityId.w0; result = 'Confirmed'; cleanupState = 'NotStarted'; principalId = $null },
        @{ resourceId = $identityId.w0; result = 'Confirmed'; cleanupState = 'NotStarted'; principalId = 'not-a-guid' },
        @{ resourceId = $identityId.gw; result = 'Confirmed'; cleanupState = 'NotStarted'; principalId = $principalW0 }
    )) {
        $identityLedger = [Collections.Generic.List[object]]::new()
        if ($null -ne $identityRecord) { $identityLedger.Add($identityRecord) }
        Refuses { Invoke-VLiteS8Create $d2Plan $identityLedger $grantW0 $gateRecord $recordPersist } 'assignee identity not ledger-confirmed'
    }
    Assert ($gateCalls.Count -eq 0 -and $d2Persisted.Count -eq 0) 'A grant without its confirmed identity reached the transport or the ledger'
    # The run actor's grant needs no run identity (decision 36 item 6): with none in the ledger it
    # binds the plan's runActor, and its record names that principal. drv's Reader on the same
    # container still needs drv's confirmed identity.
    $d2Actor = New-D2Run 'd2-run-actor'
    foreach ($id in @($accountId, $containerIds['s8-evidence'])) {
        $null = Invoke-VLiteS8Create $d2Plan $d2Actor.Ledger (Get-VLiteS8OwnedEntry $d2Plan $id) $d2Actor.Transport $d2Actor.Persist
    }
    $d2RunOp = Invoke-VLiteS8Create $d2Plan $d2Actor.Ledger $grantRun $d2Actor.Transport $d2Actor.Persist
    $d2RunPut = ConvertFrom-VLiteS8Json (@($d2Actor.Arm.Requests | Where-Object { $_.method -ceq 'PUT' -and $_.path.StartsWith("$($grantRun.id)?", [StringComparison]::Ordinal) })[0].body)
    Assert ($d2RunOp.result -ceq 'Confirmed' -and $d2RunOp.principalId -ceq $runActor.objectId -and
        $d2RunPut.properties.principalId -ceq $runActor.objectId -and $d2RunPut.properties.principalType -ceq 'User' -and
        @($d2Actor.Ledger | Where-Object { $_.resourceType -ceq 'Microsoft.ManagedIdentity/userAssignedIdentities' }).Count -eq 0) 'The run actor''s grant did not bind the plan''s runActor without a run identity'
    $drvEvidence = @($d2Plan.grants | Where-Object { $_.assigneeRole -ceq 'drv' -and $_.scope -ceq $containerIds['s8-evidence'] })[0]
    $d2ActorPuts = $d2Actor.Puts.Count
    Refuses { Invoke-VLiteS8Create $d2Plan $d2Actor.Ledger $drvEvidence $d2Actor.Transport $d2Actor.Persist } 'grant assignee identity not ledger-confirmed'
    Assert ($d2Actor.Puts.Count -eq $d2ActorPuts) 'drv''s evidence Reader was sent without drv''s confirmed identity'
    # Intents bind a principal for grants only, before any transport call.
    $intentLedger = [Collections.Generic.List[object]]::new()
    Refuses { Add-VLiteS8LedgerIntent $d2Plan $intentLedger $grantZero.id 'grant-op' ('f' * 64) $gateRecord $recordPersist } 'grant intent needs the assignee principal'
    Refuses { Add-VLiteS8LedgerIntent $d2Plan $intentLedger $grantZero.id 'grant-op' ('f' * 64) $gateRecord $recordPersist -PrincipalId 'not-a-guid' } 'grant intent needs the assignee principal'
    Refuses { Add-VLiteS8LedgerIntent $d2Plan $intentLedger $identityId.w0 'id-op' ('f' * 64) $gateRecord $recordPersist -PrincipalId (New-VLiteS8Guid 'p') } 'only a grant intent binds a principal'
    Assert ($gateCalls.Count -eq 0 -and $intentLedger.Count -eq 0 -and $d2Persisted.Count -eq 0) 'A refused intent reached the transport or the ledger'
    # Resolve binds what ARM reports: an identity's principal and client (recorded once, never
    # changed) and a grant's principal, role and scope (ARM IDs compare case-insensitively).
    $resolvePersisted = [Collections.Generic.List[object]]::new()
    $resolvePersist = { param($entry) $resolvePersisted.Add($entry) }.GetNewClosure()
    function New-D2Resolve([string]$Id, [string]$Type, [Collections.IDictionary]$IntentFields, [Collections.IDictionary]$ReadbackFields) {
        $intent = @{ runId = $runId; planSha256 = $d2Plan.planSha256; resourceId = $Id; resourceType = $Type; operationId = 'resolve-op'
            baseline = $false; result = 'Dispatched'; cleanupState = 'NotStarted'; desiredBodySha256 = ('d' * 64); tagsExpected = @{}
            principalId = $null; clientId = $null; roleDefinitionId = $null; scope = $null; endedAtUtc = $null }
        foreach ($key in @($IntentFields.Keys)) { $intent[$key] = $IntentFields[$key] }
        $readback = [ordered]@{ id = $Id; status = 'Present'; settled = $true; provisioningState = ''; operationId = 'resolve-op'
            planSha256 = $d2Plan.planSha256; bodySha256 = ('d' * 64); tags = @{}; principalId = $null; clientId = $null
            roleDefinitionId = $null; scope = $null }
        foreach ($key in @($ReadbackFields.Keys)) { $readback[$key] = $ReadbackFields[$key] }
        return @{ Intent = $intent; Transport = { param($request) $readback }.GetNewClosure() }
    }
    $uamiType = 'Microsoft.ManagedIdentity/userAssignedIdentities'
    $grantType = 'Microsoft.Authorization/roleAssignments'
    $p1 = New-VLiteS8FakeArmGuid 'principal|resolve-1'
    $p2 = New-VLiteS8FakeArmGuid 'principal|resolve-2'
    $c1 = New-VLiteS8FakeArmGuid 'client|resolve-1'
    $bound = @{ principalId = $p1; roleDefinitionId = $grantW0.roleDefinitionId; scope = $grantW0.scope }
    $resolved = New-D2Resolve $identityId.w0 $uamiType @{} @{ principalId = $p1; clientId = $c1 }
    $null = Resolve-VLiteS8Operation $d2Plan $resolved.Intent $resolved.Transport $resolvePersist
    Assert ($resolved.Intent.result -ceq 'Confirmed' -and $resolved.Intent.principalId -ceq $p1 -and $resolved.Intent.clientId -ceq $c1 -and
        $resolvePersisted[-1].principalId -ceq $p1 -and $resolvePersisted[-1].clientId -ceq $c1) 'Resolve did not record the identity principal and client'
    $resolved = New-D2Resolve $grantW0.id $grantType $bound @{ principalId = $p1
        roleDefinitionId = $grantW0.roleDefinitionId.ToUpperInvariant(); scope = $grantW0.scope.ToLowerInvariant() }
    $null = Resolve-VLiteS8Operation $d2Plan $resolved.Intent $resolved.Transport $resolvePersist
    Assert ($resolved.Intent.result -ceq 'Confirmed') 'ARM ID casing refused a bound grant readback'
    foreach ($case in @(
        @('identity without client', $identityId.w0, $uamiType, @{}, @{ principalId = $p1 }, 'identity readback lacks its clientId'),
        @('identity without principal', $identityId.w0, $uamiType, @{}, @{ clientId = $c1 }, 'identity readback lacks its principalId'),
        @('identity principal changed', $identityId.w0, $uamiType, @{ principalId = $p2 }, @{ principalId = $p1; clientId = $c1 }, 'identity principalId changed'),
        @('identity client changed', $identityId.w0, $uamiType, @{ clientId = $p2 }, @{ principalId = $p1; clientId = $c1 }, 'identity clientId changed'),
        @('phase-1 plan on a phase-2 create', $identityId.w0, $uamiType, @{}, @{ principalId = $p1; clientId = $c1; planSha256 = $d2Import.planSha256 }, 'foreign/conflicting readback'),
        @('phase-2 plan on the import', $registryId, 'Microsoft.ContainerRegistry/registries', @{}, @{}, 'foreign/conflicting readback'),
        @('grant to another principal', $grantW0.id, $grantType, $bound, @{ principalId = $p2; roleDefinitionId = $grantW0.roleDefinitionId; scope = $grantW0.scope }, 'role assignment principal, role or scope'),
        @('grant of another role', $grantW0.id, $grantType, $bound, @{ principalId = $p1; roleDefinitionId = "$($grantW0.roleDefinitionId)-other"; scope = $grantW0.scope }, 'role assignment principal, role or scope'),
        @('grant at another scope', $grantW0.id, $grantType, $bound, @{ principalId = $p1; roleDefinitionId = $grantW0.roleDefinitionId; scope = "$($grantW0.scope)-other" }, 'role assignment principal, role or scope')
    )) {
        $resolved = New-D2Resolve $case[1] $case[2] $case[3] $case[4]
        $before = $resolvePersisted.Count
        Refuses { Resolve-VLiteS8Operation $d2Plan $resolved.Intent $resolved.Transport $resolvePersist } $case[5]
        Assert ($resolvePersisted.Count -eq $before -and $resolved.Intent.result -ceq 'Dispatched') "Resolve recorded a refused readback: $($case[0])"
    }

    # Slice D3 (decision 25 and its D3 rulings): per-run secrets from one gateway-keygen run (a fake
    # runner here that writes what the real tool writes), injected only into the PUT bodies of the
    # apps and the driver job once every D2 operation is Confirmed.
    # New-VLiteS8Plan itself re-reads the hashed documents and the pinned tool record.
    foreach ($case in @(@('tools', 'vliteServer', 'tools\.vliteServer hash mismatch'),
        @('documents', 'gateway-config', 'documents\.gateway-config hash mismatch'))) {
        $changed = Copy-Doc $manifest
        $changed[$case[0]][$case[1]].sha256 = 'e' * 64
        Refuses { New-VLiteS8Plan $changed $scratch } $case[2]
    }
    $d3Private = Join-Path ([IO.Path]::GetTempPath()) ('vlite-s8-private-' + [guid]::NewGuid().ToString('N'))
    $null = New-Item -ItemType Directory $d3Private
    $repoRoot = (& git -C $PSScriptRoot rev-parse --show-toplevel).Trim()
    Assert ([IO.Path]::GetFullPath($repoRoot).TrimEnd('\', '/') -ieq $script:VLiteS8Repo.TrimEnd('\', '/')) "The suite's checkout $repoRoot is not the harness's"
    $forbidden = @($scratch, $repoRoot)
    function ConvertTo-D3Key([byte[]]$Bytes) { [Convert]::ToBase64String($Bytes).TrimEnd('=').Replace('+', '-').Replace('/', '_') }
    $script:D3Seed = ConvertTo-D3Key ([byte[]](0..31))
    $d3Public = ConvertTo-D3Key ([byte[]](200..231))
    Assert ((Test-VLiteS8Key32 $script:D3Seed) -and (Test-VLiteS8Key32 $d3Public)) 'Fixture keys are not 32-byte base64url'
    # gateway-keygen's bundle format: pretty JSON, sorted keys, no trailing newline.
    $script:D3Bundle = "{`n  `"delivery_generation`": 1,`n  `"keys`": [`n    {`n      `"kid`": `"s8-kid`",`n      `"public_key`": `"$d3Public`"`n    }`n  ],`n  `"schema_version`": 1`n}"
    function Get-D3Bundle([scriptblock]$Change) {
        $bundle = [ordered]@{ delivery_generation = 1; keys = @([ordered]@{ kid = 's8-kid'; public_key = $d3Public }); schema_version = 1 }
        & $Change $bundle | Out-Null
        ConvertTo-Json -InputObject $bundle -Depth 10
    }
    function Get-D3Access([string]$Directory) {
        if ([Environment]::OSVersion.Platform -ne [PlatformID]::Win32NT) { return [string][IO.File]::GetUnixFileMode($Directory) }
        $acl = Get-Acl -LiteralPath $Directory
        $rules = @($acl.GetAccessRules($true, $true, [Security.Principal.SecurityIdentifier]))
        return "protected=$($acl.AreAccessRulesProtected);" + (@($rules | ForEach-Object {
            "$($_.IdentityReference.Value):$($_.FileSystemRights):$($_.AccessControlType):$($_.InheritanceFlags):inherited=$($_.IsInherited)" }) -join ',')
    }
    $d3ExpectedAccess = 'UserRead, UserWrite, UserExecute'
    if ([Environment]::OSVersion.Platform -eq [PlatformID]::Win32NT) {
        $d3ExpectedAccess = "protected=True;$([Security.Principal.WindowsIdentity]::GetCurrent().User.Value):FullControl:Allow:ContainerInherit, ObjectInherit:inherited=False"
    }
    $script:D3Calls = [Collections.Generic.List[object]]::new()
    $script:D3Change = @{}
    $d3Runner = {
        param([string]$Tool, [string[]]$Arguments)
        $change = $script:D3Change
        $keyOut = $Arguments[[array]::IndexOf($Arguments, '--signing-key-out') + 1]
        $bundleOut = $Arguments[[array]::IndexOf($Arguments, '--public-bundle-out') + 1]
        $directory = [IO.Path]::GetDirectoryName($keyOut)
        $script:D3Calls.Add(@{ tool = $Tool; arguments = @($Arguments); directory = $directory; access = (Get-D3Access $directory)
            entries = @(Get-ChildItem -LiteralPath $directory -Force).Count })
        if ($change.Contains('exit')) { return @{ ExitCode = $change.exit; Stdout = ''; Stderr = '{"error":"output_exists: signing key"}' } }
        if ($change.Contains('seedBytes')) { [IO.File]::WriteAllBytes($keyOut, [byte[]]$change.seedBytes) }
        elseif (-not $change.Contains('noKey')) {
            $seed = "$($script:D3Seed)`n"
            if ($change.Contains('seed')) { $seed = $change.seed }
            [IO.File]::WriteAllText($keyOut, $seed, $utf8)
        }
        $bundle = $script:D3Bundle
        if ($change.Contains('bundle')) { $bundle = $change.bundle }
        [IO.File]::WriteAllText($bundleOut, $bundle, $utf8)
        $report = [ordered]@{ generation = 1; kid = $Arguments[[array]::IndexOf($Arguments, '--kid') + 1]
            public_bundle_file = $bundleOut; signing_key_file = $keyOut }
        if ($change.Contains('report')) { foreach ($key in @($change.report.Keys)) { $report[$key] = $change.report[$key] } }
        $stdout = ConvertTo-Json -InputObject $report
        if ($change.Contains('stdout')) { $stdout = $change.stdout }
        @{ ExitCode = 0; Stdout = $stdout; Stderr = '' }
    }
    function Invoke-D3Keygen($Plan = $d2Plan, [hashtable]$Change = @{}) {
        $script:D3Change = $Change
        Invoke-VLiteS8GatewayKeygen -Plan $Plan -ForbiddenRoots $forbidden -PrivateRoot $d3Private -Runner $d3Runner
    }
    $material = Invoke-D3Keygen
    Assert ($script:D3Calls.Count -eq 1) 'gateway-keygen ran other than once'
    $call = $script:D3Calls[0]
    Assert ($call.tool -ceq $d2Plan.tools.vliteServer.path -and
        $call.tool -ceq (Resolve-VLiteS8EvidencePath $scratch $manifest.tools.vliteServer.path)) 'gateway-keygen did not run the pinned tool'
    Assert (($call.arguments -join '|') -ceq (@('gateway-keygen', '--kid', 's8-kid', '--generation', '1', '--signing-key-out',
        (Join-Path $call.directory 'signing-key'), '--public-bundle-out', (Join-Path $call.directory 'public-keys.json')) -join '|')) "gateway-keygen arguments differ: $($call.arguments -join ' ')"
    Assert ([IO.Path]::GetDirectoryName($call.directory) -ceq $d3Private -and $call.entries -eq 0 -and
        (Split-Path -Leaf $call.directory) -cmatch '\Avlite-s8-keygen-[0-9a-f]{32}\z') 'gateway-keygen did not get a fresh, empty directory in the private root'
    Assert ($call.access -ceq $d3ExpectedAccess) "gateway-keygen directory is not private to the current user: $($call.access)"
    Assert (-not [IO.Directory]::Exists($call.directory) -and @(Get-ChildItem -LiteralPath $d3Private -Force).Count -eq 0) 'gateway-keygen files or directory left behind'
    Assert ((Get-VLiteS8SortedKeys $material) -ceq 'bundle,bundleSha256,generation,kid,runId,seed,toolSha256,used') "Keygen material fields differ: $(Get-VLiteS8SortedKeys $material)"
    Assert ($material.seed -ceq "$($script:D3Seed)`n" -and $material.bundle -ceq $script:D3Bundle -and $material.kid -ceq 's8-kid' -and
        $material.generation -eq 1 -and $material.runId -ceq $runId -and $material.toolSha256 -ceq $manifest.tools.vliteServer.sha256 -and
        $material.bundleSha256 -ceq (Get-VLiteS8Sha256 $utf8.GetBytes($script:D3Bundle)) -and
        $material.used -is [Collections.Generic.List[string]] -and $material.used.Count -eq 0) 'Keygen material differs from the keygen outputs'
    # Keygen stderr is secret-bearing and must never cross the error/output boundary.
    $safetyRed = [Collections.Generic.List[string]]::new()
    foreach ($liveMode in @('Image', 'Run', 'Rehearsal')) {
        $refusal = Invoke-VLiteS8Qualification $liveMode $manifest $scratch $local
        $script:Checks++
        if (($refusal.reasons -join ';') -notmatch 'exclusive resource group' -or
            $refusal.status -cne 'S8_REFUSED' -or $refusal.azureCalls -ne 0) {
            $safetyRed.Add("Exclusive RG attestation $liveMode"); Write-Output "FAIL Exclusive RG attestation $liveMode"
        }
    }
    $secretError = ''; $secretOutput = @()
    try {
        $secretOutput = @(Invoke-VLiteS8GatewayKeygen -Plan $d2Plan -ForbiddenRoots @($script:VLiteS8Repo) -PrivateRoot $d3Private -Runner {
            param($Tool, $Arguments)
            @{ ExitCode = 37; Stdout = ''; Stderr = 'synthetic-keygen-secret-37' }
        } *>&1)
    } catch {
        $secretError = ($_ | Out-String)
        Assert ($_.FullyQualifiedErrorId -match '^VLiteS8.GatewayKeygenFailed' -and $_.Exception.Data['ExitCode'] -eq 37) 'Keygen failure lacks bounded structured exit code'
    }
    $script:Checks++
    if ($secretError -notmatch 'exit 37' -or $secretError -match 'synthetic-keygen-secret-37' -or
        ($secretOutput | Out-String) -match 'synthetic-keygen-secret-37') {
        $safetyRed.Add('Secret-error qualification'); Write-Output 'FAIL Secret-error qualification'
    }
    if ($safetyRed.Count) { throw "S8 safety: $($safetyRed.Count) failing checks: $($safetyRed -join '; ')" }
    # Every keygen failure refuses, removes the directory and retries nothing.
    $pretty = { param($Value) ConvertTo-Json -InputObject $Value }
    foreach ($case in @(
        @('keygen exit 1', @{ exit = 1 }, 'gateway-keygen failed \(exit 1\): key generation refused'),
        @('no JSON report', @{ stdout = 'wrote the key' }, 'printed no JSON report'),
        @('report for another kid', @{ report = @{ kid = 'other' } }, 'report does not match its request'),
        @('report for another generation', @{ report = @{ generation = 2 } }, 'report does not match its request'),
        @('report with generation as text', @{ report = @{ generation = '1' } }, 'report does not match its request'),
        @('report naming another key file', @{ report = @{ signing_key_file = (Join-Path $d3Private 'elsewhere') } }, 'report does not match its request'),
        @('report naming another bundle file', @{ report = @{ public_bundle_file = (Join-Path $d3Private 'elsewhere') } }, 'report does not match its request'),
        @('report with an extra field', @{ report = @{ seed = 'x' } }, 'report does not match its request'),
        @('report that is an array', @{ stdout = '[1]' }, 'report does not match its request'),
        @('missing signing key', @{ noKey = $true }, 'outputs are missing or not UTF-8'),
        @('signing key not UTF-8', @{ seedBytes = [byte[]](0xc3, 0x28) }, 'outputs are missing or not UTF-8'),
        @('signing key with CRLF', @{ seed = "$($script:D3Seed)`r`n" }, 'signing key is not 43 base64url'),
        @('signing key without its newline', @{ seed = $script:D3Seed }, 'signing key is not 43 base64url'),
        @('signing key with two newlines', @{ seed = "$($script:D3Seed)`n`n" }, 'signing key is not 43 base64url'),
        @('signing key of 44 characters', @{ seed = "$($script:D3Seed)A`n" }, 'signing key is not 43 base64url'),
        @('signing key of 42 characters', @{ seed = "$($script:D3Seed.Substring(0, 42))`n" }, 'signing key is not 43 base64url'),
        @('non-canonical signing key', @{ seed = "$($script:D3Seed.Substring(0, 42))9`n" }, 'signing key is not 43 base64url'),
        @('standard base64 signing key', @{ seed = "+$($script:D3Seed.Substring(1))`n" }, 'signing key is not 43 base64url'),
        @('bundle that is not JSON', @{ bundle = 'public' }, 'public bundle is not JSON'),
        @('bundle of schema 2', @{ bundle = (Get-D3Bundle { param($b) $b.schema_version = 2 }) }, 'not schema 1 with exactly this kid'),
        @('bundle of another generation', @{ bundle = (Get-D3Bundle { param($b) $b.delivery_generation = 2 }) }, 'not schema 1 with exactly this kid'),
        @('bundle generation as text', @{ bundle = (Get-D3Bundle { param($b) $b.delivery_generation = '1' }) }, 'not schema 1 with exactly this kid'),
        @('bundle with an extra field', @{ bundle = (Get-D3Bundle { param($b) $b.signing_key = 'x' }) }, 'not schema 1 with exactly this kid'),
        @('bundle without keys', @{ bundle = (Get-D3Bundle { param($b) $b.keys = @() }) }, 'not schema 1 with exactly this kid'),
        @('bundle with two keys', @{ bundle = (Get-D3Bundle { param($b) $b.keys = @($b.keys[0], [ordered]@{ kid = 'second'; public_key = $d3Public }) }) }, 'not schema 1 with exactly this kid'),
        @('bundle for another kid', @{ bundle = (Get-D3Bundle { param($b) $b.keys[0].kid = 'other' }) }, 'not schema 1 with exactly this kid'),
        @('bundle key with an extra field', @{ bundle = (Get-D3Bundle { param($b) $b.keys[0].private_key = $script:D3Seed }) }, 'not schema 1 with exactly this kid'),
        @('bundle key not 32 bytes', @{ bundle = (Get-D3Bundle { param($b) $b.keys[0].public_key = $d3Public.Substring(0, 42) }) }, 'not schema 1 with exactly this kid'),
        @('bundle keys not an array', @{ bundle = (Get-D3Bundle { param($b) $b.keys = $b.keys[0] }) }, 'not schema 1 with exactly this kid')
    )) {
        $script:D3Calls.Clear()
        Refuses { Invoke-D3Keygen -Change $case[1] } $case[2]
        Assert ($script:D3Calls.Count -eq 1 -and -not [IO.Directory]::Exists($script:D3Calls[0].directory) -and
            @(Get-ChildItem -LiteralPath $d3Private -Force).Count -eq 0) "Keygen refusal ($($case[0])) left files behind or did not run exactly once"
    }
    # The tool must still be the pinned bytes, and the directory must be outside the evidence and
    # repository trees; neither refusal creates a directory or runs the tool.
    $changedTool = @{}
    foreach ($key in @($d2Plan.Keys)) { $changedTool[$key] = $d2Plan[$key] }
    $changedTool.tools = @{ vliteServer = @{ path = $d2Plan.tools.vliteServer.path; sha256 = ('e' * 64) } }
    $script:D3Calls.Clear()
    Refuses { Invoke-D3Keygen -Plan $changedTool } 'differs from its pinned record'
    foreach ($root in @($scratch, $scratch.ToUpperInvariant(), (Join-Path $repoRoot 'target'), $repoRoot)) {
        Refuses { Invoke-VLiteS8GatewayKeygen -Plan $d2Plan -ForbiddenRoots $forbidden -PrivateRoot $root -Runner $d3Runner } 'outside the evidence and repository trees'
    }
    Refuses { Invoke-VLiteS8GatewayKeygen -Plan $d2Plan -ForbiddenRoots @(' ') -PrivateRoot $d3Private -Runner $d3Runner } 'outside the evidence and repository trees'
    Assert ($script:D3Calls.Count -eq 0 -and @(Get-ChildItem -LiteralPath $scratch -Filter 'vlite-s8-keygen-*').Count -eq 0 -and
        @(Get-ChildItem -LiteralPath $d3Private -Force).Count -eq 0) 'A refused keygen ran the tool or created its directory'
    # A directory that cannot be removed refuses the run, even after a good keygen.
    Refuses { Invoke-VLiteS8GatewayKeygen -Plan $d2Plan -ForbiddenRoots $forbidden -PrivateRoot $d3Private -Runner $d3Runner -Remove { param($Path) throw 'access denied' } } 'was not removed; the run refuses: access denied'
    Refuses { Invoke-VLiteS8GatewayKeygen -Plan $d2Plan -ForbiddenRoots $forbidden -PrivateRoot $d3Private -Runner $d3Runner -Remove { param($Path) } } 'was not removed; the run refuses'
    Assert (@(Get-ChildItem -LiteralPath $d3Private -Force).Count -eq 2) 'The unremovable keygen directories were not left for the test to see'
    Get-ChildItem -LiteralPath $d3Private -Force | Remove-Item -Recurse -Force
    # The private directory is new, under an existing parent that is not a link.
    $existing = Join-Path $d3Private 'existing'
    $null = New-Item -ItemType Directory $existing
    Refuses { New-VLiteS8PrivateDirectory $existing } 'already exists'
    Refuses { New-VLiteS8PrivateDirectory (Join-Path $d3Private 'missing\child') } 'needs an existing parent'
    if ([Environment]::OSVersion.Platform -eq [PlatformID]::Win32NT) {
        $junction = Join-Path $d3Private 'junction'
        $null = New-Item -ItemType Junction -Path $junction -Target $existing
        Refuses { New-VLiteS8PrivateDirectory (Join-Path $junction 'child') } 'not a link or junction'
        Assert (@(Get-ChildItem -LiteralPath $existing -Force).Count -eq 0) 'A private directory was created through a junction'
        [IO.Directory]::Delete($junction)
    }
    [IO.Directory]::Delete($existing)

    # Secret values: exactly each role's set; client_id is the role identity's, added to its targets.
    $clientW0 = New-VLiteS8FakeArmGuid 'client|values-w0'
    # Section 8: w0's capacity file exists only once phase 2 generated it from drv's probe; until then w0 has no values.
    Refuses { Get-VLiteS8SecretValues $d2Plan 'w0' $material $clientW0 } ('(?-i)\A' + [regex]::Escape($script:VLiteS8CapacityFileMissing) + '\z')
    $d3CapacityText = '{"schema":"vlite.writer-image-capacity/1","fixture":"d3"}' + "`n"
    foreach ($blank in @('', $null, 7)) {
        $material.writerImageCapacity = $blank
        Refuses { Get-VLiteS8SecretValues $d2Plan 'w0' $material $clientW0 } ('(?-i)\A' + [regex]::Escape($script:VLiteS8CapacityFileMissing) + '\z')
    }
    $material.writerImageCapacity = $d3CapacityText
    $values = Get-VLiteS8SecretValues $d2Plan 'w0' $material $clientW0
    Assert ((@($values.Keys) -join ',') -ceq ($script:VLiteS8SecretNames.w0 -join ',')) 'w0 values are not its secret set'
    Assert ($values['writer-image-capacity-g1'] -ceq $d3CapacityText) 'w0''s capacity value is not the generated file''s exact text'
    Assert ($values['verify-g1'] -ceq $material.bundle -and $values['archive-policy-g1'] -ceq $d2Plan.documents['archive-policy'].text -and
        $values['backend-trust-g1'] -ceq $d2Plan.documents['backend-trust'].text) 'w0 values are not the bundle and the hashed documents'
    Assert ($values['archive-policy-g1'] -ceq [IO.File]::ReadAllText((Resolve-VLiteS8EvidencePath $scratch $manifest.configurations.budget.path))) 'The archive policy value is not the exact hashed record'
    foreach ($pair in @(@('control-target-g1', 'account,auth,client_id,container,prefix', 's8-control'),
        @('archive-target-g1', 'account,auth,client_id,container,coordination_container,prefix', 's8-data'))) {
        $target = ConvertFrom-VLiteS8Json $values[$pair[0]]
        Assert ((Get-VLiteS8SortedKeys $target) -ceq $pair[1] -and $target.client_id -ceq $clientW0 -and $target.container -ceq $pair[2] -and
            $target.account -ceq "vhas8$runId" -and $target.auth -ceq 'managed_identity') "$($pair[0]) does not carry the role's client ID: $($values[$pair[0]])"
    }
    $gwValues = Get-VLiteS8SecretValues $d2Plan 'gw' $material $clientW0
    Assert ((@($gwValues.Keys) -join ',') -ceq ($script:VLiteS8SecretNames.gw -join ',') -and $gwValues['gw-seed-g1'] -ceq $material.seed -and
        $gwValues['gateway-config-g1'] -ceq $d2Plan.documents['gateway-config'].text -and $gwValues['verify-g1'] -ceq $material.bundle) 'gw values differ'
    # Decision 35(h) ruling 3: the closed sets are decision 25 ruling 1's, with exactly archive-policy-g1 added to drv's,
    # because its seed step's seed-publish requires --archive-policy-file. Its bytes are w0's: the one hashed
    # configurations.budget record, which carries no credential field (Assert-VLiteS8ArchivePolicy). Decision 41 ruling 1:
    # drv's grows by evidence-target-g1, which every drv step after the checkpoint reads its request with. Section 8: w0's
    # grows by writer-image-capacity-g1, its measured capacity file, as templates.ps1's generation-1 writer projects it.
    Assert (($script:VLiteS8SecretNames.drv -join ',') -ceq 'archive-policy-g1,archive-target-g1,control-target-g1,evidence-target-g1' -and
        ($script:VLiteS8SecretNames.w0 -join ',') -ceq 'archive-policy-g1,archive-target-g1,backend-trust-g1,control-target-g1,verify-g1,writer-image-capacity-g1' -and
        ($script:VLiteS8SecretNames.gw -join ',') -ceq 'control-target-g1,gateway-config-g1,gw-seed-g1,verify-g1' -and
        $script:VLiteS8SecretFiles['evidence-target-g1'] -ceq 'evidence-target.json' -and
        $script:VLiteS8SecretFiles['writer-image-capacity-g1'] -ceq 'writer-image-capacity.json') ('The closed secret sets are not decision 25 ' +
        'ruling 1''s with exactly archive-policy-g1 (decision 35(h) ruling 3: seed-publish requires --archive-policy-file) and ' +
        'evidence-target-g1, projected as evidence-target.json (decision 41 ruling 1), added to drv''s, and writer-image-capacity-g1, ' +
        'projected as writer-image-capacity.json (section 8), added to w0''s')
    $drvValues = Get-VLiteS8SecretValues $d2Plan 'drv' $material $clientW0
    Assert ((@($drvValues.Keys) -join ',') -ceq 'archive-policy-g1,archive-target-g1,control-target-g1,evidence-target-g1') 'drv values differ'
    Assert ($drvValues['archive-policy-g1'] -ceq $values['archive-policy-g1'] -and
        $drvValues['archive-policy-g1'] -ceq [IO.File]::ReadAllText((Resolve-VLiteS8EvidencePath $scratch $manifest.configurations.budget.path))) 'drv''s archive policy is not w0''s exact bytes, the hashed configurations.budget record'
    # HW4-09: drv's fourth file is the other targets' non-secret shape, the run account's evidence container under the
    # evidence prefix by managed identity, with drv's client ID and no key, SAS or endpoint; a target carrying a key,
    # naming another container or without a valid prefix refuses.
    Assert ($drvValues['evidence-target-g1'] -ceq ('{"account":"vhas8' + $runId + '","auth":"managed_identity","client_id":"' + $clientW0 +
        '","container":"s8-evidence","prefix":"s8/"}')) "drv's evidence target is not the run's evidence container under its prefix: $($drvValues['evidence-target-g1'])"
    $hwTarget = [ordered]@{ account = "vhas8$runId"; auth = 'managed_identity'; container = 's8-evidence'; prefix = 's8/' }
    foreach ($case in @(@{ key = 'account_key'; value = 'c2VjcmV0' }, @{ key = 'sas'; value = 'sv=2023-11-03' }, @{ key = 'endpoint'; value = "https://vhas8$runId.blob.core.windows.net" })) {
        $bad = Copy-Doc $hwTarget
        $bad[$case.key] = $case.value
        Refuses { Assert-VLiteS8Target $bad 'the evidence target' "vhas8$runId" 's8-evidence' '' } 'the evidence target must hold exactly account,auth,container,prefix'
    }
    foreach ($change in @(@{ container = 's8-data' }, @{ container = 's8-control' }, @{ account = 'vhas8aaaaaaaaaaaa' }, @{ auth = 'shared_key' })) {
        $bad = Copy-Doc $hwTarget
        foreach ($key in $change.Keys) { $bad[$key] = $change[$key] }
        Refuses { Assert-VLiteS8Target $bad 'the evidence target' "vhas8$runId" 's8-evidence' '' } 'the evidence target must name the run account'
    }
    $hwPrefix = $script:VLiteS8EvidencePrefix
    try {
        foreach ($prefix in @('', 's8', '/s8/', 's8//')) {
            $script:VLiteS8EvidencePrefix = $prefix
            Refuses { Get-VLiteS8SecretValues $d2Plan 'drv' $material $clientW0 } 'the evidence target prefix is not a valid blob prefix'
        }
    } finally { $script:VLiteS8EvidencePrefix = $hwPrefix }
    # F2e ruling 1: the absent reader's secret set, and with it its reader.json projection, is dropped.
    # Decision 35(h): so is the deferred second writer's, so the sets are exactly w0's, gw's and drv's.
    Assert ((Get-VLiteS8SortedKeys $script:VLiteS8SecretNames) -ceq 'drv,gw,w0') "The secret sets are not exactly drv's, gw's and w0's: $(Get-VLiteS8SortedKeys $script:VLiteS8SecretNames)"
    Assert (-not $script:VLiteS8SecretNames.ContainsKey('rd') -and @($script:VLiteS8SecretFiles.Values) -cnotcontains 'reader.json' -and
        -not $script:VLiteS8SecretFiles.ContainsKey('reader-config-g1')) 'The absent reader''s secret set or its reader.json projection is still defined'
    Assert (-not $script:VLiteS8SecretNames.ContainsKey('w1')) 'The deferred second writer''s secret set is still defined (decision 35(h))'
    foreach ($role in 'w0', 'drv') {
        Assert (-not ((Get-VLiteS8SecretValues $d2Plan $role $material $clientW0).Values -ccontains $material.seed)) "$role received the gateway seed"
    }
    $otherMaterial = [ordered]@{}
    foreach ($key in @($material.Keys)) { $otherMaterial[$key] = $material[$key] }
    $otherMaterial.runId = 'aaaaaaaaaaaa'
    foreach ($case in @(
        @('rd', $material, $clientW0, 'reader app is absent by decision 32'),
        @('w1', $material, $clientW0, $deferredSecrets),
        @('w2', $material, $clientW0, 'no secret set for w2'),
        @('w0', $otherMaterial, $clientW0, "this run's in-memory keygen material"),
        @('w0', $null, $clientW0, "this run's in-memory keygen material"),
        @('w0', $material, 'not-a-guid', "identity's client ID"),
        @('w0', $material, '', "identity's client ID")
    )) {
        Refuses { Get-VLiteS8SecretValues $d2Plan $case[0] $case[1] $case[2] } $case[3]
    }

    # The create gate for apps: the PUT body is still derived from the plan; the injection only
    # adds values, from this run's material, for an intent the caller's ledger really holds.
    $gateLedger = [Collections.Generic.List[object]]::new()
    $gateLedger.Add(@{ resourceId = $identityId.w0; result = 'Confirmed'; cleanupState = 'NotStarted'; clientId = $clientW0 })
    $appEntry = Get-VLiteS8OwnedEntry $d2Plan $appId.w0
    $appBodies = Get-VLiteS8AppBodies $d2Plan $appEntry $gateLedger $material
    Assert (@($appBodies.hashed.properties.configuration.secrets | Where-Object { (Get-VLiteS8SortedKeys $_) -cne 'name' }).Count -eq 0) 'The hashed app body carries secret values'
    Assert ((@($appBodies.full.properties.configuration.secrets | ForEach-Object { $_.value }) -join "`n") -ceq
        (@($script:VLiteS8SecretNames.w0 | ForEach-Object { (Get-VLiteS8SecretValues $d2Plan 'w0' $material $clientW0)[$_] }) -join "`n")) 'The full app body does not carry exactly its values'
    $appIntent = @{ runId = $runId; planSha256 = $d2Plan.planSha256; resourceId = $appId.w0; operationId = 'gate-app'; baseline = $false
        result = 'Dispatched'; cleanupState = 'NotStarted'; principalId = $null; desiredBodySha256 = (Get-VLiteS8BodySha256 $appBodies.hashed) }
    $gateLedger.Add($appIntent)
    $injection = @{ material = $material; ledger = $gateLedger }
    $null = Invoke-VLiteS8Transport Transport $gateRecord @{ action = 'CreateExact'; id = $appId.w0; body = '{"location":"eastus"}' } $d2Plan $appIntent $injection
    $gateBody = ConvertFrom-VLiteS8Json $gateCalls[0].body
    Assert ($gateCalls.Count -eq 1 -and $gateBody.location -ceq 'westus2' -and $gateBody.tags.vliteMeasurementOperation -ceq 'gate-app' -and
        $gateBody.properties.configuration.secrets[0].value -ceq $d2Plan.documents['archive-policy'].text) 'The app gate did not send the plan body with its values'
    $gateCalls.Clear()
    $foreignLedger = [Collections.Generic.List[object]]::new()
    foreach ($record in $gateLedger) { $foreignLedger.Add((Copy-Doc $record)) }
    foreach ($case in @(
        @('a ledger without the intent', $appIntent, @{ material = $material; ledger = $foreignLedger }, 'injection ledger must hold this dispatched intent'),
        @('a ledger that is not a list', $appIntent, @{ material = $material; ledger = @($gateLedger) }, 'injection ledger must hold this dispatched intent'),
        @('material of another run', $appIntent, @{ material = $otherMaterial; ledger = $gateLedger }, "this run's in-memory keygen material"),
        @('no material', $appIntent, @{ ledger = $gateLedger }, "this run's in-memory keygen material")
    )) {
        Refuses { Invoke-VLiteS8Transport Transport $gateRecord @{ action = 'CreateExact'; id = $appId.w0 } $d2Plan $case[1] $case[2] } $case[3]
    }
    $appIntent.desiredBodySha256 = 'e' * 64
    Refuses { Invoke-VLiteS8Transport Transport $gateRecord @{ action = 'CreateExact'; id = $appId.w0 } $d2Plan $appIntent $injection } 'differs from the ledger desired body'
    foreach ($identityRecord in @(
        @{ resourceId = $identityId.w0; result = 'Unknown'; cleanupState = 'NotStarted'; clientId = $clientW0 },
        @{ resourceId = $identityId.w0; result = 'Confirmed'; cleanupState = 'Dispatched'; clientId = $clientW0 },
        @{ resourceId = $identityId.w0; result = 'Confirmed'; cleanupState = 'NotStarted'; clientId = $null },
        @{ resourceId = $identityId.gw; result = 'Confirmed'; cleanupState = 'NotStarted'; clientId = $clientW0 }
    )) {
        $identityLedger = [Collections.Generic.List[object]]::new()
        $identityLedger.Add($identityRecord)
        Refuses { Get-VLiteS8AppBodies $d2Plan $appEntry $identityLedger $material } 'w0 identity not ledger-confirmed with its client ID'
        Refuses { Invoke-VLiteS8Create $d2Plan $identityLedger $appEntry $gateRecord $recordPersist -Injection @{ material = $material; ledger = $identityLedger } } 'w0 identity not ledger-confirmed'
    }
    # Decision 32 and F2f: the plan owns no reader app, and an app entry for rd still refuses.
    Refuses { Get-VLiteS8OwnedEntry $d2Plan $absentReader.app } 'ID is not exact plan-owned'
    $readerEntry = @{ id = $absentReader.app; type = 'Microsoft.App/containerApps'; name = "vha-s8-$runId-rd"; parentId = $rg; role = 'rd' }
    Refuses { Get-VLiteS8AppBodies $d2Plan $readerEntry $gateLedger $material } 'reader app is absent by decision 32'
    # Decision 35(h): nor a second writer's app, and an app entry for w1 refuses as deferred.
    Refuses { Get-VLiteS8OwnedEntry $d2Plan $deferredWriter.app } 'ID is not exact plan-owned'
    $writerEntry = @{ id = $deferredWriter.app; type = 'Microsoft.App/containerApps'; name = "vha-s8-$runId-w1"; parentId = $rg; role = 'w1' }
    Refuses { Get-VLiteS8AppBodies $d2Plan $writerEntry $gateLedger $material } $deferredApp
    Refuses { Get-VLiteS8AppBodies $d2Plan (Get-VLiteS8OwnedEntry $d2Plan $identityId.w0) $gateLedger $material } 'not an app or the driver job'
    Refuses { Invoke-VLiteS8Create $d2Plan $gateLedger $appEntry $gateRecord $recordPersist } 'needs the per-run secret injection'
    Assert ($gateCalls.Count -eq 0 -and $d2Persisted.Count -eq 0) 'A refused app create reached the transport or the ledger'

    # Provisioning over the fake ARM, after D2, in the caller's order (the writer, driver, gateway last).
    $d3 = New-D2Run 'd3-provision'
    Invoke-VLiteS8Provision $d2Plan $d3.Ledger $d3.Transport $d3.Persist
    $d3D2 = [Collections.Generic.List[object]]::new()
    foreach ($record in $d3.Ledger) { $d3D2.Add($record) }
    $d3Material = Invoke-D3Keygen
    $d3Seed = $script:D3Seed
    $d3Writes = @($d3.Arm.Requests | Where-Object { $_.method -cne 'GET' }).Count
    foreach ($case in @(
        @(@('rd'), $d3Material, 'reader app is absent by decision 32'),
        @(@('w0', 'rd'), $d3Material, 'reader app is absent by decision 32'),
        # Decision 35(h): provisioning refuses the deferred second writer by name.
        @(@('w1'), $d3Material, $deferredApp),
        @(@('w0', 'w1'), $d3Material, $deferredApp),
        @(@('w2'), $d3Material, 'app roles are w0, gw and drv'),
        @(@('w0', 'w0'), $d3Material, 'each at most once'),
        @(@('w0'), $otherMaterial, "this run's in-memory keygen material"),
        @(@('w0'), $null, "this run's in-memory keygen material"),
        # Section 8 (F2d ruling 3): w0 is never created before phase 2 generated its capacity file.
        @(@('w0'), $d3Material, ('(?-i)\A' + [regex]::Escape($script:VLiteS8CapacityFileMissing) + '\z'))
    )) {
        Refuses { Invoke-VLiteS8ProvisionApps $d2Plan $d3.Ledger $case[0] $case[1] $d3.Transport $d3.Persist } $case[2]
    }
    $d3Material.writerImageCapacity = $d3CapacityText
    $listless = [ordered]@{}
    foreach ($key in @($d3Material.Keys)) { $listless[$key] = $d3Material[$key] }
    $listless.used = @()
    Refuses { Invoke-VLiteS8ProvisionApps $d2Plan $d3.Ledger @('w0') $listless $d3.Transport $d3.Persist } "this run's in-memory keygen material"
    foreach ($missing in @($d3D2[0].resourceId, $d3D2[-1].resourceId)) {
        $partial = [Collections.Generic.List[object]]::new()
        foreach ($record in $d3D2) { if ($record.resourceId -cne $missing) { $partial.Add($record) } }
        Refuses { Invoke-VLiteS8ProvisionApps $d2Plan $partial @('w0') $d3Material $d3.Transport $d3.Persist } 'apps wait for every slice-D2 resource and grant'
    }
    Assert (@($d3.Arm.Requests | Where-Object { $_.method -cne 'GET' }).Count -eq $d3Writes -and $d3.Ledger.Count -eq $d3D2.Count -and
        $d3Material.used.Count -eq 0) 'A refused app provisioning wrote, entered the ledger or marked material used'
    $d3Order = @('w0', 'drv', 'gw')
    $d3Ids = @(foreach ($role in $d3Order) { if ($role -ceq 'drv') { $jobId } else { $appId[$role] } })
    $d3Output = @(Invoke-VLiteS8ProvisionApps $d2Plan $d3.Ledger $d3Order $d3Material $d3.Transport $d3.Persist *>&1)
    Assert ($d3Output.Count -eq 1 -and $d3Output[0] -is [Collections.IDictionary]) "App provisioning wrote other output: $($d3Output | Out-String)"
    $evidence = $d3Output[0]
    Assert ((@($d3.Ledger | Select-Object -Skip $d3D2.Count | ForEach-Object { "$($_.resourceId)|$($_.result)|$($_.cleanupState)" }) -join "`n") -ceq
        (@($d3Ids | ForEach-Object { "$_|Confirmed|NotStarted" }) -join "`n")) 'Apps were not created and confirmed in the caller order'
    Assert ((@($d3.Puts | Select-Object -Skip ($d3.Puts.Count - 3)) -join "`n") -ceq (@($d3Ids | ForEach-Object { "Dispatched|$_|$_" }) -join "`n")) 'An app PUT went out without its flushed Dispatched record'
    Assert ((@($d3Material.used) -join "`n") -ceq ($d3Ids -join "`n")) 'The material does not record the apps it was injected into'
    $d3History = @{}
    foreach ($line in [IO.File]::ReadAllLines($d3.Path)) {
        $entry = ConvertFrom-VLiteS8Json $line
        $d3History[$entry.resourceId] = @($d3History[$entry.resourceId] | Where-Object { $_ }) + @($entry.result)
    }
    foreach ($id in $d3Ids) {
        $expected = if ($id -ceq $jobId) { 'Planned,Dispatched,Dispatched,Dispatched,Confirmed,Confirmed' } else { 'Planned,Dispatched,Confirmed' }
        Assert (($d3History[$id] -join ',') -ceq $expected) "Ledger history of $id differs: $($d3History[$id] -join ',')"
    }
    $appPuts = @($d3.Arm.Requests | Where-Object { $_.method -ceq 'PUT' -and $_.path.Substring(0, $_.path.IndexOf('?')) -cin $d3Ids })
    Assert ($appPuts.Count -eq 3) 'Not one PUT per app'
    $seedPuts = @($d3.Arm.Requests | Where-Object { $null -ne $_.body -and $_.body.Contains($d3Seed) })
    Assert ($seedPuts.Count -eq 1 -and $seedPuts[0].method -ceq 'PUT' -and $seedPuts[0].path.StartsWith("$($appId.gw)?", [StringComparison]::Ordinal)) 'The seed went somewhere other than the gw PUT body'
    foreach ($request in $appPuts) {
        $id = $request.path.Substring(0, $request.path.IndexOf('?'))
        $role = $d3Order[[array]::IndexOf($d3Ids, $id)]
        $op = Get-D2Op $d3 $id
        $client = (Get-D2Op $d3 $identityId[$role]).clientId
        $body = ConvertFrom-VLiteS8Json $request.body
        Assert ($request.body -ceq (ConvertTo-VLiteS8Canonical $body)) "PUT body is not canonical JSON: $role"
        Assert ($request.path -ceq "$($id)?api-version=$($op.apiVersion)" -and $op.operationId -ceq $(if ($role -ceq 'drv') { 'create-job-drv' } else { "create-app-$role" })) "App operation differs: $role"
        Assert ((ConvertTo-VLiteS8Canonical $body.properties.configuration.registries) -ceq
            (ConvertTo-VLiteS8Canonical @([ordered]@{ identity = $identityId[$role]; server = $login }))) "$role does not pull from the run ACR with its own identity"
        # L3-N1: the body's own tags are templates.ps1's four, beside the three run tags and three markers.
        $templateRoles = @{ w0 = 'writer'; gw = 'gateway'; drv = 'worker' }
        Assert ($body.tags.vliteHaRole -ceq $templateRoles[$role] -and $body.tags.vliteHaDeployment -ceq 'deployment-1' -and
            $body.tags.vliteMeasurement -ceq $runId -and $body.tags.vliteMeasurementOwner -ceq 'ha-harness' -and
            $body.tags.vliteMeasurementExpires -ceq $d2Plan.expires -and $body.tags.vliteMeasurementOperation -ceq $op.operationId -and
            $body.tags.vliteMeasurementPlan -ceq $d2Plan.planSha256 -and $body.tags.vliteMeasurementBody -ceq $op.desiredBodySha256 -and
            @($body.tags.Keys).Count -eq 10) "$role tags differ"
        $sent = [ordered]@{}
        foreach ($secret in $body.properties.configuration.secrets) {
            Assert ((Get-VLiteS8SortedKeys $secret) -ceq 'name,value' -and $secret.value -is [string]) "$role secret $($secret.name) has no value"
            $sent[$secret.name] = $secret.value
        }
        Assert ((@($sent.Keys) -join ',') -ceq ($script:VLiteS8SecretNames[$role] -join ',')) "$role secrets are not its set"
        Assert ((ConvertTo-VLiteS8Canonical $sent) -ceq (ConvertTo-VLiteS8Canonical (Get-VLiteS8SecretValues $d2Plan $role $d3Material $client))) "$role values are not its own (client ID $client)"
        if ($sent.Contains('verify-g1')) {
            Assert ((Get-VLiteS8Sha256 $utf8.GetBytes($sent['verify-g1'])) -ceq $evidence.verifyBundleSha256) "$role did not get the recorded bundle"
        }
        foreach ($key in 'control-target-g1', 'archive-target-g1', 'evidence-target-g1') {
            if ($sent.Contains($key)) { Assert ((ConvertFrom-VLiteS8Json $sent[$key]).client_id -ceq $client) "$role $key is not bound to its own identity" }
        }
        # The ledger hash is the redacted body: no markers, no values.
        $unmarked = Copy-Doc $body
        foreach ($key in $markerKeys) { $unmarked.tags.Remove($key) }
        foreach ($secret in $unmarked.properties.configuration.secrets) { $secret.Remove('value') }
        Assert ((Get-VLiteS8Sha256 $utf8.GetBytes((ConvertTo-VLiteS8Canonical $unmarked))) -ceq $op.desiredBodySha256) "Ledger body hash is not the redacted PUT body: $role"
        $admitted = Read-VLiteS8RecordJson $scratch $manifest.bodies[$role] "bodies.$role"
        $unmarked.tags = $admitted.tags
        $unmarked.properties.configuration.Remove('registries')
        Assert ((ConvertTo-VLiteS8Canonical $unmarked) -ceq (ConvertTo-VLiteS8Canonical $admitted)) "$role PUT is not its admitted body plus the harness bindings"
    }
    $expectedEvidence = [ordered]@{ schema = 'vlite.s8-secret-injection/1'; runId = $runId
        generator = [ordered]@{ harness = 'vlite-s8-secrets/1'; tool = 'vlite-server gateway-keygen'; toolSha256 = $manifest.tools.vliteServer.sha256 }
        kid = 's8-kid'; generation = 1; verifyBundleSha256 = (Get-VLiteS8Sha256 $utf8.GetBytes($script:D3Bundle))
        apps = [ordered]@{ w0 = [ordered]@{ count = 6; names = $script:VLiteS8SecretNames.w0 }
            drv = [ordered]@{ count = 4; names = $script:VLiteS8SecretNames.drv }; gw = [ordered]@{ count = 4; names = $script:VLiteS8SecretNames.gw } } }
    Assert ((ConvertTo-VLiteS8Canonical $evidence) -ceq (ConvertTo-VLiteS8Canonical $expectedEvidence)) "Injection evidence differs: $(ConvertTo-VLiteS8Canonical $evidence)"
    # The seed exists only in memory and the gw PUT: not in the ledger, its file, the evidence,
    # the output, or what ARM returns.
    foreach ($pair in @(@('ledger file', [IO.File]::ReadAllText($d3.Path)), @('ledger', (ConvertTo-VLiteS8Canonical @($d3.Ledger))),
        @('evidence', (ConvertTo-VLiteS8Canonical $evidence)), @('output', ($d3Output | Out-String)),
        @('ARM responses', ((& $d3.Arm.Send 'GET' "$($appId.gw)?api-version=2024-03-01" $null).Body)))) {
        Assert (-not $pair[1].Contains($d3Seed) -and -not $pair[1].Contains($d3Seed.Substring(0, 16))) "The seed reached the $($pair[0])"
    }
    # Within this process the same material skips what exists; another process's material refuses
    # (app creation never resumes), from memory or from the ledger file.
    $before = $d3.Arm.Requests.Count
    $again = Invoke-VLiteS8ProvisionApps $d2Plan $d3.Ledger @('w0') $d3Material $d3.Transport $d3.Persist
    Assert (@($d3.Arm.Requests | Select-Object -Skip $before | Where-Object { $_.method -cne 'GET' }).Count -eq 0 -and $d3Material.used.Count -eq 3 -and
        (Get-VLiteS8SortedKeys $again.apps) -ceq 'w0') 'Same-process provisioning recreated an app'
    $secondMaterial = Invoke-D3Keygen
    Refuses { Invoke-VLiteS8ProvisionApps $d2Plan $d3.Ledger @('w0') $secondMaterial $d3.Transport $d3.Persist } "another process's keygen material; app creation never resumes"
    Refuses { Invoke-VLiteS8ProvisionApps $d2Plan (Read-VLiteS8Ledger $d3.Path $d2Plan) @('gw') $secondMaterial $d3.Transport $d3.Persist } "another process's keygen material"
    Assert ($secondMaterial.used.Count -eq 0 -and @($d3.Arm.Requests | Select-Object -Skip $before | Where-Object { $_.method -cne 'GET' }).Count -eq 0) 'Another process resumed app creation'
    Remove-VLiteS8Run $d2Plan $d3.Ledger $d3.Baseline $d3.Transport $d2Cleanup $d3.Persist
    Assert (@($d3.Ledger | Where-Object { $_.result -cne 'Absent' -or $_.cleanupState -cne 'Confirmed' }).Count -eq 0) 'Cleanup left a provisioned app'
    Assert ((ConvertTo-VLiteS8Canonical (Test-VLiteS8Postflight $d2Plan $d3.Baseline $d3.Ledger $d3.Transport)) -ceq
        '{"managedGroups":1,"resources":7,"roleAssignments":0,"tagged":0}') 'The app run did not clean up to 7/0/1/0'
    Assert (@($d3.Arm.Items.Keys | Where-Object { $_ -cin $d2Owned }).Count -eq 0) 'A run resource remains in the fake ARM'
    # A failed gw PUT is Unknown and stops the run; the error carries ARM's code, never the seed,
    # even when ARM echoes it, and nothing replays.
    $d3Fault = New-D2Run 'd3-fault'
    Invoke-VLiteS8Provision $d2Plan $d3Fault.Ledger $d3Fault.Transport $d3Fault.Persist
    $faultMaterial = Invoke-D3Keygen
    $faultMaterial.writerImageCapacity = $d3CapacityText
    $d3Fault.Arm.Faults.Add(@{ method = 'PUT'; path = "$($appId.gw)?*"; status = 500; times = 1
        body = (ConvertTo-Json -Compress -InputObject @{ error = @{ code = 'InternalServerError'; message = "rejected secret $d3Seed" } }) })
    $faultMessage = ''
    try { Invoke-VLiteS8ProvisionApps $d2Plan $d3Fault.Ledger @('w0', 'gw') $faultMaterial $d3Fault.Transport $d3Fault.Persist *>&1 | Out-Null }
    catch { $faultMessage = $_.Exception.Message + "`n" + ($_ | Out-String) }
    Assert ($faultMessage -match 'is Unknown; no retry: CreateExact failed: HTTP 500 InternalServerError') "The gw fault was not an Unknown create: $faultMessage"
    Assert (-not $faultMessage.Contains($d3Seed) -and -not [IO.File]::ReadAllText($d3Fault.Path).Contains($d3Seed)) 'The seed leaked into the failure or the ledger'
    Assert ((Get-D2Op $d3Fault $appId.gw).result -ceq 'Unknown' -and (Get-D2Op $d3Fault $appId.w0).result -ceq 'Confirmed') 'The gw fault was not recorded Unknown after a confirmed w0'
    Refuses { Invoke-VLiteS8ProvisionApps $d2Plan $d3Fault.Ledger @('gw') $faultMaterial $d3Fault.Transport $d3Fault.Persist } 'never replays'
    Assert (@($d3Fault.Arm.Requests | Where-Object { $_.method -ceq 'PUT' -and $_.path.StartsWith("$($appId.gw)?", [StringComparison]::Ordinal) }).Count -eq 1) 'The unknown gw create was replayed'

    # Slice E1 (D3 ruling 1): the harness builds vlite-server from candidateSha itself. Admission
    # takes only its own receipt of this run's build, of exactly the pinned binary.
    $toolBuildPath = Join-Path $scratch "$toolRelative/build.json"
    function Test-ToolBuildMutation([string]$Name, [scriptblock]$Change, [string]$Pattern, [switch]$Admit) {
        $copy = Copy-Doc $manifest
        $build = Copy-Doc $toolBuild
        & $Change $build $copy | Out-Null
        $original = [IO.File]::ReadAllBytes($toolBuildPath)
        try {
            $copy.tools.vliteServerBuild = Write-JsonRecord "$toolRelative/build.json" $build
            $result = Test-VLiteS8Inputs $copy $scratch $local
        } finally { [IO.File]::WriteAllBytes($toolBuildPath, $original) }
        if ($Admit) { Assert $result.Valid "$Name refused: $($result.Reasons -join '; ')"; return }
        Assert (-not $result.Valid) "Tool build receipt admitted: $Name"
        Assert (($result.Reasons -join '; ') -match $Pattern) "$Name refused for the wrong reason: $($result.Reasons -join '; ')"
    }
    Test-ToolBuildMutation 'an unknown receipt field' { param($b) $b.rustflags = '-C opt-level=0' } 'must hold exactly'
    Test-ToolBuildMutation 'a missing receipt field' { param($b) $b.Remove('cargo') } 'must hold exactly'
    Test-ToolBuildMutation 'receipt schema 1' { param($b) $b.schema = 'vlite.s8-tool-build/1' } 'unknown tool build receipt schema'
    Test-ToolBuildMutation 'receipt schema 2 (no binaryToolchain)' { param($b) $b.schema = 'vlite.s8-tool-build/2'; $b.Remove('binaryToolchain') } 'must hold exactly'
    Test-ToolBuildMutation 'receipt schema 2' { param($b) $b.schema = 'vlite.s8-tool-build/2' } 'unknown tool build receipt schema'
    # Ruling (b), C toolchain: the receipt's toolchain is the one the pinned binary carries.
    Test-ToolBuildMutation 'a toolchain the pinned binary does not carry' { param($b) $b.binaryToolchain = [ordered]@{ format = 'pe'; linker = '14.51'; tools = @() } } 'binaryToolchain is not the toolchain the pinned binary carries'
    Test-ToolBuildMutation 'a toolchain as text' { param($b) $b.binaryToolchain = 'none' } 'binaryToolchain is not the toolchain the pinned binary carries'
    Test-ToolBuildMutation 'another run' { param($b) $b.runId = 'aaaaaaaaaaaa' } "not this run's build of candidateSha"
    Test-ToolBuildMutation 'another candidate' { param($b) $b.candidateSha = 'e' * 40 } "not this run's build of candidateSha"
    Test-ToolBuildMutation 'a worktree at another commit' { param($b) $b.worktreeHead = 'e' * 40 } "not this run's build of candidateSha"
    Test-ToolBuildMutation 'a build without --locked' { param($b) $b.command = @($b.command | Where-Object { $_ -cne '--locked' }) } 'command is not the pinned build'
    Test-ToolBuildMutation 'a debug build' { param($b) $b.command = @($b.command | Where-Object { $_ -cne '--release' }) } 'command is not the pinned build'
    Test-ToolBuildMutation 'a barrier-feature build' { param($b) $b.command[5] = 'server,ha-fault-barriers' } 'command is not the pinned build'
    Test-ToolBuildMutation 'a command into another target' { param($b) $b.command[9] = Join-Path $env:TEMP 'elsewhere\target' } 'command is not the pinned build'
    Test-ToolBuildMutation 'a command that is one string' { param($b) $b.command = $b.command -join "`n" } 'command is not the pinned build'
    Test-ToolBuildMutation 'another run''s target directory' { param($b) $b.targetDir = $b.targetDir.Replace("vlite-s8-build-$runId", 'vlite-s8-build-aaaaaaaaaaaa'); $b.command[9] = $b.targetDir } 'targetDir is not a fresh run-owned build directory'
    Test-ToolBuildMutation 'a relative target directory' { param($b) $b.targetDir = "vlite-s8-build-$runId-$('0' * 32)\target"; $b.command[9] = $b.targetDir } 'targetDir is not a fresh run-owned build directory'
    Test-ToolBuildMutation 'a shared target directory' { param($b) $b.targetDir = Join-Path $env:TEMP 'target'; $b.command[9] = $b.targetDir } 'targetDir is not a fresh run-owned build directory'
    Test-ToolBuildMutation 'another directory of the build' { param($b) $b.targetDir = Join-Path (Split-Path -Parent $b.targetDir) 'worktree'; $b.command[9] = $b.targetDir } 'targetDir is not a fresh run-owned build directory'
    Test-ToolBuildMutation 'no rustc version' { param($b) $b.rustc = 'rustc' } 'must record the toolchain'
    Test-ToolBuildMutation 'no cargo version' { param($b) $b.cargo = 'cargo nightly' } 'must record the toolchain'
    Test-ToolBuildMutation 'a cleared variable with its value' { param($b) $b.environmentCleared = @('RUSTFLAGS=-C opt-level=0') } 'must name only cleared build variables'
    Test-ToolBuildMutation 'a cleared prefix with its value' { param($b) $b.environmentCleared = @('CARGO_PROFILE_RELEASE_LTO=false') } 'must name only cleared build variables'
    Test-ToolBuildMutation 'a variable the build does not clear' { param($b) $b.environmentCleared = @('PATH') } 'must name only cleared build variables'
    Test-ToolBuildMutation 'another binary' { param($b) $b.binarySha256 = 'e' * 64 } 'did not produce exactly the pinned tools\.vliteServer'
    Test-ToolBuildMutation 'another binary name' { param($b) $b.binary = 'vlite-server-debug.exe' } 'did not produce exactly the pinned tools\.vliteServer'
    Test-ToolBuildMutation 'an empty binary' { param($b) $b.binaryBytes = 0 } 'did not produce exactly the pinned tools\.vliteServer'
    Test-ToolBuildMutation 'a build that ended before it started' { param($b) $b.endedAtUtc = [DateTimeOffset]::UtcNow.AddHours(-2).ToString('o') } 'ended before it started'
    Test-ToolBuildMutation 'a start without an offset' { param($b) $b.startedAtUtc = '2026-12-02T10:00:00' } 'startedAtUtc and endedAtUtc must be offset-bearing times'
    Test-ToolBuildMutation 'an end that is not a time' { param($b) $b.endedAtUtc = 'soon' } 'startedAtUtc and endedAtUtc must be offset-bearing times'
    Test-ToolBuildMutation 'cleared names as one string' { param($b) $b.environmentCleared = 'RUSTFLAGS' } 'must name only cleared build variables'
    Test-ToolBuildMutation 'cleared build variables' { param($b) $b.environmentCleared = @('CARGO_INCREMENTAL', 'CARGO_PROFILE_RELEASE_LTO', 'RUSTC', 'RUSTC_WRAPPER') } '' -Admit
    # Ruling (b), C toolchain: cc's variables in every form it reads (a target may hold - . and lower
    # case), the option-injecting ones, and RUSTDOC; discovery variables are never recorded as cleared.
    Test-ToolBuildMutation 'cleared C toolchain variables' { param($b) $b.environmentCleared = @('CC', 'CC_X86_64-PC-WINDOWS-MSVC', 'CC_x86_64-pc-windows-msvc',
        'CFLAGS_THUMBV8M.MAIN-NONE-EABI', 'HOST_AR', 'TARGET_CXXFLAGS', 'CRATE_CC_NO_DEFAULTS', 'RUSTDOC', '_LINK_') } '' -Admit
    foreach ($kept in 'INCLUDE', 'LIB', 'LIBPATH', 'PATH', 'VCINSTALLDIR', 'CCACHE_DIR', 'CC_', 'CC=cl.exe', 'CC_x86 64') {
        Test-ToolBuildMutation "$kept recorded as cleared" { param($b) $b.environmentCleared = @($kept) } 'must name only cleared build variables'
    }
    foreach ($kept in 'CARGO_HOME', 'CARGO_NET_RETRY', 'CARGO_HTTP_TIMEOUT', 'CARGO_REGISTRIES_FEED_INDEX', 'CARGO_REGISTRY_TOKEN', 'CARGO_TERM_COLOR') {
        Test-ToolBuildMutation "kept $kept recorded as cleared" { param($b) $b.environmentCleared = @($kept) } 'must name only cleared build variables'
    }
    # Ruling (b): the effective CARGO_HOME and the config files cargo read, in its order.
    $toolWorktree = Join-Path (Split-Path -Parent $toolTarget) 'worktree'
    $toolPaths = Get-VLiteS8CargoConfigPaths $toolWorktree $toolCargoHome
    $toolInside = [ordered]@{ path = $toolPaths[1]; bytes = 9; sha256 = ('d' * 64); roots = @('build'); inCandidate = $true }
    $toolAncestor = [ordered]@{ path = $toolPaths[3]; bytes = 9; sha256 = ('e' * 64); roots = @('net'); inCandidate = $false }
    Test-ToolBuildMutation 'no cargoHome' { param($b) $b.Remove('cargoHome') } 'must hold exactly'
    Test-ToolBuildMutation 'no cargoConfig' { param($b) $b.Remove('cargoConfig') } 'must hold exactly'
    Test-ToolBuildMutation 'a relative cargoHome' { param($b) $b.cargoHome = '.cargo' } 'cargoHome must be the absolute effective CARGO_HOME'
    Test-ToolBuildMutation 'cargoConfig as one object' { param($b) $b.cargoConfig = $b.cargoConfig[0] } 'cargoConfig must be a list'
    Test-ToolBuildMutation 'a config entry with its contents' { param($b) $b.cargoConfig[0].text = '[source]' } 'entries must hold exactly path, bytes, sha256, roots and inCandidate'
    Test-ToolBuildMutation 'a config cargo does not read' { param($b) $b.cargoConfig[0].path = Join-Path $toolCargoHome 'credentials.toml' } "not one of this build's cargo config paths, in order"
    Test-ToolBuildMutation 'configs out of cargo''s order' { param($b) $b.cargoConfig = @($b.cargoConfig[0], $toolAncestor) } "not one of this build's cargo config paths, in order"
    Test-ToolBuildMutation 'a config read twice' { param($b) $b.cargoConfig = @($b.cargoConfig[0], $b.cargoConfig[0]) } "not one of this build's cargo config paths, in order"
    Test-ToolBuildMutation 'a negative config size' { param($b) $b.cargoConfig[0].bytes = -1 } 'bytes must be a size'
    Test-ToolBuildMutation 'a config hash in upper case' { param($b) $b.cargoConfig[0].sha256 = 'C' * 64 } 'cargoConfig sha256 must be lowercase SHA-256'
    Test-ToolBuildMutation 'a home config marked inside the candidate' { param($b) $b.cargoConfig[0].inCandidate = $true } 'inCandidate must say'
    Test-ToolBuildMutation 'a candidate config marked outside' { param($b) $b.cargoConfig = @(& { $e = Copy-Doc $toolInside; $e.inCandidate = $false; $e }) } 'inCandidate must say'
    Test-ToolBuildMutation 'unsorted roots' { param($b) $b.cargoConfig[0].roots = @('source', 'registries') } 'sorted, distinct root names'
    Test-ToolBuildMutation 'a root named twice' { param($b) $b.cargoConfig[0].roots = @('source', 'source') } 'sorted, distinct root names'
    Test-ToolBuildMutation 'a quoted root' { param($b) $b.cargoConfig[0].roots = @('"source"') } 'sorted, distinct root names'
    Test-ToolBuildMutation 'roots as one string' { param($b) $b.cargoConfig[0].roots = 'source' } 'sorted, distinct root names'
    Test-ToolBuildMutation 'an unclassified config outside the candidate' { param($b) $b.cargoConfig[0].roots = $null } 'sorted, distinct root names'
    Test-ToolBuildMutation 'a home config setting build' { param($b) $b.cargoConfig[0].roots = @('build', 'source') } 'sets a refused root'
    Test-ToolBuildMutation 'a candidate config setting build' { param($b) $b.cargoConfig = @($toolInside, $toolAncestor, $b.cargoConfig[0]) } '' -Admit
    Test-ToolBuildMutation 'an unclassified candidate config' { param($b) $b.cargoConfig = @(& { $e = Copy-Doc $toolInside; $e.roots = $null; $e }) } '' -Admit
    Test-ToolBuildMutation 'no cargo config at all' { param($b) $b.cargoConfig = @() } '' -Admit
    Test-ToolBuildMutation 'a Linux build' {
        param($b, $m)
        $b.binary = 'vlite-server'
        $m.tools.vliteServer = Write-Record "$toolRelative/vlite-server" 'offline fixture: keygen runs through a fake runner'
    } '' -Admit
    # Ruling (b), C toolchain: the receipt records the compilers and linker the binary carries, read
    # from the binary alone: a PE's Rich header (key-XORed product/build/count words between "DanS"
    # and "Rich") and linker version, an ELF's .comment strings, or none.
    function New-TestPe([object[]]$Tools = @(), [switch]$NoRich, [switch]$NoDans, [switch]$BadPadding) {
        $bytes = [byte[]]::new(0x200)
        $bytes[0] = 0x4D; $bytes[1] = 0x5A
        [BitConverter]::GetBytes([int]0x100).CopyTo($bytes, 0x3C)
        $key = [uint32]0x1234ABCD
        if (-not $NoRich) {
            $words = [Collections.Generic.List[uint32]]::new()
            $words.Add($(if ($NoDans) { [uint32]0 } else { [uint32](0x536E6144 -bxor $key) }))
            $words.Add($key); $words.Add($key); $words.Add($(if ($BadPadding) { [uint32]($key -bxor 1) } else { $key }))
            foreach ($tool in $Tools) {
                $words.Add([uint32]((([long]$tool[0] -shl 16) -bor $tool[1]) -bxor $key)); $words.Add([uint32]($tool[2] -bxor $key))
            }
            $words.Add([uint32]0x68636952); $words.Add($key)
            for ($index = 0; $index -lt $words.Count; $index++) { [BitConverter]::GetBytes($words[$index]).CopyTo($bytes, 0x80 + 4 * $index) }
        }
        [BitConverter]::GetBytes([uint32]0x00004550).CopyTo($bytes, 0x100)
        [BitConverter]::GetBytes([uint16]0x20B).CopyTo($bytes, 0x118)
        $bytes[0x11A] = 14; $bytes[0x11B] = 51
        return ,$bytes
    }
    function New-TestElf([string[]]$Comments, [string]$Name = '.comment', [long]$Table = 0x300) {
        # The names at 0x40, the comment at 0x60 (room for 0x2A0 bytes), the section table at 0x300.
        $names = [Text.Encoding]::ASCII.GetBytes("`0.shstrtab`0$Name`0")
        $comment = [Text.Encoding]::ASCII.GetBytes((@($Comments | ForEach-Object { "$_`0" }) -join ''))
        $bytes = [byte[]]::new(0x400)
        $bytes[0] = 0x7F; $bytes[1] = 0x45; $bytes[2] = 0x4C; $bytes[3] = 0x46; $bytes[4] = 2; $bytes[5] = 1; $bytes[6] = 1
        $names.CopyTo($bytes, 0x40)
        $comment.CopyTo($bytes, 0x60)
        [BitConverter]::GetBytes($Table).CopyTo($bytes, 0x28)
        [BitConverter]::GetBytes([uint16]0x40).CopyTo($bytes, 0x3A)
        [BitConverter]::GetBytes([uint16]3).CopyTo($bytes, 0x3C)
        [BitConverter]::GetBytes([uint16]1).CopyTo($bytes, 0x3E)
        foreach ($section in @(@(1, 1, 0x40, $names.Length), @(2, 11, 0x60, $comment.Length))) {
            $at = 0x300 + 0x40 * $section[0]
            [BitConverter]::GetBytes([uint32]$section[1]).CopyTo($bytes, $at)
            [BitConverter]::GetBytes([long]$section[2]).CopyTo($bytes, $at + 0x18)
            [BitConverter]::GetBytes([long]$section[3]).CopyTo($bytes, $at + 0x20)
        }
        return ,$bytes
    }
    $e1Pe = New-TestPe @(@(260, 36263, 12), @(258, 36263, 1), @(0, 0, 298))
    Assert ((ConvertTo-VLiteS8Canonical (Get-VLiteS8BinaryToolchain $e1Pe)) -ceq '{"format":"pe","linker":"14.51","tools":[{"build":36263,"count":12,"product":260},{"build":36263,"count":1,"product":258},{"build":0,"count":298,"product":0}]}') "A Rich header was misread: $(ConvertTo-VLiteS8Canonical (Get-VLiteS8BinaryToolchain $e1Pe))"
    Assert ((ConvertTo-VLiteS8Canonical (Get-VLiteS8BinaryToolchain (New-TestPe -NoRich))) -ceq '{"format":"pe","linker":"14.51","tools":[]}') 'A PE without a Rich header does not record its linker alone'
    Refuses { Get-VLiteS8BinaryToolchain (New-TestPe @(, @(260, 1, 1)) -NoDans) } 'Rich header is malformed'
    Refuses { Get-VLiteS8BinaryToolchain (New-TestPe @(, @(260, 1, 1)) -BadPadding) } 'Rich header is malformed'
    $e1BadPe = New-TestPe; [BitConverter]::GetBytes([int]0x1FC).CopyTo($e1BadPe, 0x3C)
    Refuses { Get-VLiteS8BinaryToolchain $e1BadPe } 'not a well-formed PE32\+ file'
    $e1NoSignature = New-TestPe; $e1NoSignature[0x100] = 0
    Refuses { Get-VLiteS8BinaryToolchain $e1NoSignature } 'not a well-formed PE32\+ file'
    $e1Pe32 = New-TestPe; [BitConverter]::GetBytes([uint16]0x10B).CopyTo($e1Pe32, 0x118)
    Refuses { Get-VLiteS8BinaryToolchain $e1Pe32 } 'not a well-formed PE32\+ file'
    # Cut short after a valid signature and PE32+ magic, before the linker version: only the bounds
    # check refuses it, since PowerShell reads a byte past the end as $null.
    $e1ShortPe = New-TestPe; [Array]::Resize([ref]$e1ShortPe, 0x11A)
    Refuses { Get-VLiteS8BinaryToolchain $e1ShortPe } 'not a well-formed PE32\+ file'
    $e1Elf = New-TestElf @('GCC: (GNU) 13.2.0', 'rustc version 1.99.1 (58cf8f9c3 2026-10-13)', 'GCC: (GNU) 13.2.0')
    Assert ((ConvertTo-VLiteS8Canonical (Get-VLiteS8BinaryToolchain $e1Elf)) -ceq '{"comments":["GCC: (GNU) 13.2.0","rustc version 1.99.1 (58cf8f9c3 2026-10-13)"],"format":"elf"}') "An ELF .comment was misread: $(ConvertTo-VLiteS8Canonical (Get-VLiteS8BinaryToolchain $e1Elf))"
    Assert ((ConvertTo-VLiteS8Canonical (Get-VLiteS8BinaryToolchain (New-TestElf @('GCC: (GNU) 13.2.0') '.comments'))) -ceq '{"comments":[],"format":"elf"}') 'An ELF without .comment does not record no comments'
    Refuses { Get-VLiteS8BinaryToolchain (New-TestElf @('GCC: (GNU) 13.2.0') -Table 0x3F0) } 'ELF headers are malformed'
    Refuses { Get-VLiteS8BinaryToolchain (New-TestElf @("GCC:`t13.2.0")) } '\.comment holds an unexpected string'
    Refuses { Get-VLiteS8BinaryToolchain (New-TestElf @('x' * 257)) } '\.comment holds an unexpected string'
    Assert ((Get-VLiteS8BinaryToolchain (New-TestElf @('x' * 256))).comments[0].Length -eq 256) 'A 256-character .comment string was refused'
    $e1BigEndian = New-TestElf @('GCC: (GNU) 13.2.0'); $e1BigEndian[5] = 2
    Refuses { Get-VLiteS8BinaryToolchain $e1BigEndian } 'not a 64-bit little-endian ELF file'
    Assert ((ConvertTo-VLiteS8Canonical (Get-VLiteS8BinaryToolchain ([byte[]](1..64)))) -ceq '{"format":"none"}') 'A binary that is neither PE nor ELF does not record none'
    # The build itself, through a fake runner that does what git and cargo do.
    $toolOut = Join-Path ([IO.Path]::GetTempPath()) ('vlite-s8-tool-out-' + [guid]::NewGuid().ToString('N'))
    $toolBuildRoot = Join-Path ([IO.Path]::GetTempPath()) ('vlite-s8-tool-build-' + [guid]::NewGuid().ToString('N'))
    $null = New-Item -ItemType Directory $toolOut
    $null = New-Item -ItemType Directory $toolBuildRoot
    $e1BinaryName = 'vlite-server'
    if ([Environment]::OSVersion.Platform -eq [PlatformID]::Win32NT) { $e1BinaryName = 'vlite-server.exe' }
    $script:E1Calls = [Collections.Generic.List[object]]::new()
    $script:E1Change = @{}
    $script:E1Binary = [byte[]](1..64)
    $e1Runner = {
        param([string]$File, [string[]]$Arguments, [string]$WorkingDirectory, [string[]]$Unset)
        $line = "$File $($Arguments -join ' ')"
        $script:E1Calls.Add(@{ file = $File; arguments = @($Arguments); directory = $WorkingDirectory; unset = @($Unset); line = $line })
        foreach ($pattern in @($script:E1Change.Keys)) {
            if ($line -clike $pattern) {
                $change = $script:E1Change[$pattern]
                if ($change -is [scriptblock]) { return (& $change $Arguments) }
                return $change
            }
        }
        $ok = @{ ExitCode = 0; Stdout = ''; Stderr = '' }
        if ($line -clike 'git -C * worktree add --detach *') { $null = [IO.Directory]::CreateDirectory($Arguments[-2]); return $ok }
        if ($line -clike 'git -C * rev-parse HEAD') { return @{ ExitCode = 0; Stdout = "$sha`n"; Stderr = '' } }
        if ($line -clike 'git -C * status --porcelain --untracked-files=all') { return $ok }
        if ($line -clike 'git -C * worktree remove --force *') { [IO.Directory]::Delete($Arguments[5], $true); return $ok }
        if ($line -clike 'git -C * worktree prune') { return $ok }
        if ($line -ceq 'rustc -V') { return @{ ExitCode = 0; Stdout = "rustc 1.99.1 (58cf8f9c3 2026-10-13)`n"; Stderr = '' } }
        if ($line -ceq 'cargo -V') { return @{ ExitCode = 0; Stdout = "cargo 1.99.1 (5f94df478 2026-08-27)`n"; Stderr = '' } }
        if ($line -clike 'cargo build *') {
            $release = Join-Path $Arguments[-1] 'release'
            $null = [IO.Directory]::CreateDirectory($release)
            [IO.File]::WriteAllBytes((Join-Path $release $e1BinaryName), $script:E1Binary)
            return @{ ExitCode = 0; Stdout = ''; Stderr = '   Compiling vlite v0.7.9' }
        }
        throw "unexpected build command: $line"
    }
    # Ruling (b): builds read cargo config files only through this fake (path pattern -> bytes), so the
    # suite never depends on the machine's own .cargo files.
    $script:E1Configs = [ordered]@{}
    $script:E1Probe = { param([string]$Path) foreach ($pattern in @($script:E1Configs.Keys)) { if ($Path -clike $pattern) { return , $script:E1Configs[$pattern] } } }
    function Invoke-E1([hashtable]$Change = @{}, [hashtable]$Parameters = @{}) {
        $script:E1Change = $Change
        $script:E1Calls.Clear()
        $arguments = @{ RunId = $runId; CandidateSha = $sha; OutputRoot = $toolOut; Repository = $repoRoot; BuildRoot = $toolBuildRoot; Runner = $e1Runner
            ConfigProbe = $script:E1Probe }
        foreach ($key in @($Parameters.Keys)) { $arguments[$key] = $Parameters[$key] }
        Invoke-VLiteS8ToolBuild @arguments
    }
    # Ruling (b): every CARGO_* but the home, network, HTTP, registry and terminal ones is cleared,
    # and so are RUSTC, RUSTC_BOOTSTRAP and RUSTDOC; names that only look alike are left alone. The C
    # toolchain ruling adds cc's variables in every form cc reads and the option-injecting ones of
    # cl.exe, link.exe and clang; compiler and linker discovery (INCLUDE, LIB, LIBPATH, VCINSTALLDIR)
    # is kept.
    $e1Cleared = @('RUSTFLAGS', 'CARGO_PROFILE_RELEASE_LTO', 'CARGO_BUILD_JOBS', 'CARGO_BUILDX_E1', 'CARGO_INCREMENTAL', 'RUSTC', 'RUSTC_BOOTSTRAP', 'RUSTDOC',
        'CC', 'CXX', 'AR', 'RANLIB', 'CFLAGS', 'CXXFLAGS', 'CPPFLAGS', 'ASMFLAGS', 'ARFLAGS', 'RANLIBFLAGS', 'CXXSTDLIB', 'NVCC',
        'HOST_CC', 'TARGET_CFLAGS', 'CFLAGS_X86_64_PC_WINDOWS_MSVC', 'CXXSTDLIB_STATIC', 'CC_FORCE_DISABLE',
        'CRATE_CC_NO_DEFAULTS', 'CROSS_COMPILE', 'CL', '_CL_', 'LINK', '_LINK_', 'CCC_OVERRIDE_OPTIONS')
    $e1Kept = @('CARGO_HOME', 'CARGO_NET_RETRY', 'CARGO_HTTP_TIMEOUT', 'CARGO_REGISTRIES_E1_INDEX', 'CARGO_REGISTRY_TOKEN', 'CARGO_TERM_COLOR', 'CARGOX_E1', 'RUSTX_E1',
        'INCLUDE', 'LIB', 'LIBPATH', 'VCINSTALLDIR', 'EXTERNAL_INCLUDE', 'CCACHE_DIR', 'ARCH', 'CLASSPATH', 'LINKER_E1', 'HOST_PATH_E1', 'CFLAGSX_E1', 'TARGET_CCX_E1')
    # Per-target names as cc spells them: the target as written (lower case, - and .) or with _.
    $e1Targets = @('CC_x86_64-pc-windows-msvc', 'CFLAGS_thumbv8m.main-none-eabi')
    $e1Home = Join-Path $toolOut 'e1-cargo-home'
    $e1SavedEnvironment = @{}
    foreach ($name in $e1Cleared + $e1Kept + $e1Targets) { $e1SavedEnvironment[$name] = [Environment]::GetEnvironmentVariable($name) }
    foreach ($name in $e1Cleared + $e1Kept + $e1Targets) { [Environment]::SetEnvironmentVariable($name, "e1-sentinel-$name") }
    $env:CARGO_HOME = $e1Home
    $env:CARGO_BUILD_JOBS = $null
    $env:cargo_build_jobs = 'e1-sentinel-jobs'
    try {
        $expectedCleared = Get-VLiteS8BuildClearedEnvironment
        $expectedHome = Get-VLiteS8CargoHome ([Environment]::GetEnvironmentVariables()) 'Q:\unused'
        $toolsBlock = Invoke-E1
    } finally {
        foreach ($name in @($e1SavedEnvironment.Keys)) {
            if ($null -eq $e1SavedEnvironment[$name]) { [Environment]::SetEnvironmentVariable($name, [NullString]::Value) }
            else { [Environment]::SetEnvironmentVariable($name, $e1SavedEnvironment[$name]) }
        }
    }
    Assert (@($e1Cleared | Where-Object { $expectedCleared -cnotcontains $_ }).Count -eq 0 -and @($e1Kept | Where-Object { $expectedCleared -ccontains $_ }).Count -eq 0) "The build would not clear exactly the ruling-(b) variables: $($expectedCleared -join ',')"
    $e1TargetNames = @($e1Targets | ForEach-Object { if ([Environment]::OSVersion.Platform -eq [PlatformID]::Win32NT) { $_.ToUpperInvariant() } else { $_ } })
    Assert (@($e1TargetNames | Where-Object { $expectedCleared -cnotcontains $_ }).Count -eq 0) "The build would not clear cc's per-target names: $($expectedCleared -join ',')"
    Assert ($expectedHome -ceq $e1Home) "CARGO_HOME was not the variable's value: $expectedHome"
    if ([Environment]::OSVersion.Platform -eq [PlatformID]::Win32NT) {
        Assert ($expectedCleared -ccontains 'CARGO_BUILD_JOBS') 'A lower-case Windows name (cargo reads it) was not cleared'
    }
    $e1Worktree = $script:E1Calls[0].arguments[-2]
    $e1BuildDir = [IO.Path]::GetDirectoryName($e1Worktree)
    $e1Target = Join-Path $e1BuildDir 'target'
    Assert ((Split-Path -Leaf $e1Worktree) -ceq 'worktree' -and [IO.Path]::GetDirectoryName($e1BuildDir) -ceq $toolBuildRoot -and
        (Split-Path -Leaf $e1BuildDir) -cmatch "\Avlite-s8-build-$runId-[0-9a-f]{32}\z") 'The build did not use a fresh run-owned directory in the build root'
    # Slice E: the checkout is byte-exact (no CRLF conversion of candidateSha's committed bytes).
    $e1Expected = @("git -C $repoRoot -c core.autocrlf=false -c core.eol=lf worktree add --detach $e1Worktree $sha", "git -C $e1Worktree rev-parse HEAD",
        "git -C $e1Worktree status --porcelain --untracked-files=all", 'rustc -V', 'cargo -V',
        "cargo build --locked --release --features server --bin vlite-server --target-dir $e1Target",
        "git -C $repoRoot worktree remove --force $e1Worktree", "git -C $repoRoot worktree prune")
    Assert ((@($script:E1Calls | ForEach-Object { $_.line }) -join "`n") -ceq ($e1Expected -join "`n")) "Tool build commands differ:`n$(@($script:E1Calls | ForEach-Object { $_.line }) -join "`n")"
    foreach ($call in $script:E1Calls) {
        $toolchain = $call.file -cin @('rustc', 'cargo')
        Assert ($call.directory -ceq $(if ($toolchain) { $e1Worktree } elseif ($call.line -clike "git -C $e1Worktree *") { $e1Worktree } else { $repoRoot })) "Wrong working directory: $($call.line)"
        Assert ((@($call.unset) -join ',') -ceq $(if ($toolchain) { $expectedCleared -join ',' } else { '' })) "Wrong cleared environment: $($call.line)"
    }
    Assert (-not [IO.Directory]::Exists($e1BuildDir) -and @(Get-ChildItem -LiteralPath $toolBuildRoot -Force).Count -eq 0) 'The build directory was left behind'
    $e1OutDir = Join-Path $toolOut "vlite-server-build-$sha"
    $e1ReceiptBytes = [IO.File]::ReadAllBytes((Join-Path $e1OutDir 'build.json'))
    $e1Receipt = ConvertFrom-VLiteS8Json ($utf8.GetString($e1ReceiptBytes))
    Assert ((@(Get-ChildItem -LiteralPath $e1OutDir -Force | ForEach-Object { $_.Name } | Sort-Object) -join ',') -ceq ((@('build.json', $e1BinaryName) | Sort-Object) -join ',') -and
        ([Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $e1OutDir $e1BinaryName))) -ceq [Convert]::ToBase64String($script:E1Binary))) 'The build outputs are not exactly the built binary and its receipt'
    $e1Sha = Get-VLiteS8Sha256 $script:E1Binary
    Assert ((ConvertTo-VLiteS8Canonical $toolsBlock) -ceq (ConvertTo-VLiteS8Canonical ([ordered]@{
        vliteServer = [ordered]@{ path = "vlite-server-build-$sha/$e1BinaryName"; sha256 = $e1Sha }
        vliteServerBuild = [ordered]@{ path = "vlite-server-build-$sha/build.json"; sha256 = (Get-VLiteS8Sha256 $e1ReceiptBytes) }
        vliteServerCandidateSha = $sha }))) "The tools block differs: $(ConvertTo-VLiteS8Canonical $toolsBlock)"
    Assert ($e1Receipt.schema -ceq 'vlite.s8-tool-build/3' -and $e1Receipt.runId -ceq $runId -and $e1Receipt.candidateSha -ceq $sha -and
        $e1Receipt.worktreeHead -ceq $sha -and ($e1Receipt.command -join ' ') -ceq "cargo build --locked --release --features server --bin vlite-server --target-dir $e1Target" -and
        $e1Receipt.targetDir -ceq $e1Target -and $e1Receipt.rustc -ceq 'rustc 1.99.1 (58cf8f9c3 2026-10-13)' -and
        $e1Receipt.cargo -ceq 'cargo 1.99.1 (5f94df478 2026-08-27)' -and (@($e1Receipt.environmentCleared) -join ',') -ceq ($expectedCleared -join ',') -and
        $e1Receipt.cargoHome -ceq $expectedHome -and $e1Receipt.cargoConfig -is [array] -and $e1Receipt.cargoConfig.Count -eq 0 -and
        $e1Receipt.binary -ceq $e1BinaryName -and $e1Receipt.binarySha256 -ceq $e1Sha -and $e1Receipt.binaryBytes -eq 64 -and
        (ConvertTo-VLiteS8Canonical $e1Receipt.binaryToolchain) -ceq '{"format":"none"}') "The build receipt differs: $($utf8.GetString($e1ReceiptBytes))"
    Assert (-not $utf8.GetString($e1ReceiptBytes).Contains('e1-sentinel')) 'The receipt carries a cleared value'
    Assert-VLiteS8ToolBuild $e1Receipt @{ runId = $runId; candidateSha = $sha; tools = $toolsBlock } $script:E1Binary
    Refuses { Assert-VLiteS8ToolBuild $e1Receipt @{ runId = $runId; candidateSha = $sha; tools = $toolsBlock } } 'needs the pinned tools\.vliteServer bytes'
    Refuses { Assert-VLiteS8ToolBuild $e1Receipt @{ runId = $runId; candidateSha = $sha; tools = $toolsBlock } $e1Pe } 'needs the pinned tools\.vliteServer bytes'
    [IO.Directory]::Delete($e1OutDir, $true)
    # Ruling (b), C toolchain: a PE build records the compilers and linker its Rich header names, and
    # admission reads them again from the pinned binary. A malformed header refuses the build.
    $e1SavedBinary = $script:E1Binary
    $script:E1Binary = $e1Pe
    try { $e1PeTools = Invoke-E1 } finally { $script:E1Binary = $e1SavedBinary }
    $e1PeReceipt = ConvertFrom-VLiteS8Json ($utf8.GetString([IO.File]::ReadAllBytes((Join-Path $e1OutDir 'build.json'))))
    Assert ((ConvertTo-VLiteS8Canonical $e1PeReceipt.binaryToolchain) -ceq (ConvertTo-VLiteS8Canonical (Get-VLiteS8BinaryToolchain $e1Pe))) "The receipt does not record the binary's toolchain: $(ConvertTo-VLiteS8Canonical $e1PeReceipt.binaryToolchain)"
    Assert-VLiteS8ToolBuild $e1PeReceipt @{ runId = $runId; candidateSha = $sha; tools = $e1PeTools } $e1Pe
    $e1PeReceipt.binaryToolchain.tools[0].build = 36262
    Refuses { Assert-VLiteS8ToolBuild $e1PeReceipt @{ runId = $runId; candidateSha = $sha; tools = $e1PeTools } $e1Pe } 'binaryToolchain is not the toolchain the pinned binary carries'
    [IO.Directory]::Delete($e1OutDir, $true)
    $script:E1Binary = $e1BadPe
    try { Refuses { Invoke-E1 } 'not a well-formed PE32\+ file' } finally { $script:E1Binary = $e1SavedBinary }
    Assert (-not [IO.Directory]::Exists($e1OutDir) -and @(Get-ChildItem -LiteralPath $toolBuildRoot -Force).Count -eq 0) 'A build with a malformed binary left output behind'
    # The default runner deletes the variables for the child process only (an empty variable is
    # still set, and cargo reads it), restores the parent's exactly (one that was absent stays
    # absent), and runs the child in the working directory (proven by a relative write: TEMP may
    # be an 8.3 path on CI).
    $shell = (Get-Process -Id $PID).Path
    $probeFile = Join-Path $toolOut 'e1-cwd-probe.txt'
    $e1AbsentName = 'CARGO_PROFILE_E1_ABSENT'
    Assert ($null -eq [Environment]::GetEnvironmentVariable($e1AbsentName)) "$e1AbsentName is set before the runner probe"
    # A cc per-target name (lower case, - and .) is deleted too, by the name the build records.
    $e1TargetName = 'CFLAGS_thumbv8m.main-none-eabi'
    $e1TargetUnset = if ([Environment]::OSVersion.Platform -eq [PlatformID]::Win32NT) { $e1TargetName.ToUpperInvariant() } else { $e1TargetName }
    $env:RUSTFLAGS = 'e1-sentinel-probe'
    [Environment]::SetEnvironmentVariable($e1TargetName, 'e1-sentinel-cc')
    try {
        $probe = & $script:VLiteS8BuildRunner $shell @('-NoProfile', '-NonInteractive', '-Command',
            ("`$state = foreach (`$n in 'RUSTFLAGS', '$e1AbsentName', '$e1TargetName') { if (@([Environment]::GetEnvironmentVariables().Keys | Where-Object { `$_ -eq `$n }).Count) { 'set' } else { 'absent' } }; " +
            "[IO.File]::WriteAllText([IO.Path]::GetFullPath('e1-cwd-probe.txt'), (`$state -join ',') + '|'); " +
            "[Console]::Out.WriteLine('probe-out'); [Console]::Error.WriteLine('probe-error'); exit 3")) $toolOut @('RUSTFLAGS', $e1AbsentName, $e1TargetUnset)
        $restored = $env:RUSTFLAGS
        $restoredTarget = [Environment]::GetEnvironmentVariable($e1TargetName)
        $absentAfter = [Environment]::GetEnvironmentVariable($e1AbsentName)
    } finally {
        $env:RUSTFLAGS = $e1SavedEnvironment['RUSTFLAGS']
        if ($null -eq $e1SavedEnvironment[$e1TargetName]) { [Environment]::SetEnvironmentVariable($e1TargetName, [NullString]::Value) }
        else { [Environment]::SetEnvironmentVariable($e1TargetName, $e1SavedEnvironment[$e1TargetName]) }
    }
    $probeState = if ([IO.File]::Exists($probeFile)) { [IO.File]::ReadAllText($probeFile) } else { '<no probe file>' }
    Assert ($probe.ExitCode -eq 3 -and $probe.Stdout.Trim() -ceq 'probe-out' -and $probe.Stderr -match 'probe-error' -and $restored -ceq 'e1-sentinel-probe' -and
        $restoredTarget -ceq 'e1-sentinel-cc' -and $probeState -ceq 'absent,absent,absent|' -and $null -eq $absentAfter) "The default runner did not delete the child's variables only: child saw '$probeState', parent $e1AbsentName afterwards $(if ($null -eq $absentAfter) { 'absent' } else { "set to '$absentAfter'" }), $(ConvertTo-VLiteS8Canonical $probe)"
    [IO.File]::Delete($probeFile)
    # Every refusal: which commands ran, and what is left. A refused build keeps no output of its
    # own, never removes a directory it did not create, and keeps the first refusal's reason.
    $e1OutputDir = Join-Path $toolOut "vlite-server-build-$sha"
    $e1RemoveFails = { param($Path) if ((Split-Path -Leaf $Path) -clike 'vlite-s8-build-*') { throw 'access denied' }; [IO.Directory]::Delete($Path, $true) }
    $e1OutputLocked = { param($Path) if ((Split-Path -Leaf $Path) -clike 'vlite-server-build-*') { throw 'output locked' }; [IO.Directory]::Delete($Path, $true) }
    $e1Corrupt = { param($Path, $Bytes) if ((Split-Path -Leaf $Path) -clike 'vlite-server*') { $Bytes = [byte[]]@($Bytes | ForEach-Object { $_ -bxor 1 }) }; Write-VLiteS8NewFile $Path $Bytes }
    $e1DiskFull = { param($Path, $Bytes) if ((Split-Path -Leaf $Path) -ceq 'build.json') { throw 'disk full' }; Write-VLiteS8NewFile $Path $Bytes }
    $e1Appears = {
        param($Arguments)
        $null = [IO.Directory]::CreateDirectory($e1OutputDir)
        $release = Join-Path $Arguments[-1] 'release'
        $null = [IO.Directory]::CreateDirectory($release)
        [IO.File]::WriteAllBytes((Join-Path $release $e1BinaryName), $script:E1Binary)
        @{ ExitCode = 0; Stdout = ''; Stderr = '' }
    }
    $e1RemoveFailed = @{ ExitCode = 1; Stdout = ''; Stderr = 'fatal: cannot remove' }
    $e1PruneFailed = @{ ExitCode = 1; Stdout = ''; Stderr = 'fatal: prune' }
    $e1BuildFailed = @{ ExitCode = 101; Stdout = ''; Stderr = "   Compiling vlite v0.7.9`nerror[E0425]: cannot find value`nerror: could not compile vlite" }
    $e1NotRemoved = 'the build directory or its worktree was not removed; the run refuses'
    $e1AncestorBuild = { param([string]$Path) if ($Path -ceq (Join-Path $toolBuildRoot '.cargo\config.toml')) { , $utf8.GetBytes("[build]`nrustflags = [`"-Copt-level=0`"]`n") } }
    $e1BuildDirTriple = { param([string]$Path) if ($Path -clike '*\vlite-s8-build-*\.cargo\config') { , $utf8.GetBytes("[alias]`nb = `"`"`"build`"`"`"`n") } }
    foreach ($case in @(
        # name, runner changes, parameters, refusal, commands that ran, what is left
        @('malformed runId', @{}, @{ RunId = 'ABCDEF123456' }, 'runId must be 12 lowercase hex characters', 'none', ''),
        @('symbolic candidate', @{}, @{ CandidateSha = 'main' }, 'candidateSha must be a full lowercase Git SHA', 'none', ''),
        @('output root in the checkout', @{}, @{ OutputRoot = (Join-Path $repoRoot 'deploy') }, 'must be outside the checkout', 'none', ''),
        @('missing output root', @{}, @{ OutputRoot = (Join-Path $toolOut 'missing') }, 'external manifest directory\) is missing', 'none', ''),
        @('existing output', @{}, @{}, 'already exists; a build never replaces one', 'none', 'output'),
        @('build root in the checkout', @{}, @{ BuildRoot = (Join-Path $repoRoot 'target') }, 'outside the checkout and the manifest directory', 'none', ''),
        @('build root in the manifest directory', @{}, @{ BuildRoot = $toolOut }, 'outside the checkout and the manifest directory', 'none', ''),
        @('worktree add failure', @{ 'git -C * worktree add *' = @{ ExitCode = 128; Stdout = ''; Stderr = "fatal: invalid reference: $sha" } }, @{}, '\Agit worktree add failed \(exit 128\); the run refuses: fatal: invalid reference', 'unadded', ''),
        @('worktree at another commit', @{ 'git -C * rev-parse HEAD' = @{ ExitCode = 0; Stdout = ('e' * 40); Stderr = '' } }, @{}, "is at e{40}, not candidateSha", 'added', ''),
        @('dirty worktree', @{ 'git -C * status *' = @{ ExitCode = 0; Stdout = ' M Cargo.lock'; Stderr = '' } }, @{}, 'candidate worktree is not clean', 'added', ''),
        @('a cargo config in an ancestor setting build', @{}, @{ ConfigProbe = $e1AncestorBuild }, '\Acargo config .*\\\.cargo\\config\.toml sets build; the build refuses \(decision 21 ruling b\)\z', 'added', ''),
        @('an unclassified cargo config in the build directory', @{}, @{ ConfigProbe = $e1BuildDirTriple }, '\Acargo config .*\\vlite-s8-build-[^\\]+\\\.cargo\\config has a multi-line string; the build refuses', 'added', ''),
        @('missing rustc', @{ 'rustc -V' = @{ ExitCode = 1; Stdout = ''; Stderr = 'rustc: not found' } }, @{}, 'rustc -V failed \(exit 1\); the run refuses: rustc: not found', 'added', ''),
        @('unidentified rustc', @{ 'rustc -V' = @{ ExitCode = 0; Stdout = 'rustup: no default toolchain'; Stderr = '' } }, @{}, 'did not identify itself', 'added', ''),
        @('unidentified cargo', @{ 'cargo -V' = @{ ExitCode = 0; Stdout = 'cargo-nightly'; Stderr = '' } }, @{}, 'did not identify itself', 'added', ''),
        @('build failure', @{ 'cargo build *' = $e1BuildFailed }, @{}, '\Athe vlite-server build failed \(exit 101\); the run refuses: .*error\[E0425\].*could not compile vlite\z', 'added', ''),
        @('build without a binary', @{ 'cargo build *' = @{ ExitCode = 0; Stdout = ''; Stderr = '' } }, @{}, 'produced no binary', 'added', ''),
        @('output that appeared during the build', @{ 'cargo build *' = $e1Appears }, @{}, '\Athe tool output directory appeared during the build; a build never replaces one\z', 'added', 'output'),
        @('corrupted copy', @{}, @{ Write = $e1Corrupt }, '\Athe copied vlite-server differs from the build\z', 'added', ''),
        @('receipt not written', @{}, @{ Write = $e1DiskFull }, '\Adisk full\z', 'added', ''),
        @('receipt not written, then the output locked', @{}, @{ Write = $e1DiskFull; Remove = $e1OutputLocked },
            "\Adisk full; the refused build's output was not removed; the run refuses: output locked\z", 'added', 'output'),
        @('worktree not removed', @{ 'git -C * worktree remove *' = $e1RemoveFailed }, @{}, "\A$e1NotRemoved`: git worktree remove failed \(exit 1\); the run refuses: fatal: cannot remove\z", 'added', ''),
        @('prune failure', @{ 'git -C * worktree prune' = $e1PruneFailed }, @{}, "\A$e1NotRemoved`: git worktree prune failed \(exit 1\); the run refuses: fatal: prune\z", 'added', ''),
        @('build directory not removed', @{}, @{ Remove = $e1RemoveFails }, "\A$e1NotRemoved`: access denied\z", 'added', 'build'),
        @('build failure, then the worktree not removed', @{ 'cargo build *' = $e1BuildFailed; 'git -C * worktree remove *' = $e1RemoveFailed }, @{},
            "\Athe vlite-server build failed \(exit 101\); the run refuses: .*could not compile vlite; $e1NotRemoved`: git worktree remove failed", 'added', ''),
        @('refused output not removed', @{ 'git -C * worktree prune' = $e1PruneFailed }, @{ Remove = $e1OutputLocked },
            "\A$e1NotRemoved`: git worktree prune failed \(exit 1\); the run refuses: fatal: prune; the refused build's output was not removed; the run refuses: output locked\z", 'added', 'output')
    )) {
        Assert (-not [IO.Directory]::Exists($e1OutputDir)) "Tool build ($($case[0])) started with an output directory"
        if ($case[0] -ceq 'existing output') { $null = New-Item -ItemType Directory $e1OutputDir }
        Refuses { Invoke-E1 $case[1] $case[2] } $case[3]
        $lines = @($script:E1Calls | ForEach-Object { $_.line })
        switch ($case[4]) {
            'none' { Assert ($lines.Count -eq 0) "Tool build ($($case[0])) ran a command: $($lines -join ' | ')" }
            'unadded' {
                Assert ($lines.Count -eq 2 -and $lines[0] -clike 'git -C * worktree add *' -and $lines[1] -clike 'git -C * worktree prune') "Tool build ($($case[0])) cleanup differs: $($lines -join ' | ')"
            }
            'added' {
                Assert ($lines.Count -ge 3 -and $lines[-2] -clike 'git -C * worktree remove --force *' -and $lines[-1] -clike 'git -C * worktree prune') "Tool build ($($case[0])) did not remove its worktree: $($lines -join ' | ')"
            }
        }
        $buildLeft = @(Get-ChildItem -LiteralPath $toolBuildRoot -Force).Count
        Assert ($buildLeft -eq $(if ($case[5] -ceq 'build') { 1 } else { 0 })) "Tool build ($($case[0])) build directory: $buildLeft left"
        if ($buildLeft) { Get-ChildItem -LiteralPath $toolBuildRoot -Force | Remove-Item -Recurse -Force }
        $outputLeft = [IO.Directory]::Exists($e1OutputDir)
        Assert ($outputLeft -eq ($case[5] -ceq 'output')) "Tool build ($($case[0])) output left: $outputLeft"
        if ($outputLeft) { [IO.Directory]::Delete($e1OutputDir, $true) }
    }
    # Ruling (b): a refused config stops the build before any toolchain command. A config inside the
    # candidate worktree is candidateSha (recorded, even one setting build), and the Intune-managed
    # CARGO_HOME shape (crates-io replaced by a feed, plus that registry) is admitted.
    Refuses { Invoke-E1 @{} @{ ConfigProbe = $e1AncestorBuild } } 'sets build'
    Assert (@($script:E1Calls | Where-Object { $_.file -cin @('rustc', 'cargo') }).Count -eq 0) 'A refused cargo config still ran the toolchain'
    $e1RealHome = Get-VLiteS8CargoHome ([Environment]::GetEnvironmentVariables()) 'Q:\unused'
    $e1Intune = $utf8.GetBytes(("[source]`r`n[source.feed_proxy]`r`nregistry = `"sparse+https://example.invalid/feed/Cargo/index/`"`r`n" +
        "[source.crates-io]`r`nreplace-with = `"feed_proxy`"`r`n[registries]`r`n[registries.feed_proxy]`r`n" +
        "index = `"sparse+https://example.invalid/feed/Cargo/index/`"`r`ncredential-provider = [`"cargo:token`"]`r`n"))
    $e1Inside = $utf8.GetBytes("[build]`nrustflags = [`"-Dwarnings`"]`n")
    $script:E1Configs = [ordered]@{ '*\worktree\.cargo\config.toml' = $e1Inside; (Join-Path $e1RealHome 'config.toml') = $e1Intune }
    try { $e1ConfigTools = Invoke-E1 } finally { $script:E1Configs = [ordered]@{} }
    $e1ConfigWorktree = $script:E1Calls[0].arguments[-2]
    $e1ConfigReceipt = ConvertFrom-VLiteS8Json ($utf8.GetString([IO.File]::ReadAllBytes((Join-Path $e1OutDir 'build.json'))))
    Assert ((ConvertTo-VLiteS8Canonical $e1ConfigReceipt.cargoConfig) -ceq (ConvertTo-VLiteS8Canonical @(
        [ordered]@{ path = (Join-Path $e1ConfigWorktree '.cargo\config.toml'); bytes = $e1Inside.Length; sha256 = (Get-VLiteS8Sha256 $e1Inside); roots = @('build'); inCandidate = $true },
        [ordered]@{ path = (Join-Path $e1RealHome 'config.toml'); bytes = $e1Intune.Length; sha256 = (Get-VLiteS8Sha256 $e1Intune); roots = @('registries', 'source'); inCandidate = $false }))) "The receipt's cargo config records differ: $(ConvertTo-VLiteS8Canonical $e1ConfigReceipt.cargoConfig)"
    Assert ($e1ConfigReceipt.cargoHome -ceq $e1RealHome -and -not $utf8.GetString([IO.File]::ReadAllBytes((Join-Path $e1OutDir 'build.json'))).Contains('example.invalid')) 'The receipt carries a config value or another CARGO_HOME'
    Assert-VLiteS8ToolBuild $e1ConfigReceipt @{ runId = $runId; candidateSha = $sha; tools = $e1ConfigTools } $script:E1Binary
    [IO.Directory]::Delete($e1OutDir, $true)
    # A relative CARGO_HOME is cargo's: relative to the build's working directory, the worktree.
    $e1SavedHome = [Environment]::GetEnvironmentVariable('CARGO_HOME')
    $env:CARGO_HOME = 'e1-relative-home'
    try { $null = Invoke-E1 } finally { if ($null -eq $e1SavedHome) { Remove-Item -LiteralPath Env:CARGO_HOME } else { $env:CARGO_HOME = $e1SavedHome } }
    $e1RelativeReceipt = ConvertFrom-VLiteS8Json ($utf8.GetString([IO.File]::ReadAllBytes((Join-Path $e1OutDir 'build.json'))))
    Assert ($e1RelativeReceipt.cargoHome -ceq (Join-Path $script:E1Calls[0].arguments[-2] 'e1-relative-home')) "A relative CARGO_HOME was not resolved against the worktree: $($e1RelativeReceipt.cargoHome)"
    [IO.Directory]::Delete($e1OutDir, $true)
    # Tool mode: offline, from the manifest's runId and candidateSha, into the manifest directory.
    # With no build variable set (as on the operator machine), the receipt records [] and is admitted.
    # CI's workflow env sets CARGO_PROFILE_DEV_DEBUG and CARGO_PROFILE_TEST_DEBUG (cleared names); a
    # sentinel stands in for them everywhere. Each is deleted for the run, never emptied: PowerShell 7
    # passes $null to a string parameter as "", and an empty variable is still a set variable.
    $script:E1Change = @{}
    $script:E1Calls.Clear()
    $e1Sentinel = 'CARGO_PROFILE_E1_SENTINEL'
    $e1Saved = @{ $e1Sentinel = [Environment]::GetEnvironmentVariable($e1Sentinel) }
    try {
        [Environment]::SetEnvironmentVariable($e1Sentinel, 'e1-sentinel')
        $e1Set = Get-VLiteS8BuildClearedEnvironment
        foreach ($name in $e1Set) {
            if (-not $e1Saved.ContainsKey($name)) { $e1Saved[$name] = [Environment]::GetEnvironmentVariable($name) }
            [Environment]::SetEnvironmentVariable($name, [NullString]::Value)
        }
        $e1Left = Get-VLiteS8BuildClearedEnvironment
        $toolMode = Invoke-VLiteS8Qualification Tool (Copy-Doc $manifest) $toolOut $null -BuildRunner $e1Runner -BuildRoot $toolBuildRoot -ConfigProbe { param($Path) $null }
    } finally {
        foreach ($name in @($e1Saved.Keys)) {
            if ($null -eq $e1Saved[$name]) { [Environment]::SetEnvironmentVariable($name, [NullString]::Value) }
            else { [Environment]::SetEnvironmentVariable($name, $e1Saved[$name]) }
        }
    }
    Assert ($e1Set -ccontains $e1Sentinel -and $e1Left.Count -eq 0) "Clearing the build variables left some set: [$($e1Left -join ',')] of [$($e1Set -join ',')]"
    Assert ($null -eq [Environment]::GetEnvironmentVariable($e1Sentinel)) "$e1Sentinel was not restored to absent"
    Assert ($toolMode.status -ceq 'S8_TOOL_BUILT' -and $toolMode.azureCalls -eq 0 -and @($toolMode.reasons).Count -eq 0) "Tool mode refused: $($toolMode.reasons -join '; ')"
    Assert ((@(Format-VLiteS8Result $toolMode) -join "`n") -ceq ("S8_TOOL_BUILT`nqualification=INCOMPLETE`nazureCalls=0`nreasons=[]`ntools=" +
        (ConvertTo-VLiteS8Canonical $toolMode.tools))) 'Tool mode output differs'
    Assert ($script:E1Calls[0].line -ceq "git -C $($script:VLiteS8Repo) -c core.autocrlf=false -c core.eol=lf worktree add --detach $($script:E1Calls[0].arguments[-2]) $sha" -and
        $script:E1Calls[0].arguments[-2].StartsWith("$toolBuildRoot\", [StringComparison]::Ordinal)) 'Tool mode did not build from the harness checkout in its build root'
    $toolReceipt = Read-VLiteS8RecordJson $toolOut $toolMode.tools.vliteServerBuild 'tools.vliteServerBuild'
    Assert ($toolReceipt.environmentCleared -is [array] -and $toolReceipt.environmentCleared.Count -eq 0) "No cleared variable was not recorded as []: recorded [$(@($toolReceipt.environmentCleared) -join ',')]"
    Assert-VLiteS8ToolBuild $toolReceipt @{ runId = $runId; candidateSha = $sha; tools = $toolMode.tools } ([IO.File]::ReadAllBytes((Join-Path $toolOut $toolMode.tools.vliteServer.path)))
    [IO.Directory]::Delete((Join-Path $toolOut "vlite-server-build-$sha"), $true)
    foreach ($case in @(@(@(1, 2), 'must be a JSON object'), @(@{ runId = $runId }, 'candidateSha must be a full lowercase Git SHA'))) {
        $refused = Invoke-VLiteS8Qualification Tool $case[0] $toolOut $null -BuildRunner $e1Runner -BuildRoot $toolBuildRoot -ConfigProbe { param($Path) $null }
        Assert ($refused.status -ceq 'S8_REFUSED' -and ($refused.reasons -join '; ') -match $case[1] -and $refused.azureCalls -eq 0) "Tool mode did not refuse: $($case[1])"
    }
    $toolConfigRefused = Invoke-VLiteS8Qualification Tool (Copy-Doc $manifest) $toolOut $null -BuildRunner $e1Runner -BuildRoot $toolBuildRoot -ConfigProbe $e1AncestorBuild
    Assert ($toolConfigRefused.status -ceq 'S8_REFUSED' -and ($toolConfigRefused.reasons -join '; ') -match 'sets build; the build refuses' -and
        -not [IO.Directory]::Exists((Join-Path $toolOut "vlite-server-build-$sha"))) "Tool mode did not pass its config probe to the build: $($toolConfigRefused.reasons -join '; ')"
    # Without a probe, Tool mode reads cargo's real config files: here one in an ancestor of the worktree.
    $e1RealConfig = Join-Path $toolBuildRoot '.cargo\config.toml'
    $null = New-Item -ItemType Directory (Split-Path -Parent $e1RealConfig)
    [IO.File]::WriteAllText($e1RealConfig, "[build]`njobs = 1`n")
    try { $toolRealRefused = Invoke-VLiteS8Qualification Tool (Copy-Doc $manifest) $toolOut $null -BuildRunner $e1Runner -BuildRoot $toolBuildRoot }
    finally { Remove-Item -LiteralPath (Split-Path -Parent $e1RealConfig) -Recurse -Force }
    Assert ($toolRealRefused.status -ceq 'S8_REFUSED' -and ($toolRealRefused.reasons -join '; ') -match ([regex]::Escape("cargo config $e1RealConfig sets build; the build refuses"))) "Tool mode did not read the real cargo config: $($toolRealRefused.reasons -join '; ')"

    # Decision 21 ruling (b) of 2026-12-02: cargo's config files and environment. Discovery is
    # cargo's (the working directory, every ancestor to the root, then CARGO_HOME), and the line
    # scanner refuses anything it cannot classify.
    foreach ($name in 'CARGO_INCREMENTAL', 'CARGO_BUILD_JOBS', 'CARGO_PROFILE_RELEASE_LTO', 'CARGO_TARGET_DIR', 'CARGO_ENCODED_RUSTFLAGS',
        'CARGO_UNSTABLE_BUILD_STD', 'CARGO_HOMEX', 'RUSTFLAGS', 'RUSTDOCFLAGS', 'RUSTC_WRAPPER', 'RUSTC_WORKSPACE_WRAPPER', 'RUSTC', 'RUSTC_BOOTSTRAP', 'RUSTDOC') {
        Assert (Test-VLiteS8BuildClearedName $name) "$name is not cleared"
    }
    foreach ($name in 'CARGO_HOME', 'CARGO_NET_RETRY', 'CARGO_HTTP_TIMEOUT', 'CARGO_REGISTRIES_FEED_TOKEN', 'CARGO_REGISTRY_TOKEN', 'CARGO_TERM_COLOR',
        'CARGO', 'CARGOX', 'RUSTUP_TOOLCHAIN', 'RUSTDOCX', 'PATH', 'cargo_incremental', 'CARGO_INCREMENTAL=0') {
        Assert (-not (Test-VLiteS8BuildClearedName $name)) "$name is cleared"
    }
    $cfgWorktree = 'Q:\b\s8\wt'
    $cfgHome = 'C:\vlite-s8-home\.cargo'
    $cfgPaths = Get-VLiteS8CargoConfigPaths $cfgWorktree $cfgHome
    Assert (($cfgPaths -join '|') -ceq (@('Q:\b\s8\wt\.cargo\config', 'Q:\b\s8\wt\.cargo\config.toml', 'Q:\b\s8\.cargo\config', 'Q:\b\s8\.cargo\config.toml',
        'Q:\b\.cargo\config', 'Q:\b\.cargo\config.toml', 'Q:\.cargo\config', 'Q:\.cargo\config.toml', "$cfgHome\config", "$cfgHome\config.toml") -join '|')) "Cargo config discovery differs: $($cfgPaths -join ' | ')"
    Assert ((Get-VLiteS8CargoConfigPaths $cfgWorktree 'Q:\B\.CARGO').Count -eq 8) 'A CARGO_HOME that is an ancestor''s .cargo was listed twice'
    foreach ($case in @(
        @(@{ CARGO_HOME = 'D:\ch'; USERPROFILE = 'C:\Users\u' }, 'D:\ch'),
        @(@{ cargo_home = 'D:\ch' }, 'D:\ch'),
        @(@{ CARGO_HOME = 'rel\ch'; USERPROFILE = 'C:\Users\u' }, 'Q:\b\s8\wt\rel\ch'),
        @(@{ USERPROFILE = 'C:\Users\u' }, 'C:\Users\u\.cargo'),
        @(@{ CARGO_HOME = ''; USERPROFILE = 'C:\Users\u' }, 'C:\Users\u\.cargo')
    )) {
        $got = Get-VLiteS8CargoHome $case[0] $cfgWorktree
        Assert ($got -ceq $case[1]) "CARGO_HOME from $(ConvertTo-VLiteS8Canonical $case[0]) is $got, not $($case[1])"
    }
    foreach ($environment in @(@{}, @{ USERPROFILE = 'relative' }, @{ HOME = 'C:\Users\u' })) {
        Refuses { Get-VLiteS8CargoHome $environment $cfgWorktree } 'there is no CARGO_HOME and no absolute USERPROFILE'
    }
    function Get-TestRoots([string]$Text) { (Get-VLiteS8CargoConfigRoots ($utf8.GetBytes($Text))) -join ',' }
    $cfgIntune = $utf8.GetString($e1Intune)
    foreach ($case in @(
        @($cfgIntune, 'registries,source'),
        @((([string][char]0xfeff) + $cfgIntune), 'registries,source'),
        @('', ''),
        @("# only a comment`n`n   `n", ''),
        @("net.retry = 3`nterm = { verbose = false } # inline`n[http]`ntimeout = 30`n", 'http,net,term'),
        @("[alias]`nb = [`n  `"build`", # a comment`n  `"--release`",`n]`n[cache]`nauto-clean-frequency = `"never`"`n", 'alias,cache'),
        @("[registries]`n`"my-feed`" = { index = `"sparse+https://example.invalid/index/`" }`n", 'registries'),
        @("[source.crates-io]`nreplace-with = `"a#b`" # a comment, not the value`n", 'source'),
        @("[ source . 'crates-io' ]`nreplace-with = 'feed'`n", 'source'),
        @("[source]`nescaped = `"a\`"]`" # an escaped quote`n", 'source'),
        @(("credential-alias.feed = `"cargo:token`"`ncargo-new.vcs = `"none`"`n[install]`nroot = `"C:\\x`"`n[doc]`nbrowser = `"x`"`n" +
            "[future-incompat-report]`nfrequency = `"never`"`n[registry]`ndefault = `"feed`"`n"), 'cargo-new,credential-alias,doc,future-incompat-report,install,registry')
    )) {
        $got = Get-TestRoots $case[0]
        Assert ($got -ceq $case[1]) "Cargo config roots of $(ConvertTo-Json -Compress -InputObject $case[0]) are '$got', not '$($case[1])'"
    }
    function Get-TestRecords([hashtable]$Files) {
        Get-VLiteS8CargoConfigRecords $cfgPaths $cfgWorktree { param([string]$Path) if ($Files.ContainsKey($Path)) { , $utf8.GetBytes($Files[$Path]) } }
    }
    $cfgAncestor = 'Q:\b\.cargo\config.toml'
    foreach ($case in @(
        @('build', "[build]`nrustflags = [`"-Copt-level=0`"]`n"),
        @('target', "[target.x86_64-pc-windows-msvc]`nlinker = `"lld-link`"`n"),
        @('profile', "profile = { release = { lto = false } }`n"),
        @('env', "[env]`nRUST_LOG = `"trace`"`n"),
        @('patch', "[patch.crates-io]`nserde = { path = `"../serde`" }`n"),
        @('paths', "paths = [`"../serde`"]`n"),
        @('unstable', "unstable.build-std = [`"std`"]`n"),
        @('host', "[host]`nlinker = `"lld`"`n"),
        @('include', "include = [`"other.toml`"]`n"),
        @('gc', "[gc.auto]`nfrequency = `"never`"`n"),
        @('Build', "[Build]`njobs = 1`n"),
        @('build', "[source.crates-io]`nreplace-with = `"feed`"`n[[build]]`n")
    )) {
        Refuses { Get-TestRecords @{ $cfgAncestor = $case[1] } } ('\Acargo config ' + [regex]::Escape($cfgAncestor) + " sets $($case[0]); the build refuses \(decision 21 ruling b\)\z")
    }
    # Outside the candidate every root the ruling allows is admitted (the list is the ruling's, not
    # read back from the harness).
    $cfgAllowedRoots = @('alias', 'cache', 'cargo-new', 'credential-alias', 'doc', 'future-incompat-report', 'http', 'install', 'net',
        'registries', 'registry', 'source', 'term')
    $cfgAllowedRecords = Get-TestRecords @{ $cfgAncestor = ((@($cfgAllowedRoots | ForEach-Object { "$_.e1 = 1" }) -join "`n") + "`n") }
    Assert ($cfgAllowedRecords.Count -eq 1 -and (@($cfgAllowedRecords[0].roots) -join ',') -ceq ($cfgAllowedRoots -join ',') -and
        $cfgAllowedRecords[0].inCandidate -eq $false) "The allowed roots were not all admitted outside the candidate: $(ConvertTo-VLiteS8Canonical $cfgAllowedRecords)"
    foreach ($case in @(
        @("alias.b = `"`"`"build`"`"`"`n", 'has a multi-line string'),
        @("alias.b = '''build'''`n", 'has a multi-line string'),
        @("[`"build`"]`njobs = 1`n", 'line 1 has a quoted root key'),
        @("`"build`".jobs = 1`n", 'line 1 has a quoted root key'),
        @("'build' = { jobs = 1 }`n", 'line 1 has a quoted root key'),
        @("[source]`nbuild`n", 'line 2 is neither a table header nor a key/value'),
        @("= 1`n", 'line 1 is neither a table header nor a key/value'),
        @("[build] jobs = 1`n", 'line 1 is neither a table header nor a key/value'),
        @("[source]]`n", 'line 1 is neither a table header nor a key/value'),
        @("[[source]`n", 'line 1 is neither a table header nor a key/value'),
        @("net.retry = `"3`n", 'line 1 has an unterminated string'),
        @("net.retry = ]`n", 'line 1 closes a bracket it did not open'),
        @("alias.b = [`n`"build`"`n", 'has an unterminated value'),
        @("[source]`rreplace-with = `"x`"`n", 'has a bare carriage return')
    )) {
        Refuses { Get-TestRecords @{ $cfgAncestor = $case[0] } } ('\Acargo config ' + [regex]::Escape($cfgAncestor) + ' ' + $case[1] + '; the build refuses \(decision 21 ruling b\)\z')
    }
    Refuses { Get-VLiteS8CargoConfigRecords $cfgPaths $cfgWorktree { param($Path) if ($Path -ceq $cfgAncestor) { , [byte[]](0x5b, 0xff, 0x5d) } } } 'is not UTF-8'
    Refuses { Get-VLiteS8CargoConfigRecords $cfgPaths $cfgWorktree { param($Path) if ($Path -ceq $cfgAncestor) { '[build]' } } } 'could not be read; the build refuses'
    # Inside the candidate worktree a config is recorded whatever it sets, even unclassified.
    $cfgTriple = "alias.b = `"`"`"x`"`"`"`n"
    $cfgBuild = "[build]`nrustflags = [`"-Dwarnings`"]`n"
    $cfgRecords = Get-TestRecords @{ 'Q:\b\s8\wt\.cargo\config' = $cfgTriple; 'Q:\b\s8\wt\.cargo\config.toml' = $cfgBuild; "$cfgHome\config.toml" = $cfgIntune }
    $cfgRecord = { param([string]$Path, [string]$Text, $Roots, [bool]$Inside) [ordered]@{ path = $Path; bytes = $utf8.GetBytes($Text).Length
        sha256 = (Get-VLiteS8Sha256 $utf8.GetBytes($Text)); roots = $Roots; inCandidate = $Inside } }
    Assert ((ConvertTo-VLiteS8Canonical $cfgRecords) -ceq (ConvertTo-VLiteS8Canonical @((& $cfgRecord 'Q:\b\s8\wt\.cargo\config' $cfgTriple $null $true),
        (& $cfgRecord 'Q:\b\s8\wt\.cargo\config.toml' $cfgBuild @('build') $true), (& $cfgRecord "$cfgHome\config.toml" $cfgIntune @('registries', 'source') $false)))) "Cargo config records differ: $(ConvertTo-VLiteS8Canonical $cfgRecords)"
    Assert ((Get-TestRecords @{}).Count -eq 0) 'Records were made up without a config file'
    # The default probe reads exactly a file's bytes, and nothing for a directory or a missing file.
    $cfgProbeDir = Join-Path $toolOut 'cfg-probe'
    $null = New-Item -ItemType Directory (Join-Path $cfgProbeDir 'config.toml')
    [IO.File]::WriteAllBytes((Join-Path $cfgProbeDir 'config'), [byte[]](1, 2, 3))
    $cfgRead = & $script:VLiteS8CargoConfigProbe (Join-Path $cfgProbeDir 'config')
    Assert ($cfgRead -is [byte[]] -and ($cfgRead -join ',') -ceq '1,2,3') 'The default probe did not return the file''s bytes'
    Assert ($null -eq (& $script:VLiteS8CargoConfigProbe (Join-Path $cfgProbeDir 'config.toml')) -and
        $null -eq (& $script:VLiteS8CargoConfigProbe (Join-Path $cfgProbeDir 'missing'))) 'The default probe read a directory or a missing file'
    Remove-Item -LiteralPath $cfgProbeDir -Recurse -Force

    # Slice E2 (decision 20(d), D3 rulings): image phase 1 under its own manifest and plan. It takes
    # the run's one baseline, creates the ACR through the ledgered path, builds the production target
    # with an az acr run of its BuildKit task from a byte-exact worktree (batch 72c), and writes the receipt that phase 2 binds.
    $e2Valid = Test-VLiteS8ImageInputs $imageInputs $local
    Assert $e2Valid.Valid "Phase-1 inputs refused: $($e2Valid.Reasons -join '; ')"
    foreach ($case in @(
        @('a deployment manifest field', { param($i) $i.image = @{} }, 's8-image-inputs must hold exactly'),
        @('a missing field', { param($i) $i.Remove('harnessSha') }, 's8-image-inputs must hold exactly'),
        @('another schema', { param($i) $i.schema = 's8-inputs' }, 'version 1 required'),
        @('version 2', { param($i) $i.version = 2 }, 'version 1 required'),
        @('a version string', { param($i) $i.version = '1' }, 'version 1 required'),
        @('a stale manifest', { param($i) $i.createdAt = [DateTimeOffset]::UtcNow.AddHours(-2).ToString('o') }, 'stale/future'),
        @('a future manifest', { param($i) $i.createdAt = [DateTimeOffset]::UtcNow.AddMinutes(10).ToString('o') }, 'stale/future'),
        @('a time without an offset', { param($i) $i.createdAt = '2026-12-02T10:00:00' }, 'offset-bearing'),
        @('a symbolic candidate', { param($i) $i.candidateSha = 'HEAD' }, 'candidateSha must be a full lowercase Git SHA'),
        @('an upper-case harness SHA', { param($i) $i.harnessSha = $sha.ToUpperInvariant() }, 'harnessSha must be a full lowercase Git SHA'),
        @('a harness that is not an ancestor', { param($i) $i.harnessSha = 'e' * 40 }, 'git merge-base failed'),
        @('a malformed runId', { param($i) $i.runId = 'ABCDEF123456' }, 'runId must be 12 lowercase hex characters'),
        @('a numeric runId', { param($i) $i.runId = 123456789012 }, 'runId must be 12 lowercase hex characters'),
        @('another subscription', { param($i) $i.infrastructure.subscriptionId = '00000000-0000-0000-0000-000000000000' }, 'subscription/RG mismatch'),
        @('another group', { param($i) $i.infrastructure.resourceGroup = 'vlite-ha-other' }, 'subscription/RG mismatch'),
        @('another environment', { param($i) $i.infrastructure.environmentId = $originals[2].id }, 'reused qual environment'),
        @('an extra infrastructure field', { param($i) $i.infrastructure.location = 'eastus' }, 'infrastructure must hold exactly'),
        @('six originals', { param($i) $i.infrastructure.originals = @($i.infrastructure.originals | Select-Object -First 6) }, 'seven decision-20\(e\) originals'),
        @('another ME_ group', { param($i) $i.infrastructure.managedGroupId = $managed + 'x' }, 'managed ME_ group')
    )) {
        $copy = Copy-Doc $imageInputs
        & $case[1] $copy | Out-Null
        $result = Test-VLiteS8ImageInputs $copy $local
        Assert (-not $result.Valid -and ($result.Reasons -join '; ') -match $case[2]) "Phase-1 inputs ($($case[0])) admitted or refused for the wrong reason: $($result.Reasons -join '; ')"
    }
    foreach ($state in @(@{ head = $sha; dirty = $true }, @{ head = ('e' * 40); dirty = $false }, @{ head = $sha; dirty = 'no' }, @{ head = $sha })) {
        $result = Test-VLiteS8ImageInputs $imageInputs $state
        Assert (-not $result.Valid -and ($result.Reasons -join '; ') -match 'dirty/unverified campaign checkout|does not match local HEAD') "Phase-1 inputs admitted from checkout $(ConvertTo-VLiteS8Canonical $state)"
    }
    # The harness must precede the candidate, in that order. A child commit object of HEAD (written
    # with commit-tree, never referenced, so a shallow CI checkout works too) plays a later candidate.
    $e2Child = (& git -C $repoRoot -c user.name=s8 -c user.email=s8@example.invalid commit-tree --no-gpg-sign "$sha^{tree}" -p $sha -m 's8 ancestor probe').Trim()
    Assert ($e2Child -cmatch '\A[0-9a-f]{40}\z') "commit-tree wrote no child commit: $e2Child"
    $e2Later = Copy-Doc $imageInputs
    $e2Later.candidateSha = $e2Child
    $result = Test-VLiteS8ImageInputs $e2Later @{ head = $e2Child; dirty = $false }
    Assert $result.Valid "A harness strictly before the candidate was refused: $($result.Reasons -join '; ')"
    $e2Later.candidateSha = $sha
    $e2Later.harnessSha = $e2Child
    $result = Test-VLiteS8ImageInputs $e2Later $local
    Assert (-not $result.Valid -and ($result.Reasons -join '; ') -match 'git merge-base failed') "A harness after the candidate was admitted: $($result.Reasons -join '; ')"
    Assert ($phase1Plan.phase -ceq 'image' -and (@($phase1Plan.resources | ForEach-Object { $_.id }) -join ',') -ceq $registryId -and
        @($phase1Plan.grants).Count -eq 0 -and $phase1Plan.imports.Count -eq 0) 'The phase-1 plan owns more than the run ACR'
    Assert ($phase1Plan.planSha256 -ceq (Get-VLiteS8Sha256 ($utf8.GetBytes((ConvertTo-VLiteS8Canonical $imageInputs))))) 'The phase-1 plan hash is not the hash of its manifest'
    Assert ($phase1Plan.expires -ceq ([DateTimeOffset]::Parse($imageInputs.createdAt, [Globalization.CultureInfo]::InvariantCulture).ToUniversalTime().AddDays(1).ToString('yyyy-MM-ddTHH:mm:ssZ'))) 'The phase-1 plan does not expire one day after its manifest'
    Assert ((ConvertTo-VLiteS8Canonical (Get-VLiteS8DesiredBody $phase1Plan $phase1Plan.resources[0] $null)) -ceq
        ('{"location":"westus2","properties":{"adminUserEnabled":false},"sku":{"name":"Basic"},"tags":{"vliteMeasurement":"' + $runId +
        '","vliteMeasurementExpires":"' + $phase1Plan.expires + '","vliteMeasurementOwner":"ha-harness"}}')) 'The registry body is not Basic without an admin user'
    Assert ((Get-VLiteS8OperationId $phase1Plan.resources[0]) -ceq 'create-registry') 'The registry create has another operation ID'
    Refuses { Invoke-VLiteS8Transport Transport { throw 'no request may leave' } @{ action = 'CreateExact'; id = $registryId } (New-VLiteS8Plan $manifest $scratch) @{} } 'the registry is imported from phase 1; phase 2 never creates it'
    # The build, through a fake runner that does what git and az do.
    $script:E2Calls = [Collections.Generic.List[object]]::new()
    $script:E2Change = @{}
    $script:E2Digest = "sha256:$('a' * 64)"
    $script:E2Run = { @{ runId = 'ca7'; status = 'Succeeded'; outputImages = @(@{ registry = $login; repository = 'vlite-s8'; tag = $sha; digest = $script:E2Digest }) } }
    # Rehearsal ruling 9: the image's help, as `az acr task logs` prints it around the help run's container output.
    $e2HelpText = "usage: vlite-server <database-path> $script:VLiteS8HelpLine`nserver flags: $($script:VLiteS8Flags -join ' ')`n"
    $script:E2HelpLog = "2026/12/05 10:00:02 Launching container with name: acb_step_0`r`nVLITE_S8_HELP_BEGIN`r`n" + $e2HelpText.Replace("`n", "`r`n") +
        "VLITE_S8_HELP_END`r`nRun ID: cb3 was successful after 10s`r`n"
    $e2Runner = {
        param([string]$File, [string[]]$Arguments, [string]$WorkingDirectory, [string[]]$Unset)
        $line = "$File $($Arguments -join ' ')"
        $script:E2Calls.Add(@{ file = $File; arguments = @($Arguments); directory = $WorkingDirectory; unset = @($Unset); line = $line })
        foreach ($pattern in @($script:E2Change.Keys)) {
            if ($line -clike $pattern) {
                $change = $script:E2Change[$pattern]
                if ($change -is [scriptblock]) { return (& $change $Arguments) }
                return $change
            }
        }
        $ok = @{ ExitCode = 0; Stdout = ''; Stderr = '' }
        if ($line -clike 'git -C * worktree add --detach *') { $null = [IO.Directory]::CreateDirectory($Arguments[-2]); Add-TestImageBuildTask $Arguments[-2]; return $ok }
        if ($line -clike 'git -C * rev-parse HEAD') { return @{ ExitCode = 0; Stdout = "$sha`n"; Stderr = '' } }
        if ($line -clike 'git -C * status --porcelain --untracked-files=all') { return $ok }
        if ($line -clike 'git -C * worktree remove --force *') { [IO.Directory]::Delete($Arguments[-1], $true); return $ok }
        if ($line -clike 'git -C * worktree prune') { return $ok }
        if ($line -clike $script:TestImageBuildLine) { return @{ ExitCode = 0; Stdout = (ConvertTo-Json -InputObject (& $script:E2Run) -Depth 5); Stderr = 'WARNING: Queued a run with ID: ca7' } }
        if ($line -clike 'az acr repository show *') { return @{ ExitCode = 0; Stdout = (ConvertTo-Json -InputObject @{ name = $sha; digest = $script:E2Digest }); Stderr = '' } }
        if ($line -clike 'az acr run *') {
            $taskPath = Get-VLiteS8ArgumentValue $Arguments '--file'
            $taskBytes = [IO.File]::ReadAllBytes($taskPath)
            if ((Split-Path -Leaf $taskPath) -ceq 'image-help.yaml') {
                Assert ([string]::Equals($utf8.GetString($taskBytes), (Get-VLiteS8ImageHelpTask -Registry "vhas8${runId}acr" -Repository 'vlite-s8' -Digest $script:E2Digest), [StringComparison]::Ordinal) -and $taskBytes[0] -eq 118) 'The help task is not pinned to the receipt''s DIGEST, UTF-8 without BOM'
                Assert ([IO.Path]::GetDirectoryName([IO.Path]::GetDirectoryName($taskPath)) -ceq $toolBuildRoot -and
                    (Split-Path -Leaf ([IO.Path]::GetDirectoryName($taskPath))) -cmatch "\Avlite-s8-help-$runId-[0-9a-f]{32}\z") 'The help task is outside its private run-owned directory'
                return @{ ExitCode = 0; Stdout = '{"runId":"cb3","status":"Succeeded"}'; Stderr = '' }
            }
            Assert ([string]::Equals($utf8.GetString($taskBytes), (Get-VLiteS8BinaryHashTask -Registry "vhas8${runId}acr" -Repository 'vlite-s8' -Digest $script:E2Digest), [StringComparison]::Ordinal)) 'Hash task is not pinned to the readback DIGEST, UTF-8 without BOM'
            Assert ([string]::Equals([IO.Path]::GetDirectoryName($taskPath), [IO.Path]::GetDirectoryName($script:E2Calls[0].arguments[-2]), [StringComparison]::Ordinal)) 'Hash task is outside the private build directory'
            return @{ ExitCode = 0; Stdout = '{"runId":"cb2","status":"Succeeded"}'; Stderr = '' }
        }
        if ($line -clike 'az acr task logs *') {
            if ((Get-VLiteS8ArgumentValue $Arguments '--run-id') -ceq 'cb3') { return @{ ExitCode = 0; Stdout = $script:E2HelpLog; Stderr = '' } }
            return @{ ExitCode = 0; Stdout = ('VLITE_S8_BINARY_SHA256=' + ('b7' * 32) + "`r`n`r`nRun ID: cb2 was successful after 6s`r`n"); Stderr = '' }
        }
        throw "unexpected command: $line"
    }
    function Invoke-E2Build([hashtable]$Change = @{}, [hashtable]$Parameters = @{}) {
        $script:E2Change = $Change
        $script:E2Calls.Clear()
        $arguments = @{ Plan = $phase1Plan; Repository = $repoRoot; BuildRoot = $toolBuildRoot; Runner = $e2Runner }
        foreach ($key in @($Parameters.Keys)) { $arguments[$key] = $Parameters[$key] }
        Invoke-VLiteS8ImageBuild @arguments
    }
    $e2Build = Invoke-E2Build
    $e2Worktree = $script:E2Calls[0].arguments[-2]
    $e2Acr = "vhas8${runId}acr"
    $e2Expected = @("git -C $repoRoot -c core.autocrlf=false -c core.eol=lf worktree add --detach $e2Worktree $sha",
        "git -C $e2Worktree rev-parse HEAD", "git -C $e2Worktree status --porcelain --untracked-files=all",
        "az acr run --registry $e2Acr --resource-group vlite-ha-test-20261126 --subscription $subscription --platform linux/amd64 --timeout 14400 --no-logs --output json --file deploy/azure-container-apps/ha/s8-image-build.yaml --set tag=$sha $e2Worktree",
        "az acr repository show --name $e2Acr --image vlite-s8:$sha --subscription $subscription --output json",
        "az acr run --registry $e2Acr --subscription $subscription --platform linux/amd64 --timeout 600 --no-logs --output json --file $(Join-Path ([IO.Path]::GetDirectoryName($e2Worktree)) 'binary-hash.yaml') /dev/null",
        "az acr task logs --registry $e2Acr --run-id cb2 --subscription $subscription",
        "git -C $repoRoot worktree remove --force $e2Worktree", "git -C $repoRoot worktree prune")
    Assert ((@($script:E2Calls | ForEach-Object { $_.line }) -join "`n") -ceq ($e2Expected -join "`n")) "Image build commands differ:`n$(@($script:E2Calls | ForEach-Object { $_.line }) -join "`n")"
    Assert ($script:E2Calls[3].directory -ceq $e2Worktree -and @($script:E2Calls | Where-Object { @($_.unset).Count }).Count -eq 0) 'The image build ran outside its worktree or cleared variables'
    Assert ([IO.Path]::GetDirectoryName([IO.Path]::GetDirectoryName($e2Worktree)) -ceq $toolBuildRoot -and
        (Split-Path -Leaf ([IO.Path]::GetDirectoryName($e2Worktree))) -cmatch "\Avlite-s8-build-$runId-[0-9a-f]{32}\z") 'The image build did not use a fresh run-owned directory'
    Assert ([string]::Equals((@($e2Build.Keys) -join ','), 'buildRunId,digest,builtAt,binary_sha256,binary_run_id', [StringComparison]::Ordinal) -and
        [string]::Equals($e2Build.binary_sha256, ('b7' * 32), [StringComparison]::Ordinal) -and [string]::Equals($e2Build.binary_run_id, 'cb2', [StringComparison]::Ordinal) -and $e2Build.buildRunId -ceq 'ca7' -and $e2Build.digest -ceq $script:E2Digest -and
        $null -ne (ConvertTo-VLiteS8InputTime $e2Build.builtAt)) "The build facts differ: $(ConvertTo-VLiteS8Canonical $e2Build)"
    Assert (@(Get-ChildItem -LiteralPath $toolBuildRoot -Force).Count -eq 0) 'The image build left its build directory'
    $e2Images = { param($Images) $run = & $script:E2Run; $run.outputImages = $Images; ConvertTo-Json -InputObject $run -Depth 5 }
    $e2Image = @{ registry = $login; repository = 'vlite-s8'; tag = $sha; digest = "sha256:$('a' * 64)" }
    $e2With = { param([string]$Field, $Value) $image = Copy-Doc $e2Image; $image[$Field] = $Value; return ,@($image) }
    $e2Output = { param([string]$Text) @{ ExitCode = 0; Stdout = $Text; Stderr = '' } }
    $e2RemoveFails = { param($Path) if ((Split-Path -Leaf $Path) -clike 'vlite-s8-build-*') { throw 'access denied' }; [IO.Directory]::Delete($Path, $true) }
    $e2RemoveSilent = { param($Path) if ((Split-Path -Leaf $Path) -clike 'vlite-s8-build-*') { return }; [IO.Directory]::Delete($Path, $true) }
    $e2NotRemoved = 'the build directory or its worktree was not removed; the run refuses'
    foreach ($case in @(
        # name, runner changes, parameters, refusal, commands that ran, build directory left
        @('build root in the checkout', @{}, @{ BuildRoot = (Join-Path $repoRoot 'target') }, 'must be outside the checkout', 'none', 0),
        @('worktree add failure', @{ 'git -C * worktree add *' = @{ ExitCode = 128; Stdout = ''; Stderr = 'fatal: invalid reference' } }, @{}, '\Agit worktree add failed \(exit 128\)', 'unadded', 0),
        @('worktree at another commit', @{ 'git -C * rev-parse HEAD' = (& $e2Output ('e' * 40)) }, @{}, 'is at e{40}, not candidateSha', 'added', 0),
        @('dirty worktree', @{ 'git -C * status *' = (& $e2Output '?? stray.txt') }, @{}, 'candidate worktree is not clean', 'added', 0),
        @('a candidate without the BuildKit task', @{ 'git -C * worktree add --detach *' = { param($Arguments) $null = [IO.Directory]::CreateDirectory($Arguments[-2]); @{ ExitCode = 0; Stdout = ''; Stderr = '' } } },
            @{}, '\Athe candidate''s image build task \(deploy/azure-container-apps/ha/s8-image-build\.yaml\) is not the BuildKit task; the run refuses\z', 'added', 0),
        @('failed build', @{ $script:TestImageBuildLine = @{ ExitCode = 1; Stdout = ''; Stderr = "ERROR: The run with ID 'ca7' finished with unsuccessful status 'Failed'" } }, @{}, "\Athe image build \(az acr run\) failed \(exit 1\); the run refuses: ERROR: The run with ID 'ca7' finished", 'added', 0),
        @('failed run status', @{ $script:TestImageBuildLine = (& $e2Output ((& $e2Images @($e2Image)).Replace('"Succeeded"', '"Failed"'))) }, @{}, 'did not succeed \(run ca7, status Failed\)', 'added', 0),
        @('run without an ID', @{ $script:TestImageBuildLine = (& $e2Output ((& $e2Images @($e2Image)).Replace('"ca7"', '"c a7"'))) }, @{}, 'the image build \(az acr run\) did not succeed', 'added', 0),
        @('build output that is not JSON', @{ $script:TestImageBuildLine = (& $e2Output 'Queued a build with ID: ca7') }, @{}, 'the image build \(az acr run\) returned no JSON object', 'added', 0),
        @('build output that is a list', @{ $script:TestImageBuildLine = (& $e2Output '[]') }, @{}, 'the image build \(az acr run\) returned no JSON object', 'added', 0),
        @('failed show', @{ 'az acr repository show *' = @{ ExitCode = 3; Stdout = ''; Stderr = 'ERROR: manifest unknown' } }, @{}, 'az acr repository show failed \(exit 3\)', 'added', 0),
        @('no digest', @{ 'az acr repository show *' = (& $e2Output '{"name":"x"}') }, @{}, 'returned no image digest', 'added', 0),
        @('an upper-case digest', @{ 'az acr repository show *' = (& $e2Output ('{"digest":"sha256:' + ('A' * 64) + '"}')) }, @{}, 'returned no image digest', 'added', 0),
        @('no output images', @{ $script:TestImageBuildLine = (& $e2Output '{"runId":"ca7","status":"Succeeded"}') }, @{}, 'did not push exactly the shown image', 'added', 0),
        @('one output image as an object', @{ $script:TestImageBuildLine = (& $e2Output (& $e2Images $e2Image)) }, @{}, 'did not push exactly the shown image', 'added', 0),
        @('two output images', @{ $script:TestImageBuildLine = (& $e2Output (& $e2Images @($e2Image, $e2Image))) }, @{}, 'did not push exactly the shown image', 'added', 0),
        @('an output entry that is not an image', @{ $script:TestImageBuildLine = (& $e2Output (& $e2Images @('junk', $e2Image))) }, @{}, 'did not push exactly the shown image', 'added', 0),
        @('another output digest', @{ $script:TestImageBuildLine = (& $e2Output (& $e2Images (& $e2With 'digest' "sha256:$('b' * 64)"))) }, @{}, 'did not push exactly the shown image', 'added', 0),
        @('another output tag', @{ $script:TestImageBuildLine = (& $e2Output (& $e2Images (& $e2With 'tag' 'latest'))) }, @{}, 'did not push exactly the shown image', 'added', 0),
        @('another output repository', @{ $script:TestImageBuildLine = (& $e2Output (& $e2Images (& $e2With 'repository' 'gateway-measure'))) }, @{}, 'did not push exactly the shown image', 'added', 0),
        @('another output registry', @{ $script:TestImageBuildLine = (& $e2Output (& $e2Images (& $e2With 'registry' 'vlitemeast26.azurecr.io'))) }, @{}, 'did not push exactly the shown image', 'added', 0),
        @('worktree not removed', @{ 'git -C * worktree remove *' = @{ ExitCode = 1; Stdout = ''; Stderr = 'fatal: cannot remove' } }, @{}, "\A$e2NotRemoved`: git worktree remove failed \(exit 1\)", 'added', 0),
        @('build directory not removed', @{}, @{ Remove = $e2RemoveFails }, "\A$e2NotRemoved`: access denied\z", 'added', 1),
        @('build directory silently kept', @{}, @{ Remove = $e2RemoveSilent }, "\A$e2NotRemoved`: it still exists\z", 'added', 1),
        @('failed build, then the prune', @{ $script:TestImageBuildLine = @{ ExitCode = 1; Stdout = ''; Stderr = 'ERROR: quota' }; 'git -C * worktree prune' = @{ ExitCode = 1; Stdout = ''; Stderr = 'fatal: prune' } }, @{},
            "\Athe image build \(az acr run\) failed \(exit 1\); the run refuses: ERROR: quota; $e2NotRemoved`: git worktree prune failed", 'added', 0)
    )) {
        Refuses { Invoke-E2Build $case[1] $case[2] } $case[3]
        $lines = @($script:E2Calls | ForEach-Object { $_.line })
        switch ($case[4]) {
            'none' { Assert ($lines.Count -eq 0) "Image build ($($case[0])) ran a command: $($lines -join ' | ')" }
            'unadded' { Assert ($lines.Count -eq 2 -and $lines[1] -clike 'git -C * worktree prune') "Image build ($($case[0])) cleanup differs: $($lines -join ' | ')" }
            'added' {
                Assert ($lines.Count -ge 4 -and $lines[-2] -clike 'git -C * worktree remove --force *' -and $lines[-1] -clike 'git -C * worktree prune') "Image build ($($case[0])) did not remove its worktree: $($lines -join ' | ')"
            }
        }
        $left = @(Get-ChildItem -LiteralPath $toolBuildRoot -Force).Count
        Assert ($left -eq $case[5]) "Image build ($($case[0])) left $left build directories"
        if ($left) { Get-ChildItem -LiteralPath $toolBuildRoot -Force | Remove-Item -Recurse -Force }
    }
    # The run's own login server in another case is the same registry host, so the build stands; another host
    # refuses (above), and the repository, tag and digest stay exact.
    $e2Upper = Invoke-E2Build @{ $script:TestImageBuildLine = (& $e2Output (& $e2Images (& $e2With 'registry' $login.ToUpperInvariant()))) }
    Assert ($e2Upper.digest -ceq $script:E2Digest -and $e2Upper.buildRunId -ceq 'ca7') 'A case variant of the run''s login server refused'
    Assert (@(Get-ChildItem -LiteralPath $toolBuildRoot -Force).Count -eq 0) 'The case-variant image build left its build directory'
    # Phase 1 end to end over the fake ARM, then phase 2 from its receipt: the bound baseline, the
    # start check, the import, cleanup by exact ID and postflight to 7/0/1/0.
    $e2Arm = New-VLiteS8FakeArm
    $e2Transport = New-VLiteS8ArmTransport -Send $e2Arm.Send -OwnedIds $postOwned -RunTokens @($runId) -Sleep { param($Seconds) } -PollSeconds 1 -DeadlineSeconds 10
    $e2Paths = @{ LedgerPath = (Join-Path $scratch 'e2-ledger.jsonl'); BaselinePath = (Join-Path $scratch 'e2-baseline.json')
        ReceiptPath = (Join-Path $scratch 'e2-receipt.json'); HelpPath = (Join-Path $scratch 'e2-help.txt') }
    $script:E2Change = @{}
    $script:E2Calls.Clear()
    $e2 = Invoke-VLiteS8ImagePhase -Inputs $imageInputs -LocalState $local -Transport $e2Transport @e2Paths -Repository $repoRoot -BuildRoot $toolBuildRoot -Runner $e2Runner
    # Ruling 9: after the receipt, the help of its digest, from its own run, written create-only as the help text.
    $e2HelpBytes = [IO.File]::ReadAllBytes($e2Paths.HelpPath)
    $e2HelpCalls = @($script:E2Calls | Select-Object -Last 2 | ForEach-Object { $_.line })
    Assert ([Convert]::ToBase64String($e2HelpBytes) -ceq [Convert]::ToBase64String($utf8.GetBytes($e2HelpText)) -and $e2.helpSha256 -ceq (Get-VLiteS8Sha256 $e2HelpBytes) -and
        $e2.helpRunId -ceq 'cb3' -and $e2HelpCalls[0] -clike "az acr run --registry vhas8${runId}acr --subscription $subscription * --file *image-help.yaml /dev/null" -and
        $e2HelpCalls[1] -ceq "az acr task logs --registry vhas8${runId}acr --run-id cb3 --subscription $subscription" -and
        $script:E2Calls[-3].line -clike 'git -C * worktree prune') "Phase 1 did not capture the image's help after its build, from its own run, as the help text: $($e2HelpCalls -join ' | ')"
    Assert ((Read-VLiteS8RecordText $scratch @{ path = 'e2-help.txt'; sha256 = $e2.helpSha256 } 'configurations.localImageHelp').Contains($script:VLiteS8HelpLine)) 'The captured help does not read back as configurations.localImageHelp with the frozen line'
    $e2ReceiptBytes = [IO.File]::ReadAllBytes($e2Paths.ReceiptPath)
    $e2BodySha = Get-VLiteS8BodySha256 (Get-VLiteS8DesiredBody $phase1Plan $phase1Plan.resources[0] $null)
    Assert ([string]::Equals($utf8.GetString($e2ReceiptBytes), (ConvertTo-VLiteS8Canonical $e2.receipt), [StringComparison]::Ordinal) -and $e2ReceiptBytes[-1] -eq 125 -and $e2ReceiptBytes[0] -eq 123 -and $e2.receiptSha256 -ceq (Get-VLiteS8Sha256 $e2ReceiptBytes)) 'The receipt file is not canonical v3 without BOM or trailing LF'
    $e2Receipt = ConvertFrom-VLiteS8Json ($utf8.GetString($e2ReceiptBytes))
    $e2Expect = [ordered]@{ schema = 'vlite.s8-image-receipt/3'; runId = $runId; candidateSha = $sha; registryId = $registryId; loginServer = $login
        repository = 'vlite-s8'; tag = $sha; digest = $script:E2Digest; platform = 'linux/amd64'; dockerfile = 'Dockerfile'; target = 'api'
        buildArgs = @('VLITE_IMAGE_TESTS=0', 'VLITE_IMAGE_BINS=shipped'); buildRunId = 'ca7'; builtAt = $e2Receipt.builtAt; phase1PlanSha256 = $phase1Plan.planSha256
        registryOperationId = 'create-registry'; registryBodySha256 = $e2BodySha
        registryTags = @{ vliteMeasurement = $runId; vliteMeasurementOwner = 'ha-harness'; vliteMeasurementExpires = $phase1Plan.expires }
        baselineSha256 = (Get-VLiteS8Sha256 ([IO.File]::ReadAllBytes($e2Paths.BaselinePath))); binary_sha256 = ('b7' * 32); binary_run_id = 'cb2' }
    Assert ((ConvertTo-VLiteS8Canonical $e2Receipt) -ceq (ConvertTo-VLiteS8Canonical $e2Expect)) "The receipt differs: $($utf8.GetString($e2ReceiptBytes))"
    Assert ($e2.baselineSha256 -ceq $e2Expect.baselineSha256 -and $e2.reference -ceq "$login/vlite-s8@$($script:E2Digest)") 'Phase 1 returned another baseline hash or image reference'
    Assert ((ConvertTo-VLiteS8Canonical (Read-VLiteS8BaselineFile $e2Paths.BaselinePath $phase1Plan)) -ceq
        (ConvertTo-VLiteS8Canonical (Read-VLiteS8Baseline $postPlan (New-VLiteS8ArmTransport -Send (New-VLiteS8FakeArm).Send -OwnedIds $postOwned -RunTokens @($runId))))) 'The phase-1 baseline is not the decision-20(e) baseline'
    $e2History = @(foreach ($line in [IO.File]::ReadAllLines($e2Paths.LedgerPath)) { (ConvertFrom-VLiteS8Json $line).result })
    Assert (($e2History -join ',') -ceq 'Planned,Dispatched,Confirmed' -and $e2.ledger.Count -eq 1 -and $e2.ledger[0].resourceId -ceq $registryId) "The phase-1 ledger is not one registry create: $($e2History -join ',')"
    $e2Writes = @($e2Arm.Requests | Where-Object { $_.method -cne 'GET' })
    Assert ($e2Writes.Count -eq 1 -and $e2Writes[0].method -ceq 'PUT' -and $e2Writes[0].path -clike "$registryId`?api-version=2023-07-01") 'Phase 1 wrote anything but the one registry PUT'
    $e2Put = ConvertFrom-VLiteS8Json $e2Writes[0].body
    Assert ($e2Put.sku.name -ceq 'Basic' -and $e2Put.properties.adminUserEnabled -eq $false -and $e2Put.tags.vliteMeasurementOperation -ceq 'create-registry' -and
        $e2Put.tags.vliteMeasurementPlan -ceq $phase1Plan.planSha256 -and $e2Put.tags.vliteMeasurementBody -ceq $e2BodySha) 'The registry PUT is not the marked phase-1 body'
    $e2FirstWrite = [array]::IndexOf(@($e2Arm.Requests), $e2Writes[0])
    Assert (@($e2Arm.Requests | Select-Object -First $e2FirstWrite | Where-Object { $_.path -clike '*/resources?*' }).Count -ge 1) 'The baseline was not read before the registry create'
    Assert (@($script:E2Calls | Where-Object { $_.line -clike 'az *' }).Count -eq 6) 'Phase 1 ran another az command'
    Assert ((@(foreach ($line in [IO.File]::ReadAllLines($e2Paths.LedgerPath)) { (ConvertFrom-VLiteS8Json $line).exclusiveResourceGroup }) -join ',') -ceq 'False,False,False') 'Phase 1 without the attestation recorded one'
    # -Mode Image (rehearsal rulings 1 and 6): the same phase 1 under its go and the attestation, which its ledger records
    # carry. azureCalls is its count of ARM transport requests. The go seam stands in for the go commit.
    $script:E2ModeTransport = New-VLiteS8ArmTransport -Send (New-VLiteS8FakeArm).Send -OwnedIds $postOwned -RunTokens @($runId) -Sleep { param($Seconds) } -PollSeconds 1 -DeadlineSeconds 10
    $script:E2ModeRequests = 0
    $e2ModeCounted = { param([Collections.IDictionary]$Request) $script:E2ModeRequests++; & $script:E2ModeTransport $Request }
    # Pre-go lane 1, F4 (ruling 11): Image's manifest directory is the run's private folder, named by its run ID, and every
    # path phase 1 writes is a file directly in it.
    $imageRoot = New-VLiteS8EvidenceRoot -Parent $scratch -Name 'image-runs'
    $imageRun = New-VLiteS8EvidenceDirectory -Root $imageRoot -RunId $imageInputs.runId
    $e2ModePaths = @{ LedgerPath = (Join-Path $imageRun 'e2-mode-ledger.jsonl'); BaselinePath = (Join-Path $imageRun 'e2-mode-baseline.json')
        ReceiptPath = (Join-Path $imageRun 'e2-mode-receipt.json'); HelpPath = (Join-Path $imageRun 'e2-mode-help.txt') }
    $script:E2Go = [ordered]@{ go = $sha; reviewed = ('6' * 40); modes = [string[]]@('Image'); committedAt = '2026-12-05T00:00:00Z'; expiresAt = '2026-12-08T00:00:00Z' }
    $script:E2GoHeads = [Collections.Generic.List[string]]::new()
    $e2PhaseOptions = @{ Repository = $repoRoot; BuildRoot = $toolBuildRoot; Runner = $e2Runner }
    # The rehearsal's export check and cleanup are stood in for here; Image never calls them.
    $e2Wired = @{ ExportRequired = { throw 'e2: Image called the rehearsal' }; Cleanup = { throw 'e2: Image called the rehearsal' } }
    # Without S3's cleanup core, Image refuses as the rehearsal does, before its go, any build, file or Azure call.
    $script:E2ModeRequests = 0
    $script:E2Calls.Clear()
    $e2UnwiredPaths = @{ LedgerPath = (Join-Path $scratch 'e2-unwired-ledger.jsonl'); BaselinePath = (Join-Path $scratch 'e2-unwired-baseline.json')
        ReceiptPath = (Join-Path $scratch 'e2-unwired-receipt.json'); HelpPath = (Join-Path $scratch 'e2-unwired-help.txt') }
    $e2Unwired = Invoke-WithoutCleanupCore { Invoke-VLiteS8Qualification Image $imageInputs $scratch $local $e2ModeCounted @e2UnwiredPaths -AttestExclusiveResourceGroup `
        -ImageOptions @{ Go = { param($Head, $Now) $script:E2GoHeads.Add($Head); $script:E2Go }; PhaseOptions = $e2PhaseOptions } }
    Assert ($e2Unwired.status -ceq 'S8_REFUSED' -and (@($e2Unwired.reasons) -join '|') -ceq $unwiredRehearsal -and $e2Unwired.azureCalls -eq 0 -and
        $script:E2ModeRequests -eq 0 -and $script:E2Calls.Count -eq 0 -and $script:E2GoHeads.Count -eq 0 -and -not $e2Unwired.Contains('go') -and
        @($e2UnwiredPaths.Values | Where-Object { Test-Path -LiteralPath $_ }).Count -eq 0) "Image ran with the rehearsal unwired: $($e2Unwired.reasons -join '; ')"
    $script:E2Calls.Clear()
    $e2Mode = Invoke-VLiteS8Qualification Image $imageInputs $imageRun $local $e2ModeCounted @e2ModePaths -AttestExclusiveResourceGroup -RehearsalSeams $e2Wired `
        -ImageOptions @{ Go = { param($Head, $Now) $script:E2GoHeads.Add($Head); $script:E2Go }; PhaseOptions = $e2PhaseOptions }
    Assert ($e2Mode.status -ceq 'S8_IMAGE_BUILT' -and @($e2Mode.reasons).Count -eq 0 -and $e2Mode.exclusiveResourceGroup -eq $true) "-Mode Image did not build: $($e2Mode.reasons -join '; ')"
    Assert (($script:E2GoHeads -join ',') -ceq $sha -and [object]::ReferenceEquals($e2Mode.go, $script:E2Go)) 'Image did not ask the go once, for its candidate, and return it'
    Assert ($script:E2ModeRequests -gt 0 -and $e2Mode.azureCalls -eq $script:E2ModeRequests) "Image's azureCalls ($($e2Mode.azureCalls)) is not its ARM requests ($script:E2ModeRequests)"
    Assert (@($script:E2Calls | Where-Object { $_.line -clike 'az *' }).Count -eq 6) '-Mode Image ran another az command'
    Assert ((Get-VLiteS8SortedKeys $e2Mode.image) -ceq 'baselineSha256,helpRunId,helpSha256,receipt,receiptSha256,reference' -and
        $e2Mode.image.receiptSha256 -ceq (Get-VLiteS8Sha256 ([IO.File]::ReadAllBytes($e2ModePaths.ReceiptPath))) -and
        $e2Mode.image.baselineSha256 -ceq (Get-VLiteS8Sha256 ([IO.File]::ReadAllBytes($e2ModePaths.BaselinePath))) -and
        $e2Mode.image.helpSha256 -ceq (Get-VLiteS8Sha256 ([IO.File]::ReadAllBytes($e2ModePaths.HelpPath))) -and $e2Mode.image.helpRunId -ceq 'cb3' -and
        $e2Mode.image.reference -ceq "$login/vlite-s8@$($script:E2Digest)" -and $e2Mode.image.receipt.digest -ceq $script:E2Digest) 'Image returned another receipt, baseline, help or reference'
    $e2ModeLedger = @(foreach ($line in [IO.File]::ReadAllLines($e2ModePaths.LedgerPath)) { ConvertFrom-VLiteS8Json $line })
    Assert ((@($e2ModeLedger | ForEach-Object { "$($_.result):$($_.exclusiveResourceGroup)" }) -join ',') -ceq 'Planned:True,Dispatched:True,Confirmed:True') "-Mode Image's ledger does not carry the attestation: $(@($e2ModeLedger | ForEach-Object { $_.result }) -join ',')"
    $e2ModeLines = @(Format-VLiteS8Result $e2Mode)
    Assert (($e2ModeLines[0..4] -join "`n") -ceq "S8_IMAGE_BUILT`nqualification=INCOMPLETE`nazureCalls=$script:E2ModeRequests`nreasons=[]`nexclusiveResourceGroup=true" -and
        $e2ModeLines[5] -ceq ('go=' + (ConvertTo-VLiteS8Canonical $script:E2Go)) -and $e2ModeLines[6] -ceq ('image=' + (ConvertTo-VLiteS8Canonical $e2Mode.image)) -and
        $e2ModeLines.Count -eq 7) "-Mode Image prints otherwise: $($e2ModeLines -join ' / ')"
    # Without its go, Image refuses before any Azure call, build or file.
    $script:E2ModeRequests = 0
    $script:E2Calls.Clear()
    $e2NoGoPaths = @{ LedgerPath = (Join-Path $scratch 'e2-nogo-ledger.jsonl'); BaselinePath = (Join-Path $scratch 'e2-nogo-baseline.json')
        ReceiptPath = (Join-Path $scratch 'e2-nogo-receipt.json'); HelpPath = (Join-Path $scratch 'e2-nogo-help.txt') }
    $e2NoGo = Invoke-VLiteS8Qualification Image $imageInputs $scratch $local $e2ModeCounted @e2NoGoPaths -AttestExclusiveResourceGroup -RehearsalSeams $e2Wired `
        -ImageOptions @{ Go = { param($Head, $Now) throw 's8_go_refused: absent' }; PhaseOptions = $e2PhaseOptions }
    Assert ($e2NoGo.status -ceq 'S8_REFUSED' -and (@($e2NoGo.reasons) -join '|') -ceq 's8_go_refused: absent' -and $e2NoGo.azureCalls -eq 0 -and
        $script:E2ModeRequests -eq 0 -and $script:E2Calls.Count -eq 0 -and -not $e2NoGo.Contains('go') -and
        @($e2NoGoPaths.Values | Where-Object { Test-Path -LiteralPath $_ }).Count -eq 0) "Image without its go did not refuse first: $($e2NoGo.reasons -join '; ')"
    # Pre-go lane 1, F4 (ruling 11): after its go, Image admits the manifest's directory as the run's private folder, as the
    # rehearsal admits its own, and each path phase 1 writes as a file directly in it, before any build, file or Azure call.
    $e2OtherRun = New-VLiteS8EvidenceDirectory -Root $imageRoot -RunId 'abcdef123456'
    $e2Outside = Join-Path $scratch 'e2-f4-outside.json'
    foreach ($case in @(
        @('an ordinary folder', $scratch, @{}, $script:VLiteS8ImageFolderRefusal),
        @('another run''s private folder', $e2OtherRun, @{}, $script:VLiteS8ImageFolderRefusal),
        @('a ledger outside the folder', $imageRun, @{ LedgerPath = $e2Outside }, ($script:VLiteS8ImageOutputRefusal -f 'ledger')),
        @('a ledger in a folder inside it', $imageRun, @{ LedgerPath = (Join-Path (Join-Path $imageRun 'sub') 'e2-f4-ledger.jsonl') },
            ($script:VLiteS8ImageOutputRefusal -f 'ledger')),
        @('a baseline outside the folder', $imageRun, @{ BaselinePath = $e2Outside }, ($script:VLiteS8ImageOutputRefusal -f 'baseline')),
        @('a receipt outside the folder', $imageRun, @{ ReceiptPath = $e2Outside }, ($script:VLiteS8ImageOutputRefusal -f 'receipt')),
        @('a help file outside the folder', $imageRun, @{ HelpPath = $e2Outside }, ($script:VLiteS8ImageOutputRefusal -f 'help')),
        @('no help file', $imageRun, @{ HelpPath = '' }, ($script:VLiteS8ImageOutputRefusal -f 'help'))
    )) {
        $script:E2ModeRequests = 0
        $script:E2Calls.Clear()
        $script:E2GoHeads.Clear()
        $e2F4Paths = @{ LedgerPath = (Join-Path $imageRun 'e2-f4-ledger.jsonl'); BaselinePath = (Join-Path $imageRun 'e2-f4-baseline.json')
            ReceiptPath = (Join-Path $imageRun 'e2-f4-receipt.json'); HelpPath = (Join-Path $imageRun 'e2-f4-help.txt') }
        foreach ($key in @($case[2].Keys)) { $e2F4Paths[$key] = $case[2][$key] }
        $e2F4 = Invoke-VLiteS8Qualification Image $imageInputs $case[1] $local $e2ModeCounted @e2F4Paths -AttestExclusiveResourceGroup -RehearsalSeams $e2Wired `
            -ImageOptions @{ Go = { param($Head, $Now) $script:E2GoHeads.Add($Head); $script:E2Go }; PhaseOptions = $e2PhaseOptions }
        Assert ($e2F4.status -ceq 'S8_REFUSED' -and (@($e2F4.reasons) -join '|') -ceq $case[3] -and $e2F4.azureCalls -eq 0 -and
            $script:E2ModeRequests -eq 0 -and $script:E2Calls.Count -eq 0 -and ($script:E2GoHeads -join ',') -ceq $sha -and
            @($e2F4Paths.Values | Where-Object { $_.Length -gt 0 -and (Test-Path -LiteralPath $_) }).Count -eq 0) "Image with $($case[0]) did not refuse after its go and before any call or file: $($e2F4.reasons -join '; ')"
    }
    Assert ((@([IO.Directory]::GetFileSystemEntries($e2OtherRun)).Count -eq 0) -and -not (Test-Path -LiteralPath (Join-Path $imageRun 'sub'))) 'A refused Image wrote into a run folder'
    # The default seam reads the go record at the candidate commit; a head no go commit carries has none.
    Refuses { & $script:VLiteS8ImageGo ('0' * 40) ([DateTime]::UtcNow) } '\As8_go_refused: absent\z'
    # Pre-go lane 1, F1: the Go seam is not the gate. Each live sender and runner of Image and Rehearsal checks the go
    # itself, before its first request or az command: Assert-VLiteS8LiveGo reads the executing checkout (clean, at the
    # candidate), then asks Test-VLiteS8Go for that HEAD, the mode, this checkout and the real UTC clock. Child scopes
    # stand in for the checkout's state and the go record here; the check itself is the real one.
    $script:F1Log = [Collections.Generic.List[string]]::new()
    $script:F1Now = [Collections.Generic.List[object]]::new()
    function Invoke-F1LiveGo([string]$Mode, [string]$Candidate, $F1State, [string]$F1Refusal) {
        & {
            function Get-VLiteS8LocalState { $script:F1Log.Add('state'); $F1State }
            function Test-VLiteS8Go([string]$Repository, [string]$Head, [string]$Mode, $Now) {
                $script:F1Log.Add("go $Mode $Head $([string]::Equals($Repository, $script:VLiteS8Repo, [StringComparison]::Ordinal))")
                $script:F1Now.Add($Now)
                if ($F1Refusal) { throw $F1Refusal }
                return [ordered]@{ go = $Head }
            }
            Assert-VLiteS8LiveGo $Mode $Candidate
        }
    }
    $f1Clean = @{ head = $sha; dirty = $false }
    $f1Dirty = '(?-i)\As8_go_refused: live: the executing checkout is dirty or unverified\z'
    foreach ($case in @(
        @('Postflight', $sha, $f1Clean, '(?-i)\As8_go_refused: live: no go mode Postflight\z', ''),
        @('image', $sha, $f1Clean, '(?-i)\As8_go_refused: live: no go mode image\z', ''),
        @('run', $sha, $f1Clean, '(?-i)\As8_go_refused: live: no go mode run\z', ''),
        @('Image', ('C' * 40), $f1Clean, '(?-i)\As8_go_refused: live: no candidate\z', ''),
        @('Run', ('C' * 40), $f1Clean, '(?-i)\As8_go_refused: live: no candidate\z', ''),
        @('Image', $sha, @{ head = $sha; dirty = $true }, $f1Dirty, 'state'),
        @('Run', $sha, @{ head = $sha; dirty = $true }, $f1Dirty, 'state'),
        @('Image', $sha, @{ head = $sha; dirty = 'False' }, $f1Dirty, 'state'),
        @('Image', $sha, @{ head = $sha; dirty = $null }, $f1Dirty, 'state'),
        @('Rehearsal', $sha, @{ head = ('0' * 40); dirty = $false }, '(?-i)\As8_go_refused: live: the executing checkout''s HEAD is not the candidate\z', 'state'),
        @('Rehearsal', $sha, @{ head = ($sha + ' '); dirty = $false }, '(?-i)\As8_go_refused: live: the executing checkout''s HEAD is not the candidate\z', 'state'))) {
        $script:F1Log.Clear()
        Refuses { Invoke-F1LiveGo $case[0] $case[1] $case[2] '' } $case[3]
        Assert (($script:F1Log -join ',') -ceq $case[4]) "The live go ($($case[3])) read more than it needed before refusing: $($script:F1Log -join ',')"
    }
    $script:F1Log.Clear()
    $script:F1Now.Clear()
    $f1Before = [DateTime]::UtcNow
    Refuses { Invoke-F1LiveGo 'Image' $sha $f1Clean 's8_go_refused: expired' } '(?-i)\As8_go_refused: expired\z'
    $null = Invoke-F1LiveGo 'Rehearsal' $sha $f1Clean ''
    $null = Invoke-F1LiveGo 'Run' $sha $f1Clean ''
    $f1After = [DateTime]::UtcNow
    Assert (($script:F1Log -join ',') -ceq "state,go Image $sha True,state,go Rehearsal $sha True,state,go Run $sha True" -and $script:F1Now.Count -eq 3 -and
        @($script:F1Now | Where-Object { $_ -isnot [DateTime] -or $_.Kind -ne [DateTimeKind]::Utc -or $_ -lt $f1Before -or $_ -gt $f1After }).Count -eq 0) 'The live go did not ask the go record for the checkout''s HEAD, the mode, this checkout and the real UTC clock'
    # The check a live sender or runner keeps: built only for a go mode, exactly Image, Rehearsal and Run by ordinal name
    # (Run joined in batch 73), and a candidate, asking nothing when built; a refusal is never kept, a pass is not repeated.
    Assert ((@($script:VLiteS8LiveGoModes) -join ',') -ceq 'Image,Rehearsal,Run') "The live go's modes are not exactly Image, Rehearsal and Run: $(@($script:VLiteS8LiveGoModes) -join ',')"
    foreach ($case in @(@('', $sha), @('run', $sha), @('RUN', $sha), @('Postflight', $sha), @('Cleanup', $sha), @('Plan', $sha), @('Image', ''), @('Image', ($sha + 'a')))) {
        Refuses { New-VLiteS8LiveGoCheck $case[0] $case[1] } '(?-i)\As8_go_refused: live: no (go mode|candidate)'
    }
    & {
        function Assert-VLiteS8LiveGo([string]$Mode, [string]$CandidateSha) { $script:F1Log.Add("check $Mode $CandidateSha") }
        $script:F1Log.Clear()
        foreach ($f1Mode in 'Image', 'Rehearsal', 'Run') {
            $f1Built = New-VLiteS8LiveGoCheck $f1Mode $sha
            Assert ($f1Built -is [scriptblock] -and $script:F1Log.Count -eq 0) "The live check for $f1Mode was not built, or asked its go when built"
            & $f1Built
            Assert (($script:F1Log -join ',') -ceq "check $f1Mode $sha") "The live check for $f1Mode asked another go: $($script:F1Log -join ',')"
            $script:F1Log.Clear()
        }
    }
    & {
        function Assert-VLiteS8LiveGo([string]$Mode, [string]$CandidateSha) { $script:F1Log.Add("check $Mode $CandidateSha"); if ($script:F1Refuse) { throw 's8_go_refused: fixture' } }
        $script:F1Log.Clear()
        $script:F1Refuse = $true
        $f1Check = New-VLiteS8LiveGoCheck 'Image' $sha
        foreach ($attempt in 1, 2) { Refuses { & $f1Check } '(?-i)\As8_go_refused: fixture\z' }
        $script:F1Refuse = $false
        foreach ($attempt in 1, 2, 3) { & $f1Check }
        Assert (($script:F1Log -join ',') -ceq ((@("check Image $sha") * 3) -join ',')) 'The live check kept a refusal, or checked again after a pass'
    }
    # Phase 1's runners: the plain one never runs az, however it is named; New-VLiteS8ImageRunner runs az only after its
    # go (refused, then passed once), and the local tools without one. T2-2: a stand-in for the live switch records that
    # each az command checks it first.
    & {
        function az { $script:F1Log.Add('az ' + ($args -join ' ')); $global:LASTEXITCODE = 0; 'ran' }
        function Assert-VLiteS8LiveGo([string]$Mode, [string]$CandidateSha) { $script:F1Log.Add("check $Mode $CandidateSha"); if ($script:F1Refuse) { throw 's8_go_refused: fixture' } }
        function Assert-VLiteS8Live([string]$Default) { $script:F1Log.Add("live $Default") }
        $script:F1Log.Clear()
        foreach ($file in 'az', 'AZ', 'az.cmd', (Join-Path $scratch 'bin\az.exe')) {
            Refuses { & $script:VLiteS8BuildRunner $file @('version') $scratch @() } '(?-i)\As8_go_refused: live: az runs only through phase 1''s go-checked runner \(New-VLiteS8ImageRunner\)\z'
        }
        Assert ($script:F1Log.Count -eq 0) 'The plain runner ran az'
        $script:F1Refuse = $true
        $f1Runner = New-VLiteS8ImageRunner $sha
        $f1Git = & $f1Runner 'git' @('-C', $repoRoot, 'rev-parse', 'HEAD') $repoRoot @()
        Refuses { & $f1Runner 'az' @('acr', 'build') $scratch @() } '(?-i)\As8_go_refused: fixture\z'
        $script:F1Refuse = $false
        $f1Show = & $f1Runner 'az' @('acr', 'show') $scratch @()
        $f1Run = & $f1Runner 'az' @('acr', 'run') $scratch @()
        Assert ($f1Git.ExitCode -eq 0 -and $f1Git.Stdout.Trim() -ceq $sha -and $f1Show.ExitCode -eq 0 -and $f1Show.Stdout -ceq 'ran' -and $f1Run.Stdout -ceq 'ran' -and
            ($script:F1Log -join ',') -ceq "live phase 1's az runner,check Image $sha,live phase 1's az runner,check Image $sha,az acr show,live phase 1's az runner,az acr run") "Phase 1's runner ran az before its live switch and go, kept a refusal, checked again after a pass, or checked git: $($script:F1Log -join ',')"
    }
    # Phase 2's default senders are built for exactly the mode and candidate they are given; the rehearsal gives
    # Rehearsal and its candidate. Each builder takes its own check (New-VLiteS8LiveGoCheck).
    & {
        function New-VLiteS8LogSender([string]$GoMode, [string]$CandidateSha) { "log $GoMode $CandidateSha" }
        function New-VLiteS8EvidenceSender([string]$GoMode, [string]$CandidateSha) { "evidence $GoMode $CandidateSha" }
        foreach ($f1Case in @(@('Rehearsal', ('c' * 40)), @('Image', ('d' * 40)), @('Run', ('e' * 40)))) {
            $f1Built = @(& $defaultPhaseTwoSenders $f1Case[0] $f1Case[1])
            Assert ($f1Built.Count -eq 1 -and (Get-VLiteS8SortedKeys $f1Built[0]) -ceq 'Evidence,Log' -and $f1Built[0].Log -ceq "log $($f1Case -join ' ')" -and
                $f1Built[0].Evidence -ceq "evidence $($f1Case -join ' ')") "Phase 2's default senders were not built for the mode and candidate given: $(@($f1Built | ForEach-Object { "$($_.Log) | $($_.Evidence)" }) -join '; ')"
        }
    }
    # Batch 73 (coordinator ruling 4): the command line's live transport takes a revision action only when it is built for
    # Run. Its fault apps are then exactly the run's own w0 and gw, and a revision action on w0 reaches its sender, which is
    # built for the Run go at the candidate. Rehearsal's and the read-and-delete transport name none and refuse one before
    # their sender. Building asks nothing and sends nothing.
    & {
        function New-VLiteS8ArmSender([string]$GoMode, [string]$CandidateSha, [switch]$ReadDelete) {
            $script:F1Log.Add("sender $GoMode $CandidateSha $([bool]$ReadDelete)")
            return { param($Method, $Path) $script:F1Log.Add("send $Method $Path"); throw 'fixture: the stand-in sender' }
        }
        $script:F1Log.Clear()
        $f1Ids = Get-VLiteS8RunIds $runId
        $f1Revision = "vha-s8-$runId-w0--r1"
        $f1Action = [ordered]@{ action = 'RevisionAction'; id = $f1Ids.apps['w0']; revision = $f1Revision; verb = 'restart' }
        $f1Run = New-VLiteS8LiveTransport $runId $runActor -GoMode Run -CandidateSha $sha
        $f1Rehearsal = New-VLiteS8LiveTransport $runId $runActor -GoMode Rehearsal -CandidateSha $sha
        $f1Reader = New-VLiteS8LiveTransport $runId $runActor -ReadDelete
        Assert (($script:F1Log -join ',') -ceq "sender Run $sha False,sender Rehearsal $sha False,sender   True") "The live transports' senders were built otherwise: $($script:F1Log -join ',')"
        $script:F1Log.Clear()
        $f1Targets = @(& $f1Run ([ordered]@{ action = 'RunFaultTargets' })) -join '|'
        Assert ($f1Targets -ceq "$($f1Ids.apps['gw'])|$($f1Ids.apps['w0'])") "Run's transport names other fault apps than the run's own w0 and gw: $f1Targets"
        foreach ($f1Other in @($f1Rehearsal, $f1Reader)) {
            Assert (@(& $f1Other ([ordered]@{ action = 'RunFaultTargets' })).Count -eq 0) 'A live transport not built for Run names fault apps'
            Refuses { & $f1Other $f1Action } '(?-i)\As8_arm_refused: revision action: not a Run transport\z'
        }
        Assert ($script:F1Log.Count -eq 0) "A live transport not built for Run sent a revision action: $($script:F1Log -join ',')"
        Refuses { & $f1Run $f1Action } '(?-i)\Afixture: the stand-in sender\z'
        Assert (($script:F1Log -join ',') -ceq "send POST $($f1Ids.apps['w0'])/revisions/$f1Revision/restart?api-version=2024-03-01") "Run's transport did not send its revision action to its sender: $($script:F1Log -join ',')"
    }
    # Phase 1 without a runner takes New-VLiteS8ImageRunner's, for the plan's candidate, never the plain runner, so its
    # az commands run only after the go. The stand-in's runner fails its first command, and no build directory is left.
    & {
        function New-VLiteS8ImageRunner([string]$CandidateSha) {
            $script:F1Log.Add("runner $CandidateSha")
            return {
                param([string]$File, [string[]]$Arguments, [string]$WorkingDirectory, [string[]]$Unset)
                $script:F1Log.Add("run $File $($Arguments -join ' ')")
                if ($Arguments -ccontains 'prune') { return @{ ExitCode = 0; Stdout = ''; Stderr = '' } }
                return @{ ExitCode = 1; Stdout = ''; Stderr = 'fixture: the image runner' }
            }
        }
        $script:F1Log.Clear()
        $f1Arm = New-VLiteS8FakeArm
        $f1Default = @{ LedgerPath = (Join-Path $scratch 'f1-default-ledger.jsonl'); BaselinePath = (Join-Path $scratch 'f1-default-baseline.json')
            ReceiptPath = (Join-Path $scratch 'f1-default-receipt.json'); HelpPath = (Join-Path $scratch 'f1-default-help.txt') }
        $f1Message = ''
        try {
            $null = Invoke-VLiteS8ImagePhase -Inputs $imageInputs -LocalState $local @f1Default -Repository $repoRoot -BuildRoot $toolBuildRoot `
                -Transport (New-VLiteS8ArmTransport -Send $f1Arm.Send -OwnedIds $postOwned -RunTokens @($runId) -Sleep { param($Seconds) } -PollSeconds 1 -DeadlineSeconds 10)
        } catch { $f1Message = $_.Exception.Message }
        Assert ($f1Message.Contains('fixture: the image runner') -and $script:F1Log.Count -ge 2 -and $script:F1Log[0] -ceq "runner $sha" -and
            @($script:F1Log | Select-Object -Skip 1 | Where-Object { $_ -cnotlike 'run git *' }).Count -eq 0 -and
            @(Get-ChildItem -LiteralPath $toolBuildRoot -Force).Count -eq 0) "Phase 1 without a runner did not take the go-checked image runner: $f1Message / $($script:F1Log -join ',')"
    }
    # The coordinator's case: dot-sourced, with a Go seam that admits and phase 1 on a live sender, Image sends nothing.
    # The sender's own check asks the go record (refusing here) before its token or any request, and phase 1 stops there.
    # T2-2: the sender has both seams (its handler and token runner record any use), so it is no live default.
    & {
        function Get-VLiteS8LocalState { @{ head = $sha; dirty = $false } }
        function Test-VLiteS8Go([string]$Repository, [string]$Head, [string]$Mode, $Now) { $script:F1Log.Add("record $Mode $Head"); throw 's8_go_refused: absent' }
        function global:az { $script:F1Log.Add('az'); throw 'fixture: the token was asked for' }
        try {
            $script:F1Log.Clear()
            $f1Send = New-VLiteS8ArmSender -GoMode Image -CandidateSha $sha -Handler { $script:F1Log.Add('handler'); throw 'fixture: a request was sent' } `
                -TokenRunner { param([string[]]$Arguments) $script:F1Log.Add('token'); throw 'fixture: the token was asked for' }
            $f1Transport = New-VLiteS8ArmTransport -Send $f1Send -OwnedIds $postOwned -RunTokens @($runId) -Sleep { param($Seconds) } -PollSeconds 1 -DeadlineSeconds 10
            $f1Paths = @{ LedgerPath = (Join-Path $imageRun 'f1-ledger.jsonl'); BaselinePath = (Join-Path $imageRun 'f1-baseline.json')
                ReceiptPath = (Join-Path $imageRun 'f1-receipt.json'); HelpPath = (Join-Path $imageRun 'f1-help.txt') }
            $f1Image = Invoke-VLiteS8Qualification Image $imageInputs $imageRun $local $f1Transport @f1Paths -AttestExclusiveResourceGroup -RehearsalSeams $e2Wired `
                -ImageOptions @{ Go = { param($Head, $Now) $script:F1Log.Add('seam'); $script:E2Go }; PhaseOptions = @{ Repository = $repoRoot; BuildRoot = $toolBuildRoot } }
            Assert ($f1Image.status -ceq 'S8_REFUSED' -and (@($f1Image.reasons) -join '|') -ceq 's8_go_refused: absent' -and ($script:F1Log -join ',') -ceq "seam,record Image $sha" -and
                @($f1Paths.Values | Where-Object { Test-Path -LiteralPath $_ }).Count -eq 0) "Image with an admitting Go seam reached its live sender's token or a request: $($f1Image.reasons -join '; ') / $($script:F1Log -join ',')"
        } finally { Remove-Item -LiteralPath 'Function:\az' }
    }
    $e2Manifest = Copy-FreshManifest $manifest
    $e2Manifest.image.receipt = @{ path = 'e2-receipt.json'; sha256 = $e2.receiptSha256 }
    $e2Manifest.image.reference = $e2.reference
    foreach ($role in 'w0', 'gw', 'drv') {
        Set-Body $e2Manifest $role { param($b) foreach ($container in @($b.properties.template.containers)) { $container.image = $e2.reference } }
    }
    $e2Admitted = Test-VLiteS8Inputs $e2Manifest $scratch $local
    Assert $e2Admitted.Valid "Phase 2 refused the phase-1 receipt: $($e2Admitted.Reasons -join '; ')"
    $e2Plan = New-VLiteS8Plan $e2Manifest $scratch
    Assert ($e2Plan.baseline.planSha256 -ceq $phase1Plan.planSha256 -and $e2Plan.baseline.sha256 -ceq $e2.baselineSha256 -and
        $e2Plan.imports[$registryId].planSha256 -ceq $phase1Plan.planSha256) 'Phase 2 does not bind the phase-1 plan and baseline'
    $e2Baseline = Start-VLiteS8PhaseTwo $e2Plan $e2Paths.BaselinePath $e2Transport
    $e2Ledger = [Collections.Generic.List[object]]::new()
    $e2LedgerTwo = Join-Path $scratch 'e2-ledger-phase2.jsonl'
    $e2Persist = New-VLiteS8LedgerWriter $e2LedgerTwo
    $null = Import-VLiteS8Registry $e2Plan $e2Ledger $e2Transport $e2Persist
    $e2Cleanup = Copy-Doc $cleanup
    $e2Cleanup.planSha256 = $e2Plan.planSha256
    Remove-VLiteS8Run $e2Plan $e2Ledger $e2Baseline $e2Transport $e2Cleanup $e2Persist
    $e2Post = Invoke-VLiteS8Qualification Postflight $e2Manifest $scratch $local $e2Transport -LedgerPath $e2LedgerTwo -BaselinePath $e2Paths.BaselinePath
    Assert ($e2Post.status -ceq 'S8_POSTFLIGHT_CLEAN' -and (ConvertTo-VLiteS8Canonical $e2Post.postflight) -ceq '{"managedGroups":1,"resources":7,"roleAssignments":0,"tagged":0}') "Phase 1 then 2 did not clean up to 7/0/1/0: $($e2Post.reasons -join '; ')"
    # Phase 2 starts only from the bound baseline plus exactly the run ACR.
    function New-E2Start {
        $arm = New-VLiteS8FakeArm
        $transport = New-VLiteS8ArmTransport -Send $arm.Send -OwnedIds $postOwned -RunTokens @($runId) -Sleep { param($Seconds) } -PollSeconds 1 -DeadlineSeconds 10
        $tags = @{ vliteMeasurement = $runId; vliteMeasurementOwner = 'ha-harness'; vliteMeasurementExpires = $phase1Plan.expires }
        Add-VLiteS8FakeArmItem $arm $registryId 'Microsoft.ContainerRegistry/registries' @{ name = $e2Acr; location = 'westus2'; tags = $tags; properties = @{} }
        return @{ Arm = $arm; Transport = $transport }
    }
    $e2Start = New-E2Start
    $null = Assert-VLiteS8PhaseTwoStart $e2Plan $e2Baseline $e2Start.Transport
    $e2Original = $originals[3].id
    foreach ($case in @(
        @('no run ACR', { param($a) $null = $a.Items.Remove($registryId) }, 'phase 2 needs the run ACR from phase 1'),
        @('an untagged ACR', { param($a) $a.Items[$registryId].doc.tags = @{} }, 'phase 2 needs the run ACR from phase 1'),
        @('another run''s ACR', { param($a) $a.Items[$registryId].doc.tags.vliteMeasurement = 'aaaaaaaaaaaa' }, 'phase 2 needs the run ACR from phase 1'),
        @('an extra resource', { param($a) Add-VLiteS8FakeArmItem $a "$rg/providers/Microsoft.Storage/storageAccounts/stray" 'Microsoft.Storage/storageAccounts' @{ name = 'stray'; location = 'westus2'; tags = @{}; properties = @{} } }, 'differs from the phase-1 baseline'),
        @('a missing original', { param($a) $null = $a.Items.Remove($e2Original) }, 'differs from the phase-1 baseline|original security configuration projection failed'),
        @('a retagged original', { param($a) $a.Items[$e2Original].doc.tags.owner = 'someone' }, 'differs from the phase-1 baseline'),
        @('a new ME_ group', { param($a) $a.Groups.Add(@{ id = "/subscriptions/$subscription/resourceGroups/ME_extra"; name = 'ME_extra'; location = 'westus2'; tags = @{} }) }, 'differs from the phase-1 baseline'),
        @('a group grant', { param($a) Add-VLiteS8FakeArmItem $a "$rg/providers/Microsoft.Authorization/roleAssignments/55555555-5555-4555-8555-555555555555" 'Microsoft.Authorization/roleAssignments' @{ name = '55555555-5555-4555-8555-555555555555'; tags = @{}; properties = @{ scope = $rg; principalId = '66666666-6666-4666-8666-666666666666'; roleDefinitionId = "/subscriptions/$subscription/providers/Microsoft.Authorization/roleDefinitions/acdd72a7-3385-48ef-bd42-f606fba81ae7" } } }, 'differs from the phase-1 baseline'),
        @('an environment route', { param($a) $a.Routes.Add(@{ id = "$environmentId/httpRouteConfigs/stray"; name = 'stray'; properties = @{} }) }, 'differs from the phase-1 baseline'),
        @('a changed original app', { param($a) $a.Items[$originals[0].id].doc.properties.latestRevisionName = 'vlite-ha-test-20261126--r8' }, 'differs from the phase-1 baseline')
    )) {
        $start = New-E2Start
        & $case[1] $start.Arm | Out-Null
        Refuses { Assert-VLiteS8PhaseTwoStart $e2Plan $e2Baseline $start.Transport } $case[2]
        Assert (@($start.Arm.Requests | Where-Object { $_.method -cne 'GET' }).Count -eq 0) "The phase-2 start check wrote to ARM ($($case[0]))"
    }
    foreach ($inventory in @(@{ complete = $false; resources = @(); groups = @() }, @{ complete = 'true'; resources = @(); groups = @() }, 'not an inventory')) {
        Refuses { Assert-VLiteS8PhaseTwoStart $e2Plan $e2Baseline { param($Request) $inventory } } 'incomplete/truncated inventory at the phase-2 start'
    }
    $start = New-E2Start
    $null = $start.Arm.Items.Remove($registryId)
    Refuses { Start-VLiteS8PhaseTwo $e2Plan $e2Paths.BaselinePath $start.Transport } 'phase 2 needs the run ACR from phase 1'
    # A failed phase 1 leaves its ACR to exact-ID cleanup under the phase-1 plan, ledger and baseline.
    $e2FailArm = New-VLiteS8FakeArm
    $e2FailTransport = New-VLiteS8ArmTransport -Send $e2FailArm.Send -OwnedIds $postOwned -RunTokens @($runId) -Sleep { param($Seconds) } -PollSeconds 1 -DeadlineSeconds 10
    $e2FailPaths = @{ LedgerPath = (Join-Path $scratch 'e2-fail-ledger.jsonl'); BaselinePath = (Join-Path $scratch 'e2-fail-baseline.json')
        ReceiptPath = (Join-Path $scratch 'e2-fail-receipt.json'); HelpPath = (Join-Path $scratch 'e2-fail-help.txt') }
    $script:E2Change = @{ $script:TestImageBuildLine = @{ ExitCode = 1; Stdout = ''; Stderr = 'ERROR: build failed' } }
    Refuses { Invoke-VLiteS8ImagePhase -Inputs $imageInputs -LocalState $local -Transport $e2FailTransport @e2FailPaths -Repository $repoRoot -BuildRoot $toolBuildRoot -Runner $e2Runner } 'the image build \(az acr run\) failed \(exit 1\)'
    $script:E2Change = @{}
    Assert (-not (Test-Path -LiteralPath $e2FailPaths.ReceiptPath) -and -not (Test-Path -LiteralPath $e2FailPaths.HelpPath) -and @(Get-ChildItem -LiteralPath $toolBuildRoot -Force).Count -eq 0) 'A failed phase 1 left a receipt, a help file or its build directory'
    $e2FailLedger = Read-VLiteS8Ledger $e2FailPaths.LedgerPath $phase1Plan
    Assert ($e2FailLedger.Count -eq 1 -and $e2FailLedger[0].result -ceq 'Confirmed' -and $e2FailArm.Items.ContainsKey($registryId)) 'A failed phase 1 did not ledger its ACR'
    $e2FailBaseline = Read-VLiteS8BaselineFile $e2FailPaths.BaselinePath $phase1Plan
    # -Mode Cleanup settles a phase-1-only stop from its files under phase 1's manifest (ruling 5): S3's core only, in a
    # private folder of its own, where it writes phase 1's local export. Each of the operator's missing observations, or
    # an attestation that names no open create, refuses before any Azure call, export or file. T2-1 (batch 73): it admits
    # that folder first, as Image and the rehearsal admit theirs, so a folder that is not the run's private folder refuses
    # before anything else: a plain one (which S3's own directory check admits), one named by the run ID that is not
    # owner-only, and an owner-only one named by another run.
    $e2FailRoot = New-VLiteS8EvidenceRoot -Parent $scratch -Name 'e2-fail-runs'
    $e2FailRun = New-VLiteS8EvidenceDirectory -Root $e2FailRoot -RunId $imageInputs.runId
    $e2FailFrom = $e2FailArm.Requests.Count
    $e2FailLedgerBytes = [IO.File]::ReadAllBytes($e2FailPaths.LedgerPath)
    $e2FailFiles = @{ LedgerPath = $e2FailPaths.LedgerPath; BaselinePath = $e2FailPaths.BaselinePath }
    $e2PlainRun = Join-Path $scratch 'e2-fail-run'
    $e2NamedRun = Join-Path (Join-Path $scratch 'e2-fail-named') $imageInputs.runId
    foreach ($e2Folder in @($e2PlainRun, $e2NamedRun)) { $null = New-Item -ItemType Directory -Force $e2Folder }
    $e2OtherFolder = New-VLiteS8EvidenceDirectory -Root $e2FailRoot -RunId 'fedcba987654'
    foreach ($e2Folder in @($e2PlainRun, $e2NamedRun, $e2OtherFolder)) {
        $refused = Invoke-VLiteS8Qualification Cleanup $imageInputs $e2Folder $local $e2FailTransport @e2FailFiles -ProcessesStopped -HandlesClosed
        Assert ($refused.status -ceq 'S8_REFUSED' -and (@($refused.reasons) -join '|') -ceq $script:VLiteS8CleanupFolderRefusal -and $refused.azureCalls -eq 0 -and
            $e2FailArm.Requests.Count -eq $e2FailFrom -and @(Get-ChildItem -LiteralPath $e2Folder -Force).Count -eq 0 -and
            (ConvertTo-VLiteS8Canonical $refused.cleanup) -ceq (ConvertTo-VLiteS8Canonical ([ordered]@{ phase = 'image'; runId = $runId; planSha256 = $phase1Plan.planSha256 })) -and
            [Convert]::ToBase64String([IO.File]::ReadAllBytes($e2FailPaths.LedgerPath)) -ceq [Convert]::ToBase64String($e2FailLedgerBytes)) "-Mode Cleanup took a folder that is not the run's private folder ($e2Folder): $($refused.reasons -join '; ')"
    }
    foreach ($case in @(
        @('no observations', @{}, 's8_cleanup_refused: attestation (processesStopped, handlesClosed: each is given only once it is checked)'),
        @('one observation', @{ ProcessesStopped = $true }, 's8_cleanup_refused: attestation (handlesClosed: each is given only once it is checked)'),
        @('an absence of no open create', @{ ProcessesStopped = $true; HandlesClosed = $true; AttestAbsent = @('not-an-operation') },
            's8_cleanup_refused: attestation (-AttestAbsent not-an-operation names no Dispatched or Unknown create of this ledger, once)'))) {
        $options = $case[1]
        $refused = Invoke-VLiteS8Qualification Cleanup $imageInputs $e2FailRun $local $e2FailTransport @e2FailFiles @options
        Assert ($refused.status -ceq 'S8_REFUSED' -and (@($refused.reasons) -join '|') -ceq $case[2] -and $refused.azureCalls -eq 0 -and
            $e2FailArm.Requests.Count -eq $e2FailFrom -and @(Get-ChildItem -LiteralPath $e2FailRun -Force).Count -eq 0 -and
            (ConvertTo-VLiteS8Canonical $refused.cleanup) -ceq (ConvertTo-VLiteS8Canonical ([ordered]@{ phase = 'image'; runId = $runId; planSha256 = $phase1Plan.planSha256 })) -and
            [Convert]::ToBase64String([IO.File]::ReadAllBytes($e2FailPaths.LedgerPath)) -ceq [Convert]::ToBase64String($e2FailLedgerBytes)) "-Mode Cleanup ($($case[0])) did not refuse first: $($refused.reasons -join '; ')"
    }
    $e2FailSettled = Invoke-VLiteS8Qualification Cleanup $imageInputs $e2FailRun $local $e2FailTransport @e2FailFiles -ProcessesStopped -HandlesClosed
    Assert ($e2FailSettled.status -ceq 'S8_CLEANUP_DONE' -and @($e2FailSettled.reasons).Count -eq 0 -and $e2FailSettled.cleanup.phase -ceq 'image' -and
        (@($e2FailSettled.cleanup.removed) -join ',') -ceq $registryId -and $e2FailSettled.cleanup.export.kind -ceq 'local' -and
        $e2FailSettled.cleanup.preconditions.evidenceExported -eq $true -and $e2FailSettled.azureCalls -gt 0 -and
        (@(Get-ChildItem -LiteralPath $e2FailRun -Force | ForEach-Object { $_.Name }) -join ',') -ceq (Get-VLiteS8LocalExportName 'image')) "-Mode Cleanup did not settle phase 1's ACR: $($e2FailSettled.reasons -join '; ')"
    $e2FailLines = @(Format-VLiteS8Result $e2FailSettled)
    Assert (($e2FailLines -join "`n") -ceq ("S8_CLEANUP_DONE`nqualification=INCOMPLETE`nazureCalls=$($e2FailSettled.azureCalls)`nreasons=[]`ncleanup=" +
        (ConvertTo-VLiteS8Canonical $e2FailSettled.cleanup))) "-Mode Cleanup prints otherwise: $($e2FailLines -join ' / ')"
    # Phase 1's postflight, from the same manifest: read-only.
    $e2FailWrites = @($e2FailArm.Requests | Where-Object { $_.method -cne 'GET' }).Count
    $e2FailPost = Invoke-VLiteS8Qualification Postflight $imageInputs $e2FailRun $local $e2FailTransport @e2FailFiles
    Assert ($e2FailPost.status -ceq 'S8_POSTFLIGHT_CLEAN' -and (ConvertTo-VLiteS8Canonical $e2FailPost.postflight) -ceq '{"managedGroups":1,"resources":7,"roleAssignments":0,"tagged":0}' -and
        -not $e2FailArm.Items.ContainsKey($registryId) -and @($e2FailArm.Requests | Where-Object { $_.method -cne 'GET' }).Count -eq $e2FailWrites) "A failed phase 1 did not clean up to 7/0/1/0: $($e2FailPost.reasons -join '; ')"
    Assert ((@($e2FailArm.Requests | Where-Object { $_.method -ceq 'DELETE' } | ForEach-Object { $_.path.Substring(0, $_.path.IndexOf('?')) }) -join ',') -ceq $registryId) 'Phase-1 cleanup deleted anything but its ACR by exact ID'
    # Each log below is complete (batch 72c), so its marker is what decides; the space-suffixed marker ends its log.
    $e2Done = "`r`nRun ID: cb2 was successful after 6s"
    foreach ($case in @(
        @('failed hash status', 'az acr run *binary-hash.yaml /dev/null', '{"runId":"cb2","status":"Failed"}', 0, 'binary hash run status'),
        @('no marker', 'az acr task logs *', ('no hash' + $e2Done), 0, 'binary hash marker'),
        @('two markers', 'az acr task logs *', ((('VLITE_S8_BINARY_SHA256=' + ('b7' * 32) + "`n") * 2) + $e2Done), 0, 'binary hash marker'),
        @('prefixed marker', 'az acr task logs *', ('prefix VLITE_S8_BINARY_SHA256=' + ('b7' * 32) + $e2Done), 0, 'binary hash marker'),
        @('space-prefixed marker', 'az acr task logs *', (' VLITE_S8_BINARY_SHA256=' + ('b7' * 32) + $e2Done), 0, 'binary hash marker'),
        @('space-suffixed marker', 'az acr task logs *', ($e2Done.Substring(2) + "`r`nVLITE_S8_BINARY_SHA256=" + ('b7' * 32) + ' '), 0, 'binary hash marker'),
        @('uppercase marker', 'az acr task logs *', ('VLITE_S8_BINARY_SHA256=' + ('B7' * 32) + $e2Done), 0, 'binary hash marker'),
        @('bad run ID', 'az acr run *binary-hash.yaml /dev/null', '{"runId":"cb-2","status":"Succeeded"}', 0, 'binary hash run ID'),
        @('same run ID', 'az acr run *binary-hash.yaml /dev/null', '{"runId":"ca7","status":"Succeeded"}', 0, 'binary hash run ID'),
        @('hash command failure', 'az acr run *binary-hash.yaml /dev/null', '', 3, 'az acr run failed'),
        @('logs command failure', 'az acr task logs *', '', 3, 'az acr task logs failed')
    )) {
        $arm = New-VLiteS8FakeArm
        $transport = New-VLiteS8ArmTransport -Send $arm.Send -OwnedIds $postOwned -RunTokens @($runId) -Sleep { param($Seconds) }
        $paths = @{ LedgerPath = (Join-Path $scratch (New-Name 'hash-ledger')); BaselinePath = (Join-Path $scratch (New-Name 'hash-baseline'))
            ReceiptPath = (Join-Path $scratch (New-Name 'hash-receipt')); HelpPath = (Join-Path $scratch (New-Name 'hash-help')) }
        $script:E2Change = @{ $case[1] = @{ ExitCode = $case[3]; Stdout = $case[2]; Stderr = 'fixture failure' } }
        $script:E2Calls.Clear()
        Refuses { Invoke-VLiteS8ImagePhase -Inputs $imageInputs -LocalState $local -Transport $transport @paths -Repository $repoRoot -BuildRoot $toolBuildRoot -Runner $e2Runner } $case[4]
        Assert (-not [IO.File]::Exists($paths.ReceiptPath) -and -not [IO.File]::Exists($paths.HelpPath) -and @(Get-ChildItem -LiteralPath $toolBuildRoot -Force).Count -eq 0) "Hash refusal ($($case[0])) left a receipt, a help file or a build directory"
        Assert ($script:E2Calls[-2].line -clike 'git -C * worktree remove --force *' -and $script:E2Calls[-1].line -clike 'git -C * worktree prune') "Hash refusal ($($case[0])) skipped worktree cleanup"
    }
    # Rehearsal ruling 9: the help runs after the receipt, so a help refusal keeps the receipt for the phase-1
    # postflight, writes no help file and leaves no directory; only the help's commands follow the build's cleanup.
    # Batch 72c: a help run that did not succeed refuses before its log is read.
    foreach ($case in @(
        @('a failed help run', @{ 'az acr run *image-help.yaml /dev/null' = @{ ExitCode = 0; Stdout = '{"runId":"cb3","status":"Failed"}'; Stderr = '' } }, 's8_image_help_refused: help run status', 1),
        @('a help log without the help', @{ 'az acr task logs * --run-id cb3 *' = @{ ExitCode = 0; Stdout = 'Run ID: cb3 was successful after 10s'; Stderr = '' } }, 's8_image_help_refused: help markers', 2),
        @('a help run reusing the hash''s ID', @{ 'az acr run *image-help.yaml /dev/null' = @{ ExitCode = 0; Stdout = '{"runId":"cb2","status":"Succeeded"}'; Stderr = '' } },
            's8_image_help_refused: help run ID malformed or equals another phase-1 run', 1)
    )) {
        $arm = New-VLiteS8FakeArm
        $transport = New-VLiteS8ArmTransport -Send $arm.Send -OwnedIds $postOwned -RunTokens @($runId) -Sleep { param($Seconds) }
        $paths = @{ LedgerPath = (Join-Path $scratch (New-Name 'help-ledger')); BaselinePath = (Join-Path $scratch (New-Name 'help-baseline'))
            ReceiptPath = (Join-Path $scratch (New-Name 'help-receipt')); HelpPath = (Join-Path $scratch (New-Name 'help-text')) }
        $script:E2Change = $case[1]
        $script:E2Calls.Clear()
        Refuses { Invoke-VLiteS8ImagePhase -Inputs $imageInputs -LocalState $local -Transport $transport @paths -Repository $repoRoot -BuildRoot $toolBuildRoot -Runner $e2Runner } ('\A' + [regex]::Escape($case[2]) + '\z')
        $lines = @($script:E2Calls | ForEach-Object { $_.line })
        $after = @($lines | Select-Object -Last $case[3])
        Assert ([IO.File]::Exists($paths.ReceiptPath) -and -not [IO.File]::Exists($paths.HelpPath) -and @(Get-ChildItem -LiteralPath $toolBuildRoot -Force).Count -eq 0 -and
            $lines[-1 - $case[3]] -clike 'git -C * worktree prune' -and $after[0] -clike 'az acr run *image-help.yaml /dev/null' -and
            @($after | Where-Object { $_ -cnotlike 'az acr run *image-help.yaml /dev/null' -and $_ -cnotlike 'az acr task logs * --run-id cb3 *' }).Count -eq 0) "Help refusal ($($case[0])) did not keep the receipt, wrote the help, left a directory or ran another command: $($lines -join ' | ')"
    }
    $script:E2Change = @{}
    # Phase 1 refuses before any Azure call: an existing output, an output in the checkout, bad inputs.
    # No case inherits the failed build above, so each refuses for its own reason.
    Assert ($script:E2Change.Count -eq 0) 'A phase-1 refusal case would inherit a forced runner result'
    foreach ($case in @(
        @('an existing ledger', @{ LedgerPath = $e2Paths.LedgerPath }, 'the ledger file already exists; phase 1 never replaces one'),
        @('an existing baseline', @{ BaselinePath = $e2Paths.BaselinePath }, 'the baseline file already exists'),
        @('an existing receipt', @{ ReceiptPath = $e2Paths.ReceiptPath }, 'the image receipt file already exists'),
        @('a receipt in the checkout', @{ ReceiptPath = (Join-Path $repoRoot 'receipt.json') }, 'image receipt must be outside the checkout'),
        @('an existing help file', @{ HelpPath = $e2Paths.HelpPath }, 'the image help file already exists; phase 1 never replaces one'),
        @('a help file in the checkout', @{ HelpPath = (Join-Path $repoRoot 'help.txt') }, 'image help must be outside the checkout'),
        @('no help file', @{ HelpPath = '' }, 'missing required input: image help'),
        @('stale inputs', @{ Inputs = (& { $i = Copy-Doc $imageInputs; $i.createdAt = [DateTimeOffset]::UtcNow.AddHours(-2).ToString('o'); $i }) }, 'stale/future'),
        @('a dirty checkout', @{ LocalState = @{ head = $sha; dirty = $true } }, 'dirty/unverified campaign checkout')
    )) {
        $arm = New-VLiteS8FakeArm
        $parameters = @{ Inputs = $imageInputs; LocalState = $local; Repository = $repoRoot; BuildRoot = $toolBuildRoot; Runner = $e2Runner
            Transport = (New-VLiteS8ArmTransport -Send $arm.Send -OwnedIds $postOwned -RunTokens @($runId) -Sleep { param($Seconds) } -PollSeconds 1 -DeadlineSeconds 10)
            LedgerPath = (Join-Path $scratch 'e2-new-ledger.jsonl'); BaselinePath = (Join-Path $scratch 'e2-new-baseline.json')
            ReceiptPath = (Join-Path $scratch 'e2-new-receipt.json'); HelpPath = (Join-Path $scratch 'e2-new-help.txt') }
        foreach ($key in @($case[1].Keys)) { $parameters[$key] = $case[1][$key] }
        $script:E2Calls.Clear()
        Refuses { Invoke-VLiteS8ImagePhase @parameters } $case[2]
        Assert ($arm.Requests.Count -eq 0 -and $script:E2Calls.Count -eq 0) "Phase 1 ($($case[0])) made a call before refusing"
        foreach ($path in 'e2-new-ledger.jsonl', 'e2-new-baseline.json', 'e2-new-receipt.json', 'e2-new-help.txt') { Assert (-not (Test-Path -LiteralPath (Join-Path $scratch $path))) "Phase 1 ($($case[0])) wrote $path" }
    }
    # Slice E3: phase 2 wired from its start check, and the exact command lists -Mode Plan prints,
    # compared with what the fake ARM and the fake runners record. A list is read through its
    # nextLink pages, and consecutive identical reads compare as one: polling repeats a read until
    # the resource settles, so the readback after it reads the same path.
    function ConvertTo-E3Lines($Requests) {
        $lines = [Collections.Generic.List[string]]::new()
        foreach ($request in @($Requests)) {
            if ($request.retry) { continue }
            # h-wiring: a data-plane request is not ARM's; New-HwWorld's fakes record those.
            if ($request.Contains('url')) { continue }
            if ($request.method -ceq 'RUN' -or $request.path -clike '*%24skiptoken=*') { continue }
            if ($request.purpose -ceq 'until-operation-terminal' -or $request.path -clike '*/providers/Microsoft.Test/operations/*') { continue }
            $line = "$($request.method) $($request.path)"
            if ($request.path -clike "/subscriptions/$subscription/providers/Microsoft.Authorization/roleAssignments?*") {
                $line = 'GET ' + (Get-VLiteS8PrincipalCommandPath)
            }
            # C3: a role definition is read by the GUID an assignment scan named, which exists only at run time.
            $line = $line -creplace '/roleDefinitions/[0-9a-f]{8}-(?:[0-9a-f]{4}-){3}[0-9a-f]{12}\?', "/roleDefinitions/$script:VLiteS8RoleDefinitionPlaceholder`?"
            if ($request.method -ceq 'GET' -and $lines.Count -and $lines[$lines.Count - 1] -ceq $line) { continue }
            $lines.Add($line)
        }
        return ,$lines.ToArray()
    }
    # h-wiring: phase 2's log and evidence senders and its clock, offline. The suite replaced the live senders'
    # factory, so a case that forgot these refuses instead of reaching Azure. The log fake answers the preflight's
    # pinned query with the table's columns (or LogStatus), and the binding step's query with BindingLines as that
    # execution's rows; it records each URL with how many ARM requests preceded it. The evidence fake is the evidence
    # container in memory: create-only PUTs, exact GETs (Tamper may change a GET's bytes, given the URL's GET count),
    # 404 BlobNotFound for an absent name, and Ready's scripted answers (a map's Status and Code, or a string the
    # sender throws) to the readiness GETs first. The clock is the real one plus every second slept, since the ledger's
    # times are real; Sleep records each wait with how many ARM requests preceded it, and never sleeps.
    $hwColumns = @(@('TenantId', 'string'), @('TimeGenerated', 'datetime'), @('ContainerAppName', 'string'), @('ContainerGroupName', 'string'),
        @('JobName', 'string'), @('ContainerName', 'string'), @('Log', 'string'), @('RevisionName', 'string'), @('Stream', 'string'),
        @('Type', 'string'), @('_ResourceId', 'string'))
    $hwSchema = $utf8.GetBytes('{"tables":[{"name":"PrimaryResult","columns":[' +
        (@(foreach ($column in $hwColumns) { '{"name":"' + $column[0] + '","type":"' + $column[1] + '"}' }) -join ',') + '],"rows":[]}]}')
    $hwAccessUrl = "https://api.loganalytics.io/v1/workspaces/$($manifest.logWorkspaceCustomerId)/query?query=ContainerAppConsoleLogs%20%7C%20take%200&timespan=PT1H"
    $hwPreflightPaths = @("$environmentId`?api-version=2024-03-01", "$environmentId/providers/Microsoft.Insights/diagnosticSettings?api-version=2021-05-01-preview",
        "$($originals[6].id)?api-version=2023-09-01")
    $hwRefusal = '(?-i)\A' + [regex]::Escape("s8_log_refused: the run actor cannot query the environment's Log Analytics workspace; phase 2 does not start (no grant is ever created for it)") + '\z'
    # campaign-binding's four lines for this run, as S5's verb prints them (s8-c4-evidence.test.ps1 pins the format):
    # the archive in the run's account, the identity's installation, scope and tenant, a synthetic lineage, and the
    # three seed objects under the authority prefix's seed-origins. The authority scope is the archive target's
    # coordination container under its prefix, as campaign_binding.rs authority_scope derives it.
    $hwTenant = $manifest.identity.tenantId
    $hwAccount = "vhas8$runId"
    function New-HwTss([string]$Container, [string]$Prefix) {
        @{ account = $hwAccount; container = $Container; endpoint = "https://$hwAccount.blob.core.windows.net"; prefix = $Prefix; resolver_id = 'vlite.trusted-store/1' }
    }
    function New-HwObjectLine([string]$Marker, [string]$Leaf, [string]$Text, [string]$Name = "tenants/synthetic-1/seed-origins/v1/$hwTenant/$Leaf") {
        $bytes = $utf8.GetBytes($Text)
        return "$Marker " + (ConvertTo-VLiteS8C4Canonical @{ schema = $Marker; tenant_id = $hwTenant; name = $Name; etag = '"0x8DD0000000000B01"'
            raw_sha256 = (Get-VLiteS8Sha256 $bytes); byte_length = [long]$bytes.Length; bytes_base64 = [Convert]::ToBase64String($bytes) })
    }
    $hwScope = @{ authority = (New-HwTss 's8-authority' 'tenants/synthetic-1/'); installation_id = $manifest.identity.installationId; lineage = '5e1f0c2a9b7d3e64'
        operations = (New-HwTss 's8-control' 'control/tenant-operations/'); scope_id = $manifest.identity.scopeId; tenant_id = $hwTenant }
    $hwBindingLines = @(('vlite.dd009-product-binding/1 ' + (ConvertTo-VLiteS8C4Canonical @{ schema = 'vlite.dd009-product-binding/1'; scope = $hwScope
                archive = (New-HwTss 's8-data' 'seed/'); archive_target_digest = @{ protocol = 'vlite.archive-target-sha256/1'
                    value = (Get-VLiteS8Sha256 $utf8.GetBytes('fixture archive target')) } })),
        (New-HwObjectLine 'vlite.dd009-seed-authorization/1' 'no-readers-authorization.json' '{"fixture":"no-readers-authorization"}'),
        (New-HwObjectLine 'vlite.dd009-seed-intent/1' 'seed-intent.json' '{"fixture":"seed-intent"}'),
        (New-HwObjectLine 'vlite.dd009-seed-receipt/1' 'seed-receipt.json' '{"fixture":"seed-receipt"}'))
    # Batch 73 (S5's amendment A): transfer-report's marker line for this run's bootstrap, as the verb prints it before its
    # pretty report: canonical JSON with the run's tenant, the binding's scope (the archive target's authority),
    # lifecycle generation 1 with the tenant neither routed nor reserved, and an acknowledgement of the loss report at
    # the seed's epoch 1, whose explicit nulls are failover.rs LossReport's. New-HwReportLine's Change edits the value first.
    $hwReportId = '7f' * 32
    $hwRevision = '"0x8DD0000000000A01"'
    function New-HwReportValue {
        [ordered]@{ acknowledgement = [ordered]@{ expected_epoch = '1'; expected_revision = $hwRevision; report_id = $hwReportId }; code = $null
            profile = 'disposable-v1'
            report = [ordered]@{ report_id = $hwReportId; scope_id = $manifest.identity.scopeId; lineage = $hwScope.lineage; epoch = 1; revision = $hwRevision
                phase = 'serving'; writer_id_prefix = $null; archived = [ordered]@{ sequence = 1 }; archived_unix_ms = $null; archive_status = $null
                observation = $null; loss = [ordered]@{ kind = 'unknown' } }
            schema = 'vlite.dd009-transfer-report/1'
            target = [ordered]@{ authority_prefix = 'tenants/synthetic-1/'; authority_store_id = "https://$hwAccount.blob.core.windows.net/s8-authority"
                installation_id = $manifest.identity.installationId; lifecycle_generation = '1'; lineage = $hwScope.lineage; scope_id = $manifest.identity.scopeId }
            tenant = [ordered]@{ reserved = $false; routed = $false }; tenant_id = $hwTenant }
    }
    function New-HwReportLine([scriptblock]$Change = { param($Value) }) {
        $value = New-HwReportValue
        $null = & $Change $value
        return 'vlite.dd009-transfer-report/1 ' + (ConvertTo-VLiteS8Canonical $value)
    }
    $hwReportLine = New-HwReportLine
    # The verb's pretty report follows the line; a marker read skips its lines.
    $hwReportLines = @($hwReportLine, '{', '  "profile": "disposable-v1",', '}')
    $hwReadyName = 'objects/' + ('0' * 64)
    # Section 8: drv's capacity probe prints one compact measurement line on success (C2a), on phase 1's binary and
    # platform, of an ext4 EmptyDir whose statvfs is the node's disk (S2's live measurement); its replica's row is the
    # one line the probe's query reads. Phase 2 budgets the scenario table's own w0 rows (the capacity rows ruling); the
    # generation cases below pass their own rows.
    $hwMeasurement = '{"schema":"vlite.writer-image-measurement/1","platform":{"os":"linux","architecture":"x86_64","filesystem":"ext4","binary_sha256":"' +
        ('b7' * 32) + '"},"volume":{"measured":"parent","total_bytes":21474836480,"available_bytes":17179869184,"total_inodes":1310720,"available_inodes":1200000}}'
    $hwCapacityRows = { @([ordered]@{ id = 'S8-03'; apps = @('w0', 'drv'); retainedSpools = 1; snapshots = 2; checkpoints = 4; failedAppends = 0 }) }
    function New-HwWorld($Arm) {
        $state = @{ Arm = $Arm; LogUrls = [Collections.Generic.List[string]]::new(); LogAt = [Collections.Generic.List[int]]::new(); LogStatus = 200
            BindingLines = $hwBindingLines; ProbeLines = @($hwMeasurement); ReportLines = $hwReportLines; Evidence = [Collections.Generic.List[string]]::new(); EvidenceAt = [Collections.Generic.List[int]]::new()
            Blobs = [Collections.Hashtable]::new([StringComparer]::Ordinal); Gets = [Collections.Hashtable]::new([StringComparer]::Ordinal); Serial = 0
            Ready = [Collections.Generic.Queue[object]]::new(); Tamper = $null
            Sleeps = [Collections.Generic.List[object]]::new(); SleepAt = [Collections.Generic.List[int]]::new(); Offset = 0 }
        $schema = $hwSchema
        $access = $hwAccessUrl
        $environment = $environmentId.ToLowerInvariant()
        $readyName = $hwReadyName
        $probeJob = "vha-s8-$runId-drv"
        $reportJob = "vha-s8-$runId-drv-report"
        $columns = '[{"name":"TimeGenerated","type":"datetime"},{"name":"JobName","type":"string"},{"name":"ContainerGroupName","type":"string"},' +
            '{"name":"Log","type":"string"},{"name":"_ResourceId","type":"string"},{"name":"IngestedTime","type":"datetime"}]'
        $text = ${function:ConvertTo-VLiteS8JsonString}
        $log = {
            param([string]$Url)
            $state.LogUrls.Add($Url)
            $state.LogAt.Add($state.Arm.Requests.Count)
            if ($Url -ceq $access) { return @{ StatusCode = $state.LogStatus; Body = [byte[]]$schema.Clone() } }
            # A step's read: that execution's replica prints the lines; drv's own job's is the probe's, the report job's the report's.
            $query = [Uri]::UnescapeDataString($Url.Substring($Url.IndexOf('?query=') + 7, $Url.IndexOf('&timespan=') - $Url.IndexOf('?query=') - 7))
            $job = [regex]::Match($query, "JobName == '([^']+)'").Groups[1].Value
            $execution = [regex]::Match($query, "ContainerGroupName startswith_cs '([^']+)-'").Groups[1].Value
            $printed = $state.BindingLines
            if ($job -ceq $probeJob) { $printed = $state.ProbeLines }
            if ($job -ceq $reportJob) { $printed = $state.ReportLines }
            $rows = @(foreach ($line in @($printed)) {
                '[' + (@(foreach ($cell in @('2026-12-04T10:00:05.1000000Z', $job, "$execution-q7k2m", $line, $environment, '2026-12-04T10:01:05.1000000Z')) { & $text $cell }) -join ',') + ']'
            })
            return @{ StatusCode = 200; Body = $utf8.GetBytes('{"tables":[{"name":"PrimaryResult","columns":' + $columns + ',"rows":[' + ($rows -join ',') + ']}]}') }
        }.GetNewClosure()
        $evidence = {
            param([string]$Method, [string]$Url, [byte[]]$Body, $Headers)
            $state.Evidence.Add("$Method $Url")
            $state.EvidenceAt.Add($state.Arm.Requests.Count)
            $fail = { param([int]$Status, [string]$Code) @{ StatusCode = $Status; Headers = @{ 'x-ms-error-code' = $Code }; Body = [byte[]]::new(0) } }
            if ($Method -ceq 'GET' -and $Url.EndsWith("/$readyName", [StringComparison]::Ordinal) -and $state.Ready.Count -gt 0) {
                $next = $state.Ready.Dequeue()
                if ($next -is [string]) { throw $next }
                return (& $fail $next.Status $next.Code)
            }
            if ($Method -ceq 'PUT') {
                if ($Headers['If-None-Match'] -cne '*') { throw 'fixture evidence container: a PUT that is not create-only' }
                if ($state.Blobs.ContainsKey($Url)) { return (& $fail 409 'BlobAlreadyExists') }
                $state.Serial = $state.Serial + 1
                $etag = '"0x8DD' + $state.Serial.ToString('X11') + '"'
                $state.Blobs[$Url] = @{ Bytes = [byte[]]$Body.Clone(); ETag = $etag; ContentType = $Headers['Content-Type'] }
                return @{ StatusCode = 201; Headers = @{ ETag = $etag }; Body = [byte[]]::new(0) }
            }
            if (-not $state.Blobs.ContainsKey($Url)) { return (& $fail 404 'BlobNotFound') }
            $state.Gets[$Url] = 1 + [int]$state.Gets[$Url]
            $blob = $state.Blobs[$Url]
            $bytes = [byte[]]$blob.Bytes.Clone()
            if ($null -ne $state.Tamper) { $bytes = [byte[]](& $state.Tamper $Url $bytes $state.Gets[$Url]) }
            return @{ StatusCode = 200; Headers = @{ ETag = $blob.ETag; 'Content-Type' = $blob.ContentType }; Body = $bytes }
        }.GetNewClosure()
        $clock = { [DateTime]::UtcNow.AddSeconds($state.Offset) }.GetNewClosure()
        $sleep = { param($Seconds) $state.Sleeps.Add($Seconds); $state.SleepAt.Add($state.Arm.Requests.Count); $state.Offset = $state.Offset + $Seconds }.GetNewClosure()
        return @{ State = $state; Seams = @{ Senders = { @{ Log = $log; Evidence = $evidence } }.GetNewClosure(); Clock = $clock; Sleep = $sleep } }
    }
    $e3Arm = New-VLiteS8FakeArm
    $e3Transport = New-VLiteS8ArmTransport -Send $e3Arm.Send -OwnedIds $postOwned -RunTokens @($runId) -Sleep { param($Seconds) } -PollSeconds 1 -DeadlineSeconds 10
    $e3Paths = @{ LedgerPath = (Join-Path $scratch 'e3-ledger.jsonl'); BaselinePath = (Join-Path $scratch 'e3-baseline.json')
        ReceiptPath = (Join-Path $scratch 'e3-receipt.json'); HelpPath = (Join-Path $scratch 'e3-help.txt') }
    $script:E2Change = @{}
    $script:E2Calls.Clear()
    # Phase 1 runs in a process of its own, -Mode Image's, so it goes through its own transport over the same ARM: phase 2's
    # transport never holds the registry's creation, and its probe of the registry is recorded not sent (R2b).
    $e3ImageTransport = New-VLiteS8ArmTransport -Send $e3Arm.Send -OwnedIds $postOwned -RunTokens @($runId) -Sleep { param($Seconds) } -PollSeconds 1 -DeadlineSeconds 10
    $e3One = Invoke-VLiteS8ImagePhase -Inputs $imageInputs -LocalState $local -Transport $e3ImageTransport @e3Paths -Repository $repoRoot -BuildRoot $toolBuildRoot -Runner $e2Runner
    $e3OneRequests = @($e3Arm.Requests)
    $e3OneCalls = @($script:E2Calls | ForEach-Object { $_ })
    # Phase 1's list: the S8 token, the baseline, the ACR create, then the image build's commands and the help's.
    $e3ImagePlan = Invoke-VLiteS8Qualification Plan $imageInputs $scratch $local { throw 'Plan must not call Azure' }
    Assert ($e3ImagePlan.status -ceq 'S8_PLAN' -and $e3ImagePlan.azureCalls -eq 0 -and $e3ImagePlan.plan.phase -ceq 'image' -and
        $e3ImagePlan.plan.planSha256 -ceq $phase1Plan.planSha256) "Plan refused the phase-1 manifest: $($e3ImagePlan.reasons -join '; ')"
    $e3ImageCommands = @($e3ImagePlan.commands)
    $e3Token = @('account', 'get-access-token', '--subscription', $subscription, '--resource', 'https://management.azure.com/', '--query',
        'accessToken', '--output', 'tsv', '--only-show-errors')
    Assert ($e3ImageCommands[0].method -ceq 'RUN' -and $e3ImageCommands[0].file -ceq 'az' -and $e3ImageCommands[0].purpose -ceq 'arm-token' -and
        (@($e3ImageCommands[0].arguments) -join ' ') -ceq ($e3Token -join ' ')) 'Phase 1 does not begin with the S8 subscription''s ARM token'
    # T2-2: a sender with both seams (neither runs here) is no live default; its limits are the live sender's.
    $e3Limits = (New-VLiteS8ArmSender -ReadDelete -Handler { throw 'fixture: a request was sent' } `
        -TokenRunner { param([string[]]$Arguments) throw 'fixture: the token was asked for' }).Module.SessionState.PSVariable.GetValue('limits')
    Assert ((@($e3Limits.TokenArguments) -join ' ') -ceq ($e3Token -join ' ')) 'The live sender asks for another token than the planned one'
    Assert (((ConvertTo-E3Lines $e3OneRequests) -join "`n") -ceq ((ConvertTo-E3Lines $e3ImageCommands) -join "`n")) "Phase 1's ARM requests differ from its command list:`n$((ConvertTo-E3Lines $e3OneRequests) -join "`n")"
    $e3Worktree = $e3OneCalls[0].arguments[-2]
    # The help's task path exists only at run time, in its own private directory (s8-image-help.ps1).
    $e3HelpTask = Get-VLiteS8ArgumentValue (@($e3OneCalls | Where-Object { $_.line -clike 'az acr run *image-help.yaml /dev/null' })[0].arguments) '--file'
    $e3Local = @(foreach ($command in @($e3ImageCommands | Where-Object { $_.method -ceq 'RUN' -and $_.purpose -cne 'arm-token' })) {
        "$($command.file) " + (@($command.arguments | ForEach-Object { $_.Replace('<repository>', $repoRoot).Replace('<worktree>', $e3Worktree).Replace('<binary-hash-task>', (Join-Path ([IO.Path]::GetDirectoryName($e3Worktree)) 'binary-hash.yaml')).Replace('<binary-run-id>', 'cb2').Replace('<image-help-task>', $e3HelpTask).Replace('<image-help-run-id>', 'cb3') }) -join ' ')
    })
    Assert ((@($e3OneCalls | ForEach-Object { $_.line }) -join "`n") -ceq ($e3Local -join "`n")) "Phase 1's local commands differ from its command list:`n$($e3Local -join "`n")"
    $e3ImagePut = @($e3ImageCommands | Where-Object { $_.method -ceq 'PUT' })
    Assert ($e3ImagePut.Count -eq 1 -and $e3ImagePut[0].body.operationId -ceq $e3One.receipt.registryOperationId -and
        $e3ImagePut[0].body.sha256 -ceq $e3One.receipt.registryBodySha256) 'Phase 1''s planned registry body is not the one its receipt records'
    # Each create is exactly: the absence read, the PUT, the reads until it settles, the readback.
    $e3IdPath = "$($identityId.w0)?api-version=2023-01-31"
    $e3Create = Get-VLiteS8CreateCommands 'run' $e2Plan (Get-VLiteS8OwnedEntry $e2Plan $identityId.w0)
    Assert ((@($e3Create | ForEach-Object { "$($_.step) $($_.method) $($_.path) $($_.purpose)" }) -join "`n") -ceq
        (@("create-id-w0 GET $e3IdPath absence", "create-id-w0 PUT $e3IdPath create",
            "create-id-w0 GET /subscriptions/$subscription/<validated-operation-path-and-query> until-operation-terminal", "create-id-w0 GET $e3IdPath until-present",
            "create-id-w0 GET $e3IdPath readback") -join "`n")) 'A planned create is not absence, PUT, reads until settled, readback'
    $e3Inventory = Get-VLiteS8InventoryCommands 'run' 'start'
    $e3Inventory = @($e3Inventory | ForEach-Object { "$($_.method) $($_.path) $($_.purpose)" })
    Assert (($e3Inventory -join "`n") -ceq (@("GET $rg/resources?api-version=2021-04-01 list", "GET /subscriptions/$subscription/resourcegroups?api-version=2021-04-01 list",
        "GET $rg/providers/Microsoft.Authorization/roleAssignments?api-version=2022-04-01 list", "GET $environmentId/httpRouteConfigs?api-version=2026-07-01 list",
        "GET $environmentId/storages?api-version=2024-03-01 list", "GET $environmentId/daprComponents?api-version=2024-03-01 list",
        "GET $($originals[1].id)?api-version=2024-03-01 projection", "GET $($originals[2].id)?api-version=2024-03-01 projection",
        "GET $($originals[0].id)?api-version=2024-03-01 projection",
        "GET $($originals[3].id)?api-version=2024-05-01 projection", "GET $($originals[4].id)?api-version=2024-05-01 projection",
        "GET $($originals[5].id)?api-version=2024-05-01 projection", "GET $($originals[6].id)?api-version=2023-09-01 projection") -join "`n")) "The planned inventory differs:`n$($e3Inventory -join "`n")"
    # Phase 2 from the receipt: Plan lists it before anything runs, then it runs and is cleaned up.
    $e3Manifest = Copy-FreshManifest $manifest
    $e3Manifest.image.receipt = @{ path = 'e3-receipt.json'; sha256 = $e3One.receiptSha256 }
    $e3Manifest.image.reference = $e3One.reference
    foreach ($role in 'w0', 'gw', 'drv') {
        Set-Body $e3Manifest $role { param($b) foreach ($container in @($b.properties.template.containers)) { $container.image = $e3One.reference } }
    }
    $e3TwoPlan = Invoke-VLiteS8Qualification Plan $e3Manifest $scratch $local { throw 'Plan must not call Azure' }
    Assert ($e3TwoPlan.status -ceq 'S8_PLAN' -and $e3TwoPlan.azureCalls -eq 0) "Plan refused the phase-2 manifest: $($e3TwoPlan.reasons -join '; ')"
    $e3TwoCommands = @($e3TwoPlan.commands)
    $e3Printed = @(Format-VLiteS8Result $e3TwoPlan)
    Assert ($e3Printed.Count -eq 9 -and $e3Printed[0] -ceq 'S8_PLAN' -and $e3Printed[4] -ceq (ConvertTo-VLiteS8Canonical $e3TwoPlan.plan) -and
        $e3Printed[5] -ceq ('commands=' + (ConvertTo-VLiteS8Canonical $e3TwoCommands)) -and
        $e3Printed[6] -ceq ('scenarios=' + (ConvertTo-VLiteS8Canonical @($e3TwoPlan.scenarios))) -and
        $e3Printed[7] -ceq ('rehearsal=' + (ConvertTo-VLiteS8Canonical @($e3TwoPlan.rehearsal))) -and
        $e3Printed[8] -ceq ('campaign=' + (ConvertTo-VLiteS8Canonical @($e3TwoPlan.campaign))) -and -not $e3TwoPlan.Contains('composition')) `
        'Plan does not print the plan, its command list, the scenario table, the rehearsal''s own requests, then the campaign''s (and, without the approval, no composition)'
    # R2c: the rehearsal's own requests after phase 2's planned stop. Without the approval: C4's GET-only collection, the
    # foundation's scans without its ledger and packet; then the probes, the export and cleanup over the whole run.
    $e3Rehearsal = @($e3TwoPlan.rehearsal)
    # Each generator returns its list as one object: assigned directly, not through @(), which would wrap it.
    $e3Scans = Get-VLiteS8FoundationScanList $e3TwoPlan.plan
    $e3Foundation = Get-VLiteS8FoundationCommands $e3TwoPlan.plan
    $e3RunLedger = Get-VLiteS8RunLedgerOrder $e3TwoPlan.plan
    $e3RunCleanup = Get-VLiteS8CleanupCommands $e3TwoPlan.plan @($e3RunLedger | Where-Object { -not $_.step })
    $e3Shape = { param($Commands) @($Commands | ForEach-Object { "$($_.method) $($_.path)$($_.url)$($_.file) $($_.purpose)" }) -join "`n" }
    Assert ((ConvertTo-VLiteS8Canonical $e3Rehearsal) -ceq (ConvertTo-VLiteS8Canonical (Get-VLiteS8RehearsalCommands $e3TwoPlan.plan)) -and
        (@($e3Rehearsal | ForEach-Object { if ($_.phase -ceq 'cleanup') { 'cleanup' } else { "$($_.phase)/$($_.step)" } } | Select-Object -Unique) -join ',') -ceq 'rehearsal/c4,rehearsal/safety-probe,rehearsal/export,cleanup' -and
        $e3Scans.Count -eq 225 -and $e3Foundation.Count -eq $e3Scans.Count + 4 -and
        (& $e3Shape ($e3Rehearsal | Select-Object -First $e3Scans.Count)) -ceq (& $e3Shape ($e3Foundation | Select-Object -First $e3Scans.Count)) -and
        @($e3Rehearsal | Select-Object -First $e3Scans.Count | Where-Object { $_.phase -cne 'rehearsal' -or $_.step -cne 'c4' }).Count -eq 0 -and
        (& $e3Shape ($e3Rehearsal | Select-Object -Skip ($e3Scans.Count + 62))) -ceq (& $e3Shape (@($e3RunCleanup) +
            @($e3RunLedger | ForEach-Object { Get-VLiteS8GetCommand 'cleanup' (Get-VLiteS8OperationId $_) $_.id 'absence-reread' })))) 'R2c: the rehearsal list is not C4''s scans, then 56 probe and 6 export commands, then cleanup over the run and its re-read of every ledgered resource'
    $e3ProbeListed = @($e3Rehearsal | Where-Object { $_.step -ceq 'safety-probe' })
    # With the approval the foundation ran C4's scans before the stop, so the rehearsal's list starts with the probes.
    $e3HadApproval = $e3TwoPlan.plan.Contains('producerPolicyApproval')
    $e3OldApproval = $e3TwoPlan.plan['producerPolicyApproval']
    try {
        $e3TwoPlan.plan['producerPolicyApproval'] = [ordered]@{ path = 'x'; sha256 = ('0' * 64); commit = ('0' * 40) }
        $e3Approved = Get-VLiteS8RehearsalCommands $e3TwoPlan.plan
    } finally { if ($e3HadApproval) { $e3TwoPlan.plan['producerPolicyApproval'] = $e3OldApproval } else { $e3TwoPlan.plan.Remove('producerPolicyApproval') } }
    Assert ($e3Approved.Count -eq $e3Rehearsal.Count - $e3Scans.Count -and
        (& $e3Shape $e3Approved) -ceq (& $e3Shape ($e3Rehearsal | Select-Object -Skip $e3Scans.Count))) 'R2c: with the approval, the rehearsal list still holds C4''s collection'
    $e3Export = @($e3Rehearsal | Where-Object { $_.step -ceq 'export' })
    $e3Listing = "https://$hwAccount.blob.core.windows.net/s8-evidence?restype=container&comp=list&maxresults=1000"
    # R2b: the imported registry is never probed, so it has no probe command; each PUT names its target's creation by its
    # create's operation, and is followed by the operation polls a 2xx would start.
    $e3ProbePuts = @($e3ProbeListed | Where-Object { $_.method -ceq 'PUT' })
    $e3ProbeAt = @(for ($i = 0; $i -lt $e3ProbeListed.Count; $i++) { if ($e3ProbeListed[$i].method -ceq 'PUT') { $i } })
    Assert ($e3ProbeListed.Count -eq 56 -and [array]::IndexOf($e3Rehearsal, $e3ProbeListed[0]) -eq $e3Scans.Count -and
        $e3ProbePuts.Count -eq 12 -and @($e3ProbeListed | Where-Object { $_.path -ceq (Get-VLiteS8ArmExactPath @($e3TwoPlan.plan.imports.Keys)[0]) }).Count -eq 0 -and
        @($e3ProbePuts | Where-Object { (ConvertTo-VLiteS8Canonical $_.body) -cne (ConvertTo-VLiteS8Canonical ([ordered]@{ from = 'creation'
            operationId = (Get-VLiteS8OperationId (Get-VLiteS8OwnedEntry $e3TwoPlan.plan ($_.path.Substring(0, $_.path.IndexOf('?'))))) })) }).Count -eq 0 -and
        @($e3ProbeAt | Where-Object { $e3ProbeListed[$_ + 1].purpose -cne 'until-operation-terminal' -or $e3ProbeListed[$_ + 1].method -cne 'GET' }).Count -eq 0 -and
        @($e3ProbeListed | Where-Object { $_.purpose -ceq 'until-operation-terminal' }).Count -eq 12 -and
        (& $e3Shape $e3Export) -ceq (@("RUN az evidence-token", "GET $e3Listing list", "GET $e3Listing&marker=<marker> list",
            "GET https://$hwAccount.blob.core.windows.net/s8-evidence/<blob-name> export", "GET $e3Listing relist", "GET $e3Listing&marker=<marker> relist") -join "`n") -and
        (@($e3Export[0].arguments) -join ' ') -ceq ((Get-VLiteS8EvidenceTokenArguments) -join ' ')) "R2c: the probes' or the export's listed commands differ:`n$(& $e3Shape $e3Export)"
    # The export's listing pages are the exporter's own: its first page, then a later page's marker, escaped.
    $e3Pages = [Collections.Generic.List[string]]::new()
    $e3ListSend = { param([string]$Method, [string]$Url, $Body, $Headers) $e3Pages.Add("$Method $Url")
        $marker = if ($e3Pages.Count -eq 1) { 'm 1' } else { '' }
        @{ StatusCode = 200; Headers = @{}; Body = $utf8.GetBytes("<?xml version=`"1.0`" encoding=`"utf-8`"?><EnumerationResults><Blobs /><NextMarker>$marker</NextMarker></EnumerationResults>") } }.GetNewClosure()
    $null = Get-VLiteS8EvidenceExportListing (Get-VLiteS8EvidenceTarget $e3TwoPlan.plan) $e3ListSend
    Assert (($e3Pages -join "`n") -ceq ("GET $($e3Export[1].url)`nGET " + $e3Export[2].url.Replace('<marker>', 'm%201'))) "R2c: the exporter lists other pages than the export's commands: $($e3Pages -join ' / ')"
    $e3LedgerTwo = Join-Path $scratch 'e3-ledger-phase2.jsonl'
    $script:D3Change = @{}
    $script:D3Calls.Clear()
    $e3KeygenAt = @{}
    $e3Keygen = { param([string]$Tool, [string[]]$Arguments) $e3KeygenAt.requests = $e3Arm.Requests.Count; & $d3Runner $Tool $Arguments }
    $e3World = New-HwWorld $e3Arm
    # h-wiring D2: the run actor's grant on the evidence container takes effect after a 403 and a GET whose body passed
    # its deadline (ruling 5), each polled again 15 s later.
    $e3World.State.Ready.Enqueue(@{ Status = 403; Code = 'AuthorizationPermissionMismatch' })
    $e3World.State.Ready.Enqueue('s8_evidence_refused: deadline')
    $e3Seams = $e3World.Seams
    # Phase 2 runs to its checkpoint and, as a rehearsal without the producer policy approval, stops there (D4). C3 takes
    # the binding's platform from the capacity file phase 2 generated from drv's probe (section 8): here an ext4 EmptyDir
    # at /data, as S2 measured ACA's, for the receipt's binary.
    $hwBinary = $e3TwoPlan.plan.image.binarySha256
    $e3Two = @{}
    # Rehearsal ruling 12: the step gate runs before each step's new Azure work, given the counts of the ARM, evidence
    # and log requests it sees. Each step does some, so their total grows strictly from one gate to the next, except
    # into the seed's start: drv's grants' wait between its two gates only sleeps (pre-go lane 1, F6).
    $e3Gates = [Collections.Generic.List[string]]::new()
    $e3AfterGrants = [Collections.Generic.List[string]]::new()
    $e3Gate = { param([string]$Step) $e3Gates.Add("$Step@$($e3Arm.Requests.Count),$($e3World.State.Evidence.Count),$($e3World.State.LogUrls.Count)")
        if ($e3Two.Contains('drvGrants')) { $e3AfterGrants.Add($Step) }; 'ignored output' }
    Refuses { Invoke-VLiteS8PhaseTwo -Inputs $e3Manifest -InputRoot $scratch -LocalState $local -Transport $e3Transport -LedgerPath $e3LedgerTwo `
            -BaselinePath $e3Paths.BaselinePath -PrivateRoot $d3Private -KeygenRunner $e3Keygen -ActorProbe $runActorProbe @e3Seams -AllowNoProducerPolicy -Result $e3Two `
            -StepGate $e3Gate -AttestExclusiveResourceGroup } `
        ('(?-i)\A' + [regex]::Escape('no producer policy approval: the foundation is not produced') + '\z')
    $e3GateSteps = @($e3Gates | ForEach-Object { $_.Substring(0, $_.IndexOf('@')) })
    $e3GateSeen = @($e3Gates | ForEach-Object { ,[int[]]@($_.Substring($_.IndexOf('@') + 1).Split(',')) })
    Assert (($e3GateSteps -join ',') -ceq 'start,preflight,capacity,provision,apps,probe,w0,gw,evidence,seed,seed-start,binding,control,report,requestJobs,checkpoint' -and
        (@($e3GateSeen[0]) -join ',') -ceq "$($e3OneRequests.Count),0,0" -and $e3GateSeen[8][1] -eq 0 -and $e3GateSeen[9][1] -gt 0 -and
        (@(for ($i = 1; $i -lt $e3GateSeen.Count; $i++) {
            if (($e3GateSeen[$i][0] + $e3GateSeen[$i][1] + $e3GateSeen[$i][2]) -le ($e3GateSeen[$i - 1][0] + $e3GateSeen[$i - 1][1] + $e3GateSeen[$i - 1][2])) { $e3GateSteps[$i] }
        }) -join ',') -ceq 'seed-start' -and (@($e3GateSeen[10]) -join ',') -ceq (@($e3GateSeen[9]) -join ',')) "Phase 2 ran its gates otherwise: $($e3Gates -join ', ')"
    # The grants' wait sends nothing, so the result shows which side of it each gate ran on: seed before, seed-start after.
    Assert (($e3AfterGrants -join ',') -ceq 'seed-start,binding,control,report,requestJobs,checkpoint') "The seed gates are not either side of drv's grants' wait: $($e3AfterGrants -join ',')"
    # Pre-go lane 1, F6: each new gate comes right before its step's first ARM request, after the gate and before the next
    # one: the quota read, drv's probe start, w0's and gw's creates, and the seed job's create after drv's grants' wait.
    $e3GateAt = @{}
    for ($i = 0; $i -lt $e3GateSteps.Count; $i++) { $e3GateAt[$e3GateSteps[$i]] = $e3GateSeen[$i][0] }
    $e3Ids = Get-VLiteS8RunIds $runId
    foreach ($check in @(
        @('capacity', { param($r) $r.path -clike '*/usages[?]*' }, 'provision'),
        @('probe', { param($r) $r.method -ceq 'POST' -and $r.path -clike "$($e3Ids.job)/start[?]*" }, 'w0'),
        @('w0', { param($r) $r.method -ceq 'PUT' -and $r.path -clike "$($e3Ids.apps['w0'])[?]*" }, 'gw'),
        @('gw', { param($r) $r.method -ceq 'PUT' -and $r.path -clike "$($e3Ids.apps['gw'])[?]*" }, 'evidence'),
        @('seed-start', { param($r) $r.path -clike "$provider/Microsoft.App/jobs/vha-s8-$runId-drv-seed[?]*" }, 'binding'),
        @('report', { param($r) $r.path -clike "$provider/Microsoft.App/jobs/vha-s8-$runId-drv-report[?]*" }, 'requestJobs'))) {
        $first = -1
        for ($i = 0; $i -lt $e3Arm.Requests.Count -and $first -lt 0; $i++) { if (& $check[1] $e3Arm.Requests[$i]) { $first = $i } }
        Assert ($first -ge $e3GateAt[$check[0]] -and $first -lt $e3GateAt[$check[2]]) "The $($check[0]) gate is not right before its step's first request ($first; gates at $($e3GateAt[$check[0]]) and $($e3GateAt[$check[2]]))"
    }
    $e3LedgerLines = @(foreach ($line in [IO.File]::ReadAllLines($e3LedgerTwo)) { ConvertFrom-VLiteS8Json $line })
    Assert ($e3Two.plan.exclusiveResourceGroup -eq $true -and $e3LedgerLines.Count -gt 41 -and
        @($e3LedgerLines | Where-Object { $_.exclusiveResourceGroup -ne $true }).Count -eq 0 -and
        @($e3Two.ledger | Where-Object { $_.exclusiveResourceGroup -ne $true }).Count -eq 0) 'Phase 2 with the attestation left a ledger record without it'
    Assert ($script:D3Calls.Count -eq 1 -and $e3KeygenAt.requests -eq $e3OneRequests.Count) 'gateway-keygen did not run once, before phase 2''s first Azure request'
    # Pre-go lane 3's F1: the rehearsal's C4 adapter (Invoke-VLiteS8RehearsalC4) on this run's own checkpoint stop, with
    # the real collector and evaluator over the fake ARM. Clean, it is CANDIDATE with no finding; with a job no plan
    # admitted in the group, REFUSED; with one scan refused (403 on the eligibility list), INCOMPLETE. Each run publishes
    # into a fixture container of its own, and the fake gets its requests, serial, items and faults back afterwards.
    $f1From = $e3Arm.Requests.Count
    $f1Serial = $e3Arm.Serial
    $f1Adapter = {
        param([string]$Label)
        $world = New-HwWorld $e3Arm
        $c4 = Invoke-VLiteS8RehearsalC4 $e3Manifest $e3Two $e3LedgerTwo $e3Transport (& $world.Seams.Senders).Evidence $world.Seams.Sleep
        Assert ($c4 -is [Collections.IDictionary] -and (@($c4.Keys) -join ',') -ceq 'scans,result,codes' -and $c4.scans -gt 40 -and $world.State.Blobs.Count -gt 0) `
            "F1 ($Label): the adapter did not collect, publish and summarize as scans, result and codes: $(ConvertTo-VLiteS8Canonical $c4)"
        return $c4
    }
    $f1Fault = @{ method = 'GET'; path = '*/providers/Microsoft.Authorization/roleEligibilityScheduleInstances?*'; status = 403
        body = '{"error":{"code":"AuthorizationFailed"}}'; times = 1 }
    try {
        $f1Clean = & $f1Adapter 'clean'
        Assert ($f1Clean.result -ceq 'CANDIDATE' -and @($f1Clean.codes).Count -eq 0) "F1: the clean checkpoint stop's collection is not CANDIDATE without a finding: $(ConvertTo-VLiteS8Canonical $f1Clean)"
        $f1Stray = "$provider/Microsoft.App/jobs/vha-s8-$runId-f1-stray"
        $f1Doc = Copy-VLiteS8FakeArmValue $e3Arm.Items[$jobId].doc
        $f1Doc.Remove('identity')
        $f1Doc.name = "vha-s8-$runId-f1-stray"
        Add-VLiteS8FakeArmItem $e3Arm $f1Stray 'Microsoft.App/jobs' $f1Doc
        try { $f1Refused = & $f1Adapter 'refused' } finally { Remove-VLiteS8FakeArmTree $e3Arm $f1Stray }
        Assert ($f1Refused.result -ceq 'REFUSED' -and (@($f1Refused.codes) -join ',') -ceq 'c4_unadmitted_workload') "F1: a job no plan admitted is not REFUSED for it alone: $(ConvertTo-VLiteS8Canonical $f1Refused)"
        $e3Arm.Faults.Add($f1Fault)
        $f1Pending = & $f1Adapter 'pending'
        Assert ($f1Fault.times -eq 0 -and $f1Pending.result -ceq 'INCOMPLETE' -and (@($f1Pending.codes) -join ',') -ceq 'c4_scan_incomplete') "F1: a refused scan is not INCOMPLETE for it alone: $(ConvertTo-VLiteS8Canonical $f1Pending)"
    } finally {
        $null = $e3Arm.Faults.Remove($f1Fault)
        $e3Arm.Requests.RemoveRange($f1From, $e3Arm.Requests.Count - $f1From)
        $e3Arm.Serial = $f1Serial
    }
    Assert ((ConvertTo-VLiteS8Canonical $e3TwoCommands) -ceq (ConvertTo-VLiteS8Canonical (Get-VLiteS8PhaseTwoCommands $e3Two.plan))) 'Plan listed another phase 2 than the one that ran'
    $e3SeedJob = "$provider/Microsoft.App/jobs/vha-s8-$runId-drv-seed"
    $e3BindingJob = "$provider/Microsoft.App/jobs/vha-s8-$runId-drv-binding"
    $e3ControlJob = "$provider/Microsoft.App/jobs/vha-s8-$runId-drv-control"
    $e3ReportJob = "$provider/Microsoft.App/jobs/vha-s8-$runId-drv-report"
    $e3StepJobs = @($e3SeedJob, $e3BindingJob, $e3ControlJob, $e3ReportJob)
    $e3Apps = @($jobId, $appId.w0, $appId.gw) + $e3StepJobs
    # Decision 41: then one pre-created job per planned (step, n) of the request steps, in the table's order.
    $hwSlots = @(foreach ($pair in @(@('d9', 2), @('xfer', 3), @('work', 3), @('stage', 3), @('suffix', 3))) { for ($n = 0; $n -lt $pair[1]; $n++) { "$($pair[0])-$n" } })
    $hwRequestJobs = @(foreach ($slot in $hwSlots) { "$provider/Microsoft.App/jobs/vha-s8-$runId-drv-$slot" })
    $e3Planned = Get-VLiteS8RunLedgerOrder $e3Two.plan
    Assert ((@($e3Two.ledger | ForEach-Object { $_.resourceId }) -join "`n") -ceq (@($e3Planned | ForEach-Object { $_.id }) -join "`n") -and
        (@($e3Two.ledger | Select-Object -Last 21 | ForEach-Object { $_.resourceId }) -join ',') -ceq (@($e3Apps) + @($hwRequestJobs) -join ',') -and
        $e3Two.ledger.Count -eq 42) 'Phase 2 ledgered another order than the planned one (import, D2 creates, drv, w0, gw, the seed, binding, control and report step jobs, then the 14 request steps'' jobs: 42 operations)'
    Assert (@($e3Two.ledger | Where-Object { $_.resourceId -cnotin $e3StepJobs -and $_.result -cne 'Confirmed' }).Count -eq 0 -and
        @($e3Two.ledger | Where-Object { $_.resourceId -cin $e3StepJobs -and ($_.result -cne 'Absent' -or $_.cleanupState -cne 'Confirmed' -or $_.executionStatus -cne 'Succeeded') }).Count -eq 0 -and
        (@($e3Two.secrets.apps.Keys) -join ',') -ceq 'drv,w0,gw') "Phase 2 left an operation unconfirmed, a step job not deleted after its Succeeded execution, or injected other roles' secrets: $(ConvertTo-VLiteS8Canonical $e3Two.secrets)"
    # Section 8 (F2d ruling 3): drv's job was created first, then its own template ran once as the capacity probe, with
    # no body, its Dispatched start flushed before the POST, before w0's create; it stays for cleanup. Its one line was
    # read from its execution once it Succeeded, and w0's capacity file was generated from it before w0's PUT.
    $hwArmLines = @($e3Arm.Requests | ForEach-Object { "$($_.method) $($_.path)" })
    $hwProbeStart = @(for ($i = 0; $i -lt $hwArmLines.Count; $i++) { if ($hwArmLines[$i] -ceq "POST $jobId/start?api-version=2024-03-01") { $i } })
    $hwDrvPut = @(for ($i = 0; $i -lt $hwArmLines.Count; $i++) { if ($hwArmLines[$i] -ceq "PUT $jobId`?api-version=2024-03-01") { $i } })
    $hwW0Put = @(for ($i = 0; $i -lt $hwArmLines.Count; $i++) { if ($hwArmLines[$i] -ceq "PUT $($appId.w0)?api-version=2024-03-01") { $i } })
    $hwProbe = $e3Two.writerImageProbe
    $hwProbeEnded = @(for ($i = 0; $i -lt $hwArmLines.Count; $i++) { if ($hwArmLines[$i] -ceq "GET $jobId/executions/$($hwProbe.execution)?api-version=2024-03-01") { $i } })[-1]
    Assert ($hwProbeStart.Count -eq 1 -and $hwDrvPut.Count -eq 1 -and $hwW0Put.Count -eq 1 -and $hwDrvPut[0] -lt $hwProbeStart[0] -and $hwProbeStart[0] -lt $hwW0Put[0] -and
        [string]::IsNullOrEmpty([string]$e3Arm.Requests[$hwProbeStart[0]].body) -and
        @($e3Arm.Requests | Select-Object -First $hwProbeStart[0] | Where-Object { $_.method -ceq 'PUT' -and $_.path -clike '*/Microsoft.App/containerApps/*' }).Count -eq 0) 'Section 8: drv''s job was not created first and started once, with no body, before any app'
    Assert ((@($hwProbe.Keys) -join ',') -ceq 'job,operationId,execution,status,read,line' -and $hwProbe.job -ceq $jobId -and $hwProbe.operationId -ceq 'create-job-drv' -and
        $hwProbe.execution -ceq "vha-s8-$runId-drv-0000001" -and $hwProbe.status -ceq 'Succeeded' -and $hwProbe.line -ceq $hwMeasurement -and
        (Get-VLiteS8SortedKeys $hwProbe.read) -ceq 'attempts,delaySeconds,querySha256,responseSha256,status' -and $hwProbe.read.status -ceq 'Found' -and $hwProbe.read.attempts -eq 1 -and
        $hwProbe.read.querySha256 -ceq (Get-VLiteS8Sha256 $utf8.GetBytes((Get-VLiteS8LogLineQuery "vha-s8-$runId-drv" $hwProbe.execution))) -and
        $hwProbe.read.responseSha256 -cmatch '\A[0-9a-f]{64}\z' -and $hwProbe.read.delaySeconds -eq 60) "Section 8: the probe's record is not its job, operation, one execution, Succeeded and its one line: $(ConvertTo-VLiteS8Canonical $hwProbe)"
    Assert ($e3World.State.LogUrls.Count -ge 2 -and $e3World.State.LogAt[1] -gt $hwProbeEnded -and $e3World.State.LogAt[1] -le $hwW0Put[0] -and
        $e3World.State.LogUrls[1].Contains('JobName%20%3D%3D%20%27vha-s8-' + $runId + '-drv%27') -and
        $e3World.State.LogUrls[1].Contains("$($hwProbe.execution)-%27")) 'Section 8: the probe''s line was not read once, after its execution ended and before w0''s create, from its execution'
    $hwDrvHistory = @([IO.File]::ReadAllLines($e3LedgerTwo) | ForEach-Object { ConvertFrom-VLiteS8Json $_ } | Where-Object { $_.resourceId -ceq $jobId } |
        ForEach-Object { "$($_.result)|$($_.executionStatus)|$($null -ne $_.executionName)" })
    Assert (($hwDrvHistory -join ',') -ceq 'Planned||False,Dispatched||False,Dispatched||False,Dispatched||False,Confirmed||False,Confirmed||False,Confirmed|Dispatched|False,Confirmed|Running|True,Confirmed|Succeeded|True') "Section 8: drv's ledger does not hold its create, then its flushed Dispatched start, its execution and its Succeeded end: $($hwDrvHistory -join ',')"
    # $Result.writerImageCapacity, the interface the foundation slice consumes: the file's platform, the three objects'
    # exact bytes, and (after the publish) their ArtifactRefs. The file is the one s8-capacity.ps1 generates from the
    # approved record and the probe's line, and w0's PUT carried exactly its text as writer-image-capacity-g1.
    $hwCapacity = $e3Two.writerImageCapacity
    $hwPlatform = Get-VLiteS8CapacityPlatform 'linux/amd64'
    $hwExpectedFile = ConvertTo-VLiteS8CapacityFile (Read-VLiteS8CapacityRecord $utf8.GetBytes($capacityRecordText) $manifest.configurations.capacity.sha256) `
        (Read-VLiteS8Measurement $hwMeasurement ('b7' * 32) $hwPlatform) $hwPlatform
    Assert ((@($hwCapacity.Keys) -join ',') -ceq 'platform,fileBytes,measurementBytes,recordBytes,file,measurement,approved_record' -and
        (@($hwCapacity.platform.Keys) -join ',') -ceq 'os,architecture,filesystem,binary_sha256' -and
        (@($hwCapacity.platform.Values) -join ',') -ceq ('linux,x86_64,ext4,' + ('b7' * 32)) -and
        $hwCapacity.fileBytes -is [byte[]] -and $hwCapacity.measurementBytes -is [byte[]] -and $hwCapacity.recordBytes -is [byte[]] -and
        [Convert]::ToBase64String($hwCapacity.fileBytes) -ceq [Convert]::ToBase64String($hwExpectedFile.Bytes) -and
        [Convert]::ToBase64String($hwCapacity.measurementBytes) -ceq [Convert]::ToBase64String($utf8.GetBytes($hwMeasurement)) -and
        [Convert]::ToBase64String($hwCapacity.recordBytes) -ceq [Convert]::ToBase64String($utf8.GetBytes($capacityRecordText))) "Section 8: writerImageCapacity is not the file's platform and the three objects' exact bytes: $(@($hwCapacity.Keys) -join ',')"
    $hwW0Body = ConvertFrom-VLiteS8Json $e3Arm.Requests[$hwW0Put[0]].body
    $hwW0Capacity = @($hwW0Body.properties.configuration.secrets | Where-Object { $_.name -ceq 'writer-image-capacity-g1' })
    Assert ($hwW0Capacity.Count -eq 1 -and $hwW0Capacity[0].value -ceq $utf8.GetString($hwExpectedFile.Bytes) -and
        (@($hwW0Body.properties.template.containers[0].args) -join ' ').Contains('--writer-image-capacity-file /run/vlite/writer-image-capacity.json') -and
        @($hwW0Body.properties.template.volumes[0].secrets | Where-Object { $_.secretRef -ceq 'writer-image-capacity-g1' -and $_.path -ceq 'writer-image-capacity.json' }).Count -eq 1) 'Section 8: w0''s PUT did not carry the generated file as writer-image-capacity-g1 at the path its args name'
    # Section 8, generation (New-VLiteS8WriterImageCapacity), before w0 exists: the probe's line is read against phase
    # 1's binary and platform (Q1), and the approved record must fit BOTH the writers' volume at w0's vCPUs and every w0
    # row's budget before the file is generated: neither check is skipped (S2's ACA measurement: statvfs at /data is
    # the node's disk, so the restore peak is bounded by the allotment only through the budget). An overlay filesystem
    # is not refused here (the checkpoint refuses it), and the node's volume numbers are used once, never pinned: another
    # node's line gives the same file but for its measurement_sha256.
    $hwGenPlan = @{ bodies = @{ w0 = @{ properties = @{ template = @{ containers = @(@{ resources = @{ cpu = 0.5 } }) } } } } }
    $hwQuarterPlan = @{ bodies = @{ w0 = @{ properties = @{ template = @{ containers = @(@{ resources = @{ cpu = 0.25 } }) } } } } }
    $hwGen = { param([string]$Line, [scriptblock]$Rows, $Plan) New-VLiteS8WriterImageCapacity $e3Manifest $scratch $Plan $Line $Rows }
    $hwGenBase = & $hwGen $hwMeasurement $hwCapacityRows $hwGenPlan
    Assert ([Convert]::ToBase64String($hwGenBase.fileBytes) -ceq [Convert]::ToBase64String($hwExpectedFile.Bytes) -and $null -eq $hwGenBase.file -and
        $null -eq $hwGenBase.measurement -and $null -eq $hwGenBase.approved_record) 'Section 8: generation is not the expected file, with no references before the publish'
    $hwOverRows = { @([ordered]@{ id = 'S8-03'; apps = @('w0', 'drv'); retainedSpools = 12; snapshots = 2; checkpoints = 4; failedAppends = 0 }) }
    $hwSmallVolume = $hwMeasurement.Replace('"available_bytes":17179869184', '"available_bytes":1207959551')
    $hwFixtureRecord = Read-VLiteS8CapacityRecord $utf8.GetBytes($capacityRecordText) $manifest.configurations.capacity.sha256
    Assert (@(Assert-VLiteS8CapacityVolume $hwFixtureRecord (Read-VLiteS8Measurement $hwMeasurement ('b7' * 32) $hwPlatform) '0.5').Count -eq 0 -and
        $null -ne (Measure-VLiteS8CapacityBudget $hwFixtureRecord @(& $hwCapacityRows)).BindingRow) 'The fixture record does not fit the probe''s volume and the writer row, so the cases below decide nothing'
    foreach ($case in @(
        @('another binary (Q1)', $hwMeasurement.Replace('b7b7', 'b8b7'), $hwCapacityRows, $hwGenPlan, 's8_capacity_refused: measurement binary binding'),
        @('another architecture (Q1)', $hwMeasurement.Replace('"x86_64"', '"aarch64"'), $hwCapacityRows, $hwGenPlan, 's8_capacity_refused: measurement platform binding'),
        @('another os (Q1)', $hwMeasurement.Replace('"os":"linux"', '"os":"windows"'), $hwCapacityRows, $hwGenPlan, 's8_capacity_refused: measurement platform binding'),
        @('a second line', "$hwMeasurement`n$hwMeasurement", $hwCapacityRows, $hwGenPlan, 's8_capacity_refused: measurement line count'),
        @('a volume one byte short of the budget and reserve, every row fitting its budget', $hwSmallVolume, $hwCapacityRows, $hwGenPlan, 's8_capacity_refused: budget volume fit'),
        @('one inode short of the restore peak', $hwMeasurement.Replace('"available_inodes":1200000', '"available_inodes":63'), $hwCapacityRows, $hwGenPlan, 's8_capacity_refused: restore inode fit'),
        @('w0 at 0.25 vCPU, a 1 GiB allotment', $hwMeasurement, $hwCapacityRows, $hwQuarterPlan, 's8_capacity_refused: budget volume fit'),
        @('a w0 row over its budget, the volume fitting', $hwMeasurement, $hwOverRows, $hwGenPlan, 's8_capacity_refused: writer row budget'),
        @('a row that uses the deferred w1', $hwMeasurement, { @([ordered]@{ id = 'S8-03'; apps = @('w1'); retainedSpools = 1; snapshots = 2; checkpoints = 4; failedAppends = 0 }) }, $hwGenPlan, 's8_capacity_refused: writer row w1 deferred'),
        @('no writer rows', $hwMeasurement, { @() }, $hwGenPlan, $script:VLiteS8CapacityNoWriterRow),
        @('rows without w0', $hwMeasurement, { @([ordered]@{ id = 'S8-01'; apps = @('gw', 'drv') }) }, $hwGenPlan, $script:VLiteS8CapacityNoWriterRow)
    )) {
        $hwCase = $case
        Refuses { & $hwGen $hwCase[1] $hwCase[2] $hwCase[3] } ('(?-i)\A' + [regex]::Escape($hwCase[4]) + '\z')
    }
    Assert ($script:VLiteS8CapacityNoWriterRow -ceq 'no live or refusal row that runs w0 is budgeted, so the capacity record bounds no writer (section 8); phase 2 stops before any writer exists') 'The no-writer-row refusal changed'
    $hwOverlay = & $hwGen $hwMeasurement.Replace('"filesystem":"ext4"', '"filesystem":"overlay"') $hwCapacityRows $hwGenPlan
    Assert ($hwOverlay.platform.filesystem -ceq 'overlay' -and $utf8.GetString($hwOverlay.fileBytes).Contains('"filesystem":"overlay"')) 'Section 8: generation refused an overlay filesystem, which the checkpoint refuses'
    $hwOtherNode = $hwMeasurement.Replace('"total_bytes":21474836480,"available_bytes":17179869184', '"total_bytes":128849018880,"available_bytes":2415919104').Replace(
        '"total_inodes":1310720,"available_inodes":1200000', '"total_inodes":7864320,"available_inodes":64')
    $hwOtherFile = & $hwGen $hwOtherNode $hwCapacityRows $hwGenPlan
    $hwOtherSha = Get-VLiteS8Sha256 $utf8.GetBytes($hwOtherNode)
    $hwBaseSha = Get-VLiteS8Sha256 $utf8.GetBytes($hwMeasurement)
    Assert ($hwOtherSha -cne $hwBaseSha -and $utf8.GetString($hwOtherFile.fileBytes).Replace($hwOtherSha, $hwBaseSha) -ceq $utf8.GetString($hwGenBase.fileBytes) -and
        [Convert]::ToBase64String($hwOtherFile.measurementBytes) -ceq [Convert]::ToBase64String($utf8.GetBytes($hwOtherNode))) 'Section 8: the node''s volume numbers reached the file beyond its measurement_sha256'
    # Get-VLiteS8CapacityRows takes the table as Get-VLiteS8Scenarios returns it, one array: the live and refusal rows
    # that run w0, each with its four terms in its capacity field; a blocked row or one without w0 is not budgeted, and
    # generation measures what it returns.
    $hwTable = { , @(
            [ordered]@{ id = 'S8-03'; disposition = 'live'; uses = @('w0', 'drv'); capacity = [ordered]@{ retainedSpools = 1; snapshots = 2; checkpoints = 4; failedAppends = 0 } },
            [ordered]@{ id = 'S8-01'; disposition = 'live'; uses = @('gw', 'drv'); capacity = $null },
            [ordered]@{ id = 'S8-05'; disposition = 'blocked'; uses = @('w0'); capacity = $null },
            [ordered]@{ id = 'S8-03-authority-missing'; disposition = 'refusal'; uses = @('w0'); capacity = [ordered]@{ retainedSpools = 0; snapshots = 0; checkpoints = 1; failedAppends = 1 } }) }
    $hwTableRows = Get-VLiteS8CapacityRows $hwTable
    Assert (@($hwTableRows).Count -eq 2 -and (@($hwTableRows | ForEach-Object { $_.id }) -join ',') -ceq 'S8-03,S8-03-authority-missing' -and
        (@($hwTableRows[0].Keys) -join ',') -ceq 'id,apps,retainedSpools,snapshots,checkpoints,failedAppends' -and (@($hwTableRows[0].apps) -join ',') -ceq 'w0,drv' -and
        "$($hwTableRows[1].retainedSpools),$($hwTableRows[1].snapshots),$($hwTableRows[1].checkpoints),$($hwTableRows[1].failedAppends)" -ceq '0,0,1,1') "Section 8: the writer rows are not the table's live and refusal rows that run w0, with their terms: $(ConvertTo-VLiteS8Canonical $hwTableRows)"
    $hwFromTable = & $hwGen $hwMeasurement { Get-VLiteS8CapacityRows $hwTable } $hwGenPlan
    Assert ([Convert]::ToBase64String($hwFromTable.fileBytes) -ceq [Convert]::ToBase64String($hwExpectedFile.Bytes)) 'Section 8: generation did not budget the rows Get-VLiteS8CapacityRows returns'
    foreach ($hwUndeclared in @(
            [ordered]@{ id = 'S8-04'; disposition = 'live'; uses = @('w0'); capacity = [ordered]@{ retainedSpools = 1; snapshots = 2; checkpoints = 4 } },
            [ordered]@{ id = 'S8-04'; disposition = 'live'; uses = @('w0'); capacity = $null },
            [ordered]@{ id = 'S8-04'; disposition = 'refusal'; uses = @('w0') })) {
        $hwRow = $hwUndeclared
        Refuses { Get-VLiteS8CapacityRows { , @($hwRow) }.GetNewClosure() } ('(?-i)\A' + [regex]::Escape($script:VLiteS8CapacityRowsUndeclared) + '\z')
    }
    # The capacity rows ruling (2026-12-05): the production table's seven w0 rows, the five serving rows charging one
    # attempt (S 1, 9 snapshots, 96 checkpoints) and the two S8-03 refusals nothing; the fixture record budgets them all,
    # S8-01 binding as the first of the equal maxima: U0 + E + 2L + H + J = 96 + 256 + 160 + 4 MiB + 250413056 bytes.
    $hwProductionRows = Get-VLiteS8CapacityRows
    Assert ((@($hwProductionRows | ForEach-Object { "$($_.id)=$($_.retainedSpools),$($_.snapshots),$($_.checkpoints),$($_.failedAppends)" }) -join ';') -ceq
        'S8-01=1,9,96,0;S8-02=1,9,96,0;S8-03=1,9,96,0;S8-03-authority-missing=0,0,0,0;S8-03-seed-claimed=0,0,0,0;S8-04=1,9,96,0;S8-14=1,9,96,0') "Section 8: the production writer rows are not the ruling's: $(ConvertTo-VLiteS8Canonical $hwProductionRows)"
    $hwProductionBudget = Measure-VLiteS8CapacityBudget $hwFixtureRecord $hwProductionRows
    Assert ($hwProductionBudget.BindingRow.id -ceq 'S8-01' -and [string]$hwProductionBudget.BindingRow.required_bytes -ceq '791478272' -and
        @($hwProductionBudget.Rows).Count -eq 7) "Section 8: the fixture record does not budget the production rows with S8-01 binding at 791478272 bytes: $(ConvertTo-VLiteS8Canonical $hwProductionBudget.BindingRow)"
    # Decision 41: phase 2 created every request step's job before the checkpoint, matched, and started none of them.
    Assert ((ConvertTo-VLiteS8Canonical @($e3Two.requestJobs | ForEach-Object { "$($_.step)-$($_.n) $($_.job)" })) -ceq
        (ConvertTo-VLiteS8Canonical @(for ($i = 0; $i -lt 14; $i++) { "$($hwSlots[$i]) $($hwRequestJobs[$i])" })) -and
        @($e3Two.ledger | Where-Object { $_.resourceId -cin $hwRequestJobs -and ($_.result -cne 'Confirmed' -or $_.cleanupState -cne 'NotStarted' -or
            $_.jobCreate.outcome -cne 'Succeeded' -or $_.jobCreate.matched -ne $true -or $null -ne $_.executionStatus -or $_.Contains('request') -or
            $null -ne $_.stepValues -or $_.operationId -cne "create-job-drv-$($_.resourceId.Substring($_.resourceId.LastIndexOf('-drv-') + 5))") }).Count -eq 0) "Phase 2 did not create the request steps' jobs once each, matched and unstarted: $(ConvertTo-VLiteS8Canonical $e3Two.requestJobs)"
    # h-wiring step 2: the LA preflight ran after the start check and the run-actor check, right before the quota
    # read and before any write: three exact GETs, then one pinned query of the input workspace.
    $hwRun = @($e3Arm.Requests | Select-Object -Skip $e3OneRequests.Count)
    $hwUsages = [array]::IndexOf([string[]]@($hwRun | ForEach-Object { $_.path }), "$environmentId/usages?api-version=2024-03-01")
    Assert ($hwUsages -ge 3 -and (@($hwRun[($hwUsages - 3)..($hwUsages - 1)] | ForEach-Object { "$($_.method) $($_.path)" }) -join "`n") -ceq
        (@($hwPreflightPaths | ForEach-Object { "GET $_" }) -join "`n") -and @($hwRun | Where-Object { $_.path -clike '*diagnosticSettings*' }).Count -eq 1 -and
        @($hwRun[0..($hwUsages - 1)] | Where-Object { $_.method -cne 'GET' }).Count -eq 0) 'The preflight is not three exact GETs right before the quota read, with nothing written before it'
    Assert ($e3World.State.LogUrls[0] -ceq $hwAccessUrl -and $e3World.State.LogAt[0] -eq $e3OneRequests.Count + $hwUsages) 'The preflight did not query the input workspace first, between its reads and the quota read'
    # D1: the phase-2 result records the buffered preflight by its requests, statuses, hashes and deciding fields only;
    # its bytes have no retention revision until the evidence container holds them.
    $hwRecord = $e3Two.preflight
    Assert ((Get-VLiteS8SortedKeys $hwRecord) -ceq 'queryAccess,reads' -and @($hwRecord.reads).Count -eq 3 -and
        (@($hwRecord.reads | ForEach-Object { "$($_.method) $($_.request) $($_.status)" }) -join "`n") -ceq (@($hwPreflightPaths | ForEach-Object { "GET $_ 200" }) -join "`n") -and
        @($hwRecord.reads | Where-Object { (Get-VLiteS8SortedKeys $_) -cne 'decidingFields,method,request,responseSha256,status' -or $_.responseSha256 -cnotmatch '\A[0-9a-f]{64}\z' }).Count -eq 0) "The preflight's record is not its three reads: $(ConvertTo-VLiteS8Canonical $hwRecord)"
    Assert ((ConvertTo-VLiteS8Canonical $hwRecord.reads[0].decidingFields) -ceq '{"destination":"azure-monitor","logAnalyticsConfiguration":null}' -and
        (ConvertTo-VLiteS8Canonical $hwRecord.reads[1].decidingFields) -ceq ('{"category":"ContainerAppConsoleLogs","enabled":true,"name":"vlite-ha-qual-env-20261128","settingCount":1,"workspaceId":"' + $originals[6].id + '"}') -and
        (ConvertTo-VLiteS8Canonical $hwRecord.reads[2].decidingFields) -ceq ('{"customerId":"' + $manifest.logWorkspaceCustomerId + '","id":"' + ($originals[6].id -replace '/resourceGroups/', '/resourcegroups/') + '"}')) "The preflight decided on other fields: $(ConvertTo-VLiteS8Canonical $hwRecord)"
    Assert ((ConvertTo-VLiteS8Canonical $hwRecord.queryAccess) -ceq ('{"attempts":1,"querySha256":"' + (Get-VLiteS8Sha256 $utf8.GetBytes('ContainerAppConsoleLogs | take 0')) +
        '","responseSha256":"' + (Get-VLiteS8Sha256 $hwSchema) + '","status":200}')) "The query's record is not its text's and its response's SHA-256s: $(ConvertTo-VLiteS8Canonical $hwRecord.queryAccess)"
    # h-wiring steps 4 to 6. D2: after the apps and before the seed, GETs of the evidence container's reserved name: the
    # 403 and the late body each polled again 15 s later, then the 404. Every evidence name is under the evidence prefix
    # (decision 41 ruling 1: drv's evidence-target.json names it, and cloud_backup.rs needs one).
    $hwUrl = "https://$hwAccount.blob.core.windows.net/s8-evidence/s8/"
    $hwEvidence = @($e3World.State.Evidence)
    $hwPaths = [string[]]@($e3Arm.Requests | ForEach-Object { $_.path })
    $hwSeedFirst = [array]::IndexOf($hwPaths, "$e3SeedJob`?api-version=2024-03-01")
    Assert ($hwSeedFirst -gt 0 -and $e3Arm.Requests[$hwSeedFirst - 1].path -clike "$($appId.gw)[?]*" -and
        (ConvertTo-VLiteS8Canonical $e3Two.evidenceReady) -ceq '{"answers":["403","none","404"],"polls":3,"waits":[15,15]}' -and
        ($hwEvidence[0..2] -join ',') -ceq ((@("GET $hwUrl$hwReadyName") * 3) -join ',')) "D2: the readiness probe is not three GETs of the reserved name, polled after a 403 and a late body: $(ConvertTo-VLiteS8Canonical $e3Two.evidenceReady)"
    # D1: then the preflight's five buffered objects, in order: each published, read back by the publisher, then read as
    # packet B reads it, its SHA-256 the one the result recorded at the preflight.
    $hwRefs = @($e3Two.preflightEvidence.reads) + @($e3Two.preflightEvidence.query, $e3Two.preflightEvidence.response)
    $hwHashes = @($hwRecord.reads | ForEach-Object { $_.responseSha256 }) + @($hwRecord.queryAccess.querySha256, $hwRecord.queryAccess.responseSha256)
    Assert ((Get-VLiteS8SortedKeys $e3Two.preflightEvidence) -ceq 'query,reads,response' -and $hwRefs.Count -eq 5 -and
        (@($hwRefs | ForEach-Object { $_.raw_sha256 }) -join ',') -ceq ($hwHashes -join ',') -and
        (@($hwRefs | ForEach-Object { $_.media_type }) -join ',') -ceq 'application/json,application/json,application/json,text/plain,application/json' -and
        @($hwRefs | Where-Object { $_.name -cne "objects/$($_.raw_sha256)" -or $_.retention_revision -cne $e3World.State.Blobs["$hwUrl$($_.name)"].ETag }).Count -eq 0) "D1: the preflight's references are not its five objects as the result recorded them: $(ConvertTo-VLiteS8Canonical $e3Two.preflightEvidence)"
    Assert ((Get-VLiteS8Sha256 $e3World.State.Blobs["$hwUrl$($hwRefs[3].name)"].Bytes) -ceq (Get-VLiteS8Sha256 $utf8.GetBytes('ContainerAppConsoleLogs | take 0')) -and
        (Get-VLiteS8Sha256 $e3World.State.Blobs["$hwUrl$($hwRefs[4].name)"].Bytes) -ceq (Get-VLiteS8Sha256 $hwSchema) -and
        ($hwEvidence[3..17] -join "`n") -ceq (@(foreach ($ref in $hwRefs) { "PUT $hwUrl$($ref.name)"; "GET $hwUrl$($ref.name)"; "GET $hwUrl$($ref.name)" }) -join "`n") -and
        @($e3World.State.EvidenceAt[0..17] | Where-Object { $_ -ne $hwSeedFirst }).Count -eq 0) 'D1: the buffered objects were not published, read back and read again, in order, between the apps and the seed'
    # Section 8: then the capacity record's three objects, the same way, before the seed: the approved record, the probe's
    # line and the capacity file, each application/json, named by its bytes' raw SHA-256, at its blob's ETag; they are
    # $Result.writerImageCapacity's ArtifactRefs, the D9 candidate's capacity references.
    $hwCapacityRefs = @($hwCapacity.approved_record, $hwCapacity.measurement, $hwCapacity.file)
    $hwCapacityBytes = @(, $hwCapacity.recordBytes) + @(, $hwCapacity.measurementBytes) + @(, $hwCapacity.fileBytes)
    for ($i = 0; $i -lt 3; $i++) {
        $hwRef = $hwCapacityRefs[$i]
        $hwBlob = $e3World.State.Blobs["$hwUrl$($hwRef.name)"]
        Assert ((Get-VLiteS8SortedKeys $hwRef) -ceq 'byte_length,media_type,name,raw_sha256,retention_revision' -and $hwRef.raw_sha256 -ceq (Get-VLiteS8Sha256 ([byte[]]$hwCapacityBytes[$i])) -and
            $hwRef.name -ceq "objects/$($hwRef.raw_sha256)" -and $hwRef.byte_length -eq ([byte[]]$hwCapacityBytes[$i]).Length -and $hwRef.media_type -ceq 'application/json' -and
            $null -ne $hwBlob -and [Convert]::ToBase64String($hwBlob.Bytes) -ceq [Convert]::ToBase64String([byte[]]$hwCapacityBytes[$i]) -and $hwBlob.ContentType -ceq 'application/json' -and
            $hwRef.retention_revision -ceq $hwBlob.ETag) "Section 8: capacity object $i is not retained create-only as its exact bytes"
    }
    Assert (($hwEvidence[18..26] -join "`n") -ceq (@(foreach ($ref in $hwCapacityRefs) { "PUT $hwUrl$($ref.name)"; "GET $hwUrl$($ref.name)"; "GET $hwUrl$($ref.name)" }) -join "`n") -and
        @($e3World.State.EvidenceAt[18..26] | Where-Object { $_ -ne $hwSeedFirst }).Count -eq 0 -and
        $hwCapacity.measurement.raw_sha256 -ceq (ConvertFrom-VLiteS8Json $utf8.GetString($hwCapacity.fileBytes)).measurement_sha256) 'Section 8: the capacity objects were not published, read back and read again, after the preflight''s and before the seed, or the file binds another line'
    # D2: drv's grants' floor, from the last drv grant's ledgered confirmation, slept before the seed job's first request.
    $hwParse = { param($Text) [DateTime]::ParseExact($Text, "yyyy-MM-dd'T'HH':'mm':'ss.fffffff'Z'", [Globalization.CultureInfo]::InvariantCulture,
            [Globalization.DateTimeStyles]::AssumeUniversal -bor [Globalization.DateTimeStyles]::AdjustToUniversal) }
    $hwDrvGrants = @($e3Two.plan.grants | Where-Object { $_.assigneeRole -ceq 'drv' } | ForEach-Object { $_.id })
    $hwDrvTimes = @($e3Two.ledger | Where-Object { $_.resourceId -cin $hwDrvGrants } |
        ForEach-Object { [DateTimeOffset]::Parse($_.endedAtUtc, [Globalization.CultureInfo]::InvariantCulture).UtcDateTime } | Sort-Object)
    $hwFloor = $e3Two.drvGrants
    Assert ((Get-VLiteS8SortedKeys $hwFloor) -ceq 'lastGrantConfirmedAtUtc,notBeforeUtc,startedAtUtc,waits' -and $hwDrvGrants.Count -eq 5 -and $hwDrvTimes.Count -eq 5 -and
        (& $hwParse $hwFloor.lastGrantConfirmedAtUtc) -eq $hwDrvTimes[-1] -and ((& $hwParse $hwFloor.notBeforeUtc) - $hwDrvTimes[-1]).TotalSeconds -eq 600 -and
        (& $hwParse $hwFloor.startedAtUtc) -ge (& $hwParse $hwFloor.notBeforeUtc) -and @($hwFloor.waits).Count -eq 1 -and $hwFloor.waits[0] -gt 0 -and $hwFloor.waits[0] -le 600) "D2: the seed did not wait for 600 s after drv's last grant: $(ConvertTo-VLiteS8Canonical $hwFloor)"
    Assert ((@($e3World.State.Sleeps) -join ',') -ceq "15,15,$($hwFloor.waits[0])" -and $e3World.State.SleepAt[2] -eq $hwSeedFirst) 'D2: the floor was not slept just before the seed job''s first request'
    # D3: the seed ran seed-publish with the run identity and its derived seed ID, ended Succeeded, and nothing read its
    # output: its result has none and no query named its job.
    $hwSeedValues = [ordered]@{ installation = $manifest.identity.installationId; scope = $manifest.identity.scopeId; seed = (Get-VLiteS8SeedId $runId); tenant = $hwTenant }
    $hwSeedPut = ConvertFrom-VLiteS8Json @($e3Arm.Requests | Where-Object { $_.method -ceq 'PUT' -and $_.path -clike "$e3SeedJob[?]*" })[0].body
    Assert ($e3Two.seed.status -ceq 'Succeeded' -and $e3Two.seed.job -ceq $e3SeedJob -and -not $e3Two.seed.Contains('output') -and
        (ConvertTo-VLiteS8Canonical $e3Two.seed.values) -ceq (ConvertTo-VLiteS8Canonical $hwSeedValues) -and
        (@($hwSeedPut.properties.template.containers[0].args) -join ' ') -ceq ("authority seed-publish --target-file /run/vlite/archive-target.json --installation-id $($hwSeedValues.installation) " +
            "--scope-id $($hwSeedValues.scope) --archive-policy-file /run/vlite/archive-policy.json --staging-dir /data --seed-id $($hwSeedValues.seed) --dimensions 8 " +
            "--tenant-id $hwTenant --approve-no-readers absent-v1")) "D3: the seed step did not run seed-publish with the run identity, or kept an output: $(ConvertTo-VLiteS8Canonical $e3Two.seed)"
    Assert (@($e3World.State.LogUrls | Where-Object { $_.Contains("vha-s8-$runId-drv-seed") }).Count -eq 0) 'D3: the seed step''s output was queried'
    # The binding ran campaign-binding over the gateway's control object, after the seed; its four lines were read after
    # its job's delete from that execution's replicas in the run's workspace, retained, and parsed as C4's product half.
    $hwControlObject = $e3Two.plan.documents['gateway-config'].json.control_state.object
    $hwBindingPut = ConvertFrom-VLiteS8Json @($e3Arm.Requests | Where-Object { $_.method -ceq 'PUT' -and $_.path -clike "$e3BindingJob[?]*" })[0].body
    $hwBindingDelete = @(for ($index = 0; $index -lt $e3Arm.Requests.Count; $index++) { if ($e3Arm.Requests[$index].method -ceq 'DELETE' -and $e3Arm.Requests[$index].path -clike "$e3BindingJob[?]*") { $index } })
    $hwBindingRead = Get-VLiteS8LogUrl $manifest.logWorkspaceCustomerId (Get-VLiteS8LogQuery "vha-s8-$runId-drv-binding" $e3Two.binding.execution $script:VLiteS8BindingMarkers) 'PT1H'
    $hwBindingRead = $hwBindingRead.Substring(0, $hwBindingRead.IndexOf('&timespan=') + 10)
    Assert ($e3Two.binding.status -ceq 'Succeeded' -and $hwBindingDelete.Count -eq 1 -and $hwBindingDelete[0] -gt $hwSeedFirst -and
        (ConvertTo-VLiteS8Canonical $e3Two.binding.values) -ceq (ConvertTo-VLiteS8Canonical ([ordered]@{ object = $hwControlObject; tenant = $hwTenant })) -and
        (@($hwBindingPut.properties.template.containers[0].args) -join ' ') -ceq ("tenant-deployment campaign-binding --tenant $hwTenant --authority-target-file /run/vlite/archive-target.json " +
            "--target-file /run/vlite/control-target.json --object $hwControlObject --admin-dir /admin")) "The binding step did not run campaign-binding over the gateway's control object: $(ConvertTo-VLiteS8Canonical $e3Two.binding.values)"
    Assert ($e3Two.binding.output.status -ceq 'Found' -and $e3Two.binding.output.attempts -eq 1 -and (@($e3Two.binding.output.lines.Keys) -join ',') -ceq ($script:VLiteS8BindingMarkers -join ',') -and
        (@($e3Two.binding.output.lines.Values) -join "`n") -ceq ($hwBindingLines -join "`n") -and $e3World.State.LogUrls.Count -eq 4 -and
        $e3World.State.LogUrls[2].StartsWith($hwBindingRead, [StringComparison]::Ordinal) -and $e3World.State.LogAt[2] -gt $hwBindingDelete[0]) 'The binding''s four lines were not read once, after its job''s delete, from its execution in the run''s workspace'
    $hwRetained = @($e3Two.binding.output.query, $e3Two.binding.output.response)
    Assert (($hwEvidence[27..30] -join "`n") -ceq (@(foreach ($ref in $hwRetained) { "PUT $hwUrl$($ref.name)"; "GET $hwUrl$($ref.name)" }) -join "`n") -and $hwEvidence.Count -eq 55 -and
        @($hwRetained | Where-Object { $_.retention_revision -cne $e3World.State.Blobs["$hwUrl$($_.name)"].ETag }).Count -eq 0 -and
        @($e3World.State.EvidenceAt[27..30] | Where-Object { $_ -le $hwBindingDelete[0] }).Count -eq 0) 'The binding read''s query and response were not retained create-only in the evidence container, after the read'
    Assert ($e3Two.product.scope.tenant_id -ceq $hwTenant -and $e3Two.product.scope.scope_id -ceq $manifest.identity.scopeId -and $e3Two.product.archive.account -ceq $hwAccount -and
        $utf8.GetString($e3Two.product.seed_authorization.bytes) -ceq '{"fixture":"no-readers-authorization"}' -and
        $utf8.GetString($e3Two.product.seed_receipt.bytes) -ceq '{"fixture":"seed-receipt"}') "The binding's lines were not parsed as C4's product half: $(ConvertTo-VLiteS8Canonical $e3Two.product.scope)"
    # N5 (rulings (a) to (c)): the control step ran control-state publish over the same control object, with drv's EmptyDir
    # as its admin directory and no --directory-file, after the binding's read and before any request step's job. Its
    # execution Succeeded, its job was deleted, and its output was never queried.
    $hwControlPut = @($e3Arm.Requests | Where-Object { $_.method -ceq 'PUT' -and $_.path -clike "$e3ControlJob[?]*" })
    $hwControlAt = @(for ($index = 0; $index -lt $e3Arm.Requests.Count; $index++) { if ($e3Arm.Requests[$index].path -clike "$e3ControlJob[?/]*") { $index } })
    $hwControlDelete = @($hwControlAt | Where-Object { $e3Arm.Requests[$_].method -ceq 'DELETE' })
    $hwRequestFirst = @(for ($index = 0; $index -lt $e3Arm.Requests.Count; $index++) { if ($e3Arm.Requests[$index].method -ceq 'PUT' -and $e3Arm.Requests[$index].path -clike "$($hwRequestJobs[0])[?]*") { $index } })
    Assert ($e3Two.control.status -ceq 'Succeeded' -and $e3Two.control.job -ceq $e3ControlJob -and -not $e3Two.control.Contains('output') -and
        (ConvertTo-VLiteS8Canonical $e3Two.control.values) -ceq (ConvertTo-VLiteS8Canonical ([ordered]@{ object = $hwControlObject })) -and $hwControlPut.Count -eq 1 -and
        (@((ConvertFrom-VLiteS8Json $hwControlPut[0].body).properties.template.containers[0].args) -join ' ') -ceq
            "control-state publish --target-file /run/vlite/control-target.json --object $hwControlObject --admin-dir /data" -and
        $hwControlDelete.Count -eq 1 -and $hwControlAt[0] -gt $hwBindingDelete[0] -and $e3World.State.LogAt[2] -le $hwControlAt[0] -and
        $hwRequestFirst.Count -eq 1 -and $hwRequestFirst[0] -gt $hwControlDelete[0] -and
        @($e3World.State.LogUrls | Where-Object { $_.Contains("vha-s8-$runId-drv-control") }).Count -eq 0) "N5: the control step did not run control-state publish over the control object from /data, between the binding's read and the request steps' jobs, or its output was read: $(ConvertTo-VLiteS8Canonical $e3Two.control)"
    # Batch 73 (S5's amendment A): the report step ran transfer-report over the binding's control object and tenant, with
    # binding's flags, after the control step's delete and before any request step's job. Its one marker line was read
    # once after its job's delete, from that execution in the run's workspace; the read's query and deciding response
    # were retained, then the line's exact bytes, create-only and text/plain, as transferReport: xfer's request source.
    $hwReportPut = @($e3Arm.Requests | Where-Object { $_.method -ceq 'PUT' -and $_.path -clike "$e3ReportJob[?]*" })
    $hwReportAt = @(for ($index = 0; $index -lt $e3Arm.Requests.Count; $index++) { if ($e3Arm.Requests[$index].path -clike "$e3ReportJob[?/]*") { $index } })
    $hwReportDelete = @($hwReportAt | Where-Object { $e3Arm.Requests[$_].method -ceq 'DELETE' })
    # Guarded, so that a phase 2 without the step fails these checks rather than throwing (the red run's evidence).
    $hwReportArgs = ''
    if ($hwReportPut.Count -eq 1) { $hwReportArgs = @((ConvertFrom-VLiteS8Json $hwReportPut[0].body).properties.template.containers[0].args) -join ' ' }
    $hwReportRead = $null
    if ($e3Two.report -is [Collections.IDictionary] -and $e3Two.report.execution -is [string]) {
        $hwReportRead = Get-VLiteS8LogUrl $manifest.logWorkspaceCustomerId (Get-VLiteS8LogQuery "vha-s8-$runId-drv-report" $e3Two.report.execution @('vlite.dd009-transfer-report/1')) 'PT1H'
        $hwReportRead = $hwReportRead.Substring(0, $hwReportRead.IndexOf('&timespan=') + 10)
    }
    Assert ($e3Two.report -is [Collections.IDictionary] -and $e3Two.report.status -ceq 'Succeeded' -and $e3Two.report.job -ceq $e3ReportJob -and $hwReportPut.Count -eq 1 -and
        (ConvertTo-VLiteS8Canonical $e3Two.report.values) -ceq (ConvertTo-VLiteS8Canonical ([ordered]@{ object = $hwControlObject; tenant = $hwTenant })) -and
        $hwReportArgs -ceq ("tenant-deployment transfer-report --tenant $hwTenant --authority-target-file /run/vlite/archive-target.json " +
            "--target-file /run/vlite/control-target.json --object $hwControlObject --admin-dir /admin") -and
        $hwReportDelete.Count -eq 1 -and $hwReportAt[0] -gt $hwControlDelete[0] -and $hwRequestFirst[0] -gt $hwReportDelete[0]) "The report step did not run transfer-report over the binding's control object and tenant, between the control step and the request steps' jobs: $(ConvertTo-VLiteS8Canonical $e3Two.report.values)"
    Assert ($null -ne $hwReportRead -and $e3Two.report.output.status -ceq 'Found' -and $e3Two.report.output.attempts -eq 1 -and
        (@($e3Two.report.output.lines.Keys) -join ',') -ceq 'vlite.dd009-transfer-report/1' -and
        $e3Two.report.output.lines['vlite.dd009-transfer-report/1'] -ceq $hwReportLine -and $e3World.State.LogUrls.Count -eq 4 -and
        $e3World.State.LogUrls[3].StartsWith($hwReportRead, [StringComparison]::Ordinal) -and $e3World.State.LogAt[3] -gt $hwReportDelete[0] -and
        $e3World.State.LogAt[3] -lt $hwRequestFirst[0]) 'The report''s line was not read once, after its job''s delete and before the request steps'' jobs, from its execution in the run''s workspace'
    $hwReportRetained = @($e3Two.report.output.query, $e3Two.report.output.response, $e3Two.transferReport)
    $hwReportBytes = $utf8.GetBytes($hwReportLine)
    $hwReportBlob = $e3World.State.Blobs["$hwUrl$($e3Two.transferReport.name)"]
    Assert (($hwEvidence[31..36] -join "`n") -ceq (@(foreach ($ref in $hwReportRetained) { "PUT $hwUrl$($ref.name)"; "GET $hwUrl$($ref.name)" }) -join "`n") -and
        @($hwReportRetained | Where-Object { $_.retention_revision -cne $e3World.State.Blobs["$hwUrl$($_.name)"].ETag }).Count -eq 0 -and
        @($e3World.State.EvidenceAt[31..36] | Where-Object { $_ -le $hwReportDelete[0] -or $_ -ge $hwRequestFirst[0] }).Count -eq 0) 'The report read''s query and response, then its line, were not retained create-only in the evidence container, after the read and before the request steps'' jobs'
    Assert ((Get-VLiteS8SortedKeys $e3Two.transferReport) -ceq 'byte_length,media_type,name,raw_sha256,retention_revision' -and
        $e3Two.transferReport.raw_sha256 -ceq (Get-VLiteS8Sha256 $hwReportBytes) -and $e3Two.transferReport.name -ceq "objects/$($e3Two.transferReport.raw_sha256)" -and
        $e3Two.transferReport.byte_length -eq $hwReportBytes.Length -and $e3Two.transferReport.media_type -ceq 'text/plain' -and $null -ne $hwReportBlob -and
        [Convert]::ToBase64String($hwReportBlob.Bytes) -ceq [Convert]::ToBase64String($hwReportBytes) -and $hwReportBlob.ContentType -ceq 'text/plain' -and
        $e3Two.transferReport.retention_revision -ceq $hwReportBlob.ETag) "transferReport is not the report line's exact bytes, retained create-only as text/plain: $(ConvertTo-VLiteS8Canonical $e3Two.transferReport)"
    # S2's seed window (S8-03): each step's result keeps its execution's startTime and endTime as its readback at its end
    # shows them, ARM's ISO strings on both editions.
    foreach ($hwStep in @($e3Two.seed, $e3Two.binding, $e3Two.control, $e3Two.report)) {
        Assert ($hwStep.startTime -is [string] -and $hwStep.startTime -ceq '2026-12-03T00:00:00Z' -and $hwStep.endTime -is [string] -and
            $hwStep.endTime -ceq '2026-12-03T00:05:00Z') "The $($hwStep.step) step's result does not keep its execution's window: $($hwStep.startTime) to $($hwStep.endTime)"
    }
    # Batch 73: the line is checked as this run's bootstrap transfer report before it is kept (S5's amendment A contract):
    # exactly its members at each level and a null code; the run's and the binding's tenant; profile disposable-v1; the
    # binding scope's and the run identity's installation and scope, and the binding's lineage; the binding's authority
    # scope and the plan's archive target; lifecycle generation "1" with the tenant neither routed nor reserved; and an
    # acknowledgement at epoch "1" of the loss report's own ID and revision. Each mismatch names its member, never a value.
    # Text compares by ordinal, so a value that differs only in case refuses too.
    # A line that is not "<marker> <canonical JSON>" in printable ASCII within MAX_LINE refuses as the line.
    $hwMismatch = 'the report step''s transfer report does not match this run at {0} (S5 amendment A); phase 2 stops before the checkpoint'
    Assert ($script:VLiteS8ReportMismatch -ceq $hwMismatch) 'The report''s mismatch message changed'
    $hwReportCheck = { param([string]$Line, $Product = $e3Two.product, $Plan = $e3Two.plan, $Identity = $e3Manifest.identity)
        try { ConvertFrom-VLiteS8TransferReport $Line $Product $Plan $Identity } catch { $_.Exception.Message } }
    $hwAccepted = & $hwReportCheck $hwReportLine
    Assert ($hwAccepted -is [Collections.IDictionary] -and $null -eq $hwAccepted['code'] -and $hwAccepted['tenant_id'] -ceq $hwTenant -and
        $hwAccepted['acknowledgement']['report_id'] -ceq $hwReportId -and $null -eq $hwAccepted['report']['writer_id_prefix']) "The run's own transfer report was refused: $hwAccepted"
    foreach ($case in @(
        @('members', { param($v) $v.text = 'next step' }), @('members', { param($v) $v.Remove('code') }), @('members', { param($v) $v.Remove('report') }),
        @('code', { param($v) $v.code = 'transfer_refused' }), @('code', { param($v) $v.code = $false }),
        @('tenant_id', { param($v) $v.tenant_id = 'cd' * 16 }), @('profile', { param($v) $v.profile = 'legacy' }),
        @('profile', { param($v) $v.profile = 'Disposable-v1' }),
        @('target', { param($v) $v.target.route = 'r' }), @('target', { param($v) $v.target.Remove('lineage') }), @('target', { param($v) $v.target = 'target' }),
        @('target.installation_id', { param($v) $v.target.installation_id = 'fedcba9876543210' }),
        @('target.scope_id', { param($v) $v.target.scope_id = 'other-scope' }), @('target.lineage', { param($v) $v.target.lineage = 'ffffffffffffffff' }),
        @('target.authority_store_id', { param($v) $v.target.authority_store_id = "https://$hwAccount.blob.core.windows.net/s8-data" }),
        @('target.authority_store_id', { param($v) $v.target.authority_store_id = "https://$hwAccount.blob.core.windows.net/s8-authority/" }),
        @('target.authority_prefix', { param($v) $v.target.authority_prefix = 'tenants/synthetic-2/' }),
        @('target.lifecycle_generation', { param($v) $v.target.lifecycle_generation = '2' }),
        @('target.lifecycle_generation', { param($v) $v.target.lifecycle_generation = 1 }),
        @('target.lifecycle_generation', { param($v) $v.target.lifecycle_generation = '01' }),
        @('tenant', { param($v) $v.tenant.retired = $false }), @('tenant', { param($v) $v.tenant = $false }),
        @('tenant.routed', { param($v) $v.tenant.routed = $true }), @('tenant.reserved', { param($v) $v.tenant.reserved = $true }),
        @('tenant.reserved', { param($v) $v.tenant.reserved = 'false' }),
        @('acknowledgement', { param($v) $v.acknowledgement.Remove('expected_epoch') }), @('acknowledgement', { param($v) $v.acknowledgement.epoch = '1' }),
        @('report', { param($v) $v.report = @($hwReportId) }), @('report', { param($v) $v.report = $null }),
        @('acknowledgement.expected_epoch', { param($v) $v.acknowledgement.expected_epoch = '2' }),
        @('acknowledgement.expected_epoch', { param($v) $v.acknowledgement.expected_epoch = 1 }),
        @('acknowledgement.report_id', { param($v) $v.acknowledgement.report_id = '7e' * 32 }),
        @('acknowledgement.report_id', { param($v) $v.acknowledgement.report_id = ''; $v.report.report_id = '' }),
        @('acknowledgement.report_id', { param($v) $v.acknowledgement.report_id = 7 }),
        @('acknowledgement.report_id', { param($v) $v.acknowledgement.report_id = $hwReportId.ToUpperInvariant() }),
        @('acknowledgement.expected_revision', { param($v) $v.acknowledgement.expected_revision = '"0x8DD0000000000A02"' }))) {
        $hwGot = & $hwReportCheck (New-HwReportLine $case[1])
        Assert ($hwGot -is [string] -and $hwGot -ceq ($hwMismatch -f $case[0])) "A transfer report mismatched at $($case[0]) was not refused there: $hwGot"
    }
    # The binding's scope, the run identity and the plan's archive target each bind on their own.
    $hwArchiveTarget = $e3Two.plan.documents['archive-target'].json
    foreach ($case in @(
        @('tenant_id', 'scope', { param($s) $s.tenant_id = 'cd' * 16 }), @('tenant_id', 'identity', { param($s) $s.tenantId = 'cd' * 16 }),
        @('target.installation_id', 'scope', { param($s) $s.installation_id = 'fedcba9876543210' }),
        @('target.installation_id', 'identity', { param($s) $s.installationId = 'fedcba9876543210' }),
        @('target.scope_id', 'scope', { param($s) $s.scope_id = 'other-scope' }), @('target.scope_id', 'identity', { param($s) $s.scopeId = 'other-scope' }),
        @('target.lineage', 'scope', { param($s) $s.lineage = 'ffffffffffffffff' }),
        @('target.authority_store_id', 'scope', { param($s) $s.authority.container = 's8-data' }),
        @('target.authority_store_id', 'scope', { param($s) $s.authority.endpoint = 'https://other.blob.core.windows.net' }),
        @('target.authority_store_id', 'archive', { param($s) $s.coordination_container = 's8-control' }),
        @('target.authority_store_id', 'archive', { param($s) $s.account = 'vhas8other' }),
        @('target.authority_prefix', 'scope', { param($s) $s.authority.prefix = 'tenants/synthetic-2/' }),
        @('target.authority_prefix', 'archive', { param($s) $s.prefix = 'tenants/synthetic-2/' }))) {
        $hwProduct = $e3Two.product
        $hwPlan = $e3Two.plan
        $hwIdentity = $e3Manifest.identity
        switch -CaseSensitive ($case[1]) {
            'scope' { $hwProduct = @{ scope = (Copy-Doc $e3Two.product.scope) }; $null = & $case[2] $hwProduct.scope }
            'identity' { $hwIdentity = Copy-Doc $e3Manifest.identity; $null = & $case[2] $hwIdentity }
            'archive' { $hwPlan = @{ documents = @{ 'archive-target' = @{ json = (Copy-Doc $hwArchiveTarget) } } }; $null = & $case[2] $hwPlan.documents['archive-target'].json }
        }
        $hwGot = & $hwReportCheck $hwReportLine $hwProduct $hwPlan $hwIdentity
        Assert ($hwGot -is [string] -and $hwGot -ceq ($hwMismatch -f $case[0])) "A transfer report against another $($case[1]) was not refused at $($case[0]): $hwGot"
    }
    # The line itself: another marker or schema, non-canonical or duplicated JSON, a non-object, characters outside
    # printable ASCII (raw, escaped, or raw inside a string, which canonical JSON keeps raw, so only the ASCII check
    # refuses it), and one character past MAX_LINE refuse; MAX_LINE itself is admitted.
    $hwPadded = { param([int]$Length) New-HwReportLine { param($v) $v.report.padding = 'p' * $Length }.GetNewClosure() }
    $hwPadBase = (& $hwPadded 0).Length
    $hwLongest = & $hwPadded ($script:VLiteS8LogMaxLine - $hwPadBase)
    Assert ($hwLongest.Length -eq $script:VLiteS8LogMaxLine -and (& $hwReportCheck $hwLongest) -is [Collections.IDictionary]) "A transfer report of exactly MAX_LINE was refused: $(& $hwReportCheck $hwLongest)"
    $hwMarkerSchema = '"schema":"vlite.dd009-transfer-report/1"'
    foreach ($hwRaw in @(
        $hwReportLine.Replace('vlite.dd009-transfer-report/1 {', 'vlite.dd009-transfer-report/2 {'),
        $hwReportLine.Replace($hwMarkerSchema, '"schema":"vlite.dd009-transfer-report/2"'),
        $hwReportLine.Replace('vlite.dd009-transfer-report/1 {', 'vlite.dd009-transfer-report/1{'),
        $hwReportLine.Replace('"code":null', '"code": null'), ($hwReportLine + ' '),
        $hwReportLine.Replace('{"acknowledgement"', '{"code":null,"acknowledgement"'), $hwReportLine.Replace('"code":null', '"Code":null,"code":null'),
        ($hwReportLine + [char]0xe9), $hwReportLine.Replace('"phase":"serving"', '"phase":"serv\u00e9"'),
        $hwReportLine.Replace('"phase":"serving"', ('"phase":"serv' + [char]0xe9 + '"')),
        (& $hwPadded ($script:VLiteS8LogMaxLine - $hwPadBase + 1)),
        'vlite.dd009-transfer-report/1', 'vlite.dd009-transfer-report/1 [1]', ('vlite.dd009-transfer-report/1 ' + $hwMarkerSchema), '')) {
        $hwGot = & $hwReportCheck $hwRaw
        Assert ($hwGot -is [string] -and $hwGot -ceq ($hwMismatch -f 'line')) "A malformed transfer report line was not refused as the line: $hwGot"
    }
    # h-wiring step 7, the checkpoint. D6: phase 2's last ARM requests are one fresh exact GET of each identity, whose
    # bytes name the principal and client IDs its create ledgered; each is retained create-only right after its GET, as
    # that identity's incarnation.
    $hwCheckpoint = $e3Two.checkpoint
    $hwIdentityReads = @(foreach ($role in 'w0', 'gw', 'drv') { "GET $($identityId[$role])?api-version=2023-01-31" })
    Assert ((@($e3Arm.Requests | Select-Object -Last 3 | ForEach-Object { "$($_.method) $($_.path)" }) -join "`n") -ceq ($hwIdentityReads -join "`n")) 'D6: phase 2 did not end with one fresh exact GET of each identity'
    $hwRecords = @{}
    foreach ($entry in $e3Two.ledger) { $hwRecords[$entry.resourceId] = $entry }
    foreach ($role in 'w0', 'gw', 'drv') {
        $hwIncarnation = $hwCheckpoint.incarnations[$role]
        $hwDocument = ConvertFrom-VLiteS8Json $utf8.GetString($hwIncarnation.bytes)
        $hwBlob = $e3World.State.Blobs["$hwUrl$($hwIncarnation.ref.name)"]
        Assert ($hwDocument.id -ieq $identityId[$role] -and $hwDocument.properties.principalId -ceq $hwRecords[$identityId[$role]].principalId -and
            $hwDocument.properties.clientId -ceq $hwRecords[$identityId[$role]].clientId -and $hwIncarnation.ref.raw_sha256 -ceq (Get-VLiteS8Sha256 $hwIncarnation.bytes) -and
            $hwIncarnation.ref.media_type -ceq 'application/json' -and $null -ne $hwBlob -and [Convert]::ToBase64String($hwBlob.Bytes) -ceq [Convert]::ToBase64String($hwIncarnation.bytes) -and
            $hwIncarnation.ref.retention_revision -ceq $hwBlob.ETag) "D6: $role's incarnation is not its fresh readback naming its ledgered principal and client IDs, retained create-only"
    }
    # Then the seed's three objects exactly as campaign-binding printed them, the ledger's exact bytes through the
    # checkpoint with their line count, and both plans' canonical bytes (foundation ruling (ii)): phase 1's manifest,
    # which hashes to the receipt's phase1PlanSha256, and the s8-inputs, which hash to the plan's planSha256. A
    # rehearsal has no policy approval to retain.
    $hwLedgerAtStop = [IO.File]::ReadAllBytes($e3LedgerTwo)
    $hwPhaseOneBytes = $utf8.GetBytes((ConvertTo-VLiteS8Canonical $imageInputs))
    $hwPhaseTwoBytes = $utf8.GetBytes((ConvertTo-VLiteS8Canonical $e3Manifest))
    Assert ((Get-VLiteS8Sha256 $hwPhaseOneBytes) -ceq $phase1Plan.planSha256 -and (Get-VLiteS8Sha256 $hwPhaseOneBytes) -ceq $e3Two.plan.baseline.planSha256 -and
        (Get-VLiteS8Sha256 $hwPhaseTwoBytes) -ceq $e3Two.plan.planSha256) 'The two plans'' hashes are not their manifests'' canonical bytes'
    foreach ($object in @(@('seedAuthorization', $e3Two.product.seed_authorization.bytes, 'application/json'), @('seedIntent', $e3Two.product.seed_intent.bytes, 'application/json'),
        @('seedReceipt', $e3Two.product.seed_receipt.bytes, 'application/json'), @('ledger', $hwLedgerAtStop, 'application/x-ndjson'),
        @('phase1Plan', $hwPhaseOneBytes, 'application/json'), @('phase2Plan', $hwPhaseTwoBytes, 'application/json'))) {
        $hwRef = $hwCheckpoint[$object[0]]
        $hwBlob = $e3World.State.Blobs["$hwUrl$($hwRef.name)"]
        Assert ($null -ne $hwBlob -and [Convert]::ToBase64String($hwBlob.Bytes) -ceq [Convert]::ToBase64String([byte[]]$object[1]) -and
            $hwRef.raw_sha256 -ceq (Get-VLiteS8Sha256 ([byte[]]$object[1])) -and $hwRef.media_type -ceq $object[2] -and $hwBlob.ContentType -ceq $object[2] -and
            $hwRef.retention_revision -ceq $hwBlob.ETag) "The checkpoint did not retain $($object[0]) exactly, create-only"
    }
    Assert ((@($hwCheckpoint.Keys) -join ',') -ceq 'incarnations,seedAuthorization,seedIntent,seedReceipt,ledger,ledgerLines,phase1Plan,phase2Plan,policyApproval' -and
        $hwCheckpoint.ledgerLines -eq $utf8.GetString($hwLedgerAtStop).Split([char]10).Count - 1 -and $hwCheckpoint.ledgerLines -gt 0 -and
        $null -eq $hwCheckpoint.policyApproval -and $null -eq $e3Two.plan.producerPolicyApproval) 'The checkpoint''s record is not its incarnations, the seed''s objects, the ledger and both plans, with no policy approval in a rehearsal'
    # Foundation ruling (i): a rehearsal reads the platform too, from the admitted capacity file, before its stop.
    Assert ((ConvertTo-VLiteS8Canonical $e3Two.platform) -ceq '{"architecture":"x86_64","filesystem":"ext4","os":"linux"}' -and
        -not $e3Two.Contains('foundation')) 'The rehearsal did not take the platform from the capacity file, or went on to the foundation'
    $hwCheckpointRefs = @(foreach ($role in 'w0', 'gw', 'drv') { $hwCheckpoint.incarnations[$role].ref }) +
        @($hwCheckpoint.seedAuthorization, $hwCheckpoint.seedIntent, $hwCheckpoint.seedReceipt, $hwCheckpoint.ledger, $hwCheckpoint.phase1Plan, $hwCheckpoint.phase2Plan)
    $hwArmCount = $e3Arm.Requests.Count
    Assert (($hwEvidence[37..54] -join "`n") -ceq (@(foreach ($ref in $hwCheckpointRefs) { "PUT $hwUrl$($ref.name)"; "GET $hwUrl$($ref.name)" }) -join "`n") -and
        (@($e3World.State.EvidenceAt[37..54]) -join ',') -ceq ((@($hwArmCount - 2) * 2 + @($hwArmCount - 1) * 2 + @($hwArmCount) * 14) -join ',')) 'The checkpoint did not publish each incarnation right after its GET, then the seed''s objects, the ledger and both plans, in order'
    Assert ($script:LivePhaseTwoSenders -eq 0) 'Phase 2 built a live sender'
    # Decision 41 (W6): after the checkpoint, each drv step runs in its next pre-created job. Phase 2 stops at the
    # checkpoint, so the suite drives the request steps here as their caller (B-D9) will, over phase 2's plan, ledger,
    # transport and evidence container, with a synthetic campaign binding and the section 1.8 addendum draft's values.
    $hwRequestFrom = $e3Arm.Requests.Count
    $hwRequestEvidenceFrom = $e3World.State.Evidence.Count
    $hwPersist = New-VLiteS8LedgerWriter $e3LedgerTwo
    $hwFixed = New-VLiteS8EvidenceFixedPublisher (Get-VLiteS8EvidenceTarget $e3Two.plan) $e3Two.plan.requestSteps (& $e3Seams.Senders).Evidence $e3Seams.Sleep
    $hwBinding = [ordered]@{ campaign = 'fixture campaign binding'; run_id = $runId; tenant_id = $hwTenant }
    $hwDigest = Get-VLiteS8C4Tagged 'vlite.s8-c4-binding/1' (Get-VLiteS8C4CanonicalBytes $hwBinding)
    function New-HwRef([string]$Pair, [long]$Length) {
        [ordered]@{ byte_length = $Length; media_type = 'application/json'; name = 'objects/' + ($Pair * 32); raw_sha256 = ($Pair * 32); retention_revision = '0x8DD0000000000001' }
    }
    $hwOperation = 'fedcba9876543210fedcba9876543210'
    $hwValues = @{
        d9 = [ordered]@{ c4_packet = (New-HwRef 'c4' 2048); candidate = (New-HwRef 'ca' 16384)
            expected_candidate_digest = [ordered]@{ algorithm = 'sha256'; domain = 'vlite.dd009-d9-candidate/1'; value = ('cd' * 32) }; idempotency_key = ('1d' * 32) }
        xfer = [ordered]@{ request = (New-HwRef '7e' 1024) }
        work = [ordered]@{ operation_id = $hwOperation }
        stage = [ordered]@{ operation_id = $hwOperation }
        suffix = [ordered]@{ operation_id = $hwOperation; suffix_attempt = 'worker-0123456789abcdef0123456789abcdef'; suffix_fence = 2
            campaign_binding = (New-HwRef 'bd' 4096); c4_foundation = (New-HwRef 'f0' 8192); c4_live = (New-HwRef '1e' 2048); successor_route = (New-HwRef '5e' 512) } }
    $hwReads = [Collections.Generic.List[string]]::new()
    $hwRead = { param($Result) $hwReads.Add("$($Result.step)-$($Result.n)"); 'output' }.GetNewClosure()
    function Get-HwJob([string]$Slot) { "$provider/Microsoft.App/jobs/vha-s8-$runId-drv-$Slot" }
    function Get-HwRecord([string]$Slot) { @($e3Two.ledger | Where-Object { $_.resourceId -ceq (Get-HwJob $Slot) })[-1] }
    function Get-HwPosts([string]$Slot) { @($e3Arm.Requests | Where-Object { $_.method -ceq 'POST' -and $_.path -clike "$(Get-HwJob $Slot)/start[?]*" }).Count }
    function Invoke-HwRequest([string]$Step, $Values = $hwValues[$Step], $Ledger = $e3Two.ledger) {
        Invoke-VLiteS8RequestStep $e3Two.plan $Ledger $Step $Values $hwBinding $hwFixed $e3Transport $hwPersist -ReadOutput $hwRead
    }
    # d9-0: the request, the envelope over the run, the tenant, the campaign binding's C4 digest, the step, n and its
    # values, is published create-only at its fixed locator and read back; its name, raw SHA-256 and ETag are ledgered,
    # then the start is flushed Dispatched, both before the one POST, which has no body; then the execution and the job
    # are checked and the output read once.
    $hwD9 = Invoke-HwRequest 'd9'
    $hwD9Url = $hwUrl + 'requests/v1/d9/0.json'
    $hwD9Blob = $e3World.State.Blobs[$hwD9Url]
    $hwD9Bytes = ConvertTo-VLiteS8DrvRequest (Get-VLiteS8PlanRequestStep $e3Two.plan 'd9') $runId $hwTenant $hwDigest 0 $hwValues.d9
    $hwD9Ref = [ordered]@{ etag = $hwD9Blob.ETag; name = 'requests/v1/d9/0.json'; rawSha256 = (Get-VLiteS8Sha256 $hwD9Bytes) }
    $hwD9Record = Get-HwRecord 'd9-0'
    Assert ($hwD9.step -ceq 'd9' -and $hwD9.n -eq 0 -and $hwD9.job -ceq (Get-HwJob 'd9-0') -and $hwD9.status -ceq 'Succeeded' -and $hwD9.output -ceq 'output' -and
        ($hwReads -join ',') -ceq 'd9-0' -and $null -ne $hwD9Blob -and [Convert]::ToBase64String($hwD9Blob.Bytes) -ceq [Convert]::ToBase64String($hwD9Bytes) -and
        $hwD9Blob.ContentType -ceq 'application/json' -and (ConvertTo-VLiteS8Canonical $hwD9Record.request) -ceq (ConvertTo-VLiteS8Canonical $hwD9Ref) -and
        (ConvertTo-VLiteS8Canonical $hwD9.request) -ceq (ConvertTo-VLiteS8Canonical $hwD9Ref) -and $hwD9Record.executionName -ceq $hwD9.execution -and
        $hwD9Record.executionStatus -ceq 'Succeeded' -and $hwD9Record.result -ceq 'Confirmed' -and $hwD9Record.cleanupState -ceq 'NotStarted') "W6: the d9 step did not publish its request at its fixed locator, ledger it and run once: $(ConvertTo-VLiteS8Canonical $hwD9Record)"
    $hwEnvelope = ConvertFrom-VLiteS8Json $utf8.GetString($hwD9Blob.Bytes)
    Assert ((Get-VLiteS8SortedKeys $hwEnvelope) -ceq 'binding_digest,n,run_id,schema,step,tenant_id,values' -and $hwEnvelope.schema -ceq 'vlite.s8-drv-request/1' -and
        $hwEnvelope.run_id -ceq $runId -and $hwEnvelope.tenant_id -ceq $hwTenant -and $hwEnvelope.step -ceq 'd9' -and $hwEnvelope.n -eq 0 -and
        (ConvertTo-VLiteS8Canonical $hwEnvelope.binding_digest) -ceq (ConvertTo-VLiteS8Canonical $hwDigest) -and
        (ConvertTo-VLiteS8Canonical $hwEnvelope.values) -ceq (ConvertTo-VLiteS8Canonical $hwValues.d9)) "W6: the d9 request is not its envelope: $($utf8.GetString($hwD9Blob.Bytes))"
    $hwD9Commands = Get-VLiteS8RequestStepCommands $e3Two.plan (Get-VLiteS8OwnedEntry $e3Two.plan (Get-HwJob 'd9-0'))
    $hwD9Planned = @($hwD9Commands | ForEach-Object {
        $filled = @{ method = $_.method; purpose = $_.purpose }
        if ($_.Contains('url')) { $filled.url = $_.url } else { $filled.path = $_.path.Replace('<execution>', $hwD9.execution) }
        $filled })
    $hwD9Requests = @($e3Arm.Requests | Select-Object -Skip $hwRequestFrom)
    $hwD9Evidence = @($e3World.State.Evidence | Select-Object -Skip $hwRequestEvidenceFrom)
    Assert (((ConvertTo-E3Lines $hwD9Requests) -join "`n") -ceq ((ConvertTo-E3Lines $hwD9Planned) -join "`n") -and $hwD9Requests[0].method -ceq 'POST' -and
        [string]::IsNullOrEmpty([string]$hwD9Requests[0].body) -and ($hwD9Evidence -join "`n") -ceq "PUT $hwD9Url`nGET $hwD9Url" -and
        ($hwD9Evidence -join "`n") -ceq (@($hwD9Planned | Where-Object { $_.Contains('url') } | ForEach-Object { "$($_.method) $($_.url)" }) -join "`n") -and
        @($e3World.State.EvidenceAt | Select-Object -Skip $hwRequestEvidenceFrom | Where-Object { $_ -ne $hwRequestFrom }).Count -eq 0) "W6: the d9 step's requests are not its planned commands, its request's create-only PUT and readback before its one start:`n$((ConvertTo-E3Lines $hwD9Requests) -join "`n")"
    # HW4-06: the ledger holds the request, then the Dispatched flush, both before the start's execution is named.
    $hwAppended = @([IO.File]::ReadAllLines($e3LedgerTwo) | Select-Object -Skip $hwCheckpoint.ledgerLines | ForEach-Object { ConvertFrom-VLiteS8Json $_ })
    Assert ((@($hwAppended | ForEach-Object { "$($_.resourceId -ceq (Get-HwJob 'd9-0'))|$($_.Contains('request'))|$($_.executionStatus)|$($null -ne $_.executionName)" }) -join ',') -ceq
        'True|True||False,True|True|Dispatched|False,True|True|Running|True,True|True|Succeeded|True') "HW4-06: the d9 step did not ledger its request, then its Dispatched start, before the POST: $(ConvertTo-VLiteS8Canonical $hwAppended)"
    # HW4-08: another object at the next request's locator stops the step before its start, and is never overwritten.
    $hwD91Url = $hwUrl + 'requests/v1/d9/1.json'
    $hwForeign = $utf8.GetBytes('{"n":1,"schema":"vlite.s8-drv-request/1","step":"d9"}')
    $e3World.State.Blobs[$hwD91Url] = @{ Bytes = [byte[]]$hwForeign.Clone(); ETag = '"0x8DD00000000F01"'; ContentType = 'application/json' }
    $hwArmAt = $e3Arm.Requests.Count
    $hwEvidenceAt = $e3World.State.Evidence.Count
    Refuses { Invoke-HwRequest 'd9' } '(?-i)\As8_evidence_refused: conflict\z'
    $hwD91 = Get-HwRecord 'd9-1'
    Assert ($e3Arm.Requests.Count -eq $hwArmAt -and (@($e3World.State.Evidence | Select-Object -Skip $hwEvidenceAt) -join "`n") -ceq "PUT $hwD91Url`nGET $hwD91Url" -and
        [Convert]::ToBase64String($e3World.State.Blobs[$hwD91Url].Bytes) -ceq [Convert]::ToBase64String($hwForeign) -and $e3World.State.Blobs[$hwD91Url].ETag -ceq '"0x8DD00000000F01"' -and
        -not $hwD91.Contains('request') -and $null -eq $hwD91.executionStatus -and ($hwReads -join ',') -ceq 'd9-0') 'HW4-08: another object at the d9 step''s next locator was overwritten, or the step started'
    # HW4-03: an Unknown start is never replayed. A retry takes the step's next n, exactly one POST each, and a step with no
    # n left stops the run before any request.
    $hwXfer0 = Get-HwJob 'xfer-0'
    $e3Arm.Faults.Add(@{ method = 'POST'; path = "$hwXfer0/start?*"; status = 500; body = '{"error":{"code":"InternalServerError"}}'; times = 1; apply = $true })
    Refuses { Invoke-HwRequest 'xfer' } ('(?-i)\Arequest step job vha-s8-' + $runId + '-drv-xfer-0''s start is Unknown \(StartJob failed: HTTP 500 InternalServerError\); it is never replayed, and a retry takes the step''s next n\z')
    $hwX0 = Get-HwRecord 'xfer-0'
    Assert ((Get-HwPosts 'xfer-0') -eq 1 -and $hwX0.Contains('request') -and $hwX0.request.name -ceq 'requests/v1/xfer/0.json' -and $hwX0.executionStatus -ceq 'Dispatched' -and
        $null -eq $hwX0.executionName) 'HW4-03: an Unknown start was not left Dispatched after its one POST'
    $hwXfer = Invoke-HwRequest 'xfer'
    Assert ($hwXfer.n -eq 1 -and $hwXfer.status -ceq 'Succeeded' -and (Get-HwPosts 'xfer-0') -eq 1 -and (Get-HwPosts 'xfer-1') -eq 1 -and
        (Get-HwRecord 'xfer-0').executionStatus -ceq 'Dispatched' -and $null -ne $e3World.State.Blobs[$hwUrl + 'requests/v1/xfer/1.json'] -and
        ($hwReads -join ',') -ceq 'd9-0,xfer-1') 'HW4-03: the retry did not take the step''s next n, or replayed the Unknown start'
    # The pools ruling: a step's pool is its planned uses plus one spare, so after the Unknown start took the spare,
    # ruling 3's second transfer still runs, at the step's last n.
    $hwXfer2 = Invoke-HwRequest 'xfer'
    Assert ($hwXfer2.n -eq 2 -and $hwXfer2.status -ceq 'Succeeded' -and (Get-HwPosts 'xfer-2') -eq 1 -and (Get-HwRecord 'xfer-0').executionStatus -ceq 'Dispatched' -and
        ($hwReads -join ',') -ceq 'd9-0,xfer-1,xfer-2') 'The pools ruling: ruling 3''s second transfer did not take the xfer step''s last n'
    $hwArmAt = $e3Arm.Requests.Count
    $hwEvidenceAt = $e3World.State.Evidence.Count
    Refuses { Invoke-HwRequest 'xfer' } '(?-i)\Arequest step ''xfer'' has no unstarted job left in its pool of 3; the run stops\z'
    Assert ($e3Arm.Requests.Count -eq $hwArmAt -and $e3World.State.Evidence.Count -eq $hwEvidenceAt) 'HW4-03: an exhausted pool sent a request'
    # HW4-04: after the start, the job's readback must still mount drv's four files at /run/vlite as admitted: a file
    # dropped from the secret volume, or the volume mounted elsewhere, stops the step before its output is read.
    foreach ($case in @(
        @('work-0', 'template\.volumes\[[0-9]+\]\.secrets', { param($Doc)
            $volume = @($Doc.properties.template.volumes | Where-Object { $_.storageType -ceq 'Secret' })[0]
            $saved = $volume.secrets
            $volume.secrets = @($saved | Where-Object { $_.path -cne 'evidence-target.json' })
            { $volume.secrets = $saved }.GetNewClosure() }),
        @('work-1', 'template\.containers\[0\]\.volumeMounts\[[0-9]+\]\.mountPath', { param($Doc)
            $mount = @($Doc.properties.template.containers[0].volumeMounts | Where-Object { $_.mountPath -ceq '/run/vlite' })[0]
            $mount.mountPath = '/run/vlite-other'
            { $mount.mountPath = '/run/vlite' }.GetNewClosure() }))) {
        $hwJob = Get-HwJob $case[0]
        $hwChange = $case[2]
        $hwUndo = @{}
        $e3Arm.Hooks.Add(@{ method = 'POST'; path = "$hwJob/start?*"; times = 1; after = $true; action = { param($A) $hwUndo.action = & $hwChange $A.Items[$hwJob].doc }.GetNewClosure() })
        Refuses { Invoke-HwRequest 'work' } ('(?-i)\Adriver step job vha-s8-' + $runId + '-drv-' + $case[0] + ': its readback after its start differs from the admitted body at ' + $case[1] +
            '; the run stops before its output is read, and the job is left for cleanup\z')
        & $hwUndo.action
        Assert ((Get-HwPosts $case[0]) -eq 1 -and (Get-HwRecord $case[0]).executionStatus -ceq 'Running' -and ($hwReads -join ',') -ceq 'd9-0,xfer-1,xfer-2') "HW4-04: $($case[0])'s changed mount did not stop the step before its output"
    }
    $hwWork = Invoke-HwRequest 'work'
    Assert ($hwWork.n -eq 2 -and $hwWork.status -ceq 'Succeeded' -and (Get-HwPosts 'work-2') -eq 1 -and ($hwReads -join ',') -ceq 'd9-0,xfer-1,xfer-2,work-2') 'The work step did not run in its last pre-created job'
    Refuses { Invoke-HwRequest 'work' } '(?-i)\Arequest step ''work'' has no unstarted job left in its pool of 3; the run stops\z'
    # A Failed execution is a result, not a stop: its output is read (a refusal row expects one).
    $e3Arm.Hooks.Add(@{ method = 'POST'; path = "$(Get-HwJob 'stage-0')/start?*"; times = 1; action = { param($A) $A.ExecutionOutcome = 'Failed' } })
    $hwStage = Invoke-HwRequest 'stage'
    $e3Arm.ExecutionOutcome = 'Succeeded'
    Assert ($hwStage.n -eq 0 -and $hwStage.status -ceq 'Failed' -and $hwStage.output -ceq 'output' -and (Get-HwRecord 'stage-0').executionStatus -ceq 'Failed' -and
        ($hwReads -join ',') -ceq 'd9-0,xfer-1,xfer-2,work-2,stage-0') 'A Failed request step was not a result whose output is read'
    # HW4-06: the transport starts a request step's job only once its request is ledgered at its own locator; a flushed
    # start without one, or naming another (step, n)'s locator, refuses before any request.
    $hwStage1 = Get-HwRecord 'stage-1'
    foreach ($request in @($null, [ordered]@{ etag = '"0x8DD0000000000001"'; name = 'requests/v1/stage/2.json'; rawSha256 = ('0' * 64) },
        [ordered]@{ etag = '"0x8DD0000000000001"'; name = 'requests/v1/work/1.json'; rawSha256 = ('0' * 64) })) {
        $hwGate = Copy-Doc $hwStage1
        $hwGate.executionStatus = 'Dispatched'
        if ($null -ne $request) { $hwGate.request = $request }
        $hwGateLedger = [Collections.Generic.List[object]]::new()
        foreach ($entry in $e3Two.ledger) { if ([object]::ReferenceEquals($entry, $hwStage1)) { $hwGateLedger.Add($hwGate) } else { $hwGateLedger.Add($entry) } }
        $hwArmAt = $e3Arm.Requests.Count
        Refuses { Invoke-VLiteS8Transport Transport $e3Transport @{ action = 'StartJob'; id = $hwStage1.resourceId; ledger = $hwGateLedger } $e3Two.plan $hwGate } `
            'a request step''s job starts only once its request is published at its fixed locator and ledgered \(W6\)'
        Assert ($e3Arm.Requests.Count -eq $hwArmAt -and (Get-HwPosts 'stage-1') -eq 0) 'HW4-06: a start without its ledgered request reached ARM'
    }
    # A step's values are its closed shape, refused before any write: a missing or extra value, or one of another type.
    $hwArmAt = $e3Arm.Requests.Count
    $hwEvidenceAt = $e3World.State.Evidence.Count
    foreach ($case in @(
        @({ param($v) $v.Remove('c4_live') }, 'the suffix request takes exactly the values \[c4_foundation, c4_live, campaign_binding, operation_id, successor_route, suffix_attempt, suffix_fence\]'),
        @({ param($v) $v.Remove('successor_route') }, 'the suffix request takes exactly the values'),
        @({ param($v) $v.successor_route_file = '/run/vlite/route.json' }, 'the suffix request takes exactly the values'),
        @({ param($v) $v.successor_route.byte_length = 16385 }, 'the suffix request''s value successor_route is not a valid route-artifact'),
        @({ param($v) $v.successor_route.byte_length = 0 }, 'the suffix request''s value successor_route is not a valid route-artifact'),
        @({ param($v) $v.successor_route.name = 'objects/' + ('5f' * 32) }, 'the suffix request''s value successor_route is not a valid route-artifact'),
        @({ param($v) $v.successor_route.media_type = 'text/plain' }, 'the suffix request''s value successor_route is not a valid route-artifact'),
        @({ param($v) $v.suffix_fence = 0 }, 'the suffix request''s value suffix_fence is not a valid fence'),
        @({ param($v) $v.suffix_fence = '2' }, 'the suffix request''s value suffix_fence is not a valid fence'),
        @({ param($v) $v.suffix_fence = 2.5 }, 'the suffix request''s value suffix_fence is not a valid fence'),
        @({ param($v) $v.suffix_fence = 9007199254740992 }, 'the suffix request''s value suffix_fence is not a valid fence'),
        @({ param($v) $v.operation_id = $hwOperation.ToUpperInvariant() }, 'the suffix request''s value operation_id is not a valid operation'),
        @({ param($v) $v.suffix_attempt = 'worker 1' }, 'the suffix request''s value suffix_attempt is not a valid attempt'),
        @({ param($v) $v.c4_live.name = 'objects/' + ('1f' * 32) }, 'the suffix request''s value c4_live is not a valid artifact'),
        @({ param($v) $v.c4_live.media_type = 'text/plain' }, 'the suffix request''s value c4_live is not a valid artifact'),
        @({ param($v) $v.c4_live.byte_length = 0 }, 'the suffix request''s value c4_live is not a valid artifact'),
        @({ param($v) $v.c4_live.byte_length = 1048577 }, 'the suffix request''s value c4_live is not a valid artifact'),
        @({ param($v) $v.c4_live.extra = 1 }, 'the suffix request''s value c4_live is not a valid artifact'))) {
        $hwChanged = Copy-Doc $hwValues.suffix
        $null = & $case[0] $hwChanged
        Refuses { Invoke-HwRequest 'suffix' $hwChanged } $case[1]
    }
    foreach ($case in @(@('d9', { param($v) $v.expected_candidate_digest.domain = 'vlite.dd009-d9-candidate/2' }, 'expected_candidate_digest is not a valid candidate-digest'),
        @('d9', { param($v) $v.idempotency_key = ('1d' * 31) }, 'idempotency_key is not a valid hex64'),
        @('stage', { param($v) $v.operation_id = 7 }, 'operation_id is not a valid operation'))) {
        $hwChanged = Copy-Doc $hwValues[$case[0]]
        $null = & $case[1] $hwChanged
        Refuses { Invoke-HwRequest $case[0] $hwChanged } $case[2]
    }
    Assert ($e3Arm.Requests.Count -eq $hwArmAt -and $e3World.State.Evidence.Count -eq $hwEvidenceAt -and $null -eq (Get-HwRecord 'suffix-0').executionStatus -and
        -not (Get-HwRecord 'suffix-0').Contains('request')) 'A refused value reached the evidence container or ARM, or used the step''s n'
    $hwSuffix = Invoke-HwRequest 'suffix'
    $hwSuffixBlob = $e3World.State.Blobs[$hwUrl + 'requests/v1/suffix/0.json']
    Assert ($hwSuffix.n -eq 0 -and $hwSuffix.status -ceq 'Succeeded' -and $null -ne $hwSuffixBlob -and [Convert]::ToBase64String($hwSuffixBlob.Bytes) -ceq
        [Convert]::ToBase64String((ConvertTo-VLiteS8DrvRequest (Get-VLiteS8PlanRequestStep $e3Two.plan 'suffix') $runId $hwTenant $hwDigest 0 $hwValues.suffix))) 'W6: the suffix step did not publish its seven values'
    # A request step runs only in a job created before the checkpoint.
    $hwPartial = [Collections.Generic.List[object]]::new()
    foreach ($entry in $e3Two.ledger) { if ($entry.resourceId -cne (Get-HwJob 'suffix-1')) { $hwPartial.Add($entry) } }
    Refuses { Invoke-HwRequest 'suffix' $hwValues.suffix $hwPartial } ('(?-i)\Avha-s8-' + $runId + '-drv-suffix-1 was never created: ' + [regex]::Escape($script:VLiteS8RequestJobsLate) + '\z')
    # HW4-02: nothing is created, updated or deleted after the checkpoint: the request steps only start and read their
    # pre-created jobs, and creating them again refuses once they are ledgered.
    $hwBlock = @($e3Arm.Requests | Select-Object -Skip $hwRequestFrom)
    Assert ($hwBlock.Count -gt 0 -and @($hwBlock | Where-Object { $_.method -cnotin @('GET', 'POST') -or ($_.method -ceq 'POST' -and $_.path -cnotlike '*/start[?]*') }).Count -eq 0) 'HW4-02: a request step created, updated or deleted after the checkpoint'
    Refuses { Invoke-VLiteS8RequestJobs $e3Two.plan $e3Two.ledger @{ runId = $runId; used = [Collections.Generic.List[string]]::new() } $e3Transport $hwPersist } `
        '(?-i)\Aa request step''s job is created once, never resumed or replayed\z'
    # The checkpoint admits the job set only over every pre-created job, ledgered as its confirmed, matched create and
    # never started (Assert-VLiteS8RequestJobsCreated): the ledger as the checkpoint read it passes, and one job missing,
    # unmatched, unconfirmed or started refuses, as does the ledger once the request steps have run.
    $hwAtCheckpoint = [Collections.Generic.List[object]]::new()
    foreach ($line in @([IO.File]::ReadAllLines($e3LedgerTwo) | Select-Object -First $hwCheckpoint.ledgerLines)) { $hwAtCheckpoint.Add((ConvertFrom-VLiteS8Json $line)) }
    $hwCreatedOk = $true
    try { Assert-VLiteS8RequestJobsCreated $e3Two.plan $hwAtCheckpoint } catch { $hwCreatedOk = $false }
    Assert $hwCreatedOk 'The checkpoint refused the pre-created jobs as phase 2 ledgered them'
    Refuses { Assert-VLiteS8RequestJobsCreated $e3Two.plan $e3Two.ledger } ('(?-i)\A' + [regex]::Escape($script:VLiteS8RequestJobsMissing) + '\z')
    foreach ($change in @($null, { param($r) $r.jobCreate.matched = $false }, { param($r) $r.result = 'Unknown' }, { param($r) $r.executionStatus = 'Dispatched' })) {
        $hwChecked = [Collections.Generic.List[object]]::new()
        foreach ($record in $hwAtCheckpoint) {
            if ($record.resourceId -cne (Get-HwJob 'suffix-2')) { $hwChecked.Add($record) }
            elseif ($null -ne $change) { $hwCopy = Copy-Doc $record; $null = & $change $hwCopy; $hwChecked.Add($hwCopy) }
        }
        Refuses { Assert-VLiteS8RequestJobsCreated $e3Two.plan $hwChecked } ('(?-i)\A' + [regex]::Escape($script:VLiteS8RequestJobsMissing) + '\z')
    }
    # HW4-01: a pre-created job's body takes no run-time value: its hash is its create's whatever the steps' values were,
    # its args are its step's fixed args (the verb, drv's files, the run's tenant and control object, then the request
    # flag and n), and a value offered to it refuses.
    $hwVerbs = @{ d9 = 'tenant-deployment d9-accept --request'; xfer = 'tenant-deployment transfer --request'; work = 'tenant-deployment work --request'
        stage = 'tenant-deployment transfer-stage --request'; suffix = 'tenant-deployment work --suffix-request' }
    foreach ($slot in $hwSlots) {
        $hwId = Get-HwJob $slot
        $hwStep = $slot.Substring(0, $slot.LastIndexOf('-'))
        $hwN = $slot.Substring($slot.LastIndexOf('-') + 1)
        $hwVerb = $hwVerbs[$hwStep].Split(' ')
        $hwPut = ConvertFrom-VLiteS8Json @($e3Arm.Requests | Where-Object { $_.method -ceq 'PUT' -and $_.path -clike "$hwId[?]*" })[0].body
        $hwArgs = @($hwVerb[0], $hwVerb[1], '--tenant', $hwTenant, '--target-file', '/run/vlite/control-target.json', '--object', $hwControlObject, '--admin-dir', '/admin',
            '--authority-target-file', '/run/vlite/archive-target.json', '--evidence-target-file', '/run/vlite/evidence-target.json', $hwVerb[2], $hwN)
        Assert ((Get-VLiteS8BodySha256 (Get-VLiteS8AppHashedBody $e3Two.plan (Get-VLiteS8OwnedEntry $e3Two.plan $hwId))) -ceq (Get-HwRecord $slot).desiredBodySha256 -and
            (@($hwPut.properties.template.containers[0].args) -join ' ') -ceq ($hwArgs -join ' ')) "HW4-01: $slot's job is not drv's admitted body with its step's fixed args only"
    }
    Refuses { Get-VLiteS8AppHashedBody $e3Two.plan (Get-VLiteS8OwnedEntry $e3Two.plan (Get-HwJob 'd9-0')) @{ operation = $hwOperation } } `
        '(?-i)\Aonly a driver step job takes run-time values; a request step''s job takes none \(decision 41\)\z'
    # HW4-10: the foundation's Expected workloads (Get-VLiteS8C4ExpectedWorkloads) are w0 and gw, then drv's job and every
    # pre-created job, each with its admitted template. C4's evaluation over the apps and jobs ARM holds after the
    # checkpoint finds none unadmitted and no template drift; with a pre-created job left out, it refuses that job.
    $hwWorkloads = Get-VLiteS8C4ExpectedWorkloads $e3Two.plan
    Assert ((ConvertTo-VLiteS8Canonical @($hwWorkloads.jobs)) -ceq (ConvertTo-VLiteS8Canonical (@($jobId) + $hwRequestJobs)) -and
        (ConvertTo-VLiteS8Canonical $hwWorkloads.apps) -ceq (ConvertTo-VLiteS8Canonical ([ordered]@{ w0 = $appId.w0; gw = $appId.gw })) -and
        (ConvertTo-VLiteS8Canonical @($hwWorkloads.templates.Keys)) -ceq (ConvertTo-VLiteS8Canonical (@($appId.w0, $appId.gw, $jobId) + $hwRequestJobs))) "HW4-10: the foundation's Expected workloads are not w0, gw, drv's job and the 14 pre-created jobs: $(ConvertTo-VLiteS8Canonical @($hwWorkloads.jobs))"
    $hwObserved = @{ scans = @(); data = @{ account = @(); containers = @(); eligibility = @(); 'local-users' = @()
            apps = @(foreach ($id in @($appId.w0, $appId.gw)) { Get-VLiteS8FakeArmDocument $e3Arm.Items[$id] $null })
            jobs = @(foreach ($id in @($jobId) + $hwRequestJobs) { Get-VLiteS8FakeArmDocument $e3Arm.Items[$id] $null }) } }
    foreach ($role in 'w0', 'gw', 'drv') {
        $hwObserved.data["principal-assignments:$(New-VLiteS8Guid "hw4-principal-$role")"] = @()
        $hwObserved.data["federation:$($identityId[$role].ToLowerInvariant())"] = @()
    }
    function Get-HwC4Findings($Jobs) {
        $principals = @{ run = @{ object_id = $runActor.objectId } }
        foreach ($role in 'w0', 'gw', 'drv') {
            $principals[$role] = @{ resource_id = $identityId[$role].ToLowerInvariant(); principal = @{ object_id = (New-VLiteS8Guid "hw4-principal-$role") } }
        }
        $expected = @{ resourceGroupId = $script:VLiteS8Root; runId = $runId; imageDigest = $e3One.reference.Substring($e3One.reference.IndexOf('@') + 1)
            identities = @{ w0 = $identityId.w0; gw = $identityId.gw; drv = $identityId.drv }; apps = $hwWorkloads.apps; jobs = @($Jobs)
            templates = $hwWorkloads.templates; grants = @(); originals = @($originals | ForEach-Object { $_.id }); containerIds = @()
            binding = @{ resource_group_id = $script:VLiteS8Root.ToLowerInvariant(); archive = @{ account = $hwAccount; container = 's8-data' }; principals = $principals } }
        return @((Test-VLiteS8C4 $hwObserved $expected @()).findings | Where-Object { $_.code -cin @('c4_unadmitted_workload', 'c4_template_drift', 'c4_identity_attachment') } |
            ForEach-Object { "$($_.code) $($_.subject)" })
    }
    $hwAdmitted = @(Get-HwC4Findings $hwWorkloads.jobs)
    $hwSuffixJobs = @($hwRequestJobs | Where-Object { $_ -clike '*-drv-suffix-*' })
    $hwOmitted = @(Get-HwC4Findings @($hwWorkloads.jobs | Where-Object { $_ -cnotin $hwSuffixJobs }))
    Assert ($hwAdmitted.Count -eq 0 -and $hwSuffixJobs.Count -eq 3 -and @($hwOmitted | Where-Object { $_ -clike 'c4_unadmitted_workload *' }).Count -eq 3 -and
        @(foreach ($id in $hwSuffixJobs) { $hwOmitted -ccontains "c4_unadmitted_workload $($id -replace '/resourceGroups/', '/resourcegroups/')" }) -notcontains $false) "HW4-10: C4 did not admit exactly the planned workloads: $($hwAdmitted -join '; ') / $($hwOmitted -join '; ')"
    $hwRequestTo = $e3Arm.Requests.Count
    Assert ((Read-VLiteS8Ledger $e3LedgerTwo $e3Two.plan).Count -eq $e3Two.ledger.Count) 'The ledger with the request steps does not read back'
    # The ledger keeps a request only for its request step's job at its own locator, well formed and set once, and a
    # start only with one.
    $hwLedgerText = [IO.File]::ReadAllLines($e3LedgerTwo)
    $hwParsed = @($hwLedgerText | ForEach-Object { ConvertFrom-VLiteS8Json $_ })
    $hwD9Lines = @(for ($i = 0; $i -lt $hwParsed.Count; $i++) { if ($hwParsed[$i].resourceId -ceq (Get-HwJob 'd9-0') -and $hwParsed[$i].Contains('request')) { $i } })
    $hwDrvLine = @(for ($i = 0; $i -lt $hwParsed.Count; $i++) { if ($hwParsed[$i].resourceId -ceq $jobId) { $i } })[-1]
    foreach ($case in @(
        @($hwD9Lines[0], { param($r) $r.request.name = 'requests/v1/d9/1.json' }, "records a request only for its request step's job, at its fixed locator"),
        @($hwDrvLine, { param($r) $r.request = [ordered]@{ etag = '"0x8DD0000000000001"'; name = 'requests/v1/d9/0.json'; rawSha256 = ('0' * 64) } }, "records a request only for its request step's job, at its fixed locator"),
        @($hwD9Lines[1], { param($r) $r.Remove('request') }, "records an execution without a driver step, a request step's request or drv's own capacity probe"),
        @($hwD9Lines[1], { param($r) $r.request.etag = '"0x8DD00000000F02"' }, "changes the operation's request"),
        @($hwD9Lines[0], { param($r) $r.request.rawSha256 = 'abc' }, 'request malformed'),
        @($hwD9Lines[0], { param($r) $r.request.name = 'requests/v1/d9/10.json' }, 'request malformed'))) {
        $hwTampered = [string[]]$hwLedgerText.Clone()
        $hwRecordCopy = ConvertFrom-VLiteS8Json $hwTampered[$case[0]]
        $null = & $case[1] $hwRecordCopy
        $hwTampered[$case[0]] = ConvertTo-VLiteS8Canonical $hwRecordCopy
        $hwTamperedPath = Join-Path $scratch ('hw4-ledger-' + [guid]::NewGuid().ToString('N') + '.jsonl')
        [IO.File]::WriteAllText($hwTamperedPath, (($hwTampered -join "`n") + "`n"), $utf8)
        Refuses { Read-VLiteS8Ledger $hwTamperedPath $e3Two.plan } ('(?-i)\Aledger line ' + ($case[0] + 1) + ' ' + [regex]::Escape($case[2]) + '\z')
    }
    # R2c: the safety probes, run as the rehearsal runs them (its seams over this run's transport, the ledger read back from
    # its file, an eligibility for the checkpoint stop after a clean C4, and a gate per target) on the run's resources,
    # choose Plan's targets and send exactly Plan's probe commands, in the run order (the grant last), less the operation
    # polls a 2xx would start. The fake honours both headers, so each PUT answers 412 and changes nothing, and their
    # requests are taken back out of the run's. The imported registry, which phase 1's process created, is recorded not
    # sent, with no request (R2b).
    $r2cFrom = $e3Arm.Requests.Count
    $r2cRecords = [Collections.Generic.List[object]]::new()
    $r2cGated = [Collections.Generic.List[string]]::new()
    $r2cLedger = Read-VLiteS8Ledger $e3LedgerTwo $e3Two.plan
    $r2cEligibility = New-VLiteS8ProbeEligibility -Plan $e3Two.plan -StopMessage $script:VLiteS8NoPolicyCheckpoint `
        -C4 ([ordered]@{ scans = 1; result = 'CANDIDATE'; codes = [string[]]@() })
    $r2cSeams = New-VLiteS8SafetyProbeSeams -Transport $e3Transport -Persist { param($Record) $r2cRecords.Add($Record) }.GetNewClosure() `
        -TargetGate { param($Target) $r2cGated.Add("$($Target.index) $($Target.type) $($Target.id)") }.GetNewClosure()
    $r2cProbed = Invoke-VLiteS8SafetyProbes -Plan $e3Two.plan -Ledger $r2cLedger -Seams $r2cSeams -Eligibility $r2cEligibility
    $r2cSent = @($e3Arm.Requests | Select-Object -Skip $r2cFrom)
    $e3Arm.Requests.RemoveRange($r2cFrom, $e3Arm.Requests.Count - $r2cFrom)
    $r2cLine = { param($Request) "$($Request.method) $($Request.path)" + $(if ($Request.method -ceq 'PUT') { ' ' + (ConvertTo-VLiteS8Canonical $Request.headers) } else { '' }) }
    $r2cSentLines = @($r2cSent | ForEach-Object { & $r2cLine $_ })
    $r2cListedLines = @($e3ProbeListed | Where-Object { $_.purpose -cne 'until-operation-terminal' } | ForEach-Object { & $r2cLine $_ })
    $r2cTargets = Get-VLiteS8SafetyProbeTargets $e3Two.plan $r2cLedger
    $r2cPlanned = Get-VLiteS8SafetyProbePlanTargets $e3Two.plan
    Assert ($r2cTargets.Count -eq 7 -and (@($r2cTargets | ForEach-Object { $_.id }) -join ',') -ceq
        (@($r2cPlanned | ForEach-Object { $_.id }) -join ',')) 'R2c: the run probes other targets than Plan lists'
    # The run order (the coordinator's ruling on call 4): the table's, with the grant last.
    $r2cRun = @($r2cTargets | Where-Object { $_.type -cne 'Microsoft.Authorization/roleAssignments' }) +
        @($r2cTargets | Where-Object { $_.type -ceq 'Microsoft.Authorization/roleAssignments' })
    Assert (($r2cGated -join '|') -ceq (@(for ($i = 0; $i -lt 7; $i++) { "$($i + 1) $($r2cRun[$i].type) $($r2cRun[$i].id)" }) -join '|') -and
        $r2cGated[6] -clike '7 Microsoft.Authorization/roleAssignments *') "R2c: the runner did not gate each target once, in the run order: $($r2cGated -join ' | ')"
    Assert ($r2cProbed.Count -eq 14 -and $r2cRecords.Count -eq 14 -and (@($r2cProbed | ForEach-Object { "$($_.kind):$($_.outcome)" }) -join ',') -ceq
        ((@('inconclusive') + @('honoured') * 5 + @('answer') | ForEach-Object { "IfNoneMatch:$_,IfMatch:$_" }) -join ',') -and
        @($r2cProbed | Select-Object -First 2 | Where-Object { $_.skipped -cne $script:VLiteS8SafetyProbeNoCreation }).Count -eq 0 -and
        @($r2cProbed | Select-Object -Skip 2 | Where-Object { $null -ne $_.skipped }).Count -eq 0) "R2c: the probes on the run's resources did not all answer as the fake does: $(@($r2cProbed | ForEach-Object { "$($_.type) $($_.kind):$($_.outcome)" }) -join ', ')"
    Assert (($r2cSentLines -join "`n") -ceq ($r2cListedLines -join "`n")) "R2c: the probes sent other requests than Plan listed:`n$($r2cSentLines -join "`n")"
    Assert ($null -eq (Get-VLiteS8ProbeEligibilityState $r2cEligibility)) 'R2c: the runner left its eligibility unspent'
    # -Mode Cleanup over phase 2's files (ruling 5), as the operator runs it: S3's core through the command line's
    # wrapper, with this run's ledger, baseline and evidence folder. The run actor's evidence grant read back, so cleanup
    # requires the exporter's export, from this same invocation. Export-E3Evidence writes the world's evidence container
    # as Export-VLiteS8Evidence does: each blob under blobs/<name>, then its canonical manifest; it returns the exporter's
    # result.
    function Export-E3Evidence($Target, [string]$OutputRoot) {
        $directory = [IO.Path]::Combine($OutputRoot, 's8-evidence-export')
        $null = [IO.Directory]::CreateDirectory($directory)
        $base = "https://$($Target['account']).blob.core.windows.net/$($Target['container'])/"
        $names = [string[]]@(foreach ($url in @($e3World.State.Blobs.Keys)) {
            if ($url.StartsWith($base + $Target['prefix'], [StringComparison]::Ordinal)) { $url.Substring($base.Length) }
        })
        [Array]::Sort($names, [StringComparer]::Ordinal)
        $classes = [ordered]@{ content = [long]0; fixed = [long]0; request = [long]0; other = [long]0 }
        $total = [long]0
        $blobs = @(foreach ($name in $names) {
            $blob = $e3World.State.Blobs[$base + $name]
            $path = [IO.Path]::Combine([IO.Path]::Combine($directory, 'blobs'), $name.Replace('/', [string][IO.Path]::DirectorySeparatorChar))
            $null = [IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($path))
            [IO.File]::WriteAllBytes($path, [byte[]]$blob.Bytes)
            $class = Get-VLiteS8ExportClass $name
            $classes[$class] = [long]$classes[$class] + 1
            $total += [long]$blob.Bytes.Length
            [ordered]@{ byte_length = [long]$blob.Bytes.Length; class = $class; content_type = [string]$blob.ContentType; etag = [string]$blob.ETag
                name = $name; sha256 = (Get-VLiteS8Sha256 ([byte[]]$blob.Bytes)) }
        })
        $manifestPath = [IO.Path]::Combine($directory, 'manifest.json')
        $bytes = $utf8.GetBytes((ConvertTo-VLiteS8Canonical ([ordered]@{ account = $Target['account']; blobs = $blobs; container = $Target['container']
            counts = [ordered]@{ blobs = $blobs.Count; bytes = $total; classes = $classes }; prefix = $Target['prefix']; schema = 'vlite.s8-evidence-export/1' })))
        [IO.File]::WriteAllBytes($manifestPath, $bytes)
        return [ordered]@{ manifestPath = $manifestPath; manifestSha256 = (Get-VLiteS8Sha256 $bytes); blobs = $blobs.Count; bytes = $total; classes = $classes }
    }
    function Get-E3ExportBlobPath($Export, [string]$Name) {
        return [IO.Path]::Combine([IO.Path]::Combine([IO.Path]::GetDirectoryName($Export.manifestPath), 'blobs'), $Name.Replace('/', [string][IO.Path]::DirectorySeparatorChar))
    }
    # Pre-go lane 2 (M3): an export that is missing, forged (a digest only), partial or substituted refuses before any
    # Azure call, so before any DELETE, and leaves the ledger as it was; so does the newest complete export the command
    # line falls back to when the exporter fails because the run actor's grant is gone, once it is a substituted one.
    # T2-1 (batch 73): the command line runs over the run's private folder only, and it falls back on that one exporter
    # failure alone (the list's 403, matched exactly): any other, the export cap's and a changed listing's included, or a
    # near miss, refuses with the run left up, even over a complete export the exporter wrote before it failed.
    $e3CleanupFiles = @{ LedgerPath = $e3LedgerTwo; BaselinePath = $e3Paths.BaselinePath }
    $e3CleanupFrom = $e3Arm.Requests.Count
    $e3LedgerBytes = [IO.File]::ReadAllBytes($e3LedgerTwo)
    $e3CleanupRun = (ConvertTo-VLiteS8Canonical ([ordered]@{ phase = 'run'; runId = $runId; planSha256 = $e3Two.plan.planSha256 }))
    $e3ScratchExports = @(Get-ChildItem -LiteralPath $scratch -Filter 'export-*' -Force).Count
    $refused = Invoke-VLiteS8Qualification Cleanup $e3Manifest $scratch $local $e3Transport @e3CleanupFiles -ProcessesStopped -HandlesClosed `
        -CleanupExporter { param($Target, [string]$OutputRoot) throw 'e3: the exporter ran outside the run folder' }
    Assert ($refused.status -ceq 'S8_REFUSED' -and (@($refused.reasons) -join '|') -ceq $script:VLiteS8CleanupFolderRefusal -and $refused.azureCalls -eq 0 -and
        $e3Arm.Requests.Count -eq $e3CleanupFrom -and (ConvertTo-VLiteS8Canonical $refused.cleanup) -ceq $e3CleanupRun -and
        @(Get-ChildItem -LiteralPath $scratch -Filter 'export-*' -Force).Count -eq $e3ScratchExports) "-Mode Cleanup took phase 2's manifest outside the run's private folder: $($refused.reasons -join '; ')"
    $e3CleanupFolder = Copy-RunFolderInputs $e3Manifest $scratch 'e3-cleanup-runs'
    $e3Unadmitted = '\A' + [regex]::Escape('s8_cleanup_refused: export (') + '(.+)' + [regex]::Escape('; cleanup did not start, and the run stays up)') + '\z'
    foreach ($case in @(
        @('the grant gone, with no complete export yet', { param($Target, [string]$OutputRoot) throw $script:VLiteS8CleanupGrantGone },
            ('\A' + [regex]::Escape("s8_cleanup_refused: export ($script:VLiteS8CleanupGrantGone; and the run folder holds no complete export)") + '\z')),
        @('a missing export', { param($Target, [string]$OutputRoot) $null },
            ('\A' + [regex]::Escape('s8_cleanup_refused: export (s8_rehearsal_refused: the export returned no manifest; cleanup did not start, and the run stays up)') + '\z')),
        @('a digest only', { param($Target, [string]$OutputRoot)
                [ordered]@{ manifestPath = [IO.Path]::Combine([IO.Path]::Combine($OutputRoot, 's8-evidence-export'), 'manifest.json'); manifestSha256 = ('a' * 64) } },
            ('\A' + [regex]::Escape('s8_cleanup_refused: export-result (not the exporter''s result: exactly manifestPath, manifestSha256, blobs, bytes and classes, and optionally folder)') + '\z')),
        @('a digest and counts with no export', { param($Target, [string]$OutputRoot)
                [ordered]@{ manifestPath = [IO.Path]::Combine([IO.Path]::Combine($OutputRoot, 's8-evidence-export'), 'manifest.json'); manifestSha256 = ('a' * 64)
                    blobs = 0; bytes = 0; classes = [ordered]@{ content = 0; fixed = 0; request = 0; other = 0 } } },
            ('\A' + [regex]::Escape('s8_cleanup_refused: export-manifest (no manifest.json: a partial export is never export evidence)') + '\z')),
        @('a partial export', { param($Target, [string]$OutputRoot)
                $export = Export-E3Evidence $Target $OutputRoot
                $first = @((ConvertFrom-VLiteS8Json ([IO.File]::ReadAllText($export.manifestPath)))['blobs'])[0]['name']
                [IO.File]::Delete((Get-E3ExportBlobPath $export $first))
                $export },
            '\As8_cleanup_refused: export-manifest \(blob s8/[^ ]+ is missing\)\z'),
        @('a substituted digest', { param($Target, [string]$OutputRoot)
                $export = Export-E3Evidence $Target $OutputRoot
                $export.manifestSha256 = Get-VLiteS8Sha256 $utf8.GetBytes('another export''s manifest')
                $export },
            ('\A' + [regex]::Escape('s8_cleanup_refused: export-result (its manifestSha256 is not its manifest''s)') + '\z')),
        @('a substituted manifest', { param($Target, [string]$OutputRoot)
                $export = Export-E3Evidence $Target $OutputRoot
                $other = ConvertFrom-VLiteS8Json ([IO.File]::ReadAllText($export.manifestPath))
                $other['container'] = 's8-control'
                $bytes = $utf8.GetBytes((ConvertTo-VLiteS8Canonical $other))
                [IO.File]::WriteAllBytes($export.manifestPath, $bytes)
                $export.manifestSha256 = Get-VLiteS8Sha256 $bytes
                $export },
            ('\A' + [regex]::Escape('s8_cleanup_refused: export-manifest (another evidence target''s container)') + '\z')),
        @('a failed exporter over a substituted export', { param($Target, [string]$OutputRoot) throw $script:VLiteS8CleanupGrantGone },
            ('\A' + [regex]::Escape('s8_cleanup_refused: export-manifest (another evidence target''s container)') + '\z')),
        @('the export cap''s refusal over a complete export it wrote', { param($Target, [string]$OutputRoot)
                $null = Export-E3Evidence $Target $OutputRoot
                throw $script:VLiteS8EvidenceExportTotalRefusal },
            ('\A' + [regex]::Escape("s8_cleanup_refused: export ($script:VLiteS8EvidenceExportTotalRefusal; cleanup did not start, and the run stays up)") + '\z')),
        @('a changed listing', { param($Target, [string]$OutputRoot) throw 's8_evidence_export_refused: listing changed' },
            ('\A' + [regex]::Escape('s8_cleanup_refused: export (s8_evidence_export_refused: listing changed; cleanup did not start, and the run stays up)') + '\z')),
        @('another status', { param($Target, [string]$OutputRoot) throw 's8_evidence_export_refused: http 404' }, $e3Unadmitted),
        @('the 403 with more after it', { param($Target, [string]$OutputRoot) throw ($script:VLiteS8CleanupGrantGone + ' ') }, $e3Unadmitted),
        @('the 403 in another case', { param($Target, [string]$OutputRoot) throw $script:VLiteS8CleanupGrantGone.ToUpperInvariant() }, $e3Unadmitted),
        @('another component''s 403', { param($Target, [string]$OutputRoot) throw 's8_evidence_refused: http 403' }, $e3Unadmitted))) {
        $refused = Invoke-VLiteS8Qualification Cleanup $e3Manifest $e3CleanupFolder $local $e3Transport @e3CleanupFiles -ProcessesStopped -HandlesClosed -CleanupExporter $case[1]
        Assert ($refused.status -ceq 'S8_REFUSED' -and (@($refused.reasons) -join '|') -cmatch $case[2] -and $refused.azureCalls -eq 0 -and
            $e3Arm.Requests.Count -eq $e3CleanupFrom -and (ConvertTo-VLiteS8Canonical $refused.cleanup) -ceq $e3CleanupRun -and
            [Convert]::ToBase64String([IO.File]::ReadAllBytes($e3LedgerTwo)) -ceq [Convert]::ToBase64String($e3LedgerBytes)) "-Mode Cleanup took $($case[0]): $($refused.reasons -join '; ')"
    }
    Assert (-not (Test-Path -LiteralPath (Join-Path $e3CleanupFolder (Get-VLiteS8LocalExportName 'run')))) 'A refused -Mode Cleanup wrote a local export in place of the required one'
    $e3Exported = [Collections.Generic.List[object]]::new()
    $e3Settled = Invoke-VLiteS8Qualification Cleanup $e3Manifest $e3CleanupFolder $local $e3Transport @e3CleanupFiles -ProcessesStopped -HandlesClosed `
        -CleanupExporter { param($Target, [string]$OutputRoot) $export = Export-E3Evidence $Target $OutputRoot; $e3Exported.Add($export); $export }
    $e3Main = @($e3RunLedger | Where-Object { -not $_.step })
    Assert ($e3Settled.status -ceq 'S8_CLEANUP_DONE' -and @($e3Settled.reasons).Count -eq 0 -and $e3Exported.Count -eq 1 -and
        $e3Settled.cleanup.export.kind -ceq 'exporter' -and $e3Settled.cleanup.export.manifestSha256 -ceq $e3Exported[0].manifestSha256 -and
        $e3Settled.cleanup.preconditions.evidenceManifestSha256 -ceq $e3Exported[0].manifestSha256 -and $e3Settled.cleanup.records -eq 42 -and
        @($e3Settled.cleanup.removed).Count -eq $e3Main.Count -and $e3Settled.cleanup.resolved.confirmed -eq 0 -and $e3Settled.cleanup.resolved.settledAbsent -eq 0 -and
        $e3Exported[0].blobs -gt 0) "-Mode Cleanup did not settle the run from the export it made: $($e3Settled.reasons -join '; ')"
    $e3Post = Invoke-VLiteS8Qualification Postflight $e3Manifest $scratch $local $e3Transport -LedgerPath $e3LedgerTwo -BaselinePath $e3Paths.BaselinePath
    Assert ($e3Post.status -ceq 'S8_POSTFLIGHT_CLEAN' -and (ConvertTo-VLiteS8Canonical $e3Post.postflight) -ceq '{"managedGroups":1,"resources":7,"roleAssignments":0,"tagged":0}') "Phase 2 did not clean up to 7/0/1/0: $($e3Post.reasons -join '; ')"
    # Phase 2's requests, then cleanup's and postflight's: the request steps' block above is compared with its own commands.
    $e3TwoRequests = @(for ($i = $e3OneRequests.Count; $i -lt $e3Arm.Requests.Count; $i++) { if ($i -lt $hwRequestFrom -or $i -ge $hwRequestTo) { $e3Arm.Requests[$i] } })
    # A step's execution exists only at run time: the command list's <execution> is that step's. The request steps'
    # commands run after the checkpoint, by their caller, never by phase 2.
    $hwExecution = @{ "vha-s8-$runId-drv" = $e3Two.writerImageProbe.execution; "vha-s8-$runId-drv-seed" = $e3Two.seed.execution
        "vha-s8-$runId-drv-binding" = $e3Two.binding.execution; "vha-s8-$runId-drv-control" = $e3Two.control.execution
        "vha-s8-$runId-drv-report" = $e3Two.report.execution }
    $hwFilled = @($e3TwoCommands | Where-Object { $_.phase -cne 'request' } | ForEach-Object {
        $filled = @{ method = $_.method; path = $_.path; purpose = $_.purpose; retry = $_.retry }
        if ($_.Contains('url')) { $filled.url = $_.url }
        if ($filled.path -is [string] -and $filled.path.Contains('<execution>')) {
            $filled.path = $filled.path.Replace('<execution>', $hwExecution[[regex]::Match($filled.path, '/jobs/([^/?]+)/').Groups[1].Value])
        }
        $filled
    })
    Assert (((ConvertTo-E3Lines $e3TwoRequests) -join "`n") -ceq ((ConvertTo-E3Lines $hwFilled) -join "`n")) "Phase 2's ARM requests differ from its command list:`n$((ConvertTo-E3Lines $e3TwoRequests) -join "`n")"
    # h-wiring: the planned preflight sits between the start check and the quota read: its three GETs, the query API's
    # token on the S8 subscription, then its one query, which is the URL the run sent.
    $hwPlanned = @($e3TwoCommands | Where-Object { $_.step -ceq 'preflight' })
    Assert ((@($hwPlanned | ForEach-Object { "$($_.method) $($_.path)$($_.url)$($_.file) $(@($_.arguments) -join ' ')".Trim() }) -join "`n") -ceq (@(
        @($hwPreflightPaths | ForEach-Object { "GET $_" }) + @("RUN az account get-access-token --subscription $subscription --resource https://api.loganalytics.io --query accessToken --output tsv --only-show-errors",
            "GET $hwAccessUrl")) -join "`n") -and $e3TwoCommands[[array]::IndexOf($e3TwoCommands, $hwPlanned[0]) - 1].step -ceq 'start' -and
        $e3TwoCommands[[array]::IndexOf($e3TwoCommands, $hwPlanned[-1]) + 1].step -ceq 'capacity') 'The planned preflight is not its GETs, the query API''s token and its one query, between the start check and the quota read'
    # The data-plane requests are the command list's URLs: the preflight's query, then the probe's and the binding's by
    # their templates with their executions and timespans filled in; and the evidence container's, an object named by
    # its bytes' SHA-256, a GET that a poll or a second read repeats compared as one.
    $hwTimespan = '[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}%3A[0-9]{2}%3A[0-9]{2}Z%2F[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}%3A[0-9]{2}%3A[0-9]{2}Z'
    $hwLogPlanned = @($e3TwoCommands | Where-Object { $_.Contains('url') -and $_.url.StartsWith('https://api.loganalytics.io/', [StringComparison]::Ordinal) })
    Assert ($hwLogPlanned.Count -eq 4 -and $hwLogPlanned[0].url -ceq $e3World.State.LogUrls[0] -and $e3World.State.LogUrls.Count -eq 4 -and
        $e3World.State.LogUrls[1] -cmatch ('\A' + [regex]::Escape($hwLogPlanned[1].url).Replace('<execution>', $e3Two.writerImageProbe.execution).Replace('<timespan>', $hwTimespan) + '\z') -and
        $e3World.State.LogUrls[2] -cmatch ('\A' + [regex]::Escape($hwLogPlanned[2].url).Replace('<execution>', $e3Two.binding.execution).Replace('<timespan>', $hwTimespan) + '\z') -and
        $e3World.State.LogUrls[3] -cmatch ('\A' + [regex]::Escape($hwLogPlanned[3].url).Replace('<execution>', $e3Two.report.execution).Replace('<timespan>', $hwTimespan) + '\z')) 'Phase 2 queried other than its command list''s URLs'
    $hwCollapse = {
        param([string[]]$Lines)
        $kept = [Collections.Generic.List[string]]::new()
        foreach ($line in $Lines) { if (-not ($line.StartsWith('GET ', [StringComparison]::Ordinal) -and $kept.Count -and $kept[$kept.Count - 1] -ceq $line)) { $kept.Add($line) } }
        return ,$kept.ToArray()
    }
    $hwEvidencePlanned = @($e3TwoCommands | Where-Object { $_.phase -cne 'request' -and $_.Contains('url') -and $_.url.StartsWith($hwUrl, [StringComparison]::Ordinal) } | ForEach-Object { "$($_.method) $($_.url)" })
    $hwEvidenceSent = @($hwEvidence | ForEach-Object { $_ -creplace '/objects/(?!0{64}\z)[0-9a-f]{64}\z', '/objects/<raw-sha256>' })
    Assert (((& $hwCollapse $hwEvidencePlanned) -join "`n") -ceq ((& $hwCollapse $hwEvidenceSent) -join "`n")) "Phase 2's evidence requests differ from its command list:`n$($hwEvidenceSent -join "`n")"
    # The command list says when each bounded wait ends: the readiness probe's 40 GETs, the drv grants' floor before the
    # seed job's first request, and the binding read's polls.
    $hwReadyPlanned = @($e3TwoCommands | Where-Object { $_.purpose -ceq 'ready' })
    $hwSeedPlanned = @($e3TwoCommands | Where-Object { $_.Contains('path') -and $_.path -clike "$e3SeedJob[?]*" })
    Assert ($hwReadyPlanned.Count -eq 1 -and $hwReadyPlanned[0].url -ceq "$hwUrl$hwReadyName" -and
        $hwReadyPlanned[0].when -ceq '404 BlobNotFound is ready; 403, no answer, 408, 429 or 5xx: again 15 seconds later (a 408, 429 or 5xx after its Retry-After when longer, at most 600), at most 40 GETs; a 200 refuses' -and
        $hwSeedPlanned[0].purpose -ceq 'absence' -and $hwSeedPlanned[0].when -ceq 'no earlier than 600 seconds after the last drv grant''s confirmation (h-wiring D2)' -and
        $hwLogPlanned[2].when -ceq 'from 300 seconds before the job''s start to each poll: until its four lines are found, again 15 seconds later, at most 60 GETs' -and
        $hwLogPlanned[1].when -ceq 'from 300 seconds before the job''s start to each poll: until its one line is found, again 15 seconds later, at most 60 GETs' -and
        $hwLogPlanned[3].when -ceq 'from 300 seconds before the job''s start to each poll: until its one line is found, again 15 seconds later, at most 60 GETs' -and
        @($e3TwoCommands | Where-Object { $_.purpose -ceq 'evidence-token' }).Count -eq 1) 'The command list does not say when the readiness probe, the drv grants'' floor, the probe''s read, the binding read or the report read ends'
    $hwAt = { param($Command) [array]::IndexOf($e3TwoCommands, $Command) }
    # Section 8: drv's create, then right after it the probe: its one start with no body, the reads that check its
    # execution and its job, then its line's query, all before w0's create.
    $hwProbePlanned = @($e3TwoCommands | Where-Object { $_.step -ceq 'probe' })
    $hwProbeAt = & $hwAt $hwProbePlanned[0]
    $hwDrvCreate = Get-VLiteS8CreateCommands 'run' $e3Two.plan (Get-VLiteS8OwnedEntry $e3Two.plan $jobId)
    Assert ((@($hwProbePlanned | ForEach-Object { "$($_.method) $($_.path)$($_.url) $($_.purpose)" }) -join "`n") -ceq (@(
            "POST $jobId/start?api-version=2024-03-01 start", "GET $jobId/executions?api-version=2024-03-01 until-listed",
            "GET $jobId/executions/<execution>?api-version=2024-03-01 execution", "GET $jobId`?api-version=2024-03-01 job-after-start",
            "GET $jobId/executions/<execution>?api-version=2024-03-01 until-ended", "GET $jobId`?api-version=2024-03-01 job-after-execution",
            "GET $jobId/executions?api-version=2024-03-01 executions", "GET $($hwLogPlanned[1].url) log-query") -join "`n") -and
        $hwProbePlanned[0].condition -ceq 'Once, before w0 and gw exist: its Dispatched start is flushed before the POST, and an Unknown start is never replayed (F2d ruling 3)' -and
        $hwProbePlanned[4].when -ceq 'until the execution ends, within drv''s replicaTimeout plus 300 seconds; anything but Succeeded stops phase 2 unread' -and
        (ConvertTo-VLiteS8Canonical @($e3TwoCommands[($hwProbeAt - $hwDrvCreate.Count)..($hwProbeAt - 1)])) -ceq (ConvertTo-VLiteS8Canonical $hwDrvCreate) -and
        $e3TwoCommands[$hwProbeAt + 8].step -ceq 'create-app-w0' -and $e3TwoCommands[$hwProbeAt + 8].purpose -ceq 'absence' -and
        @($e3TwoCommands | Where-Object { $_.method -ceq 'POST' -and $_.path -clike "$jobId/start[?]*" }).Count -eq 1 -and
        @($hwProbePlanned | Where-Object { $_.Contains('body') }).Count -eq 0) "Section 8: the planned probe is not drv's one start and reads, then its line's query, between drv's create and w0's:`n$((@($hwProbePlanned | ForEach-Object { "$($_.method) $($_.path)$($_.url) $($_.purpose)" }) -join "`n"))"
    # And the capacity record's three publishes come right after the preflight's five.
    $hwCapacityPlanned = @($e3TwoCommands | Where-Object { $_.Contains('object') -and $_.object.StartsWith('capacity: ', [StringComparison]::Ordinal) })
    Assert ((@($hwCapacityPlanned | ForEach-Object { $_.object }) -join ',') -ceq 'capacity: the approved record,capacity: the probe''s measurement line,capacity: the capacity file' -and
        (& $hwAt $hwCapacityPlanned[0]) -eq (& $hwAt $hwReadyPlanned[0]) + 16 -and (& $hwAt $hwSeedPlanned[0]) -eq (& $hwAt $hwCapacityPlanned[-1]) + 3) 'Section 8: the capacity publishes are not the three after the preflight''s five, before the seed'
    # And it lists them where they run: the storage token and the readiness GET right after the apps' creates, then the
    # preflight's five publishes and the capacity record's three, then the seed; the binding's query and its two publishes
    # after the binding job's delete; then the control step's 37 commands (N5: its job's create with its two retries, the
    # start and the reads of its execution, then its job's delete), the report step's 37 (batch 73), then its line's
    # query and its three publishes (the query text, the response and the line), the 14 request steps' job creates
    # (decision 41), the checkpoint's 21 commands (each identity's GET and its incarnation's publish, then the seed's three
    # objects, the ledger and both plans), each request step's 9 commands, then cleanup. A rehearsal has no foundation
    # commands.
    $hwBindingQueryAt = & $hwAt $hwLogPlanned[2]
    $hwCheckpointPlanned = @($e3TwoCommands | Where-Object { $_.step -ceq 'checkpoint' })
    $hwControlPlanned = Get-VLiteS8DriverStepCommands $e3Two.plan 'control'
    $hwReportPlanned = Get-VLiteS8DriverStepCommands $e3Two.plan 'report'
    $hwRequestEntries = @(foreach ($id in $hwRequestJobs) { Get-VLiteS8OwnedEntry $e3Two.plan $id })
    $hwRequestCreates = @(foreach ($entry in $hwRequestEntries) { $created = Get-VLiteS8CreateCommands 'run' $e3Two.plan $entry; $created })
    $hwRequestPlanned = @(foreach ($entry in $hwRequestEntries) { $planned = Get-VLiteS8RequestStepCommands $e3Two.plan $entry; $planned })
    $hwReportStepAt = $hwBindingQueryAt + 5 + $hwControlPlanned.Count
    $hwReportQueryAt = $hwReportStepAt + $hwReportPlanned.Count
    $hwCreatesAt = $hwReportQueryAt + 7
    $hwCheckpointAt = $hwCreatesAt + $hwRequestCreates.Count
    $hwStepsAt = $hwCheckpointAt + 21
    Assert ((& $hwAt $hwSeedPlanned[0]) - (& $hwAt $hwReadyPlanned[0]) -eq 25 -and $e3TwoCommands[(& $hwAt $hwReadyPlanned[0]) - 1].purpose -ceq 'evidence-token' -and
        $e3TwoCommands[(& $hwAt $hwReadyPlanned[0]) - 2].path -clike "$($appId.gw)[?]*" -and $e3TwoCommands[(& $hwAt $hwReadyPlanned[0]) - 2].purpose -ceq 'readback' -and
        $e3TwoCommands[$hwBindingQueryAt - 1].path -clike "$e3BindingJob[?]*" -and $e3TwoCommands[$hwBindingQueryAt - 1].purpose -ceq 'absence' -and
        $e3TwoCommands[$hwBindingQueryAt + 4].purpose -ceq 'readback' -and $hwControlPlanned.Count -eq 37 -and $hwCheckpointPlanned.Count -eq 21 -and $hwRequestPlanned.Count -eq 126 -and
        @($e3TwoCommands | Where-Object { $_.step -ceq 'foundation' }).Count -eq 0 -and
        (ConvertTo-VLiteS8Canonical @($e3TwoCommands[($hwBindingQueryAt + 5)..($hwReportStepAt - 1)])) -ceq (ConvertTo-VLiteS8Canonical $hwControlPlanned) -and
        @($hwControlPlanned | Where-Object { $_.Contains('path') -and $_.path -cnotlike "$e3ControlJob[?/]*" -and $_.path -cnotlike '/subscriptions/*/<validated-operation-path-and-query>' }).Count -eq 0 -and
        $hwReportPlanned.Count -eq 37 -and (ConvertTo-VLiteS8Canonical @($e3TwoCommands[$hwReportStepAt..($hwReportQueryAt - 1)])) -ceq (ConvertTo-VLiteS8Canonical $hwReportPlanned) -and
        @($hwReportPlanned | Where-Object { $_.Contains('path') -and $_.path -cnotlike "$e3ReportJob[?/]*" -and $_.path -cnotlike '/subscriptions/*/<validated-operation-path-and-query>' }).Count -eq 0 -and
        (& $hwAt $hwLogPlanned[3]) -eq $hwReportQueryAt -and $hwLogPlanned[3].purpose -ceq 'log-query' -and $e3TwoCommands[$hwReportQueryAt - 1].path -clike "$e3ReportJob[?]*" -and
        $e3TwoCommands[$hwReportQueryAt - 1].purpose -ceq 'absence' -and
        (@($e3TwoCommands[($hwReportQueryAt + 1)..($hwReportQueryAt + 6)] | ForEach-Object { "$($_.method) $($_.purpose) $($_.object)".Trim() }) -join "`n") -ceq (@(
            'PUT publish the report query text', 'GET readback', 'PUT publish the report response', 'GET readback',
            'PUT publish the transfer report line', 'GET readback') -join "`n") -and
        (ConvertTo-VLiteS8Canonical @($e3TwoCommands[$hwCreatesAt..($hwCheckpointAt - 1)])) -ceq (ConvertTo-VLiteS8Canonical $hwRequestCreates) -and
        (& $hwAt $hwCheckpointPlanned[0]) -eq $hwCheckpointAt -and (& $hwAt $hwCheckpointPlanned[-1]) -eq $hwStepsAt - 1 -and
        (ConvertTo-VLiteS8Canonical @($e3TwoCommands[$hwStepsAt..($hwStepsAt + 125)])) -ceq (ConvertTo-VLiteS8Canonical $hwRequestPlanned) -and
        @($e3TwoCommands | Where-Object { $_.phase -ceq 'request' }).Count -eq 126 -and $e3TwoCommands[$hwStepsAt + 126].phase -ceq 'cleanup') 'The command list does not place the evidence commands after the apps and before the seed, the binding''s read after its job, the control step''s commands after that read, the request steps'' job creates before the checkpoint, or their requests and starts after it, before cleanup'
    # Each request step's commands: its request's create-only PUT at its fixed locator and its readback, then its job's
    # one start with no body and the reads that check its execution and its job.
    $hwD9Slot = Get-HwJob 'd9-0'
    Assert ((@($hwRequestPlanned[0..8] | ForEach-Object { "$($_.phase) $($_.step) $($_.method) $($_.path)$($_.url) $($_.purpose) $(ConvertTo-VLiteS8Canonical $_.headers)" }) -join "`n") -ceq (@(
            "request create-job-drv-d9-0 PUT $($hwUrl)requests/v1/d9/0.json request {""If-None-Match"":""*""}", "request create-job-drv-d9-0 GET $($hwUrl)requests/v1/d9/0.json readback null",
            "request create-job-drv-d9-0 POST $hwD9Slot/start?api-version=2024-03-01 start null", "request create-job-drv-d9-0 GET $hwD9Slot/executions?api-version=2024-03-01 until-listed null",
            "request create-job-drv-d9-0 GET $hwD9Slot/executions/<execution>?api-version=2024-03-01 execution null", "request create-job-drv-d9-0 GET $hwD9Slot`?api-version=2024-03-01 job-after-start null",
            "request create-job-drv-d9-0 GET $hwD9Slot/executions/<execution>?api-version=2024-03-01 until-ended null", "request create-job-drv-d9-0 GET $hwD9Slot`?api-version=2024-03-01 job-after-execution null",
            "request create-job-drv-d9-0 GET $hwD9Slot/executions?api-version=2024-03-01 executions null") -join "`n") -and
        @($hwRequestPlanned | Where-Object { $_.method -cin @('PUT', 'POST') -and $_.Contains('body') }).Count -eq 0) "The planned d9-0 step is not its request's PUT and readback, then its job's one start and reads:`n$((@($hwRequestPlanned[0..8] | ForEach-Object { "$($_.method) $($_.path)$($_.url) $($_.purpose)" }) -join "`n"))"
    Assert ((@($hwCheckpointPlanned | ForEach-Object { "$($_.method) $($_.path)$($_.url) $($_.purpose)" }) -join "`n") -ceq (@(
        foreach ($role in 'w0', 'gw', 'drv') { "GET $($identityId[$role])?api-version=2023-01-31 incarnation"; "PUT $hwUrl`objects/<raw-sha256> publish"; "GET $hwUrl`objects/<raw-sha256> readback" }
        foreach ($n in 1..6) { "PUT $hwUrl`objects/<raw-sha256> publish"; "GET $hwUrl`objects/<raw-sha256> readback" }) -join "`n") -and
        (@(for ($i = 9; $i -lt 21; $i += 2) { $hwCheckpointPlanned[$i].object }) -join ',') -ceq
            'the seed authorization,the seed intent,the seed receipt,the ledger through the checkpoint,the phase-1 plan,the phase-2 plan') 'The planned checkpoint is not each identity''s GET and publish, then the seed''s three objects, the ledger and both plans'
    # The steps deleted their own jobs; then cleanup deletes dependents before parents and, within a rank, in ledger
    # order, on both editions: the request steps' jobs after drv's, before the apps.
    $e3Deletes = @($e3TwoRequests | Where-Object { $_.method -ceq 'DELETE' } | ForEach-Object { $_.path.Substring(0, $_.path.IndexOf('?')) })
    $e3DeleteOrder = $e3StepJobs + @($e3Two.plan.grants | ForEach-Object { $_.id }) + @($jobId) + $hwRequestJobs + @($appId.w0, $appId.gw) +
        @(foreach ($role in 'w0', 'gw', 'drv') { $identityId[$role] }) +
        @(foreach ($container in 's8-data', 's8-authority', 's8-control', 's8-evidence') { $containerIds[$container] }) + @($registryId, $accountId)
    Assert (($e3Deletes -join "`n") -ceq ($e3DeleteOrder -join "`n")) "The steps did not delete their jobs, or cleanup deleted in another order than (rank, ledger sequence):`n$($e3Deletes -join "`n")"
    Assert ((@($e3TwoCommands | Where-Object { $_.method -cin @('PUT', 'POST') -and $_.path -clike "*/jobs/vha-s8-$runId-drv-*" -and -not $_.retry } |
                ForEach-Object { "$($_.method) $($_.path.Substring(0, $_.path.IndexOf('?')))" }) -join "`n") -ceq
        (@("PUT $e3SeedJob", "POST $e3SeedJob/start", "PUT $e3BindingJob", "POST $e3BindingJob/start", "PUT $e3ControlJob", "POST $e3ControlJob/start",
                "PUT $e3ReportJob", "POST $e3ReportJob/start") +
            @($hwRequestJobs | ForEach-Object { "PUT $_" }) +
            @($hwRequestJobs | ForEach-Object { "POST $_/start" }) -join "`n")) 'Phase 2 creates or starts another step job than the seed''s, the binding''s, the control step''s and the report step''s, once each, or the request steps'' jobs are not each created before the checkpoint and started once after it'
    $e3GrantPath = "$($e3Two.plan.grants[0].id)?api-version=2022-04-01"
    $e3GrantOp = Get-VLiteS8OperationId $e3Two.plan.grants[0]
    # S3's cleanup then reads each record it left Absent once more (Assert-VLiteS8CleanupAbsences), after the whole run's
    # deletes, so the grant's last command is that re-read.
    Assert ((@($e3TwoCommands | Where-Object { $_.phase -ceq 'cleanup' -and $_.step -ceq $e3GrantOp } | ForEach-Object { "$($_.method) $($_.path) $($_.purpose)" }) -join "`n") -ceq
        (@("GET $e3GrantPath readback", "DELETE $e3GrantPath delete",
            "GET /subscriptions/$subscription/<validated-operation-path-and-query> until-operation-terminal",
            "GET $e3GrantPath until-absent", "GET $e3GrantPath absence", "GET $e3GrantPath absence-reread") -join "`n")) 'A planned delete is not readback, DELETE, operation polls, reads until gone, absence, then its re-read'
    # The safety rules as the command lists print them: every create's PUT is If-None-Match, and
    # every delete is If-Match on the last ownership readback's ETag (F1 and F2).
    $e3Writes = @(@($e3ImageCommands) + @($e3TwoCommands) | Where-Object { $_.method -cin @('PUT', 'DELETE') })
    Assert ($e3Writes.Count -gt 0 -and @($e3Writes | Where-Object { (ConvertTo-VLiteS8Canonical $_.headers) -cne
        $(if ($_.method -ceq 'PUT') { '{"If-None-Match":"*"}' } else { '{"If-Match":"<last-ownership-readback-etag-if-returned>"}' }) }).Count -eq 0) 'A planned PUT is not If-None-Match, or a planned DELETE is not If-Match on the last ownership readback''s ETag'
    # Each planned body is the ledger's: hash and operation, an identity grant's principal from its
    # identity's readback, the run actor's grant's principal and type as the plan's runActor names
    # them (decision 36 item 6), an app's secret names (the values exist only in its PUT). A step
    # job's body has run-time values, so it is named by their names (the seed's, the binding's and, N5, the control
    # step's object alone); the ledger holds the values.
    foreach ($command in @($e3TwoCommands | Where-Object { $_.method -ceq 'PUT' -and -not $_.retry -and -not $_.Contains('url') })) {
        $id = $command.path.Substring(0, $command.path.IndexOf('?'))
        $op = @($e3Two.ledger | Where-Object { $_.resourceId -ceq $id })[0]
        Assert ($command.body.operationId -ceq $op.operationId) "The planned operation of $id is not the ledger's"
        if ($op.resourceType -ceq 'Microsoft.Authorization/roleAssignments') {
            $grant = @($e3Two.plan.grants | Where-Object { $_.id -ceq $id })[0]
            if ($grant.assigneeRole -ceq 'run') {
                Assert ((@($command.body.Keys) -join ',') -ceq 'operationId,roleDefinitionId,principalId,principalType' -and
                    $command.body.principalId -ceq $runActor.objectId -and $command.body.principalType -ceq $runActor.principalType -and
                    $op.principalId -ceq $runActor.objectId -and $op.roleDefinitionId -ceq $command.body.roleDefinitionId) "The planned run actor's grant $id is not bound to the plan's runActor"
            } else {
                $assignee = @($e3Two.ledger | Where-Object { $_.resourceId -ceq $command.body.principalFrom })[0]
                Assert ((@($command.body.Keys) -join ',') -ceq 'operationId,roleDefinitionId,principalFrom' -and $command.body.principalFrom -ceq $grant.assigneeId -and
                    $op.principalId -ceq $assignee.principalId -and $op.roleDefinitionId -ceq $command.body.roleDefinitionId) "The planned grant $id is not bound to its assignee's readback principal"
            }
        } elseif ($null -ne $op.stepValues) {
            $hwNames = [string[]]@($op.stepValues.Keys)
            [Array]::Sort($hwNames, [StringComparer]::Ordinal)
            Assert ($null -eq $command.body.sha256 -and (@($command.body.values) -join ',') -ceq ($hwNames -join ',') -and
                ($hwNames -join ',') -cin @('installation,scope,seed,tenant', 'object,tenant', 'object') -and $op.desiredBodySha256 -cmatch '\A[0-9a-f]{64}\z') "The planned step job $id is not named by its run-time values' names"
        } else {
            Assert ($command.body.sha256 -ceq $op.desiredBodySha256) "The planned body hash of $id is not the ledger's"
        }
        if ($op.resourceType -cin @('Microsoft.App/containerApps', 'Microsoft.App/jobs')) {
            $sent = ConvertFrom-VLiteS8Json (@($e3TwoRequests | Where-Object { $_.method -ceq 'PUT' -and $_.path -ceq $command.path })[0].body)
            $secrets = @($sent.properties.configuration.secrets)
            Assert ((@($secrets | ForEach-Object { $_.name }) -join ',') -ceq (@($command.body.injectedSecrets) -join ',') -and
                @($secrets | Where-Object { [string]::IsNullOrEmpty([string]$_.value) }).Count -eq 0) "The planned secret names of $id differ from its PUT"
        }
    }
    $e3KeygenPlanned = @($e3TwoCommands | Where-Object { $_.step -ceq 'keygen' })
    $e3KeygenRan = $script:D3Calls[0]
    Assert ($e3KeygenPlanned.Count -eq 1 -and [array]::IndexOf($e3TwoCommands, $e3KeygenPlanned[0]) -eq 1 -and $e3KeygenPlanned[0].file -ceq $e3KeygenRan.tool -and
        (@($e3KeygenPlanned[0].arguments | ForEach-Object { $_.Replace('<keygen-dir>', $e3KeygenRan.directory) }) -join '|') -ceq (@($e3KeygenRan.arguments) -join '|')) 'The planned keygen is not the one that ran, right after the token'
    Assert ((@($e3TwoCommands | Where-Object { $_.purpose -ceq 'arm-token' } | ForEach-Object { $_.phase }) -join ',') -ceq 'run,postflight') 'Phase 2 does not take the S8 token for the run and for postflight'
    # The scope check: writes only to exact run-owned IDs, reads only within the S8 boundary, az
    # only on the S8 subscription and run ACR, the pinned tool only for keygen.
    Assert-VLiteS8CommandScope $e3Two.plan $e3TwoCommands
    Assert-VLiteS8CommandScope $phase1Plan $e3ImageCommands
    # R2c: the rehearsal's own requests pass only under its scope. Without -Rehearsal, the first C4 read (there is no
    # approval here) already reaches beyond, and no probe PUT is admitted. Under it, a probe goes only to its type's planned
    # target with one of the two headers and the readback's body, and the export only to the run's evidence container.
    Assert-VLiteS8CommandScope $e3Two.plan $e3Rehearsal -Rehearsal
    Refuses { Assert-VLiteS8CommandScope $e3Two.plan $e3Rehearsal } 'reads beyond'
    Refuses { Assert-VLiteS8CommandScope $e3Two.plan $e3ProbeListed } 'probes beyond'
    $r2cPut = @($e3ProbeListed | Where-Object { $_.method -ceq 'PUT' })[0]
    $r2cChanged = { param([scriptblock]$Change) $c = ConvertFrom-VLiteS8Json (ConvertTo-VLiteS8Canonical $r2cPut); $null = & $Change $c; $c }
    $r2cList = "https://$hwAccount.blob.core.windows.net/s8-evidence?restype=container&comp=list&maxresults=1000"
    foreach ($case in @(
        @($e3Two.plan, 'a probe of another identity', (& $r2cChanged { param($c) $c.path = "$($identityId.gw)?api-version=2023-01-31" }), 'probes beyond'),
        @($e3Two.plan, 'a probe of an original', (& $r2cChanged { param($c) $c.path = "$($originals[0].id)?api-version=2024-03-01" }), 'probes beyond'),
        @($e3Two.plan, 'a probe of a step job', (& $r2cChanged { param($c) $c.path = "$e3SeedJob`?api-version=2024-03-01" }), 'probes beyond'),
        @($e3Two.plan, 'a probe with If-Match *', (& $r2cChanged { param($c) $c.headers = @{ 'If-Match' = '*' } }), 'probes beyond'),
        @($e3Two.plan, 'a probe with both headers', (& $r2cChanged { param($c) $c.headers = @{ 'If-None-Match' = '*'; 'If-Match' = '"vlite-s8-probe-mismatch"' } }), 'probes beyond'),
        @($e3Two.plan, 'a probe without a header', (& $r2cChanged { param($c) $c.Remove('headers') }), 'probes beyond'),
        @($e3Two.plan, 'a probe with a body of its own', (& $r2cChanged { param($c) $c.body = @{ location = 'westus2' } }), 'probes beyond'),
        @($e3Two.plan, 'a probe of the imported registry', (& $r2cChanged { param($c) $c.path = Get-VLiteS8ArmExactPath @($e3Two.plan.imports.Keys)[0]
                $c.body = [ordered]@{ from = 'creation'; operationId = 'create-registry' } }), 'probes beyond'),
        @($e3Two.plan, 'a probe naming another target''s creation', (& $r2cChanged { param($c) $c.body.operationId = 'create-account' }), 'probes beyond'),
        @($e3Two.plan, 'a probe of the readback''s body', (& $r2cChanged { param($c) $c.body = [ordered]@{ dropped = [string[]]@('id'); from = 'readback-before' } }), 'probes beyond'),
        @($phase1Plan, 'a probe in phase 1', $r2cPut, 'probes beyond'),
        @($e3Two.plan, 'the listing of another container', (New-VLiteS8UrlCommand 'rehearsal' 'export' 'GET' $r2cList.Replace('/s8-evidence?', '/s8-data?') 'list'), 'reaches beyond the run''s evidence container'),
        @($e3Two.plan, 'a page by a marker of its own', (New-VLiteS8UrlCommand 'rehearsal' 'export' 'GET' "$r2cList&marker=m1" 'list'), 'reaches beyond the run''s evidence container'),
        @($e3Two.plan, 'a named blob''s GET', (New-VLiteS8UrlCommand 'rehearsal' 'export' 'GET' "https://$hwAccount.blob.core.windows.net/s8-evidence/s8/objects/listing" 'export'), 'reaches beyond the run''s evidence container'),
        @($e3Two.plan, 'a listed blob''s DELETE', (New-VLiteS8UrlCommand 'rehearsal' 'export' 'DELETE' "https://$hwAccount.blob.core.windows.net/s8-evidence/<blob-name>" 'export'), 'reaches beyond the run''s evidence container'),
        @($phase1Plan, 'the listing in phase 1', (New-VLiteS8UrlCommand 'image' 'export' 'GET' $r2cList 'list'), 'reaches beyond the run''s evidence container')
    )) {
        $r2cBase = if ($case[0].phase -ceq 'image') { $e3ImageCommands } else { $e3Rehearsal }
        Refuses { Assert-VLiteS8CommandScope $case[0] (@($r2cBase) + @($case[2])) -Rehearsal } $case[3]
    }
    # Batch 73: Plan's campaign (S2's Get-VLiteS8CampaignCommands, 68 at S2's commit E: 60 GETs, the five fault actions
    # and the retention's three publishes), over the real plan: exactly the listing, its Log Analytics reads exactly the
    # scope's 18 templates, and it passes only under -Campaign. The scope's own cases are the campaign-scope lane's
    # (Test-CampaignScopeBehaviour), over a plan built from the same tables.
    $e3Campaign = @($e3TwoPlan.campaign)
    $c73Plan = $e3TwoPlan.plan
    $c73Urls = Get-VLiteS8CampaignScopeQueryUrls $c73Plan
    $c73Listed = @($e3Campaign | Where-Object { $_.Contains('url') -and $_.url.StartsWith("$script:VLiteS8LogHost/", [StringComparison]::Ordinal) } | ForEach-Object { $_.url } | Select-Object -Unique)
    Assert ((ConvertTo-VLiteS8Canonical $e3Campaign) -ceq (ConvertTo-VLiteS8Canonical (Get-VLiteS8CampaignCommands $c73Plan)) -and $e3Campaign.Count -eq 68 -and
        $c73Urls.Count -eq 18 -and (@($c73Listed | Sort-Object) -join "`n") -ceq (@($c73Urls | Sort-Object) -join "`n")) 'Batch 73: Plan''s campaign is not the campaign''s 68 commands, or its queries are not the scope''s 18 templates'
    Assert-VLiteS8CommandScope $c73Plan $e3Campaign -Campaign
    Refuses { Assert-VLiteS8CommandScope $c73Plan $e3Campaign } 'queries beyond'
    foreach ($verb in @(@('acr', 'run'), @('acr', 'task', 'logs'))) {
        $argsForHash = @($verb) + @('--registry', $e2Acr, '--subscription', $subscription)
        $command = New-VLiteS8LocalCommand 'image' 'image-build' 'az' $argsForHash 'binary-hash'
        # Batch 72c: a log read is admitted only as the bounded read until complete (the W7 lane's cases).
        if (@($verb).Count -eq 3) { $command.when = $script:VLiteS8TaskLogWhen }
        Assert-VLiteS8CommandScope $phase1Plan @($command)
        Refuses { Assert-VLiteS8CommandScope $e3Two.plan @($command) } 'runs az beyond'
        foreach ($badArgs in @(
            (@($verb) + @('--registry', 'foreignacr', '--subscription', $subscription)),
            (@($verb) + @('--registry', $e2Acr)),
            (@($verb) + @('--registry', $e2Acr, '--subscription', '00000000-0000-0000-0000-000000000000')),
            (@($verb) + @('--registry', ($e2Acr + [char]0xfeff), '--subscription', $subscription)),
            (@($verb) + @('--registry', $e2Acr, '--subscription', ($subscription + [char]0xfeff)))
        )) {
            Refuses { Assert-VLiteS8CommandScope $phase1Plan @((New-VLiteS8LocalCommand 'image' 'image-build' 'az' $badArgs 'binary-hash')) } 'runs az beyond'
        }
    }
    $e3Body = [ordered]@{ operationId = 'create-x'; sha256 = ('a' * 64) }
    foreach ($case in @(
        @($e3Two.plan, 'a PUT to the original app', (New-VLiteS8ArmCommand 'run' 'x' 'PUT' "$($originals[0].id)?api-version=2024-03-01" 'create' $e3Body), 'writes beyond'),
        @($e3Two.plan, 'a PUT to the imported ACR', (New-VLiteS8ArmCommand 'run' 'x' 'PUT' "$registryId`?api-version=2023-07-01" 'create' $e3Body), 'writes beyond'),
        @($e3Two.plan, 'a PUT without a body', (New-VLiteS8ArmCommand 'run' 'x' 'PUT' $e3IdPath 'create' $null), 'writes beyond'),
        @($e3Two.plan, 'a PUT under another API version', (New-VLiteS8ArmCommand 'run' 'x' 'PUT' "$($identityId.w0)?api-version=2018-11-30" 'create' $e3Body), 'writes beyond'),
        @($phase1Plan, 'a phase-1 PUT beyond its ACR', (New-VLiteS8ArmCommand 'image' 'x' 'PUT' $e3IdPath 'create' $e3Body), 'writes beyond'),
        @($e3Two.plan, 'a DELETE of the reused environment', (New-VLiteS8ArmCommand 'cleanup' 'x' 'DELETE' "$environmentId`?api-version=2024-03-01" 'delete'), 'deletes beyond'),
        @($e3Two.plan, 'a DELETE of an original', (New-VLiteS8ArmCommand 'cleanup' 'x' 'DELETE' "$($originals[5].id)?api-version=2024-03-01" 'delete'), 'deletes beyond'),
        @($e3Two.plan, 'a DELETE with a body', (New-VLiteS8ArmCommand 'cleanup' 'x' 'DELETE' $e3IdPath 'delete' $e3Body), 'deletes beyond'),
        @($e3Two.plan, 'a GET of another group', (New-VLiteS8ArmCommand 'run' 'x' 'GET' "/subscriptions/$subscription/resourceGroups/rg-unrelated/resources?api-version=2021-04-01" 'list'), 'reads beyond'),
        @($e3Two.plan, 'a GET of another subscription', (New-VLiteS8ArmCommand 'run' 'x' 'GET' '/subscriptions/00000000-0000-0000-0000-000000000000/resourcegroups?api-version=2021-04-01' 'list'), 'reads beyond'),
        @($e3Two.plan, 'a GET of an original network', (New-VLiteS8ArmCommand 'run' 'x' 'GET' "$($originals[5].id)?api-version=2024-03-01" 'projection'), 'reads beyond'),
        @($e3Two.plan, 'a GET with a body', (New-VLiteS8ArmCommand 'run' 'x' 'GET' $e3IdPath 'absence' $e3Body), 'reads beyond'),
        @($e3Two.plan, 'drv''s start with a body', (New-VLiteS8ArmCommand 'run' 'x' 'POST' "$jobId/start?api-version=2024-03-01" 'start' $e3Body), "starts beyond the run's driver step jobs"),
        @($e3Two.plan, 'drv''s stop', (New-VLiteS8ArmCommand 'run' 'x' 'POST' "$jobId/stop?api-version=2024-03-01" 'stop'), "starts beyond the run's driver step jobs"),
        @($e3Two.plan, 'drv''s named execution', (New-VLiteS8ArmCommand 'run' 'x' 'GET' "$jobId/executions/vha-s8-x-1?api-version=2024-03-01" 'execution'), 'reads beyond'),
        @($e3Two.plan, 'another job''s probe query', (New-VLiteS8UrlCommand 'run' 'x' 'GET' $hwLogPlanned[1].url.Replace("vha-s8-$runId-drv%27", "vha-s8-$runId-gw%27") 'log-query'), 'queries beyond the run''s Log Analytics workspace'),
        @($phase1Plan, 'the probe query in phase 1', (New-VLiteS8UrlCommand 'image' 'x' 'GET' $hwLogPlanned[1].url 'log-query'), 'queries beyond the run''s Log Analytics workspace'),
        @($e3Two.plan, 'a PATCH', (New-VLiteS8ArmCommand 'run' 'x' 'PATCH' $e3IdPath 'update' $e3Body), 'unknown method'),
        @($e3Two.plan, 'a query of another workspace', (New-VLiteS8UrlCommand 'run' 'x' 'GET' $hwAccessUrl.Replace($manifest.logWorkspaceCustomerId, (New-VLiteS8Guid 'fixture-other-workspace')) 'log-query'), 'queries beyond the run''s Log Analytics workspace'),
        @($e3Two.plan, 'another query of the workspace', (New-VLiteS8UrlCommand 'run' 'x' 'GET' $hwAccessUrl.Replace('take%200', 'take%2010') 'log-query'), 'queries beyond the run''s Log Analytics workspace'),
        @($e3Two.plan, 'the query sent as a POST', (New-VLiteS8UrlCommand 'run' 'x' 'POST' $hwAccessUrl 'log-query'), 'queries beyond the run''s Log Analytics workspace'),
        @($e3Two.plan, 'a query that is also an ARM path', (& { $c = New-VLiteS8UrlCommand 'run' 'x' 'GET' $hwAccessUrl 'log-query'; $c.path = $hwPreflightPaths[0]; $c }), 'queries beyond the run''s Log Analytics workspace'),
        @($phase1Plan, 'the query in phase 1', (New-VLiteS8UrlCommand 'image' 'x' 'GET' $hwAccessUrl 'log-query'), 'queries beyond the run''s Log Analytics workspace'),
        @($e3Two.plan, 'another environment''s diagnostic settings', (New-VLiteS8ArmCommand 'run' 'x' 'GET' "$($originals[2].id)/providers/Microsoft.Insights/diagnosticSettings?api-version=2021-05-01-preview" 'preflight'), 'reads beyond'),
        @($phase1Plan, 'the diagnostic settings in phase 1', (New-VLiteS8ArmCommand 'image' 'x' 'GET' $hwPreflightPaths[1] 'preflight'), 'reads beyond'),
        @($e3Two.plan, 'a query token on the CLI default subscription', (New-VLiteS8LocalCommand 'run' 'x' 'az' @('account', 'get-access-token', '--resource', 'https://api.loganalytics.io', '--query', 'accessToken', '--output', 'tsv', '--only-show-errors') 'log-token'), 'runs az beyond'),
        @($phase1Plan, 'a query token in phase 1', (New-VLiteS8LocalCommand 'image' 'x' 'az' (Get-VLiteS8LogTokenArguments) 'log-token'), 'runs az beyond'),
        @($phase1Plan, 'az without a subscription', (New-VLiteS8LocalCommand 'image' 'x' 'az' @('acr', 'run', '--registry', $e2Acr, '--resource-group', 'vlite-ha-test-20261126', '--file', $script:VLiteS8ImageBuildTaskPath, '.') 'acr-build'), 'runs az beyond'),
        @($phase1Plan, 'az on another registry', (New-VLiteS8LocalCommand 'image' 'x' 'az' @('acr', 'run', '--registry', 'vlitemeast26', '--resource-group', 'vlite-ha-test-20261126', '--subscription', $subscription, '--file', $script:VLiteS8ImageBuildTaskPath, '.') 'acr-build'), 'runs az beyond'),
        # Batch 72c: the classic quick build is out of scope even on the run ACR, in the S8 group and subscription.
        @($phase1Plan, 'the classic quick build', (New-VLiteS8LocalCommand 'image' 'x' 'az' @('acr', 'build', '--registry', $e2Acr, '--resource-group', 'vlite-ha-test-20261126', '--subscription', $subscription, '.') 'acr-build'), 'runs az beyond'),
        @($phase1Plan, 'az showing another registry', (New-VLiteS8LocalCommand 'image' 'x' 'az' @('acr', 'repository', 'show', '--name', 'vlitemeast26', '--subscription', $subscription) 'acr-show'), 'runs az beyond'),
        @($e3Two.plan, 'az deleting the group', (New-VLiteS8LocalCommand 'run' 'x' 'az' @('group', 'delete', '--name', 'vlite-ha-test-20261126', '--subscription', $subscription) 'x'), 'runs az beyond'),
        @($e3Two.plan, 'a token for another subscription', (New-VLiteS8LocalCommand 'run' 'token' 'az' @('account', 'get-access-token', '--subscription', '00000000-0000-0000-0000-000000000000', '--resource', 'https://management.azure.com/', '--query', 'accessToken', '--output', 'tsv', '--only-show-errors') 'arm-token'), 'runs az beyond'),
        @($e3Two.plan, 'git without a checkout', (New-VLiteS8LocalCommand 'run' 'x' 'git' @('push', 'origin', 'HEAD') 'x'), 'runs git outside a checkout'),
        @($phase1Plan, 'git pushing from the checkout', (New-VLiteS8LocalCommand 'image' 'x' 'git' @('-C', '<repository>', 'push', 'origin', 'HEAD') 'x'), 'runs git beyond the image checkout'),
        @($phase1Plan, 'git configured to run a program', (New-VLiteS8LocalCommand 'image' 'x' 'git' @('-C', '<worktree>', '-c', 'core.fsmonitor=calc', 'status', '--porcelain', '--untracked-files=all') 'checkout'), 'runs git beyond the image checkout'),
        @($e3Two.plan, 'a checkout in phase 2', (New-VLiteS8LocalCommand 'run' 'x' 'git' @('-C', '<worktree>', 'rev-parse', 'HEAD') 'checkout'), 'runs git beyond the image checkout'),
        @($phase1Plan, 'a checkout with other settings', (New-VLiteS8LocalCommand 'image' 'x' 'git' @('-C', '<repository>', '-c', 'core.fsmonitor=calc', '-c', 'core.eol=lf', 'worktree', 'add', '--detach', '<worktree>', $phase1Plan.image.candidateSha) 'checkout'), 'runs git beyond the image checkout'),
        @($phase1Plan, 'a worktree move', (New-VLiteS8LocalCommand 'image' 'x' 'git' @('-C', '<repository>', 'worktree', 'move', '<worktree>', '<repository>') 'cleanup'), 'runs git beyond the image checkout'),
        @($e3Two.plan, 'an image build in phase 2', (New-VLiteS8LocalCommand 'run' 'x' 'az' @('acr', 'run', '--registry', $e3Two.plan.image.registryId.Substring($e3Two.plan.image.registryId.LastIndexOf('/') + 1), '--resource-group', 'vlite-ha-test-20261126', '--subscription', $subscription, '--file', $script:VLiteS8ImageBuildTaskPath, '.') 'acr-build'), 'runs az beyond'),
        @($e3Two.plan, 'a PUT to a case variant of an owned ID', (New-VLiteS8ArmCommand 'run' 'x' 'PUT' ($e3IdPath.Substring(0, $e3IdPath.IndexOf('?')).ToUpperInvariant() + $e3IdPath.Substring($e3IdPath.IndexOf('?'))) 'create' $e3Body), 'writes beyond'),
        @($e3Two.plan, 'another program', (New-VLiteS8LocalCommand 'run' 'x' 'curl' @('https://management.azure.com/') 'x'), 'unknown program'),
        @($phase1Plan, 'the tool in phase 1', (New-VLiteS8LocalCommand 'image' 'x' $e3Two.plan.tools.vliteServer.path @('gateway-keygen') 'keygen'), 'unknown program'),
        @($e3Two.plan, 'the tool beyond keygen', (New-VLiteS8LocalCommand 'run' 'x' $e3Two.plan.tools.vliteServer.path @('authority', 'init') 'x'), 'more than keygen'),
        # h-wiring: the evidence container takes only create-only PUTs and GETs of objects named by their SHA-256 and the
        # GET of its reserved name; the storage token is phase 2's, on the S8 subscription; the binding's query is its
        # job's.
        @($e3Two.plan, 'a publish to another container', (& { $c = New-VLiteS8UrlCommand 'run' 'x' 'PUT' "https://$hwAccount.blob.core.windows.net/s8-data/objects/<raw-sha256>" 'publish'; $c.headers = @{ 'If-None-Match' = '*' }; $c }), 'reaches beyond the run''s evidence container'),
        @($e3Two.plan, 'a publish to another account', (& { $c = New-VLiteS8UrlCommand 'run' 'x' 'PUT' "https://vhas8000000000000.blob.core.windows.net/s8-evidence/objects/<raw-sha256>" 'publish'; $c.headers = @{ 'If-None-Match' = '*' }; $c }), 'reaches beyond the run''s evidence container'),
        @($e3Two.plan, 'a publish that is not create-only', (New-VLiteS8UrlCommand 'run' 'x' 'PUT' "$hwUrl`objects/<raw-sha256>" 'publish'), 'reaches beyond the run''s evidence container'),
        @($e3Two.plan, 'a publish that also matches', (& { $c = New-VLiteS8UrlCommand 'run' 'x' 'PUT' "$hwUrl`objects/<raw-sha256>" 'publish'; $c.headers = @{ 'If-None-Match' = '*'; 'If-Match' = '*' }; $c }), 'reaches beyond the run''s evidence container'),
        @($e3Two.plan, 'a publish of the reserved name', (& { $c = New-VLiteS8UrlCommand 'run' 'x' 'PUT' "$hwUrl$hwReadyName" 'publish'; $c.headers = @{ 'If-None-Match' = '*' }; $c }), 'reaches beyond the run''s evidence container'),
        @($e3Two.plan, 'a GET of another evidence name', (New-VLiteS8UrlCommand 'run' 'x' 'GET' "$hwUrl`objects/listing" 'readback'), 'reaches beyond the run''s evidence container'),
        @($e3Two.plan, 'a DELETE of an evidence object', (New-VLiteS8UrlCommand 'cleanup' 'x' 'DELETE' "$hwUrl`objects/<raw-sha256>" 'delete'), 'reaches beyond the run''s evidence container'),
        @($e3Two.plan, 'an evidence read with a body', (& { $c = New-VLiteS8UrlCommand 'run' 'x' 'GET' "$hwUrl$hwReadyName" 'ready'; $c.body = $e3Body; $c }), 'reaches beyond the run''s evidence container'),
        @($phase1Plan, 'the readiness GET in phase 1', (New-VLiteS8UrlCommand 'image' 'x' 'GET' "$hwUrl$hwReadyName" 'ready'), 'reaches beyond the run''s evidence container'),
        @($e3Two.plan, 'the binding query of another job', (New-VLiteS8UrlCommand 'run' 'x' 'GET' $hwLogPlanned[2].url.Replace("vha-s8-$runId-drv-binding", "vha-s8-$runId-drv-seed") 'log-query'), 'queries beyond the run''s Log Analytics workspace'),
        @($e3Two.plan, 'the probe query as the binding''s', (New-VLiteS8UrlCommand 'run' 'x' 'GET' $hwLogPlanned[1].url.Replace("vha-s8-$runId-drv%27", "vha-s8-$runId-drv-binding%27") 'log-query'), 'queries beyond the run''s Log Analytics workspace'),
        @($e3Two.plan, 'a storage token on the CLI default subscription', (New-VLiteS8LocalCommand 'run' 'x' 'az' @('account', 'get-access-token', '--resource', 'https://storage.azure.com/', '--query', 'accessToken', '--output', 'tsv', '--only-show-errors') 'evidence-token'), 'runs az beyond'),
        @($phase1Plan, 'a storage token in phase 1', (New-VLiteS8LocalCommand 'image' 'x' 'az' (Get-VLiteS8EvidenceTokenArguments) 'evidence-token'), 'runs az beyond'),
        # Decision 41 (W6): a request goes only to its planned (step, n)'s fixed locator, create-only, and a start only to
        # a planned job.
        @($e3Two.plan, 'a request past its step''s pool', (& { $c = New-VLiteS8UrlCommand 'request' 'x' 'PUT' "$($hwUrl)requests/v1/d9/2.json" 'request'; $c.headers = @{ 'If-None-Match' = '*' }; $c }), 'reaches beyond the run''s evidence container'),
        @($e3Two.plan, 'a request that is not create-only', (New-VLiteS8UrlCommand 'request' 'x' 'PUT' "$($hwUrl)requests/v1/d9/0.json" 'request'), 'reaches beyond the run''s evidence container'),
        @($e3Two.plan, 'a read of the product''s consumed marker', (New-VLiteS8UrlCommand 'request' 'x' 'GET' "$($hwUrl)requests/v1/consumed/d9/0.json" 'readback'), 'reaches beyond the run''s evidence container'),
        @($e3Two.plan, 'a start past a step''s pool', (New-VLiteS8ArmCommand 'request' 'x' 'POST' "$provider/Microsoft.App/jobs/vha-s8-$runId-drv-d9-2/start?api-version=2024-03-01" 'start'), "starts beyond the run's driver step jobs"),
        @($phase1Plan, 'a request in phase 1', (& { $c = New-VLiteS8UrlCommand 'image' 'x' 'PUT' "$($hwUrl)requests/v1/d9/0.json" 'request'; $c.headers = @{ 'If-None-Match' = '*' }; $c }), 'reaches beyond the run''s evidence container')
    )) {
        $e3Base = if ($case[0].phase -ceq 'image') { $e3ImageCommands } else { $e3TwoCommands }
        Refuses { Assert-VLiteS8CommandScope $case[0] (@($e3Base) + @($case[2])) } $case[3]
    }
    Refuses { Assert-VLiteS8CommandScope $e3Two.plan (@($e3TwoCommands) + @('GET /')) } 'must be commands'
    # Plan lists nothing when its list fails the scope check, for both manifest kinds. Plan checks createdAt first, and this
    # block runs long after both manifests were stamped (batch 73: a 5.1 run refused $imageInputs here as stale after
    # 3,787 s), so each probe takes a fresh copy.
    $e3Scope = ${function:Assert-VLiteS8CommandScope}
    try {
        ${function:Assert-VLiteS8CommandScope} = { param($Plan, $Commands) throw "scope probe: $(@($Commands).Count) commands" }
        foreach ($e3Probe in @((Copy-FreshManifest $e3Manifest), (Copy-FreshManifest $imageInputs))) {
            $e3Refused = Invoke-VLiteS8Qualification Plan $e3Probe $scratch $local { throw 'Plan must not call Azure' }
            Assert ($e3Refused.status -ceq 'S8_REFUSED' -and -not $e3Refused.Contains('commands') -and -not $e3Refused.Contains('plan') -and
                -not $e3Refused.Contains('scenarios') -and -not $e3Refused.Contains('rehearsal') -and -not $e3Refused.Contains('campaign') -and
                ($e3Refused.reasons -join ';') -cmatch '^scope probe: [1-9][0-9]* commands$') "Plan ($($e3Probe.schema)) listed commands that failed its scope check: $($e3Refused.reasons -join '; ')"
        }
        # R2c: nor when only the rehearsal's own requests fail theirs.
        ${function:Assert-VLiteS8CommandScope} = { param($Plan, $Commands, [switch]$Rehearsal) if ($Rehearsal) { throw "rehearsal scope probe: $(@($Commands).Count) commands" } }
        $e3Refused = Invoke-VLiteS8Qualification Plan (Copy-FreshManifest $e3Manifest) $scratch $local { throw 'Plan must not call Azure' }
        Assert ($e3Refused.status -ceq 'S8_REFUSED' -and -not $e3Refused.Contains('commands') -and -not $e3Refused.Contains('plan') -and
            -not $e3Refused.Contains('rehearsal') -and -not $e3Refused.Contains('campaign') -and
            ($e3Refused.reasons -join ';') -ceq "rehearsal scope probe: $($e3Rehearsal.Count) commands") "Plan listed a rehearsal that failed its scope check: $($e3Refused.reasons -join '; ')"
        # Batch 73: nor when only the campaign's own requests fail theirs.
        ${function:Assert-VLiteS8CommandScope} = { param($Plan, $Commands, [switch]$Rehearsal, [switch]$Campaign) if ($Campaign) { throw "campaign scope probe: $(@($Commands).Count) commands" } }
        $e3Refused = Invoke-VLiteS8Qualification Plan (Copy-FreshManifest $e3Manifest) $scratch $local { throw 'Plan must not call Azure' }
        Assert ($e3Refused.status -ceq 'S8_REFUSED' -and -not $e3Refused.Contains('commands') -and -not $e3Refused.Contains('plan') -and
            -not $e3Refused.Contains('scenarios') -and -not $e3Refused.Contains('rehearsal') -and -not $e3Refused.Contains('campaign') -and
            ($e3Refused.reasons -join ';') -ceq "campaign scope probe: $($e3Campaign.Count) commands") "Plan listed a campaign that failed its scope check: $($e3Refused.reasons -join '; ')"
    } finally { ${function:Assert-VLiteS8CommandScope} = $e3Scope }
    # Phase 2 refuses before any Azure call on bad inputs, an existing ledger, no baseline or a
    # failed keygen; without the run ACR it stops at the start check, having only read. None of
    # them asks who the run actor is: that comes after the start check (decision 36 item 6), and
    # none queries the workspace: the LA preflight comes after that. Without the producer policy
    # approval the live run refuses first (h-wiring D4); the other cases are rehearsals.
    foreach ($case in @(
        @('stale inputs', @{ Inputs = (& { $m = Copy-Doc $e3Manifest; $m.createdAt = [DateTimeOffset]::UtcNow.AddHours(-2).ToString('o'); $m }) }, @{}, 'createdAt stale/future', 0),
        @('an existing ledger', @{ LedgerPath = $e3LedgerTwo }, @{}, 'the ledger file already exists; phase 2 never replaces one', 0),
        @('no baseline', @{ BaselinePath = (Join-Path $scratch 'e3-missing-baseline.json') }, @{}, 'missing baseline file', 0),
        # The capacity rows ruling: a w0 row without its terms, or one the record can't budget, refuses before keygen.
        @('a w0 row without capacity terms', @{ CapacityRows = { Get-VLiteS8CapacityRows { , @([ordered]@{ id = 'S8-04'; disposition = 'live'; uses = @('w0'); capacity = $null }) } } }, @{},
            ('(?-i)\A' + [regex]::Escape($script:VLiteS8CapacityRowsUndeclared) + '\z'), 0),
        @('a w0 row the record cannot budget', @{ CapacityRows = $hwOverRows }, @{},
            '(?-i)\Aconfigurations\.capacity must budget every w0 row of the scenario table \(section 8\): s8_capacity_refused: writer row budget\z', 0),
        @('a failed keygen', @{}, @{ exit = 2 }, 'gateway-keygen failed \(exit 2\)', 1),
        @('no run ACR', @{}, @{}, 'phase 2 needs the run ACR from phase 1', 1),
        @('no producer policy approval', @{ AllowNoProducerPolicy = $false }, @{}, ('(?-i)\A' + [regex]::Escape($script:VLiteS8NoPolicyStart) + '\z'), 0),
        @('a policy approval before the document lands', @{ AllowNoProducerPolicy = $false
            Inputs = (& { $m = Copy-Doc $e3Manifest; $m.producerPolicyApproval = @{ path = $script:VLiteS8ProducerPolicyPath; sha256 = ('a' * 64); commit = $policyRootCommit }; $m }) }, @{},
            '(?-i)\AproducerPolicyApproval\.path is not a document at producerPolicyApproval\.commit\z', 0)
    )) {
        $arm = New-VLiteS8FakeArm
        $ledgerPath = Join-Path $scratch ('e3-refused-' + [guid]::NewGuid().ToString('N') + '.jsonl')
        $probed = [Collections.Generic.List[string]]::new()
        $world = New-HwWorld $arm
        $parameters = @{ Inputs = $e3Manifest; InputRoot = $scratch; LocalState = $local; LedgerPath = $ledgerPath; BaselinePath = $e3Paths.BaselinePath
            PrivateRoot = $d3Private; KeygenRunner = $d3Runner; ActorProbe = { $probed.Add('probe'); [ordered]@{ objectId = $runActor.objectId; directoryId = $runActorDirectory } }.GetNewClosure()
            Transport = (New-VLiteS8ArmTransport -Send $arm.Send -OwnedIds $postOwned -RunTokens @($runId) -Sleep { param($Seconds) } -PollSeconds 1 -DeadlineSeconds 10)
            Senders = $world.Seams.Senders; Clock = $world.Seams.Clock; Sleep = $world.Seams.Sleep; AllowNoProducerPolicy = $true }
        foreach ($key in @($case[1].Keys)) { $parameters[$key] = $case[1][$key] }
        $script:D3Change = $case[2]
        $script:D3Calls.Clear()
        Refuses { Invoke-VLiteS8PhaseTwo @parameters } $case[3]
        Assert ($script:D3Calls.Count -eq $case[4] -and @($arm.Requests | Where-Object { $_.method -cne 'GET' }).Count -eq 0 -and
            ($case[0] -ceq 'no run ACR' -or $arm.Requests.Count -eq 0) -and -not (Test-Path -LiteralPath $ledgerPath)) "Phase 2 ($($case[0])) called Azure, wrote or ledgered before refusing"
        Assert (@(Get-ChildItem -LiteralPath $d3Private -Force).Count -eq 0) "Phase 2 ($($case[0])) left keygen files"
        Assert ($probed.Count -eq 0 -and $world.State.LogUrls.Count -eq 0) "Phase 2 ($($case[0])) asked for the run actor, or queried the workspace, before its start check passed"
    }
    $script:D3Change = @{}
    # Slice E4: Plan prints the scenario table after the command list, for phase 2 only, with this
    # run's exact fault actions. s8-scenarios.test.ps1 tests the table itself.
    $e4Table = @($e3TwoPlan.scenarios)
    Assert ((ConvertTo-VLiteS8Canonical $e4Table) -ceq (ConvertTo-VLiteS8Canonical (Get-VLiteS8ScenarioTable $e3TwoPlan.plan))) 'Plan printed another table than the plan''s'
    Assert (-not $e3ImagePlan.Contains('scenarios') -and @(Format-VLiteS8Result $e3ImagePlan).Count -eq 6) 'Phase 1''s plan prints a scenario table'
    $e4Fault = "$($appId.w0)/revisions/<revision>"
    Assert ((@(@($e4Table | Where-Object { $_.id -ceq 'S8-01' })[0].actions | ForEach-Object { "$($_.method) $($_.path)" }) -join "`n") -ceq (@(
        "POST $e4Fault/restart?api-version=2024-03-01", "POST $e4Fault/restart?api-version=2024-03-01", "POST $e4Fault/restart?api-version=2024-03-01",
        "POST $e4Fault/deactivate?api-version=2024-03-01", "POST $e4Fault/activate?api-version=2024-03-01") -join "`n")) 'Plan''s S8-01 faults are not restart x3, then deactivate and activate, on this run''s w0'
    # Plan refuses, printing nothing, when its table breaks an invariant or a fault leaves the run.
    $e4Scenarios = ${function:Get-VLiteS8Scenarios}
    $e4Actions = ${function:Get-VLiteS8FaultActions}
    try {
        ${function:Get-VLiteS8Scenarios} = { $all = & $e4Scenarios; ,@($all | Where-Object { $_.id -cne 'S8-13' }) }
        $e4Refused = Invoke-VLiteS8Qualification Plan $e3Manifest $scratch $local { throw 'Plan must not call Azure' }
        Assert ($e4Refused.status -ceq 'S8_REFUSED' -and -not $e4Refused.Contains('plan') -and -not $e4Refused.Contains('commands') -and
            -not $e4Refused.Contains('scenarios') -and ($e4Refused.reasons -join ';') -cmatch 'no row for S8-13') "Plan printed a table without S8-13: $($e4Refused.reasons -join '; ')"
        ${function:Get-VLiteS8Scenarios} = $e4Scenarios
        ${function:Get-VLiteS8FaultActions} = { param($Plan, $Fault) [ordered]@{ method = 'POST'; path = "$jobId/revisions/<revision>/restart?api-version=2024-03-01" } }
        $e4Refused = Invoke-VLiteS8Qualification Plan $e3Manifest $scratch $local { throw 'Plan must not call Azure' }
        Assert ($e4Refused.status -ceq 'S8_REFUSED' -and -not $e4Refused.Contains('scenarios') -and ($e4Refused.reasons -join ';') -cmatch 'reaches beyond w0 and gw of this run') "Plan printed a fault on the driver job: $($e4Refused.reasons -join '; ')"
    } finally {
        ${function:Get-VLiteS8Scenarios} = $e4Scenarios
        ${function:Get-VLiteS8FaultActions} = $e4Actions
    }
    # h-wiring steps 4 to 6 stop phase 2 with their pinned messages. A stop leaves only Confirmed or Absent operations,
    # so the run's normal cleanup removes it and postflight finds the group as phase 1 left it: the run reruns cleanly.
    # Test-VLiteS8Inputs admits inputs up to one hour old. Under load this suite outlasts that on Windows PowerShell 5.1
    # (b22f9379's run there refused a late ValidateInputs as stale after 3694 s), so each long section that runs or
    # validates phase 2 again measures the hour from its own start; the mutation cases test staleness itself.
    function Update-HwCreatedAt([object[]]$Inputs) { foreach ($document in $Inputs) { $document.createdAt = [DateTimeOffset]::UtcNow.ToString('o') } }
    Update-HwCreatedAt @($e3Manifest)
    # Each case runs on a fresh fake ARM holding phase 1's run ACR.
    $hwImport = $e3TwoPlan.plan.imports[$registryId]
    $hwAcrTags = @{ vliteMeasurementOperation = $hwImport.operationId; vliteMeasurementPlan = $hwImport.planSha256; vliteMeasurementBody = $hwImport.bodySha256 }
    foreach ($key in @($hwImport.tagsExpected.Keys)) { $hwAcrTags[$key] = $hwImport.tagsExpected[$key] }
    $hwStepJobs = "$provider/Microsoft.App/jobs/vha-s8-$runId-drv-*"
    function Invoke-HwStop([string]$Label, [scriptblock]$Change, [string]$Message, $Inputs = $e3Manifest, [switch]$Live, [scriptblock]$Restore = { param($Arm, $World) },
        [int]$PollSeconds = 1, [scriptblock]$Gate = $null) {
        $arm = New-VLiteS8FakeArm
        Add-VLiteS8FakeArmItem $arm $registryId 'Microsoft.ContainerRegistry/registries' @{ name = "vhas8${runId}acr"; location = 'westus2'
            tags = $hwAcrTags; properties = @{ loginServer = $login } }
        $transport = New-VLiteS8ArmTransport -Send $arm.Send -OwnedIds $postOwned -RunTokens @($runId) -Sleep { param($Seconds) } -PollSeconds $PollSeconds -DeadlineSeconds (10 * $PollSeconds)
        $world = New-HwWorld $arm
        $null = & $Change $arm $world
        $ledgerPath = Join-Path $scratch ('hw-stop-' + [guid]::NewGuid().ToString('N') + '.jsonl')
        $result = @{}
        $seams = $world.Seams
        $script:D3Change = @{}
        # A live run has no rehearsal switch (h-wiring D4).
        $rehearsal = @{ AllowNoProducerPolicy = (-not $Live) }
        Refuses { Invoke-VLiteS8PhaseTwo -Inputs $Inputs -InputRoot $scratch -LocalState $local -Transport $transport -LedgerPath $ledgerPath `
                -BaselinePath $e3Paths.BaselinePath -PrivateRoot $d3Private -KeygenRunner $d3Runner -ActorProbe $runActorProbe @seams @rehearsal -Result $result `
                -StepGate $Gate } `
            ('(?-i)\A' + [regex]::Escape($Message) + '\z')
        $stopped = @($arm.Requests)
        Assert (@($result.ledger | Where-Object { $_.result -cnotin @('Confirmed', 'Absent') }).Count -eq 0 -and @(Get-ChildItem -LiteralPath $d3Private -Force).Count -eq 0) "Phase 2 ($Label) stopped with an unresolved operation, or left keygen files"
        $null = & $Restore $arm $world
        $preconditions = Copy-Doc $cleanup
        $preconditions.planSha256 = $result.plan.planSha256
        Remove-VLiteS8Run $result.plan $result.ledger $result.baseline $transport $preconditions (New-VLiteS8LedgerWriter $ledgerPath)
        $post = Invoke-VLiteS8Qualification Postflight $Inputs $scratch $local $transport -LedgerPath $ledgerPath -BaselinePath $e3Paths.BaselinePath
        Assert ($post.status -ceq 'S8_POSTFLIGHT_CLEAN' -and (ConvertTo-VLiteS8Canonical $post.postflight) -ceq '{"managedGroups":1,"resources":7,"roleAssignments":0,"tagged":0}') "Phase 2 ($Label) did not clean up to 7/0/1/0 after its stop: $($post.reasons -join '; ')"
        return @{ Arm = $arm; World = $world; Result = $result; Stopped = $stopped }
    }
    # Section 8 (F2d ruling 3): drv's capacity probe stops phase 2 before any writer exists, and the run's normal cleanup
    # follows. An execution that ends other than Succeeded, or not within drv's replicaTimeout plus 300 s, is not read;
    # an Unknown start is never replayed; a line that never appears is Pending after the read's bound.
    $hwNoApps = { param($Stop) @($Stop.Stopped | Where-Object { $_.method -ceq 'PUT' -and $_.path -clike '*/Microsoft.App/containerApps/*' }).Count -eq 0 }
    $hwProbeStarts = { param($Stop) @($Stop.Stopped | Where-Object { $_.method -ceq 'POST' -and $_.path -clike '*/start[?]*' }).Count }
    $hwStop = Invoke-HwStop 'a failed probe' { param($Arm, $World)
        $Arm.Hooks.Add(@{ method = 'POST'; path = "$jobId/start?*"; times = 1; action = { param($A) $A.ExecutionOutcome = 'Failed' } }) } $script:VLiteS8ProbeStop
    Assert ($hwStop.Result.writerImageProbe.status -ceq 'Failed' -and -not $hwStop.Result.writerImageProbe.Contains('read') -and -not $hwStop.Result.Contains('writerImageCapacity') -and
        @($hwStop.Result.ledger | Where-Object { $_.resourceId -ceq $jobId })[0].executionStatus -ceq 'Failed' -and $hwStop.World.State.LogUrls.Count -eq 1 -and
        (& $hwNoApps $hwStop) -and (& $hwProbeStarts $hwStop) -eq 1) 'Section 8: a failed probe was read, or phase 2 went on to the apps'
    $hwStop = Invoke-HwStop 'a probe that does not end' { param($Arm, $World) $Arm.ExecutionPolls = 100000 } $script:VLiteS8ProbeStop -PollSeconds 300
    Assert ($hwStop.Result.writerImageProbe.Contains('execution') -and -not $hwStop.Result.writerImageProbe.Contains('status') -and
        @($hwStop.Stopped | Where-Object { $_.path -clike "$jobId/executions/*" }).Count -eq 9 -and $hwStop.World.State.LogUrls.Count -eq 1 -and
        (& $hwNoApps $hwStop) -and (& $hwProbeStarts $hwStop) -eq 1) 'Section 8: the probe''s wait did not poll an unending execution to drv''s replicaTimeout plus 300 s, or phase 2 went on'
    $hwStop = Invoke-HwStop 'a probe whose start is Unknown' { param($Arm, $World)
        $Arm.Faults.Add(@{ method = 'POST'; path = "$jobId/start?*"; status = 500; body = '{"error":{"code":"InternalServerError"}}'; times = 1; apply = $true }) } `
        "drv's capacity probe job vha-s8-$runId-drv's start is Unknown (StartJob failed: HTTP 500 InternalServerError); it is never replayed, and phase 2 stops before any writer exists"
    Assert ((& $hwProbeStarts $hwStop) -eq 1 -and @($hwStop.Result.ledger | Where-Object { $_.resourceId -ceq $jobId })[0].executionStatus -ceq 'Dispatched' -and
        -not $hwStop.Result.writerImageProbe.Contains('execution') -and $hwStop.World.State.LogUrls.Count -eq 1 -and (& $hwNoApps $hwStop)) 'Section 8: an Unknown probe start was replayed, or not left Dispatched'
    $hwStop = Invoke-HwStop 'a probe whose line never appears' { param($Arm, $World) $World.State.ProbeLines = @() } $script:VLiteS8ProbePending
    Assert ($hwStop.Result.writerImageProbe.status -ceq 'Succeeded' -and $hwStop.Result.writerImageProbe.read.status -ceq 'Pending' -and
        $hwStop.Result.writerImageProbe.read.attempts -eq 60 -and -not $hwStop.Result.writerImageProbe.Contains('line') -and -not $hwStop.Result.Contains('writerImageCapacity') -and
        $hwStop.World.State.LogUrls.Count -eq 61 -and (& $hwNoApps $hwStop)) 'Section 8: a probe line that never appears did not stop phase 2 as Pending after the read''s bound'
    Assert ($script:VLiteS8ProbeStop -ceq 'drv''s capacity probe did not end Succeeded within drv''s replicaTimeout plus 300 s (section 8, F2d ruling 3); its output is not read, and phase 2 stops before any writer exists' -and
        $script:VLiteS8ProbePending -ceq 'drv''s capacity probe line was not in the workspace within the read''s bound (section 8); phase 2 stops before any writer exists') 'The probe''s stops changed'
    # The capacity rows ruling: undeclared writer rows, or a record that misses a row's budget, refuse in phase 2's
    # validation before any Azure call (the refusal cases above); generation's own check is the cases after the probe's.
    Assert ($script:VLiteS8CapacityRowsUndeclared -ceq 'a live or refusal row that runs w0 declares no capacity terms (S, planned snapshots and checkpoints and failed appends, section 8), so no capacity budget exists and none is assumed; no writer is created') 'The rows blocker changed'
    # D2: a grant that never takes effect is 40 GETs of the reserved name 15 s apart, then the pinned stop: nothing is
    # published and no step job is created.
    $hwStop = Invoke-HwStop 'the evidence grant never takes effect' { param($Arm, $World)
        for ($i = 0; $i -lt 40; $i++) { $World.State.Ready.Enqueue(@{ Status = 403; Code = 'AuthorizationPermissionMismatch' }) } } $script:VLiteS8EvidenceNotReady
    Assert ($hwStop.World.State.Evidence.Count -eq 40 -and @($hwStop.World.State.Evidence | Where-Object { $_ -cne "GET $hwUrl$hwReadyName" }).Count -eq 0 -and
        (@($hwStop.World.State.Sleeps) -join ',') -ceq ((@(15) * 39) -join ',') -and $hwStop.World.State.LogUrls.Count -eq 2 -and
        -not $hwStop.Result.Contains('evidenceReady') -and -not $hwStop.Result.Contains('preflightEvidence') -and $hwStop.Result.Contains('secrets') -and
        $null -eq $hwStop.Result.writerImageCapacity.file -and $null -eq $hwStop.Result.writerImageCapacity.approved_record -and
        @($hwStop.Stopped | Where-Object { $_.method -cne 'GET' -and $_.path -clike $hwStepJobs }).Count -eq 0) 'D2: the readiness stop is not 40 GETs 15 s apart, before any publish or step job'
    Assert ($script:VLiteS8EvidenceNotReady -ceq 'the run actor''s grant on the evidence container did not take effect within 40 GETs 15 s apart (h-wiring D2); phase 2 stops, and cleanup removes the run') 'The readiness stop changed'
    # A 200 on the reserved all-zero name is a foreign object in the run's container: the store's refusal, at once.
    $hwStop = Invoke-HwStop 'a foreign object on the reserved name' { param($Arm, $World) $World.State.Ready.Enqueue(@{ Status = 200; Code = '' }) } 's8_evidence_refused: foreign-object'
    Assert ($hwStop.World.State.Evidence.Count -eq 1 -and $hwStop.World.State.Sleeps.Count -eq 0 -and -not $hwStop.Result.Contains('preflightEvidence')) 'D2: a foreign object on the reserved name did not refuse at its first GET'
    # D1: a buffered object that does not read back as the result recorded it, at the publisher's readback or at packet
    # B's read, is the pinned refusal; the result keeps no reference, so nothing is retained under a provisional revision.
    foreach ($case in @(@('the publisher''s readback', 1, 3), @('packet B''s read', 2, 4))) {
        $hwGet = $case[1]
        $hwStop = Invoke-HwStop "a preflight object changed at $($case[0])" { param($Arm, $World)
            $World.State.Tamper = { param($Url, $Bytes, $Count) if ($Count -eq $hwGet) { $Bytes[$Bytes.Length - 1] = $Bytes[$Bytes.Length - 1] -bxor 1 }; , $Bytes }.GetNewClosure() } $script:VLiteS8PreflightEvidenceRefusal
        Assert ($hwStop.World.State.Evidence.Count -eq $case[2] -and $hwStop.Result.Contains('evidenceReady') -and -not $hwStop.Result.Contains('preflightEvidence') -and
            -not $hwStop.Result.Contains('drvGrants') -and @($hwStop.Stopped | Where-Object { $_.method -cne 'GET' -and $_.path -clike $hwStepJobs }).Count -eq 0) "D1: a changed object at $($case[0]) did not stop phase 2 at that object, before the seed"
    }
    Assert ($script:VLiteS8PreflightEvidenceRefusal -ceq 'the LA preflight''s evidence does not read back as the SHA-256 the phase-2 result recorded (h-wiring D1); phase 2 stops') 'The D1 refusal changed'
    # Section 8: so is a capacity object, after the preflight's five: the approved record changed at its publisher's
    # readback or at packet B's read; the capacity record keeps no reference.
    $hwRecordSha = $e3Manifest.configurations.capacity.sha256
    foreach ($case in @(@('the publisher''s readback', 1, 18), @('packet B''s read', 2, 19))) {
        $hwGet = $case[1]
        $hwStop = Invoke-HwStop "the approved record changed at $($case[0])" { param($Arm, $World)
            $World.State.Tamper = { param($Url, $Bytes, $Count)
                if ($Count -eq $hwGet -and $Url.EndsWith($hwRecordSha, [StringComparison]::Ordinal)) { $Bytes[$Bytes.Length - 1] = $Bytes[$Bytes.Length - 1] -bxor 1 }; , $Bytes }.GetNewClosure() } $script:VLiteS8CapacityEvidenceRefusal
        Assert ($hwStop.World.State.Evidence.Count -eq $case[2] -and $hwStop.World.State.Evidence[16] -ceq "PUT $hwUrl`objects/$hwRecordSha" -and
            $hwStop.Result.Contains('preflightEvidence') -and $null -eq $hwStop.Result.writerImageCapacity.approved_record -and $null -eq $hwStop.Result.writerImageCapacity.file -and
            -not $hwStop.Result.Contains('drvGrants') -and @($hwStop.Stopped | Where-Object { $_.method -cne 'GET' -and $_.path -clike $hwStepJobs }).Count -eq 0) "Section 8: the approved record changed at $($case[0]) did not stop phase 2 at that object, before the seed"
    }
    Assert ($script:VLiteS8CapacityEvidenceRefusal -ceq 'the capacity evidence does not read back as the SHA-256 phase 2 generated it with (section 8); phase 2 stops') 'The capacity evidence refusal changed'
    # D2 and D3: a seed execution that does not end Succeeded stops the run after the step deleted its job, with the one
    # pinned message naming drv's grants: its output is never read, so a 403 cannot be told apart. No binding job runs.
    $hwStop = Invoke-HwStop 'a failed seed' { param($Arm, $World)
        $Arm.Hooks.Add(@{ method = 'POST'; path = "$e3SeedJob/start?*"; times = 1; action = { param($A) $A.ExecutionOutcome = 'Failed' } }) } $script:VLiteS8SeedStop
    $hwSeedRecord = @($hwStop.Result.ledger | Where-Object { $_.resourceId -ceq $e3SeedJob })
    Assert ($hwStop.Result.seed.status -ceq 'Failed' -and -not $hwStop.Result.seed.Contains('output') -and -not $hwStop.Result.Contains('binding') -and
        $hwSeedRecord.Count -eq 1 -and $hwSeedRecord[0].result -ceq 'Absent' -and $hwSeedRecord[0].executionStatus -ceq 'Failed' -and
        @($hwStop.Stopped | Where-Object { $_.path -clike "$e3BindingJob[?/]*" }).Count -eq 0 -and $hwStop.World.State.LogUrls.Count -eq 2) 'The seed stop did not come after its job''s delete, or read its output, or ran the binding'
    Assert ($script:VLiteS8SeedStop.Contains('drv archive grants not yet effective')) 'The seed stop does not name drv''s grants'
    # The binding is the seed's check: an execution that does not end Succeeded, or lines that never appear, stop the run
    # before the checkpoint; a Failed binding's output is not read.
    $hwStop = Invoke-HwStop 'a failed binding' { param($Arm, $World)
        $Arm.Hooks.Add(@{ method = 'POST'; path = "$e3BindingJob/start?*"; times = 1; action = { param($A) $A.ExecutionOutcome = 'Failed' } }) } $script:VLiteS8BindingStop
    Assert ($hwStop.Result.seed.status -ceq 'Succeeded' -and $hwStop.Result.binding.status -ceq 'Failed' -and $null -eq $hwStop.Result.binding.output -and
        $hwStop.World.State.LogUrls.Count -eq 2 -and -not $hwStop.Result.Contains('product') -and -not $hwStop.Result.Contains('control') -and
        @($hwStop.Stopped | Where-Object { $_.path -clike "$e3ControlJob[?/]*" }).Count -eq 0) 'A failed binding did not stop phase 2 before the control step, or its output was read'
    $hwStop = Invoke-HwStop 'a binding whose lines never appear' { param($Arm, $World) $World.State.BindingLines = @() } $script:VLiteS8BindingPending
    Assert ($hwStop.Result.binding.status -ceq 'Succeeded' -and $hwStop.Result.binding.output.status -ceq 'Pending' -and $hwStop.Result.binding.output.lines.Count -eq 0 -and
        $hwStop.World.State.LogUrls.Count -eq 62 -and -not $hwStop.Result.Contains('product')) 'Lines that never appear did not stop phase 2 as Pending after the read''s bound'
    # N5: a control step whose execution does not end Succeeded (control-state publish created no generation 1) stops the
    # run after the step deleted its job, before any request step's job; its output is never read.
    $hwStop = Invoke-HwStop 'a failed control step' { param($Arm, $World)
        $Arm.Hooks.Add(@{ method = 'POST'; path = "$e3ControlJob/start?*"; times = 1; action = { param($A) $A.ExecutionOutcome = 'Failed' } }) } $script:VLiteS8ControlStop
    $hwControlRecord = @($hwStop.Result.ledger | Where-Object { $_.resourceId -ceq $e3ControlJob })
    Assert ($hwStop.Result.binding.status -ceq 'Succeeded' -and $hwStop.Result.Contains('product') -and $hwStop.Result.control.status -ceq 'Failed' -and
        -not $hwStop.Result.control.Contains('output') -and -not $hwStop.Result.Contains('requestJobs') -and
        $hwControlRecord.Count -eq 1 -and $hwControlRecord[0].result -ceq 'Absent' -and $hwControlRecord[0].executionStatus -ceq 'Failed' -and
        @($hwStop.Stopped | Where-Object { $_.method -ceq 'PUT' -and $_.path -clike "$provider/Microsoft.App/jobs/vha-s8-$runId-drv-*-[0-9][?]*" }).Count -eq 0 -and
        $hwStop.World.State.LogUrls.Count -eq 3) 'A failed control step did not stop phase 2 after its job''s delete and before the request steps'' jobs, or its output was read'
    Assert ($script:VLiteS8ControlStop -ceq 'the control step''s execution did not end Succeeded: control-state publish did not create generation 1 of the run''s control state, and its output is never read (N5); phase 2 stops before the checkpoint') 'The control step''s stop changed'
    # Batch 73: a report step whose execution does not end Succeeded (transfer-report refused, exit 1) stops the run after
    # the step deleted its job, before any request step's job, and its output is never read. A line that never appears is
    # Pending after the read's bound, and a line that is not this run's stops at its first mismatching member, its read
    # retained. None of them keeps a transferReport.
    $hwStop = Invoke-HwStop 'a failed report step' { param($Arm, $World)
        $Arm.Hooks.Add(@{ method = 'POST'; path = "$e3ReportJob/start?*"; times = 1; action = { param($A) $A.ExecutionOutcome = 'Failed' } }) } $script:VLiteS8ReportStop
    $hwReportRecord = @($hwStop.Result.ledger | Where-Object { $_.resourceId -ceq $e3ReportJob })
    Assert ($hwStop.Result.control.status -ceq 'Succeeded' -and $hwStop.Result.report.status -ceq 'Failed' -and $hwStop.Result.report.Contains('output') -and
        $null -eq $hwStop.Result.report.output -and -not $hwStop.Result.Contains('transferReport') -and -not $hwStop.Result.Contains('requestJobs') -and
        $hwReportRecord.Count -eq 1 -and $hwReportRecord[0].result -ceq 'Absent' -and $hwReportRecord[0].executionStatus -ceq 'Failed' -and
        @($hwStop.Stopped | Where-Object { $_.method -ceq 'PUT' -and $_.path -clike "$provider/Microsoft.App/jobs/vha-s8-$runId-drv-*-[0-9][?]*" }).Count -eq 0 -and
        $hwStop.World.State.LogUrls.Count -eq 3 -and $hwStop.World.State.Evidence.Count -eq 29) 'A failed report step did not stop phase 2 after its job''s delete and before the request steps'' jobs, or its output was read or kept'
    $hwStop = Invoke-HwStop 'a report whose line never appears' { param($Arm, $World) $World.State.ReportLines = @() } $script:VLiteS8ReportPending
    Assert ($hwStop.Result.report.status -ceq 'Succeeded' -and $hwStop.Result.report.output.status -ceq 'Pending' -and $hwStop.Result.report.output.lines.Count -eq 0 -and
        $hwStop.World.State.LogUrls.Count -eq 63 -and -not $hwStop.Result.Contains('transferReport') -and -not $hwStop.Result.Contains('requestJobs')) 'A report line that never appears did not stop phase 2 as Pending after the read''s bound'
    $hwOtherTenantLine = New-HwReportLine { param($v) $v.tenant_id = 'cd' * 16 }
    $hwStop = Invoke-HwStop 'a report for another tenant' { param($Arm, $World) $World.State.ReportLines = @($hwOtherTenantLine) } ($hwMismatch -f 'tenant_id')
    $hwOtherTenantBytes = [Convert]::ToBase64String($utf8.GetBytes($hwOtherTenantLine))
    Assert ($hwStop.Result.report.status -ceq 'Succeeded' -and $hwStop.Result.report.output.status -ceq 'Found' -and -not $hwStop.Result.Contains('transferReport') -and
        -not $hwStop.Result.Contains('requestJobs') -and $hwStop.World.State.Evidence.Count -eq 33 -and
        @($hwStop.World.State.Blobs.Values | Where-Object { [Convert]::ToBase64String($_.Bytes) -ceq $hwOtherTenantBytes }).Count -eq 0 -and
        @($hwStop.Stopped | Where-Object { $_.method -ceq 'PUT' -and $_.path -clike "$provider/Microsoft.App/jobs/vha-s8-$runId-drv-*-[0-9][?]*" }).Count -eq 0) 'A report for another tenant was kept, or phase 2 went on to the request steps'' jobs'
    Assert ($script:VLiteS8ReportStop -ceq 'the report step''s execution did not end Succeeded: transfer-report refused or failed, and its output is never read (S5 amendment A); phase 2 stops before the checkpoint' -and
        $script:VLiteS8ReportPending -ceq 'the report step''s marker line was not in the workspace within the read''s bound; phase 2 stops before the checkpoint') 'The report step''s stops changed'
    # h-wiring D6: an identity whose fresh readback names another principal or client ID, or that cannot be read, stops
    # phase 2 at the checkpoint with the pinned message, after the identities before it were retained; nothing after it
    # is retained. The fault is set when the binding job is deleted, so only the checkpoint's GET sees it, and the
    # identity is put back before cleanup.
    $hwOther = New-VLiteS8Guid 'fixture-other-principal'
    $hwOtherId = $identityId.w0
    $hwDeadline = $script:VLiteS8BodyDeadlineError
    $hwThrow = { param($B) throw $hwDeadline }.GetNewClosure()
    $hwSaved = @{}
    foreach ($case in @(
        @('gw''s client ID changed', $identityId.gw, 'clientId', 37),
        @('drv''s principal ID changed', $identityId.drv, 'principalId', 39),
        @('gw''s read names w0', $identityId.gw, 'id', 37),
        @('w0 unreadable', $identityId.w0, 'fault', 35),
        @('w0''s body past its deadline', $identityId.w0, 'deadline', 35)
    )) {
        $hwId = $case[1]
        $hwField = $case[2]
        $hwAction = switch -CaseSensitive ($hwField) {
            'fault' { { param($A) $A.Faults.Add(@{ method = 'GET'; path = "$hwId`?*"; status = 404; body = '{"error":{"code":"ResourceNotFound"}}'; times = 1 }) }.GetNewClosure() }
            'deadline' { { param($A) $A.Hooks.Add(@{ method = 'GET'; path = "$hwId`?*"; times = 1; after = $true; action = $hwThrow }) }.GetNewClosure() }
            # A 200 that names the ledgered principal and client IDs under another identity's ID.
            'id' { { param($A) $p = $A.Items[$hwId].doc.properties; $A.Faults.Add(@{ method = 'GET'; path = "$hwId`?*"; status = 200; times = 1
                        body = '{"id":"' + $hwOtherId + '","properties":{"clientId":"' + $p.clientId + '","principalId":"' + $p.principalId + '"}}' }) }.GetNewClosure() }
            default { { param($A) $hwSaved.value = $A.Items[$hwId].doc.properties[$hwField]; $A.Items[$hwId].doc.properties[$hwField] = $hwOther }.GetNewClosure() }
        }
        $hwStop = Invoke-HwStop "D6: $($case[0])" { param($Arm, $World)
            $Arm.Hooks.Add(@{ method = 'DELETE'; path = "$e3BindingJob`?*"; times = 1; after = $true; action = $hwAction }) } $script:VLiteS8IncarnationRefusal `
            -Restore { param($Arm, $World) if ($hwField -cin @('clientId', 'principalId')) { $Arm.Items[$hwId].doc.properties[$hwField] = $hwSaved.value } }
        Assert ($hwStop.Result.binding.status -ceq 'Succeeded' -and -not $hwStop.Result.Contains('checkpoint') -and $hwStop.World.State.Evidence.Count -eq $case[3] -and
            $hwStop.Stopped[-1].method -ceq 'GET' -and $hwStop.Stopped[-1].path -clike "$hwId`?*") "D6 ($($case[0])) did not stop phase 2 at that identity's fresh read, with the identities before it retained"
    }
    Assert ($script:VLiteS8IncarnationRefusal -ceq 'an identity''s fresh readback does not name the principal and client IDs its create ledgered (h-wiring D6); phase 2 stops before the foundation') 'The D6 refusal changed'
    # A job create that ruling 2 retried is a later ledger operation on the same job. The checkpoint measures the ledger
    # by its latest line per resource, as packet B does, so phase 2 still retains it and reaches D4's stop.
    $hwStop = Invoke-HwStop 'a job create retried before the checkpoint' { param($Arm, $World) $Arm.JobCreateFailures = 1 } $script:VLiteS8NoPolicyCheckpoint
    $hwRetried = @($hwStop.Result.ledger | Where-Object { $_.resourceId -ceq $jobId })
    $hwRetainedLedger = $hwStop.World.State.Blobs["$hwUrl$($hwStop.Result.checkpoint.ledger.name)"]
    Assert ($hwRetried.Count -eq 2 -and $hwRetried[1].operationId -ceq "$($hwRetried[0].operationId)-retry1" -and $null -ne $hwRetainedLedger -and
        $hwStop.Result.checkpoint.ledgerLines -eq $utf8.GetString($hwRetainedLedger.Bytes).Split([char]10).Count - 1 -and
        $hwStop.World.State.Evidence.Count -eq 53) 'A job create retried before the checkpoint kept phase 2 from retaining the ledger'
    # h-wiring D4: a live run with the approval also reaches the checkpoint; the producer policy document's bytes, as the
    # start check read them from git at the approval's commit, are retained create-only last. C3: then the platform and
    # the foundation packet, read through ReadRaw over what the checkpoint retained; it is CANDIDATE and retained, and
    # phase 2 stops before any request step, whose campaign is B-POLICY's wiring (decision 41). The approval is W1a's at
    # the suite's commit (B-POLICY).
    $hwPolicyInputs = Copy-Doc $e3Manifest
    $hwPolicyInputs.producerPolicyApproval = @{ path = $script:VLiteS8ProducerPolicyPath; sha256 = (Get-VLiteS8GitHash $sha $script:VLiteS8ProducerPolicyPath); commit = $sha }
    $hwPolicyBytes = Invoke-VLiteS8Git @('cat-file', 'blob', "${sha}:$($script:VLiteS8ProducerPolicyPath)") -Bytes
    $hwGates = [Collections.Generic.List[string]]::new()
    $hwGate = { param([string]$Step) $hwGates.Add($Step) }.GetNewClosure()
    $hwStop = Invoke-HwStop 'a live run with the approval' { param($Arm, $World) } $script:VLiteS8AfterFoundation -Inputs $hwPolicyInputs -Live -Gate $hwGate
    # Rehearsal ruling 12: with the approval, the foundation's gate is the last before the stop.
    Assert (($hwGates -join ',') -ceq 'start,preflight,capacity,provision,apps,probe,w0,gw,evidence,seed,seed-start,binding,control,report,requestJobs,checkpoint,foundation') "The approved run ran its gates otherwise: $($hwGates -join ',')"
    $hwPolicyRef = $hwStop.Result.checkpoint.policyApproval
    $hwBlobs = $hwStop.World.State.Blobs
    $hwPolicyBlob = $hwBlobs["$hwUrl$($hwPolicyRef.name)"]
    Assert ($null -ne $hwPolicyBlob -and [Convert]::ToBase64String($hwPolicyBlob.Bytes) -ceq [Convert]::ToBase64String($hwPolicyBytes) -and
        $hwPolicyRef.raw_sha256 -ceq $hwPolicyInputs.producerPolicyApproval.sha256 -and $hwPolicyRef.media_type -ceq 'application/json' -and
        $hwPolicyRef.retention_revision -ceq $hwPolicyBlob.ETag -and
        (@($hwStop.World.State.Evidence[53..54]) -join "`n") -ceq "PUT $hwUrl$($hwPolicyRef.name)`nGET $hwUrl$($hwPolicyRef.name)") 'D4: the approved run did not retain the policy document''s bytes last at the checkpoint, create-only'
    $hwPolicyCommands = Get-VLiteS8PhaseTwoCommands $hwStop.Result.plan
    $hwPolicyPlanned = @($hwPolicyCommands | Where-Object { $_.step -ceq 'checkpoint' })
    Assert ($hwPolicyPlanned.Count -eq 23 -and $hwPolicyPlanned[21].object -ceq 'the producer policy document' -and
        (ConvertTo-VLiteS8Canonical $hwStop.Result.plan.producerPolicyApproval) -ceq (ConvertTo-VLiteS8Canonical $hwPolicyInputs.producerPolicyApproval)) 'D4: the approved run''s command list does not publish the policy document at the checkpoint'
    # C3: the foundation is CANDIDATE under a binding whose image facts each have their source: the receipt's binary,
    # the capacity file's platform, both plans' retained bytes, and the run actor's token's directory, which every
    # identity's readback names.
    $hwFoundation = $hwStop.Result.foundation
    $hwBound = $hwFoundation.binding
    Assert ($hwFoundation.result -ceq 'CANDIDATE' -and @($hwFoundation.codes).Count -eq 0) "C3: the approved run's foundation is $($hwFoundation.result): $(@($hwFoundation.codes) -join ', ')"
    Assert ($hwBound.directory_id -ceq $script:VLiteS8FakeArmTenant -and $hwBound.principals.run.directory_id -ceq $script:VLiteS8FakeArmTenant -and
        $hwBound.principals.run.object_id -ceq $runActor.objectId -and $hwStop.Result.runActor.directoryId -ceq $script:VLiteS8FakeArmTenant -and
        $hwBound.binary_sha256 -ceq $hwBinary -and (ConvertTo-VLiteS8Canonical $hwBound.platform) -ceq '{"architecture":"x86_64","filesystem":"ext4","os":"linux"}' -and
        (ConvertTo-VLiteS8Canonical $hwBound.phase1_plan) -ceq (ConvertTo-VLiteS8Canonical $hwStop.Result.checkpoint.phase1Plan) -and
        (ConvertTo-VLiteS8Canonical $hwBound.phase2_plan) -ceq (ConvertTo-VLiteS8Canonical $hwStop.Result.checkpoint.phase2Plan) -and
        $hwBound.phase1_plan.raw_sha256 -ceq $phase1Plan.planSha256 -and $hwBound.phase1_plan.byte_length -eq $hwPhaseOneBytes.Length -and
        $hwBound.phase2_plan.raw_sha256 -ceq $hwStop.Result.plan.planSha256 -and $hwBound.image_digest -ceq $hwStop.Result.plan.image.digest -and
        $hwBound.candidate_commit -ceq $sha -and $hwBound.harness_commit -ceq $sha -and
        $hwBound.tool_sha256 -ceq $hwStop.Result.plan.tools.vliteServer.sha256) "C3: the foundation's binding is not the run's: $(ConvertTo-VLiteS8Canonical $hwBound)"
    # The packet is retained create-only, and every artifact it names is in the evidence container with its exact bytes
    # at its retention revision. The ledger and the policy document the checkpoint retained are the same objects:
    # their creates answer 409 and the readback reuses them, never replaces them.
    $hwPacketRef = $hwFoundation.packet
    $hwPacketBlob = $hwBlobs["$hwUrl$($hwPacketRef.name)"]
    Assert ($null -ne $hwPacketBlob -and (Get-VLiteS8Sha256 $hwPacketBlob.Bytes) -ceq $hwPacketRef.raw_sha256 -and $hwPacketRef.media_type -ceq 'application/json' -and
        $hwPacketRef.retention_revision -ceq $hwPacketBlob.ETag -and
        (ConvertTo-VLiteS8Canonical $hwFoundation.digest) -ceq (ConvertTo-VLiteS8Canonical (Get-VLiteS8C4Tagged 'vlite.s8-c4-foundation/1' $hwPacketBlob.Bytes))) 'C3: the foundation packet is not retained create-only with its digest'
    $hwPacket = ConvertFrom-VLiteS8C4Packet $hwPacketBlob.Bytes $hwBound
    Assert ($hwPacket.result -ceq 'CANDIDATE' -and $hwPacket.schema -ceq 'vlite.s8-c4-foundation/1' -and
        (ConvertTo-VLiteS8Canonical $hwPacket.ledger) -ceq (ConvertTo-VLiteS8Canonical $hwStop.Result.checkpoint.ledger) -and
        (ConvertTo-VLiteS8Canonical $hwPacket.producer_policy_approval) -ceq (ConvertTo-VLiteS8Canonical $hwPolicyRef) -and
        (ConvertTo-VLiteS8Canonical $hwPacket.seed_authorization) -ceq (ConvertTo-VLiteS8Canonical $hwStop.Result.checkpoint.seedAuthorization)) 'C3: the packet does not name the checkpoint''s ledger, policy document and seed authorization'
    $hwRefs = [Collections.Generic.List[object]]::new()
    $hwWalk = { param($Value)
        if ($Value -is [Collections.IDictionary]) {
            if ((Get-VLiteS8SortedKeys $Value) -ceq 'byte_length,media_type,name,raw_sha256,retention_revision') { $hwRefs.Add($Value) }
            foreach ($key in @($Value.Keys)) { & $hwWalk $Value[$key] }
        } elseif ($Value -is [array]) { foreach ($item in $Value) { & $hwWalk $item } }
    }
    & $hwWalk $hwPacket
    $hwUnretained = @($hwRefs | Where-Object { $hwBlob = $hwBlobs["$hwUrl$($_.name)"]
        $null -eq $hwBlob -or (Get-VLiteS8Sha256 $hwBlob.Bytes) -cne $_.raw_sha256 -or $hwBlob.Bytes.Length -ne $_.byte_length -or
            $hwBlob.ContentType -cne $_.media_type -or $hwBlob.ETag -cne $_.retention_revision })
    Assert ($hwRefs.Count -ge 2 * @($hwPacket.scans).Count -and $hwUnretained.Count -eq 0) "C3: the packet names artifacts the evidence container does not hold as named: $(@($hwUnretained | Select-Object -First 3 | ForEach-Object { $_.name }) -join ', ')"
    # Its ARM requests are the planned foundation commands' GETs in order, through ReadRaw, after the checkpoint's.
    $hwFoundationPlanned = @($hwPolicyCommands | Where-Object { $_.step -ceq 'foundation' })
    $hwFoundationFrom = [array]::LastIndexOf([string[]]@($hwStop.Stopped | ForEach-Object { $_.path }), (Get-VLiteS8C4Path 'resources' $script:VLiteS8Root))
    $hwFoundationSent = @($hwStop.Stopped | Select-Object -Skip $hwFoundationFrom)
    $hwSentLines = ConvertTo-E3Lines $hwFoundationSent
    $hwPlannedLines = ConvertTo-E3Lines $hwFoundationPlanned
    $hwFirstDiff = 0
    while ($hwFirstDiff -lt [Math]::Min($hwSentLines.Count, $hwPlannedLines.Count) -and $hwSentLines[$hwFirstDiff] -ceq $hwPlannedLines[$hwFirstDiff]) { $hwFirstDiff++ }
    Assert ($hwFoundationFrom -gt 0 -and @($hwFoundationSent | Where-Object { $_.method -cne 'GET' }).Count -eq 0 -and
        $hwStop.Stopped[$hwFoundationFrom - 1].path -ceq "$($identityId.drv)?api-version=2023-01-31" -and
        ($hwSentLines -join "`n") -ceq ($hwPlannedLines -join "`n")) ("C3: the foundation's ARM reads are not its planned commands after the checkpoint's " +
        "(they start at request $hwFoundationFrom, after $($hwStop.Stopped[$hwFoundationFrom - 1].method) $($hwStop.Stopped[$hwFoundationFrom - 1].path)); " +
        "the first difference is line $hwFirstDiff of $($hwSentLines.Count) sent and $($hwPlannedLines.Count) planned: sent '$(@($hwSentLines)[$hwFirstDiff])', planned '$(@($hwPlannedLines)[$hwFirstDiff])'")
    Assert-VLiteS8CommandScope $hwStop.Result.plan $hwPolicyCommands
    $hwPolicyPlan = Invoke-VLiteS8Qualification Plan $hwPolicyInputs $scratch $local { throw 'Plan must not call Azure' }
    Assert ($hwPolicyPlan.status -ceq 'S8_PLAN' -and (ConvertTo-VLiteS8Canonical @($hwPolicyPlan.commands)) -ceq (ConvertTo-VLiteS8Canonical $hwPolicyCommands)) "Plan did not list the approved run's foundation: $($hwPolicyPlan.reasons -join '; ')"
    # R2c: with the approval, the rehearsal's planned stop follows the foundation, whose collection C4's was: its own
    # requests begin with the probes, and pass its scope. Batch 73's report step job adds six: its absence re-read, and
    # its absence before each identity's, the registry's and the account's delete (Get-VLiteS8CleanupDependents).
    $hwPolicyRehearsal = @($hwPolicyPlan.rehearsal)
    Assert ($hwPolicyRehearsal.Count -eq 749 -and $hwPolicyRehearsal[0].step -ceq 'safety-probe' -and @($hwPolicyRehearsal | Where-Object { $_.step -ceq 'c4' }).Count -eq 0 -and
        (ConvertTo-VLiteS8Canonical $hwPolicyRehearsal) -ceq (ConvertTo-VLiteS8Canonical (Get-VLiteS8RehearsalCommands $hwStop.Result.plan))) "R2c: with the approval, the rehearsal's own requests are not the probes, the export and cleanup ($($hwPolicyRehearsal.Count))"
    Assert-VLiteS8CommandScope $hwStop.Result.plan $hwPolicyRehearsal -Rehearsal
    # A packet that is not CANDIDATE stops phase 2 with its result and codes: here a job that no plan admitted appears
    # in the group between the binding and the foundation. It is removed before cleanup. The hook runs inside the
    # fake, so it carries the helpers it calls.
    $hwStray = "$provider/Microsoft.App/jobs/vha-s8-$runId-stray"
    $hwStrayName = "vha-s8-$runId-stray"
    $hwCopyValue = ${function:Copy-VLiteS8FakeArmValue}
    $hwAddItem = ${function:Add-VLiteS8FakeArmItem}
    $hwStrayAdd = { param($A) $doc = & $hwCopyValue $A.Items[$jobId].doc; $doc.Remove('identity'); $doc.name = $hwStrayName
        & $hwAddItem $A $hwStray 'Microsoft.App/jobs' $doc }.GetNewClosure()
    $hwStop = Invoke-HwStop 'C3: an unadmitted job before the foundation' { param($Arm, $World)
        $Arm.Hooks.Add(@{ method = 'DELETE'; path = "$e3BindingJob`?*"; times = 1; after = $true; action = $hwStrayAdd }) } `
        ($script:VLiteS8FoundationNotCandidate -f 'REFUSED', 'c4_unadmitted_workload') -Inputs $hwPolicyInputs -Live -Restore { param($Arm, $World) Remove-VLiteS8FakeArmTree $Arm $hwStray }
    Assert ($hwStop.Result.foundation.result -ceq 'REFUSED' -and
        $null -ne $hwStop.World.State.Blobs["$hwUrl$($hwStop.Result.foundation.packet.name)"]) 'C3: a REFUSED foundation was not retained before phase 2 stopped'
    Assert ($script:VLiteS8NoPolicyCheckpoint -ceq 'no producer policy approval: the foundation is not produced') 'The checkpoint''s stop changed'
    # Foundation ruling (i): an overlay at the writer image root means /data is not the EmptyDir volume. Generation admits
    # it (section 8), so w0 gets a capacity file that says overlay, and every run then stops after the checkpoint, a
    # rehearsal too. The checkpoint is retained first; nothing after it is read.
    $hwOverlayLine = $hwMeasurement.Replace('"filesystem":"ext4"', '"filesystem":"overlay"')
    $hwStop = Invoke-HwStop 'C3: an overlay at the writer image root' { param($Arm, $World) $World.State.ProbeLines = @($hwOverlayLine) } $script:VLiteS8OverlayRefusal
    Assert ($hwStop.Result.writerImageCapacity.platform.filesystem -ceq 'overlay' -and $utf8.GetString($hwStop.Result.writerImageCapacity.fileBytes).Contains('"filesystem":"overlay"') -and
        $hwStop.Result.Contains('checkpoint') -and -not $hwStop.Result.Contains('platform') -and -not $hwStop.Result.Contains('foundation') -and
        $hwStop.World.State.Evidence.Count -eq 53 -and $hwStop.Stopped[-1].path -ceq "$($identityId.drv)?api-version=2023-01-31") 'C3 (an overlay at the writer image root) did not stop phase 2 right after the checkpoint'
    # The platform check's other refusals, no admitted file and another binary, are s8-foundation.test.ps1's: phase 2
    # can't reach them, because w0 is never created without the file, and generation first reads the probe's line against
    # the receipt's binary (Q1). A probe line for another binary stops phase 2 there, before any writer exists.
    $hwOtherBinaryLine = $hwMeasurement.Replace('b7b7', 'b8b7')
    $hwStop = Invoke-HwStop 'a probe line for another binary' { param($Arm, $World) $World.State.ProbeLines = @($hwOtherBinaryLine) } 's8_capacity_refused: measurement binary binding'
    Assert ($hwStop.Result.writerImageProbe.read.status -ceq 'Found' -and -not $hwStop.Result.Contains('writerImageCapacity') -and (& $hwNoApps $hwStop)) 'Section 8: a probe line for another binary did not stop phase 2 before w0'
    # Wait-VLiteS8DrvGrants: the floor is 600 s after the LAST drv grant's ledgered confirmation; other grants never move
    # it. A sleep of the time left, rounded up, passes it; a clock that does not move, or is not UTC, refuses.
    $hwBase = [DateTime]::new(2026, 12, 4, 10, 0, 0, [DateTimeKind]::Utc)
    $hwGrants = @($e3Two.plan.grants)
    $hwDrvIds = @($hwGrants | Where-Object { $_.assigneeRole -ceq 'drv' } | ForEach-Object { $_.id })
    function New-HwGrantLedger([int[]]$DrvSeconds, [int]$OtherSeconds = 0) {
        $index = 0
        return @(foreach ($grant in $hwGrants) {
            $seconds = $OtherSeconds
            if ($grant.assigneeRole -ceq 'drv') { $seconds = $DrvSeconds[$index]; $index++ }
            @{ resourceId = $grant.id; result = 'Confirmed'; endedAtUtc = $hwBase.AddSeconds($seconds).ToString('o') }
        })
    }
    function Invoke-HwFloor($Ledger, [double]$NowSeconds, [switch]$Frozen, [DateTimeKind]$Kind = [DateTimeKind]::Utc) {
        $clock = @{ Now = [DateTime]::SpecifyKind($hwBase.AddSeconds($NowSeconds), $Kind); Slept = [Collections.Generic.List[int]]::new() }
        $floor = Wait-VLiteS8DrvGrants $e3Two.plan $Ledger { $clock.Now }.GetNewClosure() { param($Seconds) $clock.Slept.Add($Seconds); if (-not $Frozen) { $clock.Now = $clock.Now.AddSeconds($Seconds) } }.GetNewClosure()
        return @{ Floor = $floor; Slept = $clock.Slept.ToArray() }
    }
    Assert ($hwDrvIds.Count -eq 5) 'drv no longer has five grants'
    $hwFloor = Invoke-HwFloor (New-HwGrantLedger @(10, 40, 20, 30, 0) 900) 100
    Assert ($hwFloor.Floor.lastGrantConfirmedAtUtc -ceq '2026-12-04T10:00:40.0000000Z' -and $hwFloor.Floor.notBeforeUtc -ceq '2026-12-04T10:10:40.0000000Z' -and
        (@($hwFloor.Floor.waits) -join ',') -ceq '540' -and (@($hwFloor.Slept) -join ',') -ceq '540' -and $hwFloor.Floor.startedAtUtc -ceq '2026-12-04T10:10:40.0000000Z') "The floor is not 600 s after the last drv grant: $(ConvertTo-VLiteS8Canonical $hwFloor.Floor)"
    $hwFloor = Invoke-HwFloor (New-HwGrantLedger @(0, 0, 0, 0, 0)) 0.25
    Assert ((@($hwFloor.Slept) -join ',') -ceq '600' -and $hwFloor.Floor.startedAtUtc -ceq '2026-12-04T10:10:00.2500000Z') 'A fraction of a second left was not slept, rounded up'
    foreach ($now in 600, 601) {
        $hwFloor = Invoke-HwFloor (New-HwGrantLedger @(0, 0, 0, 0, 0)) $now
        Assert ($hwFloor.Slept.Count -eq 0 -and @($hwFloor.Floor.waits).Count -eq 0) "The floor waited at +$now s"
    }
    Refuses { Invoke-HwFloor (New-HwGrantLedger @(0, 0, 0, 0, 0)) 0 -Frozen } ('(?-i)\A' + [regex]::Escape("the phase-2 clock did not pass the drv grants' 600 s floor") + '\z')
    foreach ($kind in [DateTimeKind]::Local, [DateTimeKind]::Unspecified) { Refuses { Invoke-HwFloor (New-HwGrantLedger @(0, 0, 0, 0, 0)) 0 -Kind $kind } '\Athe phase-2 clock gives no UTC time\z' }
    $hwFloorRefusal = '(?-i)\A' + [regex]::Escape('the seed step waits for each drv grant''s ledgered confirmation') + '\z'
    foreach ($case in @(
        @('one drv grant missing', { param($Ledger) @($Ledger | Where-Object { $_.resourceId -cne $hwDrvIds[2] }) }),
        @('one drv grant Unknown', { param($Ledger) foreach ($entry in $Ledger) { if ($entry.resourceId -ceq $hwDrvIds[4]) { $entry.result = 'Unknown' } }; $Ledger }),
        @('one drv grant twice', { param($Ledger) @($Ledger) + @($Ledger | Where-Object { $_.resourceId -ceq $hwDrvIds[0] }) }),
        @('one drv grant with no time', { param($Ledger) foreach ($entry in $Ledger) { if ($entry.resourceId -ceq $hwDrvIds[1]) { $entry.endedAtUtc = $null } }; $Ledger }),
        @('one drv grant with a malformed time', { param($Ledger) foreach ($entry in $Ledger) { if ($entry.resourceId -ceq $hwDrvIds[3]) { $entry.endedAtUtc = 'soon' } }; $Ledger })
    )) {
        $hwLedger = & $case[1] (New-HwGrantLedger @(0, 0, 0, 0, 0))
        Refuses { Invoke-HwFloor $hwLedger 0 } $hwFloorRefusal
    }
    # Publish-VLiteS8PreflightEvidence: bytes whose SHA-256 is not the recorded one refuse before their publish; the
    # references are returned only when all five read back.
    $hwTarget = @{ account = $hwAccount; container = 's8-evidence'; prefix = '' }
    $hwItems = @(@($utf8.GetBytes('{"read":0}'), $utf8.GetBytes('{"read":1}'), $utf8.GetBytes('{"read":2}')), $utf8.GetBytes('query text'), $utf8.GetBytes('{"rows":[]}'))
    function New-HwBuffered {
        $preflight = @{ reads = @(foreach ($bytes in $hwItems[0]) { @{ response = [byte[]]$bytes.Clone() } }); queryAccess = @{ query = [byte[]]$hwItems[1].Clone(); response = [byte[]]$hwItems[2].Clone() } }
        $record = @{ reads = @(foreach ($bytes in $hwItems[0]) { @{ responseSha256 = (Get-VLiteS8Sha256 $bytes) } })
            queryAccess = @{ querySha256 = (Get-VLiteS8Sha256 $hwItems[1]); responseSha256 = (Get-VLiteS8Sha256 $hwItems[2]) } }
        $world = New-HwWorld (New-VLiteS8FakeArm)
        $send = (& $world.Seams.Senders).Evidence
        return @{ Preflight = $preflight; Record = $record; World = $world; Send = $send
            Retention = (New-VLiteS8C4Retention (New-VLiteS8EvidencePublisher $hwTarget $send { param($Seconds) })) }
    }
    $hwBuffered = New-HwBuffered
    $hwPublished = Publish-VLiteS8PreflightEvidence $hwBuffered.Preflight $hwBuffered.Record $hwBuffered.Retention $hwTarget $hwBuffered.Send
    $hwPublishedHashes = @($hwPublished.reads | ForEach-Object { $_.raw_sha256 }) + @($hwPublished.query.raw_sha256, $hwPublished.response.raw_sha256)
    $hwItemHashes = @(@($hwItems[0]) + @($hwItems[1], $hwItems[2]) | ForEach-Object { Get-VLiteS8Sha256 $_ })
    Assert (($hwPublishedHashes -join ',') -ceq ($hwItemHashes -join ',') -and $hwItemHashes.Count -eq 5 -and $hwBuffered.World.State.Blobs.Count -eq 5) 'The buffered objects were not published as recorded'
    foreach ($case in @(
        @('a read''s recorded hash', { param($b) $b.Record.reads[1].responseSha256 = Get-VLiteS8Sha256 $utf8.GetBytes('other') }, 1),
        @('the query''s recorded hash', { param($b) $b.Record.queryAccess.querySha256 = ('0' * 64) }, 3),
        @('the response''s bytes', { param($b) $b.Preflight.queryAccess.response[0] = 0x20 }, 4),
        @('a missing record', { param($b) $b.Record.reads[2].responseSha256 = $null }, 2),
        @('bytes that are not bytes', { param($b) $b.Preflight.reads[0].response = 'text' }, 0)
    )) {
        $hwBuffered = New-HwBuffered
        $null = & $case[1] $hwBuffered
        Refuses { Publish-VLiteS8PreflightEvidence $hwBuffered.Preflight $hwBuffered.Record $hwBuffered.Retention $hwTarget $hwBuffered.Send } ('(?-i)\A' + [regex]::Escape($script:VLiteS8PreflightEvidenceRefusal) + '\z')
        Assert ($hwBuffered.World.State.Blobs.Count -eq $case[2]) "D1: $($case[0]) differing was published, or stopped another object"
    }
    # h-wiring D3 runs early, after W7 (Test-StagingReceiptBehaviour), so that -D3Only can run it alone.

    # Decision 35(h) ruling 3 (coordinator, 2026-12-04): the production catalog binds two drv steps that exist today,
    # seed-publish and S5's campaign-binding (2e6cbfee, HA batch 46), and N5 (coordinator rulings (a) to (c), 2026-12-05)
    # adds control-state publish after them, and batch 73 S5's transfer-report after that, with campaign-binding's flags.
    # Their run-time values are the run identity's installationId, scopeId and tenantId, the derived seed ID and the
    # control object.
    $productionSteps = @(
        ("seed|vha-s8-$runId-drv-seed|authority seed-publish --target-file /run/vlite/archive-target.json --installation-id <installation> " +
            '--scope-id <scope> --archive-policy-file /run/vlite/archive-policy.json --staging-dir /data --seed-id <seed> --dimensions 8 ' +
            '--tenant-id <tenant> --approve-no-readers absent-v1|{"installation":"installation","scope":"scope","seed":"seed","tenant":"tenant"}'),
        ("binding|vha-s8-$runId-drv-binding|tenant-deployment campaign-binding --tenant <tenant> --authority-target-file " +
            '/run/vlite/archive-target.json --target-file /run/vlite/control-target.json --object <object> --admin-dir /admin|{"object":"object","tenant":"tenant"}'),
        ("control|vha-s8-$runId-drv-control|control-state publish --target-file /run/vlite/control-target.json --object <object> " +
            '--admin-dir /data|{"object":"object"}'),
        ("report|vha-s8-$runId-drv-report|tenant-deployment transfer-report --tenant <tenant> --authority-target-file " +
            '/run/vlite/archive-target.json --target-file /run/vlite/control-target.json --object <object> --admin-dir /admin|{"object":"object","tenant":"tenant"}'))
    $admittedSteps = @($d2Plan.driverSteps | ForEach-Object { "$($_.step)|$($_.job)|$(@($_.args) -join ' ')|$(ConvertTo-VLiteS8Canonical $_.values)" })
    Assert (($admittedSteps -join "`n") -ceq ($productionSteps -join "`n")) "The production catalog is not the seed, binding, control and report steps:`n$($admittedSteps -join "`n")"
    Assert ("vha-s8-$runId-drv-binding".Length -eq 31 -and "vha-s8-$runId-drv-control".Length -eq 31 -and "vha-s8-$runId-drv-report".Length -eq 30 -and
        $script:VLiteS8SeedDimensions -ceq '8') 'The binding and control job names are not 31 characters, the report''s 30, or the seed does not pin 8 dimensions'
    # Decision 41 (W6): every drv step after the checkpoint runs in a job pre-created for one planned (step, n). The table
    # is ONE place, the frozen section 1.8 addendum's (dd009-d9-v1-values.md sections A and C, amendment 1 folded in): each
    # step's verb, request flag and values' types, and the harness's pools. The jobs are named for (step, n), suffix-9 at 32
    # characters the longest.
    $hwTable = @(foreach ($step in (Get-VLiteS8RequestSteps $runId)) { "$($step.step)|$(@($step.verb) -join ' ')|$($step.flag)|$($step.pool)|$(ConvertTo-VLiteS8Canonical $step.values)|$(@($step.jobs) -join ',')" })
    Assert (($hwTable -join "`n") -ceq (@(
            "d9|tenant-deployment d9-accept|--request|2|{""c4_packet"":""artifact"",""candidate"":""artifact"",""expected_candidate_digest"":""candidate-digest"",""idempotency_key"":""hex64""}|vha-s8-$runId-drv-d9-0,vha-s8-$runId-drv-d9-1",
            "xfer|tenant-deployment transfer|--request|3|{""request"":""artifact""}|vha-s8-$runId-drv-xfer-0,vha-s8-$runId-drv-xfer-1,vha-s8-$runId-drv-xfer-2",
            "work|tenant-deployment work|--request|3|{""operation_id"":""operation""}|vha-s8-$runId-drv-work-0,vha-s8-$runId-drv-work-1,vha-s8-$runId-drv-work-2",
            "stage|tenant-deployment transfer-stage|--request|3|{""operation_id"":""operation""}|vha-s8-$runId-drv-stage-0,vha-s8-$runId-drv-stage-1,vha-s8-$runId-drv-stage-2",
            ("suffix|tenant-deployment work|--suffix-request|3|{""c4_foundation"":""artifact"",""c4_live"":""artifact"",""campaign_binding"":""artifact"",""operation_id"":""operation"",""successor_route"":""route-artifact"",""suffix_attempt"":""attempt"",""suffix_fence"":""fence""}|" +
                "vha-s8-$runId-drv-suffix-0,vha-s8-$runId-drv-suffix-1,vha-s8-$runId-drv-suffix-2")) -join "`n")) "The request-step table is not the frozen addendum's:`n$($hwTable -join "`n")"
    # The envelope encoder reproduces the frozen addendum's six golden envelopes byte for byte, read from the committed
    # vectors file the product's tests read too (dd009-d9-v1-values-vectors.txt): each JSON line exactly, and its header's
    # length and raw SHA-256, over the addendum's fixture (run 0123456789ab, n 0, binding digest b1 x 32). The sixth is
    # xfer's with a real quoted ETag as its retention_revision, where two encoders' escaping diverges.
    $hwGoldenSteps = Get-VLiteS8RequestSteps '0123456789ab'
    $hwGoldenDigest = [ordered]@{ algorithm = 'sha256'; domain = 'vlite.s8-c4-binding/1'; value = ('b1' * 32) }
    function New-HwGoldenRef([string]$Pair, [long]$Length, [string]$Revision = '0x8DD0000000000001') {
        [ordered]@{ name = 'objects/' + ($Pair * 32); raw_sha256 = ($Pair * 32); byte_length = $Length; media_type = 'application/json'; retention_revision = $Revision }
    }
    $hwGoldenValues = @{
        d9 = [ordered]@{ c4_packet = (New-HwGoldenRef 'c4' 2048); candidate = (New-HwGoldenRef 'ca' 16384)
            expected_candidate_digest = [ordered]@{ algorithm = 'sha256'; domain = 'vlite.dd009-d9-candidate/1'; value = ('cd' * 32) }; idempotency_key = ('1d' * 32) }
        xfer = [ordered]@{ request = (New-HwGoldenRef '7e' 1024) }
        work = [ordered]@{ operation_id = 'fedcba9876543210fedcba9876543210' }
        stage = [ordered]@{ operation_id = 'fedcba9876543210fedcba9876543210' }
        suffix = [ordered]@{ operation_id = 'fedcba9876543210fedcba9876543210'; suffix_attempt = 'worker-0123456789abcdef0123456789abcdef'; suffix_fence = 2
            campaign_binding = (New-HwGoldenRef 'bd' 4096); c4_foundation = (New-HwGoldenRef 'f0' 8192); c4_live = (New-HwGoldenRef '1e' 2048)
            successor_route = (New-HwGoldenRef '5e' 512) } }
    $hwVectorLines = [IO.File]::ReadAllLines((Join-Path $script:VLiteS8Repo 'docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-d9-v1-values-vectors.txt'))
    $hwVectorCases = @{ 'd9' = @('d9', $hwGoldenValues.d9); 'xfer' = @('xfer', $hwGoldenValues.xfer); 'work' = @('work', $hwGoldenValues.work)
        'stage' = @('stage', $hwGoldenValues.stage); 'suffix' = @('suffix', $hwGoldenValues.suffix)
        'xfer, quoted ETag (escaping)' = @('xfer', [ordered]@{ request = (New-HwGoldenRef '7e' 1024 '"0x8DD0000000000001"') }) }
    $hwVectorSeen = [Collections.Generic.List[string]]::new()
    for ($i = 0; $i -lt $hwVectorLines.Count; $i++) {
        if ($hwVectorLines[$i] -cnotmatch '\A## (?<label>[^:]+): (?<length>[0-9]+) bytes, sha256 (?<sha>[0-9a-f]{64})\z') { continue }
        $hwLabel = $Matches['label']; $hwLength = [int]$Matches['length']; $hwSha = $Matches['sha']
        Assert ($hwVectorCases.ContainsKey($hwLabel) -and $i + 1 -lt $hwVectorLines.Count) "The vectors file names an envelope the suite doesn't know: $hwLabel"
        $hwLine = $hwVectorLines[$i + 1]
        $hwLineBytes = [Text.Encoding]::ASCII.GetBytes($hwLine)
        Assert ($hwLineBytes.Length -eq $hwLength -and (Get-VLiteS8Sha256 $hwLineBytes) -ceq $hwSha) "The vectors file's $hwLabel line is not its own header's length and SHA-256"
        $hwCase = $hwVectorCases[$hwLabel]
        $hwBytes = ConvertTo-VLiteS8DrvRequest @($hwGoldenSteps | Where-Object { $_.step -ceq $hwCase[0] })[0] '0123456789ab' '0123456789abcdef0123456789abcdef' $hwGoldenDigest 0 $hwCase[1]
        Assert ([string]::Equals($utf8.GetString($hwBytes), $hwLine, [StringComparison]::Ordinal) -and $hwBytes.Length -eq $hwLength -and
            (Get-VLiteS8Sha256 $hwBytes) -ceq $hwSha) "The $hwLabel envelope is not the frozen golden one: $($utf8.GetString($hwBytes))"
        $hwVectorSeen.Add($hwLabel)
    }
    Assert (($hwVectorSeen -join '|') -ceq 'd9|xfer|work|stage|suffix|xfer, quoted ETag (escaping)') "The vectors file is not the frozen six envelopes: $($hwVectorSeen -join '|')"
    Assert ([IO.File]::ReadAllText((Join-Path $script:VLiteS8Repo 'docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-d9-v1-values.md')).Contains(
        '| `suffix` | 1503 | `fafa5e559eed0b511c35e3d91b1380fb10122cfed0f6735a25521ca065e6e644` |')) 'The addendum''s table does not carry the amended suffix vector'
    # An envelope's own fields refuse before any write: n at or past its pool or not an integer, the binding digest of
    # another domain or form, a malformed run ID or tenant.
    $hwD9Definition = @($hwGoldenSteps | Where-Object { $_.step -ceq 'd9' })[0]
    foreach ($case in @(@{ n = 2 }, @{ n = -1 }, @{ n = '0' }, @{ n = 0.0 }, @{ n = $null })) {
        Refuses { ConvertTo-VLiteS8DrvRequest $hwD9Definition '0123456789ab' '0123456789abcdef0123456789abcdef' $hwGoldenDigest $case.n $hwGoldenValues.d9 } '(?-i)\Athe d9 request''s n is not below its pool of 2\z'
    }
    foreach ($digest in @([ordered]@{ algorithm = 'sha256'; domain = 'vlite.s8-c4-live/1'; value = ('b1' * 32) }, [ordered]@{ algorithm = 'sha256'; domain = 'vlite.s8-c4-binding/1'; value = ('B1' * 32) },
        [ordered]@{ algorithm = 'sha512'; domain = 'vlite.s8-c4-binding/1'; value = ('b1' * 32) }, [ordered]@{ algorithm = 'sha256'; domain = 'vlite.s8-c4-binding/1'; value = ('b1' * 32); extra = 1 }, ('b1' * 32))) {
        Refuses { ConvertTo-VLiteS8DrvRequest $hwD9Definition '0123456789ab' '0123456789abcdef0123456789abcdef' $digest 0 $hwGoldenValues.d9 } '(?-i)\Athe d9 request needs the campaign binding''s tagged digest \(vlite\.s8-c4-binding/1\)\z'
    }
    foreach ($pair in @(@('0123456789AB', '0123456789abcdef0123456789abcdef'), @('0123456789a', '0123456789abcdef0123456789abcdef'), @('0123456789ab', ('0' * 31)), @('0123456789ab', 'synthetic'))) {
        Refuses { ConvertTo-VLiteS8DrvRequest $hwD9Definition $pair[0] $pair[1] $hwGoldenDigest 0 $hwGoldenValues.d9 } '(?-i)\Athe d9 request needs the run''s ID and tenant\z'
    }
    # The frozen addendum's negative vectors (section G) that a producer can make, each refused before any write: n past
    # its pool (one ASCII digit: a pool of 10 admits 9, never 10); a boolean or null anywhere; each value missing, or one
    # unknown, at its level; a 4097-character string, U+00E9 or a C0 control; uppercase hex; a tagged digest of another
    # domain or algorithm; an ArtifactRef not its content address, of 0 bytes or past its bound (1 MiB, or CR-I8-2's 16 KiB
    # for successor_route); an envelope over 16 KiB.
    $hwTen = [ordered]@{}
    foreach ($key in @($hwD9Definition.Keys)) { $hwTen[$key] = $hwD9Definition[$key] }
    $hwTen.pool = 10
    $null = ConvertTo-VLiteS8DrvRequest $hwTen '0123456789ab' '0123456789abcdef0123456789abcdef' $hwGoldenDigest 9 $hwGoldenValues.d9
    Refuses { ConvertTo-VLiteS8DrvRequest $hwTen '0123456789ab' '0123456789abcdef0123456789abcdef' $hwGoldenDigest 10 $hwGoldenValues.d9 } '(?-i)\Athe d9 request''s n is not below its pool of 10\z'
    $hwC0 = [string][char]0x1F
    $hwE9 = [string][char]0xE9
    foreach ($case in @(
        @('suffix', { param($v) $v.suffix_fence = $true }, 'suffix_fence is not a valid fence'),
        @('suffix', { param($v) $v.suffix_attempt = $null }, 'suffix_attempt is not a valid attempt'),
        @('suffix', { param($v) $v.suffix_attempt = 'a' * 4097 }, 'suffix_attempt is not a valid attempt'),
        @('suffix', { param($v) $v.suffix_attempt = "worker-$hwE9" }, 'suffix_attempt is not a valid attempt'),
        @('suffix', { param($v) $v.suffix_attempt = "worker-$hwC0" }, 'suffix_attempt is not a valid attempt'),
        @('suffix', { param($v) $v.successor_route.retention_revision = '0x8DD' + $hwE9 }, 'successor_route is not a valid route-artifact'),
        @('suffix', { param($v) $v.successor_route.byte_length = 16385 }, 'successor_route is not a valid route-artifact'),
        @('suffix', { param($v) $v.successor_route.byte_length = $true }, 'successor_route is not a valid route-artifact'),
        @('d9', { param($v) $v.c4_packet = $null }, 'c4_packet is not a valid artifact'),
        @('d9', { param($v) $v.candidate.byte_length = $true }, 'candidate is not a valid artifact'),
        @('d9', { param($v) $v.candidate.retention_revision = 'r' * 4097 }, 'candidate is not a valid artifact'),
        @('d9', { param($v) $v.candidate.retention_revision = '0x8DD' + $hwC0 + '1' }, 'candidate is not a valid artifact'),
        @('d9', { param($v) $v.candidate.name = 'objects/' + ('cb' * 32) }, 'candidate is not a valid artifact'),
        @('d9', { param($v) $v.candidate.raw_sha256 = ('CA' * 32); $v.candidate.name = 'objects/' + ('CA' * 32) }, 'candidate is not a valid artifact'),
        @('d9', { param($v) $v.candidate.media_type = $null }, 'candidate is not a valid artifact'),
        @('d9', { param($v) $v.expected_candidate_digest.value = $null }, 'expected_candidate_digest is not a valid candidate-digest'),
        @('d9', { param($v) $v.expected_candidate_digest.value = ('CD' * 32) }, 'expected_candidate_digest is not a valid candidate-digest'),
        @('d9', { param($v) $v.expected_candidate_digest.algorithm = 'sha512' }, 'expected_candidate_digest is not a valid candidate-digest'),
        @('d9', { param($v) $v.expected_candidate_digest.extra = 'x' }, 'expected_candidate_digest is not a valid candidate-digest'),
        @('d9', { param($v) $v.idempotency_key = ('1D' * 32) }, 'idempotency_key is not a valid hex64'),
        @('d9', { param($v) $v.idempotency_key = $true }, 'idempotency_key is not a valid hex64'),
        @('xfer', { param($v) $v.request.byte_length = 1048577 }, 'request is not a valid artifact'),
        @('xfer', { param($v) $v.request.byte_length = 0 }, 'request is not a valid artifact'),
        @('xfer', { param($v) $v.request.extra = 1 }, 'request is not a valid artifact'),
        @('work', { param($v) $v.operation_id = ('FEDCBA9876543210' * 2) }, 'operation_id is not a valid operation'),
        @('work', { param($v) $v.operation_id = $true }, 'operation_id is not a valid operation'),
        @('stage', { param($v) $v.operation_id = $null }, 'operation_id is not a valid operation'))) {
        $hwChanged = Copy-Doc $hwGoldenValues[$case[0]]
        $null = & $case[1] $hwChanged
        $hwDefinition = @($hwGoldenSteps | Where-Object { $_.step -ceq $case[0] })[0]
        Refuses { ConvertTo-VLiteS8DrvRequest $hwDefinition '0123456789ab' '0123456789abcdef0123456789abcdef' $hwGoldenDigest 0 $hwChanged } ("(?-i)\Athe $($case[0]) request's value " + [regex]::Escape($case[2]) + '\z')
    }
    foreach ($step in @('d9', 'xfer', 'work', 'stage', 'suffix')) {
        $hwDefinition = @($hwGoldenSteps | Where-Object { $_.step -ceq $step })[0]
        foreach ($name in @($hwGoldenValues[$step].Keys)) {
            $hwChanged = Copy-Doc $hwGoldenValues[$step]
            $hwChanged.Remove($name)
            Refuses { ConvertTo-VLiteS8DrvRequest $hwDefinition '0123456789ab' '0123456789abcdef0123456789abcdef' $hwGoldenDigest 0 $hwChanged } "(?-i)\Athe $step request takes exactly the values \["
        }
        $hwChanged = Copy-Doc $hwGoldenValues[$step]
        $hwChanged.unknown = 'x'
        Refuses { ConvertTo-VLiteS8DrvRequest $hwDefinition '0123456789ab' '0123456789abcdef0123456789abcdef' $hwGoldenDigest 0 $hwChanged } "(?-i)\Athe $step request takes exactly the values \["
    }
    $hwChanged = Copy-Doc $hwGoldenValues.suffix
    $hwChanged.successor_route.byte_length = 16384
    $null = ConvertTo-VLiteS8DrvRequest @($hwGoldenSteps | Where-Object { $_.step -ceq 'suffix' })[0] '0123456789ab' '0123456789abcdef0123456789abcdef' $hwGoldenDigest 0 $hwChanged
    $hwChanged = Copy-Doc $hwGoldenValues.xfer
    $hwChanged.request.byte_length = 1048576
    $null = ConvertTo-VLiteS8DrvRequest @($hwGoldenSteps | Where-Object { $_.step -ceq 'xfer' })[0] '0123456789ab' '0123456789abcdef0123456789abcdef' $hwGoldenDigest 0 $hwChanged
    $hwMaxBytes = $script:VLiteS8RequestMaxBytes
    try {
        $script:VLiteS8RequestMaxBytes = 1070
        Refuses { ConvertTo-VLiteS8DrvRequest $hwD9Definition '0123456789ab' '0123456789abcdef0123456789abcdef' $hwGoldenDigest 0 $hwGoldenValues.d9 } '(?-i)\Athe d9 request is over 1070 bytes\z'
        $script:VLiteS8RequestMaxBytes = 1071
        $null = ConvertTo-VLiteS8DrvRequest $hwD9Definition '0123456789ab' '0123456789abcdef0123456789abcdef' $hwGoldenDigest 0 $hwGoldenValues.d9
    } finally { $script:VLiteS8RequestMaxBytes = $hwMaxBytes }
    Assert ($script:VLiteS8RequestMaxBytes -eq 16384 -and $script:VLiteS8RequestRouteMaxBytes -eq 16384 -and $script:VLiteS8RequestArtifactMaxBytes -eq 1048576) 'The request, route or artifact bound is not the addendum''s'
    # HW4-05 and HW4-01: the table refuses at plan time, in every mode: a step whose job name for its last n would not fit
    # the job grammar (never truncated), a pool past one digit or below one, a duplicate or unknown verb, flag or type, a
    # run-time value or a route file among the fixed args. A 10-job pool of a 6-character step still fits.
    $hwProduction = $script:VLiteS8RequestSteps
    $hwProductionArgs = $script:VLiteS8RequestStepArgs
    function Set-HwTable([int]$Index, [string]$Field, $Value) {
        $script:VLiteS8RequestSteps = @(for ($i = 0; $i -lt $hwProduction.Count; $i++) {
            $copy = [ordered]@{}
            foreach ($key in @($hwProduction[$i].Keys)) { $copy[$key] = $hwProduction[$i][$key] }
            if ($i -eq $Index) { if ($null -eq $Value) { $copy.Remove($Field) } else { $copy[$Field] = $Value } }
            $copy })
    }
    try {
        Set-HwTable 4 'pool' 10
        Assert ((@((Get-VLiteS8RequestSteps $runId)[4].jobs) | Select-Object -Last 1) -ceq "vha-s8-$runId-drv-suffix-9" -and "vha-s8-$runId-drv-suffix-9".Length -eq 32) 'A pool of 10 does not name suffix-9 at 32 characters'
        foreach ($case in @(
            @(4, 'step', 'suffixx', "(?-i)driver step 'suffixx-0' makes the job name 'vha-s8-$runId-drv-suffixx-0' \(33 characters\), which doesn't fit the Container Apps job grammar .*never truncated or hashed\z"),
            @(1, 'step', 'Xfer', "(?-i)\Adriver step name 'Xfer-0' must be lowercase letters and digits in hyphen-separated words\z"),
            @(0, 'pool', 11, "(?-i)\Arequest step 'd9' needs a pool of 1 to 10 jobs: n is one ASCII digit\z"),
            @(0, 'pool', 0, "(?-i)\Arequest step 'd9' needs a pool of 1 to 10 jobs: n is one ASCII digit\z"),
            @(0, 'pool', '2', "(?-i)\Arequest step 'd9' needs a pool of 1 to 10 jobs: n is one ASCII digit\z"),
            @(1, 'step', 'seed', "(?-i)\Arequest step 'seed' is listed twice\z"),
            @(2, 'step', 'd9', "(?-i)\Arequest step 'd9' is listed twice\z"),
            @(0, 'verb', @('gateway', 'serve'), "(?-i)\Arequest step 'd9' must run one of the server's offline verbs \(authority, tenant-deployment, control-state\)\z"),
            @(0, 'verb', @('tenant-deployment'), "(?-i)\Arequest step 'd9' must run one of the server's offline verbs"),
            @(0, 'flag', '--tenant', "(?-i)\Arequest step 'd9' needs its own request flag\z"),
            @(0, 'flag', 'request', "(?-i)\Arequest step 'd9' needs its own request flag\z"),
            @(3, 'values', [ordered]@{ operation_id = 'route' }, "(?-i)\Arequest step 'stage' value operation_id names no known type\z"),
            @(3, 'values', [ordered]@{}, "(?-i)\Arequest step 'stage' must declare its values\z"),
            @(3, 'route', '/run/vlite/route.json', "(?-i)\Aa request step is exactly its step name, verb, request flag, pool and values\z"),
            @(3, 'pool', $null, "(?-i)\Aa request step is exactly its step name, verb, request flag, pool and values\z"))) {
            Set-HwTable $case[0] $case[1] $case[2]
            Refuses { Get-VLiteS8RequestSteps $runId } $case[3]
        }
        Set-HwTable 4 'step' 'suffixx'
        Refuses { New-VLiteS8Plan $manifest $scratch } "makes the job name 'vha-s8-$runId-drv-suffixx-0' \(33 characters\)"
        $script:VLiteS8RequestSteps = $hwProduction
        foreach ($case in @(
            @(@('--operation', '<operation>'), "(?-i)\Aa request step's fixed args name <operation>, but a pre-created job's body takes no run-time value: its per-invocation values arrive only in its request \(decision 41\)\z"),
            @(@('--object=<object>'), "(?-i)\Aa request step's fixed args name --object=<object>, but a pre-created job's body takes no run-time value"),
            @(@('--successor-route-file', '/run/vlite/route.json'), "(?-i)\Aa request step's fixed args name /run/vlite/route\.json: a step reads only drv's projected files"),
            @(@('--staging-dir', '/data'), $null))) {
            $script:VLiteS8RequestStepArgs = @($hwProductionArgs) + @($case[0])
            if ($null -eq $case[1]) { $null = Get-VLiteS8RequestSteps $runId } else { Refuses { Get-VLiteS8RequestSteps $runId } $case[1] }
        }
    } finally {
        $script:VLiteS8RequestSteps = $hwProduction
        $script:VLiteS8RequestStepArgs = $hwProductionArgs
    }
    # The seed ID is the first 32 hex characters of SHA-256("vlite.dd009-s8-seed-id/1|<runId>"), so a retried run
    # names the same seed. The golden values were computed outside PowerShell.
    Assert ((Get-VLiteS8SeedId $runId) -ceq '2a86946d68dedbf501061905a9466239' -and (Get-VLiteS8SeedId 'aaaaaaaaaaaa') -ceq 'd6047625fb01fcd6209bf8d47d60b485') 'The seed ID is not the first 32 hex characters of SHA-256(vlite.dd009-s8-seed-id/1|<runId>)'
    foreach ($bad in @('ABCDEF123456', '123456abcde', '123456abcdef0', '', "123456abcdef`n", 'zzzzzzzzzzzz')) {
        Refuses { Get-VLiteS8SeedId $bad } 'the seed ID derives from a run ID of 12 lowercase hex characters'
    }
    # Each run-time value follows the product's own check (drift-guarded below), admitted at its step.
    $seedStep = Get-VLiteS8PlanStep $d2Plan 'seed'
    $seedValues = [ordered]@{ installation = $manifest.identity.installationId; scope = $manifest.identity.scopeId; seed = (Get-VLiteS8SeedId $runId)
        tenant = $manifest.identity.tenantId }
    Assert ((ConvertTo-VLiteS8Canonical (Assert-VLiteS8StepValues $seedStep $seedValues)) -ceq (ConvertTo-VLiteS8Canonical $seedValues)) 'The seed step does not admit the run identity and its seed ID'
    foreach ($case in @(@('installation', 'A1B2C3D4E5F60718'), @('installation', 'a1b2c3d4e5f6071'), @('installation', 'installation-1'),
        @('scope', 'scope/1'), @('scope', ''), @('scope', ('s' * 129)), @('scope', "scope-1`n"), @('seed', '2A86946D68DEDBF501061905A9466239'),
        @('seed', 'a86946d68dedbf501061905a9466239'), @('tenant', 'synthetic-1'), @('tenant', ('F' * 32)), @('tenant', ('f' * 33)))) {
        $changed = [ordered]@{}
        foreach ($key in @($seedValues.Keys)) { $changed[$key] = $seedValues[$key] }
        $changed[$case[0]] = $case[1]
        Refuses { Assert-VLiteS8StepValues $seedStep $changed } "driver step 'seed' value $($case[0]) does not match its grammar \($($case[0])\)"
    }
    $bindingStep = Get-VLiteS8PlanStep $d2Plan 'binding'
    foreach ($object in @('control.json', 'a.b_c-d', '...', ('o' * 128), 'owner.json.v2', 'sets')) {
        $null = Assert-VLiteS8StepValues $bindingStep @{ tenant = $manifest.identity.tenantId; object = $object }
    }
    foreach ($object in @('Control.json', 'a/b', '.', '..', 'owner.json', 'catalog.json', 'authority.json', 'auto-failover.json',
        'lifecycle-guard.json', ('o' * 129), '', 'a b', "control.json`n")) {
        Refuses { Assert-VLiteS8StepValues $bindingStep @{ tenant = $manifest.identity.tenantId; object = $object } } "driver step 'binding' value object does not match its grammar \(object\)"
    }
    # Drift guards: each step's flags, values, paths and dimensions are the product's own, read from this checkout.
    function Get-RustTrimmed([string]$Path) { @([IO.File]::ReadAllLines((Join-Path $script:VLiteS8Repo $Path)) | ForEach-Object { $_.Trim() }) }
    function Get-RustBlock([string[]]$Lines, [string]$First, [string]$Last) {
        # The trimmed lines after the one line equal to $First, up to the next line equal to $Last.
        $starts = @(for ($i = 0; $i -lt $Lines.Count; $i++) { if ($Lines[$i] -ceq $First) { $i } })
        if ($starts.Count -ne 1) { return @("$($starts.Count) lines are $First") }
        for ($j = $starts[0] + 1; $j -lt $Lines.Count; $j++) {
            if ($Lines[$j] -ceq $Last) {
                if ($j -eq $starts[0] + 1) { return @() }
                return @($Lines[($starts[0] + 1)..($j - 1)])
            }
        }
        return @("$First does not close")
    }
    function Get-RustFlags([string[]]$Lines) { @(foreach ($line in $Lines) { foreach ($match in [regex]::Matches($line, '"(--[a-z][a-z-]*)"')) { $match.Groups[1].Value } }) }
    function Test-RustLine([string[]]$Lines, [string]$Line) { @($Lines | Where-Object { $_ -ceq $Line }).Count -eq 1 }
    $authorityLines = Get-RustTrimmed 'src/server/writer_authority.rs'
    $seedAllowed = @('--target-file', '--shared-key-file') + @(Get-RustFlags (Get-RustBlock $authorityLines '"seed-publish" => allowed.extend([' ']),'))
    Assert ((Test-RustLine $authorityLines 'let mut allowed = vec!["--target-file", "--shared-key-file"];') -and ($seedAllowed -join ',') -ceq
        '--target-file,--shared-key-file,--installation-id,--scope-id,--archive-policy-file,--staging-dir,--seed-id,--dimensions,--tenant-id,--approve-no-readers') "authority seed-publish admits other flags: $($seedAllowed -join ', ')"
    $seedRequired = @([regex]::Matches((Get-IdentityRustBody 'src/server/writer_authority/seed_publication.rs' '\Apub\(super\) fn command\(\z'),
        'required\("(--[a-z][a-z-]*)"\)') | ForEach-Object { $_.Groups[1].Value })
    Assert (($seedRequired -join ',') -ceq '--target-file,--installation-id,--scope-id,--archive-policy-file,--staging-dir,--seed-id,--dimensions') "authority seed-publish requires other flags: $($seedRequired -join ', ')"
    Assert ((Test-RustLine $seedLines 'const ABSENT_V1: &str = "absent-v1";') -and (Test-RustLine $seedLines 'if version.to_str() != Some(ABSENT_V1) {') -and
        (Test-RustLine $seedLines 'values.remove("--tenant-id"),') -and (Test-RustLine $seedLines 'values.remove("--approve-no-readers"),') -and
        (Test-RustLine $seedLines '"--tenant-id and --approve-no-readers are required together",') -and
        (Test-RustLine $seedLines '.ok_or_else(|| usage("--seed-id must be 32 lowercase hexadecimal characters"))?;')) 'seed-publish no longer takes --seed-id as 32 lowercase hex and the pair --tenant-id --approve-no-readers absent-v1'
    Assert ((Test-RustLine (Get-RustTrimmed 'src/lib.rs') 'pub const MAX_DIMENSIONS: usize = 65_536;') -and
        (Test-RustLine (Get-RustTrimmed 'src/server/tenant_provisioning/seed.rs') 'if !(1..=MAX_DIMENSIONS).contains(&dimensions) {') -and
        (Test-RustLine (Get-RustTrimmed 'src/server/tenant_provisioning.rs') 'seed::SeedConfig::new(dimensions, seed::Encryption::None, br#"{"mode":"empty"}"#)?;') -and
        [int]$script:VLiteS8SeedDimensions -ge 1 -and [int]$script:VLiteS8SeedDimensions -le 65536) 'The seed is no longer an empty, unencrypted manifest whose dimensions are 1..MAX_DIMENSIONS, so its pinned 8 needs a new ruling'
    $adminLines = Get-RustTrimmed 'src/server/tenant_provisioning/admin.rs'
    $bindingAllowed = @(Get-RustFlags (Get-RustBlock $adminLines 'let mut allowed = vec![' '];'))
    Assert ((Test-RustLine $adminLines 'const AUTHORITY: [&str; 2] = ["--authority-target-file", "--authority-shared-key-file"];') -and
        (Test-RustLine $adminLines 'None if verb == "campaign-binding" => allowed.extend(["--tenant"].iter().chain(&AUTHORITY)),') -and
        ($bindingAllowed -join ',') -ceq '--target-file,--object,--shared-key-file,--admin-dir') "tenant-deployment campaign-binding admits other flags: $($bindingAllowed -join ', ')"
    $bindingAllowed += @('--tenant', '--authority-target-file', '--authority-shared-key-file')
    $bindingArm = @(Get-RustBlock $adminLines 'None if verb == "campaign-binding" => {' '}')
    Assert ((Test-RustLine $adminLines 'target_file: PathBuf::from(required("--target-file")?),') -and (Test-RustLine $adminLines 'object: utf8("--object", required("--object")?)?,') -and
        (Test-RustLine $adminLines 'let admin_dir = PathBuf::from(required("--admin-dir")?);') -and
        (Test-RustLine $adminLines 'let (directory, lock) = hold_admin_dir(&admin_dir, USAGE)') -and
        (Test-RustLine $adminLines 'format!("--admin-dir must be an existing admin directory; usage: {usage}"),') -and
        $bindingArm -ccontains 'authority_files.ok_or_else(|| usage("--authority-target-file is required"))?;' -and
        $bindingArm -ccontains 'tenant: utf8("--tenant", required("--tenant")?)?,') 'campaign-binding no longer requires --target-file, --object, --admin-dir (an existing directory), --tenant and --authority-target-file'
    $bindingRequired = @('--target-file', '--object', '--admin-dir', '--tenant', '--authority-target-file')
    # N5: control-state publish admits --target-file, --object, --shared-key-file, --admin-dir and --directory-file (update
    # alone adds its mutations), and requires the target, the object and an existing admin directory, which the command
    # can't make, having no shell. It creates generation 1 only when no object exists (control_state_exists), from the
    # admin directory's credentials and tenants, a missing file being an empty store, and the directory file's routes or
    # none. The step passes no --directory-file (ruling (c)) and no shared key, and its admin directory is /data (ruling (b)).
    $controlLines = Get-RustTrimmed 'src/server/gateway_mode.rs'
    $controlAllowed = @(Get-RustFlags (Get-RustBlock $controlLines 'let mut allowed = vec![' '];'))
    $controlBody = Get-IdentityRustBody 'src/server/gateway_mode.rs' '\Apub fn control_state_command\(args: &\[OsString\]\) -> Result<Value, String> \{\z'
    $controlCreate = Get-IdentityRustBody 'src/server/control_state.rs' '\A    pub\(super\) fn create\(&self, snapshot: Snapshot, now: u64\) -> Result<Snapshot, ApiError> \{\z'
    $controlEmpty = @(foreach ($store in @(
            @('src/server/credentials.rs', '\A    pub\(super\) fn load\(directory: &FilePath\) -> std::io::Result<Self> \{\z',
                'let path = directory.join(FILE); let entries = match std::fs::symlink_metadata(&path) { Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),'),
            @('src/server/tenants.rs', '\A    pub fn load\(directory: &std::path::Path\) -> std::io::Result<Self> \{\z',
                'let path = directory.join("tenants.json"); let tenants: Vec<Tenant> = match std::fs::symlink_metadata(&path) { Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),'))) {
        (Get-IdentityRustBody $store[0] $store[1]).StartsWith($store[2], [StringComparison]::Ordinal)
    })
    Assert (($controlAllowed -join ',') -ceq '--target-file,--object,--shared-key-file,--admin-dir,--directory-file' -and
        $controlBody.Contains('Some("publish") => true,') -and $controlBody.Contains('if !publish { allowed.extend([') -and
        $controlBody.Contains('target_file: PathBuf::from(required("--target-file")?),') -and $controlBody.Contains('object: utf8("--object", required("--object")?)?,') -and
        $controlBody.Contains('let admin_dir = PathBuf::from(required("--admin-dir")?);') -and
        $controlBody.Contains('.ok_or_else(|| usage("--admin-dir must be an existing admin directory"))?;') -and
        $controlBody.Contains('let snapshot = if publish { let snapshot = Snapshot::import(&credentials, Some(&tenants)).map_err(api)?; let snapshot = snapshot.with_directory(directory.unwrap_or_default()); objects.create(snapshot, now).map_err(api)?') -and
        $controlCreate.Contains('match self.write(&bytes, Cond::Create) {') -and $controlCreate.Contains('"control_state_exists",') -and
        @($controlEmpty | Where-Object { $_ -ne $true }).Count -eq 0) "control-state publish admits other flags, no longer requires --target-file, --object and an existing --admin-dir, or no longer creates generation 1 only when none exists, from stores a missing file leaves empty: $($controlAllowed -join ', ')"
    $controlRequired = @('--target-file', '--object', '--admin-dir')
    $controlArguments = @((Get-VLiteS8PlanStep $d2Plan 'control').args)
    Assert ((Get-VLiteS8ArgumentValue $controlArguments '--admin-dir') -ceq '/data' -and $controlArguments -cnotcontains '--directory-file' -and
        $controlArguments -cnotcontains '--shared-key-file' -and ($controlArguments[0..1] -join ' ') -ceq 'control-state publish') 'N5: the control step is not control-state publish from /data with no directory file and no shared key'
    # Batch 73: transfer-report admits campaign-binding's flags exactly (every verb's four, --tenant and the authority pair)
    # and requires --tenant and --authority-target-file, besides every verb's --target-file, --object and an existing
    # --admin-dir (pinned above with campaign-binding's), and runs transfer::report_to over the authority and the tenant,
    # which writes its marker line first (S5's amendment A). The step passes campaign-binding's arguments under its own
    # verb, with no shared key.
    $reportAllowed = @('--target-file', '--object', '--shared-key-file', '--admin-dir', '--tenant', '--authority-target-file', '--authority-shared-key-file')
    $reportArm = @(Get-RustBlock $adminLines 'None if verb == "transfer-report" => Command::TransferReport {' '},')
    Assert ((Test-RustLine $adminLines 'None if verb == "transfer-report" => allowed.extend(["--tenant"].iter().chain(&AUTHORITY)),') -and
        (Test-RustLine $adminLines 'Command::TransferReport { tenant, authority } => {') -and (Test-RustLine $adminLines 'transfer::report_to(&deployments.objects, &authority, &tenant, out)') -and
        ($reportArm -join "`n") -ceq (@('tenant: utf8("--tenant", required("--tenant")?)?,', 'authority: connect(',
            'authority_files.ok_or_else(|| usage("--authority-target-file is required"))?,', ')?,') -join "`n")) "transfer-report no longer admits campaign-binding's flags, or no longer requires --tenant and --authority-target-file: $($reportArm -join ' ')"
    $reportRequired = @('--target-file', '--object', '--admin-dir', '--tenant', '--authority-target-file')
    $reportArguments = @((Get-VLiteS8PlanStep $d2Plan 'report').args)
    $bindingArguments = @((Get-VLiteS8PlanStep $d2Plan 'binding').args)
    Assert (($reportArguments[0..1] -join ' ') -ceq 'tenant-deployment transfer-report' -and $reportArguments.Count -eq $bindingArguments.Count -and
        ($reportArguments[2..($reportArguments.Count - 1)] -join ' ') -ceq ($bindingArguments[2..($bindingArguments.Count - 1)] -join ' ') -and
        $reportArguments -cnotcontains '--shared-key-file' -and $reportArguments -cnotcontains '--authority-shared-key-file') 'Batch 73: the report step is not transfer-report with campaign-binding''s arguments and no shared key'
    # S5's amendment A: the first line is "<REPORT_MARKER> <JCS>" in campaign-binding's grammar, under the marker the reader
    # reads, and its JSON's members are exactly the closed sets the check holds (ConvertFrom-VLiteS8TransferReport):
    # ReportLine's, then its target's, tenant's and acknowledgement's, with the generation and the epoch as decimal
    # strings (DecimalU64). The wire is JCS, so the struct's field order is not compared.
    $transferLines = Get-RustTrimmed 'src/server/tenant_provisioning/transfer.rs'
    foreach ($shape in @(@('struct ReportLine<''a> {', 'top'), @('struct ReportedTarget {', 'target'), @('struct ReportedTenant {', 'tenant'),
        @('struct ReportAcknowledgement<''a> {', 'acknowledgement'))) {
        $fields = [string[]]@(Get-RustBlock $transferLines $shape[0] '}' | ForEach-Object { if ($_ -cmatch '\A([a-z_]+): ') { $Matches[1] } else { "?$_" } })
        [Array]::Sort($fields, [StringComparer]::Ordinal)
        Assert (($fields -join ',') -ceq ($script:VLiteS8ReportMembers[$shape[1]] -join ',')) "transfer-report's $($shape[1]) members are not the check's: $($fields -join ', ')"
    }
    Assert ((Test-RustLine $transferLines "pub(super) const REPORT_MARKER: &str = `"$script:VLiteS8ReportMarker`";") -and
        (Test-RustLine $transferLines 'let written = super::campaign_binding::write_line(out, REPORT_MARKER, &line);') -and
        @(Get-RustBlock $transferLines 'struct ReportedTarget {' '}') -ccontains 'lifecycle_generation: DecimalU64,' -and
        @(Get-RustBlock $transferLines 'struct ReportAcknowledgement<''a> {' '}') -ccontains 'expected_epoch: DecimalU64,') 'transfer-report no longer writes its first line under the reader''s marker, or its generation and epoch are not decimal strings'
    foreach ($check in @(@('seed', $seedAllowed, (@($seedRequired) + @('--tenant-id', '--approve-no-readers'))), @('binding', $bindingAllowed, $bindingRequired),
        @('control', $controlAllowed, $controlRequired), @('report', $reportAllowed, $reportRequired))) {
        $arguments = @((Get-VLiteS8PlanStep $d2Plan $check[0]).args)
        $flags = @($arguments | Where-Object { $_.StartsWith('--') })
        $unknown = @($flags | Where-Object { $_ -cnotin $check[1] })
        $missing = @($check[2] | Where-Object { $_ -cnotin $flags })
        Assert ($unknown.Count -eq 0 -and $missing.Count -eq 0 -and @($flags | Sort-Object -Unique).Count -eq $flags.Count) "The $($check[0]) step's flags are not the product's: unknown [$($unknown -join ', ')], missing [$($missing -join ', ')]"
        for ($i = 2; $i -lt $arguments.Count; $i += 2) {
            Assert ($arguments[$i].StartsWith('--') -and $i + 1 -lt $arguments.Count -and -not $arguments[$i + 1].StartsWith('--')) "The $($check[0]) step's arguments are not one value per flag"
        }
    }
    # The object grammar is control_state::valid_object_name without a slash.
    Assert ((Get-IdentityRustBody 'src/server/control_state.rs' '\Apub\(super\) fn valid_object_name\(name: &str\) -> bool \{\z') -ceq (@(
        '(1..=256).contains(&name.len())', '&& name.bytes().all(|b| {',
        "b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'_' | b'/' | b'-')", '})', '&& name', ".split('/')",
        '.all(|segment| !matches!(segment, "" | "." | ".."))', '&& !matches!(', 'name,', '"owner.json"', '| "catalog.json"', '| "authority.json"',
        '| "auto-failover.json"', '| "lifecycle-guard.json"', ')', '&& !name.starts_with("sets/")', '&& !name.starts_with("reader-pins/")',
        '&& !name.starts_with("tenant-operations/")') -join ' ')) 'control_state::valid_object_name changed, which the binding step''s object grammar follows'
    # The image's runtime stage creates /data and /admin for its unprivileged user: seed-publish stages in /data
    # (drv's EmptyDir), and campaign-binding needs --admin-dir to be an existing directory it can lock.
    $dockerfile = @([IO.File]::ReadAllLines((Join-Path $script:VLiteS8Repo 'Dockerfile')) | ForEach-Object { $_.Trim() })
    $runtimeAt = [Array]::IndexOf([string[]]$dockerfile, 'FROM debian:bookworm-slim AS runtime')
    $runtimeStage = @(for ($i = $runtimeAt + 1; $runtimeAt -ge 0 -and $i -lt $dockerfile.Count -and -not $dockerfile[$i].StartsWith('FROM '); $i++) { $dockerfile[$i] })
    Assert ($runtimeStage -ccontains '&& mkdir /data \' -and $runtimeStage -ccontains '&& mkdir /admin \' -and $runtimeStage -ccontains '&& chown vlite:vlite /data /admin \' -and
        $runtimeStage -ccontains 'USER 10001:10001' -and $dockerfile -ccontains 'FROM runtime AS api') 'The api image no longer creates /data and /admin for its unprivileged user'
    Assert ((@($script:VLiteS8DriverDirectories) -join ',') -ceq '/admin,/data') 'A step may write somewhere other than /data and /admin'
    # The policy drv projects: backup_policy.rs Policy's fields, each struct denying unknown fields, whose target is
    # cloud_backup.rs Target, which holds no secret; seed-publish admits it only on its own target, enabled.
    $policyLines = Get-RustTrimmed 'src/server/backup_policy.rs'
    $backupLines = Get-RustTrimmed 'src/server/cloud_backup.rs'
    foreach ($struct in @(@('Policy', $policyLines), @('ArchivePolicy', $policyLines), @('DisposableWriterPolicy', $policyLines), @('Target', $backupLines))) {
        $at = [Array]::IndexOf([string[]]$struct[1], "pub(super) struct $($struct[0]) {")
        [string[]]$fields = @(Get-RustBlock $struct[1] "pub(super) struct $($struct[0]) {" '}' | ForEach-Object { if ($_ -cmatch '\Apub ([a-z_]+):') { $Matches[1] } })
        [Array]::Sort($fields, [StringComparer]::Ordinal)
        $expected = @(switch ($struct[0]) { 'Target' { 'account', 'auth', 'client_id', 'container', 'coordination_container', 'endpoint', 'prefix' }
            default { $script:VLiteS8PolicyFields[$struct[0]] } })
        Assert ($at -gt 0 -and $struct[1][$at - 1] -ceq '#[serde(deny_unknown_fields)]' -and ($fields -join ',') -ceq ($expected -join ',')) "$($struct[0]) no longer denies unknown fields or has other fields: $($fields -join ', ')"
    }
    Assert ((Test-RustLine $backupLines '/// Where the sets live. Holds no secret: managed identity needs none and the') -and
        ((Get-IdentityRustBody 'src/server/backup_policy.rs' '\Apub\(super\) fn check_writer_target\(target: &Target, expected: &Target\) -> Result<\(\), ApiError> \{\z') -cmatch
            [regex]::Escape('if target.account != expected.account || target.container != expected.container || target.coordination_container != expected.coordination_container || target.prefix != expected.prefix || target.endpoint != expected.endpoint {')) -and
        (Test-RustLine $policyLines 'if !policy.enabled || policy.archive_interval_ms().is_none() {') -and
        (Test-RustLine $policyLines 'let archive = self.archive.as_ref().filter(|a| a.enabled)?;')) 'seed-publish no longer admits the policy on its own target, enabled and archiving, or the target may hold a secret'

    # Item 5 (F2g): driver step jobs vha-s8-<run>-drv-<step>, one per driver command line, under the
    # coordinator's seven conditions, over the fake ARM. The suite installs a fixture catalog for them:
    # a step with a run-time value, one without, and one whose job name is exactly 32 characters.
    $f2gProduction = $script:VLiteS8DriverSteps
    Update-HwCreatedAt @($e3Manifest)
    $f2gOperation = (Get-VLiteS8Sha256 $utf8.GetBytes('f2g-operation')).Substring(0, 32)
    $f2gCatalog = @(
        @{ step = 'status'; args = @('tenant-deployment', 'status', '--operation', '<operation>'); values = @{ operation = 'operation' } },
        @{ step = 'show'; args = @('authority', 'show', '--target-file', '/run/vlite/archive-target.json'); values = @{} },
        @{ step = 'publish8'; args = @('control-state', 'publish'); values = @{} })
    $f2gJob = @{}
    foreach ($step in 'status', 'show', 'publish8') { $f2gJob[$step] = "$provider/Microsoft.App/jobs/vha-s8-$runId-drv-$step" }
    $script:VLiteS8DriverSteps = $f2gCatalog
    $f2gPlan = New-VLiteS8Plan $manifest $scratch
    $f2gOwned = @(foreach ($entry in @($f2gPlan.resources) + @($f2gPlan.grants)) { $entry.id })
    $f2gCleanup = Copy-Doc $cleanup
    $f2gCleanup.planSha256 = $f2gPlan.planSha256
    function New-F2gRun([string]$Name, [int]$PollSeconds = 1, [int]$Deadline = 10, [int]$JobFailures = 0,
        [switch]$WithoutDrv, [string]$JobOperationKind = 'AzureAsyncOperation') {
        # A run through slice D3 (D2 creates, keygen, the apps and the driver job) on its own fake ARM.
        $arm = New-VLiteS8FakeArm
        $arm.JobCreateFailures = $JobFailures
        $arm.JobCreateOperationKind = $JobOperationKind
        $transport = New-VLiteS8ArmTransport -Send $arm.Send -OwnedIds $f2gOwned -RunTokens @($runId) -Sleep { param($Seconds) } `
            -PollSeconds $PollSeconds -DeadlineSeconds $Deadline
        $baseline = Read-VLiteS8Baseline $f2gPlan $transport
        $import = $f2gPlan.imports[$registryId]
        $tags = @{ vliteMeasurementOperation = $import.operationId; vliteMeasurementPlan = $import.planSha256; vliteMeasurementBody = $import.bodySha256 }
        foreach ($key in @($import.tagsExpected.Keys)) { $tags[$key] = $import.tagsExpected[$key] }
        Add-VLiteS8FakeArmItem $arm $registryId 'Microsoft.ContainerRegistry/registries' @{ name = "vhas8${runId}acr"; location = 'westus2'
            tags = $tags; properties = @{ loginServer = $login } }
        $path = Join-Path $scratch "$Name.jsonl"
        $run = @{ Arm = $arm; Path = $path; Transport = $transport; Baseline = $baseline; Persist = (New-VLiteS8LedgerWriter $path)
            Ledger = [Collections.Generic.List[object]]::new() }
        Invoke-VLiteS8Provision $f2gPlan $run.Ledger $run.Transport $run.Persist
        $run.Material = Invoke-D3Keygen $f2gPlan
        $run.Material.writerImageCapacity = $d3CapacityText
        $roles = if ($WithoutDrv) { @('w0', 'gw') } else { $script:VLiteS8AppOrder }
        $null = Invoke-VLiteS8ProvisionApps $f2gPlan $run.Ledger $roles $run.Material $run.Transport $run.Persist
        $run.Start = $arm.Requests.Count
        return $run
    }
    function Get-F2gHistory($Run, [string]$Id) {
        @(foreach ($line in [IO.File]::ReadAllLines($Run.Path)) {
            $entry = ConvertFrom-VLiteS8Json $line
            if ($entry.resourceId -ceq $Id) { "$($entry.result)|$($entry.cleanupState)|$($entry.executionStatus)|$($null -ne $entry.executionName)|$($entry.deleteOperationKind)|$($entry.deleteAccepted)" }
        })
    }
    function Get-F2gWrites($Run) { @($Run.Arm.Requests | Select-Object -Skip $Run.Start | Where-Object { $_.method -cin @('POST', 'DELETE') }) }

    # Coordinator ruling 2: every failed job attempt is retained and deleted before a bounded retry.
    function Assert-JobRetryEvidence($Run, [string]$Id, [int]$Failures) {
        $attempts = @($Run.Ledger | Where-Object { $_.resourceId -ceq $Id })
        Assert ($attempts.Count -eq $Failures + 1) 'Job retry: wrong attempt count'
        for ($i = 0; $i -lt $Failures; $i++) {
            $op = $attempts[$i]
            Assert ($op.jobCreate.outcome -ceq 'Failed' -and $op.jobCreate.operationBody -match '"status":\s*"Failed"' -and
                $op.jobCreate.operationSha256 -ceq (Get-VLiteS8Sha256 $utf8.GetBytes($op.jobCreate.operationBody))) 'Job retry: failed operation body not retained with its hash'
            Assert ($op.jobCreate.readbackBody -match '"triggerType":\s*"Schedule"' -and
                $op.jobCreate.readbackSha256 -ceq (Get-VLiteS8Sha256 $utf8.GetBytes($op.jobCreate.readbackBody))) 'Job retry: failed GET body not retained with its hash'
            Assert ($op.result -ceq 'Absent' -and $op.cleanupState -ceq 'Confirmed') 'Job retry: failed attempt not deleted'
            $expected = (Get-VLiteS8OperationId (Get-VLiteS8OwnedEntry $f2gPlan $Id)) + "-retry$($i + 1)"
            Assert ($attempts[$i + 1].operationId -ceq $expected) 'Job retry: non-deterministic operation ID'
        }
        $writes = @($Run.Arm.Requests | Where-Object { $_.path -clike "$Id[?]*" -and $_.method -cin @('PUT', 'DELETE') })
        Assert (($writes[0..($Failures * 2)] | ForEach-Object { $_.method }) -join ',' -ceq
            ((@(for ($i = 0; $i -lt $Failures; $i++) { 'PUT'; 'DELETE' }) + @('PUT')) -join ',')) 'Job retry: re-create without delete'
        Assert (@($writes | Where-Object { $_.method -ceq 'DELETE' -and -not $_.headers['If-Match'] }).Count -eq 0) 'Job retry: missing conditional delete'
        $text = [IO.File]::ReadAllText($Run.Path)
        foreach ($value in (Get-VLiteS8SecretValues $f2gPlan 'drv' $Run.Material (Get-D2Op $Run $identityId.drv).clientId).Values) {
            Assert (-not $text.Contains($value)) 'Job retry: retained a secret value'
        }
        Assert ((Read-VLiteS8Ledger $Run.Path $f2gPlan).Count -eq $Run.Ledger.Count) 'Job retry: ledger cannot reload attempts'
    }
    $retryDrv = New-F2gRun 'retry-drv' -JobFailures 1
    Assert-JobRetryEvidence $retryDrv $jobId 1
    $retryLocation = New-F2gRun 'retry-location' -JobFailures 1 -JobOperationKind Location
    $locationAttempts = @($retryLocation.Ledger | Where-Object { $_.resourceId -ceq $jobId })
    Assert ($locationAttempts.Count -eq 2 -and $locationAttempts[0].jobCreate.outcome -ceq 'Failed' -and
        $locationAttempts[0].jobCreate.operationBody -ceq 'operation complete' -and
        $locationAttempts[0].jobCreate.operationSha256 -ceq (Get-VLiteS8Sha256 $utf8.GetBytes('operation complete')) -and
        $locationAttempts[0].jobCreate.readbackBody -match '"triggerType":\s*"Schedule"' -and $locationAttempts[1].jobCreate.matched) `
        'Job retry: Location failed resource outcome or opaque terminal body was lost'
    Assert ((Read-VLiteS8Ledger $retryLocation.Path $f2gPlan).Count -eq $retryLocation.Ledger.Count) 'Job retry: opaque Location evidence cannot reload'
    $retryStep = New-F2gRun 'retry-step'
    $retryStep.Arm.JobCreateFailures = 2
    $null = Invoke-VLiteS8DriverStep $f2gPlan $retryStep.Ledger 'show' @{} $retryStep.Material $retryStep.Transport $retryStep.Persist
    Assert-JobRetryEvidence $retryStep $f2gJob.show 2
    Assert (@($retryStep.Arm.Requests | Where-Object { $_.method -ceq 'POST' }).Count -eq 1) 'Job retry: did not start exactly once'
    $retryLimit = New-F2gRun 'retry-limit'
    $retryLimit.Arm.JobCreateFailures = 4
    Refuses { Invoke-VLiteS8DriverStep $f2gPlan $retryLimit.Ledger 'show' @{} $retryLimit.Material $retryLimit.Transport $retryLimit.Persist } `
        'job create Failed after three attempts; the run stops and normal cleanup deletes it by exact ID'
    Assert (@($retryLimit.Ledger | Where-Object { $_.resourceId -ceq $f2gJob.show }).Count -eq 3 -and
        @($retryLimit.Arm.Requests | Where-Object { $_.method -ceq 'POST' }).Count -eq 0) 'Job retry: exceeded limit or started Failed'
    $interruptedDelete = Copy-Doc @($retryLimit.Ledger | Where-Object { $_.resourceId -ceq $f2gJob.show } | Select-Object -Last 1)[0]
    $interruptedDelete.cleanupState = 'Dispatched'
    $beforeDeleteReplay = @($retryLimit.Arm.Requests | Where-Object { $_.method -ceq 'DELETE' }).Count
    Refuses { Remove-VLiteS8LedgeredResource $f2gPlan $interruptedDelete $retryLimit.Transport { param($Record) } } 'no delete replay or re-create'
    Assert (@($retryLimit.Arm.Requests | Where-Object { $_.method -ceq 'DELETE' }).Count -eq $beforeDeleteReplay) 'Job retry: interrupted failed-job delete replayed'
    Remove-VLiteS8Run $f2gPlan $retryLimit.Ledger $retryLimit.Baseline $retryLimit.Transport $f2gCleanup $retryLimit.Persist
    Assert (-not $retryLimit.Arm.Items.ContainsKey($f2gJob.show)) 'Job retry: normal cleanup did not delete final failure'
    $retryMismatch = New-F2gRun 'retry-mismatch' -WithoutDrv
    $retryMismatch.Arm.Hooks.Add(@{ method = 'PUT'; path = "$jobId[?]*"; times = 1; after = $true
        action = { param($Arm) $Arm.Items[$jobId].doc.properties.configuration.replicaTimeout = 1 }.GetNewClosure() })
    Refuses { Invoke-VLiteS8Create $f2gPlan $retryMismatch.Ledger (Get-VLiteS8OwnedEntry $f2gPlan $jobId) $retryMismatch.Transport $retryMismatch.Persist `
        -Injection @{ material = $retryMismatch.Material; ledger = $retryMismatch.Ledger } } 'differs from the admitted body'
    Assert (@($retryMismatch.Arm.Requests | Where-Object { $_.method -ceq 'POST' }).Count -eq 0) 'Job retry: mismatched drv started'
    Remove-VLiteS8Run $f2gPlan $retryMismatch.Ledger $retryMismatch.Baseline $retryMismatch.Transport $f2gCleanup $retryMismatch.Persist
    Assert (-not $retryMismatch.Arm.Items.ContainsKey($jobId)) 'Job retry: mismatched drv was not cleaned up'
    $retryNo404 = New-F2gRun 'retry-no-404'
    $retryNo404.Arm.JobCreateFailures = 1
    $retryInner = $retryNo404.Transport
    $retryFlags = @{ deleted = $false }
    $retryNo404Transport = {
        param($Request)
        if ($Request.action -ceq 'GetExact' -and $retryFlags.deleted -and $Request.id -ceq $f2gJob.show) {
            return @{ id = $Request.id; status = 'Present'; settled = $true }
        }
        $result = & $retryInner $Request
        if ($Request.action -ceq 'DeleteExact') { $retryFlags.deleted = $true }
        return $result
    }.GetNewClosure()
    Refuses { Invoke-VLiteS8DriverStep $f2gPlan $retryNo404.Ledger 'show' @{} $retryNo404.Material $retryNo404Transport $retryNo404.Persist } 'cleanup absence not confirmed'
    Assert (@($retryNo404.Ledger | Where-Object { $_.resourceId -ceq $f2gJob.show }).Count -eq 1 -and
        @($retryNo404.Arm.Requests | Where-Object { $_.method -ceq 'POST' }).Count -eq 0) 'Job retry: re-created without exact 404'
    $beforeDeleteReplay = @($retryNo404.Arm.Requests | Where-Object { $_.method -ceq 'DELETE' }).Count
    $retryNo404Reloaded = Read-VLiteS8Ledger $retryNo404.Path $f2gPlan
    $retryNo404Op = @($retryNo404Reloaded | Where-Object { $_.resourceId -ceq $f2gJob.show })[0]
    Remove-VLiteS8LedgeredResource $f2gPlan $retryNo404Op $retryNo404.Transport $retryNo404.Persist
    Assert ($retryNo404Op.result -ceq 'Absent' -and @($retryNo404.Arm.Requests | Where-Object { $_.method -ceq 'DELETE' }).Count -eq $beforeDeleteReplay) `
        'Job retry: accepted interrupted deletion did not reconcile without replay'
    $retryUnknown = New-F2gRun 'retry-unknown'
    $retryUnknown.Arm.Faults.Add(@{ method = 'PUT'; path = "$($f2gJob.show)[?]*"; status = 500
        body = '{"error":{"code":"InternalServerError"}}'; times = 1 })
    Refuses { Invoke-VLiteS8DriverStep $f2gPlan $retryUnknown.Ledger 'show' @{} $retryUnknown.Material $retryUnknown.Transport $retryUnknown.Persist } 'Unknown.*no retry'
    Assert ((Get-D2Op $retryUnknown $f2gJob.show).result -ceq 'Unknown' -and
        @($retryUnknown.Arm.Requests | Where-Object { $_.method -ceq 'PUT' -and $_.path -clike "$($f2gJob.show)[?]*" }).Count -eq 1) 'Job retry: Unknown was retried'
    $retryUnknownOperation = New-F2gRun 'retry-unknown-operation'
    $retryUnknownOperation.Arm.JobCreateFailures = 1
    $retryUnknownOperation.Arm.Hooks.Add(@{ method = 'PUT'; path = "$($f2gJob.show)[?]*"; times = 1; after = $true
        action = { param($Arm) foreach ($op in $Arm.Operations.Values) { $op.outcome = 'Unknown' } } })
    Refuses { Invoke-VLiteS8DriverStep $f2gPlan $retryUnknownOperation.Ledger 'show' @{} $retryUnknownOperation.Material `
        $retryUnknownOperation.Transport $retryUnknownOperation.Persist } 'operation not settled before the deadline'
    Assert (@($retryUnknownOperation.Arm.Requests | Where-Object { $_.method -ceq 'PUT' -and $_.path -clike "$($f2gJob.show)[?]*" }).Count -eq 1 -and
        @($retryUnknownOperation.Arm.Requests | Where-Object { $_.method -ceq 'POST' }).Count -eq 0) 'Job retry: unknown operation replayed'
    $retryApp = New-F2gRun 'retry-app'
    # A step-independent container app has the same existing Failed/no-retry behavior.
    Remove-VLiteS8LedgeredResource $f2gPlan (Get-D2Op $retryApp $appId.w0) $retryApp.Transport $retryApp.Persist
    $retryAppLedger = [Collections.Generic.List[object]]::new()
    foreach ($op in $retryApp.Ledger) { if ($op.resourceId -cne $appId.w0) { $retryAppLedger.Add($op) } }
    $retryApp.Arm.Outcome = 'Failed'
    Refuses { Invoke-VLiteS8Create $f2gPlan $retryAppLedger (Get-VLiteS8OwnedEntry $f2gPlan $appId.w0) $retryApp.Transport { param($Record) } `
        -Injection @{ material = $retryApp.Material; ledger = $retryAppLedger } } 'provisioned Failed; the run stops'
    Assert (@($retryAppLedger | Where-Object { $_.resourceId -ceq $appId.w0 }).Count -eq 1) 'Job retry: applied retry to app'
    # Every durable prefix represents a process dying immediately after that flushed record.
    foreach ($crashed in @(@{ run = $retryStep; id = $f2gJob.show }, @{ run = $retryDrv; id = $jobId }, @{ run = $retryUnknown; id = $f2gJob.show })) {
        $lines = [IO.File]::ReadAllLines($crashed.run.Path)
        for ($i = 0; $i -lt $lines.Count; $i++) {
            $record = ConvertFrom-VLiteS8Json $lines[$i]
            if ($record.resourceId -cne $crashed.id) { continue }
            $prefix = Join-Path $scratch 'retry-crash-prefix.jsonl'
            [IO.File]::WriteAllText($prefix, (($lines[0..$i] -join "`n") + "`n"), $utf8)
            $resumed = Read-VLiteS8Ledger $prefix $f2gPlan
            $before = $crashed.run.Arm.Requests.Count
            $newMaterial = Invoke-D3Keygen $f2gPlan
            if ($crashed.id -ceq $jobId) {
                Refuses { Invoke-VLiteS8Create $f2gPlan $resumed (Get-VLiteS8OwnedEntry $f2gPlan $jobId) $crashed.run.Transport $crashed.run.Persist `
                    -Injection @{ material = $newMaterial; ledger = $resumed } } 'never resumes or replays'
            } else {
                Refuses { Invoke-VLiteS8DriverStep $f2gPlan $resumed 'show' @{} $newMaterial $crashed.run.Transport $crashed.run.Persist } 'already ran|never resume'
            }
            Assert ($crashed.run.Arm.Requests.Count -eq $before) 'Job retry: resumed durable prefix replayed a request'
        }
    }
    foreach ($change in @(@{ outcome = 'Failed' }, @{ matched = $false }, @{ provisioningState = 'Failed' })) {
        $gate = Copy-Doc @($retryDrv.Ledger | Where-Object { $_.resourceId -ceq $jobId } | Select-Object -Last 1)[0]
        $gate.resourceId = $f2gJob.show; $gate.executionStatus = 'Dispatched'
        foreach ($key in $change.Keys) { $gate.jobCreate[$key] = $change[$key] }
        $gateLedger = [Collections.Generic.List[object]]::new(); $gateLedger.Add($gate)
        Refuses { Invoke-VLiteS8Transport Transport { throw 'Failed job reached StartJob' } `
            @{ action = 'StartJob'; id = $f2gJob.show; ledger = $gateLedger } $f2gPlan $gate } 'a start needs its confirmed step job'
    }
    $retryCommands = Get-VLiteS8DriverStepCommands $f2gPlan 'show'
    foreach ($retry in 1, 2) {
        $branch = @($retryCommands | Where-Object { $_.retry -eq $retry })
        Assert (($branch | ForEach-Object { "$($_.method) $($_.purpose)" }) -join ',' -ceq
            'GET readback,DELETE delete,GET until-operation-terminal,GET until-absent,GET absence,GET absence,PUT create,GET until-operation-terminal,GET until-present,GET readback') 'Job retry: missing planned request'
    }
    $retryAccepted = New-F2gRun 'retry-accepted-crash' -WithoutDrv
    $retryAccepted.Arm.JobCreateFailures = 1
    $acceptedWriter = $retryAccepted.Persist
    $acceptedCrash = @{ once = $true }
    $crashWriter = {
        param($Record)
        & $acceptedWriter $Record
        if ($Record.operationUrl -and $acceptedCrash.once) { $acceptedCrash.once = $false; throw 'process stopped after accepted record' }
    }.GetNewClosure()
    Refuses { Invoke-VLiteS8Create $f2gPlan $retryAccepted.Ledger (Get-VLiteS8OwnedEntry $f2gPlan $jobId) $retryAccepted.Transport $crashWriter `
        -Injection @{ material = $retryAccepted.Material; ledger = $retryAccepted.Ledger } } 'Unknown; no retry'
    $acceptedLines = [IO.File]::ReadAllLines($retryAccepted.Path)
    $retryAccepted.Path = Join-Path $scratch 'retry-accepted-crash-prefix.jsonl'
    [IO.File]::WriteAllText($retryAccepted.Path, (($acceptedLines[0..($acceptedLines.Count - 2)] -join "`n") + "`n"), $utf8)
    $retryAccepted.Persist = New-VLiteS8LedgerWriter $retryAccepted.Path
    $retryAccepted.Transport = New-VLiteS8ArmTransport -Send $retryAccepted.Arm.Send -OwnedIds $f2gOwned -RunTokens @($runId) `
        -Sleep { param($Seconds) } -PollSeconds 1 -DeadlineSeconds 10
    $reconciled = Read-VLiteS8Ledger $retryAccepted.Path $f2gPlan
    $reconciledJob = @($reconciled | Where-Object { $_.resourceId -ceq $jobId })[0]
    $null = Resolve-VLiteS8Operation $f2gPlan $reconciledJob $retryAccepted.Transport $retryAccepted.Persist
    Assert ($reconciledJob.result -ceq 'Confirmed' -and $reconciledJob.jobCreate.outcome -ceq 'Failed' -and
        $reconciledJob.jobCreate.operationBody -match '"status":\s*"Failed"' -and $reconciledJob.jobCreate.readbackBody -match '"triggerType":\s*"Schedule"') `
        'Job retry: resumed accepted create did not retain failed operation and GET for cleanup'
    Assert (@($retryAccepted.Arm.Requests | Where-Object { $_.method -ceq 'PUT' -and $_.path -clike "$jobId[?]*" }).Count -eq 1) `
        'Job retry: reconciliation replayed accepted create'
    Remove-VLiteS8Run $f2gPlan $reconciled $retryAccepted.Baseline $retryAccepted.Transport $f2gCleanup $retryAccepted.Persist
    Assert (-not $retryAccepted.Arm.Items.ContainsKey($jobId)) 'Job retry: reconciled failed create was not cleaned up'

    # Condition 1: one plan-owned job per step after the driver job, deleted at the jobs' cleanup
    # rank before any identity, and checked absent by postflight. Decision 41's pre-created request step jobs follow
    # them, one per (step, n) in table order.
    $f2gSteps = @($f2gPlan.resources | Where-Object { $null -ne $_.step })
    $f2gUnrequested = @($f2gPlan.resources | Where-Object { $null -eq $_.requestStep })
    Assert ((@($f2gUnrequested | Select-Object -Last 4 | ForEach-Object { $_.id }) -join "`n") -ceq (@($jobId, $f2gJob.status, $f2gJob.show, $f2gJob.publish8) -join "`n") -and
        (@($f2gPlan.resources | Select-Object -Skip $f2gUnrequested.Count | ForEach-Object { "$($_.requestStep)-$($_.n)" }) -join ',') -ceq
            'd9-0,d9-1,xfer-0,xfer-1,xfer-2,work-0,work-1,work-2,stage-0,stage-1,stage-2,suffix-0,suffix-1,suffix-2' -and
        (@($f2gSteps | ForEach-Object { "$($_.step)|$($_.name)|$($_.role)|$($_.type)|$($_.parentId)" }) -join "`n") -ceq
        (@(foreach ($step in 'status', 'show', 'publish8') { "$step|vha-s8-$runId-drv-$step|drv|Microsoft.App/jobs|$rg" }) -join "`n")) 'The plan does not own one job per driver step, after the driver job'
    Assert ("vha-s8-$runId-drv-publish8".Length -eq 32 -and @($f2gPlan.driverSteps).Count -eq 3 -and
        (@($f2gPlan.driverSteps | ForEach-Object { "$($_.step)|$($_.job)|$(@($_.args) -join ' ')|$(ConvertTo-VLiteS8Canonical $_.values)" }) -join "`n") -ceq (@(
            "status|vha-s8-$runId-drv-status|tenant-deployment status --operation <operation>|{`"operation`":`"operation`"}",
            "show|vha-s8-$runId-drv-show|authority show --target-file /run/vlite/archive-target.json|{}",
            "publish8|vha-s8-$runId-drv-publish8|control-state publish|{}") -join "`n")) 'The plan''s admitted driver steps differ from the catalog'
    Assert (@($f2gSteps | Where-Object { (Get-VLiteS8CleanupRank $_.id) -ne 1 -or (Get-VLiteS8OperationId $_) -cne "create-job-drv-$($_.step)" }).Count -eq 0) 'A step job has another cleanup rank or operation than the driver job''s'
    foreach ($role in 'w0', 'drv') {
        $dependents = @(Get-VLiteS8CleanupDependents $f2gPlan $identityId[$role] 'Microsoft.ManagedIdentity/userAssignedIdentities' | ForEach-Object { $_.id })
        Assert (@($f2gJob.Values | Where-Object { $_ -cnotin $dependents }).Count -eq 0) "Cleanup can delete the $role identity while a step job exists"
    }
    Assert ($f2gPlan.planSha256 -ceq $d2Plan.planSha256) 'The step catalog changed the plan hash (it is harness code, bound by harnessSha)'
    # Condition 6: the run's consumption cores are its apps at their maximum replicas, the driver
    # job and the largest step concurrency (one step job), at each body's cpu. Decision 35(h) leaves
    # one writer, so the apps and the driver hold 2 cores: w0 at 0.5, gw at 2 x 0.5 and drv at 0.5.
    # The production catalog's two steps (ruling 3) add one step job at drv's 0.5; a plan without steps adds none.
    $script:VLiteS8DriverSteps = @()
    $f2gNoSteps = New-VLiteS8Plan $manifest $scratch
    $script:VLiteS8DriverSteps = $f2gCatalog
    Assert ((Get-VLiteS8SortedKeys $f2gPlan.capacity) -ceq 'cores,quota,stepJobs' -and $f2gPlan.capacity.cores -eq 2.5 -and $f2gPlan.capacity.stepJobs -eq 1 -and
        $f2gPlan.capacity.quota -ceq 'ManagedEnvironmentConsumptionCores' -and $d2Plan.capacity.cores -eq 2.5 -and $d2Plan.capacity.stepJobs -eq 1 -and
        $f2gNoSteps.capacity.cores -eq 2 -and $f2gNoSteps.capacity.stepJobs -eq 0 -and @($f2gNoSteps.driverSteps).Count -eq 0) 'The plan''s core demand is not 2 cores of apps and driver plus 0.5 per concurrent step job'
    foreach ($case in @(@('gw', { param($b) $b.properties.template.containers[0].resources.Remove('cpu') }),
        @('drv', { param($b) $b.properties.template.containers[0].resources.cpu = 0 }),
        @('w0', { param($b) $b.properties.template.containers[0].resources.cpu = '0.5' }))) {
        $changed = Copy-Doc $manifest
        Set-Body $changed $case[0] $case[1]
        Refuses { New-VLiteS8Plan $changed $scratch } "bodies\.$($case[0]) sets no positive resources\.cpu, so the run's consumption cores are unknown"
    }

    # Condition 1: a step whose job name can't fit the job grammar refuses the plan in every mode,
    # phase 1's too; nothing is truncated or hashed. A malformed catalog entry refuses the same way.
    $f2gLong = "driver step 'publish89' makes the job name 'vha-s8-$runId-drv-publish89' \(33 characters\), which doesn't fit the Container Apps job grammar \(2-32 characters, starting with a letter and ending alphanumeric\); a name is never truncated or hashed"
    $script:VLiteS8DriverSteps = @(@{ step = 'publish89'; args = @('control-state', 'publish'); values = @{} })
    foreach ($mode in 'ValidateInputs', 'Plan') {
        $refused = Invoke-VLiteS8Qualification $mode (Copy-FreshManifest $manifest) $scratch $local { throw 'offline modes never call Azure' }
        Assert ($refused.status -ceq 'S8_REFUSED' -and ($refused.reasons -join '; ') -match $f2gLong -and -not $refused.Contains('plan') -and
            -not $refused.Contains('commands')) "$mode admitted a step whose job name doesn't fit: $($refused.reasons -join '; ')"
    }
    Refuses { New-VLiteS8Plan $manifest $scratch } $f2gLong
    Refuses { New-VLiteS8ImagePlan $imageInputs } $f2gLong
    Refuses { Get-VLiteS8PlanResources $runId } $f2gLong
    foreach ($case in @(
        @(@{ step = 'Status'; args = @('control-state', 'publish'); values = @{} }, "driver step name 'Status' must be lowercase letters and digits in hyphen-separated words"),
        @(@{ step = 'pub-'; args = @('control-state', 'publish'); values = @{} }, 'must be lowercase letters and digits in hyphen-separated words'),
        @(@{ step = '-pub'; args = @('control-state', 'publish'); values = @{} }, 'must be lowercase letters'),
        @(@{ step = 'p--b'; args = @('control-state', 'publish'); values = @{} }, 'must be lowercase letters'),
        @(@{ step = 'p_b'; args = @('control-state', 'publish'); values = @{} }, 'must be lowercase letters'),
        @(@{ step = ''; args = @('control-state', 'publish'); values = @{} }, 'must be lowercase letters'),
        @(@{ step = 'x'; args = @('control-state', 'publish'); values = @{}; extra = 1 }, 'a driver step is exactly its step name, args and values'),
        @(@{ step = 'x'; args = @('control-state', 'publish') }, 'a driver step is exactly its step name, args and values'),
        @(@{ step = 5; args = @('control-state', 'publish'); values = @{} }, 'a driver step is exactly its step name, args and values'),
        @('x', 'a driver step is exactly its step name, args and values'),
        @(@{ step = 'x'; args = @('gateway-keygen', '--kid', 'k'); values = @{} }, "driver step 'x' must run one of the server's offline verbs \(authority, tenant-deployment, control-state\) with printable arguments"),
        @(@{ step = 'x'; args = @('failover', 'status'); values = @{} }, "must run one of the server's offline verbs"),
        @(@{ step = 'x'; args = @('gateway', '--config', '/run/vlite/gateway.json'); values = @{} }, "must run one of the server's offline verbs"),
        @(@{ step = 'x'; args = @('--serve-mode', 'writer'); values = @{} }, "must run one of the server's offline verbs"),
        @(@{ step = 'x'; args = @('Authority', 'show'); values = @{} }, "must run one of the server's offline verbs"),
        @(@{ step = 'x'; args = @(); values = @{} }, "must run one of the server's offline verbs"),
        @(@{ step = 'x'; args = 'authority'; values = @{} }, "must run one of the server's offline verbs"),
        @(@{ step = 'x'; args = @('authority', 'show', 'a b'); values = @{} }, 'with printable arguments'),
        @(@{ step = 'x'; args = @('authority', ''); values = @{} }, 'with printable arguments'),
        @(@{ step = 'x'; args = @('authority', 5); values = @{} }, 'with printable arguments'),
        @(@{ step = 'x'; args = @('tenant-deployment', 'status', '--operation=<operation>'); values = @{ operation = 'operation' } }, "driver step 'x' puts a run-time value inside an argument; a value is a whole argument"),
        @(@{ step = 'x'; args = @('tenant-deployment', 'status', '<Operation>'); values = @{} }, 'a value is a whole argument'),
        @(@{ step = 'x'; args = @('tenant-deployment', 'status', '<operation>'); values = @{} }, "driver step 'x' must declare exactly the run-time values its arguments use"),
        @(@{ step = 'x'; args = @('tenant-deployment', 'status'); values = @{ operation = 'operation' } }, 'must declare exactly the run-time values'),
        @(@{ step = 'x'; args = @('tenant-deployment', 'status', '<operation>'); values = 'operation' }, 'must declare exactly the run-time values'),
        @(@{ step = 'x'; args = @('tenant-deployment', 'status', '<operation>'); values = @{ operation = 'Operation' } }, "driver step 'x' value operation names no known grammar"),
        @(@{ step = 'x'; args = @('tenant-deployment', 'status', '<widget>'); values = @{ widget = 'widget' } }, 'value widget names no known grammar'),
        # Decision 35(h) ruling 3: only the seed pins its dimensions, because it publishes the empty manifest and so writes
        # no vectors; a vector-writing row takes its dimension from an input.
        @(@{ step = 'x'; args = @('authority', 'seed-publish', '--dimensions', '16'); values = @{} }, "\Adriver step 'x' passes --dimensions other than the seed's: only authority seed-publish pins 8, because it publishes the empty manifest and writes no vectors, and a vector-writing row takes its dimension from an input \(decision 35\(h\) ruling 3\)\z"),
        @(@{ step = 'x'; args = @('tenant-deployment', 'work', '--dimensions', '8'); values = @{} }, 'passes --dimensions other than the seed''s'),
        @(@{ step = 'x'; args = @('authority', 'show', '--dimensions', '8'); values = @{} }, 'passes --dimensions other than the seed''s'),
        @(@{ step = 'x'; args = @('authority', 'seed-publish', '--dimensions', '<operation>'); values = @{ operation = 'operation' } }, 'passes --dimensions other than the seed''s'),
        @(@{ step = 'x'; args = @('authority', 'seed-publish', '--dimensions'); values = @{} }, 'passes --dimensions other than the seed''s'),
        @(@{ step = 'x'; args = @('authority', 'seed-publish', '--dimensions', '8', '--dimensions', '8'); values = @{} }, 'passes --dimensions other than the seed''s'),
        # A step reads only drv's own projected files under /run/vlite, and writes only /data and /admin.
        @(@{ step = 'x'; args = @('authority', 'show', '--target-file', '/run/vlite/gateway.json'); values = @{} }, "\Adriver step 'x' names /run/vlite/gateway\.json: a step reads only drv's projected files \(/run/vlite/archive-policy\.json, /run/vlite/archive-target\.json, /run/vlite/control-target\.json, /run/vlite/evidence-target\.json\) and writes only /admin and /data\z"),
        @(@{ step = 'x'; args = @('authority', 'show', '--target-file', '/run/vlite/trust.json'); values = @{} }, "names /run/vlite/trust\.json: a step reads only drv's projected files"),
        @(@{ step = 'x'; args = @('authority', 'show', '--target-file', '/run/vlite/archive-target.json/'); values = @{} }, "names /run/vlite/archive-target\.json/: a step reads only"),
        @(@{ step = 'x'; args = @('authority', 'seed-publish', '--staging-dir', '/tmp'); values = @{} }, "names /tmp: a step reads only"),
        @(@{ step = 'x'; args = @('authority', 'seed-publish', '--staging-dir', '/data/seed'); values = @{} }, "names /data/seed: a step reads only"),
        @(@{ step = 'x'; args = @('authority', 'seed-publish', '--staging-dir', '/DATA'); values = @{} }, "names /DATA: a step reads only"),
        @(@{ step = 'x'; args = @('authority', 'show', '--target-file=/run/vlite/archive-target.json'); values = @{} }, "names --target-file=/run/vlite/archive-target\.json: a step reads only"),
        @(@{ step = 'x'; args = @('authority', 'show', '--target-file', 'run/vlite/archive-target.json'); values = @{} }, "names run/vlite/archive-target\.json: a step reads only")
    )) {
        $script:VLiteS8DriverSteps = @($case[0])
        Refuses { New-VLiteS8Plan $manifest $scratch } $case[1]
    }
    $script:VLiteS8DriverSteps = @($f2gCatalog[1], $f2gCatalog[1])
    Refuses { New-VLiteS8Plan $manifest $scratch } "driver step 'show' is listed twice"
    $script:VLiteS8DriverSteps = $f2gCatalog

    # Condition 5: run-time values are admitted against their grammar at the step, before any
    # request or ledger write, and a refusal never repeats the value.
    $f2g = New-F2gRun 'f2g-steps'
    $f2gLedgerCount = $f2g.Ledger.Count
    $f2gLineCount = [IO.File]::ReadAllLines($f2g.Path).Count
    foreach ($case in @(
        @('status', $null, "driver step 'status' takes its run-time values as a map"),
        @('status', 'operation', "driver step 'status' takes its run-time values as a map"),
        @('status', @{}, "driver step 'status' takes exactly the run-time values \[operation\]"),
        @('status', @{ operation = $f2gOperation; tenant = 'x' }, "takes exactly the run-time values \[operation\]"),
        @('status', @{ Operation = $f2gOperation }, "takes exactly the run-time values \[operation\]"),
        @('status', @{ operation = $f2gOperation.ToUpperInvariant() }, "driver step 'status' value operation does not match its grammar \(operation\)"),
        @('status', @{ operation = $f2gOperation + '0' }, 'value operation does not match its grammar'),
        @('status', @{ operation = "$f2gOperation`n" }, 'value operation does not match its grammar'),
        @('status', @{ operation = '--target-file=/etc/vlite' }, 'value operation does not match its grammar'),
        @('status', @{ operation = 12345 }, 'value operation does not match its grammar'),
        @('show', @{ operation = $f2gOperation }, "driver step 'show' takes exactly the run-time values \[\]"),
        @('missing', @{}, "driver step 'missing' is not in the plan's catalog")
    )) {
        $before = $f2g.Arm.Requests.Count
        $message = ''
        try { $null = Invoke-VLiteS8DriverStep $f2gPlan $f2g.Ledger $case[0] $case[1] $f2g.Material $f2g.Transport $f2g.Persist } catch { $message = $_.Exception.Message }
        Assert ($message -match $case[2]) "Expected $($case[2]), got '$message'"
        Assert ($f2g.Arm.Requests.Count -eq $before -and $f2g.Ledger.Count -eq $f2gLedgerCount -and [IO.File]::ReadAllLines($f2g.Path).Count -eq $f2gLineCount -and
            -not $f2g.Material.used.Contains($f2gJob.status)) "A refused step ($($case[2])) reached ARM, the ledger or the material"
        if ($case[1] -is [Collections.IDictionary] -and $case[1].Count -eq 1 -and @($case[1].Values)[0] -is [string] -and @($case[1].Values)[0].Length -gt 8) {
            Assert (-not $message.Contains(@($case[1].Values)[0].Trim())) "A refused run-time value was repeated: $message"
        }
    }
    $f2gOther = Invoke-D3Keygen $f2gPlan
    $f2gForeign = [ordered]@{}
    foreach ($key in @($f2gOther.Keys)) { $f2gForeign[$key] = $f2gOther[$key] }
    $f2gForeign.runId = 'aaaaaaaaaaaa'
    foreach ($case in @(@($null, "a driver step needs this run's in-memory keygen material"),
        @($f2gForeign, "a driver step needs this run's in-memory keygen material"),
        @($f2gOther, "was created with another process's keygen material; driver steps never resume in another process"))) {
        Refuses { Invoke-VLiteS8DriverStep $f2gPlan $f2g.Ledger 'show' @{} $case[0] $f2g.Transport $f2g.Persist } $case[1]
    }
    Assert ($f2g.Arm.Requests.Count -eq $f2g.Start -and $f2g.Ledger.Count -eq $f2gLedgerCount -and $f2gOther.used.Count -eq 0) 'A step with another run''s or process''s material reached ARM or the ledger'

    # Conditions 2, 4 and 5 end to end: the job is created from its admitted body, started once with
    # no body, checked after the start and at the end, deleted by exact ID, and only then is the
    # output read. The requests are exactly the step's command list.
    $f2gReads = [Collections.Generic.List[object]]::new()
    $f2gArm = $f2g.Arm
    $f2gReader = { param($Result) $f2gReads.Add(@{ requests = $f2gArm.Requests.Count; present = $f2gArm.Items.ContainsKey($Result.job) }); 'the output' }.GetNewClosure()
    # Safety F6 on the step path: the job's ledger record as the file holds it when its delete's
    # first operation poll goes out.
    $f2gJournaled = [Collections.Generic.List[string]]::new()
    $f2gLedgerFile = $f2g.Path
    $f2gStatusJob = $f2gJob.status
    $f2g.Arm.Hooks.Add(@{ method = 'GET'; path = '*/providers/Microsoft.Test/operations/*'; times = 1; action = { param($Arm)
        $last = @(foreach ($line in [IO.File]::ReadAllLines($f2gLedgerFile)) { $entry = ConvertFrom-VLiteS8Json $line; if ($entry.resourceId -ceq $f2gStatusJob) { $entry } })[-1]
        $f2gJournaled.Add("$($last.cleanupState)|$($last.deleteOperationKind)|$($last.deleteAccepted)|$($last.deleteOperationUrl)") }.GetNewClosure() })
    $f2gResult = Invoke-VLiteS8DriverStep $f2gPlan $f2g.Ledger 'status' @{ operation = $f2gOperation } $f2g.Material $f2g.Transport $f2g.Persist -ReadOutput $f2gReader
    Assert ((Get-VLiteS8SortedKeys $f2gResult) -ceq 'endTime,execution,job,operationId,output,startTime,status,step,values' -and $f2gResult.step -ceq 'status' -and
        $f2gResult.startTime -ceq '2026-12-03T00:00:00Z' -and $f2gResult.endTime -ceq '2026-12-03T00:05:00Z' -and
        $f2gResult.job -ceq $f2gJob.status -and $f2gResult.operationId -ceq 'create-job-drv-status' -and $f2gResult.status -ceq 'Succeeded' -and
        $f2gResult.execution -cmatch "\Avha-s8-$runId-drv-status-[0-9a-f]{7}\z" -and $f2gResult.output -ceq 'the output' -and
        (ConvertTo-VLiteS8Canonical $f2gResult.values) -ceq (ConvertTo-VLiteS8Canonical @{ operation = $f2gOperation })) "The step's result differs: $(ConvertTo-VLiteS8Canonical $f2gResult)"
    $f2gRequests = @($f2g.Arm.Requests | Select-Object -Skip $f2g.Start)
    $f2gCommands = Get-VLiteS8DriverStepCommands $f2gPlan 'status'
    $f2gShape = @('GET absence', 'PUT create', 'GET until-operation-terminal', 'GET until-present', 'GET readback', 'POST start', 'GET until-listed', 'GET execution',
        'GET job-after-start', 'GET until-ended', 'GET job-after-execution', 'GET executions', 'GET readback', 'DELETE delete', 'GET until-operation-terminal',
        'GET until-absent', 'GET absence')
    Assert ((@($f2gCommands | Where-Object { -not $_.retry } | ForEach-Object { "$($_.phase) $($_.step) $($_.method) $($_.purpose)" }) -join ',') -ceq
        (@($f2gShape | ForEach-Object { "step create-job-drv-status $_" }) -join ',')) 'A step''s command list is not its create with its operation polls, one start, the checks, the wait and the delete with its operation polls'
    $f2gPlanned = @($f2gCommands | Where-Object { -not $_.retry } | ForEach-Object { @{ method = $_.method; path = $_.path.Replace('<execution>', $f2gResult.execution); purpose = $_.purpose } })
    Assert (((ConvertTo-E3Lines $f2gRequests) -join "`n") -ceq ((ConvertTo-E3Lines $f2gPlanned) -join "`n")) "The step's ARM requests differ from its command list:`n$((ConvertTo-E3Lines $f2gRequests) -join "`n")"
    Assert-VLiteS8CommandScope $f2gPlan $f2gCommands
    $f2gPut = @($f2gRequests | Where-Object { $_.method -ceq 'PUT' })
    Assert ($f2gPut.Count -eq 1 -and $f2gPut[0].path -ceq "$($f2gJob.status)?api-version=2024-03-01") 'The step did not create its job with one PUT'
    $f2gBody = ConvertFrom-VLiteS8Json $f2gPut[0].body
    $f2gOp = Get-D2Op $f2g $f2gJob.status
    Assert ($f2gBody.name -ceq "vha-s8-$runId-drv-status" -and (@($f2gBody.properties.template.containers[0].args) -join ' ') -ceq "tenant-deployment status --operation $f2gOperation" -and
        $f2gBody.properties.configuration.replicaRetryLimit -eq 0 -and $f2gBody.tags.vliteMeasurementOperation -ceq 'create-job-drv-status' -and
        $f2gBody.tags.vliteMeasurementPlan -ceq $f2gPlan.planSha256 -and $f2gBody.tags.vliteMeasurementBody -ceq $f2gOp.desiredBodySha256 -and
        $f2gBody.tags.vliteMeasurement -ceq $runId -and $f2gBody.tags.vliteMeasurementOwner -ceq 'ha-harness') 'The step job''s PUT is not its name and command line with retry limit 0, the run tags and its markers'
    $f2gUnmarked = Copy-Doc $f2gBody
    foreach ($key in $markerKeys) { $f2gUnmarked.tags.Remove($key) }
    $f2gSent = [ordered]@{}
    foreach ($secret in $f2gUnmarked.properties.configuration.secrets) { $f2gSent[$secret.name] = $secret.value; $secret.Remove('value') }
    Assert ((Get-VLiteS8Sha256 $utf8.GetBytes((ConvertTo-VLiteS8Canonical $f2gUnmarked))) -ceq $f2gOp.desiredBodySha256) 'The step job''s ledger hash is not its redacted PUT body'
    $f2gClient = (Get-D2Op $f2g $identityId.drv).clientId
    $f2gSecrets = Get-VLiteS8SecretValues $f2gPlan 'drv' $f2g.Material $f2gClient
    Assert ((ConvertTo-VLiteS8Canonical $f2gSent) -ceq (ConvertTo-VLiteS8Canonical $f2gSecrets) -and
        (@($f2gSent.Keys) -join ',') -ceq ($script:VLiteS8SecretNames.drv -join ',')) 'The step job does not carry exactly drv''s secrets'
    $f2gAdmitted = Read-VLiteS8RecordJson $scratch $manifest.bodies.drv 'bodies.drv'
    $f2gAdmitted.name = "vha-s8-$runId-drv-status"
    $f2gAdmitted.properties.template.containers[0].args = @('tenant-deployment', 'status', '--operation', $f2gOperation)
    $f2gUnmarked.tags = $f2gAdmitted.tags
    $f2gUnmarked.properties.configuration.Remove('registries')
    Assert ((ConvertTo-VLiteS8Canonical $f2gUnmarked) -ceq (ConvertTo-VLiteS8Canonical $f2gAdmitted)) 'The step job is not drv''s admitted body with only its name and command line changed'
    $f2gPost = @($f2gRequests | Where-Object { $_.method -ceq 'POST' })
    Assert ($f2gPost.Count -eq 1 -and $f2gPost[0].path -ceq "$($f2gJob.status)/start?api-version=2024-03-01" -and [string]::IsNullOrEmpty($f2gPost[0].body)) 'The step did not start its job once, with no body (no template override)'
    $f2gDelete = @(for ($index = 0; $index -lt $f2gRequests.Count; $index++) { if ($f2gRequests[$index].method -ceq 'DELETE') { $index } })
    $f2gLastExecution = @(for ($index = 0; $index -lt $f2gRequests.Count; $index++) { if ($f2gRequests[$index].path -clike '*/executions*') { $index } })[-1]
    Assert ($f2gDelete.Count -eq 1 -and $f2gRequests[$f2gDelete[0]].path -ceq "$($f2gJob.status)?api-version=2024-03-01" -and $f2gDelete[0] -gt $f2gLastExecution -and
        -not $f2g.Arm.Items.ContainsKey($f2gJob.status)) 'The step job was not deleted once, by exact ID, after its last execution read'
    Assert ($f2gReads.Count -eq 1 -and $f2gReads[0].requests -eq $f2g.Arm.Requests.Count -and -not $f2gReads[0].present) 'The output was read other than once, after the job''s delete'
    Assert ($f2g.Material.used.Contains($f2gJob.status)) 'The keygen material does not record the step job it was injected into'
    # The job's DELETE answers 202 with a Location URL, and its acceptance is journaled before any
    # poll (owner review S1), so the Dispatched delete is recorded twice: before the DELETE, then
    # with its receipt, which the final record keeps.
    $f2gHistory = Get-F2gHistory $f2g $f2gJob.status
    Assert (($f2gHistory -join "`n") -ceq (@('Planned|NotStarted||False||False', 'Dispatched|NotStarted||False||False',
        'Dispatched|NotStarted||False||False', 'Dispatched|NotStarted||False||False', 'Confirmed|NotStarted||False||False', 'Confirmed|NotStarted||False||False',
        'Confirmed|NotStarted|Dispatched|False||False', 'Confirmed|NotStarted|Running|True||False', 'Confirmed|NotStarted|Succeeded|True||False',
        'Confirmed|NotStarted|Succeeded|True||False', 'Confirmed|Dispatched|Succeeded|True||False', 'Confirmed|Dispatched|Succeeded|True|Location|True',
        'Absent|Confirmed|Succeeded|True|Location|True') -join "`n")) "The step job's ledger history differs:`n$($f2gHistory -join "`n")"
    # The safety rules on the step path (F2g on the safety result), as on the main path: the create
    # is conditional (F1), the delete is conditional on the last ownership readback's ETag (F2), and
    # the delete's accepted operation is journaled with its kind before its first poll, then polled
    # at that URL to its end before the absence reads (F6). The command list says each.
    $f2gPlannedPut = @($f2gCommands | Where-Object { $_.method -ceq 'PUT' })[0]
    $f2gPlannedDelete = @($f2gCommands | Where-Object { $_.method -ceq 'DELETE' -and -not $_.retry })[0]
    Assert ($f2gPut[0].headers['If-None-Match'] -ceq '*' -and (ConvertTo-VLiteS8Canonical $f2gPlannedPut.headers) -ceq '{"If-None-Match":"*"}') 'The step job''s create is not conditional (If-None-Match), or its command list does not say so'
    Assert (-not [string]::IsNullOrEmpty([string]$f2gOp.etag) -and $f2gRequests[$f2gDelete[0]].headers['If-Match'] -ceq $f2gOp.etag -and
        (ConvertTo-VLiteS8Canonical $f2gPlannedDelete.headers) -ceq '{"If-Match":"<last-ownership-readback-etag-if-returned>"}') 'The step job''s delete is not conditional on its last ownership readback''s ETag, or its command list does not say so'
    $f2gPolls = @(for ($index = 0; $index -lt $f2gRequests.Count; $index++) { if ($f2gRequests[$index].path -clike '*/providers/Microsoft.Test/operations/*') { $index } })
    $f2gPollUrl = "https://management.azure.com$($f2gRequests[$f2gDelete[0] + 1].path)"
    Assert ((@($f2gPolls) -join ',') -ceq (@(1, 2, 3 | ForEach-Object { $f2gDelete[0] + $_ }) -join ',') -and
        @($f2gPolls | Where-Object { "https://management.azure.com$($f2gRequests[$_].path)" -cne $f2gPollUrl }).Count -eq 0 -and
        "$($f2gRequests[$f2gDelete[0] + 4].method) $($f2gRequests[$f2gDelete[0] + 4].path)" -ceq "GET $($f2gJob.status)?api-version=2024-03-01" -and
        $f2gOp.deleteOperationUrl -ceq $f2gPollUrl -and $f2gOp.deleteOperationKind -ceq 'Location' -and $f2gOp.deleteAccepted -eq $true) 'The step job''s delete was not polled at its journaled Location URL to its end (202, 202, 204) before its absence reads'
    Assert ((@($f2gJournaled) -join "`n") -ceq "Dispatched|Location|True|$f2gPollUrl") "The step job's delete operation was not journaled with its kind before its first poll: $(@($f2gJournaled) -join '; ')"
    $f2gRecords = @(foreach ($line in [IO.File]::ReadAllLines($f2g.Path)) { ConvertFrom-VLiteS8Json $line })
    Assert (@($f2gRecords | Where-Object { $_.resourceId -ceq $f2gJob.status -and
        ((ConvertTo-VLiteS8Canonical $_.stepValues) -cne (ConvertTo-VLiteS8Canonical @{ operation = $f2gOperation }) -or
            ($null -ne $_.executionName -and $_.executionName -cne $f2gResult.execution)) }).Count -eq 0 -and
        @($f2gRecords | Where-Object { $_.resourceId -cne $f2gJob.status -and ($null -ne $_.stepValues -or $null -ne $_.executionName -or $null -ne $_.executionStatus) }).Count -eq 0) 'A record carries another step''s values or execution, or a non-step record carries step fields'
    $f2gFile = [IO.File]::ReadAllText($f2g.Path)
    foreach ($value in @($f2gSecrets.Values)) { Assert (-not $f2gFile.Contains($value)) 'A drv secret value reached the ledger file' }
    $f2gReread = Read-VLiteS8Ledger $f2g.Path $f2gPlan
    Assert ((ConvertTo-VLiteS8Canonical @($f2gReread)) -ceq (ConvertTo-VLiteS8Canonical @($f2g.Ledger))) 'The ledger file differs from the step ledger'
    # The ledger never clears, renames or rebinds a step's execution or values.
    $f2gLines = [IO.File]::ReadAllLines($f2g.Path)
    $f2gLast = @($f2gLines | Where-Object { (ConvertFrom-VLiteS8Json $_).resourceId -ceq $f2gJob.status })[-1]
    $f2gDrvLast = @($f2gLines | Where-Object { (ConvertFrom-VLiteS8Json $_).resourceId -ceq $jobId })[-1]
    $f2gIdLast = @($f2gLines | Where-Object { (ConvertFrom-VLiteS8Json $_).resourceId -ceq $identityId.drv })[-1]
    $f2gDispatchedAt = @(for ($index = 0; $index -lt $f2gLines.Count; $index++) {
        $entry = ConvertFrom-VLiteS8Json $f2gLines[$index]
        if ($entry.resourceId -ceq $f2gJob.status -and $entry.executionStatus -ceq 'Dispatched') { $index }
    })[0]
    $f2gUntilDispatched = @($f2gLines[0..$f2gDispatchedAt])
    foreach ($case in @(
        @($f2gUntilDispatched, $f2gLines[$f2gDispatchedAt], { param($r) $r.executionStatus = $null }, "clears the operation's executionStatus"),
        @($f2gLines, $f2gLast, { param($r) $r.executionName = 'vha-s8-other-1' }, "changes the operation's executionName"),
        @($f2gLines, $f2gLast, { param($r) $r.stepValues = @{ operation = ('0' * 32) } }, "changes the operation's stepValues"),
        @($f2gLines, $f2gLast, { param($r) $r.executionStatus = 'Dispatched' }, 'executionStatus must be Dispatched until the execution is named, and its status after'),
        @($f2gLines, $f2gLast, { param($r) $r.executionStatus = 'Finished' }, 'executionStatus unknown'),
        @($f2gLines, $f2gLast, { param($r) $r.executionName = 'bad name' }, 'executionName malformed'),
        @($f2gLines, $f2gLast, { param($r) $r.executionStatus = $null }, 'names an execution without its status'),
        @($f2gLines, $f2gLast, { param($r) $r.stepValues = $null }, 'records an execution without a driver step'),
        @($f2gLines, $f2gLast, { param($r) $r.stepValues = @{ Operation = $f2gOperation } }, 'stepValues malformed'),
        @($f2gLines, $f2gDrvLast, { param($r) $r.stepValues = @{} }, 'records run-time values only for a driver step job'),
        @($f2gLines, $f2gIdLast, { param($r) $r.stepValues = @{} }, 'stepValues belong only to a driver step job')
    )) {
        $tampered = ConvertFrom-VLiteS8Json $case[1]
        & $case[2] $tampered | Out-Null
        $tamperPath = Join-Path $scratch ('f2g-tamper-' + [guid]::NewGuid().ToString('N') + '.jsonl')
        [IO.File]::WriteAllText($tamperPath, ((@($case[0]) + @(ConvertTo-VLiteS8Canonical $tampered)) -join "`n") + "`n", $utf8)
        Refuses { Read-VLiteS8Ledger $tamperPath $f2gPlan } $case[3]
    }
    # A step without run-time values: its planned body hash is the ledger's. A step job runs once.
    $f2gShow = Invoke-VLiteS8DriverStep $f2gPlan $f2g.Ledger 'show' @{} $f2g.Material $f2g.Transport $f2g.Persist
    $f2gShowOp = Get-D2Op $f2g $f2gJob.show
    $f2gShowPut = @((Get-VLiteS8DriverStepCommands $f2gPlan 'show') | Where-Object { $_.method -ceq 'PUT' })[0]
    $f2gStatusPut = @($f2gCommands | Where-Object { $_.method -ceq 'PUT' })[0]
    Assert ($f2gShow.status -ceq 'Succeeded' -and -not $f2gShow.Contains('output') -and $f2gShowOp.result -ceq 'Absent' -and $f2gShowOp.cleanupState -ceq 'Confirmed' -and
        (ConvertTo-VLiteS8Canonical $f2gShowOp.stepValues) -ceq '{}' -and $f2gShowPut.body.sha256 -ceq $f2gShowOp.desiredBodySha256 -and @($f2gShowPut.body.values).Count -eq 0 -and
        $null -eq $f2gStatusPut.body.sha256 -and (@($f2gStatusPut.body.values) -join ',') -ceq 'operation' -and
        (@($f2gShowPut.body.injectedSecrets) -join ',') -ceq ($script:VLiteS8SecretNames.drv -join ',')) 'A second step did not run, or its planned body is not the ledger''s'
    $before = $f2g.Arm.Requests.Count
    Refuses { Invoke-VLiteS8DriverStep $f2gPlan $f2g.Ledger 'status' @{ operation = $f2gOperation } $f2g.Material $f2g.Transport $f2g.Persist } "driver step 'status' already ran: its job runs exactly once"
    Refuses { Invoke-VLiteS8DriverStep $f2gPlan (Read-VLiteS8Ledger $f2g.Path $f2gPlan) 'show' @{} $f2g.Material $f2g.Transport $f2g.Persist } "driver step 'show' already ran: its job runs exactly once"
    Assert ($f2g.Arm.Requests.Count -eq $before) 'A rerun step reached ARM'
    # h-wiring: phase 2 runs the seed, binding, control (N5) and report (batch 73) steps, so a catalog without them has
    # no phase-2 command list (its run refuses the same way at the seed); postflight still checks every planned step job absent.
    Refuses { Get-VLiteS8PhaseTwoCommands $f2gPlan } "(?-i)\Adriver step 'seed' is not in the plan's catalog\z"
    $f2gPostCommands = Get-VLiteS8PostflightCommands $f2gPlan @()
    Assert-VLiteS8CommandScope $f2gPlan $f2gPostCommands
    Assert (@($f2gPostCommands | Where-Object { $_.method -cne 'GET' -and $_.method -cne 'RUN' }).Count -eq 0 -and
        @($f2gPostCommands | Where-Object { $_.phase -ceq 'postflight' -and $_.path -ceq "$($f2gJob.publish8)?api-version=2024-03-01" }).Count -eq 1) 'Postflight does not check a planned step job absent, or writes'

    # A Failed execution is a result, not a stop (refusal rows expect one); a 200 start names it.
    $f2gFail = New-F2gRun 'f2g-failed'
    $f2gFail.Arm.ExecutionOutcome = 'Failed'
    $f2gFail.Arm.StartStatus = 200
    $f2gFailed = Invoke-VLiteS8DriverStep $f2gPlan $f2gFail.Ledger 'show' @{} $f2gFail.Material $f2gFail.Transport $f2gFail.Persist -ReadOutput { param($Result) "read $($Result.status)" }
    Assert ($f2gFailed.status -ceq 'Failed' -and $f2gFailed.output -ceq 'read Failed' -and -not $f2gFail.Arm.Items.ContainsKey($f2gJob.show) -and
        (Get-D2Op $f2gFail $f2gJob.show).executionStatus -ceq 'Failed' -and (Get-D2Op $f2gFail $f2gJob.show).result -ceq 'Absent') 'A Failed execution was not a result whose job is deleted'

    # Condition 2: only a confirmed step job with a flushed Dispatched start and no execution yet is
    # started, and only a step job's executions are read; the gate refuses before the transport.
    $f2gRecorded = [Collections.Generic.List[object]]::new()
    $f2gRecorder = { param($Request) $f2gRecorded.Add($Request); throw 'the request reached the transport' }.GetNewClosure()
    function New-F2gIntent([hashtable]$Change) {
        $intent = Copy-Doc (Get-D2Op $f2g $f2gJob.status)
        $intent.result = 'Confirmed'; $intent.cleanupState = 'NotStarted'; $intent.executionStatus = 'Dispatched'; $intent.executionName = $null
        foreach ($key in @($Change.Keys)) { $intent[$key] = $Change[$key] }
        return $intent
    }
    $f2gStartGate = 'a start needs its confirmed step job with a flushed Dispatched start and no execution yet'
    $f2gOnlyJobs = 'only a driver step job, a request step''s job or drv''s own job for its capacity probe is started or read by execution'
    # Section 8 (F2d ruling 3): drv's own job is started by execution only for its capacity probe, before any app exists.
    $f2gProbeIntent = New-F2gIntent @{ resourceId = $jobId }
    $f2gProbeLedger = [Collections.Generic.List[object]]::new()
    $f2gProbeLedger.Add(@{ resourceId = $appId.w0; resourceType = 'Microsoft.App/containerApps' })
    $f2gProbeLedger.Add($f2gProbeIntent)
    foreach ($case in @(
        @(@{ action = 'StartJob'; id = $f2gJob.status }, $null, (New-F2gIntent @{}), 'a job execution request needs the plan'),
        @(@{ action = 'StartJob'; id = $jobId }, $f2gPlan, (New-F2gIntent @{ resourceId = $jobId }), $f2gStartGate),
        @(@{ action = 'StartJob'; id = $jobId; ledger = $f2gProbeLedger }, $f2gPlan, $f2gProbeIntent, 'drv''s own job starts its capacity probe only before any writer or gateway exists \(section 8, F2d ruling 3\)'),
        @(@{ action = 'GetExecution'; id = $jobId; name = 'bad name' }, $f2gPlan, $null, 'an execution request names one execution'),
        @(@{ action = 'StartJob'; id = $appId.w0 }, $f2gPlan, (New-F2gIntent @{}), $f2gOnlyJobs),
        @(@{ action = 'ListExecutions'; id = $appId.gw }, $f2gPlan, $null, $f2gOnlyJobs),
        @(@{ action = 'GetExecution'; id = $f2gJob.status; name = 'bad name' }, $f2gPlan, $null, 'an execution request names one execution'),
        @(@{ action = 'WaitExecution'; id = $f2gJob.status; deadlineSeconds = 60 }, $f2gPlan, $null, 'an execution request names one execution'),
        @(@{ action = 'StartJob'; id = "$provider/Microsoft.App/jobs/vha-s8-ffffffffffff-drv-status" }, $f2gPlan, $null, 'not exact plan-owned'),
        @(@{ action = 'StartJob'; id = $f2gJob.status }, $f2gPlan, $null, $f2gStartGate),
        @(@{ action = 'StartJob'; id = $f2gJob.status }, $f2gPlan, (New-F2gIntent @{ executionStatus = $null }), $f2gStartGate),
        @(@{ action = 'StartJob'; id = $f2gJob.status }, $f2gPlan, (New-F2gIntent @{ executionStatus = 'Running'; executionName = 'vha-s8-x-1' }), $f2gStartGate),
        @(@{ action = 'StartJob'; id = $f2gJob.status }, $f2gPlan, (New-F2gIntent @{ executionName = 'vha-s8-x-1' }), $f2gStartGate),
        @(@{ action = 'StartJob'; id = $f2gJob.status }, $f2gPlan, (New-F2gIntent @{ result = 'Unknown' }), $f2gStartGate),
        @(@{ action = 'StartJob'; id = $f2gJob.status }, $f2gPlan, (New-F2gIntent @{ cleanupState = 'Dispatched' }), $f2gStartGate),
        @(@{ action = 'StartJob'; id = $f2gJob.show }, $f2gPlan, (New-F2gIntent @{}), $f2gStartGate),
        @(@{ action = 'EnvironmentUsages'; environmentId = $originals[2].id }, $null, $null, 'usages are read only for the reused qual environment'),
        @(@{ action = 'StopJob'; id = $f2gJob.status }, $f2gPlan, $null, 'unsupported/broad transport operation')
    )) {
        Refuses { Invoke-VLiteS8Transport Transport $f2gRecorder $case[0] $case[1] $case[2] } $case[3]
    }
    Assert ($f2gRecorded.Count -eq 0) 'A refused execution request reached the transport'
    # A Dispatched start that fails to flush never reaches the POST; the job waits for cleanup.
    $f2gFlush = New-F2gRun 'f2g-flush'
    $f2gFlushPersist = $f2gFlush.Persist
    $f2gFailing = { param($Entry) if ($Entry.executionStatus -ceq 'Dispatched') { throw 'the ledger volume is full' }; & $f2gFlushPersist $Entry }.GetNewClosure()
    Refuses { Invoke-VLiteS8DriverStep $f2gPlan $f2gFlush.Ledger 'show' @{} $f2gFlush.Material $f2gFlush.Transport $f2gFailing } 'the ledger volume is full'
    Assert (@($f2gFlush.Arm.Requests | Where-Object { $_.method -ceq 'POST' }).Count -eq 0 -and (Get-D2Op $f2gFlush $f2gJob.show).result -ceq 'Confirmed' -and
        $null -eq (Get-D2Op $f2gFlush $f2gJob.show).executionStatus -and $f2gFlush.Arm.Items.ContainsKey($f2gJob.show)) 'The job started without its flushed Dispatched start'

    # Condition 3: an unknown create resolves only by an exact-name readback against the admitted
    # body. Ours continues (once, unreplayed); a mismatch is foreign: the run stops, the job stays,
    # its operation stays Unknown, and cleanup refuses rather than delete it.
    $f2gLost = ConvertTo-Json -Compress -InputObject @{ error = @{ code = 'InternalServerError'; message = 'the response was lost' } }
    $f2gShowPath = "$($f2gJob.show)[?]*"
    $f2gOurs = New-F2gRun 'f2g-unknown-ours'
    $f2gOurs.Arm.Faults.Add(@{ method = 'PUT'; path = $f2gShowPath; status = 500; body = $f2gLost; times = 1; apply = $true })
    $f2gOursResult = Invoke-VLiteS8DriverStep $f2gPlan $f2gOurs.Ledger 'show' @{} $f2gOurs.Material $f2gOurs.Transport $f2gOurs.Persist
    Assert ($f2gOursResult.status -ceq 'Succeeded' -and -not $f2gOurs.Arm.Items.ContainsKey($f2gJob.show) -and
        ((Get-F2gHistory $f2gOurs $f2gJob.show)[0..3] -join ',') -ceq 'Planned|NotStarted||False||False,Dispatched|NotStarted||False||False,Unknown|NotStarted||False||False,Confirmed|NotStarted||False||False' -and
        @($f2gOurs.Arm.Requests | Where-Object { $_.method -ceq 'PUT' -and $_.path -clike $f2gShowPath }).Count -eq 1 -and
        @($f2gOurs.Arm.Requests | Where-Object { $_.method -ceq 'POST' }).Count -eq 1) 'An unknown create that reads back as the admitted body did not run once, unreplayed'
    $f2gShowId = $f2gJob.show
    foreach ($case in @(
        @('content', $true, { param($Arm) $Arm.Items[$f2gShowId].doc.properties.template.containers[0].args = @('authority', 'show', '--target-file', '/run/vlite/other.json') }.GetNewClosure(),
            "\Adriver step job vha-s8-$runId-drv-show is foreign: its readback after its create differs from the admitted body at template\.containers\[0\]\.args; the run stops, and the job is not deleted\z"),
        @('markers', $true, { param($Arm) $Arm.Items[$f2gShowId].doc.tags.vliteMeasurementOperation = 'create-job-drv-other' }.GetNewClosure(),
            "\Adriver step job vha-s8-$runId-drv-show is foreign: foreign/conflicting readback identity or body; the run stops, and the job is not deleted\z"),
        @('normal path', $null, { param($Arm) $Arm.Items[$f2gShowId].doc.properties.template.volumes[0].secrets = @() }.GetNewClosure(),
            '\Aits readback after its create differs from the admitted body at template\.volumes\[0\]\.secrets\z')
    )) {
        $run = New-F2gRun "f2g-foreign-$($case[0].Replace(' ', '-'))"
        if ($null -ne $case[1]) { $run.Arm.Faults.Add(@{ method = 'PUT'; path = $f2gShowPath; status = 500; body = $f2gLost; times = 1; apply = $case[1] }) }
        $run.Arm.Hooks.Add(@{ method = 'PUT'; path = $f2gShowPath; times = 1; after = $true; action = $case[2] })
        $message = ''
        try { $null = Invoke-VLiteS8DriverStep $f2gPlan $run.Ledger 'show' @{} $run.Material $run.Transport $run.Persist } catch { $message = $_.Exception.Message }
        Assert ($message -cmatch $case[3]) "A foreign step job ($($case[0])) was not refused as foreign: $message"
        $op = Get-D2Op $run $f2gJob.show
        if ($case[0] -ceq 'normal path') {
            Assert ((Get-F2gWrites $run).Count -eq 0 -and $op.result -ceq 'Confirmed' -and -not $op.jobCreate.matched -and
                $null -eq $op.executionStatus) 'A known successful but mismatched step job was started or lost ownership'
            Remove-VLiteS8Run $f2gPlan $run.Ledger $run.Baseline $run.Transport $f2gCleanup $run.Persist
            Assert (-not $run.Arm.Items.ContainsKey($f2gJob.show)) 'Cleanup did not delete the known mismatched step job'
            continue
        }
        Assert ((Get-F2gWrites $run).Count -eq 0 -and $run.Arm.Items.ContainsKey($f2gJob.show) -and $op.result -ceq 'Unknown' -and $op.cleanupState -ceq 'NotStarted' -and
            $null -eq $op.executionStatus) "The foreign step job ($($case[0])) was started or deleted, or its operation settled"
        Refuses { Remove-VLiteS8Run $f2gPlan $run.Ledger $run.Baseline $run.Transport $f2gCleanup $run.Persist } 'pending/Unknown/unresolved or foreign ledger; refusing cleanup'
        Assert ($run.Arm.Items.ContainsKey($f2gJob.show) -and (Get-F2gWrites $run).Count -eq 0) "Cleanup deleted the foreign step job ($($case[0]))"
    }
    $f2gAbsent = New-F2gRun 'f2g-unknown-absent'
    $f2gAbsent.Arm.Faults.Add(@{ method = 'PUT'; path = $f2gShowPath; status = 500; body = $f2gLost; times = 1 })
    Refuses { Invoke-VLiteS8DriverStep $f2gPlan $f2gAbsent.Ledger 'show' @{} $f2gAbsent.Material $f2gAbsent.Transport $f2gAbsent.Persist } "\Adriver step job vha-s8-$runId-drv-show is Unknown after its exact readback; no retry, and the run stops\z"
    Assert ((Get-F2gWrites $f2gAbsent).Count -eq 0 -and (Get-D2Op $f2gAbsent $f2gJob.show).result -ceq 'Unknown' -and
        @($f2gAbsent.Arm.Requests | Where-Object { $_.method -ceq 'PUT' -and $_.path -clike $f2gShowPath }).Count -eq 1) 'An unknown create that reads back absent was retried or started'
    # Ours, but provisioned Failed: the unknown create's own checks never ran, so the job must show
    # Succeeded before its start. Otherwise the run stops, and the job waits for cleanup.
    $f2gProvisionFailed = New-F2gRun 'f2g-unknown-provision-failed'
    $f2gProvisionFailed.Arm.Outcome = 'Failed'
    $f2gProvisionFailed.Arm.Faults.Add(@{ method = 'PUT'; path = $f2gShowPath; status = 500; body = $f2gLost; times = 1; apply = $true })
    Refuses { Invoke-VLiteS8DriverStep $f2gPlan $f2gProvisionFailed.Ledger 'show' @{} $f2gProvisionFailed.Material $f2gProvisionFailed.Transport $f2gProvisionFailed.Persist } `
        "\Adriver step job vha-s8-$runId-drv-show is Failed before its start; the run stops before its output is read, and the job is left for cleanup\z"
    $f2gProvisionOp = Get-D2Op $f2gProvisionFailed $f2gJob.show
    Assert ((Get-F2gWrites $f2gProvisionFailed).Count -eq 0 -and $f2gProvisionFailed.Arm.Items.ContainsKey($f2gJob.show) -and $f2gProvisionOp.result -ceq 'Confirmed' -and
        $f2gProvisionOp.cleanupState -ceq 'NotStarted' -and $null -eq $f2gProvisionOp.executionStatus) 'An unknown create that provisioned Failed was started or deleted, or left unconfirmed'

    # Condition 4: after the start, the execution must run the admitted container and the job must
    # still mount what was admitted; at the end, both again. Drift stops the run before the output
    # is read, and the job is left for the backstop cleanup, which removes it.
    $f2gStatusId = $f2gJob.status
    $f2gStatusStart = "$($f2gJob.status)/start[?]*"
    $f2gStatusExecution = "$($f2gJob.status)/executions/*"
    $f2gStop = 'the run stops before its output is read, and the job is left for cleanup'
    $f2gAddExecution = { param($Arm, [string]$Name, [string]$Status) $item = $Arm.Items[$f2gStatusId]; $first = $item.executions[0]
        $item.executions.Add(@{ name = $Name; id = $first.id.Replace($first.name, $Name); reads = 0; status = $Status; startTime = $first.startTime
            endTime = $null; template = $first.template }) }.GetNewClosure()
    foreach ($case in @(
        @('template', 'POST', $f2gStatusStart, 0, { param($Arm) $Arm.Items[$f2gStatusId].executions[0].template.containers[0].args = @('authority', 'show') }.GetNewClosure(),
            "\Adriver step job vha-s8-$runId-drv-status's execution after its start differs from the admitted container at containers\[0\]\.args; $f2gStop\z", 'Running'),
        @('image', 'POST', $f2gStatusStart, 0, { param($Arm) $Arm.Items[$f2gStatusId].executions[0].template.containers[0].image = 'ghcr.io/example/other@sha256:0' }.GetNewClosure(),
            "'s execution after its start differs from the admitted container at containers\[0\]\.image; $f2gStop\z", 'Running'),
        @('mount after the start', 'POST', $f2gStatusStart, 0, { param($Arm) $Arm.Items[$f2gStatusId].doc.properties.template.containers[0].volumeMounts[0].mountPath = '/run/elsewhere' }.GetNewClosure(),
            "\Adriver step job vha-s8-$runId-drv-status: its readback after its start differs from the admitted body at template\.containers\[0\]\.volumeMounts\[0\]\.mountPath; $f2gStop\z", 'Running'),
        @('mount during the execution', 'GET', $f2gStatusExecution, 1, { param($Arm) $Arm.Items[$f2gStatusId].doc.properties.template.containers[0].volumeMounts[0].mountPath = '/run/elsewhere' }.GetNewClosure(),
            "its readback after its execution differs from the admitted body at template\.containers\[0\]\.volumeMounts\[0\]\.mountPath; $f2gStop\z", 'Running'),
        @('template at the end', 'GET', $f2gStatusExecution, 1, { param($Arm) $Arm.Items[$f2gStatusId].executions[0].template.containers[0].env = @(@{ name = 'RUST_LOG'; value = 'trace' }) }.GetNewClosure(),
            "'s execution at its end differs from the admitted container at containers\[0\]\.env; $f2gStop\z", 'Running'),
        @('a second execution at the start', 'POST', $f2gStatusStart, 0, { param($Arm) & $f2gAddExecution $Arm 'vha-s8-foreign-1' 'Running' }.GetNewClosure(),
            "\Adriver step job vha-s8-$runId-drv-status shows 2 executions after its one start; the run stops\z", 'Dispatched'),
        @('a second execution during the run', 'GET', $f2gStatusExecution, 1, { param($Arm) & $f2gAddExecution $Arm 'vha-s8-foreign-2' 'Succeeded' }.GetNewClosure(),
            "\Adriver step job vha-s8-$runId-drv-status shows another execution beside vha-s8-$runId-drv-status-[0-9a-f]{7}; the run stops\z", 'Running')
    )) {
        $run = New-F2gRun "f2g-drift-$($case[0].Replace(' ', '-'))"
        $run.Arm.Hooks.Add(@{ method = $case[1]; path = $case[2]; skip = $case[3]; times = 1; after = $true; action = $case[4] })
        $reads = [Collections.Generic.List[object]]::new()
        $reader = { param($Result) $reads.Add($Result) }.GetNewClosure()
        $message = ''
        try { $null = Invoke-VLiteS8DriverStep $f2gPlan $run.Ledger 'status' @{ operation = $f2gOperation } $run.Material $run.Transport $run.Persist -ReadOutput $reader }
        catch { $message = $_.Exception.Message }
        Assert ($message -cmatch $case[5]) "Drift ($($case[0])) did not stop the run: $message"
        $op = Get-D2Op $run $f2gJob.status
        Assert ($reads.Count -eq 0 -and @(Get-F2gWrites $run | Where-Object { $_.method -ceq 'DELETE' }).Count -eq 0 -and
            @(Get-F2gWrites $run | Where-Object { $_.method -ceq 'POST' }).Count -eq 1 -and $run.Arm.Items.ContainsKey($f2gJob.status) -and
            $op.result -ceq 'Confirmed' -and $op.cleanupState -ceq 'NotStarted' -and $op.executionStatus -ceq $case[6]) "Drift ($($case[0])) read the output, deleted or restarted the job"
        if ($case[0] -ceq 'template') {
            Refuses { Invoke-VLiteS8DriverStep $f2gPlan $run.Ledger 'show' @{} $run.Material $run.Transport $run.Persist } "\Adriver step job vha-s8-$runId-drv-status is Confirmed/NotStarted: the run stopped at that step\z"
            Remove-VLiteS8Run $f2gPlan $run.Ledger $run.Baseline $run.Transport $f2gCleanup $run.Persist
            Assert (-not $run.Arm.Items.ContainsKey($f2gJob.status) -and @($run.Ledger | Where-Object { $_.result -cne 'Absent' -or $_.cleanupState -cne 'Confirmed' }).Count -eq 0 -and
                (ConvertTo-VLiteS8Canonical (Test-VLiteS8Postflight $f2gPlan $run.Baseline $run.Ledger $run.Transport)) -ceq
                '{"managedGroups":1,"resources":7,"roleAssignments":0,"tagged":0}') 'The backstop cleanup did not remove the step job left by drift, to 7/0/1/0'
        }
    }
    # An execution that never ends stops the run at its deadline (drv's replicaTimeout plus 300 s).
    $f2gHang = New-F2gRun 'f2g-hang' -PollSeconds 300 -Deadline 900
    $f2gHang.Arm.ExecutionPolls = 100000
    Refuses { Invoke-VLiteS8DriverStep $f2gPlan $f2gHang.Ledger 'show' @{} $f2gHang.Material $f2gHang.Transport $f2gHang.Persist } 'the execution did not end before the deadline'
    Assert (@($f2gHang.Arm.Requests | Select-Object -Skip $f2gHang.Start | Where-Object { $_.path -clike "$($f2gJob.show)/executions/*" }).Count -eq 9 -and
        @(Get-F2gWrites $f2gHang | Where-Object { $_.method -ceq 'DELETE' }).Count -eq 0 -and $f2gHang.Arm.Items.ContainsKey($f2gJob.show)) 'The wait did not poll an unending execution to its 2100-second deadline, or deleted its job'

    # The safety rules on the step path, end to end (F2g on the safety result).
    # F1: a same-ID job that appears between the absence read and the PUT is never adopted, started
    # or deleted. ARM refuses the conditional create (412), or, as Container Apps does, ignores
    # If-None-Match and updates the job, so its systemData shows an update, not a create.
    foreach ($enforce in $true, $false) {
        $run = New-F2gRun "f2g-f1-$enforce"
        $run.Arm.EnforceCreate['Microsoft.App/jobs'] = $enforce
        $run.Arm.Hooks.Add(@{ method = 'PUT'; path = $f2gShowPath; times = 1; action = { param($Arm)
            Add-VLiteS8FakeArmItem $Arm $f2gShowId 'Microsoft.App/jobs' @{ name = "vha-s8-$runId-drv-show"; location = 'westus2'; tags = @{ owner = 'foreign' }
                properties = @{} } }.GetNewClosure() })
        $message = ''
        try { $null = Invoke-VLiteS8DriverStep $f2gPlan $run.Ledger 'show' @{} $run.Material $run.Transport $run.Persist } catch { $message = $_.Exception.Message }
        $op = Get-D2Op $run $f2gJob.show
        Assert ($message -cmatch "\Adriver step job vha-s8-$runId-drv-show is foreign: foreign/conflicting operation is never adopted or deleted; the run stops, and the job is not deleted\z" -and
            $op.result -ceq 'Unknown' -and $op.ownershipProof -ceq 'foreign' -and $op.cleanupState -ceq 'NotStarted' -and $null -eq $op.executionStatus) "A same-ID job before the step's create (If-None-Match enforced: $enforce) was not refused as foreign: $message"
        Assert ((Get-F2gWrites $run).Count -eq 0 -and $run.Arm.Items.ContainsKey($f2gJob.show) -and
            ($enforce -eq ($run.Arm.Items[$f2gJob.show].doc.tags.owner -ceq 'foreign'))) "The same-ID job (If-None-Match enforced: $enforce) was started or deleted, or kept or overwritten against its precondition"
        Refuses { Remove-VLiteS8Run $f2gPlan $run.Ledger $run.Baseline $run.Transport $f2gCleanup $run.Persist } 'pending/Unknown/unresolved or foreign ledger; refusing cleanup'
        Assert ($run.Arm.Items.ContainsKey($f2gJob.show) -and (Get-F2gWrites $run).Count -eq 0) "Cleanup deleted the same-ID job (If-None-Match enforced: $enforce)"
    }
    # F2: a job that replaces the step job between its last readback and its DELETE (here with a new
    # ETag) gets 412 from the conditional delete. The record turns foreign, the replacement stays,
    # and the backstop cleanup refuses rather than delete it. A replacement that keeps the markers
    # and the body but is a new incarnation (systemData.createdAt) is refused before any DELETE.
    $f2gStatusPath = "$($f2gJob.status)[?]*"
    $run = New-F2gRun 'f2g-f2-412'
    $run.Arm.Hooks.Add(@{ method = 'DELETE'; path = $f2gStatusPath; times = 1; action = { param($Arm)
        Add-VLiteS8FakeArmItem $Arm $f2gStatusId 'Microsoft.App/jobs' @{ name = "vha-s8-$runId-drv-status"; location = 'westus2'; tags = @{ owner = 'foreign' }
            properties = @{} } }.GetNewClosure() })
    $reads = [Collections.Generic.List[object]]::new()
    $reader = { param($Result) $reads.Add($Result) }.GetNewClosure()
    $message = ''
    try { $null = Invoke-VLiteS8DriverStep $f2gPlan $run.Ledger 'status' @{ operation = $f2gOperation } $run.Material $run.Transport $run.Persist -ReadOutput $reader }
    catch { $message = $_.Exception.Message }
    $op = Get-D2Op $run $f2gJob.status
    Assert ($message -match 'HTTP 412' -and $reads.Count -eq 0 -and $op.result -ceq 'Confirmed' -and $op.cleanupState -ceq 'Unknown' -and $op.ownershipProof -ceq 'foreign' -and
        $op.executionStatus -ceq 'Succeeded' -and @(Get-F2gWrites $run | Where-Object { $_.method -ceq 'DELETE' }).Count -eq 1 -and
        $run.Arm.Items[$f2gJob.status].doc.tags.owner -ceq 'foreign') "A replacement before the step job's DELETE was not kept and marked foreign by the conditional delete: $message"
    Refuses { Remove-VLiteS8Run $f2gPlan $run.Ledger $run.Baseline $run.Transport $f2gCleanup $run.Persist } 'pending/Unknown/unresolved or foreign ledger; refusing cleanup'
    Assert ($run.Arm.Items.ContainsKey($f2gJob.status) -and @(Get-F2gWrites $run | Where-Object { $_.method -ceq 'DELETE' }).Count -eq 1) 'Cleanup deleted the replacement of the step job'
    $run = New-F2gRun 'f2g-f2-incarnation'
    $run.Arm.Hooks.Add(@{ method = 'GET'; path = "$($f2gJob.status)/executions[?]*"; skip = 1; times = 1; after = $true; action = { param($Arm)
        Add-VLiteS8FakeArmItem $Arm $f2gStatusId 'Microsoft.App/jobs' (Copy-VLiteS8FakeArmValue $Arm.Items[$f2gStatusId].doc) }.GetNewClosure() })
    $reads = [Collections.Generic.List[object]]::new()
    $reader = { param($Result) $reads.Add($Result) }.GetNewClosure()
    $message = ''
    try { $null = Invoke-VLiteS8DriverStep $f2gPlan $run.Ledger 'status' @{ operation = $f2gOperation } $run.Material $run.Transport $run.Persist -ReadOutput $reader }
    catch { $message = $_.Exception.Message }
    $op = Get-D2Op $run $f2gJob.status
    Assert ($message -ceq 'foreign replacement: systemData.createdAt changed' -and $reads.Count -eq 0 -and $op.result -ceq 'Confirmed' -and $op.cleanupState -ceq 'NotStarted' -and
        @(Get-F2gWrites $run | Where-Object { $_.method -ceq 'DELETE' }).Count -eq 0 -and $run.Arm.Items.ContainsKey($f2gJob.status)) "A new incarnation of the step job was not refused before its DELETE: $message"
    Refuses { Remove-VLiteS8Run $f2gPlan $run.Ledger $run.Baseline $run.Transport $f2gCleanup $run.Persist } 'foreign replacement: systemData.createdAt changed'
    Assert ($run.Arm.Items.ContainsKey($f2gJob.status) -and @(Get-F2gWrites $run | Where-Object { $_.method -ceq 'DELETE' -and $_.path -clike $f2gStatusPath }).Count -eq 0) 'Cleanup deleted a new incarnation of the step job'
    # F4: a delete a crash interrupted is reconciled by the next process's cleanup (a new transport,
    # the ledger file re-read, a new writer). Accepted and journaled before the crash, the journaled
    # operation decides, with no second DELETE. Flushed Dispatched but never sent, the job reads
    # back as ours and gets its one conditional DELETE then. Either way the run ends at 7/0/1/0.
    function New-F2gCrash($Run, [string]$Id, [bool]$Accepted) {
        # A process that dies right after it writes the step job's Dispatched delete record: the one
        # flushed before the DELETE (Accepted false) or the one journaling its acceptance (true).
        $writer = $Run.Persist
        $state = @{ dead = $false }
        return { param($Entry)
            if ($state.dead) { throw 'the process is gone' }
            & $writer $Entry
            if ($Entry.resourceId -ceq $Id -and $Entry.cleanupState -ceq 'Dispatched' -and $Entry.deleteAccepted -eq $Accepted) { $state.dead = $true; throw 'the process died' }
        }.GetNewClosure()
    }
    foreach ($accepted in $true, $false) {
        $run = New-F2gRun "f2g-f4-$accepted"
        $reads = [Collections.Generic.List[object]]::new()
        $reader = { param($Result) $reads.Add($Result) }.GetNewClosure()
        $message = ''
        try { $null = Invoke-VLiteS8DriverStep $f2gPlan $run.Ledger 'status' @{ operation = $f2gOperation } $run.Material $run.Transport (New-F2gCrash $run $f2gJob.status $accepted) -ReadOutput $reader }
        catch { $message = $_.Exception.Message }
        $deletes = @(Get-F2gWrites $run | Where-Object { $_.method -ceq 'DELETE' -and $_.path -clike $f2gStatusPath })
        $file = Read-VLiteS8Ledger $run.Path $f2gPlan
        $saved = @($file | Where-Object { $_.resourceId -ceq $f2gJob.status })[0]
        Assert ($message -cmatch '\Athe process (died|is gone)\z' -and $reads.Count -eq 0 -and $run.Arm.Items.ContainsKey($f2gJob.status) -and $deletes.Count -eq [int]$accepted -and
            "$($saved.result)|$($saved.cleanupState)|$($saved.deleteAccepted)|$($saved.deleteOperationKind)" -ceq $(if ($accepted) { 'Confirmed|Dispatched|True|Location' } else { 'Confirmed|Dispatched|False|' })) "A crash in the step job's delete (accepted: $accepted) did not leave it as its ledger file records it: $message"
        $transport = New-VLiteS8ArmTransport -Send $run.Arm.Send -OwnedIds $f2gOwned -RunTokens @($runId) -Sleep { param($Seconds) } -PollSeconds 1 -DeadlineSeconds 10
        Remove-VLiteS8Run $f2gPlan $file $run.Baseline $transport $f2gCleanup (New-VLiteS8LedgerWriter $run.Path)
        $deletes = @(Get-F2gWrites $run | Where-Object { $_.method -ceq 'DELETE' -and $_.path -clike $f2gStatusPath })
        Assert ($deletes.Count -eq 1 -and -not $run.Arm.Items.ContainsKey($f2gJob.status) -and $saved.result -ceq 'Absent' -and $saved.cleanupState -ceq 'Confirmed' -and
            $saved.deleteAccepted -eq $true -and $saved.deleteOperationKind -ceq 'Location' -and
            (ConvertTo-VLiteS8Canonical (Test-VLiteS8Postflight $f2gPlan $run.Baseline $file $transport)) -ceq '{"managedGroups":1,"resources":7,"roleAssignments":0,"tagged":0}') "The next cleanup did not reconcile the crashed step job delete (accepted: $accepted) with one DELETE in all, to 7/0/1/0"
    }

    # Condition 6: before phase 2's first write, the reused environment's consumption-core quota
    # must have room for the run and its largest step concurrency; equality is room.
    function New-F2gCapacity([scriptblock]$Change = { param($Usages) }) {
        $arm = New-VLiteS8FakeArm
        & $Change $arm.Usages | Out-Null
        @{ Arm = $arm; Transport = (New-VLiteS8ArmTransport -Send $arm.Send -OwnedIds $f2gOwned -RunTokens @($runId) -Sleep { param($Seconds) } -PollSeconds 1 -DeadlineSeconds 10) }
    }
    $f2gCap = New-F2gCapacity
    $f2gEvidence = Test-VLiteS8EnvironmentCapacity $f2gPlan $f2gCap.Transport
    Assert ((Get-VLiteS8SortedKeys $f2gEvidence) -ceq 'currentValue,demand,limit,quota' -and $f2gEvidence.quota -ceq 'ManagedEnvironmentConsumptionCores' -and
        $f2gEvidence.currentValue -eq 0.5 -and $f2gEvidence.limit -eq 10 -and $f2gEvidence.demand -eq 2.5) 'The capacity evidence is not the quota, its use, its limit and the run''s demand'
    Assert ((@($f2gCap.Arm.Requests | ForEach-Object { "$($_.method) $($_.path)" }) -join "`n") -ceq "GET $environmentId/usages?api-version=2024-03-01") 'The capacity check read other than the reused environment''s usages, once'
    $f2gCap = New-F2gCapacity { param($Usages) $Usages[0].limit = 3.0 }
    Assert ((Test-VLiteS8EnvironmentCapacity $f2gPlan $f2gCap.Transport).demand -eq 2.5) 'A quota with exactly the run''s cores free was refused'
    foreach ($case in @(
        @({ param($Usages) $Usages[0].limit = 2.75 }, "\Athe environment has 2\.25 of its ManagedEnvironmentConsumptionCores free, and the run needs 2\.5 \(its apps at their maximum replicas, the driver job and 1 step job\); phase 2 does not start\z"),
        @({ param($Usages) $Usages[0].currentValue = 9.5 }, 'has 0\.5 of its ManagedEnvironmentConsumptionCores free, and the run needs 2\.5'),
        @({ param($Usages) $Usages.Clear() }, "\Athe environment reports 0 ManagedEnvironmentConsumptionCores usages, so its capacity is unknown; phase 2 does not start\z"),
        @({ param($Usages) $Usages.Add(@{ name = @{ value = 'ManagedEnvironmentConsumptionCores' }; currentValue = 0; limit = 100; unit = 'Count' }) }, 'reports 2 ManagedEnvironmentConsumptionCores usages'),
        @({ param($Usages) $Usages[0].name.value = 'ManagedEnvironmentCores' }, 'reports 0 ManagedEnvironmentConsumptionCores usages'),
        @({ param($Usages) $Usages[0].name.value = 'managedEnvironmentConsumptionCores' }, 'reports 0 ManagedEnvironmentConsumptionCores usages'),
        @({ param($Usages) $Usages[0].unit = 'Percent' }, "ManagedEnvironmentConsumptionCores is not counted in cores; phase 2 does not start"),
        @({ param($Usages) $Usages[0].currentValue = -1 }, 'ManagedEnvironmentConsumptionCores currentValue is not a nonnegative number; phase 2 does not start'),
        @({ param($Usages) $Usages[0].limit = '10' }, 'ManagedEnvironmentConsumptionCores limit is not a nonnegative number'),
        @({ param($Usages) $Usages[0].limit = $null }, 'ManagedEnvironmentConsumptionCores limit is not a nonnegative number'),
        @({ param($Usages) $Usages[0].name = 'ManagedEnvironmentConsumptionCores' }, 'malformed ARM usage')
    )) {
        $f2gCap = New-F2gCapacity $case[0]
        Refuses { Test-VLiteS8EnvironmentCapacity $f2gPlan $f2gCap.Transport } $case[1]
        Assert (@($f2gCap.Arm.Requests | Where-Object { $_.method -cne 'GET' }).Count -eq 0) 'The capacity check wrote'
    }
    # Every phase 2 below refuses before its ledger, so none depends on the E3 plan's hash, and each takes the E3
    # manifest with a fresh createdAt (Copy-FreshManifest).
    $e3Manifest = Copy-FreshManifest $e3Manifest
    # Phase 2 reads the quota right after its start check and refuses before any write or ledger.
    $f2gPhase = New-F2gCapacity { param($Usages) $Usages[0].limit = 2.75 }
    $f2gImport = $e3TwoPlan.plan.imports[$registryId]
    $f2gTags = @{ vliteMeasurementOperation = $f2gImport.operationId; vliteMeasurementPlan = $f2gImport.planSha256; vliteMeasurementBody = $f2gImport.bodySha256 }
    foreach ($key in @($f2gImport.tagsExpected.Keys)) { $f2gTags[$key] = $f2gImport.tagsExpected[$key] }
    Add-VLiteS8FakeArmItem $f2gPhase.Arm $registryId 'Microsoft.ContainerRegistry/registries' @{ name = "vhas8${runId}acr"; location = 'westus2'
        tags = $f2gTags; properties = @{ loginServer = $login } }
    $f2gPhaseLedger = Join-Path $scratch 'f2g-phase2-short.jsonl'
    $script:D3Change = @{}
    $f2gWorld = New-HwWorld $f2gPhase.Arm
    $f2gSeams = $f2gWorld.Seams
    Refuses { Invoke-VLiteS8PhaseTwo -Inputs $e3Manifest -InputRoot $scratch -LocalState $local -Transport $f2gPhase.Transport -LedgerPath $f2gPhaseLedger `
        -BaselinePath $e3Paths.BaselinePath -PrivateRoot $d3Private -KeygenRunner $d3Runner -ActorProbe $runActorProbe @f2gSeams -AllowNoProducerPolicy } 'the run needs 2\.5 \(its apps at their maximum replicas, the driver job and 1 step job\); phase 2 does not start'
    Assert (@($f2gPhase.Arm.Requests | Where-Object { $_.method -cne 'GET' }).Count -eq 0 -and -not (Test-Path -LiteralPath $f2gPhaseLedger) -and
        $f2gPhase.Arm.Requests[-1].path -ceq "$environmentId/usages?api-version=2024-03-01" -and @(Get-ChildItem -LiteralPath $d3Private -Force).Count -eq 0) 'Phase 2 wrote, ledgered or read past a short core quota'
    Assert ($f2gWorld.State.LogUrls.Count -eq 1 -and $f2gWorld.State.LogAt[0] -eq $f2gPhase.Arm.Requests.Count - 1) 'Phase 2 read the quota before its LA preflight passed'

    # Decision 36 item 6: right after its start check, before the capacity read and any write, phase 2
    # requires the authenticated principal to be the plan's runActor, by its exact (lowercase) object
    # ID and directory. Another principal, a case variant, no answer, two answers or another shape refuse, and so does a
    # directory that is not a lowercase GUID; nothing is written, ledgered or dispatched, and keygen's files are gone.
    $h1Other = New-VLiteS8Guid 'fixture-another-actor'
    $h1NoDirectory = '(?-i)\Athe authenticated run actor''s token names no directory \(its tid is not a lowercase GUID\)\z'
    foreach ($case in @(
        @('another principal', { [ordered]@{ objectId = $h1Other; directoryId = $runActorDirectory } }.GetNewClosure()),
        @('the object ID in uppercase', { [ordered]@{ objectId = $runActor.objectId.ToUpperInvariant(); directoryId = $runActorDirectory } }.GetNewClosure()),
        @('no answer', { $null }),
        @('two answers', { & $runActorProbe; & $runActorProbe }.GetNewClosure()),
        @('a bare object ID', { $runActor.objectId }.GetNewClosure()),
        @('no directory', { [ordered]@{ objectId = $runActor.objectId } }.GetNewClosure()),
        @('a third member', { [ordered]@{ objectId = $runActor.objectId; directoryId = $runActorDirectory; tenantId = $runActorDirectory } }.GetNewClosure()),
        @('the directory in uppercase', { [ordered]@{ objectId = $runActor.objectId; directoryId = $runActorDirectory.ToUpperInvariant() } }.GetNewClosure(), $h1NoDirectory),
        @('a directory that is no GUID', { [ordered]@{ objectId = $runActor.objectId; directoryId = 'common' } }.GetNewClosure(), $h1NoDirectory),
        @('a directory that is no string', { [ordered]@{ objectId = $runActor.objectId; directoryId = 5 } }.GetNewClosure(), $h1NoDirectory)
    )) {
        $h1Refusal = '(?-i)\Athe authenticated run actor is not the plan''s runActor\z'
        if ($case.Count -gt 2) { $h1Refusal = $case[2] }
        $h1Actor = New-F2gCapacity
        Add-VLiteS8FakeArmItem $h1Actor.Arm $registryId 'Microsoft.ContainerRegistry/registries' @{ name = "vhas8${runId}acr"; location = 'westus2'
            tags = $f2gTags; properties = @{ loginServer = $login } }
        $h1Ledger = Join-Path $scratch ('h1-actor-' + [guid]::NewGuid().ToString('N') + '.jsonl')
        $h1Probed = [Collections.Generic.List[string]]::new()
        $h1Probe = $case[1]
        $h1Counted = { $h1Probed.Add('probe'); & $h1Probe }.GetNewClosure()
        $script:D3Change = @{}
        $script:D3Calls.Clear()
        $h1World = New-HwWorld $h1Actor.Arm
        $h1Seams = $h1World.Seams
        Refuses { Invoke-VLiteS8PhaseTwo -Inputs $e3Manifest -InputRoot $scratch -LocalState $local -Transport $h1Actor.Transport -LedgerPath $h1Ledger `
            -BaselinePath $e3Paths.BaselinePath -PrivateRoot $d3Private -KeygenRunner $d3Runner -ActorProbe $h1Counted @h1Seams -AllowNoProducerPolicy } $h1Refusal
        $h1Requests = @($h1Actor.Arm.Requests)
        $h1Dispatched = @(if (Test-Path -LiteralPath $h1Ledger) {
            [IO.File]::ReadAllLines($h1Ledger) | Where-Object { (ConvertFrom-VLiteS8Json $_).result -ceq 'Dispatched' }
        })
        Assert ($h1Probed.Count -eq 1 -and $script:D3Calls.Count -eq 1) "The run-actor check ($($case[0])) did not ask once, after keygen"
        Assert ($h1Dispatched.Count -eq 0 -and @($h1Requests | Where-Object { $_.method -ceq 'PUT' }).Count -eq 0) "The run-actor check ($($case[0])) dispatched or sent a PUT before refusing"
        Assert ($h1Requests.Count -gt 0 -and @($h1Requests | Where-Object { $_.method -cne 'GET' }).Count -eq 0 -and
            @($h1Requests | Where-Object { $_.path -clike '*/usages?*' }).Count -eq 0) "The run-actor check ($($case[0])) wrote, or read the quota, before refusing"
        Assert (@($h1Requests | Where-Object { $_.path -clike '*/diagnosticSettings?*' }).Count -eq 0 -and $h1World.State.LogUrls.Count -eq 0) "The run-actor check ($($case[0])) ran the LA preflight before refusing"
        Assert (-not (Test-Path -LiteralPath $h1Ledger) -and @(Get-ChildItem -LiteralPath $d3Private -Force).Count -eq 0) "The run-actor check ($($case[0])) left a ledger or keygen files"
    }
    # The same run with the plan's runActor passes the check and reaches the quota read.
    $h1Actor = New-F2gCapacity { param($Usages) $Usages[0].limit = 2.75 }
    Add-VLiteS8FakeArmItem $h1Actor.Arm $registryId 'Microsoft.ContainerRegistry/registries' @{ name = "vhas8${runId}acr"; location = 'westus2'
        tags = $f2gTags; properties = @{ loginServer = $login } }
    $h1Seams = (New-HwWorld $h1Actor.Arm).Seams
    Refuses { Invoke-VLiteS8PhaseTwo -Inputs $e3Manifest -InputRoot $scratch -LocalState $local -Transport $h1Actor.Transport -LedgerPath (Join-Path $scratch 'h1-actor-pass.jsonl') `
        -BaselinePath $e3Paths.BaselinePath -PrivateRoot $d3Private -KeygenRunner $d3Runner -ActorProbe $runActorProbe @h1Seams -AllowNoProducerPolicy } 'the run needs 2\.5 .*; phase 2 does not start'
    Assert ($h1Actor.Arm.Requests[-1].path -ceq "$environmentId/usages?api-version=2024-03-01" -and @($h1Actor.Arm.Requests | Where-Object { $_.method -cne 'GET' }).Count -eq 0) 'The plan''s runActor did not pass on to the quota read'
    # h-wiring step 2 (D5): the LA preflight refuses with the log channel's one pinned message, after the run-actor
    # check and before the quota read: nothing is written, ledgered or dispatched, and keygen's files are gone. The
    # environment must log to azure-monitor through one diagnostic setting to the original workspace, whose customer
    # ID must be the input's, and the run actor must be able to query it. Each ARM read is one ReadRaw through the
    # transport's sender: a body past its deadline (ruling 5) fails that single read, which is never repeated. The
    # start check's inventory reads the workspace by the same path first, so the stall skips that read.
    $hwLate = $script:VLiteS8BodyDeadlineError
    $hwWorkspaceRead = "$($originals[6].id)?api-version=2023-09-01"
    foreach ($case in @(
        @('the workspace refuses the query', { param($Arm, $World) $World.State.LogStatus = 403 }, 1),
        @('the diagnostic setting names another workspace', { param($Arm, $World)
            $Arm.Diagnostics[0].properties.workspaceId = "$provider/Microsoft.OperationalInsights/workspaces/workspace-other" }, 0),
        @('the diagnostic settings are unreadable', { param($Arm, $World)
            $Arm.Faults.Add(@{ method = 'GET'; path = '*/diagnosticSettings?*'; status = 403; body = '{"error":{"code":"AuthorizationFailed"}}'; times = 1 }) }, 0),
        @('the workspace is another customer''s', { param($Arm, $World)
            $Arm.Items[$originals[6].id].doc.properties.customerId = New-VLiteS8Guid 'fixture-other-customer' }, 0),
        @('the environment logs to its own workspace', { param($Arm, $World)
            $Arm.Hooks.Add(@{ method = 'GET'; path = "$environmentId`?api-version=2024-03-01"; skip = 1; times = 1; action = {
                param($A) $A.Items[$environmentId].doc.properties.appLogsConfiguration = @{ destination = 'log-analytics'
                    logAnalyticsConfiguration = @{ customerId = $manifest.logWorkspaceCustomerId } } }.GetNewClosure() }) }, 0),
        @('the workspace read''s body passes its deadline', { param($Arm, $World)
            $Arm.Hooks.Add(@{ method = 'GET'; path = $hwWorkspaceRead; skip = 1; times = 1; after = $true; action = { param($A) throw $hwLate }.GetNewClosure() }) }, 0,
            { param($Requests) @($Requests | Where-Object { $_.path -ceq $hwWorkspaceRead }).Count -eq 2 -and $Requests[-1].path -ceq $hwWorkspaceRead })
    )) {
        $hwArm = New-F2gCapacity
        Add-VLiteS8FakeArmItem $hwArm.Arm $registryId 'Microsoft.ContainerRegistry/registries' @{ name = "vhas8${runId}acr"; location = 'westus2'
            tags = $f2gTags; properties = @{ loginServer = $login } }
        $hwWorld = New-HwWorld $hwArm.Arm
        $null = & $case[1] $hwArm.Arm $hwWorld
        $hwLedger = Join-Path $scratch ('hw-preflight-' + [guid]::NewGuid().ToString('N') + '.jsonl')
        $hwProbed = [Collections.Generic.List[string]]::new()
        $hwProbe = { $hwProbed.Add('probe'); & $runActorProbe }.GetNewClosure()
        $hwSeams = $hwWorld.Seams
        $script:D3Calls.Clear()
        Refuses { Invoke-VLiteS8PhaseTwo -Inputs $e3Manifest -InputRoot $scratch -LocalState $local -Transport $hwArm.Transport -LedgerPath $hwLedger `
            -BaselinePath $e3Paths.BaselinePath -PrivateRoot $d3Private -KeygenRunner $d3Runner -ActorProbe $hwProbe @hwSeams -AllowNoProducerPolicy } $hwRefusal
        $hwRequests = @($hwArm.Arm.Requests)
        Assert ($hwProbed.Count -eq 1 -and $script:D3Calls.Count -eq 1 -and $hwWorld.State.LogUrls.Count -eq $case[2]) "The preflight ($($case[0])) did not run once, after keygen and the run-actor check"
        Assert ($hwRequests.Count -gt 0 -and @($hwRequests | Where-Object { $_.method -cne 'GET' }).Count -eq 0 -and
            @($hwRequests | Where-Object { $_.path -clike '*/usages?*' }).Count -eq 0) "The preflight ($($case[0])) wrote, or read the quota, before refusing"
        Assert (-not (Test-Path -LiteralPath $hwLedger) -and @(Get-ChildItem -LiteralPath $d3Private -Force).Count -eq 0) "The preflight ($($case[0])) left a ledger or keygen files"
        if ($case.Count -gt 3) { Assert (& $case[3] $hwRequests) "The preflight ($($case[0])) repeated its failed read, or read on after it" }
    }
    # Rehearsal ruling 12: the step gates are the pinned list; a gate's output is ignored and an unknown step refuses.
    Assert (($script:VLiteS8PhaseTwoGates -join ',') -ceq 'start,preflight,capacity,provision,apps,probe,w0,gw,evidence,seed,seed-start,binding,control,report,requestJobs,checkpoint,foundation') 'The phase-2 gates changed'
    Assert (@(Invoke-VLiteS8StepGate { param($Step) 'output' } 'start').Count -eq 0 -and @(Invoke-VLiteS8StepGate $null 'foundation').Count -eq 0) 'A step gate''s output escaped, or no gate refused'
    Refuses { Invoke-VLiteS8StepGate { param($Step) } 'Start' } '(?-i)\Aunknown phase-2 gate: Start\z'
    # A gate's throw stops phase 2 before its step. At start, after keygen, nothing has reached Azure; at the
    # preflight, only the start check's and the run-actor check's reads have. Neither ledgers, and keygen's files are gone.
    foreach ($case in @(@('start', 'start'), @('preflight', 'start,preflight'))) {
        $gsArm = New-F2gCapacity
        Add-VLiteS8FakeArmItem $gsArm.Arm $registryId 'Microsoft.ContainerRegistry/registries' @{ name = "vhas8${runId}acr"; location = 'westus2'
            tags = $f2gTags; properties = @{ loginServer = $login } }
        $gsWorld = New-HwWorld $gsArm.Arm
        $gsSeams = $gsWorld.Seams
        $gsLedger = Join-Path $scratch ('gate-stop-' + [guid]::NewGuid().ToString('N') + '.jsonl')
        $gsSeen = [Collections.Generic.List[string]]::new()
        $gsStop = $case[0]
        $gsGate = { param([string]$Step) $gsSeen.Add($Step); if ($Step -ceq $gsStop) { throw "rehearsal gate: stop before $Step" } }.GetNewClosure()
        $gsProbed = [Collections.Generic.List[string]]::new()
        $gsProbe = { $gsProbed.Add('probe'); & $runActorProbe }.GetNewClosure()
        $script:D3Calls.Clear()
        Refuses { Invoke-VLiteS8PhaseTwo -Inputs $e3Manifest -InputRoot $scratch -LocalState $local -Transport $gsArm.Transport -LedgerPath $gsLedger `
            -BaselinePath $e3Paths.BaselinePath -PrivateRoot $d3Private -KeygenRunner $d3Runner -ActorProbe $gsProbe @gsSeams -AllowNoProducerPolicy `
            -StepGate $gsGate } ('(?-i)\Arehearsal gate: stop before ' + $gsStop + '\z')
        $gsRequests = @($gsArm.Arm.Requests)
        Assert (($gsSeen -join ',') -ceq $case[1] -and $script:D3Calls.Count -eq 1) "The gate ($gsStop) did not stop phase 2 there, after keygen: $($gsSeen -join ',')"
        Assert (-not (Test-Path -LiteralPath $gsLedger) -and @(Get-ChildItem -LiteralPath $d3Private -Force).Count -eq 0) "The gate ($gsStop) left a ledger or keygen files"
        Assert (@($gsRequests | Where-Object { $_.method -cne 'GET' -or $_.path -clike '*/usages?*' -or $_.path -clike '*/diagnosticSettings?*' }).Count -eq 0 -and
            $gsWorld.State.LogUrls.Count -eq 0) "The gate ($gsStop) let phase 2 write, read the quota or run the preflight"
        if ($gsStop -ceq 'start') { Assert ($gsRequests.Count -eq 0 -and $gsProbed.Count -eq 0) 'The start gate let phase 2 reach Azure or ask for the run actor' }
        else { Assert ($gsRequests.Count -gt 0 -and $gsProbed.Count -eq 1) 'The preflight gate did not follow the start check and the run-actor check' }
    }
    # h-wiring D4: with the producer policy approval the live run, without the rehearsal switch, passes its start check
    # (here on to a short quota); if the document's bytes at that commit do not hash to the pin, it refuses before
    # keygen and any Azure call. Run mode names a missing approval. The approval is W1a's at the suite's commit
    # (B-POLICY), which holds only for the producer W1a names: under this section's fixture driver-step catalog the
    # approved run refuses at its start check, before keygen and any Azure call, so the approved cases run with the
    # production catalog, and the fixture catalog is put back after them.
    $hwApproved = Copy-Doc $e3Manifest
    $hwApproved.producerPolicyApproval = @{ path = $script:VLiteS8ProducerPolicyPath; sha256 = (Get-VLiteS8GitHash $sha $script:VLiteS8ProducerPolicyPath); commit = $sha }
    $hwArm = New-F2gCapacity
    $hwWorld = New-HwWorld $hwArm.Arm
    $hwSeams = $hwWorld.Seams
    $script:D3Calls.Clear()
    Refuses { Invoke-VLiteS8PhaseTwo -Inputs $hwApproved -InputRoot $scratch -LocalState $local -Transport $hwArm.Transport -LedgerPath (Join-Path $scratch 'hw-fixture-catalog.jsonl') `
        -BaselinePath $e3Paths.BaselinePath -PrivateRoot $d3Private -KeygenRunner $d3Runner -ActorProbe $runActorProbe @hwSeams } '(?-i)\As8_producer_policy_refused: drv differs from the approved policy\z'
    Assert ($hwArm.Arm.Requests.Count -eq 0 -and $script:D3Calls.Count -eq 0 -and $hwWorld.State.LogUrls.Count -eq 0 -and
        -not (Test-Path -LiteralPath (Join-Path $scratch 'hw-fixture-catalog.jsonl'))) 'An approval of another producer''s drv reached keygen, ARM or the workspace'
    $script:VLiteS8DriverSteps = $f2gProduction
    $hwArm = New-F2gCapacity { param($Usages) $Usages[0].limit = 2.75 }
    Add-VLiteS8FakeArmItem $hwArm.Arm $registryId 'Microsoft.ContainerRegistry/registries' @{ name = "vhas8${runId}acr"; location = 'westus2'
        tags = $f2gTags; properties = @{ loginServer = $login } }
    $hwWorld = New-HwWorld $hwArm.Arm
    $hwSeams = $hwWorld.Seams
    Refuses { Invoke-VLiteS8PhaseTwo -Inputs $hwApproved -InputRoot $scratch -LocalState $local -Transport $hwArm.Transport -LedgerPath (Join-Path $scratch 'hw-approved.jsonl') `
        -BaselinePath $e3Paths.BaselinePath -PrivateRoot $d3Private -KeygenRunner $d3Runner -ActorProbe $runActorProbe @hwSeams } 'the run needs 2\.5 .*; phase 2 does not start'
    Assert ($hwWorld.State.LogUrls.Count -eq 1 -and $hwArm.Arm.Requests[-1].path -ceq "$environmentId/usages?api-version=2024-03-01") 'An approved live run did not pass its start check on to the preflight and the quota read'
    # Batch 74: Run (s8-run-mode.ps1) requires the approval first at R3, then ciEvidence: with the approval it names
    # ciEvidence next, and with both it names neither and goes on to W1b's listing (R4).
    $hwRun = Invoke-TestRun $hwApproved
    Assert ((@($hwRun.reasons) -join '|') -ceq $script:VLiteS8NoCiEvidence) "Run with the approval still names it missing, or not ciEvidence next: $($hwRun.reasons -join '; ')"
    $hwBoth = Copy-Doc $hwApproved
    $hwBoth['ciEvidence'] = New-CiEvidence
    $hwBothRun = Invoke-TestRun $hwBoth
    Assert ((@($hwBothRun.reasons) -join '|') -ceq $w1bListing) "Run with the approval and ciEvidence: $($hwBothRun.reasons -join '; ')"
    $hwApproved.producerPolicyApproval.sha256 = Get-VLiteS8Sha256 $utf8.GetBytes('another policy document')
    $hwArm = New-F2gCapacity
    $hwWorld = New-HwWorld $hwArm.Arm
    $hwSeams = $hwWorld.Seams
    $script:D3Calls.Clear()
    Refuses { Invoke-VLiteS8PhaseTwo -Inputs $hwApproved -InputRoot $scratch -LocalState $local -Transport $hwArm.Transport -LedgerPath (Join-Path $scratch 'hw-repinned.jsonl') `
        -BaselinePath $e3Paths.BaselinePath -PrivateRoot $d3Private -KeygenRunner $d3Runner -ActorProbe $runActorProbe @hwSeams } '(?-i)\AproducerPolicyApproval\.sha256 is not the SHA-256 of the document at producerPolicyApproval\.commit\z'
    Assert ($hwArm.Arm.Requests.Count -eq 0 -and $script:D3Calls.Count -eq 0 -and $hwWorld.State.LogUrls.Count -eq 0 -and
        -not (Test-Path -LiteralPath (Join-Path $scratch 'hw-repinned.jsonl'))) 'A changed policy pin reached keygen, ARM or the workspace'
    $hwRun = Invoke-TestRun $hwApproved
    Assert ((@($hwRun.reasons) -join '|') -ceq 'producerPolicyApproval.sha256 is not the SHA-256 of the document at producerPolicyApproval.commit') "Run admitted a changed policy pin: $($hwRun.reasons -join '; ')"
    $hwRun = Invoke-TestRun $e3Manifest
    Assert ((@($hwRun.reasons) -join '|') -ceq $script:VLiteS8NoPolicyStart) "Run without the approval does not name it: $($hwRun.reasons -join '; ')"
    $script:VLiteS8DriverSteps = $f2gCatalog
    Assert ($script:VLiteS8NoPolicyStart -ceq 'no producer policy approval: the live run refuses at its start check (decision 35(g)); only a rehearsal (-AllowNoProducerPolicy) stops at the checkpoint instead') 'The live run''s no-policy refusal changed'
    Assert ($script:LivePhaseTwoSenders -eq 0) 'A phase-2 case built the live log or evidence sender'
    # The live probe reads the run actor from the S8 subscription's ARM token: the sender's own az
    # token command, then ONLY its payload's oid and tid claims, decoded locally (base64url, strict UTF-8
    # JSON); the token is never printed, kept or put in a message. A synthetic unsigned JWT stands in: its
    # payload segment uses both base64url-only characters and needs padding, and its header names
    # another oid and tid, which are never read.
    function ConvertTo-H1Segment([string]$Json) { ConvertTo-D3Key ($utf8.GetBytes($Json)) }
    $jwtOid = New-VLiteS8Guid 'fixture-jwt-oid'
    $jwtTid = New-VLiteS8Guid 'fixture-jwt-tid'
    $jwtHeader = ConvertTo-H1Segment ('{"alg":"none","oid":"' + (New-VLiteS8Guid 'fixture-jwt-header-oid') + '","tid":"' + (New-VLiteS8Guid 'fixture-jwt-header-tid') + '","typ":"JWT"}')
    $jwtPayload = ConvertTo-H1Segment ('{"x":"???~~~","aud":"https://management.azure.com/","oid":"' + $jwtOid + '","tid":"' + $jwtTid + '"}')
    Assert ($jwtPayload.Contains('-') -and $jwtPayload.Contains('_') -and $jwtPayload.Length % 4 -eq 2) 'The synthetic JWT payload does not exercise base64url and its padding'
    foreach ($token in @("$jwtHeader.$jwtPayload.", "$jwtHeader.$jwtPayload.c2lnbmF0dXJl")) {
        $jwtActor = ConvertFrom-VLiteS8JwtActor $token
        Assert ($jwtActor -is [Collections.IDictionary] -and (@($jwtActor.Keys) -join ',') -ceq 'objectId,directoryId' -and $jwtActor.objectId -ceq $jwtOid -and
            $jwtActor.directoryId -ceq $jwtTid) 'The run actor is not its token payload''s oid and tid'
    }
    $jwtNoTid = 'has no tid claim naming its directory as a lowercase GUID'
    foreach ($case in @(
        @("$jwtHeader.$jwtPayload", 'is not a JWT'),
        @("$jwtHeader.$jwtPayload.c2ln.c2ln", 'is not a JWT'),
        @("$jwtHeader..c2ln", 'is not a JWT'),
        @(".$jwtPayload.c2ln", 'is not a JWT'),
        @("$jwtHeader.$($jwtPayload.Replace('-', '+')).c2ln", 'is not a JWT'),
        @("$jwtHeader.$jwtPayload==.c2ln", 'is not a JWT'),
        @(" $jwtHeader.$jwtPayload.c2ln", 'is not a JWT'),
        @('', 'is not a JWT'),
        @("$jwtHeader.$($jwtPayload)ABC.c2ln", 'payload is not a base64url JSON object'),
        @("$jwtHeader.$(ConvertTo-H1Segment 'not json').c2ln", 'payload is not a base64url JSON object'),
        @("$jwtHeader.$(ConvertTo-D3Key ([byte[]](0x7b, 0xff, 0x7d))).c2ln", 'payload is not a base64url JSON object'),
        @("$jwtHeader.$(ConvertTo-H1Segment ('[{"oid":"' + $jwtOid + '"}]')).c2ln", 'payload is not a base64url JSON object'),
        @("$jwtHeader.$(ConvertTo-H1Segment ('"' + $jwtOid + '"')).c2ln", 'payload is not a base64url JSON object'),
        @("$jwtHeader.$(ConvertTo-H1Segment ('{"oid":"' + $jwtOid + '","oid":"' + $jwtOid + '"}')).c2ln", 'payload is not a base64url JSON object'),
        @("$jwtHeader.$(ConvertTo-H1Segment '{"sub":"x"}').c2ln", 'has no oid claim'),
        @("$jwtHeader.$(ConvertTo-H1Segment ('{"OID":"' + $jwtOid + '"}')).c2ln", 'has no oid claim'),
        @("$jwtHeader.$(ConvertTo-H1Segment ('{"x":{"oid":"' + $jwtOid + '"}}')).c2ln", 'has no oid claim'),
        @("$jwtHeader.$(ConvertTo-H1Segment '{"oid":5}').c2ln", 'has no oid claim'),
        @("$jwtHeader.$(ConvertTo-H1Segment '{"oid":null}').c2ln", 'has no oid claim'),
        @(($jwtHeader + '.' + (ConvertTo-H1Segment '{"oid":""}') + '.c2ln'), 'has no oid claim'),
        @("$jwtHeader.$(ConvertTo-H1Segment ('{"oid":"' + $jwtOid + '"}')).c2ln", $jwtNoTid),
        @("$jwtHeader.$(ConvertTo-H1Segment ('{"oid":"' + $jwtOid + '","TID":"' + $jwtTid + '"}')).c2ln", $jwtNoTid),
        @("$jwtHeader.$(ConvertTo-H1Segment ('{"oid":"' + $jwtOid + '","tid":"' + $jwtTid.ToUpperInvariant() + '"}')).c2ln", $jwtNoTid),
        @("$jwtHeader.$(ConvertTo-H1Segment ('{"oid":"' + $jwtOid + '","tid":"' + $jwtTid + ' "}')).c2ln", $jwtNoTid),
        @("$jwtHeader.$(ConvertTo-H1Segment ('{"oid":"' + $jwtOid + '","tid":"common"}')).c2ln", $jwtNoTid),
        @("$jwtHeader.$(ConvertTo-H1Segment ('{"oid":"' + $jwtOid + '","tid":5}')).c2ln", $jwtNoTid),
        @("$jwtHeader.$(ConvertTo-H1Segment ('{"oid":"' + $jwtOid + '","tid":null}')).c2ln", $jwtNoTid),
        @("$jwtHeader.$(ConvertTo-H1Segment ('{"oid":"' + $jwtOid + '","x":{"tid":"' + $jwtTid + '"}}')).c2ln", $jwtNoTid),
        @("$jwtHeader.$(ConvertTo-H1Segment ('{"oid":"' + $jwtOid + '","tid":"' + $jwtTid + '","tid":"' + $jwtTid + '"}')).c2ln", 'payload is not a base64url JSON object')
    )) {
        Refuses { ConvertFrom-VLiteS8JwtActor $case[0] } "(?-i)\Athe run actor's token $($case[1])\z"
    }
    # The default probe runs az exactly as the live sender does; a stand-in az function (which takes
    # precedence over the CLI) answers, and an empty Azure CLI configuration backs it up. Pre-go lane 1, F1: first it
    # checks the go for its mode and candidate (child scopes stand in for the check here), so without them, or with a
    # refused go, it never asks az; phase 2 calls it bare, so only a caller that binds them (the rehearsal) gets a token.
    $h1AzConfig = Join-Path $scratch 'h1-az-config'
    $null = New-Item -ItemType Directory $h1AzConfig
    $h1SavedConfig = $env:AZURE_CONFIG_DIR
    $script:H1Az = @{ Calls = [Collections.Generic.List[string]]::new(); Exit = 0; Output = @("$jwtHeader.$jwtPayload.c2lnbmF0dXJl") }
    # A native az receives the token arguments one by one; the function stand-in flattens them so.
    function az { $script:H1Az.Calls.Add((@($args | ForEach-Object { $_ }) -join ' ')); $global:LASTEXITCODE = $script:H1Az.Exit; $script:H1Az.Output }
    try {
        $env:AZURE_CONFIG_DIR = $h1AzConfig
        Assert (@(Get-Command -Name az)[0].CommandType -eq [Management.Automation.CommandTypes]::Function) 'The az stand-in does not take precedence over the Azure CLI'
        foreach ($case in @(@(), @('Postflight', $sha), @('run', $sha), @('Rehearsal', ('C' * 40)))) {
            Refuses { & $liveActorProbe @case } '(?-i)\As8_go_refused: live: no (go mode|candidate)'
        }
        # T2-2 (coordinator, batch 73): in process, once its mode and candidate are admitted, the probe refuses before its go
        # and before az; a stand-in for the live switch lets the cases below reach them, and records that it came first.
        & {
            function Assert-VLiteS8LiveGo([string]$Mode, [string]$CandidateSha) { $script:H1Az.Calls.Add("go $Mode $CandidateSha") }
            Refuses { & $liveActorProbe 'Rehearsal' $sha } '(?-i)\As8_live_refused: the run-actor probe \(only the command line runs a live default\)\z'
        }
        Assert ($script:H1Az.Calls.Count -eq 0) 'T2-2 the live probe asked its go or az in process'
        & {
            function Assert-VLiteS8Live([string]$Default) { $script:H1Az.Calls.Add("live $Default") }
            & {
                function Assert-VLiteS8LiveGo([string]$Mode, [string]$CandidateSha) { $script:H1Az.Calls.Add("go $Mode $CandidateSha"); throw 's8_go_refused: fixture' }
                Refuses { & $liveActorProbe 'Rehearsal' $sha } '(?-i)\As8_go_refused: fixture\z'
            }
            Assert (($script:H1Az.Calls -join "`n") -ceq "live the run-actor probe`ngo Rehearsal $sha") 'The live probe asked az before its live switch and go, or did not ask the go for its mode and candidate'
            $script:H1Az.Calls.Clear()
            & {
                function Assert-VLiteS8LiveGo([string]$Mode, [string]$CandidateSha) { $script:H1Az.Calls.Add("go $Mode $CandidateSha") }
                $h1Live = & $liveActorProbe 'Rehearsal' $sha
                Assert ($h1Live.objectId -ceq $jwtOid -and $h1Live.directoryId -ceq $jwtTid -and
                    ($script:H1Az.Calls -join "`n") -ceq ("live the run-actor probe`ngo Rehearsal $sha`n" + ((Get-VLiteS8ArmTokenArguments) -join ' '))) 'The live probe asked az for another token than the sender''s, or before its live switch and go, or read another oid or tid'
                $script:H1Az.Output = @('', "$jwtHeader.$jwtPayload.c2lnbmF0dXJl  ")
                $h1Live = & $liveActorProbe 'Rehearsal' $sha
                Assert ($h1Live.objectId -ceq $jwtOid -and $h1Live.directoryId -ceq $jwtTid) 'The live probe did not read the token as the sender does (joined and trimmed)'
                foreach ($case in @(
                    @(1, @("$jwtHeader.$jwtPayload.c2lnbmF0dXJl"), 'no ARM token for the S8 subscription'),
                    @(0, @(), 'no ARM token for the S8 subscription'),
                    @(0, @('   '), 'no ARM token for the S8 subscription'),
                    @(0, @("$jwtHeader.$(ConvertTo-H1Segment '{"sub":"x"}').c2lnbmF0dXJl"), 'the run actor''s token has no oid claim'),
                    @(0, @("$jwtHeader.$(ConvertTo-H1Segment ('{"oid":"' + $jwtOid + '"}')).c2lnbmF0dXJl"), "the run actor's token $jwtNoTid")
                )) {
                    $script:H1Az.Exit = $case[0]
                    $script:H1Az.Output = $case[1]
                    Refuses { & $liveActorProbe 'Rehearsal' $sha } ('(?-i)\A' + $case[2] + '\z')
                }
            }
        }
    } finally {
        function az { throw 'az must not be called after the run-actor probe case' }
        $env:AZURE_CONFIG_DIR = $h1SavedConfig
    }

    # The command lists: a step's start is its one POST, with no body, on a step job or drv's own job (its capacity
    # probe, section 8); only those jobs' executions and the reused environment's usages are read.
    $f2gStartPath = "$($f2gJob.status)/start?api-version=2024-03-01"
    foreach ($case in @(
        @($f2gPlan, 'a start with a body', (New-VLiteS8ArmCommand 'step' 'x' 'POST' $f2gStartPath 'start' @{ template = @{} }), "starts beyond the run's driver step jobs"),
        @($f2gPlan, 'the driver job''s start with a body', (New-VLiteS8ArmCommand 'step' 'x' 'POST' "$jobId/start?api-version=2024-03-01" 'start' @{ template = @{} }), "starts beyond the run's driver step jobs"),
        @($phase1Plan, 'the driver job''s start in phase 1', (New-VLiteS8ArmCommand 'image' 'x' 'POST' "$jobId/start?api-version=2024-03-01" 'start'), 'starts beyond'),
        @($f2gPlan, 'a stop', (New-VLiteS8ArmCommand 'step' 'x' 'POST' "$($f2gJob.status)/stop?api-version=2024-03-01" 'stop'), 'starts beyond'),
        @($f2gPlan, 'a start under another API version', (New-VLiteS8ArmCommand 'step' 'x' 'POST' "$($f2gJob.status)/start?api-version=2023-05-01" 'start'), 'starts beyond'),
        @($f2gPlan, 'an app restart', (New-VLiteS8ArmCommand 'step' 'x' 'POST' "$($appId.w0)/restart?api-version=2024-03-01" 'restart'), 'starts beyond'),
        @($f2gPlan, 'another run''s step start', (New-VLiteS8ArmCommand 'step' 'x' 'POST' "$provider/Microsoft.App/jobs/vha-s8-ffffffffffff-drv-status/start?api-version=2024-03-01" 'start'), 'starts beyond'),
        @($f2gPlan, 'the test environment''s usages', (New-VLiteS8ArmCommand 'run' 'x' 'GET' "$($originals[2].id)/usages?api-version=2024-03-01" 'list'), 'reads beyond'),
        @($f2gPlan, 'the driver job''s named execution', (New-VLiteS8ArmCommand 'step' 'x' 'GET' "$jobId/executions/vha-s8-x-1?api-version=2024-03-01" 'execution'), 'reads beyond'),
        @($phase1Plan, 'the driver job''s executions in phase 1', (New-VLiteS8ArmCommand 'image' 'x' 'GET' "$jobId/executions?api-version=2024-03-01" 'list'), 'reads beyond'),
        @($f2gPlan, 'an app''s revisions', (New-VLiteS8ArmCommand 'step' 'x' 'GET' "$($appId.w0)/revisions?api-version=2024-03-01" 'list'), 'reads beyond'),
        @($f2gPlan, 'a named execution', (New-VLiteS8ArmCommand 'step' 'x' 'GET' "$($f2gJob.status)/executions/vha-s8-x-1?api-version=2024-03-01" 'execution'), 'reads beyond'),
        @($phase1Plan, 'a step start in phase 1', (New-VLiteS8ArmCommand 'image' 'x' 'POST' $f2gStartPath 'start'), 'starts beyond'),
        @($phase1Plan, 'usages in phase 1', (New-VLiteS8ArmCommand 'image' 'x' 'GET' "$environmentId/usages?api-version=2024-03-01" 'list'), 'reads beyond')
    )) {
        $base = if ($case[0].phase -ceq 'image') { $e3ImageCommands } else { $f2gCommands }
        Refuses { Assert-VLiteS8CommandScope $case[0] (@($base) + @($case[2])) } $case[3]
    }
    $script:VLiteS8DriverSteps = $f2gProduction
    # az writes its profile files on any run, so both empty profiles (the suite's and the command line cases') are still
    # empty only if no case, in process or in a child, ran it.
    $azRan = @(foreach ($azDir in @($suiteAzure.empty, (Join-Path $scratch 'no-azure-profile'))) {
            if (Test-Path -LiteralPath $azDir) { Get-ChildItem -LiteralPath $azDir -Recurse -Force | ForEach-Object { $_.FullName } }
        })
    Assert ($azRan.Count -eq 0) "A case ran the Azure CLI: $($azRan -join ', ')"
    Write-Output "qualify-disposable-writer: $script:Checks checks passed"
} finally {
    $env:AZURE_CONFIG_DIR = $suiteAzure.config
    $env:AZURE_CORE_COLLECT_TELEMETRY = $suiteAzure.telemetry
    # The caller's directories come back first: Windows can't delete a process's current directory.
    if ($script:ForeignPushed) { Pop-Location }
    [Environment]::CurrentDirectory = $callerDirectory
    Remove-Item -LiteralPath $scratch -Recurse -Force
    foreach ($leftover in @($d3Private, $toolOut, $toolBuildRoot, $foreign)) {
        if ($leftover -and (Test-Path -LiteralPath $leftover)) { Remove-Item -LiteralPath $leftover -Recurse -Force }
    }
}
