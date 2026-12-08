#Requires -Version 5.1
param([switch]$Mutants, [switch]$RedFirst, [string]$ModulePath = '')
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 's8-az-guard.test-helper.ps1')
$azGuard = Enter-VLiteS8AzGuard
if ($ModulePath.Length -ceq 0) { $ModulePath = Join-Path $PSScriptRoot 's8-go.ps1' }
$utf8 = [Text.UTF8Encoding]::new($false, $true)
$script:Checks = 0

function Assert-Go($Value, [string]$Label) {
    $script:Checks++
    if (-not $Value) { throw "assertion: $Label" }
}
function Same-Go($Actual, $Expected, [string]$Label) {
    Assert-Go ([string]::Equals([string]$Actual, [string]$Expected, [StringComparison]::Ordinal)) $Label
}
function Refuses-Go([scriptblock]$Action, [string]$Rule, [string]$Label) {
    $message = ''
    try { $null = & $Action } catch { $message = $_.Exception.Message }
    Same-Go $message "s8_go_refused: $Rule" $Label
}

# Each anchor must occur once. Mutants run on disk copies, in fresh processes of the current shell.
$mutations = [ordered]@{
    G00 = @('# S8 go: the candidate is the record-only child of the reviewed commit.',
        '# S8 go: comment-only control; the candidate is the record-only child of the reviewed commit.')
    G01 = @("if (-not (Test-VLiteS8GoMode `$Mode)) { Stop-VLiteS8Go 'mode' }", '')
    G02 = @("`$Head -cmatch '\A[0-9a-f]{40}\z'", "`$Head -match '\A[0-9a-f]{40}\z'")
    G03 = @("if (`$Now -isnot [DateTime] -or [int]`$Now.Kind -ne [int][DateTimeKind]::Utc) { Stop-VLiteS8Go 'now' }", '')
    G04 = @("`$null = Read-VLiteS8GoGit `$Git `$Repository @('cat-file', '-e', `$object) 'absent'", '')
    G05 = @("if ([int]`$bytes[`$i] -ne [int]`$canonical[`$i]) { Stop-VLiteS8Go 'record' }", '')
    G06 = @("if (-not `$named) { Stop-VLiteS8Go 'mode-not-named' }", '')
    G07 = @("Stop-VLiteS8Go 'parents'`n    }", "`$null = 0`n    }")
    G08 = @("Stop-VLiteS8Go 'diff'`n    }", "`$null = 0`n    }")
    G09 = @('[long]$committedAt.Subtract($Now).Ticks -gt', '[long]$committedAt.Subtract($Now).Ticks -ge')
    G10 = @('if ([long]$Now.Ticks -ge [long]$expiresAt.Ticks)', 'if ([long]$Now.Ticks -gt [long]$expiresAt.Ticks)')
    G11 = @('$script:VLiteS8GoHours = 72', '$script:VLiteS8GoHours = 73')
    G12 = @('$script:VLiteS8GoSkewSeconds = 300', '$script:VLiteS8GoSkewSeconds = 301')
    G13 = @("`$script:VLiteS8GoSchema = 'vlite.s8-go/2'", "`$script:VLiteS8GoSchema = 'vlite.s8-go/3'")
    G14 = @('[Array]::Sort($sorted, [StringComparer]::Ordinal)', '')
    G15 = @('($i -gt 0 -and [string]::Equals($sorted[$i], $sorted[$i - 1], [StringComparison]::Ordinal))', '$false')
    G16 = @('$process.StandardOutput.BaseStream.CopyTo($bytes)',
        '$decoded = $process.StandardOutput.ReadToEnd(); $encoded = [Text.Encoding]::UTF8.GetBytes($decoded); $bytes.Write($encoded, 0, $encoded.Length)')
    # L1-F2: the git environment and the repository binding.
    G17 = @('    Clear-VLiteS8GitEnvironment $info', '')
    G18 = @("`$name.ToUpperInvariant().StartsWith('GIT_', [StringComparison]::Ordinal)", "`$name.StartsWith('GIT_', [StringComparison]::Ordinal)")
    G19 = @(".StartsWith('GIT_', [StringComparison]::Ordinal)", ".StartsWith('GIT_DIR', [StringComparison]::Ordinal)")
    G20 = @(' -or -not (Test-VLiteS8GitTopLevel $top.TrimEnd([char]10) $Repository)', '')
    G21 = @('$comparison = [StringComparison]::OrdinalIgnoreCase', '$comparison = [StringComparison]::Ordinal')
    G22 = @('$named = [IO.Path]::GetFullPath($Repository).TrimEnd(', '$named = $Repository.TrimEnd(')
    G23 = @("`$named = [IO.Path]::GetFullPath(`$Repository).TrimEnd([char[]]@('\', '/'))", '$named = [IO.Path]::GetFullPath($Repository)')
    G24 = @("`$top -cmatch '\A[^\r\n]+\n\z'", '$true')
    # Batch 73: Run joins the go's modes, compared ordinally by one list for the record and the gate.
    G25 = @("`$script:VLiteS8GoModes = [string[]]@('Image', 'Rehearsal', 'Run')", "`$script:VLiteS8GoModes = [string[]]@('Image', 'Rehearsal')")
    G26 = @('[StringComparison]::Ordinal)) { return $true }', '[StringComparison]::OrdinalIgnoreCase)) { return $true }')
    G27 = @("@('Image', 'Rehearsal', 'Run')", "@('Image', 'Rehearsal', 'Run', 'Postflight')")
    G28 = @('if (-not (Test-VLiteS8GoMode $sorted[$i]) -or', 'if ($false -or')
    G29 = @('$sorted = [string[]]$Modes.Clone()', '$sorted = $Modes')
    # Batch 74: go version 2 and landed (the coordinator's ruling Q4).
    G30 = @("if (`$null -eq (Get-Variable -Name VLiteS8ScenarioPrerequisites -Scope Script -ValueOnly -ErrorAction Ignore)) { . (Join-Path `$PSScriptRoot 's8-scenarios.ps1') }", '')
    G31 = @("if (`$run -and -not `$Attests) { Stop-VLiteS8Go 'record' }", '')
    G32 = @("if (`$Attests -and -not `$run) { Stop-VLiteS8Go 'record' }", '')
    G33 = @("if (-not (Test-VLiteS8GoLanded `$attested[`$j])) { Stop-VLiteS8Go 'record' }", '')
    G34 = @('[Array]::Sort($attested, [StringComparer]::Ordinal)', '')
    G35 = @("if (`$j -gt 0 -and [string]::Equals(`$attested[`$j], `$attested[`$j - 1], [StringComparison]::Ordinal)) { Stop-VLiteS8Go 'record' }", '')
    G36 = @("if (`$run -or `$Attests) { Stop-VLiteS8Go 'record' }", "if (`$Attests) { Stop-VLiteS8Go 'record' }")
    G37 = @("if (`$run -or `$Attests) { Stop-VLiteS8Go 'record' }", "if (`$run) { Stop-VLiteS8Go 'record' }")
    G38 = @("-Attests (`$PSBoundParameters.ContainsKey('Landed'))", '-Attests ($null -ne $Landed -and $Landed.Count -gt 0)')
    G39 = @('[string]::Equals([string]$prerequisite, $Name, [StringComparison]::Ordinal)',
        '[string]::Equals([string]$prerequisite, $Name, [StringComparison]::OrdinalIgnoreCase)')
    G40 = @('[string]::Equals([string]$prerequisite, $Name, [StringComparison]::Ordinal)', '([string]$prerequisite -ceq $Name)')
    G41 = @('$attested = [string[]]$Landed.Clone()', '$attested = $Landed')
    G42 = @("`$script:VLiteS8GoSchemaOne = 'vlite.s8-go/1'", "`$script:VLiteS8GoSchemaOne = 'vlite.s8-go/0'")
    G43 = @('if ($attests) { $attestation = [string[]]$landed }', '')
    G44 = @("if (`$null -eq (Get-Variable -Name VLiteS8ScenarioPrerequisites -Scope Script -ValueOnly -ErrorAction Ignore)) { . (Join-Path `$PSScriptRoot 's8-scenarios.ps1') }",
        ". (Join-Path `$PSScriptRoot 's8-scenarios.ps1')")
    G45 = @("if ([string]::Equals(`$member.Name, 'landed', [StringComparison]::Ordinal)) {", 'if ($false) {')
    G46 = @('-Schema $record.schema', '-Schema $script:VLiteS8GoSchema')
    G47 = @('ConvertTo-VLiteS8GoRecord -Schema $script:VLiteS8GoSchema -Reviewed $Reviewed',
        'ConvertTo-VLiteS8GoRecord -Schema $script:VLiteS8GoSchemaOne -Reviewed $Reviewed')
    G48 = @("if (`$null -eq `$Landed) { Stop-VLiteS8Go 'record' }", '')
    # The load reads the list through Get-Variable, so a caller under strict mode loads the go alone (S3, at 7f0eb0f5).
    G49 = @('(Get-Variable -Name VLiteS8ScenarioPrerequisites -Scope Script -ValueOnly -ErrorAction Ignore)', '$script:VLiteS8ScenarioPrerequisites')
}

$temp = [IO.Path]::GetTempPath().TrimEnd([char[]]@('\', '/'))
$root = Join-Path $temp ('vlite-s8-go-' + [Guid]::NewGuid().ToString('N'))
$null = [IO.Directory]::CreateDirectory($root)
try {
    if ($Mutants -or $RedFirst) {
        $source = [IO.File]::ReadAllText($ModulePath).Replace("`r`n", "`n")
        $shell = (Get-Process -Id $PID).Path
        # Batch 74: the module loads s8-scenarios.ps1 from its own folder, so each copy finds it beside it.
        [IO.File]::Copy((Join-Path ([IO.Path]::GetDirectoryName($ModulePath)) 's8-scenarios.ps1'), (Join-Path $root 's8-scenarios.ps1'))
        $names = @()
        if ($RedFirst) { $names += 'red-first' }
        if ($Mutants) { $names += @($mutations.Keys) }
        foreach ($name in $names) {
            if ($name -ceq 'red-first') {
                $changed = $source + @'

function Test-VLiteS8Go {
    param([string]$Repository, [string]$Head, [string]$Mode, $Now, [scriptblock]$Git)
    return [ordered]@{ go = $Head; reviewed = $Head; modes = @($Mode); landed = [string[]]@(); committedAt = ''; expiresAt = '' }
}
'@
            } else {
                $pair = $mutations[$name]
                $at = $source.IndexOf($pair[0], [StringComparison]::Ordinal)
                if ($at -lt 0 -or $source.IndexOf($pair[0], $at + 1, [StringComparison]::Ordinal) -ge 0) {
                    throw "Mutant anchor must occur exactly once: $name"
                }
                $changed = $source.Replace($pair[0], $pair[1])
            }
            $copy = Join-Path $root "$name.ps1"
            [IO.File]::WriteAllText($copy, $changed, $utf8)
            $tokens = $null
            $parseErrors = $null
            $null = [Management.Automation.Language.Parser]::ParseFile($copy, [ref]$tokens, [ref]$parseErrors)
            if ($parseErrors.Count -gt 0) { throw "Mutant did not parse: $name" }
            $ErrorActionPreference = 'Continue'
            $output = @(& $shell -NoProfile -NonInteractive -ExecutionPolicy Bypass -File $PSCommandPath -ModulePath $copy 2>&1 |
                ForEach-Object { [string]$_ })
            $code = $LASTEXITCODE
            $ErrorActionPreference = 'Stop'
            $text = $output -join "`n"
            if ($name -ceq 'G00') {
                if ($code -cne 0 -or -not ($text -cmatch 's8-go: [0-9]+ checks passed')) {
                    throw "G00 control failed: $text"
                }
                Write-Output "G00 SURVIVED ($($output[-1]))"
            } else {
                if ($code -ceq 0 -or -not $text.Contains('assertion:')) {
                    throw "$name was not killed by a suite assertion: $text"
                }
                Write-Output "$name KILLED"
            }
        }
        Exit-VLiteS8AzGuard $azGuard
        if ($RedFirst) { Write-Output 's8-go red-first: always-pass stub failed the suite' }
        if ($Mutants) { Write-Output "s8-go mutants: $($mutations.Count - 1) killed, G00 survived" }
        return
    }

    . $ModulePath
    $script:SavedEnvironment = @{}
    foreach ($name in @('GIT_AUTHOR_DATE', 'GIT_COMMITTER_DATE', 'GIT_INDEX_FILE', 'GIT_DIR', 'GIT_WORK_TREE')) {
        $script:SavedEnvironment[$name] = [Environment]::GetEnvironmentVariable($name, 'Process')
        if (Test-Path "Env:\$name") { Remove-Item "Env:\$name" }
    }
    $env:GIT_AUTHOR_DATE = '2026-12-01T00:00:00Z'
    $env:GIT_COMMITTER_DATE = '2026-12-01T00:00:00Z'
    $clock = [DateTime]::new(2026, 12, 1, 0, 0, 0, [DateTimeKind]::Utc)
    $hooks = Join-Path $root 'empty-hooks'
    $null = [IO.Directory]::CreateDirectory($hooks)

    function Git-Go([string]$Repo, [string[]]$Arguments) {
        $previous = $ErrorActionPreference
        $ErrorActionPreference = 'Continue'
        $output = @(& git -C $Repo -c core.autocrlf=false -c core.safecrlf=false -c commit.gpgsign=false `
            -c "core.hooksPath=$hooks" @Arguments 2>&1 | ForEach-Object { [string]$_ })
        $code = $LASTEXITCODE
        $ErrorActionPreference = $previous
        if ($code -cne 0) { throw "fixture git failed: $($Arguments -join ' '): $($output -join '; ')" }
        return ($output -join "`n")
    }
    function Init-Go([string]$Name) {
        $repo = Join-Path $root $Name
        $null = [IO.Directory]::CreateDirectory($repo)
        $null = Git-Go $repo @('init', '--quiet')
        $null = Git-Go $repo @('config', 'user.name', 'S8 go test')
        $null = Git-Go $repo @('config', 'user.email', 's8-go@example.invalid')
        return $repo
    }
    $repo = Init-Go 'repository with spaces'
    [IO.File]::WriteAllText((Join-Path $repo 'baseline.txt'), "reviewed`n", $utf8)
    $null = Git-Go $repo @('add', '--all')
    $null = Git-Go $repo @('commit', '--quiet', '-m', 'reviewed')
    $reviewed = Git-Go $repo @('rev-parse', 'HEAD')
    $path = Join-Path $repo 'deploy\azure-container-apps\ha\s8-go.json'
    $null = [IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($path))
    $goodText = '{"modes":["Image","Rehearsal"],"reviewed":"' + $reviewed + '","schema":"vlite.s8-go/1"}' + "`n"
    [IO.File]::WriteAllText($path, $goodText, $utf8)
    $null = Git-Go $repo @('add', '--all')
    $null = Git-Go $repo @('commit', '--quiet', '-m', 'go')
    $head = Git-Go $repo @('rev-parse', 'HEAD')
    Same-Go (Git-Go $repo @('status', '--porcelain')) '' 'passing checkout is clean'
    Same-Go (Git-Go $repo @('rev-parse', 'HEAD')) $head 'passing checkout is at the candidate'

    # Detached fixture objects use a separate index; the passing checkout stays clean and at its candidate.
    $env:GIT_INDEX_FILE = Join-Path $root 'fixture-index'
    function Commit-Go([byte[]]$Bytes, [string]$Base = $reviewed, [string[]]$Parents = @($Base), [switch]$Extra) {
        $null = Git-Go $repo @('read-tree', $Base)
        $blobFile = Join-Path $root 'fixture-blob'
        [IO.File]::WriteAllBytes($blobFile, $Bytes)
        $blob = Git-Go $repo @('hash-object', '-w', '--', $blobFile)
        $null = Git-Go $repo @('update-index', '--add', '--cacheinfo', "100644,$blob,deploy/azure-container-apps/ha/s8-go.json")
        if ($Extra) {
            $null = Git-Go $repo @('update-index', '--add', '--cacheinfo', "100644,$blob,extra.txt")
        }
        $tree = Git-Go $repo @('write-tree')
        $args = @('commit-tree', $tree, '-m', 'fixture')
        foreach ($parent in $Parents) { $args += @('-p', $parent) }
        return (Git-Go $repo $args)
    }
    function Gate-Go([string]$Sha = $head, [string]$Mode = 'Image', $Now = $clock, [scriptblock]$Git) {
        Test-VLiteS8Go -Repository $repo -Head $Sha -Mode $Mode -Now $Now -Git $Git
    }
    function Accept-Go([string]$Sha = $head, [string]$Mode = 'Image', $Now = $clock, [scriptblock]$Git) {
        try { return (Gate-Go -Sha $Sha -Mode $Mode -Now $Now -Git $Git) }
        catch { throw "assertion: expected gate success: $($_.Exception.Message)" }
    }
    function Record-Go([string]$Reviewed, [string[]]$Modes, [string[]]$Landed) {
        $attestation = @{}
        if ($PSBoundParameters.ContainsKey('Landed')) { $attestation['Landed'] = $Landed }
        try { return ,(New-VLiteS8GoRecord $Reviewed $Modes @attestation) }
        catch { throw "assertion: expected a go record for $($Modes -join ','): $($_.Exception.Message)" }
    }

    # Start with a refusal so an always-pass stub fails for the intended reason.
    Refuses-Go { Gate-Go -Mode 'Postflight' -Sha 'bad' -Now 'bad' } 'mode' 'mode precedes head and now'
    foreach ($mode in @('image', 'rehearsal', 'run', 'RUN', 'Run ', '', 'IMAGE', 'Postflight', 'Cleanup', 'Plan')) {
        Refuses-Go { Gate-Go -Mode $mode } 'mode' "mode is ordinal: $mode"
    }
    foreach ($sha in @('bad', $head.ToUpperInvariant(), ($head + "`n"))) {
        Refuses-Go { Gate-Go -Sha $sha -Now 'bad' } 'head' 'head precedes now and is lowercase hex'
    }
    foreach ($now in @($clock.ToString('o'), [DateTime]::SpecifyKind($clock, [DateTimeKind]::Unspecified),
        [DateTime]::SpecifyKind($clock, [DateTimeKind]::Local), $null)) {
        Refuses-Go { Gate-Go -Now $now } 'now' 'now requires an actual UTC DateTime'
    }
    $empty = Init-Go 'absent repository'
    $null = Git-Go $empty @('commit', '--allow-empty', '--quiet', '-m', 'root without record')
    $absent = Git-Go $empty @('rev-parse', 'HEAD')
    Refuses-Go { Test-VLiteS8Go -Repository $empty -Head $absent -Mode Image -Now $clock } 'absent' 'record absent'
    Refuses-Go { Gate-Go -Sha ('f' * 40) } 'absent' 'unresolvable head'

    # L1-F2: no inherited GIT_* variable reaches the gate's git, and the repository it reads is Repository itself.
    # Every case is recorded before the one assertion, so a run against the pre-change module lists each it fails.
    $l1 = [Collections.Generic.List[string]]::new()
    function Expect-L1([bool]$Value, [string]$Label) { $script:Checks++; if (-not $Value) { $l1.Add($Label) } }
    function Get-L1Message([scriptblock]$Action) { try { $null = & $Action; return '' } catch { return $_.Exception.Message } }
    $windows = [int][Environment]::OSVersion.Platform -eq [int][PlatformID]::Win32NT
    $savedGit = @{}
    foreach ($entry in @([Environment]::GetEnvironmentVariables('Process').GetEnumerator())) {
        $name = [string]$entry.Key
        if ($name.ToUpperInvariant().StartsWith('GIT_', [StringComparison]::Ordinal)) { $savedGit[$name] = [string]$entry.Value }
    }
    foreach ($name in @($savedGit.Keys)) { [Environment]::SetEnvironmentVariable($name, [NullString]::Value, 'Process') }
    try {
        $env:GIT_AUTHOR_DATE = '2026-12-01T00:00:00Z'
        $env:GIT_COMMITTER_DATE = '2026-12-01T00:00:00Z'
        # The reviewer's fixture: another clean repository whose HEAD is a valid go of its own.
        $foreign = Init-Go 'foreign repository'
        [IO.File]::WriteAllText((Join-Path $foreign 'baseline.txt'), "foreign`n", $utf8)
        $null = Git-Go $foreign @('add', '--all')
        $null = Git-Go $foreign @('commit', '--quiet', '-m', 'foreign reviewed')
        $foreignReviewed = Git-Go $foreign @('rev-parse', 'HEAD')
        $foreignRecord = Join-Path $foreign 'deploy\azure-container-apps\ha\s8-go.json'
        $null = [IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($foreignRecord))
        [IO.File]::WriteAllBytes($foreignRecord, (New-VLiteS8GoRecord $foreignReviewed @('Image', 'Rehearsal')))
        $null = Git-Go $foreign @('add', '--all')
        $null = Git-Go $foreign @('commit', '--quiet', '-m', 'foreign go')
        $foreignHead = Git-Go $foreign @('rev-parse', 'HEAD')
        foreach ($name in @('GIT_AUTHOR_DATE', 'GIT_COMMITTER_DATE')) { [Environment]::SetEnvironmentVariable($name, [NullString]::Value, 'Process') }
        $foreignGit = Join-Path $foreign '.git'
        $foreignObjects = Join-Path $foreignGit 'objects'
        Expect-L1 ((Get-L1Message { Test-VLiteS8Go -Repository $foreign -Head $foreignHead -Mode Image -Now $clock }) -ceq '') `
            'control: the foreign go passes in its own repository'
        Expect-L1 ((Get-L1Message { Gate-Go -Sha $foreignHead }) -ceq 's8_go_refused: absent') 'control: the foreign go is not in Repository'
        $redirects = [ordered]@{
            'GIT_DIR and GIT_WORK_TREE' = @{ GIT_DIR = $foreignGit; GIT_WORK_TREE = $foreign }
            'GIT_DIR' = @{ GIT_DIR = $foreignGit }
            'GIT_OBJECT_DIRECTORY' = @{ GIT_OBJECT_DIRECTORY = $foreignObjects }
            'GIT_ALTERNATE_OBJECT_DIRECTORIES' = @{ GIT_ALTERNATE_OBJECT_DIRECTORIES = $foreignObjects }
            'GIT_COMMON_DIR' = @{ GIT_COMMON_DIR = $foreignGit }
        }
        if ($windows) { $redirects['git_dir, in lower case'] = @{ git_dir = $foreignGit } }
        foreach ($case in $redirects.Keys) {
            $set = $redirects[$case]
            foreach ($name in $set.Keys) { [Environment]::SetEnvironmentVariable($name, $set[$name], 'Process') }
            try { $message = Get-L1Message { Gate-Go -Sha $foreignHead } }
            finally { foreach ($name in $set.Keys) { [Environment]::SetEnvironmentVariable($name, [NullString]::Value, 'Process') } }
            Expect-L1 ($message -ceq 's8_go_refused: absent') "$case redirects the gate to the foreign go ($message)"
        }

        # Each variable alone, observed in the environment git passes on: every name the coordinator listed, git's own
        # list (git rev-parse --local-env-vars) and two in other letter cases. A marker in its value must not reach git.
        $gitOwn = @(& git -C $repo rev-parse --local-env-vars)
        Expect-L1 ($LASTEXITCODE -eq 0 -and $gitOwn.Count -gt 0) 'git lists its local environment variables'
        $names = [Collections.Generic.List[string]]::new()
        foreach ($name in (@('GIT_DIR', 'GIT_WORK_TREE', 'GIT_INDEX_FILE', 'GIT_OBJECT_DIRECTORY', 'GIT_ALTERNATE_OBJECT_DIRECTORIES',
                'GIT_COMMON_DIR', 'GIT_NAMESPACE', 'GIT_CEILING_DIRECTORIES', 'GIT_CONFIG', 'GIT_CONFIG_GLOBAL', 'GIT_CONFIG_SYSTEM',
                'GIT_CONFIG_NOSYSTEM', 'GIT_CONFIG_PARAMETERS', 'GIT_CONFIG_COUNT', 'GIT_CONFIG_KEY_0', 'GIT_CONFIG_VALUE_0',
                'GIT_EXEC_PATH', 'GIT_REPLACE_REF_BASE', 'GIT_NO_REPLACE_OBJECTS') + $gitOwn + @('git_dir', 'Git_Config_Parameters'))) {
            if (-not $names.Contains([string]$name)) { $names.Add([string]$name) }
        }
        $env:S8_L1_PROBE = 'inherited'
        $number = 0
        foreach ($name in $names) {
            $number++
            $marker = 's8l1marker' + $number + 'x' + [Guid]::NewGuid().ToString('N')
            [Environment]::SetEnvironmentVariable($name, (Join-Path $root $marker), 'Process')
            $result = $null
            try { $result = Invoke-VLiteS8GoGit -Repository $repo -Arguments @('-c', 'alias.s8env=!env', 's8env') } catch { }
            finally { [Environment]::SetEnvironmentVariable($name, [NullString]::Value, 'Process') }
            $text = ''
            if ($null -ne $result -and $result.Stdout -is [byte[]]) { $text = [Text.Encoding]::UTF8.GetString($result.Stdout) }
            Expect-L1 ($null -ne $result -and $result.ExitCode -eq 0 -and $text.Contains('S8_L1_PROBE=inherited') -and
                -not $text.Contains($marker)) "$name reaches git"
        }
        [Environment]::SetEnvironmentVariable('S8_L1_PROBE', [NullString]::Value, 'Process')

        # The repository git reads is Repository itself: not a checkout above it, the caller's directory, or a link's target.
        foreach ($case in @(@((Join-Path $repo 'deploy'), 'a subdirectory of a checkout'), @('', 'an empty path, which is the caller''s directory'))) {
            $message = Get-L1Message { Test-VLiteS8Go -Repository $case[0] -Head $head -Mode Image -Now $clock }
            Expect-L1 ($message -ceq 's8_go_refused: repository') "$($case[1]) is read as the repository ($message)"
        }
        $plain = Join-Path $root 'not a repository'
        $null = [IO.Directory]::CreateDirectory($plain)
        $message = Get-L1Message { Test-VLiteS8Go -Repository $plain -Head $head -Mode Image -Now $clock }
        Expect-L1 ($message -ceq 's8_go_refused: repository') "a directory outside every checkout is not refused as the repository ($message)"
        $spellings = @($repo.Replace('\', '/'))
        if ($windows) { $spellings += @(($repo + '\'), $repo.ToUpperInvariant()) }
        foreach ($spelling in $spellings) {
            $message = Get-L1Message { Test-VLiteS8Go -Repository $spelling -Head $head -Mode Image -Now $clock }
            Expect-L1 ($message -ceq '') "the repository spelled $spelling is not bound ($message)"
        }
        if ($windows) {
            $junction = Join-Path $root 'junction to the repository'
            $null = & $env:ComSpec /c "mklink /J `"$junction`" `"$repo`"" 2>&1
            try {
                Expect-L1 ($LASTEXITCODE -eq 0) 'the junction fixture exists'
                $message = Get-L1Message { Test-VLiteS8Go -Repository $junction -Head $head -Mode Image -Now $clock }
                Expect-L1 ($message -ceq 's8_go_refused: repository') "a junction to the checkout is bound ($message)"
            } finally { if ([IO.Directory]::Exists($junction)) { [IO.Directory]::Delete($junction) } }
        }
        foreach ($answer in @($repo, "$repo`n$repo`n", "`n")) {
            $top = {
                param([string]$Repository, [string[]]$Arguments)
                if ($Arguments[0] -ceq 'rev-parse') { return @{ ExitCode = 0; Stdout = [Text.Encoding]::UTF8.GetBytes($answer) } }
                Invoke-VLiteS8GoGit -Repository $Repository -Arguments $Arguments
            }.GetNewClosure()
            $message = Get-L1Message { Gate-Go -Git $top }
            Expect-L1 ($message -ceq 's8_go_refused: repository') "the top level must be one LF-terminated line ($message)"
        }

        # The shared helpers: Clear-VLiteS8GitEnvironment strips every name above, GIT_PREFIX too (git sets that one itself for an alias,
        # so the observation cannot show it inherited), and GIT_* names in any case, and only those.
        $unit = Get-L1Message {
            $info = [Diagnostics.ProcessStartInfo]::new()
            foreach ($name in (@($names) + @('git_index_file', 'Git_Config_Count', 'GITX', 'MY_GIT_DIR', 'S8_L1_KEPT'))) {
                $info.EnvironmentVariables[$name] = 'set'
            }
            Clear-VLiteS8GitEnvironment $info
            $left = @(foreach ($key in @($info.EnvironmentVariables.Keys)) {
                if (([string]$key).ToUpperInvariant().StartsWith('GIT_', [StringComparison]::Ordinal)) { $key }
            })
            if ($left.Count -ne 0) { throw "left $($left -join ',')" }
            foreach ($name in @('GITX', 'MY_GIT_DIR', 'S8_L1_KEPT')) {
                if (-not $info.EnvironmentVariables.ContainsKey($name)) { throw "removed $name" }
            }
            if (-not (Test-VLiteS8GitTopLevel ($repo.Replace('\', '/')) $repo) -or (Test-VLiteS8GitTopLevel '' $repo) -or
                (Test-VLiteS8GitTopLevel $repo '') -or (Test-VLiteS8GitTopLevel $repo (Join-Path $repo 'deploy'))) { throw 'top level' }
        }
        Expect-L1 ($unit -ceq '') "the shared helpers ($unit)"
    } finally {
        foreach ($name in @('GIT_AUTHOR_DATE', 'GIT_COMMITTER_DATE', 'S8_L1_PROBE')) { [Environment]::SetEnvironmentVariable($name, [NullString]::Value, 'Process') }
        foreach ($name in @($savedGit.Keys)) { [Environment]::SetEnvironmentVariable($name, $savedGit[$name], 'Process') }
    }
    Assert-Go ($l1.Count -eq 0) "L1-F2: $($l1 -join '; ')"

    # Batch 74 (the coordinator's ruling Q4): go version 2 and landed. A record naming Run attests what has landed: a
    # sorted, unique subset of the scenario table's prerequisites, $script:VLiteS8ScenarioPrerequisites, which
    # s8-scenarios.ps1 holds and the module loads (this suite never loads it). Only a record naming Run holds landed,
    # and an empty list is an attestation. Version 1, go-1b's and go-2's records, stays admitted for Image and
    # Rehearsal; one naming Run refuses, since it can't attest landed. Every case is recorded before the one assertion,
    # so a run against the pre-change module lists each it fails.
    $v2 = [Collections.Generic.List[string]]::new()
    function Expect-V2([bool]$Value, [string]$Label) { $script:Checks++; if (-not $Value) { $v2.Add($Label) } }
    function Test-V2Same($Actual, $Expected) { [string]::Equals([string]$Actual, [string]$Expected, [StringComparison]::Ordinal) }
    function Get-V2Message([scriptblock]$Action) { try { $null = & $Action; return '' } catch { return $_.Exception.Message } }
    function Get-V2Text([scriptblock]$Action) {
        try { $made = & $Action } catch { return "refused: $($_.Exception.Message)" }
        if ($made -isnot [byte[]]) { return 'not bytes' }
        return $utf8.GetString($made)
    }
    function Get-V2Gate([string]$Sha, [string]$Mode) {
        try { return @{ Result = (Gate-Go -Sha $Sha -Mode $Mode); Message = '' } }
        catch { return @{ Result = $null; Message = $_.Exception.Message } }
    }
    function Format-V2Name([string]$Text) {
        -join @(foreach ($c in $Text.ToCharArray()) { if ([int]$c -lt 0x20 -or [int]$c -gt 0x7E) { 'U+{0:X4}' -f [int]$c } else { [string]$c } })
    }
    Expect-V2 ((Test-Path -LiteralPath 'Function:\Get-VLiteS8Scenarios') -and $null -ne $script:VLiteS8ScenarioPrerequisites -and
        @($script:VLiteS8ScenarioPrerequisites).Count -gt 0) 'the go loads s8-scenarios.ps1, the one list of prerequisites'
    $v1Tail = '"reviewed":"' + $reviewed + '","schema":"vlite.s8-go/1"}' + "`n"
    $v2Tail = '"reviewed":"' + $reviewed + '","schema":"vlite.s8-go/2"}' + "`n"
    # The constructor writes version 2. The coordinator's call is unchanged: Image and Rehearsal, without landed.
    Expect-V2 (Test-V2Same (Get-V2Text { New-VLiteS8GoRecord $reviewed @('Image', 'Rehearsal') }) ('{"modes":["Image","Rehearsal"],' + $v2Tail)) `
        'the constructor writes version 2, and a record without Run holds no landed'
    foreach ($case in @(
        @(@('Run'), @(), '{"landed":[],"modes":["Run"],', 'Run with nothing landed'),
        @(@('Run'), @('K2b'), '{"landed":["K2b"],"modes":["Run"],', 'Run with K2b landed'),
        @(@('Run'), @('S5 slice E'), '{"landed":["S5 slice E"],"modes":["Run"],', 'Run with S5 slice E landed'),
        @(@('Run'), @('S5 slice E', 'K2b'), '{"landed":["K2b","S5 slice E"],"modes":["Run"],', 'landed sorted ordinally'),
        @(@('Run', 'Image'), @('K2b', 'S5 slice E'), '{"landed":["K2b","S5 slice E"],"modes":["Image","Run"],', 'Image and Run'),
        @(@('Run', 'Rehearsal', 'Image'), @(), '{"landed":[],"modes":["Image","Rehearsal","Run"],', 'every mode')
    )) {
        $modes = $case[0]
        $landed = $case[1]
        Expect-V2 (Test-V2Same (Get-V2Text { New-VLiteS8GoRecord $reviewed $modes -Landed $landed }) ($case[2] + $v2Tail)) "the constructor's bytes: $($case[3])"
    }
    # Each name the scenario table lists is a prerequisite on its own.
    foreach ($name in $script:VLiteS8ScenarioPrerequisites) {
        Expect-V2 (Test-V2Same (Get-V2Text { New-VLiteS8GoRecord $reviewed @('Run') -Landed @($name) }) ('{"landed":["' + $name + '"],"modes":["Run"],' + $v2Tail)) `
            "the listed prerequisite '$name' is admitted"
    }
    [string[]]$callerLanded = @('S5 slice E', 'K2b')
    $null = Get-V2Text { New-VLiteS8GoRecord $reviewed @('Run') -Landed $callerLanded }
    Expect-V2 (Test-V2Same ($callerLanded -join '|') 'S5 slice E|K2b') 'the constructor does not sort the supplied landed array'
    foreach ($case in @(
        @('Run without -Landed', { New-VLiteS8GoRecord $reviewed @('Run') }),
        @('Image and Run without -Landed', { New-VLiteS8GoRecord $reviewed @('Image', 'Run') }),
        @('landed for Image', { New-VLiteS8GoRecord $reviewed @('Image') -Landed @() }),
        @('landed for Image and Rehearsal', { New-VLiteS8GoRecord $reviewed @('Image', 'Rehearsal') -Landed @('K2b') }),
        @('a null landed', { New-VLiteS8GoRecord $reviewed @('Run') -Landed $null }),
        @('a duplicate', { New-VLiteS8GoRecord $reviewed @('Run') -Landed @('K2b', 'K2b') }),
        @('a duplicate among others', { New-VLiteS8GoRecord $reviewed @('Run') -Landed @('K2b', 'S5 slice E', 'K2b') })
    )) {
        Expect-V2 (Test-V2Same (Get-V2Message $case[1]) 's8_go_refused: record') "the constructor refuses $($case[0])"
    }
    # Ordinal: a case variant, a near name, or a listed name with an invisible character is not a prerequisite.
    foreach ($name in @('k2b', 'K2B', 'K2', 'K1b', ' K2b', 'K2b ', 'S5 slice e', 'S5 Slice E', 'S5  slice E', 'S5', '', 'Run', 'Image',
        ('K2b' + [char]0x00AD), ('K2b' + [char]0x200B), ('K2b' + [char]0x200D), ([string][char]0x00AD + 'K2b'), ('S5 slice E' + [char]0xFEFF))) {
        Expect-V2 (Test-V2Same (Get-V2Message { New-VLiteS8GoRecord $reviewed @('Run') -Landed @($name) }) 's8_go_refused: record') `
            "the constructor refuses landed '$(Format-V2Name $name)'"
    }
    # One source: the go reads the scenario table's list when it checks a name, not a copy of its own, and loading the go
    # again keeps a list a caller has already loaded.
    $savedPrerequisites = $script:VLiteS8ScenarioPrerequisites
    try {
        $script:VLiteS8ScenarioPrerequisites = @('K2b', 'X9 swapped')
        Expect-V2 (Test-V2Same (Get-V2Text { New-VLiteS8GoRecord $reviewed @('Run') -Landed @('X9 swapped') }) ('{"landed":["X9 swapped"],"modes":["Run"],' + $v2Tail)) `
            'the go reads the scenario list it is given'
        Expect-V2 (Test-V2Same (Get-V2Message { New-VLiteS8GoRecord $reviewed @('Run') -Landed @('S5 slice E') }) 's8_go_refused: record') `
            'a name the scenario list no longer holds is not a prerequisite'
        $script:VLiteS8ScenarioPrerequisites = @('sentinel')
        . $ModulePath
        Expect-V2 (Test-V2Same (@($script:VLiteS8ScenarioPrerequisites) -join '|') 'sentinel') 'loading the go again keeps a scenario list already loaded'
    } finally { $script:VLiteS8ScenarioPrerequisites = $savedPrerequisites }
    # A caller under Set-StrictMode -Version Latest (s8-capacity.ps1's suite) loads the go alone, in a fresh process of
    # this shell: its load reads no variable before it is set, and finds the one list beside it.
    $strictProbe = Join-Path $root 'strict-load.ps1'
    [IO.File]::WriteAllText($strictProbe, ("param([string]`$Path)`nSet-StrictMode -Version Latest`n`$ErrorActionPreference = 'Stop'`n" +
        "try { . `$Path; [Console]::Out.Write('loaded ' + (@(`$script:VLiteS8ScenarioPrerequisites) -join '|')) }`n" +
        "catch { [Console]::Out.Write('refused ' + `$_.Exception.Message); exit 3 }`n"), $utf8)
    $ErrorActionPreference = 'Continue'
    $strictOut = @(& (Get-Process -Id $PID).Path -NoProfile -NonInteractive -ExecutionPolicy Bypass -File $strictProbe -Path $ModulePath 2>&1 |
        ForEach-Object { [string]$_ })
    $strictCode = $LASTEXITCODE
    $ErrorActionPreference = 'Stop'
    Expect-V2 ($strictCode -eq 0 -and (Test-V2Same ($strictOut -join "`n") ('loaded ' + (@($script:VLiteS8ScenarioPrerequisites) -join '|')))) `
        "the go does not load alone under strict mode: $($strictOut -join ' / ')"
    # The gate admits each record for the modes it names, and returns landed: the record's, or empty without Run.
    foreach ($case in @(
        @(('{"modes":["Image","Rehearsal"],' + $v1Tail), @('Image', 'Rehearsal'), @('Run'), '', 'go-1b''s version 1 record'),
        @(('{"modes":["Image"],' + $v1Tail), @('Image'), @('Rehearsal', 'Run'), '', 'a version 1 Image record'),
        @(('{"modes":["Rehearsal"],' + $v1Tail), @('Rehearsal'), @('Image', 'Run'), '', 'a version 1 Rehearsal record'),
        @(('{"modes":["Image","Rehearsal"],' + $v2Tail), @('Image', 'Rehearsal'), @('Run'), '', 'a version 2 record without Run'),
        @(('{"landed":[],"modes":["Run"],' + $v2Tail), @('Run'), @('Image', 'Rehearsal'), '', 'Run with nothing landed'),
        @(('{"landed":["K2b"],"modes":["Image","Run"],' + $v2Tail), @('Image', 'Run'), @('Rehearsal'), 'K2b', 'Image and Run with K2b landed'),
        @(('{"landed":["K2b","S5 slice E"],"modes":["Image","Rehearsal","Run"],' + $v2Tail), @('Image', 'Rehearsal', 'Run'), @(),
            'K2b|S5 slice E', 'every mode, with both landed')
    )) {
        $sha = Commit-Go $utf8.GetBytes($case[0])
        foreach ($mode in @($case[1])) {
            $gate = Get-V2Gate $sha $mode
            $result = $gate.Result
            Expect-V2 ($result -is [Collections.Specialized.OrderedDictionary]) "$($case[4]) passes $mode ($($gate.Message))"
            if ($result -isnot [Collections.Specialized.OrderedDictionary]) { continue }
            Expect-V2 (Test-V2Same (@($result.Keys) -join ',') 'go,reviewed,modes,landed,committedAt,expiresAt') "$($case[4]): the result's keys ($mode)"
            Expect-V2 ($result['landed'] -is [string[]] -and (Test-V2Same (@($result['landed']) -join '|') $case[3])) "$($case[4]): the result's landed ($mode)"
        }
        foreach ($mode in @($case[2])) {
            Expect-V2 (Test-V2Same (Get-V2Gate $sha $mode).Message 's8_go_refused: mode-not-named') "$($case[4]) does not name $mode"
        }
    }
    # Each refuses as its record, whichever mode is asked for: version 1 naming Run or holding landed, version 2 with
    # landed not exactly when it names Run, and every landed that is not a sorted, unique list of listed names.
    $refusedRecords = [ordered]@{
        'version 1 naming Run' = '{"modes":["Run"],' + $v1Tail
        'version 1 naming Image and Run' = '{"modes":["Image","Run"],' + $v1Tail
        'version 1 naming every mode' = '{"modes":["Image","Rehearsal","Run"],' + $v1Tail
        'version 1 with landed' = '{"landed":[],"modes":["Image"],' + $v1Tail
        'version 1 with landed, naming Run' = '{"landed":[],"modes":["Run"],' + $v1Tail
        'version 2 naming Run without landed' = '{"modes":["Run"],' + $v2Tail
        'version 2 naming Image and Run without landed' = '{"modes":["Image","Run"],' + $v2Tail
        'landed without Run' = '{"landed":[],"modes":["Image","Rehearsal"],' + $v2Tail
        'K2b landed without Run' = '{"landed":["K2b"],"modes":["Image"],' + $v2Tail
        'landed null' = '{"landed":null,"modes":["Run"],' + $v2Tail
        'landed a string' = '{"landed":"K2b","modes":["Run"],' + $v2Tail
        'landed an object' = '{"landed":{},"modes":["Run"],' + $v2Tail
        'landed a number' = '{"landed":[1],"modes":["Run"],' + $v2Tail
        'landed in lower case' = '{"landed":["k2b"],"modes":["Run"],' + $v2Tail
        'landed unknown' = '{"landed":["K1b"],"modes":["Run"],' + $v2Tail
        'landed with an escaped U+00AD' = '{"landed":["K2b\u00ad"],"modes":["Run"],' + $v2Tail
        'landed with U+00AD' = '{"landed":["K2b' + [char]0x00AD + '"],"modes":["Run"],' + $v2Tail
        'landed with U+200B' = '{"landed":["K2b' + [char]0x200B + '"],"modes":["Run"],' + $v2Tail
        'landed unsorted' = '{"landed":["S5 slice E","K2b"],"modes":["Run"],' + $v2Tail
        'landed twice over' = '{"landed":["K2b","K2b"],"modes":["Run"],' + $v2Tail
        'Landed in another case' = '{"Landed":[],"modes":["Run"],' + $v2Tail
        'landed after modes' = '{"modes":["Run"],"landed":[],' + $v2Tail
        'landed with whitespace' = '{"landed": [],"modes":["Run"],' + $v2Tail
        'the landed key twice' = '{"landed":[],"landed":[],"modes":["Run"],' + $v2Tail
        'version 3' = '{"modes":["Image","Rehearsal"],"reviewed":"' + $reviewed + '","schema":"vlite.s8-go/3"}' + "`n"
        'version 2 in CRLF' = ('{"landed":[],"modes":["Run"],' + $v2Tail).Replace("`n", "`r`n")
    }
    foreach ($name in $refusedRecords.Keys) {
        $sha = Commit-Go $utf8.GetBytes($refusedRecords[$name])
        foreach ($mode in @('Image', 'Rehearsal', 'Run')) {
            Expect-V2 (Test-V2Same (Get-V2Gate $sha $mode).Message 's8_go_refused: record') "the gate refuses $name ($mode)"
        }
    }
    Assert-Go ($v2.Count -eq 0) "go v2: $($v2 -join '; ')"

    $newBytes = New-VLiteS8GoRecord $reviewed @('Rehearsal', 'Image')
    Assert-Go ($newBytes -is [byte[]]) 'constructor returns a byte array'
    # The constructor writes version 2; $goodText, committed at $head, is go-1b's version 1 record of the same modes.
    Same-Go $utf8.GetString($newBytes) $goodText.Replace('vlite.s8-go/1', 'vlite.s8-go/2') 'constructor sorts ordinally and emits exact LF bytes'
    foreach ($mode in @('Image', 'Rehearsal')) {
        Same-Go $utf8.GetString((New-VLiteS8GoRecord $reviewed @($mode))) `
            ('{"modes":["' + $mode + '"],"reviewed":"' + $reviewed + '","schema":"vlite.s8-go/2"}' + "`n") 'single-mode bytes'
        $result = Accept-Go -Mode $mode
        Assert-Go ($result -is [Collections.Specialized.OrderedDictionary]) 'result is ordered'
        Same-Go ($result.Keys -join ',') 'go,reviewed,modes,landed,committedAt,expiresAt' 'exact result keys and order'
        Same-Go $result.go $head 'go is the candidate'
        Same-Go $result.reviewed $reviewed 'reviewed is the sole parent'
        Same-Go ($result.modes -join ',') 'Image,Rehearsal' 'result names both modes'
        Assert-Go ($result.landed -is [string[]] -and $result.landed.Length -eq 0) 'a version 1 record attests nothing landed'
        Same-Go $result.committedAt '2026-12-01T00:00:00Z' 'committer UTC time'
        Same-Go $result.expiresAt '2026-12-04T00:00:00Z' '72-hour expiry'
    }
    # Run joins the go (coordinator ruling, batch 73): a record names it like the others, sorted with them, and the gate
    # passes Run only for a record that names it. Since batch 74 such a record also attests landed (version 2).
    Same-Go $utf8.GetString((Record-Go $reviewed @('Run') -Landed @())) `
        ('{"landed":[],"modes":["Run"],"reviewed":"' + $reviewed + '","schema":"vlite.s8-go/2"}' + "`n") 'single Run bytes'
    Same-Go $utf8.GetString((Record-Go $reviewed @('Run', 'Rehearsal', 'Image') -Landed @())) `
        ('{"landed":[],"modes":["Image","Rehearsal","Run"],"reviewed":"' + $reviewed + '","schema":"vlite.s8-go/2"}' + "`n") 'three modes sort ordinally'
    [string[]]$imageRunModes = @('Run', 'Image')
    $imageRun = Commit-Go (Record-Go $reviewed $imageRunModes -Landed @('K2b'))
    Same-Go ($imageRunModes -join ',') 'Run,Image' 'the constructor does not sort the supplied modes array'
    foreach ($mode in @('Image', 'Run')) {
        $result = Accept-Go -Sha $imageRun -Mode $mode
        Same-Go $result.go $imageRun "the Image and Run record passes $mode"
        Same-Go ($result.modes -join ',') 'Image,Run' "the Image and Run record names both, sorted ($mode)"
        Same-Go ($result.landed -join ',') 'K2b' "the Image and Run record returns its landed ($mode)"
    }
    Refuses-Go { Gate-Go -Sha $imageRun -Mode Rehearsal } 'mode-not-named' 'the Image and Run record does not name Rehearsal'
    $runOnly = Commit-Go (Record-Go $reviewed @('Run') -Landed @())
    Same-Go (Accept-Go -Sha $runOnly -Mode Run).go $runOnly 'single Run mode passes'
    foreach ($mode in @('Image', 'Rehearsal')) {
        Refuses-Go { Gate-Go -Sha $runOnly -Mode $mode } 'mode-not-named' "a Run-only record does not name $mode"
    }
    Refuses-Go { Gate-Go -Mode Run } 'mode-not-named' 'the Image and Rehearsal record does not name Run'
    $allModes = Commit-Go (Record-Go $reviewed @('Image', 'Rehearsal', 'Run') -Landed @('K2b', 'S5 slice E'))
    foreach ($mode in @('Image', 'Rehearsal', 'Run')) {
        Same-Go (Accept-Go -Sha $allModes -Mode $mode).go $allModes "the three-mode record passes $mode"
    }
    foreach ($modes in @(@(), @('Postflight'), @('image'), @('run'), @('Image', 'Image'), @('Run', 'Run'), @('Image', 'Postflight'),
        @('Image', 'RUN'), @('Cleanup', 'Run'), @(''))) {
        Refuses-Go { New-VLiteS8GoRecord $reviewed $modes } 'record' "constructor rejects invalid modes: $($modes -join ',')"
    }
    Refuses-Go { New-VLiteS8GoRecord $reviewed.ToUpperInvariant() @('Image') } 'record' 'constructor rejects uppercase SHA'
    Refuses-Go { New-VLiteS8GoRecord ('a' * 39) @('Image') } 'record' 'constructor rejects short SHA'

    $invalid = [ordered]@{
        crlf = $goodText.Replace("`n", "`r`n")
        whitespace = $goodText.Replace('{"modes"', '{ "modes"')
        noLF = $goodText.TrimEnd([char]10)
        extraLF = $goodText + "`n"
        postflight = $goodText.Replace('"Image"', '"Postflight"')
        runCase = $goodText.Replace('"Rehearsal"', '"run"')
        runUnsorted = $goodText.Replace('["Image","Rehearsal"]', '["Run","Image"]')
        unsorted = $goodText.Replace('["Image","Rehearsal"]', '["Rehearsal","Image"]')
        duplicate = $goodText.Replace('["Image","Rehearsal"]', '["Image","Image"]')
        uppercaseSha = $goodText.Replace($reviewed, $reviewed.ToUpperInvariant())
        keyCase = $goodText.Replace('"reviewed"', '"Reviewed"')
        modeCase = $goodText.Replace('"Image"', '"image"')
        schema = $goodText.Replace('vlite.s8-go/1', 'vlite.s8-go/0')
        keyOrder = '{"reviewed":"' + $reviewed + '","modes":["Image","Rehearsal"],"schema":"vlite.s8-go/1"}' + "`n"
        extraKey = $goodText.Replace('"}', '","extra":true}')
        duplicateKey = $goodText.Replace('{"modes":', '{"schema":"vlite.s8-go/1","modes":')
        scalarModes = $goodText.Replace('["Image","Rehearsal"]', '"Image"')
        emptyModes = $goodText.Replace('["Image","Rehearsal"]', '[]')
        numericMode = $goodText.Replace('["Image","Rehearsal"]', '[1]')
        nullReviewed = $goodText.Replace('"' + $reviewed + '"', 'null')
        invalidJson = '{'
    }
    foreach ($name in $invalid.Keys) {
        $bad = Commit-Go $utf8.GetBytes($invalid[$name])
        Refuses-Go { Gate-Go -Sha $bad -Now $clock.AddHours(100) } 'record' "record refuses $name before expiry"
    }
    $bom = Commit-Go ([byte[]](@(239, 187, 191) + $utf8.GetBytes($goodText)))
    Refuses-Go { Gate-Go -Sha $bom } 'record' 'BOM survives the real raw git runner'
    $badUtf8 = Commit-Go ([byte[]]@(255, 254, 0))
    Refuses-Go { Gate-Go -Sha $badUtf8 } 'record' 'invalid UTF-8 refuses'

    $one = Commit-Go (New-VLiteS8GoRecord $reviewed @('Image'))
    Same-Go (Accept-Go -Sha $one).go $one 'single named mode passes'
    Refuses-Go { Gate-Go -Sha $one -Mode Rehearsal } 'mode-not-named' 'unnamed mode'
    $rehearsal = Commit-Go (New-VLiteS8GoRecord $reviewed @('Rehearsal'))
    Same-Go (Accept-Go -Sha $rehearsal -Mode Rehearsal).go $rehearsal 'single Rehearsal mode passes'
    Refuses-Go { Gate-Go -Sha $rehearsal } 'mode-not-named' 'Image must also be named'
    $oneWrongParent = Commit-Go (New-VLiteS8GoRecord $reviewed @('Image')) -Parents @($head)
    Refuses-Go { Gate-Go -Sha $oneWrongParent -Mode Rehearsal } 'mode-not-named' 'mode-not-named precedes parents'
    Refuses-Go { Gate-Go -Sha $oneWrongParent } 'parents' 'reviewed must be the parent'
    $rootCommit = Commit-Go $utf8.GetBytes($goodText) -Parents @()
    Refuses-Go { Gate-Go -Sha $rootCommit } 'parents' 'root go commit'
    $merge = Commit-Go $utf8.GetBytes($goodText) -Parents @($reviewed, $head) -Extra
    Refuses-Go { Gate-Go -Sha $merge } 'parents' 'merge go commit precedes diff'
    $extra = Commit-Go $utf8.GetBytes($goodText) -Extra
    Refuses-Go { Gate-Go -Sha $extra -Now $clock.AddSeconds(-301) } 'diff' 'another changed file precedes future'
    $modifiedText = '{"modes":["Image","Rehearsal"],"reviewed":"' + $head + '","schema":"vlite.s8-go/1"}' + "`n"
    $modified = Commit-Go $utf8.GetBytes($modifiedText) -Base $head
    Refuses-Go { Gate-Go -Sha $modified } 'diff' 'record modified rather than added'

    Refuses-Go { Gate-Go -Now $clock.AddHours(72) } 'expired' 'exactly 72 hours expires'
    Same-Go (Accept-Go -Now $clock.AddHours(72).AddSeconds(-1)).go $head '72 hours minus one second passes'
    Refuses-Go { Gate-Go -Now $clock.AddSeconds(-301) } 'future' '301 seconds ahead refuses'
    Same-Go (Accept-Go -Now $clock.AddSeconds(-300)).go $head '300 seconds ahead passes'
    Refuses-Go { Gate-Go -Now $clock.AddSeconds(-300).AddTicks(-1) } 'future' 'skew comparison preserves subsecond precision'
    Refuses-Go { Gate-Go -Now ([DateTime]::SpecifyKind([DateTime]::MaxValue, [DateTimeKind]::Utc)) } `
        'expired' 'valid far-future UTC time does not overflow skew calculation'
    $env:GIT_AUTHOR_DATE = '2026-11-01T00:00:00Z'
    $authorDiff = Commit-Go $utf8.GetBytes($goodText)
    Same-Go (Accept-Go -Sha $authorDiff).committedAt '2026-12-01T00:00:00Z' 'uses committer not author time'

    $script:Commands = [Collections.Generic.List[string]]::new()
    $runner = {
        param([string]$Repository, [string[]]$Arguments)
        $script:Commands.Add($Arguments -join '|')
        Invoke-VLiteS8GoGit -Repository $Repository -Arguments $Arguments
    }
    Same-Go (Accept-Go -Git $runner).go $head 'injected runner passes'
    Same-Go ($script:Commands -join ';') `
        ("rev-parse|--show-toplevel;cat-file|-e|${head}:deploy/azure-container-apps/ha/s8-go.json;" +
        "cat-file|blob|${head}:deploy/azure-container-apps/ha/s8-go.json;" +
        "rev-list|--parents|-n|1|$head;diff|--no-renames|--name-status|$reviewed|$head;show|-s|--format=%ct|$head") `
        'exact command order and arguments'
    foreach ($item in @(@('rev-parse', 'repository'), @('cat-file|-e', 'absent'), @('cat-file|blob', 'record'),
        @('rev-list', 'parents'), @('diff', 'diff'), @('show', 'future'))) {
        $prefix = $item[0]
        $failing = {
            param([string]$Repository, [string[]]$Arguments)
            if (($Arguments -join '|').StartsWith($prefix, [StringComparison]::Ordinal)) {
                return @{ ExitCode = 1; Stdout = [byte[]]@() }
            }
            Invoke-VLiteS8GoGit -Repository $Repository -Arguments $Arguments
        }.GetNewClosure()
        Refuses-Go { Gate-Go -Git $failing } $item[1] 'nonzero git exit maps to the current rule'
    }
    Refuses-Go { Gate-Go -Git { throw 'runner failed' } } 'repository' 'runner exception is a refusal'
    $badTime = {
        param([string]$Repository, [string[]]$Arguments)
        if ($Arguments[0] -ceq 'show') { return @{ ExitCode = 0; Stdout = [Text.Encoding]::UTF8.GetBytes("bad`n") } }
        Invoke-VLiteS8GoGit -Repository $Repository -Arguments $Arguments
    }
    Refuses-Go { Gate-Go -Git $badTime } 'future' 'invalid committer time refuses'
    foreach ($item in @(@('rev-list', 'parents'), @('diff', 'diff'))) {
        $command = $item[0]
        $invalidOutput = {
            param([string]$Repository, [string[]]$Arguments)
            if ($Arguments[0] -ceq $command) { return @{ ExitCode = 0; Stdout = [byte[]]@(255) } }
            Invoke-VLiteS8GoGit -Repository $Repository -Arguments $Arguments
        }.GetNewClosure()
        Refuses-Go { Gate-Go -Git $invalidOutput } $item[1] 'invalid git UTF-8 maps to the current rule'
    }
    foreach ($text in @("A`tdeploy/azure-container-apps/ha/s8-go.json`n`n",
        "M`tdeploy/azure-container-apps/ha/s8-go.json`n",
        "A`tdeploy/azure-container-apps/ha/S8-go.json`n",
        "R100`told.json`tdeploy/azure-container-apps/ha/s8-go.json`n")) {
        $invalidDiff = {
            param([string]$Repository, [string[]]$Arguments)
            if ($Arguments[0] -ceq 'diff') { return @{ ExitCode = 0; Stdout = [Text.Encoding]::UTF8.GetBytes($text) } }
            Invoke-VLiteS8GoGit -Repository $Repository -Arguments $Arguments
        }.GetNewClosure()
        Refuses-Go { Gate-Go -Git $invalidDiff } 'diff' 'diff is exactly one ordinal addition line'
    }
    Refuses-Go { Gate-Go -Git { return @{ ExitCode = 0; Stdout = 'not bytes' } } } 'repository' 'runner must return bytes'
    Exit-VLiteS8AzGuard $azGuard
    Write-Output "s8-go: $script:Checks checks passed"
} catch {
    [Console]::Error.WriteLine("s8-go suite failed: $($_.Exception.Message)")
    exit 1
} finally {
    if ($null -cne $script:SavedEnvironment) {
        foreach ($name in $script:SavedEnvironment.Keys) {
            if ($null -ceq $script:SavedEnvironment[$name]) {
                if (Test-Path "Env:\$name") { Remove-Item "Env:\$name" }
            } else {
                [Environment]::SetEnvironmentVariable($name, $script:SavedEnvironment[$name], 'Process')
            }
        }
    }
    foreach ($file in [IO.Directory]::EnumerateFiles($root, '*', [IO.SearchOption]::AllDirectories)) {
        [IO.File]::SetAttributes($file, [IO.FileAttributes]::Normal)
    }
    [IO.Directory]::Delete($root, $true)
}
