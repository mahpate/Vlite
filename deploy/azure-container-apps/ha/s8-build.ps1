#Requires -Version 5.1
<#
DD-009 S8 candidate builds (coordinator decision 21 slice E, D3 ruling 1 of 2026-12-02).

The harness proves where its vlite-server comes from itself, with no product change:
- it checks out candidateSha in a detached, byte-exact worktree (HEAD verified, tree clean);
- it runs the pinned `cargo build` there into a fresh, run-owned target directory
  (--target-dir is CARGO_TARGET_DIR's command-line form, so the recorded command is complete);
- it copies exactly that binary into the external manifest directory, where tools.vliteServer
  pins its SHA-256, and writes the build receipt beside it (tools.vliteServerBuild);
- the receipt records the command, the toolchain (rustc -V and cargo -V) and the hash.
Variables that would change the build without appearing in the command are deleted (never just
emptied) for the build and the toolchain queries, and the receipt names them. Any failure refuses
and nothing is retried: the worktree and target directory are removed, and so is a refused build's
output (a removal failure also refuses).
#>

$script:VLiteS8ToolBuildSchema = 'vlite.s8-tool-build/1'
# [[bin]] vlite-server requires the server feature (Cargo.toml); the Dockerfile's gateway-measure
# stage builds it the same way.
$script:VLiteS8ToolBuildArguments = @('build', '--locked', '--release', '--features', 'server', '--bin', 'vlite-server')
$script:VLiteS8BuildClearedNames = @('RUSTFLAGS', 'CARGO_ENCODED_RUSTFLAGS', 'RUSTDOCFLAGS', 'RUSTC_WRAPPER', 'RUSTC_WORKSPACE_WRAPPER')
$script:VLiteS8BuildClearedPrefixes = @('CARGO_BUILD_', 'CARGO_PROFILE_', 'CARGO_TARGET_')

function Get-VLiteS8BuildClearedEnvironment {
    # Names only; values are never read into evidence. Windows names are case-insensitive;
    # elsewhere cargo and rustc read only the exact names. The set is exactly what admission accepts.
    $windows = [Environment]::OSVersion.Platform -eq [PlatformID]::Win32NT
    $names = @(foreach ($name in @([Environment]::GetEnvironmentVariables().Keys)) {
        $text = [string]$name
        if ($windows) { $text = $text.ToUpperInvariant() }
        if (Test-VLiteS8BuildClearedName $text) { $text }
    })
    $sorted = [string[]]@($names | Sort-Object -Unique)
    [Array]::Sort($sorted, [StringComparer]::Ordinal)
    return ,$sorted
}

function Test-VLiteS8BuildClearedName([string]$Name) {
    if ($Name -cnotmatch '\A[A-Z0-9_]+\z') { return $false }
    if ($script:VLiteS8BuildClearedNames -ccontains $Name) { return $true }
    foreach ($prefix in $script:VLiteS8BuildClearedPrefixes) { if ($Name.StartsWith($prefix, [StringComparison]::Ordinal)) { return $true } }
    return $false
}

$script:VLiteS8BuildRunner = {
    param([string]$File, [string[]]$Arguments, [string]$WorkingDirectory, [string[]]$Unset)
    # [NullString]::Value deletes a variable on both editions: PowerShell 7 passes $null to a
    # string parameter as "", which would leave the child an empty variable instead of none.
    $saved = @{}
    foreach ($name in $Unset) {
        $saved[$name] = [Environment]::GetEnvironmentVariable($name)
        [Environment]::SetEnvironmentVariable($name, [NullString]::Value)
    }
    $ErrorActionPreference = 'Continue'
    Push-Location -LiteralPath $WorkingDirectory
    try {
        $output = @(& $File @Arguments 2>&1)
        $code = $LASTEXITCODE
    } finally {
        Pop-Location
        foreach ($name in @($saved.Keys)) {
            if ($null -eq $saved[$name]) { [Environment]::SetEnvironmentVariable($name, [NullString]::Value) }
            else { [Environment]::SetEnvironmentVariable($name, $saved[$name]) }
        }
    }
    @{ ExitCode = $code
        Stdout = (@($output | Where-Object { $_ -isnot [Management.Automation.ErrorRecord] } | ForEach-Object { [string]$_ }) -join "`n")
        Stderr = (@($output | Where-Object { $_ -is [Management.Automation.ErrorRecord] } | ForEach-Object { [string]$_ }) -join "`n") }
}

function Invoke-VLiteS8BuildStep([scriptblock]$Runner, [string]$File, [string[]]$Arguments, [string]$WorkingDirectory,
    [string[]]$Unset, [string]$Label) {
    $result = & $Runner $File $Arguments $WorkingDirectory $Unset
    if ($result -isnot [Collections.IDictionary] -or $result.ExitCode -ne 0) {
        $tail = @(([string]$result.Stderr).Split([char]10) | Where-Object { $_.Trim() } | Select-Object -Last 3) -join ' | '
        throw "$Label failed (exit $($result.ExitCode)); the run refuses: $tail"
    }
    return ([string]$result.Stdout).Trim()
}

function Assert-VLiteS8CandidateWorktree([string]$Path, [string]$CandidateSha, [scriptblock]$Runner) {
    $head = Invoke-VLiteS8BuildStep $Runner 'git' @('-C', $Path, 'rev-parse', 'HEAD') $Path @() 'git rev-parse'
    if ($head -cne $CandidateSha) { throw "the candidate worktree is at $head, not candidateSha" }
    $status = Invoke-VLiteS8BuildStep $Runner 'git' @('-C', $Path, 'status', '--porcelain', '--untracked-files=all') $Path @() 'git status'
    if ($status) { throw 'the candidate worktree is not clean' }
}

# A byte-exact checkout: candidateSha's committed bytes whatever the operator's line-ending settings
# (.gitattributes still applies), so a Windows driver uploads no CRLF into the Linux image build.
$script:VLiteS8CheckoutConfig = @('-c', 'core.autocrlf=false', '-c', 'core.eol=lf')

function Get-VLiteS8CandidateBuildDirectory([string]$RunId, [string]$BuildRoot, [string[]]$Outside) {
    $buildDir = Join-Path ([IO.Path]::GetFullPath($BuildRoot)) ("vlite-s8-build-$RunId-" + [guid]::NewGuid().ToString('N'))
    foreach ($root in $Outside) {
        if (Test-VLiteS8PathWithin $buildDir $root) { throw 'the build directory must be outside the checkout and the manifest directory' }
    }
    return $buildDir
}

function Add-VLiteS8CandidateWorktree([string]$Repository, [string]$Worktree, [string]$CandidateSha, [scriptblock]$Runner) {
    $null = Invoke-VLiteS8BuildStep $Runner 'git' (@('-C', $Repository) + $script:VLiteS8CheckoutConfig +
        @('worktree', 'add', '--detach', $Worktree, $CandidateSha)) $Repository @() 'git worktree add'
}

function Get-VLiteS8CandidateCleanupProblem([string]$Repository, [string]$Worktree, [string]$BuildDir, [bool]$Added,
    [scriptblock]$Runner, [scriptblock]$Remove) {
    # Removes the worktree and its build directory; returns what could not be removed, or nothing.
    $cleanup = [Collections.Generic.List[string]]::new()
    if ($Added) {
        try { $null = Invoke-VLiteS8BuildStep $Runner 'git' @('-C', $Repository, 'worktree', 'remove', '--force', $Worktree) $Repository @() 'git worktree remove' }
        catch { $cleanup.Add($_.Exception.Message) }
    }
    try { $null = & $Remove $BuildDir } catch { $cleanup.Add($_.Exception.Message) }
    try { $null = Invoke-VLiteS8BuildStep $Runner 'git' @('-C', $Repository, 'worktree', 'prune') $Repository @() 'git worktree prune' }
    catch { $cleanup.Add($_.Exception.Message) }
    if ([IO.Directory]::Exists($BuildDir) -or $cleanup.Count) {
        if ($cleanup.Count -eq 0) { $cleanup.Add('it still exists') }
        return "the build directory or its worktree was not removed; the run refuses: $($cleanup -join '; ')"
    }
}

function Write-VLiteS8NewFile([string]$Path, [byte[]]$Bytes) {
    # A build never replaces an output.
    $stream = [IO.FileStream]::new($Path, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write, [IO.FileShare]::None)
    try { $stream.Write($Bytes, 0, $Bytes.Length); $stream.Flush($true) } finally { $stream.Dispose() }
}

function Invoke-VLiteS8ToolBuild {
    param(
        [Parameter(Mandatory)][AllowEmptyString()][string]$RunId,
        [Parameter(Mandatory)][AllowEmptyString()][string]$CandidateSha,
        [Parameter(Mandatory)][string]$OutputRoot,
        [string]$Repository = $script:VLiteS8Repo,
        [string]$BuildRoot = [IO.Path]::GetTempPath(),
        [scriptblock]$Runner = $script:VLiteS8BuildRunner,
        [scriptblock]$Remove = { param($Path) [IO.Directory]::Delete($Path, $true) },
        [scriptblock]$Write = { param($Path, $Bytes) Write-VLiteS8NewFile $Path $Bytes }
    )
    if ($RunId -cnotmatch '\A[0-9a-f]{12}\z') { throw 'runId must be 12 lowercase hex characters' }
    if ($CandidateSha -cnotmatch '\A[0-9a-f]{40}\z') { throw 'candidateSha must be a full lowercase Git SHA' }
    if (-not [IO.Directory]::Exists([IO.Path]::GetFullPath($OutputRoot))) { throw 'the tool output root (the external manifest directory) is missing' }
    $outputRoot = Assert-VLiteS8NoLink $OutputRoot
    if (Test-VLiteS8PathWithin $outputRoot $Repository) { throw 'the tool output root (the external manifest directory) must be outside the checkout' }
    $relative = "vlite-server-build-$CandidateSha"
    $outputDir = Join-Path $outputRoot $relative
    if ([IO.Directory]::Exists($outputDir) -or [IO.File]::Exists($outputDir)) { throw 'the tool output directory already exists; a build never replaces one' }
    $buildDir = Get-VLiteS8CandidateBuildDirectory $RunId $BuildRoot @($Repository, $outputRoot)
    $worktree = Join-Path $buildDir 'worktree'
    $targetDir = Join-Path $buildDir 'target'
    $binary = 'vlite-server'
    if ([Environment]::OSVersion.Platform -eq [PlatformID]::Win32NT) { $binary = 'vlite-server.exe' }
    $unset = Get-VLiteS8BuildClearedEnvironment
    $null = [IO.Directory]::CreateDirectory($buildDir)
    $added = $false
    $ownsOutput = $false
    $refusal = $null
    try {
        $started = [DateTimeOffset]::UtcNow.ToString('o')
        Add-VLiteS8CandidateWorktree $Repository $worktree $CandidateSha $Runner
        $added = $true
        Assert-VLiteS8CandidateWorktree $worktree $CandidateSha $Runner
        $rustc = Invoke-VLiteS8BuildStep $Runner 'rustc' @('-V') $worktree $unset 'rustc -V'
        $cargo = Invoke-VLiteS8BuildStep $Runner 'cargo' @('-V') $worktree $unset 'cargo -V'
        if ($rustc -cnotmatch '\Arustc \d+\.\d+\.\d+' -or $cargo -cnotmatch '\Acargo \d+\.\d+\.\d+') {
            throw 'the toolchain did not identify itself (rustc -V, cargo -V)'
        }
        $command = @('cargo') + $script:VLiteS8ToolBuildArguments + @('--target-dir', $targetDir)
        $null = Invoke-VLiteS8BuildStep $Runner 'cargo' @($command | Select-Object -Skip 1) $worktree $unset 'the vlite-server build'
        $built = Join-Path (Join-Path $targetDir 'release') $binary
        if (-not [IO.File]::Exists($built)) { throw 'the vlite-server build produced no binary' }
        $bytes = [IO.File]::ReadAllBytes($built)
        $sha256 = Get-VLiteS8Sha256 $bytes
        $receipt = [ordered]@{ schema = $script:VLiteS8ToolBuildSchema; runId = $RunId; candidateSha = $CandidateSha
            worktreeHead = $CandidateSha; command = $command; targetDir = $targetDir; rustc = $rustc; cargo = $cargo
            environmentCleared = $unset; binary = $binary; binarySha256 = $sha256; binaryBytes = $bytes.Length
            startedAtUtc = $started; endedAtUtc = [DateTimeOffset]::UtcNow.ToString('o') }
        $receiptBytes = [Text.UTF8Encoding]::new($false).GetBytes((ConvertTo-VLiteS8Canonical $receipt) + "`n")
        if ([IO.Directory]::Exists($outputDir) -or [IO.File]::Exists($outputDir)) {
            throw 'the tool output directory appeared during the build; a build never replaces one'
        }
        $null = [IO.Directory]::CreateDirectory($outputDir)
        $ownsOutput = $true
        $binaryPath = Join-Path $outputDir $binary
        & $Write $binaryPath $bytes
        if ((Get-VLiteS8Sha256 ([IO.File]::ReadAllBytes($binaryPath))) -cne $sha256) { throw 'the copied vlite-server differs from the build' }
        & $Write (Join-Path $outputDir 'build.json') $receiptBytes
    } catch {
        $refusal = $_.Exception.Message
        throw
    } finally {
        # Cleanup always runs. A refused build leaves no admissible output (only its own, never a
        # directory that appeared meanwhile), and whatever cannot be removed refuses the run too,
        # keeping the first refusal's reason.
        $problems = [Collections.Generic.List[string]]::new()
        $problem = Get-VLiteS8CandidateCleanupProblem $Repository $worktree $buildDir $added $Runner $Remove
        if ($problem) { $problems.Add($problem) }
        if ($ownsOutput -and ($refusal -or $problems.Count)) {
            $reason = 'it still exists'
            try { $null = & $Remove $outputDir } catch { $reason = $_.Exception.Message }
            if ([IO.Directory]::Exists($outputDir)) { $problems.Add("the refused build's output was not removed; the run refuses: $reason") }
        }
        if ($problems.Count) {
            if ($refusal) { $problems.Insert(0, $refusal) }
            throw ($problems -join '; ')
        }
    }
    return [ordered]@{ vliteServer = [ordered]@{ path = "$relative/$binary"; sha256 = $sha256 }
        vliteServerBuild = [ordered]@{ path = "$relative/build.json"; sha256 = (Get-VLiteS8Sha256 $receiptBytes) }
        vliteServerCandidateSha = $CandidateSha }
}

function Assert-VLiteS8ToolBuild($Build, $Inputs) {
    # Admission of the harness's own build receipt: this run's build of candidateSha, with the
    # pinned command and a recorded toolchain, of exactly the pinned tools.vliteServer.
    $fields = 'binary,binaryBytes,binarySha256,candidateSha,cargo,command,endedAtUtc,environmentCleared,runId,rustc,schema,' +
        'startedAtUtc,targetDir,worktreeHead'
    if ($Build -isnot [Collections.IDictionary] -or (Get-VLiteS8SortedKeys $Build) -cne $fields) {
        throw "tools.vliteServerBuild must hold exactly $fields"
    }
    if ($Build.schema -cne $script:VLiteS8ToolBuildSchema) { throw 'unknown tool build receipt schema' }
    if ($Build.runId -cne $Inputs.runId -or $Build.candidateSha -cne $Inputs.candidateSha -or $Build.worktreeHead -cne $Inputs.candidateSha) {
        throw "tools.vliteServerBuild is not this run's build of candidateSha"
    }
    $target = [string]$Build.targetDir
    if ($Build.targetDir -isnot [string] -or -not [IO.Path]::IsPathRooted($target) -or (Split-Path -Leaf $target) -cne 'target' -or
        (Split-Path -Leaf (Split-Path -Parent $target)) -cnotmatch "\Avlite-s8-build-$($Inputs.runId)-[0-9a-f]{32}\z") {
        throw 'tools.vliteServerBuild targetDir is not a fresh run-owned build directory'
    }
    $expected = @('cargo') + $script:VLiteS8ToolBuildArguments + @('--target-dir', $target)
    if ($Build.command -isnot [array] -or @($Build.command | Where-Object { $_ -isnot [string] }).Count -or
        ($Build.command -join "`n") -cne ($expected -join "`n")) {
        throw "tools.vliteServerBuild command is not the pinned build ($($expected -join ' '))"
    }
    if ($Build.rustc -isnot [string] -or $Build.rustc -cnotmatch '\Arustc \d+\.\d+\.\d+' -or
        $Build.cargo -isnot [string] -or $Build.cargo -cnotmatch '\Acargo \d+\.\d+\.\d+') {
        throw 'tools.vliteServerBuild must record the toolchain (rustc -V and cargo -V)'
    }
    if ($Build.environmentCleared -isnot [array] -or
        @($Build.environmentCleared | Where-Object { $_ -isnot [string] -or -not (Test-VLiteS8BuildClearedName $_) }).Count) {
        throw 'tools.vliteServerBuild environmentCleared must name only cleared build variables'
    }
    if ($Build.binary -cnotin @('vlite-server', 'vlite-server.exe') -or -not (Test-VLiteS8Int $Build.binaryBytes 1 ([long]::MaxValue)) -or
        $Build.binarySha256 -cne $Inputs.tools.vliteServer.sha256) {
        throw 'tools.vliteServerBuild did not produce exactly the pinned tools.vliteServer'
    }
    $relative = "vlite-server-build-$($Inputs.candidateSha)"
    if ($Inputs.tools.vliteServer.path -cne "$relative/$($Build.binary)" -or $Inputs.tools.vliteServerBuild.path -cne "$relative/build.json") {
        throw "tools.vliteServer and tools.vliteServerBuild must be the harness build outputs under $relative/"
    }
    try {
        $started = ConvertTo-VLiteS8InputTime $Build.startedAtUtc
        $ended = ConvertTo-VLiteS8InputTime $Build.endedAtUtc
    } catch { throw 'tools.vliteServerBuild startedAtUtc and endedAtUtc must be offset-bearing times' }
    if ($ended -lt $started) { throw 'tools.vliteServerBuild ended before it started' }
}
