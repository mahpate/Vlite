#Requires -Version 5.1
$ErrorActionPreference = 'Stop'
$pending = @('qualify-disposable-writer.ps1', 's8-arm-transport.ps1', 's8-c4-evidence.ps1', 's8-checkpoint.ps1',
    's8-evidence-store.ps1', 's8-log-channel.ps1', 's8-plan-commands.ps1',
    's8-driver-steps.ps1', 's8-secrets.ps1')
$exemptionPins = @{}
$script:Checks = 0
function Assert($Value, [string]$Message) {
    $script:Checks++
    if (-not $Value) { throw $Message }
}
function Test-NonTextOperand($Node) {
    if ($Node -is [Management.Automation.Language.ParenExpressionAst] -and
        $Node.Pipeline -is [Management.Automation.Language.PipelineAst] -and $Node.Pipeline.PipelineElements.Count -eq 1 -and
        $Node.Pipeline.PipelineElements[0] -is [Management.Automation.Language.CommandExpressionAst]) {
        return (Test-NonTextOperand $Node.Pipeline.PipelineElements[0].Expression)
    }
    if ($Node -is [Management.Automation.Language.ConstantExpressionAst] -and $Node.Value -is [ValueType]) { return $true }
    if ($Node -is [Management.Automation.Language.VariableExpressionAst]) {
        return $Node.VariablePath.UserPath -cin @('null', 'true', 'false', 'LASTEXITCODE')
    }
    if ($Node -is [Management.Automation.Language.ConvertExpressionAst]) {
        $typeName = $Node.Type.TypeName.FullName.ToLowerInvariant()
        if ($typeName.StartsWith('system.', [StringComparison]::Ordinal)) { $typeName = $typeName.Substring(7) }
        return $typeName -cin @('byte', 'sbyte', 'short', 'ushort', 'int', 'uint',
            'long', 'ulong', 'int16', 'uint16', 'int32', 'uint32', 'int64', 'uint64',
            'single', 'double', 'decimal', 'float', 'bool', 'boolean', 'bigint', 'numerics.biginteger')
    }
    if ($Node -is [Management.Automation.Language.MemberExpressionAst]) {
        return $Node.Member.Value -cin @('Count', 'Length', 'LongLength', 'get_Count', 'get_Length')
    }
    return $false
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
                $node.Expression.TypeName.FullName -cin @('string', 'System.String')
            if ((-not $node.Static -and $name -cin @('ToLower', 'ToUpper')) -or
                ((-not $node.Static -and $name -cin @('StartsWith', 'EndsWith', 'IndexOf', 'LastIndexOf', 'CompareTo')) -or
                    ($stringStatic -and $name -ieq 'Compare'))) {
                $ordinal = @($node.Arguments | Where-Object {
                    $_ -is [Management.Automation.Language.MemberExpressionAst] -and $_.Static -and
                    $_.Expression -is [Management.Automation.Language.TypeExpressionAst] -and
                    $_.Expression.TypeName.FullName -cin @('StringComparison', 'System.StringComparison') -and
                    $_.Member.Value -ceq 'Ordinal'
                }).Count -gt 0
                $char = $name -cin @('IndexOf', 'LastIndexOf') -and $node.Arguments.Count -gt 0 -and
                    $node.Arguments[0] -is [Management.Automation.Language.ConvertExpressionAst] -and
                    $node.Arguments[0].Type.TypeName.FullName -cin @('char', 'System.Char')
                if ($name -cin @('ToLower', 'ToUpper') -or (-not $ordinal -and -not $char)) { $rule = 'R4' }
            }
        } elseif ($node -is [Management.Automation.Language.CommandAst]) {
            $name = $node.GetCommandName()
            $parameters = @($node.CommandElements | Where-Object {
                $_ -is [Management.Automation.Language.CommandParameterAst]
            } | ForEach-Object { $_.ParameterName })
            if ($name -cin @('Sort-Object', 'Group-Object', 'Compare-Object', 'Get-Unique') -or
                ($name -ieq 'Select-Object' -and $parameters -icontains 'Unique') -or
                ($name -ieq 'Select-String' -and $parameters -inotcontains 'CaseSensitive') -or
                ($name -ieq 'Where-Object' -and @($parameters | Where-Object {
                    $_ -imatch '\A[ci]?(?:eq|ne|lt|le|gt|ge|(?:not)?(?:like|match|in|contains))\z'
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
foreach ($name in $pending) {
    Assert (Test-Path -LiteralPath (Join-Path $PSScriptRoot $name) -PathType Leaf) "pending module missing: $name"
}
$total = 0
foreach ($file in Get-ChildItem -LiteralPath $PSScriptRoot -File) {
    if (-not ([string]::Equals($file.Name, 'qualify-disposable-writer.ps1', [StringComparison]::Ordinal) -or
        ($file.Name -cmatch '\As8-.*\.ps1\z' -and $file.Name -cnotmatch '(?:\.test\.ps1\z|test-helper)'))) { continue }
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
    $total += $violations.Count
}
Assert ($total -eq 0) "ordinal guard refused $total violations"
Write-Output "s8-ordinal: $script:Checks checks passed"
