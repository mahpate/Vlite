#Requires -Version 5.1
<#
DD-009 S8 campaign seams (batch 73; dd009-s8-campaign-seams.md): the live seams that S2's scenario driver (s8-campaign.ps1,
dd009-s8-campaign.md section 1) calls in -Mode Run, over the run's ARM transport and log channel. Nothing here builds a
sender: the CLI builds Run's go-gated transport, with -RunFaultIds naming the run's w0 and gw, and its log channel, and
passes them in with the plan and the C4 retention.

New-VLiteS8CampaignSeams -Transport -LogChannel -Plan -Retention -> exactly these six scriptblocks:
  ArmGet @{ kind = 'revisions' | 'app'; role = 'w0' | 'gw' } -> @{ status; bytes; evidence }: the app's revisions list, or the app
  ArmGet @{ kind = 'executions'; job }      -> @{ status; bytes; evidence }: one of the plan's request jobs' executions list
  ReadReplicas @{ role; revision }          -> @{ status; bytes; evidence }: that revision's replicas list
  Fault @{ method = 'POST'; path }           -> @{ StatusCode; evidence }: one revision action
  ReadConsole @{ app; query; notBeforeUtc }  -> @{ rows; evidence }: the rows of one of w0's console reads
  ReadConsole @{ job; execution; query; notBeforeUtc } -> @{ rows; evidence }: a Failed xfer's or stage's refusal line
  Clock                                      -> the channel's UTC clock, as a DateTimeOffset
  Sleep Seconds                              -> the channel's sleep, of 1 to 3600 seconds
Get-VLiteS8CampaignConsoleQueryUrls Plan     -> the console reads' plan-form URLs, for -Mode Plan and the command scope

- Fault sends only POST <this run's w0 or gw ID>/revisions/<revision>/(restart|activate|deactivate)?api-version=<the
  Container Apps version>: one of Get-VLiteS8FaultActions' paths with its placeholder filled in, which must also pass
  Assert-VLiteS8FaultActionScope (decision 21). The revision is one that the app's latest revisions list named.
  Anything else refuses before any request. The seams refuse to be built unless the transport names exactly this run's
  w0 and gw as its fault apps (-RunFaultIds), so a Rehearsal, Image or ReadDelete transport is never used.
- Reads are GETs only: this run's two apps, their revisions lists, the replicas of a revision a list named, and the
  executions list of each of the plan's request jobs, whose bytes row 14 judges. A console read is one of w0's fixed
  (app, markers) pairs below, or the refusal line of an execution of one of the plan's xfer or stage request jobs
  (option A), sent as its plan-form URL with only its execution and timespan filled in. No answer, a 408, a 429 or a
  5xx is tried again 15 seconds later, three GETs in all; anything else refuses.
- Each ARM exchange's intent ({intent: {method, path}}, canonical) is retained before the transport is called, and its
  response's exact bytes after; a console read's query text before, and its deciding response's bytes after. All are
  create-only C4 objects (New-VLiteS8C4Artifact), and each result's evidence lists their ArtifactRefs. An intent never
  says the request was sent: a refusal below the seam may stop it first.
- Fail closed (F1, the coordinator's ruling): only a genuine no-answer failure is no answer (Test-VLiteS8CampaignSeamNoAnswer:
  a body past its deadline, an answer that came but can't be used (malformed, undecodable or oversized), or an HTTP, I/O
  or cancellation error, but never a file or an assembly that didn't load). It returns no status (no StatusCode for
  Fault) with the intent's evidence, as does a malformed answer or a revisions or replicas list that names a further
  page; nothing fabricates one. An executions list comes back as it came, a further page too: S2 reads that as
  unreadable. S2 reads a missing status as unreadable and a missing StatusCode as an unknown outcome. Any other
  failure below a seam (the go, a sender's gate, its token, a transport's refusal, a load failure, any other error)
  refuses.
- Every refusal is a fixed `s8_campaign_seam_refused: <name>` and echoes no input. The one stop after a sent request is
  Fault's, when its answered POST's response can't be retained: `s8_campaign_seam_stopped: the POST was sent and
  answered <status>, but its response was not retained`.
#>
if (-not (Test-Path Function:\Invoke-VLiteS8PhaseTwo)) { . (Join-Path $PSScriptRoot 'qualify-disposable-writer.ps1') }
if (-not (Test-Path Function:\Get-VLiteS8CampaignConsoleQuery)) { . (Join-Path $PSScriptRoot 's8-campaign.ps1') }

# The campaign's console reads, each (role, marker names) of S2's markers: rows 1 and 2 (AD-C1, AD-C2) and each S8-01
# repetition (AD-C4) read w0's refusal and witness lines; S8-03 (row 9) reads its receipt; S8-04 (row 10) S3's latch
# events. A read outside this list refuses, so the command scope admits exactly what -Mode Plan lists.
$script:VLiteS8CampaignConsoleReads = @(@('w0', @('refusal', 'witness')), @('w0', @('witness')), @('w0', @('admission')))
# Option A (the coordinator's ruling): the campaign also reads a Failed xfer's or stage's refusal line (AD-C9), on each
# of the plan's request jobs of these steps, by the execution its request names.
$script:VLiteS8CampaignRefusalSteps = @('xfer', 'stage')
# F1 (the coordinator's ruling): the only exceptions below a seam that are no answer, besides the transport's own
# signals, by type or a type derived from one, thrown as themselves or as the inner error of a .NET call. A timeout is a
# cancellation. A file or an assembly that didn't load is an I/O type too, but refuses (Test-VLiteS8CampaignSeamLoadFailure).
$script:VLiteS8CampaignSeamNoAnswerTypes = @('System.Net.Http.HttpRequestException', 'System.IO.IOException', 'System.OperationCanceledException')
# The transport's answers that came but can't be used: a malformed answer (Invoke-VLiteS8Arm), an undecodable one
# (Read-VLiteS8ArmRaw, ConvertTo-VLiteS8ArmRawReply, the live sender's decode) or one past its size cap (the live ARM and
# log senders' body reads). Each is thrown only after the request was sent, so it may have taken effect: no answer, never
# a refusal (S1, the coordinator's ruling on the review of 3d2231a7). Compared ordinally, as is the deadline's text.
$script:VLiteS8CampaignSeamUnusable = @('malformed ARM response', 'ARM response is not valid UTF-8', 'oversized ARM response', 's8_log_refused: oversized')
$script:VLiteS8CampaignSeamMaxSleep = 3600

function Test-VLiteS8CampaignSeamText($Value, [string]$Expected) {
    # A string, equal ordinally: no collection, number or $null reads as text.
    return ($Value -is [string] -and [string]::Equals($Value, $Expected, [StringComparison]::Ordinal))
}

function Assert-VLiteS8CampaignSeamRequest($Request, [string[]]$Fields) {
    # Exactly these fields, by ordinal name, or the seam refuses before any request. The dictionary's own keys (F3): an
    # entry named Count or Keys never stands in for them.
    if ($Request -isnot [Collections.IDictionary]) { throw 's8_campaign_seam_refused: request' }
    $allowed = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    foreach ($field in $Fields) { $null = $allowed.Add($field) }
    $keys = @($Request.PSBase.Keys)
    if ($keys.Count -ne $allowed.Count) { throw 's8_campaign_seam_refused: request' }
    foreach ($key in $keys) {
        if ($key -isnot [string] -or -not $allowed.Contains($key)) { throw 's8_campaign_seam_refused: request' }
    }
}

function Test-VLiteS8CampaignSeamField($Request, [string]$Name) {
    # Whether a request dictionary names this field, by its own keys and ordinally.
    if ($Request -isnot [Collections.IDictionary]) { return $false }
    foreach ($key in @($Request.PSBase.Keys)) { if (Test-VLiteS8CampaignSeamText $key $Name) { return $true } }
    return $false
}

function Test-VLiteS8CampaignSeamLoadFailure($ErrorRecord) {
    # F1's tightening (the coordinator's ruling): a file or an assembly that didn't load (FileNotFoundException,
    # FileLoadException or a type derived from one, thrown as itself or as a .NET call's inner error) failed before
    # anything was sent, whatever its text. Both derive from IOException, but neither is no answer: the seam refuses.
    $inner = $ErrorRecord.Exception
    while ($inner -is [Management.Automation.MethodInvocationException] -and $null -ne $inner.InnerException) { $inner = $inner.InnerException }
    return ($inner -is [IO.FileNotFoundException] -or $inner -is [IO.FileLoadException])
}

function Test-VLiteS8CampaignSeamNoAnswer($ErrorRecord) {
    # F1 (the coordinator's ruling), fail closed: only a genuine no-answer failure is no answer. That is the transport's
    # own signal (a body past its deadline), an answer that came but can't be used (malformed, undecodable or oversized),
    # or an exchange that failed with an HTTP, I/O or cancellation error, thrown as itself or as a .NET call's inner
    # error. Anything else (the go, a sender's gate, its token, a transport's refusal, a file or an assembly that didn't
    # load, any other error) is not: the seam refuses. A load failure is decided first, so no text makes it no answer.
    if (Test-VLiteS8CampaignSeamLoadFailure $ErrorRecord) { return $false }
    # The deadline's text (Test-VLiteS8ArmNoResponse's), compared ordinally here (S3): no ignorable character matches it.
    if ([string]::Equals([string]$ErrorRecord.Exception.Message, $script:VLiteS8BodyDeadlineError, [StringComparison]::Ordinal)) { return $true }
    $exception = $ErrorRecord.Exception
    if ([Array]::IndexOf([string[]]$script:VLiteS8CampaignSeamUnusable, [string]$exception.Message) -ge 0) { return $true }
    while ($exception -is [Management.Automation.MethodInvocationException] -and $null -ne $exception.InnerException) { $exception = $exception.InnerException }
    for ($type = $exception.GetType(); $null -ne $type; $type = $type.BaseType) {
        if ([Array]::IndexOf([string[]]$script:VLiteS8CampaignSeamNoAnswerTypes, $type.FullName) -ge 0) { return $true }
    }
    return $false
}

function Get-VLiteS8CampaignSeamRole($Role) {
    foreach ($known in $script:VLiteS8FaultTargets) { if (Test-VLiteS8CampaignSeamText $Role $known) { return $known } }
    throw 's8_campaign_seam_refused: role'
}

function Get-VLiteS8CampaignConsoleReads($Plan) {
    # The campaign's console reads, each {app, query, url}: the app's name, S2's query text, and its plan-form URL, whose
    # timespan is the placeholder, as Get-VLiteS8ProbeQueryUrl writes the probe's.
    if ($Plan -isnot [Collections.IDictionary] -or $Plan['runId'] -isnot [string] -or $Plan['logWorkspaceCustomerId'] -isnot [string]) {
        throw 's8_campaign_seam_refused: plan'
    }
    $reads = [Collections.Generic.List[object]]::new()
    try {
        $ids = Get-VLiteS8RunIds $Plan['runId']
        foreach ($read in $script:VLiteS8CampaignConsoleReads) {
            $id = $ids.apps[$read[0]]
            $app = $id.Substring($id.LastIndexOf([char]'/') + 1)
            $query = Get-VLiteS8CampaignConsoleQuery $app @(foreach ($name in $read[1]) { $script:VLiteS8CampaignMarkers[$name] })
            $url = Get-VLiteS8LogUrl $Plan['logWorkspaceCustomerId'] $query 'T'
            $url = $url.Substring(0, $url.LastIndexOf('&timespan=', [StringComparison]::Ordinal)) + "&timespan=$script:VLiteS8TimespanPlaceholder"
            $reads.Add([ordered]@{ app = $app; query = $query; url = $url })
        }
    } catch { throw 's8_campaign_seam_refused: plan' }
    return ,$reads.ToArray()
}

function Get-VLiteS8CampaignRefusalReads($Plan) {
    # Option A: the campaign's step-refusal reads, each {job, url}. There is one per request job of the plan whose step
    # is xfer or stage, by the plan's own resources and in its order, never by a name pattern: the job's name, and the
    # plan-form URL of S2's refusal query (Get-VLiteS8CampaignStepRefusalQuery) with the execution's name and the
    # timespan as placeholders, as Get-VLiteS8ProbeQueryUrl writes the probe's. A job named twice refuses the plan.
    if ($Plan -isnot [Collections.IDictionary] -or $Plan['resources'] -isnot [array]) { throw 's8_campaign_seam_refused: plan' }
    $reads = [Collections.Generic.List[object]]::new()
    $seen = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    foreach ($entry in @($Plan['resources'])) {
        if ($entry -isnot [Collections.IDictionary] -or $entry['requestStep'] -isnot [string] -or
            [Array]::IndexOf([string[]]$script:VLiteS8CampaignRefusalSteps, $entry['requestStep']) -lt 0) { continue }
        $job = $entry['name']
        if ($job -isnot [string] -or -not $seen.Add($job)) { throw 's8_campaign_seam_refused: plan' }
        $url = $null
        try { $url = Get-VLiteS8LogUrl $Plan['logWorkspaceCustomerId'] (Get-VLiteS8CampaignStepRefusalQuery $job "$job-0") 'T' } catch { $url = $null }
        if ($null -eq $url) { throw 's8_campaign_seam_refused: plan' }
        $url = $url.Substring(0, $url.LastIndexOf('&timespan=', [StringComparison]::Ordinal)).Replace("$job-0-", "$script:VLiteS8ExecutionPlaceholder-")
        $reads.Add([ordered]@{ job = $job; url = $url + "&timespan=$script:VLiteS8TimespanPlaceholder" })
    }
    return ,$reads.ToArray()
}

function Get-VLiteS8CampaignRequestJobs($Plan) {
    # ArmGet's executions reads (the coordinator's ruling, batch 73): the plan's request jobs, each entry of its resources
    # with a request step, by the plan's own resources and in its order, never by a name pattern, as option A's reads
    # are. Returns each job's name -> its executions list's path, Get-VLiteS8ArmJobPath's, as -Mode Plan lists it
    # (Get-VLiteS8CampaignCommands, campaign-driver). An entry whose step is not a request step's (VLiteS8RequestSteps),
    # whose name is not text, whose ID is not exactly the run's job of that name, or a job named twice, refuses the plan.
    # The resources are a list: Get-VLiteS8CampaignRefusalReads admitted them first.
    $steps = [string[]]@(foreach ($step in $script:VLiteS8RequestSteps) { $step.step })
    $jobs = [Collections.Generic.Dictionary[string, string]]::new([StringComparer]::Ordinal)
    foreach ($entry in @($Plan['resources'])) {
        if ($entry -isnot [Collections.IDictionary] -or $null -eq $entry['requestStep']) { continue }
        $job = $entry['name']
        if ([Array]::IndexOf($steps, $entry['requestStep']) -lt 0) { throw 's8_campaign_seam_refused: plan' }
        if ($job -isnot [string] -or $jobs.ContainsKey($job)) { throw 's8_campaign_seam_refused: plan' }
        if (-not (Test-VLiteS8CampaignSeamText $entry['id'] "$script:VLiteS8Root/providers/Microsoft.App/jobs/$job")) { throw 's8_campaign_seam_refused: plan' }
        $path = $null
        try { $path = Get-VLiteS8ArmJobPath $entry['id'] 'executions' } catch { $path = $null }
        if ($null -eq $path) { throw 's8_campaign_seam_refused: plan' }
        $jobs[$job] = $path
    }
    return ,$jobs
}

function Get-VLiteS8CampaignSeamWindow($Plan) {
    # The run's own window, in whole seconds: the plan's active window, limits.activeSeconds, which phase 2 admits only
    # above zero and at most VLiteS8CapacityActiveSeconds (8 h), rounded down as the rehearsal's gate takes it. A window
    # under one second refuses. A step-refusal read's not-before is at most this far before the channel's clock.
    $value = $null
    if ($Plan['limits'] -is [Collections.IDictionary]) { $value = $Plan['limits']['activeSeconds'] }
    if (($value -isnot [int] -and $value -isnot [long] -and $value -isnot [double] -and $value -isnot [decimal]) -or
        -not ([double]$value -ge 1 -and [double]$value -le [double]$script:VLiteS8CapacityActiveSeconds)) { throw 's8_campaign_seam_refused: plan' }
    return [long][Math]::Floor([double]$value)
}

function Get-VLiteS8CampaignConsoleQueryUrls($Plan) {
    # The plan-form URLs of the campaign's console reads, in order: w0's three, then each step-refusal read, by the
    # plan's order. One pure function of the plan, for -Mode Plan's listing and the command scope
    # (Assert-VLiteS8CommandScope -Campaign).
    $urls = @(foreach ($read in (Get-VLiteS8CampaignConsoleReads $Plan)) { $read.url }) + @(foreach ($read in (Get-VLiteS8CampaignRefusalReads $Plan)) { $read.url })
    return ,[string[]]$urls
}

function Save-VLiteS8CampaignSeamBytes($Seams, [byte[]]$Bytes, [string]$MediaType) {
    # One create-only evidence object (the C4 retention); a retention that refuses stops the seam.
    try { return (New-VLiteS8C4Artifact $Bytes $MediaType $Seams.Retention) } catch { throw 's8_campaign_seam_refused: retention' }
}

function Save-VLiteS8CampaignSeamRequest($Seams, [string]$Method, [string]$Path) {
    # Retained before the transport is called, as C4's scan records each page's request: an exchange whose answer is
    # lost still has it. It records the intent, {intent: {method, path}}, and never says the request was sent: a refusal
    # below the seam may stop it first (F1).
    return (Save-VLiteS8CampaignSeamBytes $Seams (Get-VLiteS8C4CanonicalBytes ([ordered]@{ intent = [ordered]@{ method = $Method; path = $Path } })) 'application/json')
}

function ConvertFrom-VLiteS8CampaignSeamDocument([byte[]]$Bytes) {
    # Strict UTF-8 bytes of one JSON object, or $null, as S2's ConvertFrom-VLiteS8CampaignRead reads them.
    $text = $null
    try { $text = [Text.UTF8Encoding]::new($false, $true).GetString($Bytes) } catch { return $null }
    if (-not $text.StartsWith('{', [StringComparison]::Ordinal)) { return $null }
    $parsed = $null
    try { $parsed = @(ConvertFrom-VLiteS8Json $text) } catch { return $null }
    if ($parsed.Count -ne 1 -or $parsed[0] -isnot [Collections.IDictionary]) { return $null }
    return $parsed[0]
}

function Test-VLiteS8CampaignSeamReply($Reply) {
    # A transport's answer: an int status and the exact bytes. Anything else is no answer.
    return ($Reply -is [Collections.IDictionary] -and $Reply['status'] -is [int] -and $Reply['bytes'] -is [byte[]])
}

function Complete-VLiteS8CampaignSeamExchange($Seams, $Call, $RequestRef, [switch]$List) {
    # One request through the transport, never repeated. No answer (F1) is the intent's evidence and no status; any
    # other failure below the seam refuses. A list that names a further page is answered with no status too, since no
    # other page is read.
    $reply = $null
    try { $reply = & $Seams.Transport $Call } catch { if (-not (Test-VLiteS8CampaignSeamNoAnswer $_)) { throw 's8_campaign_seam_refused: arm sender' } }
    if (-not (Test-VLiteS8CampaignSeamReply $reply)) {
        return [ordered]@{ evidence = @($RequestRef) }
    }
    $responseRef = Save-VLiteS8CampaignSeamBytes $Seams $reply['bytes'] 'application/json'
    if ($List) {
        $document = ConvertFrom-VLiteS8CampaignSeamDocument $reply['bytes']
        if ($null -ne $document -and $document.Contains('nextLink') -and $null -ne $document['nextLink']) {
            return [ordered]@{ evidence = @($RequestRef, $responseRef) }
        }
    }
    return [ordered]@{ status = $reply['status']; bytes = [byte[]]$reply['bytes'].Clone(); evidence = @($RequestRef, $responseRef) }
}

function Update-VLiteS8CampaignSeamRevisions($Seams, [string]$Role, $Read) {
    # The revisions a Fault or ReadReplicas may name: those this role's latest revisions list named, by the app's
    # revision grammar, in a 200 that S2 can read. Any other answer names none.
    $observed = $Seams.Observed[$Role]
    $observed.Clear()
    if (-not $Read.Contains('status') -or $Read['status'] -ne 200) { return }
    $document = ConvertFrom-VLiteS8CampaignSeamDocument $Read['bytes']
    if ($null -eq $document -or -not $document.Contains('value')) { return }
    $pattern = '\A' + [regex]::Escape($Seams.Names[$Role]) + '--[a-z0-9]+(?:-[a-z0-9]+)*\z'
    foreach ($revision in @($document['value'] | Where-Object { $null -ne $_ })) {
        if ($revision -is [Collections.IDictionary] -and $revision['name'] -is [string] -and $revision['name'].Length -le 128 -and
            $revision['name'] -cmatch $pattern) { $null = $observed.Add($revision['name']) }
    }
}

function Invoke-VLiteS8CampaignArmGet($Seams, $Request) {
    # ArmGet's kinds: by role, a GET of this run's w0 or gw, its revisions list or the app itself (an exact GET, which the
    # transport admits only as an explicit, pinned GET); by job, a request job's executions list. Any other kind refuses.
    if (Test-VLiteS8CampaignSeamField $Request 'job') {
        Assert-VLiteS8CampaignSeamRequest $Request @('kind', 'job')
        if (Test-VLiteS8CampaignSeamText $Request['kind'] 'executions') { return (Invoke-VLiteS8CampaignListExecutions $Seams $Request['job']) }
    } else {
        Assert-VLiteS8CampaignSeamRequest $Request @('kind', 'role')
        $role = Get-VLiteS8CampaignSeamRole $Request['role']
        $id = $Seams.Apps[$role]
        if (Test-VLiteS8CampaignSeamText $Request['kind'] 'revisions') {
            $path = "$id/revisions?api-version=$($Seams.Api)"
            $requestRef = Save-VLiteS8CampaignSeamRequest $Seams 'GET' $path
            $read = Complete-VLiteS8CampaignSeamExchange $Seams ([ordered]@{ action = 'ReadRaw'; path = $path }) $requestRef -List
            Update-VLiteS8CampaignSeamRevisions $Seams $role $read
            return $read
        }
        if (Test-VLiteS8CampaignSeamText $Request['kind'] 'app') {
            $path = "$($id)?api-version=$($Seams.Api)"
            $appRef = Save-VLiteS8CampaignSeamRequest $Seams 'GET' $path
            return (Complete-VLiteS8CampaignSeamExchange $Seams ([ordered]@{ action = 'ReadRaw'; method = 'GET'; path = $path
                subscriptionId = $script:VLiteS8Subscription; resourceGroup = $script:VLiteS8Group }) $appRef)
        }
    }
    throw 's8_campaign_seam_refused: kind'
}

function Invoke-VLiteS8CampaignListExecutions($Seams, $Job) {
    # ArmGet's executions kind (the coordinator's ruling, batch 73): one GET of a request job's executions list, so that
    # row 14 (campaign-driver) keeps the bytes whose names it judges. The job is one of the plan's request jobs, by its
    # name (Get-VLiteS8CampaignRequestJobs). Retained and classified as the revisions list is: its intent before the
    # transport is called, then its response's exact bytes, and no answer (F1) is no status. Any status, a 404 too, is
    # an answer, and a list that names a further page comes back as it came: no other page is read, and S2 reads it as
    # unreadable.
    $path = $null
    if ($Job -is [string]) { $null = $Seams.Jobs.TryGetValue($Job, [ref]$path) }
    if ($null -eq $path) { throw 's8_campaign_seam_refused: job' }
    $executionsRef = Save-VLiteS8CampaignSeamRequest $Seams 'GET' $path
    return (Complete-VLiteS8CampaignSeamExchange $Seams ([ordered]@{ action = 'ReadRaw'; path = $path }) $executionsRef)
}

function Invoke-VLiteS8CampaignReadReplicas($Seams, $Request) {
    # A GET of one revision's replicas: a revision that role's latest revisions list named.
    Assert-VLiteS8CampaignSeamRequest $Request @('role', 'revision')
    $role = Get-VLiteS8CampaignSeamRole $Request['role']
    if ($Request['revision'] -isnot [string] -or -not $Seams.Observed[$role].Contains($Request['revision'])) { throw 's8_campaign_seam_refused: revision' }
    $id = $Seams.Apps[$role]
    $requestRef = Save-VLiteS8CampaignSeamRequest $Seams 'GET' "$id/revisions/$($Request['revision'])/replicas?api-version=$($Seams.Api)"
    return (Complete-VLiteS8CampaignSeamExchange $Seams ([ordered]@{ action = 'ReadReplicas'; id = $id; revision = $Request['revision'] }) $requestRef -List)
}

function Invoke-VLiteS8CampaignFaultSeam($Seams, $Request) {
    # One revision action (decision 21): a path of Get-VLiteS8FaultActions with its placeholder filled in by a revision
    # the app's latest revisions list named. One POST, never repeated; no answer returns no StatusCode.
    Assert-VLiteS8CampaignSeamRequest $Request @('method', 'path')
    $path = $Request['path']
    if (-not (Test-VLiteS8CampaignSeamText $Request['method'] 'POST') -or $path -isnot [string]) { throw 's8_campaign_seam_refused: fault' }
    $role = $null
    foreach ($candidate in $script:VLiteS8FaultTargets) {
        if ($path.StartsWith("$($Seams.Apps[$candidate])/revisions/", [StringComparison]::Ordinal)) { $role = $candidate }
    }
    if ($null -eq $role) { throw 's8_campaign_seam_refused: fault' }
    $prefix = "$($Seams.Apps[$role])/revisions/"
    $rest = $path.Substring($prefix.Length)
    $slash = $rest.IndexOf([char]'/')
    if ($slash -lt 1) { throw 's8_campaign_seam_refused: fault' }
    $revision = $rest.Substring(0, $slash)
    if (-not $Seams.Observed[$role].Contains($revision)) { throw 's8_campaign_seam_refused: revision' }
    $tail = $rest.Substring($slash)
    $planned = $prefix + $script:VLiteS8RevisionPlaceholder + $tail
    if (-not $Seams.FaultPaths.Contains($planned)) { throw 's8_campaign_seam_refused: fault' }
    try { Assert-VLiteS8FaultActionScope $Seams.Plan @([ordered]@{ method = 'POST'; path = $planned }) } catch { throw 's8_campaign_seam_refused: fault' }
    $verb = $tail.Substring(1, $tail.IndexOf([char]'?') - 1)
    $requestRef = Save-VLiteS8CampaignSeamRequest $Seams 'POST' $path
    $reply = $null
    try { $reply = & $Seams.Transport ([ordered]@{ action = 'RevisionAction'; id = $Seams.Apps[$role]; revision = $revision; verb = $verb }) } catch { if (-not (Test-VLiteS8CampaignSeamNoAnswer $_)) { throw 's8_campaign_seam_refused: arm sender' } }
    if (-not (Test-VLiteS8CampaignSeamReply $reply)) { return [ordered]@{ evidence = @($requestRef) } }
    # The POST was sent and answered, so a retention that then refuses must not read as a refusal before sending (S1):
    # the stop says the POST was sent and names its status, so the restart is known to have been accepted or not.
    $responseRef = $null
    try { $responseRef = Save-VLiteS8CampaignSeamBytes $Seams ([byte[]]$reply['bytes']) 'application/json' }
    catch { throw "s8_campaign_seam_stopped: the POST was sent and answered $([int]$reply['status']), but its response was not retained" }
    return [ordered]@{ StatusCode = $reply['status']; evidence = @($requestRef, $responseRef) }
}

function ConvertFrom-VLiteS8CampaignSeamRows([byte[]]$Body, $Spec) {
    # A console query's one table (Get-VLiteS8LogTable): exactly its projected columns, each (name, type) of Spec, in
    # order, and each row an array of their cells. Each row becomes a dictionary of column to cell, as the workspace
    # sent it; S2's readers check the cells.
    $table = $null
    try { $table = Get-VLiteS8LogTable $Body } catch { throw 's8_campaign_seam_refused: console response' }
    $columns = @($table['columns'])
    if ($columns.Count -ne $Spec.Count) { throw 's8_campaign_seam_refused: console response' }
    for ($i = 0; [int]$i -lt [int]$Spec.Count; $i++) {
        if (-not (Test-VLiteS8CampaignSeamText $columns[$i]['name'] $Spec[$i][0]) -or -not (Test-VLiteS8CampaignSeamText $columns[$i]['type'] $Spec[$i][1])) {
            throw 's8_campaign_seam_refused: console response'
        }
    }
    $rows = [Collections.Generic.List[object]]::new()
    foreach ($cells in @($table['rows'])) {
        if ($cells -isnot [array] -or $cells.Count -ne $Spec.Count) { throw 's8_campaign_seam_refused: console response' }
        $row = [Collections.Specialized.OrderedDictionary]::new([StringComparer]::Ordinal)
        for ($i = 0; [int]$i -lt [int]$Spec.Count; $i++) { $row[$Spec[$i][0]] = $cells[$i] }
        $rows.Add($row)
    }
    return ,$rows.ToArray()
}

function ConvertTo-VLiteS8CampaignSeamNotBefore($Value) {
    # A console read's not-before: a UTC instant, a DateTimeOffset at offset zero (as S2 passes it) or a UTC DateTime.
    if ($Value -is [DateTimeOffset] -and [long]$Value.Offset.Ticks -eq 0) { $Value = $Value.UtcDateTime }
    if ($Value -isnot [DateTime] -or [int]$Value.Kind -ne [int][DateTimeKind]::Utc) { throw 's8_campaign_seam_refused: console not-before' }
    return $Value
}

function Invoke-VLiteS8CampaignConsoleGet($Seams, [string]$Query, [string]$Prefix, [DateTime]$NotBefore, $Spec) {
    # One console read, after its request was admitted: the query retained first, then GETs of Prefix (the read's
    # plan-form URL with all but its timespan filled in) and each GET's timespan, from NotBefore to the channel's clock
    # (Get-VLiteS8LogTimespan). No answer (F1), a 408, a 429 or a 5xx is tried again, the log channel's preflight bound:
    # three GETs, 15 seconds apart. Anything else refuses at once, and three GETs without an answer refuse rather than
    # invent rows. One call is one read: a deciding answer is never sent again, and the seam never polls for rows.
    $queryRef = Save-VLiteS8CampaignSeamBytes $Seams ([Text.Encoding]::UTF8.GetBytes($Query)) 'text/plain'
    for ($attempt = 1; [int]$attempt -le [int]$script:VLiteS8LogAccessAttempts; $attempt++) {
        if ([int]$attempt -gt 1) { $null = & $Seams.Channel.Sleep $script:VLiteS8LogAccessIntervalSeconds }
        $timespan = $null
        try { $timespan = Get-VLiteS8LogTimespan $NotBefore (& $Seams.Channel.Clock) } catch { throw 's8_campaign_seam_refused: console clock' }
        $response = $null
        # The sender's own refusals (its URL gate, its token, an oversized body, the go) and any other failure that
        # isn't a lost answer refuse; a lost answer, such as a timeout or a body past its deadline, is tried again.
        try { $response = & $Seams.Channel.Send ($Prefix + (ConvertTo-VLiteS8PercentEncoded $timespan)) }
        catch { if (-not (Test-VLiteS8CampaignSeamNoAnswer $_)) { throw 's8_campaign_seam_refused: console sender' } }
        if ($null -eq $response) { continue }
        if ($response -isnot [Collections.IDictionary] -or $response['StatusCode'] -isnot [int] -or $response['Body'] -isnot [byte[]]) {
            throw 's8_campaign_seam_refused: console response'
        }
        $status = $response['StatusCode']
        if ($status -eq 408 -or $status -eq 429 -or ($status -ge 500 -and $status -le 599)) { continue }
        if ($status -ne 200) { throw 's8_campaign_seam_refused: console status' }
        $rows = ConvertFrom-VLiteS8CampaignSeamRows $response['Body'] $Spec
        $responseRef = Save-VLiteS8CampaignSeamBytes $Seams $response['Body'] 'application/json'
        return [ordered]@{ rows = $rows; evidence = @($queryRef, $responseRef) }
    }
    throw 's8_campaign_seam_refused: console unanswered'
}

function Invoke-VLiteS8CampaignReadStepRefusal($Seams, $Request) {
    # Option A: a Failed xfer's or stage's refusal line (AD-C9), as S2's driver polls it. The job is one of the plan's
    # step-refusal reads; the execution is that job's (Assert-VLiteS8LogExecution); the query is exactly S2's for them;
    # the not-before is within the run's own window of the channel's clock, never past it. The URL is the job's
    # plan-form URL with the execution filled in, and must be byte for byte Get-VLiteS8LogUrl's for that query.
    Assert-VLiteS8CampaignSeamRequest $Request @('job', 'execution', 'query', 'notBeforeUtc')
    $read = $null
    if ($Request['job'] -is [string]) { $null = $Seams.Refusals.TryGetValue($Request['job'], [ref]$read) }
    if ($null -eq $read) { throw 's8_campaign_seam_refused: console job' }
    $execution = $Request['execution']
    try { Assert-VLiteS8LogExecution $read.job $execution } catch { throw 's8_campaign_seam_refused: console execution' }
    $query = Get-VLiteS8CampaignStepRefusalQuery $read.job $execution
    if (-not (Test-VLiteS8CampaignSeamText $Request['query'] $query)) { throw 's8_campaign_seam_refused: console query' }
    $notBefore = ConvertTo-VLiteS8CampaignSeamNotBefore $Request['notBeforeUtc']
    $now = & $Seams.Channel.Clock
    if ($now -isnot [DateTime] -or [int]$now.Kind -ne [int][DateTimeKind]::Utc) { throw 's8_campaign_seam_refused: console clock' }
    if ([long]$notBefore.Ticks -gt [long]$now.Ticks) { throw 's8_campaign_seam_refused: console not-before' }
    if ([long]$notBefore.Ticks -lt [long]$now.Ticks - [long]$Seams.WindowSeconds * [TimeSpan]::TicksPerSecond) { throw 's8_campaign_seam_refused: console not-before' }
    $template = $read.url.Substring(0, $read.url.Length - $script:VLiteS8TimespanPlaceholder.Length)
    $prefix = $template.Replace($script:VLiteS8ExecutionPlaceholder, $execution)
    if (-not [string]::Equals($prefix + 'T', (Get-VLiteS8LogUrl $Seams.Plan['logWorkspaceCustomerId'] $query 'T'), [StringComparison]::Ordinal)) {
        throw 's8_campaign_seam_refused: console query'
    }
    return (Invoke-VLiteS8CampaignConsoleGet $Seams $query $prefix $notBefore $Seams.RefusalColumns)
}

function Invoke-VLiteS8CampaignReadConsole($Seams, $Request) {
    # One of the campaign's console reads: a step-refusal read when the request names a job, else one of w0's fixed
    # reads (VLiteS8CampaignConsoleReads), sent as its plan-form URL with only the timespan filled in.
    if (Test-VLiteS8CampaignSeamField $Request 'job') { return (Invoke-VLiteS8CampaignReadStepRefusal $Seams $Request) }
    Assert-VLiteS8CampaignSeamRequest $Request @('app', 'query', 'notBeforeUtc')
    $app = $Request['app']
    if ($app -isnot [string] -or -not $Seams.ConsoleApps.Contains($app)) { throw 's8_campaign_seam_refused: console app' }
    $read = $null
    if ($Request['query'] -is [string]) { $null = $Seams.Console.TryGetValue($Request['query'], [ref]$read) }
    if ($null -eq $read -or -not [string]::Equals($read.app, $app, [StringComparison]::Ordinal)) { throw 's8_campaign_seam_refused: console query' }
    $notBefore = ConvertTo-VLiteS8CampaignSeamNotBefore $Request['notBeforeUtc']
    $prefix = $read.url.Substring(0, $read.url.Length - $script:VLiteS8TimespanPlaceholder.Length)
    return (Invoke-VLiteS8CampaignConsoleGet $Seams $read.query $prefix $notBefore $Seams.ConsoleColumns)
}

function Get-VLiteS8CampaignSeamClock($Seams) {
    $now = & $Seams.Channel.Clock
    if ($now -isnot [DateTime] -or [int]$now.Kind -ne [int][DateTimeKind]::Utc) { throw 's8_campaign_seam_refused: clock' }
    return [DateTimeOffset]::new($now)
}

function Invoke-VLiteS8CampaignSeamSleep($Seams, $Seconds) {
    if (($Seconds -isnot [int] -and $Seconds -isnot [long]) -or $Seconds -lt 1 -or [long]$Seconds -gt [long]$script:VLiteS8CampaignSeamMaxSleep) {
        throw 's8_campaign_seam_refused: sleep'
    }
    $null = & $Seams.Channel.Sleep ([int]$Seconds)
}

function New-VLiteS8CampaignSeams {
    # The six seams over Run's transport and log channel, for this plan, retaining through this C4 retention. Every
    # input is checked here, before any seam exists; building them sends and retains nothing.
    param([scriptblock]$Transport, $LogChannel, $Plan, $Retention)
    if ($null -eq $Transport) { throw 's8_campaign_seam_refused: transport' }
    try { Assert-VLiteS8LogChannel $LogChannel } catch { throw 's8_campaign_seam_refused: channel' }
    if ($Retention -isnot [Collections.IDictionary] -or $Retention['Publish'] -isnot [scriptblock]) { throw 's8_campaign_seam_refused: retention' }
    $reads = Get-VLiteS8CampaignConsoleReads $Plan
    $refusals = [Collections.Generic.Dictionary[string, object]]::new([StringComparer]::Ordinal)
    foreach ($read in (Get-VLiteS8CampaignRefusalReads $Plan)) { $refusals[$read.job] = $read }
    $jobs = Get-VLiteS8CampaignRequestJobs $Plan
    $window = Get-VLiteS8CampaignSeamWindow $Plan
    if (-not [string]::Equals($LogChannel.WorkspaceCustomerId, $Plan['logWorkspaceCustomerId'], [StringComparison]::Ordinal)) {
        throw 's8_campaign_seam_refused: channel'
    }
    # Each console read's columns, (name, type) in order: w0's reads S2's projection, TimeGenerated a datetime and the
    # rest strings; a step-refusal read the log channel's execution projection and its ingestion time.
    $consoleColumns = @(foreach ($name in $script:VLiteS8CampaignConsoleColumns) {
        $type = 'string'
        if ([string]::Equals($name, 'TimeGenerated', [StringComparison]::Ordinal)) { $type = 'datetime' }
        , @($name, $type)
    })
    $refusalColumns = @($script:VLiteS8LogSchema.Columns) + @(, $script:VLiteS8LogSchema.IngestionColumn)
    $ids = Get-VLiteS8RunIds $Plan['runId']
    $apps = [Collections.Generic.Dictionary[string, string]]::new([StringComparer]::Ordinal)
    $names = [Collections.Generic.Dictionary[string, string]]::new([StringComparer]::Ordinal)
    $observed = [Collections.Generic.Dictionary[string, object]]::new([StringComparer]::Ordinal)
    $faultPaths = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    foreach ($role in $script:VLiteS8FaultTargets) {
        $apps[$role] = $ids.apps[$role]
        $names[$role] = $ids.apps[$role].Substring($ids.apps[$role].LastIndexOf([char]'/') + 1)
        $observed[$role] = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
        foreach ($fault in @($script:VLiteS8PlatformFaults.Keys)) {
            foreach ($action in @(Get-VLiteS8FaultActions $Plan ([ordered]@{ fault = $fault; target = $role }))) { $null = $faultPaths.Add($action.path) }
        }
    }
    $console = [Collections.Generic.Dictionary[string, object]]::new([StringComparer]::Ordinal)
    $consoleApps = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    foreach ($read in $reads) { $console[$read.query] = $read; $null = $consoleApps.Add($read.app) }
    # Run's transport, and no other: exactly this run's w0 and gw take a revision action (-RunFaultIds).
    $targets = $null
    try { $targets = [string[]]@(& $Transport ([ordered]@{ action = 'RunFaultTargets' })) } catch { throw 's8_campaign_seam_refused: transport' }
    $expected = [string[]]@($apps.Values)
    [Array]::Sort($expected, [StringComparer]::Ordinal)
    if ($targets.Count -ne $expected.Count) { throw 's8_campaign_seam_refused: transport' }
    for ($i = 0; [int]$i -lt [int]$expected.Count; $i++) {
        if (-not (Test-VLiteS8CampaignSeamText $targets[$i] $expected[$i])) { throw 's8_campaign_seam_refused: transport' }
    }
    $seams = @{ Transport = $Transport; Channel = $LogChannel; Plan = $Plan; Retention = $Retention; Api = $script:VLiteS8ArmApi['Microsoft.App/containerApps']
        Apps = $apps; Names = $names; Observed = $observed; FaultPaths = $faultPaths; Console = $console; ConsoleApps = $consoleApps
        Refusals = $refusals; Jobs = $jobs; WindowSeconds = $window; ConsoleColumns = $consoleColumns; RefusalColumns = $refusalColumns }
    return [ordered]@{
        ArmGet = { param($Request) Invoke-VLiteS8CampaignArmGet $seams $Request }.GetNewClosure()
        ReadReplicas = { param($Request) Invoke-VLiteS8CampaignReadReplicas $seams $Request }.GetNewClosure()
        Fault = { param($Request) Invoke-VLiteS8CampaignFaultSeam $seams $Request }.GetNewClosure()
        ReadConsole = { param($Request) Invoke-VLiteS8CampaignReadConsole $seams $Request }.GetNewClosure()
        Clock = { Get-VLiteS8CampaignSeamClock $seams }.GetNewClosure()
        Sleep = { param($Seconds) Invoke-VLiteS8CampaignSeamSleep $seams $Seconds }.GetNewClosure()
    }
}
