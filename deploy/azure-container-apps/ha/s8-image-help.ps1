#Requires -Version 5.1
<#
DD-009 S8 rehearsal ruling 9 (2026-12-05): the image's own help output, captured in the run ACR.

s8-inputs' configurations.localImageHelp is the help text that ValidateInputs checks for the frozen S2
help line and every runtime flag (G2). Phase 1 captures it from the image it built, right after it
writes the receipt (Invoke-VLiteS8ImagePhase), so a refusal here still leaves the receipt for phase 1's
postflight:
- a one-step ACR task (Get-VLiteS8ImageHelpTask) runs the server binary the run's bodies execute,
  $script:VLiteS8ServerCommand, with --help as its sole argument, which reads no environment and opens
  nothing (src/bin/vlite-server.rs). The task names the image by the receipt's digest, never its tag,
  and prints a begin and an end marker around the help, each split in the task so that an echoed task
  is never read as its output;
- the task runs through `az acr run` against the run ACR in the pinned subscription, with the binary
  hash's arguments, so Assert-VLiteS8CommandScope admits it in the image phase only. Its run ID differs
  from the build's and the binary hash's;
- `az acr task logs` of that run is read raw (Read-VLiteS8ImageHelp): exactly one begin line, then
  exactly one end line, each the whole line; the lines between them are the help. Each is printable
  ASCII, at least one is nonempty, and they are joined with LF and end with one LF, at most 64 KiB.
  Batch 72c: a help run that did not succeed refuses before its log is read, and the log is read again,
  bounded, until it holds the run's completion line (Read-VLiteS8CompleteTaskLog, s8-image.ps1); only
  that complete log is parsed.
The task file lives in a private directory outside the checkout, removed whatever happens. No local
Docker is used, and nothing is built or pushed. The frozen help line itself is ValidateInputs' check.
#>

$script:VLiteS8ImageHelpBegin = 'VLITE_S8_HELP_BEGIN'
$script:VLiteS8ImageHelpEnd = 'VLITE_S8_HELP_END'
$script:VLiteS8ImageHelpMaxBytes = 65536

function Get-VLiteS8ImageHelpTask([string]$Registry, [string]$Repository, [string]$Digest) {
    if ($Registry -cnotmatch '\A[a-zA-Z0-9]{5,50}\z') { throw 's8_image_help_refused: registry grammar' }
    $component = '[a-z0-9]+(?:(?:[._]|__|-+)[a-z0-9]+)*'
    if ($Repository.Length -gt 255 -or $Repository -cnotmatch "\A$component(?:/$component)*\z") {
        throw 's8_image_help_refused: repository grammar'
    }
    if ($Digest -cnotmatch '\Asha256:[0-9a-f]{64}\z') { throw 's8_image_help_refused: digest grammar' }
    if ([string]$script:VLiteS8ServerCommand -cnotmatch '\A(?:/[A-Za-z0-9._-]+)+\z') { throw 's8_image_help_refused: server command' }
    $image = "$Registry.azurecr.io/$Repository@$Digest"
    $body = 'set -eu; printf "%s%s\n" VLITE_S8_ HELP_BEGIN; ' + $script:VLiteS8ServerCommand + ' --help; printf "%s%s\n" VLITE_S8_ HELP_END'
    return ("version: v1.1.0`nsteps:`n  - cmd: >-`n      $image -c '$body'`n    entryPoint: sh`n")
}

function Read-VLiteS8ImageHelp([string]$Status, [string]$Log) {
    if (-not [string]::Equals($Status, 'Succeeded', [StringComparison]::Ordinal)) { throw 's8_image_help_refused: help run status' }
    $lines = [string[]]@([string]$Log -csplit '\r\n|\n|\r')
    $begin = @(for ($i = 0; $i -lt $lines.Length; $i++) { if ($lines[$i].Contains($script:VLiteS8ImageHelpBegin)) { $i } })
    $end = @(for ($i = 0; $i -lt $lines.Length; $i++) { if ($lines[$i].Contains($script:VLiteS8ImageHelpEnd)) { $i } })
    if ($begin.Count -ne 1 -or $end.Count -ne 1 -or [int]$end[0] -le [int]$begin[0] -or
        -not [string]::Equals($lines[$begin[0]], $script:VLiteS8ImageHelpBegin, [StringComparison]::Ordinal) -or
        -not [string]::Equals($lines[$end[0]], $script:VLiteS8ImageHelpEnd, [StringComparison]::Ordinal)) {
        throw 's8_image_help_refused: help markers'
    }
    $help = [Collections.Generic.List[string]]::new()
    $nonempty = 0
    for ($i = [int]$begin[0] + 1; $i -lt [int]$end[0]; $i++) {
        if ($lines[$i] -cmatch '[^\x20-\x7e]') { throw 's8_image_help_refused: help text is not printable ASCII' }
        if ($lines[$i].Length -gt 0) { $nonempty++ }
        $help.Add($lines[$i])
    }
    if ($nonempty -eq 0) { throw 's8_image_help_refused: empty help' }
    $text = ($help -join "`n") + "`n"
    if ($text.Length -gt $script:VLiteS8ImageHelpMaxBytes) { throw 's8_image_help_refused: help over 64 KiB' }
    return $text
}

function Invoke-VLiteS8ImageHelp {
    # Ruling 9: the help of the receipt's digest, run in the run ACR. Returns the help run's ID, the help's bytes and
    # their SHA-256; the task's private directory is removed whatever happens.
    param($Plan, [string]$Digest, [string[]]$OtherRunIds, [string]$Repository = $script:VLiteS8Repo,
        [string]$BuildRoot = [IO.Path]::GetTempPath(), [scriptblock]$Runner = $script:VLiteS8BuildRunner,
        [scriptblock]$Remove = { param($Path) [IO.Directory]::Delete($Path, $true) })
    if ($Plan -isnot [Collections.IDictionary] -or -not [string]::Equals([string]$Plan.phase, 'image', [StringComparison]::Ordinal)) {
        throw 's8_image_help_refused: not a phase-1 plan'
    }
    $task = Get-VLiteS8ImageHelpTask $Plan.image.registryName $Plan.image.repository $Digest
    $directory = Join-Path ([IO.Path]::GetFullPath($BuildRoot)) ("vlite-s8-help-$($Plan.runId)-" + [guid]::NewGuid().ToString('N'))
    if (Test-VLiteS8PathWithin $directory $Repository) { throw 's8_image_help_refused: the help task directory must be outside the checkout' }
    $null = [IO.Directory]::CreateDirectory($directory)
    $refusal = $null
    try {
        $taskPath = Join-Path $directory 'image-help.yaml'
        Write-VLiteS8NewFile $taskPath ([Text.UTF8Encoding]::new($false).GetBytes($task))
        $run = ConvertFrom-VLiteS8AzOutput (Invoke-VLiteS8BuildStep $Runner 'az' (Get-VLiteS8ImageHashArguments $Plan $taskPath) `
            $Repository @() 'az acr run') 'az acr run'
        if ($run.runId -isnot [string] -or $run.runId -cnotmatch '\A[A-Za-z0-9]{1,32}\z' -or
            [Array]::IndexOf([string[]]@($OtherRunIds), [string]$run.runId) -ge 0) {
            throw 's8_image_help_refused: help run ID malformed or equals another phase-1 run'
        }
        # Batch 72c: a run that did not succeed refuses before its log is read; only its complete log is parsed.
        if (-not [string]::Equals([string]$run.status, 'Succeeded', [StringComparison]::Ordinal)) { throw 's8_image_help_refused: help run status' }
        $log = Read-VLiteS8CompleteTaskLog $Runner $Plan $run.runId $Repository
        $text = Read-VLiteS8ImageHelp ([string]$run.status) $log
        $bytes = [Text.UTF8Encoding]::new($false).GetBytes($text)
        $result = [ordered]@{ help_run_id = $run.runId; sha256 = (Get-VLiteS8Sha256 $bytes); bytes = $bytes }
    } catch {
        $refusal = $_.Exception.Message
        throw
    } finally {
        $problems = [Collections.Generic.List[string]]::new()
        try { $null = & $Remove $directory } catch { $problems.Add($_.Exception.Message) }
        if ([IO.Directory]::Exists($directory) -or $problems.Count -gt 0) {
            if ($problems.Count -eq 0) { $problems.Add('it still exists') }
            $problem = "s8_image_help_refused: the help task directory was not removed: $($problems -join '; ')"
            if ($refusal) { $problem = "$refusal; $problem" }
            throw $problem
        }
    }
    return $result
}
