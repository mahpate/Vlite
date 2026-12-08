#Requires -Version 5.1
# DD-009 S8 campaign seams (s8-campaign-seams.ps1, dd009-s8-campaign-seams.md), offline. First the transport's batch-73
# actions (-RunFaultIds, RevisionAction, ReadReplicas, RunFaultTargets and Invoke-VLiteS8Arm's revision POST), then the
# six seams over a real Run transport on a fake ARM, a fake log channel and a fake retention, and S2's S8-01 repetition
# end to end through them; then the review of 429b05ff (F1 fail closed, F2, F3), option A's step-refusal reads and
# ArmGet's executions reads.
# -Mutants runs every mutant in memory, against both sources: no mutant touches the checkout or needs a second process.
# -MutantIds runs only the named ones. -Sections runs only the named section functions, each to its end, and names every
# one that fails (a red run); with -Mutants, each mutant runs only those sections.
param([switch]$Mutants, [string[]]$MutantIds = @(), [string[]]$Sections = @())
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 's8-az-guard.test-helper.ps1')
$azGuard = Enter-VLiteS8AzGuard
if ($PSVersionTable.PSEdition -ceq 'Desktop') { Add-Type -AssemblyName System.Net.Http }
. (Join-Path $PSScriptRoot 'qualify-disposable-writer.ps1')
. (Join-Path $PSScriptRoot 's8-campaign.ps1')
. (Join-Path $PSScriptRoot 's8-campaign-seams.ps1')
$script:Checks = 0
# F1's tightening (the coordinator's ruling): a type derived from each load failure, which refuses as its base does.
if ($null -eq ('VLiteS8SeamsFixtureFileNotFound' -as [type])) {
    # No public members beyond the constructors, which Windows PowerShell 5.1 warns of: the warning is expected.
    Add-Type -WarningAction SilentlyContinue -TypeDefinition @'
public class VLiteS8SeamsFixtureFileNotFound : System.IO.FileNotFoundException { public VLiteS8SeamsFixtureFileNotFound(string message) : base(message) { } }
public class VLiteS8SeamsFixtureFileLoad : System.IO.FileLoadException { public VLiteS8SeamsFixtureFileLoad(string message) : base(message) { } }
'@
}
function Assert($Value, [string]$Message) {
    $script:Checks++
    if (-not $Value) { throw $Message }
}
function Same($Actual, $Expected, [string]$Message) {
    Assert ([string]::Equals([string]$Actual, [string]$Expected, [StringComparison]::Ordinal)) "$Message (got '$Actual', wanted '$Expected')"
}
function Get-Failure([scriptblock]$Action) {
    try { $null = & $Action } catch { return [string]$_.Exception.Message }
    return ''
}
function Get-Keys($Value) { $keys = [string[]]@($Value.PSBase.Keys); [Array]::Sort($keys, [StringComparer]::Ordinal); return ($keys -join ',') }
function Get-Text([byte[]]$Bytes) { return [Text.UTF8Encoding]::new($false, $true).GetString($Bytes) }
function Get-Utf8([string]$Text) { return ,([Text.Encoding]::UTF8.GetBytes($Text)) }
function ConvertTo-JsonText([string]$Text) { return '"' + $Text.Replace('\', '\\').Replace('"', '\"') + '"' }

# The fixtures: one run's apps, revisions and replicas, its plan and identity, and the lines w0 prints.
$runId = '123456abcdef'
$ids = Get-VLiteS8RunIds $runId
$api = $script:VLiteS8ArmApi['Microsoft.App/containerApps']
$w0 = $ids.apps['w0']
$gw = $ids.apps['gw']
$w0Name = "vha-s8-$runId-w0"
$gwName = "vha-s8-$runId-gw"
$w0Rev = "$w0Name--r1a2b3c"
$gwRev = "$gwName--g4d5e6f"
$w0Rep1 = "$w0Rev-5d8f7c9b4-xk2lq"
$w0Rep2 = "$w0Rev-5d8f7c9b4-pm7rt"
$gwRep1 = "$gwRev-7c6b5a4d3-ab1cd"
$owned = [string[]]@(foreach ($entry in (Get-VLiteS8PlanResources $runId)) { $entry.id })
$foreignIds = Get-VLiteS8RunIds 'ffffffffffff'
$foreignOwned = [string[]]@(foreach ($entry in (Get-VLiteS8PlanResources 'ffffffffffff')) { $entry.id })
$reader = "$($script:VLiteS8Root)/providers/Microsoft.App/containerApps/vha-s8-$runId-rd"
$originalApp = @($script:VLiteS8Originals | Where-Object { $_.type -ceq 'Microsoft.App/containerApps' })[0].id
$image = "$($ids.loginServer)/vlite-s8@sha256:$('ab' * 32)"
$workspace = '3c9f2a7e-5b1d-4e8a-9f06-2d7b4c1e8a53'
$plan = [ordered]@{ runId = $runId; logWorkspaceCustomerId = $workspace; image = [ordered]@{ reference = $image }; resources = (Get-VLiteS8PlanResources $runId)
    limits = [ordered]@{ activeSeconds = 28800 } }
$identity = [ordered]@{ installationId = 'a1b2c3d4e5f60718'; scopeId = 'scope-1'; lineage = '0123456789abcdef' }
$markers = $script:VLiteS8CampaignMarkers
$lineClaimed = '{"code":"writer_authority_claimed","error":"writer_authority_claimed: explicit failover is required before another writer starts","status":409}'
$lineMissing = '{"code":"writer_authority_missing","error":"writer_authority_missing: the writer authority does not exist","status":503}'
$consoleColumns = @(@('TimeGenerated', 'datetime'), @('ContainerAppName', 'string'), @('RevisionName', 'string'), @('ContainerGroupName', 'string'),
    @('Log', 'string'), @('_ResourceId', 'string'))
$postRefusal = 'unsupported ARM method: a POST only starts a job or takes a Run fault app''s revision action'
$notBefore = [DateTimeOffset]::new(2026, 12, 5, 10, 0, 0, [TimeSpan]::Zero)
# Option A: the plan's six xfer and stage request jobs, in plan order, an execution of the first, S2's refusal query for
# it, the log channel's execution projection and a refusal line (tenant-deployment's compact stderr line).
$refusalJobs = @(foreach ($step in @('xfer', 'stage')) { foreach ($n in 0..2) { "vha-s8-$runId-drv-$step-$n" } })
$xfer0 = $refusalJobs[0]
$execution = "$xfer0-k3m9q"
$refusalQuery = Get-VLiteS8CampaignStepRefusalQuery $xfer0 $execution
$refusalColumns = @(@('TimeGenerated', 'datetime'), @('JobName', 'string'), @('ContainerGroupName', 'string'), @('Log', 'string'), @('_ResourceId', 'string'),
    @('IngestedTime', 'datetime'))
$lineRefused = '{"error":"transfer_request_stale: the request names another generation"}'
# ArmGet's executions kind (the coordinator's ruling, batch 73): the plan's 14 request jobs, in plan order, and a work
# job's executions list, by the path S2's -Mode Plan lists for row 14.
$requestJobs = @(foreach ($entry in $plan.resources) { if ($null -ne $entry['requestStep']) { $entry['name'] } })
$work0 = "vha-s8-$runId-drv-work-0"
$jobsApi = $script:VLiteS8ArmApi['Microsoft.App/jobs']
$work0Executions = "$($script:VLiteS8Root)/providers/Microsoft.App/jobs/$work0/executions?api-version=$jobsApi"

# A fake ARM behind the real transport: each request is recorded, then answered by its "<method> <path>" (an answer, or
# a scriptblock that returns one), else 404. Refuse (a message, or a scriptblock that throws) fails every request before
# it is recorded, as a layer that refuses before sending does; Throw fails it after, as a lost answer does. Calls counts
# every send, refused or not. M9 (batch 74): the transport sends a transient or unanswered GET again after a wait, so
# the world's transports wait in Sleeps, never for real, and the last one built is Transport, whose record
# (TransportRecord) shows each re-send.
function New-World {
    $world = @{ Requests = [Collections.Generic.List[object]]::new(); Throw = ''; Refuse = ''; Calls = 0; Sleeps = [Collections.Generic.List[object]]::new()
        Transport = $null; Answers = [Collections.Generic.Dictionary[string, object]]::new([StringComparer]::Ordinal) }
    $world.Send = {
        param([string]$Method, [string]$Path, [string]$Body, $Headers)
        $world.Calls++
        if ($world.Refuse -is [scriptblock]) { $null = & $world.Refuse } elseif ([string]$world.Refuse -ne '') { throw $world.Refuse }
        $world.Requests.Add([ordered]@{ method = $Method; path = $Path; body = $Body; headers = $Headers })
        if ($world.Throw -is [scriptblock]) { $null = & $world.Throw } elseif ([string]$world.Throw -ne '') { throw $world.Throw }
        $answer = $null
        if ($world.Answers.TryGetValue("$Method $Path", [ref]$answer)) {
            if ($answer -is [scriptblock]) { return (& $answer) }
            return $answer
        }
        return @{ StatusCode = 404; Body = '{"error":{"code":"ResourceNotFound","message":"fixture"}}'; Headers = @{} }
    }.GetNewClosure()
    return $world
}
function New-Answer([int]$Status, [string]$Body) { return @{ StatusCode = $Status; Body = $Body; Headers = @{} } }
function Get-Sent($World, [int]$Skip = 0) { return (@($World.Requests | Select-Object -Skip $Skip | ForEach-Object { "$($_.method) $($_.path)" }) -join '|') }
function New-RunTransport($World, [string[]]$Faults = @($w0, $gw)) {
    $sleeps = $World.Sleeps
    $World.Transport = New-VLiteS8ArmTransport -Send $World.Send -OwnedIds $owned -RunTokens @($runId) -RunFaultIds $Faults -Sleep ({ param($Seconds) $sleeps.Add($Seconds) }.GetNewClosure())
    return $World.Transport
}
function New-PlainTransport($World) {
    $sleeps = $World.Sleeps
    $World.Transport = New-VLiteS8ArmTransport -Send $World.Send -OwnedIds $owned -RunTokens @($runId) -Sleep ({ param($Seconds) $sleeps.Add($Seconds) }.GetNewClosure())
    return $World.Transport
}
# The transport's record of its re-sends, one "kind method path status=... attempt=... wait=..." per entry, after the
# first Skip (HA's transport keeps none, so a red run fails on the assertion that reads it).
function Get-Resent($World, [int]$Skip = 0) {
    try { return (@(& $World.Transport @{ action = 'TransportRecord' } | Select-Object -Skip $Skip | ForEach-Object { "$($_.kind) $($_.method) $($_.path) status=$($_.status) attempt=$($_.attempt) wait=$($_.wait)" }) -join '|') }
    catch { return "no record: $($_.Exception.Message)" }
}
function Get-RecordCount($World) { try { return @(& $World.Transport @{ action = 'TransportRecord' }).Count } catch { return 0 } }
function Get-ResentWant([string]$Kind, [string]$Path, [string]$Status, [int]$Count = 6, [int]$Wait = 10) {
    return (@(for ($i = 1; $i -le $Count; $i++) { "$Kind GET $Path status=$Status attempt=$i wait=$Wait" }) -join '|')
}
# A fake log channel: its Send records each URL and answers the next queued answer, else Default; a string answer
# throws it, and a scriptblock answer is run (it throws, or returns the answer). Its clock is Now, and its sleep moves
# Now on.
function New-Channel {
    $state = @{ Now = [DateTime]::new(2026, 12, 5, 10, 0, 30, [DateTimeKind]::Utc); Urls = [Collections.Generic.List[string]]::new()
        Sleeps = [Collections.Generic.List[object]]::new(); Queue = [Collections.Generic.Queue[object]]::new(); Default = $null }
    $send = {
        param([string]$Url)
        $state.Urls.Add($Url)
        $answer = $state.Default
        if ($state.Queue.Count -gt 0) { $answer = $state.Queue.Dequeue() }
        if ($answer -is [scriptblock]) { return (& $answer) }
        if ($answer -is [string]) { throw $answer }
        return $answer
    }.GetNewClosure()
    $clock = { $state.Now }.GetNewClosure()
    $sleep = { param($Seconds) $state.Sleeps.Add($Seconds); $state.Now = $state.Now.AddSeconds($Seconds) }.GetNewClosure()
    $state.Channel = New-VLiteS8LogChannel $workspace $send $clock $sleep
    return $state
}
function New-ConsoleAnswer([object[]]$Rows, [object[]]$Columns = $consoleColumns, [int]$Status = 200, [string]$Extra = '') {
    $names = @(foreach ($column in $Columns) { '{"name":' + (ConvertTo-JsonText $column[0]) + ',"type":' + (ConvertTo-JsonText $column[1]) + '}' }) -join ','
    $cells = @(foreach ($row in $Rows) { '[' + (@(foreach ($cell in $row) { ConvertTo-JsonText $cell }) -join ',') + ']' }) -join ','
    return @{ StatusCode = $Status; Body = (Get-Utf8 ('{"tables":[{"name":"PrimaryResult","columns":[' + $names + '],"rows":[' + $cells + ']}]' + $Extra + '}')) }
}
function New-ConsoleRow([string]$Time, [string]$Log, [string]$Replica = $w0Rep2, [string]$Revision = $w0Rev, [string]$App = $w0Name) {
    return ,@($Time, $App, $Revision, $Replica, $Log, $script:VLiteS8EnvironmentId)
}
function New-RefusalRow([string]$Time, [string]$Log, [string]$Job = $xfer0, [string]$Replica = "$execution-x7z2p") {
    return ,@($Time, $Job, $Replica, $Log, $script:VLiteS8EnvironmentId, $Time)
}
function New-RevisionsBody([object[]]$Revisions, [string]$Extra = '') {
    $items = @(foreach ($revision in $Revisions) {
        '{"name":' + (ConvertTo-JsonText $revision[0]) + ',"properties":{"active":' + $revision[1] + ',"template":{"containers":[{"image":' +
            (ConvertTo-JsonText $revision[2]) + '}]}}}'
    }) -join ','
    return '{"value":[' + $items + ']' + $Extra + '}'
}
function New-ReplicasBody([object[]]$Replicas, [string]$Extra = '') {
    $items = @(foreach ($replica in $Replicas) {
        '{"name":' + (ConvertTo-JsonText $replica[0]) + ',"properties":{"createdTime":"2026-12-05T10:00:00Z","runningState":"Running","containers":[' +
            '{"name":"vlite","containerId":' + (ConvertTo-JsonText $replica[1]) + ',"ready":' + $replica[2] + ',"restartCount":0,"runningState":"Running"}]}}'
    }) -join ','
    return '{"value":[' + $items + ']' + $Extra + '}'
}
# A fake C4 retention: each object it publishes, in order; PublishThrows makes it refuse.
function New-Retention {
    $script:Published = [Collections.Generic.List[object]]::new()
    $script:PublishThrows = $false
    return (New-VLiteS8C4Retention {
        param([string]$Name, [byte[]]$Bytes, [string]$MediaType)
        if ($script:PublishThrows) { throw 'the evidence store refused' }
        $script:Published.Add([ordered]@{ name = $Name; bytes = $Bytes; media = $MediaType })
        return '0x8DD1'
    })
}
function New-Seams($Transport, $Channel, $Retention) {
    return (New-VLiteS8CampaignSeams -Transport $Transport -LogChannel $Channel.Channel -Plan $plan -Retention $Retention)
}
function Get-Ref([byte[]]$Bytes, [string]$Media) { return "$Media $(Get-VLiteS8Sha256 $Bytes) $($Bytes.Length)" }
# F1: an ARM exchange's write-ahead record is its intent, {intent: {method, path}}, never a claim that it was sent.
function Get-IntentBytes([string]$Method, [string]$Path) { return ,(Get-VLiteS8C4CanonicalBytes ([ordered]@{ intent = [ordered]@{ method = $Method; path = $Path } })) }
function Get-RequestRef([string]$Method, [string]$Path) { return (Get-Ref (Get-IntentBytes $Method $Path) 'application/json') }
function Get-Evidence($Result) { return (@($Result.evidence | ForEach-Object { "$($_.media_type) $($_.raw_sha256) $($_.byte_length)" }) -join '|') }
function Get-Published([int]$Skip = 0) { return (@($script:Published | Select-Object -Skip $Skip | ForEach-Object { "$($_.name) $($_.media)" }) -join '|') }
function Get-ObjectName([byte[]]$Bytes) { return "objects/$(Get-VLiteS8Sha256 $Bytes)" }
function Test-CampaignTransport {
    # 1. -RunFaultIds: the run's own w0 and gw, owned, named for one of its run tokens, once each.
    $world = New-World
    $refusal = 'run fault IDs must be the run''s own w0 and gw apps'
    foreach ($case in @(
            @('a repeated app', @($w0, $w0), @($runId), $owned),
            @('another run''s w0, not owned', @($foreignIds.apps['w0']), @($runId, 'ffffffffffff'), $owned),
            @('an owned account', @($ids.account), @($runId), $owned),
            @('the driver job', @($ids.job), @($runId), $owned),
            @('a case variant of w0', @($w0.ToUpperInvariant()), @($runId), $owned),
            @('an empty ID', @(''), @($runId), $owned),
            @('the original app', @($originalApp), @($runId), $owned),
            @('an owned app of another role', @($reader), @($runId), [string[]]@($owned + $reader)),
            @('w0 under another run token', @($w0), @('ffffffffffff'), $owned),
            @('w0 with no run token', @($w0), @(), $owned))) {
        Same (Get-Failure { New-VLiteS8ArmTransport -Send $world.Send -OwnedIds $case[3] -RunTokens $case[2] -RunFaultIds $case[1] }) $refusal "-RunFaultIds with $($case[0])"
    }
    Same $world.Requests.Count 0 'building a transport sends nothing'

    # 2. A transport built without -RunFaultIds (Rehearsal, Image, ReadDelete) takes no revision action.
    $plain = New-PlainTransport $world
    Same (Get-Failure { & $plain @{ action = 'RevisionAction'; id = $w0; revision = $w0Rev; verb = 'restart' } }) 's8_arm_refused: revision action: not a Run transport' 'a revision action without -RunFaultIds'
    Same (@(& $plain @{ action = 'RunFaultTargets' }).Count) 0 'a transport without -RunFaultIds names no fault app'
    Same (Get-Failure { Invoke-VLiteS8Arm @{ Send = $world.Send } 'POST' "$w0/revisions/$w0Rev/restart?api-version=$api" $null }) $postRefusal 'a revision POST from a state with no fault app'
    Same $world.Requests.Count 0 'no revision action reached ARM'

    # 3. Run's transport: each action is one POST, with no body or header, to exactly its revision's action path; its
    # answer comes back as it came (status and exact bytes).
    $world = New-World
    foreach ($verb in @('restart', 'deactivate', 'activate')) { $world.Answers["POST $w0/revisions/$w0Rev/$($verb)?api-version=$api"] = (New-Answer 200 '') }
    $world.Answers["POST $gw/revisions/$gwRev/restart?api-version=$api"] = (New-Answer 202 '{"status":"accepted"}')
    $run = New-RunTransport $world
    $sorted = [string[]]@($w0, $gw)
    [Array]::Sort($sorted, [StringComparer]::Ordinal)
    Same (@(& $run @{ action = 'RunFaultTargets' }) -join ',') ($sorted -join ',') 'Run''s transport names w0 and gw, ordinally sorted'
    Same $world.Requests.Count 0 'naming the fault apps sends nothing'
    foreach ($verb in @('restart', 'deactivate', 'activate')) {
        $reply = & $run @{ action = 'RevisionAction'; id = $w0; revision = $w0Rev; verb = $verb }
        Same "$($reply.status) $($reply.bytes.Length)" '200 0' "w0's $verb answered"
    }
    $reply = & $run @{ action = 'RevisionAction'; id = $gw; revision = $gwRev; verb = 'restart' }
    Same "$($reply.status) $(Get-Text $reply.bytes)" '202 {"status":"accepted"}' 'gw''s restart answered with its exact bytes'
    $expected = @(foreach ($verb in @('restart', 'deactivate', 'activate')) { "POST $w0/revisions/$w0Rev/$($verb)?api-version=$api [] 0" }) +
        @("POST $gw/revisions/$gwRev/restart?api-version=$api [] 0")
    Same (@($world.Requests | ForEach-Object { "$($_.method) $($_.path) [$($_.body)] $(@($_.headers.Keys).Count)" }) -join '|') ($expected -join '|') 'each action is one POST, with no body or header'

    # 4. One exchange, never replayed: a lost answer propagates to the caller, and a 500 is an answer.
    $world = New-World
    $world.Throw = 'response body not read before its deadline'
    $run = New-RunTransport $world
    Same (Get-Failure { & $run @{ action = 'RevisionAction'; id = $w0; revision = $w0Rev; verb = 'restart' } }) 'response body not read before its deadline' 'a lost answer'
    Same $world.Requests.Count 1 'a lost answer is never replayed'
    $world = New-World
    $world.Answers["POST $w0/revisions/$w0Rev/restart?api-version=$api"] = (New-Answer 500 '{"error":{"code":"InternalServerError","message":"fixture"}}')
    $run = New-RunTransport $world
    $reply = & $run @{ action = 'RevisionAction'; id = $w0; revision = $w0Rev; verb = 'restart' }
    Same "$($reply.status) $($reply.errorCode) $($world.Requests.Count)" '500 InternalServerError 1' 'a 500 is answered once and never retried'

    # 5. Refused before any request: the fields, the target, the verb and the revision.
    $world = New-World
    $run = New-RunTransport $world @($w0)
    $fields = 's8_arm_refused: campaign request fields'
    $target = 's8_arm_refused: revision action: target'
    $verbRefusal = 's8_arm_refused: revision action: verb'
    $revisionRefusal = 's8_arm_refused: revision'
    foreach ($case in @(
            @($fields, 'a body', @{ action = 'RevisionAction'; id = $w0; revision = $w0Rev; verb = 'restart'; body = '{}' }),
            @($fields, 'no verb', @{ action = 'RevisionAction'; id = $w0; revision = $w0Rev }),
            @($fields, 'a field''s case', @{ action = 'RevisionAction'; ID = $w0; revision = $w0Rev; verb = 'restart' }),
            @($target, 'gw, not a fault app here', @{ action = 'RevisionAction'; id = $gw; revision = $gwRev; verb = 'restart' }),
            @($target, 'another run''s w0', @{ action = 'RevisionAction'; id = $foreignIds.apps['w0']; revision = $w0Rev; verb = 'restart' }),
            @($target, 'the original app', @{ action = 'RevisionAction'; id = $originalApp; revision = $w0Rev; verb = 'restart' }),
            @($target, 'w0''s ID in capitals', @{ action = 'RevisionAction'; id = $w0.ToUpperInvariant(); revision = $w0Rev; verb = 'restart' }),
            @($target, 'no ID', @{ action = 'RevisionAction'; id = $null; revision = $w0Rev; verb = 'restart' }),
            @($target, 'an ID array', @{ action = 'RevisionAction'; id = @($w0); revision = $w0Rev; verb = 'restart' }),
            @($verbRefusal, 'Restart', @{ action = 'RevisionAction'; id = $w0; revision = $w0Rev; verb = 'Restart' }),
            @($verbRefusal, 'stop', @{ action = 'RevisionAction'; id = $w0; revision = $w0Rev; verb = 'stop' }),
            @($verbRefusal, 'an empty verb', @{ action = 'RevisionAction'; id = $w0; revision = $w0Rev; verb = '' }),
            @($verbRefusal, 'no verb value', @{ action = 'RevisionAction'; id = $w0; revision = $w0Rev; verb = $null }),
            @($verbRefusal, 'a verb array', @{ action = 'RevisionAction'; id = $w0; revision = $w0Rev; verb = @('restart') }),
            @($verbRefusal, 'a padded verb', @{ action = 'RevisionAction'; id = $w0; revision = $w0Rev; verb = 'restart ' }),
            @($revisionRefusal, 'gw''s revision', @{ action = 'RevisionAction'; id = $w0; revision = $gwRev; verb = 'restart' }),
            @($revisionRefusal, 'one dash', @{ action = 'RevisionAction'; id = $w0; revision = "$w0Name-r1a2b3c"; verb = 'restart' }),
            @($revisionRefusal, 'no suffix', @{ action = 'RevisionAction'; id = $w0; revision = "$w0Name--"; verb = 'restart' }),
            @($revisionRefusal, 'capitals', @{ action = 'RevisionAction'; id = $w0; revision = "$w0Name--R1"; verb = 'restart' }),
            @($revisionRefusal, 'a further segment', @{ action = 'RevisionAction'; id = $w0; revision = "$w0Rev/restart"; verb = 'restart' }),
            @($revisionRefusal, 'a query', @{ action = 'RevisionAction'; id = $w0; revision = "$w0Rev?x=1"; verb = 'restart' }),
            @($revisionRefusal, 'a double dash in the suffix', @{ action = 'RevisionAction'; id = $w0; revision = "$w0Name--a--b"; verb = 'restart' }),
            @($revisionRefusal, '144 characters', @{ action = 'RevisionAction'; id = $w0; revision = "$w0Name--$('a' * 120)"; verb = 'restart' }),
            @($revisionRefusal, 'no revision', @{ action = 'RevisionAction'; id = $w0; revision = $null; verb = 'restart' }),
            @($revisionRefusal, 'a revision array', @{ action = 'RevisionAction'; id = $w0; revision = @($w0Rev); verb = 'restart' }),
            @($revisionRefusal, 'a padded revision', @{ action = 'RevisionAction'; id = $w0; revision = "$w0Rev "; verb = 'restart' }))) {
        Same (Get-Failure { & $run $case[2] }) $case[0] "a revision action with $($case[1])"
    }
    Same $world.Requests.Count 0 'no refused action reached ARM'

    # 6. ReadReplicas: a GET of an owned app's own revision's replicas, on any transport.
    $world = New-World
    $world.Answers["GET $w0/revisions/$w0Rev/replicas?api-version=$api"] = (New-Answer 200 '{"value":[]}')
    foreach ($transport in @((New-RunTransport $world), (New-PlainTransport $world))) {
        $reply = & $transport @{ action = 'ReadReplicas'; id = $w0; revision = $w0Rev }
        Same "$($reply.status) $(Get-Text $reply.bytes)" '200 {"value":[]}' 'a replicas list'
    }
    $path = "GET $w0/revisions/$w0Rev/replicas?api-version=$api"
    Same (Get-Sent $world) "$path|$path" 'each replicas read is one GET'
    $plain = New-PlainTransport $world
    $accountName = $ids.account.Substring($ids.account.LastIndexOf('/') + 1)
    $replicaTarget = 's8_arm_refused: replicas: target'
    foreach ($case in @(
            @($replicaTarget, 'another run''s w0', @{ action = 'ReadReplicas'; id = $foreignIds.apps['w0']; revision = 'vha-s8-ffffffffffff-w0--r1' }),
            @($replicaTarget, 'an owned account', @{ action = 'ReadReplicas'; id = $ids.account; revision = "$accountName--r1" }),
            @($replicaTarget, 'the original app', @{ action = 'ReadReplicas'; id = $originalApp; revision = 'x--r1' }),
            @($replicaTarget, 'no app', @{ action = 'ReadReplicas'; id = $null; revision = $w0Rev }),
            @($replicaTarget, 'an app array', @{ action = 'ReadReplicas'; id = @($w0); revision = $w0Rev }),
            @($revisionRefusal, 'gw''s revision under w0', @{ action = 'ReadReplicas'; id = $w0; revision = $gwRev }),
            @($revisionRefusal, 'a further segment', @{ action = 'ReadReplicas'; id = $w0; revision = "$w0Rev/x" }),
            @($revisionRefusal, '144 characters', @{ action = 'ReadReplicas'; id = $w0; revision = "$w0Name--$('a' * 120)" }),
            @($revisionRefusal, 'a revision array', @{ action = 'ReadReplicas'; id = $w0; revision = @($w0Rev) }),
            @($fields, 'a verb', @{ action = 'ReadReplicas'; id = $w0; revision = $w0Rev; verb = 'restart' }))) {
        Same (Get-Failure { & $plain $case[2] }) $case[0] "replicas of $($case[1])"
    }
    Same $world.Requests.Count 2 'no refused read reached ARM'
    Same (Get-Failure { & $plain @{ action = 'RunFaultTargets'; id = $w0 } }) $fields 'RunFaultTargets takes no other field'

    # 7. Invoke-VLiteS8Arm's own gate: a revision POST only on a fault app's revision, exactly as RevisionAction builds it.
    $world = New-World
    $faults = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    $null = $faults.Add($w0)
    $state = @{ Send = $world.Send; RunFaults = $faults }
    foreach ($verb in @('restart', 'deactivate', 'activate')) { $null = Invoke-VLiteS8Arm $state 'POST' "$w0/revisions/$w0Rev/$($verb)?api-version=$api" $null }
    $null = Invoke-VLiteS8Arm $state 'POST' "$($ids.job)/start?api-version=$api" $null
    Same $world.Requests.Count 4 'three revision actions and a job start are admitted'
    foreach ($path in @("$gw/revisions/$gwRev/restart?api-version=$api", "$w0/revisions/$w0Rev/stop?api-version=$api",
            "$w0/revisions/$w0Rev/Restart?api-version=$api", "$w0/revisions/$w0Rev/restart?api-version=2023-05-01",
            "$w0/revisions/$gwRev/restart?api-version=$api", "$w0/revisions/$w0Rev/restart?api-version=$api&x=1",
            "$w0/restart?api-version=$api", "$w0/revisions/$w0Rev/restart/x?api-version=$api", "$w0/revisions/$w0Rev/replicas?api-version=$api",
            "$w0/revisions/$w0Name--/restart?api-version=$api", "$w0/revisions/$w0Rev/restart?api-version=$api ", "$w0/revisions/r1a2b3c/restart?api-version=$api",
            "$w0/revisions/$w0Name--$('a' * 900)/restart?api-version=$api")) {
        Same (Get-Failure { Invoke-VLiteS8Arm $state 'POST' $path $null }) $postRefusal "a POST to $($path.Substring(0, [Math]::Min(160, $path.Length)))"
    }
    Same $world.Requests.Count 4 'no refused POST reached ARM'
}
function Test-SeamsBuild {
    # 8. The six seams, over Run's transport only; building them sends and retains nothing.
    $world = New-World
    $channel = New-Channel
    $retention = New-Retention
    $seams = New-Seams (New-RunTransport $world) $channel $retention
    Same (Get-Keys $seams) 'ArmGet,Clock,Fault,ReadConsole,ReadReplicas,Sleep' 'the six seams'
    Same (@($seams.Values | Where-Object { $_ -isnot [scriptblock] }).Count) 0 'each seam is a scriptblock'
    Same "$($world.Requests.Count) $($script:Published.Count) $($channel.Urls.Count)" '0 0 0' 'building the seams sends and retains nothing'
    $badChannel = New-Channel
    $badChannel.Channel.Attempts = 61
    $otherWorkspace = New-Channel
    $otherWorkspace.Channel.WorkspaceCustomerId = '0f1e2d3c-4b5a-6978-8796-a5b4c3d2e1f0'
    $foreignRun = New-VLiteS8ArmTransport -Send $world.Send -OwnedIds $foreignOwned -RunTokens @('ffffffffffff') -RunFaultIds @($foreignIds.apps['w0'], $foreignIds.apps['gw'])
    # A plan that differs from the valid one in one field only, so each refusal is that field's: its request jobs and
    # its window stay readable.
    $planWith = {
        param([string]$Name, $Value, [switch]$Remove)
        $copy = [ordered]@{}
        foreach ($key in @($plan.Keys)) { $copy[$key] = $plan[$key] }
        if ($Remove) { $copy.Remove($Name) } else { $copy[$Name] = $Value }
        return $copy
    }
    foreach ($case in @(
            @('transport', 'a transport not built for Run', { New-VLiteS8CampaignSeams -Transport (New-PlainTransport $world) -LogChannel $channel.Channel -Plan $plan -Retention $retention }),
            @('transport', 'a transport that faults w0 only', { New-VLiteS8CampaignSeams -Transport (New-RunTransport $world @($w0)) -LogChannel $channel.Channel -Plan $plan -Retention $retention }),
            @('transport', 'another run''s transport', { New-VLiteS8CampaignSeams -Transport $foreignRun -LogChannel $channel.Channel -Plan $plan -Retention $retention }),
            @('transport', 'a transport without RunFaultTargets', { New-VLiteS8CampaignSeams -Transport { throw 'unsupported transport request' } -LogChannel $channel.Channel -Plan $plan -Retention $retention }),
            @('transport', 'a transport naming a third app', { New-VLiteS8CampaignSeams -Transport { $gw; $w0; $reader } -LogChannel $channel.Channel -Plan $plan -Retention $retention }),
            @('transport', 'no transport', { New-VLiteS8CampaignSeams -LogChannel $channel.Channel -Plan $plan -Retention $retention }),
            @('transport', 'no transport and no channel', { New-VLiteS8CampaignSeams -LogChannel $null -Plan $plan -Retention $retention }),
            @('channel', 'a channel with another bound', { New-VLiteS8CampaignSeams -Transport (New-RunTransport $world) -LogChannel $badChannel.Channel -Plan $plan -Retention $retention }),
            @('channel', 'no channel', { New-VLiteS8CampaignSeams -Transport (New-RunTransport $world) -LogChannel $null -Plan $plan -Retention $retention }),
            @('channel', 'a channel on another workspace', { New-VLiteS8CampaignSeams -Transport (New-RunTransport $world) -LogChannel $otherWorkspace.Channel -Plan $plan -Retention $retention }),
            @('retention', 'no retention', { New-VLiteS8CampaignSeams -Transport (New-RunTransport $world) -LogChannel $channel.Channel -Plan $plan -Retention $null }),
            @('retention', 'a retention without a publisher', { New-VLiteS8CampaignSeams -Transport (New-RunTransport $world) -LogChannel $channel.Channel -Plan $plan -Retention @{ Publish = 'x' } }),
            @('plan', 'no plan', { New-VLiteS8CampaignSeams -Transport (New-RunTransport $world) -LogChannel $channel.Channel -Plan $null -Retention $retention }),
            @('plan', 'a malformed run ID', { New-VLiteS8CampaignSeams -Transport (New-RunTransport $world) -LogChannel $channel.Channel -Plan (& $planWith 'runId' 'not-a-run') -Retention $retention }),
            @('plan', 'a run ID array', { New-VLiteS8CampaignSeams -Transport (New-RunTransport $world) -LogChannel $channel.Channel -Plan (& $planWith 'runId' @($runId)) -Retention $retention }),
            @('plan', 'no workspace', { New-VLiteS8CampaignSeams -Transport (New-RunTransport $world) -LogChannel $channel.Channel -Plan (& $planWith 'logWorkspaceCustomerId' -Remove) -Retention $retention }),
            @('plan', 'a workspace array', { New-VLiteS8CampaignSeams -Transport (New-RunTransport $world) -LogChannel $channel.Channel -Plan (& $planWith 'logWorkspaceCustomerId' @($workspace)) -Retention $retention }),
            @('plan', 'a workspace in capitals', { New-VLiteS8CampaignSeams -Transport (New-RunTransport $world) -LogChannel $channel.Channel -Plan (& $planWith 'logWorkspaceCustomerId' $workspace.ToUpperInvariant()) -Retention $retention }))) {
        Same (Get-Failure $case[2]) "s8_campaign_seam_refused: $($case[0])" "the seams with $($case[1])"
    }
    Same "$($world.Requests.Count) $($script:Published.Count)" '0 0' 'a refused construction sends and retains nothing'

    # The console reads' plan-form URLs: one pure function of the plan, w0's fixed (app, markers) pairs in order, then the
    # step-refusal read of each of the plan's xfer and stage request jobs (option A), in plan order; each
    # Get-VLiteS8LogUrl's URL with its timespan, and an execution's name, the placeholders. They are S2's listing's.
    $urls = Get-VLiteS8CampaignConsoleQueryUrls $plan
    Assert ($urls -is [string[]]) 'the console URLs are a string array'
    $expected = @(foreach ($pair in @(@($markers.refusal, $markers.witness), @(, $markers.witness), @(, $markers.admission))) {
        $full = Get-VLiteS8LogUrl $workspace (Get-VLiteS8CampaignConsoleQuery $w0Name $pair) 'T'
        $full.Substring(0, $full.LastIndexOf('&timespan=', [StringComparison]::Ordinal)) + '&timespan=<timespan>'
    }) + @(foreach ($job in $refusalJobs) {
        $full = Get-VLiteS8LogUrl $workspace (Get-VLiteS8CampaignStepRefusalQuery $job "$job-zzz") 'T'
        $full.Substring(0, $full.LastIndexOf('&timespan=', [StringComparison]::Ordinal)).Replace("$job-zzz-", '<execution>-') + '&timespan=<timespan>'
    })
    Same ($urls -join "`n") ($expected -join "`n") 'w0''s three console reads, then the six step-refusal reads, in order'
    $listing = Get-VLiteS8CampaignQueryUrls $plan
    $s2 = @($listing['w0-console'], $listing['w0-witness'], $listing['w0-admission']) + @(foreach ($job in $refusalJobs) { $listing["$job-refusal"] })
    Same ($urls -join "`n") ($s2 -join "`n") 'S2''s listing''s three w0 reads and six refusal reads'
    Same (@(@($listing.Keys) | Where-Object { $_.EndsWith('-refusal', [StringComparison]::Ordinal) }) -join ',') (@($refusalJobs | ForEach-Object { "$_-refusal" }) -join ',') 'S2 lists exactly these six, in this order'
    Same ((Get-VLiteS8CampaignConsoleQueryUrls $plan) -join "`n") ($urls -join "`n") 'the same plan gives the same URLs'
    Same (Get-Failure { Get-VLiteS8CampaignConsoleQueryUrls @{ runId = 'x'; logWorkspaceCustomerId = $workspace } }) 's8_campaign_seam_refused: plan' 'a malformed plan'
}

function Test-SeamsArm {
    # 9. ArmGet: a GET of this run's app or of its revisions list; the request retained before it is sent, then the
    # response's exact bytes.
    $world = New-World
    $channel = New-Channel
    $retention = New-Retention
    $w0List = New-RevisionsBody @(, @($w0Rev, 'true', $image))
    $gwList = New-RevisionsBody @(, @($gwRev, 'true', $image))
    $w0App = '{"id":"' + $w0 + '","name":"' + $w0Name + '","properties":{}}'
    $world.Answers["GET $w0/revisions?api-version=$api"] = (New-Answer 200 $w0List)
    $world.Answers["GET $gw/revisions?api-version=$api"] = (New-Answer 200 $gwList)
    $world.Answers["GET $($w0)?api-version=$api"] = (New-Answer 200 $w0App)
    $seams = New-Seams (New-RunTransport $world) $channel $retention
    $read = & $seams.ArmGet @{ kind = 'revisions'; role = 'w0' }
    Same (Get-Keys $read) 'bytes,evidence,status' 'a revisions read'
    Assert ($read.status -is [int] -and $read.bytes -is [byte[]]) 'its status is an int and its bytes a byte[]'
    Same "$($read.status) $(Get-Text $read.bytes)" "200 $w0List" 'w0''s revisions list, exactly'
    Same (Get-Sent $world) "GET $w0/revisions?api-version=$api" 'one GET of w0''s revisions list'
    $request = Get-IntentBytes 'GET' "$w0/revisions?api-version=$api"
    Same (Get-Evidence $read) "$(Get-Ref $request 'application/json')|$(Get-Ref (Get-Utf8 $w0List) 'application/json')" 'its intent, then its response''s exact bytes'
    Same (Get-Published) "$(Get-ObjectName $request) application/json|$(Get-ObjectName (Get-Utf8 $w0List)) application/json" 'both retained, the intent first'
    $revision = Get-VLiteS8CampaignRevision $read $w0Name $image
    Same "$($revision.name)|$($revision.violation)" "$w0Rev|" 'S2''s reader takes it'
    $read = & $seams.ArmGet @{ kind = 'app'; role = 'w0' }
    Same "$($read.status) $(Get-Text $read.bytes)" "200 $w0App" 'w0 itself, exactly'
    Same ($world.Requests[$world.Requests.Count - 1].path) "$($w0)?api-version=$api" 'an exact GET of w0'
    $read = & $seams.ArmGet @{ kind = 'revisions'; role = 'gw' }
    Same "$($read.status) $(Get-Text $read.bytes)" "200 $gwList" 'gw''s revisions list'
    Same ($world.Requests[$world.Requests.Count - 1].path) "$gw/revisions?api-version=$api" 'a GET of gw''s revisions list'
    Same (@($world.Requests | Where-Object { $_.method -cne 'GET' }).Count) 0 'reads send GETs only'
    $sent = $world.Requests.Count
    $kept = $script:Published.Count
    # A collection that is not a dictionary, whose own Keys are exactly the fields: only the dictionary check refuses it.
    $notDictionary = [Collections.Specialized.NameValueCollection]::new()
    $notDictionary.Add('kind', 'revisions')
    $notDictionary.Add('role', 'w0')
    foreach ($case in @(
            @('request', $notDictionary),
            @('kind', @{ kind = 'Revisions'; role = 'w0' }), @('kind', @{ kind = 'replicas'; role = 'w0' }), @('kind', @{ kind = @('revisions'); role = 'w0' }),
            @('kind', @{ kind = $null; role = 'w0' }), @('role', @{ kind = 'revisions'; role = 'W0' }), @('role', @{ kind = 'revisions'; role = 'drv' }),
            @('role', @{ kind = 'revisions'; role = @('w0') }), @('role', @{ kind = 'revisions'; role = $null }), @('role', @{ kind = 'revisions'; role = 'w0 ' }),
            @('request', @{ kind = 'revisions' }), @('request', @{ kind = 'revisions'; role = 'w0'; path = "$gw/revisions?api-version=$api" }),
            @('request', @{ Kind = 'revisions'; role = 'w0' }), @('request', $null), @('request', 'revisions'), @('request', @('kind', 'role')),
            @('request', [pscustomobject]@{ Count = 2; Keys = @('kind', 'role'); kind = 'revisions'; role = 'w0' }))) {
        Same (Get-Failure { & $seams.ArmGet $case[1] }) "s8_campaign_seam_refused: $($case[0])" "ArmGet refuses its $($case[0])"
    }
    Same "$($world.Requests.Count) $($script:Published.Count)" "$sent $kept" 'a refused read sends and retains nothing'
    # No answer is no status: a transport exception keeps the request's evidence, and nothing is fabricated. M9 (B), batch
    # 74: the transport first sends the GET again 6 times, 10 seconds apart, each recorded with its class.
    $world.Throw = 'response body not read before its deadline'
    $read = & $seams.ArmGet @{ kind = 'revisions'; role = 'w0' }
    Same "$(Get-Keys $read) $(@($read.evidence).Count) $($world.Requests.Count - $sent)" 'evidence 1 7' 'a lost answer: no status, its request kept, after 7 GETs'
    Same "[$(Get-Resent $world)] $($world.Sleeps -join ',')" "[$(Get-ResentWant 'no-answer' "$w0/revisions?api-version=$api" 'body deadline')] 10,10,10,10,10,10" 'a lost answer: the transport''s 6 re-sends, recorded, 10 seconds apart'
    Assert ($null -eq (Get-VLiteS8CampaignRevision $read $w0Name $image)) 'S2 reads a lost answer as unreadable'
    $world.Throw = ''
    $world.Answers["GET $w0/revisions?api-version=$api"] = (New-Answer 404 '{"error":{"code":"ResourceNotFound","message":"fixture"}}')
    $read = & $seams.ArmGet @{ kind = 'revisions'; role = 'w0' }
    Same "$($read.status) $(@($read.evidence).Count)" '404 2' 'a 404 comes back as it came'
    # A list that names a further page: no other page is read, so the answer has no status, and both are retained.
    $paged = New-RevisionsBody @(, @($w0Rev, 'true', $image)) ',"nextLink":"https://management.azure.com/x?api-version=2024-03-01&$skiptoken=a"'
    $world.Answers["GET $w0/revisions?api-version=$api"] = (New-Answer 200 $paged)
    $read = & $seams.ArmGet @{ kind = 'revisions'; role = 'w0' }
    Same "$(Get-Keys $read) $(Get-Evidence $read)" "evidence $(Get-RequestRef 'GET' "$w0/revisions?api-version=$api")|$(Get-Ref (Get-Utf8 $paged) 'application/json')" 'a paged list: no status, both retained'
    $world.Answers["GET $w0/revisions?api-version=$api"] = (New-Answer 200 (New-RevisionsBody @(, @($w0Rev, 'true', $image)) ',"nextLink":null'))
    Same (& $seams.ArmGet @{ kind = 'revisions'; role = 'w0' }).status 200 'a null nextLink ends the list'
    # The request is retained before it is sent: a retention that refuses stops the read before any GET.
    $world = New-World
    $seams = New-Seams (New-RunTransport $world) (New-Channel) (New-Retention)
    $script:PublishThrows = $true
    Same (Get-Failure { & $seams.ArmGet @{ kind = 'revisions'; role = 'w0' } }) 's8_campaign_seam_refused: retention' 'ArmGet whose retention refuses'
    Same $world.Requests.Count 0 'it sent nothing'
    $script:PublishThrows = $false
    # Another transport's answer without an int status and byte[] bytes is no answer, to a read and to a fault.
    $box = @{ Reply = $null }
    $targets = [string[]]@($w0, $gw)
    [Array]::Sort($targets, [StringComparer]::Ordinal)
    $fake = {
        param($Request)
        if ([string]::Equals([string]$Request['action'], 'RunFaultTargets', [StringComparison]::Ordinal)) { return $targets }
        return $box.Reply
    }.GetNewClosure()
    $seams = New-Seams $fake (New-Channel) (New-Retention)
    $good = @{ status = 200; bytes = (Get-Utf8 $w0List); headers = @{} }
    $box.Reply = $good
    Same (& $seams.ArmGet @{ kind = 'revisions'; role = 'w0' }).status 200 'a well-formed answer from another transport'
    foreach ($case in @(@('a string status', @{ status = '200'; bytes = (Get-Utf8 $w0List) }), @('a long status', @{ status = [long]200; bytes = (Get-Utf8 $w0List) }),
            @('string bytes', @{ status = 200; bytes = $w0List }), @('text', 'text'), @('nothing', $null), @('a list', @(1, 2)))) {
        $box.Reply = $case[1]
        $read = & $seams.ArmGet @{ kind = 'revisions'; role = 'w0' }
        Same "$(Get-Keys $read) $(@($read.evidence).Count)" 'evidence 1' "a transport answer of $($case[0]) is no answer"
        $box.Reply = $good
        $null = & $seams.ArmGet @{ kind = 'revisions'; role = 'w0' }
        $box.Reply = $case[1]
        $reply = & $seams.Fault @{ method = 'POST'; path = "$w0/revisions/$w0Rev/restart?api-version=$api" }
        Same "$(Get-Keys $reply) $(@($reply.evidence).Count)" 'evidence 1' "a fault answer of $($case[0]) has no StatusCode"
    }
}
function Test-SeamsReplicas {
    # 10. ReadReplicas: one GET of the replicas of a revision that role's latest revisions list named, and no other.
    $world = New-World
    $retention = New-Retention
    $w0List = New-RevisionsBody @(, @($w0Rev, 'true', $image))
    $replicas = New-ReplicasBody @(@($w0Rep1, 'c1', 'false'), @($w0Rep2, 'c2', 'true'))
    $world.Answers["GET $w0/revisions?api-version=$api"] = (New-Answer 200 $w0List)
    $world.Answers["GET $gw/revisions?api-version=$api"] = (New-Answer 200 (New-RevisionsBody @(, @($gwRev, 'true', $image))))
    $world.Answers["GET $w0/revisions/$w0Rev/replicas?api-version=$api"] = (New-Answer 200 $replicas)
    $world.Answers["GET $gw/revisions/$gwRev/replicas?api-version=$api"] = (New-Answer 200 (New-ReplicasBody @(, @($gwRep1, 'g1', 'true'))))
    $seams = New-Seams (New-RunTransport $world) (New-Channel) $retention
    $revisionRefusal = 's8_campaign_seam_refused: revision'
    Same (Get-Failure { & $seams.ReadReplicas @{ role = 'w0'; revision = $w0Rev } }) $revisionRefusal 'replicas before any revisions list'
    Same "$($world.Requests.Count) $($script:Published.Count)" '0 0' 'it sent and retained nothing'
    $null = & $seams.ArmGet @{ kind = 'revisions'; role = 'w0' }
    $sent = $world.Requests.Count
    $kept = $script:Published.Count
    $read = & $seams.ReadReplicas @{ role = 'w0'; revision = $w0Rev }
    $path = "$w0/revisions/$w0Rev/replicas?api-version=$api"
    Same "$($read.status) $(Get-Text $read.bytes)" "200 $replicas" 'w0''s revision''s replicas, exactly'
    Same (Get-Sent $world $sent) "GET $path" 'one GET of its replicas list'
    Same (Get-Evidence $read) "$(Get-RequestRef 'GET' $path)|$(Get-Ref (Get-Utf8 $replicas) 'application/json')" 'its request, then its response'
    Same ($script:Published.Count - $kept) 2 'both retained'
    $parsed = Get-VLiteS8CampaignReplicas $read $w0Rev
    Same (@($parsed | ForEach-Object { "$($_.name)|$(@($_.containers | ForEach-Object { "$($_.containerId):$($_.ready)" }) -join '+')" }) -join ';') "$w0Rep1|c1:False;$w0Rep2|c2:True" 'S2''s reader takes it'
    # Each role's own list: gw's revision is never w0's, and gw's needs gw's list.
    Same (Get-Failure { & $seams.ReadReplicas @{ role = 'gw'; revision = $gwRev } }) $revisionRefusal 'gw''s replicas before gw''s list'
    Same (Get-Failure { & $seams.ReadReplicas @{ role = 'w0'; revision = $gwRev } }) $revisionRefusal 'gw''s revision under w0'
    $null = & $seams.ArmGet @{ kind = 'revisions'; role = 'gw' }
    Same (& $seams.ReadReplicas @{ role = 'gw'; revision = $gwRev }).status 200 'gw''s replicas after gw''s list'
    Same ($world.Requests[$world.Requests.Count - 1].path) "$gw/revisions/$gwRev/replicas?api-version=$api" 'a GET of gw''s revision''s replicas'
    Same (Get-Failure { & $seams.ReadReplicas @{ role = 'w0'; revision = $gwRev } }) $revisionRefusal 'gw''s revision is still not w0''s'
    $sent = $world.Requests.Count
    $kept = $script:Published.Count
    foreach ($case in @(
            @('request', @{ role = 'w0' }), @('request', @{ role = 'w0'; revision = $w0Rev; kind = 'replicas' }), @('request', @{ Role = 'w0'; revision = $w0Rev }),
            @('request', $null), @('request', $w0Rev), @('role', @{ role = 'W0'; revision = $w0Rev }), @('role', @{ role = 'drv'; revision = $w0Rev }),
            @('role', @{ role = @('w0'); revision = $w0Rev }), @('role', @{ role = $null; revision = $w0Rev }),
            @('revision', @{ role = 'w0'; revision = @($w0Rev) }), @('revision', @{ role = 'w0'; revision = $null }), @('revision', @{ role = 'w0'; revision = "$w0Rev " }),
            @('revision', @{ role = 'w0'; revision = $w0Rev.ToUpperInvariant() }), @('revision', @{ role = 'w0'; revision = "$w0Name--x9y8z7" }),
            @('revision', @{ role = 'w0'; revision = "$w0Rev/replicas" }))) {
        Same (Get-Failure { & $seams.ReadReplicas $case[1] }) "s8_campaign_seam_refused: $($case[0])" "ReadReplicas refuses its $($case[0])"
    }
    Same "$($world.Requests.Count) $($script:Published.Count)" "$sent $kept" 'a refused read sends and retains nothing'

    # The latest list decides: a revision it no longer names is refused, and one it names, by the app's revision
    # grammar, is read. A name of another app, case, length or shape is never named.
    $newRev = "$w0Name--x9y8z7"
    $long = "$w0Name--$('a' * 120)"
    $world.Answers["GET $w0/revisions?api-version=$api"] = (New-Answer 200 (New-RevisionsBody @(@($newRev, 'true', $image), @($gwRev, 'true', $image),
        @("$w0Name--R1", 'true', $image), @('vha-s8-ffffffffffff-w0--r1', 'true', $image), @($long, 'true', $image), @("$w0Name-r1", 'true', $image),
        @("$w0Name--a--b", 'true', $image))))
    $world.Answers["GET $w0/revisions/$newRev/replicas?api-version=$api"] = (New-Answer 200 '{"value":[]}')
    $null = & $seams.ArmGet @{ kind = 'revisions'; role = 'w0' }
    Same (& $seams.ReadReplicas @{ role = 'w0'; revision = $newRev }).status 200 'the revision the latest list names'
    $sent = $world.Requests.Count
    foreach ($name in @($w0Rev, $gwRev, "$w0Name--R1", 'vha-s8-ffffffffffff-w0--r1', $long, "$w0Name-r1", "$w0Name--a--b")) {
        Same (Get-Failure { & $seams.ReadReplicas @{ role = 'w0'; revision = $name } }) $revisionRefusal "a list never names $($name.Substring(0, [Math]::Min(40, $name.Length)))"
    }
    Same $world.Requests.Count $sent 'no unnamed revision was read'

    # Any other answer to the list names none: a lost answer (an allowlisted I/O failure, F1), a 500 with a list body, a
    # body that is not JSON, a body with no value, or a list that names a further page. M9 (batch 74): the transport sends
    # the lost list and the 500 again 6 times, 10 seconds apart, recorded, and their last answer still reaches the seam
    # (the 500 as its status); it sends no other answer again.
    $list = "$w0/revisions?api-version=$api"
    foreach ($case in @(
            @('a lost list', { $world.Throw = { throw [IO.IOException]::new('fixture: the connection dropped') } }, "7 [$(Get-ResentWant 'no-answer' $list 'IOException')] "),
            @('a 500 with a list body', { $world.Answers["GET $w0/revisions?api-version=$api"] = (New-Answer 500 $w0List) }, "7 [$(Get-ResentWant 'resent' $list '500')] 500"),
            @('a body that is not JSON', { $world.Answers["GET $w0/revisions?api-version=$api"] = (New-Answer 200 'not json') }, '1 [] 200'),
            @('a body with no value', { $world.Answers["GET $w0/revisions?api-version=$api"] = (New-Answer 200 '{"values":[]}') }, '1 [] 200'),
            @('a list in an array', { $world.Answers["GET $w0/revisions?api-version=$api"] = (New-Answer 200 ('[' + $w0List + ']')) }, '1 [] 200'),
            @('a paged list', { $world.Answers["GET $w0/revisions?api-version=$api"] = (New-Answer 200 (New-RevisionsBody @(, @($w0Rev, 'true', $image)) ',"nextLink":"https://management.azure.com/x"')) }, '1 [] '))) {
        $world.Throw = ''
        $world.Answers["GET $w0/revisions?api-version=$api"] = (New-Answer 200 $w0List)
        $null = & $seams.ArmGet @{ kind = 'revisions'; role = 'w0' }
        Same (& $seams.ReadReplicas @{ role = 'w0'; revision = $w0Rev }).status 200 "w0's revision is named before $($case[0])"
        & $case[1]
        $sent = $world.Requests.Count
        $recorded = Get-RecordCount $world
        $world.Sleeps.Clear()
        $listRead = & $seams.ArmGet @{ kind = 'revisions'; role = 'w0' }
        $world.Throw = ''
        Same "$($world.Requests.Count - $sent) [$(Get-Resent $world $recorded)] $($listRead['status'])" $case[2] "$($case[0]): its GETs, the transport's re-sends and the status that reached the seam"
        if ($case[2].StartsWith('7 ', [StringComparison]::Ordinal)) { Same ($world.Sleeps -join ',') '10,10,10,10,10,10' "$($case[0]): the re-sends were 10 seconds apart" }
        Same (Get-Failure { & $seams.ReadReplicas @{ role = 'w0'; revision = $w0Rev } }) $revisionRefusal "$($case[0]) names no revision"
    }

    # The replicas list's own answers: a list that names a further page has no status, and a lost answer has its request.
    $world.Answers["GET $w0/revisions?api-version=$api"] = (New-Answer 200 $w0List)
    $null = & $seams.ArmGet @{ kind = 'revisions'; role = 'w0' }
    $world.Answers["GET $path"] = (New-Answer 200 (New-ReplicasBody @(, @($w0Rep1, 'c1', 'false')) ',"nextLink":"https://management.azure.com/next"'))
    $read = & $seams.ReadReplicas @{ role = 'w0'; revision = $w0Rev }
    Same "$(Get-Keys $read) $(@($read.evidence).Count)" 'evidence 2' 'a paged replicas list: no status, both retained'
    Assert ($null -eq (Get-VLiteS8CampaignReplicas $read $w0Rev)) 'S2 reads a paged replicas list as unreadable'
    $world.Throw = 'response body not read before its deadline'
    $sent = $world.Requests.Count
    $recorded = Get-RecordCount $world
    $read = & $seams.ReadReplicas @{ role = 'w0'; revision = $w0Rev }
    # M9 (B), batch 74: after the transport's 6 re-sends of it, recorded.
    Same "$(Get-Keys $read) $(Get-Evidence $read) $($world.Requests.Count - $sent)" "evidence $(Get-RequestRef 'GET' $path) 7" 'a lost replicas answer: no status, its request kept, after 7 GETs'
    Same "[$(Get-Resent $world $recorded)]" "[$(Get-ResentWant 'no-answer' $path 'body deadline')]" 'a lost replicas answer: the transport''s 6 re-sends, recorded'
    $world.Throw = ''
}

function Test-SeamsFault {
    # 11. Fault: one POST of one of Get-VLiteS8FaultActions' paths, its placeholder filled in by a revision the app's
    # latest revisions list named, and nothing else; the answer's status, or none.
    $world = New-World
    $world.Answers["GET $w0/revisions?api-version=$api"] = (New-Answer 200 (New-RevisionsBody @(, @($w0Rev, 'true', $image))))
    $world.Answers["GET $gw/revisions?api-version=$api"] = (New-Answer 200 (New-RevisionsBody @(, @($gwRev, 'true', $image))))
    $revisions = @{ w0 = $w0Rev; gw = $gwRev }
    $paths = [Collections.Generic.List[string]]::new()
    foreach ($fault in @($script:VLiteS8PlatformFaults.Keys)) {
        foreach ($target in @('w0', 'gw')) {
            foreach ($action in @(Get-VLiteS8FaultActions $plan ([ordered]@{ fault = $fault; target = $target }))) {
                $paths.Add($action.path.Replace($script:VLiteS8RevisionPlaceholder, $revisions[$target]))
            }
        }
    }
    foreach ($path in $paths) { $world.Answers["POST $path"] = (New-Answer 202 '') }
    $retention = New-Retention
    $seams = New-Seams (New-RunTransport $world) (New-Channel) $retention
    Same (Get-Failure { & $seams.Fault @{ method = 'POST'; path = $paths[0] } }) 's8_campaign_seam_refused: revision' 'a fault before any revisions list'
    Same "$($world.Requests.Count) $($script:Published.Count)" '0 0' 'it sent and retained nothing'
    $null = & $seams.ArmGet @{ kind = 'revisions'; role = 'w0' }
    $null = & $seams.ArmGet @{ kind = 'revisions'; role = 'gw' }
    $sent = $world.Requests.Count
    foreach ($path in $paths) {
        $reply = & $seams.Fault @{ method = 'POST'; path = $path }
        Same "$(Get-Keys $reply) $($reply.StatusCode)" 'StatusCode,evidence 202' 'a fault action answered 202'
        Assert ($reply.StatusCode -is [int]) 'its StatusCode is an int'
        Same (Get-Evidence $reply) "$(Get-RequestRef 'POST' $path)|$(Get-Ref ([byte[]]@()) 'application/json')" 'its request, then its response'
    }
    Same $paths.Count 10 'four faults on two apps are ten actions'
    Same (Get-Sent $world $sent) (@($paths | ForEach-Object { "POST $_" }) -join '|') 'each fault action is one POST of exactly its path'
    Same (@($world.Requests | Select-Object -Skip $sent | Where-Object { $_.body.Length -gt 0 -or @($_.headers.Keys).Count -gt 0 }).Count) 0 'with no body or header'
    $world.Answers["POST $($paths[0])"] = (New-Answer 409 '{"error":{"code":"Conflict","message":"fixture"}}')
    Same (& $seams.Fault @{ method = 'POST'; path = $paths[0] }).StatusCode 409 'a 409 comes back as it came'
    $world.Answers["POST $($paths[0])"] = (New-Answer 500 '')
    $sent = $world.Requests.Count
    Same "$((& $seams.Fault @{ method = 'POST'; path = $paths[0] }).StatusCode) $($world.Requests.Count - $sent)" '500 1' 'a 500 is an answer, sent once'
    $world.Throw = 'response body not read before its deadline'
    $sent = $world.Requests.Count
    $reply = & $seams.Fault @{ method = 'POST'; path = $paths[0] }
    Same "$(Get-Keys $reply) $(Get-Evidence $reply) $($world.Requests.Count - $sent)" "evidence $(Get-RequestRef 'POST' $paths[0]) 1" 'a lost answer: no StatusCode, its request kept, one POST'
    $world.Throw = ''

    # Refused before any request or retention.
    $sent = $world.Requests.Count
    $kept = $script:Published.Count
    $restart = "$w0/revisions/$w0Rev/restart?api-version=$api"
    foreach ($case in @(
            @('fault', 'a GET', @{ method = 'GET'; path = $restart }), @('fault', 'a lower-case post', @{ method = 'post'; path = $restart }),
            @('fault', 'a method array', @{ method = @('POST'); path = $restart }), @('fault', 'no method', @{ method = $null; path = $restart }),
            @('fault', 'no path', @{ method = 'POST'; path = $null }), @('fault', 'a path array', @{ method = 'POST'; path = @($restart) }),
            @('fault', 'an empty path', @{ method = 'POST'; path = '' }),
            @('revision', 'the placeholder itself', @{ method = 'POST'; path = "$w0/revisions/$($script:VLiteS8RevisionPlaceholder)/restart?api-version=$api" }),
            @('revision', 'a revision no list named', @{ method = 'POST'; path = "$w0/revisions/$w0Name--x9y8z7/restart?api-version=$api" }),
            @('revision', 'gw''s revision under w0', @{ method = 'POST'; path = "$w0/revisions/$gwRev/restart?api-version=$api" }),
            @('revision', 'w0''s revision in capitals', @{ method = 'POST'; path = "$w0/revisions/$($w0Rev.ToUpperInvariant())/restart?api-version=$api" }),
            @('fault', 'stop', @{ method = 'POST'; path = "$w0/revisions/$w0Rev/stop?api-version=$api" }),
            @('fault', 'Restart', @{ method = 'POST'; path = "$w0/revisions/$w0Rev/Restart?api-version=$api" }),
            @('fault', 'another API version', @{ method = 'POST'; path = "$w0/revisions/$w0Rev/restart?api-version=2023-05-01" }),
            @('fault', 'a further query', @{ method = 'POST'; path = "$restart&x=1" }),
            @('fault', 'a trailing slash', @{ method = 'POST'; path = "$w0/revisions/$w0Rev/" }),
            @('fault', 'a further segment', @{ method = 'POST'; path = "$w0/revisions/$w0Rev/x/restart?api-version=$api" }),
            @('fault', 'the replicas list', @{ method = 'POST'; path = "$w0/revisions/$w0Rev/replicas?api-version=$api" }),
            @('fault', 'no action', @{ method = 'POST'; path = "$w0/revisions/$w0Rev" }),
            @('fault', 'no revision', @{ method = 'POST'; path = "$w0/revisions//restart?api-version=$api" }),
            @('fault', 'the app itself', @{ method = 'POST'; path = "$w0/restart?api-version=$api" }),
            @('fault', 'the job''s start', @{ method = 'POST'; path = "$($ids.job)/start?api-version=$api" }),
            @('fault', 'the reader', @{ method = 'POST'; path = "$reader/revisions/$w0Rev/restart?api-version=$api" }),
            @('fault', 'another run''s w0', @{ method = 'POST'; path = "$($foreignIds.apps['w0'])/revisions/vha-s8-ffffffffffff-w0--r1/restart?api-version=$api" }),
            @('fault', 'the original app', @{ method = 'POST'; path = "$originalApp/revisions/x--r1/restart?api-version=$api" }),
            @('fault', 'w0 in capitals', @{ method = 'POST'; path = $restart.ToUpperInvariant() }),
            @('fault', 'an absolute URL', @{ method = 'POST'; path = "https://management.azure.com$restart" }),
            @('fault', 'a secret-looking path', @{ method = 'POST'; path = 'SECRET-INPUT' }),
            @('request', 'a body', @{ method = 'POST'; path = $restart; body = '{}' }), @('request', 'no method field', @{ path = $restart }),
            @('request', 'a field''s case', @{ Method = 'POST'; path = $restart }), @('request', 'no request', $null), @('request', 'a string', $restart))) {
        Same (Get-Failure { & $seams.Fault $case[2] }) "s8_campaign_seam_refused: $($case[0])" "Fault refuses $($case[1])"
    }
    Same "$($world.Requests.Count) $($script:Published.Count)" "$sent $kept" 'a refused fault sends and retains nothing'
    # The request is retained before it is sent: a retention that refuses stops the POST.
    $world = New-World
    $world.Answers["GET $w0/revisions?api-version=$api"] = (New-Answer 200 (New-RevisionsBody @(, @($w0Rev, 'true', $image))))
    $seams = New-Seams (New-RunTransport $world) (New-Channel) (New-Retention)
    $null = & $seams.ArmGet @{ kind = 'revisions'; role = 'w0' }
    $script:PublishThrows = $true
    Same (Get-Failure { & $seams.Fault @{ method = 'POST'; path = $restart } }) 's8_campaign_seam_refused: retention' 'a fault whose retention refuses'
    Same (@($world.Requests | Where-Object { $_.method -ceq 'POST' }).Count) 0 'it sent no POST'
    $script:PublishThrows = $false

    # Drift: a platform fault whose action leaves decision 21's three is refused by the scope check, and an action the
    # table no longer lists is refused by the planned set, each before any request.
    $world = New-World
    $world.Answers["GET $w0/revisions?api-version=$api"] = (New-Answer 200 (New-RevisionsBody @(, @($w0Rev, 'true', $image))))
    $world.Answers["POST $restart"] = (New-Answer 202 '')
    $faults = $script:VLiteS8PlatformFaults
    try {
        $faults['revision-stop'] = @('stop')
        $seams = New-Seams (New-RunTransport $world) (New-Channel) (New-Retention)
        $null = & $seams.ArmGet @{ kind = 'revisions'; role = 'w0' }
        Same (Get-Failure { & $seams.Fault @{ method = 'POST'; path = "$w0/revisions/$w0Rev/stop?api-version=$api" } }) 's8_campaign_seam_refused: fault' 'a planned action outside decision 21'
    } finally { $faults.Remove('revision-stop') }
    $at = [Array]::IndexOf([string[]]@($faults.Keys), 'scale-zero-one')
    $saved = $faults['scale-zero-one']
    try {
        $faults.Remove('scale-zero-one')
        $seams = New-Seams (New-RunTransport $world) (New-Channel) (New-Retention)
        $null = & $seams.ArmGet @{ kind = 'revisions'; role = 'w0' }
        Same (Get-Failure { & $seams.Fault @{ method = 'POST'; path = "$w0/revisions/$w0Rev/deactivate?api-version=$api" } }) 's8_campaign_seam_refused: fault' 'an action no fault lists'
        Same (& $seams.Fault @{ method = 'POST'; path = $restart }).StatusCode 202 'a listed action still goes'
    } finally { $faults.Insert($at, 'scale-zero-one', $saved) }
    Same (@($faults.Keys) -join ',') 'revision-restart,replica-deletion,emptydir-loss,scale-zero-one' 'the fault table is restored'
    Same (@($world.Requests | Where-Object { $_.method -ceq 'POST' } | ForEach-Object { $_.path }) -join '|') $restart 'only the listed action was sent'
}
function Test-SeamsConsole {
    # 12. ReadConsole: one of the campaign's fixed reads, sent as its plan-form URL with only the timespan filled in;
    # the rows of its one table, each a dictionary of the projected columns; the query and response retained.
    $channel = New-Channel
    $retention = New-Retention
    $seams = New-Seams (New-RunTransport (New-World)) $channel $retention
    $pair = @($markers.refusal, $markers.witness)
    $query = Get-VLiteS8CampaignConsoleQuery $w0Name $pair
    $answer = New-ConsoleAnswer @((New-ConsoleRow '2026-12-05T10:00:20.1234567Z' $lineClaimed), (New-ConsoleRow '2026-12-05T10:00:10Z' $lineMissing $w0Rep1))
    $channel.Queue.Enqueue($answer)
    $read = & $seams.ReadConsole @{ app = $w0Name; query = $query; notBeforeUtc = $notBefore }
    Same (Get-Keys $read) 'evidence,rows' 'a console read'
    Assert ($read.rows -is [array] -and @($read.rows).Count -eq 2) 'its two rows, as an array'
    Same (Get-Keys $read.rows[0]) 'ContainerAppName,ContainerGroupName,Log,RevisionName,TimeGenerated,_ResourceId' 'each row the projected columns'
    Same (@($read.rows[0].Keys) -join ',') ($script:VLiteS8CampaignConsoleColumns -join ',') 'in the projection''s order'
    Same "$($read.rows[0]['TimeGenerated'])|$($read.rows[0]['Log'])|$($read.rows[0]['ContainerGroupName'])" "2026-12-05T10:00:20.1234567Z|$lineClaimed|$w0Rep2" 'the cells as the workspace sent them'
    Same "$($read.rows[1]['ContainerGroupName'])|$($read.rows[1]['_ResourceId'])" "$w0Rep1|$($script:VLiteS8EnvironmentId)" 'the second row, in the workspace''s order'
    $timespan = '2026-12-05T09:55:00Z/2026-12-05T10:00:30Z'
    Same ($channel.Urls -join '|') (Get-VLiteS8LogUrl $workspace $query $timespan) 'one GET: the query over the skew-widened window to the clock'
    $urls = Get-VLiteS8CampaignConsoleQueryUrls $plan
    $filled = ConvertTo-VLiteS8PercentEncoded $timespan
    Same $channel.Urls[0] ($urls[0].Replace($script:VLiteS8TimespanPlaceholder, $filled)) 'the plan''s URL with only its timespan filled in'
    Same (Get-Evidence $read) "$(Get-Ref (Get-Utf8 $query) 'text/plain')|$(Get-Ref $answer.Body 'application/json')" 'its query, then its response''s exact bytes'
    Same (Get-Published) "$(Get-ObjectName (Get-Utf8 $query)) text/plain|$(Get-ObjectName $answer.Body) application/json" 'both retained, the query first'
    $channel.Queue.Enqueue($answer)
    $lines = (Read-VLiteS8CampaignConsole $seams $w0Name $pair $notBefore $identity).lines
    Same (@($lines | ForEach-Object { "$($_.kind):$($_.code):$($_.replica)" }) -join ',') "refusal:writer_authority_missing:$w0Rep1,refusal:writer_authority_claimed:$w0Rep2" 'S2''s reader takes them, in time order'

    # Each fixed read is admitted as its own plan URL; any other (app, markers) pair is refused before any GET.
    $index = 0
    foreach ($fixed in @(@($markers.refusal, $markers.witness), @(, $markers.witness), @(, $markers.admission))) {
        $channel.Urls.Clear()
        $channel.Queue.Enqueue((New-ConsoleAnswer @()))
        $read = & $seams.ReadConsole @{ app = $w0Name; query = (Get-VLiteS8CampaignConsoleQuery $w0Name $fixed); notBeforeUtc = $notBefore }
        Assert ($read.rows -is [array] -and @($read.rows).Count -eq 0) "fixed read $index answers an empty array"
        Same ($channel.Urls -join '|') ($urls[$index].Replace($script:VLiteS8TimespanPlaceholder, $filled)) "fixed read $index is its plan URL"
        $index++
    }
    $channel.Urls.Clear()
    $kept = $script:Published.Count
    $foreignApp = 'vha-s8-ffffffffffff-w0'
    foreach ($case in @(
            @('console app', 'gw', @{ app = $gwName; query = (Get-VLiteS8CampaignConsoleQuery $gwName $pair); notBeforeUtc = $notBefore }),
            @('console app', 'the driver', @{ app = "vha-s8-$runId-drv"; query = $query; notBeforeUtc = $notBefore }),
            @('console app', 'another run''s w0', @{ app = $foreignApp; query = (Get-VLiteS8CampaignConsoleQuery $foreignApp $pair); notBeforeUtc = $notBefore }),
            @('console app', 'an app array', @{ app = @($w0Name); query = $query; notBeforeUtc = $notBefore }),
            @('console app', 'no app', @{ app = $null; query = $query; notBeforeUtc = $notBefore }),
            @('console query', 'the markers in the other order', @{ app = $w0Name; query = (Get-VLiteS8CampaignConsoleQuery $w0Name @($markers.witness, $markers.refusal)); notBeforeUtc = $notBefore }),
            @('console query', 'refusals alone', @{ app = $w0Name; query = (Get-VLiteS8CampaignConsoleQuery $w0Name @(, $markers.refusal)); notBeforeUtc = $notBefore }),
            @('console query', 'all three markers', @{ app = $w0Name; query = (Get-VLiteS8CampaignConsoleQuery $w0Name @($markers.refusal, $markers.witness, $markers.admission)); notBeforeUtc = $notBefore }),
            @('console query', 'the log channel''s witness query', @{ app = $w0Name; query = (Get-VLiteS8WitnessConsoleQuery $w0Name); notBeforeUtc = $notBefore }),
            @('console query', 'an extended query', @{ app = $w0Name; query = "$query | take 1"; notBeforeUtc = $notBefore }),
            @('console query', 'a query array', @{ app = $w0Name; query = @($query); notBeforeUtc = $notBefore }),
            @('console query', 'no query', @{ app = $w0Name; query = $null; notBeforeUtc = $notBefore }),
            @('console not-before', 'a local time', @{ app = $w0Name; query = $query; notBeforeUtc = [DateTime]::new(2026, 12, 5, 10, 0, 0, [DateTimeKind]::Local) }),
            @('console not-before', 'an unspecified time', @{ app = $w0Name; query = $query; notBeforeUtc = [DateTime]::new(2026, 12, 5, 10, 0, 0) }),
            @('console not-before', 'an offset time', @{ app = $w0Name; query = $query; notBeforeUtc = [DateTimeOffset]::new(2026, 12, 5, 11, 0, 0, [TimeSpan]::FromHours(1)) }),
            @('console not-before', 'a time string', @{ app = $w0Name; query = $query; notBeforeUtc = '2026-12-05T10:00:00Z' }),
            @('console not-before', 'no time', @{ app = $w0Name; query = $query; notBeforeUtc = $null }),
            @('request', 'an extra field', @{ app = $w0Name; query = $query; notBeforeUtc = $notBefore; url = 'x' }),
            @('request', 'no time field', @{ app = $w0Name; query = $query }),
            @('request', 'a field''s case', @{ App = $w0Name; query = $query; notBeforeUtc = $notBefore }))) {
        Same (Get-Failure { & $seams.ReadConsole $case[2] }) "s8_campaign_seam_refused: $($case[0])" "ReadConsole refuses $($case[1])"
    }
    Same "$($channel.Urls.Count) $($script:Published.Count)" "0 $kept" 'a refused read sends and retains nothing'
    $channel.Queue.Enqueue((New-ConsoleAnswer @()))
    $read = & $seams.ReadConsole @{ app = $w0Name; query = $query; notBeforeUtc = [DateTime]::new(2026, 12, 5, 10, 0, 0, [DateTimeKind]::Utc) }
    Same "$(@($read.rows).Count) $($channel.Urls -join '|')" "0 $($urls[0].Replace($script:VLiteS8TimespanPlaceholder, $filled))" 'a UTC DateTime is a not-before too'

    # No answer, a 408, a 429 or a 5xx is tried again, 15 seconds apart, three GETs in all, each over a window that
    # ends at its own clock.
    $channel.Urls.Clear(); $channel.Sleeps.Clear()
    $channel.Default = $null
    foreach ($item in @('response body not read before its deadline', (New-ConsoleAnswer @() -Status 429), (New-ConsoleAnswer @(, (New-ConsoleRow '2026-12-05T10:00:20Z' $lineClaimed))))) {
        $channel.Queue.Enqueue($item)
    }
    $channel.Now = [DateTime]::new(2026, 12, 5, 10, 0, 30, [DateTimeKind]::Utc)
    $read = & $seams.ReadConsole @{ app = $w0Name; query = $query; notBeforeUtc = $notBefore }
    Assert ($read.rows -is [array] -and @($read.rows).Count -eq 1 -and $read.rows[0] -is [Collections.IDictionary]) 'one row is an array of one dictionary'
    Same "$($channel.Urls.Count) $($channel.Sleeps -join ',')" '3 15,15' 'no answer, then a 429, then rows: three GETs, 15 seconds apart'
    $ends = @(foreach ($end in @('10:00:30', '10:00:45', '10:01:00')) { ConvertTo-VLiteS8PercentEncoded "2026-12-05T09:55:00Z/2026-12-05T$($end)Z" })
    Same (@($channel.Urls | ForEach-Object { $_.Substring($_.LastIndexOf('&timespan=') + 10) }) -join ',') ($ends -join ',') 'each GET''s window ends at its own clock'
    $channel.Urls.Clear(); $channel.Sleeps.Clear()
    foreach ($item in @((New-ConsoleAnswer @() -Status 408), (New-ConsoleAnswer @() -Status 500), $null)) { $channel.Queue.Enqueue($item) }
    Same (Get-Failure { & $seams.ReadConsole @{ app = $w0Name; query = $query; notBeforeUtc = $notBefore } }) 's8_campaign_seam_refused: console unanswered' 'three GETs without an answer'
    Same "$($channel.Urls.Count) $($channel.Sleeps -join ',')" '3 15,15' 'three GETs, 15 seconds apart, and no fourth'
    $channel.Urls.Clear()
    foreach ($item in @((New-ConsoleAnswer @() -Status 599), (New-ConsoleAnswer @()))) { $channel.Queue.Enqueue($item) }
    Same "$(@((& $seams.ReadConsole @{ app = $w0Name; query = $query; notBeforeUtc = $notBefore }).rows).Count) $($channel.Urls.Count)" '0 2' 'a 599 is tried again'
    foreach ($status in @(400, 403, 404, 499, 600)) {
        $channel.Urls.Clear()
        $channel.Queue.Enqueue((New-ConsoleAnswer @() -Status $status))
        Same (Get-Failure { & $seams.ReadConsole @{ app = $w0Name; query = $query; notBeforeUtc = $notBefore } }) 's8_campaign_seam_refused: console status' "a $status"
        Same $channel.Urls.Count 1 "a $status is not tried again"
    }
    foreach ($refusal in @('s8_log_refused: url', 's8_go_refused: live: no candidate')) {
        $channel.Urls.Clear()
        $channel.Queue.Enqueue($refusal)
        Same (Get-Failure { & $seams.ReadConsole @{ app = $w0Name; query = $query; notBeforeUtc = $notBefore } }) 's8_campaign_seam_refused: console sender' "the sender's $refusal"
        Same $channel.Urls.Count 1 "the sender's $refusal is not tried again"
    }
    $empty = Get-Text (New-ConsoleAnswer @()).Body
    $shuffled = @(@('TimeGenerated', 'datetime'), @('RevisionName', 'string'), @('ContainerAppName', 'string'), @('ContainerGroupName', 'string'), @('Log', 'string'), @('_ResourceId', 'string'))
    $typed = @(, @('TimeGenerated', 'string')) + @($consoleColumns | Select-Object -Skip 1)
    foreach ($case in @(
            @('a string status', @{ StatusCode = '200'; Body = $answer.Body }), @('a string body', @{ StatusCode = 200; Body = 'text' }), @('a number', 7),
            @('columns out of order', (New-ConsoleAnswer @() $shuffled)), @('a TimeGenerated of type string', (New-ConsoleAnswer @() $typed)),
            @('a seventh column', (New-ConsoleAnswer @() (@($consoleColumns) + @(, @('Stream', 'string'))))),
            @('five columns', (New-ConsoleAnswer @() @($consoleColumns | Select-Object -First 5))),
            @('a five-cell row', (New-ConsoleAnswer @(, @('2026-12-05T10:00:20Z', $w0Name, $w0Rev, $w0Rep2, $lineClaimed)))),
            @('a row that is not an array', @{ StatusCode = 200; Body = (Get-Utf8 $empty.Replace('"rows":[]', '"rows":["x"]')) }),
            @('a PartialError', (New-ConsoleAnswer @() -Extra ',"error":{"code":"PartialError","message":"fixture"}')),
            @('a body that is not JSON', @{ StatusCode = 200; Body = (Get-Utf8 'not json') }))) {
        $channel.Urls.Clear()
        $channel.Queue.Enqueue($case[1])
        Same (Get-Failure { & $seams.ReadConsole @{ app = $w0Name; query = $query; notBeforeUtc = $notBefore } }) 's8_campaign_seam_refused: console response' "a response with $($case[0])"
        Same $channel.Urls.Count 1 "a response with $($case[0]) is not tried again"
    }

    # The window needs the channel's UTC clock, past the window's start; neither sends anything.
    $channel.Urls.Clear()
    $clock = $channel.Channel.Clock
    try {
        $channel.Channel.Clock = { [DateTime]::new(2026, 12, 5, 10, 0, 30, [DateTimeKind]::Local) }
        Same (Get-Failure { & $seams.ReadConsole @{ app = $w0Name; query = $query; notBeforeUtc = $notBefore } }) 's8_campaign_seam_refused: console clock' 'a local clock'
    } finally { $channel.Channel.Clock = $clock }
    $late = [DateTimeOffset]::new(2026, 12, 5, 11, 0, 0, [TimeSpan]::Zero)
    Same (Get-Failure { & $seams.ReadConsole @{ app = $w0Name; query = $query; notBeforeUtc = $late } }) 's8_campaign_seam_refused: console clock' 'a not-before past the clock'
    Same $channel.Urls.Count 0 'a clock refusal sends nothing'
    # The query is retained before the first GET: a retention that refuses stops the read.
    $channel = New-Channel
    $seams = New-Seams (New-RunTransport (New-World)) $channel (New-Retention)
    $channel.Queue.Enqueue((New-ConsoleAnswer @()))
    $script:PublishThrows = $true
    Same (Get-Failure { & $seams.ReadConsole @{ app = $w0Name; query = $query; notBeforeUtc = $notBefore } }) 's8_campaign_seam_refused: retention' 'a read whose retention refuses'
    Same $channel.Urls.Count 0 'it sent nothing'
    $script:PublishThrows = $false

    # Drift: with a gw read on the list, gw's query is gw's alone.
    $fixedReads = $script:VLiteS8CampaignConsoleReads
    try {
        $script:VLiteS8CampaignConsoleReads = @($fixedReads) + @(, @('gw', @('witness')))
        $channel = New-Channel
        $seams = New-Seams (New-RunTransport (New-World)) $channel (New-Retention)
        $gwQuery = Get-VLiteS8CampaignConsoleQuery $gwName @(, $markers.witness)
        Same (Get-Failure { & $seams.ReadConsole @{ app = $w0Name; query = $gwQuery; notBeforeUtc = $notBefore } }) 's8_campaign_seam_refused: console query' 'gw''s read under w0'
        Same $channel.Urls.Count 0 'it sent nothing'
        $channel.Queue.Enqueue((New-ConsoleAnswer @()))
        Same (@((& $seams.ReadConsole @{ app = $gwName; query = $gwQuery; notBeforeUtc = $notBefore }).rows).Count) 0 'gw''s read under gw'
        Same ((Get-VLiteS8CampaignConsoleQueryUrls $plan).Count) 10 'four w0-side URLs, then the six step-refusal reads'
    } finally { $script:VLiteS8CampaignConsoleReads = $fixedReads }
    Same ((Get-VLiteS8CampaignConsoleQueryUrls $plan).Count) 9 'the fixed list is restored'
}

function Test-SeamsClock {
    # 13. Clock is the channel's UTC clock as a DateTimeOffset; Sleep is the channel's, for 1 to 3600 whole seconds.
    $channel = New-Channel
    $seams = New-Seams (New-RunTransport (New-World)) $channel (New-Retention)
    $now = & $seams.Clock
    Assert ($now -is [DateTimeOffset]) 'Clock answers a DateTimeOffset'
    Same "$($now.UtcTicks) $($now.Offset.Ticks)" "$($channel.Now.Ticks) 0" 'the channel''s clock, in UTC'
    foreach ($seconds in @(1, 10, [long]30, 3600)) { & $seams.Sleep $seconds }
    Same ($channel.Sleeps -join ',') '1,10,30,3600' 'each sleep is the channel''s'
    Same (& $seams.Clock).UtcTicks $channel.Now.Ticks 'the clock moves with the channel'
    foreach ($bad in @(0, -1, 3601, [long]86400, '10', 1.5, $null, @(10))) {
        Same (Get-Failure { & $seams.Sleep $bad }) 's8_campaign_seam_refused: sleep' "Sleep refuses $bad"
    }
    Same ($channel.Sleeps -join ',') '1,10,30,3600' 'a refused sleep sleeps nothing'
    $clock = $channel.Channel.Clock
    try {
        foreach ($case in @(@('a local time', { [DateTime]::new(2026, 12, 5, 10, 0, 30, [DateTimeKind]::Local) }), @('an unspecified time', { [DateTime]::new(2026, 12, 5, 10, 0, 30) }),
                @('a string', { '2026-12-05T10:00:30Z' }), @('nothing', { $null }), @('a DateTimeOffset', { [DateTimeOffset]::new(2026, 12, 5, 10, 0, 30, [TimeSpan]::Zero) }))) {
            $channel.Channel.Clock = $case[1]
            Same (Get-Failure { & $seams.Clock }) 's8_campaign_seam_refused: clock' "Clock refuses $($case[0])"
        }
    } finally { $channel.Channel.Clock = $clock }
}
function Test-SeamsCampaign {
    # 14. S2's S8-01 repetition (Invoke-VLiteS8CampaignFault) end to end through these seams, Run's real transport on a
    # fake ARM and a fake log channel: PENDING, with only its revision actions POSTed and only lists read.
    foreach ($fault in @('revision-restart', 'scale-zero-one')) {
        $world = New-World
        $actions = @($script:VLiteS8PlatformFaults[$fault]).Count
        $before = New-Answer 200 (New-ReplicasBody @(, @($w0Rep1, 'c1', 'false')))
        $between = New-Answer 200 '{"value":[]}'
        $after = New-Answer 200 (New-ReplicasBody @(, @($w0Rep2, 'c2', 'false')))
        $world.Answers["GET $w0/revisions?api-version=$api"] = (New-Answer 200 (New-RevisionsBody @(, @($w0Rev, 'true', $image))))
        $world.Answers["GET $gw/revisions?api-version=$api"] = (New-Answer 200 (New-RevisionsBody @(, @($gwRev, 'true', $image))))
        $world.Answers["GET $w0/revisions/$w0Rev/replicas?api-version=$api"] = {
            $posts = @($world.Requests | Where-Object { [string]::Equals($_.method, 'POST', [StringComparison]::Ordinal) }).Count
            if ($posts -eq 0) { return $before }
            if ($posts -lt $actions) { return $between }
            return $after
        }.GetNewClosure()
        $world.Answers["GET $gw/revisions/$gwRev/replicas?api-version=$api"] = (New-Answer 200 (New-ReplicasBody @(, @($gwRep1, 'g1', 'true'))))
        $expected = @(foreach ($verb in $script:VLiteS8PlatformFaults[$fault]) { "POST $w0/revisions/$w0Rev/$($verb)?api-version=$api" })
        foreach ($post in $expected) { $world.Answers[$post] = (New-Answer 202 '') }
        $channel = New-Channel
        # A line arrives at its TimeGenerated (S2's own fixture's rule): the restarted writer's refusal, 20 seconds after
        # the fault, more than U after it, from a replica the read before the fault didn't list.
        $lineAt = [DateTime]::new(2026, 12, 5, 10, 0, 50, [DateTimeKind]::Utc)
        $withLine = New-ConsoleAnswer @(, (New-ConsoleRow '2026-12-05T10:00:50Z' $lineClaimed $w0Rep2))
        $noLine = New-ConsoleAnswer @()
        $channel.Default = { if ($channel.Now -ge $lineAt) { return $withLine }; return $noLine }.GetNewClosure()
        $seams = New-Seams (New-RunTransport $world) $channel (New-Retention)
        $context = [ordered]@{ plan = $plan; identity = $identity; notBeforeUtc = '2026-12-05T09:00:00Z'; suffixState = 'suffix evidence pending'; servingAttempt = $null }
        $repetition = Invoke-VLiteS8CampaignFault $context $seams $fault
        Same "$($repetition.status): $($repetition.reason)" 'PENDING: the restarted writer refused writer_authority_claimed; the bootstrap stays Pending (33(b), 33(d))' "$fault ends Pending through the seams"
        Same (@($world.Requests | Where-Object { $_.method -ceq 'POST' } | ForEach-Object { "$($_.method) $($_.path)" }) -join '|') ($expected -join '|') "$fault POSTs exactly its revision actions"
        Same ($repetition.responses -join ',') (@($expected | ForEach-Object { '202' }) -join ',') "$fault records each status"
        Same "$($repetition.revision) $($repetition.refusal.code) $($repetition.refusal.replica)" "$w0Rev writer_authority_claimed $w0Rep2" "$fault's refusal"
        Same "$($repetition.gw.revision) $(@($repetition.gw.replicas | ForEach-Object { $_.name }) -join ',')" "$gwRev $gwRep1" "$fault records gw"
        # S8-01's console reads by their own references, not the row's total: S2's row also keeps its ARM exchanges'
        # evidence (commit B) and may keep more on its stop paths. Two reads of the plan's first query, 30 seconds apart,
        # each its query and then its deciding answer: none before the line arrived, then the refusal line.
        $consoleQuery = Get-Ref ([Text.Encoding]::UTF8.GetBytes((Get-VLiteS8CampaignConsoleQuery $w0Name @($markers.refusal, $markers.witness)))) 'text/plain'
        $consoleRefs = @($consoleQuery, (Get-Ref $noLine.Body 'application/json'), (Get-Ref $withLine.Body 'application/json'))
        $kept = @(@($repetition.evidence) | ForEach-Object { "$($_.media_type) $($_.raw_sha256) $($_.byte_length)" } | Where-Object { [Array]::IndexOf([string[]]$consoleRefs, $_) -ge 0 })
        Same "$($kept -join '|') $($channel.Urls.Count) $($channel.Sleeps -join ',')" "$($consoleRefs[0])|$($consoleRefs[1])|$($consoleRefs[0])|$($consoleRefs[2]) 2 10,10,10" "$fault keeps both console reads' queries and responses, 30 seconds apart"
        $reads = @($world.Requests | Where-Object { $_.method -ceq 'GET' } | ForEach-Object { $_.path })
        Same (@($reads | Where-Object { $_ -cnotmatch '/revisions(?:/[^/?]+/replicas)?\?api-version=' }).Count) 0 "$fault reads only revisions and replicas lists"
        $template = (Get-VLiteS8CampaignConsoleQueryUrls $plan)[0].Replace($script:VLiteS8TimespanPlaceholder, '')
        Same (@($channel.Urls | Where-Object { -not $_.StartsWith($template, [StringComparison]::Ordinal) }).Count) 0 "$fault's console reads are the plan's first URL"
        Assert ($channel.Urls.Count -ge 1) "$fault read the console"
    }
}

# The review of 429b05ff's F1: the failures below a seam, each a scriptblock that throws as that layer does, with the
# live senders' own texts (New-VLiteS8ArmSender, New-VLiteS8LogSender, New-VLiteS8LiveGoCheck, Invoke-VLiteS8Arm). A
# refusal kind is a layer that refuses, or fails, before anything is sent; a no-answer kind is an exchange whose answer
# was lost or can't be read. F1's tightening adds the load failures: I/O types, but they fail before any send.
$refusalKinds = @(
    @('the go', { throw 's8_go_refused: live: the executing checkout''s HEAD is not the candidate' }),
    @('a read-and-delete sender''s gate', { throw 's8_arm_refused: a read-and-delete sender sends no POST' }),
    @('Invoke-VLiteS8Arm''s POST gate', { throw 'unsupported ARM method: a POST only starts a job or takes a Run fault app''s revision action' }),
    @('the ARM token', { throw 'no ARM token for the S8 subscription' }),
    @('the log channel''s URL gate', { throw 's8_log_refused: url' }),
    @('another error', { throw [InvalidOperationException]::new('fixture: an unexpected failure') }),
    @('a .NET call that refuses its URI', { $null = [Uri]::new('http://') }),
    @('an HTTP failure inside an AggregateException, which is not unwrapped', { throw [AggregateException]::new([Net.Http.HttpRequestException]::new('fixture: no route')) }),
    @('a message that names a no-answer type', { throw 'System.IO.IOException: fixture' }),
    @('the deadline''s text in another case', { throw 'Response body not read before its deadline' }),
    @('a malformed answer''s text in another case', { throw 'Malformed ARM response' }),
    @('a file that is not found', { throw [IO.FileNotFoundException]::new('fixture: System.Net.Http') }),
    @('an assembly that does not load', { throw [IO.FileLoadException]::new('fixture: System.Net.Http') }),
    @('an absent assembly loaded by a .NET call', { $null = [Reflection.Assembly]::Load('VLite.S8.Fixture.Absent') }),
    @('a type derived from FileNotFoundException', { throw (New-Object VLiteS8SeamsFixtureFileNotFound 'fixture: derived') }),
    @('a type derived from FileLoadException', { throw (New-Object VLiteS8SeamsFixtureFileLoad 'fixture: derived') }),
    @('a file that is not found, with a malformed answer''s text', { throw [IO.FileNotFoundException]::new('malformed ARM response') }),
    @('an assembly that does not load, with the deadline''s text', { throw [IO.FileLoadException]::new('response body not read before its deadline') }),
    @('Add-Type of an absent assembly', { Add-Type -AssemblyName 'VLite.S8.Fixture.Absent' }),
    # S1 and S3 (the review of 3d2231a7): the unusable answers' and the deadline's texts match ordinally, so another case or
    # an ignorable character (a soft hyphen, a zero-width no-break space, a NUL, a zero-width space) is not one of them.
    @('an oversized answer''s text in another case', { throw 'Oversized ARM response' }),
    @('the deadline''s text with a soft hyphen', { throw ('response body not read before its deadline' + [char]0x00AD) }),
    @('the deadline''s text with a zero-width no-break space', { throw ('response body not read before its deadline' + [char]0xFEFF) }),
    @('the deadline''s text with a NUL', { throw ('response body not read before its deadline' + [char]0x0000) }),
    @('the deadline''s text with a zero-width space', { throw ('response body not read before its deadline' + [char]0x200B) }),
    @('a malformed answer''s text with a soft hyphen', { throw ('malformed ARM response' + [char]0x00AD) }),
    @('an oversized ARM answer''s text with a soft hyphen', { throw ('oversized ARM response' + [char]0x00AD) }),
    @('an oversized log answer''s text with a soft hyphen', { throw ('s8_log_refused: oversized' + [char]0x00AD) }))
$noAnswerKinds = @(
    # The third field: the class the transport records when it sends such a GET again (M9 (B), batch 74), or $null for an
    # answer that came but can't be used, which it never sends again.
    @('a body past its deadline', { throw 'response body not read before its deadline' }, 'body deadline'),
    @('an HTTP failure', { throw [Net.Http.HttpRequestException]::new('fixture: no route') }, 'HttpRequestException'),
    @('an HTTP failure from a .NET call', { $null = [Threading.Tasks.Task]::FromException([Net.Http.HttpRequestException]::new('fixture: no route')).GetAwaiter().GetResult() }, 'HttpRequestException'),
    @('an I/O failure from a .NET call', { $null = [Threading.Tasks.Task]::FromException([IO.IOException]::new('fixture: reset')).GetAwaiter().GetResult() }, 'IOException'),
    @('a stream that ended early, a kind of I/O failure', { throw [IO.EndOfStreamException]::new('fixture: ended') }, 'IOException'),
    @('a timeout', { $source = [Threading.CancellationTokenSource]::new(); $source.Cancel(); $null = [Threading.Tasks.Task]::Delay(60000, $source.Token).GetAwaiter().GetResult() }, 'OperationCanceledException'),
    @('a cancellation', { throw [OperationCanceledException]::new('fixture: cancelled') }, 'OperationCanceledException'),
    @('a malformed answer', { throw 'malformed ARM response' }, $null),
    @('an undecodable answer', { throw 'ARM response is not valid UTF-8' }, $null),
    # S1: an answer past its size cap was sent and answered, but can't be used: no answer, never a refusal.
    @('an oversized ARM answer', { throw 'oversized ARM response' }, $null),
    @('an oversized log answer', { throw 's8_log_refused: oversized' }, $null))
function New-RefusalRequest([string]$Job, [string]$Exec, $Query = $null, $When = $notBefore) {
    # A step-refusal read as S2's driver sends it: S2's query for the job and execution, unless one is given.
    if ($null -eq $Query) { $Query = Get-VLiteS8CampaignStepRefusalQuery $Job $Exec }
    return @{ job = $Job; execution = $Exec; query = $Query; notBeforeUtc = $When }
}

function Test-SeamsReviewFixes {
    # 15. The review of 429b05ff. F1 (MEDIUM, the coordinator's ruling): fail closed. A failure below a seam is no
    # answer only when its answer was lost or can't be read (Test-VLiteS8CampaignSeamNoAnswer); any other refuses as
    # one fixed refusal, and a refusal sends nothing and keeps only the intent retained before it. F2: a row must be an
    # array, and every ARM seam retains its intent before it sends. F3: a request's fields are its dictionary's own keys.
    # Each case runs even after another fails, so a red run names every failing one.
    $failures = [Collections.Generic.List[string]]::new()
    $cases = [ordered]@{}
    $listPath = "$w0/revisions?api-version=$api"
    $appPath = "$($w0)?api-version=$api"
    $replicasPath = "$w0/revisions/$w0Rev/replicas?api-version=$api"
    $restart = "$w0/revisions/$w0Rev/restart?api-version=$api"
    $w0Pair = @($markers.refusal, $markers.witness)
    # Each ARM seam's call: its method and path, and whether it needs w0's revisions list read first.
    $calls = @(
        @('ArmGet''s revisions read', 'GET', $listPath, { param($s) & $s.ArmGet @{ kind = 'revisions'; role = 'w0' } }, $false),
        @('ArmGet''s app read', 'GET', $appPath, { param($s) & $s.ArmGet @{ kind = 'app'; role = 'w0' } }, $false),
        @('ReadReplicas', 'GET', $replicasPath, { param($s) & $s.ReadReplicas @{ role = 'w0'; revision = $w0Rev } }, $true),
        @('Fault', 'POST', $restart, { param($s) & $s.Fault @{ method = 'POST'; path = $restart } }, $true),
        @('ArmGet''s executions read', 'GET', $work0Executions, { param($s) & $s.ArmGet @{ kind = 'executions'; job = $work0 } }, $false))
    # A fake ARM that answers all five, fresh seams over it and a fresh retention, and what that retention kept.
    $newArm = {
        param([bool]$List)
        $world = New-World
        $world.Answers["GET $listPath"] = (New-Answer 200 (New-RevisionsBody @(, @($w0Rev, 'true', $image))))
        $world.Answers["GET $appPath"] = (New-Answer 200 ('{"id":"' + $w0 + '","name":"' + $w0Name + '","properties":{}}'))
        $world.Answers["GET $replicasPath"] = (New-Answer 200 '{"value":[]}')
        $world.Answers["POST $restart"] = (New-Answer 202 '')
        $world.Answers["GET $work0Executions"] = (New-Answer 200 '{"value":[]}')
        $channel = New-Channel
        $seams = New-Seams (New-RunTransport $world) $channel (New-Retention)
        if ($List) { $null = & $seams.ArmGet @{ kind = 'revisions'; role = 'w0' } }
        return @{ World = $world; Channel = $channel; Seams = $seams; Kept = $script:Published.Count }
    }
    $cases['F1: a refusal below an ARM seam throws arm sender, sends nothing, and keeps its intent alone'] = {
        foreach ($call in $calls) {
            foreach ($kind in $refusalKinds) {
                $arm = & $newArm $call[4]
                $sent = $arm.World.Requests.Count
                $tries = $arm.World.Calls
                $arm.World.Refuse = $kind[1]
                Same (Get-Failure { & $call[3] $arm.Seams }) 's8_campaign_seam_refused: arm sender' "$($call[0]) when $($kind[0])"
                Same "$($arm.World.Requests.Count - $sent) $(Get-Published $arm.Kept)" "0 $(Get-ObjectName (Get-IntentBytes $call[1] $call[2])) application/json" "$($call[0]) when $($kind[0]): nothing sent, its intent alone kept"
                # M9 (B), batch 74: no refusal is a GET with no answer, so the transport tries it once and never sends it again.
                Same "$($arm.World.Calls - $tries) [$(Get-Resent $arm.World)]" '1 []' "$($call[0]) when $($kind[0]): tried once, and not in the transport's record"
            }
        }
    }
    $cases['F1: a lost or unreadable answer to an ARM seam is no status, with its intent''s evidence, after one request, or 7 for a GET the transport sends again'] = {
        foreach ($call in $calls) {
            foreach ($kind in $noAnswerKinds) {
                $arm = & $newArm $call[4]
                $sent = $arm.World.Requests.Count
                $arm.World.Throw = $kind[1]
                $read = & $call[3] $arm.Seams
                Same "$(Get-Keys $read) $(Get-Evidence $read)" "evidence $(Get-RequestRef $call[1] $call[2])" "$($call[0]) when $($kind[0])"
                # M9 (B), batch 74: the transport sends a GET with no answer again 6 times, 10 seconds apart, recorded with its
                # class; a POST, and an answer that came but can't be used, are sent once.
                $want = if ($call[1] -ceq 'GET' -and $null -ne $kind[2]) { "7 [$(Get-ResentWant 'no-answer' $call[2] $kind[2])] 10,10,10,10,10,10" } else { '1 [] ' }
                Same "$($arm.World.Requests.Count - $sent) [$(Get-Resent $arm.World)] $($arm.World.Sleeps -join ',')" $want "$($call[0]) when $($kind[0]): its sends, the transport's re-sends and their waits"
            }
        }
    }
    $cases['F1: the real transport''s malformed and undecodable answers are no answer'] = {
        foreach ($call in $calls) {
            foreach ($answer in @(@('malformed', { 'not an answer' }), @('undecodable', (New-Answer 200 ('{"value":[]}' + [string][char]0xD800))))) {
                $arm = & $newArm $call[4]
                $arm.World.Answers["$($call[1]) $($call[2])"] = $answer[1]
                $sent = $arm.World.Requests.Count
                $read = & $call[3] $arm.Seams
                Same "$(Get-Keys $read) $(Get-Evidence $read) $($arm.World.Requests.Count - $sent)" "evidence $(Get-RequestRef $call[1] $call[2]) 1" "$($call[0]) with a $($answer[0]) answer"
            }
        }
    }
    $cases['F1: a fault refused before sending keeps an intent that never says it was sent'] = {
        $arm = & $newArm $true
        $arm.World.Refuse = { throw 's8_go_refused: live: no candidate' }
        Same (Get-Failure { & $arm.Seams.Fault @{ method = 'POST'; path = $restart } }) 's8_campaign_seam_refused: arm sender' 'a fault the go refuses'
        Same (@($arm.World.Requests | Where-Object { $_.method -ceq 'POST' }).Count) 0 'no POST was sent'
        Same "$($script:Published.Count - $arm.Kept) $(Get-Text $script:Published[$arm.Kept].bytes)" ('1 {"intent":{"method":"POST","path":' + (ConvertTo-JsonText $restart) + '}}') 'its one record is the intent alone'
    }
    $cases['S1: a fault whose answered POST''s response is not retained stops saying it was sent, with its status'] = {
        $arm = & $newArm $true
        # The retention refuses from the POST's answer on: the intent before it is kept, the response after it is not.
        $arm.World.Answers["POST $restart"] = { $script:PublishThrows = $true; return (New-Answer 202 '') }
        $failure = ''
        try { $failure = Get-Failure { & $arm.Seams.Fault @{ method = 'POST'; path = $restart } } }
        finally { $script:PublishThrows = $false }
        Same $failure 's8_campaign_seam_stopped: the POST was sent and answered 202, but its response was not retained' 'the stop names the sent POST and its status'
        Same (@($arm.World.Requests | Where-Object { $_.method -ceq 'POST' }).Count) 1 'the POST was sent'
        Same "$($script:Published.Count - $arm.Kept) $(Get-Text $script:Published[$arm.Kept].bytes)" ('1 {"intent":{"method":"POST","path":' + (ConvertTo-JsonText $restart) + '}}') 'only its intent was retained'
    }
    $cases['F1: ReadConsole refuses each refusal kind at once and tries each no-answer kind again, in both forms'] = {
        $forms = @(
            @('a w0 read', @{ app = $w0Name; query = (Get-VLiteS8CampaignConsoleQuery $w0Name $w0Pair); notBeforeUtc = $notBefore }, (New-ConsoleAnswer @())),
            @('a step-refusal read', (New-RefusalRequest $xfer0 $execution), (New-ConsoleAnswer @() $refusalColumns)))
        foreach ($form in $forms) {
            $channel = New-Channel
            $seams = New-Seams (New-RunTransport (New-World)) $channel (New-Retention)
            foreach ($kind in $refusalKinds) {
                $channel.Urls.Clear(); $channel.Sleeps.Clear(); $channel.Queue.Clear()
                $channel.Queue.Enqueue($kind[1]); $channel.Queue.Enqueue($form[2])
                Same (Get-Failure { & $seams.ReadConsole $form[1] }) 's8_campaign_seam_refused: console sender' "$($form[0]) when $($kind[0])"
                Same "$($channel.Urls.Count) $($channel.Sleeps.Count)" '1 0' "$($form[0]) when $($kind[0]) is not tried again"
            }
            foreach ($kind in $noAnswerKinds) {
                $channel.Urls.Clear(); $channel.Sleeps.Clear(); $channel.Queue.Clear()
                $channel.Queue.Enqueue($kind[1]); $channel.Queue.Enqueue($form[2])
                $read = & $seams.ReadConsole $form[1]
                Same "$(@($read.rows).Count) $($channel.Urls.Count) $($channel.Sleeps -join ',')" '0 2 15' "$($form[0]) when $($kind[0]) is tried again"
            }
        }
    }
    $cases['F2: a row that is an object of six members, not an array, refuses in both forms'] = {
        $channel = New-Channel
        $seams = New-Seams (New-RunTransport (New-World)) $channel (New-Retention)
        foreach ($form in @(
                @('a w0 read', @{ app = $w0Name; query = (Get-VLiteS8CampaignConsoleQuery $w0Name $w0Pair); notBeforeUtc = $notBefore }, $consoleColumns),
                @('a step-refusal read', (New-RefusalRequest $xfer0 $execution), $refusalColumns))) {
            $columns = $form[2]
            $names = @(foreach ($column in $columns) { '{"name":' + (ConvertTo-JsonText $column[0]) + ',"type":' + (ConvertTo-JsonText $column[1]) + '}' }) -join ','
            $row = '{' + (@(foreach ($column in $columns) { (ConvertTo-JsonText $column[0]) + ':"x"' }) -join ',') + '}'
            $channel.Urls.Clear()
            $channel.Queue.Enqueue(@{ StatusCode = 200; Body = (Get-Utf8 ('{"tables":[{"name":"PrimaryResult","columns":[' + $names + '],"rows":[' + $row + ']}]}')) })
            Same (Get-Failure { & $seams.ReadConsole $form[1] }) 's8_campaign_seam_refused: console response' "$($form[0]): a row of six members"
            Same $channel.Urls.Count 1 "$($form[0]): it is not tried again"
        }
    }
    $cases['F2: ArmGet''s app and executions reads and ReadReplicas retain their intent before any GET'] = {
        foreach ($call in @($calls[1], $calls[2], $calls[4])) {
            $arm = & $newArm $call[4]
            $sent = $arm.World.Requests.Count
            $script:PublishThrows = $true
            try { Same (Get-Failure { & $call[3] $arm.Seams }) 's8_campaign_seam_refused: retention' "$($call[0]) whose retention refuses" }
            finally { $script:PublishThrows = $false }
            Same ($arm.World.Requests.Count - $sent) 0 "$($call[0]) sent nothing"
        }
    }
    $cases['F3: each seam refuses a request whose Count and Keys entries stand in for its fields'] = {
        $arm = & $newArm $true
        $sent = $arm.World.Requests.Count
        foreach ($case in @(
                @('Fault', @{ method = 'POST'; path = $restart; body = '{}'; Count = 2; Keys = @('method', 'path') }, 'Fault'),
                @('ArmGet', @{ kind = 'revisions'; role = 'w0'; path = $appPath; Count = 2; Keys = @('kind', 'role') }, 'ArmGet'),
                @('ArmGet''s executions form', @{ kind = 'executions'; job = $work0; role = 'w0'; Count = 2; Keys = @('kind', 'job') }, 'ArmGet'),
                @('ReadReplicas', @{ role = 'w0'; revision = $w0Rev; kind = 'x'; Count = 2; Keys = @('role', 'revision') }, 'ReadReplicas'),
                @('ReadConsole''s w0 form', @{ app = $w0Name; query = (Get-VLiteS8CampaignConsoleQuery $w0Name $w0Pair); notBeforeUtc = $notBefore; url = 'x'; Count = 3
                    Keys = @('app', 'query', 'notBeforeUtc') }, 'ReadConsole'),
                @('ReadConsole''s step-refusal form', @{ job = $xfer0; execution = $execution; query = $refusalQuery; notBeforeUtc = $notBefore; url = 'x'; Count = 4
                    Keys = @('job', 'execution', 'query', 'notBeforeUtc') }, 'ReadConsole'))) {
            $kept = $script:Published.Count
            Same (Get-Failure { & $arm.Seams[$case[2]] $case[1] }) 's8_campaign_seam_refused: request' "$($case[0]) with Count and Keys entries"
            Same ($script:Published.Count - $kept) 0 "$($case[0]) with Count and Keys entries retained nothing"
        }
        Same "$($arm.World.Requests.Count - $sent) $($arm.Channel.Urls.Count)" '0 0' 'none sent anything'
    }
    $cases['F3: RevisionAction, ReadReplicas and RunFaultTargets refuse Count and Keys entries that stand in for their fields'] = {
        $world = New-World
        $world.Answers["POST $restart"] = (New-Answer 202 '')
        $world.Answers["GET $replicasPath"] = (New-Answer 200 '{"value":[]}')
        $run = New-RunTransport $world
        $fields = 's8_arm_refused: campaign request fields'
        foreach ($case in @(
                @('RevisionAction', @{ action = 'RevisionAction'; id = $w0; revision = $w0Rev; verb = 'restart'; body = '{}'; Count = 4; Keys = @('action', 'id', 'revision', 'verb') }),
                @('ReadReplicas', @{ action = 'ReadReplicas'; id = $w0; revision = $w0Rev; verb = 'x'; Count = 3; Keys = @('action', 'id', 'revision') }),
                @('RunFaultTargets', @{ action = 'RunFaultTargets'; id = $w0; Count = 1; Keys = @('action') }))) {
            Same (Get-Failure { & $run $case[1] }) $fields "$($case[0]) with Count and Keys entries"
        }
        Same $world.Requests.Count 0 'none reached ARM'
    }
    foreach ($name in @($cases.Keys)) {
        try { $null = & $cases[$name] } catch { $failures.Add("$name : $($_.Exception.Message)") }
    }
    if ($failures.Count -gt 0) { throw "review fixes: $($failures.Count) of $($cases.Count) failed: $($failures -join ' || ')" }
}

function Test-SeamsStepRefusal {
    # 16. Option A (the coordinator's ruling): ReadConsole's step-refusal reads. A request names one of the plan's xfer
    # or stage request jobs, an execution of it, S2's exact refusal query for them (Get-VLiteS8CampaignStepRefusalQuery)
    # and a not-before within the run's window of the clock, never past it. The seam sends the job's plan-form URL with
    # only the execution and the timespan filled in, and answers the rows of the log channel's execution projection.
    # Each case runs even after another fails.
    $failures = [Collections.Generic.List[string]]::new()
    $cases = [ordered]@{}
    $timespan = '2026-12-05T09:55:00Z/2026-12-05T10:00:30Z'
    $filled = ConvertTo-VLiteS8PercentEncoded $timespan
    $newSeams = {
        param($Plan = $plan)
        $channel = New-Channel
        $seams = New-VLiteS8CampaignSeams -Transport (New-RunTransport (New-World)) -LogChannel $channel.Channel -Plan $Plan -Retention (New-Retention)
        return @{ Channel = $channel; Seams = $seams }
    }
    $cases['A: S2''s reader reads a refusal line through the seam, by its plan-form URL'] = {
        $box = & $newSeams
        $answer = New-ConsoleAnswer @(, (New-RefusalRow '2026-12-05T10:00:20.1234567Z' $lineRefused)) $refusalColumns
        $box.Channel.Queue.Enqueue($answer)
        $step = [ordered]@{ job = "$($script:VLiteS8Root)/providers/Microsoft.App/jobs/$xfer0"; execution = $execution }
        $found = Read-VLiteS8CampaignStepRefusal $box.Seams $step $notBefore
        Same "$($found.status) $($found.code)" 'Found transfer_request_stale' 'S2''s reader finds the refusal''s code'
        Same ($box.Channel.Urls -join '|') (Get-VLiteS8LogUrl $workspace $refusalQuery $timespan) 'one GET: S2''s query over the skew-widened window to the clock'
        $template = (Get-VLiteS8CampaignConsoleQueryUrls $plan)[3]
        Same $box.Channel.Urls[0] ($template.Replace($script:VLiteS8ExecutionPlaceholder, $execution).Replace($script:VLiteS8TimespanPlaceholder, $filled)) 'the plan''s URL with only the execution and the timespan filled in'
        Same (Get-Evidence $found) "$(Get-Ref (Get-Utf8 $refusalQuery) 'text/plain')|$(Get-Ref $answer.Body 'application/json')" 'its query, then its response''s exact bytes'
        $box.Channel.Queue.Enqueue($answer)
        $read = & $box.Seams.ReadConsole (New-RefusalRequest $xfer0 $execution)
        Same (Get-Keys $read) 'evidence,rows' 'a step-refusal read'
        Assert ($read.rows -is [array] -and @($read.rows).Count -eq 1 -and $read.rows[0] -is [Collections.IDictionary]) 'one row is an array of one dictionary'
        Same (@($read.rows[0].Keys) -join ',') 'TimeGenerated,JobName,ContainerGroupName,Log,_ResourceId,IngestedTime' 'each row the execution projection, in order'
        Same "$($read.rows[0]['TimeGenerated'])|$($read.rows[0]['JobName'])|$($read.rows[0]['ContainerGroupName'])|$($read.rows[0]['Log'])" "2026-12-05T10:00:20.1234567Z|$xfer0|$execution-x7z2p|$lineRefused" 'the cells as the workspace sent them'
    }
    $cases['A: each of the plan''s six xfer and stage jobs is read, by its own plan-form URL'] = {
        $box = & $newSeams
        $urls = Get-VLiteS8CampaignConsoleQueryUrls $plan
        for ($i = 0; $i -lt 6; $i++) {
            $job = $refusalJobs[$i]
            $box.Channel.Urls.Clear()
            $box.Channel.Queue.Enqueue((New-ConsoleAnswer @() $refusalColumns))
            $read = & $box.Seams.ReadConsole (New-RefusalRequest $job "$job-a1b2")
            Same "$(@($read.rows).Count) $($box.Channel.Urls -join '|')" "0 $($urls[3 + $i].Replace('<execution>', "$job-a1b2").Replace('<timespan>', $filled))" "$job's read is its plan URL"
        }
    }
    $cases['A: any other job refuses console job, before any GET'] = {
        $box = & $newSeams
        foreach ($case in @(@('the driver job', "vha-s8-$runId-drv"), @('a work job', "vha-s8-$runId-drv-work-0"), @('a d9 job', "vha-s8-$runId-drv-d9-0"),
                @('a suffix job', "vha-s8-$runId-drv-suffix-0"), @('a fourth xfer job', "vha-s8-$runId-drv-xfer-3"), @('another run''s xfer job', 'vha-s8-ffffffffffff-drv-xfer-0'),
                @('w0', $w0Name), @('the job in capitals', $xfer0.ToUpperInvariant()), @('a padded job', "$xfer0 "),
                @('the job''s ID', "$($script:VLiteS8Root)/providers/Microsoft.App/jobs/$xfer0"))) {
            Same (Get-Failure { & $box.Seams.ReadConsole @{ job = $case[1]; execution = "$($case[1])-a1"; query = $refusalQuery; notBeforeUtc = $notBefore } }) 's8_campaign_seam_refused: console job' "a read of $($case[0])"
        }
        # D2 (the review of 98100077): the lookup is ordinal, so a job with a character a culture comparison ignores is
        # another job, with xfer0's own execution: U+00AD and U+FEFF on both shells, U+200B on pwsh (ICU).
        foreach ($case in @(@('no job', $null), @('a job array', @($xfer0)), @('a number', 5), @('the job with a soft hyphen', ($xfer0 + [char]0x00AD)),
                @('the job with a zero-width space', ($xfer0 + [char]0x200B)), @('the job with a byte-order mark', ($xfer0 + [char]0xFEFF)))) {
            Same (Get-Failure { & $box.Seams.ReadConsole @{ job = $case[1]; execution = $execution; query = $refusalQuery; notBeforeUtc = $notBefore } }) 's8_campaign_seam_refused: console job' "a read of $($case[0])"
        }
        Same "$($box.Channel.Urls.Count) $($script:Published.Count)" '0 0' 'a refused job sends and retains nothing'
    }
    $cases['A: the jobs are the plan''s, not a name pattern''s'] = {
        $all = Get-VLiteS8PlanResources $runId
        $without = @($all | Where-Object { -not [string]::Equals($_.name, $refusalJobs[5], [StringComparison]::Ordinal) })
        $swapped = Get-VLiteS8PlanResources $runId
        foreach ($entry in $swapped) { if ([string]::Equals($entry.name, $refusalJobs[1], [StringComparison]::Ordinal)) { $entry.requestStep = 'work' } }
        foreach ($case in @(@('no stage-2 job', $without, 5, 4), @('xfer-1 as a work job', $swapped, 1, 2))) {
            $other = [ordered]@{ runId = $runId; logWorkspaceCustomerId = $workspace; image = $plan.image; resources = $case[1]; limits = $plan.limits }
            Same ((Get-VLiteS8CampaignConsoleQueryUrls $other).Count) 8 "a plan with $($case[0]) lists eight URLs"
            $box = & $newSeams $other
            $gone = $refusalJobs[$case[2]]
            $kept = $refusalJobs[$case[3]]
            Same (Get-Failure { & $box.Seams.ReadConsole (New-RefusalRequest $gone "$gone-a1") }) 's8_campaign_seam_refused: console job' "a plan with $($case[0]) refuses that job"
            Same $box.Channel.Urls.Count 0 "a plan with $($case[0]) sends nothing for it"
            $box.Channel.Queue.Enqueue((New-ConsoleAnswer @() $refusalColumns))
            Same (@((& $box.Seams.ReadConsole (New-RefusalRequest $kept "$kept-a1")).rows).Count) 0 "a plan with $($case[0]) still reads $kept"
        }
    }
    $cases['A: a plan whose request jobs can''t be read refuses the seams and its URLs'] = {
        $all = Get-VLiteS8PlanResources $runId
        Assert ($all -is [array] -and @($all)[0] -is [Collections.IDictionary]) 'the plan''s resources are a list of entries'
        $twice = @($all) + @($all | Where-Object { [string]::Equals($_.name, $xfer0, [StringComparison]::Ordinal) })
        $badName = @($all) + @(@{ name = 'Bad_Job'; requestStep = 'xfer' })
        $noName = @($all) + @(@{ name = 5; requestStep = 'stage' })
        foreach ($case in @(@('a job named twice', $twice), @('a job outside the job grammar', $badName), @('a job with no name', $noName), @('no resources', $null),
                @('resources that are not a list', [ordered]@{ a = 1 }), @('resources that are text', 'x'))) {
            $other = [ordered]@{ runId = $runId; logWorkspaceCustomerId = $workspace; image = $plan.image; resources = $case[1]; limits = $plan.limits }
            Same (Get-Failure { Get-VLiteS8CampaignConsoleQueryUrls $other }) 's8_campaign_seam_refused: plan' "the URLs of a plan with $($case[0])"
            Same (Get-Failure { & $newSeams $other }) 's8_campaign_seam_refused: plan' "the seams of a plan with $($case[0])"
        }
    }
    $cases['A: the execution must be the job''s, by the log channel''s grammar'] = {
        $box = & $newSeams
        foreach ($case in @(@('another job''s execution', "$($refusalJobs[3])-k3m9q"), @('an empty suffix', "$xfer0-"), @('the job itself', $xfer0),
                @('a suffix in capitals', "$xfer0-K3M9Q"), @('a 17-character suffix', "$xfer0-$('a' * 17)"), @('a hyphen in the suffix', "$xfer0-k3-m9"),
                @('a padded execution', "$execution "), @('a quote', "$execution'"), @('no execution', $null), @('an execution array', @($execution)))) {
            Same (Get-Failure { & $box.Seams.ReadConsole @{ job = $xfer0; execution = $case[1]; query = $refusalQuery; notBeforeUtc = $notBefore } }) 's8_campaign_seam_refused: console execution' "an execution of $($case[0])"
        }
        Same "$($box.Channel.Urls.Count) $($script:Published.Count)" '0 0' 'a refused execution sends and retains nothing'
    }
    $cases['A: the query must be S2''s for that job and execution, exactly'] = {
        $box = & $newSeams
        foreach ($case in @(@('another execution''s query', (Get-VLiteS8CampaignStepRefusalQuery $xfer0 "$xfer0-z9y8")),
                @('another job''s query', (Get-VLiteS8CampaignStepRefusalQuery $refusalJobs[1] "$($refusalJobs[1])-k3m9q")),
                @('the execution''s query without the refusal filter', (Get-VLiteS8LogExecutionQuery $xfer0 $execution '')),
                @('an extended query', "$refusalQuery | take 1"), @('the query in capitals', $refusalQuery.ToUpperInvariant()), @('a padded query', "$refusalQuery "),
                @('w0''s console query', (Get-VLiteS8CampaignConsoleQuery $w0Name @($markers.refusal, $markers.witness))), @('no query', $null), @('a query array', @($refusalQuery)))) {
            Same (Get-Failure { & $box.Seams.ReadConsole @{ job = $xfer0; execution = $execution; query = $case[1]; notBeforeUtc = $notBefore } }) 's8_campaign_seam_refused: console query' "a read with $($case[0])"
        }
        Same "$($box.Channel.Urls.Count) $($script:Published.Count)" '0 0' 'a refused query sends and retains nothing'
    }
    $cases['A: the not-before is a UTC instant within the run''s window of the clock, never past it'] = {
        $box = & $newSeams
        $second = $box.Channel.Now
        # S4 (the review of 3d2231a7): each edge at a clock on a whole second and at one between seconds, 10:00:30.5, so
        # that a bound rounded to the clock's second is caught.
        foreach ($clock in @($second, $second.AddMilliseconds(500))) {
            $box.Channel.Now = $clock
            $now = [DateTimeOffset]::new($clock)
            $at = $clock.ToString('HH:mm:ss.fffffff', [Globalization.CultureInfo]::InvariantCulture)
            foreach ($edge in @(@('the clock itself', $now, $true), @('a tick past the clock', $now.AddTicks(1), $false), @('the window''s start, 8 hours back', $now.AddSeconds(-28800), $true),
                    @('a tick before the window', $now.AddSeconds(-28800).AddTicks(-1), $false), @('a UTC DateTime at the clock', $clock, $true))) {
                $box.Channel.Urls.Clear(); $box.Channel.Queue.Clear()
                $box.Channel.Queue.Enqueue((New-ConsoleAnswer @() $refusalColumns))
                $kept = $script:Published.Count
                $failure = Get-Failure { & $box.Seams.ReadConsole (New-RefusalRequest $xfer0 $execution $null $edge[1]) }
                if ($edge[2]) { Same "[$failure] $($box.Channel.Urls.Count)" '[] 1' "$($edge[0]) is read, at $at" }
                else { Same "[$failure] $($box.Channel.Urls.Count) $($script:Published.Count - $kept)" '[s8_campaign_seam_refused: console not-before] 0 0' "$($edge[0]) refuses before anything is sent or retained, at $at" }
            }
        }
        $box.Channel.Now = $second
        foreach ($case in @(@('a local time', [DateTime]::new(2026, 12, 5, 10, 0, 0, [DateTimeKind]::Local)), @('an unspecified time', [DateTime]::new(2026, 12, 5, 10, 0, 0)),
                @('an offset time', [DateTimeOffset]::new(2026, 12, 5, 11, 0, 0, [TimeSpan]::FromHours(1))), @('a time string', '2026-12-05T10:00:00Z'), @('no time', $null))) {
            Same (Get-Failure { & $box.Seams.ReadConsole @{ job = $xfer0; execution = $execution; query = $refusalQuery; notBeforeUtc = $case[1] } }) 's8_campaign_seam_refused: console not-before' "a not-before of $($case[0])"
        }
    }
    $cases['A: the window is the plan''s active seconds, rounded down; a plan without one refuses'] = {
        $short = [ordered]@{ runId = $runId; logWorkspaceCustomerId = $workspace; image = $plan.image; resources = $plan.resources; limits = [ordered]@{ activeSeconds = [decimal]100.9 } }
        $box = & $newSeams $short
        $now = [DateTimeOffset]::new($box.Channel.Now)
        $box.Channel.Queue.Enqueue((New-ConsoleAnswer @() $refusalColumns))
        Same (Get-Failure { & $box.Seams.ReadConsole (New-RefusalRequest $xfer0 $execution $null $now.AddSeconds(-100)) }) '' 'a not-before 100 seconds back, in a 100.9-second window'
        Same (Get-Failure { & $box.Seams.ReadConsole (New-RefusalRequest $xfer0 $execution $null $now.AddSeconds(-100).AddTicks(-1)) }) 's8_campaign_seam_refused: console not-before' 'a tick further back'
        foreach ($value in @(1, 28800, [long]28800, [double]28800, [decimal]28800, [double]1.5)) {
            $other = [ordered]@{ runId = $runId; logWorkspaceCustomerId = $workspace; image = $plan.image; resources = $plan.resources; limits = [ordered]@{ activeSeconds = $value } }
            Same (Get-Failure { & $newSeams $other }) '' "an active window of $value ($($value.GetType().Name))"
        }
        foreach ($case in @(@('zero', [ordered]@{ activeSeconds = 0 }), @('half a second', [ordered]@{ activeSeconds = [double]0.5 }), @('a negative window', [ordered]@{ activeSeconds = -1 }),
                @('a second beyond 8 hours', [ordered]@{ activeSeconds = 28801 }), @('half a second beyond 8 hours', [ordered]@{ activeSeconds = [double]28800.5 }),
                @('text', [ordered]@{ activeSeconds = '28800' }), @('no value', [ordered]@{ activeSeconds = $null }), @('NaN', [ordered]@{ activeSeconds = [double]::NaN }),
                @('infinity', [ordered]@{ activeSeconds = [double]::PositiveInfinity }), @('no active window', [ordered]@{ cleanupSeconds = 7200 }), @('limits that are text', 'x'), @('no limits', $null))) {
            $other = [ordered]@{ runId = $runId; logWorkspaceCustomerId = $workspace; image = $plan.image; resources = $plan.resources; limits = $case[1] }
            Same (Get-Failure { & $newSeams $other }) 's8_campaign_seam_refused: plan' "a plan with $($case[0])"
        }
    }
    $cases['A: a clock that is not UTC refuses before anything is retained'] = {
        $box = & $newSeams
        $clock = $box.Channel.Channel.Clock
        foreach ($case in @(@('a local clock', { [DateTime]::new(2026, 12, 5, 10, 0, 30, [DateTimeKind]::Local) }), @('an unspecified clock', { [DateTime]::new(2026, 12, 5, 10, 0, 30) }),
                @('a DateTimeOffset clock', { [DateTimeOffset]::new(2026, 12, 5, 10, 0, 30, [TimeSpan]::Zero) }), @('no clock reading', { $null }))) {
            $box.Channel.Channel.Clock = $case[1]
            try { Same (Get-Failure { & $box.Seams.ReadConsole (New-RefusalRequest $xfer0 $execution) }) 's8_campaign_seam_refused: console clock' $case[0] }
            finally { $box.Channel.Channel.Clock = $clock }
        }
        Same "$($box.Channel.Urls.Count) $($script:Published.Count)" '0 0' 'a clock refusal sends and retains nothing'
    }
    $cases['A: the request is exactly job, execution, query and notBeforeUtc'] = {
        $box = & $newSeams
        foreach ($case in @(@('an extra field', @{ job = $xfer0; execution = $execution; query = $refusalQuery; notBeforeUtc = $notBefore; url = 'x' }),
                @('no execution field', @{ job = $xfer0; query = $refusalQuery; notBeforeUtc = $notBefore }),
                @('a field''s case', @{ job = $xfer0; Execution = $execution; query = $refusalQuery; notBeforeUtc = $notBefore }),
                @('Job for job', @{ Job = $xfer0; execution = $execution; query = $refusalQuery; notBeforeUtc = $notBefore }),
                @('an app as well as a job', @{ job = $xfer0; app = $w0Name; query = $refusalQuery; notBeforeUtc = $notBefore }))) {
            Same (Get-Failure { & $box.Seams.ReadConsole $case[1] }) 's8_campaign_seam_refused: request' "a request with $($case[0])"
        }
        Same "$($box.Channel.Urls.Count) $($script:Published.Count)" '0 0' 'a refused request sends and retains nothing'
    }
    $cases['A: a query whose URL drifts from its plan form refuses before any GET'] = {
        $real = ${function:Get-VLiteS8CampaignStepRefusalQuery}
        try {
            # S2's query naming the execution once more, outside its replicas' prefix: its plan form can't carry it.
            Set-Item -Path 'function:script:Get-VLiteS8CampaignStepRefusalQuery' -Value ({ param($JobName, $ExecutionName) (& $real $JobName $ExecutionName) + " | where ContainerGroupName != '$ExecutionName'" }.GetNewClosure())
            $box = & $newSeams
            Same (Get-Failure { & $box.Seams.ReadConsole (New-RefusalRequest $xfer0 $execution) }) 's8_campaign_seam_refused: console query' 'a query that names the execution outside its plan form'
            Same "$($box.Channel.Urls.Count) $($script:Published.Count)" '0 0' 'it sent and retained nothing'
        } finally { Set-Item -Path 'function:script:Get-VLiteS8CampaignStepRefusalQuery' -Value $real }
        Same (Get-VLiteS8CampaignStepRefusalQuery $xfer0 $execution) $refusalQuery 'S2''s query is restored'
    }
    $cases['A: the rows are the execution projection''s; another table refuses, and is not tried again'] = {
        $box = & $newSeams
        foreach ($case in @(@('w0''s projection', (New-ConsoleAnswer @() $consoleColumns)), @('no ingestion time', (New-ConsoleAnswer @() @($refusalColumns | Select-Object -First 5))),
                @('the ingestion time as text', (New-ConsoleAnswer @() (@($refusalColumns | Select-Object -First 5) + @(, @('IngestedTime', 'string'))))),
                @('a five-cell row', (New-ConsoleAnswer @(, @('2026-12-05T10:00:20Z', $xfer0, "$execution-x7z2p", $lineRefused, $script:VLiteS8EnvironmentId)) $refusalColumns)))) {
            $box.Channel.Urls.Clear()
            $box.Channel.Queue.Enqueue($case[1])
            Same (Get-Failure { & $box.Seams.ReadConsole (New-RefusalRequest $xfer0 $execution) }) 's8_campaign_seam_refused: console response' "a response with $($case[0])"
            Same $box.Channel.Urls.Count 1 "a response with $($case[0]) is not tried again"
        }
    }
    $cases['A: a lost answer is tried again within the three GETs, each with the execution filled in'] = {
        $box = & $newSeams
        $box.Channel.Queue.Enqueue({ throw 'response body not read before its deadline' })
        $box.Channel.Queue.Enqueue((New-ConsoleAnswer @() $refusalColumns))
        $read = & $box.Seams.ReadConsole (New-RefusalRequest $xfer0 $execution)
        $template = (Get-VLiteS8CampaignConsoleQueryUrls $plan)[3].Replace('<execution>', $execution)
        $ends = @(foreach ($end in @('10:00:30', '10:00:45')) { ConvertTo-VLiteS8PercentEncoded "2026-12-05T09:55:00Z/2026-12-05T$($end)Z" })
        Same ($box.Channel.Urls -join '|') (@($ends | ForEach-Object { $template.Replace('<timespan>', $_) }) -join '|') 'two GETs of the plan URL, each over a window to its own clock'
        Same "$(@($read.rows).Count) $($box.Channel.Sleeps -join ',')" '0 15' 'then the rows, 15 seconds later'
    }
    $cases['A: the query is retained before the first GET'] = {
        $box = & $newSeams
        $box.Channel.Queue.Enqueue((New-ConsoleAnswer @() $refusalColumns))
        $script:PublishThrows = $true
        try { Same (Get-Failure { & $box.Seams.ReadConsole (New-RefusalRequest $xfer0 $execution) }) 's8_campaign_seam_refused: retention' 'a read whose retention refuses' }
        finally { $script:PublishThrows = $false }
        Same $box.Channel.Urls.Count 0 'it sent nothing'
    }
    foreach ($name in @($cases.Keys)) {
        try { $null = & $cases[$name] } catch { $failures.Add("$name : $($_.Exception.Message)") }
    }
    if ($failures.Count -gt 0) { throw "step-refusal reads: $($failures.Count) of $($cases.Count) failed: $($failures -join ' || ')" }
}

function Test-SeamsExecutions {
    # 17. ArmGet's executions kind (the coordinator's ruling, batch 73): row 14 (campaign-driver) judges each request
    # job's executions list, so the seam reads it and keeps the bytes. A request names one of the plan's request jobs by
    # its name; the seam sends one GET of that job's executions path (Get-VLiteS8ArmJobPath), the one S2's -Mode Plan
    # lists, and answers as the revisions read does, except that a list naming a further page comes back as it came.
    # Section 15 runs every refusal and no-answer kind below it, its write-ahead and its Count and Keys fields. Each case
    # runs even after another fails.
    $failures = [Collections.Generic.List[string]]::new()
    $cases = [ordered]@{}
    $body = '{"value":[{"name":"' + $work0 + '-a1b2c","properties":{"status":"Succeeded"}}]}'
    $newSeams = {
        param($Plan = $plan)
        $world = New-World
        $seams = New-VLiteS8CampaignSeams -Transport (New-RunTransport $world) -LogChannel (New-Channel).Channel -Plan $Plan -Retention (New-Retention)
        return @{ World = $world; Seams = $seams }
    }
    # A copy of the plan whose resources Change rewrites: it gets a fresh copy of each entry, and returns the list.
    $withResources = {
        param([scriptblock]$Change)
        $copy = [ordered]@{}
        foreach ($key in @($plan.Keys)) { $copy[$key] = $plan[$key] }
        $entries = @(foreach ($entry in $plan.resources) { $clone = @{}; foreach ($key in @($entry.Keys)) { $clone[$key] = $entry[$key] }; $clone })
        $copy['resources'] = @(& $Change $entries)
        return $copy
    }
    $jobId = { param([string]$Name) return "$($script:VLiteS8Root)/providers/Microsoft.App/jobs/$Name" }
    $cases['E: a request job''s executions list, by its path, retained as the revisions list is'] = {
        $box = & $newSeams
        $box.World.Answers["GET $work0Executions"] = (New-Answer 200 $body)
        $read = & $box.Seams.ArmGet @{ kind = 'executions'; job = $work0 }
        Same (Get-Keys $read) 'bytes,evidence,status' 'an executions read'
        Assert ($read.status -is [int] -and $read.bytes -is [byte[]]) 'its status is an int and its bytes a byte[]'
        Same "$($read.status) $(Get-Text $read.bytes)" "200 $body" 'the job''s executions list, exactly'
        Same (Get-Sent $box.World) "GET $work0Executions" 'one GET of its executions list'
        Same (Get-Evidence $read) "$(Get-RequestRef 'GET' $work0Executions)|$(Get-Ref (Get-Utf8 $body) 'application/json')" 'its intent, then its response''s exact bytes'
        Same (Get-Published) "$(Get-ObjectName (Get-IntentBytes 'GET' $work0Executions)) application/json|$(Get-ObjectName (Get-Utf8 $body)) application/json" 'both retained, the intent first'
    }
    $cases['E: each of the plan''s 14 request jobs is read by the path S2 lists for row 14, and a 404 is an answer'] = {
        $box = & $newSeams
        $listed = @(foreach ($command in (Get-VLiteS8CampaignCommands $plan)) {
            if ([string]::Equals([string]$command.step, 'campaign-driver', [StringComparison]::Ordinal)) { "$($command.method) $($command.path)" }
        })
        Same "$($requestJobs.Count) $($listed.Count)" '14 14' 'the plan''s 14 request jobs, and S2''s 14 listed reads'
        foreach ($job in $requestJobs) {
            $read = & $box.Seams.ArmGet @{ kind = 'executions'; job = $job }
            Same "$($read.status) $(Get-Text $read.bytes) $(@($read.evidence).Count)" '404 {"error":{"code":"ResourceNotFound","message":"fixture"}} 2' "$job's list, answered 404"
        }
        Same (Get-Sent $box.World) ($listed -join '|') 'one GET each, S2''s listed command, in plan order'
    }
    $cases['E: a list that names a further page comes back as it came, and no other page is read'] = {
        $box = & $newSeams
        $paged = '{"value":[{"name":"' + $work0 + '-a1b2c"}],"nextLink":"https://management.azure.com/x?api-version=2024-03-01&$skiptoken=a"}'
        $box.World.Answers["GET $work0Executions"] = (New-Answer 200 $paged)
        $read = & $box.Seams.ArmGet @{ kind = 'executions'; job = $work0 }
        Same (Get-Keys $read) 'bytes,evidence,status' 'a paged list keeps its status and bytes'
        Same "$($read.status) $(Get-Text $read.bytes) $(Get-Evidence $read)" "200 $paged $(Get-RequestRef 'GET' $work0Executions)|$(Get-Ref (Get-Utf8 $paged) 'application/json')" 'its status and exact bytes, both retained'
        Same $box.World.Requests.Count 1 'one GET'
    }
    $cases['E: any other job refuses job, and a wrong kind or field refuses, sending and retaining nothing'] = {
        $box = & $newSeams
        $notDictionary = [Collections.Specialized.NameValueCollection]::new()
        $notDictionary.Add('kind', 'executions')
        $notDictionary.Add('job', $work0)
        foreach ($case in @(
                @('job', 'the driver job', @{ kind = 'executions'; job = "vha-s8-$runId-drv" }),
                @('job', 'a driver step''s job', @{ kind = 'executions'; job = "vha-s8-$runId-drv-seed" }),
                @('job', 'a fourth work job', @{ kind = 'executions'; job = "vha-s8-$runId-drv-work-3" }),
                @('job', 'another run''s work job', @{ kind = 'executions'; job = 'vha-s8-ffffffffffff-drv-work-0' }),
                @('job', 'w0', @{ kind = 'executions'; job = $w0Name }),
                @('job', 'the job in capitals', @{ kind = 'executions'; job = $work0.ToUpperInvariant() }),
                @('job', 'a padded job', @{ kind = 'executions'; job = "$work0 " }),
                @('job', 'the job with a soft hyphen', @{ kind = 'executions'; job = ($work0 + [char]0x00AD) }),
                @('job', 'the job with a zero-width space', @{ kind = 'executions'; job = ($work0 + [char]0x200B) }),
                @('job', 'the job with a byte-order mark', @{ kind = 'executions'; job = ($work0 + [char]0xFEFF) }),
                @('job', 'the job''s ID', @{ kind = 'executions'; job = (& $jobId $work0) }),
                @('job', 'an empty job', @{ kind = 'executions'; job = '' }),
                @('job', 'no job', @{ kind = 'executions'; job = $null }),
                @('job', 'a job array', @{ kind = 'executions'; job = @($work0) }),
                @('job', 'a number', @{ kind = 'executions'; job = 5 }),
                @('kind', 'the revisions kind', @{ kind = 'revisions'; job = $work0 }),
                @('kind', 'Executions', @{ kind = 'Executions'; job = $work0 }),
                @('kind', 'no kind', @{ kind = $null; job = $work0 }),
                @('kind', 'a kind array', @{ kind = @('executions'); job = $work0 }),
                @('kind', 'a role, not a job', @{ kind = 'executions'; role = 'w0' }),
                @('request', 'a role as well', @{ kind = 'executions'; job = $work0; role = 'w0' }),
                @('request', 'no kind field', @{ job = $work0 }),
                @('request', 'a field''s case', @{ Kind = 'executions'; job = $work0 }),
                @('request', 'the job field''s case', @{ kind = 'executions'; Job = $work0 }),
                @('request', 'a path', @{ kind = 'executions'; job = $work0; path = $work0Executions }),
                @('request', 'a collection that is not a dictionary', $notDictionary))) {
            Same (Get-Failure { & $box.Seams.ArmGet $case[2] }) "s8_campaign_seam_refused: $($case[0])" "an executions read with $($case[1])"
        }
        Same "$($box.World.Requests.Count) $($script:Published.Count)" '0 0' 'no refused read sent or retained anything'
    }
    $cases['E: a lost answer is no status, with its intent''s evidence, after 7 GETs (M9 (B): the transport''s 6 re-sends, recorded)'] = {
        $box = & $newSeams
        $box.World.Throw = { throw [IO.IOException]::new('fixture: the connection dropped') }
        $read = & $box.Seams.ArmGet @{ kind = 'executions'; job = $work0 }
        Same "$(Get-Keys $read) $(Get-Evidence $read) $($box.World.Requests.Count)" "evidence $(Get-RequestRef 'GET' $work0Executions) 7" 'a lost answer'
        Same "[$(Get-Resent $box.World)] $($box.World.Sleeps -join ',')" "[$(Get-ResentWant 'no-answer' $work0Executions 'IOException')] 10,10,10,10,10,10" 'a lost answer: the transport''s 6 re-sends, recorded, 10 seconds apart'
    }
    $cases['E: the request jobs are the plan''s own; a malformed one refuses the plan'] = {
        $without = & $withResources { param($e) $e | Where-Object { -not [string]::Equals([string]$_['name'], "vha-s8-$runId-drv-suffix-2", [StringComparison]::Ordinal) } }
        $box = & $newSeams $without
        Same (Get-Failure { & $box.Seams.ArmGet @{ kind = 'executions'; job = "vha-s8-$runId-drv-suffix-2" } }) 's8_campaign_seam_refused: job' 'a plan without suffix-2: its read refuses'
        Same (& $box.Seams.ArmGet @{ kind = 'executions'; job = "vha-s8-$runId-drv-suffix-1" }).status 404 'suffix-1 is still read'
        $extra = & $withResources { param($e) $e; @{ id = (& $jobId "vha-s8-$runId-drv-x"); type = 'Microsoft.App/jobs'; name = "vha-s8-$runId-drv-x"; parentId = $script:VLiteS8Root; role = 'drv'; requestStep = 'work'; n = 3 } }
        $box = & $newSeams $extra
        Same (& $box.Seams.ArmGet @{ kind = 'executions'; job = "vha-s8-$runId-drv-x" }).status 404 'a plan''s further work job is read, by the plan, not a name pattern'
        $work = "vha-s8-$runId-drv-work-1"
        foreach ($case in @(
                @('a work job named twice', { param($e) $e; @{ id = (& $jobId $work0); type = 'Microsoft.App/jobs'; name = $work0; parentId = $script:VLiteS8Root; role = 'drv'; requestStep = 'work'; n = 0 } }),
                @('a step that is no request step''s', { param($e) foreach ($x in $e) { if ([string]::Equals([string]$x['name'], $work, [StringComparison]::Ordinal)) { $x['requestStep'] = 'image' }; $x } }),
                @('a step in capitals', { param($e) foreach ($x in $e) { if ([string]::Equals([string]$x['name'], $work, [StringComparison]::Ordinal)) { $x['requestStep'] = 'Work' }; $x } }),
                @('a step array', { param($e) foreach ($x in $e) { if ([string]::Equals([string]$x['name'], $work, [StringComparison]::Ordinal)) { $x['requestStep'] = @('work') }; $x } }),
                @('a job whose ID is another job''s', { param($e) foreach ($x in $e) { if ([string]::Equals([string]$x['name'], $work, [StringComparison]::Ordinal)) { $x['id'] = (& $jobId $work0) }; $x } }),
                @('a job whose ID is in another group', { param($e) foreach ($x in $e) { if ([string]::Equals([string]$x['name'], $work, [StringComparison]::Ordinal)) { $x['id'] = "/subscriptions/x/resourceGroups/other/providers/Microsoft.App/jobs/$work" }; $x } }),
                @('a job with no ID', { param($e) foreach ($x in $e) { if ([string]::Equals([string]$x['name'], $work, [StringComparison]::Ordinal)) { $x.Remove('id') }; $x } }),
                @('a job named as an array', { param($e) foreach ($x in $e) { if ([string]::Equals([string]$x['name'], $work, [StringComparison]::Ordinal)) { $x['name'] = @($work) }; $x } }),
                @('a job outside the job grammar', { param($e) $e; @{ id = (& $jobId 'Bad_Job'); type = 'Microsoft.App/jobs'; name = 'Bad_Job'; parentId = $script:VLiteS8Root; role = 'drv'; requestStep = 'work'; n = 3 } }),
                @('a job name too long', { param($e) $e; @{ id = (& $jobId ('j' * 33)); type = 'Microsoft.App/jobs'; name = ('j' * 33); parentId = $script:VLiteS8Root; role = 'drv'; requestStep = 'suffix'; n = 3 } }))) {
            Same (Get-Failure { & $newSeams (& $withResources $case[1]) }) 's8_campaign_seam_refused: plan' "a plan with $($case[0])"
        }
    }
    foreach ($name in @($cases.Keys)) {
        try { $null = & $cases[$name] } catch { $failures.Add("$name : $($_.Exception.Message)") }
    }
    if ($failures.Count -gt 0) { throw "executions reads: $($failures.Count) of $($cases.Count) failed: $($failures -join ' || ')" }
}

function Invoke-SeamsSuite {
    Test-CampaignTransport
    Test-SeamsBuild
    Test-SeamsArm
    Test-SeamsReplicas
    Test-SeamsFault
    Test-SeamsConsole
    Test-SeamsClock
    Test-SeamsCampaign
    Test-SeamsReviewFixes
    Test-SeamsStepRefusal
    Test-SeamsExecutions
}

if ($Sections.Count -gt 0 -and -not $Mutants) {
    # A red run: each named section to its end, every failure named. -File passes a list as one comma-joined string.
    $failed = 0
    foreach ($section in @(foreach ($item in $Sections) { $item.Split([char]',') })) {
        try { & $section; Write-Output "$($section): passed" } catch { $failed++; Write-Output "$($section): FAILED: $($_.Exception.Message)" }
    }
    Write-Output "s8-campaign-seams sections: $failed failed, $script:Checks checks passed"
    if ($failed -gt 0) { exit 1 }
    return
}
Invoke-SeamsSuite
if (-not $Mutants) {
    Exit-VLiteS8AzGuard $azGuard
    Write-Output "s8-campaign-seams: $script:Checks checks passed"
    return
}
# In-memory source copies, at script scope so that each reload replaces the suite's functions: no mutant touches the
# checkout or needs a second process. IDs ending 00 are comment-only controls, which must survive. With -Sections, each
# mutant runs only the named sections, so that a later section is shown to kill it alone.
$seamsPath = Join-Path $PSScriptRoot 's8-campaign-seams.ps1'
$transportPath = Join-Path $PSScriptRoot 's8-arm-transport.ps1'
$sources = @{ seams = [IO.File]::ReadAllText($seamsPath); transport = [IO.File]::ReadAllText($transportPath) }
# -File passes a list as one comma-joined string.
$MutantIds = [string[]]@(foreach ($id in $MutantIds) { $id.Split([char]',') })
$mutantSections = [string[]]@(foreach ($item in $Sections) { $item.Split([char]',') })
$hashes = @{}
foreach ($file in @($seamsPath, $transportPath, $PSCommandPath)) { $hashes[$file] = (Get-FileHash $file).Hash }
$table = @'
S00 @@ seams @@ #Requires -Version 5.1 @@ #Requires -Version 5.1<n># comment-only seams control
S01 @@ seams @@ return ($Value -is [string] -and [string]::Equals($Value, $Expected, [StringComparison]::Ordinal)) @@ return ([string]::Equals([string]$Value, $Expected, [StringComparison]::OrdinalIgnoreCase))
S02 @@ seams @@ if ($keys.Count -ne $allowed.Count) { throw 's8_campaign_seam_refused: request' } @@ <nothing>
S03 @@ seams @@ if ($key -isnot [string] -or -not $allowed.Contains($key)) { throw 's8_campaign_seam_refused: request' } @@ <nothing>
S04 @@ seams @@ if ($Request -isnot [Collections.IDictionary]) { throw 's8_campaign_seam_refused: request' } @@ <nothing>
S05 @@ seams @@ foreach ($known in $script:VLiteS8FaultTargets) { if (Test-VLiteS8CampaignSeamText $Role $known) { return $known } } @@ if ($Role -is [string]) { return $Role }
S06 @@ seams @@ if ($Plan -isnot [Collections.IDictionary] -or $Plan['runId'] -isnot [string] -or $Plan['logWorkspaceCustomerId'] -isnot [string]) { @@ if ($Plan -isnot [Collections.IDictionary]) {
S07 @@ seams @@ } catch { throw 's8_campaign_seam_refused: plan' } @@ } catch { throw }
S08 @@ seams @@ [StringComparison]::Ordinal)) + "&timespan=$script:VLiteS8TimespanPlaceholder" @@ [StringComparison]::Ordinal)) + '&timespan=%3Ctimespan%3E'
S09 @@ seams @@ return ,[string[]]$urls @@ return [string[]]$urls
S10 @@ seams @@ try { return (New-VLiteS8C4Artifact $Bytes $MediaType $Seams.Retention) } catch { throw 's8_campaign_seam_refused: retention' } @@ return (New-VLiteS8C4Artifact $Bytes $MediaType $Seams.Retention)
S11 @@ seams @@ [ordered]@{ method = $Method; path = $Path } @@ [ordered]@{ method = 'GET'; path = $Path }
S12 @@ seams @@ return [ordered]@{ evidence = @($RequestRef) } @@ return [ordered]@{ evidence = @() }
S14 @@ seams @@ if (-not $text.StartsWith('{', [StringComparison]::Ordinal)) { return $null } @@ <nothing>
S16 @@ seams @@ if ($null -ne $document -and $document.Contains('nextLink') -and $null -ne $document['nextLink']) { @@ if ($false) {
S17 @@ seams @@ $document.Contains('nextLink') -and $null -ne $document['nextLink']) { @@ $document.Contains('nextLink')) {
S18 @@ seams @@ if ($List) { @@ if ($false) {
S19 @@ seams @@ -and $Reply['status'] -is [int] -and @@ -and
S20 @@ seams @@ -and $Reply['bytes'] -is [byte[]]) @@ )
S21 @@ seams @@ $observed.Clear() @@ <nothing>
S22 @@ seams @@ if (-not $Read.Contains('status') -or $Read['status'] -ne 200) { return } @@ if (-not $Read.Contains('status')) { return }
S24 @@ seams @@ $pattern = '\A' + [regex]::Escape($Seams.Names[$Role]) + '--[a-z0-9]+(?:-[a-z0-9]+)*\z' @@ $pattern = '\A' + [regex]::Escape($Seams.Names[$Role]) + '--'
S25 @@ seams @@ $revision['name'].Length -le 128 -and @@ $true -and
S26 @@ seams @@ $revision['name'] -cmatch $pattern) @@ $revision['name'] -match $pattern)
S27 @@ seams @@ $path = "$id/revisions?api-version=$($Seams.Api)" @@ $path = "$id/revisions?api-version=2023-05-01"
S28 @@ seams @@ Update-VLiteS8CampaignSeamRevisions $Seams $role $read @@ <nothing>
S29 @@ seams @@ action = 'ReadRaw'; method = 'GET'; path = $path @@ action = 'ReadRaw'; path = $path
S30 @@ seams @@ throw 's8_campaign_seam_refused: kind' @@ return $null
S31 @@ seams @@ -or -not $Seams.Observed[$role].Contains($Request['revision'])) { throw 's8_campaign_seam_refused: revision' } @@ ) { throw 's8_campaign_seam_refused: revision' }
S32 @@ seams @@ if ($Request['revision'] -isnot [string] -or -not @@ if (-not
S33 @@ seams @@ revision = $Request['revision'] }) $requestRef -List) @@ revision = $Request['revision'] }) $requestRef)
S34 @@ seams @@ if (-not (Test-VLiteS8CampaignSeamText $Request['method'] 'POST') -or $path -isnot [string]) { @@ if ($path -isnot [string]) {
S35 @@ seams @@ -or $path -isnot [string]) { throw 's8_campaign_seam_refused: fault' } @@ ) { throw 's8_campaign_seam_refused: fault' }
S36 @@ seams @@ $path.StartsWith("$($Seams.Apps[$candidate])/revisions/", [StringComparison]::Ordinal) @@ $path.StartsWith("$($Seams.Apps[$candidate])/revisions/", [StringComparison]::OrdinalIgnoreCase)
S37 @@ seams @@ if ($slash -lt 1) { throw 's8_campaign_seam_refused: fault' } @@ if ($slash -lt 0) { throw 's8_campaign_seam_refused: fault' }
S38 @@ seams @@ if (-not $Seams.Observed[$role].Contains($revision)) { throw 's8_campaign_seam_refused: revision' } @@ <nothing>
S39 @@ seams @@ if (-not $Seams.FaultPaths.Contains($planned)) { throw 's8_campaign_seam_refused: fault' } @@ <nothing>
S40 @@ seams @@ try { Assert-VLiteS8FaultActionScope $Seams.Plan @([ordered]@{ method = 'POST'; path = $planned }) } catch { throw 's8_campaign_seam_refused: fault' } @@ <nothing>
S41 @@ seams @@ $verb = $tail.Substring(1, $tail.IndexOf([char]'?') - 1) @@ $verb = 'restart'
S43 @@ seams @@ return [ordered]@{ StatusCode = $reply['status']; @@ return [ordered]@{ StatusCode = 202;
S44 @@ seams @@ $responseRef = Save-VLiteS8CampaignSeamBytes $Seams ([byte[]]$reply['bytes']) 'application/json' @@ $responseRef = $requestRef
S45 @@ seams @@ $responseRef = Save-VLiteS8CampaignSeamBytes $Seams $reply['bytes'] 'application/json' @@ $responseRef = $RequestRef
S46 @@ seams @@ if ($columns.Count -ne $Spec.Count) { throw 's8_campaign_seam_refused: console response' } @@ <nothing>
S47 @@ seams @@ if ([string]::Equals($name, 'TimeGenerated', [StringComparison]::Ordinal)) { $type = 'datetime' } @@ <nothing>
S48 @@ seams @@ -or -not (Test-VLiteS8CampaignSeamText $columns[$i]['type'] $Spec[$i][1])) { @@ ) {
S49 @@ seams @@ if (-not (Test-VLiteS8CampaignSeamText $columns[$i]['name'] $Spec[$i][0]) -or -not @@ if (-not
S50 @@ seams @@ if ($cells -isnot [array] -or $cells.Count -ne $Spec.Count) { @@ if ($cells -isnot [array]) {
S51 @@ seams @@ if ($cells -isnot [array] -or $cells.Count -ne $Spec.Count) { @@ if ($cells.Count -ne $Spec.Count) {
S52 @@ seams @@ if ($app -isnot [string] -or -not $Seams.ConsoleApps.Contains($app)) { @@ if ($app -isnot [string]) {
S53 @@ seams @@ if ($null -eq $read -or -not [string]::Equals($read.app, $app, [StringComparison]::Ordinal)) { @@ if ($null -eq $read) {
S54 @@ seams @@ if ($Request['query'] -is [string]) { $null = $Seams.Console.TryGetValue($Request['query'], [ref]$read) } @@ $null = $Seams.Console.TryGetValue([string]$Request['query'], [ref]$read)
S55 @@ seams @@ if ($Value -is [DateTimeOffset] -and [long]$Value.Offset.Ticks -eq 0) { @@ if ($Value -is [DateTimeOffset]) {
S56 @@ seams @@ if ($Value -isnot [DateTime] -or [int]$Value.Kind -ne [int][DateTimeKind]::Utc) { @@ if ($Value -isnot [DateTime]) {
S57 @@ seams @@ ([Text.Encoding]::UTF8.GetBytes($Query)) 'text/plain' @@ ([Text.Encoding]::UTF8.GetBytes($Query)) 'application/json'
S58 @@ seams @@ $prefix = $read.url.Substring(0, $read.url.Length - $script:VLiteS8TimespanPlaceholder.Length) @@ $prefix = $read.url.Substring(0, $read.url.Length - 1)
S59 @@ seams @@ [int]$attempt -le [int]$script:VLiteS8LogAccessAttempts; @@ [int]$attempt -le 4;
S60 @@ seams @@ if ([int]$attempt -gt 1) { $null = & $Seams.Channel.Sleep $script:VLiteS8LogAccessIntervalSeconds } @@ <nothing>
S61 @@ seams @@ catch { throw 's8_campaign_seam_refused: console clock' } @@ catch { throw }
S62 @@ seams @@ Get-VLiteS8LogTimespan $NotBefore (& $Seams.Channel.Clock) @@ Get-VLiteS8LogTimespan $NotBefore.AddMinutes(5) (& $Seams.Channel.Clock)
S65 @@ seams @@ if ($null -eq $response) { continue } @@ <nothing>
S66 @@ seams @@ if ($response -isnot [Collections.IDictionary] -or $response['StatusCode'] -isnot [int] -or $response['Body'] -isnot [byte[]]) { @@ if ($response -isnot [Collections.IDictionary]) {
S67 @@ seams @@ -or ($status -ge 500 -and $status -le 599)) { continue } @@ ) { continue }
S68 @@ seams @@ -and $status -le 599)) @@ -and $status -le 600))
S69 @@ seams @@ -or $status -eq 429 -or @@ -or
S70 @@ seams @@ if ($status -ne 200) { throw 's8_campaign_seam_refused: console status' } @@ <nothing>
S71 @@ seams @@ $responseRef = Save-VLiteS8CampaignSeamBytes $Seams $response['Body'] 'application/json' @@ $responseRef = $queryRef
S72 @@ seams @@ return [ordered]@{ rows = $rows; @@ return [ordered]@{ rows = @();
S73 @@ seams @@ throw 's8_campaign_seam_refused: console unanswered' @@ return [ordered]@{ rows = @(); evidence = @($queryRef) }
S74 @@ seams @@ if ($now -isnot [DateTime] -or [int]$now.Kind -ne [int][DateTimeKind]::Utc) { throw 's8_campaign_seam_refused: clock' } @@ if ($now -isnot [DateTime]) { throw 's8_campaign_seam_refused: clock' }
S75 @@ seams @@ $script:VLiteS8CampaignSeamMaxSleep = 3600 @@ $script:VLiteS8CampaignSeamMaxSleep = 3601
S76 @@ seams @@ ($Seconds -isnot [int] -and $Seconds -isnot [long]) -or @@ $false -or
S77 @@ seams @@ $Seconds -lt 1 -or @@ $Seconds -lt 0 -or
S78 @@ seams @@ if ($null -eq $Transport) { throw 's8_campaign_seam_refused: transport' } @@ <nothing>
S79 @@ seams @@ try { Assert-VLiteS8LogChannel $LogChannel } catch { throw 's8_campaign_seam_refused: channel' } @@ <nothing>
S80 @@ seams @@ if ($Retention -isnot [Collections.IDictionary] -or $Retention['Publish'] -isnot [scriptblock]) { throw 's8_campaign_seam_refused: retention' } @@ <nothing>
S81 @@ seams @@ if (-not [string]::Equals($LogChannel.WorkspaceCustomerId, $Plan['logWorkspaceCustomerId'], [StringComparison]::Ordinal)) { @@ if ($false) {
S82 @@ seams @@ fault = $fault; target = $role @@ fault = $fault; target = 'w0'
S83 @@ seams @@ foreach ($read in $reads) { $console[$read.query] = $read; @@ foreach ($read in @($reads | Select-Object -First 1)) { $console[$read.query] = $read;
S84 @@ seams @@ if ($targets.Count -ne $expected.Count) { throw 's8_campaign_seam_refused: transport' } @@ <nothing>
S85 @@ seams @@ if (-not (Test-VLiteS8CampaignSeamText $targets[$i] $expected[$i])) { throw 's8_campaign_seam_refused: transport' } @@ <nothing>
S86 @@ seams @@ [Array]::Sort($expected, [StringComparer]::Ordinal) @@ <nothing>
S87 @@ seams @@ })) } catch { throw 's8_campaign_seam_refused: transport' } @@ })) } catch { throw }
N01 @@ seams @@ @('System.Net.Http.HttpRequestException', 'System.IO.IOException', @@ @('System.IO.IOException',
N02 @@ seams @@ 'System.Net.Http.HttpRequestException', 'System.IO.IOException', 'System.OperationCanceledException') @@ 'System.Net.Http.HttpRequestException', 'System.OperationCanceledException')
N03 @@ seams @@ 'System.IO.IOException', 'System.OperationCanceledException') @@ 'System.IO.IOException')
N04 @@ seams @@ @('malformed ARM response', 'ARM response is not valid UTF-8', 'oversized ARM response', 's8_log_refused: oversized') @@ @('ARM response is not valid UTF-8', 'oversized ARM response', 's8_log_refused: oversized')
N05 @@ seams @@ @('malformed ARM response', 'ARM response is not valid UTF-8', 'oversized ARM response', 's8_log_refused: oversized') @@ @('malformed ARM response', 'oversized ARM response', 's8_log_refused: oversized')
N06 @@ seams @@ if ([string]::Equals([string]$ErrorRecord.Exception.Message, $script:VLiteS8BodyDeadlineError, [StringComparison]::Ordinal)) { return $true } @@ <nothing>
N07 @@ seams @@ while ($exception -is [Management.Automation.MethodInvocationException] -and $null -ne $exception.InnerException) { $exception = $exception.InnerException } @@ <nothing>
N08 @@ seams @@ $null -ne $type; $type = $type.BaseType) { @@ $null -ne $type; $type = $null) {
N09 @@ seams @@ if ([Array]::IndexOf([string[]]$script:VLiteS8CampaignSeamUnusable, [string]$exception.Message) -ge 0) { return $true } @@ if (@($script:VLiteS8CampaignSeamUnusable -eq [string]$exception.Message).Count -gt 0) { return $true }
N10 @@ seams @@ while ($exception -is [Management.Automation.MethodInvocationException] -and $null -ne $exception.InnerException) { @@ while ($null -ne $exception.InnerException) {
N11 @@ seams @@ [Array]::IndexOf([string[]]$script:VLiteS8CampaignSeamNoAnswerTypes, $type.FullName) -ge 0 @@ [Array]::IndexOf([string[]]$script:VLiteS8CampaignSeamNoAnswerTypes, $type.Name) -ge 0
N12 @@ seams @@ for ($type = $exception.GetType(); @@ for ($type = $exception.GetType().BaseType;
N13 @@ seams @@ @('malformed ARM response', 'ARM response is not valid UTF-8', 'oversized ARM response', 's8_log_refused: oversized') @@ @('malformed ARM response', 'ARM response is not valid UTF-8', 's8_log_refused: oversized')
N14 @@ seams @@ @('malformed ARM response', 'ARM response is not valid UTF-8', 'oversized ARM response', 's8_log_refused: oversized') @@ @('malformed ARM response', 'ARM response is not valid UTF-8', 'oversized ARM response')
N15 @@ seams @@ [string]::Equals([string]$ErrorRecord.Exception.Message, $script:VLiteS8BodyDeadlineError, [StringComparison]::Ordinal) @@ ([string]$ErrorRecord.Exception.Message -ceq $script:VLiteS8BodyDeadlineError)
N16 @@ seams @@ [string]::Equals([string]$ErrorRecord.Exception.Message, $script:VLiteS8BodyDeadlineError, [StringComparison]::Ordinal) @@ [string]::Equals([string]$ErrorRecord.Exception.Message, $script:VLiteS8BodyDeadlineError, [StringComparison]::OrdinalIgnoreCase)
N17 @@ seams @@ [Array]::IndexOf([string[]]$script:VLiteS8CampaignSeamUnusable, [string]$exception.Message) -ge 0 @@ @($script:VLiteS8CampaignSeamUnusable -ceq [string]$exception.Message).Count -gt 0
R01 @@ seams @@ if ([string]::Equals([string]$ErrorRecord.Exception.Message, $script:VLiteS8BodyDeadlineError, [StringComparison]::Ordinal)) { return $true } @@ if ([string]::Equals([string]$ErrorRecord.Exception.Message, $script:VLiteS8BodyDeadlineError, [StringComparison]::Ordinal)) { return $true }<n>    if (([string]$ErrorRecord.Exception.Message).StartsWith('s8_go_refused', [StringComparison]::Ordinal)) { return $true }
R02 @@ seams @@ if ([string]::Equals([string]$ErrorRecord.Exception.Message, $script:VLiteS8BodyDeadlineError, [StringComparison]::Ordinal)) { return $true } @@ if ([string]::Equals([string]$ErrorRecord.Exception.Message, $script:VLiteS8BodyDeadlineError, [StringComparison]::Ordinal)) { return $true }<n>    if (([string]$ErrorRecord.Exception.Message).StartsWith('s8_arm_refused', [StringComparison]::Ordinal)) { return $true }
R03 @@ seams @@ if ([string]::Equals([string]$ErrorRecord.Exception.Message, $script:VLiteS8BodyDeadlineError, [StringComparison]::Ordinal)) { return $true } @@ if ([string]::Equals([string]$ErrorRecord.Exception.Message, $script:VLiteS8BodyDeadlineError, [StringComparison]::Ordinal)) { return $true }<n>    if (([string]$ErrorRecord.Exception.Message).StartsWith('unsupported ARM method', [StringComparison]::Ordinal)) { return $true }
R04 @@ seams @@ if ([string]::Equals([string]$ErrorRecord.Exception.Message, $script:VLiteS8BodyDeadlineError, [StringComparison]::Ordinal)) { return $true } @@ if ([string]::Equals([string]$ErrorRecord.Exception.Message, $script:VLiteS8BodyDeadlineError, [StringComparison]::Ordinal)) { return $true }<n>    if (([string]$ErrorRecord.Exception.Message).StartsWith('no ARM token', [StringComparison]::Ordinal)) { return $true }
R05 @@ seams @@ if ([string]::Equals([string]$ErrorRecord.Exception.Message, $script:VLiteS8BodyDeadlineError, [StringComparison]::Ordinal)) { return $true } @@ if ([string]::Equals([string]$ErrorRecord.Exception.Message, $script:VLiteS8BodyDeadlineError, [StringComparison]::Ordinal)) { return $true }<n>    if (([string]$ErrorRecord.Exception.Message).StartsWith('s8_log_refused', [StringComparison]::Ordinal)) { return $true }
R06 @@ seams @@ if ([string]::Equals([string]$ErrorRecord.Exception.Message, $script:VLiteS8BodyDeadlineError, [StringComparison]::Ordinal)) { return $true } @@ if ([string]::Equals([string]$ErrorRecord.Exception.Message, $script:VLiteS8BodyDeadlineError, [StringComparison]::Ordinal)) { return $true }<n>    if (([string]$ErrorRecord.Exception.Message).StartsWith('oversized ARM response', [StringComparison]::Ordinal)) { return $true }
R07 @@ seams @@ if ([string]::Equals([string]$ErrorRecord.Exception.Message, $script:VLiteS8BodyDeadlineError, [StringComparison]::Ordinal)) { return $true } @@ if ([string]::Equals([string]$ErrorRecord.Exception.Message, $script:VLiteS8BodyDeadlineError, [StringComparison]::Ordinal)) { return $true }<n>    if ($ErrorRecord.Exception -is [InvalidOperationException]) { return $true }
R08 @@ seams @@ if ([string]::Equals([string]$ErrorRecord.Exception.Message, $script:VLiteS8BodyDeadlineError, [StringComparison]::Ordinal)) { return $true } @@ if ([string]::Equals([string]$ErrorRecord.Exception.Message, $script:VLiteS8BodyDeadlineError, [StringComparison]::Ordinal)) { return $true }<n>    if ($ErrorRecord.Exception.InnerException -is [UriFormatException]) { return $true }
R09 @@ seams @@ if ([string]::Equals([string]$ErrorRecord.Exception.Message, $script:VLiteS8BodyDeadlineError, [StringComparison]::Ordinal)) { return $true } @@ if ([string]::Equals([string]$ErrorRecord.Exception.Message, $script:VLiteS8BodyDeadlineError, [StringComparison]::Ordinal)) { return $true }<n>    if ($ErrorRecord.Exception -is [AggregateException]) { return $true }
R10 @@ seams @@ if ([string]::Equals([string]$ErrorRecord.Exception.Message, $script:VLiteS8BodyDeadlineError, [StringComparison]::Ordinal)) { return $true } @@ if ([string]::Equals([string]$ErrorRecord.Exception.Message, $script:VLiteS8BodyDeadlineError, [StringComparison]::Ordinal)) { return $true }<n>    if (([string]$ErrorRecord.Exception.Message).StartsWith('System.IO.IOException', [StringComparison]::Ordinal)) { return $true }
R12 @@ seams @@ if ([string]::Equals([string]$ErrorRecord.Exception.Message, $script:VLiteS8BodyDeadlineError, [StringComparison]::Ordinal)) { return $true } @@ if ([string]::Equals([string]$ErrorRecord.Exception.Message, $script:VLiteS8BodyDeadlineError, [StringComparison]::Ordinal)) { return $true }<n>    if (([string]$ErrorRecord.Exception.Message).StartsWith('Malformed', [StringComparison]::Ordinal)) { return $true }
L01 @@ seams @@ return ($inner -is [IO.FileNotFoundException] -or $inner -is [IO.FileLoadException]) @@ return ($inner -is [IO.FileLoadException])
L02 @@ seams @@ return ($inner -is [IO.FileNotFoundException] -or $inner -is [IO.FileLoadException]) @@ return ($inner -is [IO.FileNotFoundException])
L03 @@ seams @@ return ($inner -is [IO.FileNotFoundException] -or $inner -is [IO.FileLoadException]) @@ return ($inner.GetType() -eq [IO.FileNotFoundException] -or $inner.GetType() -eq [IO.FileLoadException])
L04 @@ seams @@ while ($inner -is [Management.Automation.MethodInvocationException] -and $null -ne $inner.InnerException) { $inner = $inner.InnerException } @@ <nothing>
L05 @@ seams @@ if (Test-VLiteS8CampaignSeamLoadFailure $ErrorRecord) { return $false } @@ if ((Test-VLiteS8CampaignSeamLoadFailure $ErrorRecord) -and -not (Test-VLiteS8ArmNoResponse $ErrorRecord)) { return $false }
L06 @@ seams @@ if (Test-VLiteS8CampaignSeamLoadFailure $ErrorRecord) { return $false } @@ if ((Test-VLiteS8CampaignSeamLoadFailure $ErrorRecord) -and [Array]::IndexOf([string[]]$script:VLiteS8CampaignSeamUnusable, [string]$ErrorRecord.Exception.Message) -lt 0) { return $false }
L07 @@ seams @@ if (Test-VLiteS8CampaignSeamLoadFailure $ErrorRecord) { return $false } @@ <nothing>
K01 @@ seams @@ return [ordered]@{ rows = $rows; evidence = @($queryRef, $responseRef) } @@ return [ordered]@{ rows = $rows; evidence = @($responseRef) }
K02 @@ seams @@ return [ordered]@{ rows = $rows; evidence = @($queryRef, $responseRef) } @@ return [ordered]@{ rows = $rows; evidence = @($queryRef) }
Z01 @@ seams @@ throw "s8_campaign_seam_stopped: the POST was sent and answered $([int]$reply['status']), but its response was not retained" @@ throw 's8_campaign_seam_refused: retention'
Z02 @@ seams @@ answered $([int]$reply['status']), but @@ answered, but
B01 @@ seams @@ if ([long]$notBefore.Ticks -gt [long]$now.Ticks) { @@ if ([long]$notBefore.Ticks -gt [long]$now.AddTicks([TimeSpan]::TicksPerSecond - 1).Ticks - [long]$now.AddTicks([TimeSpan]::TicksPerSecond - 1).Ticks % [TimeSpan]::TicksPerSecond) {
B02 @@ seams @@ if ([long]$notBefore.Ticks -lt [long]$now.Ticks - [long]$Seams.WindowSeconds @@ if ([long]$notBefore.Ticks -lt [long]$now.Ticks - [long]$now.Ticks % [TimeSpan]::TicksPerSecond - [long]$Seams.WindowSeconds
C01 @@ seams @@ $reply = & $Seams.Transport $Call } catch { if (-not (Test-VLiteS8CampaignSeamNoAnswer $_)) { throw 's8_campaign_seam_refused: arm sender' } } @@ $reply = & $Seams.Transport $Call } catch { }
C02 @@ seams @@ verb = $verb }) } catch { if (-not (Test-VLiteS8CampaignSeamNoAnswer $_)) { throw 's8_campaign_seam_refused: arm sender' } } @@ verb = $verb }) } catch { }
C03 @@ seams @@ catch { if (-not (Test-VLiteS8CampaignSeamNoAnswer $_)) { throw 's8_campaign_seam_refused: console sender' } } @@ catch { }
C04 @@ seams @@ catch { if (-not (Test-VLiteS8CampaignSeamNoAnswer $_)) { throw 's8_campaign_seam_refused: console sender' } } @@ catch { throw 's8_campaign_seam_refused: console sender' }
C05 @@ seams @@ $reply = & $Seams.Transport $Call } catch { if (-not (Test-VLiteS8CampaignSeamNoAnswer $_)) { throw 's8_campaign_seam_refused: arm sender' } } @@ $reply = & $Seams.Transport $Call } catch { throw 's8_campaign_seam_refused: arm sender' }
C06 @@ seams @@ verb = $verb }) } catch { if (-not (Test-VLiteS8CampaignSeamNoAnswer $_)) { throw 's8_campaign_seam_refused: arm sender' } } @@ verb = $verb }) } catch { throw 's8_campaign_seam_refused: arm sender' }
C07 @@ seams @@ return [ordered]@{ evidence = @($requestRef) } @@ return [ordered]@{ evidence = @() }
I01 @@ seams @@ ([ordered]@{ intent = [ordered]@{ method = $Method; path = $Path } }) @@ ([ordered]@{ method = $Method; path = $Path })
W01 @@ seams @@ $appRef = Save-VLiteS8CampaignSeamRequest $Seams 'GET' $path @@ $appRef = $null; try { $appRef = Save-VLiteS8CampaignSeamRequest $Seams 'GET' $path } catch { }
W02 @@ seams @@ $requestRef = Save-VLiteS8CampaignSeamRequest $Seams 'GET' "$id/revisions/$($Request['revision'])/replicas?api-version=$($Seams.Api)" @@ $requestRef = $null; try { $requestRef = Save-VLiteS8CampaignSeamRequest $Seams 'GET' "$id/revisions/$($Request['revision'])/replicas?api-version=$($Seams.Api)" } catch { }
W03 @@ seams @@ $requestRef = Save-VLiteS8CampaignSeamRequest $Seams 'GET' $path @@ $requestRef = $null; try { $requestRef = Save-VLiteS8CampaignSeamRequest $Seams 'GET' $path } catch { }
W04 @@ seams @@ $requestRef = Save-VLiteS8CampaignSeamRequest $Seams 'POST' $path @@ $requestRef = $null; try { $requestRef = Save-VLiteS8CampaignSeamRequest $Seams 'POST' $path } catch { }
W05 @@ seams @@ $queryRef = Save-VLiteS8CampaignSeamBytes $Seams ([Text.Encoding]::UTF8.GetBytes($Query)) 'text/plain' @@ $queryRef = $null; try { $queryRef = Save-VLiteS8CampaignSeamBytes $Seams ([Text.Encoding]::UTF8.GetBytes($Query)) 'text/plain' } catch { }
P01 @@ seams @@ $keys = @($Request.PSBase.Keys) @@ $keys = @($Request.Keys)
P02 @@ transport @@ $names = @($Request.PSBase.Keys) @@ $names = @($Request.Keys)
A01 @@ seams @@ [Array]::IndexOf([string[]]$script:VLiteS8CampaignRefusalSteps, $entry['requestStep']) -lt 0) { continue } @@ $entry['name'] -cnotmatch '-drv-(?:xfer|stage)-[0-9]+\z') { continue }
A02 @@ seams @@ $script:VLiteS8CampaignRefusalSteps = @('xfer', 'stage') @@ $script:VLiteS8CampaignRefusalSteps = @('xfer', 'stage', 'work')
A03 @@ seams @@ try { Assert-VLiteS8LogExecution $read.job $execution } catch { throw 's8_campaign_seam_refused: console execution' } @@ <nothing>
A04 @@ seams @@ if (-not (Test-VLiteS8CampaignSeamText $Request['query'] $query)) { throw 's8_campaign_seam_refused: console query' } @@ <nothing>
A05 @@ seams @@ if ([long]$notBefore.Ticks -gt [long]$now.Ticks) { throw 's8_campaign_seam_refused: console not-before' } @@ <nothing>
A06 @@ seams @@ if ([long]$notBefore.Ticks -gt [long]$now.Ticks) { @@ if ([long]$notBefore.Ticks -ge [long]$now.Ticks) {
A07 @@ seams @@ if ([long]$notBefore.Ticks -lt [long]$now.Ticks - [long]$Seams.WindowSeconds * [TimeSpan]::TicksPerSecond) { throw 's8_campaign_seam_refused: console not-before' } @@ <nothing>
A08 @@ seams @@ if ([long]$notBefore.Ticks -lt [long]$now.Ticks - @@ if ([long]$notBefore.Ticks -le [long]$now.Ticks -
A09 @@ seams @@ return [long][Math]::Floor([double]$value) @@ return [long][Math]::Ceiling([double]$value)
A10 @@ seams @@ [double]$value -le [double]$script:VLiteS8CapacityActiveSeconds @@ [double]$value -le [double]$script:VLiteS8CapacityActiveSeconds + 1
A11 @@ seams @@ [double]$value -ge 1 -and @@ [double]$value -gt 0 -and
A12 @@ seams @@ if (($value -isnot [int] -and $value -isnot [long] -and $value -isnot [double] -and $value -isnot [decimal]) -or @@ if ($false -or
A13 @@ seams @@ if (-not [string]::Equals($prefix + 'T', (Get-VLiteS8LogUrl $Seams.Plan['logWorkspaceCustomerId'] $query 'T'), [StringComparison]::Ordinal)) { @@ if ($false) {
A14 @@ seams @@ $prefix = $template.Replace($script:VLiteS8ExecutionPlaceholder, $execution) @@ $prefix = $template
A15 @@ seams @@ .Replace("$job-0-", "$script:VLiteS8ExecutionPlaceholder-") @@ <nothing>
A16 @@ seams @@ url = $url + "&timespan=$script:VLiteS8TimespanPlaceholder" @@ url = $url + '&timespan=%3Ctimespan%3E'
A17 @@ seams @@ if ($job -isnot [string] -or -not $seen.Add($job)) { throw 's8_campaign_seam_refused: plan' } @@ if ($job -isnot [string]) { throw 's8_campaign_seam_refused: plan' }
A18 @@ seams @@ if ($Plan -isnot [Collections.IDictionary] -or $Plan['resources'] -isnot [array]) { throw 's8_campaign_seam_refused: plan' } @@ if ($Plan -isnot [Collections.IDictionary]) { throw 's8_campaign_seam_refused: plan' }
A19 @@ seams @@ if (Test-VLiteS8CampaignSeamField $Request 'job') { return (Invoke-VLiteS8CampaignReadStepRefusal $Seams $Request) } @@ <nothing>
A20 @@ seams @@ foreach ($read in (Get-VLiteS8CampaignRefusalReads $Plan)) { $refusals[$read.job] = $read } @@ <nothing>
A21 @@ seams @@ $read.url }) + @(foreach ($read in (Get-VLiteS8CampaignRefusalReads $Plan)) { $read.url }) @@ $read.url })
A22 @@ seams @@ [long]$Seams.WindowSeconds * [TimeSpan]::TicksPerSecond @@ [long]$Seams.WindowSeconds * [TimeSpan]::TicksPerMinute
A23 @@ seams @@ $refusalColumns = @($script:VLiteS8LogSchema.Columns) + @(, $script:VLiteS8LogSchema.IngestionColumn) @@ $refusalColumns = @($script:VLiteS8LogSchema.Columns)
A24 @@ seams @@ $prefix $notBefore $Seams.RefusalColumns) @@ $prefix $notBefore $Seams.ConsoleColumns)
A25 @@ seams @@ if ($now -isnot [DateTime] -or [int]$now.Kind -ne [int][DateTimeKind]::Utc) { throw 's8_campaign_seam_refused: console clock' } @@ <nothing>
A26 @@ seams @@ $refusals = [Collections.Generic.Dictionary[string, object]]::new([StringComparer]::Ordinal) @@ $refusals = [Collections.Generic.Dictionary[string, object]]::new([StringComparer]::OrdinalIgnoreCase)
A27 @@ seams @@ if ($Request['job'] -is [string]) { $null = $Seams.Refusals.TryGetValue($Request['job'], [ref]$read) } @@ $null = $Seams.Refusals.TryGetValue([string]$Request['job'], [ref]$read)
A28 @@ seams @@ if ($null -eq $url) { throw 's8_campaign_seam_refused: plan' } @@ <nothing>
A29 @@ seams @@ try { $url = Get-VLiteS8LogUrl $Plan['logWorkspaceCustomerId'] (Get-VLiteS8CampaignStepRefusalQuery $job "$job-0") 'T' } catch { $url = $null } @@ $url = Get-VLiteS8LogUrl $Plan['logWorkspaceCustomerId'] (Get-VLiteS8CampaignStepRefusalQuery $job "$job-0") 'T'
A30 @@ seams @@ $template = $read.url.Substring(0, $read.url.Length - $script:VLiteS8TimespanPlaceholder.Length) @@ $template = $read.url.Substring(0, $read.url.Length - 1)
A31 @@ seams @@ if ($null -eq $read) { throw 's8_campaign_seam_refused: console job' } @@ <nothing>
A32 @@ seams @@ -not ([double]$value -ge 1 -and [double]$value -le [double]$script:VLiteS8CapacityActiveSeconds) @@ ([double]$value -lt 1 -or [double]$value -gt [double]$script:VLiteS8CapacityActiveSeconds)
A33 @@ seams @@ if ($Plan['limits'] -is [Collections.IDictionary]) { $value = $Plan['limits']['activeSeconds'] } @@ $value = $Plan['limits']['activeSeconds']
X01 @@ seams @@ if ([Array]::IndexOf($steps, $entry['requestStep']) -lt 0) { throw 's8_campaign_seam_refused: plan' } @@ <nothing>
X02 @@ seams @@ [Array]::IndexOf($steps, $entry['requestStep']) -lt 0 @@ @($steps -eq $entry['requestStep']).Count -eq 0
X03 @@ seams @@ if ($job -isnot [string] -or $jobs.ContainsKey($job)) { @@ if ($jobs.ContainsKey($job)) {
X04 @@ seams @@ if (-not (Test-VLiteS8CampaignSeamText $entry['id'] "$script:VLiteS8Root/providers/Microsoft.App/jobs/$job")) { throw 's8_campaign_seam_refused: plan' } @@ <nothing>
X05 @@ seams @@ -or $jobs.ContainsKey($job)) { @@ ) {
X06 @@ seams @@ try { $path = Get-VLiteS8ArmJobPath $entry['id'] 'executions' } catch { $path = $null } @@ $path = "$($entry['id'])/executions?api-version=$($script:VLiteS8ArmApi['Microsoft.App/jobs'])"
X07 @@ seams @@ if ($null -eq $path) { throw 's8_campaign_seam_refused: plan' } @@ <nothing>
X08 @@ seams @@ if ($entry -isnot [Collections.IDictionary] -or $null -eq $entry['requestStep']) { continue } @@ if ($entry -isnot [Collections.IDictionary]) { continue }
X09 @@ seams @@ $jobs = [Collections.Generic.Dictionary[string, string]]::new([StringComparer]::Ordinal) @@ $jobs = [Collections.Generic.Dictionary[string, string]]::new([StringComparer]::OrdinalIgnoreCase)
X10 @@ seams @@ if (Test-VLiteS8CampaignSeamText $Request['kind'] 'executions') { return @@ if ($true) { return
X11 @@ seams @@ Test-VLiteS8CampaignSeamText $Request['kind'] 'executions' @@ [string]::Equals([string]$Request['kind'], 'executions', [StringComparison]::OrdinalIgnoreCase)
X12 @@ seams @@ if ($Job -is [string]) { $null = $Seams.Jobs.TryGetValue($Job, [ref]$path) } @@ $null = $Seams.Jobs.TryGetValue([string]$Job, [ref]$path)
X13 @@ seams @@ if ($null -eq $path) { throw 's8_campaign_seam_refused: job' } @@ <nothing>
X14 @@ seams @@ $executionsRef = Save-VLiteS8CampaignSeamRequest $Seams 'GET' $path @@ $executionsRef = $null; try { $executionsRef = Save-VLiteS8CampaignSeamRequest $Seams 'GET' $path } catch { }
X15 @@ seams @@ path = $path }) $executionsRef) @@ path = $path }) $executionsRef -List)
X16 @@ seams @@ $jobs = Get-VLiteS8CampaignRequestJobs $Plan @@ $jobs = [Collections.Generic.Dictionary[string, string]]::new()
X17 @@ seams @@ 'executions' } catch { $path = $null } @@ 'start' } catch { $path = $null }
J01 @@ seams @@ if ($Job -is [string]) { $null = $Seams.Jobs.TryGetValue($Job, [ref]$path) } @@ if ($Job -is [string]) { foreach ($key in $Seams.Jobs.Keys) { if ($key -ceq $Job) { $path = $Seams.Jobs[$key] } } }
J02 @@ seams @@ if ($Job -is [string]) { $null = $Seams.Jobs.TryGetValue($Job, [ref]$path) } @@ if ($Job -is [string] -and @($Seams.Jobs.Keys) -ccontains $Job) { $path = Get-VLiteS8ArmJobPath "$script:VLiteS8Root/providers/Microsoft.App/jobs/$Job" 'executions' }
J03 @@ seams @@ $jobs = [Collections.Generic.Dictionary[string, string]]::new([StringComparer]::Ordinal) @@ $jobs = [Collections.Generic.Dictionary[string, string]]::new([StringComparer]::InvariantCulture)
J04 @@ seams @@ if ($Request['job'] -is [string]) { $null = $Seams.Refusals.TryGetValue($Request['job'], [ref]$read) } @@ if ($Request['job'] -is [string]) { foreach ($key in $Seams.Refusals.Keys) { if ($key -ceq $Request['job']) { $read = $Seams.Refusals[$key] } } }
J05 @@ seams @@ $refusals = [Collections.Generic.Dictionary[string, object]]::new([StringComparer]::Ordinal) @@ $refusals = [Collections.Generic.Dictionary[string, object]]::new([StringComparer]::InvariantCulture)
T00 @@ transport @@ #Requires -Version 5.1 @@ #Requires -Version 5.1<n># comment-only transport control
T01 @@ transport @@ -not (Test-VLiteS8ArmRevisionActionPath $State $Path)) { @@ $true) {
T02 @@ transport @@ if ($Path.Length -gt 1024) { return $false } @@ <nothing>
T03 @@ transport @@ (?:restart|activate|deactivate)\?api-version=' @@ (?:restart|activate|deactivate|stop)\?api-version='
T04 @@ transport @@ [regex]::Escape("$id/revisions/$name--") @@ [regex]::Escape("$id/revisions/")
T05 @@ transport @@ + '\z')) { return $true } @@ )) { return $true }
T06 @@ transport @@ if ($Path -cmatch ($action + @@ if ($Path -match ($action +
T07 @@ transport @@ ($action + [regex]::Escape($script:VLiteS8ArmApi['Microsoft.App/containerApps']) + '\z') @@ ($action + '\d{4}-\d{2}-\d{2}\z')
T08 @@ transport @@ if ($names.Count -ne $allowed.Count) { throw 's8_arm_refused: campaign request fields' } @@ <nothing>
T09 @@ transport @@ if ($name -isnot [string] -or -not $allowed.Contains($name)) { throw 's8_arm_refused: campaign request fields' } @@ <nothing>
T10 @@ transport @@ if ($State.RunFaults.Count -eq 0) { throw 's8_arm_refused: revision action: not a Run transport' } @@ <nothing>
T11 @@ transport @@ -not $State.RunFaults.Contains($Request['id'])) { @@ $false) {
T12 @@ transport @@ if ($Request['id'] -isnot [string] -or -not $State.RunFaults.Contains @@ if (-not $State.RunFaults.Contains
T13 @@ transport @@ @('restart', 'activate', 'deactivate'), $Request['verb'] @@ @('restart', 'activate', 'deactivate', 'stop'), $Request['verb']
T15 @@ transport @@ if ($Revision -isnot [string] -or $Revision.Length -gt 128 @@ if ($Revision.Length -gt 128
T16 @@ transport @@ -or $Revision.Length -gt 128 -or $Revision -cnotmatch $grammar) @@ -or $Revision -cnotmatch $grammar)
T17 @@ transport @@ $Revision -cnotmatch $grammar) @@ $Revision -notmatch $grammar)
T18 @@ transport @@ $grammar = '\A' + [regex]::Escape($name) + '--[a-z0-9]+(?:-[a-z0-9]+)*\z' @@ $grammar = '\A[a-z0-9-]+\z'
T19 @@ transport @@ Invoke-VLiteS8Arm $State 'POST' $path $null @@ Invoke-VLiteS8Arm $State 'GET' $path $null
T20 @@ transport @@ if ($id -isnot [string] -or -not $State.Owned.Contains($id) -or @@ if (-not $State.Owned.Contains($id) -or
T21 @@ transport @@ -not $State.Owned.Contains($id) -or @@ $false -or
T22 @@ transport @@ -not [string]::Equals((Get-VLiteS8ArmType $id), 'Microsoft.App/containerApps', [StringComparison]::Ordinal)) { @@ $false) {
T23 @@ transport @@ (ConvertTo-VLiteS8ArmRawReply (Invoke-VLiteS8Arm $State 'GET' $path $null)) @@ (ConvertTo-VLiteS8ArmRawReply (Invoke-VLiteS8Arm $State 'POST' $path $null))
T24 @@ transport @@ $Request['revision'] 'replicas' @@ $Request['revision'] 'replica'
T25 @@ transport @@ function Get-VLiteS8ArmRunFaultTargets($State, $Request) { @@ function Get-VLiteS8ArmRunFaultTargets($State, $Request) {<n>    function Assert-VLiteS8ArmCampaignRequest { }
T26 @@ transport @@ [Array]::Sort($targets, [StringComparer]::Ordinal) @@ <nothing>
T27 @@ transport @@ ([0-9a-f]{12})-(?:w0|gw)\z' @@ ([0-9a-f]{12})-[a-z0-9]+\z'
T28 @@ transport @@ -not $owned.Contains($id) -or @@ $false -or
T29 @@ transport @@ [Array]::IndexOf([string[]]@($RunTokens), $match.Groups[1].Value) -lt 0 -or @@ $false -or
T30 @@ transport @@ -not $runFaults.Add($id)) { throw @@ -not ($runFaults.Add($id) -or $true)) { throw
T31 @@ transport @@ RunFaults = $runFaults @@ RunFaults = [Collections.Generic.HashSet[string]]::new()
T32 @@ transport @@ if ([string]::Equals($Request.action, 'RevisionAction', [StringComparison]::Ordinal)) { return (Invoke-VLiteS8ArmRevisionAction $state $Request) } @@ <nothing>
'@
$killed = 0
$controls = 0
$wrong = [Collections.Generic.List[string]]::new()
try {
    foreach ($line in ($table -split '\r?\n')) {
        $parts = $line -split ' @@ '
        if ($parts.Count -ne 4 -or -not $sources.ContainsKey($parts[1])) { throw "malformed seams mutant: $line" }
        if ($MutantIds.Count -gt 0 -and [Array]::IndexOf([string[]]$MutantIds, $parts[0]) -lt 0) { continue }
        $text = $sources[$parts[1]]
        $find = $parts[2]
        if ([regex]::Matches($text, [regex]::Escape($find)).Count -ne 1) { throw "seams mutant $($parts[0]) has no unique anchor" }
        $replace = $parts[3].Replace('<nothing>', '').Replace('<n>', [Environment]::NewLine)
        . ([scriptblock]::Create($sources['transport']))
        . ([scriptblock]::Create($sources['seams']))
        . ([scriptblock]::Create($text.Replace($find, $replace)))
        # A fresh run: no refusing retention left over from a mutant that failed mid-case.
        $script:PublishThrows = $false
        $failure = ''
        try {
            if ($mutantSections.Count -gt 0) { foreach ($section in $mutantSections) { & $section } } else { Invoke-SeamsSuite }
        } catch { $failure = [string]$_.Exception.Message }
        if ($parts[0].EndsWith('00', [StringComparison]::Ordinal)) {
            if ($failure.Length -eq 0) { $controls++ } else { $wrong.Add("$($parts[0]): $failure") }
        } elseif ($failure.Length -gt 0) {
            $killed++
            Write-Output "$($parts[0]) killed: $($failure.Substring(0, [Math]::Min(240, $failure.Length)))"
        } else { $wrong.Add("$($parts[0]) survived") }
    }
} finally {
    . ([scriptblock]::Create($sources['transport']))
    . ([scriptblock]::Create($sources['seams']))
}
foreach ($file in @($hashes.Keys)) { Assert ((Get-FileHash $file).Hash -ceq $hashes[$file]) "mutants changed $file" }
if ($wrong.Count -gt 0) { throw "s8-campaign-seams mutants wrong: $($wrong -join '; ')" }
Exit-VLiteS8AzGuard $azGuard
Write-Output "s8-campaign-seams mutants: $killed killed, $controls controls survived; checkout unchanged"
