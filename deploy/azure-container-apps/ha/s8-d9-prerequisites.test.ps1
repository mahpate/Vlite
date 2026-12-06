#Requires -Version 5.1
# DD-009 S8 D9 prerequisites (decision 41 W3): the three prerequisites from one CI run attempt, against fake GitHub
# and store APIs, a fixture W1b and the committed W1b, offline. The product's verify_prerequisite reads this suite's
# golden production from d9_readers/prerequisite_vectors.json; -WriteVectors regenerates that file. -Mutation <name>
# runs the suite against one mutant; -Mutants runs every mutant in its own process.
param([string]$Mutation = '', [switch]$Mutants, [switch]$WriteVectors)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 's8-az-guard.test-helper.ps1')
$azGuard = Enter-VLiteS8AzGuard
$modulePath = Join-Path $PSScriptRoot 's8-d9-prerequisites.ps1'
# name -> exact text, found once in the module, and its replacement.
$mutantTable = [ordered]@{
    control = @("DD-009 S8 D9 prerequisites: decision 41's W3 producer.", "DD-009 S8 D9 prerequisites (comment-only control): decision 41's W3 producer.")
    precheck = @("`$null = Get-VLiteS8D9PrerequisiteExpectations `$Policy", "`$null = 0")
    protocolPin = @("if (-not [string]::Equals([string]`$expectation.protocol, `$script:VLiteS8D9Prerequisites[`$kind], [StringComparison]::Ordinal)) {", "if (`$false) {")
    protocolOrdinal = @("`$script:VLiteS8D9Prerequisites[`$kind], [StringComparison]::Ordinal)) {", "`$script:VLiteS8D9Prerequisites[`$kind], [StringComparison]::OrdinalIgnoreCase)) {")
    capabilityCount = @("if (`$capabilities.Count -ne `$script:VLiteS8D9Prerequisites.Count) { Stop-VLiteS8D9Prerequisites 'policy capabilities' }", '')
    capabilityOrder = @("Stop-VLiteS8D9Prerequisites 'policy capability order'", "`$null = 0")
    kindsOrder = @("[ordered]@{ 's2-c' = 'vlite.s2-c/1'; 's3-b2' = 'vlite.s3-b2/1'; 'cr-s4-1' = 'vlite.cr-s4-1/1' }", "[ordered]@{ 's3-b2' = 'vlite.s3-b2/1'; 's2-c' = 'vlite.s2-c/1'; 'cr-s4-1' = 'vlite.cr-s4-1/1' }")
    kindPrefix = @("} catch { Stop-VLiteS8D9Prerequisites `"`${kind}: `$(`$_.Exception.Message)`" }", "} catch { Stop-VLiteS8D9Prerequisites `"`$(`$_.Exception.Message)`" }")
    recordShape = @("`$record -isnot [Collections.IDictionary] -or `$record.get_Count() -ne 4", "`$record -isnot [Collections.IDictionary]")
    recordKind = @("-not [string]::Equals([string]`$record['kind'], `$Kind, [StringComparison]::Ordinal)", "`$false")
    recordCommit = @("-not [string]::Equals([string]`$record['implementation_commit'], `$HeadSha, [StringComparison]::Ordinal)", "`$false")
    recordProtocol = @("-not [string]::Equals([string]`$record['protocol'], `$script:VLiteS8D9Prerequisites[`$Kind], [StringComparison]::Ordinal)", "`$false")
    recordEvidence = @("`$evidence -isnot [Collections.IDictionary] -or `$evidence.get_Count() -ne 1", "`$evidence -isnot [Collections.IDictionary]")
    recordArtifact = @("-not [string]::Equals((ConvertTo-VLiteS8C4Canonical `$evidence['artifact']), (ConvertTo-VLiteS8C4Canonical `$Output['result_ref']), [StringComparison]::Ordinal)", "`$false")
    recordsOrder = @("`$records.Add((Assert-VLiteS8D9Prerequisite `$output `$kind `$HeadSha))", "`$records.Insert(0, (Assert-VLiteS8D9Prerequisite `$output `$kind `$HeadSha))")
    residualCall = @("Assert-VLiteS8D9Residuals `$Policy", "`$null = 0")
    residualTable = @("'Fresh capacity', 'Seed preflight', 'F11', 'F3', 'RS7-F01-partial'", "'Fresh capacity', 'Seed preflight', 'F11', 'RS7-F01-partial'")
    residualKind = @("foreach (`$name in `$script:VLiteS8D9Residuals[`$kind]) {", "foreach (`$name in `$script:VLiteS8D9Residuals['s2-c']) {")
    residualAny = @("if (`$text -is [string] -and (Test-VLiteS8D9Names `$text `$name)) { `$named = `$true }", "`$named = `$true")
    residualArray = @("if (`$residuals -isnot [array]) { Stop-VLiteS8D9Prerequisites `"`${kind}: policy residuals`" }", '')
    residualBoundary = @("return -not [regex]::IsMatch(`$Text.Substring(`$Name.Length), '\A[A-Za-z0-9_/-]')", "return `$true")
    residualSlash = @("'\A[A-Za-z0-9_/-]'", "'\A[A-Za-z0-9_-]'")
    residualCase = @("if (-not `$Text.StartsWith(`$Name, [StringComparison]::Ordinal)) { return `$false }", "if (-not `$Text.StartsWith(`$Name, [StringComparison]::OrdinalIgnoreCase)) { return `$false }")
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
        else { Write-Output "$name KILLED" }
    }
    if ($failures.Count -gt 0) { throw ("s8-d9-prerequisites mutants: " + ($failures -join '; ')) }
    Exit-VLiteS8AzGuard $azGuard
    Write-Output "s8-d9-prerequisites mutants: $($mutantTable.Count - 1) killed, the control survives"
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
function Refuses([scriptblock]$Action, [string]$Rule, [string]$Label) {
    $message = Get-Refusal $Action
    Assert ($message.StartsWith("s8_prerequisites_refused: $Rule", [StringComparison]::Ordinal)) "${Label}: expected '$Rule', got '$message'"
}
function Canonical($Value) { return (ConvertTo-VLiteS8C4Canonical $Value) }

# --- Fixtures: P3c's golden run, a fixture W1b, and one attempt's three capability jobs ---------------------------
$golden = (ConvertFrom-VLiteS8Json ([IO.File]::ReadAllText((Join-Path $root 'src\server\tenant_provisioning\d9_readers\s7_vectors.json')))).w2
$goldenRun = $utf8.GetBytes($golden.run)
$head = 'b' * 40
$prefix = '2026-12-04T12:34:56.1234567Z '
$api = 'https://api.github.com/repos/mahpate/Vlite/actions'
$protocols = [ordered]@{ 's2-c' = 'vlite.s2-c/1'; 's3-b2' = 'vlite.s3-b2/1'; 'cr-s4-1' = 'vlite.cr-s4-1/1' }
$jobNames = [ordered]@{ 's2-c' = 'ha-s2-c'; 's3-b2' = 'ha-s3-b2'; 'cr-s4-1' = 'ha-cr-s4-1' }
$jobIds = @{ 'ha-s2-c' = 461; 'ha-s3-b2' = 462; 'ha-cr-s4-1' = 463 }
$fixtureCases = @{
    's2-c' = @(@('lib', 'capacity::a_one'), @('lib', 'capacity::a_two'), @('server_writer_authority_cli', 'b_cli'))
    's3-b2' = @(,@('lib', 'backup::c_three'))
    'cr-s4-1' = @(@('lib', 'reader::d_four'), @('server_reader_apply_cli', 'e_five'))
}
# The names S3's verify_prerequisite compiles (prerequisite.rs); each fixture residual leads with one.
$residualNames = [ordered]@{ 's2-c' = @('Fresh capacity', 'Seed preflight', 'F11', 'F3', 'RS7-F01-partial'); 's3-b2' = @('RS7-B06-spool', 'D6')
    'cr-s4-1' = @('ReaderEnrollment', "K3's production adapters", 'K4/K5/K6', 'K2-M9', 'Production reader evidence') }
function New-Capability([string]$Kind, [string]$Protocol, [string]$Job, [object[]]$Pairs) {
    return [ordered]@{ job_name = $Job; kind = $Kind; protocol = $Protocol
        residuals = @(foreach ($name in $residualNames[$Kind]) { "${name}: a fixture residual." })
        required_cases = @(foreach ($pair in $Pairs) { [ordered]@{ case = $pair[1]; target = $pair[0] } }) }
}
function Get-Capabilities { return @(foreach ($kind in $jobNames.Keys) { New-Capability $kind $protocols[$kind] $jobNames[$kind] $fixtureCases[$kind] }) }
function New-Policy([object[]]$Capabilities = (Get-Capabilities), [hashtable]$Changes = @{}) {
    # A W1b-shaped document, C(policy): the producers read its schema, repository, s7 and capabilities.
    $policy = [ordered]@{ capabilities = $Capabilities; repository = 'mahpate/Vlite'
        s7 = [ordered]@{ job_name = 'ha-azurite'; required_cases = @([ordered]@{ case = 'alpha::one'; target = 'ha_target' }); workflow_path = '.github/workflows/ci.yml' }
        schema = 'vlite.s8-acceptor-policy/1'; status = 'draft' }
    foreach ($key in $Changes.Keys) { $policy[$key] = $Changes[$key] }
    return ,($ascii.GetBytes((Canonical $policy)))
}
$policy = New-Policy

function New-Log([object[]]$Pairs, [string]$Digit) {
    # One section per target in P3b's grammar: its cases ok, one result line and one tested-executable line.
    $targets = [Collections.Generic.List[string]]::new()
    foreach ($pair in $Pairs) { if (-not $targets.Contains($pair[0])) { $targets.Add($pair[0]) } }
    $text = [Text.StringBuilder]::new()
    foreach ($target in $targets) {
        $cases = @(foreach ($pair in $Pairs) { if ($pair[0] -ceq $target) { $pair[1] } })
        $group = $target
        if ($target -ceq 'lib') { $group = "lib ($($cases.Count) named tests)" }
        $null = $text.Append("${prefix}##[group]$group`n")
        foreach ($case in $cases) { $null = $text.Append("${prefix}test $case ... ok`n") }
        $null = $text.Append("${prefix}test result: ok. $($cases.Count) passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.1s`n")
        $null = $text.Append("${prefix}tested-executable $target sha256=$($Digit * 64)`n${prefix}##[endgroup]`n")
    }
    return $text.ToString()
}
function New-Job([string]$Kind, [string]$Conclusion = 'success') {
    $name = $jobNames[$Kind]
    return $golden.job.Replace('"id":456', "`"id`":$($jobIds[$name])").Replace('"ha-azurite"', "`"$name`"").Replace('"conclusion":"success"', "`"conclusion`":`"$Conclusion`"")
}
function New-GitHub([hashtable]$Jobs = @{}, [hashtable]$Logs = @{}, $Listed = $null, [hashtable]$Cases = $fixtureCases) {
    # The GitHub API as T2's sender sees it: attempt 2 of run 123, whose job list holds each kind's job, and each
    # job's object, log redirect and log. $Jobs and $Logs replace one kind's job object or log text.
    $state = @{ Run = $goldenRun; Calls = [Collections.Generic.List[string]]::new(); Jobs = @{}; Logs = @{}; Listed = $Listed }
    if ($null -eq $state.Listed) { $state.Listed = [ordered]@{ lint = 455; 'ha-s2-c' = 461; 'ha-s3-b2' = 462; 'ha-cr-s4-1' = 463 } }
    $digit = 1
    foreach ($kind in $jobNames.Keys) {
        $id = [string]$jobIds[$jobNames[$kind]]
        $job = New-Job $kind
        if ($Jobs.ContainsKey($kind)) { $job = $Jobs[$kind] }
        $log = New-Log $Cases[$kind] ([string]$digit)
        if ($Logs.ContainsKey($kind)) { $log = $Logs[$kind] }
        $state.Jobs[$id] = $utf8.GetBytes($job)
        $state.Logs[$id] = $utf8.GetBytes($log)
        $digit++
    }
    $state.Send = {
        param([string]$Url, [long]$MaxBytes, [string]$Step, [bool]$Anonymous = $false)
        $state.Calls.Add("$Step $Url $Anonymous")
        $actions = 'https://api.github.com/repos/mahpate/Vlite/actions'
        $runRoot = "$actions/runs/123/attempts/2"
        $json = @{ 'Content-Type' = [string[]]@('application/json; charset=utf-8') }
        $missing = @{ StatusCode = 404; Body = [byte[]]::new(0); Headers = $json }
        $jobUrl = [regex]::Match($Url, '\Ahttps://api\.github\.com/repos/mahpate/Vlite/actions/jobs/([0-9]+)(/logs)?\z')
        if ($Step -ceq 'jobs' -and $Url -ceq "$runRoot/jobs?per_page=100&page=1" -and -not $Anonymous) {
            $items = @(foreach ($name in $state.Listed.Keys) { '{"id":' + $state.Listed[$name] + ',"name":"' + $name + '"}' })
            $body = '{"total_count":' + $items.Count + ',"jobs":[' + ($items -join ',') + ']}'
            return @{ StatusCode = 200; Body = $utf8.GetBytes($body); Headers = $json }
        }
        if ($Step -ceq 'run' -and $Url -ceq $runRoot -and -not $Anonymous) { return @{ StatusCode = 200; Body = [byte[]]$state.Run.Clone(); Headers = $json } }
        if ($Step -ceq 'job' -and $jobUrl.Success -and -not $jobUrl.Groups[2].Success -and -not $Anonymous -and $state.Jobs.ContainsKey($jobUrl.Groups[1].Value)) {
            return @{ StatusCode = 200; Body = [byte[]]$state.Jobs[$jobUrl.Groups[1].Value].Clone(); Headers = $json }
        }
        if ($Step -ceq 'log redirect' -and $jobUrl.Success -and $jobUrl.Groups[2].Success -and -not $Anonymous) {
            return @{ StatusCode = 302; Body = [byte[]]::new(0); Headers = @{ Location = [string[]]@("https://results-receiver.actions.githubusercontent.com/logs/job-$($jobUrl.Groups[1].Value).txt?sig=fixture") } }
        }
        $logUrl = [regex]::Match($Url, '\Ahttps://results-receiver\.actions\.githubusercontent\.com/logs/job-([0-9]+)\.txt\?sig=fixture\z')
        if ($Step -ceq 'log' -and $logUrl.Success -and $Anonymous -and $state.Logs.ContainsKey($logUrl.Groups[1].Value)) {
            return @{ StatusCode = 200; Body = [byte[]]$state.Logs[$logUrl.Groups[1].Value].Clone(); Headers = @{ 'Content-Type' = [string[]]@('text/plain') } }
        }
        return $missing
    }.GetNewClosure()
    return $state
}
function New-Publisher {
    # A create-only publisher's seam: every call recorded, each answered with one ETag.
    $state = @{ Calls = [Collections.Generic.List[object]]::new() }
    $state.Publish = {
        param([string]$Name, [byte[]]$Bytes, [string]$MediaType)
        $state.Calls.Add(@{ Name = $Name; Bytes = $Bytes; MediaType = $MediaType })
        return 'etag-1'
    }.GetNewClosure()
    return $state
}
$script:Seams = $null
function Invoke-Prerequisites([hashtable]$Changes = @{}, $GitHub = $null) {
    # One production against the fixtures; $Changes replaces parameters. The seams are kept for the checks.
    if ($null -eq $GitHub) { $GitHub = New-GitHub }
    $script:Seams = @{ GitHub = $GitHub; Json = (New-Publisher); Log = (New-Publisher) }
    $parameters = @{ Policy = $policy; HeadSha = $head; RunId = 123; Attempt = 2; Sender = $GitHub.Send
        Publish = $script:Seams.Json.Publish; PublishLog = $script:Seams.Log.Publish; Resolver = { param($Commit, $Path) 'c' * 40 }
        Clock = { [long]1796400000000 } }
    foreach ($key in $Changes.Keys) { $parameters[$key] = $Changes[$key] }
    return (Invoke-VLiteS8D9Prerequisites @parameters)
}
function Get-Retained { return ($script:Seams.Json.Calls.Count + $script:Seams.Log.Calls.Count) }
function Refused([hashtable]$Changes, $GitHub, [string]$Rule, [string]$Label) {
    # A refusal before GitHub is reached: nothing captured, nothing retained.
    Refuses { Invoke-Prerequisites $Changes $GitHub } $Rule $Label
    Assert ($script:Seams.GitHub.Calls.Count -eq 0 -and (Get-Retained) -eq 0) "${Label}: GitHub is not reached and nothing is retained"
}
function Get-Calls([int[]]$Ids) {
    return @(foreach ($id in $Ids) {
        "jobs $api/runs/123/attempts/2/jobs?per_page=100&page=1 False"; "run $api/runs/123/attempts/2 False"; "job $api/jobs/$id False"
        "log redirect $api/jobs/$id/logs False"; "log https://results-receiver.actions.githubusercontent.com/logs/job-$id.txt?sig=fixture True" })
}

# --- The three prerequisites, end to end ----------------------------------------------------------------------
$result = Invoke-Prerequisites
Assert ($result.prerequisites -is [array] -and $result.prerequisites.Count -eq 3) 'golden: exactly three prerequisites'
Same (@($result.results.Keys) -join ',') 's2-c,s3-b2,cr-s4-1' 'golden: one result per kind, in G''s order'
$index = 0
foreach ($kind in @('s2-c', 's3-b2', 'cr-s4-1')) {
    $output = $result.results[$kind]
    Same (Canonical $result.prerequisites[$index]) (Canonical ([ordered]@{ evidence = [ordered]@{ artifact = $output.result_ref }
        implementation_commit = $head; kind = $kind; protocol = $protocols[$kind] })) "golden: $kind is place $index, its evidence W2's reference alone"
    $w2 = ConvertFrom-VLiteS8Json $ascii.GetString($output.result)
    $name = $jobNames[$kind]
    Same "$($w2.job.name) $($w2.job.id) $($w2.head_sha) $($w2.workflow.commit) $($w2.run.id) $($w2.run.attempt) $($w2.workflow.path)" "$name $($jobIds[$name]) $head $head 123 2 .github/workflows/ci.yml" "golden: $kind's W2 is its own job's, in the one attempt at the candidate commit"
    Same (@($w2.cases | ForEach-Object { "$($_.target)/$($_.case)/$($_.outcome)" }) -join ',') (@($fixtureCases[$kind] | ForEach-Object { "$($_[0])/$($_[1])/ok" }) -join ',') "golden: $kind's W2 lists its required cases"
    Same $output.result_ref.name "objects/$(Get-VLiteS8Sha256 $output.result)" "golden: $kind's evidence names its W2's bytes"
    $index++
}
Same ($script:Seams.GitHub.Calls -join '|') ((Get-Calls 461, 462, 463) -join '|') 'golden: one attempt, captured kind by kind in G''s order, the logs anonymous'
$json = $script:Seams.Json.Calls
Assert ($json.Count -eq 9 -and $script:Seams.Log.Calls.Count -eq 3) 'golden: per kind, the run, job and W2 through the JSON publisher and the log through the log publisher'
$runName = "objects/$(Get-VLiteS8Sha256 $goldenRun)"
Same "$($json[0].Name) $($json[3].Name) $($json[6].Name)" "$runName $runName $runName" 'golden: the one run object, retained by each kind under one name'
Same (@($json[2].Name, $json[5].Name, $json[8].Name) -join ' ') (@($result.results.Values | ForEach-Object { $_.result_ref.name }) -join ' ') 'golden: each kind''s W2 retained after its sources'
# The attempt's job list in another order changes nothing: G's order comes from the kinds.
$shuffled = Invoke-Prerequisites @{} (New-GitHub -Listed ([ordered]@{ 'ha-cr-s4-1' = 463; lint = 455; 'ha-s3-b2' = 462; 'ha-s2-c' = 461 }))
Same (@($shuffled.prerequisites | ForEach-Object { $_.kind }) -join ',') 's2-c,s3-b2,cr-s4-1' 'shuffled job list: still G''s order'
Same (Canonical $shuffled.prerequisites) (Canonical $result.prerequisites) 'shuffled job list: the same records'

# --- W1b refuses before GitHub is reached -----------------------------------------------------------------------
$caps = Get-Capabilities
Refused @{ Policy = (New-Policy @($caps[0], $caps[1])) } $null 'cr-s4-1: s8_s7_refused: policy kind' 'W1b without cr-s4-1'
$extra = New-Capability 'k9-x' 'vlite.k9-x/1' 'ha-k9-x' @(,@('lib', 'k9::z'))
Refused @{ Policy = (New-Policy @($caps[0], $caps[1], $caps[2], $extra)) } $null 'policy capabilities' 'W1b with a fourth capability'
Refused @{ Policy = (New-Policy @($extra, $caps[0], $caps[1], $caps[2])) } $null 'policy capabilities' 'W1b with a fourth capability first'
Refused @{ Policy = (New-Policy @($caps[1], $caps[0], $caps[2])) } $null 'policy capability order' 'W1b with s3-b2 before s2-c'
Refused @{ Policy = (New-Policy @($caps[0], $caps[2], $caps[1])) } $null 'policy capability order' 'W1b with cr-s4-1 before s3-b2'
Refused @{ Policy = (New-Policy @($caps[2], $caps[1], $caps[0])) } $null 'policy capability order' 'W1b reversed'
Refused @{ Policy = (New-Policy @($caps[0], $caps[0], $caps[2])) } $null 's2-c: s8_s7_refused: policy kind' 'W1b with s2-c twice'
Refused @{ Policy = (New-Policy -Changes @{ capabilities = $caps[0] }) } $null 's2-c: s8_s7_refused: policy capabilities' 'W1b capabilities not an array'
Refused @{ Policy = [byte[]]($policy + [byte]10) } $null 's2-c: s8_s7_refused: policy canonical' 'W1b with a trailing LF'
Refused @{ Policy = [byte[]]::new(0) } $null 's2-c: s8_s7_refused: policy size' 'no W1b'
foreach ($kind in @($protocols.Keys)) {
    foreach ($bad in @($protocols[$kind].Replace('/1', '/2'), $protocols[$kind].ToUpperInvariant(), ($protocols[$kind] + ' '), 'vlite.s8-acceptor-policy/1')) {
        $changed = Get-Capabilities
        foreach ($capability in $changed) { if ($capability.kind -ceq $kind) { $capability.protocol = $bad } }
        Refused @{ Policy = (New-Policy $changed) } $null "${kind}: the compiled protocol" "W1b: $kind's protocol '$bad'"
    }
}
# Swapped protocols name each other's constants: neither is its own kind's.
$swapped = Get-Capabilities
$swapped[0].protocol = $protocols['s3-b2']; $swapped[1].protocol = $protocols['s2-c']
Refused @{ Policy = (New-Policy $swapped) } $null 's2-c: the compiled protocol' 'W1b: s2-c and s3-b2 swap protocols'
# The last kind's placeholder refuses before the first kind is captured.
$placeholder = Get-Capabilities
$placeholder[2].required_cases = @([ordered]@{ case = 'synthetic_placeholder'; target = 'lib' })
Refused @{ Policy = (New-Policy $placeholder) } $null 'cr-s4-1: s8_s7_refused: policy placeholder case' 'W1b: cr-s4-1 still a placeholder'
$unsorted = Get-Capabilities
$unsorted[1].required_cases = @([ordered]@{ case = 'z'; target = 'lib' }, [ordered]@{ case = 'a'; target = 'lib' })
Refused @{ Policy = (New-Policy $unsorted) } $null 's3-b2: s8_s7_refused: policy cases order' 'W1b: s3-b2''s cases out of order'

# --- W1b's residuals: each entry names its kind's accepted residuals as verify_prerequisite reads them --------------
function Set-Residuals([string]$Kind, $Residuals) {
    # W1b with one kind's residuals replaced; $null removes the member.
    $changed = Get-Capabilities
    foreach ($capability in $changed) {
        if ([string]::Equals([string]$capability.kind, $Kind, [StringComparison]::Ordinal)) {
            if ($null -eq $Residuals) { $capability.Remove('residuals') } else { $capability.residuals = $Residuals }
        }
    }
    return ,(New-Policy $changed)
}
foreach ($kind in @($residualNames.Keys)) {
    foreach ($name in $residualNames[$kind]) {
        $kept = @(foreach ($other in $residualNames[$kind]) { if (-not [string]::Equals($other, $name, [StringComparison]::Ordinal)) { "${other}: a fixture residual." } })
        Refused @{ Policy = (Set-Residuals $kind $kept) } $null "${kind}: policy residual '$name' is not named" "W1b: $kind without its residual '$name'"
    }
}
# prerequisite.rs names(): the name, then nothing or a character no name goes on with. Compared byte for byte, so a
# dropped hyphen or apostrophe (which a culture-aware compare can ignore) does not name it.
$spool = 'RS7-B06-spool: a fixture residual.'
foreach ($text in @('D60: x', 'D6-x', 'D6_x', 'D6/x', 'D6x', 'D6X', 'd6: x', ' D6: x', 'D', 'XD6: x')) {
    Refused @{ Policy = (Set-Residuals 's3-b2' @($spool, $text)) } $null "s3-b2: policy residual 'D6' is not named" "W1b: '$text' does not name D6"
}
foreach ($text in @('D6', 'D6:', 'D6.', 'D6 x', 'D6(x)', 'D6:D60')) {
    Same (Get-Refusal { Assert-VLiteS8D9Residuals (Set-Residuals 's3-b2' @($spool, $text)) }) '' "W1b: '$text' names D6"
}
$drifted = @(foreach ($name in $residualNames['s2-c']) { "$($name.Replace('RS7-F01', 'RS7F01')): a fixture residual." })
Refused @{ Policy = (Set-Residuals 's2-c' $drifted) } $null "s2-c: policy residual 'RS7-F01-partial' is not named" 'W1b: s2-c''s residual without its hyphen'
$drifted = @(foreach ($name in $residualNames['cr-s4-1']) { "$($name.Replace("K3's", 'K3s')): a fixture residual." })
Refused @{ Policy = (Set-Residuals 'cr-s4-1' $drifted) } $null "cr-s4-1: policy residual 'K3's production adapters' is not named" 'W1b: cr-s4-1''s residual without its apostrophe'
Refused @{ Policy = (Set-Residuals 'cr-s4-1' $null) } $null 'cr-s4-1: policy residuals' 'W1b: cr-s4-1 without residuals'
Refused @{ Policy = (Set-Residuals 's3-b2' 'D6: RS7-B06-spool: one text') } $null 's3-b2: policy residuals' 'W1b: s3-b2''s residuals as one text'
# Other residuals may stand beside the named ones, in any order.
$extra = @('Another: a residual nothing compiles.') + @(foreach ($name in $residualNames['s3-b2']) { "${name}: a fixture residual." })
[Array]::Reverse($extra)
Same (Get-Refusal { Assert-VLiteS8D9Residuals (Set-Residuals 's3-b2' $extra) }) '' 'W1b: an extra residual, in any order'

# --- The other inputs: each refuses at the first kind, before its capture ------------------------------------------
foreach ($bad in @(('B' * 40), ('b' * 39), '')) { Refused @{ HeadSha = $bad } $null 's2-c: s8_s7_refused: head commit' "candidate commit '$bad'" }
foreach ($bad in @(0, -1, 'x')) { Refused @{ RunId = $bad } $null 's2-c: s8_s7_refused: run id' "run id $bad" }
Refused @{ Attempt = 0 } $null 's2-c: s8_s7_refused: attempt' 'attempt 0'
foreach ($name in @('Sender', 'Publish', 'PublishLog')) {
    Refused @{ $name = $null } $null 's2-c: s8_s7_refused: sender and publishers are required' "no $name"
}

# --- A kind refuses after its capture: the earlier kinds stay retained, the later ones are never reached ----------
$failed = New-GitHub -Jobs @{ 's3-b2' = (New-Job 's3-b2' 'failure') }
Refuses { Invoke-Prerequisites @{} $failed } 's3-b2: s8_s7_refused: raw job conclusion' 'a failed s3-b2 job'
Same ($failed.Calls -join '|') ((Get-Calls 461, 462) -join '|') 'a failed s3-b2 job: s2-c and s3-b2 captured, cr-s4-1 never'
Assert ($script:Seams.Json.Calls.Count -eq 3 -and $script:Seams.Log.Calls.Count -eq 1) 'a failed s3-b2 job: only s2-c''s objects retained'
$absent = New-GitHub -Listed ([ordered]@{ lint = 455; 'ha-s2-c' = 461; 'ha-s3-b2' = 462 })
Refuses { Invoke-Prerequisites @{} $absent } 'cr-s4-1: s8_github_capture_refused: jobs match count' 'cr-s4-1''s job not in the attempt'
Assert ((Get-Retained) -eq 8) 'cr-s4-1''s job not in the attempt: s2-c''s and s3-b2''s objects retained, none of cr-s4-1''s'
$short = New-GitHub -Logs @{ 'cr-s4-1' = (New-Log @(@('lib', 'reader::d_other'), @('server_reader_apply_cli', 'e_five')) '3') }
Refuses { Invoke-Prerequisites @{} $short } 'cr-s4-1: s8_s7_refused: a required case did not run' 'a required cr-s4-1 case missing from its log'
$swappedLog = New-GitHub -Logs @{ 's2-c' = (New-Log $fixtureCases['s3-b2'] '1') }
Refuses { Invoke-Prerequisites @{} $swappedLog } 's2-c: s8_s7_refused: log section is missing or unterminated' 's2-c''s job logged s3-b2''s cases'
Assert ($swappedLog.Calls.Count -eq 5 -and (Get-Retained) -eq 0) 's2-c''s job logged s3-b2''s cases: nothing retained'
$otherHead = New-GitHub -Jobs @{ 'cr-s4-1' = (New-Job 'cr-s4-1').Replace("`"head_sha`":`"$head`"", "`"head_sha`":`"$('a' * 40)`"") }
Refuses { Invoke-Prerequisites @{} $otherHead } 'cr-s4-1: s8_s7_refused: raw job head_sha' 'cr-s4-1''s job at another commit'

# --- Each record is checked against G's rules (a producer whose record is wrong) -----------------------------------
$realProducer = ${function:Invoke-VLiteS8S7Provenance}
function Invoke-Tampered([scriptblock]$Tamper) {
    # This scope's producer shadows the real one for the production below, and changes s3-b2's output only.
    function Invoke-VLiteS8S7Provenance {
        param([byte[]]$Policy, [string]$Kind, [string]$HeadSha, $RunId, $Attempt, $Sender, [scriptblock]$Publish,
            [scriptblock]$PublishLog, [scriptblock]$Resolver, [scriptblock]$Clock)
        $output = & $realProducer -Policy $Policy -Kind $Kind -HeadSha $HeadSha -RunId $RunId -Attempt $Attempt -Sender $Sender `
            -Publish $Publish -PublishLog $PublishLog -Resolver $Resolver -Clock $Clock
        if ([string]::Equals($Kind, 's3-b2', [StringComparison]::Ordinal)) { $null = & $Tamper $output }
        return $output
    }
    return (Invoke-Prerequisites)
}
function Copy-Ref($Ref, [string]$Revision) {
    # The producer's evidence shares W2's reference object, so a changed revision needs a copy.
    $copy = [ordered]@{}
    foreach ($key in @($Ref.Keys)) { $copy[$key] = $Ref[$key] }
    $copy.retention_revision = $Revision
    return $copy
}
$untouched = Invoke-Tampered { param($o) }
Same (Canonical $untouched.prerequisites) (Canonical $result.prerequisites) 'record: the shadowing producer, untouched, gives the same records'
foreach ($case in @(
    @({ param($o) $o.prerequisite.evidence.semantic_digest = [ordered]@{ protocol = 'vlite.s3-b2/1'; value = 'a' * 64 } }, 'a semantic_digest'),
    @({ param($o) $o.prerequisite.kind = 'cr-s4-1' }, 'another kind'),
    @({ param($o) $o.prerequisite.implementation_commit = 'c' * 40 }, 'another commit'),
    @({ param($o) $o.prerequisite.protocol = 'vlite.s3-b2/2' }, 'another protocol'),
    @({ param($o) $o.prerequisite.extra = 'x' }, 'an extra member'),
    @({ param($o) $o.prerequisite.Remove('protocol') }, 'a member missing'),
    @({ param($o) $o.Remove('prerequisite') }, 'no record'),
    @({ param($o) $o.prerequisite = 'record' }, 'a record that is not an object'),
    @({ param($o) $o.prerequisite.evidence = $o.result_ref }, 'evidence that is the artifact itself'),
    @({ param($o) $o.prerequisite.evidence.artifact = $o.sources.run }, 'evidence naming the run object'),
    @({ param($o) $o.prerequisite.evidence.artifact = (Copy-Ref $o.result_ref 'etag-2') }, 'evidence with another revision'),
    @({ param($o) $o.result_ref = (Copy-Ref $o.result_ref 'etag-2') }, 'a result reference that is not the evidence'))) {
    Refuses { Invoke-Tampered $case[0] } 's3-b2: the prerequisite record' "record: $($case[1])"
}

# --- W1b as committed ---------------------------------------------------------------------------------------------
$committed = [IO.File]::ReadAllBytes((Join-Path $root 'src\server\tenant_provisioning\d9_readers\s8-acceptor-policy.json'))
$document = ConvertFrom-VLiteS8Json $ascii.GetString($committed)
$expectations = Get-VLiteS8D9PrerequisiteExpectations $committed
Same (@($expectations.Keys) -join ',') 's2-c,s3-b2,cr-s4-1' 'W1b: G''s kinds, in G''s order'
Same (@($document.capabilities | ForEach-Object { $_.kind }) -join ',') 's2-c,s3-b2,cr-s4-1' 'W1b: its capabilities, in G''s order'
foreach ($capability in $document.capabilities) {
    $expectation = $expectations[$capability.kind]
    Same "$($expectation.protocol) $($expectation.job_name) $($expectation.workflow_path)" "$($protocols[$capability.kind]) $($jobNames[$capability.kind]) $($document.s7.workflow_path)" "W1b: $($capability.kind)'s compiled protocol, its job and the s7 workflow"
    Same (@($expectation.required | ForEach-Object { "$($_[0])/$($_[1])" }) -join ',') (@($capability.required_cases | ForEach-Object { "$($_.target)/$($_.case)" }) -join ',') "W1b: $($capability.kind)'s required cases"
}
# Logs that run exactly W1b's cases give the three prerequisites from the committed policy.
$realCases = @{}
foreach ($kind in @($expectations.Keys)) { $realCases[$kind] = $expectations[$kind].required }
$real = Invoke-Prerequisites @{ Policy = $committed } (New-GitHub -Cases $realCases)
Same (@($real.prerequisites | ForEach-Object { "$($_.kind) $($_.protocol) $($_.implementation_commit)" }) -join ',') "s2-c vlite.s2-c/1 $head,s3-b2 vlite.s3-b2/1 $head,cr-s4-1 vlite.cr-s4-1/1 $head" 'W1b: the three prerequisites'
foreach ($kind in @($expectations.Keys)) {
    $w2 = ConvertFrom-VLiteS8Json $ascii.GetString($real.results[$kind].result)
    Same "$($w2.job.name) $($w2.counts.passed)" "$($jobNames[$kind]) $($expectations[$kind].required.Count)" "W1b: $kind's W2 has its job and every required case"
}

# --- The product's golden vectors: this production under an approved, complete W1b -------------------------------
# S3's Rust test runs each record through verify_prerequisite (P1's parser, P3's W2 verifier), reading the objects by
# name. The fixture capabilities already name each kind's accepted residuals by the names S3 compiles.
$approvedCapabilities = Get-Capabilities
$approved = New-Policy $approvedCapabilities @{ status = 'approved'; domain = 's8-campaign'; resource_group_id = $script:VLiteS8Root.ToLowerInvariant()
    run_actor = [ordered]@{ directory_id = '11111111-1111-1111-1111-111111111111'; object_id_sha256 = '6' * 64 }
    acceptor = [ordered]@{ authentication_kind = 'entra-managed-identity'; verb = 'tenant-deployment d9-accept'; workload = 'drv' }
    capacity = [ordered]@{ approved_records = @('5' * 64) }
    controls = [ordered]@{ campaign_ended = 'control/v1/campaign-ended.json'; revoked_prefix = 'control/v1/revoked/' }
    locators = [ordered]@{ image_receipt = 'receipts/v1/image.json'; request_prefix = 'requests/v1/' } }
$members = [string[]]@((ConvertFrom-VLiteS8Json $ascii.GetString($approved)).Keys)
[Array]::Sort($members, [StringComparer]::Ordinal)
Same ($members -join ',') 'acceptor,capabilities,capacity,controls,domain,locators,repository,resource_group_id,run_actor,s7,schema,status' 'vectors: the policy has every W1b member'
$production = Invoke-Prerequisites @{ Policy = $approved }
Same (Canonical $production.prerequisites) (Canonical $result.prerequisites) 'vectors: the approved policy gives the golden records'
$objects = [Collections.Generic.SortedDictionary[string, object]]::new([StringComparer]::Ordinal)
foreach ($call in @($script:Seams.Json.Calls) + @($script:Seams.Log.Calls)) {
    Assert (@($call.Bytes | Where-Object { $_ -gt 0x7e -or ($_ -lt 0x20 -and $_ -ne 0x0a) }).Count -eq 0) "vectors: $($call.Name) is printable ASCII and LF"
    if ($objects.ContainsKey($call.Name)) {
        Same $objects[$call.Name].bytes $ascii.GetString($call.Bytes) "vectors: $($call.Name), retained twice, is the same bytes"
        continue
    }
    $objects[$call.Name] = [ordered]@{ bytes = $ascii.GetString($call.Bytes); media_type = $call.MediaType; name = $call.Name }
}
Assert ($objects.Count -eq 10) 'vectors: the one run, and each kind''s job, log and W2'
$vector = [ordered]@{
    acceptor_policy = $ascii.GetString($approved); candidate_commit = $head; objects = @($objects.Values); prerequisites = $production.prerequisites
    provenance = 'deploy/azure-container-apps/ha/s8-d9-prerequisites.test.ps1 -WriteVectors: Invoke-VLiteS8D9Prerequisites over the suite''s fixture GitHub captures (P3c''s golden run, attempt 2 of run 123, one job per kind) under this approved fixture W1b. Each object is its retained bytes, as text.'
    schema = 'vlite.s8-d9-prerequisite-vectors/1'
}
$vectorText = ConvertTo-VLiteS8Canonical $vector
$vectorPath = Join-Path $root 'src\server\tenant_provisioning\d9_readers\prerequisite_vectors.json'
if ($WriteVectors) { [IO.File]::WriteAllBytes($vectorPath, $ascii.GetBytes($vectorText + "`n")) }
# Compared as text: a Windows checkout may end the file with CRLF.
Same ([IO.File]::ReadAllText($vectorPath).TrimEnd("`r", "`n")) $vectorText 'vectors: the committed file is this production (regenerate with -WriteVectors)'

Exit-VLiteS8AzGuard $azGuard
Write-Output "s8-d9-prerequisites tests passed ($script:Checks checks)"
