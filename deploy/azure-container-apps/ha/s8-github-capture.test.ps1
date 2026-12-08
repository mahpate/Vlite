#Requires -Version 5.1
param([string]$Mutation = '')
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 's8-az-guard.test-helper.ps1')
$azGuard = Enter-VLiteS8AzGuard
$modulePath = Join-Path $PSScriptRoot 's8-github-capture.ps1'
$moduleReload = $null
if ($Mutation) {
    $mutants = @{
        status = @('if ($response.StatusCode -ne ([decimal]$Status))', 'if ($false)')
        runId = @("Assert-VLiteS8GitHubNumber `$run.id `$RunId 'run identity'", '# removed run id')
        runAttempt = @("Assert-VLiteS8GitHubNumber `$run.run_attempt `$Attempt 'run attempt'", '# removed run attempt')
        jobId = @("Assert-VLiteS8GitHubNumber `$job.id `$JobId 'job identity'", '# removed job id')
        jobRun = @("Assert-VLiteS8GitHubNumber `$job.run_id `$RunId 'job run'", '# removed job run')
        jobAttempt = @("Assert-VLiteS8GitHubNumber `$job.run_attempt `$Attempt 'job attempt'", '# removed job attempt')
        locationCount = @('if ($locations.Count -ne 1)', 'if ($false)')
        https = @("-not [string]::Equals(`$target.Scheme, 'https', [StringComparison]::Ordinal)", '$false')
        userinfo = @('-not [string]::IsNullOrEmpty($target.UserInfo)', '$false')
        duplicate = @('if ($found.Count -ne 1)', 'if ($found.Count -eq 0)')
        ordinal = @('[StringComparison]::Ordinal)) { $found.Add', '[StringComparison]::OrdinalIgnoreCase)) { $found.Add')
        redirects = @('if ($handler.AllowAutoRedirect) { $handler.AllowAutoRedirect = $false }', '$null = $handler')
        decoding = @('if ($handler.AutomaticDecompression -ne ([int]$decoding)) { $handler.AutomaticDecompression = $decoding }', '$null = $decoding')
        total = @('elseif ($count -ne ([decimal]$total))', 'elseif ($false)')
        overflow = @('if ($seen -gt ([decimal]$total) -or ($items.Count -eq 0 -and $seen -lt ([decimal]$total)))', 'if ($false)')
        pages = @('if ($page -gt 10)', 'if ($page -gt 11)')
        declared = @('$declared -gt $MaxBytes', '$false')
        streamed = @('$memory.Length + $read -gt $MaxBytes', '$false')
        deadline = @('if (-not $done)', 'if ($false)')
        auth = @('if ($api) {', 'if ($true) {')
        token = @('if ($tokenOutput.Count -ne 1 -or', 'if ($false -and')
        live = @('    if ($null -eq $Handler -or $null -eq $TokenSource) {', '    if ($false) {')
        liveBoth = @('if ($null -eq $Handler -or $null -eq $TokenSource) {', 'if ($null -eq $Handler -and $null -eq $TokenSource) {')
        liveLoaded = @("if (`$null -eq `${function:Assert-VLiteS8Live}) { throw 's8_live_refused: the GitHub sender (only the command line runs a live default)' }", '$null = 0')
        guardTransport = @("if (-not (Test-Path Function:\Read-VLiteS8BoundedBody)) { . (Join-Path `$PSScriptRoot 's8-arm-transport.ps1') }", ". (Join-Path `$PSScriptRoot 's8-arm-transport.ps1')")
        guardEvidence = @("if (-not (Test-Path Function:\ConvertFrom-VLiteS8Json)) { . (Join-Path `$PSScriptRoot 's8-disposable-writer-evidence.ps1') }", ". (Join-Path `$PSScriptRoot 's8-disposable-writer-evidence.ps1')")
        control = @('# GitHub raw capture.', '# GitHub raw capture. Comment-only control.')
    }
    if (-not $mutants.ContainsKey($Mutation)) { throw "Unknown mutant $Mutation" }
    $source = [IO.File]::ReadAllText($modulePath)
    if ([string]::Equals($Mutation, 'declared', [StringComparison]::Ordinal) -or
        [string]::Equals($Mutation, 'streamed', [StringComparison]::Ordinal) -or
        [string]::Equals($Mutation, 'deadline', [StringComparison]::Ordinal)) {
        . $modulePath
        $source = ${function:Read-VLiteS8BoundedBody}.ToString()
        $pair = $mutants[$Mutation]
        if (-not $source.Contains($pair[0])) { throw "Missing mutant anchor $Mutation" }
        Set-Item Function:Read-VLiteS8BoundedBody ([scriptblock]::Create($source.Replace($pair[0], $pair[1])))
    } else {
        $pair = $mutants[$Mutation]
        if (-not $source.Contains($pair[0])) { throw "Missing mutant anchor $Mutation" }
        $source = $source.Replace($pair[0], $pair[1])
        # A dynamically compiled block has no script filename, hence no automatic PSScriptRoot.
        $source = $source.Replace('$PSScriptRoot', ("'" + $PSScriptRoot.Replace("'", "''") + "'"))
        # The load pin below loads the module again exactly as it was loaded here.
        $moduleReload = [scriptblock]::Create($source)
        . $moduleReload
    }
} else { . $modulePath }
. (Join-Path $PSScriptRoot 's8-body-fake.test-helper.ps1')
$script:Checks = 0
$script:Captured = [Collections.Generic.List[object]]::new()
$script:Secret = 'fixture-token-DO-NOT-PRINT-094827'
$utf8 = [Text.UTF8Encoding]::new($false)
function Assert($Value, [string]$Message) {
    $script:Checks++
    if (-not $Value) { throw $Message }
}
function Same($Actual, $Expected, [string]$Message) {
    Assert ([string]::Equals([string]$Actual, [string]$Expected, [StringComparison]::Ordinal)) $Message
}
function Refuses([scriptblock]$Action, [string]$Step) {
    $message = ''
    try { & $Action *>&1 | ForEach-Object { $script:Captured.Add($_) } } catch {
        $script:Captured.Add(($_ | Out-String))
        $message = $_.Exception.Message
    }
    Assert ($message.StartsWith("s8_github_capture_refused: $Step", [StringComparison]::Ordinal)) "Expected refusal at $Step"
}
function Response([string]$Text, [int]$Status = 200, $Headers = @{'Content-Type' = 'application/json'}) {
    New-VLiteS8FakeResponse -Status $Status -Headers $Headers -Body (New-VLiteS8FakeBody -Bytes $utf8.GetBytes($Text))
}
function Sender($Handler, [int]$Timeout = 5000, [scriptblock]$TokenSource = { $script:Secret }) {
    New-VLiteS8GitHubSender -Handler $Handler -TokenSource $TokenSource -TimeoutMilliseconds $Timeout
}
function Queue-Sources($Handler, [string]$Run = '{"id":7,"run_attempt":2}',
    [string]$Job = '{"id":9,"run_id":7,"run_attempt":2}', [string]$Log = "a`r`nb`n") {
    $Handler.Enqueue((Response $Run))
    $Handler.Enqueue((Response $Job))
    $Handler.Enqueue((Response '' 302 @{ Location = 'https://logs.example.test/raw?signed=1' }))
    $Handler.Enqueue((Response $Log 200 @{}))
}
function Sources($Send, $Repository = 'owner/repo', $RunId = 7, $Attempt = 2, $JobId = 9) {
    Get-VLiteS8GitHubSources -Repository $Repository -RunId $RunId -Attempt $Attempt -JobId $JobId -Sender $Send
}
function Find($Send, [string]$Name = 'wanted') {
    Find-VLiteS8GitHubJob -Repository owner/repo -RunId 7 -Attempt 2 -JobName $Name -Sender $Send
}
try {
    foreach ($codepoint in 0x200B, 0xFEFF) {
        $handler = [VLiteS8BodyFake.FixtureHandler]::new()
        $handler.Enqueue((Response ('{"total_count":1,"jobs":[{"id":9,"name":"wanted' + [char]$codepoint + '"}]}')))
        Refuses { Find (Sender $handler) } 'jobs match count'
    }
    $handler = [VLiteS8BodyFake.FixtureHandler]::new()
    $runRaw = " {`"id`":7,`"run_attempt`":2}`r`n"
    $jobRaw = "{`"id`":9,`"run_id`":7,`"run_attempt`":2}`n"
    $logRaw = "first`r`n$([char]0x00e9)$([char]0x2603)`r`nlast`n"
    $runHttp = Response $runRaw
    $jobHttp = Response $jobRaw
    $redirectHttp = Response '' 302 @{Location='https://logs.example.test/raw?signed=1'}
    $logHttp = Response $logRaw 200 @{}
    foreach ($http in @($runHttp, $jobHttp, $redirectHttp, $logHttp)) { $handler.Enqueue($http) }
    $send = Sender $handler
    $result = Sources $send
    Assert ($result -is [hashtable] -and $result.Count -eq 3) 'Sources shape'
    foreach ($key in @('run', 'job', 'log')) {
        Assert ($result[$key] -is [byte[]]) "$key byte array"
        $expected = switch ($key) { run { $runRaw }; job { $jobRaw }; log { $logRaw } }
        Same ([Convert]::ToBase64String($result[$key])) ([Convert]::ToBase64String($utf8.GetBytes($expected))) "$key exact bytes"
    }
    Same $handler.Requests[0] 'GET https://api.github.com/repos/owner/repo/actions/runs/7/attempts/2' 'Run endpoint'
    Same $handler.Requests[1] 'GET https://api.github.com/repos/owner/repo/actions/jobs/9' 'Job endpoint'
    Same $handler.Requests[2] 'GET https://api.github.com/repos/owner/repo/actions/jobs/9/logs' 'Log endpoint'
    Same $handler.Requests[3] 'GET https://logs.example.test/raw?signed=1' 'Redirect endpoint'
    for ($i = 0; $i -lt 3; $i++) { Same $handler.Authorizations[$i] "Bearer $script:Secret" 'API auth' }
    Same $handler.Authorizations[3] '' 'Redirect must not receive auth'
    foreach ($http in @($runHttp, $jobHttp, $redirectHttp)) {
        Same $http.RequestMessage.Headers.Accept.ToString() 'application/vnd.github+json' 'API Accept'
        Same ($http.RequestMessage.Headers.GetValues('X-GitHub-Api-Version') -join '') '2022-11-28' 'API version'
        Assert (-not [string]::IsNullOrWhiteSpace($http.RequestMessage.Headers.UserAgent.ToString())) 'API User-Agent'
        Assert ($null -eq $http.RequestMessage.Headers.Authorization) 'Token removed after request'
    }
    Same $logHttp.RequestMessage.Headers.Accept.Count 0 'No API Accept on redirect'
    Assert (-not $logHttp.RequestMessage.Headers.Contains('X-GitHub-Api-Version')) 'No API version on redirect'
    Same $logHttp.RequestMessage.Headers.UserAgent.Count 0 'No API User-Agent on redirect'
    $script:Captured.Add($result)
    $handler = [VLiteS8BodyFake.FixtureHandler]::new()
    $handler.Enqueue((Response '{"id":7,"run_attempt":2}'))
    $handler.Enqueue((Response '{"id":9,"run_id":7,"run_attempt":2}'))
    $handler.Enqueue((Response '' 302 @{Location='https://api.github.com/signed-log'}))
    $handler.Enqueue((Response 'log' 200 @{}))
    $null = Sources (Sender $handler)
    Same $handler.Authorizations[3] '' 'Even API-host redirect is anonymous'

    $handler = [VLiteS8BodyFake.FixtureHandler]::new()
    $handler.Enqueue((Response '{"id":7,"run_attempt":2}'))
    $handler.Enqueue((Response '{"id":9,"run_id":7,"run_attempt":2}'))
    $redirect = Response '' 302
    $null = $redirect.Headers.TryAddWithoutValidation('Location', [string[]]@('https://one.example.test/', 'https://two.example.test/'))
    $handler.Enqueue($redirect)
    Refuses { Sources (Sender $handler) } 'log location count'
    Same $handler.Requests.Count 3 'Multiple locations not followed'

    $handler = [VLiteS8BodyFake.FixtureHandler]::new()
    $first = @(for ($i = 1; $i -le 100; $i++) { @{id = $i; name = 'other'} })
    $handler.Enqueue((Response (ConvertTo-Json -Compress -Depth 4 @{total_count=101; jobs=$first})))
    $handler.Enqueue((Response '{"total_count":101,"jobs":[{"id":999,"name":"wanted"}]}'))
    Same (Find (Sender $handler)) 999 'Two page lookup'
    Same $handler.Requests.Count 2 'Two requests'
    Same $handler.Requests[1] 'GET https://api.github.com/repos/owner/repo/actions/runs/7/attempts/2/jobs?per_page=100&page=2' 'Second page URL'
    foreach ($body in @('{"total_count":0,"jobs":[]}',
        '{"total_count":2,"jobs":[{"id":9,"name":"wanted"},{"id":10,"name":"wanted"}]}',
        '{"total_count":1,"jobs":[{"id":9,"name":"WANTED"}]}',
        '{"total_count":0,"jobs":[{"id":9,"name":"wanted"}]}',
        '{"total_count":2,"jobs":[]}', '{"total_count":-1,"jobs":[]}',
        '{"total_count":1,"jobs":{}}', '{"total_count":1,"jobs":[{"id":"9","name":"wanted"}]}')) {
        $handler = [VLiteS8BodyFake.FixtureHandler]::new()
        $handler.Enqueue((Response $body))
        Refuses { Find (Sender $handler) } 'jobs'
    }
    $handler = [VLiteS8BodyFake.FixtureHandler]::new()
    $handler.Enqueue((Response '{"total_count":2,"jobs":[{"id":1,"name":"wanted"}]}'))
    $handler.Enqueue((Response '{"total_count":3,"jobs":[{"id":2,"name":"other"}]}'))
    Refuses { Find (Sender $handler) } 'jobs total_count changed'
    $handler = [VLiteS8BodyFake.FixtureHandler]::new()
    $handler.Enqueue((Response '{"total_count":0,"jobs":[{"id":1,"name":"wanted"}]}'))
    Refuses { Find (Sender $handler) } 'jobs count'
    Same $handler.Requests.Count 1 'Overflow page not followed'
    $handler = [VLiteS8BodyFake.FixtureHandler]::new()
    for ($i = 1; $i -le 11; $i++) {
        $handler.Enqueue((Response "{`"total_count`":11,`"jobs`":[{`"id`":$i,`"name`":`"wanted`"}]}"))
    }
    Refuses { Find (Sender $handler) } 'jobs pages'
    Same $handler.Requests.Count 10 'Ten-page ceiling'

    foreach ($case in @(@('{"id":8,"run_attempt":2}', '{"id":9,"run_id":7,"run_attempt":2}', 'run identity'),
        @('{"id":7,"run_attempt":3}', '{"id":9,"run_id":7,"run_attempt":2}', 'run attempt'),
        @('{"id":7,"run_attempt":2}', '{"id":10,"run_id":7,"run_attempt":2}', 'job identity'),
        @('{"id":7,"run_attempt":2}', '{"id":9,"run_id":8,"run_attempt":2}', 'job run'),
        @('{"id":7,"run_attempt":2}', '{"id":9,"run_id":7,"run_attempt":3}', 'job attempt'),
        @('{"id":"7","run_attempt":2}', '{"id":9,"run_id":7,"run_attempt":2}', 'run identity'))) {
        $handler = [VLiteS8BodyFake.FixtureHandler]::new()
        Queue-Sources $handler $case[0] $case[1]
        Refuses { Sources (Sender $handler) } $case[2]
    }
    foreach ($body in @('not json', '[]', 'null', '{"id":7,"id":8}', '{"ID":7,"run_attempt":2}',
        '{"id":7.5,"run_attempt":2}', '{"id":7e0,"run_attempt":2}')) {
        $handler = [VLiteS8BodyFake.FixtureHandler]::new()
        Queue-Sources $handler $body
        Refuses { Sources (Sender $handler) } 'run'
    }
    foreach ($step in @('run', 'job', 'log redirect', 'log')) {
        foreach ($status in @(201, 301, 302, 307, 400, 404, 500)) {
            if ([string]::Equals($step, 'log redirect', [StringComparison]::Ordinal) -and $status -eq 302) { continue }
            $handler = [VLiteS8BodyFake.FixtureHandler]::new()
            if (-not [string]::Equals($step, 'run', [StringComparison]::Ordinal)) { $handler.Enqueue((Response '{"id":7,"run_attempt":2}')) }
            if ([string]::Equals($step, 'log redirect', [StringComparison]::Ordinal) -or
                [string]::Equals($step, 'log', [StringComparison]::Ordinal)) { $handler.Enqueue((Response '{"id":9,"run_id":7,"run_attempt":2}')) }
            if ([string]::Equals($step, 'log', [StringComparison]::Ordinal)) { $handler.Enqueue((Response '' 302 @{Location='https://logs.example.test/raw'})) }
            $handler.Enqueue((Response $script:Secret $status))
            Refuses { Sources (Sender $handler) } $step
        }
    }
    foreach ($location in @($null, '/relative', 'http://logs.example.test/raw', 'https://user:pass@logs.example.test/raw',
        'not a URL', 'https://logs.example.test/a#fragment')) {
        $handler = [VLiteS8BodyFake.FixtureHandler]::new()
        $handler.Enqueue((Response '{"id":7,"run_attempt":2}'))
        $handler.Enqueue((Response '{"id":9,"run_id":7,"run_attempt":2}'))
        $headers = @{}
        if ($null -ne $location) { $headers.Location = $location }
        $handler.Enqueue((Response '' 302 $headers))
        Refuses { Sources (Sender $handler) } 'log location'
        Same $handler.Requests.Count 3 'Invalid redirect not followed'
    }
    foreach ($type in @('', 'text/plain')) {
        $handler = [VLiteS8BodyFake.FixtureHandler]::new()
        $handler.Enqueue((Response '{"id":7,"run_attempt":2}' 200 @{'Content-Type'=$type}))
        Refuses { Sources (Sender $handler) } 'run JSON'
    }
    # Ruling 6 phase 1 review: no Content-Type at all refuses too, rather than throwing on the missing value.
    $handler = [VLiteS8BodyFake.FixtureHandler]::new()
    $handler.Enqueue((Response '{"id":7,"run_attempt":2}' 200 @{}))
    Refuses { Sources (Sender $handler) } 'run JSON content type'
    foreach ($step in @('run', 'job', 'log')) {
        $handler = [VLiteS8BodyFake.FixtureHandler]::new()
        if (-not [string]::Equals($step, 'run', [StringComparison]::Ordinal)) { $handler.Enqueue((Response '{"id":7,"run_attempt":2}')) }
        if ([string]::Equals($step, 'log', [StringComparison]::Ordinal)) {
            $handler.Enqueue((Response '{"id":9,"run_id":7,"run_attempt":2}'))
            $handler.Enqueue((Response '' 302 @{Location='https://logs.example.test/raw'}))
        }
        $limit = 1048576
        if ([string]::Equals($step, 'log', [StringComparison]::Ordinal)) { $limit = 67108864 }
        $body = New-VLiteS8FakeBody
        $handler.Enqueue((New-VLiteS8FakeResponse -Body $body -Headers @{'Content-Length'=($limit + 1)}))
        Refuses { Sources (Sender $handler) } "$step oversized"
        Same $body.Reads 0 "$step endpoint declared cap"
    }
    foreach ($limit in @(1048576, 67108864)) {
        foreach ($declared in @($true, $false)) {
            $handler = [VLiteS8BodyFake.FixtureHandler]::new()
            $bytes = [byte[]]::new(0)
            if (-not $declared) { $bytes = [byte[]]::new($limit + 1) }
            $body = New-VLiteS8FakeBody -Bytes $bytes
            $headers = @{}
            if ($declared) { $headers['Content-Length'] = $limit + 1 }
            $response = New-VLiteS8FakeResponse -Body $body -Headers $headers
            $handler.Enqueue($response)
            $send = Sender $handler
            Refuses { & $send 'https://api.github.com/fixture' $limit 'bounded' } 'bounded oversized'
            if ($declared) { Same $body.Reads 0 'Oversized declared length read nothing' }
            Assert $response.Content.Disposed 'Oversized response disposed'
        }
        $handler = [VLiteS8BodyFake.FixtureHandler]::new()
        $handler.Enqueue((New-VLiteS8FakeResponse -Body (New-VLiteS8FakeBody -Bytes ([byte[]]::new($limit)))))
        $send = Sender $handler
        $boundary = & $send 'https://api.github.com/fixture' $limit 'boundary'
        Same $boundary.Body.Length $limit 'Exact byte cap is accepted'
    }
    foreach ($open in @($true, $false)) {
        $handler = [VLiteS8BodyFake.FixtureHandler]::new()
        $body = New-VLiteS8FakeBody -Stall
        $response = New-VLiteS8FakeResponse -Body $body -StallOpen:$open
        $handler.Enqueue($response)
        $send = Sender $handler 80
        $clock = [Diagnostics.Stopwatch]::StartNew()
        Refuses { & $send 'https://api.github.com/fixture' 1048576 'stall' } 'stall deadline'
        Assert ($clock.ElapsedMilliseconds -lt 2500) 'Body deadline bounded'
        Assert $response.Content.Disposed 'Stalled response disposed'
        Assert (-not $body.OuterBoundReached -and -not $response.Content.OuterBoundReached) 'Deadline, not fixture outer bound'
    }
    foreach ($source in @({ throw $script:Secret }, { '' }, { ' ' }, { $null }, { Write-Warning $script:Secret; '' },
        { Write-Verbose $script:Secret -Verbose; '' }, { Write-Host $script:Secret; '' }, { 'one'; 'two' },
        { Write-Debug $script:Secret -Debug; '' }, { Write-Error $script:Secret -ErrorAction Continue; $script:Secret })) {
        $handler = [VLiteS8BodyFake.FixtureHandler]::new()
        $handler.Enqueue((Response '{}'))
        $send = Sender $handler 5000 $source
        Refuses { & $send 'https://api.github.com/fixture' 1048576 'secret' } 'secret token'
        Same $handler.Requests.Count 0 'No request without token'
    }
    # An injected native handler is configured before the token step, so this sends nothing, and it serves a second
    # exchange: a handler property is set only when it differs (a started handler throws on any set).
    $native = [Net.Http.HttpClientHandler]::new()
    try {
        Same $native.AllowAutoRedirect $true 'A fresh native handler follows redirects'
        $send = Sender $native 5000 { throw 'no token' }
        foreach ($round in 1, 2) {
            Refuses { & $send 'https://api.github.com/fixture' 1048576 'native' } 'native token'
            Same $native.AllowAutoRedirect $false "Injected native handler never follows redirects ($round)"
            Same $native.AutomaticDecompression ([Net.DecompressionMethods]::GZip -bor [Net.DecompressionMethods]::Deflate) "Injected native handler decodes gzip and deflate ($round)"
        }
    } finally { $native.Dispose() }
    # T2-2 (coordinator, batch 73): a sender missing its handler or its token source is a live default. This suite does not
    # load the command line, so such a sender refuses; under a stand-in for the command line's live switch it is built,
    # and it asks the switch.
    $liveRefusal = 's8_live_refused: the GitHub sender (only the command line runs a live default)'
    foreach ($seams in @(@{}, @{ Handler = [VLiteS8BodyFake.FixtureHandler]::new() }, @{ TokenSource = { $script:Secret } })) {
        $message = ''
        try { $null = New-VLiteS8GitHubSender @seams } catch { $message = $_.Exception.Message }
        Same $message $liveRefusal "T2-2 a GitHub sender missing a seam was built without the live switch: $($seams.Keys -join ',')"
    }
    $liveAsked = [Collections.Generic.List[string]]::new()
    & {
        function Assert-VLiteS8Live([string]$Default) { $liveAsked.Add($Default) }
        Assert ((New-VLiteS8GitHubSender) -is [scriptblock]) 'T2-2 the live switch did not let the default GitHub sender be built'
    }
    Same ($liveAsked -join ',') 'the GitHub sender' 'T2-2 the default GitHub sender did not ask the live switch'
    Assert ((New-VLiteS8GitHubSender -Handler ([VLiteS8BodyFake.FixtureHandler]::new()) -TokenSource { $script:Secret }) -is [scriptblock]) 'T2-2 a GitHub sender with both seams was refused'
    Assert (${function:New-VLiteS8GitHubSender}.ToString().Contains('$value = & gh auth token --hostname github.com 2>$null')) 'T2-2 the default token source is not gh''s'
    foreach ($repo in @('', '../repo', 'owner/.', 'owner/repo/extra', 'owner/repo?x=y')) {
        Refuses { Sources {} $repo } 'repository'
    }
    foreach ($value in @(-1, 0, 'bad', '18446744073709551616', 1.5)) {
        Refuses { Sources {} owner/repo $value } 'run id'
        Refuses { Sources {} owner/repo 7 $value } 'attempt'
        Refuses { Sources {} owner/repo 7 2 $value } 'job id'
    }
    $handler = [VLiteS8BodyFake.FixtureHandler]::new()
    Queue-Sources $handler '{"id":18446744073709551615,"run_attempt":2}' '{"id":9,"run_id":18446744073709551615,"run_attempt":2}'
    $null = Sources (Sender $handler) owner/repo '18446744073709551615'
    foreach ($item in $script:Captured) {
        Assert (-not ($item | Out-String).Contains($script:Secret)) 'Secret leaked in captured stream or exception'
    }
    # Batch 74 (dd009-s8-safety.md, "ARM transient answers and codeless 404s"): the capture loads the transport and the
    # evidence reader only where the function it calls from each is missing, so a harness runs each module once and never
    # resets its script state. A breakpoint on each module's first statement only counts its runs. Both observations are
    # taken before either is judged, so a red run names both.
    $loadFailures = [Collections.Generic.List[string]]::new()
    $loadMarkers = [ordered]@{
        's8-arm-transport.ps1' = "`$script:VLiteS8ArmHost = 'https://management.azure.com'"
        's8-disposable-writer-evidence.ps1' = "`$script:VLiteS8WitnessAttemptFields = @('installation_id', 'scope_id', 'lineage', 'epoch', 'nonce', 'revision', 'etag', 'base')"
    }
    $loadLines = [ordered]@{}
    foreach ($name in $loadMarkers.Keys) {
        $lines = [IO.File]::ReadAllLines((Join-Path $PSScriptRoot $name))
        $at = @(for ($i = 0; $i -lt $lines.Length; $i++) { if ([string]::Equals($lines[$i], $loadMarkers[$name], [StringComparison]::Ordinal)) { $i + 1 } })
        Same $at.Count 1 "the load pin's marker is not exactly one line of $name"
        $loadLines[$name] = $at[0]
    }
    # In this process: loading the capture again, exactly as this suite loaded it (mutated, under -Mutation), runs neither.
    $loadBreaks = @(foreach ($name in $loadLines.Keys) { Set-PSBreakpoint -Script (Join-Path $PSScriptRoot $name) -Line $loadLines[$name] -Action { } })
    try {
        if ($null -ne $moduleReload) { . $moduleReload } else { . $modulePath }
        $reloaded = '{0},{1}' -f $loadBreaks[0].HitCount, $loadBreaks[1].HitCount
    } finally { $loadBreaks | Remove-PSBreakpoint }
    $script:Checks++
    if (-not [string]::Equals($reloaded, '0,0', [StringComparison]::Ordinal)) {
        $loadFailures.Add("loading the capture again ran the transport, the evidence reader (runs $reloaded, not 0,0)")
    }
    # In a fresh process of this shell: QDW loads both modules itself and reaches the capture through s8-run-composition,
    # so its load runs each exactly once; loading the capture after it runs neither.
    $probe = @'
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$ha = '{HA}'
. (Join-Path $ha 's8-az-guard.test-helper.ps1')
$azGuard = Enter-VLiteS8AzGuard
$breaks = @((Set-PSBreakpoint -Script (Join-Path $ha 's8-arm-transport.ps1') -Line {TRANSPORT} -Action { }),
    (Set-PSBreakpoint -Script (Join-Path $ha 's8-disposable-writer-evidence.ps1') -Line {EVIDENCE} -Action { }))
. (Join-Path $ha 'qualify-disposable-writer.ps1')
$qdw = '{0},{1}' -f $breaks[0].HitCount, $breaks[1].HitCount
. (Join-Path $ha 's8-github-capture.ps1')
$again = '{0},{1}' -f $breaks[0].HitCount, $breaks[1].HitCount
Exit-VLiteS8AzGuard $azGuard
'load-pin ' + $qdw + ';' + $again
'@
    $probe = $probe.Replace('{HA}', $PSScriptRoot.Replace("'", "''")).Replace('{TRANSPORT}', [string]$loadLines['s8-arm-transport.ps1']).Replace(
        '{EVIDENCE}', [string]$loadLines['s8-disposable-writer-evidence.ps1'])
    $shell = (Get-Process -Id $PID).Path
    $encoded = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($probe))
    $answer = @(& {
        $ErrorActionPreference = 'Continue'
        @(& $shell -NoProfile -NonInteractive -ExecutionPolicy Bypass -EncodedCommand $encoded 2>&1 | ForEach-Object { [string]$_ })
        "exit=$LASTEXITCODE"
    })
    $pin = @($answer | Where-Object { $_.StartsWith('load-pin ', [StringComparison]::Ordinal) })
    $script:Checks++
    if (-not [string]::Equals(($pin -join '|'), 'load-pin 1,1;1,1', [StringComparison]::Ordinal) -or
        -not [string]::Equals([string]$answer[-1], 'exit=0', [StringComparison]::Ordinal)) {
        $loadFailures.Add("QDW's load did not run the transport and the evidence reader once each, then none again for the capture ($($answer -join ' / '))")
    }
    if ($loadFailures.Count -gt 0) { throw "LOAD: $($loadFailures -join ' || ')" }
    Exit-VLiteS8AzGuard $azGuard
    "s8-github-capture.test.ps1: $script:Checks checks passed"
} catch {
    [Console]::Error.WriteLine($_.Exception.Message)
    exit 1
}
