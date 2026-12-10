#Requires -Version 5.1
<#
DD-009 S8 exact command lists (coordinator decision 21 slice E3).

-Mode Plan prints every command a phase runs, in order, before any Azure call:
- each ARM request the transport sends (s8-arm-transport.ps1). An Inventory reads six lists, each
  through its nextLink pages, then seven original projections. GetExact is one GET. CreateExact
  is one PUT, then validated operation-status GETs when a 201/202 has an operation header (an
  Azure-AsyncOperation status, or a Location's 202 until 200/204), then GETs until the resource is
  present and settled. DeleteExact is one DELETE, then the same operation-status GETs, then GETs
  until it is absent. Postflight also lists all scopes for each run identity's principal retained
  in ledger history (not the run actor's, decision 36 item 6: it holds inherited assignments the
  run never made, and its grant is read exact-absent with the others);
- each local command with its exact arguments: the ARM token request (phase 2's run-actor check
  reads the oid of one more, decision 36 item 6), the image build's git and az acr commands, and
  gateway-keygen. Batch 72c: each az acr task logs read is listed once, its bounded repetition until
  the run's log is complete as its `when`.
Values that exist only at run time are placeholders: <repository>, <worktree> and <keygen-dir>, an
identity grant's principal (read back from its identity; the run actor's grant names the plan's
runActor), the secret values only an app PUT carries
(their names are listed) and a driver step's execution, <execution>. An s8-image-inputs manifest lists phase 1: the baseline, the run ACR's
create and the image build. An s8-inputs manifest lists phase 2: keygen, the start check, the LA
preflight (h-wiring: its three exact GETs, the query API's token, then its one pinned query by its
exact URL), the environment's core quota, the registry import, every create (section 8: drv's job
first of the apps and the job, then its one capacity probe, its start, execution reads and its one
line's query by its URL template, before w0's and gw's), then (h-wiring steps 4
to 6) the storage token and the evidence container's readiness GET, the preflight's five buffered
objects each published create-only and read back twice (D1), the capacity record's three objects
the same way (section 8), the seed step's and the binding step's
commands, the binding's query by its URL template (<execution> and <timespan> exist only at run
time) and its two retained objects, then (N5) the control step's commands, then (decision 41) the
create of each request step's job, one
per planned (step, n), then the checkpoint (step 7: each identity's fresh exact GET and its
incarnation, the seed's three objects, the ledger, both plans' bytes (C3) and, when the inputs
approve one, the producer policy document, each published), then, with that approval only, the
foundation (C3: every C4 scan in Invoke-VLiteS8C4Collect's order, each request's canonical bytes
and response published around its GET through ReadRaw, the principal lists and role definitions
by placeholder, then the ledger and the packet published; phase 2 stops after it), then each
(step, n)'s request and start
(phase `request`: its request's create-only PUT at its fixed locator and readback, the job's one
start and its execution's reads), which only the step's caller runs after the checkpoint, then
cleanup of the complete run and the postflight reads. An
evidence object is named by its bytes' raw SHA-256, <raw-sha256>. The step jobs are deleted by their
own steps, so cleanup skips them and postflight checks them absent; cleanup deletes the request
steps' jobs. A run
that stops earlier cleans up the subset it ledgered, in the same order. The scenario steps are
not listed: -Mode Plan prints them as the scenario table (s8-scenarios.ps1), and they stay refused
until the coordinator's go. Get-VLiteS8DriverStepCommands lists one driver step (item 5): its
job's conditional create with its operation polls, one start, the execution and job checks, the
wait, then the job's conditional exact-ID delete with its operation polls, as the main path's;
phase 2 prints the seed's, the binding's and the control step's.
R2c: Get-VLiteS8RehearsalCommands lists what -Mode Rehearsal sends after phase 2's planned stop:
without the producer policy approval C4's GET-only collection (the foundation's scans, without its
ledger and packet), then the safety probes on Get-VLiteS8SafetyProbePlanTargets less the imported
registry, which the run never probes (each PUT's body is the target's creation, named by its create's
operation, and each PUT is followed by the operation polls a 2xx would start), the export's listing
(<marker> for a later page) and blob GETs (<blob-name>), and cleanup over the run.
Assert-VLiteS8CommandScope refuses a list that reaches beyond the S8 resource group and the run:
writes go only to exact run-owned IDs, and reads only to those, the group's lists, the
subscription's group list, the reused environment's lists (its diagnostic settings included) and
the originals' projections; with the producer policy approval, also the foundation's C4 reads
(Get-VLiteS8FoundationReads). With -Rehearsal (the rehearsal's list only) it also admits those
reads without the approval, a probe PUT to its type's planned target (never the imported registry)
with one of the two probe headers and that target's creation as its described body, and the export's
GETs on the run's evidence container; without it, no probe PUT passes. The one POST starts a driver step job, a request step's job or drv's
own job for its capacity probe (section 8), with no body, and only those jobs' executions are read.
The data-plane URLs are the preflight's pinned query, the probe's and the binding's query templates
on the run's workspace, and the run's evidence container: GETs of
its reserved name and of <raw-sha256> objects, whose PUTs are create-only (If-None-Match), and each
planned request's fixed locator, a create-only PUT and its GET (decision 41). az runs only for the S8
token, phase 2's Log Analytics and storage tokens and, in phase 1, the run ACR's build, whose log reads
must be listed as the bounded read until complete; git only
for phase 1's checkout; the pinned tool only for gateway-keygen.
With -Campaign (batch 73) it admits the campaign's own list (Get-VLiteS8CampaignCommands) and, batch 74, -Mode Run's
composition's (Get-VLiteS8RunCompositionCommands): their Log Analytics reads only by the URL templates that
Get-VLiteS8CampaignScopeQueryUrls and Get-VLiteS8D9QueryUrls build, each through Get-VLiteS8ScopeQueryTemplate; and,
batch 81, W7's fixed locator, receipts/v1/image.json, a create-only PUT and its GET, as a request's.
The suites compare each list with the requests the fake ARM and the fake runners record.
#>

$script:VLiteS8RepositoryPlaceholder = '<repository>'
$script:VLiteS8WorktreePlaceholder = '<worktree>'
$script:VLiteS8KeygenPlaceholder = '<keygen-dir>'
$script:VLiteS8ExecutionPlaceholder = '<execution>'
$script:VLiteS8ObjectPlaceholder = '<raw-sha256>'
$script:VLiteS8TimespanPlaceholder = '<timespan>'

function New-VLiteS8ArmCommand([string]$Phase, [string]$Step, [string]$Method, [string]$Path, [string]$Purpose, $Body) {
    $command = [ordered]@{ phase = $Phase; step = $Step; method = $Method; path = $Path; purpose = $Purpose }
    if ($null -ne $Body) { $command.body = $Body }
    return $command
}

function New-VLiteS8LocalCommand([string]$Phase, [string]$Step, [string]$File, [string[]]$Arguments, [string]$Purpose) {
    return [ordered]@{ phase = $Phase; step = $Step; method = 'RUN'; file = $File; arguments = @($Arguments); purpose = $Purpose }
}

function New-VLiteS8UrlCommand([string]$Phase, [string]$Step, [string]$Method, [string]$Url, [string]$Purpose) {
    # A data-plane request, by its exact URL: the Log Analytics query API (s8-log-channel.ps1).
    return [ordered]@{ phase = $Phase; step = $Step; method = $Method; url = $Url; purpose = $Purpose }
}

function Get-VLiteS8PreflightCommands($Plan) {
    # h-wiring step 2, Test-VLiteS8LogPreflight: its three exact ARM GETs (the environment, its diagnostic settings,
    # the original workspace), the query API's token, then the one pinned query of the run's workspace.
    $commands = @(foreach ($path in Get-VLiteS8LogPreflightRequests) { New-VLiteS8ArmCommand 'run' 'preflight' 'GET' $path 'preflight' })
    $commands += New-VLiteS8LocalCommand 'run' 'preflight' 'az' (Get-VLiteS8LogTokenArguments) 'log-token'
    $query = New-VLiteS8UrlCommand 'run' 'preflight' 'GET' (Get-VLiteS8LogUrl $Plan.logWorkspaceCustomerId $script:VLiteS8LogAccessQuery $script:VLiteS8LogAccessTimespan) 'log-query'
    $query.when = 'no response, 408, 429 or 5xx: again 15 seconds later, at most three GETs in all'
    $commands += $query
    return ,$commands
}

function Get-VLiteS8TokenCommand([string]$Phase) {
    # The live sender's ARM token: before the phase's first request, then every four minutes. In
    # phase 2 the run-actor check runs the same command once after the start check and reads only
    # its token's oid (decision 36 item 6).
    return (New-VLiteS8LocalCommand $Phase 'token' 'az' (Get-VLiteS8ArmTokenArguments) 'arm-token')
}

function Get-VLiteS8InventoryCommands([string]$Phase, [string]$Step) {
    $commands = @(foreach ($path in Get-VLiteS8ArmListPaths) { New-VLiteS8ArmCommand $Phase $Step 'GET' $path 'list' })
    $commands += @(foreach ($id in Get-VLiteS8ArmProjectionIds) {
        New-VLiteS8ArmCommand $Phase $Step 'GET' (Get-VLiteS8ArmExactPath $id) 'projection'
    })
    return ,$commands
}

function Get-VLiteS8GetCommand([string]$Phase, [string]$Step, [string]$Id, [string]$Purpose) {
    return (New-VLiteS8ArmCommand $Phase $Step 'GET' (Get-VLiteS8ArmExactPath $Id) $Purpose)
}

function Get-VLiteS8OperationCommand([string]$Phase, [string]$Step) {
    $command = New-VLiteS8ArmCommand $Phase $Step 'GET' "/subscriptions/$script:VLiteS8Subscription/<validated-operation-path-and-query>" 'until-operation-terminal'
    $command.when = '201/202 operation header: Azure-AsyncOperation by status until Succeeded, Failed or Canceled, else Location by 202 until 200/204; validate the ARM HTTPS URL and journal it with its kind before bounded polls; refuse a failure except the known terminal Failed job creates covered by the two conditional retry branches'
    return $command
}

function Get-VLiteS8PrincipalCommandPath {
    return (Get-VLiteS8PrincipalAssignmentsPath '00000000-0000-0000-0000-000000000000').Replace(
        '00000000-0000-0000-0000-000000000000', '<principal-guid-from-ledger>')
}

function Get-VLiteS8CreateCommands([string]$Phase, $Plan, $Entry) {
    # Invoke-VLiteS8Create: the exact-absence GET, the PUT, the reads until it settles, the readback.
    # The body is named by its operation and the hash the ledger records for it. An identity's grant
    # names the identity its principal is read back from; the run actor's grant names its principal
    # and type, which the plan's runActor fixes (decision 36 item 6).
    $operation = Get-VLiteS8OperationId $Entry
    if ($Entry.type -ceq 'Microsoft.Authorization/roleAssignments' -and $Entry.assigneeRole -ceq 'run') {
        $body = [ordered]@{ operationId = $operation; roleDefinitionId = $Entry.roleDefinitionId
            principalId = $Plan.runActor.objectId; principalType = $Plan.runActor.principalType }
    } elseif ($Entry.type -ceq 'Microsoft.Authorization/roleAssignments') {
        $body = [ordered]@{ operationId = $operation; roleDefinitionId = $Entry.roleDefinitionId; principalFrom = $Entry.assigneeId }
    } elseif ($Entry.type -cin @('Microsoft.App/containerApps', 'Microsoft.App/jobs')) {
        $hashed = Get-VLiteS8AppHashedBody $Plan $Entry
        $body = [ordered]@{ operationId = $operation; sha256 = (Get-VLiteS8BodySha256 $hashed)
            injectedSecrets = @(@($hashed.properties.configuration.secrets) | ForEach-Object { [string]$_.name }) }
    } else {
        $body = [ordered]@{ operationId = $operation; sha256 = (Get-VLiteS8BodySha256 (Get-VLiteS8DesiredBody $Plan $Entry $null)) }
    }
    $path = Get-VLiteS8ArmExactPath $Entry.id
    $put = New-VLiteS8ArmCommand $Phase $operation 'PUT' $path 'create' $body
    $put.headers = @{ 'If-None-Match' = '*' }
    $commands = @((New-VLiteS8ArmCommand $Phase $operation 'GET' $path 'absence'), $put,
        (Get-VLiteS8OperationCommand $Phase $operation),
        (New-VLiteS8ArmCommand $Phase $operation 'GET' $path 'until-present'),
        (New-VLiteS8ArmCommand $Phase $operation 'GET' $path 'readback'))
    if ($Entry.type -ceq 'Microsoft.App/jobs') { $commands += Get-VLiteS8JobRetryCommands $Phase $Entry $body }
    return ,$commands
}

function Get-VLiteS8JobRetryCommands([string]$Phase, $Entry, $Body) {
    $base = Get-VLiteS8OperationId $Entry
    $path = Get-VLiteS8ArmExactPath $Entry.id
    return ,@(foreach ($retry in 1, 2) {
        $operation = "$base-retry$retry"
        $bodyCopy = ConvertFrom-VLiteS8Json (ConvertTo-VLiteS8Canonical $Body)
        $bodyCopy.operationId = $operation
        $delete = New-VLiteS8ArmCommand $Phase $operation 'DELETE' $path 'delete'
        $delete.headers = @{ 'If-Match' = '<last-ownership-readback-etag-if-returned>' }
        $put = New-VLiteS8ArmCommand $Phase $operation 'PUT' $path 'create' $bodyCopy
        $put.headers = @{ 'If-None-Match' = '*' }
        foreach ($command in @((Get-VLiteS8GetCommand $Phase $operation $Entry.id 'readback'), $delete,
            (Get-VLiteS8OperationCommand $Phase $operation),
            (Get-VLiteS8GetCommand $Phase $operation $Entry.id 'until-absent'),
            (Get-VLiteS8GetCommand $Phase $operation $Entry.id 'absence'),
            (Get-VLiteS8GetCommand $Phase $operation $Entry.id 'absence'), $put,
            (Get-VLiteS8OperationCommand $Phase $operation),
            (Get-VLiteS8GetCommand $Phase $operation $Entry.id 'until-present'),
            (Get-VLiteS8GetCommand $Phase $operation $Entry.id 'readback'))) {
            $command.retry = $retry
            $command.condition = "Only after known terminal Failed attempt $retry; retain both bodies, ledger conditional deletion, confirm exact 404 before another Planned/Dispatched PUT; never replay on resume"
            $command
        }
    })
}

function Get-VLiteS8DriverStepCommands($Plan, [string]$Step) {
    # Invoke-VLiteS8DriverStep (item 5): its job's create (If-None-Match, the body named by its
    # operation, its hash when it has no run-time values, the values' names and the injected secret
    # names) with its operation polls when accepted, the start with no body, the executions list
    # until the execution shows, the execution and the job after the start, the reads until the
    # execution ends, the job after it, the list again, then the job's exact-ID delete (If-Match on
    # the last ownership readback's ETag) with its operation polls, as the main path's creates and
    # deletes. The execution's name exists only at run time.
    $definition = Get-VLiteS8PlanStep $Plan $Step
    $entry = Get-VLiteS8OwnedEntry $Plan "$script:VLiteS8Root/providers/Microsoft.App/jobs/$($definition.job)"
    $operation = Get-VLiteS8OperationId $entry
    $names = [string[]]@($definition.values.Keys)
    [Array]::Sort($names, [StringComparer]::Ordinal)
    $sha256 = $null
    if ($names.Count -eq 0) { $sha256 = Get-VLiteS8BodySha256 (Get-VLiteS8AppHashedBody $Plan $entry ([ordered]@{})) }
    $body = [ordered]@{ operationId = $operation; sha256 = $sha256; values = $names
        injectedSecrets = @(@($Plan.bodies.drv.properties.configuration.secrets) | ForEach-Object { [string]$_.name }) }
    $path = Get-VLiteS8ArmExactPath $entry.id
    $list = Get-VLiteS8ArmJobPath $entry.id 'executions'
    $execution = Get-VLiteS8ArmJobPath $entry.id "executions/$script:VLiteS8ExecutionPlaceholder"
    $put = New-VLiteS8ArmCommand 'step' $operation 'PUT' $path 'create' $body
    $put.headers = @{ 'If-None-Match' = '*' }
    $delete = New-VLiteS8ArmCommand 'step' $operation 'DELETE' $path 'delete'
    $delete.headers = @{ 'If-Match' = '<last-ownership-readback-etag-if-returned>' }
    return ,(@((New-VLiteS8ArmCommand 'step' $operation 'GET' $path 'absence'), $put,
        (Get-VLiteS8OperationCommand 'step' $operation),
        (New-VLiteS8ArmCommand 'step' $operation 'GET' $path 'until-present'),
        (New-VLiteS8ArmCommand 'step' $operation 'GET' $path 'readback')) +
        (Get-VLiteS8JobRetryCommands 'step' $entry $body) + @(
        (New-VLiteS8ArmCommand 'step' $operation 'POST' (Get-VLiteS8ArmJobPath $entry.id 'start') 'start'),
        (New-VLiteS8ArmCommand 'step' $operation 'GET' $list 'until-listed'),
        (New-VLiteS8ArmCommand 'step' $operation 'GET' $execution 'execution'),
        (New-VLiteS8ArmCommand 'step' $operation 'GET' $path 'job-after-start'),
        (New-VLiteS8ArmCommand 'step' $operation 'GET' $execution 'until-ended'),
        (New-VLiteS8ArmCommand 'step' $operation 'GET' $path 'job-after-execution'),
        (New-VLiteS8ArmCommand 'step' $operation 'GET' $list 'executions'),
        (New-VLiteS8ArmCommand 'step' $operation 'GET' $path 'readback'), $delete,
        (Get-VLiteS8OperationCommand 'step' $operation),
        (New-VLiteS8ArmCommand 'step' $operation 'GET' $path 'until-absent'),
        (New-VLiteS8ArmCommand 'step' $operation 'GET' $path 'absence')))
}

function Get-VLiteS8RunLedgerOrder($Plan) {
    # A complete phase-2 run's operations in ledger order: the registry import, the slice-D2
    # creates in Invoke-VLiteS8Provision's order, drv's job then the apps (section 8: its probe runs before w0), then
    # the seed, binding, control and report step jobs (h-wiring, N5, batch 73), each deleted by its own step, then the
    # request steps' pre-created jobs (decision 41), which cleanup deletes.
    $ids = Get-VLiteS8RunIds $Plan.runId
    $order = @(Get-VLiteS8OwnedEntry $Plan $Plan.image.registryId)
    $order += @($Plan.resources | Where-Object {
        $_.type -cnotin @('Microsoft.ContainerRegistry/registries', 'Microsoft.App/containerApps', 'Microsoft.App/jobs')
    })
    $order += @($Plan.grants)
    foreach ($role in $script:VLiteS8AppOrder) {
        $id = if ($role -ceq 'drv') { $ids.job } else { $ids.apps[$role] }
        $order += @(Get-VLiteS8OwnedEntry $Plan $id)
    }
    foreach ($step in $script:VLiteS8PhaseTwoSteps) {
        $order += @(Get-VLiteS8OwnedEntry $Plan "$script:VLiteS8Root/providers/Microsoft.App/jobs/$((Get-VLiteS8PlanStep $Plan $step).job)")
    }
    $order += @($Plan.resources | Where-Object { $_.type -ceq 'Microsoft.App/jobs' -and $null -ne $_.requestStep })
    return ,$order
}

function Get-VLiteS8EvidenceUrl($Plan, [string]$Name) {
    $target = Get-VLiteS8EvidenceTarget $Plan
    return "https://$($target.account).blob.core.windows.net/$($target.container)/$($target.prefix)$Name"
}

function Get-VLiteS8PublishCommands($Plan, [string]$Step, [string]$Object, [switch]$Verify) {
    # One create-only publish (New-VLiteS8EvidencePublisher) of an object named by its bytes' raw SHA-256: the PUT, then
    # its readback; with Verify, packet B's read of it too (Read-VLiteS8EvidenceObject, h-wiring D1).
    $url = Get-VLiteS8EvidenceUrl $Plan "objects/$script:VLiteS8ObjectPlaceholder"
    $put = New-VLiteS8UrlCommand 'run' $Step 'PUT' $url 'publish'
    $put.headers = @{ 'If-None-Match' = '*' }
    $put.object = $Object
    $put.when = 'no answer, 408, 429, 5xx or 409 BlobAlreadyExists: the readback decides, and an absent blob gets another create-only PUT 2 seconds later, three PUTs in all'
    $commands = @($put, (New-VLiteS8UrlCommand 'run' $Step 'GET' $url 'readback'))
    if ($Verify) { $commands += New-VLiteS8UrlCommand 'run' $Step 'GET' $url 'verify' }
    return ,$commands
}

function Get-VLiteS8EvidenceCommands($Plan) {
    # h-wiring steps 4 and D1: the store's token, the readiness probe, then the preflight's five buffered objects,
    # each published and read back as packet B reads it. Section 8: then the capacity record's three objects, which phase
    # 2 generated before w0, published the same way.
    $ready = New-VLiteS8UrlCommand 'run' 'evidence' 'GET' (Get-VLiteS8EvidenceUrl $Plan $script:VLiteS8EvidenceReadyName) 'ready'
    $ready.when = '404 BlobNotFound is ready; 403, no answer, 408, 429 or 5xx: again 15 seconds later (a 408, 429 or 5xx after its Retry-After when longer, at most 600), at most 40 GETs; a 200 refuses'
    $commands = @((New-VLiteS8LocalCommand 'run' 'evidence' 'az' (Get-VLiteS8EvidenceTokenArguments) 'evidence-token'), $ready)
    foreach ($object in 'the environment read', 'the diagnostic settings read', 'the workspace read', 'the query text', 'the query response') {
        $commands += Get-VLiteS8PublishCommands $Plan 'evidence' "preflight: $object" -Verify
    }
    foreach ($object in 'the approved record', 'the probe''s measurement line', 'the capacity file') {
        $commands += Get-VLiteS8PublishCommands $Plan 'evidence' "capacity: $object" -Verify
    }
    return ,$commands
}

function Get-VLiteS8ProbeQueryUrl($Plan) {
    # Section 8: the capacity probe's one-line query (Get-VLiteS8LogLineQuery) on the run's workspace, by its URL
    # template, as the binding's: the execution's name and the timespan exist only at run time.
    $job = (Get-VLiteS8RunIds $Plan.runId).job
    $name = $job.Substring($job.LastIndexOf('/', [StringComparison]::Ordinal) + 1)
    $url = Get-VLiteS8LogUrl $Plan.logWorkspaceCustomerId (Get-VLiteS8LogLineQuery $name "$name-0") 'T'
    return $url.Substring(0, $url.LastIndexOf('&timespan=', [StringComparison]::Ordinal)).Replace("$name-0-", "$script:VLiteS8ExecutionPlaceholder-") +
        "&timespan=$script:VLiteS8TimespanPlaceholder"
}

function Get-VLiteS8ProbeCommands($Plan) {
    # Section 8 (F2d ruling 3), Invoke-VLiteS8WriterImageProbe: right after drv's job's create and before w0 and gw, its
    # template runs once with no override: the one start with no body, the executions list until the execution shows,
    # the execution and the job after the start, the reads until the execution ends, the job after it, the list again,
    # then the query for its one line. The job is never deleted here (cleanup removes it) and never started again.
    $entry = Get-VLiteS8OwnedEntry $Plan (Get-VLiteS8RunIds $Plan.runId).job
    $path = Get-VLiteS8ArmExactPath $entry.id
    $list = Get-VLiteS8ArmJobPath $entry.id 'executions'
    $execution = Get-VLiteS8ArmJobPath $entry.id "executions/$script:VLiteS8ExecutionPlaceholder"
    $start = New-VLiteS8ArmCommand 'run' 'probe' 'POST' (Get-VLiteS8ArmJobPath $entry.id 'start') 'start'
    $start.condition = 'Once, before w0 and gw exist: its Dispatched start is flushed before the POST, and an Unknown start is never replayed (F2d ruling 3)'
    $ended = New-VLiteS8ArmCommand 'run' 'probe' 'GET' $execution 'until-ended'
    $ended.when = 'until the execution ends, within drv''s replicaTimeout plus 300 seconds; anything but Succeeded stops phase 2 unread'
    $query = New-VLiteS8UrlCommand 'run' 'probe' 'GET' (Get-VLiteS8ProbeQueryUrl $Plan) 'log-query'
    $query.when = 'from 300 seconds before the job''s start to each poll: until its one line is found, again 15 seconds later, at most 60 GETs'
    return ,@($start, (New-VLiteS8ArmCommand 'run' 'probe' 'GET' $list 'until-listed'),
        (New-VLiteS8ArmCommand 'run' 'probe' 'GET' $execution 'execution'), (New-VLiteS8ArmCommand 'run' 'probe' 'GET' $path 'job-after-start'), $ended,
        (New-VLiteS8ArmCommand 'run' 'probe' 'GET' $path 'job-after-execution'), (New-VLiteS8ArmCommand 'run' 'probe' 'GET' $list 'executions'), $query)
}

function Get-VLiteS8BindingReadCommands($Plan) {
    # The binding step's ReadOutput (Read-VLiteS8StepOutput): its query until the four lines are found, then its text and
    # the deciding response, published. The execution's name and the timespan exist only at run time.
    $job = Get-VLiteS8StepJobName $Plan.runId 'binding'
    $operation = Get-VLiteS8OperationId (Get-VLiteS8OwnedEntry $Plan "$script:VLiteS8Root/providers/Microsoft.App/jobs/$job")
    $url = Get-VLiteS8LogUrl $Plan.logWorkspaceCustomerId (Get-VLiteS8LogQuery $job "$job-0" $script:VLiteS8BindingMarkers) 'T'
    $url = $url.Substring(0, $url.LastIndexOf('&timespan=', [StringComparison]::Ordinal)).Replace("$job-0-", "$script:VLiteS8ExecutionPlaceholder-") +
        "&timespan=$script:VLiteS8TimespanPlaceholder"
    $query = New-VLiteS8UrlCommand 'run' $operation 'GET' $url 'log-query'
    $query.when = 'from 300 seconds before the job''s start to each poll: until its four lines are found, again 15 seconds later, at most 60 GETs'
    return ,(@($query) + (Get-VLiteS8PublishCommands $Plan $operation 'the binding query text') + (Get-VLiteS8PublishCommands $Plan $operation 'the binding response'))
}

function Get-VLiteS8ReportReadCommands($Plan) {
    # The report step's ReadOutput (Read-VLiteS8StepOutput; batch 73): its query until its one marker line is found, then
    # its text and the deciding response, published, then the line itself as transferReport. The execution's name and the
    # timespan exist only at run time.
    $job = Get-VLiteS8StepJobName $Plan.runId 'report'
    $operation = Get-VLiteS8OperationId (Get-VLiteS8OwnedEntry $Plan "$script:VLiteS8Root/providers/Microsoft.App/jobs/$job")
    $url = Get-VLiteS8LogUrl $Plan.logWorkspaceCustomerId (Get-VLiteS8LogQuery $job "$job-0" @($script:VLiteS8ReportMarker)) 'T'
    $url = $url.Substring(0, $url.LastIndexOf('&timespan=', [StringComparison]::Ordinal)).Replace("$job-0-", "$script:VLiteS8ExecutionPlaceholder-") +
        "&timespan=$script:VLiteS8TimespanPlaceholder"
    $query = New-VLiteS8UrlCommand 'run' $operation 'GET' $url 'log-query'
    $query.when = 'from 300 seconds before the job''s start to each poll: until its one line is found, again 15 seconds later, at most 60 GETs'
    return ,(@($query) + (Get-VLiteS8PublishCommands $Plan $operation 'the report query text') + (Get-VLiteS8PublishCommands $Plan $operation 'the report response') +
        (Get-VLiteS8PublishCommands $Plan $operation 'the transfer report line'))
}

function Get-VLiteS8CheckpointCommands($Plan) {
    # Step 7 (s8-checkpoint.ps1): each identity's fresh exact GET with its incarnation published, then the seed's three
    # objects, the ledger through the checkpoint and both plans' bytes (C3) published, then the producer policy document
    # when the inputs approve one (D4).
    $ids = Get-VLiteS8RunIds $Plan.runId
    $commands = @()
    foreach ($role in 'w0', 'gw', 'drv') {
        $commands += Get-VLiteS8GetCommand 'run' 'checkpoint' $ids.identities[$role] 'incarnation'
        $commands += Get-VLiteS8PublishCommands $Plan 'checkpoint' "the $role identity's incarnation"
    }
    foreach ($object in 'the seed authorization', 'the seed intent', 'the seed receipt', 'the ledger through the checkpoint',
        'the phase-1 plan', 'the phase-2 plan') {
        $commands += Get-VLiteS8PublishCommands $Plan 'checkpoint' $object
    }
    if ($null -ne $Plan.producerPolicyApproval) { $commands += Get-VLiteS8PublishCommands $Plan 'checkpoint' 'the producer policy document' }
    return ,$commands
}

$script:VLiteS8RoleDefinitionPlaceholder = '<role-definition-guid>'

function Get-VLiteS8FoundationScanCommands($Plan, [string]$Kind, [string]$Path, [switch]$List) {
    # One C4 scan (Read-VLiteS8C4Scan): its request's canonical bytes published, its GET through ReadRaw, then its
    # response's bytes published. Bytes this collection already holds are not published again.
    $get = New-VLiteS8ArmCommand 'run' 'foundation' 'GET' $Path 'c4-scan'
    $get.scan = $Kind
    if ($List) { $get.when = 'each nextLink page is one more GET, its request and response published the same way, at most 50 pages' }
    return ,((Get-VLiteS8PublishCommands $Plan 'foundation' "the $Kind scan's request") + @($get) +
        (Get-VLiteS8PublishCommands $Plan 'foundation' "the $Kind scan's response"))
}

function Get-VLiteS8FoundationReads($Plan) {
    # The foundation's ARM reads, by kind and path, in Invoke-VLiteS8C4Collect's order (dd009-s8-c4-evidence.md,
    # Requests): the group's resources, the account and its containers, each container and its assignments, the group's
    # assignments and eligibility, the account's local users, each identity and its federated credentials, each bound
    # principal's assignments, the group's apps with each app's revisions, its jobs with each job's executions, then each
    # role definition the assignment scans name. Lists sort ordinally, as the collector does; the run actor's and the
    # identities' principal IDs and the role definitions exist only at run time.
    $ids = Get-VLiteS8RunIds $Plan.runId
    $sorted = { param($Values) $strings = [string[]]@($Values); [Array]::Sort($strings, [StringComparer]::Ordinal); , $strings }
    $reads = [Collections.Generic.List[object]]::new()
    $add = { param([string]$Kind, [string]$Path, [bool]$List, $PrincipalFrom) $reads.Add(@{ kind = $Kind; path = $Path; list = $List; principalFrom = $PrincipalFrom }) }
    & $add 'resources' (Get-VLiteS8C4Path 'resources' $script:VLiteS8Root) $true $null
    & $add 'account' (Get-VLiteS8ArmExactPath $ids.account) $false $null
    & $add 'containers' (Get-VLiteS8C4Path 'containers' $ids.account) $true $null
    foreach ($id in (& $sorted @($ids.containers.Values))) {
        & $add "container:$($id.ToLowerInvariant())" (Get-VLiteS8ArmExactPath $id) $false $null
        & $add "container-assignments:$($id.ToLowerInvariant())" (Get-VLiteS8C4Path 'container-assignments' $id) $true $null
    }
    & $add 'rg-assignments' (Get-VLiteS8C4Path 'rg-assignments' $script:VLiteS8Root) $true $null
    & $add 'eligibility' (Get-VLiteS8C4Path 'eligibility' $script:VLiteS8Root) $true $null
    & $add 'local-users' (Get-VLiteS8C4Path 'local-users' $ids.account) $true $null
    foreach ($id in (& $sorted @($ids.identities.Values))) {
        & $add "identity:$($id.ToLowerInvariant())" (Get-VLiteS8C4Path 'identity' $id) $false $null
        & $add "federation:$($id.ToLowerInvariant())" (Get-VLiteS8C4Path 'federation' $id) $true $null
    }
    & $add 'principal-assignments:run' (Get-VLiteS8PrincipalAssignmentsPath $Plan.runActor.objectId) $true 'runActor'
    foreach ($role in 'w0', 'gw', 'drv') { & $add "principal-assignments:$role" (Get-VLiteS8PrincipalCommandPath) $true $ids.identities[$role] }
    $apps = @($ids.apps.Values) + @(@($Plan.originals) | Where-Object { $_.type -ceq 'Microsoft.App/containerApps' } | ForEach-Object { $_.id })
    & $add 'apps' (Get-VLiteS8C4Path 'apps' $script:VLiteS8Root) $true $null
    foreach ($id in (& $sorted $apps)) { & $add "revisions:$($id.ToLowerInvariant())" (Get-VLiteS8C4Path 'revisions' $id) $true $null }
    $jobs = @($ids.job) + @(@($Plan.resources) | Where-Object { $_.type -ceq 'Microsoft.App/jobs' -and $null -ne $_.requestStep } | ForEach-Object { $_.id })
    & $add 'jobs' (Get-VLiteS8C4Path 'jobs' $script:VLiteS8Root) $true $null
    foreach ($id in (& $sorted $jobs)) { & $add "executions:$($id.ToLowerInvariant())" (Get-VLiteS8C4Path 'executions' $id) $true $null }
    & $add 'role-definition' ("/subscriptions/$script:VLiteS8Subscription/providers/Microsoft.Authorization/roleDefinitions/" +
        "$script:VLiteS8RoleDefinitionPlaceholder`?api-version=2022-04-01") $false $null
    return ,$reads.ToArray()
}

function Get-VLiteS8FoundationScanList($Plan) {
    # Every C4 scan as Get-VLiteS8FoundationScanCommands lists it, in Invoke-VLiteS8C4Collect's order: the foundation's,
    # and without the approval the rehearsal's GET-only collection (rehearsal ruling 10).
    $commands = @()
    foreach ($read in (Get-VLiteS8FoundationReads $Plan)) {
        $scan = Get-VLiteS8FoundationScanCommands $Plan $read.kind $read.path -List:$read.list
        $get = $scan[2]
        if ($null -ne $read.principalFrom) { $get.principalFrom = $read.principalFrom; $get.purpose = 'principal-assignments' }
        if ($read.kind -ceq 'principal-assignments:run') { $get.when = 'with the identities'' three, one per bound object ID in ordinal order of the IDs; ' + $get.when }
        if ($read.kind -ceq 'role-definition') { $get.when = 'one per distinct role definition GUID the assignment scans name, in ordinal order' }
        $commands += $scan
    }
    return ,$commands
}

function Get-VLiteS8FoundationCommands($Plan) {
    # C3, with the producer policy approval only (s8-foundation.ps1): every C4 scan as Get-VLiteS8FoundationScanCommands
    # lists it, then the ledger through the checkpoint and the packet published. The checkpoint retained the ledger's
    # bytes, so its create answers 409 and the readback reuses them.
    $commands = @()
    $commands += Get-VLiteS8FoundationScanList $Plan
    $ledger = Get-VLiteS8PublishCommands $Plan 'foundation' 'the ledger through the checkpoint'
    $ledger[0].when = 'the checkpoint retained these bytes: 409 BlobAlreadyExists, and the readback reuses them'
    $commands += $ledger
    $commands += Get-VLiteS8PublishCommands $Plan 'foundation' 'the foundation packet'
    return ,$commands
}

function Get-VLiteS8CleanupCommands($Plan, $Entries) {
    # Remove-VLiteS8Run over a ledger holding $Entries with sequences 1..n: the inventory, then per
    # resource in (rank, sequence) order its dependents' absence, its readback, the DELETE, the
    # reads until it is gone and the absence check.
    $commands = Get-VLiteS8InventoryCommands 'cleanup' 'inventory'
    $sequenced = @(for ($index = 0; $index -lt @($Entries).Count; $index++) { @{ entry = @($Entries)[$index]; sequence = $index + 1 } })
    $ordered = @($sequenced | Sort-Object @{ Expression = { Get-VLiteS8CleanupRank $_.entry.id } }, @{ Expression = { [long]$_.sequence } })
    foreach ($item in $ordered) {
        $entry = $item.entry
        $operation = Get-VLiteS8OperationId $entry
        foreach ($dependent in (Get-VLiteS8CleanupDependents $Plan $entry.id $entry.type)) {
            $commands += Get-VLiteS8GetCommand 'cleanup' $operation $dependent.id 'dependent-absence'
        }
        $path = Get-VLiteS8ArmExactPath $entry.id
        $delete = New-VLiteS8ArmCommand 'cleanup' $operation 'DELETE' $path 'delete'
        $delete.headers = @{ 'If-Match' = '<last-ownership-readback-etag-if-returned>' }
        $commands += @((New-VLiteS8ArmCommand 'cleanup' $operation 'GET' $path 'readback'), $delete,
            (Get-VLiteS8OperationCommand 'cleanup' $operation),
            (New-VLiteS8ArmCommand 'cleanup' $operation 'GET' $path 'until-absent'),
            (New-VLiteS8ArmCommand 'cleanup' $operation 'GET' $path 'absence'))
    }
    return ,$commands
}

function Get-VLiteS8CleanupRereadCommands($Entries) {
    # After Remove-VLiteS8Run, S3's cleanup reads every record it leaves Absent again (Assert-VLiteS8CleanupAbsences,
    # s8-cleanup.ps1): after a full cleanup that is every ledgered resource, the step jobs their own steps deleted
    # included, by one exact GET each in ledger order. A run whose creates all resolved leaves none for cleanup to
    # resolve first.
    $commands = @(foreach ($entry in $Entries) {
        $read = Get-VLiteS8GetCommand 'cleanup' (Get-VLiteS8OperationId $entry) $entry.id 'absence-reread'
        $read.when = 'once per record cleanup leaves Absent; one that reads present refuses'
        $read
    })
    return ,$commands
}

function Get-VLiteS8PostflightCommands($Plan, $Entries) {
    # Postflight mode: every ledgered resource, then every planned one, absent; then the inventory.
    $commands = @(Get-VLiteS8TokenCommand 'postflight')
    $commands += @(foreach ($entry in $Entries) { Get-VLiteS8GetCommand 'postflight' (Get-VLiteS8OperationId $entry) $entry.id 'absence' })
    $commands += @(foreach ($entry in @($Plan.resources) + @($Plan.grants)) { Get-VLiteS8GetCommand 'postflight' 'planned' $entry.id 'absence' })
    $commands += @(foreach ($entry in $Entries | Where-Object { $_.type -ceq 'Microsoft.ManagedIdentity/userAssignedIdentities' }) {
        $command = New-VLiteS8ArmCommand 'postflight' 'run-principal' 'GET' (Get-VLiteS8PrincipalCommandPath) 'principal-assignments'
        $command.principalFrom = $entry.id
        $command
    })
    $commands += Get-VLiteS8InventoryCommands 'postflight' 'inventory'
    return ,$commands
}

function Get-VLiteS8KeygenCommand($Plan) {
    $separator = [IO.Path]::DirectorySeparatorChar
    $directory = $script:VLiteS8KeygenPlaceholder
    return (New-VLiteS8LocalCommand 'run' 'keygen' $Plan.tools.vliteServer.path @('gateway-keygen', '--kid',
        [string]$Plan.documents['gateway-config'].json.active_kid, '--generation', [string]$script:VLiteS8SecretGeneration,
        '--signing-key-out', "$directory${separator}signing-key", '--public-bundle-out', "$directory${separator}public-keys.json") 'keygen')
}

function Get-VLiteS8ImageCommands($Plan) {
    # Invoke-VLiteS8ImagePhase: the baseline, the run ACR's create, then the image build from a
    # byte-exact worktree of candidateSha, removed afterwards; once the receipt is written, the
    # image's help from its digest (s8-image-help.ps1, rehearsal ruling 9), with the hash's arguments.
    # Batch 72c: each log read is repeated, bounded, until the run's log is complete (Read-VLiteS8CompleteTaskLog).
    if ($Plan.phase -cne 'image') { throw 'not a phase-1 plan' }
    $repository = $script:VLiteS8RepositoryPlaceholder
    $worktree = $script:VLiteS8WorktreePlaceholder
    $hashLogs = New-VLiteS8LocalCommand 'image' 'image-build' 'az' (Get-VLiteS8ImageHashLogArguments $Plan '<binary-run-id>') 'binary-hash-logs'
    $hashLogs.when = $script:VLiteS8TaskLogWhen
    $helpLogs = New-VLiteS8LocalCommand 'image' 'image-help' 'az' (Get-VLiteS8ImageHashLogArguments $Plan '<image-help-run-id>') 'image-help-logs'
    $helpLogs.when = $script:VLiteS8TaskLogWhen
    $commands = @(Get-VLiteS8TokenCommand 'image')
    $commands += Get-VLiteS8InventoryCommands 'image' 'baseline'
    $commands += Get-VLiteS8CreateCommands 'image' $Plan $Plan.resources[0]
    $commands += @(
        (New-VLiteS8LocalCommand 'image' 'image-build' 'git' (@('-C', $repository) + $script:VLiteS8CheckoutConfig +
            @('worktree', 'add', '--detach', $worktree, $Plan.image.candidateSha)) 'checkout'),
        (New-VLiteS8LocalCommand 'image' 'image-build' 'git' @('-C', $worktree, 'rev-parse', 'HEAD') 'checkout'),
        (New-VLiteS8LocalCommand 'image' 'image-build' 'git' @('-C', $worktree, 'status', '--porcelain', '--untracked-files=all') 'checkout'),
        (New-VLiteS8LocalCommand 'image' 'image-build' 'az' (Get-VLiteS8ImageBuildArguments $Plan $worktree) 'acr-build'),
        (New-VLiteS8LocalCommand 'image' 'image-build' 'az' (Get-VLiteS8ImageShowArguments $Plan) 'acr-show'),
        (New-VLiteS8LocalCommand 'image' 'image-build' 'az' (Get-VLiteS8ImageHashArguments $Plan '<binary-hash-task>') 'binary-hash'),
        $hashLogs,
        (New-VLiteS8LocalCommand 'image' 'image-build' 'git' @('-C', $repository, 'worktree', 'remove', '--force', $worktree) 'cleanup'),
        (New-VLiteS8LocalCommand 'image' 'image-build' 'git' @('-C', $repository, 'worktree', 'prune') 'cleanup'),
        (New-VLiteS8LocalCommand 'image' 'image-help' 'az' (Get-VLiteS8ImageHashArguments $Plan '<image-help-task>') 'image-help'),
        $helpLogs)
    return ,$commands
}

function Get-VLiteS8RequestStepCommands($Plan, $Entry) {
    # Invoke-VLiteS8RequestStep (decision 41, W6), after the checkpoint: one (step, n)'s request published create-only at
    # its fixed locator and read back, then its pre-created job's one start with no body, the executions list until the
    # execution shows, the execution and the job after the start, the reads until the execution ends, the job after it,
    # then the list again. The job is never updated or deleted there: cleanup removes it. Phase 2 stops at the
    # checkpoint, so it never runs these; the step's caller does, n above 0 only once every lower n of the step started.
    $operation = Get-VLiteS8OperationId $Entry
    $url = Get-VLiteS8EvidenceUrl $Plan (Get-VLiteS8RequestName $Entry.requestStep $Entry.n)
    $path = Get-VLiteS8ArmExactPath $Entry.id
    $list = Get-VLiteS8ArmJobPath $Entry.id 'executions'
    $execution = Get-VLiteS8ArmJobPath $Entry.id "executions/$script:VLiteS8ExecutionPlaceholder"
    $put = New-VLiteS8UrlCommand 'request' $operation 'PUT' $url 'request'
    $put.headers = @{ 'If-None-Match' = '*' }
    $put.when = 'no answer, 408, 429, 5xx or 409 BlobAlreadyExists: the readback decides, and an absent blob gets another create-only PUT 2 seconds later, three PUTs in all; another request at the name refuses'
    $commands = @($put, (New-VLiteS8UrlCommand 'request' $operation 'GET' $url 'readback'),
        (New-VLiteS8ArmCommand 'request' $operation 'POST' (Get-VLiteS8ArmJobPath $Entry.id 'start') 'start'),
        (New-VLiteS8ArmCommand 'request' $operation 'GET' $list 'until-listed'),
        (New-VLiteS8ArmCommand 'request' $operation 'GET' $execution 'execution'),
        (New-VLiteS8ArmCommand 'request' $operation 'GET' $path 'job-after-start'),
        (New-VLiteS8ArmCommand 'request' $operation 'GET' $execution 'until-ended'),
        (New-VLiteS8ArmCommand 'request' $operation 'GET' $path 'job-after-execution'),
        (New-VLiteS8ArmCommand 'request' $operation 'GET' $list 'executions'))
    foreach ($command in $commands) {
        $command.condition = "After the checkpoint, by the $($Entry.requestStep) step's caller, never phase 2; its request is ledgered, then its start flushed Dispatched, before the POST; n $($Entry.n) only once every lower n of the step started, since an Unknown start is never replayed"
    }
    return ,$commands
}

function Get-VLiteS8PhaseTwoCommands($Plan) {
    # Invoke-VLiteS8PhaseTwo, then -Mode Cleanup and Postflight over the complete run. The step jobs are deleted by
    # their own steps, so cleanup skips them, reads them absent again and postflight checks them absent. The request
    # steps' jobs are created before the checkpoint and started after it, by their steps' caller (decision 41), so
    # cleanup deletes them. Once the run actor's evidence grant read back, -Mode Cleanup first exports s8-evidence: the
    # data-plane reads the rehearsal's list names (Get-VLiteS8EvidenceExportCommands).
    if ($Plan.phase -ceq 'image') { throw 'not a phase-2 plan' }
    $entries = Get-VLiteS8RunLedgerOrder $Plan
    $registry = $entries[0]
    $main = @($entries | Where-Object { -not $_.step })
    $requestJobs = @($main | Where-Object { $null -ne $_.requestStep })
    $commands = @(Get-VLiteS8TokenCommand 'run')
    $commands += Get-VLiteS8KeygenCommand $Plan
    $commands += Get-VLiteS8InventoryCommands 'run' 'start'
    $commands += Get-VLiteS8PreflightCommands $Plan
    $commands += New-VLiteS8ArmCommand 'run' 'capacity' 'GET' (Get-VLiteS8ArmUsagesPath) 'list'
    $commands += @((Get-VLiteS8GetCommand 'run' $Plan.imports[$registry.id].operationId $registry.id 'import'),
        (Get-VLiteS8GetCommand 'run' $Plan.imports[$registry.id].operationId $registry.id 'readback'))
    $probeJob = (Get-VLiteS8RunIds $Plan.runId).job
    foreach ($entry in @($main | Select-Object -Skip 1 | Where-Object { $null -eq $_.requestStep })) {
        $commands += Get-VLiteS8CreateCommands 'run' $Plan $entry
        # Section 8 (F2d ruling 3): drv's job, the first of the apps and the job, runs its one probe before w0 is created.
        if ([string]::Equals($entry.id, $probeJob, [StringComparison]::Ordinal)) { $commands += Get-VLiteS8ProbeCommands $Plan }
    }
    $commands += Get-VLiteS8EvidenceCommands $Plan
    $seed = Get-VLiteS8DriverStepCommands $Plan 'seed'
    $seed[0].when = "no earlier than $script:VLiteS8DrvGrantSeconds seconds after the last drv grant's confirmation (h-wiring D2)"
    $commands += $seed
    $commands += Get-VLiteS8DriverStepCommands $Plan 'binding'
    $commands += Get-VLiteS8BindingReadCommands $Plan
    # N5: the control step, whose output is never read.
    $commands += Get-VLiteS8DriverStepCommands $Plan 'control'
    # Batch 73: the report step, then its line's query and its three publishes.
    $commands += Get-VLiteS8DriverStepCommands $Plan 'report'
    $commands += Get-VLiteS8ReportReadCommands $Plan
    foreach ($entry in $requestJobs) { $commands += Get-VLiteS8CreateCommands 'run' $Plan $entry }
    $commands += Get-VLiteS8CheckpointCommands $Plan
    # C3: with the producer policy approval, the foundation follows the checkpoint and the platform check.
    if ($null -ne $Plan.producerPolicyApproval) { $commands += Get-VLiteS8FoundationCommands $Plan }
    foreach ($entry in $requestJobs) { $commands += Get-VLiteS8RequestStepCommands $Plan $entry }
    $commands += Get-VLiteS8CleanupCommands $Plan $main
    $commands += Get-VLiteS8CleanupRereadCommands $entries
    $commands += Get-VLiteS8PostflightCommands $Plan $entries
    return ,$commands
}

$script:VLiteS8MarkerPlaceholder = '<marker>'
$script:VLiteS8BlobPlaceholder = '<blob-name>'

function Get-VLiteS8SafetyProbePlanTargets($Plan) {
    # Get-VLiteS8SafetyProbeTargets' choice, at plan time (s8-safety-probes.ps1): per type, in the safety table's order, the
    # first planned resource of the type (resources, then grants) that is not a driver step job. The run probes exactly
    # these, each only once its ledger shows this run's confirmed create, or refuses; no other resource stands in.
    $entries = @(@($Plan.resources) + @($Plan.grants))
    return ,@(foreach ($type in $script:VLiteS8SafetyProbeTypes) {
        $first = @($entries | Where-Object { $_ -is [Collections.IDictionary] -and [string]::Equals([string]$_.type, $type, [StringComparison]::Ordinal) -and $null -eq $_.step })
        if ($first.Count -eq 0) { throw "the plan has no safety probe target of type $type" }
        $first[0]
    })
}

function Get-VLiteS8SafetyProbeCommands($Plan) {
    # Invoke-VLiteS8SafetyProbes (rehearsal ruling 3, with R2b's live-safety fixes): per target, IfNoneMatch then IfMatch,
    # each the readback before (the exact GET, then an app's revisions or a job's executions through their nextLink pages),
    # one PUT of the target's creation with the kind's one header, the polls of an operation a 2xx names, then the same
    # reads after it. The PUT sends the bytes the run's create sent, which only the transport that confirmed that create
    # holds, in this process; so the imported registry, which phase 1's process created, is never sent a request and has
    # none here. A 2xx whose reads after differ from those before only in the provider's stamps is recorded ignored, and
    # the probing goes on (the shape probe's M6, as amended); a change beyond the stamps, or an unknown outcome, stops the
    # run. The targets come in the runner's order: the table's, with the grant ($script:VLiteS8SafetyProbeLast) last (the
    # coordinator's ruling on call 4).
    $commands = @()
    # The list itself (the function returns it with a comma): @() around the call would nest it as one element.
    $targets = Get-VLiteS8SafetyProbePlanTargets $Plan
    $ordered = @($targets | Where-Object { -not [string]::Equals([string]$_.type, $script:VLiteS8SafetyProbeLast, [StringComparison]::Ordinal) }) +
        @($targets | Where-Object { [string]::Equals([string]$_.type, $script:VLiteS8SafetyProbeLast, [StringComparison]::Ordinal) })
    foreach ($entry in $ordered) {
        if ($Plan.imports -is [Collections.IDictionary] -and $Plan.imports.Contains($entry.id)) { continue }
        $type = [string]$entry.type
        $path = Get-VLiteS8ArmExactPath $entry.id
        $list = $null
        if ([string]::Equals($type, 'Microsoft.App/containerApps', [StringComparison]::Ordinal)) { $list = "$($entry.id)/revisions?api-version=$($script:VLiteS8ArmApi[$type])" }
        if ([string]::Equals($type, 'Microsoft.App/jobs', [StringComparison]::Ordinal)) { $list = "$($entry.id)/executions?api-version=$($script:VLiteS8ArmApi[$type])" }
        foreach ($kind in @($script:VLiteS8SafetyProbeHeaders.Keys)) {
            $reads = @{}
            foreach ($when in 'before', 'after') {
                $reads[$when] = @(New-VLiteS8ArmCommand 'rehearsal' 'safety-probe' 'GET' $path "readback-$when")
                if ($null -ne $list) {
                    $read = New-VLiteS8ArmCommand 'rehearsal' 'safety-probe' 'GET' $list "list-$when"
                    $read.when = 'each nextLink page, on the same endpoint and API version, is one more GET'
                    $reads[$when] += $read
                }
            }
            $put = New-VLiteS8ArmCommand 'rehearsal' 'safety-probe' 'PUT' $path 'probe' (Get-VLiteS8SafetyProbeBodyDescription $entry)
            $header = $script:VLiteS8SafetyProbeHeaders[$kind]
            $put.headers = @{ $header[0] = $header[1] }
            $put.when = 'only under the planned stop''s eligibility, if this process''s transport confirmed the target''s create (a job''s may be a retry''s, as the ledger shows) and the readback before is still the target''s own as cleanup judges it; one exchange, never replayed'
            $poll = Get-VLiteS8OperationCommand 'rehearsal' 'safety-probe'
            $poll.when = 'only after a 2xx naming an operation (the conditional ignored): Azure-AsyncOperation by status, else Location, waited out with GETs only (residual R-PROBE-LOCATION); then the reads after. A 2xx whose reads after differ from those before only in the provider''s stamps is recorded ignored, and the probing goes on; a change beyond the stamps, or an unknown outcome, stops the run'
            foreach ($command in @($reads['before']) + @($put, $poll) + @($reads['after'])) { $command.kind = $kind; $commands += $command }
        }
    }
    return ,$commands
}

function Get-VLiteS8SafetyProbeBodyDescription($Entry) {
    # A probe PUT's body, by description: the target's creation, named by its create's operation.
    return [ordered]@{ from = 'creation'; operationId = (Get-VLiteS8OperationId $Entry) }
}

function Get-VLiteS8EvidenceListCommands([string]$Listing, [string]$Purpose) {
    $first = New-VLiteS8UrlCommand 'rehearsal' 'export' 'GET' $Listing $Purpose
    $next = New-VLiteS8UrlCommand 'rehearsal' 'export' 'GET' "$Listing&marker=$script:VLiteS8MarkerPlaceholder" $Purpose
    $next.when = 'while a page names a NextMarker: at most 100 pages, and no marker twice'
    return ,@($first, $next)
}

function Get-VLiteS8EvidenceExportCommands($Plan) {
    # Export-VLiteS8Evidence (s8-evidence-export.ps1, rehearsal ruling 4), once cleanup requires an export: the storage
    # token, the container's listing page by page, each listed blob's GET in ordinal order of the names, then the listing
    # again, which must not have changed. The blobs' names and the later pages' markers exist only at run time.
    $target = Get-VLiteS8EvidenceTarget $Plan
    $base = "https://$($target.account).blob.core.windows.net/$($target.container)"
    $listing = "$base`?restype=container&comp=list&maxresults=1000"
    $token = New-VLiteS8LocalCommand 'rehearsal' 'export' 'az' (Get-VLiteS8EvidenceTokenArguments) 'evidence-token'
    $token.when = 'one per sender (the listing''s, and the blobs'' by content type) at its first request, then every four minutes'
    $blob = New-VLiteS8UrlCommand 'rehearsal' 'export' 'GET' "$base/$script:VLiteS8BlobPlaceholder" 'export'
    $blob.when = 'each listed blob once, in ordinal order of the names'
    return ,(@($token) + (Get-VLiteS8EvidenceListCommands $listing 'list') + @($blob) + (Get-VLiteS8EvidenceListCommands $listing 'relist'))
}

function Get-VLiteS8RehearsalCommands($Plan) {
    # -Mode Rehearsal after phase 2's planned stop (s8-rehearsal.ps1): without the producer policy approval, C4's GET-only
    # collection, each scan's request and response published as the foundation's are (ruling 10); then the safety
    # probes (ruling 3), the export (ruling 4) and cleanup over the run (ruling 5). Up to the stop the rehearsal sends
    # phase 2's run commands through its checkpoint, or its foundation with the approval: it never runs a request step.
    # Postflight is its own mode.
    if ($Plan.phase -ceq 'image') { throw 'not a phase-2 plan' }
    $commands = @()
    if ($null -eq $Plan.producerPolicyApproval) {
        $commands += @(foreach ($command in (Get-VLiteS8FoundationScanList $Plan)) { $command.phase = 'rehearsal'; $command.step = 'c4'; $command })
    }
    $commands += Get-VLiteS8SafetyProbeCommands $Plan
    $commands += Get-VLiteS8EvidenceExportCommands $Plan
    $entries = Get-VLiteS8RunLedgerOrder $Plan
    $commands += Get-VLiteS8CleanupCommands $Plan @($entries | Where-Object { -not $_.step })
    $commands += Get-VLiteS8CleanupRereadCommands $entries
    return ,$commands
}
function Get-VLiteS8ArgumentValue([string[]]$Arguments, [string]$Flag) {
    $values = @(for ($index = 0; $index -lt $Arguments.Count - 1; $index++) { if ($Arguments[$index] -ceq $Flag) { $Arguments[$index + 1] } })
    if ($values.Count -ne 1) { return $null }
    return $values[0]
}

function Test-VLiteS8GitCommand([string[]]$Arguments) {
    # Only the image build's checkout, each in an explicit directory: the byte-exact worktree add
    # (with exactly the checkout settings, nothing else configured), rev-parse, status, the worktree
    # remove and prune.
    if ($Arguments.Count -lt 3 -or $Arguments[0] -cne '-C') { return $false }
    $rest = [string[]]@($Arguments | Select-Object -Skip 2)
    $checkout = [string[]]@($script:VLiteS8CheckoutConfig)
    if ($rest.Count -eq $checkout.Count + 5 -and ($rest[0..($checkout.Count - 1)] -join "`n") -ceq ($checkout -join "`n") -and
        ($rest[$checkout.Count..($checkout.Count + 2)] -join ' ') -ceq 'worktree add --detach') {
        return $true
    }
    $verb = $rest -join ' '
    return ($verb -ceq 'rev-parse HEAD' -or $verb -ceq 'status --porcelain --untracked-files=all' -or $verb -ceq 'worktree prune' -or
        ($rest.Count -eq 4 -and ($rest[0..2] -join ' ') -ceq 'worktree remove --force'))
}

$script:VLiteS8ScopeQueryRefusal = 'the campaign''s query templates could widen a query'

function Get-VLiteS8ScopeQueryTemplate($Plan, [string]$Query, [string]$Execution) {
    # One Log Analytics read on the run's workspace by its URL template (batch 73, option A; batch 74 adds d9's). The
    # template leaves only its timespan, once, at its end, and a job's read also its execution's name, where that name
    # occurs once in the execution's query (inside the KQL literal the log channel quotes it in, which
    # Assert-VLiteS8LogExecution's grammar cannot leave). Anything else refuses the plan: a run-time value anywhere else
    # could widen the query.
    $refusal = $script:VLiteS8ScopeQueryRefusal
    $url = Get-VLiteS8LogUrl $Plan.logWorkspaceCustomerId $Query 'T'
    $url = $url.Substring(0, $url.LastIndexOf('&timespan=', [StringComparison]::Ordinal))
    if ($url.IndexOfAny([char[]]@('<', '>')) -ge 0) { throw $refusal }
    if ($Execution.Length -gt 0) {
        $at = $url.IndexOf("$Execution-", [StringComparison]::Ordinal)
        if ($at -lt 0 -or $url.IndexOf("$Execution-", $at + 1, [StringComparison]::Ordinal) -ge 0) { throw $refusal }
        $url = $url.Substring(0, $at) + "$script:VLiteS8ExecutionPlaceholder-" + $url.Substring($at + $Execution.Length + 1)
    }
    return "$url&timespan=$script:VLiteS8TimespanPlaceholder"
}

function Get-VLiteS8CampaignScopeQueryUrls($Plan) {
    # Batch 73 (the coordinator's rulings, option A): the campaign's Log Analytics reads, each by its URL template
    # (Get-VLiteS8ScopeQueryTemplate), built here from the plan alone. ReadConsole's: w0's three console reads (S3's
    # VLiteS8CampaignConsoleReads, S2's console query), then each xfer and stage request job's refusal line (S2's
    # Get-VLiteS8CampaignStepRefusalQuery); they must be exactly the URLs S3's seams send
    # (Get-VLiteS8CampaignConsoleQueryUrls). Then ReadOutput's: each work, stage and suffix request job's marker lines, as
    # Read-VLiteS8StepOutput queries them (work's and the suffix's drv-work line, stage's C4 stage line;
    # Read-VLiteS8CampaignOutput). d9's reads are the composition's (Get-VLiteS8D9QueryUrls), not the campaign's.
    $refusal = $script:VLiteS8ScopeQueryRefusal
    $id = (Get-VLiteS8RunIds $Plan.runId).apps['w0']
    $w0 = $id.Substring($id.LastIndexOf('/') + 1)
    $console = [Collections.Generic.List[string]]::new()
    foreach ($read in $script:VLiteS8CampaignConsoleReads) {
        if (-not [string]::Equals([string]$read[0], 'w0', [StringComparison]::Ordinal)) { throw $refusal }
        $console.Add((Get-VLiteS8ScopeQueryTemplate $Plan (Get-VLiteS8CampaignConsoleQuery $w0 @(foreach ($name in $read[1]) { $script:VLiteS8CampaignMarkers[$name] })) ''))
    }
    $outputs = [Collections.Generic.List[string]]::new()
    foreach ($entry in @(@($Plan.resources) | Where-Object { $_ -is [Collections.IDictionary] -and $_['requestStep'] -is [string] })) {
        $job = [string]$entry['name']
        $step = [string]$entry['requestStep']
        if ([string]::Equals($step, 'xfer', [StringComparison]::Ordinal) -or [string]::Equals($step, 'stage', [StringComparison]::Ordinal)) {
            $console.Add((Get-VLiteS8ScopeQueryTemplate $Plan (Get-VLiteS8CampaignStepRefusalQuery $job "$job-0") "$job-0"))
        }
        $marker = $null
        if ([string]::Equals($step, 'stage', [StringComparison]::Ordinal)) { $marker = $script:VLiteS8CampaignStageMarker }
        if ([string]::Equals($step, 'work', [StringComparison]::Ordinal) -or [string]::Equals($step, 'suffix', [StringComparison]::Ordinal)) {
            $marker = $script:VLiteS8CampaignWorkMarker
        }
        if ($null -ne $marker) { $outputs.Add((Get-VLiteS8ScopeQueryTemplate $Plan (Get-VLiteS8LogQuery $job "$job-0" @($marker)) "$job-0")) }
    }
    if (((Get-VLiteS8CampaignConsoleQueryUrls $Plan) -join "`n") -cne ($console -join "`n")) { throw "$refusal`: ReadConsole's reads are not these" }
    return ,[string[]](@($console) + @($outputs))
}

# Batch 74 (dd009-s8-run-composition.md section 5.4): d9's two marker lines, the accepted one first, as S5's d9-accept
# contract names them ($script:VLiteS8D9StepContract, s8-d9-step.ps1, which the plan's lanes don't load; the suites pin
# the two to it).
$script:VLiteS8D9QueryMarkers = @('vlite.dd009-d9-accepted/1', 'vlite.dd009-d9-refused/1')
$script:VLiteS8D9QueryRefusal = 'd9''s reads: the plan''s d9 jobs are not exactly its pool, numbered from 0 in plan order'

function Get-VLiteS8D9QueryUrls($Plan) {
    # Batch 74: d9's output reads, each by its URL template (Get-VLiteS8ScopeQueryTemplate), built as work's are. For each
    # job of d9's pool in plan order (d9-0, then d9-1): the accepted marker's read, then the refused marker's, each one
    # marker alone, as New-VLiteS8D9StepReader asks Read-VLiteS8StepOutput for the one its execution's final status calls
    # for (s8-d9-step.ps1). The plan's d9 jobs, by their exact requestStep, must be exactly the pool VLiteS8RequestSteps
    # gives d9, numbered from 0. -Mode Run's composition lists these (Get-VLiteS8RunCompositionCommands), and the scope
    # admits exactly these under -Campaign: one builder for both.
    $pools = @(@($script:VLiteS8RequestSteps) | Where-Object { $_ -is [Collections.IDictionary] -and [string]::Equals([string]$_['step'], 'd9', [StringComparison]::Ordinal) })
    $jobs = [Collections.Generic.List[string]]::new()
    foreach ($entry in @($Plan.resources)) {
        if ($entry -isnot [Collections.IDictionary] -or $entry['requestStep'] -isnot [string] -or
            -not [string]::Equals([string]$entry['requestStep'], 'd9', [StringComparison]::Ordinal)) { continue }
        $n = $entry['n']
        if (($n -isnot [int] -and $n -isnot [long]) -or [long]$n -ne [long]$jobs.Count -or $entry['name'] -isnot [string]) { throw $script:VLiteS8D9QueryRefusal }
        $jobs.Add([string]$entry['name'])
    }
    if ($pools.Count -ne 1 -or [long]$jobs.Count -ne [long]$pools[0]['pool']) { throw $script:VLiteS8D9QueryRefusal }
    $urls = [Collections.Generic.List[string]]::new()
    foreach ($job in $jobs) {
        foreach ($marker in $script:VLiteS8D9QueryMarkers) {
            $urls.Add((Get-VLiteS8ScopeQueryTemplate $Plan (Get-VLiteS8LogQuery $job "$job-0" @($marker)) "$job-0"))
        }
    }
    return ,[string[]]$urls.ToArray()
}

function Assert-VLiteS8CommandScope($Plan, $Commands, [switch]$Rehearsal, [switch]$Campaign) {
    # Decision 21: the list touches only the S8 group and the run's own resources. IDs compare
    # exactly (ordinal), as the transport sends them. Only phase 1 builds the image (decision 20(d)).
    # R2c: -Rehearsal admits the rehearsal's own requests after phase 2's planned stop (Get-VLiteS8RehearsalCommands):
    # C4's reads without the approval too, the safety probes and the export. A probe PUT goes only to a planned probe
    # target, the imported registry included, with one of the two probe headers and the readback's body; without
    # -Rehearsal, none is admitted.
    # Batch 73: -Campaign admits the campaign's own requests after phase 2 (Get-VLiteS8CampaignCommands, s8-campaign.ps1):
    # w0's and gw's revisions lists, and a revision's replicas by its template; the revision actions of the campaign's
    # faults on w0 only, by their template and with no body; and its Log Analytics reads, each exactly one of
    # Get-VLiteS8CampaignScopeQueryUrls' templates. Batch 74: it also admits -Mode Run's composition's
    # (Get-VLiteS8RunCompositionCommands, s8-run-composition.ps1): d9's output reads, each exactly one of
    # Get-VLiteS8D9QueryUrls' templates; its publishes, readbacks, C4 scans and successor read are the run's own objects,
    # foundation reads and resource. Batch 81: and W7, the run's own phase-1 receipt, at its fixed locator (W1b's
    # locators.image_receipt): a create-only PUT and its GET, as a request's. Without -Campaign, none of them is admitted.
    # A list is the rehearsal's or the campaign's, never both.
    if ($Rehearsal -and $Campaign) { throw 'a command list is the rehearsal''s or the campaign''s, not both' }
    $owned = [Collections.Generic.Dictionary[string, object]]::new([StringComparer]::Ordinal)
    foreach ($entry in @($Plan.resources) + @($Plan.grants)) { $owned[(Get-VLiteS8ArmExactPath $entry.id)] = $entry }
    $reads = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    foreach ($path in @(Get-VLiteS8ArmListPaths) + @(Get-VLiteS8ArmProjectionIds | ForEach-Object { Get-VLiteS8ArmExactPath $_ })) {
        $null = $reads.Add($path)
    }
    $imported = @()
    if ($Plan.imports -is [Collections.IDictionary]) { $imported = @(@($Plan.imports.Keys) | ForEach-Object { Get-VLiteS8ArmExactPath $_ }) }
    $registryName = $Plan.image.registryId.Substring($Plan.image.registryId.LastIndexOf('/') + 1)
    $imagePhase = $Plan.phase -ceq 'image'
    # Item 5: phase 2 reads the environment's usages, and each driver step job is started with no
    # body and has its executions read; so is each request step's job (decision 41).
    $starts = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    # h-wiring: phase 2's LA preflight reads its three exact paths and queries the run's workspace once, pinned, and the
    # binding's and the report step's reads query it by their templates (batch 73). The evidence container takes the
    # readiness GET of its reserved name, and create-only PUTs and GETs of objects named by their bytes' SHA-256.
    $queries = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    $evidenceUrls = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    # Decision 41 (W6): each pre-created job's request, at its fixed locator: a create-only PUT and its readback GET.
    $requestUrls = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    # R2c: the planned probe targets' exact paths, each with its PUT's body by description (never the imported registry,
    # which the run never probes), and the export's listing and blob GETs.
    $probes = [Collections.Generic.Dictionary[string, string]]::new([StringComparer]::Ordinal)
    $exports = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    # Batch 73: the campaign's revision actions, by their template.
    $revisionActions = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    $objectUrl = $null
    if (-not $imagePhase) {
        foreach ($path in Get-VLiteS8LogPreflightRequests) { $null = $reads.Add($path) }
        $null = $queries.Add((Get-VLiteS8LogUrl $Plan.logWorkspaceCustomerId $script:VLiteS8LogAccessQuery $script:VLiteS8LogAccessTimespan))
        if (@(@($Plan.driverSteps) | Where-Object { $null -ne $_ -and $_.step -ceq 'binding' }).Count -eq 1) {
            $null = $queries.Add((Get-VLiteS8BindingReadCommands $Plan)[0].url)
        }
        if (@(@($Plan.driverSteps) | Where-Object { $null -ne $_ -and $_.step -ceq 'report' }).Count -eq 1) {
            $null = $queries.Add((Get-VLiteS8ReportReadCommands $Plan)[0].url)
        }
        $objectUrl = Get-VLiteS8EvidenceUrl $Plan "objects/$script:VLiteS8ObjectPlaceholder"
        $null = $evidenceUrls.Add($objectUrl)
        $null = $evidenceUrls.Add((Get-VLiteS8EvidenceUrl $Plan $script:VLiteS8EvidenceReadyName))
        $null = $reads.Add((Get-VLiteS8ArmUsagesPath))
        foreach ($entry in @(@($Plan.resources) | Where-Object { $_.type -ceq 'Microsoft.App/jobs' -and ($null -ne $_.step -or $null -ne $_.requestStep) })) {
            $null = $starts.Add((Get-VLiteS8ArmJobPath $entry.id 'start'))
            $null = $reads.Add((Get-VLiteS8ArmJobPath $entry.id 'executions'))
            $null = $reads.Add((Get-VLiteS8ArmJobPath $entry.id "executions/$script:VLiteS8ExecutionPlaceholder"))
            if ($null -ne $entry.requestStep) { $null = $requestUrls.Add((Get-VLiteS8EvidenceUrl $Plan (Get-VLiteS8RequestName $entry.requestStep $entry.n))) }
        }
        # C3: with the producer policy approval, the foundation's C4 reads (Get-VLiteS8FoundationReads): the run's and
        # the group's lists, the run's resources, the originals' app revisions and the role definitions' template. The
        # rehearsal's GET-only collection reads the same without the approval (ruling 10).
        if ($null -ne $Plan.producerPolicyApproval -or $Rehearsal) {
            foreach ($read in (Get-VLiteS8FoundationReads $Plan)) { if ($null -eq $read.principalFrom -or $read.principalFrom -ceq 'runActor') { $null = $reads.Add($read.path) } }
        }
        if ($Rehearsal) {
            foreach ($entry in (Get-VLiteS8SafetyProbePlanTargets $Plan)) {
                if ($Plan.imports -is [Collections.IDictionary] -and $Plan.imports.Contains($entry.id)) { continue }
                $probes[(Get-VLiteS8ArmExactPath $entry.id)] = ConvertTo-VLiteS8Canonical (Get-VLiteS8SafetyProbeBodyDescription $entry)
                $api = $script:VLiteS8ArmApi[[string]$entry.type]
                if ([string]::Equals([string]$entry.type, 'Microsoft.App/containerApps', [StringComparison]::Ordinal)) { $null = $reads.Add("$($entry.id)/revisions?api-version=$api") }
                if ([string]::Equals([string]$entry.type, 'Microsoft.App/jobs', [StringComparison]::Ordinal)) { $null = $reads.Add("$($entry.id)/executions?api-version=$api") }
            }
            $target = Get-VLiteS8EvidenceTarget $Plan
            $base = "https://$($target.account).blob.core.windows.net/$($target.container)"
            $listing = "$base`?restype=container&comp=list&maxresults=1000"
            foreach ($url in @($listing, "$listing&marker=$script:VLiteS8MarkerPlaceholder", "$base/$script:VLiteS8BlobPlaceholder")) { $null = $exports.Add($url) }
        }
        if ($Campaign) {
            $ids = Get-VLiteS8RunIds $Plan.runId
            $api = $script:VLiteS8ArmApi['Microsoft.App/containerApps']
            foreach ($role in @('w0', 'gw')) {
                $null = $reads.Add("$($ids.apps[$role])/revisions?api-version=$api")
                $null = $reads.Add("$($ids.apps[$role])/revisions/$script:VLiteS8RevisionPlaceholder/replicas?api-version=$api")
            }
            foreach ($fault in $script:VLiteS8CampaignFaults) {
                foreach ($action in @(Get-VLiteS8FaultActions $Plan ([ordered]@{ fault = $fault; target = 'w0' }))) { $null = $revisionActions.Add([string]$action.path) }
            }
            foreach ($url in (Get-VLiteS8CampaignScopeQueryUrls $Plan)) { $null = $queries.Add($url) }
            foreach ($url in (Get-VLiteS8D9QueryUrls $Plan)) { $null = $queries.Add($url) }
            # Batch 81 (run D's finding): the composition publishes W7 there through the fixed-name publisher.
            $null = $requestUrls.Add((Get-VLiteS8EvidenceUrl $Plan 'receipts/v1/image.json'))
        }
        # Section 8 (F2d ruling 3): drv's own job starts its one capacity probe with no body, its executions are read, and
        # its one line is queried by its template.
        $probeJobs = @(@($Plan.resources) | Where-Object { [string]::Equals([string]$_.type, 'Microsoft.App/jobs', [StringComparison]::Ordinal) -and
            $null -eq $_.step -and $null -eq $_.requestStep -and [string]::Equals([string]$_.role, 'drv', [StringComparison]::Ordinal) })
        if ($probeJobs.Count -eq 1) {
            $null = $starts.Add((Get-VLiteS8ArmJobPath $probeJobs[0].id 'start'))
            $null = $reads.Add((Get-VLiteS8ArmJobPath $probeJobs[0].id 'executions'))
            $null = $reads.Add((Get-VLiteS8ArmJobPath $probeJobs[0].id "executions/$script:VLiteS8ExecutionPlaceholder"))
            $null = $queries.Add((Get-VLiteS8ProbeQueryUrl $Plan))
        }
    }
    foreach ($command in @($Commands)) {
        if ($command -isnot [Collections.IDictionary]) { throw 'command list entries must be commands' }
        $label = "$($command.method) $($command.path)$($command.url)$($command.file) $(@($command.arguments) -join ' ')".Trim()
        if ($command.Contains('url')) {
            $url = $command.url
            $exact = $url -is [string] -and -not $command.Contains('path') -and -not $command.Contains('body')
            if ($exact -and $command.method -ceq 'GET' -and ($queries.Contains($url) -or $evidenceUrls.Contains($url) -or $requestUrls.Contains($url) -or
                $exports.Contains($url))) { continue }
            if ($exact -and $command.method -ceq 'PUT' -and ($url -ceq $objectUrl -or $requestUrls.Contains($url)) -and $command.headers -is [Collections.IDictionary] -and
                (ConvertTo-VLiteS8Canonical $command.headers) -ceq '{"If-None-Match":"*"}') { continue }
            if ($url -is [string] -and $url.StartsWith("$script:VLiteS8LogHost/", [StringComparison]::Ordinal)) {
                throw "the command list queries beyond the run's Log Analytics workspace: $label"
            }
            throw "the command list reaches beyond the run's evidence container: $label"
        }
        switch -CaseSensitive ($command.method) {
            'GET' {
                if ($command.path -ceq "/subscriptions/$script:VLiteS8Subscription/<validated-operation-path-and-query>" -and
                    $command.purpose -ceq 'until-operation-terminal' -and $command.when -is [string] -and -not $command.Contains('body')) { continue }
                if ($command.path -ceq (Get-VLiteS8PrincipalCommandPath) -and $command.purpose -ceq 'principal-assignments' -and
                    $command.principalFrom -cin @($Plan.resources | Where-Object { $_.type -ceq 'Microsoft.ManagedIdentity/userAssignedIdentities' } | ForEach-Object { $_.id }) -and
                    -not $command.Contains('body')) { continue }
                if ($command.path -isnot [string] -or $command.Contains('body') -or
                    (-not $owned.ContainsKey($command.path) -and -not $reads.Contains($command.path))) {
                    throw "the command list reads beyond the S8 group and the run's resources: $label"
                }
            }
            'PUT' {
                if ([string]::Equals([string]$command.purpose, 'probe', [StringComparison]::Ordinal)) {
                    # Exactly the probe's: a planned target, one of the two headers, and that target's creation by description.
                    $headers = $null
                    if ($command.headers -is [Collections.IDictionary]) { $headers = ConvertTo-VLiteS8Canonical $command.headers }
                    if ($command.path -isnot [string] -or -not $probes.ContainsKey($command.path) -or
                        -not ([string]::Equals($headers, '{"If-None-Match":"*"}', [StringComparison]::Ordinal) -or
                            [string]::Equals($headers, '{"If-Match":"\"vlite-s8-probe-mismatch\""}', [StringComparison]::Ordinal)) -or
                        $command.body -isnot [Collections.IDictionary] -or
                        -not [string]::Equals((ConvertTo-VLiteS8Canonical $command.body), $probes[$command.path], [StringComparison]::Ordinal)) {
                        throw "the command list probes beyond the run's planned probe targets: $label"
                    }
                    continue
                }
                if ($command.path -isnot [string] -or -not $owned.ContainsKey($command.path) -or $command.path -cin $imported -or
                    $command.body -isnot [Collections.IDictionary]) {
                    throw "the command list writes beyond the run's own resources: $label"
                }
            }
            'DELETE' {
                if ($command.path -isnot [string] -or -not $owned.ContainsKey($command.path) -or $command.Contains('body')) {
                    throw "the command list deletes beyond the run's own resources: $label"
                }
            }
            'POST' {
                if ($Campaign -and $command.path -is [string] -and $revisionActions.Contains($command.path) -and -not $command.Contains('body')) { continue }
                if ($command.path -is [string] -and $command.path.IndexOf('/revisions/', [StringComparison]::OrdinalIgnoreCase) -ge 0) {
                    throw "the command list takes a revision action beyond the campaign's faults on w0: $label"
                }
                if ($command.path -isnot [string] -or -not $starts.Contains($command.path) -or $command.Contains('body')) {
                    throw "the command list starts beyond the run's driver step jobs: $label"
                }
            }
            'RUN' {
                $arguments = [string[]]@($command.arguments)
                if ($command.file -ceq 'az') {
                    $subscription = Get-VLiteS8ArgumentValue $arguments '--subscription'
                    $token = ($arguments -join "`n") -ceq ((Get-VLiteS8ArmTokenArguments) -join "`n") -or
                        (-not $imagePhase -and ($arguments -join "`n") -ceq ((Get-VLiteS8LogTokenArguments) -join "`n")) -or
                        (-not $imagePhase -and ($arguments -join "`n") -ceq ((Get-VLiteS8EvidenceTokenArguments) -join "`n"))
                    # Batch 72c: the image build is an az acr run of the BuildKit task, admitted with the binary-hash and help
                    # runs below; az acr build's classic quick build is no longer in scope.
                    $show = $imagePhase -and $arguments.Count -ge 3 -and ($arguments[0..2] -join ' ') -ceq 'acr repository show' -and
                        (Get-VLiteS8ArgumentValue $arguments '--name') -ceq $registryName
                    $hash = [string]::Equals($Plan.phase, 'image', [StringComparison]::Ordinal) -and (
                        ($arguments.Count -ge 2 -and [string]::Equals(($arguments[0..1] -join ' '), 'acr run', [StringComparison]::Ordinal)) -or
                        ($arguments.Count -ge 3 -and [string]::Equals(($arguments[0..2] -join ' '), 'acr task logs', [StringComparison]::Ordinal))) -and
                        [string]::Equals((Get-VLiteS8ArgumentValue $arguments '--registry'), $registryName, [StringComparison]::Ordinal)
                    if (-not [string]::Equals($subscription, $script:VLiteS8Subscription, [StringComparison]::Ordinal) -or -not ($token -or $show -or $hash)) {
                        throw "the command list runs az beyond the S8 subscription and the run ACR: $label"
                    }
                    # Batch 72c: a log read is listed as what it is, the bounded repeated read (Read-VLiteS8CompleteTaskLog).
                    if ($arguments.Count -ge 3 -and [string]::Equals(($arguments[0..2] -join ' '), 'acr task logs', [StringComparison]::Ordinal) -and
                        -not ($command.when -is [string] -and [string]::Equals($command.when, $script:VLiteS8TaskLogWhen, [StringComparison]::Ordinal))) {
                        throw "the command list reads a run's log other than until it is complete: $label"
                    }
                } elseif ($command.file -ceq 'git') {
                    if ($arguments.Count -lt 3 -or $arguments[0] -cne '-C') { throw "the command list runs git outside a checkout: $label" }
                    if (-not $imagePhase -or -not (Test-VLiteS8GitCommand $arguments)) { throw "the command list runs git beyond the image checkout: $label" }
                } elseif ($Plan.tools -is [Collections.IDictionary] -and $command.file -ceq $Plan.tools.vliteServer.path) {
                    if ($arguments.Count -lt 1 -or $arguments[0] -cne 'gateway-keygen') { throw "the command list runs the pinned tool for more than keygen: $label" }
                } else {
                    throw "the command list runs an unknown program: $label"
                }
            }
            default { throw "the command list uses an unknown method: $label" }
        }
    }
}
