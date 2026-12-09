param([switch]$Mutants, [switch]$ProbeOnly, [switch]$ShapeMutants, [switch]$ThrottleMutants, [switch]$ReuseMutants)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 's8-az-guard.test-helper.ps1')
$azGuard = Enter-VLiteS8AzGuard
. (Join-Path $PSScriptRoot 'qualify-disposable-writer.ps1')
. (Join-Path $PSScriptRoot 's8-arm-fake.test-helper.ps1')
. (Join-Path $PSScriptRoot 's8-body-fake.test-helper.ps1')
$script:Checks = 0
function Assert($Value, [string]$Message) {
    $script:Checks++
    if (-not $Value) { throw $Message }
}
function Refuses([scriptblock]$Action, [string]$Pattern) {
    $message = ''
    try { & $Action | Out-Null } catch { $message = $_.Exception.Message }
    Assert ($message -match $Pattern) "Expected $Pattern, got '$message'"
}
function ConvertTo-ErrorBody([string]$Code) { ConvertTo-Json -InputObject @{ error = @{ code = $Code; message = 'fixture' } } -Compress }
function Get-Writes($Arm) { @($Arm.Requests | Where-Object { $_.method -cne 'GET' }) }
# Pre-go lane 1, F1: a live sender built for a go mode checks the go itself before its first request
# (Assert-VLiteS8LiveGo, qualify-disposable-writer.ps1, whose own cases are in its suite). This suite's live senders run
# offline against fixture handlers and token runners. T2-2(c) (coordinator, batch 73): the go passes, each check counted,
# only inside the cases that send through a go-mode sender, each of which shadows the check in its own scope; everywhere
# else the real check stands.
$script:LiveGoChecks = [Collections.Generic.List[string]]::new()
$liveCandidate = 'c' * 40
$fixtureToken = { param([string[]]$Arguments) 'fixture-arm-token' }
$fixtureHandler = { [VLiteS8BodyFake.FixtureHandler]::new() }
function New-ProbeCreation([string]$Id, [string]$Operation, [string]$Secret = '') {
    # A create body as Invoke-VLiteS8Transport sends one: canonical JSON with the type's markers (a grant's description,
    # a container's metadata, or tags), and for an app or job a secret value that no readback returns.
    $type = Get-VLiteS8ArmType $Id
    $markers = @{ vliteMeasurementOperation = $Operation; vliteMeasurementPlan = ('b' * 64); vliteMeasurementBody = ('c' * 64) }
    if ($type -ceq 'Microsoft.Authorization/roleAssignments') {
        $body = @{ properties = @{ roleDefinitionId = "/subscriptions/$subscription/providers/Microsoft.Authorization/roleDefinitions/7f951dda-4ed3-4680-a7ca-43fe172d538d"
            principalId = (New-VLiteS8Guid 'fixture-probe-principal'); principalType = 'ServicePrincipal'
            description = "vlite-s8 operation=$Operation plan=$('b' * 64) body=$('c' * 64)" } }
    } elseif ($type -ceq 'Microsoft.Storage/storageAccounts/blobServices/containers') {
        $body = @{ properties = @{ publicAccess = 'None'; metadata = $markers } }
    } else {
        $markers.vliteMeasurement = $runId
        $body = @{ location = 'westus2'; tags = $markers; properties = @{} }
        if ($Secret) { $body.properties.configuration = @{ secrets = @(@{ name = 'archive-target-g1'; value = $Secret }) } }
    }
    return (ConvertTo-VLiteS8Canonical $body)
}
function New-ProbeSender($Arm) {
    # Every request in order; a queued answer goes first, then the fake ARM answers.
    $sender = @{ Sent = [Collections.Generic.List[object]]::new(); Queue = [Collections.Generic.Queue[object]]::new() }
    $sender.Send = {
        param($Method, $Path, $Body, $Headers)
        $sender.Sent.Add(@{ method = $Method; path = $Path; body = $Body; headers = $Headers })
        if ($sender.Queue.Count -gt 0) { return $sender.Queue.Dequeue() }
        return (& $Arm.Send $Method $Path $Body $Headers)
    }.GetNewClosure()
    return $sender
}
function New-ProbePut([string]$Id, $Operation, [string]$Name = 'If-None-Match', [string]$Value = '*') {
    @{ action = 'ProbePut'; method = 'PUT'; id = $Id; operationId = $Operation; headerName = $Name; headerValue = $Value
        subscriptionId = $subscription; resourceGroup = $script:VLiteS8Group }
}
function New-ProbeCreationRequest([string]$Id) {
    @{ action = 'ProbeCreation'; id = $Id; subscriptionId = $subscription; resourceGroup = $script:VLiteS8Group }
}
function Test-ProbeBinding {
    # The R2b live-safety review's findings 1 and 2 and its residual, each case run even after another fails, so a red
    # run names every failing one.
    $failures = [Collections.Generic.List[string]]::new()
    $cases = [ordered]@{}
    $cases['F1: a raw ProbePut to a planned ID this process never created reaches no sender, in either request shape'] = {
        $sender = New-ProbeSender (New-VLiteS8FakeArm)
        $t = New-VLiteS8ArmTransport -Send $sender.Send -OwnedIds $owned -Sleep $sleep -PollSeconds 1 -DeadlineSeconds 20
        foreach ($id in @($ids.apps.w0, @($grants)[0].id)) {
            foreach ($pair in @(@('If-None-Match', '*'), @('If-Match', '"vlite-s8-probe-mismatch"'))) {
                # The review's request: arbitrary bytes, as R2b admitted them.
                Refuses { & $t @{ action = 'ProbePut'; method = 'PUT'; id = $id; headerName = $pair[0]; headerValue = $pair[1]
                    bodyBytes = $utf8.GetBytes('{"tags":{"vliteMeasurementOwner":"changed"},"identity":{"type":"None"}}')
                    subscriptionId = $subscription; resourceGroup = $script:VLiteS8Group } } '\As8_probe_refused: request fields\z'
                Refuses { & $t (New-ProbePut $id 'create-app-w0' $pair[0] $pair[1]) } '\As8_probe_refused: no creation in this process\z'
            }
        }
        Assert ($sender.Sent.Count -eq 0) "a raw ProbePut reached the sender: $($sender.Sent.Count) requests"
    }
    $cases['F2: ProbePut sends the creation''s own bytes, its secret value included, and only those'] = {
        $sender = New-ProbeSender (New-VLiteS8FakeArm)
        $t = New-VLiteS8ArmTransport -Send $sender.Send -OwnedIds $owned -Sleep $sleep -PollSeconds 1 -DeadlineSeconds 20
        $body = New-ProbeCreation $ids.apps.w0 'create-app-w0' 'fixture-secret-value'
        $null = & $t @{ action = 'CreateExact'; id = $ids.apps.w0; body = $body }
        foreach ($pair in @(@('If-None-Match', '*'), @('If-Match', '"vlite-s8-probe-mismatch"'))) {
            $before = $sender.Sent.Count
            $reply = & $t (New-ProbePut $ids.apps.w0 'create-app-w0' $pair[0] $pair[1])
            Assert ($reply.status -eq 412 -and $null -eq $reply.operation) "the fake answered $($reply.status) to $($pair[0])"
            Assert ($sender.Sent.Count -eq $before + 1) "$($pair[0]): $($sender.Sent.Count - $before) exchanges, not one"
            $put = $sender.Sent[$before]
            Assert ($put.method -ceq 'PUT' -and $put.path -ceq (Get-VLiteS8ArmExactPath $ids.apps.w0) -and $put.headers.Count -eq 1 -and
                $put.headers[$pair[0]] -ceq $pair[1]) "$($pair[0]): the probe request changed"
            Assert ([string]::Equals($put.body, $body, [StringComparison]::Ordinal)) "$($pair[0]): the PUT did not carry the creation's bytes"
            Assert ($put.body.Contains('fixture-secret-value')) "$($pair[0]): the creation's secret value was not sent"
        }
        $raw = & $t @{ action = 'ReadRaw'; method = 'GET'; path = (Get-VLiteS8ArmExactPath $ids.apps.w0)
            subscriptionId = $subscription; resourceGroup = $script:VLiteS8Group }
        Assert ($raw.status -eq 200 -and -not $utf8.GetString($raw.bytes).Contains('fixture-secret-value')) 'a readback carried the secret value'
    }
    $cases['F1: only the creation''s own operation; another, none, a non-text one or caller bytes refuse, unsent'] = {
        $sender = New-ProbeSender (New-VLiteS8FakeArm)
        $t = New-VLiteS8ArmTransport -Send $sender.Send -OwnedIds $owned -Sleep $sleep -PollSeconds 1 -DeadlineSeconds 20
        $body = New-ProbeCreation $ids.apps.w0 'create-app-w0' 'fixture-secret-value'
        $null = & $t @{ action = 'CreateExact'; id = $ids.apps.w0; body = $body }
        # A create body with no markers names no operation: none can probe it.
        $null = & $t @{ action = 'CreateExact'; id = $ids.apps.gw; body = '{"location":"westus2","properties":{}}' }
        $before = $sender.Sent.Count
        foreach ($value in @('create-app-w0-retry1', 'CREATE-APP-W0', 'create-app-w0 ', '', $null, 5)) {
            Refuses { & $t (New-ProbePut $ids.apps.w0 $value) } '\As8_probe_refused: creation operation\z'
        }
        foreach ($value in @($null, '', 'create-app-gw')) { Refuses { & $t (New-ProbePut $ids.apps.gw $value) } '\As8_probe_refused: creation operation\z' }
        $request = New-ProbePut $ids.apps.w0 'create-app-w0'; $request.Remove('operationId')
        Refuses { & $t $request } '\As8_probe_refused: request fields\z'
        foreach ($extra in @(@('bodyBytes', $utf8.GetBytes($body)), @('body', $body))) {
            $request = New-ProbePut $ids.apps.w0 'create-app-w0'; $request[$extra[0]] = $extra[1]
            Refuses { & $t $request } '\As8_probe_refused: request fields\z'
        }
        Assert ($sender.Sent.Count -eq $before) "a refused probe reached the sender: $($sender.Sent.Count - $before) requests"
    }
    $cases['F1: a failed job create is no creation, a Succeeded retry is, and any delete attempt forgets one'] = {
        $arm = New-VLiteS8FakeArm
        $arm.JobCreateFailures = 1
        $sender = New-ProbeSender $arm
        $t = New-VLiteS8ArmTransport -Send $sender.Send -OwnedIds $owned -Sleep $sleep -PollSeconds 1 -DeadlineSeconds 20
        $job = & $t @{ action = 'CreateExact'; id = $ids.job; body = (New-ProbeCreation $ids.job 'create-job-drv') }
        Assert ($job.operationOutcome -ceq 'Failed') "the job create's outcome is $($job.operationOutcome)"
        Assert ($null -eq (& $t (New-ProbeCreationRequest $ids.job))) 'a failed job create is a creation'
        Refuses { & $t (New-ProbePut $ids.job 'create-job-drv') } '\As8_probe_refused: no creation in this process\z'
        $null = & $t @{ action = 'DeleteExact'; id = $ids.job }
        $null = & $t @{ action = 'CreateExact'; id = $ids.job; body = (New-ProbeCreation $ids.job 'create-job-drv-retry1') }
        $markers = & $t (New-ProbeCreationRequest $ids.job)
        Assert ($markers.operationId -ceq 'create-job-drv-retry1') "the retried job's creation names $($markers.operationId)"
        $null = & $t @{ action = 'CreateExact'; id = $ids.apps.w0; body = (New-ProbeCreation $ids.apps.w0 'create-app-w0') }
        $null = & $t @{ action = 'DeleteExact'; id = $ids.apps.w0 }
        Assert ($null -eq (& $t (New-ProbeCreationRequest $ids.apps.w0))) 'a deleted resource is still a creation'
        $null = & $t @{ action = 'CreateExact'; id = $ids.apps.gw; body = (New-ProbeCreation $ids.apps.gw 'create-app-gw') }
        $arm.Faults.Add(@{ method = 'DELETE'; path = "$($ids.apps.gw)*"; status = 409; body = (ConvertTo-ErrorBody 'Conflict'); times = 1 })
        Refuses { & $t @{ action = 'DeleteExact'; id = $ids.apps.gw } } 'DeleteExact failed: HTTP 409 Conflict'
        Assert ($null -eq (& $t (New-ProbeCreationRequest $ids.apps.gw))) 'a failed delete attempt left the creation'
        $before = $sender.Sent.Count
        foreach ($pair in @(@($ids.apps.w0, 'create-app-w0'), @($ids.apps.gw, 'create-app-gw'))) {
            Refuses { & $t (New-ProbePut $pair[0] $pair[1]) } '\As8_probe_refused: no creation in this process\z'
        }
        Assert ($sender.Sent.Count -eq $before) 'a probe of a forgotten creation reached the sender'
    }
    $cases['F1 note: a job create whose operation Succeeded but whose readback settled Absent holds no creation'] = {
        $arm = New-VLiteS8FakeArm
        $sender = New-ProbeSender $arm
        $t = New-VLiteS8ArmTransport -Send $sender.Send -OwnedIds $owned -Sleep $sleep -PollSeconds 1 -DeadlineSeconds 20
        # The create's PUT answers 202 with an operation that ends Succeeded, while the job itself reads absent.
        $operationPath = "/subscriptions/$script:VLiteS8Subscription/providers/Microsoft.Test/operations/f1-note?api-version=2024-01-01"
        $arm.Operations[$operationPath] = @{ id = $ids.job; remaining = 0; outcome = 'Succeeded'; kind = 'AzureAsyncOperation'; action = 'none' }
        $sender.Queue.Enqueue(@{ StatusCode = 202; Body = ''; Headers = @{ 'Azure-AsyncOperation' = "https://management.azure.com$operationPath" } })
        $job = & $t @{ action = 'CreateExact'; id = $ids.job; body = (New-ProbeCreation $ids.job 'create-job-drv') }
        Assert ($job.operationOutcome -ceq 'Succeeded' -and $job.status -ceq 'Absent') "the job create read $($job.status), its outcome $($job.operationOutcome)"
        Assert ($null -eq (& $t (New-ProbeCreationRequest $ids.job))) 'a job that reads absent is a creation'
        $before = $sender.Sent.Count
        Refuses { & $t (New-ProbePut $ids.job 'create-job-drv') } '\As8_probe_refused: no creation in this process\z'
        Assert ($sender.Sent.Count -eq $before) 'a probe of a job that reads absent reached the sender'
    }
    $cases['F2: ProbeCreation answers each creation''s markers, never its bytes, nothing for an ID never created, and sends nothing'] = {
        $sender = New-ProbeSender (New-VLiteS8FakeArm)
        $t = New-VLiteS8ArmTransport -Send $sender.Send -OwnedIds $owned -Sleep $sleep -PollSeconds 1 -DeadlineSeconds 20
        $created = [ordered]@{}
        foreach ($type in @('Microsoft.ContainerRegistry/registries', 'Microsoft.ManagedIdentity/userAssignedIdentities',
            'Microsoft.Storage/storageAccounts', 'Microsoft.Storage/storageAccounts/blobServices/containers',
            'Microsoft.Authorization/roleAssignments', 'Microsoft.App/containerApps', 'Microsoft.App/jobs')) {
            $id = @($resources + $grants | Where-Object { $_.type -ceq $type })[0].id
            $created[$id] = "create-$($created.Count)"
            $null = & $t @{ action = 'CreateExact'; id = $id; body = (New-ProbeCreation $id $created[$id] 'fixture-secret-value') }
        }
        $before = $sender.Sent.Count
        foreach ($id in @($created.Keys)) {
            $markers = & $t (New-ProbeCreationRequest $id)
            Assert ($markers -is [Collections.IDictionary] -and (Get-VLiteS8SortedKeys $markers) -ceq 'bodySha256,operationId,planSha256') "$id answered $(Get-VLiteS8SortedKeys $markers)"
            Assert ($markers.operationId -ceq $created[$id] -and $markers.planSha256 -ceq ('b' * 64) -and $markers.bodySha256 -ceq ('c' * 64)) "$id answered other markers"
        }
        Assert ($null -eq (& $t (New-ProbeCreationRequest $ids.apps.gw))) 'an ID never created answered a creation'
        $request = New-ProbeCreationRequest $ids.apps.w0; $request.method = 'GET'
        Refuses { & $t $request } '\As8_probe_refused: request fields\z'
        $request = New-ProbeCreationRequest $ids.apps.w0; $request.Remove('resourceGroup')
        Refuses { & $t $request } '\As8_probe_refused: request fields\z'
        $request = New-ProbeCreationRequest $ids.apps.w0; $request.subscriptionId = '00000000-0000-0000-0000-000000000000'
        Refuses { & $t $request } '\As8_probe_refused: pins\z'
        Refuses { & $t (New-ProbeCreationRequest $originalApp) } '\As8_probe_refused: original\z'
        Refuses { & $t (New-ProbeCreationRequest "$root/providers/Microsoft.App/containerApps/other") } '\As8_probe_refused: not exact owned\z'
        Assert ($sender.Sent.Count -eq $before) "ProbeCreation sent $($sender.Sent.Count - $before) requests"
    }
    $cases['F3 (the review of 429b05ff): an entry named Count or Keys never stands in for a probe request''s own fields'] = {
        $sender = New-ProbeSender (New-VLiteS8FakeArm)
        $t = New-VLiteS8ArmTransport -Send $sender.Send -OwnedIds $owned -Sleep $sleep -PollSeconds 1 -DeadlineSeconds 20
        $null = & $t @{ action = 'CreateExact'; id = $ids.apps.w0; body = (New-ProbeCreation $ids.apps.w0 'create-app-w0') }
        $before = $sender.Sent.Count
        # A dictionary's Count and Keys read its own entries of those names, so each request lists its real fields there
        # and carries one more.
        $put = New-ProbePut $ids.apps.w0 'create-app-w0'
        $fields = @($put.Keys)
        $put['bodyBytes'] = $utf8.GetBytes('{}'); $put['Count'] = $fields.Count; $put['Keys'] = $fields
        Refuses { & $t $put } '\As8_probe_refused: request fields\z'
        $creation = New-ProbeCreationRequest $ids.apps.w0
        $fields = @($creation.Keys)
        $creation['method'] = 'GET'; $creation['Count'] = $fields.Count; $creation['Keys'] = $fields
        Refuses { & $t $creation } '\As8_probe_refused: request fields\z'
        Assert ($sender.Sent.Count -eq $before) "a request with Count and Keys entries reached the sender: $($sender.Sent.Count - $before) requests"
    }
    $cases['Residual: a 2xx naming an operation is waited out with GETs only; one that can''t be, or a 202 naming none, is unknown'] = {
        $sender = New-ProbeSender (New-VLiteS8FakeArm)
        $t = New-VLiteS8ArmTransport -Send $sender.Send -OwnedIds $owned -Sleep $sleep -PollSeconds 1 -DeadlineSeconds 20
        $null = & $t @{ action = 'CreateExact'; id = $ids.apps.w0; body = (New-ProbeCreation $ids.apps.w0 'create-app-w0') }
        $operations = "https://management.azure.com/subscriptions/$subscription/providers/Microsoft.App/locations/westus2/containerappOperationStatuses"
        $async = @{ StatusCode = 202; Body = ''; Headers = @{ 'Azure-AsyncOperation' = "$operations/a1?api-version=2024-03-01"; 'Retry-After' = '1' } }
        $rows = @(
            @('Azure-AsyncOperation on a 202', $async, @(@{ StatusCode = 200; Body = '{"status":"InProgress"}'; Headers = @{} },
                @{ StatusCode = 200; Body = '{"status":"Succeeded"}'; Headers = @{} }), 'AzureAsyncOperation|Succeeded|'),
            @('Location on a 201', @{ StatusCode = 201; Body = '{}'; Headers = @{ Location = "$operations/l1?api-version=2024-03-01" } },
                @(@{ StatusCode = 202; Body = ''; Headers = @{} }, @{ StatusCode = 204; Body = ''; Headers = @{} }), 'Location|Succeeded|'),
            @('a 202 naming no operation', @{ StatusCode = 202; Body = ''; Headers = @{} }, @(), '|unknown|accepted with no operation header'),
            @('a foreign operation URL', @{ StatusCode = 202; Body = ''; Headers = @{ 'Azure-AsyncOperation' = 'https://evil.example/subscriptions/x/op?api-version=1' } },
                @(), 'AzureAsyncOperation|unknown|invalid ARM operation URL'),
            @('an operation that failed', @{ StatusCode = 202; Body = ''; Headers = @{ 'Azure-AsyncOperation' = "$operations/a2?api-version=2024-03-01" } },
                @(@{ StatusCode = 200; Body = '{"status":"Failed"}'; Headers = @{} }), 'AzureAsyncOperation|unknown|ARM operation Failed; refusing'),
            @('an operation the provider no longer knows', @{ StatusCode = 202; Body = ''; Headers = @{ 'Azure-AsyncOperation' = "$operations/a3?api-version=2024-03-01" } },
                @(@{ StatusCode = 404; Body = (ConvertTo-ErrorBody 'OperationNotFound'); Headers = @{} }), 'AzureAsyncOperation|unknown|ARM operation poll failed: HTTP 404 OperationNotFound'),
            @('a 200 naming no operation', @{ StatusCode = 200; Body = '{}'; Headers = @{} }, @(), $null),
            @('a 412 naming an operation', @{ StatusCode = 412; Body = (ConvertTo-ErrorBody 'PreconditionFailed')
                Headers = @{ 'Azure-AsyncOperation' = "$operations/a4?api-version=2024-03-01" } }, @(), $null))
        foreach ($row in $rows) {
            $sender.Queue.Clear()
            $sender.Queue.Enqueue($row[1])
            foreach ($poll in $row[2]) { $sender.Queue.Enqueue($poll) }
            $before = $sender.Sent.Count
            $reply = & $t (New-ProbePut $ids.apps.w0 'create-app-w0')
            $seen = $null
            if ($null -ne $reply.operation) { $seen = "$($reply.operation.kind)|$($reply.operation.outcome)|$($reply.operation.error)" }
            Assert ($reply.status -eq $row[1].StatusCode -and $seen -ceq $row[3]) "$($row[0]): the operation reads '$seen'"
            $after = @(for ($i = $before + 1; $i -lt $sender.Sent.Count; $i++) { $sender.Sent[$i] })
            Assert ($sender.Sent[$before].method -ceq 'PUT' -and $after.Count -eq @($row[2]).Count -and
                @($after | Where-Object { $_.method -cne 'GET' -or -not $_.path.StartsWith("/subscriptions/$subscription/providers/Microsoft.App/locations/", [StringComparison]::Ordinal) }).Count -eq 0) "$($row[0]): the wait sent $($after.Count) requests, not only its GETs"
            Assert ($sender.Queue.Count -eq 0) "$($row[0]): a scripted answer was left"
        }
    }
    foreach ($name in @($cases.Keys)) {
        try { $null = & $cases[$name] } catch { $failures.Add("$name : $($_.Exception.Message)") }
    }
    if ($failures.Count -gt 0) { throw "probe binding: $($failures.Count) of $($cases.Count) failed: $($failures -join ' || ')" }
}
function Test-ProbeTransport {
    Test-ProbeBinding
    $arm = New-VLiteS8FakeArm
    $requests = [Collections.Generic.List[object]]::new()
    $answer = @{ StatusCode = 412; Body = " {`"error`":{`"code`":`"ConditionNotMet`"}} `n"
        Headers = @{ Location = 'https://management.azure.com/never-follow'; 'Azure-AsyncOperation' = 'https://management.azure.com/never-poll' } }
    # Each target is created through the transport first, over the fake ARM; then every answer is the scripted one.
    $mode = @{ create = $true }
    $send = {
        param($Method, $Path, $Body, $Headers)
        if ($mode.create) { return (& $arm.Send $Method $Path $Body $Headers) }
        $requests.Add(@{ method = $Method; path = $Path; body = $Body; headers = $Headers })
        return $answer
    }.GetNewClosure()
    $driver = "$root/providers/Microsoft.App/jobs/vha-s8-$runId-drv-create-1"
    $unprobedEnvironment = "$root/providers/Microsoft.App/managedEnvironments/owned-but-not-probe"
    $transport = New-VLiteS8ArmTransport -Send $send -OwnedIds @($owned + $driver + $unprobedEnvironment) -Sleep $sleep
    $types = @('Microsoft.ContainerRegistry/registries', 'Microsoft.ManagedIdentity/userAssignedIdentities',
        'Microsoft.Storage/storageAccounts', 'Microsoft.Storage/storageAccounts/blobServices/containers',
        'Microsoft.Authorization/roleAssignments', 'Microsoft.App/containerApps', 'Microsoft.App/jobs')
    $creations = [Collections.Generic.Dictionary[string, string]]::new([StringComparer]::Ordinal)
    $operationOf = [Collections.Generic.Dictionary[string, string]]::new([StringComparer]::Ordinal)
    foreach ($id in @(@(foreach ($type in $types) { @($resources + $grants | Where-Object { $_.type -ceq $type })[0].id }) + $ids.apps.w0)) {
        if ($creations.ContainsKey($id)) { continue }
        $operationOf[$id] = 'create-' + $id.Substring($id.LastIndexOf('/') + 1)
        $creations[$id] = New-ProbeCreation $id $operationOf[$id] 'fixture-secret-value'
        $null = & $transport @{ action = 'CreateExact'; id = $id; body = $creations[$id] }
    }
    $mode.create = $false
    function Probe-Request([string]$Id) {
        $operation = 'create-never'
        if ($operationOf.ContainsKey($Id)) { $operation = $operationOf[$Id] }
        New-ProbePut $Id $operation
    }
    foreach ($type in $types) {
        $target = @($resources + $grants | Where-Object { $_.type -ceq $type })[0].id
        foreach ($pair in @(@('If-None-Match', '*'), @('If-Match', '"vlite-s8-probe-mismatch"'))) {
            $request = Probe-Request $target
            $request.headerName = $pair[0]; $request.headerValue = $pair[1]
            $before = $requests.Count
            $reply = & $transport $request
            Assert ($reply.status -eq 412 -and $reply.errorCode -ceq 'ConditionNotMet' -and $null -eq $reply.operation -and
                [Linq.Enumerable]::SequenceEqual([byte[]]$reply.bytes, $utf8.GetBytes($answer.Body))) 'probe reply is not exact'
            Assert ($requests.Count -eq $before + 1 -and $requests[$before].method -ceq 'PUT' -and
                $requests[$before].path -ceq (Get-VLiteS8ArmExactPath $target) -and
                [string]::Equals($requests[$before].body, $creations[$target], [StringComparison]::Ordinal) -and
                $requests[$before].headers.Count -eq 1 -and $requests[$before].headers[$pair[0]] -ceq $pair[1]) 'probe wire request changed'
        }
        $before = $requests.Count
        $raw = & $transport @{ action = 'ReadRaw'; method = 'GET'; path = (Get-VLiteS8ArmExactPath $target)
            subscriptionId = $subscription; resourceGroup = $script:VLiteS8Group }
        Assert ($raw.status -eq 412 -and [Linq.Enumerable]::SequenceEqual([byte[]]$raw.bytes, $utf8.GetBytes($answer.Body)) -and
            $requests.Count -eq $before + 1 -and $requests[$before].method -ceq 'GET') 'probe exact GET changed'
    }
    $hostileOwned = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    $null = $hostileOwned.Add($originalApp)
    Refuses { Assert-VLiteS8ArmProbeTarget @{ Owned = $hostileOwned } $originalApp } 's8_probe_refused: original'
    $missingAction = Probe-Request $ids.apps.w0; $missingAction.Remove('action')
    Refuses { Assert-VLiteS8ArmProbeRequest $missingAction 'PUT' @('action', 'method', 'id', 'operationId', 'headerName', 'headerValue', 'subscriptionId', 'resourceGroup') } 's8_probe_refused'
    $refused = $requests.Count
    foreach ($field in 'method', 'subscriptionId', 'resourceGroup', 'headerName', 'headerValue', 'operationId') {
        foreach ($value in @($null, 'wrong', '')) {
            $request = Probe-Request $ids.apps.w0
            $request[$field] = $value
            Refuses { & $transport $request } 's8_probe_refused'
        }
        $request = Probe-Request $ids.apps.w0; $request.Remove($field)
        Refuses { & $transport $request } 's8_probe_refused'
    }
    foreach ($extra in 'headers', 'body', 'bodyBytes', 'apiVersion', 'onAccepted', 'unexpected') {
        $request = Probe-Request $ids.apps.w0; $request[$extra] = @{'If-Match' = '*'}
        Refuses { & $transport $request } 's8_probe_refused'
    }
    $request = Probe-Request $ids.apps.w0; $request.Remove('headerName'); $request['HeaderName'] = 'If-None-Match'
    Refuses { & $transport $request } 's8_probe_refused'
    foreach ($bad in @($driver, $unprobedEnvironment, $originalApp, "$root/providers/Microsoft.App/containerApps/other",
        $ids.apps.w0.ToUpperInvariant(), "$($ids.apps.w0)/revisions/r1",
        $ids.apps.w0.Replace($subscription, '00000000-0000-0000-0000-000000000000'),
        $ids.apps.w0.Replace($script:VLiteS8Group, 'foreign'))) {
        $request = Probe-Request $bad
        Refuses { & $transport $request } 's8_probe_refused'
        Refuses { & $transport @{ action = 'ReadRaw'; method = 'GET'; path = (Get-VLiteS8ArmExactPath $bad)
            subscriptionId = $subscription; resourceGroup = $script:VLiteS8Group } } 's8_probe_refused|not an exact'
    }
    $request = Probe-Request $ids.apps.w0; $request.headerName = 'if-none-match'
    Refuses { & $transport $request } 's8_probe_refused'
    $request = Probe-Request $ids.apps.w0; $request.headerName = 'If-Match'
    Refuses { & $transport $request } 's8_probe_refused'
    Assert ($requests.Count -eq $refused) 'refused probe reached sender'
    foreach ($status in 200, 202, 400, 404, 429, 500) {
        $answer.StatusCode = $status; $answer.Body = ''
        $before = $requests.Count
        $reply = & $transport (Probe-Request $ids.apps.w0)
        # A 2xx is waited out only on a valid ARM operation URL: this one is refused before any GET. R-429 (batch 74): a 429,
        # which ARM did not apply, is sent again identically, 7 sends in all, and the reply is the last one.
        $expected = $null
        if ($status -lt 300) { $expected = 'unknown|invalid ARM operation URL' }
        $sends = 1
        if ($status -eq 429) { $sends = 7 }
        $seen = $null
        if ($null -ne $reply.operation) { $seen = "$($reply.operation.outcome)|$($reply.operation.error)" }
        $sent = @($requests | Select-Object -Skip $before | ForEach-Object { "$($_.method) $($_.path) $($_.headers['If-None-Match']) $($_.body)" } | Select-Object -Unique)
        Assert ($reply.status -eq $status -and $reply.bytes.Length -eq 0 -and $reply.errorCode -ceq '' -and $seen -ceq $expected -and
            $requests.Count -eq $before + $sends -and $sent.Count -eq 1) 'probe retried, or followed an operation header it may not'
    }
    $answer.Body = '{"error":{"code":"Provider_Code/Child"}}'
    $reply = & $transport (Probe-Request $ids.apps.w0)
    Assert ($reply.errorCode -ceq 'Provider_Code/Child') 'probe changed the provider error.code'
    $failCalls = @{ count = 0 }
    $deadlineMessage = $script:VLiteS8BodyDeadlineError
    $failArm = New-VLiteS8FakeArm
    $failMode = @{ create = $true }
    $fail = {
        param($m, $p, $b, $h)
        if ($failMode.create) { return (& $failArm.Send $m $p $b $h) }
        $failCalls.count++; throw $deadlineMessage
    }.GetNewClosure()
    $failed = New-VLiteS8ArmTransport -Send $fail -OwnedIds $owned -Sleep $sleep
    $null = & $failed @{ action = 'CreateExact'; id = $ids.apps.w0; body = $creations[$ids.apps.w0] }
    $failMode.create = $false
    Refuses { & $failed (Probe-Request $ids.apps.w0) } 'response body not read before its deadline'
    Assert ($failCalls.count -eq 1) 'probe repeated a failed body read'
    $answer.StatusCode = 200
    foreach ($path in @("$($ids.apps.w0)/revisions?api-version=2024-03-01", "$($ids.job)/executions?api-version=2024-03-01")) {
        $answer.Body = ConvertTo-Json -Compress -Depth 10 @{ value = @(@{ name = 'one' }); nextLink = "https://management.azure.com$path&%24skiptoken=p%2B2" }
        $pages = @{ count = 0 }
        $listSend = {
            param($m, $p, $b, $h)
            $requests.Add(@{ method = $m; path = $p; body = $b; headers = $h })
            $pages.count++
            if ($pages.count -eq 1) { return $answer }
            return @{ StatusCode = 200; Body = '{"value":[{"name":"two"}]}' }
        }.GetNewClosure()
        $listedTransport = New-VLiteS8ArmTransport -Send $listSend -OwnedIds @($owned + $driver) -Sleep $sleep
        $listRequest = @{ action = 'ProbeList'; method = 'GET'; path = $path
            subscriptionId = $subscription; resourceGroup = $script:VLiteS8Group }
        $before = $requests.Count
        $items = @(& $listedTransport $listRequest)
        Assert ($items.Count -eq 2 -and $items[0].name -ceq 'one' -and $items[1].name -ceq 'two' -and
            $requests.Count -eq $before + 2 -and $requests[$before + 1].path -ceq "$path&%24skiptoken=p%2B2") 'probe list pages changed'
        foreach ($field in 'method', 'subscriptionId', 'resourceGroup') {
            foreach ($bad in @($null, 'wrong', '')) {
                $r = $listRequest.Clone(); $r[$field] = $bad
                Refuses { & $listedTransport $r } 's8_probe_refused'
            }
            $r = $listRequest.Clone(); $r.headers = @{'If-Match' = '*'}
            Refuses { & $listedTransport $r } 's8_probe_refused'
            $r = $listRequest.Clone(); $r.Remove($field)
            Refuses { & $listedTransport $r } 's8_probe_refused'
        }
        foreach ($badPath in @("$path&extra=x", "$path&api-version=2024-03-01", "$path&%24filter=x",
            "$path&%24skiptoken=", "$path&%24skiptoken=a&`$skiptoken=b", "$path&%24skiptoken=%zz", "$path&%24skiptoken=$('a' * 4096)",
            $path.Replace('2024-03-01', '2025-01-01'), $path.Replace('/revisions', '/executions').Replace('/jobs/', '/containerApps/'),
            "$($driver)/executions?api-version=2024-03-01", "$originalApp/revisions?api-version=2024-03-01",
            "$root/providers/Microsoft.App/jobs/other/executions?api-version=2024-03-01")) {
            $r = $listRequest.Clone(); $r.path = $badPath
            Refuses { & $listedTransport $r } 's8_probe_refused'
        }
        $otherApp = @($resources | Where-Object { $_.type -ceq 'Microsoft.App/containerApps' -and $_.id -cne $ids.apps.w0 })[0].id
        foreach ($link in @("https://evil.example$path", "https://managemenx.azure.com$path", "https://management.azure.com$path&extra=x",
            "https://management.azure.com$path&api-version=2024-03-01", "https://management.azure.com$path&%24filter=x",
            "https://management.azure.com$path&%24skiptoken=", "https://management.azure.com$path#fragment",
            "https://management.azure.com$($path.Replace('2024-03-01','2025-01-01'))",
            "https://management.azure.com$otherApp/revisions?api-version=2024-03-01",
            "https://management.azure.com$($path.Replace($subscription, '00000000-0000-0000-0000-000000000000'))")) {
            $pages.count = 0; $answer.Body = ConvertTo-Json -Compress @{ value = @(); nextLink = $link }
            $before = $requests.Count
            Refuses { & $listedTransport $listRequest } 's8_probe_refused'
            Assert ($requests.Count -eq $before + 1) 'bad continuation reached sender'
        }
        $pages.count = 0; $answer.Body = '{"value":[],"nextLink":null}'; $answer.StatusCode = 409
        $before = $requests.Count
        Refuses { & $listedTransport $listRequest } 's8_probe_refused: list HTTP 409'
        Assert ($requests.Count -eq $before + 1) 'probe list retried a non-200 that is not transient'
        # R-429 and M9 (batch 74): a page answered 429, or a GET's transient 503, is sent again, identically, and the answer to
        # that is the page.
        foreach ($transient in 429, 503) {
            $pages.count = 0; $answer.StatusCode = $transient
            $before = $requests.Count
            $items = @(& $listedTransport $listRequest)
            Assert ($items.Count -eq 1 -and $items[0].name -ceq 'two' -and $requests.Count -eq $before + 2 -and $requests[$before].path -ceq $path -and
                $requests[$before + 1].path -ceq $path) "probe list did not send a $transient page again, identically"
        }
        $answer.StatusCode = 200
        foreach ($badBody in @('{"value":{}}', '{"value":[3]}', '[]')) {
            $pages.count = 0; $answer.Body = $badBody
            Refuses { & $listedTransport $listRequest } 's8_probe_refused|malformed ARM'
        }
        $savedPages = $script:VLiteS8ArmMaxPages
        try {
            $script:VLiteS8ArmMaxPages = 1
            $pages.count = 0; $answer.Body = ConvertTo-Json -Compress @{ value = @(); nextLink = "https://management.azure.com$path&%24skiptoken=loop" }
            Refuses { & $listedTransport $listRequest } 's8_probe_refused: page limit'
        } finally { $script:VLiteS8ArmMaxPages = $savedPages }
    }
    foreach ($field in 'method', 'subscriptionId', 'resourceGroup') {
        $r = @{ action = 'ReadRaw'; method = 'GET'; path = (Get-VLiteS8ArmExactPath $ids.apps.w0)
            subscriptionId = $subscription; resourceGroup = $script:VLiteS8Group }
        $r.Remove($field)
        Refuses { & $transport $r } 's8_probe_refused'
        $r[$field] = 'wrong'
        Refuses { & $transport $r } 's8_probe_refused'
    }
    foreach ($suffix in '&%24skiptoken=a', '&extra=x', '&api-version=2024-03-01') {
        Refuses { & $transport @{ action = 'ReadRaw'; method = 'GET'; path = ((Get-VLiteS8ArmExactPath $ids.apps.w0) + $suffix)
            subscriptionId = $subscription; resourceGroup = $script:VLiteS8Group } } 's8_probe_refused'
    }
    # The fake ARM's own conditionals: each probe target created through the transport, then probed, and nothing changes.
    $fakeArm = New-VLiteS8FakeArm
    $fakeTransport = New-VLiteS8ArmTransport -Send $fakeArm.Send -OwnedIds $owned -Sleep $sleep
    foreach ($type in $types) {
        $target = @($resources + $grants | Where-Object { $_.type -ceq $type })[0].id
        $null = & $fakeTransport @{ action = 'CreateExact'; id = $target; body = $creations[$target] }
        $before = $fakeArm.Serial
        foreach ($pair in @(@('If-None-Match', '*'), @('If-Match', '"vlite-s8-probe-mismatch"'))) {
            $r = Probe-Request $target; $r.headerName = $pair[0]; $r.headerValue = $pair[1]
            $reply = & $fakeTransport $r
            Assert ($reply.status -eq 412 -and $reply.errorCode -ceq 'PreconditionFailed' -and $fakeArm.Serial -eq $before) 'fake conditional probe changed resource'
        }
    }
    Assert (@(& $fakeTransport @{ action = 'ProbeList'; method = 'GET'; path = "$($ids.apps.w0)/revisions?api-version=2024-03-01"
        subscriptionId = $subscription; resourceGroup = $script:VLiteS8Group }).Count -eq 1) 'fake app revisions unavailable'
    Assert (@(& $fakeTransport @{ action = 'ProbeList'; method = 'GET'; path = "$($ids.job)/executions?api-version=2024-03-01"
        subscriptionId = $subscription; resourceGroup = $script:VLiteS8Group }).Count -eq 0) 'fake empty executions unavailable'
    # T2-2(c): the live probes send through a Rehearsal sender, so its go passes here, and only here in this function.
    function Assert-VLiteS8LiveGo([string]$Mode, [string]$CandidateSha) { $script:LiveGoChecks.Add("$Mode $CandidateSha") }
    $handler = [VLiteS8BodyFake.FixtureHandler]::new()
    $sender = New-VLiteS8ArmSender -Handler ({ $handler }.GetNewClosure()) -TokenRunner $fixtureToken -BodyDeadlineMilliseconds 75 -GoMode Rehearsal -CandidateSha $liveCandidate
    $limits = $sender.Module.SessionState.PSVariable.GetValue('limits')
    $live = New-VLiteS8ArmTransport -Send $sender -OwnedIds $owned -Sleep $sleep
    # The live transport's own creation first: the create's 201, then the exact GET that confirms it.
    $present = $utf8.GetBytes((ConvertTo-Json -Compress -Depth 10 @{ id = $ids.apps.w0; properties = @{ provisioningState = 'Succeeded' } }))
    $handler.Enqueue((New-VLiteS8FakeResponse 201 @{} (New-VLiteS8FakeBody $present)))
    $handler.Enqueue((New-VLiteS8FakeResponse 200 @{} (New-VLiteS8FakeBody $present)))
    $null = & $live @{ action = 'CreateExact'; id = $ids.apps.w0; body = $creations[$ids.apps.w0] }
    $octets = [byte[]](@(0xef, 0xbb, 0xbf) + $utf8.GetBytes('{"error":{"code":"ProbeCode"}}'))
    $handler.Enqueue((New-VLiteS8FakeResponse 400 @{} (New-VLiteS8FakeBody $octets)))
    $reply = & $live (Probe-Request $ids.apps.w0)
    Assert ($reply.status -eq 400 -and $reply.errorCode -ceq 'ProbeCode' -and
        [Linq.Enumerable]::SequenceEqual([byte[]]$reply.bytes, $octets)) 'live probe lost exact response octets or error.code'
    $stalled = New-VLiteS8FakeBody ($utf8.GetBytes('{')) -Stall
    $response = New-VLiteS8FakeResponse 200 @{} $stalled
    $handler.Enqueue($response)
    $before = $handler.Requests.Count
    $outcome = Measure-VLiteS8Read { & $live (Probe-Request $ids.apps.w0) }
    Assert ($outcome.Message -ceq $deadlineMessage -and $response.Content.Disposed -and
        $handler.Requests.Count -eq $before + 1 -and -not $stalled.OuterBoundReached) 'live probe body deadline did not bound one exchange'
    $limits.MaxBytes = 4
    $handler.Enqueue((New-VLiteS8FakeResponse 200 @{} (New-VLiteS8FakeBody ($utf8.GetBytes('12345')))))
    Refuses { & $live (Probe-Request $ids.apps.w0) } 'oversized ARM response'
    $limits.MaxBytes = 16MB
    $handler.Enqueue((New-VLiteS8FakeResponse 200 @{} (New-VLiteS8FakeBody ([byte[]]@(0xc3, 0x28)))))
    Refuses { & $live (Probe-Request $ids.apps.w0) } 'ARM response is not valid UTF-8'
    Assert ($handler.Requests.Count -eq 6) 'live probes replayed an exchange'
}
$utf8 = [Text.UTF8Encoding]::new($false)
$scratch = Join-Path ([IO.Path]::GetTempPath()) ('vlite-s8-arm-' + [guid]::NewGuid().ToString('N'))
$null = New-Item -ItemType Directory $scratch
try {
    $runId = '0123456789ab'
    $root = $script:VLiteS8Root
    $subscription = $script:VLiteS8Subscription
    $environment = $script:VLiteS8EnvironmentId
    $resources = Get-VLiteS8PlanResources $runId
    # Decision 36 item 6: the run actor's grant is named from the plan's runActor (a generated GUID).
    $runActor = @{ objectId = (New-VLiteS8Guid 'fixture-run-actor'); principalType = 'User' }
    $grants = Get-VLiteS8PlanGrants $runId $runActor
    $owned = @(foreach ($entry in @($resources) + @($grants)) { $entry.id })
    $ids = Get-VLiteS8RunIds $runId
    $originalIds = @($script:VLiteS8Originals | ForEach-Object { $_.id })
    $originalApp = @($script:VLiteS8Originals | Where-Object { $_.type -ceq 'Microsoft.App/containerApps' })[0].id
    $plan = @{ runId = $runId; planSha256 = ('a' * 64); originals = @($script:VLiteS8Originals)
        managedGroupId = $script:VLiteS8ManagedGroupId; environmentId = $environment
        resources = $resources; grants = $grants; runActor = $runActor; expires = '2026-12-03T09:00:00Z' }
    $script:Sleeps = [Collections.Generic.List[int]]::new()
    $sleep = { param($Seconds) $script:Sleeps.Add($Seconds) }
    function New-TestTransport($Arm, [int]$Deadline = 20) {
        New-VLiteS8ArmTransport -Send $Arm.Send -OwnedIds $owned -RunTokens @($runId) -Sleep $sleep -PollSeconds 1 -DeadlineSeconds $Deadline
    }
    function Add-Fault($Arm, [string]$Method, [string]$Path, [int]$Status, [string]$Body, [int]$Times = 1) {
        $Arm.Faults.Add(@{ method = $Method; path = $Path; status = $Status; body = $Body; times = $Times })
    }
    Test-ProbeTransport
    if ($Mutants) {
        # In-memory source copies: no mutant touches the checkout or needs a second process.
        $transportPath = Join-Path $PSScriptRoot 's8-arm-transport.ps1'
        $fakePath = Join-Path $PSScriptRoot 's8-arm-fake.test-helper.ps1'
        $source = [IO.File]::ReadAllText($transportPath)
        $fakeSource = [IO.File]::ReadAllText($fakePath)
        $hashes = @{}
        foreach ($file in @($transportPath, $fakePath, $PSCommandPath)) { $hashes[$file] = (Get-FileHash $file).Hash }
        $table = @'
P00 @@ transport @@ #Requires -Version 5.1 @@ #Requires -Version 5.1<n># comment-only probe control
P01 @@ transport @@ $keys.Count -ne $allowed.Count @@ $false
P02 @@ transport @@ -not $allowed.Contains($key) @@ $false
P03 @@ transport @@ -not [string]::Equals($Request.method, $Method, [StringComparison]::Ordinal) @@ $false
P04 @@ transport @@ [string]::Equals($Request.subscriptionId, $script:VLiteS8Subscription, [StringComparison]::Ordinal) @@ $true
P05 @@ transport @@ [string]::Equals($Request.resourceGroup, $script:VLiteS8Group, [StringComparison]::Ordinal) @@ $true
P06 @@ transport @@ [string]::Equals($Id, $original.id, [StringComparison]::OrdinalIgnoreCase) @@ $false
P07 @@ transport @@ if (-not $State.Owned.Contains($Id)) { throw 's8_probe_refused: not exact owned' } @@ <nothing>
P08 @@ transport @@ [Array]::IndexOf($types, $type) -lt 0 @@ $false
P09 @@ transport @@ $Id -cmatch '/vha-s8-[0-9a-f]{12}-drv-[a-z0-9-]+-[0-9]+\z' @@ $false
P10 @@ transport @@ if (-not ($none -or $match)) @@ if ($false)
P11 @@ transport @@ [string]::Equals($Request.headerName, 'If-None-Match', [StringComparison]::Ordinal) @@ [string]::Equals($Request.headerName, 'If-None-Match', [StringComparison]::OrdinalIgnoreCase)
P12 @@ transport @@ [string]::Equals($Request.headerValue, '"vlite-s8-probe-mismatch"', [StringComparison]::Ordinal) @@ [string]::Equals($Request.headerValue, '*', [StringComparison]::Ordinal)
P17 @@ transport @@ $headers = @{}; $headers[$Request.headerName] = $Request.headerValue @@ $headers = @{'If-Unmodified-Since' = 'now'}; $headers[$Request.headerName] = $Request.headerValue
P18 @@ transport @@ 'PUT' (Get-VLiteS8ArmExactPath $Request.id) $creation.body $headers @@ 'PUT' "$($Request.id)?api-version=2025-01-01" $creation.body $headers
P19 @@ transport @@ 'PUT' (Get-VLiteS8ArmExactPath $Request.id) $creation.body $headers @@ 'PUT' (Get-VLiteS8ArmExactPath $Request.id) $creation.body.Replace('fixture-secret-value', '') $headers
P20 @@ transport @@ status = $Response.StatusCode; bytes = $bytes; headers = $headers; errorCode @@ status = 200; bytes = $bytes; headers = $headers; errorCode
P21 @@ transport @@ bytes = $bytes; headers = $headers; errorCode @@ bytes = [Text.Encoding]::UTF8.GetBytes($body.Trim()); headers = $headers; errorCode
P22 @@ transport @@ $errorCode = $document[0].error.code @@ $errorCode = ''
P23 @@ transport @@ $reply = ConvertTo-VLiteS8ArmRawReply $response @@ $null = Invoke-VLiteS8Arm $State 'PUT' (Get-VLiteS8ArmExactPath $Request.id) $creation.body $headers; $reply = ConvertTo-VLiteS8ArmRawReply $response
P24 @@ transport @@ $reply = ConvertTo-VLiteS8ArmRawReply $response @@ $null = Complete-VLiteS8ArmResponse $State $response $Request; $reply = ConvertTo-VLiteS8ArmRawReply $response
P25 @@ transport @@ $keys = @($Request.PSBase.Keys) @@ $keys = @($Request.Keys)
B01 @@ transport @@ $readback = Wait-VLiteS8ArmState $State $Id 'Present' @@ $readback = Wait-VLiteS8ArmState $State $Id 'Present'; return $readback
B02 @@ transport @@ if ([string]::Equals($outcome, 'Succeeded', [StringComparison]::Ordinal) -and @@ if ($true -and
B03 @@ transport @@ $null = $State.Created.Remove($Id) @@ $null = $Id
B04 @@ transport @@ $markers = Get-VLiteS8ArmMarkers $Type $document[0] (ConvertTo-VLiteS8ArmTags $document[0].tags) @@ $null = $document
B05 @@ transport @@ if ($null -eq $creation) { throw 's8_probe_refused: no creation in this process' } @@ if ($null -eq $creation) { $creation = @{ body = '{}'; operationId = $Request.operationId } }
B06 @@ transport @@ -not [string]::Equals($creation.operationId, $Request.operationId, [StringComparison]::Ordinal) @@ $false
B07 @@ transport @@ if ($Request.operationId -isnot [string] -or $creation.operationId -isnot [string] -or @@ if (
B08 @@ transport @@ 'PUT' @('action', 'method', 'id', 'operationId', 'headerName' @@ 'PUT' @('action', 'method', 'id', 'bodyBytes', 'headerName'
B09 @@ transport @@ if ($State.Created -isnot [Collections.Generic.Dictionary[string, object]] -or -not $State.Created.TryGetValue($Id, [ref]$creation)) { return $null } @@ if (-not $State.Created.TryGetValue($Id, [ref]$creation)) { $creation = @($State.Created.Values)[0] }
B10 @@ transport @@ -and [string]::Equals([string]$readback.status, 'Present', [StringComparison]::Ordinal)) { Register-VLiteS8ArmCreation @@ ) { Register-VLiteS8ArmCreation
C01 @@ transport @@ return @{ operationId = $creation.operationId; planSha256 = $creation.planSha256; bodySha256 = $creation.bodySha256 } @@ return $creation
C02 @@ transport @@ Assert-VLiteS8ArmProbeRequest $Request '' @('action', 'id', 'subscriptionId', 'resourceGroup') @@ $null = $Request
C03 @@ transport @@ $null = Assert-VLiteS8ArmProbeTarget $State ([string]$Request.id) @@ $null = $Request
C04 @@ transport @@ $Method.Length -gt 0 -and -not @@ $Method.Length -eq 0 -or -not
W01 @@ transport @@ if ($response.StatusCode -ge 200 -and $response.StatusCode -le 299) { $reply.operation = Wait-VLiteS8ArmProbeOperation $State $response } @@ <nothing>
W02 @@ transport @@ $response.StatusCode -le 299) { $reply.operation @@ $response.StatusCode -le 201) { $reply.operation
W03 @@ transport @@ if ($Response.StatusCode -eq 202) { return @{ kind = $null; outcome = 'unknown'; error = 'accepted with no operation header' } } @@ <nothing>
W04 @@ transport @@ try { $outcome = Wait-VLiteS8ArmOperation $State $url $kind $Response.Headers } @@ try { $outcome = Wait-VLiteS8ArmOperation $State $url $kind $Response.Headers -AllowFailure }
W05 @@ transport @@ catch { return @{ kind = $kind; outcome = 'unknown'; error = $_.Exception.Message } } @@ catch { throw }
W06 @@ transport @@ elseif ($Response.Headers['Location']) { $url = [string]$Response.Headers['Location']; $kind = 'Location' } @@ <nothing>
L01 @@ transport @@ $Path.Length -gt 4096 -or $Path -cmatch @@ $false -or $Path -cmatch
L02 @@ transport @@ if ($List -and -not ( @@ if ($false -and -not (
L03 @@ transport @@ \A(?:api-version|\$skiptoken|%24skiptoken)\z @@ \A(?:api-version|\$skiptoken|%24skiptoken|extra|\$filter|%24filter)\z
L04 @@ transport @@ \A(?:[A-Za-z0-9._~-]|%[0-9A-Fa-f]{2})+\z @@ \A.+\z
L05 @@ transport @@ if ($query.ContainsKey($key)) { throw 's8_probe_refused: duplicate query' } @@ if ($query.ContainsKey($key)) { continue }
L06 @@ transport @@ [string]::Equals($query['api-version'], $script:VLiteS8ArmApi[$type], [StringComparison]::Ordinal) @@ $true
L07 @@ transport @@ (-not $List -and $query.Count -ne 1) @@ $false
L08 @@ transport @@ [string]::Equals($nextEndpoint, $endpoint, [StringComparison]::Ordinal) @@ $true
L09 @@ transport @@ $link -isnot [string] -or -not $link.StartsWith("$script:VLiteS8ArmHost/", [StringComparison]::Ordinal) @@ $false
L10 @@ transport @@ $nextEndpoint = Get-VLiteS8ArmProbePath $State $next -List @@ $nextEndpoint = $endpoint
L11 @@ transport @@ if ($page -ge $script:VLiteS8ArmMaxPages) { throw 's8_probe_refused: page limit' } @@ <nothing>
L12 @@ transport @@ if ($response.StatusCode -ne 200) { throw "s8_probe_refused: list HTTP $($response.StatusCode)" } @@ <nothing>
L13 @@ transport @@ if (-not $document.Contains('value') -or $document.value -isnot [array]) { throw 's8_probe_refused: list page' } @@ <nothing>
L14 @@ transport @@ if ($item -isnot [Collections.IDictionary]) { throw 's8_probe_refused: list item' } @@ <nothing>
R01 @@ transport @@ $Request.Contains('method') -or $newExact @@ $Request.Contains('method')
R02 @@ transport @@ $null = Get-VLiteS8ArmProbePath $state $Request.path @@ <nothing>
R03 @@ transport @@ @('', 'Microsoft.ContainerRegistry/registries', '2023-07-01', $null, $false), @@ <nothing>
R04 @@ transport @@ @('', 'Microsoft.Authorization/roleAssignments', '2022-04-01', $null, $false), @@ <nothing>
R05 @@ transport @@ @('', 'Microsoft.App/containerApps', '2024-03-01', $null, $false), @@ <nothing>
R06 @@ transport @@ @('', 'Microsoft.App/jobs', '2024-03-01', $null, $false), @@ <nothing>
F01 @@ fake @@ $Arm.EnforceProbeMatch[$type] -and $Headers['If-Match'] @@ $false -and $Headers['If-Match']
'@
        $killed = 0; $survived = 0; $wrong = [Collections.Generic.List[string]]::new()
        try {
            foreach ($line in ($table -split '\r?\n')) {
                $parts = $line -split ' @@ '
                if ($parts.Count -ne 4) { throw "malformed probe mutant: $line" }
                $text = $source
                if ($parts[1] -ceq 'fake') { $text = $fakeSource }
                $find = $parts[2]
                if ([regex]::Matches($text, [regex]::Escape($find)).Count -ne 1) { throw "probe mutant $($parts[0]) has no unique anchor" }
                $replace = $parts[3].Replace('<nothing>', '').Replace('<n>', [Environment]::NewLine)
                . ([scriptblock]::Create($source))
                . ([scriptblock]::Create($fakeSource))
                . ([scriptblock]::Create($text.Replace($find, $replace)))
                $failure = ''
                try { Test-ProbeTransport } catch { $failure = $_.Exception.Message }
                if ($parts[0] -ceq 'P00') {
                    if ($failure.Length -eq 0) { $survived++ } else { $wrong.Add("P00: $failure") }
                } elseif ($failure.Length -gt 0) { $killed++ }
                else { $wrong.Add("$($parts[0]) survived") }
            }
        } finally {
            . ([scriptblock]::Create($source))
            . ([scriptblock]::Create($fakeSource))
        }
        foreach ($file in $hashes.Keys) { Assert ((Get-FileHash $file).Hash -ceq $hashes[$file]) "mutants changed $file" }
        if ($wrong.Count -gt 0) { throw "probe mutants wrong: $($wrong -join '; ')" }
        Exit-VLiteS8AzGuard $azGuard
        Write-Output "s8-arm-transport probe mutants: $killed killed, $survived control survived; checkout unchanged"
        return
    }
    if ($ProbeOnly) { Exit-VLiteS8AzGuard $azGuard; Write-Output "s8-arm-transport probes: $script:Checks checks passed"; return }

    # Exact IDs: every plan entry maps to its ARM type; nothing broader or differently spelled does.
    foreach ($entry in @($resources) + @($grants)) {
        Assert ((Get-VLiteS8ArmType $entry.id) -ceq $entry.type) "ARM type mismatch for $($entry.id)"
    }
    foreach ($bad in @($root, $script:VLiteS8ManagedGroupId, "/subscriptions/$subscription",
        "$root/providers/Microsoft.Authorization/roleAssignments/$(New-VLiteS8Guid 'rg-scope')",
        "$($ids.account)/providers/Microsoft.Authorization/roleAssignments/$(New-VLiteS8Guid 'account-scope')",
        "$($ids.apps.w0)/", "$($ids.apps.w0)/revisions/r1", $ids.apps.w0.Replace('vlite-ha-test-20261126', 'other-rg'),
        $ids.apps.w0.ToUpperInvariant(), "$($ids.registry)/replications/westus2")) {
        Refuses { Get-VLiteS8ArmType $bad } 'not an exact S8 resource ID'
    }

    # Request guards stop before ARM sees anything.
    $arm = New-VLiteS8FakeArm
    $guardState = @{ Send = $arm.Send }
    foreach ($method in 'PATCH', 'POST', 'HEAD', 'get') {
        Refuses { Invoke-VLiteS8Arm $guardState $method "$root/resources?api-version=2021-04-01" $null } 'unsupported ARM method'
    }
    foreach ($path in @('/subscriptions/00000000-0000-0000-0000-000000000000/resourcegroups?api-version=2021-04-01',
        "https://management.azure.com$root/resources?api-version=2021-04-01", "$root/resources?api-version=2021-04-01 ",
        "$root/resources?api-version=2021-04-01#x", "$root\resources?api-version=2021-04-01", 'resources')) {
        Refuses { Invoke-VLiteS8Arm $guardState 'GET' $path $null } 'outside the S8 subscription'
    }
    Refuses { Invoke-VLiteS8Arm $guardState 'PUT' "/subscriptions/$subscription/providers/Microsoft.Authorization/roleAssignments/x?api-version=2022-04-01" '{}' } 'write outside the S8 resource group'
    Refuses { Invoke-VLiteS8Arm $guardState 'DELETE' "/subscriptions/$subscription/resourceGroups/other/providers/Microsoft.App/jobs/x?api-version=2024-03-01" $null } 'write outside the S8 resource group'
    Refuses { Invoke-VLiteS8Arm $guardState 'DELETE' "$($root)?api-version=2021-04-01" $null } 'write outside the S8 resource group'
    Refuses { Invoke-VLiteS8Arm $guardState 'PUT' "$($ids.apps.w0)?api-version=2024-03-01" $null } 'only a PUT carries a body'
    Refuses { Invoke-VLiteS8Arm $guardState 'GET' "$($ids.apps.w0)?api-version=2024-03-01" '{}' } 'only a PUT carries a body'
    Refuses { Invoke-VLiteS8Arm $guardState 'DELETE' "$($ids.apps.w0)?api-version=2024-03-01" '{}' } 'only a PUT carries a body'
    Assert ($arm.Requests.Count -eq 0) 'A refused request reached ARM'
    foreach ($send in @({ 'text' }, { @{ StatusCode = '200'; Body = '' } }, { @{ StatusCode = 200; Body = 5 } }, { $null })) {
        Refuses { Invoke-VLiteS8Arm @{ Send = $send } 'GET' "$root/resources?api-version=2021-04-01" $null } 'malformed ARM response'
    }

    # The transport writes only the plan's exact IDs.
    Refuses { New-VLiteS8ArmTransport -Send $arm.Send -OwnedIds @($originalApp) } 'owned IDs must be distinct run resources'
    Refuses { New-VLiteS8ArmTransport -Send $arm.Send -OwnedIds @($ids.apps.w0, $ids.apps.w0) } 'owned IDs must be distinct run resources'
    Refuses { New-VLiteS8ArmTransport -Send $arm.Send -OwnedIds @($root) } 'owned IDs must be distinct run resources'
    Refuses { New-VLiteS8ArmTransport -Send $arm.Send -OwnedIds @($ids.apps.w0.ToUpperInvariant()) } 'owned IDs must be distinct run resources'
    Refuses { New-VLiteS8ArmTransport -Send $arm.Send -OwnedIds @("$root/providers/Microsoft.App/containerApps/x/y") } 'not an exact S8 resource ID'
    Refuses { New-VLiteS8ArmTransport -Send $arm.Send -OwnedIds $owned -RunTokens @('short') } 'specific'
    Refuses { New-VLiteS8ArmTransport -Send $arm.Send -OwnedIds $owned -RunTokens @(' ') } 'specific'
    $transport = New-TestTransport $arm
    $foreignRun = (Get-VLiteS8RunIds 'ffffffffffff').apps.w0
    foreach ($id in @($originalApp, $foreignRun, $script:VLiteS8Originals[3].id)) {
        Refuses { & $transport @{ action = 'CreateExact'; id = $id; body = '{}' } } 'not exact plan-owned|not an exact S8 resource ID'
        Refuses { & $transport @{ action = 'DeleteExact'; id = $id } } 'not exact plan-owned|not an exact S8 resource ID'
    }
    Refuses { & $transport @{ action = 'CreateExact'; id = $environment; body = '{}' } } 'reused environment is never written'
    Refuses { & $transport @{ action = 'DeleteExact'; id = $environment } } 'reused environment is never written'
    Refuses { & $transport @{ action = 'CreateExact'; id = $ids.apps.w0; body = '' } } 'CreateExact needs a body'
    Refuses { & $transport @{ action = 'PatchExact'; id = $ids.apps.w0 } } 'unsupported transport request'
    Assert ((Get-Writes $arm).Count -eq 0) 'A refused write reached ARM'

    # GetExact: only provider "not found" codes are absences.
    $absent = & $transport @{ action = 'GetExact'; id = $ids.apps.w0 }
    Assert ($absent.status -ceq 'Absent' -and $absent.settled -eq $true -and $absent.id -ceq $ids.apps.w0) 'ResourceNotFound is not a settled absence'
    $container = & $transport @{ action = 'GetExact'; id = $ids.containers['s8-data'] }
    Assert ($container.status -ceq 'Absent') 'ParentResourceNotFound (missing account) is not an absence'
    $grant = & $transport @{ action = 'GetExact'; id = $grants[5].id }
    Assert ($grant.status -ceq 'Absent') 'A grant under a missing scope is not an absence'
    foreach ($code in 'ResourceNotFound', 'ParentResourceNotFound', 'ContainerNotFound', 'RoleAssignmentNotFound') {
        Add-Fault $arm GET "$($ids.apps.gw)?*" 404 (ConvertTo-ErrorBody $code)
        Assert ((& $transport @{ action = 'GetExact'; id = $ids.apps.gw }).status -ceq 'Absent') "$code is not an absence"
    }
    foreach ($fault in @(@(404, (ConvertTo-ErrorBody 'ResourceGroupNotFound')), @(404, (ConvertTo-ErrorBody 'AuthorizationFailed')),
        @(404, ''), @(404, 'not json'), @(404, '{"error":{"code":"Resource Not Found"}}'), @(403, (ConvertTo-ErrorBody 'AuthorizationFailed')),
        @(501, ''))) {
        Add-Fault $arm GET "$($ids.apps.gw)?*" $fault[0] $fault[1]
        Refuses { & $transport @{ action = 'GetExact'; id = $ids.apps.gw } } 'is not an absence|GetExact failed'
    }
    # R-429 and M9 (batch 74): a GET answered 429, 500 or 503 is sent again, so only an answer that lasts past its 6
    # re-sends refuses, as before: 7 GETs, then the last answer.
    foreach ($fault in @(@(429, 'TooManyRequests'), @(500, 'InternalServerError'), @(503, 'ServiceUnavailable'))) {
        $lasting = @{ method = 'GET'; path = "$($ids.apps.gw)?*"; status = $fault[0]; body = (ConvertTo-ErrorBody $fault[1]); times = 7 }
        $arm.Faults.Add($lasting)
        $before = @($arm.Requests | Where-Object { $_.method -ceq 'GET' -and $_.path -clike "$($ids.apps.gw)?*" }).Count
        Refuses { & $transport @{ action = 'GetExact'; id = $ids.apps.gw } } "\AGetExact failed: HTTP $($fault[0]) $($fault[1])\z"
        $sent = @($arm.Requests | Where-Object { $_.method -ceq 'GET' -and $_.path -clike "$($ids.apps.gw)?*" }).Count - $before
        Assert ($sent -eq 7 -and $lasting.times -eq 0) "a GetExact answered $($fault[0]) throughout was not sent 7 times before it refused (sent $sent)"
    }
    # Batch 73, the live shape probe (coordinator rulings M2 and M4, 2026-12-08; Q:\Temp\shape-probe-report.md, samples
    # read live before go-2). Every case is recorded before the one assertion, so a run against the pre-change transport
    # lists each one it fails.
    function Test-ShapeProbeTransport {
        $failures = [Collections.Generic.List[string]]::new()
        function Check($Value, [string]$Message) { $script:Checks++; if (-not $Value) { $failures.Add($Message) } }
        function Get-Refusal([scriptblock]$Action) { try { $null = & $Action } catch { return [string]$_.Exception.Message }; return '' }
        # M4: the first GET after a job's DELETE answers 404 ContainerAppsJobNotFound (samples\job-after-delete.json, this
        # body as read), and ResourceNotFound only 10 to 30 seconds later. Absence codes are per type: every type keeps the
        # four generic codes, a job also takes ContainerAppsJobNotFound and an app ContainerAppNotFound, each only its own,
        # and each code is compared ordinally.
        $liveJobNotFound = '{"error":{"code":"ContainerAppsJobNotFound","message":"Container apps job ''shapeprobe-ce6ae0df-job'' was not found."}}'
        $m4 = New-VLiteS8FakeArm
        $t = New-TestTransport $m4
        foreach ($case in @(@($ids.job, $liveJobNotFound, 'a job''s live ContainerAppsJobNotFound'),
                @($ids.apps.gw, (ConvertTo-ErrorBody 'ContainerAppNotFound'), 'an app''s ContainerAppNotFound'))) {
            Add-Fault $m4 GET "$($case[0])?*" 404 $case[1]
            $refusal = Get-Refusal { $script:ShapeRead = & $t @{ action = 'GetExact'; id = $case[0] } }
            Check ($refusal -ceq '' -and $script:ShapeRead.status -ceq 'Absent' -and $script:ShapeRead.settled -eq $true) "M4: $($case[2]) is not a settled absence (refusal '$refusal')"
        }
        foreach ($case in @(@($ids.apps.gw, 'ContainerAppsJobNotFound'), @($ids.job, 'ContainerAppNotFound'), @($ids.identities.w0, 'ContainerAppsJobNotFound'),
                @($ids.account, 'ContainerAppNotFound'), @($ids.job, 'containerAppsJobNotFound'), @($ids.job, ('ContainerAppsJob' + [char]0x00AD + 'NotFound')),
                @($ids.apps.gw, ('Resource' + [char]0x00AD + 'NotFound')))) {
            Add-Fault $m4 GET "$($case[0])?*" 404 (ConvertTo-ErrorBody $case[1])
            $refusal = Get-Refusal { & $t @{ action = 'GetExact'; id = $case[0] } }
            Check ($refusal.StartsWith('GetExact 404 is not an absence', [StringComparison]::Ordinal)) "M4: a 404 $($case[1]) for $($case[0].Substring($case[0].LastIndexOf('/') + 1)) was not refused as not an absence (refusal '$refusal')"
        }
        # A job's DeleteExact settles on it: the fake's Location delete (202, then 204), then the live first GET.
        $null = & $t @{ action = 'CreateExact'; id = $ids.job; body = '{"location":"westus2","properties":{"template":{"containers":[]}}}' }
        Add-Fault $m4 GET "$($ids.job)?*" 404 $liveJobNotFound
        $refusal = Get-Refusal { $script:ShapeRead = & $t @{ action = 'DeleteExact'; id = $ids.job } }
        Check ($refusal -ceq '' -and $script:ShapeRead.status -ceq 'Absent') "M4: a job's DeleteExact did not settle on the live ContainerAppsJobNotFound (refusal '$refusal')"
        # A DELETE that itself answers it is an absence too.
        $sent = [Collections.Generic.List[string]]::new()
        $send = { param($m, $p, $b, $h) $sent.Add("$m $p"); @{ StatusCode = 404; Body = $liveJobNotFound; Headers = @{} } }.GetNewClosure()
        $direct = New-VLiteS8ArmTransport -Send $send -OwnedIds $owned -RunTokens @($runId) -Sleep $sleep -PollSeconds 1 -DeadlineSeconds 3
        $refusal = Get-Refusal { $script:ShapeRead = & $direct @{ action = 'DeleteExact'; id = $ids.job } }
        Check ($refusal -ceq '' -and $script:ShapeRead.status -ceq 'Absent' -and ($sent -join ', ') -ceq "DELETE $($ids.job)?api-version=2024-03-01, GET $($ids.job)?api-version=2024-03-01") "M4: a job DELETE answered ContainerAppsJobNotFound did not read absent once (refusal '$refusal'; sent $($sent -join ', '))"

        # M2: a 200 or 201 polls only its Azure-AsyncOperation, validated as before, and never its Location: such a create
        # settles by its exact readback. Live, an identity's create answers 201 with a Location naming the identity itself,
        # relative and spelled resourcegroups, no Azure-AsyncOperation, and its final body (samples\identity-put.json, its
        # name the run's here). A 202, and a DeleteExact 201, still need a valid operation URL, and a Location is still one.
        $identity = $ids.identities.w0
        $selfLocation = $identity -replace '/resourceGroups/', '/resourcegroups/'
        $identityName = $identity.Substring($identity.LastIndexOf('/') + 1)
        $liveIdentityBody = '{"location":"westus2","tags":{},"id":"' + $selfLocation + '","name":"' + $identityName +
            '","type":"Microsoft.ManagedIdentity/userAssignedIdentities","properties":{"tenantId":"72f988bf-86f1-41af-91ab-2d7cd011db47","principalId":"9f821b14-fb27-47a2-8e8c-8aaf805549a3","clientId":"87c8c14a-64ec-4391-a223-91f55ba2e8f8"}}'
        $operations = "/subscriptions/$subscription/providers/Microsoft.App/locations/westus2/containerappOperationStatuses"
        foreach ($case in @(@(201, 'the live relative self Location', $selfLocation),
                @(201, 'an absolute operation Location', "https://management.azure.com$operations/m2-201?api-version=2024-03-01"),
                @(200, 'the live relative self Location', $selfLocation),
                @(200, 'an absolute operation Location', "https://management.azure.com$operations/m2-200?api-version=2024-03-01"))) {
            $m2 = New-VLiteS8FakeArm
            $m2.Faults.Add(@{ method = 'PUT'; path = "$($identity)?*"; times = 1; apply = $true; status = $case[0]; body = $liveIdentityBody; headers = @{ Location = $case[2] } })
            $accepted = [Collections.Generic.List[string]]::new()
            $onAccepted = { param($Url, $Kind) $accepted.Add("$Kind $Url") }.GetNewClosure()
            $refusal = Get-Refusal { $script:ShapeRead = & (New-TestTransport $m2) @{ action = 'CreateExact'; id = $identity; body = '{"location":"westus2","tags":{}}'; onAccepted = $onAccepted } }
            $after = @($m2.Requests | Select-Object -Skip 1 | ForEach-Object { "$($_.method) $($_.path)" })
            $polled = @($after | Where-Object { -not $_.StartsWith("GET $($identity)?api-version=", [StringComparison]::Ordinal) })
            Check ($refusal -ceq '' -and $script:ShapeRead.status -ceq 'Present' -and $script:ShapeRead.settled -and $after.Count -ge 1 -and $polled.Count -eq 0 -and $accepted.Count -eq 0) "M2: an identity create answered $($case[0]) with $($case[1]) did not settle by its readback alone (refusal '$refusal'; after the PUT: $($after -join ', '); journaled: $($accepted -join ', '))"
        }
        foreach ($status in 200, 201) {
            $m2 = New-VLiteS8FakeArm
            $op = "$operations/m2-$($status)?api-version=2024-03-01&azureAsyncOperation=true"
            $m2.Faults.Add(@{ method = 'PUT'; path = "$($ids.apps.gw)?*"; times = 1; apply = $true; status = $status; body = '{}'; headers = @{ 'Azure-AsyncOperation' = "https://management.azure.com$op" } })
            $m2.Faults.Add(@{ method = 'GET'; path = $op; times = 1; status = 200; body = '{"status":"Succeeded"}' })
            $accepted = [Collections.Generic.List[string]]::new()
            $onAccepted = { param($Url, $Kind) $accepted.Add("$Kind $Url") }.GetNewClosure()
            $refusal = Get-Refusal { $script:ShapeRead = & (New-TestTransport $m2) @{ action = 'CreateExact'; id = $ids.apps.gw; body = '{"location":"westus2","tags":{}}'; onAccepted = $onAccepted } }
            $polls = @($m2.Requests | Where-Object { $_.method -ceq 'GET' -and $_.path -ceq $op }).Count
            Check ($refusal -ceq '' -and $script:ShapeRead.status -ceq 'Present' -and $polls -eq 1 -and ($accepted -join ', ') -ceq "AzureAsyncOperation https://management.azure.com$op") "M2: a $status naming an Azure-AsyncOperation was not polled once, journaled first (refusal '$refusal'; polls $polls; journaled: $($accepted -join ', '))"
        }
        # Live, a job's create answers 201 with an Azure-AsyncOperation and Retry-After 15, its body InProgress, and the
        # operation's first poll answers its end (samples\job-put.json and job-op-poll1.json; the URL's signature query,
        # redacted there, is a fixture's). One poll, the URL journaled with its kind before it, then onTerminal handed the
        # outcome and that poll's body.
        $m2 = New-VLiteS8FakeArm
        $jobOperation = "/subscriptions/$subscription/providers/Microsoft.App/locations/westus2/containerappsjobOperationStatuses/61c6eef8-d378-4c35-855b-e2671171b8df"
        $jobOp = "$($jobOperation)?api-version=2024-03-01&azureAsyncOperation=true&t=fixture&c=fixture&s=fixture&h=fixture"
        $jobOpBody = '{"id":"' + $jobOperation + '","name":"61c6eef8-d378-4c35-855b-e2671171b8df","status":"Succeeded","startTime":"2026-12-08T01:36:08.2432193"}'
        $m2.Faults.Add(@{ method = 'PUT'; path = "$($ids.job)?*"; times = 1; apply = $true; status = 201; body = '{"properties":{"provisioningState":"InProgress"}}'
            headers = @{ 'Azure-AsyncOperation' = "https://management.azure.com$jobOp"; 'Retry-After' = '15' } })
        $m2.Faults.Add(@{ method = 'GET'; path = $jobOp; times = 1; status = 200; body = $jobOpBody })
        # L2 (batch 74): live, the job read back Succeeded once its operation had (samples\job-get-1.json), so the operation's
        # poll settles it here, and the only wait is the one the 201's Retry-After names: 15 seconds, once, before that poll.
        $jobId = $ids.job
        $m2.Hooks.Add(@{ method = 'GET'; path = $jobOp; times = 1; after = $true; action = { param($Arm) $Arm.Items[$jobId].pending = 0 }.GetNewClosure() })
        $journal = [Collections.Generic.List[string]]::new()
        $requests = $m2.Requests
        $onAccepted = { param($Url, $Kind) $journal.Add("accepted $Kind $Url after $($requests.Count) requests") }.GetNewClosure()
        $onTerminal = { param($Outcome, $Body) $journal.Add("terminal $Outcome $Body") }.GetNewClosure()
        $script:Sleeps.Clear()
        $refusal = Get-Refusal { $script:ShapeRead = & (New-TestTransport $m2 60) @{ action = 'CreateExact'; id = $ids.job; body = '{"location":"westus2","properties":{"template":{"containers":[]}}}'
                onAccepted = $onAccepted; onTerminal = $onTerminal } }
        $polls = @($m2.Requests | Where-Object { $_.method -ceq 'GET' -and $_.path -ceq $jobOp }).Count
        Check ($refusal -ceq '' -and $script:ShapeRead.status -ceq 'Present' -and $script:ShapeRead.operationOutcome -ceq 'Succeeded' -and $polls -eq 1 -and
            ($journal -join ' | ') -ceq "accepted AzureAsyncOperation https://management.azure.com$jobOp after 1 requests | terminal Succeeded $jobOpBody") "M2: a job create answered 201 with an Azure-AsyncOperation was not polled once, journaled first, with onTerminal handed its body (refusal '$refusal'; polls $polls; $($journal -join ' | '))"
        Check ((@($script:Sleeps) -join ',') -ceq '15') "M2: a job create answered Retry-After 15 did not wait exactly those 15 seconds, once, before its one poll (slept '$(@($script:Sleeps) -join ',')')"
        foreach ($case in @(@(200, 'CreateExact', 'Azure-AsyncOperation'), @(201, 'CreateExact', 'Azure-AsyncOperation'), @(202, 'CreateExact', 'Location'),
                @(202, 'CreateExact', 'Azure-AsyncOperation'), @(201, 'DeleteExact', 'Location'), @(202, 'DeleteExact', 'Location'))) {
            $m2 = New-VLiteS8FakeArm
            $method = if ($case[1] -ceq 'CreateExact') { 'PUT' } else { 'DELETE' }
            $m2.Faults.Add(@{ method = $method; path = "$($identity)?*"; times = 1; status = $case[0]; body = ''; headers = @{ $case[2] = $selfLocation } })
            $request = @{ action = $case[1]; id = $identity }
            if ($case[1] -ceq 'CreateExact') { $request.body = '{"location":"westus2","tags":{}}' }
            $refusal = Get-Refusal { & (New-TestTransport $m2 3) $request }
            Check ($refusal -ceq 'invalid ARM operation URL') "M2: a $($case[1]) $($case[0]) naming the relative $($case[2]) $selfLocation was not refused as an invalid operation URL (refusal '$refusal')"
        }

        # M3: Microsoft.App writes systemData times with no offset: samples\job-get-1.json's job created and last modified at
        # 2026-12-08T01:36:08.2306127, env-qual.json's environment at 2026-11-29T05:33:05.359022, go-1b's reactivation app at
        # 2026-12-08T01:14:46.4601747. ACR writes Z or +00:00. ARM documents these times as UTC, so the offset-less ISO 8601
        # round-trip form, with 0 to 7 fractional digits, reads as UTC, and one instant reads the same however it is spelled;
        # nothing else new is admitted, and a time with Z or an offset reads as before.
        foreach ($case in @(@('2026-12-08T01:36:08.2306127', '2026-12-08T01:36:08.2306127+00:00'),
                @('2026-11-29T05:33:05.359022', '2026-11-29T05:33:05.3590220+00:00'), @('2026-12-08T01:14:46.4601747', '2026-12-08T01:14:46.4601747+00:00'),
                @('2026-12-08T01:36:08', '2026-12-08T01:36:08.0000000+00:00'), @('2026-12-08T01:36:08.2', '2026-12-08T01:36:08.2000000+00:00'),
                @('2026-12-08T01:36:08.2306127Z', '2026-12-08T01:36:08.2306127+00:00'), @('2026-12-08T01:36:08.2306127+00:00', '2026-12-08T01:36:08.2306127+00:00'),
                @('2026-12-07T17:36:08.2306127-08:00', '2026-12-08T01:36:08.2306127+00:00'))) {
            $script:ShapeTime = $null
            $refusal = Get-Refusal { $script:ShapeTime = ConvertTo-VLiteS8OwnershipTime $case[0] }
            Check ($refusal -ceq '' -and $script:ShapeTime -ceq $case[1]) "M3: '$($case[0])' did not read as $($case[1]) (refusal '$refusal', read '$script:ShapeTime')"
        }
        foreach ($value in @('2026-12-08T01:36:08.23061270', '2026-12-08T01:36:08.', '2026-12-08 01:36:08.2306127', '2026-12-08 01:36:08', '20261208T013608',
                '2026-12-08t01:36:08.2306127',
                '2026-12-08T01:36', '2026-12-08', '2026-12-08T1:36:08', '2026-02-30T01:36:08', '2026-12-08T24:00:00', ' 2026-12-08T01:36:08',
                "2026-12-08T01:36:08`n", '2026-12-08T01:36:08,2306127', '12/08/2026 01:36:08', ('2026-12-08T01:36:0' + [char]0x0668), '', 'yesterday')) {
            $refusal = Get-Refusal { ConvertTo-VLiteS8OwnershipTime $value }
            Check ($refusal -ceq 'invalid systemData ownership timestamp') "M3: '$($value.Replace("`n", '\n'))' was not refused as an invalid ownership timestamp (refusal '$refusal')"
        }
        foreach ($value in @($null, [DateTime]::new(2026, 12, 8, 1, 36, 8, [DateTimeKind]::Utc), 20261208)) {
            $refusal = Get-Refusal { ConvertTo-VLiteS8OwnershipTime $value }
            Check ($refusal -ceq 'invalid systemData ownership timestamp') "M3: a $(if ($null -eq $value) { 'null' } else { $value.GetType().Name }) time was not refused (refusal '$refusal')"
        }
        # Through Resolve-VLiteS8Operation and the ledger: the drv job, created through the real transport on the fake ARM,
        # reads back with the live job's systemData (its creator neutral here). The genuine-create rule, createdAt equal to
        # lastModifiedAt and by and type equal too, holds on it; the ledger records createdAt in its one spelling, and
        # Read-VLiteS8Ledger reads that ledger back.
        $liveData = @{ createdBy = 'runner@example.invalid'; createdByType = 'User'; createdAt = '2026-12-08T01:36:08.2306127'
            lastModifiedBy = 'runner@example.invalid'; lastModifiedByType = 'User'; lastModifiedAt = '2026-12-08T01:36:08.2306127' }
        function New-ShapeJob([hashtable]$SystemData) {
            $job = @{ arm = New-VLiteS8FakeArm; path = (Join-Path $scratch ('m3-ledger-' + [guid]::NewGuid().ToString('N') + '.jsonl')) }
            $job.transport = New-TestTransport $job.arm
            $job.persist = New-VLiteS8LedgerWriter $job.path
            $operation = New-VLiteS8Guid "operation|m3|$($ids.job)"
            $bodySha = Get-VLiteS8Sha256 ($utf8.GetBytes("desired|m3|$($ids.job)"))
            $job.intent = Add-VLiteS8LedgerIntent $plan ([Collections.Generic.List[object]]::new()) $ids.job $operation $bodySha $job.transport $job.persist
            $tags = @{ vliteMeasurement = $runId; vliteMeasurementOwner = 'ha-harness'; vliteMeasurementExpires = $plan.expires
                vliteMeasurementOperation = $operation; vliteMeasurementPlan = $plan.planSha256; vliteMeasurementBody = $bodySha }
            $null = & $job.transport @{ action = 'CreateExact'; id = $ids.job; body = (ConvertTo-Json -InputObject @{ location = 'westus2'; tags = $tags; properties = @{} } -Depth 10 -Compress) }
            $job.arm.Items[$ids.job].doc.systemData = $SystemData
            return $job
        }
        $job = New-ShapeJob $liveData.Clone()
        $refusal = Get-Refusal { $null = Resolve-VLiteS8Operation $plan $job.intent $job.transport $job.persist }
        Check ($refusal -ceq '' -and $job.intent.result -ceq 'Confirmed' -and $job.intent.ownershipProof -ceq 'systemData' -and
            $job.intent.createdAt -ceq '2026-12-08T01:36:08.2306127+00:00') "M3: the drv job with the live job's systemData was not confirmed as a genuine create (refusal '$refusal'; result $($job.intent.result), proof $($job.intent.ownershipProof), createdAt $($job.intent.createdAt))"
        $refusal = Get-Refusal { $null = Read-VLiteS8Ledger $job.path $plan }
        $lines = @([IO.File]::ReadAllLines($job.path))
        Check ($refusal -ceq '' -and $lines.Count -ge 2 -and (ConvertFrom-VLiteS8Json $lines[-1]).createdAt -ceq '2026-12-08T01:36:08.2306127+00:00') "M3: the ledger of that confirmation was not read back with its createdAt (refusal '$refusal'; last line $(if ($lines.Count) { $lines[-1] }))"
        $refusal = Get-Refusal { $null = Resolve-VLiteS8Operation $plan $job.intent $job.transport $job.persist }
        Check ($refusal -ceq '' -and $job.intent.result -ceq 'Confirmed') "M3: the same incarnation read again was not confirmed (refusal '$refusal')"
        $job.arm.Items[$ids.job].doc.systemData.createdAt = '2026-12-08T01:40:00.1000000'
        $job.arm.Items[$ids.job].doc.systemData.lastModifiedAt = '2026-12-08T01:40:00.1000000'
        $refusal = Get-Refusal { $null = Resolve-VLiteS8Operation $plan $job.intent $job.transport $job.persist }
        Check ($refusal -ceq 'foreign replacement: systemData.createdAt changed') "M3: another incarnation was not refused as a replacement (refusal '$refusal')"
        foreach ($case in @(@('the live times, the last modification spelled with Z', '2026-12-08T01:36:08.2306127Z', ''),
                @('a modification a second after the create', '2026-12-08T01:36:09.2306127', 'foreign update: systemData does not prove a genuine create'),
                @('a last modification time spelled with a space', '2026-12-08 01:36:08.2306127', 'invalid systemData ownership timestamp'))) {
            $data = $liveData.Clone()
            $data.lastModifiedAt = $case[1]
            $job = New-ShapeJob $data
            $refusal = Get-Refusal { $null = Resolve-VLiteS8Operation $plan $job.intent $job.transport $job.persist }
            Check ($refusal -ceq $case[2] -and ($case[2] -cne '' -or $job.intent.ownershipProof -ceq 'systemData')) "M3: $($case[0]) gave refusal '$refusal', not '$($case[2])'"
        }
        if ($failures.Count -gt 0) { throw "SHAPE: $($failures -join ' || ')" }
    }
    Test-ShapeProbeTransport
    if ($ShapeMutants) {
        # Batch 73, the live shape probe (M2-M4): each mutant re-defines in memory the transport, or one function of
        # qualify-disposable-writer.ps1, then runs Test-ShapeProbeTransport, which must fail on its own assertions (SHAPE:);
        # S00, a comment-only control, must pass. Every original is re-defined after each mutant; no mutant touches the
        # checkout. S12 needs a host whose local time is not UTC: on a UTC host, AssumeLocal reads as AssumeUniversal.
        $transportPath = Join-Path $PSScriptRoot 's8-arm-transport.ps1'
        $writerPath = Join-Path $PSScriptRoot 'qualify-disposable-writer.ps1'
        $source = [IO.File]::ReadAllText($transportPath)
        $writerSource = [IO.File]::ReadAllText($writerPath)
        $hashes = @{}
        foreach ($file in @($transportPath, $writerPath, $PSCommandPath)) { $hashes[$file] = (Get-FileHash $file).Hash }
        function Get-ShapeFunction([string]$Name) {
            $start = $writerSource.IndexOf("function $Name(", [StringComparison]::Ordinal)
            if ($start -lt 0) { throw "no function $Name" }
            $end = $writerSource.IndexOf("`nfunction ", $start, [StringComparison]::Ordinal)
            return $writerSource.Substring($start, $end - $start)
        }
        $writerFunctions = @('ConvertTo-VLiteS8OwnershipTime', 'Resolve-VLiteS8Operation')
        $table = @'
S00 @@ transport @@ #Requires -Version 5.1 @@ #Requires -Version 5.1<n># comment-only shape control
S01 @@ transport @@ $location = $status -eq 202 -or ($status -eq 201 -and $Request.action -ceq 'DeleteExact') @@ $location = $status -eq 202 -or $status -eq 201
S02 @@ transport @@ $location = $status -eq 202 -or ($status -eq 201 -and $Request.action -ceq 'DeleteExact') @@ $location = $status -eq 202 -or $status -eq 200 -or ($status -eq 201 -and $Request.action -ceq 'DeleteExact')
S03 @@ transport @@ if ($status -in @(200, 201, 202) -and $Response.Headers -is [Collections.IDictionary]) { @@ if ($status -in @(201, 202) -and $Response.Headers -is [Collections.IDictionary]) {
S04 @@ transport @@ $location = $status -eq 202 -or ($status -eq 201 -and $Request.action -ceq 'DeleteExact') @@ $location = $status -eq 202
S05 @@ transport @@ if ([string]::Equals([string]$key, $Type, [StringComparison]::Ordinal) -and @@ if ($true -and
S06 @@ transport @@ 'Microsoft.App/jobs' = 'ContainerAppsJobNotFound'; @@ <nothing>
S07 @@ transport @@ ; 'Microsoft.App/containerApps' = 'ContainerAppNotFound' @@ <nothing>
S08 @@ transport @@ [string]::Equals($Code, [string]$script:VLiteS8ArmTypeAbsentCodes[$key], [StringComparison]::Ordinal) @@ [string]::Equals($Code, [string]$script:VLiteS8ArmTypeAbsentCodes[$key], [StringComparison]::OrdinalIgnoreCase)
S09 @@ transport @@ $absent = $response.StatusCode -eq 404 -and (Test-VLiteS8ArmAbsentCode $type (Get-VLiteS8ArmErrorCode $response.Body)) @@ $absent = $response.StatusCode -eq 404 -and (Test-VLiteS8ArmAbsentCode '' (Get-VLiteS8ArmErrorCode $response.Body))
S10 @@ transport @@ if (Test-VLiteS8ArmAbsentCode $type $code) { return @@ if (Test-VLiteS8ArmAbsentCode '' $code) { return
S11 @@ ConvertTo-VLiteS8OwnershipTime @@ $parsed = [DateTimeOffset]::TryParseExact( @@ $parsed = $false -and [DateTimeOffset]::TryParseExact(
S12 @@ ConvertTo-VLiteS8OwnershipTime @@ [Globalization.DateTimeStyles]::AssumeUniversal @@ [Globalization.DateTimeStyles]::AssumeLocal
S13 @@ ConvertTo-VLiteS8OwnershipTime @@ [DateTimeOffset]::TryParseExact($Value, $formats, @@ [DateTimeOffset]::TryParse($Value,
S14 @@ ConvertTo-VLiteS8OwnershipTime @@ [string[]]$formats = @("yyyy'-'MM'-'dd'T'HH':'mm':'ss") @@ [string[]]$formats = @("yyyy'-'MM'-'dd'T'HH':'mm':'ss", "yyyy'-'MM'-'dd'T'HH':'mm")
S15 @@ ConvertTo-VLiteS8OwnershipTime @@ [string[]]$formats = @("yyyy'-'MM'-'dd'T'HH':'mm':'ss") @@ [string[]]$formats = @("yyyy'-'MM'-'dd'T'HH':'mm':'ss", "yyyy'-'MM'-'dd' 'HH':'mm':'ss'.'fffffff")
S16 @@ ConvertTo-VLiteS8OwnershipTime @@ [string[]]$formats = @( @@ $formats = @(
S17 @@ Resolve-VLiteS8Operation @@ $createdAt -cne (ConvertTo-VLiteS8OwnershipTime $data.lastModifiedAt) @@ $createdAt -cne $data.lastModifiedAt
S18 @@ ConvertTo-VLiteS8OwnershipTime @@ [string[]]$formats = @("yyyy'-'MM'-'dd'T'HH':'mm':'ss") @@ [string[]]$formats = @("yyyy'-'MM'-'dd'T'HH':'mm':'ss", "yyyyMMdd'T'HHmmss")
S19 @@ ConvertTo-VLiteS8OwnershipTime @@ [string[]]$formats = @("yyyy'-'MM'-'dd'T'HH':'mm':'ss") @@ [string[]]$formats = @("yyyy'-'MM'-'dd'T'HH':'mm':'ss", "yyyy'-'MM'-'dd' 'HH':'mm':'ss")
S20 @@ transport @@ if ($kind -ceq 'AzureAsyncOperation' -and $Request.onTerminal -is [scriptblock]) { @@ if ($false) {
S21 @@ transport @@ $outcome = Wait-VLiteS8ArmOperation $State $url $kind $Response.Headers -JobCreate:$job @@ $outcome = if ($job) { $null } else { Wait-VLiteS8ArmOperation $State $url $kind $Response.Headers -JobCreate:$job }
S22 @@ transport @@ if ($null -ne $Headers -and $Headers['Retry-After']) { @@ if ($null -ne $Headers -and $Headers['Retry-After'] -and -not $JobCreate) {
'@
        $killed = 0; $survived = 0; $wrong = [Collections.Generic.List[string]]::new()
        try {
            foreach ($line in ($table -split '\r?\n')) {
                $parts = $line -split ' @@ '
                if ($parts.Count -ne 4) { throw "malformed shape mutant: $line" }
                $text = if ($parts[1] -ceq 'transport') { $source } else { Get-ShapeFunction $parts[1] }
                $find = $parts[2]
                if ([regex]::Matches($text, [regex]::Escape($find)).Count -ne 1) { throw "shape mutant $($parts[0]) has no unique anchor" }
                $replace = $parts[3].Replace('<nothing>', '').Replace('<n>', [Environment]::NewLine)
                . ([scriptblock]::Create($source))
                foreach ($name in $writerFunctions) { . ([scriptblock]::Create((Get-ShapeFunction $name))) }
                . ([scriptblock]::Create($text.Replace($find, $replace)))
                $failure = ''
                try { Test-ShapeProbeTransport } catch { $failure = $_.Exception.Message }
                if ($parts[0] -ceq 'S00') {
                    if ($failure.Length -eq 0) { $survived++; Write-Output 'S00 SURVIVED' } else { $wrong.Add("S00: $failure") }
                } elseif ($failure.StartsWith('SHAPE: ', [StringComparison]::Ordinal)) {
                    $killed++
                    Write-Output "$($parts[0]) KILLED: $($failure.Substring(0, [Math]::Min(400, $failure.Length)))"
                } elseif ($failure.Length -gt 0) { $wrong.Add("$($parts[0]) died outside the shape assertions: $failure") }
                else { $wrong.Add("$($parts[0]) survived") }
            }
        } finally {
            . ([scriptblock]::Create($source))
            foreach ($name in $writerFunctions) { . ([scriptblock]::Create((Get-ShapeFunction $name))) }
        }
        foreach ($file in $hashes.Keys) { Assert ((Get-FileHash $file).Hash -ceq $hashes[$file]) "shape mutants changed $file" }
        if ($wrong.Count -gt 0) { throw "shape mutants wrong: $($wrong -join '; ')" }
        Exit-VLiteS8AzGuard $azGuard
        Write-Output "s8-arm-transport shape mutants: $killed killed, $survived control survived; checkout unchanged"
        return
    }
    function Test-ThrottleTransport {
        # Batch 74, rulings R-429, M8 and M9 (dd009-s8-safety.md, "ARM transient answers and codeless 404s"). Every case runs
        # even after another fails, and the failures are thrown together (THROTTLE:), so a red run names each one. A case
        # scripts ARM's exact exchanges: a request out of turn, or one more than scripted, refuses inside that case.
        $failures = [Collections.Generic.List[string]]::new()
        function Check($Value, [string]$Message) { $script:Checks++; if (-not $Value) { $failures.Add($Message) } }
        function Get-Refusal([scriptblock]$Action) { try { $null = & $Action } catch { return [string]$_.Exception.Message }; return '' }
        function New-Step([string]$Method, [string]$Path, [int]$Status, [string]$Body = '', $Headers = $null, [scriptblock]$Before = $null, $Fail = $null) {
            @{ method = $Method; path = $Path; status = $Status; body = $Body; headers = $Headers; before = $Before; fail = $Fail }
        }
        function New-Scripted([object[]]$Steps) {
            $scripted = @{ Sent = [Collections.Generic.List[object]]::new(); Steps = [Collections.Generic.Queue[object]]::new() }
            foreach ($step in $Steps) { $scripted.Steps.Enqueue($step) }
            $scripted.Send = {
                param($Method, $Path, $Body, $Headers)
                $scripted.Sent.Add(@{ method = $Method; path = $Path; body = $Body; headers = $Headers })
                if ($scripted.Steps.Count -eq 0) { throw "scripted ARM: no answer for $Method $Path" }
                $step = $scripted.Steps.Dequeue()
                if (-not [string]::Equals($step.method, $Method, [StringComparison]::Ordinal) -or
                    -not [string]::Equals($step.path, $Path, [StringComparison]::Ordinal)) { throw "scripted ARM: $Method $Path, not $($step.method) $($step.path)" }
                if ($null -ne $step.before) { $null = & $step.before }
                # M9 (B): an exchange with no answer fails as the live sender's does, with the step's own exception.
                if ($null -ne $step.fail) { throw $step.fail }
                $answer = @{}
                if ($step.headers -is [Collections.IDictionary]) { $answer = $step.headers }
                return @{ StatusCode = $step.status; Body = $step.body; Headers = $answer }
            }.GetNewClosure()
            return $scripted
        }
        # M9 (B): the transport's monotonic clock, in seconds, which a step's Before moves to stand for an exchange's time. A
        # transport without the seam (a red run against the module before M9) is built without it, so its cases fail on
        # their own assertions.
        $script:FakeNow = 0.0
        $clockSeam = @{}
        if ((Get-Command New-VLiteS8ArmTransport).Parameters.ContainsKey('Clock')) { $clockSeam.Clock = { $script:FakeNow } }
        function New-ThrottleTransport($Scripted, [string[]]$RunFaultIds = @()) {
            $script:FakeNow = 0.0
            New-VLiteS8ArmTransport -Send $Scripted.Send -OwnedIds $owned -RunTokens @($runId) -Sleep $sleep -PollSeconds 1 -DeadlineSeconds 3 -RunFaultIds $RunFaultIds @clockSeam
        }
        function Get-Record($Transport) { try { return @(& $Transport @{ action = 'TransportRecord' }) } catch { return @() } }
        function Format-Record($Transport) {
            return (@(Get-Record $Transport | ForEach-Object { "$($_.kind) $($_.method) $($_.path) status=$($_.status) attempt=$($_.attempt) retryAfter=$($_.retryAfter) wait=$($_.wait)" }) -join ' | ')
        }
        function Format-Headers($Headers) {
            if ($Headers -isnot [Collections.IDictionary]) { return '<none>' }
            $pairs = [string[]]@(foreach ($key in @($Headers.Keys)) { "$key=$($Headers[$key])" })
            [Array]::Sort($pairs, [StringComparer]::Ordinal)
            return ($pairs -join ';')
        }
        function Format-Request($Request) { return "$($Request.method) $($Request.path) [$(Format-Headers $Request.headers)] $([string]$Request.body)" }
        function Format-Sent($Scripted) { return (@($Scripted.Sent | ForEach-Object { "$($_.method) $($_.path)" }) -join ', ') }
        function Get-Slept { return (@($script:Sleeps) -join ',') }
        $identity = $ids.identities.w0
        $identityPath = Get-VLiteS8ArmExactPath $identity
        $identityName = $identity.Substring($identity.LastIndexOf('/') + 1)
        $identityDoc = '{"id":"' + $identity + '","name":"' + $identityName + '","properties":{"principalId":"' + (New-VLiteS8Guid 'throttle-principal') +
            '","clientId":"' + (New-VLiteS8Guid 'throttle-client') + '"}}'
        $createBody = '{"location":"westus2","tags":{}}'
        # go-2's create-id-gw answer (run 924665f42d3a): its code, "429", is no ARM error code, so a refusal names none.
        $throttleBody = '{"error":{"code":"429","message":"Request is temporarily throttled because tenant 72f988bf-86f1-41af-91ab-2d7cd011db47 has issued too many requests. Retry after 3 seconds."}}'
        $absentBody = ConvertTo-ErrorBody 'ResourceNotFound'
        $unavailableBody = ConvertTo-ErrorBody 'ServiceUnavailable'
        $tooManyBody = ConvertTo-ErrorBody 'TooManyRequests'
        $registry = $ids.registry
        $registryPath = Get-VLiteS8ArmExactPath $registry
        $operation = "https://management.azure.com/subscriptions/$subscription/providers/Microsoft.ContainerRegistry/locations/westus2/operationResults/m8?api-version=2023-07-01"
        $operationPath = $operation.Substring($script:VLiteS8ArmHost.Length)

        # TransportRecord: the transport's own record, entry by entry, answered locally: no request, and only the action field.
        $s = New-Scripted @()
        $t = New-ThrottleTransport $s
        $refusal = Get-Refusal { $script:ThrottleRead = @(& $t @{ action = 'TransportRecord' }) }
        Check ($refusal -ceq '' -and @($script:ThrottleRead).Count -eq 0 -and $s.Sent.Count -eq 0) "TransportRecord: a fresh transport's record is not empty, or reading it sent a request (refusal '$refusal'; sent $($s.Sent.Count))"
        $refusal = Get-Refusal { & $t @{ action = 'TransportRecord'; extra = 1 } }
        Check ($refusal -ceq 's8_arm_refused: campaign request fields') "TransportRecord: a request with another field was not refused (refusal '$refusal')"

        # R-429 1: a create answered 429 (Retry-After 3) once, then 201. It waits the 3 seconds, records the attempt first,
        # then sends the identical PUT (method, path, If-None-Match: * and the body), and settles by its readback.
        $script:ThrottleAtResend = 'never'
        $s = New-Scripted @(
            (New-Step 'PUT' $identityPath 429 $throttleBody @{ 'Retry-After' = '3' }),
            (New-Step 'PUT' $identityPath 201 $identityDoc $null { $script:ThrottleAtResend = "record $(@(& $script:ThrottleT @{ action = 'TransportRecord' }).Count), slept '$(@($script:Sleeps) -join ',')'" }),
            (New-Step 'GET' $identityPath 200 $identityDoc))
        $t = New-ThrottleTransport $s
        $script:ThrottleT = $t
        $script:Sleeps.Clear()
        $refusal = Get-Refusal { $script:ThrottleRead = & $t @{ action = 'CreateExact'; id = $identity; body = $createBody } }
        Check ($refusal -ceq '' -and $script:ThrottleRead.status -ceq 'Present' -and $script:ThrottleRead.settled -eq $true) "R-429 1: a create answered 429, then 201, did not settle Present (refusal '$refusal'; sent $(Format-Sent $s))"
        Check ($s.Sent.Count -eq 3 -and (Format-Request $s.Sent[0]) -ceq "PUT $identityPath [If-None-Match=*] $createBody" -and
            (Format-Request $s.Sent[1]) -ceq (Format-Request $s.Sent[0])) "R-429 1: the re-send was not the identical PUT (If-None-Match: *, the same body): $(@($s.Sent | ForEach-Object { Format-Request $_ }) -join ' || ')"
        Check ((Get-Slept) -ceq '3') "R-429 1: the re-send did not wait the 3 seconds its Retry-After names (slept '$(Get-Slept)')"
        Check ((Format-Record $t) -ceq "resent PUT $identityPath status=429 attempt=1 retryAfter=3 wait=3") "R-429 1: the transport record is '$(Format-Record $t)'"
        Check ($script:ThrottleAtResend -ceq "record 1, slept '3'") "R-429 1: when the re-send left: $script:ThrottleAtResend"
        $entries = @(Get-Record $t)
        Check ($entries.Count -eq 1 -and (Get-VLiteS8SortedKeys $entries[0]) -ceq 'attempt,kind,method,path,retryAfter,status,wait') "R-429 1: a record entry's fields are '$(if ($entries.Count) { Get-VLiteS8SortedKeys $entries[0] })'"
        if ($entries.Count) { $entries[0].wait = 999 }
        Check ((Format-Record $t) -ceq "resent PUT $identityPath status=429 attempt=1 retryAfter=3 wait=3") "R-429 1: an answered record entry is the record itself: '$(Format-Record $t)'"

        # R-429 2: answered 429 every time, a create is sent 7 times (6 re-sends), then refuses exactly as before; the waits
        # stay within 300 seconds. At 60 seconds a wait, the 300-second budget stops it after 5 re-sends.
        foreach ($case in @(@('3', 7, '3,3,3,3,3,3', '1,2,3,4,5,6'), @('60', 6, '60,60,60,60,60', '1,2,3,4,5'))) {
            $s = New-Scripted @(for ($i = 0; $i -lt 7; $i++) { New-Step 'PUT' $identityPath 429 $throttleBody @{ 'Retry-After' = $case[0] } })
            $t = New-ThrottleTransport $s
            $script:Sleeps.Clear()
            $refusal = Get-Refusal { & $t @{ action = 'CreateExact'; id = $identity; body = $createBody } }
            $total = 0
            foreach ($slept in $script:Sleeps) { $total += $slept }
            $identical = @($s.Sent | ForEach-Object { Format-Request $_ } | Select-Object -Unique).Count -eq 1
            Check ($refusal.StartsWith('CreateExact failed: HTTP 429', [StringComparison]::Ordinal) -and $s.Sent.Count -eq $case[1] -and $identical) "R-429 2: a create answered 429 throughout, Retry-After $($case[0]), was not sent $($case[1]) times, identically, then refused as before (refusal '$refusal'; sent $($s.Sent.Count))"
            Check ((Get-Slept) -ceq $case[2] -and $total -le 300) "R-429 2: Retry-After $($case[0]) throughout waited '$(Get-Slept)', not '$($case[2])' (at most 300 s)"
            Check ((@(Get-Record $t | ForEach-Object { $_.attempt }) -join ',') -ceq $case[3]) "R-429 2: Retry-After $($case[0]) throughout recorded '$(Format-Record $t)'"
        }

        # R-429 3: the wait is the Retry-After, as an operation poll reads it: 10 seconds when absent or invalid, at most 60,
        # at least 1, and an HTTP-date's seconds from now.
        $date = [DateTimeOffset]::UtcNow.AddSeconds(40).ToString('r', [Globalization.CultureInfo]::InvariantCulture)
        foreach ($case in @(@($null, '10', 'absent'), @('120', '60', '120'), @('soon', '10', 'invalid'), @('0', '1', '0'), @($date, 'date', 'an HTTP-date 40 s ahead'))) {
            $headers = @{}
            if ($null -ne $case[0]) { $headers['Retry-After'] = $case[0] }
            $s = New-Scripted @((New-Step 'PUT' $identityPath 429 $throttleBody $headers), (New-Step 'PUT' $identityPath 201 $identityDoc), (New-Step 'GET' $identityPath 200 $identityDoc))
            $t = New-ThrottleTransport $s
            $script:Sleeps.Clear()
            $refusal = Get-Refusal { & $t @{ action = 'CreateExact'; id = $identity; body = $createBody } }
            $slept = Get-Slept
            if ($case[1] -ceq 'date') { $waited = $slept -cmatch '\A(?:3[5-9]|40)\z'; $want = '35 to 40' } else { $waited = $slept -ceq $case[1]; $want = $case[1] }
            $entries = @(Get-Record $t)
            Check ($refusal -ceq '' -and $waited -and $s.Sent.Count -eq 3 -and $entries.Count -eq 1 -and [string]$entries[0].wait -ceq $slept -and
                [string]::Equals([string]$entries[0].retryAfter, [string]$case[0], [StringComparison]::Ordinal)) "R-429 3: Retry-After $($case[2]) waited '$slept', not $want, or was not recorded (refusal '$refusal'; record $(Format-Record $t))"
        }

        # R-429 4: a GET, a DELETE (its If-Match kept), a job's start POST, a revision action's POST, a probe's PUT (its
        # If-Match and the creation's bytes kept) and an operation poll, each answered 429 then its answer, are sent again.
        $s = New-Scripted @((New-Step 'GET' $identityPath 429 $throttleBody @{ 'Retry-After' = '2' }), (New-Step 'GET' $identityPath 200 $identityDoc))
        $t = New-ThrottleTransport $s
        $script:Sleeps.Clear()
        $refusal = Get-Refusal { $script:ThrottleRead = & $t @{ action = 'GetExact'; id = $identity } }
        Check ($refusal -ceq '' -and $script:ThrottleRead.status -ceq 'Present' -and $s.Sent.Count -eq 2 -and (Format-Request $s.Sent[1]) -ceq (Format-Request $s.Sent[0]) -and
            (Get-Slept) -ceq '2' -and (Format-Record $t) -ceq "resent GET $identityPath status=429 attempt=1 retryAfter=2 wait=2") "R-429 4: a GET answered 429, then 200, was not sent again after 2 s and recorded (refusal '$refusal'; sent $(Format-Sent $s); slept '$(Get-Slept)'; record $(Format-Record $t))"
        $s = New-Scripted @((New-Step 'DELETE' $identityPath 429 $throttleBody @{ 'Retry-After' = '2' }), (New-Step 'DELETE' $identityPath 200), (New-Step 'GET' $identityPath 404 $absentBody))
        $t = New-ThrottleTransport $s
        $script:Sleeps.Clear()
        $refusal = Get-Refusal { $script:ThrottleRead = & $t @{ action = 'DeleteExact'; id = $identity; etag = '"fixture-etag"' } }
        Check ($refusal -ceq '' -and $script:ThrottleRead.status -ceq 'Absent' -and $s.Sent.Count -eq 3 -and (Format-Request $s.Sent[0]) -ceq "DELETE $identityPath [If-Match=`"fixture-etag`"] " -and
            (Format-Request $s.Sent[1]) -ceq (Format-Request $s.Sent[0]) -and (Get-Slept) -ceq '2' -and
            (Format-Record $t) -ceq "resent DELETE $identityPath status=429 attempt=1 retryAfter=2 wait=2") "R-429 4: a DELETE answered 429, then 200, was not sent again identically (If-Match) after 2 s and recorded (refusal '$refusal'; $(@($s.Sent | ForEach-Object { Format-Request $_ }) -join ' || '); slept '$(Get-Slept)'; record $(Format-Record $t))"
        $startPath = Get-VLiteS8ArmJobPath $ids.job 'start'
        $s = New-Scripted @((New-Step 'POST' $startPath 429 $throttleBody @{ 'Retry-After' = '2' }), (New-Step 'POST' $startPath 202),
            (New-Step 'GET' (Get-VLiteS8ArmJobPath $ids.job 'executions') 200 ('{"value":[{"name":"vha-s8-' + $runId + '-job-abc1234","properties":{"status":"Running"}}]}')))
        $t = New-ThrottleTransport $s
        $script:Sleeps.Clear()
        $refusal = Get-Refusal { $script:ThrottleRead = & $t @{ action = 'StartJob'; id = $ids.job } }
        Check ($refusal -ceq '' -and @($script:ThrottleRead.executions).Count -eq 1 -and $s.Sent.Count -eq 3 -and (Format-Request $s.Sent[0]) -ceq "POST $startPath [] " -and
            (Format-Request $s.Sent[1]) -ceq (Format-Request $s.Sent[0]) -and (Get-Slept) -ceq '2' -and
            (Format-Record $t) -ceq "resent POST $startPath status=429 attempt=1 retryAfter=2 wait=2") "R-429 4: a job start answered 429, then 202, was not sent again after 2 s and recorded (refusal '$refusal'; sent $(Format-Sent $s); slept '$(Get-Slept)'; record $(Format-Record $t))"
        $w0 = $ids.apps.w0
        $revision = $w0.Substring($w0.LastIndexOf('/') + 1) + '--abc1'
        $revisionPath = Get-VLiteS8ArmRevisionPath $w0 $revision 'restart'
        $s = New-Scripted @((New-Step 'POST' $revisionPath 429 $throttleBody @{ 'Retry-After' = '2' }), (New-Step 'POST' $revisionPath 200))
        $t = New-ThrottleTransport $s @($w0)
        $script:Sleeps.Clear()
        $refusal = Get-Refusal { $script:ThrottleRead = & $t @{ action = 'RevisionAction'; id = $w0; revision = $revision; verb = 'restart' } }
        Check ($refusal -ceq '' -and $script:ThrottleRead.status -eq 200 -and $s.Sent.Count -eq 2 -and (Format-Request $s.Sent[0]) -ceq "POST $revisionPath [] " -and
            (Format-Request $s.Sent[1]) -ceq (Format-Request $s.Sent[0]) -and (Get-Slept) -ceq '2') "R-429 4: a revision action answered 429, then 200, was not sent again after 2 s (refusal '$refusal'; sent $(Format-Sent $s); slept '$(Get-Slept)')"
        $probeBody = New-ProbeCreation $identity 'create-id-w0'
        $mismatch = '"vlite-s8-probe-mismatch"'
        $s = New-Scripted @((New-Step 'PUT' $identityPath 201 $identityDoc), (New-Step 'GET' $identityPath 200 $identityDoc),
            (New-Step 'PUT' $identityPath 429 $throttleBody @{ 'Retry-After' = '2' }), (New-Step 'PUT' $identityPath 412 (ConvertTo-ErrorBody 'PreconditionFailed')))
        $t = New-ThrottleTransport $s
        $refusal = Get-Refusal { $null = & $t @{ action = 'CreateExact'; id = $identity; body = $probeBody } }
        $script:Sleeps.Clear()
        if ($refusal -ceq '') { $refusal = Get-Refusal { $script:ThrottleRead = & $t (New-ProbePut $identity 'create-id-w0' 'If-Match' $mismatch) } }
        Check ($refusal -ceq '' -and $script:ThrottleRead.status -eq 412 -and $s.Sent.Count -eq 4 -and (Format-Request $s.Sent[2]) -ceq "PUT $identityPath [If-Match=$mismatch] $probeBody" -and
            (Format-Request $s.Sent[3]) -ceq (Format-Request $s.Sent[2]) -and (Get-Slept) -ceq '2') "R-429 4: a probe PUT answered 429, then 412, was not sent again identically (If-Match, the creation's bytes) after 2 s (refusal '$refusal'; sent $(Format-Sent $s); slept '$(Get-Slept)')"
        $s = New-Scripted @((New-Step 'DELETE' $registryPath 202 '' @{ Location = $operation; 'Retry-After' = '1' }), (New-Step 'GET' $operationPath 429 $throttleBody @{ 'Retry-After' = '2' }),
            (New-Step 'GET' $operationPath 200), (New-Step 'GET' $registryPath 404 $absentBody))
        $t = New-ThrottleTransport $s
        $script:Sleeps.Clear()
        $refusal = Get-Refusal { $script:ThrottleRead = & $t @{ action = 'DeleteExact'; id = $registry } }
        Check ($refusal -ceq '' -and $script:ThrottleRead.status -ceq 'Absent' -and $s.Sent.Count -eq 4 -and (Format-Request $s.Sent[2]) -ceq (Format-Request $s.Sent[1]) -and
            (Get-Slept) -ceq '1,2' -and (Format-Record $t) -ceq "resent GET $operationPath status=429 attempt=1 retryAfter=2 wait=2") "R-429 4: an operation poll answered 429, then 200, was not polled again after 2 s and recorded (refusal '$refusal'; sent $(Format-Sent $s); slept '$(Get-Slept)'; record $(Format-Record $t))"
        # Past the bound, a poll's last 429 is read again at the poll interval (M9), within the poll's own deadline, and is
        # never the operation's failure (even reconciling): 7 sends, then the next poll's 200 settles it.
        $s = New-Scripted (@(for ($i = 0; $i -lt 7; $i++) { New-Step 'GET' $operationPath 429 $throttleBody @{ 'Retry-After' = '1' } }) +
            @((New-Step 'GET' $operationPath 200), (New-Step 'GET' $registryPath 404 $absentBody)))
        $t = New-ThrottleTransport $s
        $script:Sleeps.Clear()
        $refusal = Get-Refusal { $script:ThrottleRead = & $t @{ action = 'GetExact'; id = $registry; operationUrl = $operation; operationKind = 'Location'; reconcile = $true } }
        Check ($refusal -ceq '' -and $script:ThrottleRead.status -ceq 'Absent' -and $script:ThrottleRead.operationOutcome -ceq 'Succeeded' -and $s.Sent.Count -eq 9 -and
            (Get-Slept) -ceq '1,1,1,1,1,1,1,1') "R-429 4: a reconciling poll answered 429 past the bound did not poll again at the interval and settle (refusal '$refusal'; sent $($s.Sent.Count); slept '$(Get-Slept)')"

        # R-429 5 (M9): a write is sent again on a 429 only: never on a 408 or a 5xx, whatever their Retry-After. It refuses
        # as before, for its readback or cleanup to resolve. A GET's answers are M9's (M9 2 and M9 7).
        foreach ($status in 408, 500, 503) {
            $s = New-Scripted @((New-Step 'PUT' $identityPath $status $throttleBody @{ 'Retry-After' = '3' }))
            $t = New-ThrottleTransport $s
            $script:Sleeps.Clear()
            $refusal = Get-Refusal { & $t @{ action = 'CreateExact'; id = $identity; body = $createBody } }
            Check ($refusal.StartsWith("CreateExact failed: HTTP $status", [StringComparison]::Ordinal) -and $s.Sent.Count -eq 1 -and (Get-Slept) -ceq '' -and (Format-Record $t) -ceq '') "R-429 5: a create answered $status was sent again or waited (refusal '$refusal'; sent $($s.Sent.Count); slept '$(Get-Slept)'; record $(Format-Record $t))"
        }

        # R-429 6: a conditional create answered 412 after a re-send is a failure, as without one: the first send is not
        # assumed to have been applied.
        $s = New-Scripted @((New-Step 'PUT' $identityPath 429 $throttleBody @{ 'Retry-After' = '3' }), (New-Step 'PUT' $identityPath 412 (ConvertTo-ErrorBody 'PreconditionFailed')))
        $t = New-ThrottleTransport $s
        $script:Sleeps.Clear()
        $refusal = Get-Refusal { & $t @{ action = 'CreateExact'; id = $identity; body = $createBody } }
        Check ($refusal -ceq 'CreateExact failed: HTTP 412 PreconditionFailed' -and $s.Sent.Count -eq 2 -and (Format-Request $s.Sent[1]) -ceq (Format-Request $s.Sent[0]) -and
            (Get-Slept) -ceq '3' -and (Format-Record $t) -ceq "resent PUT $identityPath status=429 attempt=1 retryAfter=3 wait=3") "R-429 6: a create answered 412 after a re-send did not refuse as before (refusal '$refusal'; sent $(Format-Sent $s); slept '$(Get-Slept)'; record $(Format-Record $t))"

        # M9 1: go-2's s8-data container (run 3811aab4ccce): a create answered 201, then its readback 503, then 200. The read
        # is sent again after the default 10 seconds (no Retry-After), recorded with its status, and the create settles.
        $s = New-Scripted @((New-Step 'PUT' $identityPath 201 $identityDoc), (New-Step 'GET' $identityPath 503 $unavailableBody), (New-Step 'GET' $identityPath 200 $identityDoc))
        $t = New-ThrottleTransport $s
        $script:Sleeps.Clear()
        $refusal = Get-Refusal { $script:ThrottleRead = & $t @{ action = 'CreateExact'; id = $identity; body = $createBody } }
        Check ($refusal -ceq '' -and $script:ThrottleRead.status -ceq 'Present' -and $script:ThrottleRead.settled -eq $true -and $s.Sent.Count -eq 3 -and
            (Format-Request $s.Sent[2]) -ceq (Format-Request $s.Sent[1]) -and (Get-Slept) -ceq '10' -and
            (Format-Record $t) -ceq "resent GET $identityPath status=503 attempt=1 retryAfter= wait=10") "M9 1: a create answered 201, then a readback 503, then 200, was not confirmed by its readback sent again (refusal '$refusal'; sent $(Format-Sent $s); slept '$(Get-Slept)'; record $(Format-Record $t))"

        # M9 2: a GET answered 503 every time is sent 7 times (6 re-sends), identically, and the caller reads that 503 as before.
        $s = New-Scripted @(for ($i = 0; $i -lt 7; $i++) { New-Step 'GET' $identityPath 503 $unavailableBody @{ 'Retry-After' = '2' } })
        $t = New-ThrottleTransport $s
        $script:Sleeps.Clear()
        $refusal = Get-Refusal { & $t @{ action = 'GetExact'; id = $identity } }
        $identical = @($s.Sent | ForEach-Object { Format-Request $_ } | Select-Object -Unique).Count -eq 1
        Check ($refusal -ceq 'GetExact failed: HTTP 503 ServiceUnavailable' -and $s.Sent.Count -eq 7 -and $identical -and (Get-Slept) -ceq '2,2,2,2,2,2' -and
            (@(Get-Record $t | ForEach-Object { "$($_.status)/$($_.attempt)" }) -join ',') -ceq '503/1,503/2,503/3,503/4,503/5,503/6') "M9 2: a GET answered 503 throughout was not sent 7 times, identically, then refused with that 503 (refusal '$refusal'; sent $($s.Sent.Count); slept '$(Get-Slept)'; record $(Format-Record $t))"

        # M9 3: a write answered 5xx is never sent again (R-429 5 for a create): a DELETE answered 503 and a job start answered
        # 502 are each sent once and refuse as before, Unknown for their readback or cleanup to resolve.
        $s = New-Scripted @((New-Step 'DELETE' $identityPath 503 $unavailableBody @{ 'Retry-After' = '2' }))
        $t = New-ThrottleTransport $s
        $script:Sleeps.Clear()
        $refusal = Get-Refusal { & $t @{ action = 'DeleteExact'; id = $identity } }
        Check ($refusal -ceq 'DeleteExact failed: HTTP 503 ServiceUnavailable' -and $s.Sent.Count -eq 1 -and (Get-Slept) -ceq '' -and (Format-Record $t) -ceq '') "M9 3: a DELETE answered 503 was sent again or waited (refusal '$refusal'; sent $($s.Sent.Count); slept '$(Get-Slept)'; record $(Format-Record $t))"
        $s = New-Scripted @((New-Step 'POST' $startPath 502 (ConvertTo-ErrorBody 'BadGateway')))
        $t = New-ThrottleTransport $s
        $script:Sleeps.Clear()
        $refusal = Get-Refusal { & $t @{ action = 'StartJob'; id = $ids.job } }
        Check ($refusal -ceq 'StartJob failed: HTTP 502 BadGateway' -and $s.Sent.Count -eq 1 -and (Get-Slept) -ceq '' -and (Format-Record $t) -ceq '') "M9 3: a job start answered 502 was sent again or waited (refusal '$refusal'; sent $($s.Sent.Count); slept '$(Get-Slept)'; record $(Format-Record $t))"

        # M9 4: an operation poll answered 502, then Succeeded: the poll's GET is sent again inside that poll, and the delete
        # settles Absent.
        $s = New-Scripted @((New-Step 'DELETE' $registryPath 202 '' @{ Location = $operation; 'Retry-After' = '1' }), (New-Step 'GET' $operationPath 502 (ConvertTo-ErrorBody 'BadGateway')),
            (New-Step 'GET' $operationPath 200), (New-Step 'GET' $registryPath 404 $absentBody))
        $t = New-ThrottleTransport $s
        $script:Sleeps.Clear()
        $refusal = Get-Refusal { $script:ThrottleRead = & $t @{ action = 'DeleteExact'; id = $registry } }
        Check ($refusal -ceq '' -and $script:ThrottleRead.status -ceq 'Absent' -and $s.Sent.Count -eq 4 -and (Format-Request $s.Sent[2]) -ceq (Format-Request $s.Sent[1]) -and
            (Get-Slept) -ceq '1,10' -and (Format-Record $t) -ceq "resent GET $operationPath status=502 attempt=1 retryAfter= wait=10") "M9 4: an operation poll answered 502, then Succeeded, did not poll again and settle (refusal '$refusal'; sent $(Format-Sent $s); slept '$(Get-Slept)'; record $(Format-Record $t))"

        # M9 5: one budget per request, whatever the cause: 429s and 503s on one GET are 6 re-sends in all, and their waits
        # one 300-second budget (at 60 seconds a wait, 5 re-sends). The answers past the bound are never read.
        $alternate = @(for ($i = 0; $i -lt 64; $i++) { if ($i % 2 -eq 0) { , @(429, $tooManyBody) } else { , @(503, $unavailableBody) } })
        foreach ($case in @(@('2', 7, 'GetExact failed: HTTP 429 TooManyRequests', '2,2,2,2,2,2', '429/1,503/2,429/3,503/4,429/5,503/6'),
                @('60', 6, 'GetExact failed: HTTP 503 ServiceUnavailable', '60,60,60,60,60', '429/1,503/2,429/3,503/4,429/5'))) {
            $after = $case[0]
            $s = New-Scripted @(foreach ($answer in $alternate) { New-Step 'GET' $identityPath $answer[0] $answer[1] @{ 'Retry-After' = $after } })
            $t = New-ThrottleTransport $s
            $script:Sleeps.Clear()
            $refusal = Get-Refusal { & $t @{ action = 'GetExact'; id = $identity } }
            Check ($refusal -ceq $case[2] -and $s.Sent.Count -eq $case[1] -and (Get-Slept) -ceq $case[3] -and
                (@(Get-Record $t | ForEach-Object { "$($_.status)/$($_.attempt)" }) -join ',') -ceq $case[4]) "M9 5: 429 and 503 alternating, Retry-After $after, did not share one budget of 6 re-sends and 300 seconds (refusal '$refusal'; sent $($s.Sent.Count); slept '$(Get-Slept)'; record $(Format-Record $t))"
        }

        # M9 6: each of M9's answers on a GET is sent again: a 408, 500, 502 and 504, then 200, read Present after one re-send.
        foreach ($status in 408, 500, 502, 504) {
            $s = New-Scripted @((New-Step 'GET' $identityPath $status '' @{ 'Retry-After' = '3' }), (New-Step 'GET' $identityPath 200 $identityDoc))
            $t = New-ThrottleTransport $s
            $script:Sleeps.Clear()
            $refusal = Get-Refusal { $script:ThrottleRead = & $t @{ action = 'GetExact'; id = $identity } }
            Check ($refusal -ceq '' -and $script:ThrottleRead.status -ceq 'Present' -and $s.Sent.Count -eq 2 -and (Get-Slept) -ceq '3' -and
                (Format-Record $t) -ceq "resent GET $identityPath status=$status attempt=1 retryAfter=3 wait=3") "M9 6: a GET answered $status, then 200, was not sent again and read (refusal '$refusal'; sent $($s.Sent.Count); slept '$(Get-Slept)'; record $(Format-Record $t))"
        }

        # M9 7: any other answer to a GET is read at once as before: a 400, 409, 501 and 505 are sent once.
        foreach ($status in 400, 409, 501, 505) {
            $s = New-Scripted @((New-Step 'GET' $identityPath $status '' @{ 'Retry-After' = '3' }))
            $t = New-ThrottleTransport $s
            $script:Sleeps.Clear()
            $refusal = Get-Refusal { & $t @{ action = 'GetExact'; id = $identity } }
            Check ($refusal -ceq "GetExact failed: HTTP $status " -and $s.Sent.Count -eq 1 -and (Get-Slept) -ceq '' -and (Format-Record $t) -ceq '') "M9 7: a GET answered $status was sent again or waited (refusal '$refusal'; sent $($s.Sent.Count); slept '$(Get-Slept)'; record $(Format-Record $t))"
        }

        # M9 8: a poll whose transient answers outlast its own deadline (3 seconds, polled each second) refuses as a poll past
        # its deadline does: three polls of 7 sends each, and never a poll failure.
        $s = New-Scripted @(for ($i = 0; $i -lt 64; $i++) { New-Step 'GET' $operationPath 503 $unavailableBody @{ 'Retry-After' = '1' } })
        $t = New-ThrottleTransport $s
        $script:Sleeps.Clear()
        $refusal = Get-Refusal { & $t @{ action = 'GetExact'; id = $registry; operationUrl = $operation; operationKind = 'Location' } }
        Check ($refusal -ceq 'ARM operation not settled before the deadline' -and $s.Sent.Count -eq 21 -and @($script:Sleeps).Count -eq 21) "M9 8: a poll answered 503 throughout did not end at its own deadline after three polls of 7 sends (refusal '$refusal'; sent $($s.Sent.Count); slept '$(Get-Slept)')"

        # M9 9 (B): a GET with no answer is sent again as a 503 is, after the default 10 seconds, recorded with its class:
        # the body past its deadline, an HttpRequestException (also as a .NET call's inner error), an IOException and an
        # OperationCanceledException (a timeout's TaskCanceledException derives from it).
        $wrapped = [Management.Automation.MethodInvocationException]::new('Exception calling "GetResult" with "0" argument(s): "fixture"', [Net.Http.HttpRequestException]::new('fixture: the connection was reset'))
        foreach ($case in @(@('the body deadline', $script:VLiteS8BodyDeadlineError, 'body deadline'), @('an HttpRequestException', [Net.Http.HttpRequestException]::new('fixture: no route'), 'HttpRequestException'),
                @('a .NET call''s inner HttpRequestException', $wrapped, 'HttpRequestException'), @('an IOException', [IO.IOException]::new('fixture: the connection dropped'), 'IOException'),
                @('a TaskCanceledException', [Threading.Tasks.TaskCanceledException]::new('fixture: the request timed out'), 'OperationCanceledException'))) {
            $s = New-Scripted @((New-Step 'GET' $identityPath 0 '' $null $null $case[1]), (New-Step 'GET' $identityPath 200 $identityDoc))
            $t = New-ThrottleTransport $s
            $script:Sleeps.Clear()
            $refusal = Get-Refusal { $script:ThrottleRead = & $t @{ action = 'GetExact'; id = $identity } }
            Check ($refusal -ceq '' -and $script:ThrottleRead.status -ceq 'Present' -and $s.Sent.Count -eq 2 -and (Format-Request $s.Sent[1]) -ceq (Format-Request $s.Sent[0]) -and
                (Get-Slept) -ceq '10' -and (Format-Record $t) -ceq "no-answer GET $identityPath status=$($case[2]) attempt=1 retryAfter= wait=10") "M9 9: a GET with no answer ($($case[0])), then 200, was not sent again and recorded with its class (refusal '$refusal'; sent $($s.Sent.Count); slept '$(Get-Slept)'; record $(Format-Record $t))"
        }
        # Any other failure is no answer of these classes, and is never sent again: a file that didn't load (an I/O type),
        # also with the deadline's text (F1: a load failure is decided first, whatever its text), the deadline's text in
        # another case (it is compared ordinally), the go's or a gate's refusal, and an unclassified error. A write with no
        # answer stays Unknown, sent once.
        foreach ($case in @(@('a file that didn''t load', [IO.FileNotFoundException]::new('fixture: no such assembly')),
                @('an assembly that didn''t load, with the deadline''s text', [IO.FileLoadException]::new($script:VLiteS8BodyDeadlineError)),
                @('the deadline''s text in another case', 'Response body not read before its deadline'), @('a gate''s refusal', 's8_arm_refused: fixture gate'),
                @('an unclassified error', [InvalidOperationException]::new('fixture: unclassified')))) {
            $s = New-Scripted @((New-Step 'GET' $identityPath 0 '' $null $null $case[1]), (New-Step 'GET' $identityPath 200 $identityDoc))
            $t = New-ThrottleTransport $s
            $script:Sleeps.Clear()
            $refusal = Get-Refusal { & $t @{ action = 'GetExact'; id = $identity } }
            $message = if ($case[1] -is [Exception]) { $case[1].Message } else { $case[1] }
            Check ($refusal -ceq $message -and $s.Sent.Count -eq 1 -and (Get-Slept) -ceq '' -and (Format-Record $t) -ceq '') "M9 9: a GET that failed with $($case[0]) was sent again (refusal '$refusal'; sent $($s.Sent.Count); slept '$(Get-Slept)'; record $(Format-Record $t))"
        }
        $s = New-Scripted @((New-Step 'PUT' $identityPath 0 '' $null $null ([Net.Http.HttpRequestException]::new('fixture: the connection was reset'))), (New-Step 'PUT' $identityPath 201 $identityDoc))
        $t = New-ThrottleTransport $s
        $script:Sleeps.Clear()
        $refusal = Get-Refusal { & $t @{ action = 'CreateExact'; id = $identity; body = $createBody } }
        Check ($refusal -ceq 'fixture: the connection was reset' -and $s.Sent.Count -eq 1 -and (Get-Slept) -ceq '' -and (Format-Record $t) -ceq '') "M9 9: a PUT with no answer was sent again (refusal '$refusal'; sent $($s.Sent.Count); slept '$(Get-Slept)'; record $(Format-Record $t))"
        # The budget (the coordinator's (B)): a GET that never answers, each exchange taking 100 seconds by the transport's
        # clock, spends 100 + 10 + 100 + 10 + 100 seconds: the third exchange takes it past 300, so it stops there, after 3
        # sends and 2 waits, and the caller reads the last failure. Without the exchanges' time it would send 7 times.
        $s = New-Scripted @(for ($i = 0; $i -lt 7; $i++) { New-Step 'GET' $identityPath 0 '' $null { $script:FakeNow += 100 } ([IO.IOException]::new('fixture: no answer')) })
        $t = New-ThrottleTransport $s
        $script:Sleeps.Clear()
        $refusal = Get-Refusal { & $t @{ action = 'GetExact'; id = $identity } }
        Check ($refusal -ceq 'fixture: no answer' -and $s.Sent.Count -eq 3 -and (Get-Slept) -ceq '10,10' -and
            (@(Get-Record $t | ForEach-Object { "$($_.kind)/$($_.status)/$($_.attempt)" }) -join ',') -ceq 'no-answer/IOException/1,no-answer/IOException/2') "M9 9: a GET that never answers, 100 seconds an exchange, did not stop when its budget was spent, after 3 sends (refusal '$refusal'; sent $($s.Sent.Count); slept '$(Get-Slept)'; record $(Format-Record $t))"
        # An operation poll whose GETs have no answer past the sender's bound reads again at the poll interval, as ruling 5
        # made a body past its deadline: 7 failed sends, then the next poll's 200 settles the delete.
        $s = New-Scripted (@((New-Step 'DELETE' $registryPath 202 '' @{ Location = $operation; 'Retry-After' = '1' })) +
            @(for ($i = 0; $i -lt 7; $i++) { New-Step 'GET' $operationPath 0 '' $null $null ([Net.Http.HttpRequestException]::new('fixture: no route')) }) +
            @((New-Step 'GET' $operationPath 200), (New-Step 'GET' $registryPath 404 $absentBody)))
        $t = New-ThrottleTransport $s
        $script:Sleeps.Clear()
        $refusal = Get-Refusal { $script:ThrottleRead = & $t @{ action = 'DeleteExact'; id = $registry } }
        Check ($refusal -ceq '' -and $script:ThrottleRead.status -ceq 'Absent' -and $s.Sent.Count -eq 10 -and (Get-Slept) -ceq '1,10,10,10,10,10,10,1') "M9 9: an operation poll whose GETs had no answer past the bound did not poll again and settle (refusal '$refusal'; sent $(Format-Sent $s); slept '$(Get-Slept)')"

        # M8 1: go-2's first cleanup: a registry delete accepted with 202 and a Location, the Location answering 200, then a
        # 404 with no error code, then ResourceNotFound. Inside the settle wait the codeless 404 is read again, recorded, and
        # the coded one settles Absent. So do a cleanup reconciliation's GET after its Location poll and a settle readback.
        $s = New-Scripted @((New-Step 'DELETE' $registryPath 202 '' @{ Location = $operation; 'Retry-After' = '1' }), (New-Step 'GET' $operationPath 200),
            (New-Step 'GET' $registryPath 404 ''), (New-Step 'GET' $registryPath 404 $absentBody))
        $t = New-ThrottleTransport $s
        $script:Sleeps.Clear()
        $refusal = Get-Refusal { $script:ThrottleRead = & $t @{ action = 'DeleteExact'; id = $registry } }
        Check ($refusal -ceq '' -and $script:ThrottleRead.status -ceq 'Absent' -and $script:ThrottleRead.settled -eq $true -and $s.Sent.Count -eq 4 -and (Get-Slept) -ceq '1,1') "M8 1: a delete whose Location answered 200, then a 404 with no code, then ResourceNotFound, did not settle Absent on the coded one (refusal '$refusal'; sent $(Format-Sent $s); slept '$(Get-Slept)')"
        Check ((Format-Record $t) -ceq "codeless-404 GET $registryPath status=404 attempt=1 retryAfter= wait=") "M8 1: the delete's transport record is '$(Format-Record $t)'"
        $s = New-Scripted @((New-Step 'GET' $operationPath 200), (New-Step 'GET' $registryPath 404 ''), (New-Step 'GET' $registryPath 404 $absentBody))
        $t = New-ThrottleTransport $s
        $script:Sleeps.Clear()
        $refusal = Get-Refusal { $script:ThrottleRead = & $t @{ action = 'GetExact'; id = $registry; operationUrl = $operation; operationKind = 'Location'; reconcile = $true } }
        Check ($refusal -ceq '' -and $script:ThrottleRead.status -ceq 'Absent' -and $script:ThrottleRead.settled -eq $true -and $script:ThrottleRead.operationOutcome -ceq 'Succeeded' -and
            $s.Sent.Count -eq 3 -and (Get-Slept) -ceq '1,1' -and (Format-Record $t) -ceq "codeless-404 GET $registryPath status=404 attempt=1 retryAfter= wait=") "M8 1: a reconciliation's GET after its Location answered 200 did not read a codeless 404 again and settle Absent (refusal '$refusal'; sent $(Format-Sent $s); slept '$(Get-Slept)'; record $(Format-Record $t))"
        $s = New-Scripted @((New-Step 'GET' $registryPath 404 ''), (New-Step 'GET' $registryPath 404 $absentBody))
        $t = New-ThrottleTransport $s
        $script:Sleeps.Clear()
        $refusal = Get-Refusal { $script:ThrottleRead = & $t @{ action = 'GetExact'; id = $registry; settle = $true } }
        Check ($refusal -ceq '' -and $script:ThrottleRead.status -ceq 'Absent' -and $s.Sent.Count -eq 2 -and (Get-Slept) -ceq '1') "M8 1: a settle readback did not read a codeless 404 again and settle Absent (refusal '$refusal'; sent $(Format-Sent $s); slept '$(Get-Slept)')"

        # M8 2: codeless 404s to the end of the wait's own bound (4 reads at a 1-second poll and a 3-second deadline) refuse
        # as before; the coded answer after the bound is never read.
        $codeless = @(for ($i = 0; $i -lt 4; $i++) { New-Step 'GET' $registryPath 404 '' }) + @((New-Step 'GET' $registryPath 404 $absentBody))
        foreach ($case in @(@('a delete''s Absent wait', @((New-Step 'DELETE' $registryPath 200)), @{ action = 'DeleteExact'; id = $registry }, '1,1,1'),
                @('a reconciliation''s GET', @((New-Step 'GET' $operationPath 200)), @{ action = 'GetExact'; id = $registry; operationUrl = $operation; operationKind = 'Location'; reconcile = $true }, '1,1,1,1'))) {
            $s = New-Scripted (@($case[1]) + $codeless)
            $t = New-ThrottleTransport $s
            $script:Sleeps.Clear()
            $request = $case[2]
            $refusal = Get-Refusal { & $t $request }
            $reads = @($s.Sent | Where-Object { $_.path -ceq $registryPath -and $_.method -ceq 'GET' }).Count
            Check ($refusal -ceq 'GetExact 404 is not an absence ()' -and $reads -eq 4 -and (Get-Slept) -ceq $case[3] -and
                (@(Get-Record $t | ForEach-Object { "$($_.kind) $($_.attempt)" }) -join ',') -ceq 'codeless-404 1,codeless-404 2,codeless-404 3,codeless-404 4') "M8 2: $($case[0]) answered only codeless 404s did not read 4 times, then refuse as before (refusal '$refusal'; reads $reads; slept '$(Get-Slept)'; record $(Format-Record $t))"
        }

        # M8 3: outside a settle wait the rule is unchanged: a single GetExact's codeless 404 refuses at once, and in a settle
        # wait a 404 with any other code than an absence's refuses at once too.
        $s = New-Scripted @((New-Step 'GET' $registryPath 404 ''))
        $t = New-ThrottleTransport $s
        $script:Sleeps.Clear()
        $refusal = Get-Refusal { & $t @{ action = 'GetExact'; id = $registry } }
        Check ($refusal -ceq 'GetExact 404 is not an absence ()' -and $s.Sent.Count -eq 1 -and (Get-Slept) -ceq '' -and (Format-Record $t) -ceq '') "M8 3: a single GetExact's codeless 404 did not refuse at once (refusal '$refusal'; sent $($s.Sent.Count); slept '$(Get-Slept)'; record $(Format-Record $t))"
        $s = New-Scripted @((New-Step 'DELETE' $registryPath 200), (New-Step 'GET' $registryPath 404 (ConvertTo-ErrorBody 'ResourceGroupNotFound')))
        $t = New-ThrottleTransport $s
        $script:Sleeps.Clear()
        $refusal = Get-Refusal { & $t @{ action = 'DeleteExact'; id = $registry } }
        Check ($refusal -ceq 'GetExact 404 is not an absence (ResourceGroupNotFound)' -and $s.Sent.Count -eq 2 -and (Get-Slept) -ceq '') "M8 3: a delete's Absent wait answered 404 ResourceGroupNotFound did not refuse at once (refusal '$refusal'; sent $($s.Sent.Count); slept '$(Get-Slept)')"

        # M8 4: a create's Present wait that reads a codeless 404 reads again, and settles on the readback after.
        $s = New-Scripted @((New-Step 'PUT' $identityPath 201 $identityDoc), (New-Step 'GET' $identityPath 404 ''), (New-Step 'GET' $identityPath 200 $identityDoc))
        $t = New-ThrottleTransport $s
        $script:Sleeps.Clear()
        $refusal = Get-Refusal { $script:ThrottleRead = & $t @{ action = 'CreateExact'; id = $identity; body = $createBody } }
        Check ($refusal -ceq '' -and $script:ThrottleRead.status -ceq 'Present' -and $script:ThrottleRead.settled -eq $true -and $s.Sent.Count -eq 3 -and (Get-Slept) -ceq '1' -and
            (Format-Record $t) -ceq "codeless-404 GET $identityPath status=404 attempt=1 retryAfter= wait=") "M8 4: a create's Present wait did not read a codeless 404 again (refusal '$refusal'; sent $(Format-Sent $s); slept '$(Get-Slept)'; record $(Format-Record $t))"

        # CR-R429-2 and M9: C4 reads through the transport's ReadRaw (New-VLiteS8FoundationSend over New-VLiteS8RawReader, as
        # the foundation, the rehearsal and Run's live packets wire it), so its inner source re-sends inside the transport,
        # recorded there, and C4's own states never do. A page answered 503, then 200, is recorded once, as the 200; a 429
        # past the bound is sent 7 times, not 49, and recorded once as the page the scan refuses.
        function New-C4Context($Transport) {
            @{ State = (New-VLiteS8C4State (New-VLiteS8FoundationSend (New-VLiteS8RawReader $Transport))); Publish = { param($Name, $Bytes, $MediaType) 'fixture-revision' }
                artifacts = @{}; refs = @{}; scans = [Collections.Generic.List[object]]::new(); data = @{} }
        }
        $resourcesPath = Get-VLiteS8C4Path 'resources' $script:VLiteS8Root
        $s = New-Scripted @((New-Step 'GET' $resourcesPath 503 $unavailableBody), (New-Step 'GET' $resourcesPath 200 '{"value":[]}'))
        $t = New-ThrottleTransport $s
        $context = New-C4Context $t
        $script:Sleeps.Clear()
        $refusal = Get-Refusal { $null = Read-VLiteS8C4Scan $context 'resources' $resourcesPath -List }
        $scans = @($context.scans)
        $pages = @(); if ($scans.Count -eq 1) { $pages = @($scans[0].pages) }
        $bytes = $null; if ($pages.Count -eq 1) { $bytes = $context.artifacts[$pages[0].response.raw_sha256] }
        Check ($refusal -ceq '' -and $scans.Count -eq 1 -and $scans[0].status -ceq 'complete' -and $pages.Count -eq 1 -and $pages[0].status_code -eq 200 -and
            $bytes -is [byte[]] -and [Text.Encoding]::UTF8.GetString($bytes) -ceq '{"value":[]}' -and $s.Sent.Count -eq 2 -and (Format-Request $s.Sent[1]) -ceq (Format-Request $s.Sent[0]) -and
            (Get-Slept) -ceq '10' -and (Format-Record $t) -ceq "resent GET $resourcesPath status=503 attempt=1 retryAfter= wait=10") "CR-R429-2: a C4 page answered 503, then 200, was not recorded once as the 200, with the re-send in the transport's record (refusal '$refusal'; scans $($scans.Count); pages $($pages.Count); sent $(Format-Sent $s); slept '$(Get-Slept)'; record $(Format-Record $t))"
        $s = New-Scripted @(for ($i = 0; $i -lt 64; $i++) { New-Step 'GET' $resourcesPath 429 $throttleBody @{ 'Retry-After' = '2' } })
        $t = New-ThrottleTransport $s
        $context = New-C4Context $t
        $script:Sleeps.Clear()
        $refusal = Get-Refusal { $null = Read-VLiteS8C4Scan $context 'resources' $resourcesPath -List }
        $scans = @($context.scans)
        $pages = @(); if ($scans.Count -eq 1) { $pages = @($scans[0].pages) }
        # ARM's throttle body names the code "429", which is not an ARM error code (Get-VLiteS8ArmErrorCode: a letter first),
        # so the refused list names none.
        Check ($refusal -ceq '' -and $scans.Count -eq 1 -and $scans[0].status -ceq 'incomplete' -and [string]$scans[0].error -ceq 'ARM list failed: HTTP 429 ' -and
            $pages.Count -eq 1 -and $pages[0].status_code -eq 429 -and $s.Sent.Count -eq 7 -and (Get-Slept) -ceq '2,2,2,2,2,2') "CR-R429-2: a C4 page answered 429 past the bound was not sent 7 times and recorded once as the refused page (refusal '$refusal'; scans $($scans.Count); error '$(if ($scans.Count) { $scans[0].error })'; pages $($pages.Count); sent $($s.Sent.Count); slept '$(Get-Slept)')"
        if ($failures.Count -gt 0) { throw "THROTTLE: $($failures -join ' || ')" }
    }
    Test-ThrottleTransport
    if ($ThrottleMutants) {
        # Batch 74, R-429, M8 and M9: each mutant re-defines the transport, or C4's module (CR-R429-2), in memory from a changed
        # copy of its source, then runs Test-ThrottleTransport, which must fail on its own assertions (THROTTLE:); T00, a
        # comment-only control, must pass. Both originals are re-defined after each mutant, and no mutant touches the checkout.
        $transportPath = Join-Path $PSScriptRoot 's8-arm-transport.ps1'
        $c4Path = Join-Path $PSScriptRoot 's8-c4-evidence.ps1'
        $source = [IO.File]::ReadAllText($transportPath)
        $c4Source = [IO.File]::ReadAllText($c4Path)
        $hashes = @{}
        foreach ($file in @($transportPath, $c4Path, $PSCommandPath)) { $hashes[$file] = (Get-FileHash $file).Hash }
        $table = @'
T00 @@ transport @@ #Requires -Version 5.1 @@ #Requires -Version 5.1<n># comment-only throttle control
T01 @@ transport @@ & $State.Sleep $resend.wait @@ $null = $resend.wait
T02 @@ transport @@ -or $resends -ge $script:VLiteS8ArmResends -or @@ -or
T03 @@ transport @@ $response = & $State.Send $Method $Path $Body $Headers @@ $response = & $State.Send $Method $Path $Body $(if ($resends -gt 0) { @{} } else { $Headers })
T04 @@ transport @@ if (-not [string]::Equals($Method, 'GET', [StringComparison]::Ordinal)) { return $false } @@ <nothing>
T05 @@ transport @@ Add-VLiteS8ArmRecord $State 'resent' $Method $Path $response.StatusCode $resends $resend.retryAfter $resend.wait @@ <nothing>
T06 @@ transport @@ [Math]::Min($script:VLiteS8ArmResendWaitMax, $seconds) @@ $seconds
T07 @@ transport @@ if ($spent + $resend.wait -gt $script:VLiteS8ArmResendBudget) { return $response } @@ <nothing>
T08 @@ transport @@ return [ordered]@{ id = $Id; status = 'Codeless404'; settled = $false } @@ return [ordered]@{ id = $Id; status = 'Absent'; settled = $true }
T09 @@ transport @@ if ($SettleRead -gt 0 -and $code.Length -eq 0) { @@ if ($false) {
T10 @@ transport @@ for ($read = 1; $read -le $reads; $read++) { @@ for ($read = 1; $true; $read++) {
T11 @@ transport @@ if ($null -ne $text) { try { $seconds = ConvertFrom-VLiteS8ArmRetryAfter $text } catch { $seconds = $null } } @@ <nothing>
T12 @@ transport @@ [Math]::Max(1, [Math]::Min($script:VLiteS8ArmResendWaitMax, $seconds)) @@ [Math]::Min($script:VLiteS8ArmResendWaitMax, $seconds)
T13 @@ transport @@ if ($response.StatusCode -notin @(200, 201, 202)) { @@ if ($response.StatusCode -notin @(200, 201, 202, 412)) {
T14 @@ transport @@ Add-VLiteS8ArmRecord $State 'codeless-404' 'GET' (Get-VLiteS8ArmExactPath $Id) 404 $SettleRead $null $null @@ <nothing>
T15 @@ transport @@ if ($null -ne $Readback -and [string]::Equals([string]$Readback.status, 'Codeless404', [StringComparison]::Ordinal)) { @@ if ($false) {
T16 @@ transport @@ foreach ($key in @($entry.Keys)) { $copy[$key] = $entry[$key] } @@ $copy = $entry
T17 @@ transport @@ $resendable = $State['Record'] -is [Collections.Generic.List[object]] -and $State['Sleep'] -is [scriptblock] @@ $resendable = $false
T18 @@ c4 @@ return @{ Send = { @@ return @{ Record = [Collections.Generic.List[object]]::new(); Sleep = { param($Seconds) $script:Sleeps.Add($Seconds) }; Send = {
T19 @@ transport @@ $response = Invoke-VLiteS8Arm $State 'GET' $Path $null @@ $once = @{}; foreach ($key in @($State.Keys)) { if ($key -cne 'Record') { $once[$key] = $State[$key] } }; $response = Invoke-VLiteS8Arm $once 'GET' $Path $null
T20 @@ transport @@ @(408, 429, 500, 502, 503, 504) @@ @(408, 429, 500, 502, 504)
T21 @@ transport @@ @(408, 429, 500, 502, 503, 504) @@ @(408, 429, 502, 503, 504)
T22 @@ transport @@ @(408, 429, 500, 502, 503, 504) @@ @(408, 429, 500, 502, 503)
T23 @@ transport @@ $resend = Get-VLiteS8ArmResendWait $response.Headers @@ if ($response.StatusCode -ne $lastCause) { $resends = 0; $spent = 0.0 }; $lastCause = $response.StatusCode; $resend = Get-VLiteS8ArmResendWait $response.Headers
T24 @@ transport @@ Add-VLiteS8ArmRecord $State 'resent' $Method $Path $response.StatusCode $resends $resend.retryAfter $resend.wait @@ if ($response.StatusCode -eq 429) { Add-VLiteS8ArmRecord $State 'resent' $Method $Path $response.StatusCode $resends $resend.retryAfter $resend.wait }
T25 @@ transport @@ if (Test-VLiteS8ArmTransient 'GET' $code) { $Headers = @{}; continue } @@ <nothing>
T26 @@ transport @@ if ($resendable -and $read -and $resends -lt $script:VLiteS8ArmResends) { $class = Get-VLiteS8ArmNoAnswerClass $_ } @@ <nothing>
T27 @@ transport @@ if ($resendable -and $read -and $resends -lt @@ if ($resendable -and $resends -lt
T28 @@ transport @@ if ($null -ne $started) { $spent += [Math]::Max(0.0, [double](& $State.Clock) - $started) } @@ <nothing>
T29 @@ transport @@ if ($exception -is [IO.FileNotFoundException] -or $exception -is [IO.FileLoadException]) { return $null } @@ <nothing>
T30 @@ transport @@ catch { if ($null -eq (Get-VLiteS8ArmNoAnswerClass $_)) { throw } } @@ catch { if (-not (Test-VLiteS8ArmNoResponse $_)) { throw } }
T31 @@ transport @@ while ($exception -is [Management.Automation.MethodInvocationException] -and $null -ne $exception.InnerException) { $exception = $exception.InnerException } @@ <nothing>
T32 @@ transport @@ if ($exception -is [IO.FileNotFoundException] -or $exception -is [IO.FileLoadException]) { return $null } @@ if ([string]::Equals([string]$ErrorRecord.Exception.Message, $script:VLiteS8BodyDeadlineError, [StringComparison]::Ordinal)) { return 'body deadline' }; if ($exception -is [IO.FileNotFoundException] -or $exception -is [IO.FileLoadException]) { return $null }
T33 @@ transport @@ [StringComparison]::Ordinal)) { return 'body deadline' } @@ [StringComparison]::OrdinalIgnoreCase)) { return 'body deadline' }
'@
        $killed = 0; $survived = 0; $wrong = [Collections.Generic.List[string]]::new()
        try {
            foreach ($line in ($table -split '\r?\n')) {
                $parts = $line -split ' @@ '
                if ($parts.Count -ne 4) { throw "malformed throttle mutant: $line" }
                $text = $source
                if ($parts[1] -ceq 'c4') { $text = $c4Source }
                $find = $parts[2]
                if ([regex]::Matches($text, [regex]::Escape($find)).Count -ne 1) { throw "throttle mutant $($parts[0]) has no unique anchor" }
                $replace = $parts[3].Replace('<nothing>', '').Replace('<n>', [Environment]::NewLine)
                . ([scriptblock]::Create($source))
                . ([scriptblock]::Create($c4Source))
                . ([scriptblock]::Create($text.Replace($find, $replace)))
                $failure = ''
                try { Test-ThrottleTransport } catch { $failure = $_.Exception.Message }
                if ($parts[0] -ceq 'T00') {
                    if ($failure.Length -eq 0) { $survived++; Write-Output 'T00 SURVIVED' } else { $wrong.Add("T00: $failure") }
                } elseif ($failure.StartsWith('THROTTLE: ', [StringComparison]::Ordinal)) {
                    $killed++
                    Write-Output "$($parts[0]) KILLED: $($failure.Substring(0, [Math]::Min(400, $failure.Length)))"
                } elseif ($failure.Length -gt 0) { $wrong.Add("$($parts[0]) died outside the throttle assertions: $failure") }
                else { $wrong.Add("$($parts[0]) survived") }
            }
        } finally {
            . ([scriptblock]::Create($source))
            . ([scriptblock]::Create($c4Source))
        }
        foreach ($file in $hashes.Keys) { Assert ((Get-FileHash $file).Hash -ceq $hashes[$file]) "throttle mutants changed $file" }
        if ($wrong.Count -gt 0) { throw "throttle mutants wrong: $($wrong -join '; ')" }
        Exit-VLiteS8AzGuard $azGuard
        Write-Output "s8-arm-transport throttle mutants: $killed killed, $survived control survived; checkout unchanged"
        return
    }
    function Test-ConnectionReuse {
        # Batch 80 (coordinator ruling 2, 2026-12-09): the live ARM sender makes its handler and client per request and
        # disposes both, except inside a C4 collection's scope (Open- and Close-VLiteS8ConnectionScope). There it makes
        # them once, as it makes them per request (its timeout), sends every request of the collection over them, leaves
        # them to the scope when a request fails, and the scope's close disposes them. Each failure is collected (REUSE:).
        $failures = [Collections.Generic.List[string]]::new()
        function Check($Value, [string]$Message) { $script:Checks++; if (-not $Value) { $failures.Add($Message) } }
        $connections = $script:VLiteS8Connections
        $depth = [int]$connections.Depth
        $made = [Collections.Generic.List[object]]::new()
        $fakeResponse = ${function:New-VLiteS8FakeResponse}
        $fakeBody = ${function:New-VLiteS8FakeBody}
        $newHandler = {
            # A fixture handler with three answers queued, each one recorded as made.
            $handler = [VLiteS8BodyFake.FixtureHandler]::new()
            foreach ($index in 1..3) { $handler.Enqueue((& $fakeResponse 200 @{} (& $fakeBody ([Text.Encoding]::UTF8.GetBytes('{}'))))) }
            $made.Add($handler)
            return $handler
        }.GetNewClosure()
        $path = "$($environment)?api-version=2024-03-01"
        & {
            # T2-2(c): the go passes here, where the Rehearsal sender sends.
            function Assert-VLiteS8LiveGo([string]$Mode, [string]$CandidateSha) { $script:LiveGoChecks.Add("$Mode $CandidateSha") }
            $sender = New-VLiteS8ArmSender -TimeoutSeconds 45 -Handler $newHandler -TokenRunner $fixtureToken -GoMode Rehearsal -CandidateSha $liveCandidate
            $limits = $sender.Module.SessionState.PSVariable.GetValue('limits')
            Check ([object]::ReferenceEquals($limits.Connections, $connections)) 'the sender holds the process''s one connection scope'
            $statuses = @(foreach ($index in 1, 2) { (& $sender 'GET' $path $null @{}).StatusCode })
            Check (($statuses -join ',') -ceq '200,200' -and $made.Count -eq 2 -and $made[0].Disposed -and $made[1].Disposed -and $made[0].Requests.Count -eq 1) "outside a collection each ARM request makes its own handler and client and disposes both ($($statuses -join ','); $($made.Count) made)"
            $made.Clear()
            $inside = ''
            $failed = ''
            $alive = $false
            Open-VLiteS8ConnectionScope
            try {
                try { foreach ($index in 1, 2, 3) { $null = & $sender 'GET' $path $null @{} } } catch { $inside = $_.Exception.Message }
                $leases = @($connections.Leases)
                $alive = $made.Count -eq 1 -and -not $made[0].Disposed -and $leases.Count -eq 1 -and $leases[0].Client.Timeout -eq [TimeSpan]::FromSeconds(45)
                # A fourth request finds no answer queued: it fails, and the client stays the collection's.
                try { $null = & $sender 'GET' $path $null @{} } catch { $failed = $_.Exception.Message }
                $alive = $alive -and $failed.Contains('no response queued') -and -not $made[0].Disposed
            } finally { Close-VLiteS8ConnectionScope }
            Check ($inside -ceq '' -and $alive -and $made.Count -eq 1 -and $made[0].Requests.Count -eq 4 -and $made[0].Disposed -and [int]$connections.Depth -eq $depth -and
                $connections.Leases.Count -eq 0) "inside a collection every ARM request goes over one handler and client, with the sender's timeout, disposed only when it ends ('$inside'; '$failed'; $($made.Count) made)"
        }
        if ($failures.Count -gt 0) { throw "REUSE: $($failures -join ' || ')" }
    }
    Test-ConnectionReuse
    if ($ReuseMutants) {
        # Batch 80, ruling 2: each mutant re-defines the transport in memory from a changed copy of its source, then runs
        # Test-ConnectionReuse, which must fail on its own assertions (REUSE:); R00, a comment-only control, must pass. The
        # original is re-defined after each mutant, and no mutant touches the checkout.
        $transportPath = Join-Path $PSScriptRoot 's8-arm-transport.ps1'
        $source = [IO.File]::ReadAllText($transportPath)
        $hashes = @{}
        foreach ($file in @($transportPath, $PSCommandPath)) { $hashes[$file] = (Get-FileHash $file).Hash }
        $table = @'
R00 @@ #Requires -Version 5.1 @@ #Requires -Version 5.1<n># comment-only reuse control
R01 @@ $lease = & $limits.Lease $limits.Connections $limits $new @@ $lease = $null
R02 @@ if ($null -eq $lease) { $made.Client.Dispose(); $made.Handler.Dispose() } @@ $made.Client.Dispose(); $made.Handler.Dispose()
R03 @@ $client.Timeout = [TimeSpan]::FromSeconds($limits.Timeout) @@ $client.Timeout = [TimeSpan]::FromSeconds(100)
R04 @@ Connections = $script:VLiteS8Connections; Lease = ${function:Get-VLiteS8ConnectionLease} } @@ Connections = @{ Depth = 0; Leases = [Collections.Generic.List[object]]::new() }; Lease = ${function:Get-VLiteS8ConnectionLease} }
R05 @@ if ($Connections -isnot [Collections.IDictionary] -or [int]$Connections.Depth -le 0) { return $null } @@ if ($Connections -isnot [Collections.IDictionary]) { return $null }
R06 @@ if ([int]$connections.Depth -gt 0) { return } @@ if ([int]$connections.Depth -ge 0) { return }
'@
        $killed = 0; $survived = 0; $wrong = [Collections.Generic.List[string]]::new()
        try {
            foreach ($line in ($table -split '\r?\n')) {
                $parts = $line -split ' @@ '
                if ($parts.Count -ne 3) { throw "malformed reuse mutant: $line" }
                $find = $parts[1]
                if ([regex]::Matches($source, [regex]::Escape($find)).Count -ne 1) { throw "reuse mutant $($parts[0]) has no unique anchor" }
                $replace = $parts[2].Replace('<nothing>', '').Replace('<n>', [Environment]::NewLine)
                . ([scriptblock]::Create($source.Replace($find, $replace)))
                # A mutant that leaves the scope open, or its clients undisposed, is cleared before the next.
                $script:VLiteS8Connections.Depth = 0
                $script:VLiteS8Connections.Leases.Clear()
                $failure = ''
                try { Test-ConnectionReuse } catch { $failure = $_.Exception.Message }
                if ($parts[0] -ceq 'R00') {
                    if ($failure.Length -eq 0) { $survived++; Write-Output 'R00 SURVIVED' } else { $wrong.Add("R00: $failure") }
                } elseif ($failure.StartsWith('REUSE: ', [StringComparison]::Ordinal)) {
                    $killed++
                    Write-Output "$($parts[0]) KILLED: $($failure.Substring(0, [Math]::Min(400, $failure.Length)))"
                } elseif ($failure.Length -gt 0) { $wrong.Add("$($parts[0]) died outside the reuse assertions: $failure") }
                else { $wrong.Add("$($parts[0]) survived") }
            }
        } finally {
            . ([scriptblock]::Create($source))
            $script:VLiteS8Connections.Depth = 0
            $script:VLiteS8Connections.Leases.Clear()
        }
        foreach ($file in $hashes.Keys) { Assert ((Get-FileHash $file).Hash -ceq $hashes[$file]) "reuse mutants changed $file" }
        if ($wrong.Count -gt 0) { throw "reuse mutants wrong: $($wrong -join '; ')" }
        Exit-VLiteS8AzGuard $azGuard
        Write-Output "s8-arm-transport reuse mutants: $killed killed, $survived control survived; checkout unchanged"
        return
    }
    function New-Doc([string]$Id, [hashtable]$Properties, [hashtable]$Tags = @{}) {
        ConvertTo-Json -InputObject @{ id = $Id; name = 'fixture'; tags = $Tags; properties = $Properties } -Depth 10 -Compress
    }
    Add-Fault $arm GET "$($ids.apps.gw)?*" 200 (New-Doc $ids.apps.w0 @{ provisioningState = 'Succeeded' })
    Refuses { & $transport @{ action = 'GetExact'; id = $ids.apps.gw } } 'foreign readback identity'
    Add-Fault $arm GET "$($ids.apps.gw)?*" 200 (New-Doc ($ids.apps.gw.ToUpperInvariant()) @{ provisioningState = 'Succeeded' })
    $variant = & $transport @{ action = 'GetExact'; id = $ids.apps.gw }
    Assert ($variant.status -ceq 'Present' -and $variant.id -ceq $ids.apps.gw) 'A case variant of the exact ID was refused or respelled'
    foreach ($body in @('not json', '[1,2]', ('[' + (New-Doc $ids.apps.gw @{ provisioningState = 'Succeeded' }) + ']'), '"text"')) {
        Add-Fault $arm GET "$($ids.apps.gw)?*" 200 $body
        Refuses { & $transport @{ action = 'GetExact'; id = $ids.apps.gw } } 'malformed ARM resource body'
    }

    # Settled means the provider finished: a terminal provisioning state, or a UAMI principal.
    foreach ($case in @(@('InProgress', $false), @('Succeeded', $true), @('Failed', $true), @('Canceled', $true),
        @('Deleting', $false), @('succeeded', $false), @('', $false))) {
        Add-Fault $arm GET "$($ids.apps.gw)?*" 200 (New-Doc $ids.apps.gw @{ provisioningState = $case[0] })
        $read = & $transport @{ action = 'GetExact'; id = $ids.apps.gw }
        Assert ($read.status -ceq 'Present' -and $read.settled -eq $case[1]) "provisioningState '$($case[0])' settled=$($read.settled)"
    }
    $principal = New-VLiteS8Guid 'principal'
    foreach ($case in @(@($null, $false), @('not-a-guid', $false), @($principal.ToUpperInvariant(), $false), @($principal, $true))) {
        $properties = @{ clientId = (New-VLiteS8Guid 'client') }
        if ($null -ne $case[0]) { $properties.principalId = $case[0] }
        Add-Fault $arm GET "$($ids.identities.w0)?*" 200 (New-Doc $ids.identities.w0 $properties)
        $read = & $transport @{ action = 'GetExact'; id = $ids.identities.w0 }
        Assert ($read.settled -eq $case[1]) "UAMI principal '$($case[0])' settled=$($read.settled)"
    }
    Assert ($read.principalId -ceq $principal -and $read.clientId -ceq (New-VLiteS8Guid 'client')) 'UAMI principal/client not returned'
    $markers = @{ vliteMeasurementOperation = 'op-7'; vliteMeasurementPlan = ('b' * 64); vliteMeasurementBody = ('c' * 64) }
    Add-Fault $arm GET "$($ids.apps.gw)?*" 200 (New-Doc $ids.apps.gw @{ provisioningState = 'Succeeded' } $markers)
    $read = & $transport @{ action = 'GetExact'; id = $ids.apps.gw }
    Assert ($read.operationId -ceq 'op-7' -and $read.planSha256 -ceq ('b' * 64) -and $read.bodySha256 -ceq ('c' * 64) -and
        $read.tags.vliteMeasurementOperation -ceq 'op-7') 'Tag markers not read back'
    Add-Fault $arm GET "$($ids.containers['s8-data'])?*" 200 (New-Doc $ids.containers['s8-data'] @{ publicAccess = 'None'
        metadata = @{ vlitemeasurementoperation = 'op-8'; vlitemeasurementplan = ('b' * 64); vlitemeasurementbody = ('d' * 64) } })
    $read = & $transport @{ action = 'GetExact'; id = $ids.containers['s8-data'] }
    Assert ($read.settled -eq $true -and $read.operationId -ceq 'op-8' -and $read.bodySha256 -ceq ('d' * 64)) 'Container metadata markers not read back (keys may come back in lower case)'
    $description = "vlite-s8 operation=op-9 plan=$('b' * 64) body=$('e' * 64)"
    Add-Fault $arm GET "$($grants[5].id)?*" 200 (New-Doc $grants[5].id @{ scope = $grants[5].scope; description = $description
        roleDefinitionId = $grants[5].roleDefinitionId; principalId = $principal })
    $read = & $transport @{ action = 'GetExact'; id = $grants[5].id }
    Assert ($read.settled -eq $true -and $read.operationId -ceq 'op-9' -and $read.bodySha256 -ceq ('e' * 64) -and
        $read.scope -ceq $grants[5].scope -and $read.roleDefinitionId -ceq $grants[5].roleDefinitionId) 'Grant description markers not read back'
    foreach ($bad in @("$description ", "x$description", "vlite-s8 operation=op 9 plan=$('b' * 64) body=$('e' * 64)",
        "vlite-s8 operation=op-9 plan=$('B' * 64) body=$('e' * 64)")) {
        Add-Fault $arm GET "$($grants[5].id)?*" 200 (New-Doc $grants[5].id @{ scope = $grants[5].scope; description = $bad })
        $read = & $transport @{ action = 'GetExact'; id = $grants[5].id }
        Assert ($null -eq $read.operationId -and $null -eq $read.bodySha256) "Malformed grant description produced markers: $bad"
    }

    # Create and delete wait, within a deadline, until the provider settles.
    $script:Sleeps.Clear()
    $body = ConvertTo-Json -InputObject @{ location = 'westus2'; tags = $markers; properties = @{ managedEnvironmentId = $environment } } -Depth 10 -Compress
    $created = & $transport @{ action = 'CreateExact'; id = $ids.apps.w0; body = $body }
    Assert ($created.status -ceq 'Present' -and $created.settled -and $created.provisioningState -ceq 'Succeeded' -and
        $created.operationId -ceq 'op-7') 'Create did not wait for Succeeded'
    Assert ($script:Sleeps.Count -eq 2) "Create should poll through two in-progress reads (slept $($script:Sleeps.Count))"
    $puts = @(Get-Writes $arm)
    Assert ($puts.Count -eq 1 -and $puts[0].method -ceq 'PUT' -and $puts[0].path -ceq "$($ids.apps.w0)?api-version=2024-03-01" -and
        $puts[0].body -ceq $body) 'Create was not one exact PUT of the given body'
    foreach ($status in 400, 409, 500) {
        Add-Fault $arm PUT "$($ids.apps.gw)?*" $status (ConvertTo-ErrorBody 'Conflict')
        Refuses { & $transport @{ action = 'CreateExact'; id = $ids.apps.gw; body = $body } } "CreateExact failed: HTTP $status Conflict"
    }
    $arm.Outcome = 'Failed'
    $failed = & $transport @{ action = 'CreateExact'; id = $ids.apps.gw; body = $body }
    Assert ($failed.status -ceq 'Present' -and $failed.settled -and $failed.provisioningState -ceq 'Failed') 'A failed create was not reported as settled Failed'
    $arm.Outcome = 'Succeeded'
    $arm.PutDelay = 50
    $script:Sleeps.Clear()
    $slow = New-TestTransport $arm 3
    # The readback's deadline, on a create whose answer names no operation. A job's live create names one, which ends
    # the wait at its first poll (the fake's default); the R5 cases pin the operation's deadline and the readback's after it.
    $arm.JobCreateAsync = $false
    Refuses { & $slow @{ action = 'CreateExact'; id = $ids.job; body = $body } } 'Present state not settled before the deadline'
    $arm.JobCreateAsync = $true
    Assert ($script:Sleeps.Count -eq 3) "Deadline polling slept $($script:Sleeps.Count) times, expected 3"
    $arm.PutDelay = 2
    $script:Sleeps.Clear()
    $deleted = & $transport @{ action = 'DeleteExact'; id = $ids.apps.w0 }
    Assert ($deleted.status -ceq 'Absent' -and $deleted.settled -and $script:Sleeps.Count -eq 3) 'Delete did not wait for the operation and absence'
    Assert ((& $transport @{ action = 'DeleteExact'; id = $ids.apps.w0 }).status -ceq 'Absent') 'Deleting an absent resource (204) failed'
    Add-Fault $arm DELETE "$($ids.apps.w0)?*" 404 (ConvertTo-ErrorBody 'ResourceNotFound')
    Assert ((& $transport @{ action = 'DeleteExact'; id = $ids.apps.w0 }).status -ceq 'Absent') 'A ResourceNotFound delete was refused'
    foreach ($fault in @(@(409, (ConvertTo-ErrorBody 'Conflict')), @(404, (ConvertTo-ErrorBody 'ResourceGroupNotFound')), @(500, ''))) {
        Add-Fault $arm DELETE "$($ids.apps.gw)?*" $fault[0] $fault[1]
        Refuses { & $transport @{ action = 'DeleteExact'; id = $ids.apps.gw } } 'DeleteExact failed'
    }
    $arm.DeleteDelay = 50
    Refuses { & $slow @{ action = 'DeleteExact'; id = $ids.apps.gw } } 'operation not settled before the deadline'
    $arm.DeleteDelay = 2
    foreach ($write in Get-Writes $arm) {
        Assert ($write.path.Substring(0, $write.path.IndexOf('?')) -cin $owned) "Write outside the plan-owned IDs: $($write.method) $($write.path)"
    }

    # Driver step jobs (item 5): the one POST starts an owned job with no body (no template
    # override), its executions are read by name, and the reused environment's usages are listed.
    $arm = New-VLiteS8FakeArm
    $transport = New-TestTransport $arm
    $guardState = @{ Send = $arm.Send }
    foreach ($path in @("$($ids.job)/stop?api-version=2024-03-01", "$($ids.apps.w0)/restart?api-version=2024-03-01", "$($ids.job)/start",
        "$($ids.job)/start?api-version=2024-03-01&x=1", "$($ids.job)?api-version=2024-03-01", "$($ids.job)/start/x?api-version=2024-03-01",
        "$root/providers/Microsoft.App/jobs/X-JOB/start?api-version=2024-03-01")) {
        Refuses { Invoke-VLiteS8Arm $guardState 'POST' $path $null } 'unsupported ARM method: a POST only starts a job'
    }
    Refuses { Invoke-VLiteS8Arm $guardState 'POST' "$($ids.job)/start?api-version=2024-03-01" '{"template":{}}' } 'only a PUT carries a body'
    Refuses { Invoke-VLiteS8Arm $guardState 'POST' "/subscriptions/$subscription/resourceGroups/other/providers/Microsoft.App/jobs/x1/start?api-version=2024-03-01" $null } 'write outside the S8 resource group'
    Assert ($arm.Requests.Count -eq 0) 'A refused POST reached ARM'
    $foreignJob = (Get-VLiteS8RunIds 'ffffffffffff').job
    foreach ($request in @(@{ action = 'StartJob'; id = $ids.apps.w0 }, @{ action = 'StartJob'; id = $foreignJob }, @{ action = 'StartJob'; id = $originalApp },
        @{ action = 'StartJob'; id = $environment }, @{ action = 'ListExecutions'; id = $ids.apps.w0 }, @{ action = 'GetExecution'; id = $foreignJob; name = 'x' },
        @{ action = 'WaitExecution'; id = $foreignJob; name = 'x'; deadlineSeconds = 5 })) {
        Refuses { & $transport $request } 'a job execution request reaches only an exact plan-owned job'
    }
    Refuses { & $transport @{ action = 'StartJob'; id = "$($ids.job)/executions/x" } } 'not an exact S8 resource ID'
    Assert ($arm.Requests.Count -eq 0) 'A refused job request reached ARM'
    $jobBody = ConvertTo-Json -InputObject @{ location = 'westus2'; tags = $markers; properties = @{ environmentId = $environment
        configuration = @{ triggerType = 'Manual'; replicaTimeout = 60; replicaRetryLimit = 0 }
        template = @{ containers = @(@{ name = 'vlite'; image = 'example.azurecr.io/vlite@sha256:0'; args = @('authority', 'show'); resources = @{ cpu = 0.5; memory = '1Gi' }
            volumeMounts = @(@{ volumeName = 'vlite-config'; mountPath = '/run/vlite' }) }) } } } -Depth 10 -Compress
    $null = & $transport @{ action = 'CreateExact'; id = $ids.job; body = $jobBody }
    $document = & $transport @{ action = 'GetExact'; id = $ids.job; document = $true }
    Assert ($document.document -is [Collections.IDictionary] -and $document.document.properties.configuration.replicaRetryLimit -eq 0 -and
        $document.document.id -ieq $ids.job -and -not (& $transport @{ action = 'GetExact'; id = $ids.job }).Contains('document')) 'GetExact did not return its document only on request'
    $start = & $transport @{ action = 'StartJob'; id = $ids.job }
    Assert ($null -eq $start.name -and @($start.executions).Count -eq 1 -and $start.executions[0].name -cmatch "\Avha-s8-$runId-drv-[0-9a-f]{7}\z" -and
        $start.executions[0].status -ceq 'Running') 'A 202 start did not find its one execution in the job''s list'
    $posts = @($arm.Requests | Where-Object { $_.method -ceq 'POST' })
    Assert ($posts.Count -eq 1 -and $posts[0].path -ceq "$($ids.job)/start?api-version=2024-03-01" -and [string]::IsNullOrEmpty($posts[0].body)) 'The start was not one POST without a body'
    $name = $start.executions[0].name
    $execution = & $transport @{ action = 'GetExecution'; id = $ids.job; name = $name }
    Assert ((Get-VLiteS8SortedKeys $execution) -ceq 'endTime,name,startTime,status,template' -and $execution.name -ceq $name -and $execution.status -ceq 'Running' -and
        (@($execution.template.containers[0].args) -join ' ') -ceq 'authority show' -and -not $execution.template.containers[0].Contains('volumeMounts')) 'The execution readback lacks its status or its template'
    $script:Sleeps.Clear()
    $ended = & $transport @{ action = 'WaitExecution'; id = $ids.job; name = $name; deadlineSeconds = 60 }
    Assert ($ended.status -ceq 'Succeeded' -and $null -ne $ended.endTime -and $script:Sleeps.Count -eq 1) "The wait did not poll the execution to its end (slept $($script:Sleeps.Count))"
    $listed = @(& $transport @{ action = 'ListExecutions'; id = $ids.job })
    Assert ($listed.Count -eq 1 -and (ConvertTo-VLiteS8Canonical $listed[0]) -ceq "{`"name`":`"$name`",`"status`":`"Succeeded`"}") 'The executions list is not each execution''s name and status'
    $arm.StartStatus = 200
    $second = & $transport @{ action = 'StartJob'; id = $ids.job }
    Assert ($second.name -cmatch "\Avha-s8-$runId-drv-[0-9a-f]{7}\z" -and @($second.executions).Count -eq 2 -and $second.executions[1].name -ceq $second.name) 'A 200 start did not name its execution'
    $arm.PageSize = 1
    Assert (@(& $transport @{ action = 'ListExecutions'; id = $ids.job }).Count -eq 2 -and @($arm.Requests | Where-Object { $_.path -clike '*/executions?*skiptoken*' }).Count -ge 1) 'The executions list was not read through its pages'
    $arm.PageSize = 3
    $executionPath = "$($ids.job)/executions/$name[?]*"
    foreach ($fault in @(
        @(200, (ConvertTo-Json -Compress -Depth 5 -InputObject @{ name = 'other'; id = "$($ids.job)/executions/other"; properties = @{ status = 'Running' } }), 'foreign or malformed execution readback'),
        @(200, (ConvertTo-Json -Compress -Depth 5 -InputObject @{ name = $name; id = "$($ids.apps.w0)/executions/$name"; properties = @{ status = 'Running' } }), 'foreign or malformed execution readback'),
        @(200, (ConvertTo-Json -Compress -Depth 5 -InputObject @{ name = $name; properties = @{ status = 'Running' } }), 'foreign or malformed execution readback'),
        @(200, (ConvertTo-Json -Compress -Depth 5 -InputObject @{ name = $name; id = "$($ids.job)/executions/$name"; properties = @{ status = 'Done' } }), 'foreign or malformed execution readback'),
        @(200, (ConvertTo-Json -Compress -Depth 5 -InputObject @{ name = $name; id = "$($ids.job)/executions/$name" }), 'foreign or malformed execution readback'),
        @(200, '[1]', 'malformed ARM execution body'),
        @(404, (ConvertTo-ErrorBody 'ResourceNotFound'), 'GetExecution failed: HTTP 404 ResourceNotFound'),
        @(500, '', 'GetExecution failed: HTTP 500', 7))) {
        # M9 (batch 74): a GET's 500 is sent again, so only one that lasts past its 6 re-sends refuses, as before.
        $times = 1; if ($fault.Count -gt 3) { $times = $fault[3] }
        Add-Fault $arm GET $executionPath $fault[0] $fault[1] $times
        Refuses { & $transport @{ action = 'GetExecution'; id = $ids.job; name = $name } } $fault[2]
    }
    foreach ($bad in @('bad name', '', ('x' * 129), "$name/../x")) {
        Refuses { & $transport @{ action = 'GetExecution'; id = $ids.job; name = $bad } } 'not an execution name'
    }
    foreach ($deadline in @(0, 7201, '60', $null)) {
        Refuses { & $transport @{ action = 'WaitExecution'; id = $ids.job; name = $name; deadlineSeconds = $deadline } } 'an execution deadline is 1\.\.7200 seconds'
    }
    foreach ($body in @('{"value":[{"name":"x y","properties":{"status":"Running"}}]}', '{"value":[{"name":"x","properties":{"status":"Done"}}]}',
        '{"value":[{"name":"x"}]}', '{"value":[{"properties":{"status":"Running"}}]}', '{"value":[{"name":"x","properties":{"status":5}}]}')) {
        Add-Fault $arm GET "$($ids.job)/executions[?]*" 200 $body
        Refuses { & $transport @{ action = 'ListExecutions'; id = $ids.job } } 'malformed ARM execution list item|malformed ARM list item'
    }
    Add-Fault $arm POST "$($ids.job)/start[?]*" 409 (ConvertTo-ErrorBody 'Conflict')
    Refuses { & $transport @{ action = 'StartJob'; id = $ids.job } } 'StartJob failed: HTTP 409 Conflict'
    Add-Fault $arm POST "$($ids.job)/start[?]*" 200 '{"id":"x"}'
    Refuses { & $transport @{ action = 'StartJob'; id = $ids.job } } 'malformed ARM start body'
    # A start whose execution never shows, and an execution that never ends, stop at their deadlines.
    $quiet = New-VLiteS8FakeArm
    $quietTransport = New-TestTransport $quiet 3
    $null = & $quietTransport @{ action = 'CreateExact'; id = $ids.job; body = $jobBody }
    $quiet.Faults.Add(@{ method = 'POST'; path = "$($ids.job)/start[?]*"; status = 202; body = ''; times = 1 })
    $script:Sleeps.Clear()
    Refuses { & $quietTransport @{ action = 'StartJob'; id = $ids.job } } 'no execution appeared before the deadline'
    Assert ($script:Sleeps.Count -eq 3 -and @($quiet.Requests | Where-Object { $_.path -clike '*/executions?*' }).Count -eq 4) 'The start did not poll the list to its deadline'
    $quiet.ExecutionPolls = 100000
    $hung = (& $quietTransport @{ action = 'StartJob'; id = $ids.job }).executions[0].name
    $script:Sleeps.Clear()
    Refuses { & $quietTransport @{ action = 'WaitExecution'; id = $ids.job; name = $hung; deadlineSeconds = 5 } } 'the execution did not end before the deadline'
    Assert ($script:Sleeps.Count -eq 5) "The wait slept $($script:Sleeps.Count) times before its deadline, expected 5"
    # Degraded is not an end: the wait polls past it to the execution's terminal status.
    $quiet.ExecutionPolls = 0
    $degraded = @((& $quietTransport @{ action = 'StartJob'; id = $ids.job }).executions | Where-Object { $_.name -cne $hung } | ForEach-Object { $_.name })
    Assert ($degraded.Count -eq 1) "The second start did not add one execution beside the hung one: $($degraded -join ',')"
    $degraded = $degraded[0]
    Add-Fault $quiet GET "$($ids.job)/executions/$degraded[?]*" 200 (ConvertTo-Json -Compress -Depth 5 -InputObject @{ name = $degraded
        id = "$($ids.job)/executions/$degraded"; properties = @{ status = 'Degraded' } })
    $script:Sleeps.Clear()
    $ended = & $quietTransport @{ action = 'WaitExecution'; id = $ids.job; name = $degraded; deadlineSeconds = 5 }
    Assert ($ended.status -ceq 'Succeeded' -and $script:Sleeps.Count -eq 1) "The wait took a Degraded execution as ended (slept $($script:Sleeps.Count))"
    # settle waits out a create in progress before it answers; an absence is already settled.
    Add-VLiteS8FakeArmItem $arm $ids.apps.w0 'Microsoft.App/containerApps' @{ name = "vha-s8-$runId-w0"; location = 'westus2'; tags = @{}; properties = @{} }
    $arm.Items[$ids.apps.w0].pending = 2
    $script:Sleeps.Clear()
    $settled = & $transport @{ action = 'GetExact'; id = $ids.apps.w0; settle = $true }
    Assert ($settled.status -ceq 'Present' -and $settled.settled -eq $true -and $script:Sleeps.Count -eq 2) 'A settling readback did not wait out the create in progress'
    Assert ((& $transport @{ action = 'GetExact'; id = $ids.apps.gw; settle = $true }).status -ceq 'Absent' -and $script:Sleeps.Count -eq 2) 'A settling readback waited on an absence'
    $arm.Items[$ids.apps.w0].pending = 50
    Refuses { & (New-TestTransport $arm 3) @{ action = 'GetExact'; id = $ids.apps.w0; settle = $true } } 'readback not settled before the deadline'
    # Usages: the reused environment's quota list, through its pages; nothing else. The fake's item carries no unit, as
    # the live list (go-1b, M1); one that carries a unit keeps it, as given.
    $usages = @(& $transport @{ action = 'EnvironmentUsages'; environmentId = $environment })
    Assert ($usages.Count -eq 1 -and (ConvertTo-VLiteS8Canonical $usages[0]) -ceq '{"currentValue":0.5,"limit":10,"name":"ManagedEnvironmentConsumptionCores"}') "The usages differ: $(ConvertTo-VLiteS8Canonical $usages)"
    Assert ((@($arm.Requests | Where-Object { $_.path -clike '*/usages?*' } | ForEach-Object { "$($_.method) $($_.path)" }) -join ',') -ceq "GET $environment/usages?api-version=2024-03-01") 'Usages were read from another path'
    $arm.Usages[0].unit = 'Count'
    $usages = @(& $transport @{ action = 'EnvironmentUsages'; environmentId = $environment })
    Assert ($usages.Count -eq 1 -and (ConvertTo-VLiteS8Canonical $usages[0]) -ceq '{"currentValue":0.5,"limit":10,"name":"ManagedEnvironmentConsumptionCores","unit":"Count"}') "The usages with the spec's unit differ: $(ConvertTo-VLiteS8Canonical $usages)"
    $arm.Usages[0].Remove('unit')
    # Batch 73 (go-1b, run 56b72561f7e0): the live list carries no unit. The projection keeps unit only when an item
    # carries it, as given, so its absence stays visible: go-1b's body (checks\usages-diagnosis.txt, all four items)
    # projects without unit, and a JSON null unit is kept as null.
    Add-Fault $arm GET "$environment/usages[?]*" 200 ('{"value":[{"currentValue":0,"limit":500,"name":{"localizedValue":"Managed Environment General Purpose Cores","value":"ManagedEnvironmentGeneralPurposeCores"},"usage":0},' +
        '{"currentValue":0,"limit":500,"name":{"localizedValue":"Managed Environment Memory Optimized Cores","value":"ManagedEnvironmentMemoryOptimizedCores"},"usage":0},' +
        '{"currentValue":0,"limit":500,"name":{"localizedValue":"Managed Environment Consumption Cores","value":"ManagedEnvironmentConsumptionCores"},"usage":0},' +
        '{"currentValue":0,"limit":5,"name":{"localizedValue":"Managed Environment Consumption T 4 Gpus","value":"ManagedEnvironmentConsumptionT4Gpus"},"usage":0}]}')
    $usages = @(& $transport @{ action = 'EnvironmentUsages'; environmentId = $environment })
    $projected = @($usages | ForEach-Object { ConvertTo-VLiteS8Canonical $_ }) -join "`n"
    Assert ($projected -ceq (@('{"currentValue":0,"limit":500,"name":"ManagedEnvironmentGeneralPurposeCores"}',
        '{"currentValue":0,"limit":500,"name":"ManagedEnvironmentMemoryOptimizedCores"}', '{"currentValue":0,"limit":500,"name":"ManagedEnvironmentConsumptionCores"}',
        '{"currentValue":0,"limit":5,"name":"ManagedEnvironmentConsumptionT4Gpus"}') -join "`n")) "The usages projection of go-1b's live body differs: $projected"
    Add-Fault $arm GET "$environment/usages[?]*" 200 '{"value":[{"currentValue":0,"limit":500,"name":{"value":"ManagedEnvironmentConsumptionCores"},"unit":null}]}'
    $usages = @(& $transport @{ action = 'EnvironmentUsages'; environmentId = $environment })
    Assert ($usages.Count -eq 1 -and (Get-VLiteS8SortedKeys $usages[0]) -ceq 'currentValue,limit,name,unit' -and $null -eq $usages[0]['unit']) "The usages projection does not keep a JSON null unit: $(@($usages[0].Keys) -join ',')"
    Refuses { & $transport @{ action = 'EnvironmentUsages'; environmentId = $script:VLiteS8Originals[2].id } } 'usages are read only for the reused qual environment'
    Add-Fault $arm GET "$environment/usages[?]*" 200 '{"value":[{"name":"ManagedEnvironmentConsumptionCores","currentValue":0,"limit":10}]}'
    Refuses { & $transport @{ action = 'EnvironmentUsages'; environmentId = $environment } } 'malformed ARM usage'
    Add-Fault $arm GET "$environment/usages[?]*" 403 (ConvertTo-ErrorBody 'AuthorizationFailed')
    Refuses { & $transport @{ action = 'EnvironmentUsages'; environmentId = $environment } } 'ARM list failed: HTTP 403 AuthorizationFailed'
    foreach ($write in @(Get-Writes $arm) + @(Get-Writes $quiet)) {
        $target = $write.path.Substring(0, $write.path.IndexOf('?'))
        if ($write.method -ceq 'POST') { $target = $target.Substring(0, $target.Length - '/start'.Length) }
        Assert ($target -cin $owned -and $write.method -cin @('PUT', 'POST')) "A job request wrote outside the plan-owned IDs: $($write.method) $($write.path)"
    }

    # Inventory (decision 20e): the group, the subscription's ME_ groups, grants at or under the group.
    $arm = New-VLiteS8FakeArm
    $transport = New-TestTransport $arm
    $inventory = & $transport @{ action = 'Inventory'; environmentId = $environment }
    Assert ($inventory.complete -eq $true) 'Inventory not complete'
    Assert ((@($inventory.resources | ForEach-Object { "$($_.id)|$($_.type)|$($_.name)" } | Sort-Object) -join "`n") -ceq
        (@($script:VLiteS8Originals | ForEach-Object { "$($_.id)|$($_.type)|$($_.name)" } | Sort-Object) -join "`n")) 'Inventory resources are not the canonical originals'
    Assert ((@($inventory.groups | ForEach-Object { $_.id } | Sort-Object) -join ',') -ceq
        ((@($root, $script:VLiteS8ManagedGroupId) | Sort-Object) -join ',')) 'Inventory groups are not the target group and the ME_ group'
    Assert (@($inventory.assignments).Count -eq 0) 'Inherited management-group or subscription grants entered the inventory'
    $assignmentLists = @($arm.Requests | Where-Object { $_.path -clike '*/providers/Microsoft.Authorization/roleAssignments?*' })
    Assert ($assignmentLists.Count -eq 1 -and $assignmentLists[0].path -ceq "$root/providers/Microsoft.Authorization/roleAssignments?api-version=2022-04-01") 'Grants were not listed at the group scope'
    Assert (@($inventory.routes).Count -eq 0 -and @($inventory.sharedReferences).Count -eq 0) 'Unexpected routes or shared references'
    Assert (@($inventory.safety.environments).Count -eq 2 -and @($inventory.safety.environmentAttachments).Count -eq 1 -and
        $inventory.safety.environmentAttachments[0].name -ceq 'qual-share' -and
        $inventory.safety.originalApp.latestRevisionName -ceq 'vlite-ha-test-20261126--r7') 'Safety projection incomplete'
    $qual = @($inventory.safety.environments | Where-Object { $_.id -ceq $environment })[0]
    Assert ($qual.infrastructureResourceGroup -ceq 'ME_vlite-ha-qual-env-20261128_vlite-ha-test-20261126_westus2' -and
        ($qual.workloadProfiles -join ',') -ceq 'Consumption/Consumption') 'Qual environment projection wrong'
    $baseline = Read-VLiteS8Baseline $plan $transport
    Assert ($baseline.resources.Count -eq 7) 'Fake ARM baseline refused'
    Refuses { & $transport @{ action = 'Inventory'; environmentId = $script:VLiteS8Originals[2].id } } 'reused qual environment'
    $reference = ConvertTo-VLiteS8Canonical $inventory
    $arm.PageSize = 1
    $paged = & $transport @{ action = 'Inventory'; environmentId = $environment }
    Assert ((ConvertTo-VLiteS8Canonical $paged) -ceq $reference) 'Paging changed the inventory'
    Assert (@($arm.Requests | Where-Object { $_.path -clike '*skiptoken*' }).Count -ge 8) 'Lists were not paged'
    foreach ($index in 1..60) {
        $arm.Groups.Add(@{ id = "/subscriptions/$subscription/resourceGroups/filler-$index"; name = "filler-$index"; location = 'westus2'; tags = @{} })
    }
    Refuses { & $transport @{ action = 'Inventory'; environmentId = $environment } } 'page limit'
    $arm = New-VLiteS8FakeArm
    $transport = New-TestTransport $arm
    $arm.PageSize = 2
    $arm.ForeignNextLink = $true
    Refuses { & $transport @{ action = 'Inventory'; environmentId = $environment } } 'nextLink outside the S8 subscription'
    $arm.ForeignNextLink = $false
    $arm.PageSize = 100
    foreach ($fault in @(@("$root/resources?*", 500, '', 'ARM list failed', 7), @("$root/resources?*", 200, '{"items":[]}', 'malformed ARM list page'),
        @("$root/resources?*", 200, '{"value":[{"name":"x"}]}', 'malformed ARM list item'),
        @("$root/resources?*", 200, '{"value":{"id":"x"}}', 'malformed ARM list page'),
        @("$root/resources?*", 200, (ConvertTo-Json -InputObject @{ value = @(@{ id = "/subscriptions/$subscription/resourceGroups/other/providers/Microsoft.App/jobs/x"; name = 'x'; type = 'Microsoft.App/jobs' }) } -Depth 5 -Compress), 'outside the group'),
        @("$root/providers/Microsoft.Authorization/roleAssignments?*", 200, '{"value":[{"id":"x","properties":{}}]}', 'malformed role assignment'),
        @("$environment/httpRouteConfigs?*", 403, (ConvertTo-ErrorBody 'AuthorizationFailed'), 'ARM list failed'),
        @("$($environment)?api-version=*", 500, '', 'environment projection failed', 7),
        @("$($originalApp)?api-version=*", 404, (ConvertTo-ErrorBody 'ResourceNotFound'), 'original app projection failed'))) {
        # M9 (batch 74): a GET's 500 is sent again, so only one that lasts past its 6 re-sends fails the inventory.
        $times = 1; if ($fault.Count -gt 4) { $times = $fault[4] }
        Add-Fault $arm GET $fault[0] $fault[1] $fault[2] $times
        Refuses { & $transport @{ action = 'Inventory'; environmentId = $environment } } $fault[3]
        $arm.Faults.Clear()
    }
    # A storage or Dapr component that names the run is a shared reference; routes and run grants show up too.
    $arm.Storages.Add(@{ id = "$environment/storages/run-share"; name = 'run-share'
        properties = @{ azureFile = @{ accountName = "vhas8$runId"; shareName = 'data'; accessMode = 'ReadWrite' } } })
    $shared = & $transport @{ action = 'Inventory'; environmentId = $environment }
    Assert (@($shared.sharedReferences).Count -eq 1 -and $shared.sharedReferences[0].name -ceq 'run-share') 'Run storage reference not reported'
    Refuses { Read-VLiteS8Baseline $plan $transport } 'shared references'
    $arm.Storages.RemoveAt(1)
    $arm.Dapr.Add(@{ id = "$environment/daprComponents/pubsub"; name = 'pubsub'; properties = @{ metadata = @(@{ name = 'queue'; value = "vha-s8-$runId-w0" }) } })
    Assert (@((& $transport @{ action = 'Inventory'; environmentId = $environment }).sharedReferences).Count -eq 1) 'Run Dapr reference not reported'
    $arm.Dapr.Clear()
    $arm.Routes.Add(@{ id = "$environment/httpRouteConfigs/r1"; name = 'r1'; properties = @{} })
    Refuses { Read-VLiteS8Baseline $plan $transport } 'routes'
    $arm.Routes.Clear()
    $runGrant = $grants[5]
    Add-VLiteS8FakeArmItem $arm $runGrant.id 'Microsoft.Authorization/roleAssignments' @{ name = $runGrant.name; tags = @{}
        properties = @{ scope = $runGrant.scope; roleDefinitionId = $runGrant.roleDefinitionId; principalId = $principal } }
    $withGrant = & $transport @{ action = 'Inventory'; environmentId = $environment }
    Assert (@($withGrant.assignments).Count -eq 1 -and $withGrant.assignments[0].id -ceq $runGrant.id -and
        $withGrant.assignments[0].scope -ceq $runGrant.scope) 'A grant under the group was not reported with its exact ID and scope'
    Refuses { Read-VLiteS8Baseline $plan $transport } 'baseline RG/descendant grant present'
    $null = $arm.Items.Remove($runGrant.id)
    $arm.Items[$originalApp].doc.tags.vliteMeasurement = 'other-run'
    Refuses { Read-VLiteS8Baseline $plan $transport } 'measurement tag'
    $arm.Items[$originalApp].doc.tags.Remove('vliteMeasurement')
    Add-VLiteS8FakeArmItem $arm "$root/providers/Microsoft.App/jobs/foreign" 'Microsoft.App/jobs' @{ name = 'foreign'; tags = @{}; properties = @{} }
    Refuses { Read-VLiteS8Baseline $plan $transport } 'seven decision-20\(e\) originals'
    $null = $arm.Items.Remove("$root/providers/Microsoft.App/jobs/foreign")
    $arm.Items[$environment].doc.properties.vnetConfiguration.internal = $true
    $drift = & $transport @{ action = 'Inventory'; environmentId = $environment }
    Assert ((ConvertTo-VLiteS8Canonical $drift.safety) -cne (ConvertTo-VLiteS8Canonical $inventory.safety)) 'Environment drift not visible in the safety projection'

    # An offline lifecycle: baseline, ledgered creates, cleanup, postflight, then the same from files.
    $arm = New-VLiteS8FakeArm
    $transport = New-TestTransport $arm
    $baseline = Read-VLiteS8Baseline $plan $transport
    $baselinePath = Join-Path $scratch 'baseline.json'
    $baselineHash = Save-VLiteS8Baseline $baselinePath $plan $baseline
    Assert ($baselineHash -ceq (Get-VLiteS8Sha256 ([IO.File]::ReadAllBytes($baselinePath)))) 'Baseline file hash mismatch'
    Refuses { Save-VLiteS8Baseline $baselinePath $plan $baseline } 'exists'
    $ledgerPath = Join-Path $scratch 'ledger.jsonl'
    $persist = New-VLiteS8LedgerWriter $ledgerPath
    $ledger = [Collections.Generic.List[object]]::new()
    $runTags = @{ vliteMeasurement = $runId; vliteMeasurementOwner = 'ha-harness'; vliteMeasurementExpires = $plan.expires }
    $grantRow = @($grants | Where-Object { $_.scope -ceq $ids.containers['s8-data'] -and $_.assigneeRole -ceq 'w0' })[0]
    $principals = @{}
    foreach ($id in @($ids.identities.w0, $ids.account, $ids.containers['s8-data'], $grantRow.id, $ids.apps.w0)) {
        $entry = Get-VLiteS8OwnedEntry $plan $id
        $operation = New-VLiteS8Guid "operation|$id"
        $bodySha = Get-VLiteS8Sha256 ($utf8.GetBytes("desired|$id"))
        $principal = if ($entry.type -ceq 'Microsoft.Authorization/roleAssignments') { $principals[$entry.assigneeId] } else { $null }
        $intent = Add-VLiteS8LedgerIntent $plan $ledger $id $operation $bodySha $transport $persist -PrincipalId $principal
        $tags = $runTags.Clone()
        $tags.vliteMeasurementOperation = $operation; $tags.vliteMeasurementPlan = $plan.planSha256; $tags.vliteMeasurementBody = $bodySha
        $request = switch ($entry.type) {
            'Microsoft.Storage/storageAccounts/blobServices/containers' {
                @{ properties = @{ publicAccess = 'None'; metadata = @{ vliteMeasurementOperation = $operation
                    vliteMeasurementPlan = $plan.planSha256; vliteMeasurementBody = $bodySha } } } }
            'Microsoft.Authorization/roleAssignments' {
                @{ properties = @{ roleDefinitionId = $entry.roleDefinitionId; principalId = $principals[$entry.assigneeId]
                    principalType = 'ServicePrincipal'; description = "vlite-s8 operation=$operation plan=$($plan.planSha256) body=$bodySha" } } }
            default { @{ location = 'westus2'; tags = $tags; properties = @{} } }
        }
        $created = & $transport @{ action = 'CreateExact'; id = $id; body = (ConvertTo-Json -InputObject $request -Depth 10 -Compress) }
        Assert ($created.status -ceq 'Present' -and $created.settled) "Create of $id did not settle"
        if ($entry.type -ceq 'Microsoft.ManagedIdentity/userAssignedIdentities') { $principals[$id] = $created.principalId }
        $null = Resolve-VLiteS8Operation $plan $intent $transport $persist
        Assert ($intent.result -ceq 'Confirmed') "Created $id was not confirmed by its readback markers"
    }
    $during = & $transport @{ action = 'Inventory'; environmentId = $environment }
    Assert (@($during.resources).Count -eq 10 -and @($during.assignments).Count -eq 1 -and
        $during.assignments[0].id -ceq $grantRow.id) 'Run resources/grant missing from the inventory during the run'
    $cleanup = @{ evidenceExported = $true; processesStopped = $true; handlesClosed = $true; pinsSettled = $true
        operationsSettled = $true; evidenceManifestSha256 = ('e' * 64); planSha256 = $plan.planSha256 }
    $writesBefore = (Get-Writes $arm).Count
    Remove-VLiteS8Run $plan $ledger $baseline $transport $cleanup $persist
    $deletes = @(Get-Writes $arm | Select-Object -Skip $writesBefore | ForEach-Object { $_.path.Substring(0, $_.path.IndexOf('?')) })
    Assert (($deletes -join "`n") -ceq (@($grantRow.id, $ids.apps.w0, $ids.identities.w0, $ids.containers['s8-data'], $ids.account) -join "`n")) "Cleanup order wrong: $($deletes -join ', ')"
    Assert (@($ledger | Where-Object { $_.result -cne 'Absent' -or $_.cleanupState -cne 'Confirmed' }).Count -eq 0) 'Cleanup left an unconfirmed ledger entry'
    $counts = Test-VLiteS8Postflight $plan $baseline $ledger $transport
    Assert ($counts.resources -eq 7 -and $counts.tagged -eq 0 -and $counts.managedGroups -eq 1 -and $counts.roleAssignments -eq 0) 'Postflight is not 7/0/1/0'
    foreach ($write in Get-Writes $arm) {
        Assert ($write.path.Substring(0, $write.path.IndexOf('?')) -cin $owned) "Lifecycle write outside the plan: $($write.method) $($write.path)"
    }
    $reread = Read-VLiteS8Ledger $ledgerPath $plan
    Assert ($reread -is [Collections.Generic.List[object]] -and $reread.Count -eq 5) 'Ledger file did not rebuild five operations'
    Assert ((ConvertTo-VLiteS8Canonical @($reread)) -ceq (ConvertTo-VLiteS8Canonical @($ledger))) 'Ledger file state differs from the in-memory ledger'
    $stored = Read-VLiteS8BaselineFile $baselinePath $plan
    Assert ((ConvertTo-VLiteS8Canonical $stored) -ceq (ConvertTo-VLiteS8Canonical $baseline)) 'Stored baseline differs'
    $fileCounts = Test-VLiteS8Postflight $plan $stored $reread $transport
    Assert ((ConvertTo-VLiteS8Canonical $fileCounts) -ceq (ConvertTo-VLiteS8Canonical $counts)) 'Postflight from files differs'

    # Postflight reads only; the wrapper counts what it lets through.
    $counter = @{ calls = 0 }
    $readOnly = New-VLiteS8ReadOnlyTransport $transport $counter
    $writes = (Get-Writes $arm).Count
    Refuses { & $readOnly @{ action = 'DeleteExact'; id = $ids.apps.w0 } } 'postflight is read-only'
    Refuses { & $readOnly @{ action = 'CreateExact'; id = $ids.apps.w0; body = '{}' } } 'postflight is read-only'
    Assert ($counter.calls -eq 0 -and (Get-Writes $arm).Count -eq $writes) 'Read-only wrapper let a write through'
    $null = & $readOnly @{ action = 'GetExact'; id = $ids.apps.w0 }
    $null = & $readOnly @{ action = 'Inventory'; environmentId = $environment }
    Assert ($counter.calls -eq 2) 'Read-only wrapper did not count its calls'

    # Ledger files: exact records, bound to the plan, one operation per resource, a fixed identity.
    $lines = @([IO.File]::ReadAllText($ledgerPath).TrimEnd("`n").Split([char]10))
    Assert ($lines.Count -ge 15) 'Expected the full transition history in the ledger file'
    function Write-Ledger([string[]]$Lines, [string]$Tail = "`n") {
        $path = Join-Path $scratch ('ledger-' + [guid]::NewGuid().ToString('N') + '.jsonl')
        [IO.File]::WriteAllText($path, (($Lines -join "`n") + $Tail), $utf8)
        return $path
    }
    function Edit-Line([string]$Line, [scriptblock]$Edit) {
        $record = ConvertFrom-VLiteS8Json $Line
        & $Edit $record
        return (ConvertTo-VLiteS8Canonical $record)
    }
    $second = @(for ($i = 1; $i -lt $lines.Count; $i++) { if ((ConvertFrom-VLiteS8Json $lines[$i]).sequence -eq 2) { $i; break } })[0]
    Assert ($null -ne $second) 'No second operation in the ledger file'
    $emptyPath = Write-Ledger @() ''
    Assert ((Read-VLiteS8Ledger $emptyPath $plan).Count -eq 0) 'An empty ledger was refused'
    foreach ($case in @(
        @('torn tail', { Write-Ledger ($lines + @('{"runId":')) '' }, 'torn record'),
        @('no final newline', { Write-Ledger $lines '' }, 'torn record'),
        @('blank line', { Write-Ledger (@($lines[0], '') + $lines[1..($lines.Count - 1)]) }, 'line 2 is not a JSON object'),
        @('not JSON', { Write-Ledger (@($lines[0], '{bad') + $lines[1..($lines.Count - 1)]) }, 'line 2 is not valid JSON'),
        @('duplicate key', { Write-Ledger @($lines[0].Replace('{"apiVersion"', '{"result":"Absent","apiVersion"')) }, 'not valid JSON'),
        @('unknown field', { Write-Ledger @(Edit-Line $lines[0] { param($r) $r.note = 'x' }) }, 'unknown field note'),
        @('missing field', { Write-Ledger @(Edit-Line $lines[0] { param($r) $r.Remove('etag') }) }, 'missing etag'),
        @('other plan', { Write-Ledger @(Edit-Line $lines[0] { param($r) $r.planSha256 = ('b' * 64) }) }, 'bound to another plan'),
        @('other run', { Write-Ledger @(Edit-Line $lines[0] { param($r) $r.runId = 'ffffffffffff' }) }, 'bound to another plan'),
        @('original resource', { Write-Ledger @(Edit-Line $lines[0] { param($r) $r.resourceId = $originalApp }) }, 'not exact plan-owned'),
        @('opens confirmed', { Write-Ledger @(Edit-Line $lines[0] { param($r) $r.result = 'Confirmed' }) }, 'does not open a new operation'),
        @('opens mid-cleanup', { Write-Ledger @(Edit-Line $lines[0] { param($r) $r.cleanupState = 'Dispatched' }) }, 'does not open a new operation'),
        @('sequence gap', { Write-Ledger @(Edit-Line $lines[0] { param($r) $r.sequence = 2 }) }, 'does not open a new operation'),
        @('resource reused', { Write-Ledger (@($lines[0]) + @(Edit-Line $lines[$second] { param($r) $r.resourceId = $ids.identities.w0 })) }, 'does not open a new operation'),
        @('identity changed', { Write-Ledger @($lines[0], (Edit-Line $lines[1] { param($r) $r.desiredBodySha256 = ('f' * 64) })) }, "changes the operation's desiredBodySha256"),
        @('sequence changed', { Write-Ledger @($lines[0], (Edit-Line $lines[1] { param($r) $r.sequence = 9 })) }, "changes the operation's sequence"),
        @('unknown result', { Write-Ledger @(Edit-Line $lines[0] { param($r) $r.result = 'Done' }) }, 'result unknown'),
        @('baseline record', { Write-Ledger @(Edit-Line $lines[0] { param($r) $r.baseline = $true }) }, 'baseline record'),
        @('string sequence', { Write-Ledger @(Edit-Line $lines[0] { param($r) $r.sequence = '1' }) }, 'sequence must be a positive integer'),
        @('bad receipt hash', { Write-Ledger @(Edit-Line $lines[0] { param($r) $r.cleanupReceiptHash = 'x' }) }, 'cleanupReceiptHash'),
        @('not UTF-8', { $p = Join-Path $scratch 'bad-utf8.jsonl'; [IO.File]::WriteAllBytes($p, [byte[]](0x7b, 0xff, 0x7d, 0x0a)); $p }, 'not UTF-8')
    )) {
        $path = & $case[1]
        Refuses { Read-VLiteS8Ledger $path $plan } $case[2]
    }
    Refuses { Read-VLiteS8Ledger (Join-Path $scratch 'missing.jsonl') $plan } 'missing ledger file'
    Refuses { Read-VLiteS8Ledger (Join-Path $script:VLiteS8Repo 'ledger.jsonl') $plan } 'outside the checkout'
    Refuses { New-VLiteS8LedgerWriter (Join-Path $script:VLiteS8Repo 'deploy\ledger.jsonl') } 'outside the checkout'
    Refuses { Read-VLiteS8Ledger '' $plan } 'missing required input: ledger'
    $length = (Get-Item -LiteralPath $ledgerPath).Length
    Refuses { & $persist @{ runId = $runId } } 'ledger write is missing'
    Refuses { & $persist ((ConvertFrom-VLiteS8Json $lines[0]) + @{ note = 'x' }) } 'unknown field note'
    Assert ((Get-Item -LiteralPath $ledgerPath).Length -eq $length) 'A refused record reached the ledger file'

    # Baseline files: one schema, bound to the plan, the same inventory rules as a live baseline.
    function Write-BaselineFile([scriptblock]$Edit) {
        $document = Read-VLiteS8Json $baselinePath
        & $Edit $document
        $path = Join-Path $scratch ('baseline-' + [guid]::NewGuid().ToString('N') + '.json')
        [IO.File]::WriteAllText($path, (ConvertTo-VLiteS8Canonical $document), $utf8)
        return $path
    }
    foreach ($case in @(
        @({ param($d) $d.schema = 'vlite.s8-baseline/2' }, 'unknown baseline file schema'),
        @({ param($d) $d.note = 'x' }, 'exactly schema, runId, planSha256, capturedAtUtc and inventory'),
        @({ param($d) $d.Remove('capturedAtUtc') }, 'exactly schema'),
        @({ param($d) $d.planSha256 = ('b' * 64) }, 'bound to another plan'),
        @({ param($d) $d.runId = 'ffffffffffff' }, 'bound to another plan'),
        @({ param($d) $d.inventory.resources += @{ id = "$root/providers/Microsoft.App/jobs/foreign"; type = 'Microsoft.App/jobs'; name = 'foreign'; tags = @{} } }, 'seven decision-20\(e\) originals'),
        @({ param($d) $d.inventory.assignments = @(@{ id = "$($grants[5].id)"; scope = $grants[5].scope }) }, 'baseline RG/descendant grant present'),
        @({ param($d) $d.inventory.complete = $false }, 'incomplete/truncated'),
        @({ param($d) $d.inventory.safety = @{} }, 'safety/config projection missing')
    )) {
        $path = Write-BaselineFile $case[0]
        Refuses { Read-VLiteS8BaselineFile $path $plan } $case[1]
    }
    Refuses { Read-VLiteS8BaselineFile (Join-Path $scratch 'missing.json') $plan } 'missing baseline file'
    Refuses { Read-VLiteS8BaselineFile (Join-Path $script:VLiteS8Repo 'baseline.json') $plan } 'outside the checkout'
    Refuses { Save-VLiteS8Baseline (Join-Path $scratch 'other.json') $plan (@{ complete = $false }) } 'incomplete/truncated'
    Assert (-not (Test-Path -LiteralPath (Join-Path $scratch 'other.json'))) 'A refused baseline was written'
    # Safety regressions run independently so the red run reports every failing check.
    $safetyFailures = [Collections.Generic.List[string]]::new()
    function Safety([string]$Name, [scriptblock]$Test) {
        try { & $Test; Write-Output "PASS $Name" } catch { $safetyFailures.Add($Name); Write-Output "FAIL $Name : $($_.Exception.Message)" }
    }
    function New-SafetyFixture {
        $a = New-VLiteS8FakeArm
        $t = New-TestTransport $a
        @{ arm = $a; transport = $t; baseline = (Read-VLiteS8Baseline $plan $t)
            ledger = [Collections.Generic.List[object]]::new() }
    }
    function Add-SafetyIdentity($F, [string]$Role = 'w0', [scriptblock]$Persist = { param($r) }) {
        Invoke-VLiteS8Create $plan $F.ledger (Get-VLiteS8OwnedEntry $plan $ids.identities[$Role]) $F.transport $Persist
    }
    foreach ($enforce in @($true, $false)) {
        Safety "F1 same-ID create enforce=$enforce" {
            $f = New-SafetyFixture
            $type = 'Microsoft.ManagedIdentity/userAssignedIdentities'
            if ($null -eq $f.arm.EnforceCreate) { $f.arm.EnforceCreate = @{} }
            $f.arm.EnforceCreate[$type] = $enforce
            $insert = {
                param($r)
                if ($r.result -ceq 'Dispatched') {
                    Add-VLiteS8FakeArmItem $f.arm $r.resourceId $r.resourceType @{
                        name = 'foreign'; tags = @{ owner = 'foreign' }; properties = @{} }
                }
            }
            Refuses { Add-SafetyIdentity $f w0 $insert } 'Unknown|foreign'
            Assert ($f.ledger[0].result -ceq 'Unknown') 'F1 adopted a same-ID resource'
            $put = @($f.arm.Requests | Where-Object { $_.method -ceq 'PUT' })[0]
            Assert ($put.headers['If-None-Match'] -ceq '*') 'F1 missing create precondition'
            if ($enforce) { Assert ($f.arm.Items[$ids.identities.w0].doc.tags.owner -ceq 'foreign') 'F1 overwrote foreign tags' }
            Refuses { Remove-VLiteS8Run $plan $f.ledger $f.baseline $f.transport $cleanup { param($r) } } 'Unknown|foreign'
            Assert (@($f.arm.Requests | Where-Object { $_.method -ceq 'DELETE' }).Count -eq 0) 'F1 deleted foreign resource'
        }
    }
    Safety 'F2 conditional DELETE retains replacement' {
        $f = New-SafetyFixture
        $null = Add-SafetyIdentity $f
        Assert ($null -ne $f.ledger[0].etag) 'F2 ETag not journaled'
        $a = $f.arm
        $send = {
            param($m, $p, $b, $h)
            if ($m -ceq 'DELETE') {
                Add-VLiteS8FakeArmItem $a $ids.identities.w0 'Microsoft.ManagedIdentity/userAssignedIdentities' @{
                    name = 'foreign'; tags = @{ owner = 'foreign' }; properties = @{} }
            }
            Invoke-VLiteS8FakeArm $a $m $p $b $h
        }.GetNewClosure()
        $f.transport = New-VLiteS8ArmTransport -Send $send -OwnedIds $owned -Sleep $sleep -PollSeconds 1 -DeadlineSeconds 3
        Refuses { Remove-VLiteS8Run $plan $f.ledger $f.baseline $f.transport $cleanup { param($r) } } '412|foreign'
        Assert ($a.Items.ContainsKey($ids.identities.w0)) 'F2 deleted a foreign replacement'
        $delete = @($a.Requests | Where-Object { $_.method -ceq 'DELETE' })[0]
        Assert ($delete.headers['If-Match'] -ceq $f.ledger[0].etag) 'F2 missing delete precondition'
    }
    Safety 'F2 incarnation blocks marker-preserving replacement' {
        $f = New-SafetyFixture
        $null = Add-SafetyIdentity $f
        $doc = Copy-VLiteS8FakeArmValue $f.arm.Items[$ids.identities.w0].doc
        Add-VLiteS8FakeArmItem $f.arm $ids.identities.w0 'Microsoft.ManagedIdentity/userAssignedIdentities' $doc
        Refuses { Remove-VLiteS8Run $plan $f.ledger $f.baseline $f.transport $cleanup { param($r) } } 'createdAt|foreign'
        Assert (@($f.arm.Requests | Where-Object { $_.method -ceq 'DELETE' }).Count -eq 0) 'F2 replacement reached DELETE'
    }
    Safety 'F3 surviving subscription run grant is reported, not deleted' {
        $f = New-SafetyFixture
        $null = Add-SafetyIdentity $f
        $foreignGrant = "/subscriptions/$subscription/providers/Microsoft.Authorization/roleAssignments/55555555-5555-4555-8555-555555555555"
        $f.arm.Inherited.Add(@{ id = $foreignGrant; properties = @{ scope = "/subscriptions/$subscription"
            principalId = $f.ledger[0].principalId; roleDefinitionId = 'fixture' } })
        Remove-VLiteS8Run $plan $f.ledger $f.baseline $f.transport $cleanup { param($r) }
        Refuses { Test-VLiteS8Postflight $plan $f.baseline $f.ledger $f.transport } ([regex]::Escape($foreignGrant))
        Assert (@($f.arm.Inherited | Where-Object { $_.id -ceq $foreignGrant }).Count -eq 1) 'F3 automatically deleted foreign-scope grant'
        Assert (@($f.arm.Requests | Where-Object { $_.method -ceq 'DELETE' -and $_.path -clike "$foreignGrant*" }).Count -eq 0) 'F3 attempted outside-RG delete'
    }
    Safety 'F4 durable interrupted delete resumes remaining cleanup' {
        $f = New-SafetyFixture
        $null = Add-SafetyIdentity $f
        $null = Add-SafetyIdentity $f gw
        $path = Join-Path $scratch 'safety-delete.jsonl'
        $disk = New-VLiteS8LedgerWriter $path
        # Replay the initial states to a durable journal, then inject one failed terminal append.
        foreach ($r in $f.ledger) {
            $opening = Copy-VLiteS8FakeArmValue $r; $opening.result = 'Planned'; & $disk $opening
            & $disk $r
        }
        $fault = @{ once = $true }
        $crash = { param($r)
            if ($r.result -ceq 'Absent' -and $fault.once) { $fault.once = $false; throw 'fixture terminal append failed' }
            & $disk $r
        }.GetNewClosure()
        Refuses { Remove-VLiteS8Run $plan $f.ledger $f.baseline $f.transport $cleanup $crash } 'fixture terminal append'
        $f.ledger = Read-VLiteS8Ledger $path $plan
        Remove-VLiteS8Run $plan $f.ledger $f.baseline $f.transport $cleanup $disk
        Assert (@($f.ledger | Where-Object { $_.result -ceq 'Absent' -and $_.cleanupState -ceq 'Confirmed' }).Count -eq 2) 'F4 cleanup did not resume'
    }
    Safety 'F4 reconciler refuses foreign object' {
        $f = New-SafetyFixture
        $r = Add-SafetyIdentity $f
        $r.cleanupState = 'Unknown'
        $r.deleteAccepted = $true
        $f.arm.Items[$r.resourceId].doc.tags.owner = 'foreign'
        $f.arm.Items[$r.resourceId].doc.tags.vliteMeasurementOwner = 'foreign'
        Refuses { Remove-VLiteS8Run $plan $f.ledger $f.baseline $f.transport $cleanup { param($r) } } 'foreign'
        Assert (@($f.arm.Requests | Where-Object { $_.method -ceq 'DELETE' }).Count -eq 0) 'F4 re-deleted foreign object'
    }
    Safety 'F5 phase two rejects NSG rule drift' {
        $f = New-SafetyFixture
        $nsg = @($script:VLiteS8Originals | Where-Object { $_.type -ceq 'Microsoft.Network/networkSecurityGroups' })[0].id
        $f.arm.Items[$nsg].doc.properties.securityRules = @(@{ name = 'allow-all'; properties = @{ access = 'Allow' } })
        Add-VLiteS8FakeArmItem $f.arm $ids.registry 'Microsoft.ContainerRegistry/registries' @{
            name = 'registry'; tags = @{ vliteMeasurement = $runId }; properties = @{} }
        $phasePlan = Copy-VLiteS8FakeArmValue $plan; $phasePlan.image = @{ registryId = $ids.registry }
        Refuses { Assert-VLiteS8PhaseTwoStart $phasePlan $f.baseline $f.transport } 'baseline'
    }
    foreach ($kind in @('resource', 'group')) {
        Safety "F5 postflight rejects ordinary $kind tag drift" {
            $f = New-SafetyFixture
            if ($kind -ceq 'resource') { $f.arm.Items[$originalApp].doc.tags.owner = 'drift' }
            else { $f.arm.Groups[0].tags.owner = 'drift' }
            Refuses { Test-VLiteS8Postflight $plan $f.baseline $f.ledger $f.transport } 'baseline|changed|drift'
        }
    }
    foreach ($reconcile in @($false, $true)) {
        Safety "F6 running DELETE cannot settle on 404 reconcile=$reconcile" {
            $f = New-SafetyFixture
            $r = Add-SafetyIdentity $f
            $url = "https://management.azure.com/subscriptions/$subscription/providers/Microsoft.ManagedIdentity/locations/westus2/operations/safety?api-version=2023-01-31"
            $a = $f.arm; $poll = @{ count = 0 }
            $send = {
                param($m, $p, $b, $h)
                if ($p -ceq $url.Substring('https://management.azure.com'.Length)) {
                    $poll.count++
                    return (New-VLiteS8FakeArmResponse 200 @{ status = $(if ($poll.count -eq 1) { 'InProgress' } else { 'Failed' }) })
                }
                if ($m -ceq 'DELETE') {
                    $null = $a.Items.Remove($r.resourceId)
                    return @{ StatusCode = 202; Body = ''; Headers = @{ 'Azure-AsyncOperation' = $url; 'Retry-After' = '1' } }
                }
                Invoke-VLiteS8FakeArm $a $m $p $b $h
            }.GetNewClosure()
            $f.transport = New-VLiteS8ArmTransport -Send $send -OwnedIds $owned -Sleep $sleep -PollSeconds 1 -DeadlineSeconds 3
            if ($reconcile) {
                $r.cleanupState = 'Unknown'; $r.deleteAccepted = $true; $r.deleteOperationUrl = $url
                $r.deleteOperationKind = 'AzureAsyncOperation'
                $null = $a.Items.Remove($r.resourceId)
            }
            Refuses { Remove-VLiteS8Run $plan $f.ledger $f.baseline $f.transport $cleanup { param($r) } } 'operation.*Failed'
            Assert ($poll.count -eq 2 -and $r.cleanupState -cne 'Confirmed') 'F6 accepted absence before terminal operation'
        }
    }
    Safety 'F6 foreign operation URL refuses before credentialed GET' {
        $f = New-SafetyFixture
        $a = $f.arm
        $send = {
            param($m, $p, $b, $h)
            if ($m -ceq 'DELETE') { return @{ StatusCode = 202; Body = ''; Headers = @{ Location = "https://foreign.invalid/subscriptions/$subscription/operations/x" } } }
            Invoke-VLiteS8FakeArm $a $m $p $b $h
        }.GetNewClosure()
        $t = New-VLiteS8ArmTransport -Send $send -OwnedIds $owned -Sleep $sleep -PollSeconds 1 -DeadlineSeconds 3
        Refuses { & $t @{ action = 'DeleteExact'; id = $ids.identities.w0 } } 'operation URL'
    }
    Safety 'F1 create 412 never confirms' {
        $f = New-SafetyFixture
        $other = New-SafetyFixture
        $null = Add-SafetyIdentity $other
        $matching = Copy-VLiteS8FakeArmValue $other.arm.Items[$ids.identities.w0].doc
        $race = { param($r)
            if ($r.result -ceq 'Dispatched') {
                Add-VLiteS8FakeArmItem $f.arm $r.resourceId $r.resourceType $matching
            }
        }
        Refuses { Add-SafetyIdentity $f w0 $race } 'Unknown'
        Assert ($f.ledger[0].result -ceq 'Unknown') 'F1 412 confirmed'
        Refuses { Resolve-VLiteS8Operation $plan $f.ledger[0] $f.transport { param($r) } } 'foreign'
    }
    Safety 'F2 ignoring DELETE precondition retains documented residual' {
        $f = New-SafetyFixture
        $r = Add-SafetyIdentity $f
        $f.arm.EnforceDelete[$r.resourceType] = $false
        $t = New-TestTransport $f.arm
        $receipt = & $t @{ action = 'DeleteExact'; id = $r.resourceId; etag = '"wrong-etag"' }
        Assert ($receipt.status -ceq 'Absent') 'Ignoring provider must model the exclusive-use residual, not pretend header support'
    }
    Safety 'F1 missing systemData is explicit markers-only evidence' {
        $f = New-SafetyFixture
        $f.arm.OmitSystemData['Microsoft.ManagedIdentity/userAssignedIdentities'] = $true
        $r = Add-SafetyIdentity $f
        Assert ($r.ownershipProof -ceq 'markers-only' -and $null -eq $r.createdAt) 'Missing systemData proof not disclosed'
        Assert ($r.exclusiveResourceGroup -eq $false) 'Offline fixture invented an exclusive-use attestation'
    }
    Safety 'F2 precondition conflicts never replay or adopt' {
        foreach ($status in @(409, 412)) {
            $f = New-SafetyFixture
            $r = Add-SafetyIdentity $f
            Add-Fault $f.arm DELETE "$($r.resourceId)?*" $status (ConvertTo-ErrorBody 'Conflict')
            Refuses { Remove-VLiteS8Run $plan $f.ledger $f.baseline $f.transport $cleanup { param($r) } } "HTTP $status"
            Refuses { Remove-VLiteS8Run $plan $f.ledger $f.baseline $f.transport $cleanup { param($r) } } 'foreign'
            Assert (@($f.arm.Requests | Where-Object { $_.method -ceq 'DELETE' }).Count -eq 1) 'Conflict retried a DELETE'
        }
    }
    Safety 'F4 no durable receipt cannot settle a bare 404' {
        $f = New-SafetyFixture
        $r = Add-SafetyIdentity $f
        $r.cleanupState = 'Dispatched'
        $null = $f.arm.Items.Remove($r.resourceId)
        Refuses { Remove-VLiteS8Run $plan $f.ledger $f.baseline $f.transport $cleanup { param($r) } } 'bare 404'
    }
    Safety 'F4 owned present reconciliation remains durably pending until deleted' {
        $f = New-SafetyFixture
        $r = Add-SafetyIdentity $f
        $r.cleanupState = 'Dispatched'
        $states = [Collections.Generic.List[string]]::new()
        $persist = { param($record) $states.Add($record.cleanupState) }.GetNewClosure()
        Remove-VLiteS8Run $plan $f.ledger $f.baseline $f.transport $cleanup $persist
        Assert ($r.result -ceq 'Absent' -and $r.cleanupState -ceq 'Confirmed' -and
            -not $states.Contains('NotStarted')) 'F4 reconciler erased a durable pending deletion'
    }
    Safety 'F3 principal discovery pages all scopes without unrelated grants' {
        $f = New-SafetyFixture
        $r = Add-SafetyIdentity $f
        foreach ($index in 1..4) {
            $scope = "/subscriptions/$subscription/resourceGroups/foreign-$index"
            $f.arm.Inherited.Add(@{ id = "$scope/providers/Microsoft.Authorization/roleAssignments/$(New-VLiteS8Guid "outside-$index")"
                properties = @{ scope = $scope; principalId = $r.principalId; roleDefinitionId = 'fixture' } })
        }
        $found = & $f.transport @{ action = 'PrincipalAssignments'; principalId = $r.principalId }
        Assert (@($found).Count -eq 4 -and @($found | Where-Object { $_.properties.principalId -cne $r.principalId }).Count -eq 0) 'F3 incomplete or unfiltered principal discovery'
    }
    Safety 'F6 operation URL guards and principal GUID guards do not send' {
        foreach ($url in @("http://management.azure.com/subscriptions/$subscription/operations/x",
            "https://management.azure.com@foreign.invalid/subscriptions/$subscription/operations/x",
            "https://management.azure.com/subscriptions/$subscription/../../other/operations/x",
            "https://management.azure.com/subscriptions/$subscription/operations/x#fragment",
            "https://management.azure.com/subscriptions/$subscription/operations/%2foutside",
            'https://management.azure.com/subscriptions/00000000-0000-0000-0000-000000000000/operations/x')) {
            Refuses { Get-VLiteS8ArmOperationPath $url } 'operation URL'
        }
        foreach ($principal in @('x', "' or true", 'AAAAAAAA-AAAA-4AAA-8AAA-AAAAAAAAAAAA', '../x')) {
            Refuses { Get-VLiteS8PrincipalAssignmentsPath $principal } 'GUID'
        }
        $a = New-VLiteS8FakeArm
        $state = @{ Send = $a.Send }
        $list = "/subscriptions/$subscription/providers/Microsoft.Authorization/roleAssignments"
        foreach ($query in @('api-version=2022-04-01', 'api-version=2022-04-01&%24filter=anything',
            'api-version=2022-04-01&%24filter=principalId%20eq%20%27bad%27',
            'api-version=2022-04-01&extra=x', 'api-version=2022-04-01&api-version=2022-04-01')) {
            Refuses { Invoke-VLiteS8Arm $state GET "$($list)?$query" $null } 'principal-scoped assignment list'
        }
        Assert ($a.Requests.Count -eq 0) 'Principal query guard reached ARM'
    }
    Safety 'F6 successful operation is polled before exact absence and honors Retry-After' {
        $f = New-SafetyFixture
        $a = $f.arm
        $r = Add-SafetyIdentity $f
        $r.cleanupState = 'Dispatched'
        $a.DeleteDelay = 1
        # A storage-type async DELETE is not needed: this injected accepted response is independent of its resource.
        $url = "https://management.azure.com/subscriptions/$subscription/providers/Microsoft.Test/operations/independent?api-version=2024-01-01"
        $poll = @{ count = 0; absentReads = 0 }
        $send = {
            param($m, $p, $b, $h)
            if ($m -ceq 'DELETE') {
                $null = $a.Items.Remove($r.resourceId)
                return @{ StatusCode = 202; Body = ''; Headers = @{ 'Azure-AsyncOperation' = $url; 'Retry-After' = '2' } }
            }
            if ($p -ceq $url.Substring('https://management.azure.com'.Length)) {
                $poll.count++
                return @{ StatusCode = 200; Body = '{"status":"Succeeded"}'; Headers = @{} }
            }
            if ($p -clike "$($r.resourceId)?*") {
                Assert ($poll.count -eq 1) 'F6 exact absence queried before operation completed'
                $poll.absentReads++
            }
            Invoke-VLiteS8FakeArm $a $m $p $b $h
        }.GetNewClosure()
        $script:Sleeps.Clear()
        $t = New-VLiteS8ArmTransport -Send $send -OwnedIds $owned -Sleep $sleep -PollSeconds 1 -DeadlineSeconds 3
        $deleted = & $t @{ action = 'DeleteExact'; id = $r.resourceId
            onAccepted = (New-VLiteS8AcceptedCallback $r { param($r) } -Delete) }
        Assert ($deleted.status -ceq 'Absent' -and $poll.absentReads -eq 1 -and $script:Sleeps[0] -eq 2) 'F6 polling or Retry-After incorrect'
        Assert ($r.deleteAccepted -eq $true -and $r.deleteOperationUrl -ceq $url -and
            $r.deleteOperationKind -ceq 'AzureAsyncOperation') 'F6 accepted operation not journaled with its kind'
    }
    Safety 'F6 accepted DELETE without operation header cannot settle absence' {
        foreach ($status in @(201, 202)) {
            $send = { param($m, $p, $b, $h) @{ StatusCode = $status; Body = ''; Headers = @{} } }.GetNewClosure()
            $t = New-VLiteS8ArmTransport -Send $send -OwnedIds $owned -Sleep $sleep -PollSeconds 1 -DeadlineSeconds 3
            Refuses { & $t @{ action = 'DeleteExact'; id = $ids.identities.w0 } } 'no operation URL'
        }
    }
    # Owner review S1-S5 (coordinator, 2026-12-03): Location polls, settled create operations,
    # failed-delete reconciliation, the subnet projection, and the checks the extra mutants needed.
    $armHost = 'https://management.azure.com'
    function New-RecordingPersist($Records) { return { param($x) $Records.Add((Copy-VLiteS8FakeArmValue $x)) }.GetNewClosure() }
    Safety 'S1 Location create polls 202 then 200 and confirms' {
        $f = New-SafetyFixture
        $a = $f.arm
        $loc = "/subscriptions/$subscription/providers/Microsoft.Storage/locations/westus2/asyncoperations/s1a?monitor=true&api-version=2023-05-01"
        $records = [Collections.Generic.List[object]]::new()
        $state = @{ polls = 0; journaledFirst = $false }
        $send = {
            param($m, $p, $b, $h)
            if ($p -ceq $loc) {
                $state.polls++
                if ($state.polls -eq 1) {
                    $state.journaledFirst = @($records | Where-Object { $_.operationUrl -ceq "$armHost$loc" -and $_.operationKind -ceq 'Location' }).Count -gt 0
                    return @{ StatusCode = 202; Body = ''; Headers = @{ 'Retry-After' = '17' } }
                }
                return (Invoke-VLiteS8FakeArm $a 'GET' "$($ids.account)?api-version=2023-05-01" $null @{})
            }
            $response = Invoke-VLiteS8FakeArm $a $m $p $b $h
            if ($m -ceq 'PUT' -and $p -clike "$($ids.account)?*") {
                $a.Items[$ids.account].pending = 0
                return @{ StatusCode = 202; Body = ''; Headers = @{ Location = "$armHost$loc"; 'Retry-After' = '17' } }
            }
            $response
        }.GetNewClosure()
        $t = New-VLiteS8ArmTransport -Send $send -OwnedIds $owned -Sleep $sleep -PollSeconds 1 -DeadlineSeconds 60
        $r = Invoke-VLiteS8Create $plan $f.ledger (Get-VLiteS8OwnedEntry $plan $ids.account) $t (New-RecordingPersist $records)
        Assert ($r.result -ceq 'Confirmed' -and $state.polls -eq 2) "S1 Location create not polled 202 then 200 once: $($state.polls) polls"
        Assert $state.journaledFirst 'S5 create operation URL and kind not durable before the first poll'
        Assert ($null -eq $r.operationUrl -and $null -eq $r.operationKind) 'S2 confirmed create kept its operation URL'
    }
    Safety 'S1 Location delete polls 202 then 204 and confirms absence' {
        $f = New-SafetyFixture
        $r = Add-SafetyIdentity $f
        $a = $f.arm
        $loc = "/subscriptions/$subscription/providers/Microsoft.App/locations/westus2/containerappOperationResults/s1b?api-version=2024-03-01"
        $records = [Collections.Generic.List[object]]::new()
        $state = @{ polls = 0; journaledFirst = $false }
        $send = {
            param($m, $p, $b, $h)
            if ($p -ceq $loc) {
                $state.polls++
                if ($state.polls -eq 1) {
                    $state.journaledFirst = @($records | Where-Object { $_.deleteAccepted -eq $true -and
                        $_.deleteOperationUrl -ceq "$armHost$loc" -and $_.deleteOperationKind -ceq 'Location' }).Count -gt 0
                    return @{ StatusCode = 202; Body = ''; Headers = @{ 'Retry-After' = '2' } }
                }
                $null = $a.Items.Remove($r.resourceId)
                return @{ StatusCode = 204; Body = ''; Headers = @{} }
            }
            if ($m -ceq 'DELETE') { return @{ StatusCode = 202; Body = ''; Headers = @{ Location = "$armHost$loc"; 'Retry-After' = '1' } } }
            Invoke-VLiteS8FakeArm $a $m $p $b $h
        }.GetNewClosure()
        $t = New-VLiteS8ArmTransport -Send $send -OwnedIds $owned -Sleep $sleep -PollSeconds 1 -DeadlineSeconds 60
        Remove-VLiteS8Run $plan $f.ledger $f.baseline $t $cleanup (New-RecordingPersist $records)
        Assert ($r.result -ceq 'Absent' -and $r.cleanupState -ceq 'Confirmed' -and $state.polls -eq 2) "S1 Location delete not polled 202 then 204: $($state.polls) polls"
        Assert $state.journaledFirst 'S5 delete receipt not durable before the first operation poll'
    }
    Safety 'S1 Location error status refuses and stays pending' {
        # M9 (batch 74): an error status refuses at once; a transient one (a 500) is read again until the poll's own
        # deadline, then refuses. Either way the delete stays pending with its kind.
        foreach ($case in @(@(409, 'Conflict', 'operation poll failed: HTTP 409 Conflict'), @(500, 'InternalServerError', 'ARM operation not settled before the deadline'))) {
            $f = New-SafetyFixture
            $r = Add-SafetyIdentity $f
            $a = $f.arm
            $loc = "/subscriptions/$subscription/providers/Microsoft.App/locations/westus2/containerappOperationResults/s1c?api-version=2024-03-01"
            $answer = @{ StatusCode = $case[0]; Body = "{`"error`":{`"code`":`"$($case[1])`"}}"; Headers = @{} }
            $send = {
                param($m, $p, $b, $h)
                if ($p -ceq $loc) { return $answer }
                if ($m -ceq 'DELETE') { return @{ StatusCode = 202; Body = ''; Headers = @{ Location = "$armHost$loc" } } }
                Invoke-VLiteS8FakeArm $a $m $p $b $h
            }.GetNewClosure()
            $t = New-VLiteS8ArmTransport -Send $send -OwnedIds $owned -Sleep $sleep -PollSeconds 1 -DeadlineSeconds 5
            Refuses { Remove-VLiteS8Run $plan $f.ledger $f.baseline $t $cleanup { param($x) } } $case[2]
            Assert ($r.cleanupState -ceq 'Unknown' -and $r.deleteOperationKind -ceq 'Location') "S1 Location failure ($($case[0])) not kept pending with its kind"
        }
    }
    Safety 'S1 any other AsyncOperation status runs until a terminal one' {
        foreach ($case in @(@{ statuses = @('Provisioning', 'waiting', 'Succeeded'); want = 'ok' }, @{ statuses = @('Waiting'); want = 'deadline' })) {
            $f = New-SafetyFixture
            $r = Add-SafetyIdentity $f
            $a = $f.arm
            $op = "/subscriptions/$subscription/providers/Microsoft.ManagedIdentity/locations/westus2/operations/s1d?api-version=2023-01-31"
            $poll = @{ count = 0 }
            $statuses = $case.statuses
            $send = {
                param($m, $p, $b, $h)
                if ($p -ceq $op) {
                    $status = $statuses[[Math]::Min($poll.count, $statuses.Count - 1)]
                    $poll.count++
                    if ($status -ceq 'Succeeded') { $null = $a.Items.Remove($r.resourceId) }
                    return @{ StatusCode = 200; Body = (ConvertTo-Json -InputObject @{ status = $status } -Compress); Headers = @{} }
                }
                if ($m -ceq 'DELETE') { return @{ StatusCode = 202; Body = ''; Headers = @{ 'Azure-AsyncOperation' = "$armHost$op" } } }
                Invoke-VLiteS8FakeArm $a $m $p $b $h
            }.GetNewClosure()
            $t = New-VLiteS8ArmTransport -Send $send -OwnedIds $owned -Sleep $sleep -PollSeconds 1 -DeadlineSeconds 5
            if ($case.want -ceq 'ok') {
                Remove-VLiteS8Run $plan $f.ledger $f.baseline $t $cleanup { param($x) }
                Assert ($r.result -ceq 'Absent' -and $poll.count -eq 3) 'S1 a non-terminal AsyncOperation status did not mean running'
            } else {
                Refuses { Remove-VLiteS8Run $plan $f.ledger $f.baseline $t $cleanup { param($x) } } 'not settled before the deadline'
                Assert ($r.cleanupState -ceq 'Unknown') 'S1 an endless operation was not kept pending'
            }
        }
    }
    Safety 'S5 create 202 without an operation header refuses' {
        $f = New-SafetyFixture
        $a = $f.arm
        $send = {
            param($m, $p, $b, $h)
            $response = Invoke-VLiteS8FakeArm $a $m $p $b $h
            if ($m -ceq 'PUT') { return @{ StatusCode = 202; Body = ''; Headers = @{} } }
            $response
        }.GetNewClosure()
        $t = New-VLiteS8ArmTransport -Send $send -OwnedIds $owned -Sleep $sleep -PollSeconds 1 -DeadlineSeconds 5
        Refuses { Invoke-VLiteS8Create $plan $f.ledger (Get-VLiteS8OwnedEntry $plan $ids.account) $t { param($x) } } 'no operation URL'
        Assert ($f.ledger[0].result -ceq 'Unknown' -and $null -eq $f.ledger[0].operationUrl) 'S5 an accepted create without an operation header settled'
    }
    Safety 'S2 a confirmed create does not re-poll its operation' {
        $f = New-SafetyFixture
        $a = $f.arm
        $op = "/subscriptions/$subscription/providers/Microsoft.ManagedIdentity/locations/westus2/operations/s2?api-version=2023-01-31"
        $state = @{ expired = $false; polls = 0 }
        $send = {
            param($m, $p, $b, $h)
            if ($p -ceq $op) {
                $state.polls++
                if ($state.expired) { return @{ StatusCode = 404; Body = '{"error":{"code":"NotFound"}}'; Headers = @{} } }
                return @{ StatusCode = 200; Body = '{"status":"Succeeded"}'; Headers = @{} }
            }
            $response = Invoke-VLiteS8FakeArm $a $m $p $b $h
            if ($m -ceq 'PUT') { $response.StatusCode = 201; $response.Headers = @{ 'Azure-AsyncOperation' = "$armHost$op" } }
            $response
        }.GetNewClosure()
        $t = New-VLiteS8ArmTransport -Send $send -OwnedIds $owned -Sleep $sleep -PollSeconds 1 -DeadlineSeconds 60
        $r = Invoke-VLiteS8Create $plan $f.ledger (Get-VLiteS8OwnedEntry $plan $ids.identities.w0) $t { param($x) }
        Assert ($r.result -ceq 'Confirmed' -and $state.polls -eq 1 -and $null -eq $r.operationUrl) "S2 create operation polled $($state.polls) times or kept"
        $state.expired = $true
        Remove-VLiteS8Run $plan $f.ledger $f.baseline $t $cleanup { param($x) }
        Assert ($r.result -ceq 'Absent' -and $state.polls -eq 1) 'S2 cleanup re-polled a settled create operation'
    }
    Safety 'S3 a failed delete operation re-dispatches a present owned resource' {
        $f = New-SafetyFixture
        $r = Add-SafetyIdentity $f
        $a = $f.arm
        $op = "/subscriptions/$subscription/providers/Microsoft.ManagedIdentity/locations/westus2/operations/s3a?api-version=2023-01-31"
        $state = @{ deletes = 0; ifMatch = [Collections.Generic.List[string]]::new() }
        $send = {
            param($m, $p, $b, $h)
            if ($p -ceq $op) { return @{ StatusCode = 200; Body = '{"status":"Failed","error":{"code":"InternalError"}}'; Headers = @{} } }
            if ($m -ceq 'DELETE') {
                $state.deletes++
                $state.ifMatch.Add([string]$h['If-Match'])
                if ($state.deletes -eq 1) { return @{ StatusCode = 202; Body = ''; Headers = @{ 'Azure-AsyncOperation' = "$armHost$op" } } }
            }
            Invoke-VLiteS8FakeArm $a $m $p $b $h
        }.GetNewClosure()
        $t = New-VLiteS8ArmTransport -Send $send -OwnedIds $owned -Sleep $sleep -PollSeconds 1 -DeadlineSeconds 60
        Refuses { Remove-VLiteS8Run $plan $f.ledger $f.baseline $t $cleanup { param($x) } } 'operation Failed'
        Assert ($r.cleanupState -ceq 'Unknown' -and $r.deleteOperationUrl -ceq "$armHost$op") 'S3 failed delete not kept pending with its operation'
        Remove-VLiteS8Run $plan $f.ledger $f.baseline $t $cleanup { param($x) }
        Assert ($r.result -ceq 'Absent' -and $r.cleanupState -ceq 'Confirmed' -and $state.deletes -eq 2 -and
            $state.ifMatch[1] -ceq $r.etag -and $r.etag) 'S3 a present owned resource was not re-deleted conditionally after its failed operation'
    }
    Safety 'S3 a failed delete operation with the resource absent refuses' {
        $f = New-SafetyFixture
        $r = Add-SafetyIdentity $f
        $a = $f.arm
        $op = "/subscriptions/$subscription/providers/Microsoft.ManagedIdentity/locations/westus2/operations/s3b?api-version=2023-01-31"
        $state = @{ deletes = 0 }
        $send = {
            param($m, $p, $b, $h)
            if ($p -ceq $op) { return @{ StatusCode = 200; Body = '{"status":"Canceled"}'; Headers = @{} } }
            if ($m -ceq 'DELETE') {
                $state.deletes++
                $null = $a.Items.Remove($r.resourceId)
                return @{ StatusCode = 202; Body = ''; Headers = @{ 'Azure-AsyncOperation' = "$armHost$op" } }
            }
            Invoke-VLiteS8FakeArm $a $m $p $b $h
        }.GetNewClosure()
        $t = New-VLiteS8ArmTransport -Send $send -OwnedIds $owned -Sleep $sleep -PollSeconds 1 -DeadlineSeconds 60
        Refuses { Remove-VLiteS8Run $plan $f.ledger $f.baseline $t $cleanup { param($x) } } 'operation Canceled'
        Refuses { Remove-VLiteS8Run $plan $f.ledger $f.baseline $t $cleanup { param($x) } } 'absent: ambiguous'
        Assert ($r.cleanupState -cne 'Confirmed' -and $state.deletes -eq 1) 'S3 settled or re-sent an ambiguous failed delete'
    }
    $vnetId = @($script:VLiteS8Originals | Where-Object { $_.type -ceq 'Microsoft.Network/virtualNetworks' })[0].id
    $workspaceId = @($script:VLiteS8Originals | Where-Object { $_.type -ceq 'Microsoft.OperationalInsights/workspaces' })[0].id
    Safety 'S4 subnet back-references are not drift' {
        $f = New-SafetyFixture
        $subnet = $f.arm.Items[$vnetId].doc.properties.subnets[0].properties
        $nic = "/subscriptions/$subscription/resourceGroups/ME_x/providers/Microsoft.Network/networkInterfaces/n1/ipConfigurations/ipconfig1"
        $subnet.ipConfigurations = @(@{ id = $nic })
        $subnet.ipConfigurationProfiles = @(@{ id = "$nic/profile" })
        $subnet.serviceAssociationLinks = @(@{ name = 'legionservicelink'; properties = @{ linkedResourceType = 'Microsoft.App/environments' } })
        $subnet.resourceNavigationLinks = @(@{ name = 'navigation'; properties = @{ link = $nic } })
        $subnet.privateEndpoints = @(@{ id = "$nic/endpoint" })
        $null = Test-VLiteS8Postflight $plan $f.baseline $f.ledger $f.transport
        Add-VLiteS8FakeArmItem $f.arm $ids.registry 'Microsoft.ContainerRegistry/registries' @{
            name = 'registry'; tags = @{ vliteMeasurement = $runId }; properties = @{} }
        $phasePlan = Copy-VLiteS8FakeArmValue $plan; $phasePlan.image = @{ registryId = $ids.registry }
        Assert-VLiteS8PhaseTwoStart $phasePlan $f.baseline $f.transport
    }
    $subnetCases = @(
        @('name', { param($s) $s.name = 'renamed' }),
        @('addressPrefix', { param($s) $s.properties.addressPrefix = '10.0.8.0/23' }),
        @('addressPrefixes', { param($s) $s.properties.addressPrefixes = @('10.0.8.0/23') }),
        @('delegation serviceName', { param($s) $s.properties.delegations = @(@{ name = 'd'; properties = @{ serviceName = 'Microsoft.Web/serverFarms' } }) }),
        @('NSG', { param($s) $s.properties.networkSecurityGroup = @{ id = "$($script:VLiteS8Root)/providers/Microsoft.Network/networkSecurityGroups/other" } }),
        @('route table', { param($s) $s.properties.routeTable = @{ id = "$($script:VLiteS8Root)/providers/Microsoft.Network/routeTables/rt" } }),
        @('NAT gateway', { param($s) $s.properties.natGateway = @{ id = "$($script:VLiteS8Root)/providers/Microsoft.Network/natGateways/nat" } }),
        @('serviceEndpoints', { param($s) $s.properties.serviceEndpoints = @(@{ service = 'Microsoft.Storage'; locations = @('westus2') }) }),
        @('privateEndpointNetworkPolicies', { param($s) $s.properties.privateEndpointNetworkPolicies = 'Enabled' }),
        @('privateLinkServiceNetworkPolicies', { param($s) $s.properties.privateLinkServiceNetworkPolicies = 'Disabled' }),
        @('defaultOutboundAccess', { param($s) $s.properties.defaultOutboundAccess = $false }),
        @('VNET addressSpace', $null))
    foreach ($case in $subnetCases) {
        Safety "S4 subnet $($case[0]) drift refuses" {
            $f = New-SafetyFixture
            if ($null -eq $case[1]) { $f.arm.Items[$vnetId].doc.properties.addressSpace.addressPrefixes = @('10.1.0.0/16') }
            else { & $case[1] $f.arm.Items[$vnetId].doc.properties.subnets[0] }
            Refuses { Test-VLiteS8Postflight $plan $f.baseline $f.ledger $f.transport } 'safety|changed|drift'
        }
    }
    foreach ($case in @(@('retentionInDays', { param($p) $p.retentionInDays = 90 }), @('sku', { param($p) $p.sku = @{ name = 'CapacityReservation' } }))) {
        Safety "S5 workspace $($case[0]) drift refuses" {
            $f = New-SafetyFixture
            & $case[1] $f.arm.Items[$workspaceId].doc.properties
            Refuses { Test-VLiteS8Postflight $plan $f.baseline $f.ledger $f.transport } 'safety|changed|drift'
        }
    }
    Safety 'S5 cleanup refuses ordinary tag drift before any delete' {
        $f = New-SafetyFixture
        $null = Add-SafetyIdentity $f
        $f.arm.Items[$originalApp].doc.tags.owner = 'drift'
        Refuses { Remove-VLiteS8Run $plan $f.ledger $f.baseline $f.transport $cleanup { param($x) } } 'baseline|drift|changed'
        Assert (@($f.arm.Requests | Where-Object { $_.method -ceq 'DELETE' }).Count -eq 0) 'S5 cleanup deleted after baseline drift'
    }
    Safety 'S3 reconciliation refuses transient poll errors and lets an unknown operation reach the exact GET' {
        foreach ($case in @(@{ code = 500; want = 'refuse' }, @{ code = 503; want = 'refuse' }, @{ code = 429; want = 'refuse' },
            @{ code = 408; want = 'refuse' }, @{ code = 404; want = 'redispatch' })) {
            $f = New-SafetyFixture
            $r = Add-SafetyIdentity $f
            $a = $f.arm
            $loc = "/subscriptions/$subscription/providers/Microsoft.App/locations/westus2/containerappOperationResults/s3c?api-version=2024-03-01"
            $state = @{ deletes = 0; reconciling = $false }
            $code = $case.code
            $send = {
                param($m, $p, $b, $h)
                if ($p -ceq $loc) {
                    if (-not $state.reconciling) { return @{ StatusCode = 500; Body = '{"error":{"code":"InternalServerError"}}'; Headers = @{} } }
                    return @{ StatusCode = $code; Body = '{"error":{"code":"Fixture"}}'; Headers = @{} }
                }
                if ($m -ceq 'DELETE') {
                    $state.deletes++
                    if ($state.deletes -eq 1) { return @{ StatusCode = 202; Body = ''; Headers = @{ Location = "$armHost$loc" } } }
                }
                Invoke-VLiteS8FakeArm $a $m $p $b $h
            }.GetNewClosure()
            $t = New-VLiteS8ArmTransport -Send $send -OwnedIds $owned -Sleep $sleep -PollSeconds 1 -DeadlineSeconds 5
            # The first cleanup leaves the accepted delete Unknown and not foreign: under M9 its 500s end the poll at its deadline.
            Refuses { Remove-VLiteS8Run $plan $f.ledger $f.baseline $t $cleanup { param($x) } } 'ARM operation not settled before the deadline'
            Assert ($r.cleanupState -ceq 'Unknown' -and $r.deleteAccepted -eq $true -and $r.ownershipProof -cne 'foreign') "S3 the first cleanup did not leave the accepted delete Unknown (HTTP $code case)"
            $state.reconciling = $true
            if ($case.want -ceq 'refuse') {
                # M9 (batch 74): a transient answer is read again until the poll's own deadline, never the operation's failure.
                Refuses { Remove-VLiteS8Run $plan $f.ledger $f.baseline $t $cleanup { param($x) } } 'ARM operation not settled before the deadline'
                Assert ($r.cleanupState -ceq 'Unknown' -and $state.deletes -eq 1) "S3 a transient HTTP $code in reconciliation re-dispatched or settled"
            } else {
                Remove-VLiteS8Run $plan $f.ledger $f.baseline $t $cleanup { param($x) }
                Assert ($r.result -ceq 'Absent' -and $r.cleanupState -ceq 'Confirmed' -and $state.deletes -eq 2) 'S3 an operation the provider no longer knows did not let the exact GET decide'
            }
        }
    }
    Safety 'S1 ledger operation kinds pair with their URLs' {
        $f = New-SafetyFixture
        $r = Add-SafetyIdentity $f
        $url = "$armHost/subscriptions/$subscription/providers/Microsoft.App/locations/westus2/containerappOperationResults/s1k?api-version=2024-03-01"
        foreach ($pair in @(@('operationUrl', 'operationKind'), @('deleteOperationUrl', 'deleteOperationKind'))) {
            foreach ($case in @(@($url, $null), @($url, 'Bogus'), @($url, 'location'), @($null, 'Location'))) {
                $record = ConvertFrom-VLiteS8Json ($r | ConvertTo-Json -Depth 50)
                $record[$pair[0]] = $case[0]; $record[$pair[1]] = $case[1]
                Refuses { Assert-VLiteS8LedgerRecord $record 'kind' } "$($pair[1]) malformed"
            }
            foreach ($kind in @('AzureAsyncOperation', 'Location')) {
                $record = ConvertFrom-VLiteS8Json ($r | ConvertTo-Json -Depth 50)
                $record[$pair[0]] = $url; $record[$pair[1]] = $kind
                Assert-VLiteS8LedgerRecord $record 'kind'
            }
        }
    }
    Safety 'S5 a record marked foreign by a conflicting delete operation blocks the next cleanup' {
        # Kills X13: without the whole-cleanup foreign guard, the reconciler would confirm this
        # accepted delete (deleteAccepted is durable) once its operation later reads Succeeded.
        $f = New-SafetyFixture
        $r = Add-SafetyIdentity $f
        $a = $f.arm
        $op = "/subscriptions/$subscription/providers/Microsoft.ManagedIdentity/locations/westus2/operations/s5f?api-version=2023-01-31"
        $state = @{ conflict = $true; deletes = 0 }
        $send = {
            param($m, $p, $b, $h)
            if ($p -ceq $op) {
                if ($state.conflict) { return @{ StatusCode = 409; Body = '{"error":{"code":"Conflict"}}'; Headers = @{} } }
                return @{ StatusCode = 200; Body = '{"status":"Succeeded"}'; Headers = @{} }
            }
            if ($m -ceq 'DELETE') {
                $state.deletes++
                $null = $a.Items.Remove($r.resourceId)
                return @{ StatusCode = 202; Body = ''; Headers = @{ 'Azure-AsyncOperation' = "$armHost$op" } }
            }
            Invoke-VLiteS8FakeArm $a $m $p $b $h
        }.GetNewClosure()
        $t = New-VLiteS8ArmTransport -Send $send -OwnedIds $owned -Sleep $sleep -PollSeconds 1 -DeadlineSeconds 60
        Refuses { Remove-VLiteS8Run $plan $f.ledger $f.baseline $t $cleanup { param($x) } } 'poll failed: HTTP 409'
        Assert ($r.ownershipProof -ceq 'foreign' -and $r.cleanupState -ceq 'Unknown' -and $r.deleteAccepted -eq $true) 'S5 a conflicting delete operation was not marked foreign'
        $state.conflict = $false
        Refuses { Remove-VLiteS8Run $plan $f.ledger $f.baseline $t $cleanup { param($x) } } 'foreign ledger; refusing cleanup'
        Assert ($r.result -ceq 'Confirmed' -and $r.cleanupState -ceq 'Unknown' -and $r.ownershipProof -ceq 'foreign' -and
            $state.deletes -eq 1) 'S5 a foreign-marked record was reconciled automatically'
    }
    Safety 'C4 a request is the same bytes on Windows PowerShell 5.1 and PowerShell 7' {
        # .NET Framework's EscapeDataString leaves ( ) ' ! * unescaped, so the encoder may not depend on it.
        $value = "principalId eq 'x'(y)!*~-._AZaz09/" + [char]0xE9
        Assert ((ConvertTo-VLiteS8PercentEncoded $value) -ceq 'principalId%20eq%20%27x%27%28y%29%21%2A~-._AZaz09%2F%C3%A9') 'C4 the encoder is not RFC 3986 with uppercase hex'
        $principal = '0123abcd-0000-4000-8000-00000000cafe'
        Assert ((Get-VLiteS8PrincipalAssignmentsPath $principal) -ceq ("/subscriptions/$subscription/providers/Microsoft.Authorization/roleAssignments" +
            "?api-version=2022-04-01&%24filter=principalId%20eq%20%27$principal%27")) 'C4 the principal-assignments request is not the literal'
    }
    Safety 'C4 ARM bodies decode as strict UTF-8 and keep their exact octets' {
        function ConvertFrom-Hex([string]$Hex) {
            $bytes = [byte[]]::new($Hex.Length / 2)
            for ($i = 0; $i -lt $bytes.Length; $i++) { $bytes[$i] = [Convert]::ToByte($Hex.Substring(2 * $i, 2), 16) }
            return ,$bytes
        }
        $strict = [Text.UTF8Encoding]::new($false, $true)
        # Empty, plain, a BOM, and a two- and a four-byte character: decoding then encoding is the identity.
        foreach ($hex in @('', '7B7D', 'EFBBBF7B7D', '7B22C3A9F09F9880227D')) {
            $bytes = ConvertFrom-Hex $hex
            $text = ConvertFrom-VLiteS8ArmBodyBytes $bytes
            Assert ([Convert]::ToBase64String($strict.GetBytes($text)) -ceq [Convert]::ToBase64String($bytes)) "C4 decoding $hex is not the identity"
        }
        # An invalid byte, a bad continuation, an overlong form, an encoded surrogate, a truncated sequence,
        # a code point above U+10FFFF, and a valid prefix cut short.
        foreach ($hex in @('FF', 'C328', 'C0AF', 'EDA080', 'E282', 'F4908080', '7B22C3')) {
            $bytes = ConvertFrom-Hex $hex
            Refuses { ConvertFrom-VLiteS8ArmBodyBytes $bytes } '\AARM response is not valid UTF-8\z'
        }
        # Pin that the live sender decodes through the helper; R5 below also runs it, through its handler seam.
        $sender = ${function:New-VLiteS8ArmSender}.ToString()
        Assert ($sender.Contains('Decode = ${function:ConvertFrom-VLiteS8ArmBodyBytes}') -and $sender.Contains('Body = (& $limits.Decode $bytes)') -and
            -not $sender.Contains('GetString(')) 'C4 the live sender does not decode through ConvertFrom-VLiteS8ArmBodyBytes'
    }
    # Coordinator ruling 5 (2026-12-04): a live sender reads its body through Read-VLiteS8BoundedBody, within a
    # deadline. The stalls come from s8-body-fake.test-helper.ps1 and end at its outer bound, so a read that ignores
    # its deadline fails its case within seconds instead of hanging the suite.
    $late = $script:VLiteS8BodyDeadlineError
    $outer = $script:VLiteS8FakeBodyOuterMilliseconds
    $ascii = [Text.Encoding]::ASCII
    $accountBody = '{"location":"westus2","tags":{}}'
    function Read-Bounded($Response, [long]$MaxBytes = 64, [int]$Deadline = 250) {
        Measure-VLiteS8Read { Read-VLiteS8BoundedBody $Response $MaxBytes $Deadline 'fixture: oversized' }
    }
    Safety 'R5 the bounded read returns a body that ends within its deadline' {
        $text = '{"value":[1,2,3]}'
        $body = New-VLiteS8FakeBody ($ascii.GetBytes($text)) -Chunk 4 -DelayMilliseconds 30
        $outcome = Read-Bounded (New-VLiteS8FakeResponse 200 @{} $body) 64 3000
        Assert ($outcome.Message -ceq '' -and $outcome.Result -is [byte[]] -and $ascii.GetString($outcome.Result) -ceq $text) "R5 a slow body that ends within its deadline was not read whole: '$($outcome.Message)'"
        Assert ($body.Reads -eq 6 -and $outcome.Milliseconds -lt 3000) "R5 the slow body was not read chunk by chunk within its deadline ($($body.Reads) reads)"
        $empty = Read-Bounded (New-VLiteS8FakeResponse 204 @{} (New-VLiteS8FakeBody))
        Assert ($empty.Message -ceq '' -and $empty.Result -is [byte[]] -and $empty.Result.Length -eq 0) 'R5 an empty body was not read as zero bytes'
    }
    Safety 'R5 a body that stalls after its headers ends at the deadline, and its response is disposed' {
        foreach ($case in @('after-head', 'opening', 'trickle')) {
            if ($case -ceq 'after-head') {
                $body = New-VLiteS8FakeBody ($ascii.GetBytes('{"secret":"bytes-')) -Stall
                $response = New-VLiteS8FakeResponse 200 @{} $body
            } elseif ($case -ceq 'opening') {
                $body = New-VLiteS8FakeBody
                $response = New-VLiteS8FakeResponse 200 @{} $body -StallOpen
            } else {
                # Each byte arrives in time for its own read, but the whole body would take 2.4 s.
                $body = New-VLiteS8FakeBody ([byte[]]::new(60)) -Chunk 1 -DelayMilliseconds 40
                $response = New-VLiteS8FakeResponse 200 @{} $body
            }
            $outcome = Read-Bounded $response 1MB 250
            Assert ($outcome.Message -ceq $late) "R5 $($case): the read did not end with the pinned deadline error: '$($outcome.Message)'"
            Assert ($outcome.Milliseconds -ge 200 -and $outcome.Milliseconds -lt $outer) "R5 $($case): the read took $($outcome.Milliseconds) ms, not its 250 ms deadline"
            Assert ($response.Content.Disposed -and $body.Disposed) "R5 $($case): the response was not disposed at the deadline"
            Assert (-not $body.OuterBoundReached -and -not $response.Content.OuterBoundReached) "R5 $($case): the stall reached the fixture's outer bound"
        }
        Assert ($body.Reads -lt 60) "R5 a trickling body was read past its deadline ($($body.Reads) reads)"
        Assert (-not $late.Contains('secret') -and -not $late.Contains('{')) 'R5 the deadline error names body bytes'
    }
    Safety 'R5 the caps hold: a declared length over the cap refuses before reading, a stream past it at its first read past' {
        $unread = New-VLiteS8FakeBody ([byte[]]::new(65))
        $declared = Read-Bounded (New-VLiteS8FakeResponse 200 @{ 'Content-Length' = '65' } $unread) 64
        Assert ($declared.Message -ceq 'fixture: oversized' -and $unread.Reads -eq 0) "R5 a declared length over the cap was read: '$($declared.Message)'"
        $streamed = New-VLiteS8FakeBody ([byte[]]::new(65)) -Chunk 16
        $outcome = Read-Bounded (New-VLiteS8FakeResponse 200 @{} $streamed) 64
        Assert ($outcome.Message -ceq 'fixture: oversized' -and $streamed.Reads -eq 5) "R5 a stream past the cap was not refused at its first read past it: '$($outcome.Message)', $($streamed.Reads) reads"
        $exact = Read-Bounded (New-VLiteS8FakeResponse 200 @{ 'Content-Length' = '64' } (New-VLiteS8FakeBody ([byte[]]::new(64)) -Chunk 16)) 64
        Assert ($exact.Message -ceq '' -and $exact.Result.Length -eq 64) "R5 a body of exactly the cap was refused: '$($exact.Message)'"
    }
    Safety 'R5 the live ARM sender reads its body through the bounded read' {
        # The token comes from the token runner's seam, so the Azure CLI never runs (T2-2, batch 73).
        & {
            function Assert-VLiteS8LiveGo([string]$Mode, [string]$CandidateSha) { $script:LiveGoChecks.Add("$Mode $CandidateSha") }
            $handler = [VLiteS8BodyFake.FixtureHandler]::new()
            # Two senders on one handler: a body that must arrive whole is read with a deadline no machine load reaches
            # (a stall still ends at the fake's outer bound), and the stalls with a short one.
            $patient = New-VLiteS8ArmSender -Handler ({ $handler }.GetNewClosure()) -TokenRunner $fixtureToken -BodyDeadlineMilliseconds 30000 -GoMode Rehearsal -CandidateSha $liveCandidate
            $sender = New-VLiteS8ArmSender -Handler ({ $handler }.GetNewClosure()) -TokenRunner $fixtureToken -BodyDeadlineMilliseconds 250 -GoMode Rehearsal -CandidateSha $liveCandidate
            $path = "$root/resources?api-version=2021-04-01"
            $text = '{"name":"caf' + [char]0xE9 + '","value":[]}'
            $handler.Enqueue((New-VLiteS8FakeResponse 200 @{ 'x-ms-request-id' = 'r5' } (New-VLiteS8FakeBody ($utf8.GetBytes($text)) -Chunk 5 -DelayMilliseconds 5)))
            $answer = & $patient 'GET' $path $null @{}
            Assert ($answer.StatusCode -eq 200 -and $answer.Body -ceq $text -and $answer.Headers['x-ms-request-id'] -ceq 'r5') 'R5 the live sender did not return the status, the decoded body and the headers'
            Assert ($handler.Requests[0] -ceq "GET https://management.azure.com$path" -and $handler.Authorizations[0] -ceq 'Bearer fixture-arm-token') 'R5 the live sender''s request is not the exact GET with the bearer token'
            $handler.Enqueue((New-VLiteS8FakeResponse 200 @{} (New-VLiteS8FakeBody ([byte[]]@(0x7B, 0xFF, 0x7D)))))
            Refuses { & $sender 'GET' $path $null @{} } '\AARM response is not valid UTF-8\z'
            foreach ($request in @(@('GET', $path, $null, 200), @('PUT', "$($ids.identities.w0)?api-version=2023-01-31", '{"location":"westus2"}', 201),
                @('POST', "$($ids.job)/start?api-version=2024-03-01", $null, 202))) {
                $stalled = New-VLiteS8FakeBody ($utf8.GetBytes('{"secret":"')) -Stall
                $response = New-VLiteS8FakeResponse $request[3] @{} $stalled
                $handler.Enqueue($response)
                $outcome = Measure-VLiteS8Read { & $sender $request[0] $request[1] $request[2] @{} }
                Assert ($outcome.Message -ceq $late -and $outcome.Milliseconds -lt $outer) "R5 the live sender's $($request[0]) did not end at its body deadline: '$($outcome.Message)' after $($outcome.Milliseconds) ms"
                Assert ($response.Content.Disposed -and $stalled.Disposed -and -not $stalled.OuterBoundReached) "R5 the live sender left its $($request[0]) response undisposed"
            }
            $unread = New-VLiteS8FakeBody ([byte[]]::new(16))
            $handler.Enqueue((New-VLiteS8FakeResponse 200 @{ 'Content-Length' = [string](16MB + 1) } $unread))
            Refuses { & $sender 'GET' $path $null @{} } '\Aoversized ARM response\z'
            Assert ($unread.Reads -eq 0) 'R5 the live sender read a body whose declared length is over its cap'
            $handler.Enqueue((New-VLiteS8FakeResponse 200 @{} (New-VLiteS8FakeBody ([byte[]]::new(16MB + 1)))))
            Refuses { & $sender 'GET' $path $null @{} } '\Aoversized ARM response\z'
            Assert ($handler.Requests.Count -eq 7 -and @($handler.Authorizations | Where-Object { $_ -cne 'Bearer fixture-arm-token' }).Count -eq 0) 'R5 the live sender sent another request or another token'
        }
    }
    Safety 'R5 a write whose body passes its deadline is Unknown and never replayed' {
        # Each write took effect at ARM, then its response body stalled: the transport throws the pinned error.
        # A create is recorded Unknown with no foreign proof, and only the exact readback resolves it.
        $f = New-SafetyFixture
        $a = $f.arm
        $send = { param($m, $p, $b, $h)
            $response = Invoke-VLiteS8FakeArm $a $m $p $b $h
            if ($m -cne 'GET') { throw $late }
            $response }.GetNewClosure()
        $t = New-VLiteS8ArmTransport -Send $send -OwnedIds $owned -Sleep $sleep -PollSeconds 1 -DeadlineSeconds 5
        $records = [Collections.Generic.List[object]]::new()
        Refuses { Invoke-VLiteS8Create $plan $f.ledger (Get-VLiteS8OwnedEntry $plan $ids.identities.w0) $t (New-RecordingPersist $records) } "is Unknown; no retry: $([regex]::Escape($late))\z"
        $r = $f.ledger[0]
        Assert ($r.result -ceq 'Unknown' -and $r.ownershipProof -cne 'foreign' -and $records[-1].result -ceq 'Unknown') 'R5 a PUT past its body deadline was not recorded Unknown, or was marked foreign'
        Assert (@($a.Requests | Where-Object { $_.method -cne 'GET' }).Count -eq 1 -and $a.Requests[-1].method -ceq 'PUT') 'R5 a PUT past its body deadline was replayed or followed by a read'
        $null = Resolve-VLiteS8Operation $plan $r (New-TestTransport $a) { param($x) } -Settle
        Assert ($r.result -ceq 'Confirmed' -and @($a.Requests | Where-Object { $_.method -ceq 'PUT' }).Count -eq 1) 'R5 the exact readback did not resolve the landed PUT as ours'
        # A delete: cleanup stops with its record Unknown. Its acceptance was never journaled, so the absence it left
        # cannot settle it: the next cleanup refuses, and sends no second DELETE.
        $f = New-SafetyFixture
        $r = Add-SafetyIdentity $f
        $a = $f.arm
        $send = { param($m, $p, $b, $h)
            $response = Invoke-VLiteS8FakeArm $a $m $p $b $h
            if ($m -ceq 'DELETE') { throw $late }
            $response }.GetNewClosure()
        $t = New-VLiteS8ArmTransport -Send $send -OwnedIds $owned -Sleep $sleep -PollSeconds 1 -DeadlineSeconds 5
        Refuses { Remove-VLiteS8Run $plan $f.ledger $f.baseline $t $cleanup { param($x) } } "\A$([regex]::Escape($late))\z"
        Assert ($r.cleanupState -ceq 'Unknown' -and $r.ownershipProof -cne 'foreign' -and $r.result -ceq 'Confirmed') 'R5 a DELETE past its body deadline was not left Unknown'
        Assert (@($a.Requests | Where-Object { $_.method -ceq 'DELETE' }).Count -eq 1 -and $a.Requests[-1].method -ceq 'DELETE') 'R5 a DELETE past its body deadline was replayed or followed by a read'
        Refuses { Remove-VLiteS8Run $plan $f.ledger $f.baseline (New-TestTransport $a) $cleanup { param($x) } } 'bare 404'
        Assert (@($a.Requests | Where-Object { $_.method -ceq 'DELETE' }).Count -eq 1) 'R5 a DELETE past its body deadline was sent again'
        # A job start: no executions list is read after it.
        $a = New-VLiteS8FakeArm
        $null = & (New-TestTransport $a) @{ action = 'CreateExact'; id = $ids.job; body = $jobBody }
        $send = { param($m, $p, $b, $h)
            $response = Invoke-VLiteS8FakeArm $a $m $p $b $h
            if ($m -ceq 'POST') { throw $late }
            $response }.GetNewClosure()
        $t = New-VLiteS8ArmTransport -Send $send -OwnedIds $owned -Sleep $sleep -PollSeconds 1 -DeadlineSeconds 5
        $count = $a.Requests.Count
        Refuses { & $t @{ action = 'StartJob'; id = $ids.job } } "\A$([regex]::Escape($late))\z"
        Assert ($a.Requests.Count -eq $count + 1 -and $a.Requests[-1].method -ceq 'POST') 'R5 a start past its body deadline was replayed or followed by a read'
    }
    Safety 'R5 a poll counts a GET past its body deadline as a poll with no answer, within its own bound' {
        # The wait for Present: its first readback stalls before ARM answers it, so the wait reads once more and settles.
        $a = New-VLiteS8FakeArm
        $stall = @{ count = 1 }
        $send = { param($m, $p, $b, $h)
            if ($m -ceq 'GET' -and $p -clike "$($ids.account)[?]*" -and $stall.count -gt 0) { $stall.count--; throw $late }
            Invoke-VLiteS8FakeArm $a $m $p $b $h }.GetNewClosure()
        $script:Sleeps.Clear()
        $t = New-VLiteS8ArmTransport -Send $send -OwnedIds $owned -Sleep $sleep -PollSeconds 1 -DeadlineSeconds 20
        $created = & $t @{ action = 'CreateExact'; id = $ids.account; body = $accountBody }
        Assert ($created.status -ceq 'Present' -and $created.settled -and $stall.count -eq 0) 'R5 the wait did not settle past a GET with no answer'
        Assert (@($a.Requests | Where-Object { $_.method -ceq 'GET' }).Count -eq 3 -and $script:Sleeps.Count -eq 3) "R5 the wait did not count the stalled GET as one poll ($($script:Sleeps.Count) sleeps)"
        # A settling readback, the same.
        $stall.count = 1
        $settled = & $t @{ action = 'GetExact'; id = $ids.account; settle = $true }
        Assert ($settled.status -ceq 'Present' -and $settled.settled -and $stall.count -eq 0) 'R5 a settling readback did not read again past a GET with no answer'
        # An operation poll: its first GET stalls, the next ones run the operation to its end.
        $stall.count = 0
        $op = @{ count = 1 }
        $send = { param($m, $p, $b, $h)
            if ($m -ceq 'GET' -and $p -clike '*/providers/Microsoft.Test/operations/*' -and $op.count -gt 0) { $op.count--; throw $late }
            Invoke-VLiteS8FakeArm $a $m $p $b $h }.GetNewClosure()
        $t = New-VLiteS8ArmTransport -Send $send -OwnedIds $owned -Sleep $sleep -PollSeconds 1 -DeadlineSeconds 20
        $deleted = & $t @{ action = 'DeleteExact'; id = $ids.account }
        Assert ($deleted.status -ceq 'Absent' -and $deleted.settled -and $op.count -eq 0) 'R5 an operation poll did not poll again past a GET with no answer'
        # A job start's list poll and an execution's wait.
        $null = & (New-TestTransport $a) @{ action = 'CreateExact'; id = $ids.job; body = $jobBody }
        $stall = @{ list = 1; execution = 1 }
        $send = { param($m, $p, $b, $h)
            if ($m -ceq 'GET' -and $p -clike "$($ids.job)/executions[?]*" -and $stall.list -gt 0) { $stall.list--; throw $late }
            if ($m -ceq 'GET' -and $p -clike "$($ids.job)/executions/*" -and $stall.execution -gt 0) { $stall.execution--; throw $late }
            Invoke-VLiteS8FakeArm $a $m $p $b $h }.GetNewClosure()
        $t = New-VLiteS8ArmTransport -Send $send -OwnedIds $owned -Sleep $sleep -PollSeconds 1 -DeadlineSeconds 20
        $start = & $t @{ action = 'StartJob'; id = $ids.job }
        Assert (@($start.executions).Count -eq 1 -and $stall.list -eq 0) 'R5 the start''s list poll did not read again past a GET with no answer'
        $ended = & $t @{ action = 'WaitExecution'; id = $ids.job; name = $start.executions[0].name; deadlineSeconds = 60 }
        Assert ($ended.status -ceq 'Succeeded' -and $stall.execution -eq 0) 'R5 the execution wait did not read again past a GET with no answer'
    }
    Safety 'R5 a poll whose every GET passes its body deadline ends at its own bound' {
        # M9 (B): each of the wait's reads is first sent again 6 times, 10 seconds apart; the wait's own bound (3 polls of a
        # second) is unchanged.
        $a = New-VLiteS8FakeArm
        $send = { param($m, $p, $b, $h)
            if ($m -ceq 'GET' -and $p -clike "$($ids.account)[?]*") { throw $late }
            Invoke-VLiteS8FakeArm $a $m $p $b $h }.GetNewClosure()
        $script:Sleeps.Clear()
        $t = New-VLiteS8ArmTransport -Send $send -OwnedIds $owned -Sleep $sleep -PollSeconds 1 -DeadlineSeconds 3
        Refuses { & $t @{ action = 'CreateExact'; id = $ids.account; body = $accountBody } } '\APresent state not settled before the deadline\z'
        Assert (@($script:Sleeps | Where-Object { $_ -eq 1 }).Count -eq 3 -and @($script:Sleeps | Where-Object { $_ -eq 10 }).Count -eq 24 -and $script:Sleeps.Count -eq 27) "R5 a wait whose every GET stalls did not end at its bound, each of its 4 reads sent 7 times ($($script:Sleeps.Count) sleeps)"
        $a = New-VLiteS8FakeArm
        $null = & (New-TestTransport $a) @{ action = 'CreateExact'; id = $ids.account; body = $accountBody }
        $send = { param($m, $p, $b, $h)
            if ($m -ceq 'GET' -and $p -clike '*/providers/Microsoft.Test/operations/*') { throw $late }
            Invoke-VLiteS8FakeArm $a $m $p $b $h }.GetNewClosure()
        $script:Sleeps.Clear()
        $t = New-VLiteS8ArmTransport -Send $send -OwnedIds $owned -Sleep $sleep -PollSeconds 1 -DeadlineSeconds 3
        Refuses { & $t @{ action = 'DeleteExact'; id = $ids.account } } '\AARM operation not settled before the deadline\z'
        Assert (@($script:Sleeps | Where-Object { $_ -eq 1 }).Count -eq 3 -and @($script:Sleeps | Where-Object { $_ -eq 10 }).Count -eq 18 -and $script:Sleeps.Count -eq 21) "R5 an operation poll whose every GET stalls did not end at its bound, each of its 3 polls sent 7 times ($($script:Sleeps.Count) sleeps)"
    }
    Safety 'R5 outside a poll a GET past its body deadline fails the read, and only that error is no answer' {
        # M9 (B): it fails once the sender has sent it again 6 times, 10 seconds apart.
        $a = New-VLiteS8FakeArm
        $send = { param($m, $p, $b, $h) $null = Invoke-VLiteS8FakeArm $a $m $p $b $h; throw $late }.GetNewClosure()
        $script:Sleeps.Clear()
        $t = New-VLiteS8ArmTransport -Send $send -OwnedIds $owned -Sleep $sleep -PollSeconds 1 -DeadlineSeconds 20
        Refuses { & $t @{ action = 'GetExact'; id = $ids.apps.w0 } } "\A$([regex]::Escape($late))\z"
        Refuses { & $t @{ action = 'Inventory'; environmentId = $environment } } "\A$([regex]::Escape($late))\z"
        Assert ($a.Requests.Count -eq 14 -and $script:Sleeps.Count -eq 12 -and @($script:Sleeps | Where-Object { $_ -ne 10 }).Count -eq 0) "R5 a single GET past its body deadline was not sent 7 times before it failed ($($a.Requests.Count) requests, $($script:Sleeps.Count) sleeps)"
        # In a wait, a 500 (M9) is sent again 6 times by the sender, then ends the wait at once; any other thrown failure
        # ends it at once, as before.
        foreach ($failure in @('http', 'throw')) {
            $a = New-VLiteS8FakeArm
            $send = { param($m, $p, $b, $h)
                if ($m -ceq 'GET' -and $p -clike "$($ids.account)[?]*") {
                    if ($failure -ceq 'http') { return @{ StatusCode = 500; Body = ''; Headers = @{} } }
                    throw 'fixture: the connection was reset'
                }
                Invoke-VLiteS8FakeArm $a $m $p $b $h }.GetNewClosure()
            $script:Sleeps.Clear()
            $t = New-VLiteS8ArmTransport -Send $send -OwnedIds $owned -Sleep $sleep -PollSeconds 1 -DeadlineSeconds 20
            Refuses { & $t @{ action = 'CreateExact'; id = $ids.account; body = $accountBody } } $(if ($failure -ceq 'http') { 'GetExact failed: HTTP 500' } else { 'connection was reset' })
            $want = if ($failure -ceq 'http') { '10,10,10,10,10,10' } else { '' }
            Assert ((@($script:Sleeps) -join ',') -ceq $want) "R5 a wait retried a GET that failed ($failure), or the sender did not send a 500 again 6 times (slept '$(@($script:Sleeps) -join ',')')"
        }
    }
    # Ruling 2 on ruling 5: a job create's poll with no answer never becomes its terminal body, and a delete's never
    # becomes the confirmed exact 404 a re-create waits for.
    Safety 'R5 a job create''s operation poll retains only a terminal answer, never a GET with no answer' {
        foreach ($kind in 'AzureAsyncOperation', 'Location') {
            $bodies = @{}
            foreach ($stalls in 0, 1) {
                $a = New-VLiteS8FakeArm
                $a.JobCreateFailures = 1
                $a.JobCreateOperationKind = $kind
                $stall = @{ count = $stalls }
                $send = { param($m, $p, $b, $h)
                    if ($m -ceq 'GET' -and $p -clike '*/providers/Microsoft.Test/operations/*' -and $stall.count -gt 0) { $stall.count--; throw $late }
                    Invoke-VLiteS8FakeArm $a $m $p $b $h }.GetNewClosure()
                $terminal = [Collections.Generic.List[object]]::new()
                $capture = { param($Outcome, $Body) $terminal.Add(@{ outcome = $Outcome; body = $Body }) }.GetNewClosure()
                $t = New-VLiteS8ArmTransport -Send $send -OwnedIds $owned -Sleep $sleep -PollSeconds 1 -DeadlineSeconds 20
                $result = & $t @{ action = 'CreateExact'; id = $ids.job; body = $jobBody; onTerminal = $capture }
                Assert ($result.operationOutcome -ceq 'Failed' -and $terminal.Count -eq 1 -and $terminal[0].outcome -ceq 'Failed' -and
                    $stall.count -eq 0) "R5 a $kind job create with $stalls stalled poll did not end Failed with one terminal answer"
                Assert (@($a.Requests | Where-Object { $_.method -ceq 'PUT' }).Count -eq 1) "R5 a $kind job create was replayed"
                $bodies[$stalls] = $terminal[0].body
            }
            Assert ($bodies[0] -is [string] -and $bodies[0].Length -gt 0 -and $bodies[1] -ceq $bodies[0]) "R5 a $kind job create's stalled poll changed its terminal body: '$($bodies[1])'"
            # Every poll stalls: the poll ends at its bound, with no outcome and no terminal body retained.
            $a = New-VLiteS8FakeArm
            $a.JobCreateFailures = 1
            $a.JobCreateOperationKind = $kind
            $send = { param($m, $p, $b, $h)
                if ($m -ceq 'GET' -and $p -clike '*/providers/Microsoft.Test/operations/*') { throw $late }
                Invoke-VLiteS8FakeArm $a $m $p $b $h }.GetNewClosure()
            $terminal = [Collections.Generic.List[object]]::new()
            $capture = { param($Outcome, $Body) $terminal.Add($Outcome) }.GetNewClosure()
            $script:Sleeps.Clear()
            $t = New-VLiteS8ArmTransport -Send $send -OwnedIds $owned -Sleep $sleep -PollSeconds 1 -DeadlineSeconds 3
            Refuses { & $t @{ action = 'CreateExact'; id = $ids.job; body = $jobBody; onTerminal = $capture } } '\AARM operation not settled before the deadline\z'
            $state = $t.Module.SessionState.PSVariable.GetValue('state')
            # M9 (B): each of the poll's 3 GETs is first sent again 6 times, 10 seconds apart.
            Assert ($terminal.Count -eq 0 -and $state.TerminalBodies.Count -eq 0 -and @($script:Sleeps | Where-Object { $_ -eq 1 }).Count -eq 3 -and
                @($script:Sleeps | Where-Object { $_ -eq 10 }).Count -eq 18) "R5 a $kind job create whose every poll stalls retained an answer, or passed its bound"
        }
    }
    Safety 'R5 a job create''s Present-state readback counts a GET with no answer as one poll' {
        # With no operation URL the readback decides the outcome, and its body is the terminal body.
        foreach ($stalls in 1, 99) {
            $a = New-VLiteS8FakeArm
            $a.JobCreateFailures = 1
            $a.Hooks.Add(@{ method = 'PUT'; path = "$($ids.job)[?]*"; times = 1; after = $true
                action = { param($Arm) $Arm.Items[$ids.job].pending = 0 }.GetNewClosure() })
            $a.Faults.Add(@{ method = 'PUT'; path = "$($ids.job)[?]*"; times = 1; apply = $true; status = 201; body = '{}' })
            $stall = @{ count = $stalls }
            $send = { param($m, $p, $b, $h)
                if ($m -ceq 'GET' -and $p -clike "$($ids.job)[?]*" -and $stall.count -gt 0) { $stall.count--; throw $late }
                Invoke-VLiteS8FakeArm $a $m $p $b $h }.GetNewClosure()
            $terminal = [Collections.Generic.List[object]]::new()
            $capture = { param($Outcome, $Body) $terminal.Add(@{ outcome = $Outcome; body = $Body }) }.GetNewClosure()
            $script:Sleeps.Clear()
            $t = New-VLiteS8ArmTransport -Send $send -OwnedIds $owned -Sleep $sleep -PollSeconds 1 -DeadlineSeconds 3
            if ($stalls -eq 1) {
                $result = & $t @{ action = 'CreateExact'; id = $ids.job; body = $jobBody; onTerminal = $capture }
                # M9 (B): the stalled read is sent again by the sender, after its 10 seconds, and answers the wait's first poll.
                Assert ($result.operationOutcome -ceq 'Failed' -and $terminal.Count -eq 1 -and $terminal[0].outcome -ceq 'Failed' -and
                    $result.rawBody.Length -gt 0 -and $terminal[0].body -ceq $result.rawBody -and $stall.count -eq 0 -and
                    (@($script:Sleeps) -join ',') -ceq '10') 'R5 a job''s Present-state readback did not read again past a GET with no answer'
            } else {
                Refuses { & $t @{ action = 'CreateExact'; id = $ids.job; body = $jobBody; onTerminal = $capture } } '\APresent state not settled before the deadline\z'
                Assert ($terminal.Count -eq 0 -and @($script:Sleeps | Where-Object { $_ -eq 1 }).Count -eq 3 -and @($script:Sleeps | Where-Object { $_ -eq 10 }).Count -eq 24) 'R5 a job''s Present-state readback whose every GET stalls recorded an outcome, or passed its bound'
            }
            Assert (@($a.Requests | Where-Object { $_.method -ceq 'PUT' }).Count -eq 1) 'R5 a job create past a stalled readback was replayed'
        }
    }
    Safety 'R5 a GET with no answer never confirms an absence: the delete''s wait ends at its bound, and its exact check fails' {
        $a = New-VLiteS8FakeArm
        $null = & (New-TestTransport $a) @{ action = 'CreateExact'; id = $ids.account; body = $accountBody }
        $deleted = @{ sent = $false }
        $send = { param($m, $p, $b, $h)
            if ($m -ceq 'DELETE') { $deleted.sent = $true }
            if ($m -ceq 'GET' -and $p -clike "$($ids.account)[?]*" -and $deleted.sent) { throw $late }
            Invoke-VLiteS8FakeArm $a $m $p $b $h }.GetNewClosure()
        $script:Sleeps.Clear()
        $t = New-VLiteS8ArmTransport -Send $send -OwnedIds $owned -Sleep $sleep -PollSeconds 1 -DeadlineSeconds 3
        Refuses { & $t @{ action = 'DeleteExact'; id = $ids.account } } '\AAbsent state not settled before the deadline\z'
        Assert (@($a.Requests | Where-Object { $_.method -ceq 'DELETE' }).Count -eq 1) 'R5 a delete whose wait for Absent stalls was replayed'
        # The harness's exact check after the wait is a single GET: past its deadline, and sent again 6 times (M9 (B)), it
        # fails and the record stays Confirmed, its cleanup Unknown. Only a GET that answers confirms the absence, on the
        # next cleanup.
        $f = New-SafetyFixture
        $r = Add-SafetyIdentity $f
        $a = $f.arm
        $seen = @{ delete = $false; absent = $false; stalled = 0 }
        $send = { param($m, $p, $b, $h)
            if ($m -ceq 'DELETE') { $seen.delete = $true }
            $response = Invoke-VLiteS8FakeArm $a $m $p $b $h
            if ($m -ceq 'GET' -and $p -clike "$($ids.identities.w0)[?]*" -and $seen.delete) {
                if ($seen.absent) { $seen.stalled++; throw $late }
                if ($response.StatusCode -eq 404) { $seen.absent = $true }
            }
            $response }.GetNewClosure()
        $t = New-VLiteS8ArmTransport -Send $send -OwnedIds $owned -Sleep $sleep -PollSeconds 1 -DeadlineSeconds 5
        Refuses { Remove-VLiteS8Run $plan $f.ledger $f.baseline $t $cleanup { param($x) } } "\A$([regex]::Escape($late))\z"
        Assert ($r.result -ceq 'Confirmed' -and $r.cleanupState -ceq 'Unknown' -and $seen.stalled -eq 7) "R5 an exact check past its body deadline confirmed the absence, or was not sent 7 times ($($seen.stalled))"
        $null = Remove-VLiteS8Run $plan $f.ledger $f.baseline (New-TestTransport $a) $cleanup { param($x) }
        Assert ($r.result -ceq 'Absent' -and $r.cleanupState -ceq 'Confirmed' -and
            @($a.Requests | Where-Object { $_.method -ceq 'DELETE' }).Count -eq 1) 'R5 an answered GET did not confirm the absence, or the delete was replayed'
    }
    if ($safetyFailures.Count) { throw "S8 safety: $($safetyFailures.Count) failing checks: $($safetyFailures -join '; ')" }
    # Ruling 2: only a terminal Failed operation (or the resolved resource outcome) is retryable.
    foreach ($kind in 'AzureAsyncOperation', 'Location', 'Resource') {
        $arm = New-VLiteS8FakeArm
        $arm.JobCreateFailures = 1
        $arm.JobCreateOperationKind = if ($kind -ceq 'Resource') { 'AzureAsyncOperation' } else { $kind }
        if ($kind -ceq 'Resource') {
            $arm.Hooks.Add(@{ method = 'PUT'; path = "$($ids.job)[?]*"; times = 1; after = $true
                action = { param($Arm) $Arm.Items[$ids.job].pending = 0 }.GetNewClosure() })
            $arm.Faults.Add(@{ method = 'PUT'; path = "$($ids.job)[?]*"; times = 1; apply = $true; status = 201; body = '{}' })
        }
        $terminal = [Collections.Generic.List[object]]::new()
        $capture = { param($Outcome, $Body) $terminal.Add(@{ outcome = $Outcome; body = $Body }) }.GetNewClosure()
        $transport = New-TestTransport $arm
        $result = & $transport @{ action = 'CreateExact'; id = $ids.job
            body = '{"properties":{"configuration":{"secrets":[{"name":"only-name","value":"never-retain-me"}]},"template":{"containers":[]}}}'
            onTerminal = $capture }
        Assert ($result.operationOutcome -ceq 'Failed' -and $terminal.Count -eq 1 -and $terminal[0].outcome -ceq 'Failed') "Job terminal $kind failure was not resolved"
        Assert ($result.rawBody -match '"triggerType":\s*"Schedule"' -and -not $result.rawBody.Contains('never-retain-me')) "Job terminal $kind lost its skeleton GET or retained a secret"
        Assert (@($arm.Requests | Where-Object { $_.method -ceq 'PUT' }).Count -eq 1) "Transport replayed $kind job create"
    }
    foreach ($status in 'Canceled', 'Cancelled', 'Unknown') {
        $arm = New-VLiteS8FakeArm
        $arm.JobCreateFailures = 1
        $arm.Hooks.Add(@{ method = 'PUT'; path = "$($ids.job)[?]*"; times = 1; after = $true
            action = { param($Arm) foreach ($op in $Arm.Operations.Values) { $op.outcome = $status } }.GetNewClosure() })
        $terminal = [Collections.Generic.List[object]]::new()
        $capture = { param($Outcome, $Body) $terminal.Add($Outcome) }.GetNewClosure()
        $transport = New-TestTransport $arm
        Refuses { & $transport @{ action = 'CreateExact'; id = $ids.job; body = '{"properties":{}}'; onTerminal = $capture } } 'refusing|not settled before the deadline'
        Assert ($terminal.Count -eq 0 -and @($arm.Requests | Where-Object { $_.method -ceq 'PUT' }).Count -eq 1) "Job $status was treated as retryable Failed"
    }
    # h-wiring: ReadRaw is one admitted GET answered with its exact bytes. It admits the LA preflight's three reads,
    # the C4 request matrix with its nextLink continuations, and the identities' exact GETs, and nothing else.
    function Get-Message([scriptblock]$Action) {
        try { & $Action | Out-Null } catch { return $_.Exception.Message }
        return ''
    }
    $workspaceId = @($script:VLiteS8Originals | Where-Object { $_.type -ceq 'Microsoft.OperationalInsights/workspaces' })[0].id
    $atScope = '&%24filter=atScope%28%29'
    $principalFilter = '&%24filter=principalId%20eq%20%27' + $runActor.objectId + '%27'
    $roleDefinition = "/subscriptions/$subscription/providers/Microsoft.Authorization/roleDefinitions/ba92f5b4-2d11-453d-a403-e96b0029c9fe?api-version=2022-04-01"
    $admittedReads = @("$($environment)?api-version=2024-03-01",
        "$environment/providers/Microsoft.Insights/diagnosticSettings?api-version=2021-05-01-preview",
        "$($workspaceId)?api-version=2023-09-01",
        "$root/resources?api-version=2021-04-01", "$($ids.account)?api-version=2023-05-01",
        "$($ids.account)/blobServices/default/containers?api-version=2023-05-01", "$($ids.account)/localUsers?api-version=2023-05-01",
        "$root/providers/Microsoft.Authorization/roleAssignments?api-version=2022-04-01",
        "$root/providers/Microsoft.Authorization/roleEligibilityScheduleInstances?api-version=2020-10-01$atScope",
        "$root/providers/Microsoft.App/containerApps?api-version=2024-03-01", "$root/providers/Microsoft.App/jobs?api-version=2024-03-01",
        "/subscriptions/$subscription/providers/Microsoft.Authorization/roleAssignments?api-version=2022-04-01$principalFilter",
        $roleDefinition, "$($ids.apps.w0)?api-version=2024-03-01", "$($ids.job)?api-version=2024-03-01",
        "$($ids.registry)?api-version=2023-07-01", (Get-VLiteS8ArmExactPath $grants[0].id),
        "$($ids.apps.w0)/revisions?api-version=2024-03-01", "$originalApp/revisions?api-version=2024-03-01",
        "$($ids.job)/executions?api-version=2024-03-01")
    foreach ($container in @($ids.containers.Values)) {
        $admittedReads += @("$($container)?api-version=2023-05-01", "$container/providers/Microsoft.Authorization/roleAssignments?api-version=2022-04-01$atScope")
    }
    foreach ($identity in @($ids.identities.Values)) {
        $admittedReads += @("$($identity)?api-version=2023-01-31", "$identity/federatedIdentityCredentials?api-version=2023-01-31")
    }
    foreach ($path in $admittedReads) {
        Assert ((Get-Message { Assert-VLiteS8ArmReadPath $path }) -ceq '') "ReadRaw does not admit $path"
    }
    # A list's nextLink adds only $skiptoken to its request.
    foreach ($path in @("$root/resources?api-version=2021-04-01&%24skiptoken=3", "$root/providers/Microsoft.App/jobs?api-version=2024-03-01&%24skiptoken=abc",
        "$root/providers/Microsoft.Authorization/roleEligibilityScheduleInstances?api-version=2020-10-01$atScope&%24skiptoken=3",
        "/subscriptions/$subscription/providers/Microsoft.Authorization/roleAssignments?api-version=2022-04-01$principalFilter&%24skiptoken=3",
        "$($ids.job)/executions?api-version=2024-03-01&`$skiptoken=3")) {
        Assert ((Get-Message { Assert-VLiteS8ArmReadPath $path }) -ceq '') "ReadRaw does not admit the continuation $path"
    }
    $otherRg = "/subscriptions/$subscription/resourceGroups/rg-unrelated"
    foreach ($bad in @("$($environment)?api-version=2023-05-01", "$($environment)?api-version=2024-03-01&%24skiptoken=3",
        "$($environment)?api-version=2024-03-01&api-version=2024-03-01", "$($environment)?api-version=2024-03-01&%24expand=all",
        "$environment/storages?api-version=2024-03-01", "$environment/providers/Microsoft.Insights/diagnosticSettings?api-version=2021-05-01",
        "$($workspaceId)?api-version=2024-03-01", "$($script:VLiteS8Originals[5].id)?api-version=2024-05-01",
        "$root/resources?api-version=2021-04-01$atScope", "$root/resources?api-version=2021-04-01&%24filter=", "$root/resources",
        "$root/resources?api-version", "$root/resources?api-version=2021-04-01&", "$root/providers/Microsoft.Authorization/roleEligibilityScheduleInstances?api-version=2020-10-01",
        "$root/providers/Microsoft.Authorization/roleAssignments?api-version=2022-04-01$atScope",
        "$($ids.containers['s8-data'])/providers/Microsoft.Authorization/roleAssignments?api-version=2022-04-01",
        "$($ids.containers['s8-data'])?api-version=2023-05-01&%24skiptoken=3",
        "/subscriptions/$subscription/providers/Microsoft.Authorization/roleAssignments?api-version=2022-04-01",
        "/subscriptions/$subscription/providers/Microsoft.Authorization/roleAssignments?api-version=2022-04-01&%24filter=principalId%20eq%20%27x%27",
        "/subscriptions/$subscription/providers/Microsoft.Authorization/roleDefinitions/ba92f5b4-2d11-453d-a403-E96B0029C9FE?api-version=2022-04-01",
        "/subscriptions/$subscription/providers/Microsoft.Authorization/roleDefinitions?api-version=2022-04-01",
        "/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/vlite-ha-test-20261126/resources?api-version=2021-04-01",
        "$otherRg/resources?api-version=2021-04-01", "$otherRg/providers/Microsoft.App/containerApps/x1?api-version=2024-03-01",
        "/subscriptions/$subscription/resourcegroups?api-version=2021-04-01", "$($ids.apps.w0)?api-version=2025-03-01",
        "$($ids.job)?api-version=2025-03-01", "$($ids.registry)?api-version=2025-07-01", "$(Get-VLiteS8ArmUsagesPath)",
        "$($ids.job)/start?api-version=2024-03-01", "$($ids.apps.w0)/revisions/x?api-version=2024-03-01",
        "$($ids.account)/blobServices/default/containers?api-version=2023-05-01#x", "$root/resources?api-version=2021-04-01 ")) {
        Assert ((Get-Message { Assert-VLiteS8ArmReadPath $bad }) -ceq 'ReadRaw path not admitted') "ReadRaw admits $bad"
    }
    # The answer is the response's exact octets, with its status and headers; a 404 is an answer, not a refusal.
    $arm = New-VLiteS8FakeArm
    $rawText = '{"id":"' + $environment + '","properties":{"note":"caf' + [char]0xE9 + ' ' + [char]0x2603 + '"}}'
    $arm.Faults.Add(@{ method = 'GET'; path = "$($environment)?api-version=2024-03-01"; status = 200; body = $rawText; times = 1 })
    $transport = New-TestTransport $arm
    $raw = & $transport @{ action = 'ReadRaw'; path = "$($environment)?api-version=2024-03-01" }
    Assert ($raw.status -is [int] -and $raw.status -eq 200 -and $raw.bytes -is [byte[]] -and
        [Linq.Enumerable]::SequenceEqual($raw.bytes, $utf8.GetBytes($rawText)) -and $raw.headers -is [Collections.IDictionary]) 'ReadRaw did not return the exact response octets'
    $absent = & $transport @{ action = 'ReadRaw'; path = "$($ids.account)?api-version=2023-05-01" }
    Assert ($absent.status -eq 404 -and ($utf8.GetString($absent.bytes)) -match 'ResourceNotFound') 'ReadRaw refused a 404 instead of answering it'
    Refuses { & $transport @{ action = 'ReadRaw'; path = "$($ids.apps.w0)?api-version=2024-03-01" } } 's8_probe_refused'
    Refuses { & $transport @{ action = 'ReadRaw'; path = $null } } 'ReadRaw path not admitted'
    Assert ($arm.Requests.Count -eq 2 -and @($arm.Requests | Where-Object { $_.method -cne 'GET' -or -not [string]::IsNullOrEmpty($_.body) }).Count -eq 0) 'ReadRaw sent more than its GETs, or a refused path reached ARM'
    # The harness admits ReadRaw only on an admitted path, before the transport runs.
    $script:RawCalls = 0
    $stub = { param($Request) $script:RawCalls++; return @{ status = 200; bytes = [byte[]]@(); headers = @{} } }
    $null = Invoke-VLiteS8Transport 'Transport' $stub @{ action = 'ReadRaw'; path = "$($environment)?api-version=2024-03-01" }
    Refuses { Invoke-VLiteS8Transport 'Transport' $stub @{ action = 'ReadRaw'; path = "$($ids.apps.w0)?api-version=2025-03-01" } } 'ReadRaw path not admitted'
    Refuses { Invoke-VLiteS8Transport 'Plan' $stub @{ action = 'ReadRaw'; path = "$($environment)?api-version=2024-03-01" } } 'offline Plan prohibits Azure transport'
    Assert ($script:RawCalls -eq 1) 'the harness passed a refused ReadRaw to the transport'
    # ReadRaw goes through the transport's one Send, so it keeps the live sender's cap and body deadline (ruling 5): a read
    # that fails at the deadline, sent again by M9 (B) as a GET with no answer is, 6 times, then failing; an answer is its
    # exact octets, a leading BOM included.
    $arm = New-VLiteS8FakeArm
    $lateSend = { param($m, $p, $b, $h)
        $null = Invoke-VLiteS8FakeArm $arm $m $p $b $h
        throw $late }.GetNewClosure()
    $script:Sleeps.Clear()
    $transport = New-VLiteS8ArmTransport -Send $lateSend -OwnedIds $owned -RunTokens @($runId) -Sleep $sleep -PollSeconds 1 -DeadlineSeconds 20
    Refuses { & $transport @{ action = 'ReadRaw'; path = "$($environment)?api-version=2024-03-01" } } ('\A' + [regex]::Escape($late) + '\z')
    Assert ($arm.Requests.Count -eq 7 -and (@($script:Sleeps) -join ',') -ceq '10,10,10,10,10,10') "ReadRaw did not send a read whose body passed its deadline again 6 times, then fail ($($arm.Requests.Count) requests, slept '$(@($script:Sleeps) -join ',')')"
    & {
        $handler = [VLiteS8BodyFake.FixtureHandler]::new()
        $patient = New-VLiteS8ArmSender -Handler ({ $handler }.GetNewClosure()) -TokenRunner $fixtureToken -BodyDeadlineMilliseconds 30000 -ReadDelete
        $hasty = New-VLiteS8ArmSender -Handler ({ $handler }.GetNewClosure()) -TokenRunner $fixtureToken -BodyDeadlineMilliseconds 250 -ReadDelete
        $path = "$($environment)?api-version=2024-03-01"
        $octets = [byte[]](@(0xEF, 0xBB, 0xBF) + $utf8.GetBytes('{"id":"' + $environment + '","note":"caf' + [char]0xE9 + ' ' + [char]0x2603 + '"}'))
        $handler.Enqueue((New-VLiteS8FakeResponse 200 @{ 'x-ms-request-id' = 'raw' } (New-VLiteS8FakeBody $octets -Chunk 7 -DelayMilliseconds 2)))
        $transport = New-VLiteS8ArmTransport -Send $patient -OwnedIds $owned -RunTokens @($runId) -Sleep $sleep -PollSeconds 1 -DeadlineSeconds 20
        $raw = & $transport @{ action = 'ReadRaw'; path = $path }
        Assert ($raw.status -eq 200 -and [Linq.Enumerable]::SequenceEqual($raw.bytes, $octets) -and $raw.headers['x-ms-request-id'] -ceq 'raw') 'ReadRaw through the live sender did not answer the exact octets'
        # M9 (B): a body that stalls past the deadline ends that exchange (its response disposed, within the fake's outer
        # bound); the identical GET goes again after the default wait, recorded with its class, and its answer is the read.
        $stalled = New-VLiteS8FakeBody ($utf8.GetBytes('{"id":"')) -Stall
        $response = New-VLiteS8FakeResponse 200 @{} $stalled
        $handler.Enqueue($response)
        $handler.Enqueue((New-VLiteS8FakeResponse 200 @{ 'x-ms-request-id' = 'again' } (New-VLiteS8FakeBody $octets)))
        $script:Sleeps.Clear()
        $transport = New-VLiteS8ArmTransport -Send $hasty -OwnedIds $owned -RunTokens @($runId) -Sleep $sleep -PollSeconds 1 -DeadlineSeconds 20
        $outcome = Measure-VLiteS8Read { & $transport @{ action = 'ReadRaw'; path = $path } }
        $record = @(& $transport @{ action = 'TransportRecord' })
        Assert ($outcome.Message -ceq '' -and $outcome.Result.status -eq 200 -and [Linq.Enumerable]::SequenceEqual($outcome.Result.bytes, $octets) -and
            $outcome.Result.headers['x-ms-request-id'] -ceq 'again' -and $outcome.Milliseconds -lt $outer -and $response.Content.Disposed -and
            -not $stalled.OuterBoundReached) "ReadRaw through the live sender did not end the late exchange at its body deadline, then read again: '$($outcome.Message)'"
        Assert ($handler.Requests.Count -eq 3 -and $handler.Requests[1] -ceq "GET https://management.azure.com$path" -and $handler.Requests[2] -ceq $handler.Requests[1] -and
            (@($script:Sleeps) -join ',') -ceq '10' -and $record.Count -eq 1 -and $record[0].kind -ceq 'no-answer' -and $record[0].status -ceq 'body deadline') 'ReadRaw through the live sender did not send the late read again once, identically, recorded with its class'
    }
    # Pre-go lane 1, F1: a live ARM sender is built for exactly one use. For a go mode, its first request checks the go,
    # before its token, and a refusal sends nothing; once passed, the check is not repeated. Read-and-delete, for
    # Postflight and Cleanup, needs no go and sends only GET and DELETE, refusing any other method before its token.
    # The token runner's seam records each request for a token, with its arguments, and refuses it (T2-2: never az).
    $tokenAsks = [Collections.Generic.List[string]]::new()
    $askToken = { param([string[]]$Arguments) $tokenAsks.Add($Arguments -join ' '); throw 'fixture: the token was asked for' }.GetNewClosure()
    & {
        # T2-2(c): the go passes in this block, where the Rehearsal sender sends; the go-refusal cases shadow it in turn.
        function Assert-VLiteS8LiveGo([string]$Mode, [string]$CandidateSha) { $script:LiveGoChecks.Add("$Mode $CandidateSha") }
        foreach ($case in @(@{}, @{ GoMode = 'Image'; CandidateSha = $liveCandidate; ReadDelete = $true })) {
            Refuses { New-VLiteS8ArmSender @case } '\As8_arm_refused: a live ARM sender is built either -GoMode or -ReadDelete\z'
        }
        Refuses { New-VLiteS8ArmSender -GoMode Postflight -CandidateSha $liveCandidate } '\As8_go_refused: live: no go mode Postflight\z'
        Refuses { New-VLiteS8ArmSender -GoMode Image -CandidateSha ('C' * 40) } '\As8_go_refused: live: no candidate\z'
        $handler = [VLiteS8BodyFake.FixtureHandler]::new()
        $goSeen = $script:LiveGoChecks.Count
        $reader = New-VLiteS8ArmSender -Handler ({ $handler }.GetNewClosure()) -TokenRunner $askToken -ReadDelete
        $path = "$($environment)?api-version=2024-03-01"
        foreach ($method in 'PUT', 'POST', 'PATCH', 'get') {
            Refuses { & $reader $method $path '{}' @{} } ('\As8_arm_refused: a read-and-delete sender sends no ' + $method + '\z')
        }
        foreach ($method in 'GET', 'DELETE') { Refuses { & $reader $method $path $null @{} } '\Afixture: the token was asked for\z' }
        $armTokenArguments = (Get-VLiteS8ArmTokenArguments) -join ' '
        Assert ($handler.Requests.Count -eq 0 -and $script:LiveGoChecks.Count -eq $goSeen -and ($tokenAsks -join '|') -ceq "$armTokenArguments|$armTokenArguments") 'F1 a read-and-delete sender checked a go, sent a request, or asked for another token'
        & {
            function Assert-VLiteS8LiveGo([string]$Mode, [string]$CandidateSha) { $script:LiveGoChecks.Add("$Mode $CandidateSha"); throw 's8_go_refused: fixture' }
            $gated = New-VLiteS8ArmSender -Handler ({ $handler }.GetNewClosure()) -TokenRunner $askToken -GoMode Image -CandidateSha $liveCandidate
            foreach ($method in 'GET', 'PUT') { Refuses { & $gated $method $path '{}' @{} } '\As8_go_refused: fixture\z' }
        }
        Assert ($handler.Requests.Count -eq 0 -and $tokenAsks.Count -eq 2 -and (@($script:LiveGoChecks | Select-Object -Skip $goSeen) -join '|') -ceq "Image $liveCandidate|Image $liveCandidate") 'F1 a sender whose go refused took its token or sent, or did not check again'
        $tokenState = @{ asks = 0 }
        $secondToken = { param([string[]]$Arguments) $tokenState.asks++; if ($tokenState.asks -eq 1) { throw 'fixture: the token was asked for' }; 'fixture-arm-token' }.GetNewClosure()
        $gated = New-VLiteS8ArmSender -Handler ({ $handler }.GetNewClosure()) -TokenRunner $secondToken -GoMode Rehearsal -CandidateSha $liveCandidate
        Refuses { & $gated 'PUT' $path '{}' @{} } '\Afixture: the token was asked for\z'
        $handler.Enqueue((New-VLiteS8FakeResponse 201 @{} (New-VLiteS8FakeBody ($utf8.GetBytes('{}')))))
        $answer = & $gated 'PUT' $path '{}' @{}
        Assert ($answer.StatusCode -eq 201 -and $handler.Requests.Count -eq 1 -and $handler.Authorizations[0] -ceq 'Bearer fixture-arm-token' -and $tokenState.asks -eq 2 -and
            (@($script:LiveGoChecks | Select-Object -Skip ($goSeen + 2)) -join '|') -ceq "Rehearsal $liveCandidate") 'F1 a passed go was checked again, or the sender did not send after it with its token'
        # Batch 73 (coordinator ruling 4): a revision action goes only through the Run go's sender. Image's and Rehearsal's
        # refuse a POST that names a revision, whatever the case of the method or the path, before their go and token;
        # their other requests (a job start, a replicas read) still reach the go. Run's takes the revision action to its go.
        $revisionApp = "$script:VLiteS8Root/providers/Microsoft.App/containerApps/vha-s8-$runId-w0"
        $revisionAction = "$revisionApp/revisions/vha-s8-$runId-w0--r1/restart?api-version=2024-03-01"
        $revisionRefusal = '\As8_arm_refused: a revision action goes only through the Run go''s sender\z'
        & {
            function Assert-VLiteS8LiveGo([string]$Mode, [string]$CandidateSha) { $script:LiveGoChecks.Add("$Mode $CandidateSha"); throw 's8_go_refused: fixture' }
            $goSeen = $script:LiveGoChecks.Count
            foreach ($mode in 'Image', 'Rehearsal') {
                $other = New-VLiteS8ArmSender -Handler ({ $handler }.GetNewClosure()) -TokenRunner $askToken -GoMode $mode -CandidateSha $liveCandidate
                foreach ($path in @($revisionAction, $revisionAction.Replace('/revisions/', '/Revisions/'))) {
                    foreach ($method in 'POST', 'post') { Refuses { & $other $method $path $null @{} } $revisionRefusal }
                }
                Assert ($script:LiveGoChecks.Count -eq $goSeen) "F1 the $mode sender checked its go before refusing a revision action"
                Refuses { & $other 'POST' "$script:VLiteS8Root/providers/Microsoft.App/jobs/vha-s8-$runId-drv/start?api-version=2024-03-01" $null @{} } '\As8_go_refused: fixture\z'
                Refuses { & $other 'GET' "$revisionApp/revisions/vha-s8-$runId-w0--r1/replicas?api-version=2024-03-01" $null @{} } '\As8_go_refused: fixture\z'
                $goSeen += 2
            }
            $runSender = New-VLiteS8ArmSender -Handler ({ $handler }.GetNewClosure()) -TokenRunner $askToken -GoMode Run -CandidateSha $liveCandidate
            Refuses { & $runSender 'POST' $revisionAction $null @{} } '\As8_go_refused: fixture\z'
            Assert ($handler.Requests.Count -eq 1 -and $script:LiveGoChecks.Count -eq $goSeen + 1 -and $tokenAsks.Count -eq 2 -and
                $script:LiveGoChecks[$goSeen] -ceq "Run $liveCandidate") 'F1 the Run sender did not take its revision action to its own go, or a sender sent or asked for its token'
        }
    }
    # T2-2 (coordinator, batch 73): the sender's own token runner (the Azure CLI) and handler are live defaults. In process,
    # where only the command line sets the live switch (VLiteS8Live, qualify-disposable-writer.ps1), a sender missing
    # either seam refuses for each use, once its arguments are admitted and before anything runs; with both it is built.
    $liveRefusal = '\As8_live_refused: the ARM sender \(only the command line runs a live default\)\z'
    foreach ($use in @(@{ ReadDelete = $true }, @{ GoMode = 'Image'; CandidateSha = $liveCandidate }, @{ GoMode = 'Rehearsal'; CandidateSha = $liveCandidate },
            @{ GoMode = 'Run'; CandidateSha = $liveCandidate })) {
        foreach ($seams in @(@{}, @{ Handler = $fixtureHandler }, @{ TokenRunner = $fixtureToken })) {
            Refuses { New-VLiteS8ArmSender @use @seams } $liveRefusal
        }
        Assert ((New-VLiteS8ArmSender @use -Handler $fixtureHandler -TokenRunner $fixtureToken) -is [scriptblock]) "T2-2 a sender with both seams was refused: $((@($use.Keys) | Sort-Object) -join ',')"
    }
    $armSource = ${function:New-VLiteS8ArmSender}.ToString()
    Assert ($armSource.Contains('$output = & az @Arguments 2>$null') -and $armSource.Contains('TokenArguments = (Get-VLiteS8ArmTokenArguments)')) 'T2-2 the default token runner is not the Azure CLI over the pinned arguments'
    # T2-2(c): outside the cases that stand in for it, the go check is the real one, which refuses a mode that is not live.
    Refuses { Assert-VLiteS8LiveGo 'Postflight' ('0' * 40) } '(?-i)\As8_go_refused: live: no go mode Postflight\z'
    Exit-VLiteS8AzGuard $azGuard
    Write-Output "s8-arm-transport: $script:Checks checks passed"
} finally {
    Remove-Item -LiteralPath $scratch -Recurse -Force
}
