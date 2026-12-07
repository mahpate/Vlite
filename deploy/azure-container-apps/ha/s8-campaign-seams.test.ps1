#Requires -Version 5.1
# DD-009 S8 campaign seams (s8-campaign-seams.ps1, dd009-s8-campaign-seams.md), offline. First the transport's batch-73
# actions (-RunFaultIds, RevisionAction, ReadReplicas, RunFaultTargets and Invoke-VLiteS8Arm's revision POST), then the
# six seams over a real Run transport on a fake ARM, a fake log channel and a fake retention, and S2's S8-01 repetition
# end to end through them. -Mutants runs every mutant in memory, against both sources: no mutant touches the checkout
# or needs a second process. -MutantIds runs only the named ones.
param([switch]$Mutants, [string[]]$MutantIds = @())
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 's8-az-guard.test-helper.ps1')
$azGuard = Enter-VLiteS8AzGuard
. (Join-Path $PSScriptRoot 'qualify-disposable-writer.ps1')
. (Join-Path $PSScriptRoot 's8-campaign.ps1')
. (Join-Path $PSScriptRoot 's8-campaign-seams.ps1')
$script:Checks = 0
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
$plan = [ordered]@{ runId = $runId; logWorkspaceCustomerId = $workspace; image = [ordered]@{ reference = $image } }
$identity = [ordered]@{ installationId = 'a1b2c3d4e5f60718'; scopeId = 'scope-1'; lineage = '0123456789abcdef' }
$markers = $script:VLiteS8CampaignMarkers
$lineClaimed = '{"code":"writer_authority_claimed","error":"writer_authority_claimed: explicit failover is required before another writer starts","status":409}'
$lineMissing = '{"code":"writer_authority_missing","error":"writer_authority_missing: the writer authority does not exist","status":503}'
$consoleColumns = @(@('TimeGenerated', 'datetime'), @('ContainerAppName', 'string'), @('RevisionName', 'string'), @('ContainerGroupName', 'string'),
    @('Log', 'string'), @('_ResourceId', 'string'))
$postRefusal = 'unsupported ARM method: a POST only starts a job or takes a Run fault app''s revision action'
$notBefore = [DateTimeOffset]::new(2026, 12, 5, 10, 0, 0, [TimeSpan]::Zero)

# A fake ARM behind the real transport: each request is recorded, then answered by its "<method> <path>" (an answer, or
# a scriptblock that returns one), else 404; Throw makes every request lose its answer.
function New-World {
    $world = @{ Requests = [Collections.Generic.List[object]]::new(); Throw = ''
        Answers = [Collections.Generic.Dictionary[string, object]]::new([StringComparer]::Ordinal) }
    $world.Send = {
        param([string]$Method, [string]$Path, [string]$Body, $Headers)
        $world.Requests.Add([ordered]@{ method = $Method; path = $Path; body = $Body; headers = $Headers })
        if ($world.Throw.Length -gt 0) { throw $world.Throw }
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
    return (New-VLiteS8ArmTransport -Send $World.Send -OwnedIds $owned -RunTokens @($runId) -RunFaultIds $Faults)
}
function New-PlainTransport($World) { return (New-VLiteS8ArmTransport -Send $World.Send -OwnedIds $owned -RunTokens @($runId)) }
# A fake log channel: its Send records each URL and answers the next queued answer, else Default; a string answer
# throws it. Its clock is Now, and its sleep moves Now on.
function New-Channel {
    $state = @{ Now = [DateTime]::new(2026, 12, 5, 10, 0, 30, [DateTimeKind]::Utc); Urls = [Collections.Generic.List[string]]::new()
        Sleeps = [Collections.Generic.List[object]]::new(); Queue = [Collections.Generic.Queue[object]]::new(); Default = $null }
    $send = {
        param([string]$Url)
        $state.Urls.Add($Url)
        $answer = $state.Default
        if ($state.Queue.Count -gt 0) { $answer = $state.Queue.Dequeue() }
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
function Get-RequestRef([string]$Method, [string]$Path) { return (Get-Ref (Get-VLiteS8C4CanonicalBytes ([ordered]@{ method = $Method; path = $Path })) 'application/json') }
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
            @('plan', 'a malformed run ID', { New-VLiteS8CampaignSeams -Transport (New-RunTransport $world) -LogChannel $channel.Channel -Plan @{ runId = 'not-a-run'; logWorkspaceCustomerId = $workspace } -Retention $retention }),
            @('plan', 'a run ID array', { New-VLiteS8CampaignSeams -Transport (New-RunTransport $world) -LogChannel $channel.Channel -Plan @{ runId = @($runId); logWorkspaceCustomerId = $workspace } -Retention $retention }),
            @('plan', 'no workspace', { New-VLiteS8CampaignSeams -Transport (New-RunTransport $world) -LogChannel $channel.Channel -Plan @{ runId = $runId } -Retention $retention }),
            @('plan', 'a workspace in capitals', { New-VLiteS8CampaignSeams -Transport (New-RunTransport $world) -LogChannel $channel.Channel -Plan @{ runId = $runId; logWorkspaceCustomerId = $workspace.ToUpperInvariant() } -Retention $retention }))) {
        Same (Get-Failure $case[2]) "s8_campaign_seam_refused: $($case[0])" "the seams with $($case[1])"
    }
    Same "$($world.Requests.Count) $($script:Published.Count)" '0 0' 'a refused construction sends and retains nothing'

    # The console reads' plan-form URLs: one pure function of the plan, the fixed (app, markers) pairs in order, each
    # Get-VLiteS8LogUrl's URL with its timespan the placeholder.
    $urls = Get-VLiteS8CampaignConsoleQueryUrls $plan
    Assert ($urls -is [string[]]) 'the console URLs are a string array'
    $expected = @(foreach ($pair in @(@($markers.refusal, $markers.witness), @(, $markers.witness), @(, $markers.admission))) {
        $full = Get-VLiteS8LogUrl $workspace (Get-VLiteS8CampaignConsoleQuery $w0Name $pair) 'T'
        $full.Substring(0, $full.LastIndexOf('&timespan=', [StringComparison]::Ordinal)) + '&timespan=<timespan>'
    })
    Same ($urls -join "`n") ($expected -join "`n") 'w0''s three console reads, in order'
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
    $request = Get-VLiteS8C4CanonicalBytes ([ordered]@{ method = 'GET'; path = "$w0/revisions?api-version=$api" })
    Same (Get-Evidence $read) "$(Get-Ref $request 'application/json')|$(Get-Ref (Get-Utf8 $w0List) 'application/json')" 'its request, then its response''s exact bytes'
    Same (Get-Published) "$(Get-ObjectName $request) application/json|$(Get-ObjectName (Get-Utf8 $w0List)) application/json" 'both retained, the request first'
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
    foreach ($case in @(
            @('kind', @{ kind = 'Revisions'; role = 'w0' }), @('kind', @{ kind = 'replicas'; role = 'w0' }), @('kind', @{ kind = @('revisions'); role = 'w0' }),
            @('kind', @{ kind = $null; role = 'w0' }), @('role', @{ kind = 'revisions'; role = 'W0' }), @('role', @{ kind = 'revisions'; role = 'drv' }),
            @('role', @{ kind = 'revisions'; role = @('w0') }), @('role', @{ kind = 'revisions'; role = $null }), @('role', @{ kind = 'revisions'; role = 'w0 ' }),
            @('request', @{ kind = 'revisions' }), @('request', @{ kind = 'revisions'; role = 'w0'; path = "$gw/revisions?api-version=$api" }),
            @('request', @{ Kind = 'revisions'; role = 'w0' }), @('request', $null), @('request', 'revisions'), @('request', @('kind', 'role')),
            @('request', [pscustomobject]@{ Count = 2; Keys = @('kind', 'role'); kind = 'revisions'; role = 'w0' }))) {
        Same (Get-Failure { & $seams.ArmGet $case[1] }) "s8_campaign_seam_refused: $($case[0])" "ArmGet refuses its $($case[0])"
    }
    Same "$($world.Requests.Count) $($script:Published.Count)" "$sent $kept" 'a refused read sends and retains nothing'
    # No answer is no status: a transport exception keeps the request's evidence, and nothing is fabricated.
    $world.Throw = 'response body not read before its deadline'
    $read = & $seams.ArmGet @{ kind = 'revisions'; role = 'w0' }
    Same "$(Get-Keys $read) $(@($read.evidence).Count) $($world.Requests.Count - $sent)" 'evidence 1 1' 'a lost answer: no status, its request kept, one GET'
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
    Same (@($parsed | ForEach-Object { Get-VLiteS8CampaignReplicaKey $_ }) -join ';') "$w0Rep1|c1;$w0Rep2|c2" 'S2''s reader takes it'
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

    # Any other answer to the list names none: a lost answer, a 500 with a list body, a body that is not JSON, a body
    # with no value, or a list that names a further page.
    foreach ($case in @(
            @('a lost list', { $world.Throw = 'the connection dropped' }),
            @('a 500 with a list body', { $world.Answers["GET $w0/revisions?api-version=$api"] = (New-Answer 500 $w0List) }),
            @('a body that is not JSON', { $world.Answers["GET $w0/revisions?api-version=$api"] = (New-Answer 200 'not json') }),
            @('a body with no value', { $world.Answers["GET $w0/revisions?api-version=$api"] = (New-Answer 200 '{"values":[]}') }),
            @('a list in an array', { $world.Answers["GET $w0/revisions?api-version=$api"] = (New-Answer 200 ('[' + $w0List + ']')) }),
            @('a paged list', { $world.Answers["GET $w0/revisions?api-version=$api"] = (New-Answer 200 (New-RevisionsBody @(, @($w0Rev, 'true', $image)) ',"nextLink":"https://management.azure.com/x"')) }))) {
        $world.Throw = ''
        $world.Answers["GET $w0/revisions?api-version=$api"] = (New-Answer 200 $w0List)
        $null = & $seams.ArmGet @{ kind = 'revisions'; role = 'w0' }
        Same (& $seams.ReadReplicas @{ role = 'w0'; revision = $w0Rev }).status 200 "w0's revision is named before $($case[0])"
        & $case[1]
        $null = & $seams.ArmGet @{ kind = 'revisions'; role = 'w0' }
        $world.Throw = ''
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
    $read = & $seams.ReadReplicas @{ role = 'w0'; revision = $w0Rev }
    Same "$(Get-Keys $read) $(Get-Evidence $read) $($world.Requests.Count - $sent)" "evidence $(Get-RequestRef 'GET' $path) 1" 'a lost replicas answer: no status, its request kept, one GET'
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
        Same ((Get-VLiteS8CampaignConsoleQueryUrls $plan).Count) 4 'four URLs'
    } finally { $script:VLiteS8CampaignConsoleReads = $fixedReads }
    Same ((Get-VLiteS8CampaignConsoleQueryUrls $plan).Count) 3 'the fixed list is restored'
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
        $channel.Default = New-ConsoleAnswer @(, (New-ConsoleRow '2026-12-05T10:00:20Z' $lineClaimed $w0Rep2))
        $seams = New-Seams (New-RunTransport $world) $channel (New-Retention)
        $context = [ordered]@{ plan = $plan; identity = $identity; notBeforeUtc = '2026-12-05T09:00:00Z'; suffixState = 'suffix evidence pending' }
        $repetition = Invoke-VLiteS8CampaignFault $context $seams $fault
        Same "$($repetition.status): $($repetition.reason)" 'PENDING: the restarted writer refused writer_authority_claimed; the bootstrap stays Pending (33(b), 33(d))' "$fault ends Pending through the seams"
        Same (@($world.Requests | Where-Object { $_.method -ceq 'POST' } | ForEach-Object { "$($_.method) $($_.path)" }) -join '|') ($expected -join '|') "$fault POSTs exactly its revision actions"
        Same ($repetition.responses -join ',') (@($expected | ForEach-Object { '202' }) -join ',') "$fault records each status"
        Same "$($repetition.revision) $($repetition.refusal.code) $($repetition.refusal.replica)" "$w0Rev writer_authority_claimed $w0Rep2" "$fault's refusal"
        Same "$($repetition.gw.revision) $(@($repetition.gw.replicas | ForEach-Object { $_.name }) -join ',')" "$gwRev $gwRep1" "$fault records gw"
        Same (@($repetition.evidence).Count) 2 "$fault keeps the console read's query and response"
        $reads = @($world.Requests | Where-Object { $_.method -ceq 'GET' } | ForEach-Object { $_.path })
        Same (@($reads | Where-Object { $_ -cnotmatch '/revisions(?:/[^/?]+/replicas)?\?api-version=' }).Count) 0 "$fault reads only revisions and replicas lists"
        $template = (Get-VLiteS8CampaignConsoleQueryUrls $plan)[0].Replace($script:VLiteS8TimespanPlaceholder, '')
        Same (@($channel.Urls | Where-Object { -not $_.StartsWith($template, [StringComparison]::Ordinal) }).Count) 0 "$fault's console reads are the plan's first URL"
        Assert ($channel.Urls.Count -ge 1) "$fault read the console"
    }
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
}

Invoke-SeamsSuite
if (-not $Mutants) {
    Exit-VLiteS8AzGuard $azGuard
    Write-Output "s8-campaign-seams: $script:Checks checks passed"
    return
}
# In-memory source copies, at script scope so that each reload replaces the suite's functions: no mutant touches the
# checkout or needs a second process. IDs ending 00 are comment-only controls, which must survive.
$seamsPath = Join-Path $PSScriptRoot 's8-campaign-seams.ps1'
$transportPath = Join-Path $PSScriptRoot 's8-arm-transport.ps1'
$sources = @{ seams = [IO.File]::ReadAllText($seamsPath); transport = [IO.File]::ReadAllText($transportPath) }
# -File passes a list as one comma-joined string.
$MutantIds = [string[]]@(foreach ($id in $MutantIds) { $id.Split([char]',') })
$hashes = @{}
foreach ($file in @($seamsPath, $transportPath, $PSCommandPath)) { $hashes[$file] = (Get-FileHash $file).Hash }
$table = @'
S00 @@ seams @@ #Requires -Version 5.1 @@ #Requires -Version 5.1<n># comment-only seams control
S01 @@ seams @@ return ($Value -is [string] -and [string]::Equals($Value, $Expected, [StringComparison]::Ordinal)) @@ return ([string]::Equals([string]$Value, $Expected, [StringComparison]::OrdinalIgnoreCase))
S02 @@ seams @@ if ($Request.Count -ne $allowed.Count) { throw 's8_campaign_seam_refused: request' } @@ <nothing>
S03 @@ seams @@ if ($key -isnot [string] -or -not $allowed.Contains($key)) { throw 's8_campaign_seam_refused: request' } @@ <nothing>
S04 @@ seams @@ if ($Request -isnot [Collections.IDictionary]) { throw 's8_campaign_seam_refused: request' } @@ <nothing>
S05 @@ seams @@ foreach ($known in $script:VLiteS8FaultTargets) { if (Test-VLiteS8CampaignSeamText $Role $known) { return $known } } @@ if ($Role -is [string]) { return $Role }
S06 @@ seams @@ if ($Plan -isnot [Collections.IDictionary] -or $Plan['runId'] -isnot [string] -or $Plan['logWorkspaceCustomerId'] -isnot [string]) { @@ if ($Plan -isnot [Collections.IDictionary]) {
S07 @@ seams @@ } catch { throw 's8_campaign_seam_refused: plan' } @@ } catch { throw }
S08 @@ seams @@ + "&timespan=$script:VLiteS8TimespanPlaceholder" @@ + '&timespan=%3Ctimespan%3E'
S09 @@ seams @@ return ,[string[]]@(foreach ($read in (Get-VLiteS8CampaignConsoleReads $Plan)) { $read.url }) @@ return [string[]]@(foreach ($read in (Get-VLiteS8CampaignConsoleReads $Plan)) { $read.url })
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
S42 @@ seams @@ verb = $verb }) } catch { $reply = $null } @@ verb = $verb }) } catch { throw }
S43 @@ seams @@ return [ordered]@{ StatusCode = $reply['status']; @@ return [ordered]@{ StatusCode = 202;
S44 @@ seams @@ $responseRef = Save-VLiteS8CampaignSeamBytes $Seams ([byte[]]$reply['bytes']) 'application/json' @@ $responseRef = $requestRef
S45 @@ seams @@ $responseRef = Save-VLiteS8CampaignSeamBytes $Seams $reply['bytes'] 'application/json' @@ $responseRef = $RequestRef
S46 @@ seams @@ if ($columns.Count -ne $names.Count) { throw 's8_campaign_seam_refused: console response' } @@ <nothing>
S47 @@ seams @@ if ([string]::Equals($names[$i], 'TimeGenerated', [StringComparison]::Ordinal)) { $type = 'datetime' } @@ <nothing>
S48 @@ seams @@ -or -not (Test-VLiteS8CampaignSeamText $columns[$i]['type'] $type)) { @@ ) {
S49 @@ seams @@ if (-not (Test-VLiteS8CampaignSeamText $columns[$i]['name'] $names[$i]) -or -not @@ if (-not
S50 @@ seams @@ if ($cells -isnot [array] -or $cells.Count -ne $names.Count) { @@ if ($cells -isnot [array]) {
S52 @@ seams @@ if ($app -isnot [string] -or -not $Seams.ConsoleApps.Contains($app)) { @@ if ($app -isnot [string]) {
S53 @@ seams @@ if ($null -eq $read -or -not [string]::Equals($read.app, $app, [StringComparison]::Ordinal)) { @@ if ($null -eq $read) {
S54 @@ seams @@ if ($Request['query'] -is [string]) { $null = $Seams.Console.TryGetValue($Request['query'], [ref]$read) } @@ $null = $Seams.Console.TryGetValue([string]$Request['query'], [ref]$read)
S55 @@ seams @@ if ($notBefore -is [DateTimeOffset] -and [long]$notBefore.Offset.Ticks -eq 0) { @@ if ($notBefore -is [DateTimeOffset]) {
S56 @@ seams @@ if ($notBefore -isnot [DateTime] -or [int]$notBefore.Kind -ne [int][DateTimeKind]::Utc) { @@ if ($notBefore -isnot [DateTime]) {
S57 @@ seams @@ ([Text.Encoding]::UTF8.GetBytes($read.query)) 'text/plain' @@ ([Text.Encoding]::UTF8.GetBytes($read.query)) 'application/json'
S58 @@ seams @@ $template = $read.url.Substring(0, $read.url.Length - $script:VLiteS8TimespanPlaceholder.Length) @@ $template = $read.url.Substring(0, $read.url.Length - 1)
S59 @@ seams @@ [int]$attempt -le [int]$script:VLiteS8LogAccessAttempts; @@ [int]$attempt -le 4;
S60 @@ seams @@ if ([int]$attempt -gt 1) { $null = & $Seams.Channel.Sleep $script:VLiteS8LogAccessIntervalSeconds } @@ <nothing>
S61 @@ seams @@ catch { throw 's8_campaign_seam_refused: console clock' } @@ catch { throw }
S62 @@ seams @@ Get-VLiteS8LogTimespan $notBefore (& $Seams.Channel.Clock) @@ Get-VLiteS8LogTimespan $notBefore.AddMinutes(5) (& $Seams.Channel.Clock)
S63 @@ seams @@ catch { $refused = ([string]$_.Exception.Message).StartsWith('s8_', [StringComparison]::Ordinal) } @@ catch { $refused = $false }
S64 @@ seams @@ if ($refused) { throw 's8_campaign_seam_refused: console sender' } @@ <nothing>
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
T00 @@ transport @@ #Requires -Version 5.1 @@ #Requires -Version 5.1<n># comment-only transport control
T01 @@ transport @@ -not (Test-VLiteS8ArmRevisionActionPath $State $Path)) { @@ $true) {
T02 @@ transport @@ if ($Path.Length -gt 1024) { return $false } @@ <nothing>
T03 @@ transport @@ (?:restart|activate|deactivate)\?api-version=' @@ (?:restart|activate|deactivate|stop)\?api-version='
T04 @@ transport @@ [regex]::Escape("$id/revisions/$name--") @@ [regex]::Escape("$id/revisions/")
T05 @@ transport @@ + '\z')) { return $true } @@ )) { return $true }
T06 @@ transport @@ if ($Path -cmatch ($action + @@ if ($Path -match ($action +
T07 @@ transport @@ ($action + [regex]::Escape($script:VLiteS8ArmApi['Microsoft.App/containerApps']) + '\z') @@ ($action + '\d{4}-\d{2}-\d{2}\z')
T08 @@ transport @@ if ($Request.Count -ne $allowed.Count) { throw 's8_arm_refused: campaign request fields' } @@ <nothing>
T09 @@ transport @@ if ($key -isnot [string] -or -not $allowed.Contains($key)) { throw 's8_arm_refused: campaign request fields' } @@ <nothing>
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
T25 @@ transport @@ Assert-VLiteS8ArmCampaignRequest $Request @('action') @@ <nothing>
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
        $failure = ''
        try { Invoke-SeamsSuite } catch { $failure = [string]$_.Exception.Message }
        if ($parts[0].EndsWith('00', [StringComparison]::Ordinal)) {
            if ($failure.Length -eq 0) { $controls++ } else { $wrong.Add("$($parts[0]): $failure") }
        } elseif ($failure.Length -gt 0) {
            $killed++
            Write-Output "$($parts[0]) killed: $($failure.Substring(0, [Math]::Min(160, $failure.Length)))"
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
