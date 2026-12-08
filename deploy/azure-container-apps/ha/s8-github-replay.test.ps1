#Requires -Version 5.1
# DD-009 S8 GitHub replay (batch 74; dd009-s8-run-composition.md sections 2.2 to 2.5): the capture written by the
# producers themselves over a fake GitHub, read back, and replayed to the same producers, offline, on a private run
# folder outside any checkout. -Mutation <name> runs the suite against one mutant; -Mutants runs every mutant in its own
# process of this shell.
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
$modulePath = Join-Path $PSScriptRoot 's8-github-replay.ps1'
# name -> exact text, found once in the module, and its replacement.
$mutantTable = [ordered]@{
    control = @('DD-009 S8 GitHub replay (batch 74;', 'DD-009 S8 GitHub replay (comment-only control; batch 74;')
    keyAnonymity = @('return "$Step`n$mark`n$Url"', 'return "$Step`n$Url"')
    keyStep = @('return "$Step`n$mark`n$Url"', 'return "$mark`n$Url"')
    replayOrdinal = @('$index = [Collections.Generic.Dictionary[string, object]]::new([StringComparer]::Ordinal)', '$index = [Collections.Generic.Dictionary[string, object]]::new([StringComparer]::InvariantCulture)')
    replayListed = @('if (-not $state.Index.ContainsKey($key)) {', 'if ($false) {')
    replayMaxBytes = @("if ([long]`$exchange['maxBytes'] -ne `$MaxBytes) {`r`n            `$state.Refusals.Add('max bytes')", "if (`$false) {`r`n            `$state.Refusals.Add('max bytes')")
    answerCopy = @("Body = [byte[]]`$Exchange['body'].Clone()", "Body = [byte[]]`$Exchange['body']")
    unusedCheck = @("`$Replay['Served'].Count -ne [int]`$Replay['Total']) {", "`$false) {")
    recorderMemo = @('if ($state.Index.ContainsKey($key)) {', 'if ($false) {')
    membersOrdinal = @('$known = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)', '$known = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)')
    canonical = @('$null -eq $canonical -or -not [string]::Equals($canonical, $text, [StringComparison]::Ordinal)) {', '$null -eq $canonical) {')
    anonymousRule = @("[bool]`$item['anonymous'] -ne [bool][string]::Equals(`$step, 'log', [StringComparison]::Ordinal) -or", '$false -or')
    jsonType = @("[Array]::IndexOf([string[]]`$script:VLiteS8GitHubJsonSteps, `$step) -ge 0 -and `$types.Length -ne 1", '$false')
    location = @("(`$redirect -and (`$locations.Length -ne 1 -or -not (Test-VLiteS8GitHubReplayUrl `$locations[0]))))", '($false))')
    repeated = @("if (-not `$keys.Add((Get-VLiteS8GitHubReplayKey `$item['url'] `$step `$item['anonymous']))) {", 'if ($false) {')
    runMatch = @("[long]`$document['runId'] -ne [long]`$Ci.runId -or", '$false -or')
    headMatch = @("-not [string]::Equals(`$document['headSha'], `$HeadSha, [StringComparison]::Ordinal)) { Stop-VLiteS8GitHubReplay 'capture is not the candidate''s' }", "`$false) { Stop-VLiteS8GitHubReplay 'capture is not the candidate''s' }")
    bodyName = @("-not [string]::Equals(`$body['path'], (Get-VLiteS8GitHubBodyName `$sha), [StringComparison]::Ordinal) -or", '$false -or')
    bodyHash = @("-not [string]::Equals((Get-VLiteS8Sha256 `$content), `$body.sha256, [StringComparison]::Ordinal)) {", '$false) {')
    bodyLength = @('if ([long]$content.LongLength -ne [long]$body.length) {', 'if ($false) {')
    pinnedRecord = @("if (-not `$same -or `$Record -isnot [Collections.IDictionary]) { Stop-VLiteS8GitHubReplay 'ciEvidence capture' }", '')
    policyRepository = @("    Assert-VLiteS8GitHubPolicyRepository `$Policy `$ci.repository`r`n", "`r`n")
    precheckHead = @("-not [string]::Equals(`$Capture['headSha'], `$CandidateSha, [StringComparison]::Ordinal)) { Stop-VLiteS8GitHubReplay 'capture is not the candidate''s' }", "`$false) { Stop-VLiteS8GitHubReplay 'capture is not the candidate''s' }")
    precheckHint = @('$message += " (replay: $($replay.Refusals[0]))"', '$null = 0')
    replayClock = @('$captured = [long]$Capture[''capturedUnixMs'']', '$captured = [long]1')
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
    if ($failures.Count -gt 0) { throw ("s8-github-replay mutants: " + ($failures -join '; ')) }
    Exit-VLiteS8AzGuard $azGuard
    Write-Output "s8-github-replay mutants: $($mutantTable.Count - 1) killed, the control survives"
    return
}
if ($Mutation) {
    if (-not $mutantTable.Contains($Mutation)) { throw "Unknown mutant $Mutation" }
    $source = [IO.File]::ReadAllText($modulePath)
    $pair = @([string]$mutantTable[$Mutation][0], [string]$mutantTable[$Mutation][1])
    $at = $source.IndexOf($pair[0], [StringComparison]::Ordinal)
    if ($at -lt 0) {
        # The checkout's line endings: the anchor with LF, then with CRLF.
        $pair = @($pair[0].Replace("`r`n", "`n"), $pair[1].Replace("`r`n", "`n"))
        $at = $source.IndexOf($pair[0], [StringComparison]::Ordinal)
        if ($at -lt 0) {
            $pair = @($pair[0].Replace("`n", "`r`n"), $pair[1].Replace("`n", "`r`n"))
            $at = $source.IndexOf($pair[0], [StringComparison]::Ordinal)
        }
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
    Same (Get-Refusal $Action) "s8_github_replay_refused: $Rule" "$Label refuses"
}
function Canonical($Value) { return (ConvertTo-VLiteS8C4Canonical $Value) }

# --- Fixtures: the producers' fake GitHub (s8-d9-prerequisites.test.ps1's), with W2's own s7 job --------------------
$golden = (ConvertFrom-VLiteS8Json ([IO.File]::ReadAllText((Join-Path $root 'src\server\tenant_provisioning\d9_readers\s7_vectors.json')))).w2
$goldenRun = $utf8.GetBytes($golden.run)
$head = 'b' * 40
$prefix = '2026-12-04T12:34:56.1234567Z '
$api = 'https://api.github.com/repos/mahpate/Vlite/actions'
$jobNames = [ordered]@{ 's2-c' = 'ha-s2-c'; 's3-b2' = 'ha-s3-b2'; 'cr-s4-1' = 'ha-cr-s4-1'; 's7' = 'ha-azurite' }
$jobIds = @{ 'ha-s2-c' = 461; 'ha-s3-b2' = 462; 'ha-cr-s4-1' = 463; 'ha-azurite' = 456 }
$protocols = [ordered]@{ 's2-c' = 'vlite.s2-c/1'; 's3-b2' = 'vlite.s3-b2/1'; 'cr-s4-1' = 'vlite.cr-s4-1/1' }
$fixtureCases = @{ 's2-c' = @(@('lib', 'capacity::a_one'), @('server_writer_authority_cli', 'b_cli')); 's3-b2' = @(,@('lib', 'backup::c_three'))
    'cr-s4-1' = @(,@('lib', 'reader::d_four')); 's7' = @(,@('ha_target', 'alpha::one')) }
$residualNames = [ordered]@{ 's2-c' = @('Fresh capacity', 'Seed preflight', 'F11', 'F3', 'RS7-F01-partial'); 's3-b2' = @('RS7-B06-spool', 'D6')
    'cr-s4-1' = @('ReaderEnrollment', "K3's production adapters", 'K4/K5/K6', 'K2-M9', 'Production reader evidence') }
function New-Policy([string]$Repository = 'mahpate/Vlite') {
    $capabilities = @(foreach ($kind in $protocols.Keys) {
        [ordered]@{ job_name = $jobNames[$kind]; kind = $kind; protocol = $protocols[$kind]
            residuals = @(foreach ($name in $residualNames[$kind]) { "${name}: a fixture residual." })
            required_cases = @(foreach ($pair in $fixtureCases[$kind]) { [ordered]@{ case = $pair[1]; target = $pair[0] } }) } })
    $policy = [ordered]@{ capabilities = $capabilities; repository = $Repository
        s7 = [ordered]@{ job_name = 'ha-azurite'; required_cases = @([ordered]@{ case = 'alpha::one'; target = 'ha_target' }); workflow_path = '.github/workflows/ci.yml' }
        schema = 'vlite.s8-acceptor-policy/1'; status = 'draft' }
    return ,($ascii.GetBytes((Canonical $policy)))
}
$policy = New-Policy
function New-Log([object[]]$Pairs, [string]$Digit) {
    $targets = [Collections.Generic.List[string]]::new()
    foreach ($pair in $Pairs) { if (-not $targets.Contains($pair[0])) { $targets.Add($pair[0]) } }
    $text = [Text.StringBuilder]::new()
    foreach ($target in $targets) {
        $cases = @(foreach ($pair in $Pairs) { if ([string]::Equals($pair[0], $target, [StringComparison]::Ordinal)) { $pair[1] } })
        $group = $target
        if ([string]::Equals($target, 'lib', [StringComparison]::Ordinal)) { $group = "lib ($($cases.Count) named tests)" }
        $null = $text.Append("${prefix}##[group]$group`n")
        foreach ($case in $cases) { $null = $text.Append("${prefix}test $case ... ok`n") }
        $null = $text.Append("${prefix}test result: ok. $($cases.Count) passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.1s`n")
        $null = $text.Append("${prefix}tested-executable $target sha256=$($Digit * 64)`n${prefix}##[endgroup]`n")
    }
    return $text.ToString()
}
function New-GitHub([hashtable]$Jobs = @{}) {
    # Attempt 2 of run 123: its job list holds the four W1b jobs, each with its object, log redirect and log.
    $state = @{ Run = $goldenRun; Calls = [Collections.Generic.List[string]]::new(); Jobs = @{}; Logs = @{} }
    $digit = 1
    foreach ($kind in $jobNames.Keys) {
        $name = $jobNames[$kind]
        $id = [string]$jobIds[$name]
        $job = $golden.job.Replace('"id":456', "`"id`":$id").Replace('"ha-azurite"', "`"$name`"")
        if ($Jobs.ContainsKey($kind)) { $job = $Jobs[$kind] }
        $state.Jobs[$id] = $utf8.GetBytes($job)
        $state.Logs[$id] = $utf8.GetBytes((New-Log $fixtureCases[$kind] ([string]$digit)))
        $digit++
    }
    $state.Send = {
        param([string]$Url, [long]$MaxBytes, [string]$Step, [bool]$Anonymous = $false)
        $state.Calls.Add("$Step $Url $Anonymous")
        $runRoot = 'https://api.github.com/repos/mahpate/Vlite/actions/runs/123/attempts/2'
        $json = @{ 'Content-Type' = [string[]]@('application/json; charset=utf-8') }
        $jobUrl = [regex]::Match($Url, '\Ahttps://api\.github\.com/repos/mahpate/Vlite/actions/jobs/([0-9]+)(/logs)?\z')
        if ([string]::Equals($Step, 'jobs', [StringComparison]::Ordinal) -and [string]::Equals($Url, "$runRoot/jobs?per_page=100&page=1", [StringComparison]::Ordinal)) {
            $body = '{"total_count":5,"jobs":[{"id":455,"name":"lint"},{"id":456,"name":"ha-azurite"},{"id":461,"name":"ha-s2-c"},{"id":462,"name":"ha-s3-b2"},{"id":463,"name":"ha-cr-s4-1"}]}'
            return @{ StatusCode = 200; Body = $utf8.GetBytes($body); Headers = $json }
        }
        if ([string]::Equals($Step, 'run', [StringComparison]::Ordinal) -and [string]::Equals($Url, $runRoot, [StringComparison]::Ordinal)) {
            return @{ StatusCode = 200; Body = [byte[]]$state.Run.Clone(); Headers = $json }
        }
        if ([string]::Equals($Step, 'job', [StringComparison]::Ordinal) -and $jobUrl.Success -and -not $jobUrl.Groups[2].Success) {
            return @{ StatusCode = 200; Body = [byte[]]$state.Jobs[$jobUrl.Groups[1].Value].Clone(); Headers = $json }
        }
        if ([string]::Equals($Step, 'log redirect', [StringComparison]::Ordinal) -and $jobUrl.Success -and $jobUrl.Groups[2].Success) {
            return @{ StatusCode = 302; Body = [byte[]]::new(0); Headers = @{ Location = [string[]]@("https://results-receiver.actions.githubusercontent.com/logs/job-$($jobUrl.Groups[1].Value).txt?sig=fixture") } }
        }
        $logUrl = [regex]::Match($Url, '\Ahttps://results-receiver\.actions\.githubusercontent\.com/logs/job-([0-9]+)\.txt\?sig=fixture\z')
        if ([string]::Equals($Step, 'log', [StringComparison]::Ordinal) -and $logUrl.Success -and $Anonymous) {
            return @{ StatusCode = 200; Body = [byte[]]$state.Logs[$logUrl.Groups[1].Value].Clone(); Headers = @{ 'Content-Type' = [string[]]@('text/plain') } }
        }
        return @{ StatusCode = 404; Body = [byte[]]::new(0); Headers = $json }
    }.GetNewClosure()
    return $state
}
function New-Publisher {
    $state = @{ Calls = [Collections.Generic.List[string]]::new() }
    $state.Publish = { param([string]$Name, [byte[]]$Bytes, [string]$MediaType) $state.Calls.Add("$Name $MediaType $(Get-VLiteS8Sha256 $Bytes)"); return '"0x8DD1"' }.GetNewClosure()
    return $state
}
$resolver = { param($Commit, $Path) 'c' * 40 }
$capturedAt = [DateTime]::new(2026, 12, 7, 12, 0, 0, [DateTimeKind]::Utc)
$capturedMs = [long][DateTimeOffset]::new($capturedAt).ToUnixTimeMilliseconds()
$ci = [ordered]@{ repository = 'mahpate/Vlite'; runId = 123; attempt = 2 }
$parent = Join-Path ([IO.Path]::GetTempPath()) ('s8-replay-' + [guid]::NewGuid().ToString('N'))
$null = New-Item -ItemType Directory -Path $parent
try {
$evidenceRoot = New-VLiteS8EvidenceRoot -Parent $parent -Name 'evidence'
function New-RunFolder([string]$RunId) { return (New-VLiteS8EvidenceDirectory -Root $evidenceRoot -RunId $RunId) }
function Invoke-Capture([string]$Folder, $GitHub, [hashtable]$Changes = @{}) {
    $parameters = @{ Inputs = [ordered]@{ candidateSha = $head; ciEvidence = $ci }; InputRoot = $Folder; Policy = $policy; Send = $GitHub.Send
        Clock = { $capturedAt }.GetNewClosure(); Resolver = $resolver }
    foreach ($key in $Changes.Keys) { $parameters[$key] = $Changes[$key] }
    return (Invoke-VLiteS8GitHubCaptureRun @parameters)
}
function Get-Pinned($Pin) { $pinned = [ordered]@{}; foreach ($key in $ci.Keys) { $pinned[$key] = $ci[$key] }; $pinned.capture = $Pin; return $pinned }

# --- 1. The capture: the producers' own requests, each answered once, written create-only -------------------------
$gitHub = New-GitHub
$folder = New-RunFolder '0123456789ab'
$pin = Invoke-Capture $folder $gitHub
Assert ($pin -is [Collections.IDictionary] -and [IO.File]::Exists((Join-Path $folder 'github-capture.json'))) 'the capture returns its record, with its document written'
Same (Canonical $pin) (Canonical ([ordered]@{ path = 'github-capture.json'; sha256 = (Get-VLiteS8Sha256 ([IO.File]::ReadAllBytes((Join-Path $folder 'github-capture.json')))) })) 'the capture returns its document''s path and SHA-256'
$kinds = @('s2-c', 's3-b2', 'cr-s4-1', 's7')
$expectedCalls = @("jobs $api/runs/123/attempts/2/jobs?per_page=100&page=1 False", "run $api/runs/123/attempts/2 False") + @(foreach ($kind in $kinds) {
    $id = $jobIds[$jobNames[$kind]]
    "job $api/jobs/$id False"; "log redirect $api/jobs/$id/logs False"; "log https://results-receiver.actions.githubusercontent.com/logs/job-$id.txt?sig=fixture True" })
Same ($gitHub.Calls -join '|') ($expectedCalls -join '|') 'GitHub answers each request once: W3''s kinds then W2''s s7, the jobs page and the run asked again from the recorder'
$documentBytes = [IO.File]::ReadAllBytes((Join-Path $folder 'github-capture.json'))
$document = ConvertFrom-VLiteS8Json $ascii.GetString($documentBytes)
Same $ascii.GetString($documentBytes) (Canonical $document) 'the document is canonical in C4''s profile'
Same "$($document.schema) $($document.repository) $($document.runId) $($document.attempt) $($document.headSha) $($document.capturedUnixMs)" "vlite.s8-github-capture/1 mahpate/Vlite 123 2 $head $capturedMs" 'the document names the run attempt, the candidate and the capture time'
Same (@($document.exchanges | ForEach-Object { "$($_.step) $($_.url) $($_.anonymous)" }) -join '|') ($expectedCalls -join '|') 'the exchanges are the requests, in first-request order'
$redirect = $document.exchanges[3]
Same "$($redirect.status) $($redirect.maxBytes) $(@($redirect.contentType).Count) $(@($redirect.location) -join ',') $($redirect.body.length)" '302 1048576 0 https://results-receiver.actions.githubusercontent.com/logs/job-461.txt?sig=fixture 0' 'the redirect keeps its status, bound and one Location, and no Content-Type'
$logExchange = $document.exchanges[4]
Same "$($logExchange.status) $($logExchange.maxBytes) $(@($logExchange.contentType) -join ',') $(@($logExchange.location).Count)" '200 67108864 text/plain 0' 'the log keeps its bound and its Content-Type'
$files = [string[]]@(Get-ChildItem -LiteralPath $folder -File | ForEach-Object { $_.Name })
[Array]::Sort($files, [StringComparer]::Ordinal)
$bodyNames = [string[]]@($document.exchanges | ForEach-Object { $_.body.path } | Select-Object -Unique)
Assert ($files.Count -eq $bodyNames.Count + 1 -and $bodyNames.Count -eq 11) "one file per distinct body (11: the jobs page, the run, four jobs, one empty redirect body, four logs) and the document (got $($files -join ','))"
foreach ($exchange in $document.exchanges) {
    $bytes = [IO.File]::ReadAllBytes((Join-Path $folder $exchange.body.path))
    Same "$(Get-VLiteS8Sha256 $bytes) $($bytes.Length)" "$($exchange.body.sha256) $($exchange.body.length)" "the body of $($exchange.step) $($exchange.url) is its file"
}
$again = Get-Refusal { Invoke-Capture $folder (New-GitHub) }
Same $again 's8_evidence_dir_refused: exists' 'a second capture into the same folder never replaces the first'

# --- 2. Read back and replayed: the producers judge the same bytes and produce the same records ------------------
$pinned = Get-Pinned $pin
$capture = Read-VLiteS8GitHubCapture -InputRoot $folder -Record $pin -CiEvidence $pinned -CandidateSha $head
Same "$($capture.sha256) $(@($capture.exchanges).Count)" "$($pin.sha256) 14" 'the capture reads back with its 14 exchanges'
Assert ($capture.exchanges[0].body -is [byte[]] -and $capture.exchanges[0].contentType -is [string[]] -and $capture.exchanges[3].location -is [string[]]) 'each exchange carries its bytes and its header lists'
$capture2 = Read-VLiteS8GitHubCapture -InputRoot $folder -Record $null -CiEvidence $pinned -CandidateSha $head
Same $capture2.sha256 $pin.sha256 'without Record, ciEvidence.capture is read'
$directJson = New-Publisher; $directLog = New-Publisher
$direct = Invoke-VLiteS8GitHubProducers -Sender (New-GitHub).Send -Policy $policy -HeadSha $head -RunId 123 -Attempt 2 -Publish $directJson.Publish `
    -PublishLog $directLog.Publish -Resolver $resolver -Clock ({ $capturedMs }.GetNewClosure())
$replayJson = New-Publisher; $replayLog = New-Publisher
$replay = New-VLiteS8GitHubReplaySender $capture
$replayed = Invoke-VLiteS8GitHubReplayProducers $capture $replay $policy $replayJson.Publish $replayLog.Publish $resolver
Same (Canonical $replayed.prerequisites) (Canonical $direct.prerequisites) 'the replay''s prerequisites are the live run''s'
Same (Canonical $replayed.s7) (Canonical $direct.s7) 'the replay''s S7Evidence is the live run''s'
Same (($replayJson.Calls + $replayLog.Calls) -join '|') (($directJson.Calls + $directLog.Calls) -join '|') 'the replay retains exactly the live run''s objects'
Same "$($replay.Served.Count) $($replay.Total) $($replay.Refusals.Count)" '14 14 0' 'every exchange served, none refused'
$null = Test-VLiteS8RunCiEvidence -Capture $capture -Policy $policy -CandidateSha $head -Resolver $resolver
Assert $true 'the pre-check admits the capture'

# --- 3. The replay sender: exactly the capture's requests, ordinally, each answer a copy ------------------------
$jobsUrl = "$api/runs/123/attempts/2/jobs?per_page=100&page=1"
$logUrl = 'https://results-receiver.actions.githubusercontent.com/logs/job-461.txt?sig=fixture'
function Invoke-Replay($Replay, [string]$Url, [long]$MaxBytes, [string]$Step, [bool]$Anonymous) { return (& $Replay.Send $Url $MaxBytes $Step $Anonymous) }
$replay = New-VLiteS8GitHubReplaySender $capture
$answer = Invoke-Replay $replay $jobsUrl 1048576 'jobs' $false
Assert ($answer -is [hashtable] -and $answer.Body -is [byte[]] -and $answer.Headers -is [hashtable] -and $answer.StatusCode -eq 200) 'an answer is the hashtable Invoke-VLiteS8GitHubCapture requires'
Same (@($answer.Headers.Keys) -join ',') 'Content-Type' 'a JSON answer carries its Content-Type and no Location'
$answer.Body[0] = 0x58; $answer.Headers['Content-Type'][0] = 'text/html'
$again = Invoke-Replay $replay $jobsUrl 1048576 'jobs' $false
Same "$([char]$again.Body[0]) $($again.Headers['Content-Type'][0])" '{ application/json; charset=utf-8' 'a caller that edits an answer changes nothing kept'
$redirectAnswer = Invoke-Replay $replay "$api/jobs/461/logs" 1048576 'log redirect' $false
Same "$($redirectAnswer.StatusCode) $(@($redirectAnswer.Headers.Keys) -join ',') $($redirectAnswer.Body.Length)" '302 Location 0' 'the redirect answers 302 with its Location alone'
foreach ($case in @(
        @("$jobsUrl ", 1048576, 'jobs', $false, 'unlisted request', 'a URL with a trailing space'),
        @(("$api/runs/123/attempts/2/jobs?per_page=100" + [char]0x00AD + '&page=1'), 1048576, 'jobs', $false, 'unlisted request', 'a URL with U+00AD'),
        @(("$api/runs/123/attempts/2/jobs?per_page=100" + [char]0x200B + '&page=1'), 1048576, 'jobs', $false, 'unlisted request', 'a URL with U+200B'),
        @($jobsUrl.ToUpperInvariant(), 1048576, 'jobs', $false, 'unlisted request', 'the URL in another case'),
        @($jobsUrl, 1048576, 'run', $false, 'unlisted request', 'the URL under another step'),
        @($jobsUrl, 1048576, 'Jobs', $false, 'unlisted request', 'the step in another case'),
        @($jobsUrl, 1048576, 'jobs', $true, 'unlisted request', 'the jobs page asked anonymously'),
        @($logUrl, 67108864, 'log', $false, 'unlisted request', 'the log asked with credentials'),
        @($jobsUrl, 1048577, 'jobs', $false, 'max bytes', 'another bound'),
        @($logUrl, 1048576, 'log', $true, 'max bytes', 'the log under a smaller bound'))) {
    $before = $replay.Refusals.Count
    Refuses { Invoke-Replay $replay $case[0] $case[1] $case[2] $case[3] } $case[4] $case[5]
    Same "$($replay.Refusals.Count) $($replay.Refusals[$before])" "$($before + 1) $($case[4])" "$($case[5]): the replay keeps its rule"
}
Refuses { Assert-VLiteS8GitHubReplayUsed $replay } 'unused exchange' 'a replay that served 2 of 14 exchanges'
Same $replay.Refusals[$replay.Refusals.Count - 1] 'unused exchange' 'the unused exchange is kept as a refusal'
foreach ($bad in @($null, @{}, @{ exchanges = @() }, @{ exchanges = @(@{ url = $jobsUrl }) })) { Refuses { New-VLiteS8GitHubReplaySender $bad } 'capture' 'a malformed capture' }
$twice = [ordered]@{ exchanges = @($capture.exchanges[0], $capture.exchanges[0]) }
Refuses { New-VLiteS8GitHubReplaySender $twice } 'capture has a repeated request' 'a capture with one request twice'

# --- 4. The recorder: the first live answer of each request, its bytes and headers kept -------------------------
$live = New-GitHub
$recorder = New-VLiteS8GitHubRecorder $live.Send
$first = & $recorder.Send $jobsUrl 1048576 'jobs' $false
$second = & $recorder.Send $jobsUrl 1048576 'jobs' $false
Same "$($live.Calls.Count) $($recorder.Exchanges.Count) $(Get-VLiteS8Sha256 $first.Body) $(Get-VLiteS8Sha256 $second.Body)" "1 1 $(Get-VLiteS8Sha256 $first.Body) $(Get-VLiteS8Sha256 $first.Body)" 'a request asked again is answered from the first answer'
$first.Body[0] = 0x58
Same ([char]$recorder.Exchanges[0].body[0]) '{' 'a producer that edits an answer changes nothing kept'
Same (Get-Refusal { & $recorder.Send $jobsUrl 1048577 'jobs' $false }) 's8_github_replay_refused: max bytes' 'a request asked again with another bound refuses'
$null = & $recorder.Send "$api/jobs/461/logs" 1048576 'log redirect' $false
Same (Canonical ([ordered]@{ c = [object[]]$recorder.Exchanges[1].contentType; l = [object[]]$recorder.Exchanges[1].location })) '{"c":[],"l":["https://results-receiver.actions.githubusercontent.com/logs/job-461.txt?sig=fixture"]}' 'the recorder keeps the redirect''s Location'
foreach ($case in @(@({ param($u, $m, $s, $a) 'text' }, 'a sender that answers text'), @({ param($u, $m, $s, $a) @{ StatusCode = 200; Body = [byte[]]::new(9); Headers = @{} } }, 'a body over its bound'),
        @({ param($u, $m, $s, $a) @{ StatusCode = '200'; Body = [byte[]]::new(1); Headers = @{} } }, 'a status as text'),
        @({ param($u, $m, $s, $a) @{ StatusCode = 200; Body = [byte[]]::new(1); Headers = @{ 'Content-Type' = @(7) } } }, 'a header value that is not text'))) {
    $bad = New-VLiteS8GitHubRecorder $case[0]
    Refuses { & $bad.Send $jobsUrl 8 'jobs' $false } 'answer' $case[1]
    Same $bad.Exchanges.Count 0 "$($case[1]): nothing is kept"
}
$refusing = New-VLiteS8GitHubRecorder { param($u, $m, $s, $a) throw 's8_github_capture_refused: jobs token' }
Same (Get-Refusal { & $refusing.Send $jobsUrl 8 'jobs' $false }) 's8_github_capture_refused: jobs token' 'a live refusal passes through as the sender''s'
Same $refusing.Exchanges.Count 0 'a live refusal keeps nothing'
Refuses { New-VLiteS8GitHubRecorder $null } 'sender' 'a recorder without a sender'

# --- 5. The document's rules, each refused alone ------------------------------------------------------------------
$good = ConvertFrom-VLiteS8Json $ascii.GetString($documentBytes)
$ciRead = Assert-VLiteS8GitHubCiEvidence $ci
function Read-Edited([scriptblock]$Edit, [switch]$Raw) {
    $copy = ConvertFrom-VLiteS8Json $ascii.GetString($documentBytes)
    & $Edit $copy
    $text = ConvertTo-VLiteS8Canonical $copy
    if ($Raw) { $text = & $Edit $text }
    return (ConvertFrom-VLiteS8GitHubCaptureDocument ([Text.Encoding]::UTF8.GetBytes($text)) $ciRead $head)
}
function Rename($Map, [string]$From, [string]$To) {
    $renamed = [ordered]@{}
    foreach ($key in @($Map.Keys)) { if ([string]::Equals([string]$key, $From, [StringComparison]::Ordinal)) { $renamed[$To] = $Map[$key] } else { $renamed[$key] = $Map[$key] } }
    return $renamed
}
$parsed = ConvertFrom-VLiteS8GitHubCaptureDocument $documentBytes $ciRead $head
Same "$(@($parsed.exchanges).Count) $($parsed.capturedUnixMs)" "14 $capturedMs" 'the written document is admitted'
foreach ($case in @(
        @({ param($d) $d.schema = 'vlite.s8-github-capture/2' }, 'capture schema', 'another schema'),
        @({ param($d) $d.extra = 1 }, 'capture members', 'an extra member'),
        @({ param($d) $d.Remove('capturedUnixMs') }, 'capture members', 'a missing member'),
        @({ param($d) $d.repository = 'mahpate/Other' }, 'capture is not ciEvidence''s run attempt', 'another repository'),
        @({ param($d) $d.runId = 124 }, 'capture is not ciEvidence''s run attempt', 'another run'),
        @({ param($d) $d.attempt = 1 }, 'capture is not ciEvidence''s run attempt', 'another attempt'),
        @({ param($d) $d.runId = '123' }, 'capture is not ciEvidence''s run attempt', 'the run as text'),
        @({ param($d) $d.headSha = 'c' * 40 }, 'capture is not the candidate''s', 'another commit'),
        @({ param($d) $d.capturedUnixMs = 0 }, 'capture time', 'a zero capture time'),
        @({ param($d) $d.exchanges = @() }, 'capture exchanges', 'no exchanges'),
        @({ param($d) $d.exchanges[0].step = 'runs' }, 'capture exchange', 'an unknown step'),
        @({ param($d) $d.exchanges[0].anonymous = $true }, 'capture exchange', 'an anonymous jobs page'),
        @({ param($d) $d.exchanges[4].anonymous = $false }, 'capture exchange', 'a log asked with credentials'),
        @({ param($d) $d.exchanges[0].url = $d.exchanges[0].url.Replace('https:', 'http:') }, 'capture exchange', 'an http URL'),
        @({ param($d) $d.exchanges[0].url = 'https://user@api.github.com/x' }, 'capture exchange', 'a URL with user information'),
        @({ param($d) $d.exchanges[0].url = 'https://api.github.com/x#f' }, 'capture exchange', 'a URL with a fragment'),
        @({ param($d) $d.exchanges[3].status = 200 }, 'capture status', 'a redirect answered 200'),
        @({ param($d) $d.exchanges[0].status = 404 }, 'capture status', 'a jobs page answered 404'),
        @({ param($d) $d.exchanges[0].contentType = @() }, 'capture header', 'a JSON answer without a Content-Type'),
        @({ param($d) $d.exchanges[0].contentType = @('application/json', 'application/json') }, 'capture header', 'a JSON answer with two'),
        @({ param($d) $d.exchanges[3].location = @() }, 'capture header', 'a redirect without a Location'),
        @({ param($d) $d.exchanges[3].location = @('http://results-receiver.actions.githubusercontent.com/x') }, 'capture header', 'a redirect to http'),
        @({ param($d) $d.exchanges[0].location = 'x' }, 'capture header', 'a header that is not a list'),
        @({ param($d) $d.exchanges[0].maxBytes = 0 }, 'capture bound', 'a zero bound'),
        @({ param($d) $d.exchanges[4].maxBytes = 67108865 }, 'capture bound', 'a bound over 64 MiB'),
        @({ param($d) $d.exchanges[0].body.path = 'github-capture-' + ('0' * 64) + '.bin' }, 'capture body', 'a body named for other bytes'),
        @({ param($d) $d.exchanges[0].body.length = 1048577 }, 'capture body', 'a body over its bound'),
        @({ param($d) $d.exchanges[0].body.sha256 = $d.exchanges[0].body.sha256.ToUpperInvariant(); $d.exchanges[0].body.path = 'github-capture-' + $d.exchanges[0].body.sha256 + '.bin' }, 'capture body', 'an uppercase SHA-256'),
        @({ param($d) $d.exchanges = @($d.exchanges) + @($d.exchanges[1]) }, 'capture has a repeated request', 'a request twice'))) {
    Refuses { Read-Edited $case[0] } $case[1] $case[2]
}
foreach ($case in @(
        @({ param($d) if ($d -is [string]) { return $d.Replace('"attempt":2,', '"attempt": 2,') } }, 'whitespace'),
        @({ param($d) if ($d -is [string]) { return $d + "`n" } }, 'a trailing LF'),
        @({ param($d) if ($d -is [string]) { return $d.Replace('"step":"jobs"', ('"step":"jobs' + [char]0x00AD + '"')) } }, 'U+00AD in a step'),
        @({ param($d) if ($d -is [string]) { return $d.Replace('"step":"jobs"', ('"step":"jobs' + [char]0x200B + '"')) } }, 'U+200B in a step'))) {
    Refuses { Read-Edited $case[0] -Raw } 'capture is not canonical' "a document with $($case[1])"
}
Refuses { Read-Edited { param($d) if ($d -isnot [string]) { $d.exchanges[0] = Rename $d.exchanges[0] 'step' 'Step' } } } 'capture exchange' 'a member named in another case'
Refuses { Read-Edited { param($d) if ($d -isnot [string]) { $d.Clear(); foreach ($k in @($good.Keys)) { $d[$(if ([string]::Equals($k, 'schema', [StringComparison]::Ordinal)) { 'Schema' } else { $k })] = $good[$k] } } } } 'capture members' 'the schema named Schema'
Refuses { ConvertFrom-VLiteS8GitHubCaptureDocument ([byte[]](0xEF, 0xBB, 0xBF) + $documentBytes) $ciRead $head } 'capture' 'a document with a BOM'
Refuses { ConvertFrom-VLiteS8GitHubCaptureDocument ([byte[]](0x7B, 0xFF, 0x7D)) $ciRead $head } 'capture' 'a document that is not UTF-8'
Refuses { ConvertFrom-VLiteS8GitHubCaptureDocument $documentBytes $ciRead ('B' * 40) } 'capture is not the candidate''s' 'an uppercase candidate'

# --- 6. Reading the pin: ciEvidence, Record, and each body file ---------------------------------------------------
foreach ($case in @(
        @({ param($c) $c.Remove('capture') }, 'ciEvidence', 'v9''s ciEvidence without its capture'),
        @({ param($c) $c.extra = 1 }, 'ciEvidence', 'an extra member'),
        @({ param($c) $c.runId = 0 }, 'ciEvidence runId', 'run 0'),
        @({ param($c) $c.attempt = '2' }, 'ciEvidence attempt', 'the attempt as text'),
        @({ param($c) $c.runId = [long]9007199254740992 }, 'ciEvidence runId', 'a run past 2^53-1'),
        @({ param($c) $c.repository = 'mahpate/../Vlite' }, 'ciEvidence repository', 'a repository with ..'),
        @({ param($c) $c.repository = 'mahpate/Vlite' + [char]0x00AD }, 'ciEvidence repository', 'a repository with U+00AD'),
        @({ param($c) $c.repository = 'mahpate/Vlite' + [char]0x200B }, 'ciEvidence repository', 'a repository with U+200B'))) {
    $edited = Get-Pinned $pin
    & $case[0] $edited
    Refuses { Read-VLiteS8GitHubCapture -InputRoot $folder -Record $pin -CiEvidence $edited -CandidateSha $head } $case[1] $case[2]
}
$renamed = Rename (Get-Pinned $pin) 'runId' 'RunId'
Refuses { Read-VLiteS8GitHubCapture -InputRoot $folder -Record $pin -CiEvidence $renamed -CandidateSha $head } 'ciEvidence' 'ciEvidence''s runId named RunId'
Refuses { Read-VLiteS8GitHubCapture -InputRoot $folder -Record ([ordered]@{ path = 'github-capture.json'; sha256 = ('0' * 64) }) -CiEvidence $pinned -CandidateSha $head } 'ciEvidence capture' 'a Record that is not ciEvidence''s capture'
$wrongPin = Get-Pinned ([ordered]@{ path = 'github-capture.json'; sha256 = ('0' * 64) })
Same (Get-Refusal { Read-VLiteS8GitHubCapture -InputRoot $folder -Record $null -CiEvidence $wrongPin -CandidateSha $head }) 'ciEvidence.capture hash mismatch' 'a capture pinned by another SHA-256'
Refuses { Read-VLiteS8GitHubCapture -InputRoot $folder -Record $pin -CiEvidence $pinned -CandidateSha ('c' * 40) } 'capture is not the candidate''s' 'another candidate'
function Copy-Folder([string]$RunId, [scriptblock]$Edit) {
    # The capture's files in a new run folder, edited, and its document pinned again.
    $copy = New-RunFolder $RunId
    foreach ($file in Get-ChildItem -LiteralPath $folder -File) { [IO.File]::WriteAllBytes((Join-Path $copy $file.Name), [IO.File]::ReadAllBytes($file.FullName)) }
    & $Edit $copy
    return $copy
}
$logBody = $document.exchanges[4].body
# The same length, one byte changed: only the SHA-256 tells it apart.
$tampered = Copy-Folder '0123456789ac' { param($f) $bytes = [IO.File]::ReadAllBytes((Join-Path $folder $logBody.path)); $bytes[$bytes.Length - 2] = [byte]([int]$bytes[$bytes.Length - 2] -bxor 1)
    [IO.File]::WriteAllBytes((Join-Path $f $logBody.path), $bytes) }
Refuses { Read-VLiteS8GitHubCapture -InputRoot $tampered -Record $pin -CiEvidence $pinned -CandidateSha $head } 'capture body' 'a body file replaced by bytes of its length'
$missing = Copy-Folder '0123456789ad' { param($f) [IO.File]::Delete((Join-Path $f $logBody.path)) }
Refuses { Read-VLiteS8GitHubCapture -InputRoot $missing -Record $pin -CiEvidence $pinned -CandidateSha $head } 'capture body' 'a body file missing'
# A body whose file is right but whose length the document misstates (within its bound), pinned again.
$lengthDoc = ConvertFrom-VLiteS8Json $ascii.GetString($documentBytes)
$lengthDoc.exchanges[1].body.length = [long]$lengthDoc.exchanges[1].body.length + 1
$lengthBytes = $ascii.GetBytes((Canonical $lengthDoc))
$lengthFolder = Copy-Folder '0123456789ae' { param($f) [IO.File]::Delete((Join-Path $f 'github-capture.json')); [IO.File]::WriteAllBytes((Join-Path $f 'github-capture.json'), $lengthBytes) }
$lengthPin = [ordered]@{ path = 'github-capture.json'; sha256 = (Get-VLiteS8Sha256 $lengthBytes) }
Refuses { Read-VLiteS8GitHubCapture -InputRoot $lengthFolder -Record $null -CiEvidence (Get-Pinned $lengthPin) -CandidateSha $head } 'capture body' 'a body''s length misstated'

# --- 7. The replay used: an edited capture refuses in the producers' or the replay's own checks --------------------
function Get-Capture([scriptblock]$Edit) {
    $copy = Read-VLiteS8GitHubCapture -InputRoot $folder -Record $pin -CiEvidence $pinned -CandidateSha $head
    & $Edit $copy
    return $copy
}
$short = Get-Capture { param($c) $c.exchanges = @($c.exchanges | Select-Object -SkipLast 1) }
$message = Get-Refusal { Test-VLiteS8RunCiEvidence -Capture $short -Policy $policy -CandidateSha $head -Resolver $resolver }
Same $message 's8_run_refused: ci evidence: s8_github_capture_refused: log sender (replay: unlisted request)' 'a capture missing the last log: the producer''s refusal, with the replay''s rule'
$extra = Get-Capture { param($c) $c.exchanges = @($c.exchanges) + @([ordered]@{ url = 'https://api.github.com/extra'; step = 'run'; anonymous = $false; maxBytes = [long]1048576; status = 200
    contentType = [string[]]@('application/json'); location = [string[]]@(); body = [byte[]]$c.exchanges[1].body }) }
Same (Get-Refusal { Test-VLiteS8RunCiEvidence -Capture $extra -Policy $policy -CandidateSha $head -Resolver $resolver }) 's8_run_refused: ci evidence: s8_github_replay_refused: unused exchange' 'a capture with an exchange no producer asks for'
$edited = Get-Capture { param($c) $c.exchanges[7].body = $utf8.GetBytes((New-Log @(,@('lib', 'backup::other')) '2')) }
Same (Get-Refusal { Test-VLiteS8RunCiEvidence -Capture $edited -Policy $policy -CandidateSha $head -Resolver $resolver }) 's8_run_refused: ci evidence: s8_prerequisites_refused: s3-b2: s8_s7_refused: a required case did not run' 'a log edited past the capture''s pin still meets W2''s own check'
Same (Get-Refusal { Test-VLiteS8RunCiEvidence -Capture $capture -Policy $policy -CandidateSha ('c' * 40) -Resolver $resolver }) 's8_run_refused: ci evidence: s8_github_replay_refused: capture is not the candidate''s' 'a capture of another commit'
Same (Get-Refusal { Test-VLiteS8RunCiEvidence -Capture $capture -Policy (New-Policy 'other/repo') -CandidateSha $head -Resolver $resolver }) 's8_run_refused: ci evidence: s8_github_replay_refused: repository is not the acceptor policy''s' 'a capture of another repository than W1b''s'
# The replay's clock is the capture's, so W2's captured_unix_ms is the capture's time.
$timed = Invoke-VLiteS8GitHubReplayProducers $capture (New-VLiteS8GitHubReplaySender $capture) $policy (New-Publisher).Publish (New-Publisher).Publish $resolver
Same (ConvertFrom-VLiteS8Json $ascii.GetString($timed.s7Result.result)).captured_unix_ms $capturedMs 'W2''s captured_unix_ms is the capture''s time'

# --- 8. The capture run refuses before writing ---------------------------------------------------------------------
$quiet = New-RunFolder '0123456789af'
foreach ($case in @(
        @(@{ Inputs = [ordered]@{ candidateSha = 'B' * 40; ciEvidence = $ci } }, 's8_github_replay_refused: candidateSha', 'an uppercase candidate'),
        @(@{ Inputs = [ordered]@{ candidateSha = $head; ciEvidence = (Get-Pinned $pin) } }, 's8_github_replay_refused: ciEvidence', 'capture inputs carrying a capture'),
        @(@{ Inputs = 'inputs' }, 's8_github_replay_refused: inputs', 'inputs that are not a map'),
        @(@{ Policy = (New-Policy 'other/repo') }, 's8_github_replay_refused: repository is not the acceptor policy''s', 'W1b of another repository'),
        @(@{ Clock = { [DateTime]::new(2026, 12, 7, 12, 0, 0, [DateTimeKind]::Local) } }, 's8_github_replay_refused: clock', 'a local clock'),
        @(@{ Clock = $null }, 's8_github_replay_refused: clock', 'no clock'),
        @(@{ Send = $null }, 's8_github_replay_refused: sender', 'no sender'),
        @(@{ Send = (New-GitHub @{ 's3-b2' = $golden.job.Replace('"id":456', '"id":462').Replace('"ha-azurite"', '"ha-s3-b2"').Replace('"conclusion":"success"', '"conclusion":"failure"') }).Send },
            's8_prerequisites_refused: s3-b2: s8_s7_refused: raw job conclusion', 'a producer''s refusal'))) {
    Same (Get-Refusal { Invoke-Capture $quiet (New-GitHub) $case[0] }) $case[1] $case[2]
    Same @(Get-ChildItem -LiteralPath $quiet -Force).Count 0 "$($case[2]): nothing is written"
}

# --- 9. The pins: the constants the note and the CI child rely on -------------------------------------------------
Same "$script:VLiteS8GitHubCaptureSchema $script:VLiteS8GitHubCaptureName $(Get-VLiteS8GitHubBodyName ('a' * 64))" "vlite.s8-github-capture/1 github-capture.json github-capture-$('a' * 64).bin" 'the capture''s schema and file names'
Same (Get-VLiteS8GitHubReplayKey 'https://x' 'log' $true) "log`n1`nhttps://x" 'the request key: step, anonymity, URL'
} finally {
    Remove-Item -LiteralPath $parent -Recurse -Force -ErrorAction SilentlyContinue
}
Exit-VLiteS8AzGuard $azGuard
Write-Output "s8-github-replay: $script:Checks checks passed"
