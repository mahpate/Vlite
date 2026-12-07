#Requires -Version 5.1
# DD-009 S8 S7 provenance (decision 41 W2): the producer against P3c's golden vector and P3b's log grammar,
# offline. -Mutation <name> runs the suite against one mutant; -Mutants runs every mutant in its own process.
param([string]$Mutation = '', [switch]$Mutants)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 's8-az-guard.test-helper.ps1')
$azGuard = Enter-VLiteS8AzGuard
$modulePath = Join-Path $PSScriptRoot 's8-s7-provenance.ps1'
# name -> exact text, found once in the module, and its replacement.
$mutantTable = [ordered]@{
    control = @("DD-009 S8 S7 provenance: decision 41's W2 producer.", "DD-009 S8 S7 provenance (comment-only control): decision 41's W2 producer.")
    policyBom = @("if (`$Policy.Length -ge 3 -and `$Policy[0] -eq 0xEF", "if (`$false -and `$Policy[0] -eq 0xEF")
    policyCanonical = @("if (-not [string]::Equals(`$canonical, `$text, [StringComparison]::Ordinal)) { Stop-VLiteS8S7 'policy canonical' }", '')
    policySchema = @("[StringComparison]::Ordinal)) { Stop-VLiteS8S7 'policy schema' }", "[StringComparison]::Ordinal) -and `$false) { Stop-VLiteS8S7 'policy schema' }")
    workflowPath = @("'\A\.github/workflows/[A-Za-z0-9_.-]+\.ya?ml\z'", "'\A.+\z'")
    memberOrdinal = @("if ([string]::Equals([string]`$key, `$Name, [StringComparison]::Ordinal)) { return ,`$Map[`$key] }", "if ([string]::Equals([string]`$key, `$Name, [StringComparison]::OrdinalIgnoreCase)) { return ,`$Map[`$key] }")
    kindCount = @("if (`$found.Count -ne 1) { Stop-VLiteS8S7 'policy kind' }", "if (`$found.Count -eq 0) { Stop-VLiteS8S7 'policy kind' }")
    protocolText = @("if (-not (Test-VLiteS8S7Text `$protocol)) { Stop-VLiteS8S7 'policy protocol' }", '')
    casesEmpty = @("if (`$cases -isnot [array] -or `$cases.Count -eq 0) { Stop-VLiteS8S7 'policy cases' }", "if (`$cases -isnot [array]) { Stop-VLiteS8S7 'policy cases' }")
    caseShape = @("if (`$item -isnot [Collections.IDictionary] -or `$item.get_Count() -ne 2)", "if (`$item -isnot [Collections.IDictionary])")
    placeholder = @("Stop-VLiteS8S7 'policy placeholder case'", '`$null = 0')
    policyOrder = @("Stop-VLiteS8S7 'policy cases order'", '`$null = 0')
    digestOrder = @("if (`$index -gt 0 -and (Compare-VLiteS8S7Pair `$pairs[`$index - 1] `$pair) -ge 0) { Stop-VLiteS8S7 'required cases' }", '')
    crlf = @("if (`$line.EndsWith([string][char]13, [StringComparison]::Ordinal))", "if (`$false)")
    fraction = @("(?:\.[0-9]+)?Z (.*)\z'", "\.[0-9]+Z (.*)\z'")
    asciiDigits = @("'\A[0-9]{4}-[0-9]{2}-[0-9]{2}T", "'\A\d{4}-[0-9]{2}-[0-9]{2}T")
    libGroup = @("`$group.EndsWith(' named tests)', [StringComparison]::Ordinal)) { `$target = 'lib' }", "`$false) { `$target = 'lib' }")
    libExact = @("else { continue }`r`n            if (`$required.Contains(`$target))", "else { `$target = `$group }`r`n            if (`$required.Contains(`$target))")
    nestedGroup = @("if (`$null -ne `$current) { Stop-VLiteS8S7 'log section is not closed before another group' }", '')
    duplicateSection = @("if (-not `$seen.Add(`$target)) { Stop-VLiteS8S7 'log has a duplicate section' }", "`$null = `$seen.Add(`$target)")
    executableMissing = @("if (`$null -eq `$executable) { Stop-VLiteS8S7 'log section tested executable is missing' }", '')
    resultMissing = @("if (`$null -eq `$summary -or `$summary[0] -ne [uint64]`$observed.Count -or", "if (`$false -or")
    resultFailed = @(" -or `$summary[1] -ne 0 -or `$summary[2] -ne 0) {", ') {')
    executableHex = @("if (-not (Test-VLiteS8S7Hex `$sha256 64)) { Stop-VLiteS8S7 'log section tested executable hash is malformed' }", '')
    executableTarget = @("if (-not [string]::Equals(`$named, `$current, [StringComparison]::Ordinal)) { Stop-VLiteS8S7 'log section tested executable target differs' }", '')
    executableDuplicate = @("if (`$null -ne `$executable) { Stop-VLiteS8S7 'log section has a duplicate tested executable' }", '')
    caseNotOk = @("if (-not [string]::Equals(`$outcome, 'ok', [StringComparison]::Ordinal)) { Stop-VLiteS8S7 `"log case is `$outcome`" }", '')
    caseRepeated = @("if (-not `$observed.Add(`$name)) { Stop-VLiteS8S7 'log case is repeated' }", "`$null = `$observed.Add(`$name)")
    caseLast = @("`$body.LastIndexOf(' ... ', [StringComparison]::Ordinal)", "`$body.IndexOf(' ... ', [StringComparison]::Ordinal)")
    resultDuplicate = @("if (`$null -ne `$summary) { Stop-VLiteS8S7 'log section has a duplicate result' }", '')
    resultOk = @("if (-not `$Line.StartsWith(`$prefix, [StringComparison]::Ordinal)) { Stop-VLiteS8S7 'log result is not ok' }", '')
    sectionsEnd = @("if (`$null -ne `$current -or `$seen.Count -ne `$required.Count) { Stop-VLiteS8S7 'log section is missing or unterminated' }", '')
    requiredRan = @("if (-not `$ran.Contains(`$pair[0] + [char]10 + `$pair[1])) { Stop-VLiteS8S7 'a required case did not run' }", '')
    runId = @("-ne ([decimal]`$RunId)) { Stop-VLiteS8S7 'raw run id' }", "-eq 0) { Stop-VLiteS8S7 'raw run id' }")
    runAttempt = @("-ne ([decimal]`$Attempt)) { Stop-VLiteS8S7 'raw run attempt' }", "-eq 0) { Stop-VLiteS8S7 'raw run attempt' }")
    runHead = @("Assert-VLiteS8S7String `$run 'head_sha' `$HeadSha 'raw run head_sha'", '')
    runConclusion = @("Assert-VLiteS8S7String `$run 'conclusion' 'success' 'raw run conclusion'", '')
    runPath = @("Assert-VLiteS8S7String `$run 'path' `$Expectation.workflow_path 'raw run path'", '')
    runRepository = @("'full_name' `$Expectation.repository 'raw run repository'", "'full_name' ([string](Get-VLiteS8S7Member (Get-VLiteS8S7Member `$run 'repository' 'x') 'full_name' 'x')) 'raw run repository'")
    runEvent = @('if ($event -isnot [string] -or ([Array]::IndexOf([string[]]$script:VLiteS8S7Events, [string]$event) -lt 0)) { Stop-VLiteS8S7 ''raw run event'' }', '')
    jobId = @("-ne ([decimal]`$JobId)) { Stop-VLiteS8S7 'raw job id' }", "-eq 0) { Stop-VLiteS8S7 'raw job id' }")
    jobRun = @("-ne ([decimal]`$RunId)) { Stop-VLiteS8S7 'raw job run_id' }", "-eq 0) { Stop-VLiteS8S7 'raw job run_id' }")
    jobAttempt = @("-ne ([decimal]`$Attempt)) { Stop-VLiteS8S7 'raw job attempt' }", "-eq 0) { Stop-VLiteS8S7 'raw job attempt' }")
    jobHead = @("Assert-VLiteS8S7String `$job 'head_sha' `$HeadSha 'raw job head_sha'", '')
    jobName = @("Assert-VLiteS8S7String `$job 'name' `$Expectation.job_name 'raw job name'", '')
    jobConclusion = @("Assert-VLiteS8S7String `$job 'conclusion' 'success' 'raw job conclusion'", '')
    blobFormat = @("if (`$output.Count -ne 1 -or -not (Test-VLiteS8S7Hex `$output[0] 40)) { Stop-VLiteS8S7 'workflow blob' }", '')
    blobType = @("-not [string]::Equals([string]`$type[0], 'blob', [StringComparison]::Ordinal)) { throw 'not a blob' }", "`$false) { throw 'not a blob' }")
    clockBound = @(' -or $now[0] -le 0 -or $now[0] -gt ([decimal]$script:VLiteS8S7MaxSafe)) { Stop-VLiteS8S7 ''capture time'' }', ") { Stop-VLiteS8S7 'capture time' }")
    resultBoundFirst = @("`$null = ConvertTo-VLiteS8S7Result `$facts @{", "`$null = @{")
    profileString = @("if (`$Value.Length -gt 4096 -or `$Value -cmatch '[^\x20-\x7e]') { Stop-VLiteS8S7 'result profile' }", '')
    profileOther = @("} else { Stop-VLiteS8S7 'result profile' }", '} else { }')
    revision = @("'\A[\x21-\x7e]{1,128}\z') { Stop-VLiteS8S7 'retention revision' }", "'\A.*\z') { Stop-VLiteS8S7 'retention revision' }")
    publishCount = @("if (`$answer.Count -ne 1) { Stop-VLiteS8S7 `"`$Rule publish`" }", "if (`$answer.Count -eq 0) { Stop-VLiteS8S7 `"`$Rule publish`" }")
    logPublisher = @("Publish-VLiteS8S7Object `$PublishLog `$sources.log", "Publish-VLiteS8S7Object `$Publish `$sources.log")
    logType = @("`$script:VLiteS8S7LogType = 'text/plain'", "`$script:VLiteS8S7LogType = 'application/json'")
    semanticDigest = @("evidence = [ordered]@{ artifact = `$resultRef } }", "evidence = [ordered]@{ artifact = `$resultRef; semantic_digest = [ordered]@{ protocol = `$expectation.protocol; value = `$digest } } }")
    workflowCommit = @("blob_oid = `$Facts.blob_oid; commit = `$Facts.head_sha;", "blob_oid = `$Facts.blob_oid; commit = `$Facts.blob_oid;")
    # L1-F2: the resolver's git keeps every inherited GIT_* variable.
    gitEnvironment = @("[Environment]::SetEnvironmentVariable(`$name, [NullString]::Value)", "`$null = 0")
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
        } elseif ($code -eq 0) { $failures.Add("$name survived") ; Write-Output "$name SURVIVED" }
        elseif ($text -match 'ParserError|Unexpected token|Missing closing|Mutant anchor') { $failures.Add("$name did not load: $($output | Select-Object -Last 2)"); Write-Output "$name BROKEN" }
        else { Write-Output "$name KILLED" }
    }
    if ($failures.Count -gt 0) { throw ("s8-s7-provenance mutants: " + ($failures -join '; ')) }
    Exit-VLiteS8AzGuard $azGuard
    Write-Output "s8-s7-provenance mutants: $($mutantTable.Count - 1) killed, the control survives"
    return
}
if ($Mutation) {
    if (-not $mutantTable.Contains($Mutation)) { throw "Unknown mutant $Mutation" }
    $source = [IO.File]::ReadAllText($modulePath)
    $pair = $mutantTable[$Mutation]
    $at = $source.IndexOf($pair[0], [StringComparison]::Ordinal)
    if ($at -lt 0) {
        # The checkout's line endings: try the anchor with LF.
        $pair = @($pair[0].Replace("`r`n", "`n"), $pair[1].Replace("`r`n", "`n"))
        $at = $source.IndexOf($pair[0], [StringComparison]::Ordinal)
    }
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
    Assert ($message.StartsWith("s8_s7_refused: $Rule", [StringComparison]::Ordinal)) "${Label}: expected '$Rule', got '$message'"
}
function Canonical($Value) { return (ConvertTo-VLiteS8C4Canonical $Value) }

# --- P3c's golden vector, read from the product --------------------------------------------------------------
$vectors = ConvertFrom-VLiteS8Json ([IO.File]::ReadAllText((Join-Path $root 'src\server\tenant_provisioning\d9_readers\s7_vectors.json')))
$golden = $vectors.w2
$goldenRun = $utf8.GetBytes($golden.run)
$goldenJob = $utf8.GetBytes($golden.job)
$goldenLog = $utf8.GetBytes($golden.log)
$goldenW2 = $ascii.GetBytes($golden.w2_canonical)
Same (Get-VLiteS8Sha256 $goldenRun) $golden.run_sha256 'vector: the run bytes'
Same (Get-VLiteS8Sha256 $goldenJob) $golden.job_sha256 'vector: the job bytes'
Same (Get-VLiteS8Sha256 $goldenLog) $golden.log_sha256 'vector: the log bytes'
Same (Get-VLiteS8Sha256 $goldenW2) $golden.w2_raw_sha256 'vector: the W2 bytes'
$head = 'b' * 40
$required = @(@('ha_target', 'alpha::one'), @('ha_target', 'beta'), @('lib', 'gamma::three'))

foreach ($vector in $vectors.required_cases_sha256) {
    $pairs = [string[][]]@(foreach ($pair in $vector.cases) { ,[string[]]@($pair[0], $pair[1]) })
    Same (Get-VLiteS8S7RequiredCasesSha256 $pairs) $vector.sha256 "vector: required_cases_sha256 of $($pairs.Count) cases"
}
$badDigests = [Collections.Generic.List[object]]::new()
$badDigests.Add(@())
$badDigests.Add([string[][]]@([string[]]@('lib', 'b'), [string[]]@('lib', 'a')))
$badDigests.Add([string[][]]@([string[]]@('lib', 'a'), [string[]]@('lib', 'a')))
foreach ($case in @('', ('x' * 4097), "tab`there")) { $badDigests.Add([string[][]]@(,[string[]]@('lib', $case))) }
$badDigests.Add([string[][]]@(,[string[]]@('', 'a')))
foreach ($bad in $badDigests) {
    Refuses { Get-VLiteS8S7RequiredCasesSha256 $bad } 'required cases' 'required digest refuses empty, unsorted, repeated and non-profile cases'
}

function New-Policy([object[]]$Pairs = $required, [string]$Job = 'ha-azurite', [string]$Path = '.github/workflows/ci.yml', [hashtable]$Changes = @{}) {
    # A W1b-shaped document, C(policy): the producer reads its schema, repository, s7 and capabilities.
    $cases = @(foreach ($pair in $Pairs) { [ordered]@{ case = $pair[1]; target = $pair[0] } })
    $policy = [ordered]@{
        capabilities = @([ordered]@{ job_name = 'ha-cr-s4-1'; kind = 'cr-s4-1'; protocol = 'vlite.cr-s4-1/1'; required_cases = $cases; residuals = @() },
            [ordered]@{ job_name = 'ha-s2-c'; kind = 's2-c'; protocol = 'vlite.s2-c/1'; residuals = @()
                required_cases = @([ordered]@{ case = 'synthetic_placeholder'; target = 'lib' }) })
        repository = 'mahpate/Vlite'
        s7 = [ordered]@{ job_name = $Job; required_cases = $cases; workflow_path = $Path }
        schema = 'vlite.s8-acceptor-policy/1'
        status = 'draft'
    }
    foreach ($key in $Changes.Keys) { if ($null -eq $Changes[$key]) { $policy.Remove($key) } else { $policy[$key] = $Changes[$key] } }
    return ,($ascii.GetBytes((Canonical $policy)))
}
$policy = New-Policy

function New-GitHub([hashtable]$Changes = @{}) {
    # The GitHub API as T2's sender sees it: one attempt's job list, the run, the job, its log redirect and the log.
    $state = @{ Run = $goldenRun; Job = $goldenJob; Log = $goldenLog; JobName = 'ha-azurite'; JobId = 456; RunId = 123; Attempt = 2
        Calls = [Collections.Generic.List[string]]::new() }
    foreach ($key in $Changes.Keys) { $state[$key] = $Changes[$key] }
    $state.Send = {
        param([string]$Url, [long]$MaxBytes, [string]$Step, [bool]$Anonymous = $false)
        $state.Calls.Add("$Step $Url $Anonymous")
        $api = 'https://api.github.com/repos/mahpate/Vlite/actions'
        $runRoot = "$api/runs/$($state.RunId)/attempts/$($state.Attempt)"
        $json = @{ 'Content-Type' = [string[]]@('application/json; charset=utf-8') }
        $expected = @{ jobs = "$runRoot/jobs?per_page=100&page=1"; run = $runRoot; job = "$api/jobs/$($state.JobId)"
            'log redirect' = "$api/jobs/$($state.JobId)/logs"; log = 'https://results-receiver.actions.githubusercontent.com/logs/job-456.txt?sig=fixture' }
        if (-not $expected.ContainsKey($Step) -or $expected[$Step] -cne $Url -or ($Step -ceq 'log') -ne $Anonymous) {
            return @{ StatusCode = 404; Body = [byte[]]::new(0); Headers = $json }
        }
        if ($Step -ceq 'jobs') {
            $body = '{"total_count":2,"jobs":[{"id":455,"name":"lint"},{"id":' + $state.JobId + ',"name":"' + $state.JobName + '"}]}'
            return @{ StatusCode = 200; Body = [Text.Encoding]::UTF8.GetBytes($body); Headers = $json }
        }
        if ($Step -ceq 'run') { return @{ StatusCode = 200; Body = [byte[]]$state.Run.Clone(); Headers = $json } }
        if ($Step -ceq 'job') { return @{ StatusCode = 200; Body = [byte[]]$state.Job.Clone(); Headers = $json } }
        if ($Step -ceq 'log redirect') { return @{ StatusCode = 302; Body = [byte[]]::new(0); Headers = @{ Location = [string[]]@($expected.log) } } }
        return @{ StatusCode = 200; Body = [byte[]]$state.Log.Clone(); Headers = @{ 'Content-Type' = [string[]]@('text/plain') } }
    }.GetNewClosure()
    return $state
}
function New-Publisher([object[]]$Answers = @('etag-1')) {
    # A create-only publisher's seam: every call recorded; each answer, or a scriptblock's result, is the ETag.
    $state = @{ Calls = [Collections.Generic.List[object]]::new(); Answers = $Answers }
    $state.Publish = {
        param([string]$Name, [byte[]]$Bytes, [string]$MediaType)
        $state.Calls.Add(@{ Name = $Name; Bytes = $Bytes; MediaType = $MediaType })
        $answer = $state.Answers[[Math]::Min($state.Calls.Count, $state.Answers.Count) - 1]
        if ($answer -is [scriptblock]) { return (& $answer) }
        return $answer
    }.GetNewClosure()
    return $state
}
$script:Publishers = $null
function Invoke-Producer([hashtable]$Changes = @{}, [hashtable]$GitHub = @{}) {
    # One production against the golden facts; $Changes replaces parameters. The publishers are kept for the checks.
    $github = New-GitHub $GitHub
    $publisher = New-Publisher
    $logPublisher = New-Publisher
    $script:Publishers = @{ Json = $publisher; Log = $logPublisher; GitHub = $github }
    $parameters = @{ Policy = $policy; Kind = 's7'; HeadSha = $head; RunId = 123; Attempt = 2; Sender = $github.Send
        Publish = $publisher.Publish; PublishLog = $logPublisher.Publish; Resolver = { param($Commit, $Path) 'c' * 40 }
        Clock = { [long]1796400000000 } }
    foreach ($key in $Changes.Keys) { $parameters[$key] = $Changes[$key] }
    return (Invoke-VLiteS8S7Provenance @parameters)
}
function Get-Published { return ($script:Publishers.Json.Calls.Count + $script:Publishers.Log.Calls.Count) }
function Refused([hashtable]$Changes, [hashtable]$GitHub, [string]$Rule, [string]$Label) {
    # A refusal before anything is retained.
    Refuses { Invoke-Producer $Changes $GitHub } $Rule $Label
    Assert ((Get-Published) -eq 0) "${Label}: nothing is retained"
}
function Get-LogBytes([string]$Text) { return ,($utf8.GetBytes($Text)) }
$prefix = '2026-12-04T12:34:56.1234567Z '
$logText = $golden.log

# --- The golden graph, end to end -----------------------------------------------------------------------------
$result = Invoke-Producer
Same ([Convert]::ToBase64String($result.result)) ([Convert]::ToBase64String($goldenW2)) 'golden: W2 is P3c''s bytes, exactly'
Same (Canonical $result.result_ref) (Canonical $golden.s7_evidence.retained_result) 'golden: the retained W2 reference'
Same (Canonical $result.s7_evidence) (Canonical $golden.s7_evidence) 'golden: the S7Evidence'
Assert (-not $result.Contains('prerequisite')) 'golden: S7 has no prerequisite record'
$calls = $script:Publishers.Json.Calls
Assert ($calls.Count -eq 3 -and $script:Publishers.Log.Calls.Count -eq 1) 'golden: the run, job and W2 through the JSON publisher, the log through the log publisher'
Same (($calls | ForEach-Object { "$($_.Name) $($_.MediaType)" }) -join ',') ("objects/$($golden.run_sha256) application/json,objects/$($golden.job_sha256) application/json,objects/$($golden.w2_raw_sha256) application/json") 'golden: the JSON objects, by name and media type, in order'
$logCall = $script:Publishers.Log.Calls[0]
Same "$($logCall.Name) $($logCall.MediaType)" "objects/$($golden.log_sha256) text/plain" 'golden: the log, by name and media type'
Assert ([Linq.Enumerable]::SequenceEqual($calls[0].Bytes, $goldenRun) -and [Linq.Enumerable]::SequenceEqual($calls[1].Bytes, $goldenJob) -and
    [Linq.Enumerable]::SequenceEqual($logCall.Bytes, $goldenLog) -and [Linq.Enumerable]::SequenceEqual($calls[2].Bytes, $result.result)) 'golden: the retained bytes are the captured bytes'
Same (Canonical $result.sources) (Canonical ([ordered]@{
    run = [ordered]@{ byte_length = 234; media_type = 'application/json'; name = "objects/$($golden.run_sha256)"; raw_sha256 = $golden.run_sha256; retention_revision = 'etag-1' }
    job = [ordered]@{ byte_length = 136; media_type = 'application/json'; name = "objects/$($golden.job_sha256)"; raw_sha256 = $golden.job_sha256; retention_revision = 'etag-1' }
    log = [ordered]@{ byte_length = 965; media_type = 'text/plain'; name = "objects/$($golden.log_sha256)"; raw_sha256 = $golden.log_sha256; retention_revision = 'etag-1' } })) 'golden: the source references'
Same ($script:Publishers.GitHub.Calls -join '|') ('jobs https://api.github.com/repos/mahpate/Vlite/actions/runs/123/attempts/2/jobs?per_page=100&page=1 False|' +
    'run https://api.github.com/repos/mahpate/Vlite/actions/runs/123/attempts/2 False|job https://api.github.com/repos/mahpate/Vlite/actions/jobs/456 False|' +
    'log redirect https://api.github.com/repos/mahpate/Vlite/actions/jobs/456/logs False|' +
    'log https://results-receiver.actions.githubusercontent.com/logs/job-456.txt?sig=fixture True') 'golden: the captures, the log anonymous'
# A capability: W1b's s7.workflow_path, its own job and cases, and a prerequisite whose evidence is W2's reference alone.
$prerequisite = Invoke-Producer @{ Kind = 'cr-s4-1' } @{ JobName = 'ha-cr-s4-1'; Job = $utf8.GetBytes($golden.job.Replace('"ha-azurite"', '"ha-cr-s4-1"')) }
$w2 = ConvertFrom-VLiteS8Json $ascii.GetString($prerequisite.result)
Same "$($w2.job.name) $($w2.workflow.path) $(@($w2.cases).Count)" 'ha-cr-s4-1 .github/workflows/ci.yml 3' 'capability: its job, the s7 workflow path and its cases'
Same (Canonical $prerequisite.prerequisite) (Canonical ([ordered]@{ evidence = [ordered]@{ artifact = $prerequisite.result_ref }; implementation_commit = $head; kind = 'cr-s4-1'; protocol = 'vlite.cr-s4-1/1' })) 'capability: the prerequisite record, no semantic_digest'
Assert (-not $prerequisite.Contains('s7_evidence')) 'capability: no S7Evidence'
Same $prerequisite.result_ref.name "objects/$(Get-VLiteS8Sha256 $prerequisite.result)" 'capability: the W2 reference names its bytes'
# Accepted variants: a push run; CRLF and timestamps without a fraction; a leading BOM; an extra case on a required target,
# which W2 lists in order; lines outside the required sections, and a plain lib group, ignored.
$push = Invoke-Producer @{} @{ Run = $utf8.GetBytes($golden.run.Replace('"workflow_dispatch"', '"push"')) }
Same $push.s7_evidence.required_cases_sha256 $golden.s7_evidence.required_cases_sha256 'push: accepted'
$crlf = Invoke-Producer @{} @{ Log = (Get-LogBytes ($logText.Replace($prefix, '2026-12-04T12:34:56Z ').Replace("`n", "`r`n"))) }
Same (Canonical (ConvertFrom-VLiteS8Json $ascii.GetString($crlf.result)).cases) (Canonical (ConvertFrom-VLiteS8Json $golden.w2_canonical).cases) 'CRLF and whole seconds: the same cases'
$bom = Invoke-Producer @{} @{ Log = [byte[]](@(0xEF, 0xBB, 0xBF) + $utf8.GetBytes("${prefix}Current runner version: '2.330.0'`n") + $goldenLog) }
Same $bom.s7_evidence.counts.passed 3 'a leading BOM before the runner''s first line: accepted'
# As in P3: the BOM is part of the first line, so that line never counts.
Refused @{} @{ Log = [byte[]](@(0xEF, 0xBB, 0xBF) + $goldenLog) } 'log section is missing or unterminated' 'a BOM on the first group line'
$extra = Invoke-Producer @{} @{ Log = (Get-LogBytes ($logText.Replace("test beta ... ok`n", "test beta ... ok`n${prefix}test aaa::extra ... ok`n").Replace('2 passed;', '3 passed;'))) }
$cases = @((ConvertFrom-VLiteS8Json $ascii.GetString($extra.result)).cases | ForEach-Object { "$($_.target)/$($_.case)" })
Same ($cases -join ',') 'ha_target/aaa::extra,ha_target/alpha::one,ha_target/beta,lib/gamma::three' 'an extra case: listed, in (target, case) order'
Same "$($extra.s7_evidence.counts.expected) $($extra.s7_evidence.counts.passed)" '4 4' 'an extra case: counted'
$noise = "${prefix}tested-executable malformed`n${prefix}##[group]unrelated`n${prefix}test alpha::one ... FAILED`n${prefix}test result: FAILED. 0 passed; 1 failed; 0 ignored;`n" +
    "${prefix}tested-executable lib sha256=$('f' * 64)`n${prefix}##[endgroup]`n${prefix}##[group]lib`n${prefix}test gamma::three ... FAILED`n${prefix}##[endgroup]`n" +
    "${prefix}##[endgroup]`nno timestamp ##[group]ha_target`n"
$quiet = Invoke-Producer @{} @{ Log = (Get-LogBytes ($noise + $logText + "${prefix}##[group]ha_target (stderr)`n${prefix}test beta ... FAILED`n${prefix}##[endgroup]`n")) }
Same $quiet.s7_evidence.counts.passed 3 'lines outside the required sections are ignored'

# --- W1b as committed ---------------------------------------------------------------------------------------------
$committed = [IO.File]::ReadAllBytes((Join-Path $root 'src\server\tenant_provisioning\d9_readers\s8-acceptor-policy.json'))
$document = ConvertFrom-VLiteS8Json $ascii.GetString($committed)
$entries = @(,@('s7', $document.s7, $null)) + @(foreach ($capability in $document.capabilities) { ,@($capability.kind, $capability, $capability.protocol) })
foreach ($entry in $entries) {
    $cases = @($entry[1].required_cases)
    if (@($cases | Where-Object { $_.case -ceq 'synthetic_placeholder' }).Count -gt 0) {
        Refuses { Get-VLiteS8S7Expectation $committed $entry[0] } 'policy placeholder case' "W1b: $($entry[0]) is still a placeholder"
        continue
    }
    $expectation = Get-VLiteS8S7Expectation $committed $entry[0]
    Same "$($expectation.job_name) $($expectation.workflow_path) $($expectation.protocol)" "$($entry[1].job_name) $($document.s7.workflow_path) $($entry[2])" "W1b: $($entry[0])'s job, workflow and protocol"
    Same (@($expectation.required | ForEach-Object { "$($_[0])/$($_[1])" }) -join ',') (@($cases | ForEach-Object { "$($_.target)/$($_.case)" }) -join ',') "W1b: $($entry[0])'s required cases, in order"
    Same (Get-VLiteS8S7RequiredCasesSha256 $expectation.required) (Get-VLiteS8Sha256 $ascii.GetBytes((Canonical ([object[]]$cases)))) "W1b: $($entry[0])'s required digest is C([{case, target}])'s"
}

# --- The expectation refuses ----------------------------------------------------------------------------------
Refuses { Get-VLiteS8S7Expectation ([byte[]]::new(0)) 's7' } 'policy size' 'policy: empty'
Refuses { Get-VLiteS8S7Expectation ([byte[]]::new(65537)) 's7' } 'policy size' 'policy: over 64 KiB'
Refuses { Get-VLiteS8S7Expectation ([byte[]](@(0xEF, 0xBB, 0xBF) + $policy)) 's7' } 'policy BOM' 'policy: a BOM'
Refuses { Get-VLiteS8S7Expectation ([byte[]](@(0x7B, 0xC3, 0x28, 0x7D))) 's7' } 'policy JSON' 'policy: not UTF-8'
Refuses { Get-VLiteS8S7Expectation $ascii.GetBytes('[1]') 's7' } 'policy JSON' 'policy: not an object'
Refuses { Get-VLiteS8S7Expectation ([byte[]]($policy + [byte]10)) 's7' } 'policy canonical' 'policy: a trailing LF'
Refuses { Get-VLiteS8S7Expectation $ascii.GetBytes($ascii.GetString($policy).Replace(',"repository":', ', "repository":')) 's7' } 'policy canonical' 'policy: whitespace'
Refuses { Get-VLiteS8S7Expectation $ascii.GetBytes('{"schema":"vlite.s8-acceptor-policy/1","repository":"mahpate/Vlite"}') 's7' } 'policy canonical' 'policy: keys out of order'
Refuses { Get-VLiteS8S7Expectation (New-Policy -Changes @{ schema = 'vlite.s8-acceptor-policy/2' }) 's7' } 'policy schema' 'policy: another schema'
Refuses { Get-VLiteS8S7Expectation (New-Policy -Changes @{ repository = $null }) 's7' } 'policy repository' 'policy: no repository'
Refuses { Get-VLiteS8S7Expectation (New-Policy -Changes @{ s7 = $null }) 's7' } 'policy s7' 'policy: no s7'
foreach ($path in @('ci.yml', '.github/workflows/sub/ci.yml', '.github/workflows/ci.json', '.github/workflows/.yml', '/.github/workflows/ci.yml', '.github/workflows/ci.yml ')) {
    Refuses { Get-VLiteS8S7Expectation (New-Policy -Path $path) 's7' } 'policy workflow path' "policy: workflow path '$path'"
}
Refuses { Get-VLiteS8S7Expectation (New-Policy -Job '') 's7' } 'policy job' 'policy: an empty job name'
foreach ($kind in @('s9', 'S7', '', 'cr-s4-1 ')) { Refuses { Get-VLiteS8S7Expectation $policy $kind } 'policy kind' "policy: kind '$kind'" }
$twice = [ordered]@{ job_name = 'ha-cr-s4-1'; kind = 'cr-s4-1'; protocol = 'vlite.cr-s4-1/1'; required_cases = @([ordered]@{ case = 'a'; target = 'lib' }); residuals = @() }
Refuses { Get-VLiteS8S7Expectation (New-Policy -Changes @{ capabilities = @($twice, $twice) }) 'cr-s4-1' } 'policy kind' 'policy: a kind listed twice'
Refuses { Get-VLiteS8S7Expectation (New-Policy -Changes @{ capabilities = $twice }) 'cr-s4-1' } 'policy capabilities' 'policy: capabilities not an array'
$noProtocol = [ordered]@{ job_name = 'ha-cr-s4-1'; kind = 'cr-s4-1'; protocol = ''; required_cases = @([ordered]@{ case = 'a'; target = 'lib' }); residuals = @() }
Refuses { Get-VLiteS8S7Expectation (New-Policy -Changes @{ capabilities = @($noProtocol) }) 'cr-s4-1' } 'policy protocol' 'policy: an empty protocol'
Refuses { Get-VLiteS8S7Expectation $policy 's2-c' } 'policy placeholder case' 'policy: the placeholder case'
Refuses { Get-VLiteS8S7Expectation (New-Policy -Pairs @()) 's7' } 'policy cases' 'policy: no cases'
Refuses { Get-VLiteS8S7Expectation (New-Policy -Changes @{ s7 = [ordered]@{ job_name = 'ha-azurite'; required_cases = [ordered]@{ case = 'a'; target = 'lib' }; workflow_path = '.github/workflows/ci.yml' } }) 's7' } 'policy cases' 'policy: cases not an array'
Refuses { Get-VLiteS8S7Expectation (New-Policy -Changes @{ s7 = [ordered]@{ job_name = 'ha-azurite'; required_cases = @([ordered]@{ case = 'a'; extra = 'x'; target = 'lib' }); workflow_path = '.github/workflows/ci.yml' } }) 's7' } 'policy cases' 'policy: a case with another member'
Refuses { Get-VLiteS8S7Expectation (New-Policy -Changes @{ s7 = [ordered]@{ job_name = 'ha-azurite'; required_cases = @([ordered]@{ case = 'a'; name = 'lib' }); workflow_path = '.github/workflows/ci.yml' } }) 's7' } 'policy cases' 'policy: a case without its target'
foreach ($pairs in @(@(@('lib', 'b'), @('lib', 'a')), @(@('lib', 'a'), @('lib', 'a')), @(@('lib', 'a'), @('ha', 'z')))) {
    Refuses { Get-VLiteS8S7Expectation (New-Policy -Pairs $pairs) 's7' } 'policy cases order' 'policy: cases out of order or repeated'
}
Refuses { Get-VLiteS8S7Expectation (New-Policy -Pairs @(,@('lib', ''))) 's7' } 'policy cases' 'policy: an empty case'
# A member under another case: canonical bytes, yet the exact name is absent.
$alias = [ordered]@{ Workflow_path = '.github/workflows/ci.yml'; job_name = 'ha-azurite'; required_cases = @([ordered]@{ case = 'a'; target = 'lib' }) }
Refuses { Get-VLiteS8S7Expectation (New-Policy -Changes @{ s7 = $alias }) 's7' } 'policy workflow path' 'policy: a member under another case'

# --- The log: P3b's grammar, read the producer's way ----------------------------------------------------------
function Log-Refused([string]$Text, [string]$Rule, [string]$Label) { Refused @{} @{ Log = (Get-LogBytes $Text) } $Rule "log: $Label" }
Log-Refused ($logText.Replace("${prefix}##[group]ha_target`n", '')) 'log section is missing or unterminated' 'a section without its group line'
Log-Refused ($logText + $logText) 'log has a duplicate section' 'every section twice'
Log-Refused ($logText.Substring(0, $logText.Length - "${prefix}##[endgroup]`n".Length)) 'log section is missing or unterminated' 'the last section unterminated'
Log-Refused ($logText.Replace("${prefix}##[endgroup]`n${prefix}##[group]lib", "${prefix}##[group]lib")) 'log section is not closed before another group' 'a group inside a section'
Log-Refused ($logText.Replace("${prefix}##[group]lib (1 named tests)", "${prefix}##[group]lib (1 named test)")) 'log section is missing or unterminated' 'lib''s group misnamed'
Log-Refused ("${prefix}test alpha::one ... ok`n" + $logText.Replace("${prefix}test alpha::one ... ok`n", '')) 'log section result' 'a case outside its section'
Log-Refused ($logText.Replace("${prefix}test alpha::one ... ok`n", '').Replace('test gamma::three ... ok', "test alpha::one ... ok`n${prefix}test gamma::three ... ok")) 'log section result' 'a case in another target''s section'
foreach ($stamp in @('', '2026-12-04T12:34:56Z', '2026-12-04T12:34:56.Z ', 'xxxx-12-04T12:34:56Z ', '2026-12-04T12:34:56+00:00 ', "$([char]0xFF12)026-12-04T12:34:56Z ")) {
    Log-Refused ($logText.Replace("${prefix}test alpha::one ... ok", "${stamp}test alpha::one ... ok")) 'log section result' "a case line stamped '$stamp'"
}
Log-Refused ($logText.Replace('test alpha::one ... ok', "test alpha::one ... ok`n${prefix}test alpha::one ... ok")) 'log case is repeated' 'a case twice'
Log-Refused ($logText.Replace('test alpha::one ... ok', 'test alpha::one ... ok extra')) 'log section result' 'a case with a trailing word'
Log-Refused ($logText.Replace('test alpha::one ... ok', 'test alpha::one ... ignored')) 'log case is ignored' 'an ignored case'
Log-Refused ($logText.Replace('test alpha::one ... ok', 'test alpha::one ... FAILED').Replace('2 passed; 0 failed;', '1 passed; 1 failed;')) 'log case is FAILED' 'a failed case'
Log-Refused ($logText.Replace('test alpha::one ... ok', 'test different ... ok')) 'a required case did not run' 'a required case replaced'
Log-Refused ($logText.Replace('test alpha::one ... ok', 'test a ... b ... ok')) 'a required case did not run' 'the name ends at the last " ... "'
$needle = 'test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.1s'
foreach ($change in @(@('', 'log section result', 'no result line'), @("$needle`n${prefix}$needle", 'log section has a duplicate result', 'the result twice'),
    @($needle.Replace('2 passed', '1 passed'), 'log section result', 'another passed count'), @($needle.Replace('0 failed', '1 failed'), 'log section result', 'a failed count'),
    @($needle.Replace('0 ignored', '1 ignored'), 'log section result', 'an ignored count'), @($needle.Replace('ok.', 'FAILED.'), 'log result is not ok', 'a failed result'),
    @($needle.Replace('2 passed', 'two passed'), 'log result count', 'a word for a count'), @($needle.Replace('2 passed', '+2 passed'), 'log result count', 'a signed count'),
    @($needle.Replace('2 passed', '99999999999999999999 passed'), 'log result count', 'a count past u64'), @('test result: ok. 2 passed;', 'log result is malformed', 'a truncated result'))) {
    Log-Refused ($logText.Replace($needle, $change[0])) $change[1] $change[2]
}
$exe = "tested-executable ha_target sha256=$('d' * 64)"
foreach ($change in @(@('', 'log section tested executable is missing', 'no tested-executable line'),
    @("$exe`n${prefix}$exe", 'log section has a duplicate tested executable', 'two tested-executable lines'),
    @("tested-executable lib sha256=$('d' * 64)", 'log section tested executable target differs', 'another target''s line'),
    @("tested-executable ha_target sha256=$('D' * 64)", 'log section tested executable hash is malformed', 'an uppercase hash'),
    @("tested-executable ha_target sha256=$('d' * 63)", 'log section tested executable hash is malformed', 'a short hash'),
    @("$exe extra", 'log section tested executable hash is malformed', 'a trailing word'),
    @('tested-executable ha_target', 'log section tested executable is malformed', 'no hash'),
    @("tested-executable  ha_target sha256=$('d' * 64)", 'log section tested executable target differs', 'two spaces before the target'),
    @("tested-executable ha_target  sha256=$('d' * 64)", 'log section tested executable target differs', 'two spaces before the hash'),
    @("tested-executable ha_target sha256=$('d' * 64) ", 'log section tested executable hash is malformed', 'a trailing space'),
    @("tested-executable ha_target sha256=`t$('d' * 64)", 'log section tested executable hash is malformed', 'a tab'))) {
    $replacement = $change[0]
    # A valid line after a malformed one: the malformed line refuses on its own.
    if ($change[1] -cne 'log section tested executable is missing' -and $change[1] -cne 'log section has a duplicate tested executable') { $replacement = "$replacement`n${prefix}$exe" }
    $text = $logText.Replace("${prefix}$exe`n", $(if ($replacement) { "${prefix}$replacement`n" } else { '' }))
    Log-Refused $text $change[1] $change[2]
}
Refused @{} @{ Log = [byte[]]($goldenLog + [byte]0xFF) } 'log is not UTF-8' 'log: invalid UTF-8'
Refuses { Read-VLiteS8S7Log ([byte[]]::new(64MB + 1)) @('lib') } 'log size' 'log: past 64 MiB'
Refuses { Read-VLiteS8S7Log $goldenLog @() } 'log targets' 'log: no target'
Refuses { Read-VLiteS8S7Log $goldenLog @('lib', 'lib') } 'log targets' 'log: a target twice'
$read = Read-VLiteS8S7Log $goldenLog @('lib', 'ha_target')
Same (Canonical $read.executables) "[{`"sha256`":`"$('d' * 64)`",`"target`":`"ha_target`"},{`"sha256`":`"$('e' * 64)`",`"target`":`"lib`"}]" 'log: the executables, by target'
$lib = "${prefix}##[group]lib`n${prefix}test gamma::three ... ok`n${prefix}test result: ok. 1 passed; 0 failed; 0 ignored;`n${prefix}tested-executable lib sha256=$('a' * 64)`n${prefix}##[endgroup]`n"
Same (Canonical (Read-VLiteS8S7Log (Get-LogBytes ($lib + $logText)) @('lib', 'ha_target')).executables) (Canonical $read.executables) 'log: a group named exactly lib is not lib''s section'

# --- The raw run and job: P3's identity checks, and P3c's event ---------------------------------------------------
$expectation = Get-VLiteS8S7Expectation $policy 's7'
function Run-Refused([string]$Text, [string]$Rule, [string]$Label) {
    Refuses { Assert-VLiteS8S7Run $utf8.GetBytes($Text) $expectation $head 123 2 } $Rule "run: $Label"
}
Assert-VLiteS8S7Run $goldenRun $expectation $head 123 2
$run = $golden.run
foreach ($change in @(@('"id":123', '"id":124', 'raw run id'), @('"id":123', '"id":"123"', 'raw run id'), @('"id":123', '"id":123.0', 'raw run id'),
    @('"run_attempt":2', '"run_attempt":1', 'raw run attempt'), @('"head_sha":"bbbb', '"head_sha":"Bbbb', 'raw run head_sha'),
    @('"conclusion":"success"', '"conclusion":"failure"', 'raw run conclusion'), @('"conclusion":"success"', '"conclusion":null', 'raw run conclusion'),
    @('"path":".github/workflows/ci.yml"', '"path":".github/workflows/ci.yml@refs/heads/main"', 'raw run path'),
    @('"full_name":"mahpate/Vlite"', '"full_name":"mahpate/vlite"', 'raw run repository'), @('"repository":{"full_name":"mahpate/Vlite"}', '"repository":"mahpate/Vlite"', 'raw run repository'),
    @('"event":"workflow_dispatch",', '', 'raw run event'), @('"workflow_dispatch"', '"pull_request"', 'raw run event'), @('"workflow_dispatch"', '"schedule"', 'raw run event'),
    @('"workflow_dispatch"', '"pull_request_target"', 'raw run event'), @('"workflow_dispatch"', '"Push"', 'raw run event'), @('"workflow_dispatch"', '123', 'raw run event'),
    @('"workflow_dispatch"', 'null', 'raw run event'), @('"workflow_dispatch"', 'true', 'raw run event'), @('"workflow_dispatch"', '[]', 'raw run event'),
    @('"workflow_dispatch"', '{}', 'raw run event'), @('"event":', '"Event":', 'raw run event'), @('"id":123', '"ID":123', 'raw run id'),
    @('{"conclusion"', '{"id":123,"conclusion"', 'raw run JSON'))) {
    Run-Refused ($run.Replace($change[0], $change[1])) $change[2] "$($change[0]) -> $($change[1])"
}
Run-Refused ([string][char]0xFEFF + $run) 'raw run JSON' 'a BOM'
foreach ($codepoint in 0x200B, 0xFEFF) {
    Run-Refused ($run.Replace('"workflow_dispatch"', ('"workflow_dispatch' + [char]$codepoint + '"'))) 'raw run event' 'zero-width event alias'
}
Run-Refused '[1]' 'raw run JSON' 'not an object'
Refuses { Assert-VLiteS8S7Run ([byte[]]::new(0)) $expectation $head 123 2 } 'raw run size' 'run: empty'
Refuses { Assert-VLiteS8S7Run ([byte[]]::new(1MB + 1)) $expectation $head 123 2 } 'raw run size' 'run: past 1 MiB'
Assert-VLiteS8S7Job $goldenJob $expectation $head 123 2 456
foreach ($change in @(@('"id":456', '"id":457', 'raw job id'), @('"run_id":123', '"run_id":124', 'raw job run_id'), @('"run_attempt":2', '"run_attempt":3', 'raw job attempt'),
    @('"head_sha":"bbbb', '"head_sha":"cbbb', 'raw job head_sha'), @('"name":"ha-azurite"', '"name":"ha-azurite "', 'raw job name'),
    @('"conclusion":"success"', '"conclusion":"skipped"', 'raw job conclusion'), @('"run_id":123', '"Run_id":123', 'raw job run_id'))) {
    Refuses { Assert-VLiteS8S7Job $utf8.GetBytes($golden.job.Replace($change[0], $change[1])) $expectation $head 123 2 456 } $change[2] "job: $($change[0]) -> $($change[1])"
}
# Through the producer, before anything is retained: the head commit binds the run and job.
Refused @{ HeadSha = 'a' * 40 } @{} 'raw run head_sha' 'producer: another candidate'
Refused @{} @{ Run = $utf8.GetBytes($run.Replace('"workflow_dispatch"', '"pull_request"')) } 'raw run event' 'producer: a pull_request run'
Refused @{} @{ Job = $utf8.GetBytes($golden.job.Replace('"conclusion":"success"', '"conclusion":"failure"')) } 'raw job conclusion' 'producer: a failed job'

# --- The producer's other inputs ------------------------------------------------------------------------------
foreach ($bad in @(('B' * 40), ('b' * 39), ('b' * 64), '')) { Refused @{ HeadSha = $bad } @{} 'head commit' "producer: head '$bad'" }
foreach ($bad in @(0, -1, 9007199254740992, 'x', 1.5)) { Refused @{ RunId = $bad } @{} 'run id' "producer: run id $bad" }
Refused @{ Attempt = 0 } @{} 'attempt' 'producer: attempt 0'
Refused @{ Sender = $null } @{} 'sender and publishers are required' 'producer: no sender'
Refused @{ Publish = $null } @{} 'sender and publishers are required' 'producer: no publisher'
Refused @{ PublishLog = $null } @{} 'sender and publishers are required' 'producer: no log publisher'
foreach ($resolver in @({ throw 'no' }, { 'C' * 40 }, { 'c' * 64 }, { 'c' * 40; 'c' * 40 }, { })) {
    Refused @{ Resolver = $resolver } @{} 'workflow blob' "producer: resolver $resolver"
}
foreach ($clock in @({ 0 }, { -1 }, { [long]9007199254740992 }, { 1796400000000.5 }, { '1796400000000' }, { 1; 2 }, { throw 'no clock' })) {
    Refused @{ Clock = $clock } @{} 'capture time' "producer: clock $clock"
}
# W2 lists every case of a required section, so a long log can make W2 pass P3's 1 MiB bound: it refuses before any retention.
$extraCases = @(foreach ($index in 0..299) { "${prefix}test case_$('{0:000}' -f $index)_$('x' * 4000) ... ok`n" }) -join ''
$manyLog = $logText.Replace("test beta ... ok`n", "test beta ... ok`n$extraCases").Replace('2 passed;', '302 passed;')
Refused @{} @{ Log = (Get-LogBytes $manyLog) } 'result exceeds its bound' 'producer: a W2 past 1 MiB'
# A publisher's answer is the ETag: one printable string of at most 128 characters. Its own refusal is carried.
foreach ($answer in @('', 'etag 1', ('x' * 129), $null, 42)) {
    $value = $answer
    $publisher = New-Publisher @(,$value)
    Refuses { Invoke-Producer @{ Publish = $publisher.Publish } } 'retention revision' "publish: answer '$answer'"
}
$publisher = New-Publisher @(,{ 'etag-1'; 'etag-2' })
Refuses { Invoke-Producer @{ Publish = $publisher.Publish } } 'run publish' 'publish: two answers'
$publisher = New-Publisher @(,{ throw 's8_evidence_refused: conflict' })
Refuses { Invoke-Producer @{ Publish = $publisher.Publish } } 'run publish (s8_evidence_refused: conflict)' 'publish: the store''s refusal is carried'
$publisher = New-Publisher @(,{ throw "Bearer secret-token`r`nmore" })
Same (Get-Refusal { Invoke-Producer @{ Publish = $publisher.Publish } }) 's8_s7_refused: run publish' 'publish: any other failure is reported without its message'
$publisher = New-Publisher @(,{ throw 's8_evidence_refused: unavailable' })
Refuses { Invoke-Producer @{ PublishLog = $publisher.Publish } } 'log publish (s8_evidence_refused: unavailable)' 'publish: the log publisher refuses'
$publisher = New-Publisher @('etag-1', 'etag-1', { throw 's8_evidence_refused: size' })
Refuses { Invoke-Producer @{ Publish = $publisher.Publish } } 'result publish (s8_evidence_refused: size)' 'publish: W2 itself refuses'
foreach ($bad in @(('x' * 4097), ("tab`t"), $true, $null, 1.5, [long]-1, [long]9007199254740992, ([ordered]@{ ('k' + [char]0xE9) = 1 }))) {
    $value = $bad
    Refuses { Assert-VLiteS8S7Profile ([ordered]@{ key = @($value) }) } 'result profile' "profile: $bad"
}
Assert-VLiteS8S7Profile ([ordered]@{ a = @('', ('x' * 4096), [long]9007199254740991, 0, [ordered]@{ b = @() }) })
Refuses { New-VLiteS8S7Ref ([byte[]]::new(0)) 'text/plain' 'etag-1' } 'artifact is empty' 'ref: an empty artifact'

# --- The default resolver reads this checkout's objects -----------------------------------------------------------
$git = New-VLiteS8S7GitResolver $root
$commit = (& git -C $root rev-parse HEAD).Trim()
$blob = (& git -C $root rev-parse "${commit}:.github/workflows/ci.yml").Trim()
Same (& $git $commit '.github/workflows/ci.yml') $blob 'resolver: the workflow file''s blob at the commit'
foreach ($path in @('.github/workflows', '.github/workflows/absent.yml')) {
    Assert ((Get-Refusal { & $git $commit $path }).Length -gt 0) "resolver: '$path' is not a blob"
}
Assert ((Get-Refusal { & $git ('0' * 40) '.github/workflows/ci.yml' }).Length -gt 0) 'resolver: an unknown commit'

# --- L1-F2: the resolver reads this checkout's objects, whatever GIT_* variable the harness inherited ---------------
# A foreign repository's commit has its own workflow file. A variable that would lend git the foreign repository or
# its objects must neither resolve the foreign commit nor lose this checkout's. Every case is recorded before the one
# assertion, so a run against the pre-change module lists each one it fails.
$l1Saved = @{}
foreach ($entry in @([Environment]::GetEnvironmentVariables('Process').GetEnumerator())) {
    $name = [string]$entry.Key
    if ($name.ToUpperInvariant().StartsWith('GIT_', [StringComparison]::Ordinal)) { $l1Saved[$name] = [string]$entry.Value }
}
foreach ($name in @($l1Saved.Keys)) { [Environment]::SetEnvironmentVariable($name, [NullString]::Value, 'Process') }
$l1Foreign = Join-Path ([IO.Path]::GetTempPath()) ('vlite-s8-s7-foreign-' + [guid]::NewGuid().ToString('N'))
try {
    $null = & git -c init.defaultBranch=foreign init -q $l1Foreign
    $null = [IO.Directory]::CreateDirectory((Join-Path $l1Foreign '.github\workflows'))
    [IO.File]::WriteAllText((Join-Path $l1Foreign '.github\workflows\ci.yml'), "name: foreign`n")
    $null = & git -C $l1Foreign -c core.autocrlf=false add -A
    $null = & git -C $l1Foreign -c user.name=s8 -c user.email=s8@example.invalid -c commit.gpgsign=false -c "core.hooksPath=$l1Foreign/no-hooks" commit -q --no-verify -m foreign
    $l1Commit = ([string](& git -C $l1Foreign rev-parse HEAD)).Trim()
    Assert ($l1Commit -cmatch '\A[0-9a-f]{40}\z' -and -not [string]::Equals($l1Commit, $commit, [StringComparison]::Ordinal)) 'L1-F2: the foreign fixture has a commit of its own'
    $l1ForeignGit = Join-Path $l1Foreign '.git'
    $l1Objects = Join-Path $l1ForeignGit 'objects'
    $l1Cases = [ordered]@{
        'GIT_DIR' = @{ GIT_DIR = $l1ForeignGit }
        'GIT_DIR with GIT_WORK_TREE' = @{ GIT_DIR = $l1ForeignGit; GIT_WORK_TREE = $l1Foreign }
        'GIT_OBJECT_DIRECTORY' = @{ GIT_OBJECT_DIRECTORY = $l1Objects }
        'GIT_ALTERNATE_OBJECT_DIRECTORIES' = @{ GIT_ALTERNATE_OBJECT_DIRECTORIES = $l1Objects }
    }
    if ([int][Environment]::OSVersion.Platform -eq [int][PlatformID]::Win32NT) { $l1Cases['git_dir, in lower case'] = @{ git_dir = $l1ForeignGit } }
    $l1Failures = [Collections.Generic.List[string]]::new()
    foreach ($case in $l1Cases.Keys) {
        $set = $l1Cases[$case]
        foreach ($name in $set.Keys) { [Environment]::SetEnvironmentVariable($name, $set[$name], 'Process') }
        try {
            $mine = Get-Refusal { $script:L1Mine = [string](& $git $commit '.github/workflows/ci.yml') }
            $theirs = Get-Refusal { $script:L1Theirs = [string](& $git $l1Commit '.github/workflows/ci.yml') }
        } finally { foreach ($name in $set.Keys) { [Environment]::SetEnvironmentVariable($name, [NullString]::Value, 'Process') } }
        if ($mine.Length -gt 0 -or -not [string]::Equals($script:L1Mine, $blob, [StringComparison]::Ordinal)) {
            $l1Failures.Add("${case}: this checkout's commit gives '$mine$($script:L1Mine)'")
        }
        if ($theirs.Length -eq 0) { $l1Failures.Add("${case}: the foreign commit resolves to $($script:L1Theirs)") }
        $script:L1Mine = $null
        $script:L1Theirs = $null
    }
    Assert ($l1Failures.Count -eq 0) "L1-F2: $($l1Failures -join '; ')"
} finally {
    foreach ($name in @($l1Saved.Keys)) { [Environment]::SetEnvironmentVariable($name, $l1Saved[$name], 'Process') }
    if ([IO.Directory]::Exists($l1Foreign)) {
        foreach ($file in [IO.Directory]::EnumerateFiles($l1Foreign, '*', [IO.SearchOption]::AllDirectories)) {
            [IO.File]::SetAttributes($file, [IO.FileAttributes]::Normal)
        }
        [IO.Directory]::Delete($l1Foreign, $true)
    }
}

Exit-VLiteS8AzGuard $azGuard
Write-Output "s8-s7-provenance: $script:Checks checks passed"
