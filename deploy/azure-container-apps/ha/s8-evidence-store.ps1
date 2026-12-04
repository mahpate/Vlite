#Requires -Version 5.1
<#
DD-009 S8 evidence store: the create-only publisher behind the C4 collector's retention
(dd009-s8-c4-evidence.md, Retention and Producer inputs P4; decisions 35(e) and 36 item 6).

The evidence container (s8-evidence) is in the archive's storage account (vhas8<runId>). Shared Key
access is disabled there, so the only authorization is an Entra bearer token: the run actor is the one
writer (Storage Blob Data Contributor on the container) and drv only reads. Nothing here builds Shared
Key, SAS or account-key authorization; a target, URL or header that would refuses.

Assert-VLiteS8EvidenceTarget Target                 -> refuses `target` unless exactly @{account; container; prefix}
New-VLiteS8EvidenceSender [TimeoutSeconds] [-Log]   -> the live Send(method, url, body, headers)
New-VLiteS8EvidencePublisher Target [Send] [Sleep] [-Log] -> the C4 Publish(name, bytes, media_type)
Read-VLiteS8EvidenceObject Target Ref [Send] [-Log] -> an ArtifactRef's exact bytes, checked as packet B checks them

-Log is the raw CI job log's path alone (decision 41 W2, the coordinator's ruling of 2026-12-04): its objects are
text/plain only, of at most 64 MiB, the bound D9's S7 reader has for the log. Every other object keeps the 16 MiB
bound and the three media types. A -Log publisher or reader given its own Send needs a -Log Send.

A Send returns @{ StatusCode = <int>; Headers = <case-insensitive map>; Body = <byte[]> }. The live one
sends only GET and PUT, only to https://<account>.blob.core.windows.net/, with an Azure CLI token for
https://storage.azure.com/ under the S8 subscription (refreshed every four minutes, never printed, logged
or put in a message), as one bounded HttpClient request without redirects. It reads the response body
within a byte cap and a deadline (coordinator ruling 5); a body past its deadline refuses `deadline`.

Publish(name, bytes, media_type), where name is objects/<raw SHA-256 of bytes>, relative to the prefix:
- PUT https://{account}.blob.core.windows.net/{container}/{prefix}{name} create-only (If-None-Match: *),
  with Content-MD5. On 201 it reads the blob back and returns the PUT's ETag exactly, quotes included:
  the artifact's retention_revision. The readback's bytes, ETag and Content-Type must all match.
- 409 BlobAlreadyExists (and, defensively, 412 ConditionNotMet) reads the blob: identical bytes and type
  return its ETag, anything else refuses `conflict`. Nothing is overwritten, deleted or renamed.
- A Send that throws (a body past its deadline included), or a 408, 429 or 5xx, leaves the PUT's outcome
  unknown: the same readback resolves it, and an absent blob gets another create-only PUT, three PUTs in
  all, then `unavailable`.
- Any other status refuses `http <status> <x-ms-error-code>`.
Refusals throw `s8_evidence_refused: <rule>`.
#>

# qualify-disposable-writer.ps1 loads this module, so it is imported only when this loads alone.
if (-not (Test-Path Function:\Invoke-VLiteS8PhaseTwo)) { . (Join-Path $PSScriptRoot 'qualify-disposable-writer.ps1') }

# x-ms-version on every request. Entra bearer authorization needs 2017-11-09 or later; 2023-11-03 is a GA
# Blob service version with everything used here: a create-only Put Blob through If-None-Match: * (409
# BlobAlreadyExists when the blob exists), the transactional Content-MD5 check (400 Md5Mismatch) and
# x-ms-error-code on errors. One pinned version keeps those semantics fixed for the whole campaign
# instead of following a library's or the service's default.
$script:VLiteS8EvidenceVersion = '2023-11-03'
$script:VLiteS8EvidenceResource = 'https://storage.azure.com/'
# The largest object, and the largest response body the sender reads.
$script:VLiteS8EvidenceMaxBytes = 16MB
# Coordinator ruling 5 (2026-12-04): the sender reads a response body within this deadline as well as the cap, through
# the ARM transport's Read-VLiteS8BoundedBody. It is the sender's default timeout. The live request has its body
# buffered within its timeout already (ResponseContentRead), so there the deadline is a second bound; a response
# that stalls after its headers refuses `deadline`, an unknown outcome, as an unreadable body is.
$script:VLiteS8EvidenceBodySeconds = 60
# PUTs per publish, the first included, with a fixed backoff between them.
$script:VLiteS8EvidenceAttempts = 3
$script:VLiteS8EvidenceBackoffSeconds = 2
$script:VLiteS8EvidenceMediaTypes = @('application/json', 'application/x-ndjson', 'text/plain')
# The log path (-Log): a raw CI job log, retained as text/plain within D9's 64 MiB log bound (decision 41 W2).
$script:VLiteS8EvidenceLogMaxBytes = 64MB
$script:VLiteS8EvidenceLogMediaTypes = @('text/plain')
# A strong ETag exactly as the service returns it: quoted, at most 128 characters (C4's ETag grammar).
$script:VLiteS8EvidenceEtagPattern = '\A"[\x21-\x7e]{1,126}"\z'
# Container names: 3-63 lowercase letters, digits and single hyphens, alphanumeric at both ends.
$script:VLiteS8EvidenceContainerPattern = '[a-z0-9](?:[a-z0-9]|-(?=[a-z0-9])){2,62}'
# A path segment never ends in '.': .NET Framework's Uri strips a segment's trailing dots, so 5.1 would
# address another blob. That also refuses the '.' and '..' segments.
$script:VLiteS8EvidenceSegmentPattern = '[a-z0-9._-]*[a-z0-9_-]'

function Get-VLiteS8EvidenceLimits([switch]$Log) {
    # The log path's bound and media type, or every other object's.
    if ($Log) { return @{ MaxBytes = $script:VLiteS8EvidenceLogMaxBytes; MediaTypes = $script:VLiteS8EvidenceLogMediaTypes } }
    return @{ MaxBytes = $script:VLiteS8EvidenceMaxBytes; MediaTypes = $script:VLiteS8EvidenceMediaTypes }
}

function Assert-VLiteS8EvidenceTarget($Target) {
    # get_Keys and get_Count: a key named Keys or Count would otherwise answer .Keys or .Count itself.
    if ($Target -isnot [Collections.IDictionary] -or $Target.get_Count() -ne 3) { throw 's8_evidence_refused: target' }
    foreach ($key in @($Target.get_Keys())) {
        if ($key -isnot [string] -or $key -cnotin @('account', 'container', 'prefix')) { throw 's8_evidence_refused: target' }
    }
    $account = $Target['account']
    $container = $Target['container']
    $prefix = $Target['prefix']
    if ($account -isnot [string] -or $account -cnotmatch '\A[a-z0-9]{3,24}\z') { throw 's8_evidence_refused: target' }
    if ($container -isnot [string] -or $container -cnotmatch "\A$script:VLiteS8EvidenceContainerPattern\z") { throw 's8_evidence_refused: target' }
    # Empty, or segments each ending in '/': no leading '/', no empty segment.
    if ($prefix -isnot [string] -or $prefix.Length -gt 256 -or
        $prefix -cnotmatch "\A(?:$script:VLiteS8EvidenceSegmentPattern/)*\z") { throw 's8_evidence_refused: target' }
}

function Get-VLiteS8EvidenceTokenArguments {
    # The storage token request: the S8 subscription, never the CLI default, as Get-VLiteS8ArmTokenArguments.
    return @('account', 'get-access-token', '--subscription', $script:VLiteS8Subscription, '--resource',
        $script:VLiteS8EvidenceResource, '--query', 'accessToken', '--output', 'tsv', '--only-show-errors')
}

function Test-VLiteS8EvidenceUrl([string]$Url) {
    # A blob URL with no query (so never a SAS), fragment, user, port or escape, and no dot segment.
    $pattern = "\Ahttps://[a-z0-9]{3,24}\.blob\.core\.windows\.net/$script:VLiteS8EvidenceContainerPattern(?:/$script:VLiteS8EvidenceSegmentPattern)+\z"
    if ($Url.Length -gt 2048 -or $Url -cnotmatch $pattern) { return $false }
    $uri = $null
    return ([Uri]::TryCreate($Url, [UriKind]::Absolute, [ref]$uri) -and $uri.AbsoluteUri -ceq $Url)
}

function Get-VLiteS8EvidenceMd5([byte[]]$Bytes) {
    # Content-MD5 is transactional integrity only: the service refuses a body that arrived altered.
    $algorithm = [Security.Cryptography.MD5]::Create()
    try { return [Convert]::ToBase64String($algorithm.ComputeHash($Bytes)) } finally { $algorithm.Dispose() }
}

function Test-VLiteS8EvidenceSameBytes($Left, $Right) {
    return ($Left -is [byte[]] -and $Right -is [byte[]] -and $Left.Length -eq $Right.Length -and
        [Linq.Enumerable]::SequenceEqual($Left, $Right))
}

function Get-VLiteS8EvidenceHeader($Headers, [string]$Name) {
    # Header names are case-insensitive. A name present twice (a case-sensitive map) or a value that is
    # not one string is no value.
    $values = @(foreach ($key in @($Headers.get_Keys())) {
        if ([string]::Equals([string]$key, $Name, [StringComparison]::OrdinalIgnoreCase)) { ,$Headers[$key] }
    })
    if ($values.Count -ne 1 -or $values[0] -isnot [string]) { return $null }
    return $values[0]
}

function Get-VLiteS8EvidenceErrorCode($Response) {
    if ($null -eq $Response) { return '' }
    $code = Get-VLiteS8EvidenceHeader $Response.Headers 'x-ms-error-code'
    if ($code -is [string] -and $code -cmatch '\A[A-Za-z][A-Za-z0-9]{0,99}\z') { return $code }
    return ''
}

function Get-VLiteS8EvidenceHttpRefusal($Response) {
    # The status and the service's error code only: never a header value, a body or a token.
    return ("s8_evidence_refused: http $($Response.StatusCode) $(Get-VLiteS8EvidenceErrorCode $Response)").TrimEnd()
}

function Test-VLiteS8EvidenceUnknown($Response) {
    # The request's outcome is unknown: the Send threw or answered malformed, or the service said 408, 429 or 5xx.
    return ($null -eq $Response -or $Response.StatusCode -eq 408 -or $Response.StatusCode -eq 429 -or
        ($Response.StatusCode -ge 500 -and $Response.StatusCode -le 599))
}

function Test-VLiteS8EvidenceRequestHeaders($State, [string]$Method, [byte[]]$Body, $Headers) {
    # Exactly the publisher's headers: a GET carries x-ms-version alone, a PUT the five create-only ones.
    # No Authorization, SAS, copy-source or conditional read header can come from a caller.
    if ($Headers -isnot [Collections.IDictionary]) { return $false }
    $names = [string[]]@(foreach ($key in @($Headers.get_Keys())) { [string]$key })
    [Array]::Sort($names, [StringComparer]::Ordinal)
    $wanted = 'x-ms-version'
    if ($Method -ceq 'PUT') { $wanted = 'Content-MD5,Content-Type,If-None-Match,x-ms-blob-type,x-ms-version' }
    if (($names -join ',') -cne $wanted) { return $false }
    foreach ($name in $names) {
        if ($Headers[$name] -isnot [string] -or $Headers[$name] -cnotmatch '\A[\x21-\x7e]{1,128}\z') { return $false }
    }
    if ($Headers['x-ms-version'] -cne $State.Version) { return $false }
    if ($Method -cne 'PUT') { return $true }
    return ($Headers['If-None-Match'] -ceq '*' -and $Headers['x-ms-blob-type'] -ceq 'BlockBlob' -and
        $Headers['Content-Type'] -cin $State.MediaTypes -and $Headers['Content-MD5'] -ceq (Get-VLiteS8EvidenceMd5 $Body))
}

function ConvertFrom-VLiteS8EvidenceResponseHeaders($Response) {
    # One case-insensitive map of the response and content headers: ETag and x-ms-error-code are response
    # headers, Content-Type and Content-Length content headers. A repeated header's values join with ','.
    $map = [Collections.Generic.Dictionary[string, string]]::new([StringComparer]::OrdinalIgnoreCase)
    $headers = @($Response.Headers)
    if ($null -ne $Response.Content) { $headers += @($Response.Content.Headers) }
    foreach ($header in $headers) {
        $value = @($header.Value) -join ','
        if ($map.ContainsKey($header.Key)) { $value = $map[$header.Key] + ',' + $value }
        $map[$header.Key] = $value
    }
    return $map
}

function Read-VLiteS8EvidenceResponseBody($Response, [long]$MaxBytes, [int]$DeadlineMilliseconds) {
    # A hard byte cap and a deadline, through Read-VLiteS8BoundedBody (coordinator ruling 5): a declared length over
    # the cap refuses before reading, and so does the first read past it; a body past its deadline refuses `deadline`,
    # its response disposed; any other failure of the read refuses `receive`. No message from below is kept.
    if ($null -eq $Response.Content) { return ,([byte[]]::new(0)) }
    $declared = $Response.Content.Headers.ContentLength
    try { $bytes = Read-VLiteS8BoundedBody $Response $MaxBytes $DeadlineMilliseconds 's8_evidence_refused: response-size' }
    catch {
        if ($_.Exception.Message -ceq 's8_evidence_refused: response-size') { throw 's8_evidence_refused: response-size' }
        if ($_.Exception.Message -ceq $script:VLiteS8BodyDeadlineError) { throw 's8_evidence_refused: deadline' }
        throw 's8_evidence_refused: receive'
    }
    if ($null -ne $declared -and $bytes.Length -ne $declared) { throw 's8_evidence_refused: receive' }
    return ,$bytes
}

function Invoke-VLiteS8EvidenceSend($State, [string]$Method, [string]$Url, [byte[]]$Body, $Headers) {
    # Every refusal comes before the token: a request this sender would not make never reaches Azure CLI.
    if ($Method -cne 'GET' -and $Method -cne 'PUT') { throw 's8_evidence_refused: method' }
    if (-not (Test-VLiteS8EvidenceUrl $Url)) { throw 's8_evidence_refused: url' }
    if (($Method -ceq 'PUT') -ne ($null -ne $Body) -or ($null -ne $Body -and $Body.Length -gt $State.MaxBytes)) { throw 's8_evidence_refused: body' }
    if (-not (Test-VLiteS8EvidenceRequestHeaders $State $Method $Body $Headers)) { throw 's8_evidence_refused: header' }
    $now = & $State.Clock
    if ($null -eq $State.Token -or ($now - $State.TokenAt).TotalMinutes -gt 4) {
        $State.Token = $null
        $token = ''
        try { $token = (@(& $State.TokenRunner $State.TokenArguments) -join '').Trim() } catch { $token = '' }
        # An RFC 6750 b64token: nothing that could end the header or start another.
        if ($token.Length -lt 16 -or $token.Length -gt 16384 -or $token -cnotmatch '\A[A-Za-z0-9._~+/-]+=*\z') { throw 's8_evidence_refused: token' }
        $State.Token = $token
        $State.TokenAt = $now
    }
    if ($PSVersionTable.PSEdition -ceq 'Desktop') { Add-Type -AssemblyName System.Net.Http }
    $verb = [Net.Http.HttpMethod]::Get
    if ($Method -ceq 'PUT') { $verb = [Net.Http.HttpMethod]::Put }
    $request = [Net.Http.HttpRequestMessage]::new($verb, [Uri]::new($Url))
    $handler = $null
    $client = $null
    $response = $null
    try {
        $request.Headers.Authorization = [Net.Http.Headers.AuthenticationHeaderValue]::new('Bearer', $State.Token)
        $names = @('x-ms-version')
        if ($Method -ceq 'PUT') {
            $names = @('x-ms-version', 'x-ms-blob-type', 'If-None-Match')
            $request.Content = [Net.Http.ByteArrayContent]::new($Body)
            $request.Content.Headers.ContentType = [Net.Http.Headers.MediaTypeHeaderValue]::new($Headers['Content-Type'])
            $request.Content.Headers.ContentMD5 = [Convert]::FromBase64String($Headers['Content-MD5'])
        }
        foreach ($name in $names) {
            if (-not $request.Headers.TryAddWithoutValidation($name, $Headers[$name])) { throw 's8_evidence_refused: header' }
        }
        try {
            if ($null -ne $State.Exchange) { $response = & $State.Exchange $request $State.Timeout }
            else {
                # ResponseContentRead: the timeout bounds the whole exchange, and HttpClient buffers no more than the cap.
                $handler = [Net.Http.HttpClientHandler]::new()
                $handler.AllowAutoRedirect = $false
                $client = [Net.Http.HttpClient]::new($handler)
                $client.Timeout = [TimeSpan]::FromSeconds($State.Timeout)
                $client.MaxResponseContentBufferSize = $State.MaxBytes
                $response = $client.SendAsync($request, [Net.Http.HttpCompletionOption]::ResponseContentRead).GetAwaiter().GetResult()
            }
        } catch { $response = $null }
        # The exception is dropped, never wrapped: no message from below reaches the caller.
        if ($response -isnot [Net.Http.HttpResponseMessage]) { throw 's8_evidence_refused: send' }
        $responseBody = Read-VLiteS8EvidenceResponseBody $response $State.MaxBytes $State.BodyDeadline
        return @{ StatusCode = [int]$response.StatusCode; Headers = (ConvertFrom-VLiteS8EvidenceResponseHeaders $response); Body = $responseBody }
    } finally {
        if ($response -is [IDisposable]) { $response.Dispose() }
        if ($null -ne $client) { $client.Dispose() }
        if ($null -ne $handler) { $handler.Dispose() }
        $request.Dispose()
    }
}

function New-VLiteS8EvidenceSender {
    # The live Send. TokenRunner (Azure CLI), Exchange (the HttpClient request) and Clock are the suites'
    # seams; the defaults are the live ones. The token stays in this closure only. BodyDeadlineMilliseconds bounds
    # each response body's read (coordinator ruling 5); the suites shorten it. -Log sends and reads the log path's
    # bodies: text/plain only, within the 64 MiB log bound.
    param([ValidateRange(5, 300)][int]$TimeoutSeconds = 60, [scriptblock]$TokenRunner, [scriptblock]$Exchange, [scriptblock]$Clock,
        [ValidateRange(1, 300000)][int]$BodyDeadlineMilliseconds = 1000 * $script:VLiteS8EvidenceBodySeconds, [switch]$Log)
    if ($null -eq $TokenRunner) {
        $TokenRunner = {
            param([string[]]$Arguments)
            $output = & az @Arguments 2>$null
            if ($LASTEXITCODE -ne 0) { return '' }
            return ($output -join '')
        }
    }
    if ($null -eq $Clock) { $Clock = { [DateTime]::UtcNow } }
    $limits = Get-VLiteS8EvidenceLimits -Log:$Log
    $state = @{ TokenArguments = (Get-VLiteS8EvidenceTokenArguments); TokenRunner = $TokenRunner; Exchange = $Exchange; Clock = $Clock
        Timeout = $TimeoutSeconds; MaxBytes = $limits.MaxBytes; BodyDeadline = $BodyDeadlineMilliseconds
        Version = $script:VLiteS8EvidenceVersion
        MediaTypes = $limits.MediaTypes; Token = $null; TokenAt = [DateTime]::MinValue
        Invoke = ${function:Invoke-VLiteS8EvidenceSend} }
    return {
        param([string]$Method, [string]$Url, [byte[]]$Body, $Headers)
        & $state.Invoke $state $Method $Url $Body $Headers
    }.GetNewClosure()
}

function New-VLiteS8EvidenceState($Target, [scriptblock]$Send, [scriptblock]$Sleep, [switch]$Log) {
    # The closures carry their constants and functions: a closure sees neither this file's script scope nor,
    # outside -File, its functions.
    Assert-VLiteS8EvidenceTarget $Target
    if ($null -eq $Send) { $Send = New-VLiteS8EvidenceSender -Log:$Log }
    if ($null -eq $Sleep) { $Sleep = { param([int]$Seconds) Start-Sleep -Seconds $Seconds } }
    $objectLimits = Get-VLiteS8EvidenceLimits -Log:$Log
    return @{ Base = "https://$($Target['account']).blob.core.windows.net/$($Target['container'])/$($Target['prefix'])"
        Send = $Send; Sleep = $Sleep; Version = $script:VLiteS8EvidenceVersion; MaxBytes = $objectLimits.MaxBytes
        Attempts = $script:VLiteS8EvidenceAttempts; BackoffSeconds = $script:VLiteS8EvidenceBackoffSeconds
        MediaTypes = $objectLimits.MediaTypes; EtagPattern = $script:VLiteS8EvidenceEtagPattern
        Publish = ${function:Invoke-VLiteS8EvidencePublish} }
}

function Invoke-VLiteS8EvidenceRequest($State, [string]$Method, [string]$Url, [byte[]]$Body, $Headers) {
    # One call of the Send. A throw or a malformed answer is $null, an unknown outcome; its message is dropped.
    try { $answer = @(& $State.Send $Method $Url $Body $Headers) } catch { return $null }
    if ($answer.Count -ne 1 -or $answer[0] -isnot [Collections.IDictionary]) { return $null }
    $status = $answer[0]['StatusCode']
    $headers = $answer[0]['Headers']
    $content = $answer[0]['Body']
    if ($null -eq $headers) { $headers = @{} }
    if ($null -eq $content) { $content = [byte[]]::new(0) }
    if ($status -isnot [int] -or $status -lt 100 -or $status -gt 599 -or $headers -isnot [Collections.IDictionary] -or
        $content -isnot [byte[]]) { return $null }
    return @{ StatusCode = $status; Headers = $headers; Body = $content }
}

function Get-VLiteS8EvidenceBlob($State, [string]$Url) {
    # One exact GET with x-ms-version alone, no conditional header (decision 36 amendment 2): present,
    # absent (404 BlobNotFound) or unknown; any other answer refuses.
    $response = Invoke-VLiteS8EvidenceRequest $State 'GET' $Url $null @{ 'x-ms-version' = $State.Version }
    if (Test-VLiteS8EvidenceUnknown $response) { return @{ state = 'unknown' } }
    if ($response.StatusCode -eq 404 -and (Get-VLiteS8EvidenceErrorCode $response) -ceq 'BlobNotFound') { return @{ state = 'absent' } }
    if ($response.StatusCode -ne 200) { throw (Get-VLiteS8EvidenceHttpRefusal $response) }
    return @{ state = 'present'; bytes = $response.Body; etag = (Get-VLiteS8EvidenceHeader $response.Headers 'ETag')
        contentType = (Get-VLiteS8EvidenceHeader $response.Headers 'Content-Type') }
}

function Invoke-VLiteS8EvidencePublish($State, [string]$Name, [byte[]]$Bytes, [string]$MediaType) {
    if ($Name -cnotmatch '\Aobjects/[0-9a-f]{64}\z') { throw 's8_evidence_refused: name' }
    if ($null -eq $Bytes) { throw 's8_evidence_refused: bytes' }
    if ($MediaType -cnotin $State.MediaTypes) { throw 's8_evidence_refused: media-type' }
    if ($Bytes.Length -gt $State.MaxBytes) { throw 's8_evidence_refused: size' }
    # Content addressing, here too: the name is the bytes' raw SHA-256, so one name never holds two contents.
    $Bytes = [byte[]]$Bytes.Clone()
    if ((Get-VLiteS8Sha256 $Bytes) -cne $Name.Substring(8)) { throw 's8_evidence_refused: bytes' }
    $url = $State.Base + $Name
    $headers = @{ 'x-ms-version' = $State.Version; 'x-ms-blob-type' = 'BlockBlob'; 'If-None-Match' = '*'; 'Content-Type' = $MediaType
        'Content-MD5' = (Get-VLiteS8EvidenceMd5 $Bytes) }
    for ($attempt = 1; $attempt -le $State.Attempts; $attempt++) {
        if ($attempt -gt 1) { $null = & $State.Sleep $State.BackoffSeconds }
        $put = Invoke-VLiteS8EvidenceRequest $State 'PUT' $url $Bytes $headers
        if ($null -ne $put -and $put.StatusCode -eq 201) {
            $etag = Get-VLiteS8EvidenceHeader $put.Headers 'ETag'
            if ($etag -cnotmatch $State.EtagPattern) { throw 's8_evidence_refused: etag' }
            # The exact readback: the PUT's ETag is the retention_revision only if this blob carries it.
            $created = Get-VLiteS8EvidenceBlob $State $url
            if ($created.state -cne 'present') { throw 's8_evidence_refused: readback' }
            if (-not (Test-VLiteS8EvidenceSameBytes $created.bytes $Bytes)) { throw 's8_evidence_refused: readback' }
            if ($created.etag -cne $etag) { throw 's8_evidence_refused: readback' }
            if ($created.contentType -cne $MediaType) { throw 's8_evidence_refused: readback' }
            return $etag
        }
        $code = Get-VLiteS8EvidenceErrorCode $put
        $exists = $null -ne $put -and (($put.StatusCode -eq 409 -and $code -ceq 'BlobAlreadyExists') -or
            ($put.StatusCode -eq 412 -and $code -ceq 'ConditionNotMet'))
        if (-not $exists -and -not (Test-VLiteS8EvidenceUnknown $put)) { throw (Get-VLiteS8EvidenceHttpRefusal $put) }
        # The blob exists, or the PUT's outcome is unknown: the blob under this one name decides.
        $found = Get-VLiteS8EvidenceBlob $State $url
        if ($found.state -ceq 'present') {
            if (-not (Test-VLiteS8EvidenceSameBytes $found.bytes $Bytes) -or $found.contentType -cne $MediaType) { throw 's8_evidence_refused: conflict' }
            if ($found.etag -cnotmatch $State.EtagPattern) { throw 's8_evidence_refused: etag' }
            return $found.etag
        }
        # Absent, or unknown again: another create-only PUT is safe, within the bound.
    }
    throw 's8_evidence_refused: unavailable'
}

function New-VLiteS8EvidencePublisher($Target, [scriptblock]$Send, [scriptblock]$Sleep, [switch]$Log) {
    # The C4 Publish (New-VLiteS8C4Retention): name, bytes, media type in; the ETag, exactly, out.
    $state = New-VLiteS8EvidenceState $Target $Send $Sleep -Log:$Log
    return {
        param([string]$Name, [byte[]]$Bytes, [string]$MediaType)
        & $state.Publish $state $Name $Bytes $MediaType
    }.GetNewClosure()
}

function Read-VLiteS8EvidenceObject($Target, $Ref, [scriptblock]$Send, [switch]$Log) {
    # Packet B's check of one ArtifactRef: a bounded GET of {prefix}{name} with no conditional header
    # (decision 36 amendment 2), then the name, length, raw SHA-256, ETag and Content-Type, exactly.
    $state = New-VLiteS8EvidenceState $Target $Send $null -Log:$Log
    $fields = @('name', 'raw_sha256', 'byte_length', 'media_type', 'retention_revision')
    if ($Ref -isnot [Collections.IDictionary] -or $Ref.get_Count() -ne $fields.Count) { throw 's8_evidence_refused: readback' }
    foreach ($key in @($Ref.get_Keys())) {
        if ($key -isnot [string] -or $key -cnotin $fields) { throw 's8_evidence_refused: readback' }
    }
    $hash = $Ref['raw_sha256']
    $length = $Ref['byte_length']
    if ($hash -isnot [string] -or $hash -cnotmatch '\A[0-9a-f]{64}\z' -or $Ref['name'] -cne "objects/$hash") { throw 's8_evidence_refused: readback' }
    if (($length -isnot [int] -and $length -isnot [long]) -or $length -lt 0 -or $length -gt $state.MaxBytes) { throw 's8_evidence_refused: readback' }
    if ($Ref['media_type'] -cnotin $state.MediaTypes -or $Ref['retention_revision'] -isnot [string] -or
        $Ref['retention_revision'] -cnotmatch '\A[\x21-\x7e]{1,128}\z') { throw 's8_evidence_refused: readback' }
    $response = Invoke-VLiteS8EvidenceRequest $state 'GET' ($state.Base + $Ref['name']) $null @{ 'x-ms-version' = $state.Version }
    if ($null -eq $response -or $response.StatusCode -ne 200) { throw 's8_evidence_refused: readback' }
    $bytes = $response.Body
    if ($bytes.Length -ne $length) { throw 's8_evidence_refused: readback' }
    if ((Get-VLiteS8Sha256 $bytes) -cne $hash) { throw 's8_evidence_refused: readback' }
    if ((Get-VLiteS8EvidenceHeader $response.Headers 'ETag') -cne $Ref['retention_revision']) { throw 's8_evidence_refused: readback' }
    if ((Get-VLiteS8EvidenceHeader $response.Headers 'Content-Type') -cne $Ref['media_type']) { throw 's8_evidence_refused: readback' }
    return ,$bytes
}
