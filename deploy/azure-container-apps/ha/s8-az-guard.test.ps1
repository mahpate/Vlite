# T2-2(b) (coordinator, batch 73): the Azure CLI profile guard that every S8 suite runs under (s8-az-guard.test-helper.ps1),
# and a pin that each S8 suite enters it before anything else runs and leaves it before reporting success.
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 's8-az-guard.test-helper.ps1')
$azGuard = Enter-VLiteS8AzGuard
$script:Checks = 0
function Assert([bool]$Condition, [string]$Message) {
    $script:Checks++
    if (-not $Condition) { throw "assertion: $Message" }
}

$temp = [IO.Path]::GetTempPath()
$suiteConfig = $env:AZURE_CONFIG_DIR
$suiteTelemetry = $env:AZURE_CORE_COLLECT_TELEMETRY
function Test-NewProfile([string]$Path) {
    $leaf = [IO.Path]::GetFileName($Path)
    $leaf -cmatch '\Avlite-s8-az-[0-9a-f]{32}\z' -and $Path -ceq [IO.Path]::Combine($temp, $leaf) -and [IO.Directory]::Exists($Path) -and
        @([IO.Directory]::GetFileSystemEntries($Path)).Count -eq 0
}
function Get-ExitRefusal($Guard) {
    try { Exit-VLiteS8AzGuard $Guard } catch { return $_.Exception.Message }
    return ''
}
function Set-Caller($Config, $Telemetry) {
    # Untyped, so $null unsets a variable: pwsh 7.5 and later keep a variable set to ''.
    $env:AZURE_CONFIG_DIR = $Config
    $env:AZURE_CORE_COLLECT_TELEMETRY = $Telemetry
}
$outerConfig = Join-Path $temp ('vlite-s8-az-outer-' + [guid]::NewGuid().ToString('N'))
$leftovers = [Collections.Generic.List[string]]::new()
try {
    # Enter makes a new empty profile under the temporary directory and turns CLI telemetry off. Exit puts back the caller's
    # settings, including unset ones, and removes the profile it made while that is still empty.
    # Guards nest: a guard entered under another guard's empty profile shares it, and leaves it to the guard that made it.
    foreach ($outer in @(@{ config = $outerConfig; telemetry = 'yes' }, @{ config = $null; telemetry = $null })) {
        Set-Caller $outer.config $outer.telemetry
        $first = Enter-VLiteS8AzGuard
        $firstProfile = $env:AZURE_CONFIG_DIR
        Assert ((Test-NewProfile $firstProfile) -and $env:AZURE_CORE_COLLECT_TELEMETRY -ceq 'false') 'Enter did not set a new empty profile and turn telemetry off'
        $second = Enter-VLiteS8AzGuard
        Assert ($env:AZURE_CONFIG_DIR -ceq $firstProfile -and $env:AZURE_CORE_COLLECT_TELEMETRY -ceq 'false') 'A nested Enter did not share its caller''s empty profile'
        Exit-VLiteS8AzGuard $second
        Assert ($env:AZURE_CONFIG_DIR -ceq $firstProfile -and $env:AZURE_CORE_COLLECT_TELEMETRY -ceq 'false' -and (Test-NewProfile $firstProfile)) 'A nested Exit did not return to the outer guard, or removed the profile it shares'
        Exit-VLiteS8AzGuard $first
        Assert (-not [IO.Directory]::Exists($firstProfile)) 'Exit kept an empty profile it made'
        if ($null -eq $outer.config) {
            Assert (-not (Test-Path -LiteralPath Env:\AZURE_CONFIG_DIR) -and -not (Test-Path -LiteralPath Env:\AZURE_CORE_COLLECT_TELEMETRY)) 'Exit set a profile or telemetry the caller had not set'
        } else {
            Assert ($env:AZURE_CONFIG_DIR -ceq $outer.config -and $env:AZURE_CORE_COLLECT_TELEMETRY -ceq $outer.telemetry -and -not [IO.Directory]::Exists($outer.config)) 'Exit did not restore the caller''s profile and telemetry'
        }
    }
    # Sibling suites, each started outside any guard, never share a profile, and neither removes the other's.
    Set-Caller $outerConfig 'yes'
    $sibling = Enter-VLiteS8AzGuard
    $siblingProfile = $env:AZURE_CONFIG_DIR
    $leftovers.Add($siblingProfile)
    Set-Caller $outerConfig 'yes'
    $other = Enter-VLiteS8AzGuard
    $otherProfile = $env:AZURE_CONFIG_DIR
    $leftovers.Add($otherProfile)
    Assert ((Test-NewProfile $siblingProfile) -and (Test-NewProfile $otherProfile) -and $siblingProfile -cne $otherProfile) 'Two guards entered outside any guard shared a profile'
    Exit-VLiteS8AzGuard $other
    Assert ([IO.Directory]::Exists($siblingProfile) -and -not [IO.Directory]::Exists($otherProfile)) 'A guard removed another guard''s profile'
    Exit-VLiteS8AzGuard $sibling
    Assert (-not [IO.Directory]::Exists($siblingProfile)) 'Exit kept an empty profile it made'
    # A profile is shared only if it is a guard's, under the temporary directory, and still empty; otherwise the suite gets
    # a new one, and the inherited one is left as it was.
    $used = Join-Path $temp ('vlite-s8-az-' + [guid]::NewGuid().ToString('N'))
    $leftovers.Add($used)
    $null = [IO.Directory]::CreateDirectory((Join-Path $used 'logs'))
    $elsewhere = Join-Path (Join-Path $temp ('vlite-s8-az-parent-' + [guid]::NewGuid().ToString('N'))) ('vlite-s8-az-' + [guid]::NewGuid().ToString('N'))
    $leftovers.Add([IO.Path]::GetDirectoryName($elsewhere))
    $upper = Join-Path $temp ('vlite-s8-az-' + [guid]::NewGuid().ToString('N').ToUpperInvariant())
    $leftovers.Add($upper)
    $foreign = Join-Path $temp ('vlite-s8-az-x' + [guid]::NewGuid().ToString('N'))
    $leftovers.Add($foreign)
    $missing = Join-Path $temp ('vlite-s8-az-' + [guid]::NewGuid().ToString('N'))
    foreach ($inherited in @($used, $elsewhere, $upper, $foreign, $outerConfig, $missing)) {
        if ($inherited -cne $used -and $inherited -cne $missing -and $inherited -cne $outerConfig) { $null = [IO.Directory]::CreateDirectory($inherited) }
        Set-Caller $inherited 'yes'
        $guard = Enter-VLiteS8AzGuard
        $made = $env:AZURE_CONFIG_DIR
        Assert ((Test-NewProfile $made) -and $made -cne $inherited) "Enter shared a profile that is not a guard's empty one: $inherited"
        Exit-VLiteS8AzGuard $guard
        Assert ($env:AZURE_CONFIG_DIR -ceq $inherited -and $env:AZURE_CORE_COLLECT_TELEMETRY -ceq 'yes' -and -not [IO.Directory]::Exists($made)) "Exit did not restore the inherited profile $inherited, or kept the one it made"
    }
    Assert (@([IO.Directory]::GetFileSystemEntries($used)).Count -eq 1 -and [IO.Directory]::Exists($elsewhere) -and [IO.Directory]::Exists($upper) -and
        [IO.Directory]::Exists($foreign) -and -not [IO.Directory]::Exists($missing) -and -not [IO.Directory]::Exists($outerConfig)) 'A guard changed a profile it did not make'
    # Any entry in the profile, a file or an empty folder, means the Azure CLI ran. Exit then refuses and names the entries.
    # It still restores the caller's settings, and it keeps the profile as evidence, whether it made it or shares it.
    foreach ($entry in @(@{ name = 'azureProfile.json'; file = $true }, @{ name = 'logs'; file = $false })) {
        Set-Caller $outerConfig 'yes'
        $ran = Enter-VLiteS8AzGuard
        $ranProfile = $env:AZURE_CONFIG_DIR
        $leftovers.Add($ranProfile)
        $nested = Enter-VLiteS8AzGuard
        $ranPath = Join-Path $ranProfile $entry.name
        if ($entry.file) { [IO.File]::WriteAllText($ranPath, '{}') } else { $null = [IO.Directory]::CreateDirectory($ranPath) }
        $nestedMessage = Get-ExitRefusal $nested
        Assert ($nestedMessage -ceq "a case ran the Azure CLI: $ranPath" -and $env:AZURE_CONFIG_DIR -ceq $ranProfile -and $env:AZURE_CORE_COLLECT_TELEMETRY -ceq 'false' -and
            (Test-Path -LiteralPath $ranPath)) "A nested Exit did not refuse a shared profile holding $($entry.name), restore its caller's settings and keep the profile: $nestedMessage"
        $message = Get-ExitRefusal $ran
        Assert ($message -ceq "a case ran the Azure CLI: $ranPath") "Exit did not refuse a profile holding $($entry.name): $message"
        Assert ($env:AZURE_CONFIG_DIR -ceq $outerConfig -and $env:AZURE_CORE_COLLECT_TELEMETRY -ceq 'yes') 'A refusing Exit did not restore the caller''s profile and telemetry'
        Assert ((Test-Path -LiteralPath $ranPath) -and [IO.Directory]::Exists($ranProfile)) 'A refusing Exit did not keep the profile as evidence'
    }
    # A suite this suite starts shares its profile, so the CLI running in that child process fails this suite's own check,
    # even though the child's failure alone would look like a killed mutant's.
    Set-Caller $outerConfig 'yes'
    $parent = Enter-VLiteS8AzGuard
    $parentProfile = $env:AZURE_CONFIG_DIR
    $leftovers.Add($parentProfile)
    $childScript = Join-Path $temp ('vlite-s8-az-child-' + [guid]::NewGuid().ToString('N') + '.ps1')
    $leftovers.Add($childScript)
    [IO.File]::WriteAllText($childScript, (@(
        'param([string]$Helper)',
        '$ErrorActionPreference = ''Stop''',
        '. $Helper',
        '$guard = Enter-VLiteS8AzGuard',
        '[Console]::Out.WriteLine("profile $env:AZURE_CONFIG_DIR")',
        '[IO.File]::WriteAllText((Join-Path $env:AZURE_CONFIG_DIR ''azureProfile.json''), ''{}'')',
        'try { Exit-VLiteS8AzGuard $guard } catch { [Console]::Out.WriteLine($_.Exception.Message); exit 3 }'
    ) -join "`r`n"), [Text.UTF8Encoding]::new($false))
    $shell = (Get-Process -Id $PID).Path
    $childOutput = @(& $shell -NoProfile -NonInteractive -ExecutionPolicy Bypass -File $childScript -Helper (Join-Path $PSScriptRoot 's8-az-guard.test-helper.ps1') 2>&1 |
        ForEach-Object { [string]$_ })
    $childExit = $LASTEXITCODE
    $childRan = Join-Path $parentProfile 'azureProfile.json'
    Assert ($childExit -eq 3 -and ($childOutput -join "`n") -ceq "profile $parentProfile`na case ran the Azure CLI: $childRan") "A child suite did not share its parent's profile: $childExit $($childOutput -join ' / ')"
    $parentMessage = Get-ExitRefusal $parent
    Assert ($parentMessage -ceq "a case ran the Azure CLI: $childRan" -and $env:AZURE_CONFIG_DIR -ceq $outerConfig) "The CLI in a child suite did not fail its parent's check: $parentMessage"
} finally {
    Set-Caller $suiteConfig $suiteTelemetry
    foreach ($leftover in $leftovers) {
        if ([IO.Directory]::Exists($leftover)) { [IO.Directory]::Delete($leftover, $true) }
        elseif ([IO.File]::Exists($leftover)) { [IO.File]::Delete($leftover) }
    }
}

# Every S8 suite enters the guard as its first statements after $ErrorActionPreference, so nothing it runs precedes the
# empty profile, and leaves it at least once. The harness keeps its own guard (qualify-disposable-writer.test.ps1).
$suites = @(Get-ChildItem -LiteralPath $PSScriptRoot -File | Where-Object { $_.Name -cmatch '\As8-.*\.test\.ps1\z' } | Sort-Object Name)
Assert ($suites.Count -ge 27 -and @($suites | Where-Object { $_.Name -ceq 's8-az-guard.test.ps1' }).Count -eq 1) "The S8 suites were not found: $($suites.Count)"
foreach ($suite in $suites) {
    $tokens = $null
    $errors = $null
    $ast = [Management.Automation.Language.Parser]::ParseFile($suite.FullName, [ref]$tokens, [ref]$errors)
    $statements = @($ast.EndBlock.Statements)
    $named = @($ast.FindAll({ param($node) $node -is [Management.Automation.Language.CommandAst] -and
                @('Enter-VLiteS8AzGuard', 'Exit-VLiteS8AzGuard') -contains $node.GetCommandName() }, $true))
    $entered = @($named | Where-Object { $_.GetCommandName() -ceq 'Enter-VLiteS8AzGuard' })
    $left = @($named | Where-Object { $_.GetCommandName() -ceq 'Exit-VLiteS8AzGuard' })
    $own = @($left | Where-Object { $_.Extent.Text -ceq 'Exit-VLiteS8AzGuard $azGuard' })
    # This suite nests guards in its own cases; every other suite enters one guard and leaves only that.
    $self = $suite.Name -ceq 's8-az-guard.test.ps1'
    Assert ($errors.Count -eq 0 -and $statements.Count -gt 3 -and $statements[0].Extent.Text -ceq "`$ErrorActionPreference = 'Stop'" -and
        $statements[1].Extent.Text -ceq ". (Join-Path `$PSScriptRoot 's8-az-guard.test-helper.ps1')" -and
        $statements[2].Extent.Text -ceq '$azGuard = Enter-VLiteS8AzGuard' -and $own.Count -ge 1 -and
        ($self -or ($entered.Count -eq 1 -and $own.Count -eq $left.Count))) "$($suite.Name) does not run under the Azure CLI profile guard"
}
$harness = [IO.File]::ReadAllText((Join-Path $PSScriptRoot 'qualify-disposable-writer.test.ps1'))
Assert ($harness.Contains('$env:AZURE_CONFIG_DIR = $suiteAzure.empty') -and $harness.Contains("`$env:AZURE_CORE_COLLECT_TELEMETRY = 'false'") -and
    $harness.Contains('Assert ($azRan.Count -eq 0) "A case ran the Azure CLI:')) 'The harness dropped its own Azure CLI profile guard'

Exit-VLiteS8AzGuard $azGuard
Write-Output "s8-az-guard: $script:Checks checks passed"
