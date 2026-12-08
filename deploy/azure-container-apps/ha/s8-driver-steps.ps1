#Requires -Version 5.1
<#
DD-009 S8 driver step jobs (the coordinator's ruling on F2f's item 5, 2026-12-03).

drv's own template is the capacity probe (F2d ruling 1), and an execution override replaces a
job's whole template, so it can't carry the secret volume at /run/vlite. So each driver command
line runs in its own run-owned job, vha-s8-<run>-drv-<step>: drv's admitted body with its args set
to that step's command line. The coordinator approved these jobs as new ARM writes in the test
group, on seven conditions:
1. Names (Get-VLiteS8StepJobName). A step name is lowercase letters and digits in hyphen-separated
   words, and its job name must fit the Container Apps job grammar: 2-32 characters, starting with
   a letter and ending alphanumeric. A step whose name can't fit refuses the plan, so
   ValidateInputs, Plan and both phases refuse it. A name is never truncated or hashed.
2. Lifecycle (Invoke-VLiteS8DriverStep). Each step job is plan-owned, so cleanup deletes it at rank
   1 and postflight checks it absent, but both are backstops. The step creates it just in time,
   through the ledgered create path, from its admitted, hashed body with the run tags, and it is
   never updated. It starts once: its retry limit is 0 (drv's admission), and a Dispatched start is
   flushed before the POST, so no process starts it again. Its execution is read to its terminal
   state, and then the job is deleted by exact ID at once.
3. An unknown create resolves only by an exact-name readback compared with the admitted body. A
   mismatch stops the run as foreign, and that job is not deleted.
4. After the start, the execution's properties.template must equal the admitted container. The
   execution doesn't show volume mounts, so the job's own readback must equal the admitted body,
   the secret mount at /run/vlite included, right after the start and again after the execution.
   Any difference stops the run before the output is read, and the job is left for the backstop
   cleanup.
5. Run-time values, such as an earlier step's operation ID, are admitted against their named
   grammar at the step and recorded in the ledger. They are command-line arguments, which ARM
   returns in every readback, so they are never secret.
6. Before phase 2's first write, the environment's consumption-core quota must have room for the
   run, its largest step concurrency included (Test-VLiteS8EnvironmentCapacity).
7. The suites run all of it against the fake ARM, with mutants.
Decision 35(h) ruling 3 (coordinator, 2026-12-04) binds two drv steps the product has today: seed
(`authority seed-publish`) and binding (S5's `tenant-deployment campaign-binding`). N5 (coordinator
rulings (a) to (c), 2026-12-05) adds a third after the binding, control (`control-state publish`),
which publishes the run's control state before any request step reads it. Batch 73 (coordinator,
2026-12-05) adds a fourth after the control step, report (S5's `tenant-deployment transfer-report`):
its one marker line is the source of xfer's transfer request, since transfer-report has no request
form and no job is added after the checkpoint. All four run before the checkpoint, so they stay just
in time with their values baked into their args.

Decision 41 (W6, the CI child's design, accepted) binds every drv step after the checkpoint: D9's
acceptance, the transfers, the unstaged T run, the stage and the staged suffix run. There is no
start override anywhere: the Jobs Start override container has no volumes, so it can't declare the
/run/vlite mount. So each step runs in a job pre-created for one planned (step, n) before the
checkpoint (Invoke-VLiteS8RequestJobs), since the foundation fixes the admitted job set there:
vha-s8-<run>-drv-<step>-<n>, drv's admitted body with the step's fixed args only (its verb, drv's
projected files, the run's control object and tenant, and its request number). It is plan-owned,
created through the ledgered create path with its readback compared with that body, never updated,
started at most once, deleted only by cleanup (rank 1) and checked absent by postflight. Its
per-invocation values arrive only in its request, {evidence prefix}requests/v1/{step}/{n}.json
(vlite.s8-drv-request/1), which the run actor publishes create-only and ledgers before the job's
one start (Invoke-VLiteS8RequestStep). The start has no body; the execution must run the admitted
container and the job must still be the admitted body, as condition 4 requires. An Unknown start is
never replayed: a retry takes the step's next n, and a step with none left stops the run.
#>

# One @{ step; args; values } per driver command line. args follow the server binary (drv's
# command); an argument "<name>" is a run-time value, which values declares with its grammar's
# name. Decision 35(h) ruling 3 binds:
# - seed: the ABSENT seed (WP-B1, decision 32(b)), approved for no readers. It reads drv's own
#   archive target and policy, stages in /data (drv's EmptyDir) and pins 8 dimensions, because it
#   publishes the empty manifest and so writes no vectors. The account allows no shared key, so it
#   passes none.
# - binding: S5's read-only, unaudited campaign-binding (2e6cbfee, HA batch 46). It reads both target
#   files, the authority record and the seed chain's objects, never the control state itself
#   (campaign_binding.rs, steps 1 to 7), so it runs before the control step publishes it;
#   /admin is the image's own admin directory (Dockerfile runtime stage).
# - control: N5's control-state publish (rulings (a) to (c)). It creates generation 1 of the run's control
#   object, which each request step's verb reads (control_state_missing without it) and the transfers and
#   work then update (lifecycle_cas), so drv's Contributor on s8-control stays until cleanup (ruling (a)).
#   Its admin directory is /data, drv's EmptyDir: empty and private to the step's own execution, so
#   generation 1 has no credential and no tenant (ruling (b)). It passes no --directory-file (ruling (c))
#   and no shared key, which the account doesn't allow.
# - report (batch 73; S5's amendment A): the read-only transfer-report over the same control object, after the
#   control step. It reads the target's authority record and the control state the control step published, writes
#   neither, and prints one marker line, vlite.dd009-transfer-report/1, the source of xfer's transfer request. Its
#   flags are the binding's; /admin is the admin directory it locks and audits in.
# The qualify suite drift-guards all four against the product's flags, values, paths and dimensions.
$script:VLiteS8DriverSteps = @(
    @{ step = 'seed'
        args = @('authority', 'seed-publish', '--target-file', '/run/vlite/archive-target.json', '--installation-id', '<installation>',
            '--scope-id', '<scope>', '--archive-policy-file', '/run/vlite/archive-policy.json', '--staging-dir', '/data', '--seed-id', '<seed>',
            '--dimensions', '8', '--tenant-id', '<tenant>', '--approve-no-readers', 'absent-v1')
        values = @{ installation = 'installation'; scope = 'scope'; seed = 'seed'; tenant = 'tenant' } },
    @{ step = 'binding'
        args = @('tenant-deployment', 'campaign-binding', '--tenant', '<tenant>', '--authority-target-file', '/run/vlite/archive-target.json',
            '--target-file', '/run/vlite/control-target.json', '--object', '<object>', '--admin-dir', '/admin')
        values = @{ object = 'object'; tenant = 'tenant' } },
    @{ step = 'control'
        args = @('control-state', 'publish', '--target-file', '/run/vlite/control-target.json', '--object', '<object>', '--admin-dir', '/data')
        values = @{ object = 'object' } },
    @{ step = 'report'
        args = @('tenant-deployment', 'transfer-report', '--tenant', '<tenant>', '--authority-target-file', '/run/vlite/archive-target.json',
            '--target-file', '/run/vlite/control-target.json', '--object', '<object>', '--admin-dir', '/admin')
        values = @{ object = 'object'; tenant = 'tenant' } }
)
# The only --dimensions a step passes: the seed's (decision 35(h) ruling 3).
$script:VLiteS8SeedDimensions = '8'
# The only directories a step names: drv's EmptyDir, the seed's staging and the control step's admin directory,
# and campaign-binding's admin directory (sorted ordinally).
$script:VLiteS8DriverDirectories = @('/admin', '/data')
# Run-time value grammars, each the product's own check:
# - operation: a tenant-deployment operation ID, the first 32 hex characters of a SHA-256
#   (src/server/tenant_provisioning.rs, operation_id);
# - installation: backup_policy::valid_installation, 16 lowercase hex;
# - scope: identity.scopeId's rule (authority init);
# - seed and tenant: tenant_provisioning::is_hex(id, 32), as seed-publish checks --seed-id and --tenant-id;
# - object: control_state::valid_object_name without a slash (s8-secrets.ps1).
$script:VLiteS8StepValueGrammars = @{ operation = '\A[0-9a-f]{32}\z'; installation = '\A[0-9a-f]{16}\z'
    scope = '\A[A-Za-z0-9._-]{1,128}\z'; seed = '\A[0-9a-f]{32}\z'; tenant = '\A[0-9a-f]{32}\z'; object = $script:VLiteS8ObjectGrammar }
# The server's offline verbs a step may run (src/bin/vlite-server.rs): never a server, the gateway,
# gateway-keygen or failover.
$script:VLiteS8DriverVerbs = @('authority', 'tenant-deployment', 'control-state')
# Invoke-VLiteS8DriverStep deletes its job before it returns, and Invoke-VLiteS8RequestStep awaits its
# execution's end before it returns, so at most one step job runs at a time.
$script:VLiteS8MaxConcurrentSteps = 1
# Decision 41 (W6): the drv steps after the checkpoint, ONE table, frozen to Decision 41's section 1.8 addendum on
# 2026-12-04 with amendment 1 folded in (dd009-d9-v1-values.md, sections A and C): each step's verb, request flag and
# closed values shape; the pools are the harness's. A value names its type
# in VLiteS8RequestValueTypes. n is one ASCII digit, so a pool holds at most 10 and every job name fits the job grammar
# unchanged (suffix-9 is the longest, at 8 characters). Each pool is the step's planned uses plus one spare, a job that is
# started only after a refused or lost request (coordinator ruling, 2026-12-05): d9 1 + 1; xfer 2 + 1, the bootstrap
# transfer and ruling 3's second transfer; work 2 + 1; stage and suffix at most 2 + 1.
$script:VLiteS8RequestSteps = @(
    [ordered]@{ step = 'd9'; verb = @('tenant-deployment', 'd9-accept'); flag = '--request'; pool = 2
        values = [ordered]@{ c4_packet = 'artifact'; candidate = 'artifact'; expected_candidate_digest = 'candidate-digest'; idempotency_key = 'hex64' } },
    [ordered]@{ step = 'xfer'; verb = @('tenant-deployment', 'transfer'); flag = '--request'; pool = 3
        values = [ordered]@{ request = 'artifact' } },
    [ordered]@{ step = 'work'; verb = @('tenant-deployment', 'work'); flag = '--request'; pool = 3
        values = [ordered]@{ operation_id = 'operation' } },
    [ordered]@{ step = 'stage'; verb = @('tenant-deployment', 'transfer-stage'); flag = '--request'; pool = 3
        values = [ordered]@{ operation_id = 'operation' } },
    [ordered]@{ step = 'suffix'; verb = @('tenant-deployment', 'work'); flag = '--suffix-request'; pool = 3
        values = [ordered]@{ operation_id = 'operation'; suffix_attempt = 'attempt'; suffix_fence = 'fence'; campaign_binding = 'artifact'
            c4_foundation = 'artifact'; c4_live = 'artifact'; successor_route = 'route-artifact' } }
)
# The fixed args every request step's job takes after its verb (the addendum's section A): the run's tenant
# and control object, which phase 2 knows before it starts, and drv's four projected files. The request flag
# and n follow them. No other value ever enters a pre-created job's body, so its hash is the same whatever the
# step's later values are, and a route file never does (amendment 1 moves the successor route into a request).
$script:VLiteS8RequestStepArgs = @('--tenant', '<tenant>', '--target-file', '/run/vlite/control-target.json', '--object', '<object>',
    '--admin-dir', '/admin', '--authority-target-file', '/run/vlite/archive-target.json', '--evidence-target-file', '/run/vlite/evidence-target.json')
# The run's own values a pre-created job's args take, by name.
$script:VLiteS8RequestPlanValues = @('object', 'tenant')
# The values' types (the addendum's sections B and C): an ArtifactRef under G's artifact() rules, the D9 candidate's
# tagged digest, 64 or 32 lowercase hex, the live packet's attempt grammar, a positive safe integer, and the successor
# route's ArtifactRef, bounded by CR-I8-2's 16 KiB (amendment 1).
$script:VLiteS8RequestValueTypes = @('artifact', 'attempt', 'candidate-digest', 'fence', 'hex64', 'operation', 'route-artifact')
# The envelope (W6): its schema, its binding digest's domain (the C4 module's), and P6's bounded GET.
$script:VLiteS8RequestSchema = 'vlite.s8-drv-request/1'
$script:VLiteS8RequestBindingDomain = 'vlite.s8-c4-binding/1'
$script:VLiteS8RequestMaxBytes = 16KB
$script:VLiteS8RequestArtifactMaxBytes = 1MB
# CR-I8-2's bound on the successor route's bytes (successor_route.rs, MAX_ROUTE_BYTES).
$script:VLiteS8RequestRouteMaxBytes = 16KB
# ACA documents no per-environment app or job count. Its per-environment quota is cores, "the sum of
# cores requested by each active replica across all apps in the environment" (its quotas page).
$script:VLiteS8CoreQuota = 'ManagedEnvironmentConsumptionCores'

function Get-VLiteS8StepJobName([string]$RunId, [string]$Step) {
    if ($Step -cnotmatch '\A[a-z0-9]+(?:-[a-z0-9]+)*\z') {
        throw "driver step name '$Step' must be lowercase letters and digits in hyphen-separated words"
    }
    $name = "vha-s8-$RunId-drv-$Step"
    # Condition 1: the Container Apps job grammar. A name that can't fit refuses the plan.
    if ($name -cnotmatch '\A[a-z][a-z0-9-]{0,30}[a-z0-9]\z') {
        throw ("driver step '$Step' makes the job name '$name' ($($name.Length) characters), which doesn't fit the Container " +
            'Apps job grammar (2-32 characters, starting with a letter and ending alphanumeric); a name is never truncated or hashed')
    }
    return $name
}

function Get-VLiteS8SeedId([string]$RunId) {
    # Decision 35(h) ruling 3: the seed's ID is derived, so a retried run names the same seed: the first
    # 32 hex characters of SHA-256("vlite.dd009-s8-seed-id/1|<runId>"), as seed-publish's --seed-id needs.
    if ($RunId -cnotmatch '\A[0-9a-f]{12}\z') { throw 'the seed ID derives from a run ID of 12 lowercase hex characters' }
    return (Get-VLiteS8Sha256 ([Text.UTF8Encoding]::new($false).GetBytes("vlite.dd009-s8-seed-id/1|$RunId"))).Substring(0, 32)
}

function Get-VLiteS8DriverSteps([string]$RunId) {
    # The catalog, admitted for this run: each step's job name, its verb and printable arguments,
    # and the named grammar of each run-time value. Any fault refuses the plan.
    $admitted = [Collections.Generic.List[object]]::new()
    $seen = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    foreach ($entry in @($script:VLiteS8DriverSteps)) {
        if ($entry -isnot [Collections.IDictionary] -or (Get-VLiteS8SortedKeys $entry) -cne 'args,step,values' -or $entry.step -isnot [string]) {
            throw 'a driver step is exactly its step name, args and values'
        }
        $step = $entry.step
        $job = Get-VLiteS8StepJobName $RunId $step
        if (-not $seen.Add($step)) { throw "driver step '$step' is listed twice" }
        $arguments = $entry.args
        if ($arguments -isnot [array] -or $arguments.Count -eq 0 -or
            @($arguments | Where-Object { $_ -isnot [string] -or $_ -cnotmatch '\A[\x21-\x7e]{1,256}\z' }).Count -or
            $arguments[0] -cnotin $script:VLiteS8DriverVerbs) {
            throw "driver step '$step' must run one of the server's offline verbs ($($script:VLiteS8DriverVerbs -join ', ')) with printable arguments"
        }
        $used = [Collections.Generic.SortedSet[string]]::new([StringComparer]::Ordinal)
        foreach ($argument in $arguments) {
            if ($argument -cmatch '\A<([a-z][a-z0-9]*)>\z') { $null = $used.Add($Matches[1]) }
            elseif ($argument -match '[<>]') { throw "driver step '$step' puts a run-time value inside an argument; a value is a whole argument" }
        }
        # Decision 35(h) ruling 3: only the seed pins its dimensions. It publishes the empty manifest, so it
        # writes no vectors; a vector-writing row takes its dimension from an input.
        $dimensions = @(for ($index = 0; $index -lt $arguments.Count; $index++) { if ($arguments[$index] -ceq '--dimensions') { $index } })
        if ($dimensions.Count -and ($dimensions.Count -ne 1 -or $arguments.Count -lt 2 -or $arguments[0] -cne 'authority' -or
            $arguments[1] -cne 'seed-publish' -or $dimensions[0] + 1 -ge $arguments.Count -or
            $arguments[$dimensions[0] + 1] -cne $script:VLiteS8SeedDimensions)) {
            throw ("driver step '$step' passes --dimensions other than the seed's: only authority seed-publish pins " +
                "$script:VLiteS8SeedDimensions, because it publishes the empty manifest and writes no vectors, and a vector-writing " +
                'row takes its dimension from an input (decision 35(h) ruling 3)')
        }
        # A step reads only drv's own projected files under /run/vlite, and writes only its directories.
        $files = @(foreach ($name in $script:VLiteS8SecretNames.drv) { "$script:VLiteS8SecretMount/$($script:VLiteS8SecretFiles[$name])" })
        foreach ($argument in $arguments) {
            if ($argument.Contains('/') -and $argument -cnotin $files -and $argument -cnotin $script:VLiteS8DriverDirectories) {
                throw ("driver step '$step' names ${argument}: a step reads only drv's projected files ($($files -join ', ')) and writes " +
                    "only $($script:VLiteS8DriverDirectories -join ' and ')")
            }
        }
        $values = $entry.values
        if ($values -isnot [Collections.IDictionary] -or (Get-VLiteS8SortedKeys $values) -cne (@($used) -join ',')) {
            throw "driver step '$step' must declare exactly the run-time values its arguments use"
        }
        $grammars = [ordered]@{}
        foreach ($name in $used) {
            if ($values[$name] -isnot [string] -or $values[$name] -cnotin @($script:VLiteS8StepValueGrammars.Keys)) {
                throw "driver step '$step' value $name names no known grammar"
            }
            $grammars[$name] = $values[$name]
        }
        $admitted.Add([ordered]@{ step = $step; job = $job; args = @($arguments); values = $grammars })
    }
    return ,$admitted.ToArray()
}

function Get-VLiteS8RequestSteps([string]$RunId) {
    # Decision 41: the request-step table, admitted for this run, with each step's pre-created job names, one per n
    # below its pool. Any fault refuses the plan, so every mode refuses it, and a name is never truncated or hashed.
    $admitted = [Collections.Generic.List[object]]::new()
    $seen = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    foreach ($entry in @($script:VLiteS8DriverSteps)) { if ($entry -is [Collections.IDictionary]) { $null = $seen.Add([string]$entry.step) } }
    $files = @(foreach ($name in $script:VLiteS8SecretNames.drv) { "$script:VLiteS8SecretMount/$($script:VLiteS8SecretFiles[$name])" })
    foreach ($argument in $script:VLiteS8RequestStepArgs) {
        if ($argument -isnot [string] -or $argument -cnotmatch '\A[\x21-\x7e]{1,256}\z') { throw 'a request step''s fixed args must be printable' }
        # Decision 41: a pre-created job's body takes no run-time value; only the run's own, fixed before phase 2 starts.
        if ($argument -cmatch '[<>]' -and ($argument -cnotmatch '\A<([a-z]+)>\z' -or $Matches[1] -cnotin $script:VLiteS8RequestPlanValues)) {
            throw ("a request step's fixed args name $argument, but a pre-created job's body takes no run-time value: its " +
                "per-invocation values arrive only in its request (decision 41)")
        }
        if ($argument.Contains('/') -and $argument -cnotin $files -and $argument -cnotin $script:VLiteS8DriverDirectories) {
            throw "a request step's fixed args name ${argument}: a step reads only drv's projected files ($($files -join ', '))"
        }
    }
    foreach ($entry in @($script:VLiteS8RequestSteps)) {
        if ($entry -isnot [Collections.IDictionary] -or (Get-VLiteS8SortedKeys $entry) -cne 'flag,pool,step,values,verb' -or $entry.step -isnot [string]) {
            throw 'a request step is exactly its step name, verb, request flag, pool and values'
        }
        $step = $entry.step
        if (-not $seen.Add($step)) { throw "request step '$step' is listed twice" }
        $verb = $entry.verb
        if ($verb -isnot [array] -or $verb.Count -lt 2 -or @($verb | Where-Object { $_ -isnot [string] -or $_ -cnotmatch '\A[a-z0-9]+(?:-[a-z0-9]+)*\z' }).Count -or
            $verb[0] -cnotin $script:VLiteS8DriverVerbs) {
            throw "request step '$step' must run one of the server's offline verbs ($($script:VLiteS8DriverVerbs -join ', '))"
        }
        if ($entry.flag -isnot [string] -or $entry.flag -cnotmatch '\A--[a-z]+(?:-[a-z]+)*\z' -or $entry.flag -cin $script:VLiteS8RequestStepArgs) {
            throw "request step '$step' needs its own request flag"
        }
        if (-not (Test-VLiteS8Int $entry.pool 1 10)) { throw "request step '$step' needs a pool of 1 to 10 jobs: n is one ASCII digit" }
        $values = $entry.values
        if ($values -isnot [Collections.IDictionary] -or $values.Count -lt 1) { throw "request step '$step' must declare its values" }
        foreach ($name in @($values.Keys)) {
            if ($name -isnot [string] -or $name -cnotmatch '\A[a-z][a-z0-9_]{0,63}\z' -or $values[$name] -cnotin $script:VLiteS8RequestValueTypes) {
                throw "request step '$step' value $name names no known type"
            }
        }
        $jobs = @(for ($n = 0; $n -lt $entry.pool; $n++) { Get-VLiteS8StepJobName $RunId "$step-$n" })
        $admitted.Add([ordered]@{ step = $step; verb = @($verb); flag = $entry.flag; pool = [int]$entry.pool
            values = (ConvertFrom-VLiteS8Json (ConvertTo-VLiteS8Canonical $values)); jobs = $jobs })
    }
    return ,$admitted.ToArray()
}

function Get-VLiteS8PlanRequestStep($Plan, [string]$Step) {
    $definition = @(@($Plan.requestSteps) | Where-Object { $null -ne $_ -and $_.step -ceq $Step })
    if ($definition.Count -ne 1) { throw "request step '$Step' is not in the plan's catalog" }
    return $definition[0]
}

function Get-VLiteS8RequestStepArgs($Plan, $Entry) {
    # A pre-created job's whole command line: its verb, the fixed args with the run's tenant and control object, then
    # its request flag and n. Nothing here depends on the step's later values.
    $definition = Get-VLiteS8PlanRequestStep $Plan $Entry.requestStep
    if (-not (Test-VLiteS8Int $Entry.n 0 ($definition.pool - 1)) -or $definition.jobs[$Entry.n] -cne $Entry.name) {
        throw "request step '$($Entry.requestStep)' is not this job"
    }
    $values = @{ tenant = $Plan.tenantId; object = $Plan.documents['gateway-config'].json.control_state.object }
    if ($values.tenant -isnot [string] -or $values.tenant -cnotmatch $script:VLiteS8StepValueGrammars.tenant -or
        $values.object -isnot [string] -or $values.object -cnotmatch $script:VLiteS8StepValueGrammars.object) {
        throw 'a request step''s job takes the run''s tenant and control object'
    }
    $fixed = foreach ($argument in $script:VLiteS8RequestStepArgs) {
        if ($argument -cmatch '\A<([a-z]+)>\z') { $values[$Matches[1]] } else { $argument }
    }
    return ,(@($definition.verb) + @($fixed) + @($definition.flag, [string]$Entry.n))
}

function Set-VLiteS8RequestStepBody($Plan, $Entry, $Hashed) {
    # Decision 41: a pre-created job's body is drv's admitted body with its own name and its step's fixed args. It takes
    # no run-time value.
    if ($Hashed.Contains('name')) { $Hashed.name = $Entry.name }
    $arguments = Get-VLiteS8RequestStepArgs $Plan $Entry
    $Hashed.properties.template.containers[0].args = $arguments
}

function Test-VLiteS8RequestValue([string]$Type, $Value) {
    # The addendum's sections B and C, as G checks them: closed objects, no boolean, null, float or negative number.
    $integer = { param($Number, [long]$Minimum, [long]$Maximum) ($Number -is [int] -or $Number -is [long]) -and $Number -ge $Minimum -and $Number -le $Maximum }
    $artifact = { param($Ref, [long]$Maximum)
        if ($Ref -isnot [Collections.IDictionary] -or (Get-VLiteS8SortedKeys $Ref) -cne 'byte_length,media_type,name,raw_sha256,retention_revision') { return $false }
        return ($Ref.raw_sha256 -is [string] -and $Ref.raw_sha256 -cmatch '\A[0-9a-f]{64}\z' -and $Ref.name -is [string] -and
            $Ref.name -ceq "objects/$($Ref.raw_sha256)" -and (& $integer $Ref.byte_length 1 $Maximum) -and
            $Ref.media_type -is [string] -and $Ref.media_type -ceq 'application/json' -and $Ref.retention_revision -is [string] -and
            $Ref.retention_revision -cmatch '\A[\x21-\x7e]{1,128}\z')
    }
    switch -CaseSensitive ($Type) {
        'artifact' { return (& $artifact $Value $script:VLiteS8RequestArtifactMaxBytes) }
        'route-artifact' { return (& $artifact $Value $script:VLiteS8RequestRouteMaxBytes) }
        'candidate-digest' {
            return ($Value -is [Collections.IDictionary] -and (Get-VLiteS8SortedKeys $Value) -ceq 'algorithm,domain,value' -and
                $Value.algorithm -is [string] -and $Value.algorithm -ceq 'sha256' -and $Value.domain -is [string] -and
                $Value.domain -ceq 'vlite.dd009-d9-candidate/1' -and $Value.value -is [string] -and $Value.value -cmatch '\A[0-9a-f]{64}\z')
        }
        'hex64' { return ($Value -is [string] -and $Value -cmatch '\A[0-9a-f]{64}\z') }
        'operation' { return ($Value -is [string] -and $Value -cmatch '\A[0-9a-f]{32}\z') }
        'attempt' { return ($Value -is [string] -and $Value -cmatch '\A[A-Za-z0-9._-]{1,128}\z') }
        'fence' { return (& $integer $Value 1 9007199254740991) }
    }
    return $false
}

function ConvertTo-VLiteS8DrvRequest($Definition, [string]$RunId, [string]$TenantId, $BindingDigest, $N, $Values) {
    # W6's envelope for one (step, n), {schema, run_id, tenant_id, binding_digest, step, n, values}: every field in its
    # v1 form and the step's values exactly, or it refuses before any write. Its bytes are the C4 restricted canonical
    # profile's (no BOM, no line ending), at most P6's 16 KiB.
    $step = $Definition.step
    if ($RunId -cnotmatch '\A[0-9a-f]{12}\z' -or $TenantId -cnotmatch '\A[0-9a-f]{32}\z') { throw "the $step request needs the run's ID and tenant" }
    if ($BindingDigest -isnot [Collections.IDictionary] -or (Get-VLiteS8SortedKeys $BindingDigest) -cne 'algorithm,domain,value' -or
        $BindingDigest.algorithm -cne 'sha256' -or $BindingDigest.domain -cne $script:VLiteS8RequestBindingDomain -or
        $BindingDigest.value -isnot [string] -or $BindingDigest.value -cnotmatch '\A[0-9a-f]{64}\z') {
        throw "the $step request needs the campaign binding's tagged digest ($script:VLiteS8RequestBindingDomain)"
    }
    if (($N -isnot [int] -and $N -isnot [long]) -or $N -lt 0 -or $N -ge $Definition.pool) { throw "the $step request's n is not below its pool of $($Definition.pool)" }
    $names = [string[]]@($Definition.values.Keys)
    [Array]::Sort($names, [StringComparer]::Ordinal)
    if ($Values -isnot [Collections.IDictionary] -or (Get-VLiteS8SortedKeys $Values) -cne ($names -join ',')) {
        throw "the $step request takes exactly the values [$($names -join ', ')]"
    }
    $copy = [ordered]@{}
    foreach ($name in $names) {
        # A refusal names the value, never repeats it.
        if (-not (Test-VLiteS8RequestValue $Definition.values[$name] $Values[$name])) { throw "the $step request's value $name is not a valid $($Definition.values[$name])" }
        $copy[$name] = $Values[$name]
    }
    $envelope = [ordered]@{ schema = $script:VLiteS8RequestSchema; run_id = $RunId; tenant_id = $TenantId
        binding_digest = [ordered]@{ algorithm = 'sha256'; domain = $script:VLiteS8RequestBindingDomain; value = $BindingDigest.value }
        step = $step; n = [long]$N; values = $copy }
    $bytes = [Text.UTF8Encoding]::new($false).GetBytes((ConvertTo-VLiteS8C4Canonical $envelope))
    if ($bytes.Length -gt $script:VLiteS8RequestMaxBytes) { throw "the $step request is over $script:VLiteS8RequestMaxBytes bytes" }
    return ,$bytes
}

function Get-VLiteS8PlanStep($Plan, [string]$Step) {
    $definition = @(@($Plan.driverSteps) | Where-Object { $null -ne $_ -and $_.step -ceq $Step })
    if ($definition.Count -ne 1) { throw "driver step '$Step' is not in the plan's catalog" }
    return $definition[0]
}

function Assert-VLiteS8StepValues($Definition, $Values) {
    # Condition 5: each run-time value is admitted against its grammar at its step. A refusal
    # never repeats the value.
    $step = $Definition.step
    if ($Values -isnot [Collections.IDictionary]) { throw "driver step '$step' takes its run-time values as a map" }
    $names = [string[]]@($Definition.values.Keys)
    [Array]::Sort($names, [StringComparer]::Ordinal)
    if ((Get-VLiteS8SortedKeys $Values) -cne ($names -join ',')) {
        throw "driver step '$step' takes exactly the run-time values [$($names -join ', ')]"
    }
    $admitted = [ordered]@{}
    foreach ($name in $names) {
        $grammar = $Definition.values[$name]
        if ($Values[$name] -isnot [string] -or $Values[$name] -cnotmatch $script:VLiteS8StepValueGrammars[$grammar]) {
            throw "driver step '$step' value $name does not match its grammar ($grammar)"
        }
        $admitted[$name] = $Values[$name]
    }
    return $admitted
}

function Set-VLiteS8StepBody($Plan, $Entry, $Hashed, $Values) {
    # A step job's body is drv's admitted body with the step's job name and command line.
    $definition = Get-VLiteS8PlanStep $Plan $Entry.step
    if ($definition.job -cne $Entry.name) { throw "driver step '$($Entry.step)' is not this job" }
    $admitted = Assert-VLiteS8StepValues $definition $Values
    if ($Hashed.Contains('name')) { $Hashed.name = $Entry.name }
    $arguments = foreach ($argument in $definition.args) {
        if ($argument -cmatch '\A<([a-z][a-z0-9]*)>\z') { $admitted[$Matches[1]] } else { $argument }
    }
    $Hashed.properties.template.containers[0].args = @($arguments)
}

function ConvertTo-VLiteS8ProjectionScalar($Value) {
    # One spelling on both editions: an empty string is absent, and every number is a double.
    if ($null -eq $Value -or ($Value -is [string] -and $Value.Length -eq 0)) { return $null }
    if ($Value -is [string] -or $Value -is [bool]) { return $Value }
    if ($Value -is [int] -or $Value -is [long] -or $Value -is [double] -or $Value -is [decimal]) { return [double]$Value }
    throw 'a job projection holds a value of an unexpected type'
}

function ConvertTo-VLiteS8ProjectionId($Value) {
    # ARM IDs compare case-insensitively.
    $scalar = ConvertTo-VLiteS8ProjectionScalar $Value
    if ($scalar -is [string]) { return $scalar.ToLowerInvariant() }
    return $scalar
}

function Get-VLiteS8ProjectionList($Value, [scriptblock]$Each) {
    $list = [Collections.Generic.List[object]]::new()
    if ($null -ne $Value) {
        if ($Value -isnot [array]) { throw 'a job projection list is not an array' }
        foreach ($item in $Value) { $list.Add((& $Each $item)) }
    }
    return ,$list.ToArray()
}

function Get-VLiteS8ContainerProjection($Container, [switch]$Execution) {
    # An execution's container shows no volume mounts (the Jobs API's JobExecutionContainer).
    if ($Container -isnot [Collections.IDictionary]) { throw 'a container is not an object' }
    $resources = $Container.resources
    if ($null -ne $resources -and $resources -isnot [Collections.IDictionary]) { throw "a container's resources are not an object" }
    $scalar = { param($Item) ConvertTo-VLiteS8ProjectionScalar $Item }
    $projection = [ordered]@{
        name = (ConvertTo-VLiteS8ProjectionScalar $Container.name)
        image = (ConvertTo-VLiteS8ProjectionScalar $Container.image)
        command = (Get-VLiteS8ProjectionList $Container.command $scalar)
        args = (Get-VLiteS8ProjectionList $Container.args $scalar)
        env = (Get-VLiteS8ProjectionList $Container.env {
            param($Item)
            if ($Item -isnot [Collections.IDictionary]) { throw 'an environment variable is not an object' }
            [ordered]@{ name = (ConvertTo-VLiteS8ProjectionScalar $Item.name); value = (ConvertTo-VLiteS8ProjectionScalar $Item.value)
                secretRef = (ConvertTo-VLiteS8ProjectionScalar $Item.secretRef) }
        })
        cpu = (ConvertTo-VLiteS8ProjectionScalar $resources.cpu)
        memory = (ConvertTo-VLiteS8ProjectionScalar $resources.memory)
    }
    if (-not $Execution) {
        $projection.volumeMounts = Get-VLiteS8ProjectionList $Container.volumeMounts {
            param($Item)
            if ($Item -isnot [Collections.IDictionary]) { throw 'a volume mount is not an object' }
            [ordered]@{ volumeName = (ConvertTo-VLiteS8ProjectionScalar $Item.volumeName)
                mountPath = (ConvertTo-VLiteS8ProjectionScalar $Item.mountPath); subPath = (ConvertTo-VLiteS8ProjectionScalar $Item.subPath) }
        }
    }
    return $projection
}

function Get-VLiteS8JobProjection($Body) {
    # What a step job runs and reaches, spelled one way for its admitted body and for an ARM
    # readback: its identity, environment and profile; its manual execution, retries, secret names
    # and registry; and its template: the containers with their mounts, init containers and the
    # volumes. Fields ARM derives (provisioning state, ephemeral storage, endpoints) are not in it.
    if ($Body -isnot [Collections.IDictionary] -or $Body.properties -isnot [Collections.IDictionary]) { throw 'a job has no properties' }
    $properties = $Body.properties
    $configuration = $properties.configuration
    $template = $properties.template
    if ($configuration -isnot [Collections.IDictionary] -or $template -isnot [Collections.IDictionary]) {
        throw 'a job has no configuration or template'
    }
    $manual = $configuration.manualTriggerConfig
    $identity = $Body.identity
    if (($null -ne $manual -and $manual -isnot [Collections.IDictionary]) -or ($null -ne $identity -and $identity -isnot [Collections.IDictionary])) {
        throw "a job's trigger or identity is not an object"
    }
    $assigned = [string[]]@()
    if ($null -ne $identity -and $identity.userAssignedIdentities -is [Collections.IDictionary]) {
        $assigned = [string[]]@(@($identity.userAssignedIdentities.PSBase.Keys) | ForEach-Object { ([string]$_).ToLowerInvariant() })
        [Array]::Sort($assigned, [StringComparer]::Ordinal)
    }
    $container = { param($Item) Get-VLiteS8ContainerProjection $Item }
    return [ordered]@{
        identity = [ordered]@{ type = (ConvertTo-VLiteS8ProjectionScalar $identity.type); userAssigned = $assigned }
        environmentId = (ConvertTo-VLiteS8ProjectionId $properties.environmentId)
        workloadProfileName = (ConvertTo-VLiteS8ProjectionScalar $properties.workloadProfileName)
        configuration = [ordered]@{
            triggerType = (ConvertTo-VLiteS8ProjectionScalar $configuration.triggerType)
            replicaTimeout = (ConvertTo-VLiteS8ProjectionScalar $configuration.replicaTimeout)
            replicaRetryLimit = (ConvertTo-VLiteS8ProjectionScalar $configuration.replicaRetryLimit)
            parallelism = (ConvertTo-VLiteS8ProjectionScalar $manual.parallelism)
            replicaCompletionCount = (ConvertTo-VLiteS8ProjectionScalar $manual.replicaCompletionCount)
            scheduleTrigger = ($null -ne $configuration.scheduleTriggerConfig)
            eventTrigger = ($null -ne $configuration.eventTriggerConfig)
            secrets = (Get-VLiteS8ProjectionList $configuration.secrets {
                param($Item)
                if ($Item -isnot [Collections.IDictionary]) { throw 'a secret is not an object' }
                [ordered]@{ name = (ConvertTo-VLiteS8ProjectionScalar $Item.name); keyVaultUrl = (ConvertTo-VLiteS8ProjectionScalar $Item.keyVaultUrl)
                    identity = (ConvertTo-VLiteS8ProjectionId $Item.identity) }
            })
            registries = (Get-VLiteS8ProjectionList $configuration.registries {
                param($Item)
                if ($Item -isnot [Collections.IDictionary]) { throw 'a registry is not an object' }
                [ordered]@{ server = (ConvertTo-VLiteS8ProjectionId $Item.server); identity = (ConvertTo-VLiteS8ProjectionId $Item.identity)
                    username = (ConvertTo-VLiteS8ProjectionScalar $Item.username)
                    passwordSecretRef = (ConvertTo-VLiteS8ProjectionScalar $Item.passwordSecretRef) }
            })
        }
        template = [ordered]@{
            containers = (Get-VLiteS8ProjectionList $template.containers $container)
            initContainers = (Get-VLiteS8ProjectionList $template.initContainers $container)
            volumes = (Get-VLiteS8ProjectionList $template.volumes {
                param($Item)
                if ($Item -isnot [Collections.IDictionary]) { throw 'a volume is not an object' }
                [ordered]@{ name = (ConvertTo-VLiteS8ProjectionScalar $Item.name); storageType = (ConvertTo-VLiteS8ProjectionScalar $Item.storageType)
                    storageName = (ConvertTo-VLiteS8ProjectionScalar $Item.storageName)
                    mountOptions = (ConvertTo-VLiteS8ProjectionScalar $Item.mountOptions)
                    secrets = (Get-VLiteS8ProjectionList $Item.secrets {
                        param($Secret)
                        if ($Secret -isnot [Collections.IDictionary]) { throw 'a volume secret is not an object' }
                        [ordered]@{ secretRef = (ConvertTo-VLiteS8ProjectionScalar $Secret.secretRef); path = (ConvertTo-VLiteS8ProjectionScalar $Secret.path) }
                    }) }
            })
        }
    }
}

function Get-VLiteS8ExecutionProjection($Template) {
    # properties.template of a job execution: its containers and init containers, without mounts.
    if ($Template -isnot [Collections.IDictionary]) { throw 'an execution has no template' }
    $container = { param($Item) Get-VLiteS8ContainerProjection $Item -Execution }
    return [ordered]@{ containers = (Get-VLiteS8ProjectionList $Template.containers $container)
        initContainers = (Get-VLiteS8ProjectionList $Template.initContainers $container) }
}

function Get-VLiteS8ProjectionDifferences($Expected, $Actual, [string]$Path = '') {
    # Where two projections differ, down to the innermost object or list element; never the values.
    $differences = [Collections.Generic.List[string]]::new()
    foreach ($key in @($Expected.Keys)) {
        $at = [string]$key
        if ($Path) { $at = "$Path.$key" }
        $left = $Expected[$key]
        $right = $Actual[$key]
        if ($left -is [Collections.IDictionary] -and $right -is [Collections.IDictionary]) {
            foreach ($difference in (Get-VLiteS8ProjectionDifferences $left $right $at)) { $differences.Add($difference) }
        } elseif ($left -is [array] -and $right -is [array] -and $left.Count -eq $right.Count -and $left.Count -gt 0 -and
            @(@($left) + @($right) | Where-Object { $_ -isnot [Collections.IDictionary] }).Count -eq 0) {
            for ($index = 0; $index -lt $left.Count; $index++) {
                foreach ($difference in (Get-VLiteS8ProjectionDifferences $left[$index] $right[$index] "$at[$index]")) { $differences.Add($difference) }
            }
        } elseif ((ConvertTo-VLiteS8Canonical $left) -cne (ConvertTo-VLiteS8Canonical $right)) {
            $differences.Add($at)
        }
    }
    return ,$differences.ToArray()
}

function Assert-VLiteS8JobProjection($Expected, $Document, [string]$When) {
    try { $actual = Get-VLiteS8JobProjection $Document } catch { throw "its readback $When is not a job ($($_.Exception.Message))" }
    $differences = Get-VLiteS8ProjectionDifferences $Expected $actual
    if ($differences.Count) { throw "its readback $When differs from the admitted body at $($differences -join ', ')" }
}

function Update-VLiteS8LedgerOperation($Intent, [hashtable]$Changes, [scriptblock]$Persist) {
    # An operation's next record: flushed first, then applied in memory.
    $next = ConvertFrom-VLiteS8Json ($Intent | ConvertTo-Json -Depth 50)
    foreach ($key in @($Changes.Keys)) { $next[$key] = $Changes[$key] }
    $null = & $Persist $next
    foreach ($key in @($next.Keys)) { $Intent[$key] = $next[$key] }
}

function Assert-VLiteS8StepExecution($Expected, $Execution, [string]$Label, [string]$When) {
    # Condition 4: the execution runs exactly the admitted container.
    $stop = 'the run stops before its output is read, and the job is left for cleanup'
    try { $actual = Get-VLiteS8ExecutionProjection $Execution.template }
    catch { throw "$Label's execution $When has no readable template ($($_.Exception.Message)); $stop" }
    $differences = Get-VLiteS8ProjectionDifferences $Expected $actual
    if ($differences.Count) { throw "$Label's execution $When differs from the admitted container at $($differences -join ', '); $stop" }
}

function Assert-VLiteS8StepJob($Plan, $Intent, $Expected, $Readback, [string]$When) {
    # Condition 4: the job is still this operation's, with its admitted body. Its readback carries
    # the volumes and mounts the execution doesn't show, /run/vlite's secret mount among them.
    $label = "driver step job $($Intent.exactName)"
    $stop = 'the run stops before its output is read, and the job is left for cleanup'
    if ($Readback.id -cne $Intent.resourceId -or $Readback.status -cne 'Present' -or $Readback.settled -ne $true -or
        $Readback.operationId -cne $Intent.operationId -or
        $Readback.planSha256 -cne $Plan.planSha256 -or $Readback.bodySha256 -cne $Intent.desiredBodySha256) {
        throw "$label is not this operation's $When; $stop"
    }
    if ($Readback.provisioningState -cne 'Succeeded') { throw "$label is $($Readback.provisioningState) $When; $stop" }
    foreach ($key in @($Intent.tagsExpected.Keys)) {
        if ($Readback.tags[$key] -cne $Intent.tagsExpected[$key]) { throw "$label lost its run tags $When; $stop" }
    }
    try { Assert-VLiteS8JobProjection $Expected $Readback.document $When } catch { throw "${label}: $($_.Exception.Message); $stop" }
}

function Invoke-VLiteS8DriverStep {
    # One driver step, end to end: admit its values, create its job just in time, start it once,
    # check the execution and the job, wait for the execution's end, delete the job by exact ID,
    # then read the output through ReadOutput. A Failed execution is a result, not a stop: refusal
    # rows expect one. Anything the conditions don't admit stops the run. The result keeps the
    # execution's startTime and endTime as its readback at its end shows them (the campaign's seed
    # window, S8-03).
    param($Plan, [Collections.Generic.List[object]]$Ledger, [string]$Step, $Values, $Material, [scriptblock]$Transport,
        [scriptblock]$Persist = { param($entry) throw 'durable ledger persist callback required' }, [scriptblock]$ReadOutput)
    $definition = Get-VLiteS8PlanStep $Plan $Step
    $admitted = Assert-VLiteS8StepValues $definition $Values
    if ($null -eq $Material -or $Material.runId -cne $Plan.runId -or $Material.used -isnot [Collections.Generic.List[string]]) {
        throw "a driver step needs this run's in-memory keygen material"
    }
    $entry = Get-VLiteS8OwnedEntry $Plan "$script:VLiteS8Root/providers/Microsoft.App/jobs/$($definition.job)"
    $label = "driver step job $($entry.name)"
    $stepJobs = @(@($Plan.resources) | Where-Object { $_.type -ceq 'Microsoft.App/jobs' -and $_.step } | ForEach-Object { $_.id })
    foreach ($intent in $Ledger) {
        if ($intent.resourceId -ceq $entry.id) { throw "driver step '$Step' already ran: its job runs exactly once" }
        if ($intent.resourceType -ceq 'Microsoft.App/jobs' -and $intent.result -ceq 'Absent' -and $intent.cleanupState -ceq 'Confirmed') { continue }
        if ($intent.resourceId -cin $stepJobs) {
            if ($intent.result -cne 'Absent' -or $intent.cleanupState -cne 'Confirmed') {
                throw "driver step job $($intent.exactName) is $($intent.result)/$($intent.cleanupState): the run stopped at that step"
            }
        } elseif ($intent.result -cne 'Confirmed' -or $intent.cleanupState -cne 'NotStarted') {
            throw "the driver never runs past an unresolved operation: $($intent.operationId) is $($intent.result)/$($intent.cleanupState)"
        }
        # As for the apps: the keygen material lives only in the process that created them.
        if ($intent.resourceType -cin @('Microsoft.App/containerApps', 'Microsoft.App/jobs') -and -not $Material.used.Contains($intent.resourceId)) {
            throw "$($intent.resourceId) was created with another process's keygen material; driver steps never resume in another process (clean up and rerun)"
        }
    }
    foreach ($other in @(@($Plan.resources | Where-Object { $_.type -cnotin @('Microsoft.App/containerApps', 'Microsoft.App/jobs') }) +
        @($Plan.grants))) {
        if (@($Ledger | Where-Object { $_.resourceId -ceq $other.id }).Count -ne 1) {
            throw 'driver steps wait for every slice-D2 resource and grant to be Confirmed'
        }
    }
    $hashed = Get-VLiteS8AppHashedBody $Plan $entry $admitted
    $timeout = $hashed.properties.configuration.replicaTimeout
    if (-not (Test-VLiteS8Int $timeout 1 6900)) { throw "$label needs drv's replicaTimeout within 1..6900 seconds, so its end is awaited" }
    $expected = Get-VLiteS8JobProjection $hashed
    $expectedExecution = Get-VLiteS8ExecutionProjection $hashed.properties.template
    # Condition 2: created just in time from its admitted, hashed body, and never updated.
    $Material.used.Add($entry.id)
    try {
        $intent = Invoke-VLiteS8Create $Plan $Ledger $entry $Transport $Persist -Injection @{ material = $Material; ledger = $Ledger } `
            -StepValues $admitted -ExpectedProjection $expected
    } catch {
        $unknown = @($Ledger | Where-Object { $_.resourceId -ceq $entry.id -and $_.result -ceq 'Unknown' })
        if ($unknown.Count -ne 1) { throw }
        $intent = $unknown[0]
        # Condition 3: an unknown outcome resolves only by an exact-name readback against the
        # admitted body. A mismatch is foreign: the run stops, and the job is not deleted.
        try { $null = Resolve-VLiteS8Operation $Plan $intent $Transport $Persist -ExpectedProjection $expected -Settle }
        catch { throw "$label is foreign: $($_.Exception.Message); the run stops, and the job is not deleted" }
        if ($intent.result -cne 'Confirmed') { throw "$label is $($intent.result) after its exact readback; no retry, and the run stops" }
        # Ours, but its create's own checks never ran: it must have provisioned before it starts.
        $readback = Invoke-VLiteS8Transport Transport $Transport @{ action = 'GetExact'; id = $entry.id; document = $true }
        Assert-VLiteS8StepJob $Plan $intent $expected $readback 'before its start'
        $evidence = ConvertFrom-VLiteS8Json (ConvertTo-VLiteS8Canonical $intent.jobCreate)
        $evidence.outcome = 'Succeeded'; $evidence.matched = $true; $evidence.provisioningState = 'Succeeded'
        if ($null -eq $evidence.readbackBody) {
            $evidence.readbackBody = $readback.rawBody
            $evidence.readbackSha256 = Get-VLiteS8Sha256 ([Text.Encoding]::UTF8.GetBytes($readback.rawBody))
        }
        Update-VLiteS8LedgerOperation $intent @{ jobCreate = $evidence } $Persist
    }
    # Condition 2: started once. The Dispatched start is flushed first, so no process starts it again.
    Update-VLiteS8LedgerOperation $intent @{ executionStatus = 'Dispatched' } $Persist
    $start = Invoke-VLiteS8Transport Transport $Transport @{ action = 'StartJob'; id = $entry.id; ledger = $Ledger } $Plan $intent
    $executions = @($start.executions)
    if ($executions.Count -ne 1 -or ($null -ne $start.name -and $start.name -cne $executions[0].name)) {
        throw "$label shows $($executions.Count) executions after its one start; the run stops"
    }
    $execution = $executions[0].name
    Update-VLiteS8LedgerOperation $intent @{ executionName = $execution; executionStatus = $executions[0].status } $Persist
    # Condition 4: the execution runs the admitted container, and the job still mounts what was admitted.
    $observed = Invoke-VLiteS8Transport Transport $Transport @{ action = 'GetExecution'; id = $entry.id; name = $execution } $Plan
    Assert-VLiteS8StepExecution $expectedExecution $observed $label 'after its start'
    Assert-VLiteS8StepJob $Plan $intent $expected (Invoke-VLiteS8Transport Transport $Transport @{ action = 'GetExact'; id = $entry.id; document = $true }) 'after its start'
    $final = Invoke-VLiteS8Transport Transport $Transport @{ action = 'WaitExecution'; id = $entry.id; name = $execution
        deadlineSeconds = ([int]$timeout + 300) } $Plan
    Assert-VLiteS8StepExecution $expectedExecution $final $label 'at its end'
    Assert-VLiteS8StepJob $Plan $intent $expected (Invoke-VLiteS8Transport Transport $Transport @{ action = 'GetExact'; id = $entry.id; document = $true }) 'after its execution'
    $listed = @(Invoke-VLiteS8Transport Transport $Transport @{ action = 'ListExecutions'; id = $entry.id } $Plan)
    if ($listed.Count -ne 1 -or $listed[0].name -cne $execution) { throw "$label shows another execution beside $execution; the run stops" }
    Update-VLiteS8LedgerOperation $intent @{ executionStatus = $final.status } $Persist
    # Condition 2: deleted by exact ID at once; cleanup and postflight are only backstops.
    Remove-VLiteS8LedgeredResource $Plan $intent $Transport $Persist
    $result = [ordered]@{ step = $Step; job = $entry.id; operationId = $intent.operationId; values = $admitted
        execution = $execution; status = $final.status; startTime = $final.startTime; endTime = $final.endTime }
    if ($null -ne $ReadOutput) { $result.output = & $ReadOutput $result }
    return $result
}

$script:VLiteS8RequestJobsLate = 'a request step''s job is created only before the checkpoint, where the foundation fixes the admitted job set (decision 41); the run stops'

function Invoke-VLiteS8RequestJobs($Plan, [Collections.Generic.List[object]]$Ledger, $Material, [scriptblock]$Transport,
    [scriptblock]$Persist = { param($entry) throw 'durable ledger persist callback required' }) {
    # Decision 41: before the checkpoint, every request step's job, one per planned (step, n) in plan order, each through
    # the ledgered create path from its admitted body with its readback compared with it (Invoke-VLiteS8Create). An
    # unknown or failed create stops the run unreplayed, and cleanup deletes what was created. Returns the jobs.
    if ($null -eq $Material -or $Material.runId -cne $Plan.runId -or $Material.used -isnot [Collections.Generic.List[string]]) {
        throw "the request steps' jobs need this run's in-memory keygen material"
    }
    $entries = @(@($Plan.resources) | Where-Object { $_.type -ceq 'Microsoft.App/jobs' -and $null -ne $_.requestStep })
    foreach ($intent in $Ledger) {
        if ($intent.resourceId -cin @($entries | ForEach-Object { $_.id })) { throw 'a request step''s job is created once, never resumed or replayed' }
        # The step jobs deleted by their steps, and a failed job create deleted before its retry (ruling 2).
        if ($intent.resourceType -ceq 'Microsoft.App/jobs' -and $intent.result -ceq 'Absent' -and $intent.cleanupState -ceq 'Confirmed') { continue }
        if ($intent.result -cne 'Confirmed' -or $intent.cleanupState -cne 'NotStarted') {
            throw "the request steps' jobs wait for every earlier operation: $($intent.operationId) is $($intent.result)/$($intent.cleanupState)"
        }
    }
    $created = [Collections.Generic.List[object]]::new()
    foreach ($entry in $entries) {
        $Material.used.Add($entry.id)
        $intent = Invoke-VLiteS8Create $Plan $Ledger $entry $Transport $Persist -Injection @{ material = $Material; ledger = $Ledger }
        $created.Add([ordered]@{ step = $entry.requestStep; n = $entry.n; job = $entry.id; operationId = $intent.operationId })
    }
    return ,$created.ToArray()
}

function Get-VLiteS8RequestSlot($Plan, [Collections.Generic.List[object]]$Ledger, [string]$Step) {
    # The step's next n: the lowest whose pre-created job was never started. A start, once flushed, is never replayed,
    # so a retry takes the next n, and a step with none left stops the run.
    $definition = Get-VLiteS8PlanRequestStep $Plan $Step
    for ($n = 0; $n -lt $definition.pool; $n++) {
        $entry = Get-VLiteS8OwnedEntry $Plan "$script:VLiteS8Root/providers/Microsoft.App/jobs/$($definition.jobs[$n])"
        $records = @($Ledger | Where-Object { $_.resourceId -ceq $entry.id })
        if ($records.Count -eq 0) { throw "$($entry.name) was never created: $script:VLiteS8RequestJobsLate" }
        $intent = $records[-1]
        if ($null -ne $intent.executionStatus -or $intent.Contains('request')) { continue }
        return @{ definition = $definition; entry = $entry; intent = $intent; n = $n }
    }
    throw "request step '$Step' has no unstarted job left in its pool of $($definition.pool); the run stops"
}

function Invoke-VLiteS8RequestStep {
    # Decision 41 (W6): one drv step after the checkpoint, end to end, in its next pre-created job. Its request is
    # published create-only at the fixed locator through Publish (New-VLiteS8EvidenceFixedPublisher), and its name, raw
    # SHA-256 and ETag are ledgered, then its Dispatched start, each flushed before the one POST, which has no body. The
    # execution and the job are checked as a step job's (condition 4), its end awaited, then the output read through
    # ReadOutput. The job is never updated or deleted here: cleanup removes it. An Unknown start is never replayed. A
    # Failed execution is a result, not a stop.
    param($Plan, [Collections.Generic.List[object]]$Ledger, [string]$Step, $Values, $Binding, [scriptblock]$Publish,
        [scriptblock]$Transport, [scriptblock]$Persist = { param($entry) throw 'durable ledger persist callback required' }, [scriptblock]$ReadOutput)
    if ($null -eq $Publish) { throw 'a request step publishes its request through the fixed-name publisher' }
    if ($Binding -isnot [Collections.IDictionary]) { throw 'a request step''s envelope needs the campaign binding' }
    $slot = Get-VLiteS8RequestSlot $Plan $Ledger $Step
    $entry = $slot.entry
    $intent = $slot.intent
    $label = "request step job $($entry.name)"
    $hashed = Get-VLiteS8AppHashedBody $Plan $entry
    if ($intent.result -cne 'Confirmed' -or $intent.cleanupState -cne 'NotStarted' -or $intent.desiredBodySha256 -cne (Get-VLiteS8BodySha256 $hashed) -or
        $intent.jobCreate.outcome -cne 'Succeeded' -or $intent.jobCreate.matched -ne $true) {
        throw "$label is not its confirmed, matched create; $script:VLiteS8RequestJobsLate"
    }
    $timeout = $hashed.properties.configuration.replicaTimeout
    if (-not (Test-VLiteS8Int $timeout 1 6900)) { throw "$label needs drv's replicaTimeout within 1..6900 seconds, so its end is awaited" }
    $expected = Get-VLiteS8JobProjection $hashed
    $expectedExecution = Get-VLiteS8ExecutionProjection $hashed.properties.template
    # The envelope, refused before any write; its binding digest is the C4 module's over the campaign binding.
    $digest = Get-VLiteS8C4Tagged $script:VLiteS8RequestBindingDomain (Get-VLiteS8C4CanonicalBytes $Binding)
    $bytes = ConvertTo-VLiteS8DrvRequest $slot.definition $Plan.runId $Plan.tenantId $digest $slot.n $Values
    $name = Get-VLiteS8RequestName $Step $slot.n
    $etag = & $Publish $name $bytes 'application/json'
    if ($etag -isnot [string] -or $etag -cnotmatch '\A"[\x21-\x7e]{1,126}"\z') { throw "$label's request has no ETag; the run stops before its start" }
    # W6: the request is ledgered, then the start is flushed Dispatched, both before the POST.
    Update-VLiteS8LedgerOperation $intent @{ request = [ordered]@{ name = $name; rawSha256 = (Get-VLiteS8Sha256 $bytes); etag = $etag } } $Persist
    Update-VLiteS8LedgerOperation $intent @{ executionStatus = 'Dispatched' } $Persist
    try { $start = Invoke-VLiteS8Transport Transport $Transport @{ action = 'StartJob'; id = $entry.id; ledger = $Ledger } $Plan $intent }
    catch { throw "$label's start is Unknown ($($_.Exception.Message)); it is never replayed, and a retry takes the step's next n" }
    $executions = @($start.executions)
    if ($executions.Count -ne 1 -or ($null -ne $start.name -and $start.name -cne $executions[0].name)) {
        throw "$label shows $($executions.Count) executions after its one start; the run stops"
    }
    $execution = $executions[0].name
    Update-VLiteS8LedgerOperation $intent @{ executionName = $execution; executionStatus = $executions[0].status } $Persist
    # Condition 4: the execution runs the admitted container, and the job still mounts drv's four files at /run/vlite.
    $observed = Invoke-VLiteS8Transport Transport $Transport @{ action = 'GetExecution'; id = $entry.id; name = $execution } $Plan
    Assert-VLiteS8StepExecution $expectedExecution $observed $label 'after its start'
    Assert-VLiteS8StepJob $Plan $intent $expected (Invoke-VLiteS8Transport Transport $Transport @{ action = 'GetExact'; id = $entry.id; document = $true }) 'after its start'
    $final = Invoke-VLiteS8Transport Transport $Transport @{ action = 'WaitExecution'; id = $entry.id; name = $execution
        deadlineSeconds = ([int]$timeout + 300) } $Plan
    Assert-VLiteS8StepExecution $expectedExecution $final $label 'at its end'
    Assert-VLiteS8StepJob $Plan $intent $expected (Invoke-VLiteS8Transport Transport $Transport @{ action = 'GetExact'; id = $entry.id; document = $true }) 'after its execution'
    $listed = @(Invoke-VLiteS8Transport Transport $Transport @{ action = 'ListExecutions'; id = $entry.id } $Plan)
    if ($listed.Count -ne 1 -or $listed[0].name -cne $execution) { throw "$label shows another execution beside $execution; the run stops" }
    Update-VLiteS8LedgerOperation $intent @{ executionStatus = $final.status } $Persist
    $result = [ordered]@{ step = $Step; n = $slot.n; job = $entry.id; operationId = $intent.operationId
        request = [ordered]@{ name = $name; rawSha256 = $intent.request.rawSha256; etag = $etag }; execution = $execution; status = $final.status }
    if ($null -ne $ReadOutput) { $result.output = & $ReadOutput $result }
    return $result
}

function Get-VLiteS8CapacityDemand($Bodies, $Steps) {
    # Condition 6: the consumption cores the run can hold at once: every app at its maximum
    # replicas, the driver job's one replica, and the largest step concurrency of step jobs at
    # drv's cpu (a step job runs drv's body). A body without a positive cpu refuses the plan.
    $cores = [decimal]0
    foreach ($role in @($script:VLiteS8AppRoles) + @('drv')) {
        $cpu = @($Bodies[$role].properties.template.containers)[0].resources.cpu
        if (-not ($cpu -is [int] -or $cpu -is [long] -or $cpu -is [double] -or $cpu -is [decimal]) -or [decimal]$cpu -le 0) {
            throw "bodies.$role sets no positive resources.cpu, so the run's consumption cores are unknown"
        }
        $replicas = [decimal]1
        if ($role -cne 'drv') { $replicas = [decimal]$Bodies[$role].properties.template.scale.maxReplicas }
        $cores += $replicas * [decimal]$cpu
    }
    $stepJobs = 0
    if (@($Steps).Count) { $stepJobs = $script:VLiteS8MaxConcurrentSteps }
    $cores += $stepJobs * [decimal](@($Bodies.drv.properties.template.containers)[0].resources.cpu)
    return [ordered]@{ quota = $script:VLiteS8CoreQuota; cores = [double]$cores; stepJobs = $stepJobs }
}

function Test-VLiteS8EnvironmentCapacity($Plan, [scriptblock]$Transport) {
    # Condition 6, after the phase-2 start check and before the first write: the reused environment's
    # core quota has room for the run, equality admitted. Returns the evidence.
    $usages = @(Invoke-VLiteS8Transport Transport $Transport @{ action = 'EnvironmentUsages'; environmentId = $Plan.environmentId })
    $quota = @($usages | Where-Object { $_ -is [Collections.IDictionary] -and $_.name -ceq $script:VLiteS8CoreQuota })
    if ($quota.Count -ne 1) {
        throw "the environment reports $($quota.Count) $script:VLiteS8CoreQuota usages, so its capacity is unknown; phase 2 does not start"
    }
    $usage = $quota[0]
    foreach ($field in 'currentValue', 'limit') {
        $value = $usage[$field]
        if (-not ($value -is [int] -or $value -is [long] -or $value -is [double] -or $value -is [decimal]) -or [decimal]$value -lt 0) {
            throw "the environment's $script:VLiteS8CoreQuota $field is not a nonnegative number; phase 2 does not start"
        }
    }
    # The REST spec's Usage.unit is the constant "Count", and the live list omits it (go-1b, 2026-12-08). An absent unit is
    # that constant; a present one must be exactly the string 'Count', JSON null included.
    if ($usage.Contains('unit') -and ($usage['unit'] -isnot [string] -or -not [string]::Equals($usage['unit'], 'Count', [StringComparison]::Ordinal))) {
        throw "the environment's $script:VLiteS8CoreQuota is not counted in cores; phase 2 does not start"
    }
    $free = [decimal]$usage.limit - [decimal]$usage.currentValue
    $demand = [decimal]$Plan.capacity.cores
    if ($demand -gt $free) {
        throw ("the environment has $free of its $script:VLiteS8CoreQuota free, and the run needs $demand (its apps at their " +
            "maximum replicas, the driver job and $($Plan.capacity.stepJobs) step job); phase 2 does not start")
    }
    return [ordered]@{ quota = $script:VLiteS8CoreQuota; limit = [double]$usage.limit; currentValue = [double]$usage.currentValue
        demand = [double]$demand }
}
