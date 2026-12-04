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
  gateway-keygen.
Values that exist only at run time are placeholders: <repository>, <worktree> and <keygen-dir>, an
identity grant's principal (read back from its identity; the run actor's grant names the plan's
runActor), the secret values only an app PUT carries
(their names are listed) and a driver step's execution, <execution>. An s8-image-inputs manifest lists phase 1: the baseline, the run ACR's
create and the image build. An s8-inputs manifest lists phase 2: keygen, the start check, the LA
preflight (h-wiring: its three exact GETs, the query API's token, then its one pinned query by its
exact URL), the environment's core quota, the registry import, every create, then cleanup of the complete run and the postflight reads. A run
that stops earlier cleans up the subset it ledgered, in the same order. The scenario steps are
not listed: -Mode Plan prints them as the scenario table (s8-scenarios.ps1), and they stay refused
until the coordinator's go. Get-VLiteS8DriverStepCommands lists one driver step (item 5): its
job's conditional create with its operation polls, one start, the execution and job checks, the
wait, then the job's conditional exact-ID delete with its operation polls, as the main path's;
the driver slice prints it with the steps that run it.
Assert-VLiteS8CommandScope refuses a list that reaches beyond the S8 resource group and the run:
writes go only to exact run-owned IDs, and reads only to those, the group's lists, the
subscription's group list, the reused environment's lists (its diagnostic settings included) and
the originals' projections. The one POST starts a driver step job, with no body, and only a step
job's executions are read. The one data-plane URL is the preflight's pinned query of the run's
workspace. az runs only for the S8 token, phase 2's Log Analytics token and, in phase 1, the run
ACR's build; git only for phase 1's checkout; the pinned tool only for gateway-keygen.
The suites compare each list with the requests the fake ARM and the fake runners record.
#>

$script:VLiteS8RepositoryPlaceholder = '<repository>'
$script:VLiteS8WorktreePlaceholder = '<worktree>'
$script:VLiteS8KeygenPlaceholder = '<keygen-dir>'
$script:VLiteS8ExecutionPlaceholder = '<execution>'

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
    # creates in Invoke-VLiteS8Provision's order, then the apps and the job.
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
    return ,$order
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
    # byte-exact worktree of candidateSha, removed afterwards.
    if ($Plan.phase -cne 'image') { throw 'not a phase-1 plan' }
    $repository = $script:VLiteS8RepositoryPlaceholder
    $worktree = $script:VLiteS8WorktreePlaceholder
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
        (New-VLiteS8LocalCommand 'image' 'image-build' 'az' (Get-VLiteS8ImageHashLogArguments $Plan '<binary-run-id>') 'binary-hash-logs'),
        (New-VLiteS8LocalCommand 'image' 'image-build' 'git' @('-C', $repository, 'worktree', 'remove', '--force', $worktree) 'cleanup'),
        (New-VLiteS8LocalCommand 'image' 'image-build' 'git' @('-C', $repository, 'worktree', 'prune') 'cleanup'))
    return ,$commands
}

function Get-VLiteS8PhaseTwoCommands($Plan) {
    # Invoke-VLiteS8PhaseTwo, then Remove-VLiteS8Run and Postflight over the complete run.
    if ($Plan.phase -ceq 'image') { throw 'not a phase-2 plan' }
    $entries = Get-VLiteS8RunLedgerOrder $Plan
    $registry = $entries[0]
    $commands = @(Get-VLiteS8TokenCommand 'run')
    $commands += Get-VLiteS8KeygenCommand $Plan
    $commands += Get-VLiteS8InventoryCommands 'run' 'start'
    $commands += Get-VLiteS8PreflightCommands $Plan
    $commands += New-VLiteS8ArmCommand 'run' 'capacity' 'GET' (Get-VLiteS8ArmUsagesPath) 'list'
    $commands += @((Get-VLiteS8GetCommand 'run' $Plan.imports[$registry.id].operationId $registry.id 'import'),
        (Get-VLiteS8GetCommand 'run' $Plan.imports[$registry.id].operationId $registry.id 'readback'))
    foreach ($entry in @($entries | Select-Object -Skip 1)) { $commands += Get-VLiteS8CreateCommands 'run' $Plan $entry }
    $commands += Get-VLiteS8CleanupCommands $Plan $entries
    $commands += Get-VLiteS8PostflightCommands $Plan $entries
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

function Assert-VLiteS8CommandScope($Plan, $Commands) {
    # Decision 21: the list touches only the S8 group and the run's own resources. IDs compare
    # exactly (ordinal), as the transport sends them. Only phase 1 builds the image (decision 20(d)).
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
    # body and has its executions read.
    $starts = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    # h-wiring: phase 2's LA preflight reads its three exact paths and queries the run's workspace once, pinned.
    $queries = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    if (-not $imagePhase) {
        foreach ($path in Get-VLiteS8LogPreflightRequests) { $null = $reads.Add($path) }
        $null = $queries.Add((Get-VLiteS8LogUrl $Plan.logWorkspaceCustomerId $script:VLiteS8LogAccessQuery $script:VLiteS8LogAccessTimespan))
        $null = $reads.Add((Get-VLiteS8ArmUsagesPath))
        foreach ($entry in @(@($Plan.resources) | Where-Object { $_.type -ceq 'Microsoft.App/jobs' -and $null -ne $_.step })) {
            $null = $starts.Add((Get-VLiteS8ArmJobPath $entry.id 'start'))
            $null = $reads.Add((Get-VLiteS8ArmJobPath $entry.id 'executions'))
            $null = $reads.Add((Get-VLiteS8ArmJobPath $entry.id "executions/$script:VLiteS8ExecutionPlaceholder"))
        }
    }
    foreach ($command in @($Commands)) {
        if ($command -isnot [Collections.IDictionary]) { throw 'command list entries must be commands' }
        $label = "$($command.method) $($command.path)$($command.url)$($command.file) $(@($command.arguments) -join ' ')".Trim()
        if ($command.Contains('url') -and ($command.method -cne 'GET' -or $command.url -isnot [string] -or -not $queries.Contains($command.url) -or
            $command.Contains('path') -or $command.Contains('body'))) {
            throw "the command list queries beyond the run's Log Analytics workspace: $label"
        }
        switch -CaseSensitive ($command.method) {
            'GET' {
                if ($command.Contains('url')) { continue }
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
                if ($command.path -isnot [string] -or -not $starts.Contains($command.path) -or $command.Contains('body')) {
                    throw "the command list starts beyond the run's driver step jobs: $label"
                }
            }
            'RUN' {
                $arguments = [string[]]@($command.arguments)
                if ($command.file -ceq 'az') {
                    $subscription = Get-VLiteS8ArgumentValue $arguments '--subscription'
                    $token = ($arguments -join "`n") -ceq ((Get-VLiteS8ArmTokenArguments) -join "`n") -or
                        (-not $imagePhase -and ($arguments -join "`n") -ceq ((Get-VLiteS8LogTokenArguments) -join "`n"))
                    $build = $imagePhase -and $arguments.Count -ge 2 -and $arguments[0] -ceq 'acr' -and $arguments[1] -ceq 'build' -and
                        (Get-VLiteS8ArgumentValue $arguments '--registry') -ceq $registryName -and
                        (Get-VLiteS8ArgumentValue $arguments '--resource-group') -ceq $script:VLiteS8Group
                    $show = $imagePhase -and $arguments.Count -ge 3 -and ($arguments[0..2] -join ' ') -ceq 'acr repository show' -and
                        (Get-VLiteS8ArgumentValue $arguments '--name') -ceq $registryName
                    $hash = [string]::Equals($Plan.phase, 'image', [StringComparison]::Ordinal) -and (
                        ($arguments.Count -ge 2 -and [string]::Equals(($arguments[0..1] -join ' '), 'acr run', [StringComparison]::Ordinal)) -or
                        ($arguments.Count -ge 3 -and [string]::Equals(($arguments[0..2] -join ' '), 'acr task logs', [StringComparison]::Ordinal))) -and
                        [string]::Equals((Get-VLiteS8ArgumentValue $arguments '--registry'), $registryName, [StringComparison]::Ordinal)
                    if (-not [string]::Equals($subscription, $script:VLiteS8Subscription, [StringComparison]::Ordinal) -or -not ($token -or $build -or $show -or $hash)) {
                        throw "the command list runs az beyond the S8 subscription and the run ACR: $label"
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
