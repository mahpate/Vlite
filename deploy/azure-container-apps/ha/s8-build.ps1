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
Nothing outside the command may change the build through cargo, rustc or the C toolchain (decision
21 ruling (b), 2026-12-02):
- every CARGO_* variable except CARGO_HOME and the network, HTTP, registry and terminal ones is
  deleted (never just emptied) for the build and the toolchain queries, and so are the RUST*
  variables that change what cargo runs or rustc accepts; the receipt names them, never their
  values;
- so are the cc crate's variables (ring's build script compiles C through it) in every form cc
  reads, and the variables that inject options into cl.exe, link.exe and clang. Compiler and
  linker discovery (PATH, the Visual Studio variables, INCLUDE, LIB, LIBPATH) stays: the same trust
  class as rustc from PATH. The receipt records the compiler and linker builds the binary itself
  carries (binaryToolchain), and admission reads them again from the pinned binary;
- cargo's own config files (.cargo\config and .cargo\config.toml in the build's working directory
  and every ancestor, then config and config.toml in the effective CARGO_HOME) may set only the
  source, registry, network and other non-build root tables. Any other root, or anything the
  line scanner cannot classify, refuses. Files inside the candidate worktree are candidateSha:
  recorded, never refused. The receipt records each file's path, size, SHA-256 and root names.
The rest of the C toolchain is a recorded residual (dd009-s8-readiness.md section 5).
Any failure refuses and nothing is retried: the worktree and target directory are removed, and so
is a refused build's output (a removal failure also refuses).
#>

$script:VLiteS8ToolBuildSchema = 'vlite.s8-tool-build/3'
# [[bin]] vlite-server requires the server feature (Cargo.toml); the Dockerfile's gateway-measure
# stage builds it the same way.
$script:VLiteS8ToolBuildArguments = @('build', '--locked', '--release', '--features', 'server', '--bin', 'vlite-server')
# Ruling (b): CARGO_* is cleared except these. RUSTC (cargo would run it instead of the rustc that
# `rustc -V` reports), RUSTC_BOOTSTRAP (it unlocks unstable features) and RUSTDOC join the flags and
# wrappers.
$script:VLiteS8BuildKeptCargoNames = @('CARGO_HOME')
$script:VLiteS8BuildKeptCargoPrefixes = @('CARGO_NET_', 'CARGO_HTTP_', 'CARGO_REGISTRIES_', 'CARGO_REGISTRY_', 'CARGO_TERM_')
$script:VLiteS8BuildClearedNames = @('RUSTFLAGS', 'RUSTDOCFLAGS', 'RUSTC_WRAPPER', 'RUSTC_WORKSPACE_WRAPPER', 'RUSTC', 'RUSTC_BOOTSTRAP', 'RUSTDOC')
# Ruling (b), C toolchain: cc 1.9.0 reads each base plain, as HOST_<base> or TARGET_<base>, and as
# <base>_<target> with the target as written or with its - and . as _ (its target_envs); the
# <base>_ form also covers cc's own CC_* switches. The ruling's bases, plus RANLIBFLAGS, CXXSTDLIB
# and NVCC, which cc 1.9.0 reads the same way.
$script:VLiteS8BuildCcBases = @('CC', 'CXX', 'AR', 'RANLIB', 'CFLAGS', 'CXXFLAGS', 'CPPFLAGS', 'ASMFLAGS', 'ARFLAGS',
    'RANLIBFLAGS', 'CXXSTDLIB', 'NVCC')
# Single names: cc's CRATE_CC_NO_DEFAULTS and CROSS_COMPILE (the prefix cc discovers its tools by,
# as in <prefix>gcc: tool discovery, not just options), and the variables that add options to
# every cl.exe (CL, _CL_), link.exe (LINK, _LINK_; rustc links through it too) and clang
# (CCC_OVERRIDE_OPTIONS) run.
$script:VLiteS8BuildCcNames = @('CRATE_CC_NO_DEFAULTS', 'CROSS_COMPILE', 'CL', '_CL_', 'LINK', '_LINK_', 'CCC_OVERRIDE_OPTIONS')

function Get-VLiteS8BuildClearedEnvironment {
    # Names only; values are never read into evidence. Windows names are case-insensitive;
    # elsewhere cargo, rustc and cc read only the exact names. The set is exactly what admission accepts.
    $windows = [Environment]::OSVersion.Platform -eq ([int][PlatformID]::Win32NT)
    $names = @(foreach ($name in @([Environment]::GetEnvironmentVariables().Keys)) {
        $text = [string]$name
        if ($windows) { $text = $text.ToUpperInvariant() }
        if (Test-VLiteS8BuildClearedName $text) { $text }
    })
    $unique = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    foreach ($name in $names) { $null = $unique.Add($name) }
    $sorted = [string[]]@($unique)
    [Array]::Sort($sorted, [StringComparer]::Ordinal)
    return ,$sorted
}

function Test-VLiteS8BuildCcName([string]$Name) {
    if (([Array]::IndexOf([string[]]$script:VLiteS8BuildCcNames, [string]$Name) -ge 0)) { return $true }
    foreach ($base in $script:VLiteS8BuildCcBases) {
        if ([string]::Equals($Name, $base, [StringComparison]::Ordinal) -or [string]::Equals($Name, "HOST_$base", [StringComparison]::Ordinal) -or [string]::Equals($Name, "TARGET_$base", [StringComparison]::Ordinal)) { return $true }
        if ($Name.Length -gt $base.Length + 1 -and $Name.StartsWith("${base}_", [StringComparison]::Ordinal)) { return $true }
    }
    return $false
}

function Test-VLiteS8BuildClearedName([string]$Name) {
    # A target in a cc name may hold lower case, - and . (cc reads CC_x86_64-pc-windows-msvc).
    if ($Name -cnotmatch '\A[A-Za-z0-9_.-]+\z') { return $false }
    if (Test-VLiteS8BuildCcName $Name) { return $true }
    if ($Name -cnotmatch '\A[A-Z0-9_]+\z') { return $false }
    if (([Array]::IndexOf([string[]]$script:VLiteS8BuildClearedNames, [string]$Name) -ge 0)) { return $true }
    if (-not $Name.StartsWith('CARGO_', [StringComparison]::Ordinal) -or ([Array]::IndexOf([string[]]$script:VLiteS8BuildKeptCargoNames, [string]$Name) -ge 0)) { return $false }
    foreach ($prefix in $script:VLiteS8BuildKeptCargoPrefixes) { if ($Name.StartsWith($prefix, [StringComparison]::Ordinal)) { return $false } }
    return $true
}

# Ruling (b): the root tables a cargo config outside the candidate may set. None of them changes
# what is compiled or how; --locked and Cargo.lock's checksums pin crate content from any source.
$script:VLiteS8CargoConfigAllowedRoots = @('source', 'registries', 'registry', 'net', 'http', 'credential-alias', 'term', 'alias',
    'cargo-new', 'install', 'doc', 'future-incompat-report', 'cache')
# One TOML key segment: bare, basic-quoted or literal-quoted.
$script:VLiteS8TomlKey = '(?:[A-Za-z0-9_-]+|"(?:[^"\\]|\\.)*"|''[^'']*'')'
# The default probe returns a config file's bytes, or nothing when there is no such file.
$script:VLiteS8CargoConfigProbe = { param([string]$Path) if ([IO.File]::Exists($Path)) { , [IO.File]::ReadAllBytes($Path) } }

function Get-VLiteS8EnvironmentValue([Collections.IDictionary]$Environment, [string]$Name) {
    $comparison = [StringComparison]::Ordinal
    if ([Environment]::OSVersion.Platform -eq ([int][PlatformID]::Win32NT)) { $comparison = [StringComparison]::OrdinalIgnoreCase }
    foreach ($key in @($Environment.Keys)) { if ([string]::Equals([string]$key, $Name, $comparison)) { return [string]$Environment[$key] } }
    return ''
}

function Get-VLiteS8CargoHome([Collections.IDictionary]$Environment, [string]$WorkingDirectory) {
    # Cargo's rule (the home crate): a non-empty CARGO_HOME, relative to the working directory,
    # else the user's home directory's .cargo.
    $value = Get-VLiteS8EnvironmentValue $Environment 'CARGO_HOME'
    if ($value) { return [IO.Path]::GetFullPath([IO.Path]::Combine($WorkingDirectory, $value)) }
    $homeName = 'HOME'
    if ([Environment]::OSVersion.Platform -eq ([int][PlatformID]::Win32NT)) { $homeName = 'USERPROFILE' }
    $userHome = Get-VLiteS8EnvironmentValue $Environment $homeName
    if (-not $userHome -or -not [IO.Path]::IsPathRooted($userHome)) { throw "there is no CARGO_HOME and no absolute $homeName; the build refuses" }
    return [IO.Path]::GetFullPath([IO.Path]::Combine($userHome, '.cargo'))
}

function Get-VLiteS8CargoConfigPaths([string]$WorkingDirectory, [string]$CargoHome) {
    # Cargo's discovery: the working directory and every ancestor to the root, then CARGO_HOME. A
    # file reached both ways is read once.
    $comparer = [StringComparer]::Ordinal
    if ([Environment]::OSVersion.Platform -eq ([int][PlatformID]::Win32NT)) { $comparer = [StringComparer]::OrdinalIgnoreCase }
    $seen = [Collections.Generic.HashSet[string]]::new($comparer)
    $paths = [Collections.Generic.List[string]]::new()
    $directory = [IO.DirectoryInfo]::new([IO.Path]::GetFullPath($WorkingDirectory))
    while ($null -ne $directory) {
        foreach ($name in 'config', 'config.toml') {
            $path = [IO.Path]::Combine($directory.FullName, '.cargo', $name)
            if ($seen.Add($path)) { $paths.Add($path) }
        }
        $directory = $directory.Parent
    }
    foreach ($name in 'config', 'config.toml') {
        $path = [IO.Path]::Combine([IO.Path]::GetFullPath($CargoHome), $name)
        if ($seen.Add($path)) { $paths.Add($path) }
    }
    return , $paths.ToArray()
}

function Get-VLiteS8TomlCode([string]$Line, [int]$Number) {
    # The line up to its comment. A string must close on its own line.
    $basic = $false
    $literal = $false
    for ($index = 0; $index -lt $Line.Length; $index++) {
        $char = $Line[$index]
        if ($basic) {
            if ([string]::Equals($char, [char]'\', [StringComparison]::Ordinal)) { $index++ } elseif ([string]::Equals($char, [char]'"', [StringComparison]::Ordinal)) { $basic = $false }
        } elseif ($literal) {
            if ([string]::Equals($char, [char]"'", [StringComparison]::Ordinal)) { $literal = $false }
        } elseif ([string]::Equals($char, [char]'"', [StringComparison]::Ordinal)) { $basic = $true
        } elseif ([string]::Equals($char, [char]"'", [StringComparison]::Ordinal)) { $literal = $true
        } elseif ([string]::Equals($char, [char]'#', [StringComparison]::Ordinal)) { return $Line.Substring(0, $index) }
    }
    if ($basic -or $literal) { throw "line $Number has an unterminated string" }
    return $Line
}

function Get-VLiteS8TomlDepth([string]$Code, [int]$Depth, [int]$Number) {
    # The brackets and braces a value leaves open, outside strings: an array may span lines.
    $basic = $false
    $literal = $false
    for ($index = 0; $index -lt $Code.Length; $index++) {
        $char = $Code[$index]
        if ($basic) {
            if ([string]::Equals($char, [char]'\', [StringComparison]::Ordinal)) { $index++ } elseif ([string]::Equals($char, [char]'"', [StringComparison]::Ordinal)) { $basic = $false }
        } elseif ($literal) {
            if ([string]::Equals($char, [char]"'", [StringComparison]::Ordinal)) { $literal = $false }
        } elseif ([string]::Equals($char, [char]'"', [StringComparison]::Ordinal)) { $basic = $true
        } elseif ([string]::Equals($char, [char]"'", [StringComparison]::Ordinal)) { $literal = $true
        } elseif ([string]::Equals($char, [char]'[', [StringComparison]::Ordinal) -or [string]::Equals($char, [char]'{', [StringComparison]::Ordinal)) { $Depth++
        } elseif ([string]::Equals($char, [char]']', [StringComparison]::Ordinal) -or [string]::Equals($char, [char]'}', [StringComparison]::Ordinal)) {
            $Depth--
            if ($Depth -lt 0) { throw "line $Number closes a bracket it did not open" }
        }
    }
    return $Depth
}

function Get-VLiteS8CargoConfigRoots([byte[]]$Bytes) {
    # A fail-closed line scanner, not a TOML parser: the sorted root names a cargo config sets (a
    # root table, a root dotted key or an inline table's root), or a refusal for anything it
    # cannot classify. Values are never returned.
    try { $text = [Text.UTF8Encoding]::new($false, $true).GetString($Bytes) } catch { throw 'is not UTF-8' }
    if ($text.Length -and [string]::Equals($text[0], [char]0xfeff, [StringComparison]::Ordinal)) { $text = $text.Substring(1) }
    $text = $text.Replace("`r`n", "`n")
    if ($text.Contains("`r")) { throw 'has a bare carriage return' }
    if ($text.Contains('"""') -or $text.Contains("'''")) { throw 'has a multi-line string' }
    $key = $script:VLiteS8TomlKey
    $roots = [Collections.Generic.List[string]]::new()
    $table = $false
    $depth = 0
    $number = 0
    foreach ($line in $text.Split([char]10)) {
        $number++
        $code = (Get-VLiteS8TomlCode $line $number).Trim()
        if ($depth -gt 0) {
            $depth = Get-VLiteS8TomlDepth $code $depth $number
            continue
        }
        if ($code.Length -eq 0) { continue }
        if ($code -cmatch "\A\[\[?\s*($key)(?:\s*\.\s*$key)*\s*\]\]?\z" -and [bool]$code.StartsWith('[[', [StringComparison]::Ordinal) -eq $code.EndsWith(']]', [StringComparison]::Ordinal)) {
            $root = $Matches[1]
            $table = $true
        } elseif ($code -cmatch "\A($key)(?:\s*\.\s*$key)*\s*=\s*(\S.*)\z") {
            # Under a table header every key belongs to that table's root.
            $root = $Matches[1]
            $depth = Get-VLiteS8TomlDepth $Matches[2] 0 $number
            if ($table) { continue }
        } else {
            throw "line $number is neither a table header nor a key/value"
        }
        if ($root -cnotmatch '\A[A-Za-z0-9_-]+\z') { throw "line $number has a quoted root key" }
        if (-not $roots.Contains($root)) { $roots.Add($root) }
    }
    if ($depth -ne 0) { throw 'has an unterminated value' }
    $sorted = $roots.ToArray()
    [Array]::Sort($sorted, [StringComparer]::Ordinal)
    return , $sorted
}

function Get-VLiteS8CargoConfigRecords([string[]]$Paths, [string]$Candidate, [scriptblock]$Probe) {
    # Every config file cargo would read: path, size, SHA-256 and root names. Outside the
    # candidate worktree a refused or unclassified root refuses the build.
    $records = [Collections.Generic.List[object]]::new()
    foreach ($path in $Paths) {
        $bytes = & $Probe $path
        if ($null -eq $bytes) { continue }
        if ($bytes -isnot [byte[]]) { throw "cargo config $path could not be read; the build refuses" }
        $inCandidate = Test-VLiteS8PathWithin $path $Candidate
        $roots = $null
        try { $roots = Get-VLiteS8CargoConfigRoots $bytes } catch {
            if (-not $inCandidate) { throw "cargo config $path $($_.Exception.Message); the build refuses (decision 21 ruling b)" }
        }
        if (-not $inCandidate) {
            $refused = @($roots | Where-Object { ([Array]::IndexOf([string[]]$script:VLiteS8CargoConfigAllowedRoots, [string]$_) -lt 0) })
            if ($refused.Count) { throw "cargo config $path sets $($refused -join ', '); the build refuses (decision 21 ruling b)" }
        }
        $records.Add([ordered]@{ path = $path; bytes = $bytes.Length; sha256 = (Get-VLiteS8Sha256 $bytes); roots = $roots
            inCandidate = $inCandidate })
    }
    return , $records.ToArray()
}

function Assert-VLiteS8CargoConfigRecords($Records, [string]$Worktree, [string]$CargoHome) {
    # Admission: each record is a config path of this build, in cargo's order; outside the
    # candidate it was classified and sets only allowed roots.
    if ($Records -isnot [array]) { throw 'tools.vliteServerBuild cargoConfig must be a list' }
    $paths = Get-VLiteS8CargoConfigPaths $Worktree $CargoHome
    $next = 0
    foreach ($record in $Records) {
        if ($record -isnot [Collections.IDictionary] -or (-not [string]::Equals((Get-VLiteS8SortedKeys $record), 'bytes,inCandidate,path,roots,sha256', [StringComparison]::Ordinal))) {
            throw 'tools.vliteServerBuild cargoConfig entries must hold exactly path, bytes, sha256, roots and inCandidate'
        }
        $index = if ($record.path -is [string]) { [Array]::IndexOf($paths, $record.path) } else { -1 }
        if ($index -lt ([decimal]$next)) { throw "tools.vliteServerBuild cargoConfig $($record.path) is not one of this build's cargo config paths, in order" }
        $next = $index + 1
        if (-not (Test-VLiteS8Int $record.bytes 0 ([long]::MaxValue))) { throw 'tools.vliteServerBuild cargoConfig bytes must be a size' }
        Assert-VLiteS8Hash $record.sha256 'tools.vliteServerBuild cargoConfig sha256'
        if ($record.inCandidate -isnot [bool] -or [bool]$record.inCandidate -ne (Test-VLiteS8PathWithin $record.path $Worktree)) {
            throw 'tools.vliteServerBuild cargoConfig inCandidate must say whether the file is inside the candidate worktree'
        }
        if ($null -eq $record.roots -and $record.inCandidate) { continue }
        $names = @($record.roots)
        $unique = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
        $sorted = [string[]]@($names | Where-Object { $_ -is [string] -and $_ -cmatch '\A[A-Za-z0-9_-]+\z' -and $unique.Add($_) })
        [Array]::Sort($sorted, [StringComparer]::Ordinal)
        if ($record.roots -isnot [array] -or $sorted.Count -ne $names.Count -or (-not [string]::Equals(($sorted -join ','), ($names -join ','), [StringComparison]::Ordinal))) {
            throw 'tools.vliteServerBuild cargoConfig roots must be sorted, distinct root names'
        }
        if (-not $record.inCandidate -and @($names | Where-Object { ([Array]::IndexOf([string[]]$script:VLiteS8CargoConfigAllowedRoots, [string]$_) -lt 0) }).Count) {
            throw "tools.vliteServerBuild cargoConfig $($record.path) sets a refused root"
        }
    }
}

function Test-VLiteS8AzFile([string]$File) {
    # The Azure CLI however it is named: az, az.cmd, or a path to either.
    return [string]::Equals([IO.Path]::GetFileNameWithoutExtension([string]$File), 'az', [StringComparison]::OrdinalIgnoreCase)
}

# Pre-go lane 1, F1: the plain runner runs the local tools (git, cargo, the tool build's probes) and never the Azure CLI.
# Phase 1's az commands run only through New-VLiteS8ImageRunner, which checks the go itself before the first of them.
$script:VLiteS8BuildRunner = {
    param([string]$File, [string[]]$Arguments, [string]$WorkingDirectory, [string[]]$Unset)
    if (Test-VLiteS8AzFile $File) { throw 's8_go_refused: live: az runs only through phase 1''s go-checked runner (New-VLiteS8ImageRunner)' }
    Invoke-VLiteS8BuildProcess $File $Arguments $WorkingDirectory $Unset
}

function New-VLiteS8ImageRunner([string]$CandidateSha) {
    # Phase 1's runner: the plain runner's processes, each az command after the go for Image at the candidate
    # (New-VLiteS8LiveGoCheck, qualify-disposable-writer.ps1), checked before the first and kept once it has passed.
    # T2-2 (coordinator, batch 73): each az command runs only under the command line's live switch (Assert-VLiteS8Live),
    # checked before the go; the local tools need no switch.
    $check = New-VLiteS8LiveGoCheck 'Image' $CandidateSha
    $live = ${function:Assert-VLiteS8Live}
    if ($null -eq $live) { throw 's8_live_refused: the live switch is not loaded' }
    $isAz = ${function:Test-VLiteS8AzFile}
    $process = ${function:Invoke-VLiteS8BuildProcess}
    return {
        param([string]$File, [string[]]$Arguments, [string]$WorkingDirectory, [string[]]$Unset)
        if (& $isAz $File) {
            & $live 'phase 1''s az runner'
            & $check
        }
        & $process $File $Arguments $WorkingDirectory $Unset
    }.GetNewClosure()
}

function Invoke-VLiteS8BuildProcess([string]$File, [string[]]$Arguments, [string]$WorkingDirectory, [string[]]$Unset) {
    # One process: File with Arguments in WorkingDirectory, without the Unset variables. Returns its exit code and its
    # output and error streams as text. [NullString]::Value deletes a variable on both editions: PowerShell 7 passes
    # $null to a string parameter as "", which would leave the child an empty variable instead of none.
    # L1-F2: no step inherits a GIT_* variable (in any case) either, so none can lend a git the step starts, itself or
    # through a tool, another repository, object store or configuration (s8-go.ps1's Clear-VLiteS8GitEnvironment).
    # Each is restored after the step, as $Unset's are. A name is saved once, compared as the platform compares names.
    $names = [Collections.Generic.List[string]]::new()
    foreach ($name in $Unset) { $names.Add($name) }
    foreach ($name in @([Environment]::GetEnvironmentVariables().Keys)) {
        if (([string]$name).ToUpperInvariant().StartsWith('GIT_', [StringComparison]::Ordinal)) { $names.Add([string]$name) }
    }
    $comparer = if ([int][Environment]::OSVersion.Platform -eq [int][PlatformID]::Win32NT) { [StringComparer]::OrdinalIgnoreCase } else { [StringComparer]::Ordinal }
    $saved = [Collections.Generic.Dictionary[string, object]]::new($comparer)
    foreach ($name in $names) {
        if ($saved.ContainsKey($name)) { continue }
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
    if ((-not [string]::Equals($head, $CandidateSha, [StringComparison]::Ordinal))) { throw "the candidate worktree is at $head, not candidateSha" }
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

# Ruling (b), C toolchain: the compilers and linker that built the binary, as the binary records
# them; nothing runs and nothing is built again. MSVC's link.exe writes a Rich header into a PE: for
# each tool build that produced linked objects, a product, its build number and a count. Product
# 260 is cl.exe's C compiler, which compiles ring's C; the C runtime's own objects appear too. The
# PE's optional header holds the linker version. An ELF holds the compilers' identification strings
# in .comment. Anything else (a Mach-O, a test fixture) records none. Only the 64-bit forms the
# drivers build are read; a malformed header refuses.
function Get-VLiteS8BinaryToolchain([byte[]]$Bytes) {
    if ($Bytes.Length -ge 0x40 -and $Bytes[0] -eq 0x4D -and $Bytes[1] -eq 0x5A) { return (Get-VLiteS8PeToolchain $Bytes) }
    if ($Bytes.Length -ge 0x40 -and $Bytes[0] -eq 0x7F -and $Bytes[1] -eq 0x45 -and $Bytes[2] -eq 0x4C -and $Bytes[3] -eq 0x46) {
        return (Get-VLiteS8ElfToolchain $Bytes)
    }
    return [ordered]@{ format = 'none' }
}

function Get-VLiteS8PeToolchain([byte[]]$Bytes) {
    $pe = [BitConverter]::ToInt32($Bytes, 0x3C)
    if ($pe -lt 0x40 -or $pe % 4 -ne 0 -or $pe + 28 -gt $Bytes.Length -or [BitConverter]::ToUInt32($Bytes, $pe) -ne 0x00004550 -or
        [BitConverter]::ToUInt16($Bytes, $pe + 24) -ne 0x20B) {
        throw 'the built binary is not a well-formed PE32+ file'
    }
    $tools = [Collections.Generic.List[object]]::new()
    $rich = -1
    for ($at = $pe - 8; $at -ge 0x40; $at -= 4) {
        if ([BitConverter]::ToUInt32($Bytes, $at) -eq 0x68636952) { $rich = $at; break }
    }
    if ($rich -ge 0) {
        # Every word between "DanS" and "Rich" is XORed with the key after "Rich"; three zero words
        # follow "DanS", then (product << 16 | build, count) pairs.
        $key = [BitConverter]::ToUInt32($Bytes, $rich + 4)
        $start = -1
        for ($at = $rich - 16; $at -ge 0x40; $at -= 4) {
            if (([BitConverter]::ToUInt32($Bytes, $at) -bxor $key) -eq 0x536E6144) { $start = $at; break }
        }
        if ($start -lt 0 -or ($rich - $start - 16) % 8 -ne 0 -or
            @(4, 8, 12 | Where-Object { ([BitConverter]::ToUInt32($Bytes, $start + $_) -bxor $key) -ne 0 }).Count) {
            throw 'the built binary''s Rich header is malformed'
        }
        for ($at = $start + 16; $at -lt ([decimal]$rich); $at += 8) {
            $id = [long]([BitConverter]::ToUInt32($Bytes, $at) -bxor $key)
            $tools.Add([ordered]@{ product = [int]($id -shr 16); build = [int]($id -band 0xFFFF)
                count = [long]([BitConverter]::ToUInt32($Bytes, $at + 4) -bxor $key) })
        }
    }
    return [ordered]@{ format = 'pe'; linker = "$($Bytes[$pe + 26]).$($Bytes[$pe + 27])"; tools = $tools.ToArray() }
}

function Read-VLiteS8ElfNumber([byte[]]$Bytes, [long]$At, [int]$Size) {
    if ($At -lt 0 -or $At + $Size -gt $Bytes.Length) { throw 'the built binary''s ELF headers are malformed' }
    if ($Size -eq 8) {
        $value = [BitConverter]::ToInt64($Bytes, [int]$At)
        if ($value -lt 0) { throw 'the built binary''s ELF headers are malformed' }
        return $value
    }
    if ($Size -eq 4) { return [long][BitConverter]::ToUInt32($Bytes, [int]$At) }
    return [long][BitConverter]::ToUInt16($Bytes, [int]$At)
}

function Get-VLiteS8ElfToolchain([byte[]]$Bytes) {
    # ELF64, little-endian: the section table, the section names, then .comment's strings in
    # order, each once.
    if ($Bytes[4] -ne 2 -or $Bytes[5] -ne 1) { throw 'the built binary is not a 64-bit little-endian ELF file' }
    $table = Read-VLiteS8ElfNumber $Bytes 0x28 8
    $entry = Read-VLiteS8ElfNumber $Bytes 0x3A 2
    $count = Read-VLiteS8ElfNumber $Bytes 0x3C 2
    $namesIndex = Read-VLiteS8ElfNumber $Bytes 0x3E 2
    $comments = [Collections.Generic.List[string]]::new()
    if ($count -eq 0) { return [ordered]@{ format = 'elf'; comments = $comments.ToArray() } }
    if ($entry -lt 0x40 -or $namesIndex -ge ([decimal]$count)) { throw 'the built binary''s ELF headers are malformed' }
    $sections = @(for ($index = 0; $index -lt ([decimal]$count); $index++) {
        $at = $table + $index * $entry
        [pscustomobject]@{ name = (Read-VLiteS8ElfNumber $Bytes $at 4); offset = (Read-VLiteS8ElfNumber $Bytes ($at + 0x18) 8)
            size = (Read-VLiteS8ElfNumber $Bytes ($at + 0x20) 8) }
    })
    $names = $sections[$namesIndex]
    if ($names.offset + $names.size -gt $Bytes.Length) { throw 'the built binary''s ELF headers are malformed' }
    foreach ($section in $sections) {
        if ($section.name -ge ([decimal]$names.size)) { throw 'the built binary''s ELF headers are malformed' }
        $nameAt = $names.offset + $section.name
        $nameEnd = [Array]::IndexOf($Bytes, [byte]0, [int]$nameAt, [int]($names.offset + $names.size - $nameAt))
        if ($nameEnd -lt 0) { throw 'the built binary''s ELF headers are malformed' }
        if ((-not [string]::Equals([Text.Encoding]::ASCII.GetString($Bytes, [int]$nameAt, [int]($nameEnd - $nameAt)), '.comment', [StringComparison]::Ordinal))) { continue }
        if ($section.offset + $section.size -gt $Bytes.Length) { throw 'the built binary''s ELF headers are malformed' }
        for ($at = $section.offset; $at -lt ([decimal]($section.offset + $section.size)); $at++) {
            if ($Bytes[$at] -ne 0 -and ($Bytes[$at] -lt 0x20 -or $Bytes[$at] -gt 0x7E)) { throw 'the built binary''s .comment holds an unexpected string' }
        }
        foreach ($text in ([Text.Encoding]::ASCII.GetString($Bytes, [int]$section.offset, [int]$section.size) -csplit "`0")) {
            if (-not $text) { continue }
            if ($text.Length -gt 256) { throw 'the built binary''s .comment holds an unexpected string' }
            if (-not $comments.Contains($text)) { $comments.Add($text) }
        }
    }
    return [ordered]@{ format = 'elf'; comments = $comments.ToArray() }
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
        [scriptblock]$Write = { param($Path, $Bytes) Write-VLiteS8NewFile $Path $Bytes },
        [scriptblock]$ConfigProbe = $script:VLiteS8CargoConfigProbe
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
    if ([Environment]::OSVersion.Platform -eq ([int][PlatformID]::Win32NT)) { $binary = 'vlite-server.exe' }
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
        # Ruling (b): cargo's config files, read from where the build runs, before any cargo call.
        $cargoHome = Get-VLiteS8CargoHome ([Environment]::GetEnvironmentVariables()) $worktree
        $cargoConfig = Get-VLiteS8CargoConfigRecords (Get-VLiteS8CargoConfigPaths $worktree $cargoHome) $worktree $ConfigProbe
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
        $toolchain = Get-VLiteS8BinaryToolchain $bytes
        $receipt = [ordered]@{ schema = $script:VLiteS8ToolBuildSchema; runId = $RunId; candidateSha = $CandidateSha
            worktreeHead = $CandidateSha; command = $command; targetDir = $targetDir; rustc = $rustc; cargo = $cargo
            environmentCleared = $unset; cargoHome = $cargoHome; cargoConfig = $cargoConfig; binary = $binary
            binarySha256 = $sha256; binaryBytes = $bytes.Length; binaryToolchain = $toolchain
            startedAtUtc = $started; endedAtUtc = [DateTimeOffset]::UtcNow.ToString('o') }
        $receiptBytes = [Text.UTF8Encoding]::new($false).GetBytes((ConvertTo-VLiteS8Canonical $receipt) + "`n")
        if ([IO.Directory]::Exists($outputDir) -or [IO.File]::Exists($outputDir)) {
            throw 'the tool output directory appeared during the build; a build never replaces one'
        }
        $null = [IO.Directory]::CreateDirectory($outputDir)
        $ownsOutput = $true
        $binaryPath = Join-Path $outputDir $binary
        & $Write $binaryPath $bytes
        if ((-not [string]::Equals((Get-VLiteS8Sha256 ([IO.File]::ReadAllBytes($binaryPath))), $sha256, [StringComparison]::Ordinal))) { throw 'the copied vlite-server differs from the build' }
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

function Assert-VLiteS8ToolBuild($Build, $Inputs, [byte[]]$Binary) {
    # Admission of the harness's own build receipt: this run's build of candidateSha, with the
    # pinned command and a recorded toolchain, of exactly the pinned tools.vliteServer, whose bytes
    # ($Binary) show the C toolchain the receipt records.
    $fields = 'binary,binaryBytes,binarySha256,binaryToolchain,candidateSha,cargo,cargoConfig,cargoHome,command,endedAtUtc,' +
        'environmentCleared,runId,rustc,schema,startedAtUtc,targetDir,worktreeHead'
    if ($Build -isnot [Collections.IDictionary] -or (-not [string]::Equals((Get-VLiteS8SortedKeys $Build), $fields, [StringComparison]::Ordinal))) {
        throw "tools.vliteServerBuild must hold exactly $fields"
    }
    if ((-not [string]::Equals($Build.schema, $script:VLiteS8ToolBuildSchema, [StringComparison]::Ordinal))) { throw 'unknown tool build receipt schema' }
    if ((-not [string]::Equals($Build.runId, $Inputs.runId, [StringComparison]::Ordinal)) -or (-not [string]::Equals($Build.candidateSha, $Inputs.candidateSha, [StringComparison]::Ordinal)) -or (-not [string]::Equals($Build.worktreeHead, $Inputs.candidateSha, [StringComparison]::Ordinal))) {
        throw "tools.vliteServerBuild is not this run's build of candidateSha"
    }
    $target = [string]$Build.targetDir
    if ($Build.targetDir -isnot [string] -or -not [IO.Path]::IsPathRooted($target) -or (-not [string]::Equals((Split-Path -Leaf $target), 'target', [StringComparison]::Ordinal)) -or
        (Split-Path -Leaf (Split-Path -Parent $target)) -cnotmatch "\Avlite-s8-build-$($Inputs.runId)-[0-9a-f]{32}\z") {
        throw 'tools.vliteServerBuild targetDir is not a fresh run-owned build directory'
    }
    $expected = @('cargo') + $script:VLiteS8ToolBuildArguments + @('--target-dir', $target)
    if ($Build.command -isnot [array] -or @($Build.command | Where-Object { $_ -isnot [string] }).Count -or
        (-not [string]::Equals(($Build.command -join "`n"), ($expected -join "`n"), [StringComparison]::Ordinal))) {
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
    if ($Build.cargoHome -isnot [string] -or -not [IO.Path]::IsPathRooted($Build.cargoHome)) {
        throw 'tools.vliteServerBuild cargoHome must be the absolute effective CARGO_HOME'
    }
    Assert-VLiteS8CargoConfigRecords $Build.cargoConfig (Join-Path (Split-Path -Parent $target) 'worktree') $Build.cargoHome
    if (([Array]::IndexOf([string[]]@('vlite-server', 'vlite-server.exe'), [string]$Build.binary) -lt 0) -or -not (Test-VLiteS8Int $Build.binaryBytes 1 ([long]::MaxValue)) -or
        (-not [string]::Equals($Build.binarySha256, $Inputs.tools.vliteServer.sha256, [StringComparison]::Ordinal))) {
        throw 'tools.vliteServerBuild did not produce exactly the pinned tools.vliteServer'
    }
    if ($null -eq $Binary -or (-not [string]::Equals((Get-VLiteS8Sha256 $Binary), $Build.binarySha256, [StringComparison]::Ordinal))) {
        throw 'tools.vliteServerBuild admission needs the pinned tools.vliteServer bytes'
    }
    if ((-not [string]::Equals((ConvertTo-VLiteS8Canonical $Build.binaryToolchain), (ConvertTo-VLiteS8Canonical (Get-VLiteS8BinaryToolchain $Binary)), [StringComparison]::Ordinal))) {
        throw 'tools.vliteServerBuild binaryToolchain is not the toolchain the pinned binary carries'
    }
    $relative = "vlite-server-build-$($Inputs.candidateSha)"
    if ((-not [string]::Equals($Inputs.tools.vliteServer.path, "$relative/$($Build.binary)", [StringComparison]::Ordinal)) -or (-not [string]::Equals($Inputs.tools.vliteServerBuild.path, "$relative/build.json", [StringComparison]::Ordinal))) {
        throw "tools.vliteServer and tools.vliteServerBuild must be the harness build outputs under $relative/"
    }
    try {
        $started = ConvertTo-VLiteS8InputTime $Build.startedAtUtc
        $ended = ConvertTo-VLiteS8InputTime $Build.endedAtUtc
    } catch { throw 'tools.vliteServerBuild startedAtUtc and endedAtUtc must be offset-bearing times' }
    if ($ended.UtcDateTime.Ticks -lt ([long]$started.UtcDateTime.Ticks)) { throw 'tools.vliteServerBuild ended before it started' }
}
