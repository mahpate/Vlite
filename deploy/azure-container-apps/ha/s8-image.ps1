#Requires -Version 5.1
<#
DD-009 S8 image phase 1 (decision 20(d); coordinator decision 21 slice E, D3 rulings of 2026-12-02).

Phase 1 runs from its own external s8-image-inputs manifest, before the deployment manifest exists:
- it captures the decision-20(e) baseline under the phase-1 plan, whose only resource is the
  run-owned ACR, and never replaces it;
- it creates that ACR by exact ID through the ledgered create path (Basic SKU, no admin user;
  pulls use each role's own AcrPull identity in phase 2);
- it runs the image build of the production Dockerfile target (api, linux/amd64, with decision
  20(b)'s amended build arguments VLITE_IMAGE_TESTS=0 and VLITE_IMAGE_BINS=shipped) from a
  byte-exact worktree of candidateSha: an `az acr run` of the candidate's own
  BuildKit task, s8-image-build.yaml (batch 72c), and reads the digest back;
- it writes the image receipt (vlite.s8-image-receipt/3). Phase 2 pins the digest and binds the
  phase-1 plan, registry markers and baseline by hash: it never takes its own baseline (the run
  ACR is tagged by then), it admits this one only by the receipt's hash;
- then it captures the image's own help from the receipt's digest (s8-image-help.ps1, rehearsal
  ruling 9) and writes it create-only: s8-inputs' configurations.localImageHelp. A refusal there
  still leaves the receipt.
Every Azure-facing step goes through the injectable transport and runner, so the suites run it
offline. The CLI runs Image only under the go for Image at the candidate commit (s8-go.ps1) and with
-AttestExclusiveResourceGroup (rehearsal rulings 1 and 6); a failure after the ACR create leaves
it to exact-ID cleanup under the phase-1 plan, ledger and baseline.
#>

$script:VLiteS8ImageInputFields = @('schema', 'version', 'createdAt', 'runId', 'candidateSha', 'harnessSha', 'infrastructure')
$script:VLiteS8ImageReceiptSchema = 'vlite.s8-image-receipt/3'
# The build's bound. Decision 20(b)'s amended arguments skip the build stage's in-image tests, so the release build alone
# runs under it now.
$script:VLiteS8ImageBuildTimeout = '14400'
# Batch 72c (go-1's Image, ACR run cc1: "the --mount option requires BuildKit"): the Dockerfile is BuildKit-only (its
# # syntax= directive, RUN --mount cache mounts and ARG TARGETARCH), and az acr build's quick task builds with the classic
# builder. The build is an az acr run of this task, whose build step sets DOCKER_BUILDKIT=1, as measure-gateway's
# gateway-build.yaml does. With a local context az reads --file inside the uploaded context (azure-cli 2.94.0 run.py:73-88),
# so the task is a file of the candidate, packed with its .dockerignore as acr build packs it (_utils.py:447-501 and
# _archive_utils.py:63-119; build.py:72-75); the image build refuses unless its bytes are Get-VLiteS8ImageBuildTask's.
$script:VLiteS8ImageBuildTaskPath = 'deploy/azure-container-apps/ha/s8-image-build.yaml'

function Test-VLiteS8ImageInputs($Inputs, [Collections.IDictionary]$LocalState) {
    $reasons = [Collections.Generic.List[string]]::new()
    try {
        $fields = [string[]]@($script:VLiteS8ImageInputFields)
        [Array]::Sort($fields, [StringComparer]::Ordinal)
        if ($Inputs -isnot [Collections.IDictionary] -or (-not [string]::Equals((Get-VLiteS8SortedKeys $Inputs), ($fields -join ','), [StringComparison]::Ordinal))) {
            throw "s8-image-inputs must hold exactly $($fields -join ',')"
        }
        if ((-not [string]::Equals($Inputs.schema, 's8-image-inputs', [StringComparison]::Ordinal)) -or ($Inputs.version -isnot [int] -and $Inputs.version -isnot [long]) -or $Inputs.version -ne 1) {
            throw 'unknown s8-image-inputs schema/version (version 1 required)'
        }
        $created = ConvertTo-VLiteS8InputTime $Inputs.createdAt
        $now = [DateTimeOffset]::UtcNow
        if (($now - $created).TotalSeconds -gt 3600 -or ($created - $now).TotalSeconds -gt 300) {
            throw 's8-image-inputs createdAt stale/future (one hour age, five minute skew)'
        }
        foreach ($field in 'candidateSha', 'harnessSha') {
            if ($Inputs[$field] -isnot [string] -or $Inputs[$field] -cnotmatch '\A[0-9a-f]{40}\z') { throw "$field must be a full lowercase Git SHA" }
        }
        if ($Inputs.runId -isnot [string] -or $Inputs.runId -cnotmatch '\A[0-9a-f]{12}\z') { throw 'runId must be 12 lowercase hex characters' }
        if ($null -eq $LocalState) { $LocalState = Get-VLiteS8LocalState }
        if ($LocalState.dirty -isnot [bool] -or $LocalState.dirty) { throw 'dirty/unverified campaign checkout' }
        if ((-not [string]::Equals($LocalState.head, $Inputs.candidateSha, [StringComparison]::Ordinal))) { throw 'candidateSha does not match local HEAD' }
        $null = Invoke-VLiteS8Git @('merge-base', '--is-ancestor', $Inputs.harnessSha, $Inputs.candidateSha)
        $null = New-VLiteS8ImagePlan $Inputs
    } catch { $reasons.Add($_.Exception.Message) }
    return @{ Valid = ($reasons.Count -eq 0); Reasons = @($reasons.ToArray()) }
}

function New-VLiteS8ImagePlan($Inputs) {
    # The phase-1 plan owns exactly the run ACR: no grant, no import, nothing else to create.
    $infrastructure = $Inputs.infrastructure
    if ($infrastructure -isnot [Collections.IDictionary] -or
        (-not [string]::Equals((Get-VLiteS8SortedKeys $infrastructure), 'environmentId,managedGroupId,originals,resourceGroup,subscriptionId', [StringComparison]::Ordinal))) {
        throw 'infrastructure must hold exactly subscriptionId, resourceGroup, originals, managedGroupId and environmentId'
    }
    if ((-not [string]::Equals($infrastructure.subscriptionId, $script:VLiteS8Subscription, [StringComparison]::Ordinal)) -or (-not [string]::Equals($infrastructure.resourceGroup, $script:VLiteS8Group, [StringComparison]::Ordinal))) {
        throw 'plan subscription/RG mismatch'
    }
    Assert-VLiteS8Originals $infrastructure.originals $infrastructure.managedGroupId
    if ((-not [string]::Equals($infrastructure.environmentId, $script:VLiteS8EnvironmentId, [StringComparison]::Ordinal))) {
        throw 'plan environment must be the reused qual environment (decision 20i)'
    }
    $ids = Get-VLiteS8RunIds $Inputs.runId
    $resources = Get-VLiteS8PlanResources $Inputs.runId
    $registry = @($resources | Where-Object { [string]::Equals($_.id, $ids.registry, [StringComparison]::Ordinal) })
    Assert-VLiteS8PlanShape $registry @() $infrastructure.originals
    $planHash = Get-VLiteS8Sha256 ([Text.Encoding]::UTF8.GetBytes((ConvertTo-VLiteS8Canonical $Inputs)))
    return @{ phase = 'image'; runId = $Inputs.runId; planSha256 = $planHash; subscriptionId = $script:VLiteS8Subscription
        resourceGroup = $script:VLiteS8Group; location = $script:VLiteS8Location; originals = $infrastructure.originals
        managedGroupId = $infrastructure.managedGroupId; environmentId = $infrastructure.environmentId
        resources = $registry; grants = @(); imports = @{}
        image = @{ registryId = $ids.registry; loginServer = $ids.loginServer; registryName = $registry[0].name
            repository = $script:VLiteS8ImageRepository; tag = $Inputs.candidateSha; candidateSha = $Inputs.candidateSha
            dockerfile = 'Dockerfile'; target = $script:VLiteS8DockerTarget; platform = 'linux/amd64'; buildArgs = @($script:VLiteS8ImageBuildArgs) }
        expires = (ConvertTo-VLiteS8InputTime $Inputs.createdAt).ToUniversalTime().AddDays(1).ToString('yyyy-MM-ddTHH:mm:ssZ') }
}

function Get-VLiteS8ImageBuildTask($Plan) {
    # The BuildKit build of the plan's image, then its push: {{.Run.Registry}} is the run ACR's login server, and the tag,
    # which a committed file cannot name, comes from --set tag=<candidateSha>. The plan's build arguments (decision 20(b)
    # as amended) go between the target and the Dockerfile, in order, as ACR trial cc4 ran them.
    $image = "{{.Run.Registry}}/$($Plan.image.repository):{{.Values.tag}}"
    $buildArgs = -join @(foreach ($argument in $Plan.image.buildArgs) { " --build-arg $argument" })
    $build = "  - build: -t $image --platform $($Plan.image.platform) --target $($Plan.image.target)$buildArgs --file $($Plan.image.dockerfile) .`n"
    $buildKit = "    env:`n      - DOCKER_BUILDKIT=1`n"
    $push = "  - push:`n      - `"$image`"`n"
    return ("version: v1.1.0`nsteps:`n" + $build + $buildKit + "    timeout: $script:VLiteS8ImageBuildTimeout`n" + $push)
}

function Get-VLiteS8ImageBuildArguments($Plan, [string]$Context) {
    # Decision 20(b) as amended: the production Dockerfile target, linux/amd64, under BuildKit (batch 72c), with the plan's
    # release-publishing build arguments, which the task carries.
    return @('acr', 'run', '--registry', $Plan.image.registryName, '--resource-group', $script:VLiteS8Group,
        '--subscription', $script:VLiteS8Subscription, '--platform', $Plan.image.platform, '--timeout', $script:VLiteS8ImageBuildTimeout,
        '--no-logs', '--output', 'json', '--file', $script:VLiteS8ImageBuildTaskPath, '--set', "tag=$($Plan.image.tag)", $Context)
}

function Assert-VLiteS8ImageBuildTask($Plan, [string]$Worktree) {
    # The task az runs is the worktree's own file: it must be the generated task, byte for byte (UTF-8, LF, no BOM).
    $path = [IO.Path]::Combine($Worktree, $script:VLiteS8ImageBuildTaskPath)
    $expected = [Text.UTF8Encoding]::new($false).GetBytes((Get-VLiteS8ImageBuildTask $Plan))
    $actual = if ([IO.File]::Exists($path)) { [IO.File]::ReadAllBytes($path) } else { $null }
    if ($null -eq $actual -or -not [string]::Equals([Convert]::ToBase64String($actual), [Convert]::ToBase64String($expected), [StringComparison]::Ordinal)) {
        throw "the candidate's image build task ($script:VLiteS8ImageBuildTaskPath) is not the BuildKit task; the run refuses"
    }
}

function Get-VLiteS8ImageShowArguments($Plan) {
    return @('acr', 'repository', 'show', '--name', $Plan.image.registryName, '--image', "$($Plan.image.repository):$($Plan.image.tag)",
        '--subscription', $script:VLiteS8Subscription, '--output', 'json')
}

function Get-VLiteS8ImageHashArguments($Plan, [string]$Task) {
    return @('acr', 'run', '--registry', $Plan.image.registryName, '--subscription', $script:VLiteS8Subscription,
        '--platform', 'linux/amd64', '--timeout', '600', '--no-logs', '--output', 'json', '--file', $Task, '/dev/null')
}

function Get-VLiteS8ImageHashLogArguments($Plan, [string]$RunId) {
    return @('acr', 'task', 'logs', '--registry', $Plan.image.registryName, '--run-id', $RunId,
        '--subscription', $script:VLiteS8Subscription)
}

# Batch 72c, the coordinator's ruling 2 (2026-12-07, ACR trial cc5): az acr task logs can exit 0 before the run's log is
# whole. cc5's first read printed nothing, and a read seconds later held the marker. ACR ends a run's log with its whole
# line 'Run ID: <run ID> was successful after <duration>' (the trial's 3s, 5s and 6s; cc1's failure ended 'failed after
# 41m54s'), so each log read is repeated, bounded, until that line is there, and only a complete log is parsed. A logs
# command that fails refuses at once, and a run that did not succeed refuses before its log is read. The suites replace
# the sleep. Batch 73 (the coordinator's ruling after go-1b, 2026-12-08) widened the bound from 6 reads 10 seconds apart
# to 12 reads 15 seconds apart: go-1b's two logs were complete on the first read, 23 to 25 seconds after their runs
# ended, but the 72c trial needed about 2m20s after its run's end, at or past the old window. Reading still stops at the
# first complete log, and a log that never completes refuses after about 4.5 minutes instead of a rebuilt image.
$script:VLiteS8TaskLogReads = 12
$script:VLiteS8TaskLogDelaySeconds = 15
$script:VLiteS8TaskLogSleep = { param($Seconds) Start-Sleep -Seconds $Seconds }
$script:VLiteS8TaskLogIncomplete = 'az acr task logs did not return the run''s complete log in 12 reads, 15 seconds apart; the run refuses'
$script:VLiteS8TaskLogWhen = 'until the log holds the run''s whole line "Run ID: <run ID> was successful after <duration>": again 15 seconds later, at most 12 reads; a log that never completes refuses'

function Test-VLiteS8TaskLogComplete([string]$Log, [string]$RunId) {
    # The whole line, ordinal and anchored, naming this run; the duration as ACR prints it (6s, 41m54s, 1h2m3s).
    $complete = '\ARun ID: ' + [regex]::Escape($RunId) + ' was successful after (?:[0-9]+h)?(?:[0-9]+m)?[0-9]+s\z'
    foreach ($line in ($Log -csplit '\r\n|\n|\r')) { if ($line -cmatch $complete) { return $true } }
    return $false
}

function Read-VLiteS8CompleteTaskLog([scriptblock]$Runner, $Plan, [string]$RunId, [string]$Repository) {
    # The run's raw log (BuildStep trims stdout, so a whitespace-wrapped marker still refuses), from the first read that
    # holds the completion line: at most VLiteS8TaskLogReads reads, VLiteS8TaskLogDelaySeconds apart.
    for ($read = 1; $read -le [int]$script:VLiteS8TaskLogReads; $read++) {
        if ($read -gt 1) { & $script:VLiteS8TaskLogSleep $script:VLiteS8TaskLogDelaySeconds }
        $captured = @{}
        $logRunner = {
            param($File, $Arguments, $WorkingDirectory, $Unset)
            $output = & $Runner $File $Arguments $WorkingDirectory $Unset
            $captured.log = $output.Stdout
            return $output
        }.GetNewClosure()
        $null = Invoke-VLiteS8BuildStep $logRunner 'az' (Get-VLiteS8ImageHashLogArguments $Plan $RunId) $Repository @() 'az acr task logs'
        $log = [string]$captured.log
        if (Test-VLiteS8TaskLogComplete $log $RunId) { return $log }
    }
    throw $script:VLiteS8TaskLogIncomplete
}

function ConvertFrom-VLiteS8AzOutput([string]$Text, [string]$Label) {
    try { $value = ConvertFrom-VLiteS8Json $Text } catch { throw "$Label returned no JSON object" }
    if ($value -isnot [Collections.IDictionary]) { throw "$Label returned no JSON object" }
    return $value
}

function Invoke-VLiteS8ImageBuild {
    # The image from a byte-exact worktree of candidateSha. Returns the ACR run ID, the digest read
    # back from the registry and the build time; the worktree is removed whatever happens.
    param($Plan, [string]$Repository = $script:VLiteS8Repo, [string]$BuildRoot = [IO.Path]::GetTempPath(),
        [scriptblock]$Runner = $script:VLiteS8BuildRunner, [scriptblock]$Remove = { param($Path) [IO.Directory]::Delete($Path, $true) })
    $buildDir = Get-VLiteS8CandidateBuildDirectory $Plan.runId $BuildRoot @($Repository)
    $worktree = Join-Path $buildDir 'worktree'
    $candidate = $Plan.image.candidateSha
    $null = [IO.Directory]::CreateDirectory($buildDir)
    $added = $false
    $refusal = $null
    try {
        Add-VLiteS8CandidateWorktree $Repository $worktree $candidate $Runner
        $added = $true
        Assert-VLiteS8CandidateWorktree $worktree $candidate $Runner
        Assert-VLiteS8ImageBuildTask $Plan $worktree
        $run = ConvertFrom-VLiteS8AzOutput (Invoke-VLiteS8BuildStep $Runner 'az' (Get-VLiteS8ImageBuildArguments $Plan $worktree) `
            $worktree @() 'the image build (az acr run)') 'the image build (az acr run)'
        if ($run.runId -isnot [string] -or $run.runId -cnotmatch '\A[A-Za-z0-9]{1,32}\z' -or (-not [string]::Equals($run.status, 'Succeeded', [StringComparison]::Ordinal))) {
            throw "the image build (az acr run) did not succeed (run $($run.runId), status $($run.status)); the run refuses"
        }
        $shown = ConvertFrom-VLiteS8AzOutput (Invoke-VLiteS8BuildStep $Runner 'az' (Get-VLiteS8ImageShowArguments $Plan) `
            $Repository @() 'az acr repository show') 'az acr repository show'
        if ($shown.digest -isnot [string] -or $shown.digest -cnotmatch '\Asha256:[0-9a-f]{64}\z') {
            throw 'the registry returned no image digest; the run refuses'
        }
        # The run's own output image must be the one the registry shows: nothing else was pushed.
        # az 2.94.0 prints the polled Run flat (azure.mgmt.containerregistrytasks Run through
        # azure-cli's todict): runId, status and outputImages[{registry, repository, tag, digest}].
        $images = @($run.outputImages)
        if ($run.outputImages -isnot [array] -or $images.Count -ne 1 -or $images[0] -isnot [Collections.IDictionary] -or
            # The registry is a DNS host name, so only its case may differ; repository, tag and digest are exact.
            (-not [string]::Equals($images[0].registry, $Plan.image.loginServer, [StringComparison]::OrdinalIgnoreCase)) -or
            (-not [string]::Equals($images[0].repository, $Plan.image.repository, [StringComparison]::Ordinal)) -or
            (-not [string]::Equals($images[0].tag, $Plan.image.tag, [StringComparison]::Ordinal)) -or (-not [string]::Equals($images[0].digest, $shown.digest, [StringComparison]::Ordinal))) {
            throw 'the build run did not push exactly the shown image; the run refuses'
        }
        $builtAt = [DateTimeOffset]::UtcNow.ToString('o')
        $taskPath = Join-Path $buildDir 'binary-hash.yaml'
        $task = Get-VLiteS8BinaryHashTask -Registry $Plan.image.registryName -Repository $Plan.image.repository -Digest $shown.digest
        Write-VLiteS8NewFile $taskPath ([Text.UTF8Encoding]::new($false).GetBytes($task))
        $hashRun = ConvertFrom-VLiteS8AzOutput (Invoke-VLiteS8BuildStep $Runner 'az' (Get-VLiteS8ImageHashArguments $Plan $taskPath) `
            $Repository @() 'az acr run') 'az acr run'
        if ($hashRun.runId -isnot [string] -or $hashRun.runId -cnotmatch '\A[A-Za-z0-9]{1,32}\z' -or
            [string]::Equals($hashRun.runId, $run.runId, [StringComparison]::Ordinal)) {
            throw 'binary hash run ID malformed or equals buildRunId'
        }
        # Only a run that succeeded has a complete log to wait for; then only that complete log is parsed.
        if (-not [string]::Equals($hashRun.status, 'Succeeded', [StringComparison]::Ordinal)) {
            throw 's8_capacity_refused: binary hash run status'
        }
        $log = Read-VLiteS8CompleteTaskLog $Runner $Plan $hashRun.runId $Repository
        $binaryHash = Read-VLiteS8BinaryHash -Status $hashRun.status -Log $log
        $result = [ordered]@{ buildRunId = $run.runId; digest = $shown.digest; builtAt = $builtAt
            binary_sha256 = $binaryHash; binary_run_id = $hashRun.runId }
    } catch {
        $refusal = $_.Exception.Message
        throw
    } finally {
        $problem = Get-VLiteS8CandidateCleanupProblem $Repository $worktree $buildDir $added $Runner $Remove
        if ($problem) {
            if ($refusal) { $problem = "$refusal; $problem" }
            throw $problem
        }
    }
    return $result
}

function New-VLiteS8ImageReceipt($Plan, $Intent, $Build, [string]$BaselineSha256) {
    $receipt = [ordered]@{ schema = $script:VLiteS8ImageReceiptSchema; runId = $Plan.runId; candidateSha = $Plan.image.candidateSha
        registryId = $Plan.image.registryId; loginServer = $Plan.image.loginServer; repository = $Plan.image.repository
        tag = $Plan.image.tag; digest = $Build.digest; platform = $Plan.image.platform; dockerfile = $Plan.image.dockerfile
        target = $Plan.image.target; buildArgs = @($Plan.image.buildArgs); buildRunId = $Build.buildRunId; builtAt = $Build.builtAt
        phase1PlanSha256 = $Plan.planSha256; registryOperationId = $Intent.operationId
        registryBodySha256 = $Intent.desiredBodySha256; registryTags = $Intent.tagsExpected; baselineSha256 = $BaselineSha256
        binary_sha256 = $Build.binary_sha256; binary_run_id = $Build.binary_run_id }
    Assert-VLiteS8ImageReceiptProfile $receipt
    return $receipt
}

function Assert-VLiteS8ImageReceiptProfile($Value) {
    if ($Value -is [string]) {
        if ($Value.Length -gt 4096 -or $Value -cmatch '[^\x20-\x7e]') { throw 'image receipt outside restricted profile' }
    } elseif ($Value -is [Collections.IDictionary]) {
        foreach ($key in $Value.Keys) {
            if ($key -isnot [string]) { throw 'image receipt outside restricted profile' }
            Assert-VLiteS8ImageReceiptProfile $key
            Assert-VLiteS8ImageReceiptProfile $Value[$key]
        }
    } elseif ($Value -is [array]) {
        foreach ($item in $Value) { Assert-VLiteS8ImageReceiptProfile $item }
    } else { throw 'image receipt outside restricted profile' }
}

function ConvertTo-VLiteS8ImageReceiptBytes($Receipt) {
    Assert-VLiteS8ImageReceiptProfile $Receipt
    return ,([Text.UTF8Encoding]::new($false).GetBytes((ConvertTo-VLiteS8Canonical $Receipt)))
}

function Invoke-VLiteS8ImagePhase {
    # Phase 1, offline-testable: the transport and runner are injected. Returns the plan, ledger,
    # baseline hash, receipt and the help's hash and run ID. -Mode Image (Invoke-VLiteS8ImageMode) calls it under the
    # go for Image, with -AttestExclusiveResourceGroup, which the plan and so the ACR's ledger records then carry
    # (rehearsal ruling 6). Pre-go lane 1, F1: without a runner, its az commands run through New-VLiteS8ImageRunner,
    # which checks the go for Image at the candidate itself; the plain runner runs no az.
    param($Inputs, [Collections.IDictionary]$LocalState, [scriptblock]$Transport, [string]$LedgerPath,
        [string]$BaselinePath, [string]$ReceiptPath, [string]$HelpPath, [string]$Repository = $script:VLiteS8Repo,
        [string]$BuildRoot = [IO.Path]::GetTempPath(), [scriptblock]$Runner = $null,
        [scriptblock]$Remove = { param($Path) [IO.Directory]::Delete($Path, $true) }, [switch]$AttestExclusiveResourceGroup)
    $validation = Test-VLiteS8ImageInputs $Inputs $LocalState
    if (-not $validation.Valid) { throw ($validation.Reasons -join '; ') }
    $plan = New-VLiteS8ImagePlan $Inputs
    if ($null -eq $Runner) { $Runner = New-VLiteS8ImageRunner ([string]$plan.image.candidateSha) }
    if ($AttestExclusiveResourceGroup) { $plan.exclusiveResourceGroup = $true }
    $outputs = @{}
    foreach ($pair in @(@('ledger', $LedgerPath), @('baseline', $BaselinePath), @('image receipt', $ReceiptPath), @('image help', $HelpPath))) {
        $outputs[$pair[0]] = Assert-VLiteS8ExternalPath $pair[1] $pair[0]
        if (Test-Path -LiteralPath $outputs[$pair[0]]) { throw "the $($pair[0]) file already exists; phase 1 never replaces one" }
    }
    # The run's one baseline, before its first create (decision 20e).
    $baselineSha256 = Save-VLiteS8Baseline $outputs.baseline $plan (Read-VLiteS8Baseline $plan $Transport)
    $ledger = [Collections.Generic.List[object]]::new()
    $intent = Invoke-VLiteS8Create $plan $ledger $plan.resources[0] $Transport (New-VLiteS8LedgerWriter $outputs.ledger)
    $build = Invoke-VLiteS8ImageBuild $plan $Repository $BuildRoot $Runner $Remove
    $receipt = New-VLiteS8ImageReceipt $plan $intent $build $baselineSha256
    $bytes = ConvertTo-VLiteS8ImageReceiptBytes $receipt
    Write-VLiteS8NewFile $outputs['image receipt'] $bytes
    # Rehearsal ruling 9: the help of the receipt's digest, after the receipt, so a refusal leaves the receipt.
    $help = Invoke-VLiteS8ImageHelp $plan $receipt.digest @($build.buildRunId, $build.binary_run_id) $Repository $BuildRoot $Runner $Remove
    Write-VLiteS8NewFile $outputs['image help'] $help.bytes
    return @{ plan = $plan; ledger = $ledger; baselineSha256 = $baselineSha256; receipt = $receipt
        receiptSha256 = (Get-VLiteS8Sha256 $bytes); helpSha256 = $help.sha256; helpRunId = $help.help_run_id
        reference = "$($plan.image.loginServer)/$($plan.image.repository)@$($build.digest)" }
}
