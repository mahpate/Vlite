#Requires -Version 5.1
param([switch]$Mutants, [switch]$RedFirst, [string]$ModulePath = '')
$ErrorActionPreference = 'Stop'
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
    G01 = @("if (-not [string]::Equals(`$Mode, 'Image', [StringComparison]::Ordinal) -and -not [string]::Equals(`$Mode, 'Rehearsal', [StringComparison]::Ordinal)) { Stop-VLiteS8Go 'mode' }", '')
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
    G13 = @("`$script:VLiteS8GoSchema = 'vlite.s8-go/1'", "`$script:VLiteS8GoSchema = 'vlite.s8-go/2'")
    G14 = @('[Array]::Sort($sorted, [StringComparer]::Ordinal)', '')
    G15 = @('($i -gt 0 -and [string]::Equals($sorted[$i], $sorted[$i - 1], [StringComparison]::Ordinal))', '$false')
    G16 = @('$process.StandardOutput.BaseStream.CopyTo($bytes)',
        '$decoded = $process.StandardOutput.ReadToEnd(); $encoded = [Text.Encoding]::UTF8.GetBytes($decoded); $bytes.Write($encoded, 0, $encoded.Length)')
}

$temp = [IO.Path]::GetTempPath().TrimEnd([char[]]@('\', '/'))
$root = Join-Path $temp ('vlite-s8-go-' + [Guid]::NewGuid().ToString('N'))
$null = [IO.Directory]::CreateDirectory($root)
try {
    if ($Mutants -or $RedFirst) {
        $source = [IO.File]::ReadAllText($ModulePath).Replace("`r`n", "`n")
        $shell = (Get-Process -Id $PID).Path
        $names = @()
        if ($RedFirst) { $names += 'red-first' }
        if ($Mutants) { $names += @($mutations.Keys) }
        foreach ($name in $names) {
            if ($name -ceq 'red-first') {
                $changed = $source + @'

function Test-VLiteS8Go {
    param([string]$Repository, [string]$Head, [string]$Mode, $Now, [scriptblock]$Git)
    return [ordered]@{ go = $Head; reviewed = $Head; modes = @($Mode); committedAt = ''; expiresAt = '' }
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

    # Start with a refusal so an always-pass stub fails for the intended reason.
    Refuses-Go { Gate-Go -Mode 'Run' -Sha 'bad' -Now 'bad' } 'mode' 'mode precedes head and now'
    foreach ($mode in @('image', 'rehearsal', '', 'IMAGE')) {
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

    $newBytes = New-VLiteS8GoRecord $reviewed @('Rehearsal', 'Image')
    Assert-Go ($newBytes -is [byte[]]) 'constructor returns a byte array'
    Same-Go $utf8.GetString($newBytes) $goodText 'constructor sorts ordinally and emits exact LF bytes'
    foreach ($mode in @('Image', 'Rehearsal')) {
        Same-Go $utf8.GetString((New-VLiteS8GoRecord $reviewed @($mode))) `
            ('{"modes":["' + $mode + '"],"reviewed":"' + $reviewed + '","schema":"vlite.s8-go/1"}' + "`n") 'single-mode bytes'
        $result = Accept-Go -Mode $mode
        Assert-Go ($result -is [Collections.Specialized.OrderedDictionary]) 'result is ordered'
        Same-Go ($result.Keys -join ',') 'go,reviewed,modes,committedAt,expiresAt' 'exact result keys and order'
        Same-Go $result.go $head 'go is the candidate'
        Same-Go $result.reviewed $reviewed 'reviewed is the sole parent'
        Same-Go ($result.modes -join ',') 'Image,Rehearsal' 'result names both modes'
        Same-Go $result.committedAt '2026-12-01T00:00:00Z' 'committer UTC time'
        Same-Go $result.expiresAt '2026-12-04T00:00:00Z' '72-hour expiry'
    }
    foreach ($modes in @(@(), @('Run'), @('image'), @('Image', 'Image'), @('Image', 'Run'), @(''))) {
        Refuses-Go { New-VLiteS8GoRecord $reviewed $modes } 'record' 'constructor rejects invalid modes'
    }
    Refuses-Go { New-VLiteS8GoRecord $reviewed.ToUpperInvariant() @('Image') } 'record' 'constructor rejects uppercase SHA'
    Refuses-Go { New-VLiteS8GoRecord ('a' * 39) @('Image') } 'record' 'constructor rejects short SHA'

    $invalid = [ordered]@{
        crlf = $goodText.Replace("`n", "`r`n")
        whitespace = $goodText.Replace('{"modes"', '{ "modes"')
        noLF = $goodText.TrimEnd([char]10)
        extraLF = $goodText + "`n"
        run = $goodText.Replace('"Image"', '"Run"')
        unsorted = $goodText.Replace('["Image","Rehearsal"]', '["Rehearsal","Image"]')
        duplicate = $goodText.Replace('["Image","Rehearsal"]', '["Image","Image"]')
        uppercaseSha = $goodText.Replace($reviewed, $reviewed.ToUpperInvariant())
        keyCase = $goodText.Replace('"reviewed"', '"Reviewed"')
        modeCase = $goodText.Replace('"Image"', '"image"')
        schema = $goodText.Replace('vlite.s8-go/1', 'vlite.s8-go/2')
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
        ("cat-file|-e|${head}:deploy/azure-container-apps/ha/s8-go.json;" +
        "cat-file|blob|${head}:deploy/azure-container-apps/ha/s8-go.json;" +
        "rev-list|--parents|-n|1|$head;diff|--no-renames|--name-status|$reviewed|$head;show|-s|--format=%ct|$head") `
        'exact command order and arguments'
    foreach ($item in @(@('cat-file|-e', 'absent'), @('cat-file|blob', 'record'),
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
    Refuses-Go { Gate-Go -Git { throw 'runner failed' } } 'absent' 'runner exception is a refusal'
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
    Refuses-Go { Gate-Go -Git { return @{ ExitCode = 0; Stdout = 'not bytes' } } } 'absent' 'runner must return bytes'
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
