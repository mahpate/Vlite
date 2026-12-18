#Requires -Version 7.2
# Offline tests of the standalone fixture's reader round (standalone-fixture\assert.ps1 -Phase reader, TEST-ONLY):
# the actual script runs against a simulated loopback gateway. This file's Invoke-WebRequest and Start-Sleep
# shadow the cmdlets for the script's rounds, so those send no real request, every token is synthetic and no time
# passes. Only the last section sends real HTTP, over 127.0.0.1 to a socket server this file starts and stops.
# Encrypted maintenance qualifies a reader-backed read only with exactly one confirmation age
# (x-vlite-applied-age-ms) within 10,000 ms. Ages 0 and 10000 qualify. A missing, duplicated, over-bound or
# malformed age on a 200 read or on an expected 404 read fails the round at that read, without a retry.
# The control: a lagging reader epoch, which the reader can still outgrow, is retried.
# Transport: every round sends through one persistent, redirect-free session whose only header is the call's
# Authorization. A request that gets no response (reset, timeout, refused redirect) is never credited or retried:
# the round saves a failed 'gateway transport' check with its request ordinal, method, synthetic path, completed
# check count and whether a mutation may have applied, then throws; no raw error text, token or URL is kept.
# The last section runs the script's own Call against a real loopback socket with the real cmdlet.
$ErrorActionPreference = 'Stop'

function Assert($Condition, [string]$Message) { if (-not $Condition) { throw $Message } }

# The script resolves variables and commands through this scope, and it has its own $seed, $tokens and a
# $Token parameter in Call, so everything the mocks read lives in this one uniquely named table.
$ageSimulation = @{
    Gateway = 'http://127.0.0.1:18080'; Token = 'synthetic-tenant-token'; Lineage = '00000000000046b4'
    Reads = [Collections.Generic.List[string]]::new(); Replies = @{}
    Case = $null; Requests = [Collections.Generic.List[string]]::new(); Sleeps = [Collections.Generic.List[string]]::new(); Attempts = 0; Next = 0
    Session = $null
    # From PowerShell 7.4 TimeoutSec bounds only the connection and headers, so the body read needs its own bound.
    OperationTimeout = $(if ((Get-Command Microsoft.PowerShell.Utility\Invoke-WebRequest).Parameters.ContainsKey('OperationTimeoutSeconds')) { 30 } else { -1 })
}
# Round 1 reads, in order: the seed vectors, the churn survivors and three deleted churn ids (404).
$docs = @{ 1 = '[1.0,0.0]'; 2 = '[0.0,1.0]'; 3 = '[0.75,0.75]' }
foreach ($id in 1..3) {
    $ageSimulation.Reads.Add("docs/vectors/$id")
    $ageSimulation.Replies["docs/vectors/$id"] = @(200, "{`"id`":`"$id`",`"vector`":$($docs[$id])}")
}
foreach ($id in 1..20) {
    # The final (fourth) churn pass vector.
    $vector = @(0..255 | ForEach-Object { [double](($id * 31 + $_ * 7 + 4 * 13) % 97) / 97.0 })
    $ageSimulation.Reads.Add("churn/vectors/$id")
    $ageSimulation.Replies["churn/vectors/$id"] = @(200, ([ordered]@{ id = "$id"; vector = $vector } | ConvertTo-Json -Compress))
}
foreach ($id in 21, 150, 300) {
    $ageSimulation.Reads.Add("churn/vectors/$id")
    $ageSimulation.Replies["churn/vectors/$id"] = @(404, '{"error":"vector not found"}')
}
$readCount = $ageSimulation.Reads.Count

# One reader response per request, in the shape Invoke-WebRequest returns: a case-insensitive header
# dictionary whose values are string arrays, so a repeated header carries every value.
function Invoke-WebRequest {
    param([string]$Method, [string]$Uri, [hashtable]$Headers, $Body, [string]$ContentType, [switch]$SkipHttpErrorCheck, [int]$TimeoutSec,
        [Microsoft.PowerShell.Commands.WebRequestSession]$WebSession, [int]$MaximumRedirection = -1, [int]$OperationTimeoutSeconds = -1)
    $sim = $ageSimulation
    $index = $sim.Requests.Count
    $sim.Requests.Add("$Method $Uri")
    # The real cmdlet copies -Headers into -WebSession for good, so Authorization may only ride on the round's
    # one session, set for this call alone; nothing may follow a redirect, and both timeouts stay 30 s.
    if ($null -eq $WebSession -or $null -ne $Headers -or $MaximumRedirection -ne 0 -or $TimeoutSec -ne 30 -or -not $SkipHttpErrorCheck -or
        $OperationTimeoutSeconds -ne $sim.OperationTimeout -or
        ($index -gt 0 -and -not [object]::ReferenceEquals($WebSession, $sim.Session))) {
        throw "simulated gateway: request $($index + 1) is not on the round's redirect-free session"
    }
    $sim.Session = $WebSession
    $auth = if ($WebSession.Headers.ContainsKey('Authorization')) { $WebSession.Headers['Authorization'] } else { $null }
    if ($WebSession.Headers.Count -ne [int]($null -ne $auth)) { throw "simulated gateway: request $($index + 1) carries a stale header" }
    if ($sim.Case.FailAt -eq $index + 1) { throw $sim.Case.FailWith }
    if ($sim.Case.Phase -cne 'reader') {
        # seed and churn: the first two reads go without a token and with the revoked one; all else uses the token.
        $path = $Uri.Substring($sim.Gateway.Length)
        $key = "$Method $path"
        $want = switch ($index) { 0 { $null } 1 { 'Bearer synthetic-revoked-token' } default { "Bearer $($sim.Token)" } }
        if ($auth -cne $want -or ($index -lt 2 -and $key -cne 'GET /v1/collections')) { throw "simulated gateway: unexpected request $($index + 1)" }
        $status, $content = if ($index -lt 2) { 401, '{"error":"unauthorized"}' }
        elseif ($key -ceq 'POST /v1/admin/tenants') { 403, '{"error":"forbidden"}' }
        elseif ($key -ceq 'POST /v1/collections') { 201, '{}' }
        elseif ($key -ceq 'POST /v1/collections/churn/batches') { 200, '{}' }
        elseif ($key -cmatch '\APUT /v1/collections/docs/vectors/[123]\z') { 200, '{}' }
        elseif ($key -ceq 'POST /v1/collections/docs/search') { 200, '{"results":[{"id":"1","score":1.0}]}' }
        elseif ($Method -ceq 'GET' -and $path.StartsWith('/v1/collections/') -and $sim.Replies.ContainsKey($path.Substring(16))) { $sim.Replies[$path.Substring(16)] }
        else { throw "simulated gateway: unexpected request $($index + 1)" }
        $none = [Collections.Generic.Dictionary[string, Collections.Generic.IEnumerable[string]]]::new([StringComparer]::OrdinalIgnoreCase)
        return [pscustomobject]@{ StatusCode = $status; Content = $content; Headers = $none }
    }
    # Every attempt reads in the script's order from the first read, and may stop early at a failed read.
    $prefix = "$($sim.Gateway)/v1/collections/"
    $path = if ($Uri.StartsWith($prefix, [StringComparison]::Ordinal)) { $Uri.Substring($prefix.Length) } else { '' }
    if ($path -ceq $sim.Reads[0]) { $sim.Attempts++; $sim.Next = 0 }
    if ($sim.Attempts -gt $sim.Case.Retries + 1) { throw 'simulated gateway: a read beyond the allowed attempts' }
    if ($Method -cne 'GET' -or $sim.Next -ge $sim.Reads.Count -or $path -cne $sim.Reads[$sim.Next] -or $null -ne $Body -or
        $auth -cne "Bearer $($sim.Token)") {
        throw "simulated gateway: unexpected request $Method $Uri"
    }
    $sim.Next++
    $status, $content = $sim.Replies[$path]
    if ($status -ge 400 -and -not $SkipHttpErrorCheck) { throw "Response status code does not indicate success: $status." }
    $age = $sim.Case.Age
    if ($path -ceq $sim.Case.At) { $age = $sim.Case.AtAge }
    $epoch = if ($sim.Case.LagFirst -and $index -eq 0) { '1' } else { '2' }
    $reply = [Collections.Generic.Dictionary[string, Collections.Generic.IEnumerable[string]]]::new([StringComparer]::OrdinalIgnoreCase)
    $reply['x-vlite-applied-sequence'] = [string[]]@('41')
    $reply['x-vlite-epoch'] = [string[]]@($epoch)
    $reply['x-vlite-lineage'] = [string[]]@($sim.Lineage)
    $reply['x-vlite-binding-generation'] = [string[]]@('3')
    if ($age.Count -gt 0) { $reply['x-vlite-applied-age-ms'] = [string[]]$age }
    [pscustomobject]@{ StatusCode = $status; Content = $content; Headers = $reply }
}
function Start-Sleep {
    param([int]$Seconds, [int]$Milliseconds)
    $ageSimulation.Sleeps.Add("$Seconds s $Milliseconds ms")
    if ($ageSimulation.Sleeps.Count -gt $ageSimulation.Case.Retries) { throw 'simulated clock: an unexpected retry' }
}

$assertScript = Join-Path $PSScriptRoot 'standalone-fixture' 'assert.ps1'
$root = Join-Path ([IO.Path]::GetTempPath()) "vlite-reader-age-$([Guid]::NewGuid().ToString('N'))"
New-Item -ItemType Directory -Path $root | Out-Null
try {
    $tokensFile = Join-Path $root 'tokens.txt'
    [IO.File]::WriteAllText($tokensFile, 'VLITE_FIXTURE_TOKENS ' + ([ordered]@{
                tenant = 'synthetic-tenant'; lineage = $ageSimulation.Lineage; credential = 'synthetic-credential'
                token = $ageSimulation.Token; revoked_credential = 'synthetic-revoked'; revoked_token = 'synthetic-revoked-token'
            } | ConvertTo-Json -Compress) + "`n")

    # Age is every read's header values (none: no header); At names one read that carries AtAge instead.
    function Invoke-ReaderRound([hashtable]$Overrides) {
        $settings = @{ Age = @('0'); At = $null; AtAge = @(); LagFirst = $false; MinEpoch = 1; Retries = 0; Phase = 'reader'; FailAt = 0; FailWith = $null }
        foreach ($key in $Overrides.Keys) { $settings[$key] = $Overrides[$key] }
        $ageSimulation.Case = $settings
        $ageSimulation.Requests.Clear(); $ageSimulation.Sleeps.Clear(); $ageSimulation.Attempts = 0; $ageSimulation.Next = 0; $ageSimulation.Session = $null
        $stateDir = Join-Path $root ([Guid]::NewGuid().ToString('N'))
        $result = @{ Output = $null; Failure = $null; Saved = $null; SavedText = $null }
        try {
            $result.Output = @(& $assertScript -GatewayUrl $ageSimulation.Gateway -TokensFile $tokensFile -Phase $settings.Phase -StateDir $stateDir `
                    -MinReaderEpoch $settings.MinEpoch -LocalQualification)
        } catch { $result.Failure = $_.Exception.Message }
        $saved = Join-Path $stateDir "$($settings.Phase)-1.json"
        if (Test-Path -LiteralPath $saved) {
            $result.SavedText = [IO.File]::ReadAllText($saved)
            $result.Saved = $result.SavedText | ConvertFrom-Json -AsHashtable
        }
        $result.Requests = $ageSimulation.Requests.Count
        $result.Sleeps = $ageSimulation.Sleeps.Count
        # The round's session must leave no header behind, whether it passed or threw.
        Assert ($null -ne $ageSimulation.Session -and $ageSimulation.Session.Headers.Count -eq 0) "$($settings.Phase) round left its session headers set"
        $result
    }

    $passing = @(
        @{ Label = 'age 0 ms on every read'; Age = @('0') }
        @{ Label = 'age 10000 ms on every read'; Age = @('10000') }
        @{ Label = 'control: a lagging epoch is retried, then qualifies'; Age = @('0'); LagFirst = $true; MinEpoch = 2; Retries = 1 }
    )
    foreach ($case in $passing) {
        $retries = if ($case.ContainsKey('Retries')) { $case.Retries } else { 0 }
        $r = Invoke-ReaderRound $case
        $label = $case.Label
        Assert ($null -eq $r.Failure) "$label`: the round failed: $($r.Failure)"
        Assert ($r.Output.Count -eq 1 -and $r.Output[0] -ceq "assert reader/1 passed: $readCount reader-backed reads, epochs 2") "$label`: wrong result line"
        # The lagging epoch fails each retried attempt at its first read.
        Assert ($r.Requests -eq $readCount + $retries -and $r.Sleeps -eq $retries) "$label`: $($r.Requests) reads and $($r.Sleeps) retries"
        $saved = $r.Saved
        Assert ($null -ne $saved -and $saved.checks.Count -eq 1 -and $saved.checks[0].name -ceq 'reader answers every data read' -and
            $saved.checks[0].ok -eq $true -and $saved.reader_served_responses -eq $r.Requests) "$label`: wrong saved checks"
        $evidence = $saved.reader_evidence
        Assert ($evidence.attempts -eq $retries + 1 -and $evidence.reads.Count -eq $readCount) "$label`: wrong saved reader evidence"
        for ($i = 0; $i -lt $readCount; $i++) {
            $read = $evidence.reads[$i]
            $path = $ageSimulation.Reads[$i]
            Assert ($read.path -ceq $path -and $read.status -eq $ageSimulation.Replies[$path][0] -and
                $read.reader.applied_age_ms -ceq $case.Age[0] -and $read.reader.lineage -ceq $ageSimulation.Lineage) "$label`: wrong evidence for $path"
        }
    }

    $targets = @('docs/vectors/2', 'churn/vectors/150')
    Assert ($ageSimulation.Replies[$targets[0]][0] -eq 200 -and $ageSimulation.Replies[$targets[1]][0] -eq 404) 'The targets must be a 200 read and an expected 404 read.'
    $ages = @(
        @{ Label = 'missing'; Age = @() }
        @{ Label = 'duplicated, same value'; Age = @('5', '5') }
        @{ Label = 'duplicated, different values'; Age = @('0', '10000') }
        @{ Label = 'duplicated in one header value'; Age = @('5, 5') }
        @{ Label = 'over the bound by 1 ms'; Age = @('10001') }
        @{ Label = 'largest five-digit value'; Age = @('99999') }
        @{ Label = 'over Int32 range'; Age = @('99999999999') }
        @{ Label = 'empty'; Age = @('') }
        @{ Label = 'negative'; Age = @('-1') }
        @{ Label = 'explicit plus sign'; Age = @('+5') }
        @{ Label = 'fractional'; Age = @('5.0') }
        @{ Label = 'exponent'; Age = @('1e3') }
        @{ Label = 'hexadecimal'; Age = @('0x10') }
        @{ Label = 'non-ASCII digit'; Age = @([string][char]0x0665) }
    )
    $refusals = 0
    foreach ($target in $targets) {
        $position = $ageSimulation.Reads.IndexOf($target)
        foreach ($bad in $ages) {
            $label = "$($bad.Label) age on $target ($($ageSimulation.Replies[$target][0]))"
            # Every other read carries the largest qualifying age.
            $r = Invoke-ReaderRound @{ Age = @('10000'); At = $target; AtAge = $bad.Age }
            Assert ($null -eq $r.Output -and $null -ne $r.Failure -and
                $r.Failure.StartsWith("assert reader/1 failed: reader confirmation age ($target ", [StringComparison]::Ordinal)) "$label`: expected an immediate age refusal, got: $($r.Failure)"
            Assert ($r.Sleeps -eq 0 -and $r.Requests -eq $position + 1) "$label`: $($r.Requests) reads and $($r.Sleeps) retries, wanted $($position + 1) reads and none"
            $saved = $r.Saved
            Assert ($null -ne $saved -and $saved.checks.Count -eq 1 -and $saved.checks[0].name -ceq 'reader confirmation age' -and
                $saved.checks[0].ok -eq $false -and $null -eq $saved.reader_evidence -and $saved.reader_served_responses -eq $position + 1) "$label`: wrong saved state"
            $refusals++
        }
    }

    # A request with no response: one failed check with a structured diagnostic, no credit, no retry, no raw text.
    $rawError = 'raw-transport-text Authorization: Bearer synthetic-tenant-token http://user:secret@127.0.0.1:18080/v1/collections'
    $leaks = @('raw-transport-text', 'synthetic-tenant-token', 'synthetic-revoked-token', 'Bearer', '127.0.0.1', 'user:secret', 'Exception')
    $receiptKeys = 'at,checks,consistency_retries,credential,phase,reader_evidence,reader_served_responses,revoked_credential,round,tenant'
    # Control: a complete churn round keeps its receipt shape, with no transport entry.
    $r = Invoke-ReaderRound @{ Phase = 'churn' }
    Assert ($null -eq $r.Failure -and $r.Output.Count -eq 1 -and $r.Output[0] -ceq 'assert churn/1 passed: 44 checks') "churn control: $($r.Failure)"
    Assert ($r.Requests -eq 44 -and $r.Sleeps -eq 0 -and (($r.Saved.Keys | Sort-Object) -join ',') -ceq $receiptKeys -and
        @($r.Saved.checks | Where-Object { $_.ok -eq $true }).Count -eq 44) 'churn control: wrong receipt'
    $transport = @(
        @{ Label = 'churn batch reset'; Phase = 'churn'; FailAt = 12; Type = 'Net.Http.HttpRequestException'; Method = 'POST'; Path = '/v1/collections/churn/batches'; Done = 11; Mutation = $true; Served = 0 }
        @{ Label = 'seed vector write reset'; Phase = 'seed'; FailAt = 5; Type = 'Net.Http.HttpRequestException'; Method = 'PUT'; Path = '/v1/collections/docs/vectors/1'; Done = 4; Mutation = $true; Served = 0 }
        @{ Label = 'seed search timeout'; Phase = 'seed'; FailAt = 11; Type = 'Threading.Tasks.TaskCanceledException'; Method = 'POST'; Path = '/v1/collections/docs/search'; Done = 10; Mutation = $false; Served = 0 }
        @{ Label = 'fresh reader round reset'; Phase = 'reader'; FailAt = 2; Type = 'Net.Http.HttpRequestException'; Method = 'GET'; Path = '/v1/collections/docs/vectors/2'; Done = 0; Mutation = $false; Served = 1 }
    )
    foreach ($case in $transport) {
        $label = $case.Label
        $r = Invoke-ReaderRound @{ Phase = $case.Phase; FailAt = $case.FailAt; FailWith = (New-Object $case.Type $rawError) }
        $unknown = if ($case.Mutation) { '; mutation outcome unknown' } else { '' }
        $want = "assert $($case.Phase)/1 failed: gateway transport (request $($case.FailAt) $($case.Method) $($case.Path) had no usable response$unknown)"
        Assert ($null -eq $r.Output -and $r.Failure -ceq $want) "$label`: expected '$want', got: $($r.Failure)"
        Assert ($r.Requests -eq $case.FailAt -and $r.Sleeps -eq 0) "$label`: $($r.Requests) requests and $($r.Sleeps) retries"
        $saved = $r.Saved
        Assert ($null -ne $saved) "$label`: no receipt saved"
        $last = $saved.checks[-1]
        Assert ($saved.checks.Count -eq $case.Done + 1 -and $last.name -ceq 'gateway transport' -and $last.ok -eq $false -and
            @($saved.checks | Where-Object { $_.ok -eq $true }).Count -eq $case.Done) "$label`: wrong saved checks"
        Assert ($saved.reader_served_responses -eq $case.Served -and $saved.consistency_retries -eq 0 -and $null -eq $saved.reader_evidence) "$label`: a failed request was credited"
        $failure = $saved.transport_failure
        Assert ((($failure.Keys | Sort-Object) -join ',') -ceq 'ambiguous_mutation,completed_checks,method,path,request' -and
            $failure.request -eq $case.FailAt -and $failure.method -ceq $case.Method -and $failure.path -ceq $case.Path -and
            $failure.completed_checks -eq $case.Done -and $failure.ambiguous_mutation -eq $case.Mutation) "$label`: wrong transport diagnostic"
        foreach ($leak in $leaks) {
            Assert (-not $r.Failure.Contains($leak) -and -not $r.SavedText.Contains($leak)) "$label`: '$leak' leaked into the failure or receipt"
        }
    }

    # Real loopback: the script's own Call/Check/Save with the real cmdlet against a scripted socket gateway.
    # Call's 30 s bounds (asserted above) become $bound here, so a stalled body costs seconds, not half a minute.
    Remove-Item -LiteralPath Function:\Invoke-WebRequest, Function:\Start-Sleep
    $bound = 2
    $operationTimeout = $ageSimulation.OperationTimeout -eq 30
    $parsed = [Management.Automation.Language.Parser]::ParseFile($assertScript, [ref]$null, [ref]$null)
    foreach ($name in 'Call', 'Check', 'Save') {
        $definition = $parsed.Find({ param($n) $n -is [Management.Automation.Language.FunctionDefinitionAst] -and $n.Name -ceq $name }, $true)
        $text = $definition.Extent.Text
        if ($name -ceq 'Call') {
            Assert ($text.Contains('TimeoutSec = 30') -and (-not $operationTimeout -or $text.Contains('OperationTimeoutSeconds = 30'))) 'loopback: Call has no 30 s timeout to shorten'
            $text = $text.Replace('= 30', "= $bound")
        }
        . ([scriptblock]::Create($text))
    }
    $listener = [Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback, 0)
    $listener.Start()
    $wire = [Collections.Concurrent.ConcurrentQueue[string]]::new()
    $clients = [Collections.Concurrent.ConcurrentBag[object]]::new()
    $server = [powershell]::Create().AddScript({
            param($listener, $wire, $clients)
            $connection = 0
            while ($true) {
                try { $client = $listener.AcceptTcpClient() } catch { return }
                $clients.Add($client); $connection++
                $stream = $client.GetStream(); $in = [IO.StreamReader]::new($stream, [Text.Encoding]::ASCII, $false, 1, $true)
                while ($true) {
                    # End of stream (or a reset) anywhere in a request drops the connection instead of spinning on it.
                    try {
                        $line = $in.ReadLine()
                        if ($null -eq $line) { throw 'end of stream' }
                        $auth = '-'; $cookie = '-'; $length = 0
                        while (($header = $in.ReadLine()) -cne '') {
                            if ($null -eq $header) { throw 'end of stream' }
                            if ($header -match '^authorization:\s*(.*)$') { $auth = $Matches[1] }
                            if ($header -match '^cookie:\s*(.*)$') { $cookie = $Matches[1] }
                            if ($header -match '^content-length:\s*(\d+)$') { $length = [int]$Matches[1] }
                        }
                        $buffer = [char[]]::new($length); $read = 0
                        while ($read -lt $length) {
                            $count = $in.Read($buffer, $read, $length - $read)
                            if ($count -le 0) { throw 'end of stream' }
                            $read += $count
                        }
                    } catch { break }
                    $method, $path = $line.Split(' ')[0, 1]
                    $wire.Enqueue("$connection $method $path auth=$auth cookie=$cookie")
                    if ($path -ceq '/v1/abort') { break }
                    if ($path -ceq '/v1/stall') {
                        # Headers and part of the promised body, then silence until the client gives up or a 10 s
                        # watchdog closes the connection, so a client without a body bound cannot hang the test.
                        $bytes = [Text.Encoding]::ASCII.GetBytes("HTTP/1.1 200 OK`r`nContent-Type: application/json`r`nContent-Length: 100`r`n`r`n{`"partial")
                        $stream.Write($bytes, 0, $bytes.Length); $stream.Flush()
                        $null = $client.Client.Poll(10000000, [Net.Sockets.SelectMode]::SelectRead)
                        break
                    }
                    $reply = switch ($path) {
                        '/v1/cookie' { "HTTP/1.1 200 OK`r`nSet-Cookie: vlite_fixture=synthetic; Path=/`r`nContent-Length: 2`r`n`r`n{}" }
                        '/v1/redirect' { "HTTP/1.1 302 Found`r`nLocation: /v1/elsewhere`r`nContent-Length: 0`r`n`r`n" }
                        default { "HTTP/1.1 200 OK`r`nContent-Length: 2`r`n`r`n{}" }
                    }
                    $bytes = [Text.Encoding]::ASCII.GetBytes($reply); $stream.Write($bytes, 0, $bytes.Length); $stream.Flush()
                }
                $client.Dispose()
            }
        }).AddArgument($listener).AddArgument($wire).AddArgument($clients)
    $serving = $server.BeginInvoke()
    $session = [Microsoft.PowerShell.Commands.WebRequestSession]::new()
    try {
        $GatewayUrl = "http://127.0.0.1:$($listener.LocalEndpoint.Port)"
        $Phase = 'loopback'; $Round = 1; $StateDir = Join-Path $root 'loopback'
        $tokens = [pscustomobject]@{ tenant = 'synthetic-tenant'; credential = 'synthetic-credential'; revoked_credential = 'synthetic-revoked' }
        $checks = [Collections.Generic.List[object]]::new()
        $script:requests = 0; $script:readerServed = 0; $script:lagRetries = 0; $script:readerEvidence = $null; $script:transportFailure = $null
        # A token, then none, then the revoked token, then none: neither a token nor a cookie carries over.
        $statuses = @((Call GET /v1/cookie 'synthetic-tenant-token' '').Status, (Call GET /v1/plain '' '').Status,
            (Call GET /v1/plain 'synthetic-revoked-token' '').Status, (Call GET /v1/plain '' '').Status)
        Assert (($statuses -join ',') -ceq '200,200,200,200' -and $session.Headers.Count -eq 0) "loopback: statuses $($statuses -join ',')"
        $failures = @{}; $elapsed = @{}
        foreach ($attempt in @(@('GET', '/v1/redirect', ''), @('POST', '/v1/stall', '{"name":"synthetic"}'), @('POST', '/v1/abort', '{"name":"synthetic"}'))) {
            $clock = [Diagnostics.Stopwatch]::StartNew()
            try { $null = Call $attempt[0] $attempt[1] 'synthetic-tenant-token' $attempt[2]; $failures[$attempt[1]] = 'no failure' }
            catch { $failures[$attempt[1]] = $_.Exception.Message }
            $elapsed[$attempt[1]] = $clock.Elapsed.TotalSeconds
            Assert ($session.Headers.Count -eq 0) "loopback: $($attempt[1]) left session headers set"
            $receipt = [IO.File]::ReadAllText((Join-Path $StateDir 'loopback-1.json'))
            foreach ($leak in $leaks + 'synthetic-tenant-token', 'vlite_fixture', 'HttpRequestException', 'redirect count', 'partial', 'Timeout') {
                Assert (-not $receipt.Contains($leak) -and -not $failures[$attempt[1]].Contains($leak)) "loopback: '$leak' leaked for $($attempt[1])"
            }
            $receipt = $receipt | ConvertFrom-Json
            Assert ($receipt.transport_failure.path -ceq $attempt[1] -and $receipt.checks[-1].ok -eq $false -and $receipt.reader_served_responses -eq 0) "loopback: wrong receipt for $($attempt[1])"
            $checks.Clear(); $script:transportFailure = $null
        }
        Assert ($failures['/v1/redirect'] -ceq 'assert loopback/1 failed: gateway transport (request 5 GET /v1/redirect had no usable response)') "loopback redirect: $($failures['/v1/redirect'])"
        # A body that stalls after its headers on an ambiguous POST is never credited, and is bounded where the cmdlet can.
        Assert ($failures['/v1/stall'] -ceq 'assert loopback/1 failed: gateway transport (request 6 POST /v1/stall had no usable response; mutation outcome unknown)') "loopback stall: $($failures['/v1/stall'])"
        Assert (-not $operationTimeout -or $elapsed['/v1/stall'] -lt $bound + 4) "loopback stall: body unbounded, $([int]$elapsed['/v1/stall']) s with a $bound s bound"
        Assert ($failures['/v1/abort'] -ceq 'assert loopback/1 failed: gateway transport (request 7 POST /v1/abort had no usable response; mutation outcome unknown)') "loopback abort: $($failures['/v1/abort'])"
    } finally {
        # A session is disposable only from PowerShell 7.4, as in the script.
        if ($session -is [IDisposable]) { $session.Dispose() }
        $listener.Stop()
        foreach ($client in $clients) { $client.Dispose() }
        $null = $serving.AsyncWaitHandle.WaitOne(5000); $server.Dispose()
    }
    $seen = @($wire.ToArray())
    $expected = @('GET /v1/cookie auth=Bearer synthetic-tenant-token cookie=-', 'GET /v1/plain auth=- cookie=-',
        'GET /v1/plain auth=Bearer synthetic-revoked-token cookie=-', 'GET /v1/plain auth=- cookie=-',
        'GET /v1/redirect auth=Bearer synthetic-tenant-token cookie=-', 'POST /v1/stall auth=Bearer synthetic-tenant-token cookie=-',
        'POST /v1/abort auth=Bearer synthetic-tenant-token cookie=-')
    # The redirect target is never requested and the stalled and aborted mutations are each sent once.
    Assert ((($seen | ForEach-Object { $_.Substring($_.IndexOf(' ') + 1) }) -join '|') -ceq ($expected -join '|')) "loopback wire: $($seen -join ' | ')"
    # One persistent connection serves the round until the stall drops it (the cmdlet keeps a session's client from 7.4).
    $connections = @($seen[0..5] | ForEach-Object { $_.Split(' ')[0] } | Sort-Object -Unique)
    Assert ($PSVersionTable.PSVersion -lt [version]'7.4' -or $connections.Count -eq 1) "loopback: $($connections.Count) connections for one session"
} finally {
    Remove-Item -LiteralPath $root -Recurse -Force
}

"PASS: standalone reader age ($($passing.Count) qualifying rounds, $refusals immediate refusals, $($transport.Count) transport failures, real loopback session on $($connections.Count) connection(s))."
