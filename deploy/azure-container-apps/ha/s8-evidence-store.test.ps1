#Requires -Version 5.1
param([switch]$Mutants, [string[]]$MutantIds = @())
$ErrorActionPreference = 'Stop'
# A mutant's run prints the failure that ended it, so each kill is seen to be an assertion's or the module's own.
trap { if ($env:VLITE_S8_EVIDENCE_MUTANT -ceq '1') { [Console]::Out.WriteLine('DECIDING :: ' + ($_.Exception.Message -replace '\s+', ' ')) }; break }
. (Join-Path $PSScriptRoot 's8-az-guard.test-helper.ps1')
$azGuard = Enter-VLiteS8AzGuard
. (Join-Path $PSScriptRoot 's8-evidence-store.ps1')
. (Join-Path $PSScriptRoot 's8-c4-evidence.ps1')
. (Join-Path $PSScriptRoot 's8-body-fake.test-helper.ps1')
# The evidence export's GET state, whose lowercase GETs this sender's Invoke-VLiteS8EvidenceSend makes (batch 80).
. (Join-Path $PSScriptRoot 's8-evidence-export.ps1')
# Pre-go lane 1, F1: a live sender is built for a go mode and candidate, and its first request checks that go itself
# (Assert-VLiteS8LiveGo, qualify-disposable-writer.ps1, whose own cases are in its suite). This suite's senders run
# offline against fixture exchanges. T2-2(c) (coordinator, batch 73): the check passes, each call recorded, only around
# the cases that send through a go-mode sender ($script:PassedGo, then $script:RealLiveGo again); everywhere else the
# real check stands.
$script:LiveGoChecks = [Collections.Generic.List[string]]::new()
$script:RealLiveGo = ${function:Assert-VLiteS8LiveGo}
$script:PassedGo = { param([string]$Mode, [string]$CandidateSha) $script:LiveGoChecks.Add("$Mode $CandidateSha") }
$liveCandidate = 'c' * 40
if ($PSVersionTable.PSEdition -ceq 'Desktop') { Add-Type -AssemblyName System.Net.Http }
$script:Checks = 0
# Every refusal message, fixture service and exchange the suite sees: the end checks them all.
$script:Messages = [Collections.Generic.List[string]]::new()
$script:Services = [Collections.Generic.List[object]]::new()
$script:Exchanges = [Collections.Generic.List[object]]::new()
# A recognizable token that only ever enters through a sender's token runner.
$script:FakeToken = 'eyJ0eXAiOiJKV1QifQ.s8-evidence-fake-token-5c1d.c2lnbmF0dXJl'
function Assert($Value, [string]$Message) {
    $script:Checks++
    if (-not $Value) { throw $Message }
}
function Refuses([scriptblock]$Action, [string]$Rule) {
    $message = ''
    try { $null = & $Action } catch { $message = $_.Exception.Message }
    $script:Messages.Add($message)
    Assert ($message -ceq "s8_evidence_refused: $Rule") "Expected $Rule, got '$message'"
}
function Accepts([scriptblock]$Action, [string]$Label) {
    $message = ''
    try { $null = & $Action } catch { $message = $_.Exception.Message }
    $script:Messages.Add($message)
    Assert ($message -ceq '') "$Label refused: '$message'"
}
function ConvertTo-Bytes([string]$Text) { return ,([Text.UTF8Encoding]::new($false).GetBytes($Text)) }
function Get-Name([byte[]]$Bytes) { return 'objects/' + (Get-VLiteS8Sha256 $Bytes) }
function Get-HeaderList($Headers) {
    # The exact header set as one string: name=value pairs in ordinal name order.
    $names = [string[]]@(foreach ($key in @($Headers.get_Keys())) { [string]$key })
    [Array]::Sort($names, [StringComparer]::Ordinal)
    return (@(foreach ($name in $names) { "$name=$($Headers[$name])" }) -join '; ')
}
function Get-Methods($Service) { return (@($Service.Requests | ForEach-Object { $_.Method }) -join ',') }
function Copy-Map($Map, [hashtable]$Changes) {
    # A copy with changes; a $null change removes the key.
    $copy = @{}
    foreach ($key in @($Map.get_Keys())) { $copy[$key] = $Map[$key] }
    foreach ($key in $Changes.Keys) { if ($null -eq $Changes[$key]) { $copy.Remove($key) } else { $copy[$key] = $Changes[$key] } }
    return $copy
}
function Test-Clean($Value) {
    # The fake token appears nowhere in $Value's JSON form.
    return -not (ConvertTo-Json -InputObject $Value -Depth 8 -Compress).Contains($script:FakeToken)
}
$account = 'vhas80123456789ab'
$containerUrl = "https://$account.blob.core.windows.net/s8-evidence/"
# Vectors computed independently (Python hashlib): the raw SHA-256 and the base64 MD5.
$phase1 = ConvertTo-Bytes '{"phase":1}'
$phase1Sha = '71b4817726a191f6fe6266dc8ec0801834deda1eb2c99127397355918573b8cb'
$phase1Md5 = 'mT9te11Z8LtZyRqcHB9m3w=='
$phase2 = ConvertTo-Bytes '{"phase":2}'
$phase2Sha = 'f3ec4656ffb7aad8582cab37451ca3f981008fd36a9ccebdf44e9b1ba0f1f345'
$line = ConvertTo-Bytes "evidence line`n"
$lineSha = '4700a49ea4a68dcc4083e4d49c3f13b6aa340eeba6e0682d7761a971a2dedd42'
$lineMd5 = 'f9j0yice2kF5wevBJdUojw=='
$emptySha = 'e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855'
$emptyMd5 = '1B2M2Y8AsgTpgAmY7PhCfg=='
$bigSha = '080acf35a507ac9849cfcba47dc2ad83e01b75663a516279c8b9d243b719643e'
$bigMd5 = 'LHq4Wokyg+mMkx6VEa3Rgg=='
# Other bytes of phase 1's length: a forged blob under an artifact's name.
$forged = ConvertTo-Bytes '{"phase":3}'
$evidence = @{ account = $account; container = 's8-evidence'; prefix = 'evidence/' }

function New-BlobService {
    # The evidence container in memory, keyed by URL (ordinal, as blob names are). A PUT is create-only
    # only under If-None-Match: *, and Content-MD5 is checked as the service checks it. Every request is
    # recorded: method, URL, headers, and the body's SHA-256 and length. Faults are taken in order, the
    # first whose Method matches: Throw, or Status with Code, after the request took effect if Commit is
    # set; or replacements in a 201 or 200 answer: ETag ($null drops it), Bytes and ContentType.
    $service = @{ Base = $containerUrl; Blobs = [Collections.Hashtable]::new([StringComparer]::Ordinal); Serial = 0; Writes = 0
        Requests = [Collections.Generic.List[object]]::new(); Faults = [Collections.Generic.List[object]]::new() }
    $service.Send = {
        param([string]$Method, [string]$Url, [byte[]]$Body, $Headers)
        $digest = ''
        $length = -1
        if ($null -ne $Body) {
            $algorithm = [Security.Cryptography.SHA256]::Create()
            try { $digest = ([BitConverter]::ToString($algorithm.ComputeHash($Body))).Replace('-', '').ToLowerInvariant() } finally { $algorithm.Dispose() }
            $length = $Body.Length
        }
        $copy = [ordered]@{}
        if ($Headers -is [Collections.IDictionary]) {
            $names = [string[]]@(foreach ($key in @($Headers.get_Keys())) { [string]$key })
            [Array]::Sort($names, [StringComparer]::Ordinal)
            foreach ($name in $names) { $copy[$name] = $Headers[$name] }
        }
        $service.Requests.Add(@{ Method = $Method; Url = $Url; Headers = $copy; BodySha256 = $digest; BodyLength = $length })
        $fault = @{}
        for ($i = 0; $i -lt $service.Faults.Count; $i++) {
            if ($service.Faults[$i].Method -ceq $Method) { $fault = $service.Faults[$i]; $service.Faults.RemoveAt($i); break }
        }
        $fail = { param([int]$Status, [string]$Code)
            @{ StatusCode = $Status; Headers = @{ 'x-ms-error-code' = $Code }
                Body = [Text.Encoding]::ASCII.GetBytes("<?xml version=`"1.0`" encoding=`"utf-8`"?><Error><Code>$Code</Code></Error>") } }
        $answer = $null
        if (-not ($fault.Contains('Throw') -or $fault.Contains('Status')) -or $fault.Commit -eq $true) {
            if (-not $Url.StartsWith($service.Base, [StringComparison]::Ordinal)) { $answer = & $fail 404 'ContainerNotFound' }
            elseif ($Method -ceq 'PUT') {
                $md5 = ''
                if ($null -ne $Body) {
                    $algorithm = [Security.Cryptography.MD5]::Create()
                    try { $md5 = [Convert]::ToBase64String($algorithm.ComputeHash($Body)) } finally { $algorithm.Dispose() }
                }
                if ($null -eq $Body -or $Headers['x-ms-version'] -isnot [string]) { $answer = & $fail 400 'MissingRequiredHeader' }
                elseif ($Headers['x-ms-blob-type'] -cne 'BlockBlob') { $answer = & $fail 400 'InvalidHeaderValue' }
                elseif ($Headers.Contains('Content-MD5') -and $Headers['Content-MD5'] -cne $md5) { $answer = & $fail 400 'Md5Mismatch' }
                elseif ($service.Blobs.ContainsKey($Url) -and $Headers['If-None-Match'] -ceq '*') { $answer = & $fail 409 'BlobAlreadyExists' }
                else {
                    $service.Serial = $service.Serial + 1
                    $service.Writes = $service.Writes + 1
                    $etag = '"0x8DD' + $service.Serial.ToString('X11') + '"'
                    $type = 'application/octet-stream'
                    if ($Headers['Content-Type'] -is [string]) { $type = $Headers['Content-Type'] }
                    $service.Blobs[$Url] = @{ Bytes = [byte[]]$Body.Clone(); ETag = $etag; ContentType = $type }
                    $answer = @{ StatusCode = 201; Headers = @{ ETag = $etag; 'Content-MD5' = $md5 }; Body = [byte[]]::new(0) }
                }
            } elseif ($Method -ceq 'GET') {
                if ($service.Blobs.ContainsKey($Url)) {
                    $blob = $service.Blobs[$Url]
                    $answer = @{ StatusCode = 200; Body = [byte[]]$blob.Bytes.Clone()
                        Headers = @{ ETag = $blob.ETag; 'Content-Type' = $blob.ContentType; 'Content-Length' = [string]$blob.Bytes.Length } }
                } else { $answer = & $fail 404 'BlobNotFound' }
            } else { $answer = & $fail 400 'UnsupportedHttpVerb' }
        }
        if ($fault.Contains('Throw')) { throw 'fixture blob service: the connection was reset' }
        if ($fault.Contains('Status')) {
            $failure = @{}
            if ($fault.Code) { $failure['x-ms-error-code'] = $fault.Code }
            if ($fault.Contains('RetryAfter')) { $failure['Retry-After'] = $fault.RetryAfter }
            return @{ StatusCode = $fault.Status; Headers = $failure; Body = [byte[]]::new(0) }
        }
        if ($fault.Contains('ETag')) { if ($null -eq $fault.ETag) { $answer.Headers.Remove('ETag') } else { $answer.Headers['ETag'] = $fault.ETag } }
        if ($fault.Contains('ContentType')) { $answer.Headers['Content-Type'] = $fault.ContentType }
        if ($fault.Contains('Bytes')) { $answer.Body = [byte[]]$fault.Bytes.Clone(); $answer.Headers['Content-Length'] = [string]$fault.Bytes.Length }
        return $answer
    }.GetNewClosure()
    $script:Services.Add($service)
    return $service
}
function Add-Blob($Service, [string]$Name, [byte[]]$Bytes, [string]$Type, [string]$Prefix = 'evidence/') {
    # A blob already in the container, with the service's next ETag.
    $Service.Serial = $Service.Serial + 1
    $etag = '"0x8DD' + $Service.Serial.ToString('X11') + '"'
    $Service.Blobs[$Service.Base + $Prefix + $Name] = @{ Bytes = [byte[]]$Bytes.Clone(); ETag = $etag; ContentType = $Type }
    return $etag
}
function New-Case([string]$Prefix = 'evidence/') {
    # A publisher over a fresh fixture service, its backoff recorded instead of slept.
    $target = @{ account = $account; container = 's8-evidence'; prefix = $Prefix }
    $service = New-BlobService
    $sleeps = [Collections.Generic.List[object]]::new()
    $sleep = { param($Seconds) $sleeps.Add($Seconds) }.GetNewClosure()
    return @{ Target = $target; Service = $service; Sleeps = $sleeps; Sleep = $sleep; Prefix = $Prefix
        Publish = (New-VLiteS8EvidencePublisher $target $service.Send $sleep) }
}
function Get-Url($Case, [string]$Name) { return $Case.Service.Base + $Case.Prefix + $Name }
function New-Response([int]$Status, $Headers, [byte[]]$Body) {
    # An HttpResponseMessage as HttpClient hands it over; Content-* headers are content headers.
    $response = [Net.Http.HttpResponseMessage]::new([Enum]::ToObject([Net.HttpStatusCode], $Status))
    if ($null -eq $Body) { $Body = [byte[]]::new(0) }
    $response.Content = [Net.Http.ByteArrayContent]::new($Body)
    if ($null -ne $Headers) {
        foreach ($key in @($Headers.get_Keys())) {
            $collection = $response.Headers
            if ([string]$key -like 'Content-*') { $collection = $response.Content.Headers }
            $null = $collection.TryAddWithoutValidation([string]$key, [string]$Headers[$key])
        }
    }
    return $response
}
function New-Exchange([scriptblock]$Responder) {
    # The sender's HttpClient seam. Each request is recorded, its Authorization header only as whether it
    # is the fake token's Bearer, never its value; $Responder answers it.
    $log = [Collections.Generic.List[object]]::new()
    $token = $script:FakeToken
    $exchange = {
        param($Request, $Timeout)
        $headers = @{}
        foreach ($header in @($Request.Headers)) { if ($header.Key -cne 'Authorization') { $headers[$header.Key] = @($header.Value) -join ',' } }
        $contentHeaders = @{}
        $body = $null
        $digest = ''
        if ($null -ne $Request.Content) {
            foreach ($header in @($Request.Content.Headers)) { $contentHeaders[$header.Key] = @($header.Value) -join ',' }
            $body = $Request.Content.ReadAsByteArrayAsync().GetAwaiter().GetResult()
            $algorithm = [Security.Cryptography.SHA256]::Create()
            try { $digest = ([BitConverter]::ToString($algorithm.ComputeHash($body))).Replace('-', '').ToLowerInvariant() } finally { $algorithm.Dispose() }
        }
        $auth = $Request.Headers.Authorization
        $log.Add(@{ Method = $Request.Method.Method; Url = $Request.RequestUri.AbsoluteUri; Headers = $headers; ContentHeaders = $contentHeaders
            BodySha256 = $digest; Timeout = $Timeout; Bearer = ($null -ne $auth -and $auth.Scheme -ceq 'Bearer' -and $auth.Parameter -ceq $token) })
        return (& $Responder $Request $body)
    }.GetNewClosure()
    $result = @{ Log = $log; Exchange = $exchange }
    $script:Exchanges.Add($result)
    return $result
}
function New-ServiceExchange($Service) {
    # The sender's requests carried to a fixture service, and its answers back as HttpClient messages.
    $send = $Service.Send
    $newResponse = ${function:New-Response}
    return (New-Exchange ({
        param($Request, $Body)
        $headers = @{}
        foreach ($header in @($Request.Headers)) { if ($header.Key -cne 'Authorization') { $headers[$header.Key] = @($header.Value) -join ',' } }
        if ($null -ne $Request.Content) {
            foreach ($header in @($Request.Content.Headers)) { if ($header.Key -cne 'Content-Length') { $headers[$header.Key] = @($header.Value) -join ',' } }
        }
        $answer = & $send $Request.Method.Method $Request.RequestUri.AbsoluteUri $Body $headers
        return (& $newResponse $answer.StatusCode $answer.Headers $answer.Body)
    }.GetNewClosure()))
}
$tokenCalls = [Collections.Generic.List[string]]::new()
$fakeToken = $script:FakeToken
$runner = { param([string[]]$Arguments) $tokenCalls.Add(($Arguments -join ' ')); $fakeToken }.GetNewClosure()
$clock = @{ now = [DateTime]::new(2026, 12, 1, 0, 0, 0, [DateTimeKind]::Utc) }
$clockBlock = { $clock.now }.GetNewClosure()
$getHeaders = @{ 'x-ms-version' = '2023-11-03' }
$putHeaders = @{ 'x-ms-version' = '2023-11-03'; 'x-ms-blob-type' = 'BlockBlob'; 'If-None-Match' = '*'; 'Content-Type' = 'application/json'
    'Content-MD5' = $phase1Md5 }
$blobUrl = $containerUrl + 'evidence/objects/' + $phase1Sha
$newResponse = ${function:New-Response}

# --- The evidence target ----------------------------------------------------------------------------------
foreach ($target in @(
    @{ account = $account; container = 's8-evidence'; prefix = '' }, $evidence,
    [ordered]@{ account = 'abc'; container = 'a1c'; prefix = 'run.1/a_b/-x/...a/a..b/.a/' },
    @{ account = ('a' * 24); container = ('a' + ('-b' * 31)); prefix = (('a' * 255) + '/') }
)) { Accepts { Assert-VLiteS8EvidenceTarget $target } "target $(ConvertTo-Json $target -Compress)" }
$spoofed = @{ account = $account; container = 's8-evidence'; prefix = ''; Keys = @('account', 'container', 'prefix'); Count = 3 }
foreach ($target in @($null, 'https://vhas80123456789ab.blob.core.windows.net/s8-evidence/', @($account, 's8-evidence', ''),
    @{ account = $account; container = 's8-evidence' }, @{ account = $account; container = 's8-evidence'; prefix = ''; endpoint = 'x' },
    @{ account = $account; container = 's8-evidence'; endpoint = '' }, @{ Account = $account; container = 's8-evidence'; prefix = '' }, $spoofed
)) { Refuses { Assert-VLiteS8EvidenceTarget $target } 'target' }
foreach ($change in @(
    @{ account = 'ab' }, @{ account = ('a' * 25) }, @{ account = 'Vhas80123456789ab' }, @{ account = 'vhas8-0123' }, @{ account = 'vhas8.0123' },
    @{ account = '' }, @{ account = 5 },
    @{ container = 'ab' }, @{ container = ('a' * 64) }, @{ container = 'S8-evidence' }, @{ container = 's8--evidence' }, @{ container = '-s8evidence' },
    @{ container = 's8evidence-' }, @{ container = 's8_evidence' }, @{ container = 's8.evidence' }, @{ container = '' },
    @{ prefix = 'evidence' }, @{ prefix = '/evidence/' }, @{ prefix = '/' }, @{ prefix = 'a//' }, @{ prefix = '../' }, @{ prefix = './' },
    @{ prefix = 'a/../' }, @{ prefix = 'a/./' }, @{ prefix = 'a./' }, @{ prefix = 'run.../' }, @{ prefix = 'Evidence/' }, @{ prefix = 'a b/' },
    @{ prefix = 'a%2f/' }, @{ prefix = 'a?/' }, @{ prefix = 'a#/' }, @{ prefix = 'a\/' }, @{ prefix = (('a' * 256) + '/') }, @{ prefix = @('a/') }
)) {
    $target = Copy-Map $evidence $change
    Refuses { Assert-VLiteS8EvidenceTarget $target } 'target'
}
$service = New-BlobService
Refuses { New-VLiteS8EvidencePublisher (Copy-Map $evidence @{ prefix = '../' }) $service.Send } 'target'
Refuses { Read-VLiteS8EvidenceObject (Copy-Map $evidence @{ container = 'S8' }) @{} $service.Send } 'target'
Assert ($service.Requests.Count -eq 0) 'target: a refused target sends nothing'
$case = New-Case
$case.Target.prefix = 'other/'
$null = & $case.Publish (Get-Name $phase1) $phase1 'application/json'
Assert ($case.Service.Requests[0].Url -ceq $blobUrl) 'target: the publisher keeps the target it was built with'

# --- Publish: create-only PUT, exact readback, the ETag exactly ---------------------------------------------
$case = New-Case
$etag = & $case.Publish (Get-Name $phase1) $phase1 'application/json'
$stored = $case.Service.Blobs[$blobUrl]
Assert ($etag -is [string] -and $etag -ceq $stored.ETag -and $etag -cmatch '\A"0x8DD[0-9A-F]{11}"\z') "publish: the service's ETag, quotes included: $etag"
Assert ((Get-Methods $case.Service) -ceq 'PUT,GET') 'publish: one PUT, then one readback GET'
$put = $case.Service.Requests[0]
Assert ($put.Url -ceq 'https://vhas80123456789ab.blob.core.windows.net/s8-evidence/evidence/objects/71b4817726a191f6fe6266dc8ec0801834deda1eb2c99127397355918573b8cb') "publish: the exact URL, $($put.Url)"
Assert ((Get-HeaderList $put.Headers) -ceq "Content-MD5=$phase1Md5; Content-Type=application/json; If-None-Match=*; x-ms-blob-type=BlockBlob; x-ms-version=2023-11-03") "publish: the exact PUT headers, $(Get-HeaderList $put.Headers)"
Assert ($put.BodySha256 -ceq $phase1Sha -and $put.BodyLength -eq 11) 'publish: the PUT body is the exact bytes'
$get = $case.Service.Requests[1]
Assert ($get.Url -ceq $put.Url -and (Get-HeaderList $get.Headers) -ceq 'x-ms-version=2023-11-03' -and $get.BodyLength -eq -1) 'publish: the readback GET carries x-ms-version alone, and no body'
Assert ((Get-VLiteS8Sha256 $stored.Bytes) -ceq $phase1Sha -and $stored.ContentType -ceq 'application/json' -and $case.Service.Writes -eq 1) 'publish: stored once, with the exact bytes and type'
Assert ($case.Sleeps.Count -eq 0) 'publish: no backoff'
$case = New-Case ''
$etag = & $case.Publish "objects/$emptySha" ([byte[]]::new(0)) 'text/plain'
$put = $case.Service.Requests[0]
Assert ($put.Url -ceq "https://vhas80123456789ab.blob.core.windows.net/s8-evidence/objects/$emptySha" -and $put.Headers['Content-MD5'] -ceq $emptyMd5 -and
    $put.Headers['Content-Type'] -ceq 'text/plain' -and $put.BodyLength -eq 0 -and $etag -ceq $case.Service.Blobs[$put.Url].ETag) 'publish: an empty text/plain object, under an empty prefix'
$etag = & $case.Publish "objects/$lineSha" $line 'application/x-ndjson'
$put = $case.Service.Requests[2]
Assert ($put.Headers['Content-MD5'] -ceq $lineMd5 -and $put.Headers['Content-Type'] -ceq 'application/x-ndjson' -and $etag -ceq $case.Service.Blobs[$put.Url].ETag) 'publish: an NDJSON object'

# --- Re-publishing, and conflicts ---------------------------------------------------------------------------
$case = New-Case
$etag = & $case.Publish (Get-Name $phase1) $phase1 'application/json'
$again = & $case.Publish (Get-Name $phase1) $phase1 'application/json'
$fresh = & (New-VLiteS8EvidencePublisher $case.Target $case.Service.Send $case.Sleep) (Get-Name $phase1) $phase1 'application/json'
Assert ($again -ceq $etag -and $fresh -ceq $etag) 'republish: identical bytes return the existing ETag'
Assert ($case.Service.Writes -eq 1 -and $case.Service.Blobs[$blobUrl].ETag -ceq $etag) 'republish: no second PUT body was accepted'
Assert ((Get-Methods $case.Service) -ceq 'PUT,GET,PUT,GET,PUT,GET' -and $case.Service.Requests[2].Headers['If-None-Match'] -ceq '*') 'republish: a create-only PUT, then the readback'
$case = New-Case
$forgedEtag = Add-Blob $case.Service (Get-Name $phase1) $forged 'application/json'
Refuses { & $case.Publish (Get-Name $phase1) $phase1 'application/json' } 'conflict'
$stored = $case.Service.Blobs[$blobUrl]
Assert ((Get-VLiteS8Sha256 $stored.Bytes) -ceq (Get-VLiteS8Sha256 $forged) -and $stored.ETag -ceq $forgedEtag -and $case.Service.Writes -eq 0) 'conflict: the stored blob is unchanged'
Assert ((Get-Methods $case.Service) -ceq 'PUT,GET' -and $case.Sleeps.Count -eq 0) 'conflict: the PUT and its readback, no retry'
$case = New-Case
$null = Add-Blob $case.Service (Get-Name $phase1) $phase1 'text/plain'
Refuses { & $case.Publish (Get-Name $phase1) $phase1 'application/json' } 'conflict'
# An existing blob's ETag becomes the retention_revision only in the strong, quoted form.
$case = New-Case
$null = Add-Blob $case.Service (Get-Name $phase1) $phase1 'application/json'
$case.Service.Faults.Add(@{ Method = 'GET'; ETag = '0x8DD00000000001' })
Refuses { & $case.Publish (Get-Name $phase1) $phase1 'application/json' } 'etag'
$case = New-Case
$existing = Add-Blob $case.Service (Get-Name $phase1) $phase1 'application/json'
$case.Service.Faults.Add(@{ Method = 'PUT'; Status = 412; Code = 'ConditionNotMet' })
Assert ((& $case.Publish (Get-Name $phase1) $phase1 'application/json') -ceq $existing -and (Get-Methods $case.Service) -ceq 'PUT,GET') '412 ConditionNotMet reads the blob, as 409 does'
$case = New-Case
$null = Add-Blob $case.Service (Get-Name $phase1) $forged 'application/json'
$case.Service.Faults.Add(@{ Method = 'PUT'; Status = 412; Code = 'ConditionNotMet' })
Refuses { & $case.Publish (Get-Name $phase1) $phase1 'application/json' } 'conflict'
foreach ($pair in @(@(409, 'LeaseIdMissing'), @(412, 'LeaseLost'), @(409, ''))) {
    $case = New-Case
    $case.Service.Faults.Add(@{ Method = 'PUT'; Status = $pair[0]; Code = $pair[1] })
    Refuses { & $case.Publish (Get-Name $phase1) $phase1 'application/json' } ("http $($pair[0]) $($pair[1])").TrimEnd()
    Assert ((Get-Methods $case.Service) -ceq 'PUT') "$($pair[0]) $($pair[1]) is not an existing blob: no readback"
}
# A 409 whose blob is gone by the readback: absent, so another create-only PUT.
$case = New-Case
$case.Service.Faults.Add(@{ Method = 'PUT'; Status = 409; Code = 'BlobAlreadyExists' })
$etag = & $case.Publish (Get-Name $phase1) $phase1 'application/json'
Assert ($etag -ceq $case.Service.Blobs[$blobUrl].ETag -and (Get-Methods $case.Service) -ceq 'PUT,GET,PUT,GET' -and ($case.Sleeps -join ',') -ceq '2') '409 then absent: retried create-only'

# --- Refusals ------------------------------------------------------------------------------------------------
$case = New-Case
foreach ($name in @("objects/$($phase1Sha.ToUpperInvariant())", "object/$phase1Sha", "objects-$phase1Sha", "blobs/$phase1Sha",
    "objects/$($phase1Sha.Substring(1))", "objects/${phase1Sha}0", "objects/$phase1Sha/", "/objects/$phase1Sha", "evidence/objects/$phase1Sha",
    ('objects/' + $phase1Sha + '?comp=block'), (' objects/' + $phase1Sha), '', 'objects/', $null)) {
    Refuses { & $case.Publish $name $phase1 'application/json' } 'name'
}
Refuses { & $case.Publish (Get-Name $phase2) $phase1 'application/json' } 'bytes'
Refuses { & $case.Publish (Get-Name $phase1) $null 'application/json' } 'bytes'
foreach ($type in @('application/octet-stream', 'Application/json', 'application/json; charset=utf-8', 'text/html', 'application/x-ndjson ', '', $null)) {
    Refuses { & $case.Publish (Get-Name $phase1) $phase1 $type } 'media-type'
}
Assert ($case.Service.Requests.Count -eq 0) 'refusals: a refused input sends nothing'
# 16 MiB is the largest object: exactly 16 MiB publishes and one byte more refuses, before any request.
$big = [byte[]]::new(16MB)
$etag = & $case.Publish "objects/$bigSha" $big 'application/x-ndjson'
$put = $case.Service.Requests[0]
Assert ($etag -ceq $case.Service.Blobs[$put.Url].ETag -and $put.BodyLength -eq 16777216 -and $put.BodySha256 -ceq $bigSha -and
    $put.Headers['Content-MD5'] -ceq $bigMd5 -and (Get-Methods $case.Service) -ceq 'PUT,GET') 'size: exactly 16 MiB is published and read back'
$big = [byte[]]::new(16MB + 1)
$name = Get-Name $big
Refuses { & $case.Publish $name $big 'application/x-ndjson' } 'size'
Assert ($case.Service.Requests.Count -eq 2) 'size: 16 MiB + 1 sends nothing'
$big = $null
# The PUT's ETag must be a quoted strong ETag of at most 128 characters.
foreach ($bad in @('0x8DD00000000001', 'W/"0x8DD00000000001"', '""', '"', '', '"0x8DD 1"', ('"0x8DD' + [char]9 + '"'), ('"0x8DD' + [char]0xe9 + '"'),
    '"0x8DD00000000001', ('"' + ('A' * 127) + '"'), $null)) {
    $case = New-Case
    $case.Service.Faults.Add(@{ Method = 'PUT'; ETag = $bad })
    Refuses { & $case.Publish (Get-Name $phase1) $phase1 'application/json' } 'etag'
}
$case = New-Case
$case.Service.Faults.Add(@{ Method = 'PUT'; ETag = '0x8DD00000000001' })
$case.Service.Faults.Add(@{ Method = 'GET'; ETag = '0x8DD00000000001' })
Refuses { & $case.Publish (Get-Name $phase1) $phase1 'application/json' } 'etag'
$long = '"' + ('A' * 126) + '"'
$case = New-Case
$case.Service.Faults.Add(@{ Method = 'PUT'; ETag = $long })
$case.Service.Faults.Add(@{ Method = 'GET'; ETag = $long })
Assert ((& $case.Publish (Get-Name $phase1) $phase1 'application/json') -ceq $long) 'etag: 128 characters, quotes included, is the longest'
# The readback after a 201 must be the exact blob: its bytes, the PUT's ETag and the media type.
foreach ($fault in @(@{ ETag = '"0x8DD0000000000F"' }, @{ Bytes = $forged }, @{ ContentType = 'text/plain' }, @{ ContentType = 'application/json; charset=utf-8' },
    @{ ETag = $null }, @{ Status = 404; Code = 'BlobNotFound' }, @{ Throw = $true }, @{ Status = 503; Code = 'ServerBusy' }, @{ Status = 500; Code = 'InternalError' })) {
    $case = New-Case
    $fault.Method = 'GET'
    $case.Service.Faults.Add($fault)
    Refuses { & $case.Publish (Get-Name $phase1) $phase1 'application/json' } 'readback'
    Assert ((Get-Methods $case.Service) -ceq 'PUT,GET' -and $case.Sleeps.Count -eq 0) "readback $(ConvertTo-Json $fault -Compress -Depth 2): no retry, nothing else"
}
$case = New-Case
$case.Service.Faults.Add(@{ Method = 'GET'; Status = 403; Code = 'AuthorizationPermissionMismatch' })
Refuses { & $case.Publish (Get-Name $phase1) $phase1 'application/json' } 'http 403 AuthorizationPermissionMismatch'
# Any other PUT status refuses with the status and the service's error code, and nothing more.
foreach ($pair in @(@(400, 'InvalidHeaderValue'), @(401, 'InvalidAuthenticationInfo'), @(403, 'AuthorizationPermissionMismatch'),
    @(404, 'ContainerNotFound'), @(404, 'BlobNotFound'), @(200, ''), @(304, ''), @(413, 'RequestBodyTooLarge'), @(400, 'bad code!'), @(400, $script:FakeToken))) {
    $case = New-Case
    $case.Service.Faults.Add(@{ Method = 'PUT'; Status = $pair[0]; Code = $pair[1] })
    $code = $pair[1]
    if ($code -cnotmatch '\A[A-Za-z][A-Za-z0-9]*\z') { $code = '' }
    Refuses { & $case.Publish (Get-Name $phase1) $phase1 'application/json' } ("http $($pair[0]) $code").TrimEnd()
    Assert ((Get-Methods $case.Service) -ceq 'PUT' -and $case.Sleeps.Count -eq 0) "http $($pair[0]): refused at once"
}

# --- Unknown outcomes ----------------------------------------------------------------------------------------
# A PUT that took effect but whose answer was lost: the readback finds the exact blob.
$case = New-Case
$case.Service.Faults.Add(@{ Method = 'PUT'; Throw = $true; Commit = $true })
$etag = & $case.Publish (Get-Name $phase1) $phase1 'application/json'
Assert ($etag -ceq $case.Service.Blobs[$blobUrl].ETag -and (Get-Methods $case.Service) -ceq 'PUT,GET' -and $case.Sleeps.Count -eq 0 -and
    $case.Service.Writes -eq 1) 'unknown: a thrown PUT that landed is resolved by its readback'
# A PUT that never landed: the readback finds nothing, so a second create-only PUT, after the backoff.
$case = New-Case
$case.Service.Faults.Add(@{ Method = 'PUT'; Throw = $true })
$etag = & $case.Publish (Get-Name $phase1) $phase1 'application/json'
Assert ($etag -ceq $case.Service.Blobs[$blobUrl].ETag -and (Get-Methods $case.Service) -ceq 'PUT,GET,PUT,GET' -and ($case.Sleeps -join ',') -ceq '2' -and
    $case.Service.Writes -eq 1) 'unknown: a thrown PUT that did not land is retried'
Assert ($case.Service.Requests[2].Headers['If-None-Match'] -ceq '*' -and $case.Service.Requests[2].Url -ceq $blobUrl) 'unknown: the retry is the same create-only PUT'
# Three unknown outcomes refuse.
$case = New-Case
foreach ($n in 1..3) { $case.Service.Faults.Add(@{ Method = 'PUT'; Throw = $true }) }
Refuses { & $case.Publish (Get-Name $phase1) $phase1 'application/json' } 'unavailable'
Assert ((Get-Methods $case.Service) -ceq 'PUT,GET,PUT,GET,PUT,GET' -and ($case.Sleeps -join ',') -ceq '2,2' -and $case.Service.Writes -eq 0) 'unknown: three PUTs in all'
# 408, 429 and 5xx are unknown outcomes, not refusals.
foreach ($pair in @(@(503, 'ServerBusy'), @(500, 'InternalError'), @(504, ''), @(408, ''), @(429, ''))) {
    $case = New-Case
    $case.Service.Faults.Add(@{ Method = 'PUT'; Status = $pair[0]; Code = $pair[1] })
    $etag = & $case.Publish (Get-Name $phase1) $phase1 'application/json'
    Assert ($etag -ceq $case.Service.Blobs[$blobUrl].ETag -and (Get-Methods $case.Service) -ceq 'PUT,GET,PUT,GET') "unknown: $($pair[0]) is resolved, then retried"
}
$case = New-Case
$case.Service.Faults.Add(@{ Method = 'PUT'; Status = 503; Code = 'ServerBusy'; Commit = $true })
$etag = & $case.Publish (Get-Name $phase1) $phase1 'application/json'
Assert ($etag -ceq $case.Service.Blobs[$blobUrl].ETag -and (Get-Methods $case.Service) -ceq 'PUT,GET' -and $case.Service.Writes -eq 1) 'unknown: a 503 that landed is resolved by its readback'
# An unknown outcome over other bytes under the name refuses; an unknown readback is retried.
$case = New-Case
$null = Add-Blob $case.Service (Get-Name $phase1) $forged 'application/json'
$case.Service.Faults.Add(@{ Method = 'PUT'; Throw = $true })
Refuses { & $case.Publish (Get-Name $phase1) $phase1 'application/json' } 'conflict'
Assert ((Get-VLiteS8Sha256 $case.Service.Blobs[$blobUrl].Bytes) -ceq (Get-VLiteS8Sha256 $forged) -and $case.Service.Writes -eq 0) 'unknown: other bytes are never overwritten'
$case = New-Case
$case.Service.Faults.Add(@{ Method = 'PUT'; Throw = $true })
$case.Service.Faults.Add(@{ Method = 'GET'; Status = 503; Code = 'ServerBusy' })
$etag = & $case.Publish (Get-Name $phase1) $phase1 'application/json'
Assert ($etag -ceq $case.Service.Blobs[$blobUrl].ETag -and (Get-Methods $case.Service) -ceq 'PUT,GET,PUT,GET') 'unknown: an unknown readback, then a retried PUT'
$case = New-Case
$case.Service.Faults.Add(@{ Method = 'PUT'; Throw = $true })
$case.Service.Faults.Add(@{ Method = 'GET'; Status = 403; Code = 'AuthorizationPermissionMismatch' })
Refuses { & $case.Publish (Get-Name $phase1) $phase1 'application/json' } 'http 403 AuthorizationPermissionMismatch'
# A malformed answer from the Send is an unknown outcome too.
foreach ($malformed in @('HTTP/1.1 201 Created', @{ StatusCode = '201'; Headers = @{ ETag = '"0x8DD1"' } }, @{ StatusCode = 201; Headers = 'ETag' },
    @{ StatusCode = 201; Headers = @{}; Body = 'body' }, @{ StatusCode = 99 })) {
    $case = New-Case
    $inner = $case.Service.Send
    $calls = @{ n = 0 }
    $answer = $malformed
    $send = { param([string]$Method, [string]$Url, [byte[]]$Body, $Headers)
        $calls.n = $calls.n + 1
        if ($calls.n -eq 1) { return $answer }
        & $inner $Method $Url $Body $Headers }.GetNewClosure()
    $etag = & (New-VLiteS8EvidencePublisher $case.Target $send $case.Sleep) (Get-Name $phase1) $phase1 'application/json'
    Assert ($etag -ceq $case.Service.Blobs[$blobUrl].ETag -and $calls.n -eq 4 -and (Get-Methods $case.Service) -ceq 'GET,PUT,GET') "unknown: a malformed answer, $(ConvertTo-Json $malformed -Compress)"
}

# --- Decision 41: the fixed-name publisher (W5, W6, W7) ------------------------------------------------------------
# The run actor's requests at their fixed locators, the image receipt and the controls: only these closed names, each
# written as the C4 publisher writes an object (create-only, the exact readback, never an overwrite), JSON only. The
# requests' names come from the request-step table it is built with: here the provisional one's steps and pools (the
# section 1.8 addendum's draft), which the qualify suite pins in s8-driver-steps.ps1.
$requestSteps = @([ordered]@{ step = 'd9'; pool = 2 }, [ordered]@{ step = 'xfer'; pool = 2 }, [ordered]@{ step = 'work'; pool = 2 },
    [ordered]@{ step = 'stage'; pool = 3 }, [ordered]@{ step = 'suffix'; pool = 3 })
function New-FixedCase {
    $case = New-Case
    $case.Fixed = New-VLiteS8EvidenceFixedPublisher $case.Target $requestSteps $case.Service.Send $case.Sleep
    return $case
}
$request = ConvertTo-Bytes '{"n":0,"schema":"vlite.s8-drv-request/1","step":"d9"}'
$requestNames = @(foreach ($step in $requestSteps) { for ($n = 0; $n -lt $step.pool; $n++) { Get-VLiteS8RequestName $step.step $n } })
Assert (($requestNames -join ',') -ceq ('requests/v1/d9/0.json,requests/v1/d9/1.json,requests/v1/xfer/0.json,requests/v1/xfer/1.json,' +
    'requests/v1/work/0.json,requests/v1/work/1.json,requests/v1/stage/0.json,requests/v1/stage/1.json,requests/v1/stage/2.json,' +
    'requests/v1/suffix/0.json,requests/v1/suffix/1.json,requests/v1/suffix/2.json')) "fixed: the requests are not the table's (step, n): $($requestNames -join ',')"
$case = New-FixedCase
foreach ($name in @($requestNames) + @('receipts/v1/image.json', 'control/v1/campaign-ended.json', "control/v1/revoked/$phase1Sha.json")) {
    $before = $case.Service.Requests.Count
    $etag = & $case.Fixed $name $request 'application/json'
    $url = Get-Url $case $name
    $sent = @($case.Service.Requests | Select-Object -Skip $before)
    Assert ($etag -is [string] -and $etag -ceq $case.Service.Blobs[$url].ETag -and $case.Service.Blobs[$url].ContentType -ceq 'application/json' -and
        (Get-VLiteS8Sha256 $case.Service.Blobs[$url].Bytes) -ceq (Get-VLiteS8Sha256 $request) -and $sent.Count -eq 2 -and
        $sent[0].Method -ceq 'PUT' -and $sent[0].Url -ceq $url -and $sent[1].Method -ceq 'GET' -and $sent[1].Url -ceq $url -and
        (Get-HeaderList $sent[0].Headers) -ceq ("Content-MD5=$(Get-VLiteS8EvidenceMd5 $request); Content-Type=application/json; If-None-Match=*; " +
            'x-ms-blob-type=BlockBlob; x-ms-version=2023-11-03')) "fixed: $name is not one create-only PUT and its exact readback"
}
# HW4-07: any other name refuses before a request, an object's name included, and the C4 publisher takes no fixed name.
$case = New-FixedCase
foreach ($name in @('requests/v1/d9/01.json', 'requests/v1/d9/2.json', 'requests/v1/xfer/2.json', 'requests/v1/stage/3.json', 'requests/v1/suffix/10.json',
    'requests/v1/other/0.json', 'requests/v1/D9/0.json', 'requests/v2/d9/0.json', 'requests/v1/d9/0', 'requests/v1/d9/0.json/', '/requests/v1/d9/0.json',
    'evidence/requests/v1/d9/0.json', 'requests/v1/d9/-1.json', 'requests/v1/d9/0.JSON', 'requests/v1/d9/ 0.json', 'requests/v1/seed/0.json',
    'requests/v1/binding/0.json', 'requests/v1/consumed/d9/0.json', "objects/$phase1Sha", 'receipts/v1/image.json.bak', 'receipts/v1/image.json/',
    'receipts/v2/image.json', 'receipts/v1/other.json', 'control/v1/campaign-ended.json.tmp', 'control/v1/revoked/.json',
    "control/v1/revoked/$($phase1Sha.Substring(1)).json", "control/v1/revoked/$($phase1Sha.ToUpperInvariant()).json", "control/v1/revoked/$phase1Sha.json.bak",
    "control/v1/revoked/${phase1Sha}0.json", "control/v1/revoked/$phase1Sha", 'requests/v1/d9/0.json?comp=block', '', $null)) {
    Refuses { & $case.Fixed $name $request 'application/json' } 'name'
}
Refuses { & $case.Publish 'requests/v1/d9/0.json' $request 'application/json' } 'name'
foreach ($type in @('text/plain', 'application/x-ndjson', 'Application/json', 'application/json; charset=utf-8', '', $null)) {
    Refuses { & $case.Fixed 'requests/v1/d9/0.json' $request $type } 'media-type'
}
Refuses { & $case.Fixed 'requests/v1/d9/0.json' $null 'application/json' } 'bytes'
Refuses { & $case.Fixed 'requests/v1/d9/0.json' ([byte[]]::new(16MB + 1)) 'application/json' } 'size'
Assert ($case.Service.Requests.Count -eq 0) 'fixed: a refused name, type or body sends nothing'
$case = New-FixedCase
$etag = & $case.Fixed 'receipts/v1/image.json' ([byte[]]::new(16MB)) 'application/json'
Assert ($etag -ceq $case.Service.Blobs[(Get-Url $case 'receipts/v1/image.json')].ETag -and $case.Service.Requests[0].BodyLength -eq 16777216) 'fixed: exactly 16 MiB is not published'
# A malformed request-step table refuses before any request: a step outside the step grammar, a pool outside 1 to 10
# (n is one digit) or not an integer, a step listed twice.
$service = New-BlobService
foreach ($steps in @(@($null), @('d9'), @([ordered]@{ step = 'D9'; pool = 2 }), @([ordered]@{ step = 'd9/x'; pool = 2 }), @([ordered]@{ step = ''; pool = 2 }),
    @([ordered]@{ step = 'd9'; pool = 0 }), @([ordered]@{ step = 'd9'; pool = 11 }), @([ordered]@{ step = 'd9'; pool = '2' }), @([ordered]@{ step = 'd9'; pool = 2.0 }),
    @([ordered]@{ step = 'd9' }), @([ordered]@{ step = 'd9'; pool = 2 }, [ordered]@{ step = 'd9'; pool = 1 }))) {
    Refuses { New-VLiteS8EvidenceFixedPublisher $evidence $steps $service.Send } 'steps'
}
Assert ($service.Requests.Count -eq 0) 'fixed: a refused table sends nothing'
$case = New-Case
$case.Fixed = New-VLiteS8EvidenceFixedPublisher $case.Target @([ordered]@{ step = 'd9'; pool = 10 }) $case.Service.Send $case.Sleep
$null = & $case.Fixed 'requests/v1/d9/9.json' $request 'application/json'
Refuses { & $case.Fixed 'requests/v1/xfer/0.json' $request 'application/json' } 'name'
Assert ((Get-Methods $case.Service) -ceq 'PUT,GET') 'fixed: the requests are exactly the table''s'
# HW4-08: another request at the name stops the run, and nothing is overwritten; the same request returns its ETag.
$case = New-FixedCase
$prior = Add-Blob $case.Service 'requests/v1/d9/0.json' (ConvertTo-Bytes '{"n":0,"schema":"other"}') 'application/json'
Refuses { & $case.Fixed 'requests/v1/d9/0.json' $request 'application/json' } 'conflict'
$stored = $case.Service.Blobs[(Get-Url $case 'requests/v1/d9/0.json')]
Assert ($stored.ETag -ceq $prior -and [Text.Encoding]::UTF8.GetString($stored.Bytes) -ceq '{"n":0,"schema":"other"}' -and $case.Service.Writes -eq 0 -and
    (Get-Methods $case.Service) -ceq 'PUT,GET' -and $case.Service.Requests[0].Headers['If-None-Match'] -ceq '*') 'fixed: another request at the name was overwritten, or read other than once'
$case = New-FixedCase
$null = Add-Blob $case.Service 'requests/v1/d9/0.json' $request 'text/plain'
Refuses { & $case.Fixed 'requests/v1/d9/0.json' $request 'application/json' } 'conflict'
$case = New-FixedCase
$same = Add-Blob $case.Service 'requests/v1/d9/0.json' $request 'application/json'
Assert ((& $case.Fixed 'requests/v1/d9/0.json' $request 'application/json') -ceq $same -and $case.Service.Writes -eq 0) 'fixed: the same request does not return its ETag'
# An unknown outcome is resolved by the same name's readback, then a second create-only PUT, as for an object.
$case = New-FixedCase
$case.Service.Faults.Add(@{ Method = 'PUT'; Throw = $true })
$etag = & $case.Fixed 'requests/v1/suffix/2.json' $request 'application/json'
Assert ($etag -ceq $case.Service.Blobs[(Get-Url $case 'requests/v1/suffix/2.json')].ETag -and (Get-Methods $case.Service) -ceq 'PUT,GET,PUT,GET' -and
    ($case.Sleeps -join ',') -ceq '2') 'fixed: an unknown PUT is not resolved by its readback, then retried create-only'
$fixedPuts = @($script:Services | ForEach-Object { $_.Requests } | Where-Object { $_.Method -ceq 'PUT' -and $_.Url.Contains('/requests/v1/') })
Assert ($fixedPuts.Count -gt 0 -and @($fixedPuts | Where-Object { $_.Headers['If-None-Match'] -cne '*' }).Count -eq 0) 'fixed: a PUT without If-None-Match: *'

# --- The live sender, offline: refusals before the token, then the HttpClient seam ----------------------------
${function:Assert-VLiteS8LiveGo} = $script:PassedGo
Assert (((Get-VLiteS8EvidenceTokenArguments) -join ' ') -ceq ("account get-access-token --subscription $script:VLiteS8Subscription " +
    '--resource https://storage.azure.com/ --query accessToken --output tsv --only-show-errors')) 'sender: the token request pins the S8 subscription and the storage resource'
$network = @{ n = 0 }
$offline = { param($Request, $Timeout) $network.n = $network.n + 1; throw 'the network was reached' }.GetNewClosure()
$sender = New-VLiteS8EvidenceSender -GoMode Rehearsal -CandidateSha $liveCandidate 60 $runner $offline $clockBlock
foreach ($method in @('DELETE', 'POST', 'HEAD', 'PATCH', 'OPTIONS', 'MERGE', 'get', 'Put', '')) {
    Refuses { & $sender $method $blobUrl $null $getHeaders } 'method'
}
foreach ($url in @(('http://' + $account + '.blob.core.windows.net/s8-evidence/objects/' + $phase1Sha),
    "https://$account.blob.core.windows.net.example.com/s8-evidence/objects/x", "https://$account.file.core.windows.net/s8-evidence/objects/x",
    "https://$account.dfs.core.windows.net/s8-evidence/objects/x", "https://$account.blob.core.chinacloudapi.cn/s8-evidence/objects/x",
    "https://management.azure.com/subscriptions/$script:VLiteS8Subscription", "https://VHAS80123456789AB.blob.core.windows.net/s8-evidence/objects/x",
    ($blobUrl + '?sig=AAAA'), ($blobUrl + '?sv=2023-11-03&sr=b&sig=AAAA'), ($blobUrl + '?comp=lease'), ($blobUrl + '?restype=container'), ($blobUrl + '#x'),
    "https://user@$account.blob.core.windows.net/s8-evidence/objects/x", "https://$($account).blob.core.windows.net:443/s8-evidence/objects/x",
    "https://$account.blob.core.windows.net/s8-evidence", "https://$account.blob.core.windows.net/s8-evidence/",
    "https://$account.blob.core.windows.net/`$root/objects/x", "https://$account.blob.core.windows.net/s8-evidence/./objects/x",
    "https://$account.blob.core.windows.net/s8-evidence/a/../objects/x", "https://$account.blob.core.windows.net/s8-evidence/a./objects/x",
    "https://$account.blob.core.windows.net/s8-evidence/objects//x", "https://$account.blob.core.windows.net/s8-evidence/objects/%2e%2e",
    "https://$account.blob.core.windows.net/s8-evidence/objects\x", " $blobUrl", ($containerUrl + ('a' * 2048)), '', 'objects/x')) {
    Refuses { & $sender 'GET' $url $null $getHeaders } 'url'
}
foreach ($entry in @(
    @('GET', @{ 'x-ms-version' = '2023-11-03'; Authorization = 'SharedKey vhas80123456789ab:AAAA' }),
    @('GET', @{ 'x-ms-version' = '2023-11-03'; 'If-Match' = '"0x8DD00000000001"' }), @('GET', @{}), @('GET', @{ 'x-ms-version' = '2017-11-09' }),
    @('GET', @{ 'X-MS-VERSION' = '2023-11-03' }), @('GET', 'x-ms-version: 2023-11-03'), @('GET', @{ 'x-ms-version' = "2023-11-03`r`nAuthorization: x" }),
    @('PUT', (Copy-Map $putHeaders @{ 'If-None-Match' = $null })), @('PUT', (Copy-Map $putHeaders @{ 'If-None-Match' = '"0x8DD00000000001"' })),
    @('PUT', (Copy-Map $putHeaders @{ 'x-ms-blob-type' = 'AppendBlob' })), @('PUT', (Copy-Map $putHeaders @{ 'Content-Type' = 'application/octet-stream' })),
    @('PUT', (Copy-Map $putHeaders @{ 'Content-MD5' = $emptyMd5 })), @('PUT', (Copy-Map $putHeaders @{ 'x-ms-copy-source' = 'https://other.blob.core.windows.net/c/x' })),
    @('PUT', (Copy-Map $putHeaders @{ Authorization = 'Bearer x' })), @('PUT', (Copy-Map $putHeaders @{ 'x-ms-version' = $null })), @('PUT', $getHeaders)
)) {
    $body = $null
    if ($entry[0] -ceq 'PUT') { $body = $phase1 }
    Refuses { & $sender $entry[0] $blobUrl $body $entry[1] } 'header'
}
Refuses { & $sender 'GET' $blobUrl $phase1 $getHeaders } 'body'
Refuses { & $sender 'GET' $blobUrl ([byte[]]::new(0)) $getHeaders } 'body'
Refuses { & $sender 'PUT' $blobUrl $null $putHeaders } 'body'
$big = [byte[]]::new(16MB + 1)
Refuses { & $sender 'PUT' $blobUrl $big $putHeaders } 'body'
$big = $null
Assert ($tokenCalls.Count -eq 0 -and $network.n -eq 0) 'sender: every refusal precedes the token runner and the network'
foreach ($bad in @('', '   ', 'short.token', (('a' * 16) + ' ' + ('b' * 16)), ($script:FakeToken + "`r`nx-ms-copy-source: y"), ('a' * 16385))) {
    $value = $bad
    $badRunner = { param([string[]]$Arguments) $value }.GetNewClosure()
    Refuses { & (New-VLiteS8EvidenceSender -GoMode Rehearsal -CandidateSha $liveCandidate 60 $badRunner $offline $clockBlock) 'GET' $blobUrl $null $getHeaders } 'token'
}
$throwing = { param([string[]]$Arguments) throw "az failed for $fakeToken" }.GetNewClosure()
Refuses { & (New-VLiteS8EvidenceSender -GoMode Rehearsal -CandidateSha $liveCandidate 60 $throwing $offline $clockBlock) 'GET' $blobUrl $null $getHeaders } 'token'
Assert ($network.n -eq 0) 'sender: no token, no request'
# One GET through the seam: the bearer token, x-ms-version alone, and one case-insensitive map back.
$exchange = New-Exchange ({ param($Request, $Body)
    & $newResponse 200 @{ ETag = '"0x8DD00000000007"'; 'Content-Type' = 'application/json'; 'Content-Length' = '11'; 'x-ms-error-code' = 'Fixture' } $phase1 }.GetNewClosure())
$sender = New-VLiteS8EvidenceSender -GoMode Rehearsal -CandidateSha $liveCandidate 45 $runner $exchange.Exchange $clockBlock
$response = & $sender 'GET' $blobUrl $null $getHeaders
Assert ($response.StatusCode -is [int] -and $response.StatusCode -eq 200 -and $response.Body -is [byte[]] -and
    (Get-VLiteS8Sha256 $response.Body) -ceq $phase1Sha) 'sender: the status as an int, and the exact body'
Assert ($response.Headers -is [Collections.IDictionary] -and $response.Headers['etag'] -ceq '"0x8DD00000000007"' -and $response.Headers['CONTENT-TYPE'] -ceq 'application/json' -and
    $response.Headers['content-length'] -ceq '11' -and $response.Headers['X-MS-ERROR-CODE'] -ceq 'Fixture') 'sender: response and content headers in one case-insensitive map'
$sent = $exchange.Log[0]
Assert ($sent.Method -ceq 'GET' -and $sent.Url -ceq $blobUrl -and $sent.Bearer -and (Get-HeaderList $sent.Headers) -ceq 'x-ms-version=2023-11-03' -and
    $sent.ContentHeaders.Count -eq 0 -and $sent.BodySha256 -ceq '' -and $sent.Timeout -eq 45) 'sender: a GET with the bearer token and x-ms-version alone'
Assert ($tokenCalls.Count -eq 1 -and $tokenCalls[0] -ceq ((Get-VLiteS8EvidenceTokenArguments) -join ' ')) 'sender: one token request, with the pinned arguments'
# One PUT: the create-only headers on the request, Content-Type and Content-MD5 on its content, the exact body.
$exchange = New-Exchange ({ param($Request, $Body) & $newResponse 201 @{ ETag = '"0x8DD00000000008"' } $null }.GetNewClosure())
$response = & (New-VLiteS8EvidenceSender -GoMode Rehearsal -CandidateSha $liveCandidate 60 $runner $exchange.Exchange $clockBlock) 'PUT' $blobUrl $phase1 $putHeaders
$sent = $exchange.Log[0]
Assert ($response.StatusCode -eq 201 -and $response.Headers['ETag'] -ceq '"0x8DD00000000008"' -and $response.Body.Length -eq 0) 'sender: a 201 and its ETag'
Assert ($sent.Method -ceq 'PUT' -and $sent.Bearer -and (Get-HeaderList $sent.Headers) -ceq 'If-None-Match=*; x-ms-blob-type=BlockBlob; x-ms-version=2023-11-03') "sender: the PUT's request headers, exactly"
Assert ((Get-HeaderList $sent.ContentHeaders) -ceq "Content-MD5=$phase1Md5; Content-Type=application/json" -and $sent.BodySha256 -ceq $phase1Sha) "sender: the PUT's content headers and body, exactly"
# The token is reused for four minutes, then refreshed.
$tokenCalls.Clear()
$exchange = New-Exchange ({ param($Request, $Body) & $newResponse 404 @{ 'x-ms-error-code' = 'BlobNotFound' } $null }.GetNewClosure())
$sender = New-VLiteS8EvidenceSender -GoMode Rehearsal -CandidateSha $liveCandidate 60 $runner $exchange.Exchange $clockBlock
$null = & $sender 'GET' $blobUrl $null $getHeaders
$clock.now = $clock.now.AddSeconds(239)
$null = & $sender 'GET' $blobUrl $null $getHeaders
Assert ($tokenCalls.Count -eq 1) 'sender: the token is reused within four minutes'
$clock.now = $clock.now.AddSeconds(2)
$null = & $sender 'GET' $blobUrl $null $getHeaders
Assert ($tokenCalls.Count -eq 2 -and @($exchange.Log | Where-Object { $_.Bearer }).Count -eq 3) 'sender: the token is refreshed after four minutes'
# A failed exchange refuses `send` and drops the exception, here one that quotes the Authorization header.
$exchange = New-Exchange ({ param($Request, $Body) throw ('timed out sending ' + $Request.Headers.ToString()) }.GetNewClosure())
Refuses { & (New-VLiteS8EvidenceSender -GoMode Rehearsal -CandidateSha $liveCandidate 60 $runner $exchange.Exchange $clockBlock) 'GET' $blobUrl $null $getHeaders } 'send'
Assert ($exchange.Log.Count -eq 1 -and $exchange.Log[0].Bearer) 'sender: the failed request did carry the token'
$exchange = New-Exchange ({ param($Request, $Body) 'HTTP/1.1 200 OK' }.GetNewClosure())
Refuses { & (New-VLiteS8EvidenceSender -GoMode Rehearsal -CandidateSha $liveCandidate 60 $runner $exchange.Exchange $clockBlock) 'GET' $blobUrl $null $getHeaders } 'send'
# The response cap: a declared length over it, a stream past it, and a body short of its declared length.
$exchange = New-Exchange ({ param($Request, $Body) & $newResponse 200 @{} ([byte[]]::new(16MB + 1)) }.GetNewClosure())
Refuses { & (New-VLiteS8EvidenceSender -GoMode Rehearsal -CandidateSha $liveCandidate 60 $runner $exchange.Exchange $clockBlock) 'GET' $blobUrl $null $getHeaders } 'response-size'
$exchange = New-Exchange ({ param($Request, $Body) & $newResponse 200 @{ 'Content-Length' = '16777217' } $null }.GetNewClosure())
Refuses { & (New-VLiteS8EvidenceSender -GoMode Rehearsal -CandidateSha $liveCandidate 60 $runner $exchange.Exchange $clockBlock) 'GET' $blobUrl $null $getHeaders } 'response-size'
$exchange = New-Exchange ({ param($Request, $Body) & $newResponse 200 @{ 'Content-Length' = '12' } $phase1 }.GetNewClosure())
Refuses { & (New-VLiteS8EvidenceSender -GoMode Rehearsal -CandidateSha $liveCandidate 60 $runner $exchange.Exchange $clockBlock) 'GET' $blobUrl $null $getHeaders } 'receive'
function New-StreamedExchange([long]$Length) {
    # A body of $Length zero bytes from a stream of unknown length (gzip, so it is never held twice).
    $raw = [IO.MemoryStream]::new()
    $zip = [IO.Compression.GZipStream]::new($raw, [IO.Compression.CompressionMode]::Compress, $true)
    $chunk = [byte[]]::new(1MB)
    for ($left = $Length; $left -gt 0; $left -= $chunk.Length) { $zip.Write($chunk, 0, [int][Math]::Min($left, $chunk.Length)) }
    $zip.Dispose()
    $packed = $raw.ToArray()
    return (New-Exchange ({ param($Request, $Body)
        $response = [Net.Http.HttpResponseMessage]::new([Net.HttpStatusCode]::OK)
        $stream = [IO.Compression.GZipStream]::new([IO.MemoryStream]::new($packed), [IO.Compression.CompressionMode]::Decompress)
        $response.Content = [Net.Http.StreamContent]::new($stream)
        $response }.GetNewClosure()))
}
$exchange = New-StreamedExchange (16MB + 1)
Refuses { & (New-VLiteS8EvidenceSender -GoMode Rehearsal -CandidateSha $liveCandidate 60 $runner $exchange.Exchange $clockBlock) 'GET' $blobUrl $null $getHeaders } 'response-size'
$exchange = New-StreamedExchange 16MB
$response = & (New-VLiteS8EvidenceSender -GoMode Rehearsal -CandidateSha $liveCandidate 60 $runner $exchange.Exchange $clockBlock) 'GET' $blobUrl $null $getHeaders
Assert ($response.Body.Length -eq 16777216) 'sender: a 16 MiB body of unknown length is read whole'
$response = $null
# The live exchange has no seam without the network, so pin its bounds: no redirects, the timeout, the cap.
$live = ${function:Invoke-VLiteS8EvidenceSend}.ToString()
Assert ($live.Contains('$handler.AllowAutoRedirect = $false') -and $live.Contains('$client.Timeout = [TimeSpan]::FromSeconds($State.Timeout)') -and
    $live.Contains('$client.MaxResponseContentBufferSize = $State.MaxBytes') -and $live.Contains('[Net.Http.HttpCompletionOption]::ResponseContentRead')) 'sender: the live request is bounded'
Assert (${function:New-VLiteS8EvidenceSender}.ToString().Contains('& az @Arguments 2>$null')) 'sender: the live token comes from Azure CLI'
# Pre-go lane 1, F1: the sender is built for one go mode and candidate, and its first request checks that go before the
# method, the URL and the token: a refusal reaches neither the token runner nor the network and is checked again next
# time; a passed check is not repeated.
foreach ($case in @(@{}, @{ GoMode = 'Postflight'; CandidateSha = $liveCandidate }, @{ GoMode = 'Rehearsal'; CandidateSha = ('C' * 40) })) {
    $message = ''
    try { $null = New-VLiteS8EvidenceSender 60 $runner $offline $clockBlock @case } catch { $message = $_.Exception.Message }
    Assert ($message -cmatch '\As8_go_refused: live: no (go mode|candidate)') "sender: built without a go mode and candidate: '$message'"
}
# T2-2 (coordinator, batch 73): the sender's own token runner (the Azure CLI) and exchange (an HttpClient) are live
# defaults. In process, where only the command line sets the live switch (VLiteS8Live, qualify-disposable-writer.ps1), a
# sender missing either seam refuses once its go mode and candidate are admitted, before anything runs; with both it is
# built, for either body path. Batch 80: a Handler seam (the HttpClient's handler) stands in for the exchange.
$handlerSeam = @{ Made = [Collections.Generic.List[object]]::new() }
$fakeResponse = ${function:New-VLiteS8FakeResponse}
$fakeBody = ${function:New-VLiteS8FakeBody}
$newHandler = {
    # A fixture handler with three answers queued, each one recorded as made.
    $handler = [VLiteS8BodyFake.FixtureHandler]::new()
    foreach ($index in 1..3) { $handler.Enqueue((& $fakeResponse 404 @{ 'x-ms-error-code' = 'BlobNotFound' } (& $fakeBody ([byte[]]::new(0))))) }
    $handlerSeam.Made.Add($handler)
    return $handler
}.GetNewClosure()
$tokensBefore = $tokenCalls.Count
foreach ($seams in @(@{}, @{ TokenRunner = $runner }, @{ Exchange = $offline }, @{ Handler = $newHandler })) {
    $message = ''
    try { $null = New-VLiteS8EvidenceSender -GoMode Rehearsal -CandidateSha $liveCandidate -Clock $clockBlock @seams } catch { $message = $_.Exception.Message }
    Assert ($message -ceq 's8_live_refused: the evidence sender (only the command line runs a live default)') "T2-2 an evidence sender missing a seam was built in process: '$message'"
}
foreach ($log in $false, $true) {
    Assert ((New-VLiteS8EvidenceSender -GoMode Run -CandidateSha $liveCandidate -TokenRunner $runner -Exchange $offline -Clock $clockBlock -Log:$log) -is [scriptblock]) 'T2-2 an evidence sender with both seams was refused'
}
$message = ''
try { $built = New-VLiteS8EvidenceSender -GoMode Run -CandidateSha $liveCandidate -TokenRunner $runner -Handler $newHandler -Clock $clockBlock } catch { $built = $null; $message = $_.Exception.Message }
Assert ($built -is [scriptblock] -and $handlerSeam.Made.Count -eq 0) "T2-2 (batch 80) an evidence sender with its token runner and a handler seam was refused, or made a handler: '$message'"
Assert ($tokenCalls.Count -eq $tokensBefore -and $network.n -eq 0) 'T2-2 building an evidence sender asked for a token or reached the network'
$goSeen = $script:LiveGoChecks.Count
$tokensBefore = $tokenCalls.Count
$network.n = 0
& {
    function Assert-VLiteS8LiveGo([string]$Mode, [string]$CandidateSha) { $script:LiveGoChecks.Add("$Mode $CandidateSha"); throw 's8_go_refused: fixture' }
    $gated = New-VLiteS8EvidenceSender -GoMode Image -CandidateSha $liveCandidate 60 $runner $offline $clockBlock
    foreach ($method in 'DELETE', 'GET') {
        $message = ''
        try { $null = & $gated $method $blobUrl $null $getHeaders } catch { $message = $_.Exception.Message }
        Assert ($message -ceq 's8_go_refused: fixture') "sender: a refused go did not stop its $method first: '$message'"
    }
}
Assert ((@($script:LiveGoChecks | Select-Object -Skip $goSeen) -join '|') -ceq "Image $liveCandidate|Image $liveCandidate" -and
    $tokenCalls.Count -eq $tokensBefore -and $network.n -eq 0) 'sender: a refused go reached the token or the network, or was kept as passed'
$goSeen = $script:LiveGoChecks.Count
$twice = New-Exchange ({ param($Request, $Body) & $newResponse 404 @{ 'x-ms-error-code' = 'BlobNotFound' } $null }.GetNewClosure())
$sender = New-VLiteS8EvidenceSender -GoMode Rehearsal -CandidateSha $liveCandidate 60 $runner $twice.Exchange $clockBlock
foreach ($index in 1, 2) { $null = & $sender 'GET' $blobUrl $null $getHeaders }
Assert ($twice.Log.Count -eq 2 -and (@($script:LiveGoChecks | Select-Object -Skip $goSeen) -join '|') -ceq "Rehearsal $liveCandidate") 'sender: a passed go was checked again, or not before the first request'
# Batch 80 (coordinator ruling 2, 2026-12-09): without an exchange, the sender's own HttpClient goes through its handler,
# the live one or the Handler seam. Outside a C4 collection's scope each request makes its handler and client, and
# disposes both; inside it they are made once, every request of the collection goes over them, a failed request leaves
# them to the scope, and the scope's close disposes them.
$sender = New-VLiteS8EvidenceSender -GoMode Rehearsal -CandidateSha $liveCandidate -TokenRunner $runner -Clock $clockBlock -Handler $newHandler
$statuses = @(foreach ($index in 1, 2) { (& $sender 'GET' $blobUrl $null $getHeaders).StatusCode })
Assert (($statuses -join ',') -ceq '404,404' -and $handlerSeam.Made.Count -eq 2 -and $handlerSeam.Made[0].Disposed -and $handlerSeam.Made[1].Disposed -and
    $handlerSeam.Made[0].Requests.Count -eq 1 -and $handlerSeam.Made[0].Authorizations[0] -ceq "Bearer $fakeToken") "batch 80: outside a collection each request makes its own handler and client, and disposes both ($($statuses -join ','), $($handlerSeam.Made.Count) made)"
$handlerSeam.Made.Clear()
$connections = $script:VLiteS8Connections
$depth = [int]$connections.Depth
$inside = ''
$alive = $false
Open-VLiteS8ConnectionScope
try {
    try { foreach ($index in 1, 2, 3) { $null = & $sender 'GET' $blobUrl $null $getHeaders } } catch { $inside = $_.Exception.Message }
    $leases = @($connections.Leases)
    $alive = $handlerSeam.Made.Count -eq 1 -and -not $handlerSeam.Made[0].Disposed -and $leases.Count -eq 1 -and
        $leases[0].Client.Timeout -eq [TimeSpan]::FromSeconds(60) -and $leases[0].Client.MaxResponseContentBufferSize -eq 16MB
    # A fourth request finds no answer queued: it fails, and the client stays the collection's.
    Refuses { & $sender 'GET' $blobUrl $null $getHeaders } 'send'
    $alive = $alive -and -not $handlerSeam.Made[0].Disposed
} finally { Close-VLiteS8ConnectionScope }
Assert ($inside -ceq '' -and $alive -and $handlerSeam.Made.Count -eq 1 -and $handlerSeam.Made[0].Requests.Count -eq 4 -and $handlerSeam.Made[0].Disposed -and
    [int]$connections.Depth -eq $depth -and $connections.Leases.Count -eq 0) "batch 80: inside a collection every request goes over one handler and client, with the sender's timeout and cap, disposed when it ends ('$inside', $($handlerSeam.Made.Count) made)"
# Only the collection's own senders opt in. The evidence export's GET state (New-VLiteS8EvidenceExportGetState,
# s8-evidence-export.ps1) carries no lease, yet its lowercase GETs go through Invoke-VLiteS8EvidenceSend. Without an
# exchange, live, each still makes its own handler and client and disposes both, inside a collection's scope too, as
# before batch 80: never leased, and never refused for want of a lease. The Handler seam stands in for the live handler.
$handlerSeam.Made.Clear()
$exportState = New-VLiteS8EvidenceExportGetState $evidence 60 $runner $offline $clockBlock 60000
$exportState.Exchange = $null
$exportState.Handler = $newHandler
$exportAnswers = [Collections.Generic.List[string]]::new()
$exportLeased = -1
Open-VLiteS8ConnectionScope
try {
    foreach ($index in 1, 2) {
        try { $exportAnswers.Add([string](& $exportState.Invoke $exportState 'GET' $blobUrl $null @{ 'x-ms-version' = $exportState.Version }).StatusCode) }
        catch { $exportAnswers.Add($_.Exception.Message) }
    }
    $exportLeased = $connections.Leases.Count
} finally { Close-VLiteS8ConnectionScope }
Assert (($exportAnswers -join ',') -ceq '404,404' -and $exportLeased -eq 0 -and $handlerSeam.Made.Count -eq 2 -and $handlerSeam.Made[0].Disposed -and
    $handlerSeam.Made[1].Disposed -and $handlerSeam.Made[0].Requests.Count -eq 1 -and $handlerSeam.Made[1].Requests.Count -eq 1 -and
    [int]$connections.Depth -eq $depth) "batch 80: the export's GET state takes no lease; inside a collection's scope too each GET makes its own handler and client and disposes both ($($exportAnswers -join ','); $($handlerSeam.Made.Count) made, $exportLeased leased)"

# --- Coordinator ruling 5: the sender reads its body within a deadline -------------------------------------------
# A body past its deadline refuses `deadline`, an unknown outcome to the publisher, as an unreadable body is. The
# stalls end at the fixture's outer bound, and each case runs on its own, so a red run reports every one.
$outer = $script:VLiteS8FakeBodyOuterMilliseconds
$deadlineFailures = [Collections.Generic.List[string]]::new()
function Deadline([string]$Name, [scriptblock]$Test) {
    try { & $Test } catch { $deadlineFailures.Add("$Name : $($_.Exception.Message)") }
}
function New-StallingExchange($Service, [string[]]$Stall) {
    # New-ServiceExchange, except that each answer to a method in $Stall, taken in order, keeps its status and headers
    # while its body stalls after them, until the sender disposes it. The request itself took effect at the service.
    $send = $Service.Send
    $newResponse = ${function:New-Response}
    $fakeBody = ${function:New-VLiteS8FakeBody}
    $fakeResponse = ${function:New-VLiteS8FakeResponse}
    $stalls = [Collections.Generic.List[string]]::new()
    foreach ($method in $Stall) { $stalls.Add($method) }
    $bodies = [Collections.Generic.List[object]]::new()
    $exchange = New-Exchange ({
        param($Request, $Body)
        $headers = @{}
        foreach ($header in @($Request.Headers)) { if ($header.Key -cne 'Authorization') { $headers[$header.Key] = @($header.Value) -join ',' } }
        if ($null -ne $Request.Content) {
            foreach ($header in @($Request.Content.Headers)) { if ($header.Key -cne 'Content-Length') { $headers[$header.Key] = @($header.Value) -join ',' } }
        }
        $answer = & $send $Request.Method.Method $Request.RequestUri.AbsoluteUri $Body $headers
        if ($stalls.Count -gt 0 -and $stalls[0] -ceq $Request.Method.Method) {
            $stalls.RemoveAt(0)
            $stalled = & $fakeBody ([Text.Encoding]::ASCII.GetBytes('<?xml')) -Stall
            $bodies.Add($stalled)
            return (& $fakeResponse $answer.StatusCode $answer.Headers $stalled)
        }
        return (& $newResponse $answer.StatusCode $answer.Headers $answer.Body)
    }.GetNewClosure())
    $exchange.Bodies = $bodies
    return $exchange
}
Deadline 'sender: a body that stalls after its headers refuses deadline, its response disposed' {
    $stalled = New-VLiteS8FakeBody ([Text.Encoding]::ASCII.GetBytes('{"phase":')) -Stall
    $response = New-VLiteS8FakeResponse 200 @{ ETag = '"0x8DD00000000009"'; 'Content-Type' = 'application/json' } $stalled
    $exchange = New-Exchange ({ param($Request, $Body) $response }.GetNewClosure())
    $sender = New-VLiteS8EvidenceSender -GoMode Rehearsal -CandidateSha $liveCandidate 60 $runner $exchange.Exchange $clockBlock 250
    $outcome = Measure-VLiteS8Read { & $sender 'GET' $blobUrl $null $getHeaders }
    $script:Messages.Add($outcome.Message)
    Assert ($outcome.Message -ceq 's8_evidence_refused: deadline' -and $outcome.Milliseconds -lt $outer) "deadline: a stalled body did not refuse at its deadline: '$($outcome.Message)' after $($outcome.Milliseconds) ms"
    Assert ($response.Content.Disposed -and $stalled.Disposed -and -not $stalled.OuterBoundReached) 'deadline: the stalled response was not disposed'
    $opening = New-VLiteS8FakeResponse 200 @{} (New-VLiteS8FakeBody) -StallOpen
    $exchange = New-Exchange ({ param($Request, $Body) $opening }.GetNewClosure())
    $outcome = Measure-VLiteS8Read { & (New-VLiteS8EvidenceSender -GoMode Rehearsal -CandidateSha $liveCandidate 60 $runner $exchange.Exchange $clockBlock 250) 'GET' $blobUrl $null $getHeaders }
    $script:Messages.Add($outcome.Message)
    Assert ($outcome.Message -ceq 's8_evidence_refused: deadline' -and $opening.Content.Disposed) "deadline: a stalled opening did not refuse at its deadline: '$($outcome.Message)'"
    $slow = New-VLiteS8FakeResponse 200 @{ ETag = '"0x8DD0000000000A"' } (New-VLiteS8FakeBody $phase1 -Chunk 4 -DelayMilliseconds 20)
    $exchange = New-Exchange ({ param($Request, $Body) $slow }.GetNewClosure())
    $answer = & (New-VLiteS8EvidenceSender -GoMode Rehearsal -CandidateSha $liveCandidate 60 $runner $exchange.Exchange $clockBlock 2000) 'GET' $blobUrl $null $getHeaders
    Assert ($answer.StatusCode -eq 200 -and (Get-VLiteS8Sha256 $answer.Body) -ceq $phase1Sha) 'deadline: a slow body within its deadline was not read whole'
}
Deadline 'publish: a PUT whose body passes its deadline is an unknown outcome, resolved by the readback within three PUTs' {
    # It landed: the readback finds the exact blob.
    $case = New-Case
    $bridge = New-StallingExchange $case.Service @('PUT')
    $publish = New-VLiteS8EvidencePublisher $case.Target (New-VLiteS8EvidenceSender -GoMode Rehearsal -CandidateSha $liveCandidate 60 $runner $bridge.Exchange $clockBlock 250) $case.Sleep
    $etag = & $publish (Get-Name $phase1) $phase1 'application/json'
    Assert ($etag -ceq $case.Service.Blobs[$blobUrl].ETag -and (Get-Methods $case.Service) -ceq 'PUT,GET' -and $case.Sleeps.Count -eq 0 -and
        $case.Service.Writes -eq 1) 'deadline: a PUT that landed, then stalled, was not resolved by its readback'
    Assert ($bridge.Bodies.Count -eq 1 -and $bridge.Bodies[0].Disposed -and -not $bridge.Bodies[0].OuterBoundReached) 'deadline: the stalled PUT body was not disposed'
    # It did not land: absent at the readback, so another create-only PUT after the backoff.
    $case = New-Case
    $case.Service.Faults.Add(@{ Method = 'PUT'; Status = 503; Code = 'ServerBusy' })
    $bridge = New-StallingExchange $case.Service @('PUT')
    $publish = New-VLiteS8EvidencePublisher $case.Target (New-VLiteS8EvidenceSender -GoMode Rehearsal -CandidateSha $liveCandidate 60 $runner $bridge.Exchange $clockBlock 250) $case.Sleep
    $etag = & $publish (Get-Name $phase1) $phase1 'application/json'
    Assert ($etag -ceq $case.Service.Blobs[$blobUrl].ETag -and (Get-Methods $case.Service) -ceq 'PUT,GET,PUT,GET' -and ($case.Sleeps -join ',') -ceq '2' -and
        $case.Service.Writes -eq 1) 'deadline: a stalled PUT that did not land was not retried create-only'
    # Three that stall and do not land: unavailable at the bound.
    $case = New-Case
    foreach ($n in 1..3) { $case.Service.Faults.Add(@{ Method = 'PUT'; Status = 503; Code = 'ServerBusy' }) }
    $bridge = New-StallingExchange $case.Service @('PUT', 'PUT', 'PUT')
    $publish = New-VLiteS8EvidencePublisher $case.Target (New-VLiteS8EvidenceSender -GoMode Rehearsal -CandidateSha $liveCandidate 60 $runner $bridge.Exchange $clockBlock 250) $case.Sleep
    Refuses { & $publish (Get-Name $phase1) $phase1 'application/json' } 'unavailable'
    Assert ((Get-Methods $case.Service) -ceq 'PUT,GET,PUT,GET,PUT,GET' -and ($case.Sleeps -join ',') -ceq '2,2' -and $case.Service.Writes -eq 0) 'deadline: three stalled PUTs were not the bound'
}
Deadline 'publish and read: a GET whose body passes its deadline is unknown, as an unreadable body is' {
    # After a 201 the readback must be the blob: a stalled one refuses readback, with no retry.
    $case = New-Case
    $bridge = New-StallingExchange $case.Service @('GET')
    $publish = New-VLiteS8EvidencePublisher $case.Target (New-VLiteS8EvidenceSender -GoMode Rehearsal -CandidateSha $liveCandidate 60 $runner $bridge.Exchange $clockBlock 250) $case.Sleep
    Refuses { & $publish (Get-Name $phase1) $phase1 'application/json' } 'readback'
    Assert ((Get-Methods $case.Service) -ceq 'PUT,GET' -and $case.Sleeps.Count -eq 0) 'deadline: a stalled readback after a 201 was retried'
    # After an unknown PUT, a stalled readback is unknown too: another create-only PUT.
    $case = New-Case
    $case.Service.Faults.Add(@{ Method = 'PUT'; Throw = $true })
    $bridge = New-StallingExchange $case.Service @('GET')
    $publish = New-VLiteS8EvidencePublisher $case.Target (New-VLiteS8EvidenceSender -GoMode Rehearsal -CandidateSha $liveCandidate 60 $runner $bridge.Exchange $clockBlock 250) $case.Sleep
    $etag = & $publish (Get-Name $phase1) $phase1 'application/json'
    Assert ($etag -ceq $case.Service.Blobs[$blobUrl].ETag -and (Get-Methods $case.Service) -ceq 'PUT,GET,PUT,GET' -and ($case.Sleeps -join ',') -ceq '2') 'deadline: an unknown PUT and a stalled readback were not followed by a create-only PUT'
    # Packet B's read: a stalled GET refuses readback.
    $case = New-Case
    $etag = & $case.Publish (Get-Name $phase1) $phase1 'application/json'
    $ref = @{ name = (Get-Name $phase1); raw_sha256 = $phase1Sha; byte_length = [long]11; media_type = 'application/json'; retention_revision = $etag }
    $bridge = New-StallingExchange $case.Service @('GET')
    Refuses { Read-VLiteS8EvidenceObject $case.Target $ref (New-VLiteS8EvidenceSender -GoMode Rehearsal -CandidateSha $liveCandidate 60 $runner $bridge.Exchange $clockBlock 250) } 'readback'
    Assert ($bridge.Bodies.Count -eq 1 -and $bridge.Bodies[0].Disposed) 'deadline: packet B''s stalled read was not disposed'
}
if ($deadlineFailures.Count) { throw "ruling 5: $($deadlineFailures.Count) failing cases: $($deadlineFailures -join '; ')" }

# --- Publish through the live sender: HttpClient messages to the fixture service ---------------------------------
$case = New-Case
$bridge = New-ServiceExchange $case.Service
$publish = New-VLiteS8EvidencePublisher $case.Target (New-VLiteS8EvidenceSender -GoMode Rehearsal -CandidateSha $liveCandidate 60 $runner $bridge.Exchange $clockBlock) $case.Sleep
$etag = & $publish (Get-Name $phase1) $phase1 'application/json'
Assert ($etag -ceq $case.Service.Blobs[$blobUrl].ETag -and $etag.StartsWith('"') -and $etag.EndsWith('"')) 'sender: the ETag survives HttpClient exactly, quotes included'
Assert ((Get-Methods $case.Service) -ceq 'PUT,GET' -and @($bridge.Log | Where-Object { $_.Bearer }).Count -eq 2) 'sender: the PUT and its readback, both with the bearer token'
Assert ((Get-HeaderList $bridge.Log[0].Headers) -ceq 'If-None-Match=*; x-ms-blob-type=BlockBlob; x-ms-version=2023-11-03' -and
    (Get-HeaderList $bridge.Log[0].ContentHeaders) -ceq "Content-MD5=$phase1Md5; Content-Type=application/json" -and
    (Get-HeaderList $bridge.Log[1].Headers) -ceq 'x-ms-version=2023-11-03') "sender: the publisher's exact headers on the wire"
Assert ((& $publish (Get-Name $phase1) $phase1 'application/json') -ceq $etag -and $case.Service.Writes -eq 1) 'sender: a re-publish reads the existing blob'
$etag = & $publish "objects/$lineSha" $line 'application/x-ndjson'
Assert ($etag -ceq $case.Service.Blobs[(Get-Url $case "objects/$lineSha")].ETag) 'sender: an NDJSON object through HttpClient'
$case.Service.Faults.Add(@{ Method = 'PUT'; Throw = $true })
$etag = & $publish (Get-Name $phase2) $phase2 'text/plain'
Assert ($etag -ceq $case.Service.Blobs[(Get-Url $case (Get-Name $phase2))].ETag -and ($case.Sleeps -join ',') -ceq '2') 'sender: a failed exchange is an unknown outcome'
# 401 and 403 refuse with the status and the error code, never the token or the Authorization value.
foreach ($pair in @(@(401, 'InvalidAuthenticationInfo'), @(401, 'NoAuthenticationInformation'), @(403, 'AuthorizationPermissionMismatch'), @(403, 'AuthorizationFailure'))) {
    $status = $pair[0]
    $code = $pair[1]
    $denied = New-Exchange ({ param($Request, $Body)
        & $newResponse $status @{ 'x-ms-error-code' = $code; 'WWW-Authenticate' = 'Bearer authorization_uri=https://login.microsoftonline.com/common/oauth2/authorize resource_id=https://storage.azure.com' } ([Text.Encoding]::ASCII.GetBytes("<?xml version=`"1.0`" encoding=`"utf-8`"?><Error><Code>$code</Code></Error>")) }.GetNewClosure())
    $publish = New-VLiteS8EvidencePublisher $evidence (New-VLiteS8EvidenceSender -GoMode Rehearsal -CandidateSha $liveCandidate 60 $runner $denied.Exchange $clockBlock) $case.Sleep
    $caught = @{ message = '' }
    $streams = @(& {
        $VerbosePreference = 'Continue'; $DebugPreference = 'Continue'; $InformationPreference = 'Continue'; $WarningPreference = 'Continue'
        try { $null = & $publish (Get-Name $phase1) $phase1 'application/json' } catch { $caught.message = $_.Exception.Message }
    } *>&1)
    $script:Messages.Add($caught.message)
    Assert ($caught.message -ceq "s8_evidence_refused: http $status $code") "denied: $status $code, got '$($caught.message)'"
    Assert (-not $caught.message.Contains($script:FakeToken) -and -not $caught.message.Contains('Bearer')) "denied: $status names no token"
    Assert ($streams.Count -eq 0) "denied: $status writes nothing to any stream"
    Assert ($denied.Log.Count -eq 1 -and $denied.Log[0].Method -ceq 'PUT' -and $denied.Log[0].Bearer -and (Test-Clean @($denied.Log))) "denied: $status was one PUT, the token sent but never recorded"
}

# --- Read-VLiteS8EvidenceObject: packet B's check ---------------------------------------------------------------
$case = New-Case
$etag = & $case.Publish (Get-Name $phase1) $phase1 'application/json'
$etag2 = & $case.Publish (Get-Name $phase2) $phase2 'application/json'
$ref = @{ name = (Get-Name $phase1); raw_sha256 = $phase1Sha; byte_length = [long]11; media_type = 'application/json'; retention_revision = $etag }
$count = $case.Service.Requests.Count
$bytes = Read-VLiteS8EvidenceObject $case.Target $ref $case.Service.Send
Assert ($bytes -is [byte[]] -and (Get-VLiteS8Sha256 $bytes) -ceq $phase1Sha) 'read: the exact bytes'
$read = $case.Service.Requests[$count]
Assert ($case.Service.Requests.Count -eq $count + 1 -and $read.Method -ceq 'GET' -and $read.Url -ceq $blobUrl -and
    (Get-HeaderList $read.Headers) -ceq 'x-ms-version=2023-11-03') 'read: one GET with x-ms-version alone, no conditional header'
Accepts { Read-VLiteS8EvidenceObject $case.Target (Copy-Map $ref @{ byte_length = 11 }) $case.Service.Send } 'read: an int byte_length'
foreach ($change in @(@{ name = (Get-Name $phase2) }, @{ name = "objects/$($phase1Sha.ToUpperInvariant())" }, @{ raw_sha256 = $phase1Sha.ToUpperInvariant() },
    @{ byte_length = [long]12 }, @{ byte_length = [long]10 }, @{ byte_length = '11' }, @{ byte_length = -1 }, @{ byte_length = [long]16MB + 1 },
    @{ retention_revision = $etag2 }, @{ retention_revision = $etag.Trim('"') }, @{ retention_revision = '' }, @{ media_type = 'text/plain' },
    @{ media_type = 'application/octet-stream' }, @{ name = $null }, @{ extra = 'x' })) {
    $bad = Copy-Map $ref $change
    Refuses { Read-VLiteS8EvidenceObject $case.Target $bad $case.Service.Send } 'readback'
}
Refuses { Read-VLiteS8EvidenceObject $case.Target "objects/$phase1Sha" $case.Service.Send } 'readback'
Refuses { Read-VLiteS8EvidenceObject $case.Target (Copy-Map $ref @{ name = "objects/$lineSha"; raw_sha256 = $lineSha; byte_length = [long]14 }) $case.Service.Send } 'readback'
# The blob under a ref's name is what the GET returns: other bytes there, or the ref's bytes under another name, refuse.
$null = Add-Blob $case.Service "objects/$lineSha" $forged 'application/json'
$forgedRef = @{ name = "objects/$lineSha"; raw_sha256 = $lineSha; byte_length = [long]11; media_type = 'application/json'; retention_revision = $case.Service.Blobs[(Get-Url $case "objects/$lineSha")].ETag }
Refuses { Read-VLiteS8EvidenceObject $case.Target $forgedRef $case.Service.Send } 'readback'
$misplacedEtag = Add-Blob $case.Service "objects/$emptySha" $phase1 'application/json'
Refuses { Read-VLiteS8EvidenceObject $case.Target (Copy-Map $ref @{ name = "objects/$emptySha"; retention_revision = $misplacedEtag }) $case.Service.Send } 'readback'
foreach ($fault in @(@{ Throw = $true }, @{ Status = 503; Code = 'ServerBusy' }, @{ Status = 403; Code = 'AuthorizationPermissionMismatch' }, @{ ETag = $null })) {
    $fault.Method = 'GET'
    $case.Service.Faults.Add($fault)
    Refuses { Read-VLiteS8EvidenceObject $case.Target $ref $case.Service.Send } 'readback'
}

# --- The C4 retention over the evidence store ---------------------------------------------------------------------
$case = New-Case
$retention = New-VLiteS8C4Retention (New-VLiteS8EvidencePublisher $case.Target $case.Service.Send $case.Sleep)
$first = New-VLiteS8C4Artifact $phase1 'application/json' $retention
$second = New-VLiteS8C4Artifact $phase1 'application/json' $retention
$third = New-VLiteS8C4Artifact $line 'application/x-ndjson' $retention
Assert ($first.retention_revision -ceq $case.Service.Blobs[$blobUrl].ETag -and
    $third.retention_revision -ceq $case.Service.Blobs[(Get-Url $case "objects/$lineSha")].ETag) "C4: retention_revision is the evidence store's ETag, exactly"
Assert ($second.retention_revision -ceq $first.retention_revision -and $third.retention_revision -cne $first.retention_revision) 'C4: identical bytes keep one reference'
Assert ($first.name -ceq "objects/$phase1Sha" -and $first.byte_length -eq 11 -and $third.name -ceq "objects/$lineSha" -and $third.media_type -ceq 'application/x-ndjson') 'C4: the references'
Assert ($case.Service.Writes -eq 2 -and (Get-Methods $case.Service) -ceq 'PUT,GET,PUT,GET') 'C4: one create-only PUT and readback per distinct object'
foreach ($artifact in @($first, $second, $third)) {
    $bytes = Read-VLiteS8EvidenceObject $case.Target $artifact $case.Service.Send
    Assert ((Get-VLiteS8Sha256 $bytes) -ceq $artifact.raw_sha256 -and $bytes.Length -eq $artifact.byte_length) "C4: $($artifact.name) reads back as packet B reads it"
}
$later = New-VLiteS8C4Artifact $phase1 'application/json' (New-VLiteS8C4Retention (New-VLiteS8EvidencePublisher $case.Target $case.Service.Send $case.Sleep))
Assert ($later.retention_revision -ceq $first.retention_revision -and $case.Service.Writes -eq 2) "C4: a later collection's re-publish returns the existing object's ETag"
$null = Add-Blob $case.Service (Get-Name $phase2) $forged 'application/json'
Refuses { New-VLiteS8C4Artifact $phase2 'application/json' $retention } 'conflict'
Assert (-not $retention.refs.ContainsKey($phase2Sha)) 'C4: a refused publish leaves no reference'

# --- The log path (-Log): a raw CI job log of up to 64 MiB, text/plain only (decision 41 W2) ----------------------
$case = New-Case
$logPublish = New-VLiteS8EvidencePublisher $case.Target $case.Service.Send $case.Sleep -Log
$big = [byte[]]::new(16MB + 1)
$bigName = Get-Name $big
$etag = & $logPublish $bigName $big 'text/plain'
Assert ($etag -ceq $case.Service.Blobs[(Get-Url $case $bigName)].ETag -and (Get-Methods $case.Service) -ceq 'PUT,GET' -and
    $case.Service.Requests[0].BodyLength -eq 16777217) 'log: 16 MiB + 1 is published and read back'
Refuses { & $case.Publish $bigName $big 'text/plain' } 'size'
Assert ($case.Service.Requests.Count -eq 2) 'log: the ordinary publisher still refuses 16 MiB + 1, before any request'
$bigRef = @{ name = $bigName; raw_sha256 = $bigName.Substring(8); byte_length = [long]$big.Length; media_type = 'text/plain'; retention_revision = $etag }
$bytes = Read-VLiteS8EvidenceObject $case.Target $bigRef $case.Service.Send -Log
Assert ($bytes.Length -eq 16777217 -and (Get-VLiteS8Sha256 $bytes) -ceq $bigRef.raw_sha256) 'log: the -Log reader reads it back'
Refuses { Read-VLiteS8EvidenceObject $case.Target $bigRef $case.Service.Send } 'readback'
$bytes = $null
$big = [byte[]]::new(64MB)
$etag = & $logPublish (Get-Name $big) $big 'text/plain'
Assert ($case.Service.Requests[$case.Service.Requests.Count - 2].BodyLength -eq 67108864 -and $etag -cmatch '\A"0x8DD') 'log: exactly 64 MiB is published'
$big = [byte[]]::new(64MB + 1)
$count = $case.Service.Requests.Count
Refuses { & $logPublish (Get-Name $big) $big 'text/plain' } 'size'
Assert ($case.Service.Requests.Count -eq $count) 'log: 64 MiB + 1 refuses before any request'
$big = $null
foreach ($type in @('application/json', 'application/x-ndjson')) { Refuses { & $logPublish (Get-Name $phase1) $phase1 $type } 'media-type' }
Assert ($case.Service.Requests.Count -eq $count) 'log: only text/plain, refused before any request'
$jsonEtag = & $case.Publish (Get-Name $phase1) $phase1 'application/json'
$jsonRef = @{ name = (Get-Name $phase1); raw_sha256 = $phase1Sha; byte_length = [long]11; media_type = 'application/json'; retention_revision = $jsonEtag }
Refuses { Read-VLiteS8EvidenceObject $case.Target $jsonRef $case.Service.Send -Log } 'readback'
# The -Log sender: its bodies, sent and read, within 64 MiB; text/plain alone.
$exchange = New-StreamedExchange (16MB + 1)
$response = & (New-VLiteS8EvidenceSender -GoMode Rehearsal -CandidateSha $liveCandidate 60 $runner $exchange.Exchange $clockBlock -Log) 'GET' $blobUrl $null $getHeaders
Assert ($response.Body.Length -eq 16777217) 'log sender: a body past 16 MiB is read whole'
$response = $null
$exchange = New-StreamedExchange (64MB + 1)
Refuses { & (New-VLiteS8EvidenceSender -GoMode Rehearsal -CandidateSha $liveCandidate 60 $runner $exchange.Exchange $clockBlock -Log) 'GET' $blobUrl $null $getHeaders } 'response-size'
$exchange = New-Exchange ({ param($Request, $Body) & $newResponse 201 @{ ETag = '"0x8DD00000000009"' } $null }.GetNewClosure())
$big = [byte[]]::new(16MB + 1)
$logHeaders = Copy-Map $putHeaders @{ 'Content-Type' = 'text/plain'; 'Content-MD5' = (Get-VLiteS8EvidenceMd5 $big) }
$response = & (New-VLiteS8EvidenceSender -GoMode Rehearsal -CandidateSha $liveCandidate 60 $runner $exchange.Exchange $clockBlock -Log) 'PUT' $blobUrl $big $logHeaders
Assert ($response.StatusCode -eq 201 -and $exchange.Log.Count -eq 1 -and (Get-HeaderList $exchange.Log[0].ContentHeaders).Contains('Content-Type=text/plain')) 'log sender: a 16 MiB + 1 text/plain PUT is sent'
Refuses { & (New-VLiteS8EvidenceSender -GoMode Rehearsal -CandidateSha $liveCandidate 60 $runner $exchange.Exchange $clockBlock -Log) 'PUT' $blobUrl $phase1 $putHeaders } 'header'
$big = [byte[]]::new(64MB + 1)
Refuses { & (New-VLiteS8EvidenceSender -GoMode Rehearsal -CandidateSha $liveCandidate 60 $runner $exchange.Exchange $clockBlock -Log) 'PUT' $blobUrl $big (Copy-Map $logHeaders @{ 'Content-MD5' = (Get-VLiteS8EvidenceMd5 $big) }) } 'body'
$big = $null
Assert ($exchange.Log.Count -eq 1) 'log sender: refusals send nothing'
# A -Log publisher or reader with no Send takes the live -Log sender, which has no seam offline: pin it.
Assert (${function:New-VLiteS8EvidenceState}.ToString().Contains('$Send = New-VLiteS8EvidenceSender -Log:$Log')) 'log: the default sender of a -Log publisher or reader is a -Log sender'

# --- h-wiring D2: the readiness probe (coordinator ruling, 2026-12-04) ---------------------------------------------
# Before phase 2's first publish, GETs of the reserved name objects/ + 64 zeros, which no publish writes (a name is its
# bytes' raw SHA-256), relative to the prefix: 404 BlobNotFound is ready. A 403 (the run actor's grant not yet
# effective), a GET with no answer (a failed exchange or body read, or a body past its deadline, ruling 5), a 408, a
# 429 or a 5xx polls again 15 s later, within one bound of 40 GETs; a 408, 429 or 5xx waits its Retry-After seconds
# instead when that is longer, at most 600. A 200 refuses foreign-object, any other answer and the sender's own
# refusals refuse at once, and the bound spent refuses not-ready.
$readyName = 'objects/' + ('0' * 64)
function New-ScriptedSend($Service, [object[]]$Script) {
    # Each call takes the next entry: a string is what the sender throws; $null passes the request to the service.
    $queue = [Collections.Generic.Queue[object]]::new()
    foreach ($entry in $Script) { $queue.Enqueue($entry) }
    $send = $Service.Send
    $calls = [Collections.Generic.List[string]]::new()
    return @{ Calls = $calls; Send = {
            param([string]$Method, [string]$Url, [byte[]]$Body, $Headers)
            $calls.Add("$Method $Url")
            if ($queue.Count -gt 0) { $next = $queue.Dequeue(); if ($null -ne $next) { throw $next } }
            & $send $Method $Url $Body $Headers
        }.GetNewClosure() }
}
function Wait-Ready($Case, [scriptblock]$Send = $Case.Service.Send) { Wait-VLiteS8EvidenceReady $Case.Target $Send $Case.Sleep }
$case = New-Case ''
$ready = Wait-Ready $case
Assert ((Get-VLiteS8SortedKeys $ready) -ceq 'answers,polls,waits' -and $ready.polls -eq 1 -and (@($ready.answers) -join ',') -ceq '404' -and
    @($ready.waits).Count -eq 0 -and $case.Sleeps.Count -eq 0) "ready: a first 404 BlobNotFound is not ready at once: $(ConvertTo-Json $ready -Compress)"
Assert ((Get-Methods $case.Service) -ceq 'GET' -and $case.Service.Requests[0].Url -ceq (Get-Url $case $readyName) -and
    (Get-HeaderList $case.Service.Requests[0].Headers) -ceq 'x-ms-version=2023-11-03' -and $case.Service.Writes -eq 0) 'ready: the probe is not one GET of the reserved name with x-ms-version alone'
$case = New-Case
$null = Wait-Ready $case
Assert ($case.Service.Requests[0].Url -ceq "$($containerUrl)evidence/$readyName") 'ready: the reserved name is not relative to the prefix'
# The run actor's grant takes effect: 403s, then 404.
$case = New-Case ''
foreach ($n in 1..2) { $case.Service.Faults.Add(@{ Method = 'GET'; Status = 403; Code = 'AuthorizationPermissionMismatch'; RetryAfter = '120' }) }
$ready = Wait-Ready $case
Assert ($ready.polls -eq 3 -and (@($ready.answers) -join ',') -ceq '403,403,404' -and (@($ready.waits) -join ',') -ceq '15,15' -and
    ($case.Sleeps -join ',') -ceq '15,15' -and (Get-Methods $case.Service) -ceq 'GET,GET,GET') "ready: 403s are not polled 15 s apart until the 404 (a 403's Retry-After unused): $(ConvertTo-Json $ready -Compress)"
# 408, 429 and 5xx: the same bound, each after its Retry-After when longer, at most 600 s; only delta-seconds count.
$case = New-Case ''
foreach ($fault in @(@{ Status = 429; Code = 'TooManyRequests'; RetryAfter = '30' }, @{ Status = 503; Code = 'ServerBusy'; RetryAfter = '5' },
    @{ Status = 500; Code = 'InternalError'; RetryAfter = '100000' }, @{ Status = 429; Code = 'TooManyRequests'; RetryAfter = 'Wed, 21 Oct 2026 07:28:00 GMT' },
    @{ Status = 408; Code = 'OperationTimedOut'; RetryAfter = '45' }, @{ Status = 502; Code = '' }, @{ Status = 599; Code = '' })) {
    $fault.Method = 'GET'
    $case.Service.Faults.Add($fault)
}
$ready = Wait-Ready $case
Assert ($ready.polls -eq 8 -and (@($ready.answers) -join ',') -ceq '429,503,500,429,408,502,599,404' -and
    (@($ready.waits) -join ',') -ceq '30,15,600,15,45,15,15' -and ($case.Sleeps -join ',') -ceq '30,15,600,15,45,15,15') "ready: 408, 429 and 5xx are not polled after their Retry-After, at most 600 s: $(ConvertTo-Json $ready -Compress)"
# No answer: a failed exchange, a body that did not arrive whole or passed its deadline, or a Send that threw.
$case = New-Case ''
$scripted = New-ScriptedSend $case.Service @('s8_evidence_refused: send', 's8_evidence_refused: receive', 's8_evidence_refused: deadline',
    'fixture: the connection was reset', $null)
$ready = Wait-Ready $case $scripted.Send
Assert ($ready.polls -eq 5 -and (@($ready.answers) -join ',') -ceq 'none,none,none,none,404' -and (@($ready.waits) -join ',') -ceq '15,15,15,15' -and
    $scripted.Calls.Count -eq 5) "ready: a GET with no answer is not polled again: $(ConvertTo-Json $ready -Compress)"
# The sender's own refusals are not transient: they refuse at once, as themselves.
foreach ($rule in @('token', 'url', 'header', 'method', 'body', 'response-size')) {
    $case = New-Case ''
    $scripted = New-ScriptedSend $case.Service @("s8_evidence_refused: $rule")
    Refuses { Wait-Ready $case $scripted.Send } $rule
    Assert ($scripted.Calls.Count -eq 1 -and $case.Sleeps.Count -eq 0) "ready: the sender's $rule refusal was polled again"
}
# The bound: 40 GETs, 39 waits, however the answers mix.
$case = New-Case ''
foreach ($n in 1..40) { $case.Service.Faults.Add(@{ Method = 'GET'; Status = 403; Code = 'AuthorizationPermissionMismatch' }) }
Refuses { Wait-Ready $case } 'not-ready'
Assert ((Get-Methods $case.Service) -ceq ((@('GET') * 40) -join ',') -and $case.Sleeps.Count -eq 39 -and @($case.Sleeps | Where-Object { $_ -ne 15 }).Count -eq 0) 'ready: 40 403s are not the bound, 15 s apart'
$case = New-Case ''
foreach ($n in 1..20) { $case.Service.Faults.Add(@{ Method = 'GET'; Status = 403; Code = 'AuthorizationPermissionMismatch' }) }
foreach ($n in 1..20) { $case.Service.Faults.Add(@{ Method = 'GET'; Status = 503; Code = 'ServerBusy' }) }
$case.Service.Faults.Add(@{ Method = 'GET'; Status = 403; Code = 'AuthorizationPermissionMismatch' })
Refuses { Wait-Ready $case } 'not-ready'
Assert ($case.Service.Requests.Count -eq 40 -and $case.Service.Faults.Count -eq 1) 'ready: 403s and 503s do not share one bound of 40 GETs'
$case = New-Case ''
foreach ($n in 1..39) { $case.Service.Faults.Add(@{ Method = 'GET'; Status = 403; Code = 'AuthorizationPermissionMismatch' }) }
$ready = Wait-Ready $case
Assert ($ready.polls -eq 40 -and @($ready.waits).Count -eq 39) 'ready: a 404 at the 40th GET is not ready'
# A foreign object under the reserved name refuses, and so does any other answer, each after one GET.
$case = New-Case ''
$null = Add-Blob $case.Service $readyName $phase1 'application/json' ''
Refuses { Wait-Ready $case } 'foreign-object'
Assert ((Get-Methods $case.Service) -ceq 'GET' -and $case.Sleeps.Count -eq 0) 'ready: a 200 under the reserved name was polled again'
foreach ($fault in @(@{ Status = 404; Code = 'ContainerNotFound' }, @{ Status = 404; Code = '' }, @{ Status = 401; Code = 'InvalidAuthenticationInfo' },
    @{ Status = 400; Code = 'InvalidUri' }, @{ Status = 409; Code = 'LeaseIdMissing' }, @{ Status = 412; Code = 'ConditionNotMet' }, @{ Status = 304; Code = '' },
    @{ Status = 206; Code = '' })) {
    $case = New-Case ''
    $fault.Method = 'GET'
    $case.Service.Faults.Add($fault)
    Refuses { Wait-Ready $case } ("http $($fault.Status) $($fault.Code)").TrimEnd()
    Assert ((Get-Methods $case.Service) -ceq 'GET' -and $case.Sleeps.Count -eq 0) "ready: a $($fault.Status) $($fault.Code) was polled again"
}
Refuses { Wait-VLiteS8EvidenceReady @{ account = $account; container = 's8-evidence' } $case.Service.Send $case.Sleep } 'target'
# Ruling 5 through the live sender: a body past its deadline is a GET with no answer, polled again within the bound.
$case = New-Case ''
$bridge = New-StallingExchange $case.Service @('GET')
$ready = Wait-VLiteS8EvidenceReady $case.Target (New-VLiteS8EvidenceSender -GoMode Rehearsal -CandidateSha $liveCandidate 60 $runner $bridge.Exchange $clockBlock 250) $case.Sleep
Assert ($ready.polls -eq 2 -and (@($ready.answers) -join ',') -ceq 'none,404' -and (@($ready.waits) -join ',') -ceq '15' -and
    (Get-Methods $case.Service) -ceq 'GET,GET') "ready: a stalled body was not a GET with no answer, polled again: $(ConvertTo-Json $ready -Compress)"
Assert ($bridge.Bodies.Count -eq 1 -and $bridge.Bodies[0].Disposed -and -not $bridge.Bodies[0].OuterBoundReached) 'ready: the stalled probe body was not disposed at its deadline'
$case = New-Case ''
$bridge = New-StallingExchange $case.Service (@('GET') * 40)
$outcome = Measure-VLiteS8Read { Wait-VLiteS8EvidenceReady $case.Target (New-VLiteS8EvidenceSender -GoMode Rehearsal -CandidateSha $liveCandidate 60 $runner $bridge.Exchange $clockBlock 100) $case.Sleep }
$script:Messages.Add($outcome.Message)
Assert ($outcome.Message -ceq 's8_evidence_refused: not-ready' -and $case.Service.Requests.Count -eq 40 -and $case.Sleeps.Count -eq 39 -and
    @($bridge.Bodies | Where-Object { -not $_.Disposed -or $_.OuterBoundReached }).Count -eq 0) "ready: 40 stalled bodies are not the bound: '$($outcome.Message)'"
${function:Assert-VLiteS8LiveGo} = $script:RealLiveGo

# --- Invariants over every request the suite made -----------------------------------------------------------------
$all = @(foreach ($service in $script:Services) { $service.Requests })
Assert ($all.Count -gt 100 -and @($all | Where-Object { $_.Method -cne 'PUT' -and $_.Method -cne 'GET' }).Count -eq 0) 'invariant: only PUT and GET ever reach the service'
Assert (@($all | Where-Object { $_.Method -ceq 'PUT' -and $_.Headers['If-None-Match'] -cne '*' }).Count -eq 0) 'invariant: every PUT is create-only'
Assert (@($all | Where-Object { $_.Method -ceq 'GET' -and (Get-HeaderList $_.Headers) -cne 'x-ms-version=2023-11-03' }).Count -eq 0) 'invariant: every GET carries x-ms-version alone'
Assert (Test-Clean $all) 'invariant: no service record holds the token'
Assert (@($script:Exchanges | Where-Object { -not (Test-Clean @($_.Log)) }).Count -eq 0) 'invariant: no exchange record holds the token'
Assert (@($script:Messages | Where-Object { $_.Contains($script:FakeToken) -or $_.Contains('Bearer') }).Count -eq 0) 'invariant: no message holds the token or an Authorization value'
# T2-2(c): outside the region that passes it, the go check is the real one, which refuses a mode that is not live.
$goRefusal = ''
try { Assert-VLiteS8LiveGo 'Postflight' ('0' * 40) } catch { $goRefusal = $_.Exception.Message }
Assert ($goRefusal -ceq 's8_go_refused: live: no go mode Postflight') "T2-2 the go passes outside the region that needs it: '$goRefusal'"
if (-not $Mutants) { Exit-VLiteS8AzGuard $azGuard }
Write-Output "s8-evidence-store: $script:Checks checks passed"

if ($Mutants) {
    # Each mutant replaces one exact text, found exactly once, in a scratch copy of this directory.
    $changes = @(
        @('E01', 's8-evidence-store.ps1', '''If-None-Match'' = ''*''; ', ''),
        @('E02', 's8-evidence-store.ps1', 'if (-not (Test-VLiteS8EvidenceSameBytes $created.bytes $Bytes)) { throw ''s8_evidence_refused: readback'' }', ''),
        @('E03', 's8-evidence-store.ps1', 'if ($created.etag -cne $etag) { throw ''s8_evidence_refused: readback'' }', ''),
        @('E04', 's8-evidence-store.ps1', 'if ($created.etag -cne $etag) { throw ''s8_evidence_refused: readback'' }', 'if ($created.etag -cne $etag) { return $created.etag }'),
        @('E05', 's8-evidence-store.ps1', 'if (-not (Test-VLiteS8EvidenceSameBytes $found.bytes $Bytes) -or $found.contentType -cne $MediaType)', 'if ($found.contentType -cne $MediaType)'),
        @('E06', 's8-evidence-store.ps1', 'if ((Get-VLiteS8Sha256 $Bytes) -cne $Name.Substring(8)) { throw ''s8_evidence_refused: bytes'' }', ''),
        @('E07', 's8-evidence-store.ps1', '$script:VLiteS8EvidenceMaxBytes = 16MB', '$script:VLiteS8EvidenceMaxBytes = 16MB + 1'),
        @('E08', 's8-evidence-store.ps1', 'if ($Method -cne ''GET'' -and $Method -cne ''PUT'') { throw ''s8_evidence_refused: method'' }', 'if ($Method -cne ''GET'' -and $Method -cne ''PUT'' -and $Method -cne ''DELETE'') { throw ''s8_evidence_refused: method'' }'),
        @('E09', 's8-evidence-store.ps1', '$script:VLiteS8EvidenceAttempts = 3', '$script:VLiteS8EvidenceAttempts = 4'),
        @('E10', 's8-evidence-store.ps1', 'if ($response -isnot [Net.Http.HttpResponseMessage]) { throw ''s8_evidence_refused: send'' }', 'if ($response -isnot [Net.Http.HttpResponseMessage]) { throw (''s8_evidence_refused: send '' + $request.Headers.ToString()) }'),
        @('E11', 's8-evidence-store.ps1', 'if ($created.contentType -cne $MediaType) { throw ''s8_evidence_refused: readback'' }', ''),
        @('E12', 's8-evidence-store.ps1', '($put.StatusCode -eq 412 -and $code -ceq ''ConditionNotMet'')', '($false)'),
        @('E13', 's8-evidence-store.ps1', 'if ($etag -cnotmatch $State.EtagPattern) { throw ''s8_evidence_refused: etag'' }', ''),
        @('E14', 's8-evidence-store.ps1', '($put.StatusCode -eq 409 -and $code -ceq ''BlobAlreadyExists'')', '($put.StatusCode -eq 409)'),
        @('E15', 's8-evidence-store.ps1', '(?:/$script:VLiteS8EvidenceSegmentPattern)+\z"', '(?:/$script:VLiteS8EvidenceSegmentPattern)+(?:\?.*)?\z"'),
        @('E16', 's8-evidence-store.ps1', '$Headers[''If-None-Match''] -ceq ''*'' -and ', ''),
        @('E17', 's8-evidence-store.ps1', 'if ((Get-VLiteS8EvidenceHeader $response.Headers ''ETag'') -cne $Ref[''retention_revision'']) { throw ''s8_evidence_refused: readback'' }', ''),
        @('E18', 's8-evidence-store.ps1', 'if ((Get-VLiteS8Sha256 $bytes) -cne $hash) { throw ''s8_evidence_refused: readback'' }', ''),
        @('E19', 's8-evidence-store.ps1', 'if ($bytes.Length -ne $length) { throw ''s8_evidence_refused: readback'' }', ''),
        @('E20', 's8-evidence-store.ps1', 'if ((Get-VLiteS8EvidenceHeader $response.Headers ''Content-Type'') -cne $Ref[''media_type'']) { throw ''s8_evidence_refused: readback'' }', ''),
        @('E21', 's8-evidence-store.ps1', '$script:VLiteS8EvidenceSegmentPattern = ''[a-z0-9._-]*[a-z0-9_-]''', '$script:VLiteS8EvidenceSegmentPattern = ''[a-z0-9._-]+'''),
        @('E22', 's8-evidence-store.ps1', '$prefix.Length -gt 256 -or', '$false -or'),
        @('E23', 's8-evidence-store.ps1', '.TotalMinutes -gt 4)', '.TotalMinutes -gt 40)'),
        @('E24', 's8-evidence-store.ps1', '$response = Invoke-VLiteS8EvidenceRequest $State ''GET'' $Url $null @{ ''x-ms-version'' = $State.Version }', '$response = Invoke-VLiteS8EvidenceRequest $State ''GET'' $Url $null @{ ''x-ms-version'' = $State.Version; ''If-Match'' = ''*'' }'),
        @('E25', 's8-evidence-store.ps1', 'for ($attempt = 1; $attempt -le $State.Attempts; $attempt++) {', 'for ($attempt = 1; $attempt -le 1; $attempt++) {'),
        @('E26', 's8-arm-transport.ps1', 'if ($memory.Length + $read -gt $MaxBytes) { throw $Oversized }', ''),
        @('E27', 's8-evidence-store.ps1', '$request.Content.Headers.ContentMD5 = [Convert]::FromBase64String($Headers[''Content-MD5''])', ''),
        @('E28', 's8-evidence-store.ps1', '$request.Headers.Authorization = [Net.Http.Headers.AuthenticationHeaderValue]::new(''Bearer'', $State.Token)', ''),
        @('E29', 's8-evidence-store.ps1', 'if ($attempt -gt 1) { $null = & $State.Sleep $State.BackoffSeconds }', ''),
        @('E30', 's8-evidence-store.ps1', '($Response.StatusCode -ge 500 -and $Response.StatusCode -le 599)', '($false)'),
        @('E31', 's8-evidence-store.ps1', 'if ($null -ne $Response.Content) { $headers += @($Response.Content.Headers) }', ''),
        @('E32', 's8-arm-transport.ps1', 'if ($null -ne $declared -and $declared -gt $MaxBytes) { throw $Oversized }', ''),
        @('E33', 's8-evidence-store.ps1', 'if ($null -ne $declared -and $bytes.Length -ne $declared) { throw ''s8_evidence_refused: receive'' }', ''),
        @('E34', 's8-evidence-store.ps1', 'if ($key -isnot [string] -or $key -cnotin @(''account'', ''container'', ''prefix'')) { throw ''s8_evidence_refused: target'' }', ''),
        @('E35', 's8-evidence-store.ps1', ' -or $Ref[''name''] -cne "objects/$hash"', ''),
        @('E36', 's8-evidence-store.ps1', '$token -cnotmatch ''\A[A-Za-z0-9._~+/-]+=*\z''', '$false'),
        @('E37', 's8-evidence-store.ps1', 'if ($Name -cnotmatch ''\Aobjects/[0-9a-f]{64}\z'')', 'if ($Name -notmatch ''\Aobjects/[0-9a-f]{64}\z'')'),
        @('E38', 's8-evidence-store.ps1', 'if ($MediaType -cnotin $State.MediaTypes)', 'if ($MediaType -notin $State.MediaTypes)'),
        @('E39', 's8-evidence-store.ps1', 'if ($Bytes.Length -gt $State.MaxBytes)', 'if ($Bytes.Length -ge $State.MaxBytes)'),
        @('E40', 's8-evidence-store.ps1', '''Content-MD5'' = (Get-VLiteS8EvidenceMd5 $Bytes) }', '''Content-MD5'' = (Get-VLiteS8EvidenceMd5 ([byte[]]::new(1))) }'),
        @('E41', 's8-evidence-store.ps1', '$script:VLiteS8EvidenceVersion = ''2023-11-03''', '$script:VLiteS8EvidenceVersion = ''2021-08-06'''),
        @('E42', 's8-evidence-store.ps1', '''--subscription'', $script:VLiteS8Subscription, ', ''),
        @('E43', 's8-evidence-store.ps1', '$script:VLiteS8EvidenceResource = ''https://storage.azure.com/''', '$script:VLiteS8EvidenceResource = ''https://management.azure.com/'''),
        @('E44', 's8-evidence-store.ps1', '$Response.StatusCode -eq 408 -or $Response.StatusCode -eq 429 -or', ''),
        @('E45', 's8-evidence-store.ps1', 'if ($code -is [string] -and $code -cmatch ''\A[A-Za-z][A-Za-z0-9]{0,99}\z'') { return $code }', 'if ($code -is [string]) { return $code }'),
        @('E46', 's8-evidence-store.ps1', 'return @{ StatusCode = [int]$response.StatusCode;', 'return @{ StatusCode = $response.StatusCode;'),
        @('E47', 's8-evidence-store.ps1', 'if ($null -eq $State.Token -or ($now - $State.TokenAt).TotalMinutes -gt 4) {', 'if ($true) {'),
        @('E48', 's8-evidence-store.ps1', '[Collections.Generic.Dictionary[string, string]]::new([StringComparer]::OrdinalIgnoreCase)', '[Collections.Generic.Dictionary[string, string]]::new([StringComparer]::Ordinal)'),
        @('E49', 's8-evidence-store.ps1', 'if ($found.etag -cnotmatch $State.EtagPattern) { throw ''s8_evidence_refused: etag'' }', ''),
        @('E50', 's8-evidence-store.ps1', ' -or $found.contentType -cne $MediaType)', ')'),
        # Coordinator ruling 5: the old unbounded read back in the sender, and a deadline read as an empty body.
        @('E51', 's8-evidence-store.ps1', '$bytes = Read-VLiteS8BoundedBody $Response $MaxBytes $DeadlineMilliseconds ''s8_evidence_refused: response-size''', 'if ($null -ne $declared -and $declared -gt $MaxBytes) { throw ''s8_evidence_refused: response-size'' }; $stream = $Response.Content.ReadAsStreamAsync().GetAwaiter().GetResult(); $memory = [IO.MemoryStream]::new(); $buffer = [byte[]]::new(65536); while (($read = $stream.Read($buffer, 0, $buffer.Length)) -gt 0) { if ($memory.Length + $read -gt $MaxBytes) { throw ''s8_evidence_refused: response-size'' }; $memory.Write($buffer, 0, $read) }; $bytes = $memory.ToArray()'),
        @('E52', 's8-evidence-store.ps1', '{ throw ''s8_evidence_refused: deadline'' }', '{ return ,([byte[]]::new(0)) }'),
        # Decision 41 W2: the log path's bound and type, and -Log reaching the sender, the publisher and the reader.
        @('E53', 's8-evidence-store.ps1', '$script:VLiteS8EvidenceLogMaxBytes = 64MB', '$script:VLiteS8EvidenceLogMaxBytes = 64MB + 1'),
        @('E54', 's8-evidence-store.ps1', '$script:VLiteS8EvidenceLogMediaTypes = @(''text/plain'')', '$script:VLiteS8EvidenceLogMediaTypes = $script:VLiteS8EvidenceMediaTypes'),
        @('E55', 's8-evidence-store.ps1', '$limits = Get-VLiteS8EvidenceLimits -Log:$Log', '$limits = Get-VLiteS8EvidenceLimits'),
        @('E56', 's8-evidence-store.ps1', '$objectLimits = Get-VLiteS8EvidenceLimits -Log:$Log', '$objectLimits = Get-VLiteS8EvidenceLimits'),
        @('E57', 's8-evidence-store.ps1', '$Send = New-VLiteS8EvidenceSender -Log:$Log', '$Send = New-VLiteS8EvidenceSender'),
        @('E58', 's8-evidence-store.ps1', 'if ($Log) { return @{ MaxBytes = $script:VLiteS8EvidenceLogMaxBytes', 'if ($true) { return @{ MaxBytes = $script:VLiteS8EvidenceLogMaxBytes'),
        @('E59', 's8-evidence-store.ps1', '$state = New-VLiteS8EvidenceState $Target $Send $null -Log:$Log', '$state = New-VLiteS8EvidenceState $Target $Send $null'),
        # Pre-go lane 1, F1: the sender's first request no longer checks the go.
        @('E60', 's8-evidence-store.ps1', '& $state.Check', '$null = $state.Check'),
        # Batch 80 (coordinator ruling 2, 2026-12-09): the Handler seam under T2-2, and the collection's one client.
        @('E61', 's8-evidence-store.ps1', 'if ($null -eq $TokenRunner -or ($null -eq $Exchange -and $null -eq $Handler)) {', 'if ($null -eq $TokenRunner -or $null -eq $Exchange) {'),
        @('E62', 's8-evidence-store.ps1', '$lease = & $State.Lease $State.Connections $State $new', '$lease = $null'),
        @('E63', 's8-evidence-store.ps1', 'if ($null -ne $made -and $null -eq $lease) {', 'if ($null -ne $made) {'),
        @('E64', 's8-evidence-store.ps1', 'if ($null -eq $TokenRunner -or ($null -eq $Exchange -and $null -eq $Handler)) {', 'if ($null -eq $TokenRunner) {'),
        # Only the collection's senders opt in: a state without a lease (the export's GET state) is leased anyway, or the
        # export's GET state carries one.
        @('E65', 's8-evidence-store.ps1', 'if ($null -ne $State.Lease) { $lease = & $State.Lease $State.Connections $State $new }', '$lease = & $State.Lease $State.Connections $State $new'),
        @('E66', 's8-evidence-export.ps1', 'Invoke = ${function:Invoke-VLiteS8EvidenceExportGet} }', 'Invoke = ${function:Invoke-VLiteS8EvidenceExportGet}; Connections = $script:VLiteS8Connections; Lease = ${function:Get-VLiteS8ConnectionLease} }')
    )
    $scratch = Join-Path ([IO.Path]::GetTempPath()) ('vlite-evstore-mutants-' + [guid]::NewGuid().ToString('N'))
    # From -File, "E01,E02" arrives as one string.
    $MutantIds = @($MutantIds | ForEach-Object { $_ -split ',' } | Where-Object { $_ })
    $unknownIds = @($MutantIds | Where-Object { $_ -cnotin (@('E00') + @($changes | ForEach-Object { $_[0] })) })
    if ($unknownIds.Count -gt 0) { throw "Unknown mutant IDs: $($unknownIds -join ',')" }
    $null = [IO.Directory]::CreateDirectory($scratch)
    try {
        $shell = (Get-Process -Id $PID).Path
        foreach ($change in ((,@('E00', '', '', '')) + $changes)) {
            # -MutantIds runs a subset, so batches can run in parallel; the default runs every mutant.
            if ($MutantIds.Count -gt 0 -and $change[0] -cnotin $MutantIds) { continue }
            $directory = Join-Path (Join-Path $scratch $change[0]) 'deploy\azure-container-apps\ha'
            $null = [IO.Directory]::CreateDirectory($directory)
            Copy-Item -Path (Join-Path $PSScriptRoot '*.ps1') -Destination $directory
            if ($change[0] -cne 'E00') {
                $path = Join-Path $directory $change[1]
                $source = [IO.File]::ReadAllText($path)
                $at = $source.IndexOf($change[2], [StringComparison]::Ordinal)
                if ([string]::IsNullOrEmpty($change[2]) -or $at -lt 0 -or $source.IndexOf($change[2], $at + 1, [StringComparison]::Ordinal) -ge 0) {
                    throw "Mutant $($change[0]) target must match exactly once: $($change[2])"
                }
                [IO.File]::WriteAllText($path, $source.Replace($change[2], $change[3]), [Text.UTF8Encoding]::new($false))
            }
            $process = [Diagnostics.Process]::new()
            $process.StartInfo.FileName = $shell
            $process.StartInfo.Arguments = '-NoProfile -NonInteractive -ExecutionPolicy Bypass -File "' + (Join-Path $directory 's8-evidence-store.test.ps1') + '"'
            $process.StartInfo.UseShellExecute = $false
            $process.StartInfo.RedirectStandardOutput = $true
            $process.StartInfo.RedirectStandardError = $true
            $process.StartInfo.EnvironmentVariables['VLITE_S8_EVIDENCE_MUTANT'] = '1'
            $null = $process.Start()
            $stdout = $process.StandardOutput.ReadToEndAsync()
            $stderr = $process.StandardError.ReadToEndAsync()
            $process.WaitForExit()
            $output = $stdout.Result + $stderr.Result
            $exitCode = $process.ExitCode
            $process.Dispose()
            if ($change[0] -ceq 'E00') {
                Assert ($exitCode -eq 0) "E00 must survive: $output"
                Write-Output 'E00 SURVIVED'
            } else {
                Assert ($exitCode -ne 0 -and $output -notmatch 'ParserError|Unexpected token|Missing closing') "$($change[0]) must be behaviorally killed: $output"
                # The failure that ended the run, as the suite's trap printed it.
                $deciding = @($stdout.Result -split "`r?`n" | Where-Object { $_.StartsWith('DECIDING :: ', [StringComparison]::Ordinal) })
                $why = ''
                if ($deciding.Count -gt 0) { $why = $deciding[0].Substring(12); if ($why.Length -gt 220) { $why = $why.Substring(0, 220) + '...' } }
                Write-Output "$($change[0]) KILLED :: $why"
            }
        }
    } finally { Remove-Item -LiteralPath $scratch -Recurse -Force }
    Exit-VLiteS8AzGuard $azGuard
}
