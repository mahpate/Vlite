#Requires -Version 5.1
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 's8-az-guard.test-helper.ps1')
$azGuard = Enter-VLiteS8AzGuard
$pending = @('qualify-disposable-writer.ps1', 's8-arm-transport.ps1', 's8-c4-evidence.ps1', 's8-checkpoint.ps1',
    's8-evidence-store.ps1', 's8-log-channel.ps1', 's8-plan-commands.ps1',
    's8-driver-steps.ps1', 's8-secrets.ps1')
# The coordinator's ruling (batch 73): `$pending` only shrinks. These are its nine at batch 73, and this list is never
# extended: a new module goes into `$scanned` and passes the scan. When R6 converts a module, it moves it from
# `$pending` to `$scanned` and takes its name out of this list too, so a converted module can't move back. Every
# pending name must be one of these.
$pendingFrozen = @('qualify-disposable-writer.ps1', 's8-arm-transport.ps1', 's8-c4-evidence.ps1',
    's8-checkpoint.ps1', 's8-evidence-store.ps1', 's8-log-channel.ps1', 's8-plan-commands.ps1', 's8-driver-steps.ps1',
    's8-secrets.ps1')
# T2-3 (batch 72's lane-2 review): the exact modules the guard checks; the pending ones above are only parsed. The files
# it finds must be exactly these and the pending ones, so a module added, removed, renamed or moved changes a list in
# the same commit, and R6 moves a pending module here when it converts it.
$scanned = @('s8-acceptor-policy.ps1', 's8-build.ps1', 's8-campaign-seams.ps1', 's8-campaign.ps1', 's8-capacity.ps1',
    's8-cleanup.ps1', 's8-d9-candidate.ps1', 's8-d9-prerequisites.ps1', 's8-d9-step.ps1', 's8-disposable-writer-evidence.ps1',
    's8-evidence-dir.ps1', 's8-evidence-export.ps1', 's8-foundation.ps1', 's8-github-capture.ps1', 's8-github-replay.ps1', 's8-go.ps1',
    's8-image-help.ps1', 's8-image.ps1', 's8-producer-policy.ps1', 's8-rehearsal.ps1', 's8-run-composition.ps1', 's8-run-mode.ps1', 's8-s7-provenance.ps1',
    's8-safety-probes.ps1', 's8-scenarios.ps1', 's8-successor-route.ps1')
$exemptionPins = @{}
$script:Checks = 0
function Assert($Value, [string]$Message) {
    $script:Checks++
    if (-not $Value) { throw $Message }
}
# PowerShell resolves variable, type, member, command and parameter names with OrdinalIgnoreCase, and binds a
# parameter by any prefix of its name or alias; an ambiguous prefix fails to bind.
function Test-SyntaxName([string]$Value, [string[]]$Names) {
    foreach ($name in $Names) {
        if ([string]::Equals($Value, $name, [StringComparison]::OrdinalIgnoreCase)) { return $true }
    }
    return $false
}
function Test-SyntaxParameter([string]$Value, [string[]]$Names) {
    foreach ($name in $Names) {
        if ($name.StartsWith($Value, [StringComparison]::OrdinalIgnoreCase)) { return $true }
    }
    return $false
}
# Built-in aliases, the same on both shells; a module-qualified name resolves to its last segment.
$commandSpellings = @(@('Sort-Object', 'sort'), @('Group-Object', 'group'), @('Compare-Object', 'compare', 'diff'),
    @('Get-Unique', 'gu'), @('Select-Object', 'select'), @('Select-String', 'sls'), @('Where-Object', 'where', '?'))
function Get-SyntaxCommand($Ast) {
    $name = [string]$Ast.GetCommandName()
    $name = $name.Substring($name.LastIndexOf([char]'\') + 1)
    foreach ($spellings in $commandSpellings) {
        if (Test-SyntaxName $name $spellings) { return $spellings[0] }
    }
    return ''
}
# Where-Object's comparison parameters; the I-prefixed names are their aliases.
$whereComparisons = @(foreach ($prefix in @('', 'C', 'I')) {
    foreach ($op in @('EQ', 'NE', 'GT', 'LT', 'GE', 'LE', 'Like', 'NotLike', 'Match', 'NotMatch',
        'Contains', 'NotContains', 'In', 'NotIn')) { $prefix + $op }
})
function Test-NonTextOperand($Node) {
    if ($Node -is [Management.Automation.Language.ParenExpressionAst] -and
        $Node.Pipeline -is [Management.Automation.Language.PipelineAst] -and $Node.Pipeline.PipelineElements.Count -eq 1 -and
        $Node.Pipeline.PipelineElements[0] -is [Management.Automation.Language.CommandExpressionAst]) {
        return (Test-NonTextOperand $Node.Pipeline.PipelineElements[0].Expression)
    }
    if ($Node -is [Management.Automation.Language.ConstantExpressionAst] -and $Node.Value -is [ValueType]) { return $true }
    if ($Node -is [Management.Automation.Language.VariableExpressionAst]) {
        return (Test-SyntaxName $Node.VariablePath.UserPath @('null', 'true', 'false', 'LASTEXITCODE'))
    }
    if ($Node -is [Management.Automation.Language.ConvertExpressionAst]) {
        $typeName = $Node.Type.TypeName.FullName.ToLowerInvariant()
        if ($typeName.StartsWith('system.', [StringComparison]::Ordinal)) { $typeName = $typeName.Substring(7) }
        return $typeName -cin @('byte', 'sbyte', 'short', 'ushort', 'int', 'uint',
            'long', 'ulong', 'int16', 'uint16', 'int32', 'uint32', 'int64', 'uint64',
            'single', 'double', 'decimal', 'float', 'bool', 'boolean', 'bigint', 'numerics.biginteger')
    }
    if ($Node -is [Management.Automation.Language.MemberExpressionAst]) {
        return (Test-SyntaxName $Node.Member.Value @('Count', 'Length', 'LongLength', 'get_Count', 'get_Length'))
    }
    return $false
}
function Test-ScannedModule([string]$Name) {
    # Windows resolves file names case-insensitively.
    $key = $Name.ToLowerInvariant()
    return ([string]::Equals($key, 'qualify-disposable-writer.ps1', [StringComparison]::Ordinal) -or
        ($key -cmatch '\As8-.*\.ps1\z' -and $key -cnotmatch '(?:\.test\.ps1\z|test-helper)'))
}
function Get-ModuleDrift([string[]]$Found, [string[]]$Listed) {
    # T2-3: how the modules found differ from their pinned list, by ordinal name: a name listed twice, listed but not
    # found, or found but not listed. A pinned name is its file's own name, so renaming a file edits its list too.
    $listedSet = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    foreach ($name in $Listed) { if (-not $listedSet.Add($name)) { "listed twice: $name" } }
    $foundSet = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    foreach ($name in $Found) { $null = $foundSet.Add($name) }
    foreach ($name in $Listed) { if (-not $foundSet.Contains($name)) { "missing: $name" } }
    foreach ($name in $Found) { if (-not $listedSet.Contains($name)) { "unlisted: $name" } }
}
function Get-PendingGrowth([string[]]$Pending, [string[]]$Frozen) {
    # The coordinator's ruling: each pending name is one of the frozen names, by ordinal name. A module R6 has moved to
    # `$scanned` is simply no longer pending.
    $frozenSet = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    foreach ($name in $Frozen) { $null = $frozenSet.Add($name) }
    foreach ($name in $Pending) { if (-not $frozenSet.Contains($name)) { "not frozen: $name" } }
}
function Get-OrdinalViolations($Ast, [string]$Text) {
    $fixtureTokens = $null; $fixtureErrors = $null
    $null = [Management.Automation.Language.Parser]::ParseInput($Text, [ref]$fixtureTokens, [ref]$fixtureErrors)
    $exempt = @($fixtureTokens | Where-Object {
        $_.Kind -eq [Management.Automation.Language.TokenKind]::Comment -and $_.Text -cmatch '# ordinal-guard: \S'
    } | ForEach-Object { $_.Extent.StartLineNumber })
    $r1 = @('Ceq', 'Cne', 'Cin', 'Cnotin', 'Ccontains', 'Cnotcontains', 'Clt', 'Cgt', 'Cle', 'Cge',
        'Clike', 'Cnotlike', 'Ilike', 'Inotlike', 'Iin', 'Inotin', 'Icontains', 'Inotcontains',
        'Imatch', 'Inotmatch', 'Ireplace', 'Isplit')
    foreach ($node in $Ast.FindAll({ param($n) $true }, $true)) {
        $rule = $null
        if ($node -is [Management.Automation.Language.BinaryExpressionAst]) {
            $op = $node.Operator.ToString()
            if ($op -cin $r1) { $rule = 'R1' }
            elseif ($op -cin @('Ieq', 'Ine', 'Ilt', 'Igt', 'Ile', 'Ige') -and
                -not (Test-NonTextOperand $node.Left) -and -not (Test-NonTextOperand $node.Right)) { $rule = 'R2' }
        } elseif ($node -is [Management.Automation.Language.SwitchStatementAst]) {
            if (@($node.Clauses | Where-Object {
                $_.Item1 -is [Management.Automation.Language.StringConstantExpressionAst] -or
                $_.Item1 -is [Management.Automation.Language.ExpandableStringExpressionAst]
            }).Count -gt 0) { $rule = 'R3' }
        } elseif ($node -is [Management.Automation.Language.InvokeMemberExpressionAst]) {
            $name = $node.Member.Value
            $stringStatic = $node.Static -and $node.Expression -is [Management.Automation.Language.TypeExpressionAst] -and
                (Test-SyntaxName $node.Expression.TypeName.FullName @('string', 'System.String'))
            if ((-not $node.Static -and (Test-SyntaxName $name @('ToLower', 'ToUpper'))) -or
                ((-not $node.Static -and (Test-SyntaxName $name @('StartsWith', 'EndsWith', 'IndexOf', 'LastIndexOf', 'CompareTo'))) -or
                    ($stringStatic -and (Test-SyntaxName $name @('Compare'))))) {
                $ordinal = @($node.Arguments | Where-Object {
                    $_ -is [Management.Automation.Language.MemberExpressionAst] -and $_.Static -and
                    $_.Expression -is [Management.Automation.Language.TypeExpressionAst] -and
                    (Test-SyntaxName $_.Expression.TypeName.FullName @('StringComparison', 'System.StringComparison')) -and
                    (Test-SyntaxName $_.Member.Value @('Ordinal'))
                }).Count -gt 0
                $char = (Test-SyntaxName $name @('IndexOf', 'LastIndexOf')) -and $node.Arguments.Count -gt 0 -and
                    $node.Arguments[0] -is [Management.Automation.Language.ConvertExpressionAst] -and
                    (Test-SyntaxName $node.Arguments[0].Type.TypeName.FullName @('char', 'System.Char'))
                if ((Test-SyntaxName $name @('ToLower', 'ToUpper')) -or (-not $ordinal -and -not $char)) { $rule = 'R4' }
            }
        } elseif ($node -is [Management.Automation.Language.CommandAst]) {
            $name = Get-SyntaxCommand $node
            $parameters = @($node.CommandElements | Where-Object {
                $_ -is [Management.Automation.Language.CommandParameterAst]
            })
            # -SimpleMatch compares by culture even with -CaseSensitive; 'ca' is CaseSensitive's shortest
            # unambiguous prefix (Context, Culture), and a switch given a value (-CaseSensitive:$x) does not exempt.
            if ((Test-SyntaxName $name @('Sort-Object', 'Group-Object', 'Compare-Object', 'Get-Unique')) -or
                ((Test-SyntaxName $name @('Select-Object')) -and @($parameters | Where-Object {
                    Test-SyntaxParameter $_.ParameterName @('Unique')
                }).Count -gt 0) -or
                ((Test-SyntaxName $name @('Select-String')) -and (@($parameters | Where-Object {
                    Test-SyntaxParameter $_.ParameterName @('SimpleMatch')
                }).Count -gt 0 -or @($parameters | Where-Object {
                    $null -eq $_.Argument -and $_.ParameterName.Length -ge 2 -and (Test-SyntaxParameter $_.ParameterName @('CaseSensitive'))
                }).Count -eq 0)) -or
                ((Test-SyntaxName $name @('Where-Object')) -and @($parameters | Where-Object {
                    -not (Test-SyntaxName $_.ParameterName @('Not')) -and (Test-SyntaxParameter $_.ParameterName $whereComparisons)
                }).Count -gt 0)) { $rule = 'R5' }
        }
        if ($rule -and $exempt -notcontains $node.Extent.StartLineNumber) {
            [pscustomobject]@{ Line = $node.Extent.StartLineNumber; Rule = $rule; Text = $node.Extent.Text }
        }
    }
}
$fixture = @'
$x -ceq 'x'
$x -eq 'x'
switch ($x) { 'x' { } }
$x.StartsWith('x')
$x | Sort-Object
'@
$tokens = $null; $errors = $null
$ast = [Management.Automation.Language.Parser]::ParseInput($fixture, [ref]$tokens, [ref]$errors)
Assert ($errors.Count -eq 0) 'refusal fixture does not parse'
$found = @(Get-OrdinalViolations $ast $fixture)
foreach ($rule in @('R1', 'R2', 'R3', 'R4', 'R5')) {
    Assert (@($found | Where-Object { $_.Rule -ceq $rule }).Count -eq 1) "fixture must refuse $rule once"
}
$rewrite = @'
[string]::Equals($x, 'x', [StringComparison]::Ordinal)
if ([string]::Equals($x, 'x', [StringComparison]::Ordinal)) { }
$x.StartsWith('x', [StringComparison]::Ordinal)
[Array]::Sort([string[]]$keys, [StringComparer]::Ordinal)
$x -eq $null
$x -ge [long]1
$x -le ([System.Decimal]$limit)
$x -eq [bool]$flag
$LASTEXITCODE -ne $exit
$keys.Count -eq 0
$keys.get_Length() -gt $limit
$x.IndexOf([char]'x')
'@
$ast = [Management.Automation.Language.Parser]::ParseInput($rewrite, [ref]$tokens, [ref]$errors)
Assert ($errors.Count -eq 0) 'ordinal fixture does not parse'
Assert (@(Get-OrdinalViolations $ast $rewrite).Count -eq 0) 'ordinal fixture must be clean'
function Get-LineViolations([string]$Text) {
    $lineTokens = $null; $lineErrors = $null
    $lineAst = [Management.Automation.Language.Parser]::ParseInput($Text, [ref]$lineTokens, [ref]$lineErrors)
    Assert ($lineErrors.Count -eq 0) "spelling fixture does not parse: $Text"
    return @(Get-OrdinalViolations $lineAst $Text)
}
# Each line spells a refused name another way PowerShell resolves it: in another case, by alias,
# module-qualified, or by a parameter prefix or alias.
$spelledRefusals = @(
    'R4 $x.startswith(''x'')', 'R4 $x.ENDSWITH(''x'')', 'R4 $x.indexOf(''x'')', 'R4 $x.lastindexof(''x'')',
    'R4 $x.compareTo($y)', 'R4 $x.tolower()', 'R4 $x.ToUPPER()', 'R4 [STRING]::Compare($a, $b)',
    'R4 [system.string]::COMPARE($a, $b)', 'R4 $x.StartsWith(''x'', [stringcomparison]::ordinalIgnoreCase)',
    'R4 $x.IndexOf([string]''x'')', 'R4 $x.toupper([StringComparison]::Ordinal)',
    'R5 $x | sort-object', 'R5 $x | GROUP-OBJECT Name', 'R5 compare-object $a $b', 'R5 $x | get-unique',
    'R5 $x | sort Name', 'R5 $x | group Name', 'R5 COMPARE $a $b', 'R5 diff $a $b', 'R5 $x | gu',
    'R5 Microsoft.PowerShell.Utility\Sort-Object -InputObject $x', 'R5 & ''sort-object'' -InputObject $x',
    'R5 $x | select -Unique', 'R5 $x | Select-Object -u', 'R5 $x | select-object -UNIQUE',
    'R5 sls x $path', 'R5 select-string x $path', 'R5 Select-String x $path -CaseSensitive:$false',
    'R5 Select-String x $path -c', 'R5 Select-String x $path -CaseSensitive -SimpleMatch', 'R5 sls x $path -ca -s',
    'R5 $x | where Name -eq ''x''', 'R5 $x | ? Name -Match ''x''', 'R5 $x | Where-Object Name -mat ''x''',
    'R5 $x | where-object Name -NotCont ''x''', 'R5 $x | Where-Object Name -ieq ''x''',
    'R5 $x | Where-Object Name -IIn $set', 'R5 $x | Where-Object Name -ie ''x''', 'R5 $x | Where-Object Name -CLike ''x*''')
foreach ($case in $spelledRefusals) {
    $rule = $case.Substring(0, 2); $text = $case.Substring(3)
    $hits = @(Get-LineViolations $text)
    Assert ($hits.Count -eq 1 -and [string]::Equals([string]$hits[0].Rule, $rule, [StringComparison]::Ordinal)) (
        "spelling must refuse $rule once: $text (got $($hits.Count): $(@($hits | ForEach-Object { $_.Rule }) -join ','))")
}
$spelledClean = @(
    '$x -eq $NULL', '$True -ne $x', '$x -eq $FALSE', '$LastExitCode -ne $exit', '$keys.count -eq $n',
    '$x.LENGTH -gt $limit', '$x.longLength -gt $limit', '$keys.GET_COUNT() -gt $limit', '$x.get_length() -gt $limit',
    '$x.StartsWith(''x'', [stringcomparison]::ordinal)', '$x.EndsWith(''x'', [System.StringComparison]::ORDINAL)',
    '$x.IndexOf([CHAR]''x'')', '$x.LastIndexOf([system.char]''x'')', '$x.indexof([char]''x'')', '[STRING]::CompareOrdinal($a, $b)',
    '$x | select -First 1', '$x | where { $_.Count -gt 0 }', 'sls x $path -CaseSensitive',
    'Select-String x $path -casesens', 'Select-String x $path -CA', '$x | Where-Object -Not Name', '& $command -InputObject $x')
foreach ($text in $spelledClean) {
    $hits = @(Get-LineViolations $text)
    Assert ($hits.Count -eq 0) "spelling must be clean: $text (got $($hits.Count): $(@($hits | ForEach-Object { $_.Rule }) -join ','))"
}
foreach ($name in @('qualify-disposable-writer.ps1', 'Qualify-Disposable-Writer.ps1', 's8-x.ps1', 'S8-X.PS1', 's8-x.Ps1')) {
    Assert (Test-ScannedModule $name) "module must be scanned: $name"
}
foreach ($name in @('s8-x.test.ps1', 'S8-X.TEST.PS1', 's8-test-helper.ps1', 'S8-Test-Helper.ps1', 's8-x.ps1.bak',
    'x-s8-x.ps1', 'qualify-disposable-writer.test.ps1', 'test.ps1')) {
    Assert (-not (Test-ScannedModule $name)) "file must not be scanned: $name"
}
foreach ($name in $pending) {
    Assert (Test-Path -LiteralPath (Join-Path $PSScriptRoot $name) -PathType Leaf) "pending module missing: $name"
}
# T2-3: the drift between the modules found and their pinned list.
foreach ($case in @(
        @('the same names', @('a.ps1', 'b.ps1'), @('b.ps1', 'a.ps1'), ''),
        @('a listed module not found', @('a.ps1'), @('a.ps1', 'b.ps1'), 'missing: b.ps1'),
        @('a module found but not listed', @('a.ps1', 'c.ps1'), @('a.ps1'), 'unlisted: c.ps1'),
        @('a module listed twice', @('a.ps1'), @('a.ps1', 'a.ps1'), 'listed twice: a.ps1'),
        @('a module found in another case', @('A.ps1'), @('a.ps1'), 'missing: a.ps1|unlisted: A.ps1'),
        @('nothing found', @(), @('a.ps1'), 'missing: a.ps1'))) {
    $drift = @(Get-ModuleDrift $case[1] $case[2]) -join '|'
    Assert ([string]::Equals($drift, $case[3], [StringComparison]::Ordinal)) "module drift for $($case[0]): got '$drift', wanted '$($case[3])'"
}
# The ruling: `$pending` only shrinks. Its names are the frozen nine's, by ordinal name, and an R6 move leaves fewer.
$withoutSecrets = @($pendingFrozen | Where-Object { -not [string]::Equals($_, 's8-secrets.ps1', [StringComparison]::Ordinal) })
foreach ($case in @(
        @('the frozen nine', $pendingFrozen, ''),
        @('an R6 move: s8-secrets.ps1 converted and scanned', $withoutSecrets, ''),
        @('a new module listed pending', (@($pendingFrozen) + 's8-new.ps1'), 'not frozen: s8-new.ps1'),
        @('a scanned module moved to pending', (@($pendingFrozen) + 's8-go.ps1'), 'not frozen: s8-go.ps1'),
        @('a frozen name in another case', @('S8-secrets.ps1'), 'not frozen: S8-secrets.ps1'),
        @('a frozen name with a soft hyphen', @('s8-secrets.ps1' + [char]0x00AD), "not frozen: s8-secrets.ps1$([char]0x00AD)"),
        @('a frozen name with a zero-width space', @('s8-secrets.ps1' + [char]0x200B), "not frozen: s8-secrets.ps1$([char]0x200B)"))) {
    $growth = @(Get-PendingGrowth $case[1] $pendingFrozen) -join '|'
    Assert ([string]::Equals($growth, $case[2], [StringComparison]::Ordinal)) "pending growth for $($case[0]): got '$growth', wanted '$($case[2])'"
}
$growth = @(Get-PendingGrowth $pending $pendingFrozen)
Assert ($growth.Count -eq 0) "`$pending only shrinks (the coordinator's ruling): a new module goes into `$scanned`: $($growth -join '; ')"
# The modules found are exactly the pinned ones, checked and pending, each listed once.
$discovered = @(foreach ($file in Get-ChildItem -LiteralPath $PSScriptRoot -File) { if (Test-ScannedModule $file.Name) { $file.Name } })
$drift = @(Get-ModuleDrift $discovered (@($scanned) + @($pending)))
Assert ($drift.Count -eq 0) "the modules found are not s8-ordinal.test.ps1's pinned lists: $($drift -join '; ')"
$checked = [Collections.Generic.List[string]]::new()
$total = 0
foreach ($file in Get-ChildItem -LiteralPath $PSScriptRoot -File) {
    if (-not (Test-ScannedModule $file.Name)) { continue }
    $ast = [Management.Automation.Language.Parser]::ParseFile($file.FullName, [ref]$tokens, [ref]$errors)
    Assert ($errors.Count -eq 0) "$($file.Name): parse errors: $errors"
    if ([Array]::IndexOf([string[]]$pending, $file.Name) -ge 0) { continue }
    $text = [IO.File]::ReadAllText($file.FullName)
    $comments = @($tokens | Where-Object {
        $_.Kind -eq [Management.Automation.Language.TokenKind]::Comment -and $_.Text -cmatch '# ordinal-guard: \S'
    })
    $pin = 0
    if ($exemptionPins.ContainsKey($file.Name)) { $pin = $exemptionPins[$file.Name] }
    Assert ($comments.Count -eq $pin) "$($file.Name): exemption count $($comments.Count), expected $pin"
    $violations = @(Get-OrdinalViolations $ast $text)
    foreach ($v in $violations) { Write-Output "$($file.Name):$($v.Line): $($v.Rule): $($v.Text)" }
    Write-Output "$($file.Name): violations=$($violations.Count)"
    $checked.Add($file.Name)
    $total += $violations.Count
}
# Every pinned module was checked, and no other: a scan that skips one fails here.
$drift = @(Get-ModuleDrift $checked.ToArray() $scanned)
Assert ($drift.Count -eq 0) "the modules checked are not the pinned scanned list: $($drift -join '; ')"
Assert ($total -eq 0) "ordinal guard refused $total violations"
Write-Output "s8-ordinal: $($checked.Count) modules checked and $($pending.Count) pending, as pinned"
Exit-VLiteS8AzGuard $azGuard
Write-Output "s8-ordinal: $script:Checks checks passed"
