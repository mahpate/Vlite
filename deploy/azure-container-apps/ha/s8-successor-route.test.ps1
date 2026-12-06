#Requires -Version 5.1
# DD-009 S8 successor route (CR-I8-2; decision 41's section 1.8 addendum, amendment 1): the builder against the frozen
# 300-byte route vector and CR-I8-2's checks 1 and 2 as successor_route.rs holds them, offline. -Mutation <name> runs
# the suite against one mutant; -Mutants runs every mutant in its own process.
param([string]$Mutation = '', [switch]$Mutants)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 's8-az-guard.test-helper.ps1')
$azGuard = Enter-VLiteS8AzGuard
$modulePath = Join-Path $PSScriptRoot 's8-successor-route.ps1'
# name -> exact text, found once in the module, and its replacement.
$mutantTable = [ordered]@{
    control = @('DD-009 S8 successor route: the route a staged suffix run claims', 'DD-009 S8 successor route (comment-only control): the route a staged suffix run claims')
    scheme = @("if (-not `$Writer.StartsWith('https://', [StringComparison]::Ordinal)) { return `$false }", '')
    hostMax = @("if (`$fqdn.Length -gt 253) { return `$false }", '')
    labelsMin = @("if (`$labels.Count -lt 3) { return `$false }", "if (`$labels.Count -lt 2) { return `$false }")
    labelHyphen = @("'\A[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?\z'", "'\A[a-z0-9-]{1,63}\z'")
    labelMax = @("'\A[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?\z'", "'\A[a-z0-9](?:[a-z0-9-]{0,62}[a-z0-9])?\z'")
    labelCase = @("if (`$label -cnotmatch '\A[a-z0-9](?:", "if (`$label -notmatch '\A[a-z0-9](?:")
    appLower = @("if (`$code -ge 65 -and `$code -le 90) { `$code += 32 }", '')
    # The fold's edges, A and Z, each left unfolded. Widening the range is an equivalent mutant: it would fold @ or [,
    # and a label holds neither them nor what they fold to, so no input tells it apart.
    appRangeLow = @("if (`$code -ge 65 -and `$code -le 90) { `$code += 32 }", "if (`$code -ge 66 -and `$code -le 90) { `$code += 32 }")
    appRangeHigh = @("if (`$code -ge 65 -and `$code -le 90) { `$code += 32 }", "if (`$code -ge 65 -and `$code -le 89) { `$code += 32 }")
    appCompare = @("return [string]::Equals(`$labels[0], `$lower.ToString(), [StringComparison]::Ordinal)", 'return $true')
    appSegment = @("`$app = `$segments[`$segments.Count - 1]", "`$app = `$segments[`$segments.Count - 2]")
    tenantGrammar = @("`$Tenant -cnotmatch '\A[0-9a-f]{32}\z'", "`$Tenant -cnotmatch '\A[0-9a-fA-F]{32}\z'")
    lineageString = @("if (`$Lineage -isnot [string] -or `$Lineage -cnotmatch", "if (`$Lineage -cnotmatch")
    lineageGrammar = @("`$Lineage -cnotmatch '\A[0-9a-f]{16}\z'", "`$Lineage -cnotmatch '\A[0-9a-f]{1,16}\z'")
    epochType = @("if ((`$Epoch -isnot [int] -and `$Epoch -isnot [long]) -or `$Epoch -lt 1", "if (`$Epoch -lt 1")
    epochMin = @("-or `$Epoch -lt 1 -or", "-or `$Epoch -lt 0 -or")
    epochMax = @(" -or `$Epoch -gt 9007199254740991) {", ') {')
    audience = @("`$Audience -cnotmatch '\A[\x20-\x7e]{1,2048}\z'", "`$Audience -cnotmatch '\A.{1,2048}\z'")
    audienceMax = @("`$Audience -cnotmatch '\A[\x20-\x7e]{1,2048}\z'", "`$Audience -cnotmatch '\A[\x20-\x7e]{1,2049}\z'")
    writerString = @("if (`$Writer -isnot [string] -or `$AppResourceId -isnot [string] -or -not", "if (-not")
    kind = @("kind = 'dedicated'", "kind = 'shared'")
    routing = @("read_routing = 'writer_only'", "read_routing = 'any'")
    generation = @("binding_generation = [long]0", "binding_generation = [long]1")
    splice = @("'`"lineage`":' + `$decimal.ToString([Globalization.CultureInfo]::InvariantCulture)", "'`"lineage`":' + `$Lineage")
    maxBytes = @("if (`$bytes.Length -gt `$script:VLiteS8SuccessorRouteMaxBytes) {", 'if ($false) {')
}
if ($Mutants) {
    # Each mutant runs the whole suite in a new process of this shell; the comment-only control must survive. A
    # child's stderr is data here: under Stop, Windows PowerShell 5.1 would turn it into a terminating error.
    $ErrorActionPreference = 'Continue'
    $shell = (Get-Process -Id $PID).Path
    $failures = [Collections.Generic.List[string]]::new()
    foreach ($name in @($mutantTable.Keys)) {
        $output = @(& $shell -NoProfile -NonInteractive -ExecutionPolicy Bypass -File $PSCommandPath -Mutation $name 2>&1 | ForEach-Object { [string]$_ })
        $code = $LASTEXITCODE
        $text = $output -join "`n"
        if ($name -ceq 'control') {
            if ($code -ne 0) { $failures.Add("control did not survive: $($output | Select-Object -Last 3)") }
            Write-Output "control SURVIVED ($($output | Select-Object -Last 1))"
        } elseif ($code -eq 0) { $failures.Add("$name survived"); Write-Output "$name SURVIVED" }
        elseif ($text -match 'ParserError|Unexpected token|Missing closing|Mutant anchor') { $failures.Add("$name did not load: $($output | Select-Object -Last 2)"); Write-Output "$name BROKEN" }
        else { Write-Output "$name KILLED ($(@($output | Where-Object { $_ -match '\S' }) | Select-Object -Last 1))" }
    }
    if ($failures.Count -gt 0) { throw ("s8-successor-route mutants: " + ($failures -join '; ')) }
    Exit-VLiteS8AzGuard $azGuard
    Write-Output "s8-successor-route mutants: $($mutantTable.Count - 1) killed, the control survives"
    return
}
if ($Mutation) {
    if (-not $mutantTable.Contains($Mutation)) { throw "Unknown mutant $Mutation" }
    $source = [IO.File]::ReadAllText($modulePath)
    $pair = $mutantTable[$Mutation]
    $at = $source.IndexOf($pair[0], [StringComparison]::Ordinal)
    if ($at -lt 0 -or $source.IndexOf($pair[0], $at + 1, [StringComparison]::Ordinal) -ge 0) { throw "Mutant anchor must match exactly once: $Mutation" }
    $source = $source.Replace($pair[0], $pair[1])
    # A dynamically compiled block has no script filename, hence no automatic PSScriptRoot.
    $source = $source.Replace('$PSScriptRoot', ("'" + $PSScriptRoot.Replace("'", "''") + "'"))
    . ([scriptblock]::Create($source))
} else { . $modulePath }

$script:Checks = 0
$root = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\..\..'))
function Assert($Value, [string]$Message) {
    $script:Checks++
    if (-not $Value) { throw $Message }
}
function Refuses([scriptblock]$Action, [string]$Pattern) {
    $message = ''
    try { $null = & $Action } catch { $message = [string]$_.Exception.Message }
    Assert ($message -cmatch $Pattern) "Expected $Pattern, got '$message'"
}

$routeApp = '/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg/providers/Microsoft.App/containerApps/vha-s8-0123456789ab-w1'
$routeWriter = 'https://vha-s8-0123456789ab-w1.bluesky-0a1b2c3d.westus3.azurecontainerapps.io'
$golden = '{"audience":"backend-0123456789abcdef0123456789abcdef","binding_generation":0,"epoch":2,"kind":"dedicated","lineage":18364758544493064720,"read_routing":"writer_only","tenant":"0123456789abcdef0123456789abcdef","writer":"https://vha-s8-0123456789ab-w1.bluesky-0a1b2c3d.westus3.azurecontainerapps.io"}'
$e9 = [string][char]0xE9
$c0 = [string][char]0x1F
$kelvin = [string][char]0x212A
function New-Route($Tenant = '0123456789abcdef0123456789abcdef', $Writer = $routeWriter, $Audience = 'backend-0123456789abcdef0123456789abcdef',
    $Lineage = 'fedcba9876543210', $Epoch = 2, $AppResourceId = $routeApp) {
    ConvertTo-VLiteS8SuccessorRoute $Tenant $Writer $Audience $Lineage $Epoch $AppResourceId
}

# The frozen route vector (dd009-d9-v1-values.md, section G): 300 bytes, its lineage 0xfedcba9876543210 (above 2^53-1)
# as its exact decimal. The addendum carries it verbatim.
$route = New-Route
Assert ($route -is [byte[]] -and $route.Length -eq 300 -and (Get-VLiteS8Sha256 $route) -ceq '86ea844371be6f8676170a6c3765591a202db9b53e99cc3ccb13a5f1a3f06120' -and
    [string]::Equals([Text.Encoding]::ASCII.GetString($route), $golden, [StringComparison]::Ordinal)) "The route is not the frozen route vector: $([Text.Encoding]::ASCII.GetString($route))"
Assert ([IO.File]::ReadAllText((Join-Path $root 'docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-d9-v1-values.md')).Contains($golden)) 'The addendum does not carry the route vector verbatim'
Assert ([Text.Encoding]::ASCII.GetString((New-Route -Lineage 'ffffffffffffffff')).Contains('"lineage":18446744073709551615,') -and
    [Text.Encoding]::ASCII.GetString((New-Route -Lineage '0000000000000001')).Contains('"lineage":1,')) 'A lineage is not its exact unsigned decimal'
Assert ($script:VLiteS8SuccessorRouteMaxBytes -eq 16384) 'The route bound is not CR-I8-2''s 16 KiB'

# Check 2 admits: an .internal. FQDN, the app's name in another ASCII case, three labels, a 63-character label and a
# 253-character host.
$long = 'vha-s8-0123456789ab-w1.' + ('a' * 63) + '.' + ('b' * 63) + '.' + ('c' * 63) + '.'
Assert ($long.Length + 38 -eq 253) 'The 253-character host fixture is not 253 characters'
foreach ($admitted in @('https://vha-s8-0123456789ab-w1.internal.bluesky-0a1b2c3d.westus3.azurecontainerapps.io', ('https://' + $long + ('d' * 38)),
    'https://vha-s8-0123456789ab-w1.a.b')) {
    Assert ((New-Route -Writer $admitted).Length -gt 0) "Check 2 refused an admitted writer: $admitted"
    Assert (Test-VLiteS8SuccessorWriter $admitted $routeApp) "Check 2 refused an admitted writer: $admitted"
}
Assert ((New-Route -AppResourceId ($routeApp.Substring(0, $routeApp.Length - 'vha-s8-0123456789ab-w1'.Length) + 'VHA-S8-0123456789AB-W1')).Length -eq 300) 'Check 2 refused the app''s name in uppercase'
Assert ((New-Route -Writer $routeWriter.Replace('-w1.', '-wk.') -AppResourceId $routeApp.Replace('-w1', '-wK')).Length -gt 0) 'Check 2 refused an ASCII K in the app''s name'
Assert ((New-Route -Writer $routeWriter.Replace('-w1.', '-az.') -AppResourceId $routeApp.Replace('-w1', '-AZ')).Length -gt 0) 'Check 2 refused an ASCII A or Z, the fold''s edges, in the app''s name'
# Check 2 refuses, each with one pinned message: another or uppercase scheme; a port, path, query, fragment or userinfo;
# uppercase; two labels; an empty, 64-character, hyphen-edged or underscored label; a 254-character host; another first
# label; an app ID with an empty or non-ASCII last segment (a Kelvin sign that only Unicode lowercasing makes k);
# whitespace; a writer or app ID that is not a string.
foreach ($case in @(
    @('http://vha-s8-0123456789ab-w1.bluesky-0a1b2c3d.westus3.azurecontainerapps.io', $routeApp),
    @('httpx://vha-s8-0123456789ab-w1.bluesky-0a1b2c3d.westus3.azurecontainerapps.io', $routeApp),
    @('HTTPS://vha-s8-0123456789ab-w1.bluesky-0a1b2c3d.westus3.azurecontainerapps.io', $routeApp),
    @('https://VHA-S8-0123456789AB-W1.bluesky-0a1b2c3d.westus3.azurecontainerapps.io', $routeApp),
    @('https://vha-s8-0123456789ab-w1.Bluesky-0a1b2c3d.westus3.azurecontainerapps.io', $routeApp),
    @(($routeWriter + ':443'), $routeApp), @(($routeWriter + '/'), $routeApp), @(($routeWriter + '?x=1'), $routeApp), @(($routeWriter + '#f'), $routeApp),
    @('https://u@vha-s8-0123456789ab-w1.bluesky-0a1b2c3d.westus3.azurecontainerapps.io', $routeApp),
    @('https://vha-s8-0123456789ab-w1.azurecontainerapps', $routeApp), @('https://vha-s8-0123456789ab-w1..westus3.azurecontainerapps.io', $routeApp),
    @(('https://vha-s8-0123456789ab-w1.' + ('a' * 64) + '.io'), $routeApp), @(('https://' + $long + ('d' * 39)), $routeApp),
    @('https://vha-s8-0123456789ab-w1.-bluesky.io', $routeApp), @('https://vha-s8-0123456789ab-w1.bluesky-.io', $routeApp),
    @('https://vha-s8-0123456789ab-w1.blue_sky.io', $routeApp), @('https://vha-s8-0123456789ab-w0.bluesky-0a1b2c3d.westus3.azurecontainerapps.io', $routeApp),
    @($routeWriter, ($routeApp + '/')), @($routeWriter, ''), @($routeWriter.Replace('-w1.', '-wk.'), $routeApp.Replace('-w1', '-w' + $kelvin)),
    @($routeWriter, 'vha-s8-0123456789ab-w1-extra'), @(" $routeWriter", $routeApp), @("$routeWriter`n", $routeApp),
    @([Text.StringBuilder]::new($routeWriter), $routeApp), @($routeWriter, [Text.StringBuilder]::new($routeApp)), @($routeWriter, $null), @(7, $routeApp))) {
    # A pair, not "writer + (suffix, app)": PowerShell's comma binds tighter than +, which would refuse for another reason.
    Assert ($case -is [array] -and $case.Count -eq 2) "A check-2 case is not a (writer, app ID) pair: $case"
    Refuses { New-Route -Writer $case[0] -AppResourceId $case[1] } '\Athe successor route''s writer fails CR-I8-2''s check 2\z'
}
# Check 1's own fields, each refused by name and never echoed: a tenant, lineage or audience that is not a string of its
# grammar (a number is never read as hex), and an epoch that is not a positive safe integer.
foreach ($tenant in @('0123456789ABCDEF0123456789abcdef', ('0' * 31), ('0' * 33), 1234, $null, [Text.StringBuilder]::new('0123456789abcdef0123456789abcdef'))) {
    Refuses { New-Route -Tenant $tenant } '\Athe successor route''s tenant is not 32 lowercase hex\z'
}
foreach ($lineage in @('FEDCBA9876543210', 'fedcba987654321', 'fedcba98765432100', [long]1234567890123456, [UInt64]::MaxValue, 'fedcba987654321g', $null)) {
    Refuses { New-Route -Lineage $lineage } '\Athe successor route''s lineage is not 16 lowercase hex\z'
}
foreach ($epoch in @(0, -1, 9007199254740992, '2', 2.0, [decimal]2, $true, $null)) { Refuses { New-Route -Epoch $epoch } '\Athe successor route''s epoch is not a positive safe integer\z' }
foreach ($audience in @('', ('a' * 2049), "backend-$e9", "backend`t1", "backend$c0", $null, 7)) {
    Refuses { New-Route -Audience $audience } '\Athe successor route''s audience is not 1 to 2048 printable ASCII characters\z'
}
Assert ((New-Route -Audience ('a' * 2048) -Epoch 9007199254740991).Length -gt 2048) 'A 2048-character audience or the largest safe epoch was refused'
Assert ((New-Route -Epoch 1).Length -eq 300 -and (New-Route -Epoch ([int]2)).Length -eq 300) 'An int or the smallest epoch was refused'
# Every field the vector fixes is the vector's, and the bytes' bound refuses at it: the 300-byte route at a 299-byte bound.
$bound = $script:VLiteS8SuccessorRouteMaxBytes
try {
    $script:VLiteS8SuccessorRouteMaxBytes = 299
    Refuses { New-Route } '\Athe successor route is over 299 bytes\z'
    $script:VLiteS8SuccessorRouteMaxBytes = 300
    Assert ((New-Route).Length -eq 300) 'A route at its bound was refused'
} finally { $script:VLiteS8SuccessorRouteMaxBytes = $bound }

Exit-VLiteS8AzGuard $azGuard
Write-Output "s8-successor-route: $script:Checks checks passed"
