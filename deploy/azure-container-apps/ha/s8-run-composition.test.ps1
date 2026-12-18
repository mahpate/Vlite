#Requires -Version 5.1
# DD-009 S8 -Mode Run's composition (batch 74; dd009-s8-run-composition.md sections 4.2 and 5): C0 to C6 over stubbed
# collaborators that record every call in one log, with the real D9 candidate assembler, C4 retention and archive-target
# projection, offline. -Mutation <name> runs the suite against one mutant; -Mutants runs every mutant in its own process.
param([string]$Mutation = '', [switch]$Mutants)
$ErrorActionPreference = 'Stop'
# Under -Mutation, the deciding failure on one line, from the error's first stack frame: the suite's Assert, or a
# module's refusal thrown outside this file (never a stub of the suite's). The error then ends the run as before.
trap {
    if ($Mutation) {
        $frame = [string]@(([string]$_.ScriptStackTrace) -split "`r?`n")[0]
        $comma = $frame.IndexOf(', ', [StringComparison]::Ordinal)
        $where = ''
        if ($frame.StartsWith('at ', [StringComparison]::Ordinal) -and $comma -gt 3) { $where = $frame.Substring(3, $comma - 3) }
        $kind = 'other'
        if ([string]::Equals($where, 'Assert', [StringComparison]::Ordinal) -and $frame.Contains($PSCommandPath)) { $kind = 'assertion' }
        elseif (-not $frame.Contains($PSCommandPath) -and $_.Exception.Message -cmatch '\As8_[a-z0-9_]+_(refused|stopped): ') { $kind = "refusal ($where)" }
        [Console]::Out.WriteLine("DECIDING $kind :: " + ($_.Exception.Message -replace '\s+', ' '))
    }
    break
}
. (Join-Path $PSScriptRoot 's8-az-guard.test-helper.ps1')
$azGuard = Enter-VLiteS8AzGuard
$modulePath = Join-Path $PSScriptRoot 's8-run-composition.ps1'
$mutantTable = [ordered]@{
    control = @("DD-009 S8 -Mode Run's composition (batch 74;", "DD-009 S8 -Mode Run's composition (comment-only control; batch 74;")
    gateProducers = @("`$null = & `$Gate 'producers'", '$null = 0')
    gateSuccessor = @("`$null = & `$Gate 'successor'", '$null = 0')
    gateCampaign = @("`$null = & `$Gate 'campaign'", '$null = 0')
    gateAttempt = @("`$null = & `$Gate 'd9-attempt'", '$null = 0')
    nullSender = @('$null -eq $EvidenceLogSend -or ', '')
    bindingCheck = @("if (-not [string]::Equals((ConvertTo-VLiteS8C4Canonical `$expected.binding), (ConvertTo-VLiteS8C4Canonical `$binding), [StringComparison]::Ordinal)) {", 'if ($false) {')
    identityCheck = @("-not [string]::Equals([string]`$identity.scopeId, [string]`$binding.scope.scope_id, [StringComparison]::Ordinal)) {", '$false) {')
    captureHead = @("-not [string]::Equals(`$Capture['headSha'], `$candidateSha, [StringComparison]::Ordinal) -or", '')
    archiveRole = @('[string]$Binding.principals.drv.client_id', '[string]$Binding.principals.w0.client_id')
    archiveDigest = @("-not [string]::Equals((Get-VLiteS8Sha256 `$bytes), [string]`$Binding.archive_target_digest.value, [StringComparison]::Ordinal)) {", '$false) {')
    skew = @('$script:VLiteS8RunCompositionSkewMs = [long]300000', '$script:VLiteS8RunCompositionSkewMs = [long]0')
    spanBound = @('$script:VLiteS8RunCompositionMaxSpanMs = [long]36300000', '$script:VLiteS8RunCompositionMaxSpanMs = [long]36400000')
    replicaTerm = @('$expires = $end + [long]$ReplicaTimeout * 1000 + $script:VLiteS8RunCompositionSkewMs', '$expires = $end + $script:VLiteS8RunCompositionSkewMs')
    approval = @('''{"schema":"vlite.seed-no-readers-approval/1","mode":"absent"}''', '''{"mode":"absent","schema":"vlite.seed-no-readers-approval/1"}''')
    foundationDigest = @("if (-not [string]::Equals((ConvertTo-VLiteS8C4Canonical `$digest), (ConvertTo-VLiteS8C4Canonical `$Foundation['digest']), [StringComparison]::Ordinal)) {", 'if ($false) {')
    foundationResult = @("-not [string]::Equals([string]`$packet.result, 'CANDIDATE', [StringComparison]::Ordinal)) { throw 'the packet is not a CANDIDATE foundation' }", "`$false) { throw 'the packet is not a CANDIDATE foundation' }")
    successor408 = @('[int]$status -eq 408 -or', '$false -or')
    successorReads = @('$script:VLiteS8RunCompositionSuccessorReads = 3', '$script:VLiteS8RunCompositionSuccessorReads = 2')
    successorSleep = @('$script:VLiteS8RunCompositionSuccessorSeconds = 15', '$script:VLiteS8RunCompositionSuccessorSeconds = 1')
    memberOrdinal = @('if ($key -is [string] -and [string]::Equals($key, $Name, [StringComparison]::Ordinal)) { return $Map[$key] }', 'if ($key -is [string] -and [string]::Equals($key, $Name, [StringComparison]::OrdinalIgnoreCase)) { return $Map[$key] }')
    ledgerFresh = @('$ledgerBytes = [IO.File]::ReadAllBytes($ledgerFile)', '$ledgerBytes = [byte[]]$foundationLive.Artifacts[[string]$read.ledger[''raw_sha256'']]')
    fixedPublisher = @('-Values $Values -Binding $binding -Publish $fixed -Transport $Transport -Persist $persist)', '-Values $Values -Binding $binding -Publish $retention.Publish -Transport $Transport -Persist $persist)')
    d9Result = @('-RequestStep $gatedStep -Result $d9Result)', '-RequestStep $gatedStep -Result ([ordered]@{}))')
    d9Shape = @('return ,([byte[]]$packet.Bytes)', 'return $packet')
    campaignResult = @('-Context $context -Seams $seams -Result $Record)', '-Context $context -Seams $seams -Result ([ordered]@{}))')
    stopKept = @('if ($null -eq $composition.stop) { $composition.stop = [string]$_.Exception.Message }', '$null = 0')
    wiredParameter = @('if (-not $parameters.ContainsKey($parameter)) { $missing.Add("$name -$parameter") }', '$null = 0')
    # Batch 74 review fixes: S2's cross-review F1 to F3, and the code review's two Low gaps.
    lineageFromInputs = @('lineage = $binding.scope.lineage }', 'lineage = $Inputs.identity.lineage }')
    notBeforeWrong = @('notBeforeUtc = $NotBeforeUtc; bindingRef = $retained.binding', 'notBeforeUtc = $WindowStartUtc; bindingRef = $retained.binding')
    otherAudience = @('try { $audience = $Plan[''documents''][''backend-trust''].json.audience } catch { $audience = $null }', 'try { $audience = ''api://'' + $fqdn } catch { $audience = $null }')
    landedAtC0 = @('$null = New-VLiteS8CampaignRows $Landed', 'if ($false) { $null = New-VLiteS8CampaignRows $Landed }')
    notBeforeAtC0 = @('$null = ConvertTo-VLiteS8CampaignTime $NotBeforeUtc', 'if ($false) { $null = ConvertTo-VLiteS8CampaignTime $NotBeforeUtc }')
    readbackInner = @('Stop-VLiteS8RunComposition "foundation readback: $inner"', 'Stop-VLiteS8RunComposition ''foundation readback''')
    readbackOwn = @('if ($inner.StartsWith(''s8_run_composition_refused: '', [StringComparison]::Ordinal)) { throw }', '$null = 0')
    q6AfterRetain = @('$targetBytes = Get-VLiteS8RunCompositionArchiveTarget $plan $binding', '$composition.retained = [ordered]@{ acceptorPolicy = (New-VLiteS8C4Artifact $AcceptorPolicy ''application/json'' $retention) }; $targetBytes = Get-VLiteS8RunCompositionArchiveTarget $plan $binding')
    logPublisher = @('$retention.Publish $publishLog $Resolver', '$retention.Publish $retention.Publish $Resolver')
    # Batch 74 B2 (the review of 20c4020c): the window is Run's floor, taken only as an integer; the record serializes.
    activeFromInputs = @('([long]$ActiveSeconds) ([long]$timeout)', '([long]$Inputs[''limits''][''activeSeconds'']) ([long]$timeout)')
    activeType = @('if (($ActiveSeconds -isnot [int] -and $ActiveSeconds -isnot [long]) -or', 'if (($ActiveSeconds -isnot [int] -and $ActiveSeconds -isnot [long] -and $ActiveSeconds -isnot [double]) -or')
    activeLow = @('-or [long]$ActiveSeconds -lt 1 -or', '-or')
    activeEdge = @('[long]$ActiveSeconds -gt [long]$script:VLiteS8RunCompositionActiveMax -or', '[long]$ActiveSeconds -ge [long]$script:VLiteS8RunCompositionActiveMax -or')
    activeMax = @('$script:VLiteS8RunCompositionActiveMax = [long]28800', '$script:VLiteS8RunCompositionActiveMax = [long]28801')
    recordSerializable = @('$Record[''composition''] = $composition', '$composition.gate = $Gate; $Record[''composition''] = $composition')
    # Batch 80 (ruling 1): Run's one refs cache reaches the composition's retention and its live collector.
    compositionCache = @('$retention = New-VLiteS8C4Retention (New-VLiteS8EvidencePublisher $target $EvidenceSend $Sleep) $RetentionCache', '$retention = New-VLiteS8C4Retention (New-VLiteS8EvidencePublisher $target $EvidenceSend $Sleep)')
    collectorCache = @('Publish = $retention.Publish; Cache = $retention.Cache }', 'Publish = $retention.Publish }')
    # Batch 81 (run D's finding): W7, the run's own phase-1 receipt, read at C0 and published at C2.
    w7Publish = @('$etag = & $fixed $script:VLiteS8RunCompositionImageReceiptName $imageReceipt ''application/json''', '$etag = ''"0x8DDF"''')
    w7OtherBytes = @('& $fixed $script:VLiteS8RunCompositionImageReceiptName $imageReceipt ''application/json''', '& $fixed $script:VLiteS8RunCompositionImageReceiptName ([byte[]]$imageReceipt[0..($imageReceipt.Length - 2)]) ''application/json''')
    w7Name = @('$script:VLiteS8RunCompositionImageReceiptName = ''receipts/v1/image.json''', '$script:VLiteS8RunCompositionImageReceiptName = ''receipts/v1/image-receipt.json''')
    w7Etag = @('if ($etag -isnot [string] -or $etag -cnotmatch ''\A"[\x21-\x7e]{1,126}"\z'') { Stop-VLiteS8RunComposition ''image receipt etag'' }', '$null = 0')
    w7Record = @('$composition.imageReceipt = [ordered]@{ name = $script:VLiteS8RunCompositionImageReceiptName;', '$null = [ordered]@{ name = $script:VLiteS8RunCompositionImageReceiptName;')
    w7Pin = @('$bytes = Read-VLiteS8RecordBytes $InputRoot $record ''image.receipt''', '$bytes = [IO.File]::ReadAllBytes((Join-Path $InputRoot ''receipt.json''))')
    w7Canonical = @('if (-not [string]::Equals((Get-VLiteS8Sha256 $canonical), (Get-VLiteS8Sha256 $bytes), [StringComparison]::Ordinal)) {', 'if ($false) {')
    w7Profile = @('$canonical = ConvertTo-VLiteS8ImageReceiptBytes $receipt', '$canonical = [Text.UTF8Encoding]::new($false).GetBytes((ConvertTo-VLiteS8Canonical $receipt))')
    w7Schema = @('$script:VLiteS8RunCompositionImageReceiptSchema = ''vlite.s8-image-receipt/3''', '$script:VLiteS8RunCompositionImageReceiptSchema = ''vlite.s8-image-receipt/2''')
    w7SchemaCheck = @("@('schema', `$script:VLiteS8RunCompositionImageReceiptSchema), ", '')
    w7RunIdCheck = @(", @('runId', (Get-VLiteS8RunCompositionMember `$Binding 'run_id'))", '')
    w7CandidateCheck = @("@('candidateSha', (Get-VLiteS8RunCompositionMember `$Binding 'candidate_commit')), ", '')
    w7DigestCheck = @(", @('digest', (Get-VLiteS8RunCompositionMember `$Binding 'image_digest'))", '')
    w7BinaryCheck = @("@('binary_sha256', (Get-VLiteS8RunCompositionMember `$Binding 'binary_sha256')), ", '')
    w7PlatformCheck = @(", @('platform', 'linux/amd64')", '')
    w7Type = @('if ($value -isnot [string] -or -not [string]::Equals($value, $pair[1], [StringComparison]::Ordinal)) {', 'if (-not [string]::Equals($value, $pair[1], [StringComparison]::Ordinal)) {')
    w7Ordinal = @('-not [string]::Equals($value, $pair[1], [StringComparison]::Ordinal)) {', '-not [string]::Equals($value, $pair[1], [StringComparison]::OrdinalIgnoreCase)) {')
    w7MemberCase = @('[string]::Equals($key, [string]$pair[0], [StringComparison]::Ordinal)) { $value = $receipt[$key] }', '[string]::Equals($key, [string]$pair[0], [StringComparison]::OrdinalIgnoreCase)) { $value = $receipt[$key] }')
    w7Unrolled = @('{ $value = $receipt[$key] }', '{ $value = Get-VLiteS8RunCompositionMember $receipt $key }')
}
if ($Mutants) {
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
        else {
            # Only a suite assertion or a module's refusal decides; anything else is the suite's own scaffolding.
            $deciding = @($output | Where-Object { $_.StartsWith('DECIDING ', [StringComparison]::Ordinal) })
            $line = ''
            if ($deciding.Count -eq 1) { $line = $deciding[0].Substring(9) }
            if (-not ($line.StartsWith('assertion :: ', [StringComparison]::Ordinal) -or $line.StartsWith('refusal (', [StringComparison]::Ordinal))) {
                $failures.Add("$name was not killed by an assertion or a module's refusal: $(@($deciding) + @($output | Select-Object -Last 1))")
                Write-Output "$name SCAFFOLD"
            } else {
                $cut = $line.IndexOf(" (got '", [StringComparison]::Ordinal)
                if ($cut -gt 0) { $line = $line.Substring(0, $cut) }
                if ($line.Length -gt 240) { $line = $line.Substring(0, 240) + '...' }
                Write-Output "$name KILLED by $line"
            }
        }
    }
    if ($failures.Count -gt 0) { throw ("s8-run-composition mutants: " + ($failures -join '; ')) }
    Exit-VLiteS8AzGuard $azGuard
    Write-Output "s8-run-composition mutants: $($mutantTable.Count - 1) killed, the control survives"
    return
}
if ($Mutation) {
    if (-not $mutantTable.Contains($Mutation)) { throw "Unknown mutant $Mutation" }
    $source = [IO.File]::ReadAllText($modulePath)
    $pair = @([string]$mutantTable[$Mutation][0], [string]$mutantTable[$Mutation][1])
    $at = $source.IndexOf($pair[0], [StringComparison]::Ordinal)
    if ($at -lt 0 -or $source.IndexOf($pair[0], $at + 1, [StringComparison]::Ordinal) -ge 0) { throw "Mutant anchor must match exactly once: $Mutation" }
    $source = $source.Replace($pair[0], $pair[1])
    $source = $source.Replace('$PSScriptRoot', ("'" + $PSScriptRoot.Replace("'", "''") + "'"))
    . ([scriptblock]::Create($source))
} else { . $modulePath }
# Run's module (batch 74 B2): section 10 runs Run's own Composition seam over this world. The composition, or its
# mutant, is already loaded, so Run's module loads only itself.
. (Join-Path $PSScriptRoot 's8-run-mode.ps1')

$script:Checks = 0
$ascii = [Text.Encoding]::ASCII
$utf8 = [Text.UTF8Encoding]::new($false)
$root = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\..\..'))
function Assert($Value, [string]$Message) {
    $script:Checks++
    if (-not $Value) { throw $Message }
}
function Same($Actual, $Expected, [string]$Message) {
    Assert ([string]::Equals([string]$Actual, [string]$Expected, [StringComparison]::Ordinal)) "$Message (got '$Actual', wanted '$Expected')"
}
function Get-Refusal([scriptblock]$Action) {
    try { $null = & $Action } catch { return [string]$_.Exception.Message }
    return ''
}
function Canonical($Value) { return (ConvertTo-VLiteS8C4Canonical $Value) }

# --- 1. Wiring (R1): every function both modules call, with its named parameters; the table is the modules' own ---
Assert-VLiteS8RunCompositionWired
Assert $true 'every function the composition and the replay call is loaded, with its parameters'
$saved = ${function:Get-VLiteS8TargetValue}
Remove-Item -LiteralPath Function:\Get-VLiteS8TargetValue
Same (Get-Refusal { Assert-VLiteS8RunCompositionWired }) 's8_run_refused: not wired: Get-VLiteS8TargetValue' 'a missing function is named'
${function:Get-VLiteS8TargetValue} = $saved
$saved = ${function:Write-VLiteS8EvidenceFile}
function Write-VLiteS8EvidenceFile { param([string]$Directory, [string]$Name) }
Same (Get-Refusal { Assert-VLiteS8RunCompositionWired }) 's8_run_refused: not wired: Write-VLiteS8EvidenceFile -Bytes' 'a function without a parameter passed by name is named'
${function:Write-VLiteS8EvidenceFile} = $saved
# The table is derived from both modules' syntax: each function called, or captured as ${function:X}, that neither
# defines, with the parameters passed to it by name, including through the variable that captured it.
$defined = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
$found = [ordered]@{}
foreach ($file in @('s8-github-replay.ps1', 's8-run-composition.ps1')) {
    $tokens = $null; $errors = $null
    $ast = [Management.Automation.Language.Parser]::ParseFile((Join-Path $PSScriptRoot $file), [ref]$tokens, [ref]$errors)
    Same $errors.Count 0 "$file parses"
    foreach ($node in $ast.FindAll({ param($n) $n -is [Management.Automation.Language.FunctionDefinitionAst] }, $true)) { $null = $defined.Add($node.Name) }
    $captured = @{}
    foreach ($node in $ast.FindAll({ param($n) $n -is [Management.Automation.Language.AssignmentStatementAst] }, $true)) {
        $right = $node.Right
        if ($right -is [Management.Automation.Language.CommandExpressionAst] -and $right.Expression -is [Management.Automation.Language.VariableExpressionAst] -and
            [string]::Equals($right.Expression.VariablePath.DriveName, 'function', [StringComparison]::OrdinalIgnoreCase)) {
            $captured[$node.Left.VariablePath.UserPath] = $right.Expression.VariablePath.UserPath.Substring(9)
        }
    }
    foreach ($node in $ast.FindAll({ param($n) $n -is [Management.Automation.Language.CommandAst] }, $true)) {
        $name = $node.GetCommandName()
        $first = $node.CommandElements[0]
        if ($null -eq $name -and $first -is [Management.Automation.Language.VariableExpressionAst] -and $captured.ContainsKey($first.VariablePath.UserPath)) {
            $name = $captured[$first.VariablePath.UserPath]
        }
        if ($null -eq $name -or $name -cnotmatch '\A[A-Z][A-Za-z]+-VLiteS8') { continue }
        if (-not $found.Contains($name)) { $found[$name] = [Collections.Generic.List[string]]::new() }
        foreach ($element in $node.CommandElements) {
            if ($element -is [Management.Automation.Language.CommandParameterAst] -and -not $found[$name].Contains($element.ParameterName)) { $found[$name].Add($element.ParameterName) }
        }
    }
    foreach ($name in @($captured.Values)) { if (-not $found.Contains($name)) { $found[$name] = [Collections.Generic.List[string]]::new() } }
}
$external = [string[]]@(@($found.Keys) | Where-Object { -not $defined.Contains($_) })
[Array]::Sort($external, [StringComparer]::Ordinal)
$tableNames = [string[]]@($script:VLiteS8RunCompositionNeeds.Keys)
Same ($tableNames -join ',') ($external -join ',') 'the wiring table lists exactly the functions both modules call from elsewhere, in order'
foreach ($name in $external) {
    $wanted = [string[]]@($found[$name]); [Array]::Sort($wanted, [StringComparer]::Ordinal)
    $listed = [string[]]@($script:VLiteS8RunCompositionNeeds[$name]); [Array]::Sort($listed, [StringComparer]::Ordinal)
    Same ($listed -join ',') ($wanted -join ',') "the wiring table lists exactly the parameters passed to $name by name"
}
Same ($script:VLiteS8RunCompositionGates -join ',') 'producers,successor,campaign,d9-attempt' 'the composition''s own gates'

# --- Fixtures: one binding, W1b and W1a, phase 2's result, and a world of recording stubs --------------------------
$group = $script:VLiteS8Root.ToLowerInvariant()
$directory = '11111111-1111-1111-1111-111111111111'
$commit = 'b' * 40
$runId = '0123456789ab'
$w1a = $ascii.GetBytes('{"schema":"vlite.s8-producer-policy/1"}')
function New-RefBytes([byte[]]$Bytes, [string]$MediaType = 'application/json') {
    $sha = Get-VLiteS8Sha256 $Bytes
    return [ordered]@{ byte_length = [long]$Bytes.Length; media_type = $MediaType; name = "objects/$sha"; raw_sha256 = $sha; retention_revision = '"0x8DD0000000000001"' }
}
function New-Ref([string]$Text) { return (New-RefBytes $utf8.GetBytes($Text)) }
function New-Store([string]$Container, [string]$Prefix) {
    return [ordered]@{ account = 'vhas80123456789ab'; container = $Container; endpoint = 'https://vhas80123456789ab.blob.core.windows.net'; prefix = $Prefix; resolver_id = 'vlite.trusted-store/1' }
}
function New-Workload([string]$Role, [int]$N) {
    return [ordered]@{ client_id = "00000000-0000-0000-0000-00000000001$N"; incarnation = (New-Ref "{`"identity`":`"$Role`"}")
        principal = [ordered]@{ directory_id = $directory; object_id = "00000000-0000-0000-0000-00000000000$N" }
        resource_id = "$group/providers/microsoft.managedidentity/userassignedidentities/vha-s8-$runId-$Role" }
}
$targetDocument = [ordered]@{ account = 'vhas80123456789ab'; auth = 'managed_identity'; container = 's8-data'; prefix = 'seed/' }
$drvClient = '00000000-0000-0000-0000-000000000013'
$targetBytes = $utf8.GetBytes((Get-VLiteS8TargetValue $targetDocument $drvClient))
function New-Binding([byte[]]$Target = $targetBytes) {
    return [ordered]@{ archive = (New-Store 's8-data' 'seed/')
        archive_target_digest = [ordered]@{ protocol = 'vlite.archive-target-sha256/1'; value = (Get-VLiteS8Sha256 $Target) }
        binary_sha256 = 'f' * 64; candidate_commit = $commit; directory_id = $directory; domain = 's8-campaign'; harness_commit = 'c' * 40
        image_digest = 'sha256:' + ('e' * 64); phase1_plan = (New-Ref '{"phase":1}'); phase2_plan = (New-Ref '{"phase":2}')
        platform = [ordered]@{ architecture = 'x86_64'; filesystem = 'ext4'; os = 'linux' }
        principals = [ordered]@{ drv = (New-Workload 'drv' 3); gw = (New-Workload 'gw' 4)
            run = [ordered]@{ directory_id = $directory; object_id = '00000000-0000-0000-0000-000000000006' }; w0 = (New-Workload 'w0' 5) }
        resource_group_id = $group; run_id = $runId
        scope = [ordered]@{ authority = (New-Store 's8-authority' 'seed/'); installation_id = 'a1b2c3d4e5f60718'; lineage = '0123456789abcdef'
            operations = (New-Store 's8-control' 'control/tenant-operations/'); scope_id = 'scope-1'; tenant_id = '1' * 32 }
        subscription_id = $script:VLiteS8Subscription; tool_sha256 = 'd' * 64 }
}
function New-Capability([string]$Kind, [string]$Job, [string]$Case) {
    return [ordered]@{ job_name = $Job; kind = $Kind; protocol = "vlite.$Kind/1"; residuals = @("${Kind}: a residual"); required_cases = @([ordered]@{ case = $Case; target = 'lib' }) }
}
$w1b = $ascii.GetBytes((Canonical ([ordered]@{
    acceptor = [ordered]@{ authentication_kind = 'entra-managed-identity'; verb = 'tenant-deployment d9-accept'; workload = 'drv' }
    capabilities = @((New-Capability 's2-c' 'ha-s2-c' 'capacity::a'), (New-Capability 's3-b2' 'ha-s3-b2' 'backup::b'), (New-Capability 'cr-s4-1' 'ha-cr-s4-1' 'reader::c'))
    capacity = [ordered]@{ approved_records = @('5' * 64) }
    controls = [ordered]@{ campaign_ended = 'control/v1/campaign-ended.json'; revoked_prefix = 'control/v1/revoked/' }
    domain = 's8-campaign'; locators = [ordered]@{ image_receipt = 'receipts/v1/image.json'; request_prefix = 'requests/v1/' }
    run_actor = [ordered]@{ directory_id = $directory; object_id_sha256 = '6' * 64 }
    repository = 'mahpate/Vlite'; resource_group_id = $group; schema = 'vlite.s8-acceptor-policy/1'; status = 'approved'
    s7 = [ordered]@{ job_name = 'ha-azurite'; required_cases = @([ordered]@{ case = 'alpha::one'; target = 'ha_target' }); workflow_path = '.github/workflows/ci.yml' } })))
$s7 = [ordered]@{ ci_run_id = [long]123; conclusion = 'success'; counts = [ordered]@{ expected = [long]3; failed = [long]0; ignored = [long]0; passed = [long]3 }
    implementation_commit = $commit; job_id = [long]456; job_name = 'ha-azurite'; repository = 'mahpate/Vlite'
    required_cases_sha256 = (Get-VLiteS8S7RequiredCasesSha256 (Get-VLiteS8S7Expectation $w1b 's7').required); retained_result = (New-Ref '{"w2":"s7"}'); run_attempt = [long]2; workflow_commit = $commit }
$prerequisites = @(foreach ($kind in @('s2-c', 's3-b2', 'cr-s4-1')) {
    [ordered]@{ evidence = [ordered]@{ artifact = (New-Ref "{`"w2`":`"$kind`"}") }; implementation_commit = $commit; kind = $kind; protocol = "vlite.$kind/1" } })
$packetBytes = $ascii.GetBytes('{"schema":"vlite.s8-c4-foundation/1","fixture":"packet"}')
$ledgerBytes = $ascii.GetBytes("{`"fixture`":`"ledger`"}`n")
$ledgerRef = New-RefBytes $ledgerBytes 'application/x-ndjson'
$seedAuthorization = New-Ref '{"schema":"vlite.seed-no-readers-authorization/1"}'
$windowStart = [DateTime]::new(2026, 12, 7, 10, 0, 0, [DateTimeKind]::Utc)
$now = [DateTime]::new(2026, 12, 7, 11, 0, 0, [DateTimeKind]::Utc)
$nowMs = [long][DateTimeOffset]::new($now).ToUnixTimeMilliseconds()
$startMs = [long][DateTimeOffset]::new($windowStart).ToUnixTimeMilliseconds()
# Phase 2's halves the campaign's own input check reads (S2's cross-review F1; s8-campaign.test.ps1's New-SeedProduct and
# New-ReportValue): campaign-binding's product half, its scope the binding's, with seed-receipt.json as the engine writes it
# (batch 78: vlite.tenant-seed-receipt/1, its lineage the binding's as a u64; s8-campaign.test.ps1's fixture receipt, whose
# digest Python computed) and the seed intent naming it; transfer-report's line for the bootstrap and its retained
# reference; and the seed step's window, each for this tenant and the binding's scope and lineage.
$tenant = '1' * 32
$lineage = '0123456789abcdef'
$receiptBytes = $ascii.GetBytes('{"schema":"vlite.tenant-seed-receipt/1","operation_id":"2a86946d68dedbf501061905a9466239","configuration_digest":"' + ('ab' * 32) +
    '","lineage":81985529216486895,"database_digest":"' + ('cd' * 32) + '"}' + "`n")
$seedDigest = '600171c3f3038183171dbca52500bf19053bfb095b56b3b6518cd7b34221c503'
$seedOrigins = "seed/seed-origins/v1/$tenant/"
$seedReceipt = @{ bytes = $receiptBytes; name = "${seedOrigins}seed-receipt.json"; etag = '"0x2"' }
$intentBytes = $ascii.GetBytes((ConvertTo-VLiteS8Canonical ([ordered]@{ approval_request = [ordered]@{ etag = '"0x1"'; name = "${seedOrigins}approval-request.json"; sha256 = ('2' * 64) }
    archive_target = [ordered]@{ account = 'vhas80123456789ab'; container = 's8-data'; coordination_container = 's8-authority'; endpoint = $null; prefix = 'seed/' }
    archive_target_sha256 = ('1' * 64); database_digest = ('cd' * 32); installation_id = 'a1b2c3d4e5f60718'; lineage = $lineage
    no_readers_approval = [ordered]@{ mode = 'absent'; schema = 'vlite.seed-no-readers-approval/1' }; schema = 'vlite.seed-absent-intent/1'; scope_id = 'scope-1'
    seed_configuration_digest = ('ab' * 32); seed_id = '2a86946d68dedbf501061905a9466239'
    seed_receipt = [ordered]@{ etag = $seedReceipt.etag; name = $seedReceipt.name; sha256 = $seedDigest }; tenant_id = $tenant })))
$reportId = '5' * 64
$reportRevision = '6' * 32
$reportLine = 'vlite.dd009-transfer-report/1 ' + (ConvertTo-VLiteS8Canonical ([ordered]@{
    acknowledgement = [ordered]@{ expected_epoch = '1'; expected_revision = $reportRevision; report_id = $reportId }; code = $null; profile = 'disposable-v1'
    report = [ordered]@{ archive_status = $null
        archived = [ordered]@{ chain_sha256 = ('5' * 64); epoch = 1; index_sha256 = $null; manifest_sha256 = ('6' * 64); sequence = 3; set_id = 'set-0001' }
        archived_unix_ms = $null; epoch = 1; lineage = $lineage; loss = [ordered]@{ kind = 'unknown' }; observation = $null; phase = 'serving'
        report_id = $reportId; revision = $reportRevision; scope_id = 'scope-1'; writer_id_prefix = 'a1b2c3d4' }
    schema = 'vlite.dd009-transfer-report/1'
    target = [ordered]@{ authority_prefix = 'authority/'; authority_store_id = "azure:vhas8$runId/s8-authority"; installation_id = 'a1b2c3d4e5f60718'
        lifecycle_generation = '1'; lineage = $lineage; scope_id = 'scope-1' }
    tenant = [ordered]@{ reserved = $false; routed = $false }; tenant_id = $tenant }))
function New-Phase2([hashtable]$Changes = @{}) {
    $plan = [ordered]@{ runId = $runId; tenantId = $tenant; environmentId = $script:VLiteS8EnvironmentId; logWorkspaceCustomerId = '11111111-2222-3333-4444-555555555555'
        requestSteps = @([ordered]@{ step = 'd9'; pool = 2 }); image = [ordered]@{ reference = 'fixture' }
        bodies = @{ drv = @{ properties = @{ configuration = @{ replicaTimeout = 1800 } } } }
        documents = @{ 'archive-target' = @{ json = $targetDocument }; 'backend-trust' = @{ json = @{ audience = 'api://vlite-s8-writer' } } } }
    $phase2 = [ordered]@{ plan = $plan; ledger = [Collections.Generic.List[object]]::new()
        foundation = [ordered]@{ result = 'CANDIDATE'; codes = @(); packet = (New-RefBytes $packetBytes); digest = (Get-VLiteS8C4Tagged 'vlite.s8-c4-foundation/1' $packetBytes); binding = (New-Binding) }
        checkpoint = [ordered]@{ seedAuthorization = $seedAuthorization; policyApproval = (New-RefBytes $w1a) }
        writerImageCapacity = [ordered]@{ approved_record = (New-Ref '{"capacity":"record"}'); file = (New-Ref '{"capacity":"file"}'); measurement = (New-Ref '{"capacity":"measurement"}') }
        product = [ordered]@{ scope = (New-Binding).scope; seed_intent = @{ bytes = $intentBytes; name = "${seedOrigins}seed-intent.json"; etag = '"0x3"' }; seed_receipt = $seedReceipt }
        seed = [ordered]@{ step = 'seed'; status = 'Succeeded'; startTime = '2026-12-07T09:30:00+00:00'; endTime = '2026-12-07T09:32:00+00:00' }
        report = [ordered]@{ output = [ordered]@{ lines = [ordered]@{ 'vlite.dd009-transfer-report/1' = $reportLine } } }
        transferReport = (New-RefBytes $utf8.GetBytes($reportLine) 'text/plain') }
    foreach ($key in $Changes.Keys) { if ($null -eq $Changes[$key]) { $phase2.Remove($key) } else { $phase2[$key] = $Changes[$key] } }
    return $phase2
}
$inputs = [ordered]@{ candidateSha = $commit; identity = [ordered]@{ installationId = 'a1b2c3d4e5f60718'; scopeId = 'scope-1'; tenantId = '1' * 32 }; limits = [ordered]@{ activeSeconds = 28800 } }

# The world: every stub appends to one log; the scripted answers are its fields. Three real functions are kept before
# their stubs replace them: the store's reader (F3's token case), D9's step (F4's gate stop) and the campaign (section 10).
$realReadEvidence = ${function:Read-VLiteS8EvidenceObject}
$realD9Step = ${function:Invoke-VLiteS8D9Step}
$script:RealCampaign = ${function:Invoke-VLiteS8Campaign}
$temp = Join-Path ([IO.Path]::GetTempPath()) ('s8-runcomp-' + [guid]::NewGuid().ToString('N'))
$null = New-Item -ItemType Directory -Path $temp
$ledgerPath = Join-Path $temp 'ledger.jsonl'
# Batch 81 (run D's finding): W7, the run's own phase-1 receipt as phase 1 writes it (ConvertTo-VLiteS8ImageReceiptBytes,
# s8-image.ps1): canonical v3 for the binding's run, candidate, image digest and binary, at the inputs' image.receipt
# record (its path under the run folder, -InputRoot, and its SHA-256), which C0 reads and C2 publishes.
function New-ReceiptBytes([hashtable]$Changes = @{}, [switch]$Raw) {
    $receipt = [ordered]@{ baselineSha256 = ('3' * 64); binary_run_id = 'cb2'; binary_sha256 = ('f' * 64); buildArgs = @('VLITE_IMAGE_TESTS=0', 'VLITE_IMAGE_BINS=shipped'); buildRunId = 'cb1'
        builtAt = '2026-12-07T09:00:00.0000000+00:00'; candidateSha = $commit; digest = ('sha256:' + ('e' * 64)); dockerfile = 'Dockerfile'
        loginServer = "vhas8${runId}acr.azurecr.io"; phase1PlanSha256 = ('4' * 64); platform = 'linux/amd64'; registryBodySha256 = ('5' * 64)
        registryId = "$group/providers/Microsoft.ContainerRegistry/registries/vhas8${runId}acr"; registryOperationId = 'create-registry'
        registryTags = [ordered]@{ vliteMeasurement = $runId }; repository = 'vlite-s8'; runId = $runId; schema = 'vlite.s8-image-receipt/3'
        tag = $commit; target = 'api' }
    foreach ($key in $Changes.Keys) { $receipt[$key] = $Changes[$key] }
    # Raw: the canonical JSON of a receipt outside phase 1's restricted profile, which ConvertTo-VLiteS8ImageReceiptBytes refuses.
    if ($Raw) { return ,$utf8.GetBytes((ConvertTo-VLiteS8Canonical $receipt)) }
    return ,(ConvertTo-VLiteS8ImageReceiptBytes $receipt)
}
$w7Bytes = New-ReceiptBytes
$w7Path = Join-Path $temp 'receipt.json'
function New-W7Inputs([byte[]]$Bytes, [string]$Path = 'receipt.json') {
    $copy = [ordered]@{}
    foreach ($key in @($inputs.Keys)) { $copy[$key] = $inputs[$key] }
    $copy['image'] = [ordered]@{ receipt = [ordered]@{ path = $Path; sha256 = (Get-VLiteS8Sha256 $Bytes) } }
    return $copy
}
$inputs['image'] = [ordered]@{ receipt = [ordered]@{ path = 'receipt.json'; sha256 = (Get-VLiteS8Sha256 $w7Bytes) } }
function New-World {
    [IO.File]::WriteAllBytes($ledgerPath, $ledgerBytes)
    [IO.File]::WriteAllBytes($w7Path, $w7Bytes)
    $script:W = @{ log = [Collections.Generic.List[string]]::new(); stopAt = ''; apps = [Collections.Generic.List[object]]::new(); producersThrow = $false
        packetResult = 'CANDIDATE'; store = @{}; expected = (New-Binding); campaignThrow = $false; args = @{}; d9Attempts = 2; lives = 0; refusals = @()
        readThrow = $null; packetLedger = $null; fixedEtag = '"0x8DDF"'; fixedBytes = @{}; fixedThrow = $null }
    $script:W.store[(New-RefBytes $packetBytes).name] = $packetBytes
    $script:W.store[$ledgerRef.name] = $ledgerBytes
    $body = '{"properties":{"configuration":{"ingress":{"fqdn":"vha-s8-' + $runId + '-w0.kindwave-1a2b3c4d.westus2.azurecontainerapps.io"}}}}'
    $script:W.apps.Add(@{ status = 200; bytes = $utf8.GetBytes($body); evidence = @('app-read') })
}
function Log([string]$Text) { $script:W.log.Add($Text) }
function New-VLiteS8FoundationExpected($Plan, $Inputs, $Result) { Log 'expected'; return @{ binding = $script:W.expected } }
function New-VLiteS8EvidencePublisher($Target, [scriptblock]$Send, [scriptblock]$Sleep, [switch]$Log) {
    $label = 'evidence'
    if ($Log) { $label = 'log' }
    $script:W.args[$label] = $Send
    $world = $script:W
    $publisher = { param([string]$Name, [byte[]]$Bytes, [string]$MediaType) $world.log.Add("publish $label $Name $MediaType"); return '"0x8DD1"' }.GetNewClosure()
    $script:W.args["${label}Publisher"] = $publisher
    return $publisher
}
function New-VLiteS8EvidenceFixedPublisher($Target, $Steps, [scriptblock]$Send, [scriptblock]$Sleep) {
    # Batch 81: the fixed-name publisher logs each publish (W7's at C2; the stubbed request steps publish nothing) and
    # keeps its bytes, and answers the world's ETag.
    $world = $script:W
    $script:W.fixed = { param([string]$Name, [byte[]]$Bytes, [string]$MediaType) $world.log.Add("fixed $Name $MediaType $($Bytes.Length)"); if ($null -ne $world.fixedThrow) { throw $world.fixedThrow }; $world.fixedBytes[$Name] = [byte[]]$Bytes.Clone(); return $world.fixedEtag }.GetNewClosure()
    return $script:W.fixed
}
function New-VLiteS8CampaignSeams([scriptblock]$Transport, $LogChannel, $Plan, $Retention) {
    Log "seams $($LogChannel.WorkspaceCustomerId)"
    $script:W.args.channel = $LogChannel
    $script:W.args.retention = $Retention
    $world = $script:W
    $at = $script:now
    return [ordered]@{
        ArmGet = { param($Request) $world.log.Add("armget $($Request.kind) $($Request.role)"); $answer = $world.apps[0]; if ($world.apps.Count -gt 1) { $world.apps.RemoveAt(0) }; return $answer }.GetNewClosure()
        ReadReplicas = { 'replicas' }; Fault = { 'fault' }; ReadConsole = { 'console' }; Clock = { [DateTimeOffset]::new($at) }.GetNewClosure()
        Sleep = { param($Seconds) $world.log.Add("sleep $Seconds") }.GetNewClosure() }
}
function New-VLiteS8GitHubReplaySender($Capture) {
    Log "replay $($Capture.headSha)"
    $refusals = [Collections.Generic.List[string]]::new()
    foreach ($rule in $script:W.refusals) { $refusals.Add($rule) }
    $served = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    $null = $served.Add('one')
    return @{ Send = { 'replay' }; Served = $served; Refusals = $refusals; Total = 14 }
}
function Invoke-VLiteS8GitHubReplayProducers($Capture, $Replay, [byte[]]$Policy, [scriptblock]$Publish, [scriptblock]$PublishLog, [scriptblock]$Resolver) {
    $script:W.args.producers = @{ Publish = $Publish; PublishLog = $PublishLog; Resolver = $Resolver; Replay = $Replay }
    Log "producers $(Get-VLiteS8Sha256 $Policy)"
    if ($script:W.producersThrow) { throw 's8_s7_refused: a fixture refusal' }
    return [ordered]@{ prerequisites = $script:prerequisites; s7 = $script:s7 }
}
function Read-VLiteS8EvidenceObject($Target, $Ref, [scriptblock]$Send, [switch]$Log) {
    Log "read $($Ref.name)"
    if ($null -ne $script:W.readThrow) { throw $script:W.readThrow }
    if (-not $script:W.store.ContainsKey($Ref.name)) { throw 's8_evidence_refused: readback' }
    return ,([byte[]]$script:W.store[$Ref.name])
}
function ConvertFrom-VLiteS8C4Packet([byte[]]$Bytes, $Binding = $null) {
    $ledger = $script:ledgerRef
    if ($null -ne $script:W.packetLedger) { $ledger = $script:W.packetLedger }
    return @{ schema = 'vlite.s8-c4-foundation/1'; result = $script:W.packetResult; ledger = $ledger }
}
function New-VLiteS8RawReader([scriptblock]$Transport) { return { 'raw' } }
function New-VLiteS8FoundationSend([scriptblock]$ArmGet) { return { 'send' } }
function Read-VLiteS8Ledger([string]$Path, $Plan) { return @('record') }
function Get-VLiteS8LatestByResource($Records) { return ,@($Records) }
function New-VLiteS8C4SeedPreflightStage($Product, $Retention) { Log 'seed-stage'; return @{ kind = 'seed-preflight' } }
function New-VLiteS8C4Live($State, $Expected, $LedgerRecords, [byte[]]$LedgerBytes, $Foundation, $Stage) {
    $script:W.lives++
    $script:W.args.live = @{ State = $State; Expected = $Expected; Records = $LedgerRecords; LedgerBytes = $LedgerBytes; Foundation = $Foundation; Stage = $Stage }
    Log "live $($Stage.kind) $($LedgerBytes.Length)"
    # Batch 80: a packet with B's window, observed at the composition's clock, as D9's guard and the suffix's read it.
    $observed = $script:now.ToString('yyyy-MM-ddTHH:mm:ssZ', [Globalization.CultureInfo]::InvariantCulture)
    return @{ Bytes = [byte[]]$utf8.GetBytes('{"invocation_id":"' + $script:W.lives + '","observed_from":"' + $observed + '","observed_to":"' + $observed + '"}')
        Ref = @{ name = "live-$($script:W.lives)" } }
}
function Invoke-VLiteS8RequestStep {
    param($Plan, [Collections.Generic.List[object]]$Ledger, [string]$Step, $Values, $Binding, [scriptblock]$Publish, [scriptblock]$Transport, [scriptblock]$Persist, [scriptblock]$ReadOutput)
    $script:W.args.request = @{ Keys = (@($PSBoundParameters.Keys | ForEach-Object { [string]$_ }) -join ','); Publish = $Publish; Ledger = $Ledger; Binding = $Binding }
    Log "request $Step"
    return [ordered]@{ step = $Step; n = 0; job = 'job'; execution = 'execution'; status = 'Succeeded' }
}
function Read-VLiteS8StepOutput($Channel, $JobName, $ExecutionName, $Markers, $NotBeforeUtc, $Retention) {
    Log "output $JobName $ExecutionName $(@($Markers) -join ',') $($NotBeforeUtc.ToString('o'))"
    $script:W.args.output = @{ Channel = $Channel; Retention = $Retention }
    return @{ status = 'Found' }
}
function Invoke-VLiteS8D9Step {
    param($Plan, $Ledger, $Candidate, $Binding, $Retention, [scriptblock]$CollectLive, [scriptblock]$Publish, [scriptblock]$Transport,
        [scriptblock]$Persist, $Channel, [scriptblock]$ReadOutput, [scriptblock]$RequestStep, [Collections.IDictionary]$Result)
    $script:W.args.d9 = @{ Keys = (@($PSBoundParameters.Keys | ForEach-Object { [string]$_ }) -join ','); Candidate = $Candidate; Publish = $Publish; Channel = $Channel }
    Log 'd9'
    $attempts = [Collections.Generic.List[object]]::new()
    for ($attempt = 1; $attempt -le $script:W.d9Attempts; $attempt++) {
        $live = @(& $CollectLive)
        Assert ($live.Count -eq 1 -and $live[0] -is [byte[]]) "d9 attempt ${attempt}: CollectLive returns exactly one byte[]"
        $null = & $RequestStep -Plan $Plan -Ledger $Ledger -Step 'd9' -Values @{ attempt = $attempt } -Binding $Binding -Publish $Publish -Transport $Transport -Persist $Persist -ReadOutput $null
        $attempts.Add([ordered]@{ attempt = $attempt })
    }
    $Result['attempts'] = $attempts
    $Result['acceptance'] = [ordered]@{ fixture = 'accepted' }
    return $Result
}
function Invoke-VLiteS8Campaign {
    param($Context, $Seams, [Collections.IDictionary]$Result = [ordered]@{})
    $script:W.args.context = $Context
    $script:W.args.seams = $Seams
    # The campaign's first two calls, the real ones (s8-campaign.ps1): its input check over the composed Context and seams
    # (S2's cross-review F1), then its rows over the landed list. Either refusal passes through, as the campaign's would.
    $script:W.args.state = Assert-VLiteS8CampaignInputs $Context $Seams
    $script:W.args.rows = New-VLiteS8CampaignRows $Context['landed']
    $Result['campaign'] = [ordered]@{ fixture = 'campaign' }
    Log 'campaign'
    $null = & $Seams.StepGate 'd9'
    $d9 = & $Seams.D9Step
    Assert ($d9['acceptance'] -is [Collections.IDictionary]) 'the D9 step answers its acceptance'
    $null = & $Seams.RequestStep 'xfer' @{ fixture = 1 }
    $null = & $Seams.ReadOutput @{ job = 'job-x'; execution = 'exec-x'; markers = @('marker'); notBeforeUtc = $script:now }
    [IO.File]::AppendAllText($script:ledgerPath, "{`"fixture`":`"later`"}`n")
    $live = & $Seams.CollectLive @{ kind = 'suffix-live' }
    Assert ($live -is [Collections.IDictionary] -and $live['Ref'] -is [Collections.IDictionary] -and $live['Bytes'] -is [byte[]]) 'the suffix''s CollectLive answers a packet with its Bytes and Ref (batch 80: the suffix''s guard reads its window from the bytes)'
    if ($script:W.campaignThrow) { throw 's8_campaign_stopped: S8-03: a fixture stop' }
    return $Result
}
$gate = { param([string]$Step) $script:W.log.Add("gate $Step"); if ([string]::Equals($script:W.stopAt, $Step, [StringComparison]::Ordinal)) { throw "s8_rehearsal_refused: the window is spent at $Step" } }
$clock = { $script:now }
$sleep = { param($Seconds) $script:W.log.Add("sleep $Seconds") }
$transport = { param($Request) 'transport' }
$logSend = { 'log-send' }; $evidenceSend = { 'evidence-send' }; $evidenceLogSend = { 'evidence-log-send' }
$capture = [ordered]@{ headSha = $commit }
function Invoke-Composition([hashtable]$Changes = @{}, [Collections.IDictionary]$Record = [ordered]@{}) {
    $script:Record = $Record
    $parameters = @{ Inputs = $inputs; InputRoot = $temp; Phase2 = (New-Phase2); LedgerPath = $ledgerPath; Transport = $transport; LogSend = $logSend; EvidenceSend = $evidenceSend
        EvidenceLogSend = $evidenceLogSend; Capture = $capture; AcceptorPolicy = $w1b; ProducerPolicy = $w1a; Landed = [string[]]@('S5 slice E'); NotBeforeUtc = '2026-12-07T09:00:00Z'
        WindowStartUtc = $windowStart; ActiveSeconds = [long]28800; Gate = $gate; Clock = $clock; Sleep = $sleep; Record = $Record; Resolver = { 'resolver' } }
    foreach ($key in $Changes.Keys) { $parameters[$key] = $Changes[$key] }
    return (Invoke-VLiteS8RunComposition @parameters)
}
function Refused-At([hashtable]$Changes, [string]$Message, [string]$Label, [string]$Reached = 'C0') {
    New-World
    $got = Get-Refusal { Invoke-Composition $Changes }
    Same $got $Message "$Label refuses"
    Same ($script:Record.composition.reached -join ',') $Reached "${Label}: reached"
    Same $script:Record.composition.stop $got "${Label}: the record keeps the refusal"
    Assert ($script:Record.composition.reached.Count -gt 1 -or -not (@($script:W.log) -join '|').Contains('gate ')) "${Label}: no gate and no send"
}
function Refused([hashtable]$Changes, [string]$Rule, [string]$Label, [string]$Reached = 'C0') {
    Refused-At $Changes "s8_run_composition_refused: $Rule" $Label $Reached
}
try {
# --- 2. The happy path: C0 to C6, in order, and what each hands the campaign -------------------------------------
New-World
$script:Returned = $null
Same (Get-Refusal { $script:Returned = Invoke-Composition }) '' 'the composed Context passes the campaign''s real input check (Assert-VLiteS8CampaignInputs) and its rows'
$returned = $script:Returned
$sha = @{ w1b = (Get-VLiteS8Sha256 $w1b); target = (Get-VLiteS8Sha256 $targetBytes); binding = (Get-VLiteS8Sha256 (Get-VLiteS8C4CanonicalBytes (New-Binding))) }
$expectedLog = @('expected', 'seams 11111111-2222-3333-4444-555555555555', 'gate producers', "replay $commit", "producers $($sha.w1b)",
    "publish evidence objects/$($sha.w1b) application/json", "publish evidence objects/$($sha.target) application/json", "publish evidence objects/$($sha.binding) application/json",
    "fixed receipts/v1/image.json application/json $($w7Bytes.Length)",
    "read $((New-RefBytes $packetBytes).name)", "read $($ledgerRef.name)", 'gate successor', 'armget app w0', 'gate campaign', 'campaign', 'gate d9', 'd9',
    'seed-stage', "live seed-preflight $($ledgerBytes.Length)", 'gate d9-attempt', 'request d9', 'seed-stage', "live seed-preflight $($ledgerBytes.Length)", 'gate d9-attempt', 'request d9',
    'request xfer', "output job-x exec-x marker $($now.ToString('o'))", "live suffix-live $($ledgerBytes.Length + 20)")
Same (@($script:W.log) -join '|') ($expectedLog -join '|') 'C0 to C6 in order: the gates, the retained objects, the readbacks, the successor, the campaign and its seams'
Same ($script:Record.composition.reached -join ',') 'C0,C1,C2,C3,C4,C5,C6' 'every step reached'
Assert ([object]::ReferenceEquals($returned, $script:Record) -and $script:Record.campaign.fixture -ceq 'campaign') 'the campaign''s Result is the record, and the composition returns it'
Assert ($null -eq $script:Record.composition.stop) 'no stop'
# Batch 81 (run D's finding: G's runtime() refused "image receipt (W7) is not retained"): W7, the run's own phase-1
# receipt, is published at W1b's image-receipt locator through the fixed-name publisher at C2, before any D9 request,
# with the exact bytes the inputs pin, and the record names it, its raw SHA-256 and its ETag.
$logLines = [string[]]$script:W.log.ToArray()
$w7At = [Array]::IndexOf($logLines, "fixed receipts/v1/image.json application/json $($w7Bytes.Length)")
Assert ($w7At -ge 0 -and $w7At -lt [Array]::IndexOf($logLines, 'request d9')) 'batch 81: W7 is published before any D9 request'
Same (@($logLines | Where-Object { $_.StartsWith('fixed ', [StringComparison]::Ordinal) }).Count) 1 'batch 81: W7 is published once'
Same (Get-VLiteS8Sha256 ([byte[]]$script:W.fixedBytes['receipts/v1/image.json'])) (Get-VLiteS8Sha256 $w7Bytes) 'batch 81: W7 is the run''s receipt.json, its exact bytes'
Assert ($script:Record.composition.imageReceipt -is [Collections.IDictionary]) 'batch 81: the record names W7'
Same (Canonical $script:Record.composition.imageReceipt) (Canonical ([ordered]@{ name = 'receipts/v1/image.json'; rawSha256 = (Get-VLiteS8Sha256 $w7Bytes); etag = '"0x8DDF"' })) 'batch 81: the record names W7''s locator, its raw SHA-256 and its ETag'
$context = $script:W.args.context
Same (@($context.Keys) -join ',') 'plan,ledger,identity,notBeforeUtc,bindingRef,phase2,successor,landed' 'the Context''s fields'
Same (Canonical $context.identity) '{"installationId":"a1b2c3d4e5f60718","lineage":"0123456789abcdef","scopeId":"scope-1"}' 'the identity: the inputs'' installation and scope, the binding''s lineage'
Same "$($context.notBeforeUtc) $(@($context.landed) -join ',')" '2026-12-07T09:00:00Z S5 slice E' 'notBeforeUtc and landed are the caller''s'
Same (Canonical $context.bindingRef) (Canonical $script:Record.composition.retained.binding) 'bindingRef is the retained binding'
Same "$($context.bindingRef.name) $($context.bindingRef.media_type)" "objects/$($sha.binding) application/json" 'the binding is retained as its canonical bytes'
Same (Canonical $context.successor) "{`"audience`":`"api://vlite-s8-writer`",`"fqdn`":`"vha-s8-$runId-w0.kindwave-1a2b3c4d.westus2.azurecontainerapps.io`"}" 'the successor: w0''s FQDN and backend-trust''s audience'
# The campaign's own input check passed over this Context and these seams (S2's cross-review F1), and what it derived.
$checked = $script:W.args.state
Same "$($checked.lineage) $($checked.appResourceId) $($checked.key)" "$lineage $((Get-VLiteS8RunIds $runId).apps['w0']) vlite-s8-$runId-bootstrap" 'the real check: the binding''s lineage, w0''s app and the bootstrap''s key'
Same $checked.notBeforeUtc '2026-12-07T09:00:00Z' 'the real check takes the caller''s notBeforeUtc'
Same (Canonical $checked.seedWindow) '{"endUtc":"2026-12-07T09:32:00+00:00","startUtc":"2026-12-07T09:30:00+00:00"}' 'the real check''s seed window is phase 2''s seed step'
Same "$(Get-VLiteS8Sha256 $receiptBytes) $($checked.routeReceiptDigest)" "$seedDigest 14bc126614a4a5fd948cebb42a5b6d7eb45da00fc73406f5e4ba04fa242d4926" 'the real check binds the route receipt to phase 2''s seed receipt, its exact bytes (Python''s hashlib)'
Same "$($checked.report.target.lineage) $($checked.report.acknowledgement.report_id)" "$lineage $reportId" 'the real check read transfer-report''s line under the binding''s lineage'
$scenarioTable = Get-VLiteS8Scenarios
Same (@($script:W.args.rows).Count) $scenarioTable.Count 'the campaign''s rows over the composed landed list, one per scenario'
$seams = $script:W.args.seams
Same (@($seams.Keys) -join ',') 'ArmGet,ReadReplicas,Fault,ReadConsole,Clock,Sleep,RequestStep,ReadOutput,CollectLive,D9Step,StepGate,Retention' 'the eleven seams and Retention'
Assert ([object]::ReferenceEquals($seams.StepGate, $gate) -and [object]::ReferenceEquals($seams.Retention, $script:W.args.retention)) 'StepGate is Run''s gate and Retention the seams'' retention'
Same $script:W.args.request.Keys 'Plan,Ledger,Step,Values,Binding,Publish,Transport,Persist' 'RequestStep passes the request step its arguments, and no reader'
Assert ([object]::ReferenceEquals($script:W.args.request.Publish, $script:W.fixed) -and [object]::ReferenceEquals($script:W.args.request.Ledger, $context.ledger)) 'the request step publishes through the fixed-name publisher, onto phase 2''s ledger'
Assert ([object]::ReferenceEquals($script:W.args.output.Channel, $script:W.args.channel) -and [object]::ReferenceEquals($script:W.args.output.Retention, $script:W.args.retention)) 'ReadOutput reads through the run''s channel and retains through its retention'
Same $script:W.args.d9.Keys 'Plan,Ledger,Candidate,Binding,Retention,CollectLive,Publish,Transport,Persist,Channel,RequestStep,Result' 'the D9 step''s arguments, with no reader'
Assert ([object]::ReferenceEquals($script:W.args.d9.Publish, $script:W.fixed) -and [object]::ReferenceEquals($script:W.args.d9.Channel, $script:W.args.channel)) 'D9 publishes through the fixed-name publisher and reads through the channel'
Same (@($script:Record.composition.d9.attempts).Count) 2 'the D9 step''s result is the record''s, attempts included'
$live = $script:W.args.live
Same "$($live.Stage.kind) $($live.LedgerBytes.Length) $(@($live.Records) -join ',')" "suffix-live $($ledgerBytes.Length + 20) record" 'the suffix''s collection reads the ledger file as it is then'
Same (Get-VLiteS8Sha256 ([byte[]]$live.Foundation.Bytes)) (Get-VLiteS8Sha256 $packetBytes) 'the live packet''s foundation is the packet read back'
Same (Get-VLiteS8Sha256 ([byte[]]$live.Foundation.Artifacts[$ledgerRef.raw_sha256])) $ledgerRef.raw_sha256 'and its ledger, by its SHA-256'
Same (Canonical $live.Expected.binding) (Canonical (New-Binding)) 'the collector''s expectation is phase 2''s'
# Batch 80 (ruling 1): without Run's refs cache the retention has its own, and the live collector shares it.
Assert ($script:W.args.retention.Cache -is [Collections.Generic.Dictionary[string, object]] -and [object]::ReferenceEquals($live.State.Cache, $script:W.args.retention.Cache)) 'batch 80: the live collector shares the retention''s refs cache'
Assert ([object]::ReferenceEquals($script:W.args.producers.Publish, $script:W.args.retention.Publish)) 'the producers retain through the run''s evidence publisher'
Assert ([object]::ReferenceEquals($script:W.args.producers.PublishLog, $script:W.args.logPublisher)) 'the producers'' raw logs go through the -Log publisher (the review''s Low 2)'
Assert (-not [object]::ReferenceEquals($script:W.args.producers.PublishLog, $script:W.args.producers.Publish)) 'and never through the JSON publisher'
Assert ([object]::ReferenceEquals($script:W.args.evidence, $evidenceSend) -and [object]::ReferenceEquals($script:W.args.log, $evidenceLogSend)) 'the -Log publisher is built on the third sender'
Same (Canonical $script:Record.composition.replay) '{"exchanges":14,"refusals":[],"served":1}' 'the replay''s record'

# --- 3. C3: the candidate, as the real assembler builds it ---------------------------------------------------------
$d9Candidate = $script:W.args.d9.Candidate
$parsed = $d9Candidate.candidate
Same "$($parsed.valid_from_unix_ms) $($parsed.expires_unix_ms)" "$($nowMs - 300000) $($startMs + 28800000 + 1800000 + 300000)" 'Q7: valid from now - 300 s, expiring at the window''s end + replicaTimeout + 300 s'
$approvalLiteral = [regex]::Match([IO.File]::ReadAllText((Join-Path $root 'src\server\tenant_provisioning\d9_readers\wp_b1_tests.rs')), 'const APPROVAL: &\[u8\] = br#"(.*)"#;').Groups[1].Value
Same $approvalLiteral '{"schema":"vlite.seed-no-readers-approval/1","mode":"absent"}' 'the product''s APPROVAL constant (wp_b1_tests.rs)'
Same (Canonical $parsed.wp_b1) (Canonical ([ordered]@{ artifact = $seedAuthorization; semantic_digest = [ordered]@{ protocol = 'vlite.wp-b1-approval/1'; value = (Get-VLiteS8Sha256 $ascii.GetBytes($approvalLiteral)) } })) 'WP-B1: the seed authorization with the approval''s digest over its exact bytes'
Same (Canonical $parsed.c4) (Canonical ([ordered]@{ binding_digest = (Get-VLiteS8C4Tagged 'vlite.s8-c4-binding/1' (Get-VLiteS8C4CanonicalBytes (New-Binding))); foundation = (New-RefBytes $packetBytes)
    foundation_digest = (Get-VLiteS8C4Tagged 'vlite.s8-c4-foundation/1' $packetBytes); producer_policy_approval = (New-RefBytes $w1a) })) 'C4: the packet read back, its digests and W1a''s approval'
Same (Canonical $parsed.archive_target) (Canonical $script:Record.composition.retained.archiveTarget) 'the archive target is the retained one'
Same $parsed.archive_target.raw_sha256 $sha.target 'the archive target is drv''s projection'
Same (Canonical $parsed.acceptor_policy) (Canonical $script:Record.composition.retained.acceptorPolicy) 'the acceptor policy is the retained W1b'
Same (Canonical $parsed.capacity) (Canonical (New-Phase2).writerImageCapacity) 'the capacity references are phase 2''s'
Same (Canonical $parsed.s7) (Canonical $s7) 'S7 is the producers'''
Same (Canonical $script:Record.composition.candidate.digest) (Canonical $d9Candidate.digest) 'the record keeps the candidate''s digest'

# --- 4. C0's refusals: nothing gated, nothing sent -----------------------------------------------------------------
foreach ($name in @('Transport', 'LogSend', 'EvidenceSend', 'EvidenceLogSend', 'Gate', 'Clock', 'Sleep')) { Refused @{ $name = $null } 'seams' "no $name" }
Refused @{ AcceptorPolicy = [byte[]]@() } 'policy' 'an empty W1b'
Refused @{ ProducerPolicy = $null } 'policy' 'no W1a'
# S2's cross-review F2: -Landed and -NotBeforeUtc by the campaign's own checks at C0, their refusals the campaign's.
Refused-At @{ Landed = $null } 's8_campaign_refused: landed' 'no landed list'
Refused-At @{ Landed = [string[]]@('S5 slice F') } 's8_campaign_refused: landed' 'an unknown landed name'
Refused-At @{ Landed = [string[]]@('K2' + [char]0x00AD + 'b') } 's8_campaign_refused: landed' 'a landed name with U+00AD'
Refused-At @{ Landed = [string[]]@('K2b' + [char]0x200B) } 's8_campaign_refused: landed' 'a landed name with U+200B'
Refused-At @{ NotBeforeUtc = $null } 's8_campaign_refused: time' 'no notBeforeUtc'
Refused-At @{ NotBeforeUtc = '2026-12-07T09:00:00' } 's8_campaign_refused: time' 'a notBeforeUtc without an offset'
Refused-At @{ NotBeforeUtc = [DateTime]::new(2026, 12, 7, 9, 0, 0, [DateTimeKind]::Local) } 's8_campaign_refused: time' 'a local notBeforeUtc'
New-World
Same (Get-Refusal { Invoke-Composition @{ Landed = [string[]]@(); NotBeforeUtc = [DateTime]::new(2026, 12, 7, 9, 0, 0, [DateTimeKind]::Utc) } }) '' 'an empty landed list and R8''s UTC DateTime are admitted'
Assert ($script:W.args.context.landed -is [string[]] -and $script:W.args.context.landed.Length -eq 0) 'an empty landed list reaches the campaign as one, never null'
Same "$($script:W.args.context.notBeforeUtc.Kind) $($script:W.args.state.notBeforeUtc.Ticks)" "Utc $([DateTime]::new(2026, 12, 7, 9, 0, 0, [DateTimeKind]::Utc).Ticks)" 'R8''s UTC DateTime reaches the campaign as it is'
Refused @{ Phase2 = (New-Phase2 @{ plan = $null }) } 'phase2' 'no plan'
Refused @{ Phase2 = (New-Phase2 @{ ledger = @() }) } 'phase2' 'a ledger that is not phase 2''s list'
Refused @{ Phase2 = (New-Phase2 @{ checkpoint = $null }) } 'phase2' 'no checkpoint'
$notCandidate = New-Phase2; $notCandidate.foundation.result = 'BLOCKED'
Refused @{ Phase2 = $notCandidate } 'phase2' 'a BLOCKED foundation'
$soft = New-Phase2; $soft.foundation.result = 'CANDIDATE' + [char]0x00AD
Refused @{ Phase2 = $soft } 'phase2' 'a foundation CANDIDATE with U+00AD'
New-World; $script:W.expected = New-Binding; $script:W.expected.run_id = 'ffffffffffff'
$message = Get-Refusal { Invoke-Composition }
Same $message 's8_run_composition_refused: binding' 'a binding phase 2''s expectation would not rebuild'
$inputsOther = [ordered]@{ candidateSha = $commit; identity = [ordered]@{ installationId = 'a1b2c3d4e5f60718'; scopeId = 'scope-1' + [char]0x200B }; limits = $inputs.limits }
Refused @{ Inputs = $inputsOther } 'identity' 'an inputs scope with U+200B'
Refused @{ Capture = [ordered]@{ headSha = 'c' * 40 } } 'capture' 'a capture of another commit'
Refused @{ Capture = [ordered]@{ headSha = $commit + [char]0x00AD } } 'capture' 'a capture whose commit carries U+00AD'
# Batch 74 B2 (the review of 20c4020c, Medium): the active window is Run's floor, -ActiveSeconds, an integer from 1 to
# 28800 s. Anything else refuses here and is never rounded: [long]1800.5 would round half to even.
Refused @{ ActiveSeconds = [long]28801 } 'window' 'an active window over 28800 s'
Refused @{ ActiveSeconds = [long]0 } 'window' 'an active window of 0 s'
Refused @{ ActiveSeconds = $null } 'window' 'no active window'
Refused @{ ActiveSeconds = '600' } 'window' 'an active window as text'
Refused @{ ActiveSeconds = [double]1800.5 } 'window' 'an active window that is not a whole-second floor, never rounded here'
Refused @{ ActiveSeconds = [decimal]28800 } 'window' 'an active window as a decimal, even a whole one: only Run''s integer floor'
# C0 takes the floor Run passes, never the inputs' own limits.activeSeconds (here a [double], as JSON's 1801.5 is).
New-World
$rawInputs = [ordered]@{ candidateSha = $commit; identity = $inputs.identity; limits = [ordered]@{ activeSeconds = [double]1801.5 }; image = $inputs.image }
Same (Get-Refusal { Invoke-Composition @{ Inputs = $rawInputs; ActiveSeconds = [long]1801 } }) '' 'C0 takes Run''s floor, 1801, and not the inputs'' [double] 1801.5'
Same $script:Record.composition.candidate.expiresUnixMs ($startMs + 1801000 + 1800000 + 300000) 'the candidate expires at the window''s start + Run''s floor + replicaTimeout + 300 s'
$longJob = New-Phase2; $longJob.plan.bodies.drv.properties.configuration.replicaTimeout = 6901
Refused @{ Phase2 = $longJob } 'window' 'a replicaTimeout over 6900 s'
Refused @{ WindowStartUtc = [DateTime]::new(2026, 12, 7, 10, 0, 0, [DateTimeKind]::Local) } 'window' 'a local window start'
Refused @{ LedgerPath = (Join-Path $temp 'absent.jsonl') } 'ledger' 'a ledger that does not exist'
New-World; Same (Get-Refusal { Invoke-Composition @{ Record = $null } }) 's8_run_composition_refused: record' 'no record refuses before anything'
# Batch 81 (run D's finding): W7 at C0, the run's own phase-1 receipt exactly as the inputs pin it (image.receipt, under
# -InputRoot), canonical v3 as phase 1 wrote it, and the receipt Image wrote for this run: its schema, run, candidate,
# image digest, binary and platform, each compared ordinally with the binding's. Anything else refuses at C0, before any
# gate or publish.
function W7-Refused([string]$Rule, [string]$Label, [byte[]]$File = $null, [hashtable]$Changes = @{}) {
    New-World
    if ($null -ne $File) { [IO.File]::WriteAllBytes($w7Path, $File) }
    $got = Get-Refusal { Invoke-Composition $Changes }
    Same $got "s8_run_composition_refused: $Rule" "batch 81: $Label refuses"
    Same ($script:Record.composition.reached -join ',') 'C0' "batch 81, ${Label}: at C0"
    $log = @($script:W.log) -join '|'
    Assert (-not $log.Contains('gate ') -and -not $log.Contains('publish ') -and -not $log.Contains('fixed ')) "batch 81, ${Label}: before any gate or publish"
    Assert ($null -eq $script:Record.composition.imageReceipt) "batch 81, ${Label}: no W7 recorded"
}
W7-Refused 'image receipt' 'no run folder' -Changes @{ InputRoot = '' }
W7-Refused 'image receipt' 'another run folder' -Changes @{ InputRoot = (Join-Path $temp 'absent') }
$noImage = [ordered]@{}
foreach ($key in @($inputs.Keys)) { if (-not [string]::Equals([string]$key, 'image', [StringComparison]::Ordinal)) { $noImage[$key] = $inputs[$key] } }
W7-Refused 'image receipt' 'inputs without image.receipt' -Changes @{ Inputs = $noImage }
W7-Refused 'image receipt' 'a receipt file that is absent' -Changes @{ Inputs = (New-W7Inputs $w7Bytes 'absent.json') }
W7-Refused 'image receipt' 'a receipt.json that is not the one the inputs pin' -File (New-ReceiptBytes @{ builtAt = '2026-12-07T09:00:01.0000000+00:00' })
$w7Text = $ascii.GetString($w7Bytes)
foreach ($case in @(@('a trailing LF', [byte[]]($w7Bytes + [byte]10)), @('a BOM', [byte[]](@([byte]0xEF, [byte]0xBB, [byte]0xBF) + $w7Bytes)),
        @('whitespace', $utf8.GetBytes($w7Text.Replace('","', '", "'))),
        @('another key order', $utf8.GetBytes('{"binary_run_id":"cb2",' + $w7Text.Substring(1).Replace('"binary_run_id":"cb2",', ''))),
        @('a soft hyphen', $utf8.GetBytes($w7Text.Replace('"target":"api"', '"target":"a' + [char]0x00AD + 'pi"'))),
        @('a value past the profile''s 4096 characters', (New-ReceiptBytes @{ dockerfile = ('D' * 4097) } -Raw)),
        @('no JSON', $utf8.GetBytes('{"runId":')))) {
    W7-Refused 'image receipt: not canonical' "a receipt with $($case[0])" -File $case[1] -Changes @{ Inputs = (New-W7Inputs $case[1]) }
}
# Canonical receipts that are not this binding's, each refused at the first member that differs, compared ordinally under
# its exact name: the shared reader's maps match names without case, and a function's return unrolls a one-element array.
$runIdAlias = $utf8.GetBytes('{"RunId":"' + $runId + '",' + $w7Text.Substring(1).Replace(',"runId":"' + $runId + '"', ''))
foreach ($case in @(
        @('schema', 'a v2 receipt', (New-ReceiptBytes @{ schema = 'vlite.s8-image-receipt/2' })),
        @('runId', 'another run''s receipt', (New-ReceiptBytes @{ runId = 'ffffffffffff' })),
        @('runId', 'a receipt whose runId is a one-element array', (New-ReceiptBytes @{ runId = @($runId) })),
        @('runId', 'a receipt naming its run RunId', $runIdAlias),
        @('candidateSha', 'another candidate''s receipt', (New-ReceiptBytes @{ candidateSha = ('c' * 40) })),
        @('digest', 'another image''s receipt', (New-ReceiptBytes @{ digest = ('sha256:' + ('d' * 64)) })),
        @('digest', 'a receipt whose digest is in upper case', (New-ReceiptBytes @{ digest = ('sha256:' + ('E' * 64)) })),
        @('binary_sha256', 'another binary''s receipt', (New-ReceiptBytes @{ binary_sha256 = ('e' * 64) })),
        @('binary_sha256', 'a receipt whose binary is in upper case', (New-ReceiptBytes @{ binary_sha256 = ('F' * 64) })),
        @('platform', 'an arm64 receipt', (New-ReceiptBytes @{ platform = 'linux/arm64' })))) {
    W7-Refused "image receipt: $($case[0])" $case[1] -File $case[2] -Changes @{ Inputs = (New-W7Inputs $case[2]) }
}
# The run's own receipt, refused for a binding it is not: another binary, as phase 2's records would name it.
$otherBinary = New-Phase2; $otherBinary.foundation.binding.binary_sha256 = ('a' * 64)
New-World; $script:W.expected = $otherBinary.foundation.binding
Same (Get-Refusal { Invoke-Composition @{ Phase2 = $otherBinary } }) 's8_run_composition_refused: image receipt: binary_sha256' 'batch 81: the run''s receipt refuses for a binding of another binary'
Assert (-not (@($script:W.log) -join '|').Contains('fixed ')) 'batch 81: and nothing is published'
# At C2: the fixed-name publisher's own refusal passes through (another receipt at the name: conflict), and an answer that
# is no ETag refuses; either way nothing is recorded, and nothing after C2 runs.
New-World; $script:W.fixedThrow = 's8_evidence_refused: conflict'
Same (Get-Refusal { Invoke-Composition }) 's8_evidence_refused: conflict' 'batch 81: the store''s refusal of the W7 publish passes through'
Same ($script:Record.composition.reached -join ',') 'C0,C1,C2' 'batch 81: the W7 publish is C2''s'
Assert ($null -eq $script:Record.composition.imageReceipt -and -not (@($script:W.log) -join '|').Contains('read ')) 'batch 81: a refused W7 publish records nothing, and nothing after it runs'
New-World; $script:W.fixedEtag = 'no etag'
Same (Get-Refusal { Invoke-Composition }) 's8_run_composition_refused: image receipt etag' 'batch 81: a W7 publish answered with no ETag refuses'
Assert ($null -eq $script:Record.composition.imageReceipt -and -not (@($script:W.log) -join '|').Contains('read ')) 'batch 81: an unanswered W7 publish records nothing, and nothing after it runs'
# Run D's own receipt.json, the bytes the product's runtime test reads (tests/fixtures/ha), which C0 takes for run D's
# binding exactly as they are, and refuses for another binary.
$runDBytes = [IO.File]::ReadAllBytes((Join-Path $root 'tests\fixtures\ha\s8-image-receipt-run-433ebc239389.json'))
Same "$($runDBytes.Length) $(Get-VLiteS8Sha256 $runDBytes)" '1231 c72979ce75011354fe1353c4be37beb8472f949a61a5aadff2661c68e9b4bd11' 'batch 81: run D''s receipt.json, as its inputs pinned it'
$runDRoot = Join-Path $temp 'run-d'
$null = New-Item -ItemType Directory -Path $runDRoot
[IO.File]::WriteAllBytes((Join-Path $runDRoot 'receipt.json'), $runDBytes)
$runDInputs = [ordered]@{ image = [ordered]@{ receipt = [ordered]@{ path = 'receipt.json'; sha256 = (Get-VLiteS8Sha256 $runDBytes) } } }
$runDBinding = [ordered]@{ run_id = '433ebc239389'; candidate_commit = '8e53bb9ea1e79a9e269dac51218b6b7718bba88b'
    image_digest = 'sha256:1e37a5ddea2ec20cd03f98d3d8bfdb8b2a89c29b5aae0979194be912885f70b0'; binary_sha256 = '28b69fc52f17cea1f8fd2e3b582d42a299207749c4e1184fe8db1e5f0086e918' }
Same (Get-VLiteS8Sha256 (Read-VLiteS8RunCompositionImageReceipt $runDRoot $runDInputs $runDBinding)) (Get-VLiteS8Sha256 $runDBytes) 'batch 81: C0 takes run D''s receipt.json for run D''s binding, its exact bytes'
$runDBinding.binary_sha256 = '28b69fc52f17cea1f8fd2e3b582d42a299207749c4e1184fe8db1e5f0086e919'
Same (Get-Refusal { Read-VLiteS8RunCompositionImageReceipt $runDRoot $runDInputs $runDBinding }) 's8_run_composition_refused: image receipt: binary_sha256' 'batch 81: and refuses it for another binary'
# W7's locator is the committed W1b's locators.image_receipt, where G's runtime() reads it, and one of the fixed-name
# publisher's closed names; its schema is the product's IMAGE_RECEIPT_SCHEMA (d9_readers/runtime.rs).
$committedW1b = ConvertFrom-VLiteS8Json ([IO.File]::ReadAllText((Join-Path $root 'src\server\tenant_provisioning\d9_readers\s8-acceptor-policy.json')))
Same $script:VLiteS8RunCompositionImageReceiptName ([string]$committedW1b['locators']['image_receipt']) 'batch 81: W7''s locator is the committed W1b''s image_receipt'
Assert ([Array]::IndexOf([string[]]$script:VLiteS8EvidenceFixedNames, [string]$script:VLiteS8RunCompositionImageReceiptName) -ge 0) 'batch 81: W7''s locator is one of the fixed-name publisher''s names'
$schemaLiteral = [regex]::Match([IO.File]::ReadAllText((Join-Path $root 'src\server\tenant_provisioning\d9_readers\runtime.rs')), 'const IMAGE_RECEIPT_SCHEMA: &str = "([^"]+)";').Groups[1].Value
Same $script:VLiteS8RunCompositionImageReceiptSchema $schemaLiteral 'batch 81: W7''s schema is the product''s IMAGE_RECEIPT_SCHEMA'

# --- 5. C1 to C4's refusals and stops: each keeps what was reached --------------------------------------------------
foreach ($at in @(@('producers', 'C0'), @('successor', 'C0,C1,C2,C3'), @('campaign', 'C0,C1,C2,C3,C4,C5'), @('d9-attempt', 'C0,C1,C2,C3,C4,C5,C6'))) {
    New-World; $script:W.stopAt = $at[0]
    $message = Get-Refusal { Invoke-Composition }
    Same $message "s8_rehearsal_refused: the window is spent at $($at[0])" "a spent window at $($at[0]) stops there, as the gate's own"
    Same ($script:Record.composition.reached -join ',') $at[1] "a spent window at $($at[0]): reached"
    Same $script:Record.composition.stop $message "a spent window at $($at[0]): the record keeps it"
}
Assert (-not (@($script:W.log) -join '|').Contains('request d9')) 'a spent window before the first D9 attempt starts no request step'
New-World; $script:W.producersThrow = $true; $script:W.refusals = @('unlisted request')
Same (Get-Refusal { Invoke-Composition }) 's8_s7_refused: a fixture refusal' 'a producer''s refusal passes through'
Same (Canonical $script:Record.composition.replay) '{"exchanges":14,"refusals":["unlisted request"],"served":1}' 'the replay''s record is kept when the producers refuse'
$w0Target = New-Phase2; $w0Target.foundation.binding = New-Binding ($utf8.GetBytes((Get-VLiteS8TargetValue $targetDocument '00000000-0000-0000-0000-000000000015')))
New-World; $script:W.expected = $w0Target.foundation.binding
Same (Get-Refusal { Invoke-Composition @{ Phase2 = $w0Target } }) 's8_run_composition_refused: archive target' 'Q6: a binding that names w0''s projection'
Assert ($null -eq $script:Record.composition.retained -and -not (@($script:W.log) -join '|').Contains('publish ')) 'Q6, w0''s projection: refused before anything is retained or published (the review''s Low 1)'
$lfTarget = New-Phase2; $lfTarget.foundation.binding = New-Binding ([byte[]]($targetBytes + [byte]10))
New-World; $script:W.expected = $lfTarget.foundation.binding
Same (Get-Refusal { Invoke-Composition @{ Phase2 = $lfTarget } }) 's8_run_composition_refused: archive target' 'Q6: a binding that names the bytes with a trailing LF'
Assert ($null -eq $script:Record.composition.retained -and -not (@($script:W.log) -join '|').Contains('publish ')) 'Q6, a trailing LF: refused before anything is retained or published'
Same ($script:Record.composition.reached -join ',') 'C0,C1,C2' 'the archive target refuses at C2'
$badDigest = New-Phase2; $badDigest.foundation.digest = Get-VLiteS8C4Tagged 'vlite.s8-c4-foundation/1' $ledgerBytes
New-World
Same (Get-Refusal { Invoke-Composition @{ Phase2 = $badDigest } }) 's8_run_composition_refused: foundation readback: the packet''s digest is not phase 2''s' 'Q12: a packet whose digest is not phase 2''s'
New-World; $script:W.packetResult = 'BLOCKED'
Same (Get-Refusal { Invoke-Composition }) 's8_run_composition_refused: foundation readback: the packet is not a CANDIDATE foundation' 'Q12: a packet read back that is not CANDIDATE'
New-World; $script:W.store.Remove($ledgerRef.name)
Same (Get-Refusal { Invoke-Composition }) 's8_run_composition_refused: foundation readback: s8_evidence_refused: readback' 'Q12: a ledger that cannot be read back keeps the store''s refusal'
Same ($script:Record.composition.reached -join ',') 'C0,C1,C2,C3' 'the readback refuses at C3'
# S2's cross-review F3: the store's own refusal is kept, never relabeled, and the composition's own pass as they are.
New-World; $script:W.readThrow = 's8_evidence_refused: target'
Same (Get-Refusal { Invoke-Composition }) 's8_run_composition_refused: foundation readback: s8_evidence_refused: target' 'Q12: the store''s own refusal is kept'
New-World; $script:W.packetLedger = [ordered]@{ name = 'objects/x' }
Same (Get-Refusal { Invoke-Composition }) 's8_run_composition_refused: foundation readback: the packet''s ledger reference' 'Q12: a packet whose ledger reference is malformed'
$noPacket = New-Phase2; $noPacket.foundation.packet = $null
New-World
Same (Get-Refusal { Invoke-Composition @{ Phase2 = $noPacket } }) 's8_run_composition_refused: foundation readback: phase 2''s packet reference' 'Q12: phase 2 without its packet''s reference'
# The store's real reader over a sender whose refusal carries a token: the store drops that refusal unread
# (Invoke-VLiteS8EvidenceRequest), so the composition keeps the store's own and never the token.
$tokenText = 'eyJ0eXAiOiJKV1QifQ.s8-fixture-token'
$tokenCalls = @{ n = 0 }
$tokenSend = { param([string]$Method, [string]$Url, [byte[]]$Body, $Headers) $tokenCalls.n++; throw "s8_evidence_refused: token $tokenText" }.GetNewClosure()
$stubRead = ${function:Read-VLiteS8EvidenceObject}
try {
    ${function:Read-VLiteS8EvidenceObject} = $realReadEvidence
    New-World
    $message = Get-Refusal { Invoke-Composition @{ EvidenceSend = $tokenSend } }
} finally { ${function:Read-VLiteS8EvidenceObject} = $stubRead }
Same $message 's8_run_composition_refused: foundation readback: s8_evidence_refused: readback' 'the real reader: its sender''s refusal is dropped, its own kept'
Assert ($tokenCalls.n -ge 1) 'the real reader sent through the evidence sender'
Assert (-not $message.Contains('eyJ') -and -not ([string]$script:Record.composition.stop).Contains('eyJ')) 'no token reaches the composition''s refusal or its record'

# --- 6. C3's window (Q7), at its bounds ------------------------------------------------------------------------------
function Invoke-Window([DateTime]$Start, [long]$Active, [long]$Timeout) {
    New-World
    $phase2 = New-Phase2; $phase2.plan.bodies.drv.properties.configuration.replicaTimeout = $Timeout
    return (Get-Refusal { Invoke-Composition @{ Phase2 = $phase2; ActiveSeconds = $Active; WindowStartUtc = $Start } })
}
Same (Invoke-Window $now 28800 6900) '' 'a span of exactly 28800 + 6900 + 600 s is admitted'
Same "$($script:W.args.d9.Candidate.candidate.expires_unix_ms - $script:W.args.d9.Candidate.candidate.valid_from_unix_ms)" '36300000' 'its span is 36300 s'
Same (Invoke-Window $now.AddSeconds(1) 28800 6900) 's8_run_composition_refused: validity window' 'a span 1 s longer refuses'
Same (Invoke-Window $now.AddSeconds(-30000) 28800 900) 's8_run_composition_refused: validity window' 'a window whose expiry is now refuses (G: now < expires)'
Same (Invoke-Window $now.AddSeconds(-29999) 28800 900) '' 'a window whose expiry is 1 s after now is admitted'

# --- 7. C4: the successor read, its retries and its exact members ---------------------------------------------------
function Invoke-Successor([object[]]$Answers) {
    New-World
    $script:W.apps.Clear()
    foreach ($answer in $Answers) { $script:W.apps.Add($answer) }
    $message = Get-Refusal { Invoke-Composition }
    return "$message | $((@($script:W.log) | Where-Object { $_ -cmatch '\A(armget|sleep)' }) -join ',')"
}
$fqdnBody = '{"properties":{"configuration":{"ingress":{"fqdn":"vha-s8-' + $runId + '-w0.example.io"}}}}'
$ok = @{ status = 200; bytes = $utf8.GetBytes($fqdnBody); evidence = @('r') }
Same (Invoke-Successor @(@{ evidence = @('r') }, @{ status = 408; bytes = [byte[]]@(); evidence = @('r') }, $ok)) ' | armget app w0,sleep 15,armget app w0,sleep 15,armget app w0' 'no answer, then a 408, then the app: three GETs, 15 s apart'
Same (Invoke-Successor @(@{ status = 429; bytes = [byte[]]@(); evidence = @('r') }, @{ status = 503; bytes = [byte[]]@(); evidence = @('r') }, $ok)) ' | armget app w0,sleep 15,armget app w0,sleep 15,armget app w0' 'a 429 and a 503 are read again'
Same (Invoke-Successor @(@{ evidence = @('r') })) 's8_run_composition_refused: successor unanswered | armget app w0,sleep 15,armget app w0,sleep 15,armget app w0' 'three GETs without an answer refuse'
Same (Invoke-Successor @(@{ status = 404; bytes = [byte[]]@(); evidence = @('r') })) 's8_run_composition_refused: successor | armget app w0' 'a 404 refuses at once'
foreach ($case in @(@('{"properties":{"configuration":{"ingress":{"FQDN":"w0.example.io"}}}}', 'the FQDN named FQDN'),
        @(('{"properties":{"configuration":{"ingress":{"fqdn' + [char]0x00AD + '":"w0.example.io"}}}}'), 'the member named fqdn with U+00AD'),
        @('{"properties":{"configuration":{"ingress":{"fqdn":""}}}}', 'an empty FQDN'), @('{"properties":{"configuration":{"ingress":{}}}}', 'no FQDN'),
        @('{"properties":{"configuration":{"ingress":{"fqdn":7}}}}', 'an FQDN that is not text'), @('not json', 'a body that is not JSON'))) {
    Same (Invoke-Successor @(@{ status = 200; bytes = $utf8.GetBytes($case[0]); evidence = @('r') })) 's8_run_composition_refused: successor | armget app w0' $case[1]
}
Same (@($script:Record.composition.successor.reads).Count) 1 'each read is kept in the record'
$noAudience = New-Phase2; $noAudience.plan.documents['backend-trust'] = @{ json = @{ } }
New-World
Same (Get-Refusal { Invoke-Composition @{ Phase2 = $noAudience } }) 's8_run_composition_refused: successor' 'backend-trust without an audience'

# --- 8. C6: the campaign's stop passes through, and the record keeps it ---------------------------------------------
New-World; $script:W.campaignThrow = $true
Same (Get-Refusal { Invoke-Composition }) 's8_campaign_stopped: S8-03: a fixture stop' 'the campaign''s stop passes through'
Same "$($script:Record.composition.stop) $($script:Record.campaign.fixture)" 's8_campaign_stopped: S8-03: a fixture stop campaign' 'the record keeps the stop and the campaign''s result'
New-World; $script:W.d9Attempts = 1
$null = Invoke-Composition
Same (@($script:W.log) | Where-Object { $_ -ceq 'gate d9-attempt' }).Count 1 'one D9 attempt takes the gate once'
# S2's cross-review F4: a stop at gate d9-attempt, through D9's real step (s8-d9-step.ps1). D9 records each attempt as
# started before its request step runs, so the stop leaves that attempt started with no n or job; nothing was published.
$stubD9 = ${function:Invoke-VLiteS8D9Step}
try {
    ${function:Invoke-VLiteS8D9Step} = $realD9Step
    New-World; $script:W.stopAt = 'd9-attempt'
    $message = Get-Refusal { Invoke-Composition }
} finally { ${function:Invoke-VLiteS8D9Step} = $stubD9 }
Same $message 's8_rehearsal_refused: the window is spent at d9-attempt' 'D9''s real step: a spent window at its first attempt stops there, as the gate''s own'
$attempts = @($script:Record.composition.d9.attempts)
Same "$($attempts.Count) $($attempts[0].attempt) $($attempts[0].outcome) $($null -eq $attempts[0].n) $($null -eq $attempts[0].job)" '1 1 started True True' 'D9''s attempt stays started, with no n or job'
Same $script:Record.composition.stop $message 'composition.stop names the gate'
Assert ($script:Record.composition.d9.candidate -is [Collections.IDictionary]) 'D9 retained its candidate before the attempt'
Assert (-not (@($script:W.log) -join '|').Contains('request d9')) 'no request step ran'
# Batch 80 (ruling 1): with Run's refs cache, the composition's retention and its live collector both take it, so what
# phase 2 retained is never published again; D9's guard reads the composition's clock through the channel's.
New-World
$runCache = New-VLiteS8C4RefsCache
$null = Invoke-Composition @{ RetentionCache = $runCache }
Assert ([object]::ReferenceEquals($script:W.args.retention.Cache, $runCache)) 'batch 80: the composition''s retention takes Run''s refs cache'
Assert ([object]::ReferenceEquals($script:W.args.live.State.Cache, $runCache)) 'batch 80: and the live collector collects through it'
Same $runCache.Count 3 'batch 80: Run''s refs cache holds the three objects the composition retained'

# --- 9. Plan: the composition's commands --------------------------------------------------------------------------
$saved = ${function:Get-VLiteS8FoundationScanList}
function Get-VLiteS8FoundationScanList($Plan) { return ,@([ordered]@{ phase = 'run'; step = 'foundation'; method = 'GET'; path = '/scan-a'; purpose = 'c4-scan' }, [ordered]@{ phase = 'run'; step = 'foundation'; method = 'GET'; path = '/scan-b'; purpose = 'c4-scan' }) }
$commandPlan = [ordered]@{ runId = $runId; logWorkspaceCustomerId = '11111111-2222-3333-4444-555555555555'; resources = (Get-VLiteS8PlanResources $runId) }
$commands = Get-VLiteS8RunCompositionCommands $commandPlan
$steps = [ordered]@{}
foreach ($command in $commands) { $steps[$command.step] = 1 + [int]$steps[$command.step] }
Same (@($steps.Keys | ForEach-Object { "$_=$($steps[$_])" }) -join ',') 'producers=32,composition=11,d9=16,suffix-live=6' 'the commands per step: the producers'' 16 publishes, the composition''s three, W7''s publish, two readbacks and successor read, D9''s and the suffix''s'
# Batch 81: W7's publish at its fixed name, create-only, as the fixed-name publisher sends it, then its readback.
$w7Url = Get-VLiteS8EvidenceUrl $commandPlan 'receipts/v1/image.json'
$w7Commands = @($commands | Where-Object { [string]::Equals([string]$_.url, $w7Url, [StringComparison]::Ordinal) })
function Show-Command($Command) {
    $headers = 'none'
    if ($Command['headers'] -is [Collections.IDictionary]) { $headers = Canonical $Command['headers'] }
    return "$($Command['step']) $($Command['method']) $($Command['purpose']) $headers"
}
Same (@($w7Commands | ForEach-Object { Show-Command $_ }) -join ',') 'composition PUT publish {"If-None-Match":"*"},composition GET readback none' 'batch 81: W7''s create-only PUT at its fixed name, then its readback'
Same ([string]$w7Commands[0].object) 'W7, the image receipt' 'batch 81: the PUT names W7'
$scans = @($commands | Where-Object { $_.purpose -ceq 'c4-scan' })
Same (@($scans | ForEach-Object { "$($_.step)$($_.path)" }) -join ',') 'd9/scan-a,d9/scan-b,suffix-live/scan-a,suffix-live/scan-b' 'the C4 scans once per caller, each under its own step'
Same (@($commands | Where-Object { $_.purpose -ceq 'output' } | ForEach-Object { $_.url }) -join ',') ((Get-VLiteS8D9QueryUrls $commandPlan) -join ',') 'd9''s output reads are Get-VLiteS8D9QueryUrls''s, one builder for the list and the scope'
Same (@($commands | Where-Object { $_.purpose -ceq 'successor' } | ForEach-Object { "$($_.method) $($_.path)" }) -join ',') "GET $(Get-VLiteS8ArmExactPath (Get-VLiteS8RunIds $runId).apps['w0'])" 'the successor read is w0''s exact GET'
${function:Get-VLiteS8FoundationScanList} = $saved

# --- 10. Run, the composition and the real campaign in one piece (batch 74 B2, the review of 20c4020c) -------------
# Run over this world with its own default Composition seam, so the real composition takes Run's own arguments, and the
# real campaign (kept before its stub) over the composed Context. Every campaign seam throws at its first call, so the
# campaign stops there having sent nothing, and its record, the real rows from the real New-VLiteS8CampaignRows, goes
# with the composition's through Run's own R12 writer (Write-VLiteS8RehearsalJson). The inputs' window is a [decimal]
# (JSON's 28800.0 on 5.1) or a [double] (on pwsh), which Run floors once at R7. S2's landed-chain probe
# (Q:\Temp\s2-landed-probe) showed the shape; R5's own go hop is pinned in s8-run-mode.test.ps1.
$scenarioCount = (Get-VLiteS8Scenarios).Count
$joinScratch = Join-Path ([IO.Path]::GetTempPath()) ('vlite-s8-rj-' + [Guid]::NewGuid().ToString('N').Substring(0, 12))
$stubCampaign = ${function:Invoke-VLiteS8Campaign}
$script:JoinNow = $windowStart.AddMinutes(20)
$script:JoinCapture = [ordered]@{ headSha = $commit; repository = 'mahpate/Vlite'; runId = [long]4242; attempt = [long]1; sha256 = ('9' * 64) }
$baselineBytes = $utf8.GetBytes('{"capturedAtUtc":"2026-12-07T10:00:00.0000000+00:00","inventory":{},"planSha256":"' + ('b' * 64) + '","runId":"' + $runId +
    '","schema":"vlite.s8-baseline/1"}' + "`n")
$script:JoinPlan = @{ runId = $runId; planSha256 = ('b' * 64); baseline = @{ sha256 = (Get-VLiteS8Sha256 $baselineBytes) } }
$joinSeams = @{
    Validate = { param($Inputs, $InputRoot, $LocalState) @{ Valid = $true; Reasons = @() } }
    ProducerPolicy = { param($Approval) return ,$w1a }
    Listing = { param([string]$CandidateSha, [string]$CapacitySha256) return ,$w1b }
    Go = { param([string]$Head, $Now) return $script:JoinGo }
    Capture = { param([string]$InputRoot, $CiEvidence, [string]$CandidateSha) return $script:JoinCapture }
    CiCheck = { param($Capture, [byte[]]$Policy, [string]$CandidateSha) }
    Plan = { param($Inputs, $InputRoot) return $script:JoinPlan }
    Clock = { $script:JoinNow }
    Sleep = { param($Seconds) }
    Senders = { param([string]$GoMode, [string]$CandidateSha) return @{ Log = $logSend; Evidence = $evidenceSend } }
    EvidenceLogSender = { param([string]$GoMode, [string]$CandidateSha) return $evidenceLogSend }
    PhaseTwo = {
        param([hashtable]$Arguments)
        [IO.File]::WriteAllBytes($Arguments.LedgerPath, $ledgerBytes)
        $phase2 = New-Phase2
        foreach ($key in @($phase2.Keys)) { $Arguments.Result[$key] = $phase2[$key] }
        throw $script:VLiteS8AfterFoundation
    }
    ReadLedger = { param([string]$Path, $Plan) return ,@() }
    ExportRequired = { param($Plan, $Ledger, [string]$EvidenceDirectory) return $false }
    Cleanup = {
        param($Plan, [string]$LedgerPath, [string]$BaselinePath, $Transport, $Export, [string]$EvidenceDirectory, [bool]$ProcessesStopped, [bool]$HandlesClosed)
        return [ordered]@{ removed = @() }
    }
}
try {
    function Invoke-VLiteS8Campaign {
        param($Context, $Seams, [Collections.IDictionary]$Result = [ordered]@{})
        $script:JoinContext = $Context
        $stopping = [ordered]@{}
        foreach ($key in @($Seams.Keys)) {
            $name = [string]$key
            if ($Seams[$key] -is [scriptblock]) { $stopping[$name] = { throw "S3-JOINED-STOP $name" }.GetNewClosure() } else { $stopping[$name] = $Seams[$key] }
        }
        $kept = $Seams['Retention']
        $stopping['Retention'] = [ordered]@{ Publish = { throw 'S3-JOINED-STOP Retention.Publish' }; refs = $kept['refs']; artifacts = $kept['artifacts'] }
        return (& $script:RealCampaign -Context $Context -Seams $stopping -Result $Result)
    }
    foreach ($variant in @(@('a', '[decimal] 28800', [decimal]28800, [long]28800), @('b', '[double] 1800.5', [double]1800.5, [long]1800))) {
        $label = "Run, the composition and the real campaign, activeSeconds $($variant[1])"
        New-World
        $script:JoinContext = $null
        $script:JoinGo = [ordered]@{ go = $commit; reviewed = ('1' * 40); modes = [string[]]@('Run'); landed = [string[]]@('K2b', 'S5 slice E') }
        $parent = Join-Path $joinScratch $variant[0]
        $null = [IO.Directory]::CreateDirectory($parent)
        $folder = New-VLiteS8EvidenceDirectory -Root (New-VLiteS8EvidenceRoot -Parent $parent -Name 'runs') -RunId $runId
        $baseline = Join-Path $parent "baseline-$runId.json"
        [IO.File]::WriteAllBytes($baseline, $baselineBytes)
        # Batch 81: phase 1's receipt.json in the run folder, as Image writes it, which Run's own composition reads at C0.
        [IO.File]::WriteAllBytes((Join-Path $folder 'receipt.json'), $w7Bytes)
        $joinInputs = [ordered]@{ schema = 's8-inputs'; version = 9; runId = $runId; candidateSha = $commit; identity = $inputs.identity
            image = [ordered]@{ receipt = [ordered]@{ path = 'receipt.json'; sha256 = (Get-VLiteS8Sha256 $w7Bytes) } }
            limits = [ordered]@{ activeSeconds = $variant[2]; cleanupSeconds = 7200 }
            configurations = [ordered]@{ capacity = [ordered]@{ path = 'capacity.json'; sha256 = ('a' * 64) } }
            producerPolicyApproval = [ordered]@{ path = $script:VLiteS8ProducerPolicyPath; sha256 = ('d' * 64); commit = ('e' * 40) }
            ciEvidence = [ordered]@{ repository = 'mahpate/Vlite'; runId = [long]4242; attempt = [long]1; capture = [ordered]@{ path = 'ci-capture.json'; sha256 = ('f' * 64) } } }
        $runRecord = [ordered]@{}
        $o = Invoke-VLiteS8RunMode -Inputs $joinInputs -InputRoot $folder -LocalState @{} -Transport $transport -LedgerPath (Join-Path $folder 'phase2-ledger.ndjson') `
            -BaselinePath $baseline -AttestExclusiveResourceGroup -Seams $joinSeams -Record $runRecord
        Same "$($o.status) stop=$($o.stop) campaign=$($o.campaign) cleanup=$($o.cleanup)" 'S8_RUN_STOPPED stop=planned campaign=stopped cleanup=done' "${label}: phase 2's planned stop, then the real campaign, stopped at its first seam (reasons: $(@($o.reasons) -join ' || '))"
        $stop = [string]@($o.reasons)[-1]
        Assert ($stop.StartsWith('s8_campaign_stopped: ', [StringComparison]::Ordinal) -and $stop.Contains(': S3-JOINED-STOP ')) "${label}: the campaign's own stop at a seam's first call (got '$stop')"
        # The landed chain in one piece: the go map's list is the composed Context's, and run.json's.
        Assert ([object]::ReferenceEquals($script:JoinContext['landed'], $script:JoinGo['landed'])) "${label}: the campaign's Context holds the go map's own landed list"
        # campaign.json: the real composition's record and the real campaign's, through Run's R12 writer.
        $campaignPath = Join-Path $folder 'campaign.json'
        Assert ([IO.File]::Exists($campaignPath)) "${label}: Run writes campaign.json from the real records"
        Same $o.campaignRecord (Get-VLiteS8Sha256 ([IO.File]::ReadAllBytes($campaignPath))) "${label}: Run's result names campaign.json by its SHA-256"
        $campaignFile = ConvertFrom-VLiteS8Json ([IO.File]::ReadAllText($campaignPath))
        Same ($campaignFile.composition.reached -join ',') 'C0,C1,C2,C3,C4,C5,C6' "${label}: campaign.json holds the composition's record"
        # Batch 81: Run hands its run folder to the composition, which publishes the run's own receipt.json there as W7.
        $w7Record = $campaignFile.composition.imageReceipt
        Same "$($w7Record.name) $($w7Record.rawSha256) $($w7Record.etag)" "receipts/v1/image.json $(Get-VLiteS8Sha256 $w7Bytes) `"0x8DDF`"" "${label}: campaign.json records W7, published from the run folder's receipt.json"
        Same (Get-VLiteS8Sha256 ([byte[]]$script:W.fixedBytes['receipts/v1/image.json'])) (Get-VLiteS8Sha256 $w7Bytes) "${label}: W7's bytes are the run folder's receipt.json"
        Same (@($campaignFile.campaign.rows).Count) $scenarioCount "${label}: and the real campaign's rows, one per scenario"
        Assert ($o.rows -is [Collections.IDictionary]) "${label}: Run counts the campaign's rows"
        $counted = 0
        foreach ($status in @($o.rows.Keys)) { $counted += [int]$o.rows[$status] }
        Same $counted $scenarioCount "${label}: Run counts every row"
        # One floor: the gate's (run.json's activeSeconds), the composition's window and the candidate's expiry.
        $runFile = ConvertFrom-VLiteS8Json ([IO.File]::ReadAllText((Join-Path $folder 'run.json')))
        Same "$($runFile.activeSeconds) $(@($runFile.landed) -join '|')" "$($variant[3]) K2b|S5 slice E" "${label}: run.json's window is Run's floor, and its landed names"
        Same $campaignFile.composition.candidate.expiresUnixMs ($startMs + $variant[3] * 1000 + 1800000 + 300000) "${label}: the candidate expires at the window's start + that floor + replicaTimeout + 300 s"
    }
} finally {
    ${function:Invoke-VLiteS8Campaign} = $stubCampaign
    Remove-Item -LiteralPath $joinScratch -Recurse -Force -ErrorAction SilentlyContinue
}
} finally {
    Remove-Item -LiteralPath $temp -Recurse -Force -ErrorAction SilentlyContinue
}
Exit-VLiteS8AzGuard $azGuard
Write-Output "s8-run-composition: $script:Checks checks passed"
