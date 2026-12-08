#Requires -Version 5.1
<#
s8-image-help.ps1 (rehearsal ruling 9), offline: the help task, the raw log's reading, the capture with a fake runner,
and phase 1's printed help commands with their scope. Phase 1's end-to-end wiring (the help file written create-only
after the receipt) runs in qualify-disposable-writer.test.ps1, over the fake ARM.
-ModuleOverride loads another copy of the module over the real one (the mutants and -RedFirst); -Mutants runs the
in-file mutants HM01-HM24 and the comment-only control HM00, each in its own process.
#>
param(
    [switch]$Mutants,
    [string[]]$MutantIds = @(),
    [switch]$RedFirst,
    [string]$ModuleOverride = ''
)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 's8-az-guard.test-helper.ps1')
$azGuard = Enter-VLiteS8AzGuard
. (Join-Path $PSScriptRoot 'qualify-disposable-writer.ps1')
if ($ModuleOverride) { . $ModuleOverride }
# Batch 72c: a run's log is read again 15 seconds later until it is complete; offline each wait is recorded, never slept.
$script:TaskLogSleeps = [Collections.Generic.List[object]]::new()
$script:VLiteS8TaskLogSleep = { param($Seconds) $script:TaskLogSleeps.Add($Seconds) }
$script:Checks = 0
$script:Scratch = Join-Path ([IO.Path]::GetTempPath()) ('vlite-s8ih-' + [guid]::NewGuid().ToString('N').Substring(0, 8))
$null = [IO.Directory]::CreateDirectory($script:Scratch)

function Assert($Value, [string]$Message) {
    $script:Checks++
    if (-not $Value) { throw "ASSERT $Message" }
}
function Same($Actual, $Expected, [string]$Message) {
    Assert ([string]::Equals([string]$Actual, [string]$Expected, [StringComparison]::Ordinal)) "$Message (got '$Actual', expected '$Expected')"
}
function Get-Failure([scriptblock]$Action) {
    try { $null = & $Action } catch { return $_.Exception.Message }
    return ''
}
function Refuses([scriptblock]$Action, [string]$Expected, [string]$Label) {
    Same (Get-Failure $Action) $Expected "$Label must refuse exactly"
}
function Succeeds([scriptblock]$Action, [string]$Label) {
    # A happy path that throws is a behavioural failure, never an infrastructure one.
    try { return (& $Action) } catch { Assert $false "$Label threw: $($_.Exception.Message)" }
}
function Hash([byte[]]$Bytes) {
    $sha = [Security.Cryptography.SHA256]::Create()
    try { return [BitConverter]::ToString($sha.ComputeHash($Bytes)).Replace('-', '').ToLowerInvariant() } finally { $sha.Dispose() }
}
function SameBytes([byte[]]$Left, [byte[]]$Right) { return ($Left.Length -eq $Right.Length -and [Linq.Enumerable]::SequenceEqual($Left, $Right)) }
function Copy-Doc($Value) { ConvertFrom-VLiteS8Json ($Value | ConvertTo-Json -Depth 50) }

$runId = '5e7a1c0d9b2f'
$registry = "vhas8${runId}acr"
$digest = 'sha256:' + ('d1' * 32)
$sub = $script:VLiteS8Subscription
$plan = @{ phase = 'image'; runId = $runId; image = @{ registryName = $registry; repository = 'vlite-s8' } }
# The task, written out independently of the module: the server binary's --help between split markers, by digest.
$expectedTask = "version: v1.1.0`nsteps:`n  - cmd: >-`n      $registry.azurecr.io/vlite-s8@$digest -c " +
    "'set -eu; printf ""%s%s\n"" VLITE_S8_ HELP_BEGIN; /usr/local/bin/vlite-server --help; printf ""%s%s\n"" VLITE_S8_ HELP_END'`n    entryPoint: sh`n"
$helpLines = @("usage: vlite-server <database-path> [--serve-mode writer|gateway] $script:VLiteS8HelpLine [--gateway-trust-file <path>]",
    'vlite-server --help (only as the sole argument): print this text and exit without reading the environment or opening, creating or locking anything',
    ('server flags: ' + ($script:VLiteS8Flags -join ' ')))
$expectedHelp = ($helpLines -join "`n") + "`n"
function New-Log([string[]]$Help = $helpLines, [string]$NewLine = "`n", [string]$Begin = 'VLITE_S8_HELP_BEGIN', [string]$End = 'VLITE_S8_HELP_END',
    [string[]]$Completion = @('Run ID: cb3 was successful after 10s')) {
    $lines = @('2026/12/05 10:00:00 Alias support enabled for version >= 1.1.0, please see https://aka.ms/acr/tasks/task-aliases for more information.',
        "2026/12/05 10:00:01 Logging in to registry: $registry.azurecr.io",
        "2026/12/05 10:00:02 Executing step ID: acb_step_0. Timeout(sec): 600, Working directory: '', Network: 'acb_default_network'",
        "Unable to find image '$registry.azurecr.io/vlite-s8@$digest' locally",
        ("4f4fb700ef54: Pulling fs layer" + "`r" + '4f4fb700ef54: Download complete' + "`r" + '4f4fb700ef54: Pull complete'),
        "Status: Downloaded newer image for $registry.azurecr.io/vlite-s8@$digest",
        $Begin) + $Help + @($End,
        '2026/12/05 10:00:10 Successfully executed container: acb_step_0',
        '2026/12/05 10:00:10 Step ID: acb_step_0 marked as successful (elapsed time in seconds: 8.000000)') + $Completion
    return (($lines -join $NewLine) + $NewLine)
}

$script:Calls = [Collections.Generic.List[object]]::new()
$script:Change = @{}
$script:HelpLog = New-Log
# Batch 72c: -Logs gives one log per read, in order, the last repeated; a read past twice the bound throws.
$script:HelpLogs = $null
$script:HelpLogReads = 0
$runner = {
    param([string]$File, [string[]]$Arguments, [string]$WorkingDirectory, [string[]]$Unset)
    $line = "$File $($Arguments -join ' ')"
    $task = $null
    if ($line.StartsWith('az acr run ', [StringComparison]::Ordinal)) {
        $path = Get-VLiteS8ArgumentValue $Arguments '--file'
        $task = @{ path = $path; bytes = [IO.File]::ReadAllBytes($path) }
    }
    $script:Calls.Add(@{ line = $line; directory = $WorkingDirectory; unset = @($Unset); task = $task })
    foreach ($pattern in @($script:Change.Keys)) {
        if ($line -clike $pattern) {
            $change = $script:Change[$pattern]
            if ($change -is [scriptblock]) { return (& $change $Arguments) }
            return $change
        }
    }
    if ($line -clike 'az acr run *') { return @{ ExitCode = 0; Stdout = '{"runId":"cb3","status":"Succeeded"}'; Stderr = 'WARNING: Queued a run with ID: cb3' } }
    if ($line -clike 'az acr task logs *') {
        $script:HelpLogReads++
        if ($script:HelpLogReads -gt 24) { throw 'the help log was read past twice its bound' }
        $log = if ($null -ne $script:HelpLogs) { $script:HelpLogs[[Math]::Min($script:HelpLogReads, $script:HelpLogs.Count) - 1] } else { $script:HelpLog }
        return @{ ExitCode = 0; Stdout = $log; Stderr = '' }
    }
    throw "unexpected command: $line"
}
$buildRoot = Join-Path $script:Scratch 'build'
$null = [IO.Directory]::CreateDirectory($buildRoot)
function Invoke-Help([hashtable]$Change = @{}, [hashtable]$Parameters = @{}, [object[]]$Logs = $null) {
    $script:Change = $Change
    $script:Calls.Clear()
    $script:HelpLogs = $Logs
    $script:HelpLogReads = 0
    $script:TaskLogSleeps.Clear()
    $arguments = @{ Plan = $plan; Digest = $digest; OtherRunIds = @('ca7', 'cb2'); Repository = $script:VLiteS8Repo; BuildRoot = $buildRoot; Runner = $runner }
    foreach ($key in @($Parameters.Keys)) { $arguments[$key] = $Parameters[$key] }
    Invoke-VLiteS8ImageHelp @arguments
}
function Get-Left { return @(Get-ChildItem -LiteralPath $buildRoot -Force) }
function Clear-Left { foreach ($item in Get-Left) { [IO.Directory]::Delete($item.FullName, $true) } }

try {
    # The task: exactly the binary's help between split markers, by the receipt's digest, never a tag.
    $task = Succeeds { Get-VLiteS8ImageHelpTask $registry 'vlite-s8' $digest } 'the help task'
    Same $task $expectedTask 'The help task is not the server binary''s --help by digest, between split markers'
    Assert (-not $task.Contains('VLITE_S8_HELP_BEGIN') -and -not $task.Contains('VLITE_S8_HELP_END')) 'The help task holds a whole marker, which an echo could forge'
    foreach ($case in @(
        @('vhs8', 'vlite-s8', $digest, 'registry grammar'), @('vhas8-acr', 'vlite-s8', $digest, 'registry grammar'),
        @($registry, 'Vlite-s8', $digest, 'repository grammar'), @($registry, 'vlite-s8:latest', $digest, 'repository grammar'), @($registry, '', $digest, 'repository grammar'),
        @($registry, 'vlite-s8', ('sha256:' + ('D1' * 32)), 'digest grammar'), @($registry, 'vlite-s8', ('d1' * 20), 'digest grammar'),
        @($registry, 'vlite-s8', ('sha256:' + ('d1' * 31) + 'd'), 'digest grammar'), @($registry, 'vlite-s8', 'latest', 'digest grammar'))) {
        Refuses { Get-VLiteS8ImageHelpTask $case[0] $case[1] $case[2] } "s8_image_help_refused: $($case[3])" "The help task ($($case[0]) $($case[1]) $($case[2]))"
    }
    $savedCommand = $script:VLiteS8ServerCommand
    foreach ($command in @('vlite-server', '/usr/local/bin/vlite-server --x', "/usr/local/bin/vlite'server", '')) {
        $script:VLiteS8ServerCommand = $command
        Refuses { Get-VLiteS8ImageHelpTask $registry 'vlite-s8' $digest } 's8_image_help_refused: server command' "The help task with the server command '$command'"
    }
    $script:VLiteS8ServerCommand = $savedCommand

    # The raw log: the help is the lines between one whole begin and one whole end line, whatever the line endings.
    foreach ($newLine in "`n", "`r`n", "`r") {
        Same (Succeeds { Read-VLiteS8ImageHelp 'Succeeded' (New-Log -NewLine $newLine) } 'the help log') $expectedHelp "The help read from a log with $([int][char]$newLine[0]) line endings"
    }
    Assert ($expectedHelp.Contains($script:VLiteS8HelpLine) -and @($script:VLiteS8Flags | Where-Object { -not $expectedHelp.Contains($_) }).Count -eq 0) 'The fixture help does not carry what G2 checks'
    # An echoed task (its split markers) is not a marker; blank and padded lines inside the help are kept.
    $echoed = (New-Log) + $expectedTask
    Same (Succeeds { Read-VLiteS8ImageHelp 'Succeeded' $echoed } 'an echoed task') $expectedHelp 'An echoed task changed the help'
    Same (Succeeds { Read-VLiteS8ImageHelp 'Succeeded' (New-Log -Help @('a', '', ' b ', '~')) } 'blank lines') "a`n`n b `n~`n" 'The help lost a blank or padded line'
    foreach ($status in @('Failed', 'succeeded', 'Succeeded ', ('Succeeded' + [char]0xfeff), '', $null)) {
        Refuses { Read-VLiteS8ImageHelp $status (New-Log) } 's8_image_help_refused: help run status' "The help with the run status '$status'"
    }
    $markers = 's8_image_help_refused: help markers'
    foreach ($case in @(
        @('no begin', (New-Log -Begin 'started')), @('no end', (New-Log -End 'done')),
        @('two begins', (New-Log -Help (@('VLITE_S8_HELP_BEGIN') + $helpLines))), @('two ends', (New-Log -Help ($helpLines + @('VLITE_S8_HELP_END')))),
        @('a help line holding the begin marker', (New-Log -Help (@('see VLITE_S8_HELP_BEGIN') + $helpLines))),
        @('a space-prefixed begin', (New-Log -Begin ' VLITE_S8_HELP_BEGIN')), @('a space-suffixed end', (New-Log -End 'VLITE_S8_HELP_END ')),
        @('a longer begin', (New-Log -Begin 'VLITE_S8_HELP_BEGINS')), @('a lowercase end', (New-Log -End 'vlite_s8_help_end')),
        @('the end before the begin', ((New-Log -Begin 'VLITE_S8_HELP_END' -End 'VLITE_S8_HELP_BEGIN'))),
        @('no log', ''), @('a log of one line', 'VLITE_S8_HELP_BEGIN'))) {
        Refuses { Read-VLiteS8ImageHelp 'Succeeded' $case[1] } $markers "The help log with $($case[0])"
    }
    foreach ($case in @(@('adjacent markers', @()), @('only blank lines', @('', '')))) {
        Refuses { Read-VLiteS8ImageHelp 'Succeeded' (New-Log -Help $case[1]) } 's8_image_help_refused: empty help' "The help log with $($case[0])"
    }
    foreach ($bad in @("a`tb", ('a' + [char]0x1b + '[0m'), ([string][char]0xfeff + 'usage'), ('caf' + [char]0xe9), ('x' + [char]0x7f), ('x' + [char]0))) {
        Refuses { Read-VLiteS8ImageHelp 'Succeeded' (New-Log -Help @('usage', $bad)) } 's8_image_help_refused: help text is not printable ASCII' "The help line '$bad'"
    }
    # At most 64 KiB, its final LF included.
    $line = 'x' * 1023
    $exact = Succeeds { Read-VLiteS8ImageHelp 'Succeeded' (New-Log -Help @(for ($i = 0; $i -lt 64; $i++) { $line })) } 'a 64 KiB help'
    Assert ($exact.Length -eq 65536) "A 64 KiB help was read as $($exact.Length) bytes"
    Refuses { Read-VLiteS8ImageHelp 'Succeeded' (New-Log -Help (@(for ($i = 0; $i -lt 63; $i++) { $line }) + @($line + 'x'))) } 's8_image_help_refused: help over 64 KiB' 'A help one byte over 64 KiB'

    # The capture: the task in a fresh private directory outside the checkout, its run, its raw log, nothing left.
    $result = Succeeds { Invoke-Help } 'the help capture'
    $taskPath = $script:Calls[0].task.path
    $expectedLines = @(
        "az acr run --registry $registry --subscription $sub --platform linux/amd64 --timeout 600 --no-logs --output json --file $taskPath /dev/null",
        "az acr task logs --registry $registry --run-id cb3 --subscription $sub")
    Same ((@($script:Calls | ForEach-Object { $_.line })) -join "`n") ($expectedLines -join "`n") 'The help capture ran other commands'
    Assert (@($script:Calls | Where-Object { -not [string]::Equals($_.directory, $script:VLiteS8Repo, [StringComparison]::Ordinal) -or @($_.unset).Count -gt 0 }).Count -eq 0) 'The help capture ran outside the checkout root or cleared variables'
    Same (Split-Path -Leaf $taskPath) 'image-help.yaml' 'The help task file name'
    Assert ([string]::Equals((Split-Path -Parent (Split-Path -Parent $taskPath)), $buildRoot, [StringComparison]::Ordinal) -and
        (Split-Path -Leaf (Split-Path -Parent $taskPath)) -cmatch "\Avlite-s8-help-$runId-[0-9a-f]{32}\z") "The help task is not in a fresh run-owned directory: $taskPath"
    Assert (SameBytes $script:Calls[0].task.bytes ([Text.UTF8Encoding]::new($false).GetBytes($expectedTask))) 'The help task file is not the task, UTF-8 without BOM, LF only'
    Assert ((Get-Left).Count -eq 0) 'The help capture left its directory'
    Same ((@($result.Keys)) -join ',') 'help_run_id,sha256,bytes' 'The help result''s members'
    Same $result.help_run_id 'cb3' 'The help run ID'
    $expectedBytes = [Text.Encoding]::ASCII.GetBytes($expectedHelp)
    Assert (SameBytes $result.bytes $expectedBytes) 'The help bytes are not the help, LF-joined with a final LF'
    Same $result.sha256 (Hash $expectedBytes) 'The help SHA-256'
    $again = Succeeds { Invoke-Help } 'a second help capture'
    Assert (-not [string]::Equals($script:Calls[0].task.path, $taskPath, [StringComparison]::Ordinal) -and (SameBytes $again.bytes $expectedBytes)) 'A second capture reused the directory'
    # Batch 72c, the coordinator's ruling 2 (ACR trial cc5: the first az acr task logs printed nothing, exit 0): the help's
    # log is read again, 15 seconds later and at most 12 times (batch 73: the bound widened from 6 reads 10 seconds apart,
    # after go-1b), until it holds the run's whole completion line, and only that complete log is parsed. Every case is
    # recorded before the one assertion, so a run against the pre-change module lists each one it fails.
    $logRead = "az acr task logs --registry $registry --run-id cb3 --subscription $sub"
    $notRead = [Collections.Generic.List[string]]::new()
    foreach ($case in @(
            @('an empty first read, then the complete log', @('', (New-Log)), '', 2),
            @('a help without the completion line, then the complete log', @((New-Log -Help @('stale help') -Completion @()), (New-Log)), '', 2),
            @('eleven incomplete reads, then the complete log on read 12', (@(for ($i = 1; $i -lt 12; $i++) { New-Log -Completion @() }) + @(New-Log)), '', 12),
            @('a help that never completes', @(, (New-Log -Completion @())), 'az acr task logs did not return the run''s complete log in 12 reads, 15 seconds apart; the run refuses', 12))) {
        $outcome = $null
        $refusal = Get-Failure { $script:Outcome = Invoke-Help -Logs $case[1] }
        if ($refusal -ceq '') { $outcome = $script:Outcome }
        $sleeps = @($script:TaskLogSleeps) -join ','
        $wanted = @(for ($i = 1; $i -lt $case[3]; $i++) { '15' }) -join ','
        $reads = @($script:Calls | Select-Object -Skip 1 | Where-Object { [string]::Equals($_.line, $logRead, [StringComparison]::Ordinal) }).Count
        if (-not [string]::Equals($refusal, $case[2], [StringComparison]::Ordinal) -or $script:HelpLogReads -ne $case[3] -or $reads -ne $case[3] -or
            $script:Calls.Count -ne $case[3] + 1 -or -not [string]::Equals($sleeps, $wanted, [StringComparison]::Ordinal) -or (Get-Left).Count -gt 0 -or
            ($case[2] -ceq '' -and -not ($null -ne $outcome -and (SameBytes $outcome.bytes $expectedBytes)))) {
            $notRead.Add("$($case[0]): $($script:HelpLogReads) reads, sleeps [$sleeps], refusal '$refusal'")
        }
        Clear-Left
    }
    Assert ($notRead.Count -eq 0) "The help's log is not read until it is complete: $($notRead -join ' || ')"
    # The log is read raw: whitespace around a marker at the log's very start or very end refuses.
    foreach ($log in @((' VLITE_S8_HELP_BEGIN' + "`n" + ($helpLines -join "`n") + "`nVLITE_S8_HELP_END`nRun ID: cb3 was successful after 10s"),
            ("Run ID: cb3 was successful after 10s`nVLITE_S8_HELP_BEGIN`n" + ($helpLines -join "`n") + "`nVLITE_S8_HELP_END "))) {
        $script:HelpLog = $log
        Refuses { Invoke-Help } $markers 'A whitespace-wrapped marker at the edge of the raw log'
    }
    $script:HelpLog = New-Log
    Assert ((Get-Left).Count -eq 0) 'A refused capture left its directory'
    # Refusals before any command: another phase's plan, a directory in the checkout, a malformed digest.
    $runPlan = @{ phase = 'run'; runId = $runId; image = $plan.image }
    foreach ($case in @(
        @('another phase''s plan', @{ Plan = $runPlan }, 's8_image_help_refused: not a phase-1 plan'),
        @('no plan', @{ Plan = $null }, 's8_image_help_refused: not a phase-1 plan'),
        @('a directory in the checkout', @{ BuildRoot = $PSScriptRoot }, 's8_image_help_refused: the help task directory must be outside the checkout'),
        @('a tag for the digest', @{ Digest = 'c4f1d00dc4f1d00dc4f1d00dc4f1d00dc4f1d00d' }, 's8_image_help_refused: digest grammar'))) {
        Refuses { Invoke-Help @{} $case[1] } $case[2] "The help capture with $($case[0])"
        Assert ($script:Calls.Count -eq 0 -and (Get-Left).Count -eq 0) "The help capture with $($case[0]) ran a command or made a directory"
    }
    # Refusals after the task is written: each removes the directory. Batch 72c: a run that did not succeed refuses before
    # its log is read.
    $idRefusal = 's8_image_help_refused: help run ID malformed or equals another phase-1 run'
    foreach ($case in @(
        @('a failed run command', @{ 'az acr run *' = @{ ExitCode = 3; Stdout = ''; Stderr = "line one`nERROR: fixture failure" } }, 'az acr run failed (exit 3); the run refuses: line one | ERROR: fixture failure', 1),
        @('run output that is not JSON', @{ 'az acr run *' = @{ ExitCode = 0; Stdout = 'Queued a run with ID: cb3'; Stderr = '' } }, 'az acr run returned no JSON object', 1),
        @('run output that is a list', @{ 'az acr run *' = @{ ExitCode = 0; Stdout = '[]'; Stderr = '' } }, 'az acr run returned no JSON object', 1),
        @('a malformed run ID', @{ 'az acr run *' = @{ ExitCode = 0; Stdout = '{"runId":"cb-3","status":"Succeeded"}'; Stderr = '' } }, $idRefusal, 1),
        @('an empty run ID', @{ 'az acr run *' = @{ ExitCode = 0; Stdout = '{"runId":"","status":"Succeeded"}'; Stderr = '' } }, $idRefusal, 1),
        @('a long run ID', @{ 'az acr run *' = @{ ExitCode = 0; Stdout = ('{"runId":"' + ('c' * 33) + '","status":"Succeeded"}'); Stderr = '' } }, $idRefusal, 1),
        @('a numeric run ID', @{ 'az acr run *' = @{ ExitCode = 0; Stdout = '{"runId":7,"status":"Succeeded"}'; Stderr = '' } }, $idRefusal, 1),
        @('the build''s run ID', @{ 'az acr run *' = @{ ExitCode = 0; Stdout = '{"runId":"ca7","status":"Succeeded"}'; Stderr = '' } }, $idRefusal, 1),
        @('the hash''s run ID', @{ 'az acr run *' = @{ ExitCode = 0; Stdout = '{"runId":"cb2","status":"Succeeded"}'; Stderr = '' } }, $idRefusal, 1),
        @('a failed logs command', @{ 'az acr task logs *' = @{ ExitCode = 3; Stdout = ''; Stderr = 'ERROR: run not found' } }, 'az acr task logs failed (exit 3); the run refuses: ERROR: run not found', 2),
        @('a failed run', @{ 'az acr run *' = @{ ExitCode = 0; Stdout = '{"runId":"cb3","status":"Failed"}'; Stderr = '' } }, 's8_image_help_refused: help run status', 1),
        @('a run without a status', @{ 'az acr run *' = @{ ExitCode = 0; Stdout = '{"runId":"cb3"}'; Stderr = '' } }, 's8_image_help_refused: help run status', 1),
        @('a log without the help', @{ 'az acr task logs *' = @{ ExitCode = 0; Stdout = 'Run ID: cb3 was successful after 10s'; Stderr = '' } }, $markers, 2))) {
        Refuses { Invoke-Help $case[1] } $case[2] "The help capture with $($case[0])"
        Assert ($script:Calls.Count -eq $case[3] -and (Get-Left).Count -eq 0) "The help capture with $($case[0]) ran $($script:Calls.Count) commands or left its directory"
    }
    # A directory that is not removed refuses, alone or after another refusal.
    $notRemoved = 's8_image_help_refused: the help task directory was not removed: '
    Refuses { Invoke-Help @{} @{ Remove = { param($Path) throw 'access denied' } } } ($notRemoved + 'access denied') 'A help directory whose removal fails'
    Assert ((Get-Left).Count -eq 1) 'A failed removal did not leave the directory'
    Clear-Left
    Refuses { Invoke-Help @{} @{ Remove = { param($Path) } } } ($notRemoved + 'it still exists') 'A help directory silently kept'
    Clear-Left
    Refuses { Invoke-Help @{ 'az acr run *' = @{ ExitCode = 0; Stdout = '{"runId":"cb3","status":"Failed"}'; Stderr = '' } } @{ Remove = { param($Path) throw 'access denied' } } } `
        ('s8_image_help_refused: help run status; ' + $notRemoved + 'access denied') 'A refused capture whose removal fails'
    Clear-Left

    # Phase 1's printed commands end with the help's two, after the build's cleanup; the scope admits them only for the
    # run ACR in the S8 subscription, in the image phase.
    $inputs = @{ schema = 's8-image-inputs'; version = 1; createdAt = [DateTimeOffset]::UtcNow.ToString('o'); runId = $runId
        candidateSha = ('c4f1d00d' * 5); harnessSha = ('c4f1d00d' * 5)
        infrastructure = @{ subscriptionId = $sub; resourceGroup = $script:VLiteS8Group; originals = $script:VLiteS8Originals
            managedGroupId = $script:VLiteS8ManagedGroupId; environmentId = $script:VLiteS8EnvironmentId } }
    $phase1 = New-VLiteS8ImagePlan $inputs
    $commands = Get-VLiteS8ImageCommands $phase1
    $tail = @($commands | Select-Object -Last 4 | ForEach-Object { "$($_.phase) $($_.step) $($_.method) $($_.file) $($_.purpose) $(@($_.arguments) -join ' ')" })
    Same ($tail -join "`n") (@("image image-build RUN git cleanup -C <repository> worktree remove --force <worktree>", 'image image-build RUN git cleanup -C <repository> worktree prune',
        "image image-help RUN az image-help acr run --registry $registry --subscription $sub --platform linux/amd64 --timeout 600 --no-logs --output json --file <image-help-task> /dev/null",
        "image image-help RUN az image-help-logs acr task logs --registry $registry --run-id <image-help-run-id> --subscription $sub") -join "`n") 'Phase 1''s command list does not end with the help''s two commands'
    Assert (@($commands | Where-Object { [string]::Equals($_.step, 'image-help', [StringComparison]::Ordinal) }).Count -eq 2) 'Phase 1 lists the help elsewhere too'
    $scoped = Get-Failure { Assert-VLiteS8CommandScope $phase1 $commands }
    Same $scoped '' 'The scope refused phase 1''s help commands'
    $helpCommands = @($commands | Select-Object -Last 2)
    $runPhase = Copy-Doc $phase1
    $runPhase.phase = 'run'
    $runPhase.logWorkspaceCustomerId = '3c9f2a7e-5b1d-4e8a-9f06-2d7b4c1e8a53'
    foreach ($command in $helpCommands) {
        Assert ((Get-Failure { Assert-VLiteS8CommandScope $runPhase @($command) }) -cmatch '\Athe command list runs az beyond the S8 subscription and the run ACR: ') "Phase 2 admits the help command $($command.purpose)"
        foreach ($swap in @(@('--registry', 'vhas8otherrunacr'), @('--subscription', '00000000-0000-4000-8000-000000000000'))) {
            $other = Copy-Doc $command
            $arguments = [string[]]@($other.arguments)
            $arguments[[Array]::IndexOf($arguments, $swap[0]) + 1] = $swap[1]
            $other.arguments = $arguments
            Assert ((Get-Failure { Assert-VLiteS8CommandScope $phase1 @($other) }) -cmatch '\Athe command list runs az beyond the S8 subscription and the run ACR: ') "The scope admits the help command $($command.purpose) with another $($swap[0])"
        }
    }
    if (-not ($Mutants -or $RedFirst)) { Exit-VLiteS8AzGuard $azGuard }
    Write-Output "s8-image-help: $script:Checks checks passed"
} catch {
    $message = $_.Exception.Message
    if ($message.StartsWith('ASSERT ', [StringComparison]::Ordinal)) { Write-Output "FAIL $message" } else { Write-Output "ERROR $message" }
    if ([IO.Directory]::Exists($script:Scratch)) { [IO.Directory]::Delete($script:Scratch, $true) }
    exit 1
}

function Invoke-Copy([string]$Module) {
    $shell = (Get-Process -Id $PID).Path
    $output = @(& $shell -NoProfile -NonInteractive -ExecutionPolicy Bypass -File $PSCommandPath -ModuleOverride $Module 2>&1 | ForEach-Object { [string]$_ })
    return @{ ExitCode = $LASTEXITCODE; Output = ($output -join "`n") }
}
try {
    if ($RedFirst) {
        # The API stub: the three functions exist and return nothing, so the suite must fail on behaviour.
        $stub = Join-Path $script:Scratch 'stub-s8-image-help.ps1'
        [IO.File]::WriteAllText($stub, "function Get-VLiteS8ImageHelpTask { }`nfunction Read-VLiteS8ImageHelp { }`nfunction Invoke-VLiteS8ImageHelp { }`n", [Text.UTF8Encoding]::new($false))
        $outcome = Invoke-Copy $stub
        Assert ($outcome.ExitCode -ne 0 -and $outcome.Output.Contains('FAIL ASSERT ')) "red first: the stub must fail an assertion: $($outcome.Output)"
        Write-Output "red first: the stub fails: $(@($outcome.Output.Split([char]10) | Where-Object { $_.StartsWith('FAIL ', [StringComparison]::Ordinal) })[0])"
    }
    if ($Mutants) {
        $module = Join-Path $PSScriptRoot 's8-image-help.ps1'
        $source = [IO.File]::ReadAllText($module)
        $changes = @(
            @('HM01', 'drop the run status check', "if (-not [string]::Equals(`$Status, 'Succeeded', [StringComparison]::Ordinal)) {", 'if ($false) {'),
            @('HM02', 'accept a begin line that only holds the marker', '-not [string]::Equals($lines[$begin[0]], $script:VLiteS8ImageHelpBegin, [StringComparison]::Ordinal) -or', '$false -or'),
            @('HM03', 'accept an end line that only holds the marker', '-not [string]::Equals($lines[$end[0]], $script:VLiteS8ImageHelpEnd, [StringComparison]::Ordinal)) {', '$false) {'),
            @('HM04', 'accept two begin markers', '$begin.Count -ne 1', '$begin.Count -lt 1'),
            @('HM05', 'accept two end markers', '$end.Count -ne 1', '$end.Count -lt 1'),
            @('HM06', 'drop the marker order check', '[int]$end[0] -le [int]$begin[0] -or', '$false -or'),
            @('HM07', 'drop the printable ASCII check', "if (`$lines[`$i] -cmatch '[^\x20-\x7e]') {", 'if ($false) {'),
            @('HM08', 'accept an empty help', 'if ($nonempty -eq 0) {', 'if ($false) {'),
            @('HM09', 'allow one byte over 64 KiB', '$script:VLiteS8ImageHelpMaxBytes = 65536', '$script:VLiteS8ImageHelpMaxBytes = 65537'),
            @('HM10', 'drop the final LF', '$text = ($help -join "`n") + "`n"', '$text = ($help -join "`n")'),
            @('HM11', 'join the help with CRLF', '$text = ($help -join "`n") + "`n"', '$text = ($help -join "`r`n") + "`n"'),
            @('HM12', 'print whole markers in the task', '''set -eu; printf "%s%s\n" VLITE_S8_ HELP_BEGIN; ''', '''set -eu; printf "%s\n" VLITE_S8_HELP_BEGIN; '''),
            @('HM13', 'name the image by a tag', '$image = "$Registry.azurecr.io/$Repository@$Digest"', '$image = "$Registry.azurecr.io/${Repository}:latest"'),
            @('HM14', 'allow another phase-1 run''s ID', '[Array]::IndexOf([string[]]@($OtherRunIds), [string]$run.runId) -ge 0', '$false'),
            @('HM15', 'loosen the run ID grammar', '$run.runId -cnotmatch ''\A[A-Za-z0-9]{1,32}\z''', '$run.runId -cnotmatch ''\A.{1,64}\z'''),
            @('HM16', 'keep the task directory', 'try { $null = & $Remove $directory } catch', 'try { $null = $Remove } catch'),
            @('HM17', 'allow the task directory in the checkout', 'if (Test-VLiteS8PathWithin $directory $Repository) {', 'if ($false) {'),
            @('HM18', 'accept another phase''s plan', '-not [string]::Equals([string]$Plan.phase, ''image'', [StringComparison]::Ordinal)', '$false'),
            @('HM19', 'trim the raw log', 'Read-VLiteS8ImageHelp ([string]$run.status) $log', 'Read-VLiteS8ImageHelp ([string]$run.status) $log.Trim()'),
            @('HM20', 'run another argument than --help', "' --help; printf", "' --version; printf"),
            @('HM21', 'drop the earlier refusal from a cleanup refusal', 'if ($refusal) { $problem = "$refusal; $problem" }', 'if ($false) { $problem = "$refusal; $problem" }'),
            @('HM22', 'read the log of a run that did not succeed', "if (-not [string]::Equals([string]`$run.status, 'Succeeded', [StringComparison]::Ordinal)) {", 'if ($false) {'),
            @('HM23', 'write the task as UTF-16', '[Text.UTF8Encoding]::new($false).GetBytes($task)', '[Text.Encoding]::Unicode.GetBytes($task)'),
            @('HM24', 'read the log once, complete or not', '$log = Read-VLiteS8CompleteTaskLog $Runner $Plan $run.runId $Repository',
                '$log = [string](& $Runner ''az'' (Get-VLiteS8ImageHashLogArguments $Plan $run.runId) $Repository @()).Stdout'))
        $MutantIds = @($MutantIds | ForEach-Object { $_ -split ',' } | Where-Object { $_ })
        $known = [string[]]@(@('HM00') + @($changes | ForEach-Object { $_[0] }))
        foreach ($id in $MutantIds) { if ([Array]::IndexOf($known, $id) -lt 0) { throw "Unknown mutant ID: $id" } }
        foreach ($change in @(,@('HM00', 'comment-only control', '', '')) + $changes) {
            if ($MutantIds.Count -gt 0 -and [Array]::IndexOf([string[]]$MutantIds, $change[0]) -lt 0) { continue }
            if ($change[0] -ceq 'HM00') { $mutated = $source + "`r`n# Mutation control: this comment changes no executable code.`r`n" }
            else {
                $at = $source.IndexOf($change[2], [StringComparison]::Ordinal)
                if ($at -lt 0 -or $source.IndexOf($change[2], $at + 1, [StringComparison]::Ordinal) -ge 0) { throw "Mutation infrastructure: $($change[0])'s target must occur exactly once (not a kill)" }
                $mutated = $source.Substring(0, $at) + $change[3] + $source.Substring($at + $change[2].Length)
            }
            $errors = $null
            $null = [Management.Automation.Language.Parser]::ParseInput($mutated, [ref]$null, [ref]$errors)
            if ($errors.Count -gt 0) { throw "Mutation infrastructure: $($change[0]) does not parse: $errors" }
            $copy = Join-Path $script:Scratch "$($change[0])-s8-image-help.ps1"
            [IO.File]::WriteAllText($copy, $mutated, [Text.UTF8Encoding]::new($false))
            $outcome = Invoke-Copy $copy
            if ($change[0] -ceq 'HM00') {
                Assert ($outcome.ExitCode -eq 0) "HM00 comment control must survive: $($outcome.Output)"
                Write-Output 'HM00 SURVIVED'
            } else {
                Assert ($outcome.ExitCode -ne 0 -and $outcome.Output -cmatch '(?m)^FAIL ASSERT ' -and $outcome.Output -cnotmatch '(?m)^ERROR ') "$($change[0]) must be killed by an assertion: $($outcome.Output)"
                Write-Output "$($change[0]) KILLED ($($change[1]))"
            }
        }
    }
    if ($Mutants -or $RedFirst) { Exit-VLiteS8AzGuard $azGuard }
} finally {
    if ([IO.Directory]::Exists($script:Scratch)) { [IO.Directory]::Delete($script:Scratch, $true) }
}
