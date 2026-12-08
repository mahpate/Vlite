#Requires -Version 5.1
# GitHub raw capture. Identity parsing never replaces the retained response bytes.
# Batch 74 (dd009-s8-safety.md, "ARM transient answers and codeless 404s"): each module loads only where the function the
# capture calls from it is missing, as s8-capacity.ps1 loads the JSON reader, so a harness that already holds them
# (QDW reaches this file through s8-run-composition) never runs either again or resets its script state.
if (-not (Test-Path Function:\Read-VLiteS8BoundedBody)) { . (Join-Path $PSScriptRoot 's8-arm-transport.ps1') }
if (-not (Test-Path Function:\ConvertFrom-VLiteS8Json)) { . (Join-Path $PSScriptRoot 's8-disposable-writer-evidence.ps1') }
if ([string]::Equals($PSVersionTable.PSEdition, 'Desktop', [StringComparison]::Ordinal)) {
    Add-Type -AssemblyName System.Net.Http
}

function Stop-VLiteS8GitHubCapture([string]$Step) {
    throw "s8_github_capture_refused: $Step"
}

function ConvertTo-VLiteS8GitHubNumber($Value, [string]$Step, [switch]$Json) {
    # Do not let PowerShell round a float or coerce a JSON string into an identity.
    if ($Json -and $Value -is [string]) { Stop-VLiteS8GitHubCapture $Step }
    if ($null -eq $Value -or $Value -is [bool] -or $Value -is [double] -or $Value -is [single]) {
        Stop-VLiteS8GitHubCapture $Step
    }
    $number = [uint64]0
    try { $text = [Convert]::ToString($Value, [Globalization.CultureInfo]::InvariantCulture) }
    catch { Stop-VLiteS8GitHubCapture $Step }
    if (-not [uint64]::TryParse($text, [Globalization.NumberStyles]::None,
        [Globalization.CultureInfo]::InvariantCulture, [ref]$number)) { Stop-VLiteS8GitHubCapture $Step }
    return $number
}

function Assert-VLiteS8GitHubNumber($Value, [uint64]$Expected, [string]$Step) {
    if ((ConvertTo-VLiteS8GitHubNumber $Value $Step -Json) -ne ([decimal]$Expected)) {
        Stop-VLiteS8GitHubCapture $Step
    }
}

function Get-VLiteS8GitHubRoot($Repository, $RunId, $Attempt) {
    if ($Repository -isnot [string] -or $Repository -cnotmatch '\A[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+\z' -or
        $Repository -cmatch '(?:\A|/)\.{1,2}(?:/|\z)') { Stop-VLiteS8GitHubCapture 'repository' }
    $run = ConvertTo-VLiteS8GitHubNumber $RunId 'run id'
    $try = ConvertTo-VLiteS8GitHubNumber $Attempt 'attempt'
    if ($run -eq 0) { Stop-VLiteS8GitHubCapture 'run id' }
    if ($try -eq 0) { Stop-VLiteS8GitHubCapture 'attempt' }
    return "https://api.github.com/repos/$Repository/actions/runs/$run/attempts/$try"
}

function New-VLiteS8GitHubSender {
    param([Net.Http.HttpMessageHandler]$Handler = $null, [scriptblock]$TokenSource = $null,
        [int]$TimeoutMilliseconds = 60000)
    if ($TimeoutMilliseconds -lt 1) { Stop-VLiteS8GitHubCapture 'sender timeout' }
    # T2-2 (coordinator, batch 73): a sender missing its handler or its token source is a live default (the network, and gh's
    # GitHub token). It is built only under the command line's live switch (Assert-VLiteS8Live,
    # qualify-disposable-writer.ps1); where that is not loaded, as in this module's own suite, it refuses.
    if ($null -eq $Handler -or $null -eq $TokenSource) {
        if ($null -eq ${function:Assert-VLiteS8Live}) { throw 's8_live_refused: the GitHub sender (only the command line runs a live default)' }
        Assert-VLiteS8Live 'the GitHub sender'
    }
    if ($null -eq $TokenSource) {
        $TokenSource = {
            $value = & gh auth token --hostname github.com 2>$null
            if ($LASTEXITCODE -ne 0) { throw 'token unavailable' }
            $value
        }
    }
    $state = @{ Handler = $Handler; TokenSource = $TokenSource; Timeout = $TimeoutMilliseconds
        ReadBody = ${function:Read-VLiteS8BoundedBody}; DeadlineError = $script:VLiteS8BodyDeadlineError }
    return {
        param([string]$Url, [long]$MaxBytes, [string]$Step, [bool]$Anonymous = $false)
        $failure = "$Step request"
        $handler = $null; $client = $null; $request = $null; $response = $null
        $tokenOutput = $null; $token = $null
        try {
            $uri = $null
            if (-not [Uri]::TryCreate($Url, [UriKind]::Absolute, [ref]$uri) -or
                -not [string]::Equals($uri.Scheme, 'https', [StringComparison]::Ordinal) -or
                $uri.UserInfo.Length -ne 0 -or $uri.Fragment.Length -ne 0 -or $MaxBytes -lt 1) {
                throw 'invalid request'
            }
            $api = -not $Anonymous -and [string]::Equals($uri.Host, 'api.github.com', [StringComparison]::Ordinal) -and $uri.IsDefaultPort
            $handler = $state.Handler
            if ($null -eq $handler) { $handler = [Net.Http.HttpClientHandler]::new() }
            if ($handler -is [Net.Http.HttpClientHandler]) {
                # A started handler throws on any property set, even of the same value: set only a difference,
                # so an injected handler is reusable, and a started one that would follow redirects refuses.
                $decoding = [Net.DecompressionMethods]::GZip -bor [Net.DecompressionMethods]::Deflate
                if ($handler.AllowAutoRedirect) { $handler.AllowAutoRedirect = $false }
                if ($handler.AutomaticDecompression -ne ([int]$decoding)) { $handler.AutomaticDecompression = $decoding }
            }
            $client = [Net.Http.HttpClient]::new($handler, $false)
            $client.Timeout = [TimeSpan]::FromMilliseconds($state.Timeout)
            $request = [Net.Http.HttpRequestMessage]::new([Net.Http.HttpMethod]::Get, $uri)
            if ($api) {
                $failure = "$Step token"
                # Capture ALL streams, including Write-Host/information and terminating errors.
                $tokenOutput = @(& $state.TokenSource *>&1)
                if ($tokenOutput.Count -ne 1 -or $tokenOutput[0] -isnot [string] -or
                    [string]::IsNullOrWhiteSpace($tokenOutput[0]) -or $tokenOutput[0] -cmatch '[\r\n]') {
                    throw 'token unavailable'
                }
                $token = $tokenOutput[0].Trim()
                $request.Headers.Authorization = [Net.Http.Headers.AuthenticationHeaderValue]::new('Bearer', $token)
                $token = $null; $tokenOutput = $null
                $request.Headers.Accept.ParseAdd('application/vnd.github+json')
                $null = $request.Headers.TryAddWithoutValidation('X-GitHub-Api-Version', '2022-11-28')
                $request.Headers.UserAgent.ParseAdd('VLite-S8-GitHub-Capture/1')
            }
            $failure = "$Step request"
            try {
                $response = $client.SendAsync($request, [Net.Http.HttpCompletionOption]::ResponseHeadersRead).GetAwaiter().GetResult()
            } finally { $request.Headers.Authorization = $null }
            $failure = "$Step body"
            $oversized = "s8_github_capture_refused: $Step oversized"
            try { $bytes = & $state.ReadBody $response $MaxBytes $state.Timeout $oversized }
            catch {
                if ([string]::Equals($_.Exception.Message, $oversized, [StringComparison]::Ordinal)) {
                    $failure = "$Step oversized"
                } elseif ([string]::Equals($_.Exception.Message, $state.DeadlineError, [StringComparison]::Ordinal)) {
                    $failure = "$Step deadline"
                }
                throw 'body unavailable'
            }
            $headers = @{}
            foreach ($header in $response.Headers) { $headers[$header.Key] = [string[]]@($header.Value) }
            foreach ($header in $response.Content.Headers) { $headers[$header.Key] = [string[]]@($header.Value) }
            return @{ StatusCode = [int]$response.StatusCode; Body = [byte[]]$bytes; Headers = $headers }
        } catch { throw "s8_github_capture_refused: $failure" }
        finally {
            $token = $null; $tokenOutput = $null
            if ($null -ne $request) { $request.Headers.Authorization = $null; $request.Dispose() }
            if ($null -ne $response) { $response.Dispose() }
            if ($null -ne $client) { $client.Dispose() }
            if ($null -eq $state.Handler -and $null -ne $handler) { $handler.Dispose() }
        }
    }.GetNewClosure()
}

function Invoke-VLiteS8GitHubCapture($Sender, [string]$Url, [long]$MaxBytes, [string]$Step, [int]$Status, [switch]$Anonymous) {
    try { $response = & $Sender $Url $MaxBytes $Step ([bool]$Anonymous) }
    catch {
        # Only the built-in sender's fixed refusal vocabulary is safe to propagate.
        $safe = @('request', 'token', 'body', 'oversized', 'deadline')
        foreach ($suffix in $safe) {
            if ([string]::Equals($_.Exception.Message, "s8_github_capture_refused: $Step $suffix", [StringComparison]::Ordinal)) {
                Stop-VLiteS8GitHubCapture "$Step $suffix"
            }
        }
        Stop-VLiteS8GitHubCapture "$Step sender"
    }
    if ($response -isnot [hashtable] -or $response.Body -isnot [byte[]] -or
        $response.Headers -isnot [hashtable] -or $response.Body.LongLength -gt $MaxBytes) {
        Stop-VLiteS8GitHubCapture "$Step response"
    }
    if ($response.StatusCode -ne ([decimal]$Status)) { Stop-VLiteS8GitHubCapture "$Step status" }
    return $response
}

function Read-VLiteS8GitHubJson($Response, [string]$Step) {
    $types = @($Response.Headers['Content-Type'])
    if ($types.Count -ne 1 -or $types[0] -isnot [string] -or $types[0].ToLowerInvariant() -cnotmatch '\Aapplication/(?:json|vnd\.github\+json)(?:\s*;.*)?\z') {
        Stop-VLiteS8GitHubCapture "$Step JSON content type"
    }
    try {
        $text = [Text.UTF8Encoding]::new($false, $true).GetString($Response.Body)
        if (-not $text.TrimStart().StartsWith('{', [StringComparison]::Ordinal)) { throw 'not an object' }
        $json = ConvertFrom-VLiteS8Json $text
        if ($json -isnot [Collections.IDictionary]) { throw 'not an object' }
        # PowerShell's hashtables are case-insensitive; JSON identity member names are not.
        foreach ($key in @('id', 'run_attempt', 'run_id', 'total_count', 'jobs')) {
            if ($json.Contains($key)) {
                $exact = @($json.Keys | Where-Object { [string]::Equals($_, $key, [StringComparison]::Ordinal) })
                if ($exact.Count -ne 1) { throw 'case-alias identity member' }
            }
        }
        return $json
    } catch { Stop-VLiteS8GitHubCapture "$Step JSON" }
}

function Find-VLiteS8GitHubJob {
    param($Repository, $RunId, $Attempt, [string]$JobName, $Sender)
    $root = Get-VLiteS8GitHubRoot $Repository $RunId $Attempt
    if ([string]::IsNullOrEmpty($JobName)) { Stop-VLiteS8GitHubCapture 'jobs name' }
    $total = $null; $seen = [uint64]0
    $found = [Collections.Generic.List[uint64]]::new()
    $ids = [Collections.Generic.HashSet[uint64]]::new()
    for ($page = 1; ; $page++) {
        if ($page -gt 10) { Stop-VLiteS8GitHubCapture 'jobs pages' }
        $response = Invoke-VLiteS8GitHubCapture $Sender "$root/jobs?per_page=100&page=$page" 1048576 'jobs' 200
        $json = Read-VLiteS8GitHubJson $response 'jobs'
        $count = ConvertTo-VLiteS8GitHubNumber $json.total_count 'jobs total_count' -Json
        if ($null -eq $total) { $total = $count }
        elseif ($count -ne ([decimal]$total)) { Stop-VLiteS8GitHubCapture 'jobs total_count changed' }
        if ($json.jobs -isnot [array] -or $json.jobs.Count -gt 100) { Stop-VLiteS8GitHubCapture 'jobs page' }
        $items = $json.jobs
        $seen += $items.Count
        if ($seen -gt ([decimal]$total) -or ($items.Count -eq 0 -and $seen -lt ([decimal]$total))) { Stop-VLiteS8GitHubCapture 'jobs count' }
        foreach ($item in $items) {
            if ($item -isnot [Collections.IDictionary] -or $item.name -isnot [string]) { Stop-VLiteS8GitHubCapture 'jobs item' }
            $id = ConvertTo-VLiteS8GitHubNumber $item.id 'jobs id' -Json
            if ($id -eq 0 -or -not $ids.Add($id)) { Stop-VLiteS8GitHubCapture 'jobs duplicate id' }
            if ([string]::Equals($item.name, $JobName, [StringComparison]::Ordinal)) { $found.Add($id) }
        }
        if ($seen -eq ([decimal]$total)) { break }
    }
    if ($found.Count -ne 1) { Stop-VLiteS8GitHubCapture 'jobs match count' }
    return $found[0]
}

function Get-VLiteS8GitHubSources {
    param($Repository, $RunId, $Attempt, $JobId, $Sender)
    $root = Get-VLiteS8GitHubRoot $Repository $RunId $Attempt
    $jobNumber = ConvertTo-VLiteS8GitHubNumber $JobId 'job id'
    if ($jobNumber -eq 0) { Stop-VLiteS8GitHubCapture 'job id' }
    $jobUrl = "https://api.github.com/repos/$Repository/actions/jobs/$jobNumber"
    $runResponse = Invoke-VLiteS8GitHubCapture $Sender $root 1048576 'run' 200
    $run = Read-VLiteS8GitHubJson $runResponse 'run'
    Assert-VLiteS8GitHubNumber $run.id $RunId 'run identity'
    Assert-VLiteS8GitHubNumber $run.run_attempt $Attempt 'run attempt'
    $jobResponse = Invoke-VLiteS8GitHubCapture $Sender $jobUrl 1048576 'job' 200
    $job = Read-VLiteS8GitHubJson $jobResponse 'job'
    Assert-VLiteS8GitHubNumber $job.id $JobId 'job identity'
    Assert-VLiteS8GitHubNumber $job.run_id $RunId 'job run'
    Assert-VLiteS8GitHubNumber $job.run_attempt $Attempt 'job attempt'
    $redirect = Invoke-VLiteS8GitHubCapture $Sender "$jobUrl/logs" 1048576 'log redirect' 302
    $locations = @($redirect.Headers['Location'])
    if ($locations.Count -ne 1) { Stop-VLiteS8GitHubCapture 'log location count' }
    $target = $null
    if (-not [Uri]::TryCreate([string]$locations[0], [UriKind]::Absolute, [ref]$target) -or
        -not [string]::Equals($target.Scheme, 'https', [StringComparison]::Ordinal) -or
        -not [string]::IsNullOrEmpty($target.UserInfo) -or $target.Fragment.Length -ne 0) {
        Stop-VLiteS8GitHubCapture 'log location'
    }
    # A signed redirect may itself name api.github.com: it still must not get credentials.
    $logResponse = Invoke-VLiteS8GitHubCapture $Sender $target.AbsoluteUri 67108864 'log' 200 -Anonymous
    return @{ run = $runResponse.Body; job = $jobResponse.Body; log = $logResponse.Body }
}
