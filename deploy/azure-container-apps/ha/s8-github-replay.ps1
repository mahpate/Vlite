#Requires -Version 5.1
<#
DD-009 S8 GitHub replay (batch 74; dd009-s8-run-composition.md sections 2.2 to 2.5, the coordinator's rulings Q1 to Q3).
Run's W3 and W2 producers (s8-d9-prerequisites.ps1, s8-s7-provenance.ps1) read the go SHA's CI run from a capture made
before Run, never from GitHub. W2's records can't be pinned before Run: each names objects in the run's own evidence
container by the ETags their create-only PUTs return, and phase 2 creates that container (section 2.1). Their input can
be pinned. So the operator captures the run once (-Mode Capture). The producers themselves drive the capture, through a
recorder over the live GitHub sender and with dry publishers, so the capture holds exactly the requests they make, and
their checks have passed over exactly the bytes it keeps. It is written create-only into the run's private folder, and
s8-inputs v9 pins the document by its SHA-256 (ciEvidence.capture); the document pins each body by its SHA-256. In Run
the same producers read a replay of it, which has no network path: Run holds no GitHub token and sends GitHub nothing.

New-VLiteS8GitHubRecorder Send            -> @{ Send; Exchanges }: the live sender's first answer to each request, kept
Invoke-VLiteS8GitHubProducers ...         -> W3's three prerequisites, then W2's S7Evidence, over one sender
Invoke-VLiteS8GitHubCaptureRun ...        -> -Mode Capture's core: the producers over a recorder with dry publishers,
                                             then the capture written; returns its {path, sha256}
Read-VLiteS8GitHubCapture ...             -> the pinned capture, checked, with its bodies' bytes
New-VLiteS8GitHubReplaySender Capture     -> @{ Send; Served; Refusals; Total }: the capture's answers and nothing else
Assert-VLiteS8GitHubReplayUsed Replay     -> every exchange was served
Invoke-VLiteS8GitHubReplayProducers ...   -> the producers over a replay, at the capture's time, every exchange served
Test-VLiteS8RunCiEvidence ...             -> Run's pre-check (R6): the producers over a replay, dry, before any Azure call

The capture document, vlite.s8-github-capture/1, is canonical JSON in C4's profile (printable ASCII, keys sorted):
  {attempt, capturedUnixMs, exchanges, headSha, repository, runId, schema}
and each exchange, in the order the producers first asked for it:
  {anonymous, body: {length, path, sha256}, contentType: [..], location: [..], maxBytes, status, step, url}
- (url, step, anonymous) is unique: the recorder answers a request it has already answered from its first answer, so
  each such request has one answer. The producers ask for the jobs pages and the run once per kind.
- step is one of the producers' (s8-github-capture.ps1): jobs, run, job, log redirect or log; only the log is
  anonymous. Its status is the one the producers accept: 302 for the log redirect, with exactly one https Location, and
  200 otherwise, with exactly one Content-Type for the JSON steps. contentType and location are those headers' values,
  the only two the producers read.
- body names its bytes: github-capture-<sha256>.bin directly in the run folder, one file per distinct body, of length
  at most maxBytes, the request's own bound. The redirect's Location is a signed URL that GitHub expires within minutes:
  it stays in the owner-only run folder and is never published.

The replay answers a request only if its URL, step and anonymity are one exchange's, all compared ordinally, and its
MaxBytes is that exchange's. Each answer is a new hashtable with a copy of the bytes, as Invoke-VLiteS8GitHubCapture
requires. Any other request throws a fixed text that echoes nothing, which the producers report as
`s8_github_capture_refused: <step> sender`; the replay keeps its own rule in Refusals, for run.json. A replay that
ends with an exchange it never served refuses `unused exchange`, so the capture holds nothing the producers didn't ask
for. Refusals throw `s8_github_replay_refused: <rule>`; the producers' own refusals pass through as theirs.
#>
if (-not (Test-Path Function:\Invoke-VLiteS8PhaseTwo)) { . (Join-Path $PSScriptRoot 'qualify-disposable-writer.ps1') }
if (-not (Test-Path Function:\Invoke-VLiteS8D9Prerequisites)) { . (Join-Path $PSScriptRoot 's8-d9-prerequisites.ps1') }

$script:VLiteS8GitHubCaptureSchema = 'vlite.s8-github-capture/1'
$script:VLiteS8GitHubCaptureName = 'github-capture.json'
$script:VLiteS8GitHubCaptureBodyPrefix = 'github-capture-'
$script:VLiteS8GitHubCaptureBodySuffix = '.bin'
$script:VLiteS8GitHubCaptureMembers = @('attempt', 'capturedUnixMs', 'exchanges', 'headSha', 'repository', 'runId', 'schema')
$script:VLiteS8GitHubExchangeMembers = @('anonymous', 'body', 'contentType', 'location', 'maxBytes', 'status', 'step', 'url')
$script:VLiteS8GitHubBodyMembers = @('length', 'path', 'sha256')
# ciEvidence as s8-capture-inputs v1 carries it, and as s8-inputs v9 pins it, with the capture's {path, sha256}.
$script:VLiteS8GitHubCiMembers = @('attempt', 'repository', 'runId')
$script:VLiteS8GitHubPinnedMembers = @('attempt', 'capture', 'repository', 'runId')
# The producers' steps (s8-github-capture.ps1), the one anonymous step, the redirect and the JSON steps.
$script:VLiteS8GitHubSteps = @('jobs', 'run', 'job', 'log redirect', 'log')
$script:VLiteS8GitHubJsonSteps = @('jobs', 'run', 'job')
$script:VLiteS8GitHubMaxSafe = [long]9007199254740991
# The producers' largest bound, the raw log's (P3's 64 MiB, s8-s7-provenance.ps1).
$script:VLiteS8GitHubMaxBody = [long]67108864
# A dry publisher's answer: an ETag W2's reference check admits, for runs that retain nothing.
$script:VLiteS8GitHubDryPublish = { param([string]$Name, [byte[]]$Bytes, [string]$MediaType) '"dry"' }

function Stop-VLiteS8GitHubReplay([string]$Rule) {
    throw "s8_github_replay_refused: $Rule"
}

function Test-VLiteS8GitHubReplayMembers($Value, [string[]]$Names) {
    # A closed object: exactly these members, each under its exact name. The shared JSON reader's maps match names
    # without case, so the names are compared ordinally here; get_Count and get_Keys, so a member named Count or Keys
    # never answers for them.
    if ($Value -isnot [Collections.IDictionary] -or $Value.get_Count() -ne $Names.Count) { return $false }
    $known = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    foreach ($name in $Names) { $null = $known.Add($name) }
    foreach ($key in @($Value.get_Keys())) { if ($key -isnot [string] -or -not $known.Contains($key)) { return $false } }
    return $true
}

function Test-VLiteS8GitHubReplayCount($Value, [long]$Minimum, [long]$Maximum = $script:VLiteS8GitHubMaxSafe) {
    # A JSON integer within the bounds: no text, float or boolean.
    return (($Value -is [int] -or $Value -is [long]) -and [long]$Value -ge $Minimum -and [long]$Value -le $Maximum)
}

function Test-VLiteS8GitHubReplayUrl($Value) {
    # An absolute https URL with no user information or fragment, as the live sender and the producers admit one.
    $uri = $null
    return ($Value -is [string] -and $Value -cmatch '\A[\x21-\x7e]{1,8192}\z' -and [Uri]::TryCreate($Value, [UriKind]::Absolute, [ref]$uri) -and
        [string]::Equals($uri.Scheme, 'https', [StringComparison]::Ordinal) -and $uri.UserInfo.Length -eq 0 -and $uri.Fragment.Length -eq 0)
}

function Get-VLiteS8GitHubReplayKey([string]$Url, [string]$Step, [bool]$Anonymous) {
    # The one key of a request: its step, its anonymity and its URL, compared ordinally. No step or URL holds a line feed.
    $mark = '0'
    if ($Anonymous) { $mark = '1' }
    return "$Step`n$mark`n$Url"
}

function Get-VLiteS8GitHubBodyName([string]$Sha256) {
    return ($script:VLiteS8GitHubCaptureBodyPrefix + $Sha256 + $script:VLiteS8GitHubCaptureBodySuffix)
}

function Assert-VLiteS8GitHubCiEvidence($CiEvidence, [switch]$Pinned) {
    # ciEvidence: exactly {repository, runId, attempt} (s8-capture-inputs v1), or with capture too (Pinned: s8-inputs v9),
    # the repository in the capture module's form (Get-VLiteS8GitHubRoot) and the run and attempt JSON integers from 1
    # to 2^53-1.
    $members = $script:VLiteS8GitHubCiMembers
    if ($Pinned) { $members = $script:VLiteS8GitHubPinnedMembers }
    if (-not (Test-VLiteS8GitHubReplayMembers $CiEvidence $members)) { Stop-VLiteS8GitHubReplay 'ciEvidence' }
    $repository = $CiEvidence['repository']
    if ($repository -isnot [string] -or $repository -cnotmatch '\A[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+\z' -or
        $repository -cmatch '(?:\A|/)\.{1,2}(?:/|\z)') { Stop-VLiteS8GitHubReplay 'ciEvidence repository' }
    foreach ($name in @('runId', 'attempt')) {
        if (-not (Test-VLiteS8GitHubReplayCount $CiEvidence[$name] 1)) { Stop-VLiteS8GitHubReplay "ciEvidence $name" }
    }
    return [ordered]@{ repository = $repository; runId = [long]$CiEvidence['runId']; attempt = [long]$CiEvidence['attempt'] }
}

function Assert-VLiteS8GitHubPolicyRepository([byte[]]$Policy, [string]$Repository) {
    # The producers ask for W1b's repository's run: the captured one must be it, or the capture would name one run and
    # hold another's answers.
    try { $expectation = Get-VLiteS8S7Expectation $Policy 's7' } catch { Stop-VLiteS8GitHubReplay "policy: $($_.Exception.Message)" }
    if (-not [string]::Equals([string]$expectation.repository, $Repository, [StringComparison]::Ordinal)) {
        Stop-VLiteS8GitHubReplay 'repository is not the acceptor policy''s'
    }
}

function Get-VLiteS8GitHubHeader($Headers, [string]$Name) {
    # One header's values as the producers read them: the sender's hashtable, looked up as they look it up.
    $values = @($Headers[$Name])
    $kept = [Collections.Generic.List[string]]::new()
    foreach ($value in $values) {
        if ($null -eq $value) { continue }
        if ($value -isnot [string]) { Stop-VLiteS8GitHubReplay 'answer' }
        $kept.Add($value)
    }
    return ,([string[]]$kept.ToArray())
}

function ConvertTo-VLiteS8GitHubExchange([string]$Url, [long]$MaxBytes, [string]$Step, [bool]$Anonymous, $Answer) {
    # The live sender's answer as the producers use it: its status, a copy of its bytes and the two headers they read.
    if ($Answer -isnot [hashtable] -or $Answer['Body'] -isnot [byte[]] -or $Answer['Headers'] -isnot [hashtable] -or
        ($Answer['StatusCode'] -isnot [int] -and $Answer['StatusCode'] -isnot [long])) { Stop-VLiteS8GitHubReplay 'answer' }
    $body = [byte[]]$Answer['Body'].Clone()
    if ($body.LongLength -gt $MaxBytes) { Stop-VLiteS8GitHubReplay 'answer' }
    return [ordered]@{ url = $Url; step = $Step; anonymous = $Anonymous; maxBytes = $MaxBytes; status = [int]$Answer['StatusCode']
        contentType = (Get-VLiteS8GitHubHeader $Answer['Headers'] 'Content-Type'); location = (Get-VLiteS8GitHubHeader $Answer['Headers'] 'Location')
        body = $body }
}

function New-VLiteS8GitHubReplayAnswer($Exchange) {
    # A new hashtable each time, as Invoke-VLiteS8GitHubCapture requires, with a copy of the bytes and of the two header
    # lists, so a caller that changes an answer changes nothing kept. A header with no value is absent, as from the
    # live sender.
    $headers = @{}
    $types = [string[]]$Exchange['contentType']
    $locations = [string[]]$Exchange['location']
    if ($types.Length -gt 0) { $headers['Content-Type'] = [string[]]$types.Clone() }
    if ($locations.Length -gt 0) { $headers['Location'] = [string[]]$locations.Clone() }
    return @{ StatusCode = [int]$Exchange['status']; Body = [byte[]]$Exchange['body'].Clone(); Headers = $headers }
}

function New-VLiteS8GitHubRecorder([scriptblock]$Send) {
    # The capture's sender: each request's first answer from the live sender, kept in first-request order; a request
    # asked again is answered from that answer, so each has one, and the producers see what the replay will serve. A
    # live refusal passes through as the sender's own, and nothing is kept for it.
    if ($null -eq $Send) { Stop-VLiteS8GitHubReplay 'sender' }
    $state = @{ Send = $Send; Exchanges = [Collections.Generic.List[object]]::new()
        Index = [Collections.Generic.Dictionary[string, object]]::new([StringComparer]::Ordinal)
        Key = ${function:Get-VLiteS8GitHubReplayKey}; Keep = ${function:ConvertTo-VLiteS8GitHubExchange}; Answer = ${function:New-VLiteS8GitHubReplayAnswer} }
    $recorder = {
        param([string]$Url, [long]$MaxBytes, [string]$Step, [bool]$Anonymous = $false)
        $key = & $state.Key $Url $Step $Anonymous
        if ($state.Index.ContainsKey($key)) {
            $exchange = $state.Index[$key]
            if ([long]$exchange['maxBytes'] -ne $MaxBytes) { throw 's8_github_replay_refused: max bytes' }
            return (& $state.Answer $exchange)
        }
        $answer = & $state.Send $Url $MaxBytes $Step $Anonymous
        $exchange = & $state.Keep $Url $MaxBytes $Step $Anonymous $answer
        $state.Index[$key] = $exchange
        $state.Exchanges.Add($exchange)
        return (& $state.Answer $exchange)
    }.GetNewClosure()
    return @{ Send = $recorder; Exchanges = $state.Exchanges }
}

function ConvertFrom-VLiteS8GitHubCaptureDocument([byte[]]$Bytes, $Ci, [string]$HeadSha) {
    # The document's own rules (the header), before any body is read: canonical, closed, this run attempt at this
    # commit, and each exchange one the producers can have asked for and accepted. Returns its parts, each body named.
    $text = $null
    try { $text = [Text.UTF8Encoding]::new($false, $true).GetString($Bytes) } catch { $text = $null }
    if ($null -eq $text -or -not $text.StartsWith('{', [StringComparison]::Ordinal)) { Stop-VLiteS8GitHubReplay 'capture' }
    $document = $null
    $canonical = $null
    try { $document = ConvertFrom-VLiteS8Json $text; $canonical = ConvertTo-VLiteS8C4Canonical $document } catch { $canonical = $null }
    if ($document -isnot [Collections.IDictionary] -or $null -eq $canonical -or -not [string]::Equals($canonical, $text, [StringComparison]::Ordinal)) {
        Stop-VLiteS8GitHubReplay 'capture is not canonical'
    }
    if (-not (Test-VLiteS8GitHubReplayMembers $document $script:VLiteS8GitHubCaptureMembers)) { Stop-VLiteS8GitHubReplay 'capture members' }
    if ($document['schema'] -isnot [string] -or -not [string]::Equals($document['schema'], $script:VLiteS8GitHubCaptureSchema, [StringComparison]::Ordinal)) {
        Stop-VLiteS8GitHubReplay 'capture schema'
    }
    if ($document['repository'] -isnot [string] -or -not [string]::Equals($document['repository'], [string]$Ci.repository, [StringComparison]::Ordinal) -or
        -not (Test-VLiteS8GitHubReplayCount $document['runId'] 1) -or [long]$document['runId'] -ne [long]$Ci.runId -or
        -not (Test-VLiteS8GitHubReplayCount $document['attempt'] 1) -or [long]$document['attempt'] -ne [long]$Ci.attempt) {
        Stop-VLiteS8GitHubReplay 'capture is not ciEvidence''s run attempt'
    }
    if ($HeadSha -cnotmatch '\A[0-9a-f]{40}\z' -or $document['headSha'] -isnot [string] -or
        -not [string]::Equals($document['headSha'], $HeadSha, [StringComparison]::Ordinal)) { Stop-VLiteS8GitHubReplay 'capture is not the candidate''s' }
    if (-not (Test-VLiteS8GitHubReplayCount $document['capturedUnixMs'] 1)) { Stop-VLiteS8GitHubReplay 'capture time' }
    $items = $document['exchanges']
    if ($items -isnot [array] -or $items.Length -eq 0) { Stop-VLiteS8GitHubReplay 'capture exchanges' }
    $keys = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    $exchanges = [Collections.Generic.List[object]]::new()
    foreach ($item in $items) {
        if (-not (Test-VLiteS8GitHubReplayMembers $item $script:VLiteS8GitHubExchangeMembers) -or
            -not (Test-VLiteS8GitHubReplayMembers $item['body'] $script:VLiteS8GitHubBodyMembers)) { Stop-VLiteS8GitHubReplay 'capture exchange' }
        $step = $item['step']
        if ($step -isnot [string] -or [Array]::IndexOf([string[]]$script:VLiteS8GitHubSteps, $step) -lt 0 -or $item['anonymous'] -isnot [bool] -or
            [bool]$item['anonymous'] -ne [bool][string]::Equals($step, 'log', [StringComparison]::Ordinal) -or -not (Test-VLiteS8GitHubReplayUrl $item['url'])) {
            Stop-VLiteS8GitHubReplay 'capture exchange'
        }
        $redirect = [string]::Equals($step, 'log redirect', [StringComparison]::Ordinal)
        $status = 200
        if ($redirect) { $status = 302 }
        if (-not (Test-VLiteS8GitHubReplayCount $item['status'] 0 999) -or [long]$item['status'] -ne [long]$status) { Stop-VLiteS8GitHubReplay 'capture status' }
        foreach ($header in @('contentType', 'location')) {
            if ($item[$header] -isnot [array]) { Stop-VLiteS8GitHubReplay 'capture header' }
            foreach ($value in $item[$header]) { if ($value -isnot [string]) { Stop-VLiteS8GitHubReplay 'capture header' } }
        }
        $types = [string[]]@($item['contentType'])
        $locations = [string[]]@($item['location'])
        if (([Array]::IndexOf([string[]]$script:VLiteS8GitHubJsonSteps, $step) -ge 0 -and $types.Length -ne 1) -or
            ($redirect -and ($locations.Length -ne 1 -or -not (Test-VLiteS8GitHubReplayUrl $locations[0])))) { Stop-VLiteS8GitHubReplay 'capture header' }
        if (-not (Test-VLiteS8GitHubReplayCount $item['maxBytes'] 1 $script:VLiteS8GitHubMaxBody)) { Stop-VLiteS8GitHubReplay 'capture bound' }
        $body = $item['body']
        $sha = $body['sha256']
        if ($sha -isnot [string] -or $sha -cnotmatch '\A[0-9a-f]{64}\z' -or $body['path'] -isnot [string] -or
            -not [string]::Equals($body['path'], (Get-VLiteS8GitHubBodyName $sha), [StringComparison]::Ordinal) -or
            -not (Test-VLiteS8GitHubReplayCount $body['length'] 0 ([long]$item['maxBytes']))) { Stop-VLiteS8GitHubReplay 'capture body' }
        if (-not $keys.Add((Get-VLiteS8GitHubReplayKey $item['url'] $step $item['anonymous']))) { Stop-VLiteS8GitHubReplay 'capture has a repeated request' }
        $exchanges.Add([ordered]@{ url = [string]$item['url']; step = $step; anonymous = [bool]$item['anonymous']; maxBytes = [long]$item['maxBytes']
            status = [int]$item['status']; contentType = $types; location = $locations
            body = [ordered]@{ path = [string]$body['path']; sha256 = $sha; length = [long]$body['length'] } })
    }
    return [ordered]@{ repository = [string]$document['repository']; runId = [long]$document['runId']; attempt = [long]$document['attempt']
        headSha = $HeadSha; capturedUnixMs = [long]$document['capturedUnixMs']; exchanges = $exchanges.ToArray() }
}

function Read-VLiteS8GitHubCapture {
    # The capture v9's ciEvidence.capture pins: the document by its SHA-256 (Read-VLiteS8RecordBytes, relative to the
    # run folder), then each distinct body from its file directly in that folder (Assert-VLiteS8EvidenceFileAdmitted: an
    # evidence name, no link), of its length and SHA-256. Record, when given, must be ciEvidence.capture's {path,
    # sha256}. Returns the capture with each body's bytes, and the document's SHA-256.
    param([string]$InputRoot, $Record, $CiEvidence, [string]$CandidateSha)
    $ci = Assert-VLiteS8GitHubCiEvidence $CiEvidence -Pinned
    $pinned = $CiEvidence['capture']
    if ($null -eq $Record) { $Record = $pinned }
    $same = $false
    try { $same = [string]::Equals((ConvertTo-VLiteS8Canonical $Record), (ConvertTo-VLiteS8Canonical $pinned), [StringComparison]::Ordinal) } catch { $same = $false }
    if (-not $same -or $Record -isnot [Collections.IDictionary]) { Stop-VLiteS8GitHubReplay 'ciEvidence capture' }
    $bytes = Read-VLiteS8RecordBytes $InputRoot $Record 'ciEvidence.capture'
    $capture = ConvertFrom-VLiteS8GitHubCaptureDocument $bytes $ci $CandidateSha
    $read = [Collections.Generic.Dictionary[string, byte[]]]::new([StringComparer]::Ordinal)
    foreach ($exchange in $capture.exchanges) {
        $body = $exchange.body
        if (-not $read.ContainsKey($body.sha256)) {
            $content = $null
            try {
                $file = Assert-VLiteS8EvidenceFileAdmitted -Folder $InputRoot -Path ([IO.Path]::Combine($InputRoot, $body.path))
                $content = [IO.File]::ReadAllBytes($file)
            } catch { $content = $null }
            if ($null -eq $content -or -not [string]::Equals((Get-VLiteS8Sha256 $content), $body.sha256, [StringComparison]::Ordinal)) {
                Stop-VLiteS8GitHubReplay 'capture body'
            }
            $read[$body.sha256] = $content
        }
        $content = $read[$body.sha256]
        if ([long]$content.LongLength -ne [long]$body.length) { Stop-VLiteS8GitHubReplay 'capture body' }
        $exchange.body = [byte[]]$content.Clone()
    }
    $capture.sha256 = Get-VLiteS8Sha256 $bytes
    return $capture
}

function New-VLiteS8GitHubReplaySender($Capture) {
    # The replay (the header): the capture's answers to exactly its requests, and nothing else. Served is the set of
    # keys answered; Total the capture's exchanges; Refusals the replay's own rules, in order.
    if ($Capture -isnot [Collections.IDictionary] -or $Capture['exchanges'] -isnot [array] -or $Capture['exchanges'].Length -eq 0) {
        Stop-VLiteS8GitHubReplay 'capture'
    }
    $index = [Collections.Generic.Dictionary[string, object]]::new([StringComparer]::Ordinal)
    foreach ($exchange in $Capture['exchanges']) {
        if ($exchange -isnot [Collections.IDictionary] -or $exchange['url'] -isnot [string] -or $exchange['step'] -isnot [string] -or
            $exchange['anonymous'] -isnot [bool] -or ($exchange['maxBytes'] -isnot [long] -and $exchange['maxBytes'] -isnot [int]) -or
            ($exchange['status'] -isnot [int] -and $exchange['status'] -isnot [long]) -or $exchange['body'] -isnot [byte[]] -or
            $exchange['contentType'] -isnot [string[]] -or $exchange['location'] -isnot [string[]]) { Stop-VLiteS8GitHubReplay 'capture' }
        $key = Get-VLiteS8GitHubReplayKey $exchange['url'] $exchange['step'] $exchange['anonymous']
        if ($index.ContainsKey($key)) { Stop-VLiteS8GitHubReplay 'capture has a repeated request' }
        $index[$key] = $exchange
    }
    $state = @{ Index = $index; Served = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
        Refusals = [Collections.Generic.List[string]]::new(); Key = ${function:Get-VLiteS8GitHubReplayKey}; Answer = ${function:New-VLiteS8GitHubReplayAnswer} }
    $replay = {
        param([string]$Url, [long]$MaxBytes, [string]$Step, [bool]$Anonymous = $false)
        $key = & $state.Key $Url $Step $Anonymous
        if (-not $state.Index.ContainsKey($key)) {
            $state.Refusals.Add('unlisted request')
            throw 's8_github_replay_refused: unlisted request'
        }
        $exchange = $state.Index[$key]
        if ([long]$exchange['maxBytes'] -ne $MaxBytes) {
            $state.Refusals.Add('max bytes')
            throw 's8_github_replay_refused: max bytes'
        }
        $null = $state.Served.Add($key)
        return (& $state.Answer $exchange)
    }.GetNewClosure()
    return @{ Send = $replay; Served = $state.Served; Refusals = $state.Refusals; Total = [int]$index.Count }
}

function Assert-VLiteS8GitHubReplayUsed($Replay) {
    # After the producers: every exchange was served, so the capture held exactly what they asked for.
    if ($Replay -isnot [Collections.IDictionary] -or $Replay['Served'] -isnot [Collections.Generic.HashSet[string]] -or
        $Replay['Served'].Count -ne [int]$Replay['Total']) {
        if ($Replay -is [Collections.IDictionary] -and $Replay['Refusals'] -is [Collections.Generic.List[string]]) { $Replay['Refusals'].Add('unused exchange') }
        Stop-VLiteS8GitHubReplay 'unused exchange'
    }
}

function Invoke-VLiteS8GitHubProducers {
    # W3's three prerequisites, then W2 for kind s7, over one sender and one pair of publishers, in that order at capture
    # and in Run alike. Returns the prerequisites in G's order, each kind's W2, and the S7Evidence.
    param($Sender, [byte[]]$Policy, [string]$HeadSha, $RunId, $Attempt, [scriptblock]$Publish, [scriptblock]$PublishLog,
        [scriptblock]$Resolver, [scriptblock]$Clock)
    $prerequisites = Invoke-VLiteS8D9Prerequisites -Policy $Policy -HeadSha $HeadSha -RunId $RunId -Attempt $Attempt -Sender $Sender `
        -Publish $Publish -PublishLog $PublishLog -Resolver $Resolver -Clock $Clock
    $s7 = Invoke-VLiteS8S7Provenance -Policy $Policy -Kind 's7' -HeadSha $HeadSha -RunId $RunId -Attempt $Attempt -Sender $Sender `
        -Publish $Publish -PublishLog $PublishLog -Resolver $Resolver -Clock $Clock
    return [ordered]@{ prerequisites = $prerequisites.prerequisites; results = $prerequisites.results; s7 = $s7.s7_evidence; s7Result = $s7 }
}

function Invoke-VLiteS8GitHubCaptureRun {
    # -Mode Capture's core (Q2): before Run, from the go SHA's finished CI run. The CLI checks the go for Run at the
    # candidate (Q3), admits the capture inputs and the run folder, and builds the live GitHub sender under its live
    # switch; the token goes only to api.github.com, and no Azure call is made. This runs W3 and then W2 over a
    # recorder of that sender, with dry publishers and the capture's time as their clock, then writes each distinct
    # body and then the document, create-only, into the run folder: a producer's refusal writes nothing. Returns the
    # document's {path, sha256} for ciEvidence.capture.
    param($Inputs, [string]$InputRoot, [byte[]]$Policy, [scriptblock]$Send, [scriptblock]$Clock, [scriptblock]$Resolver)
    if ($Inputs -isnot [Collections.IDictionary]) { Stop-VLiteS8GitHubReplay 'inputs' }
    $head = $Inputs['candidateSha']
    if ($head -isnot [string] -or $head -cnotmatch '\A[0-9a-f]{40}\z') { Stop-VLiteS8GitHubReplay 'candidateSha' }
    $ci = Assert-VLiteS8GitHubCiEvidence $Inputs['ciEvidence']
    Assert-VLiteS8GitHubPolicyRepository $Policy $ci.repository
    if ($null -eq $Clock) { Stop-VLiteS8GitHubReplay 'clock' }
    $recorder = New-VLiteS8GitHubRecorder $Send
    $now = & $Clock
    if ($now -isnot [DateTime] -or [int]$now.Kind -ne [int][DateTimeKind]::Utc) { Stop-VLiteS8GitHubReplay 'clock' }
    $captured = [long][DateTimeOffset]::new($now).ToUnixTimeMilliseconds()
    $producerClock = { $captured }.GetNewClosure()
    $null = Invoke-VLiteS8GitHubProducers -Sender $recorder.Send -Policy $Policy -HeadSha $head -RunId $ci.runId -Attempt $ci.attempt `
        -Publish $script:VLiteS8GitHubDryPublish -PublishLog $script:VLiteS8GitHubDryPublish -Resolver $Resolver -Clock $producerClock
    $bodies = [Collections.Generic.Dictionary[string, byte[]]]::new([StringComparer]::Ordinal)
    $items = [Collections.Generic.List[object]]::new()
    foreach ($exchange in $recorder.Exchanges) {
        $sha = Get-VLiteS8Sha256 $exchange.body
        if (-not $bodies.ContainsKey($sha)) { $bodies[$sha] = $exchange.body }
        $items.Add([ordered]@{ anonymous = [bool]$exchange.anonymous
            body = [ordered]@{ length = [long]$exchange.body.LongLength; path = (Get-VLiteS8GitHubBodyName $sha); sha256 = $sha }
            contentType = [object[]]$exchange.contentType; location = [object[]]$exchange.location; maxBytes = [long]$exchange.maxBytes
            status = [long]$exchange.status; step = $exchange.step; url = $exchange.url })
    }
    if ($items.Count -eq 0) { Stop-VLiteS8GitHubReplay 'capture exchanges' }
    $document = [ordered]@{ attempt = $ci.attempt; capturedUnixMs = $captured; exchanges = $items.ToArray(); headSha = $head
        repository = $ci.repository; runId = $ci.runId; schema = $script:VLiteS8GitHubCaptureSchema }
    $text = $null
    try { $text = ConvertTo-VLiteS8C4Canonical $document } catch { $text = $null }
    if ($null -eq $text) { Stop-VLiteS8GitHubReplay 'capture profile' }
    $bytes = [Text.Encoding]::ASCII.GetBytes($text)
    # The document this writes is one its reader admits, before anything is written.
    $null = ConvertFrom-VLiteS8GitHubCaptureDocument $bytes $ci $head
    $names = [string[]]@($bodies.Keys)
    [Array]::Sort($names, [StringComparer]::Ordinal)
    foreach ($sha in $names) {
        $written = Write-VLiteS8EvidenceFile -Directory $InputRoot -Name (Get-VLiteS8GitHubBodyName $sha) -Bytes $bodies[$sha]
        if (-not [string]::Equals($written, $sha, [StringComparison]::Ordinal)) { Stop-VLiteS8GitHubReplay 'capture body' }
    }
    $sha256 = Write-VLiteS8EvidenceFile -Directory $InputRoot -Name $script:VLiteS8GitHubCaptureName -Bytes $bytes
    return [ordered]@{ path = $script:VLiteS8GitHubCaptureName; sha256 = $sha256 }
}

function Invoke-VLiteS8GitHubReplayProducers($Capture, $Replay, [byte[]]$Policy, [scriptblock]$Publish, [scriptblock]$PublishLog,
    [scriptblock]$Resolver) {
    # The producers over one replay of the capture, with its time as their clock, so W2's captured_unix_ms is the
    # capture's (G only checks its form), then every exchange must have been served.
    Assert-VLiteS8GitHubPolicyRepository $Policy ([string]$Capture['repository'])
    $captured = [long]$Capture['capturedUnixMs']
    $clock = { $captured }.GetNewClosure()
    $produced = Invoke-VLiteS8GitHubProducers -Sender $Replay.Send -Policy $Policy -HeadSha ([string]$Capture['headSha']) -RunId $Capture['runId'] `
        -Attempt $Capture['attempt'] -Publish $Publish -PublishLog $PublishLog -Resolver $Resolver -Clock $clock
    Assert-VLiteS8GitHubReplayUsed $Replay
    return $produced
}

function Test-VLiteS8RunCiEvidence {
    # R6, before any Azure call: the producers over a fresh replay of the verified capture with dry publishers, so a
    # capture they would refuse refuses before phase 2 spends anything. Nothing is retained. A refusal is
    # `s8_run_refused: ci evidence: <the producer's or the replay's message>`, with the replay's own rule when it had one.
    param($Capture, [byte[]]$Policy, [string]$CandidateSha, [scriptblock]$Resolver)
    $replay = $null
    try {
        if ($Capture -isnot [Collections.IDictionary] -or $Capture['headSha'] -isnot [string] -or $CandidateSha -cnotmatch '\A[0-9a-f]{40}\z' -or
            -not [string]::Equals($Capture['headSha'], $CandidateSha, [StringComparison]::Ordinal)) { Stop-VLiteS8GitHubReplay 'capture is not the candidate''s' }
        $replay = New-VLiteS8GitHubReplaySender $Capture
        $null = Invoke-VLiteS8GitHubReplayProducers $Capture $replay $Policy $script:VLiteS8GitHubDryPublish $script:VLiteS8GitHubDryPublish $Resolver
    } catch {
        $message = [string]$_.Exception.Message
        if ($null -ne $replay -and $replay.Refusals.Count -gt 0 -and -not $message.StartsWith('s8_github_replay_refused:', [StringComparison]::Ordinal)) {
            $message += " (replay: $($replay.Refusals[0]))"
        }
        throw "s8_run_refused: ci evidence: $message"
    }
}
