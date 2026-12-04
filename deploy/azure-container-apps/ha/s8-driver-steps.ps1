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
Decision 35(h) ruling 3 (coordinator, 2026-12-04) binds the two drv steps the product has today:
seed (`authority seed-publish`) and binding (S5's `tenant-deployment campaign-binding`). Each
transfer's transfer-stage, live C4 and work steps wait for item 8.
#>

# One @{ step; args; values } per driver command line. args follow the server binary (drv's
# command); an argument "<name>" is a run-time value, which values declares with its grammar's
# name. Decision 35(h) ruling 3 binds:
# - seed: the ABSENT seed (WP-B1, decision 32(b)), approved for no readers. It reads drv's own
#   archive target and policy, stages in /data (drv's EmptyDir) and pins 8 dimensions, because it
#   publishes the empty manifest and so writes no vectors. The account allows no shared key, so it
#   passes none.
# - binding: S5's read-only, unaudited campaign-binding (2e6cbfee, HA batch 46) over the control
#   state the driver publishes; /admin is the image's own admin directory (Dockerfile runtime stage).
# The qualify suite drift-guards both against the product's flags, values, paths and dimensions.
$script:VLiteS8DriverSteps = @(
    @{ step = 'seed'
        args = @('authority', 'seed-publish', '--target-file', '/run/vlite/archive-target.json', '--installation-id', '<installation>',
            '--scope-id', '<scope>', '--archive-policy-file', '/run/vlite/archive-policy.json', '--staging-dir', '/data', '--seed-id', '<seed>',
            '--dimensions', '8', '--tenant-id', '<tenant>', '--approve-no-readers', 'absent-v1')
        values = @{ installation = 'installation'; scope = 'scope'; seed = 'seed'; tenant = 'tenant' } },
    @{ step = 'binding'
        args = @('tenant-deployment', 'campaign-binding', '--tenant', '<tenant>', '--authority-target-file', '/run/vlite/archive-target.json',
            '--target-file', '/run/vlite/control-target.json', '--object', '<object>', '--admin-dir', '/admin')
        values = @{ object = 'object'; tenant = 'tenant' } }
)
# The only --dimensions a step passes: the seed's (decision 35(h) ruling 3).
$script:VLiteS8SeedDimensions = '8'
# The only directories a step names: the seed's staging (drv's EmptyDir) and campaign-binding's admin
# directory (sorted ordinally).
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
# Invoke-VLiteS8DriverStep deletes its job before it returns, so at most one step job exists.
$script:VLiteS8MaxConcurrentSteps = 1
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
    # rows expect one. Anything the conditions don't admit stops the run.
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
        execution = $execution; status = $final.status }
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
    if ($usage.unit -cne 'Count') { throw "the environment's $script:VLiteS8CoreQuota is not counted in cores; phase 2 does not start" }
    $free = [decimal]$usage.limit - [decimal]$usage.currentValue
    $demand = [decimal]$Plan.capacity.cores
    if ($demand -gt $free) {
        throw ("the environment has $free of its $script:VLiteS8CoreQuota free, and the run needs $demand (its apps at their " +
            "maximum replicas, the driver job and $($Plan.capacity.stepJobs) step job); phase 2 does not start")
    }
    return [ordered]@{ quota = $script:VLiteS8CoreQuota; limit = [double]$usage.limit; currentValue = [double]$usage.currentValue
        demand = [double]$demand }
}
