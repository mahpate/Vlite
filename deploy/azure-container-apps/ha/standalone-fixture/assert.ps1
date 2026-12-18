#Requires -Version 7.2
# Standalone ACA fixture data/credential assertions (TEST-ONLY, synthetic data).
# Talks only to the fixture gateway URL with the synthetic tenant tokens that
# bootstrap.sh init printed (VLITE_FIXTURE_TOKENS line, saved as TokensFile).
#   -Phase seed     creates collection docs (2 dims) and vectors 1..3; checks
#                   read/search, 401 without/with the revoked token, admin refused.
#   -Phase churn    creates collection churn (256 dims), writes ids 1..300 four
#                   times through atomic batches, then deletes ids 21..300 so a
#                   compaction has real dead bytes to reclaim. Round > 1 expects
#                   the collection to exist (409) and repeats the churn, ending in
#                   the same final state, so a later cycle also has dead bytes.
#   -Phase verify   after a maintenance cycle: same vectors and search result,
#                   same token still valid, revoked token still 401, admin still
#                   refused; churn survivors hold their final vectors and deleted
#                   ids stay 404 (no resurrection); then writes vector
#                   <Round+10> and reads it back. These checks prove gateway
#                   continuity only: any backend (writer or reader) may answer.
#                   Gateway reads route to the reader, which tails the archive,
#                   so seed/churn/verify reads retry up to -ConsistencySeconds
#                   (recorded as consistency_retries) before a check fails.
#   -Phase reader   reader-backed data: every data read (docs 1..3, churn
#                   survivors, deleted churn ids, verify-round vectors < Round+10)
#                   must be answered by the READER, identified by the reader-only
#                   response headers (x-vlite-applied-sequence, x-vlite-lineage =
#                   the tenant lineage, x-vlite-epoch >= -MinReaderEpoch,
#                   x-vlite-applied-age-ms within the fixture's 10 s bound), which
#                   only a --serve-mode reader emits and the gateway forwards only
#                   after its lineage/binding/epoch checks. Retries the whole set
#                   until -ReaderTimeoutSeconds (the reader tails the archive).
# -LocalQualification allows a loopback http gateway (local-topology.py only).
# Writes <StateDir>\<Phase>-<Round>.json and throws on the first failed check. A request with no usable
# response (reset, 30 s connect/header or stalled-body timeout, refused redirect) is that failed check, 'gateway transport', never credited
# nor retried by this script (any resend inside .NET's HTTP stack is beneath it and not counted here); the
# file's transport_failure keeps only its request ordinal, method, fixture path, the count of
# completed checks and whether a mutation was sent whose outcome is unknown.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$GatewayUrl,
    [Parameter(Mandatory)][string]$TokensFile,
    [Parameter(Mandatory)][ValidateSet('seed', 'churn', 'verify', 'reader')][string]$Phase,
    [Parameter(Mandatory)][string]$StateDir,
    [int]$Round = 1,
    # reader phase: the least reader epoch accepted, and how long to wait for it.
    [int]$MinReaderEpoch = 1,
    [int]$ReaderTimeoutSeconds = 180,
    # continuity reads may be served by a reader still tailing a just-made write;
    # each read retries until it matches or this bound (> reader staleness) expires.
    [int]$ConsistencySeconds = 60,
    [switch]$LocalQualification
)
$ErrorActionPreference = 'Stop'
$gatewayPattern = if ($LocalQualification) { '^http://127\.0\.0\.1:\d{1,5}$' } else { '^https://ha-sa-gw-[a-z0-9-]+\.' }
if ($GatewayUrl -cnotmatch $gatewayPattern) { throw 'GatewayUrl must be the standalone fixture gateway (ha-sa-gw-*), or loopback with -LocalQualification.' }
$raw = (Get-Content -LiteralPath $TokensFile -Raw).Trim()
if ($raw.StartsWith('VLITE_FIXTURE_TOKENS ')) { $raw = $raw.Substring(21) }
$tokens = $raw | ConvertFrom-Json
$checks = [Collections.Generic.List[object]]::new()

# One session per assertion round only reuses connections: Call sets the Authorization of that one request on it
# and scrubs headers and cookies around every request, so no credential carries over; redirects are refused.
# From PowerShell 7.4 TimeoutSec bounds only connecting and the headers, so a body stalled after them is
# bounded by a 30 s OperationTimeoutSeconds between reads where the cmdlet has it.
$operationTimeout = (Get-Command Microsoft.PowerShell.Utility\Invoke-WebRequest).Parameters.ContainsKey('OperationTimeoutSeconds')
$session = [Microsoft.PowerShell.Commands.WebRequestSession]::new()
try {
    function Call([string]$Method, [string]$Path, [string]$Token, [string]$Body) {
        $script:requests++
        $session.Headers.Clear()
        foreach ($cookie in $session.Cookies.GetAllCookies()) { $cookie.Expired = $true }
        if ($Token) { $session.Headers['Authorization'] = "Bearer $Token" }
        $request = @{ Method = $Method; Uri = "$GatewayUrl$Path"; WebSession = $session; MaximumRedirection = 0; SkipHttpErrorCheck = $true; TimeoutSec = 30 }
        if ($operationTimeout) { $request.OperationTimeoutSeconds = 30 }
        if ($Body) { $request.Body = $Body; $request.ContentType = 'application/json' }
        try { $response = Invoke-WebRequest @request }
        catch {
            # No response (reset, timeout, refused redirect): keep only what is known, never the raw error, and
            # never credit it or retry it here. A sent mutation (anything but a read or search) may or may not have applied.
            $mutation = $Method -cne 'GET' -and -not $Path.EndsWith('/search', [StringComparison]::Ordinal)
            $script:transportFailure = [ordered]@{ request = $script:requests; method = $Method; path = $Path
                completed_checks = $checks.Count; ambiguous_mutation = $mutation }
            Check 'gateway transport' $false "request $($script:requests) $Method $Path had no usable response$(if ($mutation) { '; mutation outcome unknown' })"
        } finally {
            $session.Headers.Clear()
            foreach ($cookie in $session.Cookies.GetAllCookies()) { $cookie.Expired = $true }
        }
        $reader = $null
        if ($response.Headers['x-vlite-applied-sequence']) {
            $script:readerServed++
            $reader = [ordered]@{ sequence = [string]$response.Headers['x-vlite-applied-sequence']
                epoch = [string]$response.Headers['x-vlite-epoch']; lineage = [string]$response.Headers['x-vlite-lineage']
                applied_age_ms = [string]$response.Headers['x-vlite-applied-age-ms']
                binding_generation = [string]$response.Headers['x-vlite-binding-generation'] }
        }
        [pscustomobject]@{ Status = [int]$response.StatusCode; Body = [string]$response.Content; Reader = $reader }
    }
    function Eventually([string]$Path, [scriptblock]$Accept, [string]$Method = 'GET', [string]$Body = '') {
        $deadline = [DateTimeOffset]::UtcNow.AddSeconds($ConsistencySeconds)
        while ($true) {
            $r = Call $Method $Path $tokens.token $Body
            if (& $Accept $r) { return $r }
            if ([DateTimeOffset]::UtcNow -gt $deadline) { return $r }
            $script:lagRetries++
            Start-Sleep -Milliseconds 500
        }
    }
    $script:lagRetries = 0
    $script:readerServed = 0
    $script:readerEvidence = $null
    $script:requests = 0
    $script:transportFailure = $null
    function Check([string]$Name, [bool]$Ok, [string]$Detail) {
        $checks.Add([ordered]@{ name = $Name; ok = $Ok; detail = $Detail })
        if (-not $Ok) { Save; throw "assert $Phase/$Round failed: $Name ($Detail)" }
    }
    function Save {
        New-Item -ItemType Directory -Force -Path $StateDir | Out-Null
        $receipt = [ordered]@{ phase = $Phase; round = $Round; at = [DateTimeOffset]::UtcNow.ToString('o'); tenant = $tokens.tenant
            credential = $tokens.credential; revoked_credential = $tokens.revoked_credential
            reader_served_responses = $script:readerServed; consistency_retries = $script:lagRetries; reader_evidence = $script:readerEvidence; checks = $checks }
        if ($script:transportFailure) { $receipt.transport_failure = $script:transportFailure }
        $receipt | ConvertTo-Json -Depth 7 | Set-Content -LiteralPath (Join-Path $StateDir "$Phase-$Round.json")
    }
    $seed = @{ 1 = '[1.0,0.0]'; 2 = '[0.0,1.0]'; 3 = '[0.75,0.75]' }
    $churnIds = 300; $churnKeep = 20; $churnDims = 256; $churnPasses = 4
    function ChurnVector([int]$Id, [int]$Pass) {
        , [double[]]@(0..($churnDims - 1) | ForEach-Object { [double](($Id * 31 + $_ * 7 + $Pass * 13) % 97) / 97.0 })
    }

    if ($Phase -ceq 'reader') {
        $deadline = [DateTimeOffset]::UtcNow.AddSeconds($ReaderTimeoutSeconds)
        $wanted = [Collections.Generic.List[object]]::new()
        foreach ($id in 1..3) { $wanted.Add(@("docs/vectors/$id", 200, $seed[$id])) }
        for ($previous = 1; $previous -lt $Round; $previous++) { $wanted.Add(@("docs/vectors/$($previous + 10)", 200, '[0.5,0.5]')) }
        foreach ($id in 1..$churnKeep) { $wanted.Add(@("churn/vectors/$id", 200, $null)) }
        foreach ($id in @(($churnKeep + 1), 150, $churnIds)) { $wanted.Add(@("churn/vectors/$id", 404, $null)) }
        $attempts = 0
        while ($true) {
            $attempts++; $failure = $null; $evidence = [Collections.Generic.List[object]]::new()
            foreach ($item in $wanted) {
                $r = Call GET "/v1/collections/$($item[0])" $tokens.token ''
                $reader = $r.Reader
                if (-not $reader) { $failure = "$($item[0]) answered without reader headers (status $($r.Status))"; break }
                if ($r.Status -in 200, 404 -and
                    ($reader.applied_age_ms -cnotmatch '\A[0-9]{1,5}\z' -or [int]$reader.applied_age_ms -gt 10000)) {
                    Check 'reader confirmation age' $false "$($item[0]) missing, malformed or over 10000 ms"
                }
                if ($reader.lineage -cne $tokens.lineage) { $failure = "$($item[0]) reader lineage $($reader.lineage)"; break }
                if (-not ($reader.epoch -cmatch '^[1-9][0-9]*$') -or [long]$reader.epoch -lt $MinReaderEpoch) { $failure = "$($item[0]) reader epoch '$($reader.epoch)' < $MinReaderEpoch"; break }
                if ($r.Status -ne $item[1]) { $failure = "$($item[0]) reader status $($r.Status), wanted $($item[1])"; break }
                if ($item[1] -eq 200) {
                    $vector = @(($r.Body | ConvertFrom-Json).vector)
                    if ($item[2]) { $same = ($vector | ConvertTo-Json -Compress) -ceq $item[2] }
                    else {
                        $want = ChurnVector ([int]($item[0] -replace '^.*/', '')) $churnPasses
                        $same = $vector.Count -eq $churnDims
                        for ($i = 0; $same -and $i -lt $churnDims; $i++) { $same = [Math]::Abs([double]$vector[$i] - $want[$i]) -lt 1e-5 }
                    }
                    if (-not $same) { $failure = "$($item[0]) reader vector differs"; break }
                }
                $evidence.Add([ordered]@{ path = $item[0]; status = $r.Status; reader = $reader })
            }
            if (-not $failure) { break }
            if ([DateTimeOffset]::UtcNow -gt $deadline) { Check 'reader answers every data read' $false "after $attempts attempts: $failure" }
            Start-Sleep -Seconds 2
        }
        Check 'reader answers every data read' $true "$($evidence.Count) reads, attempt $attempts"
        $epochs = @($evidence | ForEach-Object { [long]$_.reader.epoch } | Sort-Object -Unique)
        $script:readerEvidence = [ordered]@{ attempts = $attempts; epochs = $epochs
            sequences = @($evidence | ForEach-Object { [long]$_.reader.sequence } | Sort-Object -Unique); reads = $evidence }
        Save
        "assert reader/$Round passed: $($evidence.Count) reader-backed reads, epochs $($epochs -join ',')"
        return
    }

    $r = Call GET /v1/collections '' ''
    Check 'no token is 401' ($r.Status -eq 401) "status $($r.Status)"
    $r = Call GET /v1/collections $tokens.revoked_token ''
    Check 'revoked token is 401' ($r.Status -eq 401) "status $($r.Status)"
    $r = Call POST /v1/admin/tenants $tokens.token '{"name":"intruder"}'
    Check 'tenant token cannot administer' ($r.Status -ge 400 -and $r.Status -lt 500) "status $($r.Status)"

    if ($Phase -ceq 'seed') {
        $r = Call POST /v1/collections $tokens.token '{"name":"docs","dimensions":2}'
        Check 'create collection docs' ($r.Status -in 200, 201) "status $($r.Status)"
        foreach ($id in 1..3) {
            $r = Call PUT "/v1/collections/docs/vectors/$id" $tokens.token "{`"vector`":$($seed[$id])}"
            Check "write vector $id" ($r.Status -in 200, 201, 204) "status $($r.Status)"
        }
    }
    foreach ($id in 1..3) {
        $r = Eventually "/v1/collections/docs/vectors/$id" { param($x) $x.Status -eq 200 -and (($x.Body | ConvertFrom-Json).vector | ConvertTo-Json -Compress) -ceq $seed[$id] }
        $vector = if ($r.Status -eq 200) { ($r.Body | ConvertFrom-Json).vector } else { $null }
        Check "vector $id unchanged" ($r.Status -eq 200 -and ($vector | ConvertTo-Json -Compress) -ceq $seed[$id]) "status $($r.Status) body $($r.Body)"
    }
    if ($Phase -ceq 'churn') {
        $r = Call POST /v1/collections $tokens.token "{`"name`":`"churn`",`"dimensions`":$churnDims}"
        # round 1 creates it; later rounds rewrite the same final state for fresh dead bytes.
        $created = if ($Round -eq 1) { @(200, 201) } else { @(409) }
        Check "create collection churn (round $Round)" ($r.Status -in $created) "status $($r.Status)"
        foreach ($pass in 1..$churnPasses) {
            for ($start = 1; $start -le $churnIds; $start += 100) {
                $operations = @($start..([Math]::Min($start + 99, $churnIds)) | ForEach-Object {
                    [ordered]@{ op = 'put'; id = "$_"; vector = (ChurnVector $_ $pass) } })
                $r = Call POST /v1/collections/churn/batches $tokens.token (@{ operations = $operations } | ConvertTo-Json -Depth 4 -Compress)
                Check "churn pass $pass ids $start+" ($r.Status -in 200, 204) "status $($r.Status) body $($r.Body)"
            }
        }
        $operations = @(($churnKeep + 1)..$churnIds | ForEach-Object { [ordered]@{ op = 'delete'; id = "$_" } })
        $r = Call POST /v1/collections/churn/batches $tokens.token (@{ operations = $operations } | ConvertTo-Json -Depth 3 -Compress)
        Check "churn delete ids $($churnKeep + 1)..$churnIds" ($r.Status -in 200, 204) "status $($r.Status) body $($r.Body)"
    }
    if ($Phase -cne 'seed') {
        foreach ($id in 1..$churnKeep) {
            $want = ChurnVector $id $churnPasses
            $r = Eventually "/v1/collections/churn/vectors/$id" { param($x)
                if ($x.Status -ne 200) { return $false }
                $v = @(($x.Body | ConvertFrom-Json).vector)
                if ($v.Count -ne $churnDims) { return $false }
                for ($i = 0; $i -lt $churnDims; $i++) { if ([Math]::Abs([double]$v[$i] - $want[$i]) -ge 1e-5) { return $false } }
                $true }
            $vector = if ($r.Status -eq 200) { @(($r.Body | ConvertFrom-Json).vector) } else { @() }
            $same = $vector.Count -eq $churnDims
            for ($i = 0; $same -and $i -lt $churnDims; $i++) { $same = [Math]::Abs([double]$vector[$i] - $want[$i]) -lt 1e-5 }
            Check "churn survivor $id holds its final vector" $same "status $($r.Status) dims $($vector.Count)"
        }
        foreach ($id in @(($churnKeep + 1), 150, $churnIds)) {
            $r = Eventually "/v1/collections/churn/vectors/$id" { param($x) $x.Status -eq 404 }
            Check "churn deleted $id stays deleted" ($r.Status -eq 404) "status $($r.Status)"
        }
    }
    $r = Eventually /v1/collections/docs/search { param($x) $x.Status -eq 200 -and $x.Body -match '"id"\s*:\s*"?1"?[,}]' } POST '{"vector":[1.0,0.0],"k":1}'
    Check 'search finds vector 1' ($r.Status -eq 200 -and $r.Body -match '"id"\s*:\s*"?1"?[,}]') "status $($r.Status) body $($r.Body)"
    if ($Phase -ceq 'verify') {
        for ($previous = 1; $previous -lt $Round; $previous++) {
            $r = Eventually "/v1/collections/docs/vectors/$($previous + 10)" { param($x) $x.Status -eq 200 }
            Check "earlier round vector $($previous + 10) survived" ($r.Status -eq 200) "status $($r.Status)"
        }
        $r = Call PUT "/v1/collections/docs/vectors/$($Round + 10)" $tokens.token '{"vector":[0.5,0.5]}'
        Check "post-maintenance write $($Round + 10)" ($r.Status -in 200, 201, 204) "status $($r.Status)"
        $r = Eventually "/v1/collections/docs/vectors/$($Round + 10)" { param($x) $x.Status -eq 200 }
        Check "post-maintenance read $($Round + 10)" ($r.Status -eq 200) "status $($r.Status)"
    }
    Save
    "assert $Phase/$Round passed: $($checks.Count) checks"
} finally {
    $session.Headers.Clear()
    if ($session -is [IDisposable]) { $session.Dispose() }
}
