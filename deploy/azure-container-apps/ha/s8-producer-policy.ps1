#Requires -Version 5.1
<#
DD-009 S8 producer policy, vlite.s8-producer-policy/1 (decision 35(g); decision 41's W1a, which adopted this
draft; the coordinator's D4 ruling, 2026-12-04).

Decision 35(g): the producer and its policy precede D9, as a canonical policy document committed at a landed
HA SHA, so D9 never approves its own producer. The coordinator approves the document on the user's behalf by
landing it on HA; S5 reviews its drv steps. dd009-s8-producer-policy.md describes it. Decision 41 puts the
document in the product's tree: vlite-server compiles the same bytes in and byte-compares the candidate's
retained copy with them (section 1.5); it never parses them.

The document is derived entirely from the checkout, so it can't drift from what it describes:
- producer: the harness entry and every script it loads, its literal dot-source closure, each by path and git
  blob ID. The closure refuses the other ways to load code it can see: another dot-source form, Import-Module,
  using module or assembly, and a script name run as a command or passed to one.
- drv: the admitted drv-step jobs (decision 35(f): a product admin verb runs only in one): the server command,
  the offline verbs, each step's command line and value grammars, drv's closed secret set (decision 25 ruling
  1's, plus archive-policy-g1 and decision 41's evidence-target-g1) and the directories a step may name. Its
  requests are decision 41's W6 steps after the checkpoint, from the request-step table: each step's command line
  as its pre-created jobs carry it, its pool and value types, the job and request names, the envelope and its
  bounds, each value type in words and how a job starts. Each is checked against the harness function that does it.
- trust_boundary: the protocol participants w0, gw, drv and the run actor (decision 35(b)), each with its grants
  from the plan's grant matrix, and the bypass and unledgered-assignment rules. A grant to anyone else refuses.
- evidence_store: the evidence container's create-only rule (decision 36 amendment 1(e), amendment 2). Only the
  run actor may write it, and others at most read it, or the policy refuses.
- residuals: the C4 wire contract's residual bullets, decision 36(g)'s among them.
Its bytes are C(policy) in the C4 packets' restricted profile: printable ASCII, no BOM and no line ending at all.

At run time, a run with a producerPolicyApproval regenerates the policy from its clean checkout and requires the
approved bytes exactly (Assert-VLiteS8ProducerPolicy), so it runs only the approved producer.
#>
# qualify-disposable-writer.ps1 loads this module, so it is imported only when this loads alone. C(policy) needs the
# C4 canonicalizer, which s8-c4-evidence.ps1 defines; it loads qualify-disposable-writer.ps1 itself.
if (-not (Test-Path Function:\Invoke-VLiteS8PhaseTwo)) { . (Join-Path $PSScriptRoot 'qualify-disposable-writer.ps1') }
if (-not (Test-Path Function:\ConvertTo-VLiteS8C4Canonical)) { . (Join-Path $PSScriptRoot 's8-c4-evidence.ps1') }

$script:VLiteS8ProducerPolicySchema = 'vlite.s8-producer-policy/1'
# Decision 41 W1a: the approved bytes live in the product's tree, which vlite-server compiles in (include_bytes!) and
# byte-compares; the harness regenerates and checks the same file.
$script:VLiteS8ProducerPolicyPath = 'src/server/tenant_provisioning/d9_readers/s8-producer-policy.json'
$script:VLiteS8ProducerPredicate = 'no-legitimate-unretained-reader/1'
$script:VLiteS8ProducerEntry = 'deploy/azure-container-apps/ha/qualify-disposable-writer.ps1'
$script:VLiteS8ProducerResidualSource = 'docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-s8-c4-evidence.md'
$script:VLiteS8ProducerPolicyFields = 'drv,evidence_store,predicate,producer,residuals,schema,trust_boundary'
$script:VLiteS8ProducerEvidence = 's8-evidence'
# The rules the policy states in words: decision 35(b) for the boundary, the C4 wire contract's retention and P4
# for the evidence store, the driver steps' condition 4 for executions, and decision 41's W6 for a request's n and
# how a request step's job starts.
$script:VLiteS8ProducerRules = @{
    bypass = ('Every principal whose archive read path is not issued by the run''s ledger, such as inherited subscription, ' +
        'management-group or root assignments and their group members, is a bypass principal outside the boundary. The ' +
        'evidence enumerates each one in the protected evidence store only (bypass.json); repository documents record only ' +
        'its digest and whether it is nonempty.')
    unledgered = 'Any archive-applicable assignment at resource-group scope or below that is not in the run''s ledger refuses.'
    name = 'objects/<raw_sha256>, relative to the evidence target''s prefix'
    placement = 'a container in the archive''s storage account, never the archive container'
    publish = 'Put Blob with If-None-Match: *, then an exact readback; retention_revision is the ETag the create-only PUT returns, exactly'
    republish = 'identical bytes under one name read the existing blob back, verify its exact bytes and reuse its ETag; different bytes refuse'
    read = ('a bounded GET whose returned ETag equals retention_revision exactly, with the name, raw SHA-256 and byte length ' +
        'checked (decision 36 amendment 2)')
    overrides = 'none: every execution runs its job''s admitted template, and the job''s readback must equal its admitted body'
    n = 'one ASCII digit, from 0 to the step''s pool less one'
    start = ('each planned (step, n) has its own job, created before the checkpoint with these args and no other value; it starts ' +
        'at most once, with no override and no body. Before that start POST, the run actor publishes the request create-only at ' +
        'its locator with an exact readback, then ledgers its name, raw SHA-256 and ETag, then the start as Dispatched. An Unknown ' +
        'start is never replayed: a retry takes the step''s next n, and a step with no n left stops the run')
}
# W6's request value types in words, one per type the request-step table names (s8-driver-steps.ps1's
# VLiteS8RequestValueTypes), as Test-VLiteS8RequestValue admits them (the section 1.8 addendum's sections B and C).
# A type without words, or words for a type the table doesn't name, refuses drv, so no type enters the policy
# undescribed. The byte bounds are drv.requests.bounds, from the table's own.
$script:VLiteS8ProducerRequestTypes = [ordered]@{
    artifact = ('an ArtifactRef: exactly {byte_length, media_type, name, raw_sha256, retention_revision}, where raw_sha256 is 64 lowercase ' +
        'hex, name is objects/<raw_sha256>, byte_length is an integer from 1 to bounds.artifact, media_type is application/json and ' +
        'retention_revision is 1 to 128 printable ASCII characters other than space; the object is read as evidence_store.read states')
    attempt = 'a string of 1 to 128 characters, each an ASCII letter or digit, ''.'', ''_'' or ''-'''
    'candidate-digest' = ('the D9 candidate''s TaggedDigest: exactly {algorithm, domain, value}, where algorithm is sha256, domain is ' +
        'vlite.dd009-d9-candidate/1 and value is 64 lowercase hex')
    fence = 'an integer from 1 to 9007199254740991'
    hex64 = 'a string of 64 lowercase hex characters'
    operation = 'a string of 32 lowercase hex characters'
    'route-artifact' = 'an artifact whose byte_length is at most bounds.route-artifact'
}

function Get-VLiteS8ProducerDotSource($Command, [string]$Refusal) {
    # The one admitted way to load code: . (Join-Path $PSScriptRoot '<script>.ps1'), naming a sibling literally.
    # A test or helper name doesn't fit the grammar, so a test file never joins the producer.
    $elements = @($Command.CommandElements)
    if ($elements.Count -ne 1 -or $elements[0] -isnot [Management.Automation.Language.ParenExpressionAst]) { throw $Refusal }
    $pipeline = $elements[0].Pipeline
    if ($pipeline -isnot [Management.Automation.Language.PipelineAst] -or @($pipeline.PipelineElements).Count -ne 1) { throw $Refusal }
    $join = $pipeline.PipelineElements[0]
    if ($join -isnot [Management.Automation.Language.CommandAst] -or
        $join.InvocationOperator -ne ([int][Management.Automation.Language.TokenKind]::Unknown) -or
        @($join.CommandElements).Count -ne 3 -or -not [string]::Equals($join.GetCommandName(), 'Join-Path', [StringComparison]::Ordinal)) { throw $Refusal }
    $base = $join.CommandElements[1]
    $leaf = $join.CommandElements[2]
    if ($base -isnot [Management.Automation.Language.VariableExpressionAst] -or -not [string]::Equals($base.VariablePath.UserPath, 'PSScriptRoot', [StringComparison]::Ordinal) -or
        $leaf -isnot [Management.Automation.Language.StringConstantExpressionAst] -or
        $leaf.Value -cnotmatch '\A[a-z0-9]+(?:-[a-z0-9]+)*\.ps1\z') { throw $Refusal }
    return $leaf
}

function Get-VLiteS8ProducerClosure([string]$Root) {
    # The entry and every script it loads, transitively, as sorted repository paths.
    $closure = [Collections.Generic.SortedSet[string]]::new([StringComparer]::Ordinal)
    $pending = [Collections.Generic.Queue[string]]::new()
    $pending.Enqueue($script:VLiteS8ProducerEntry)
    while ($pending.Count -gt 0) {
        $path = $pending.Dequeue()
        if (-not $closure.Add($path)) { continue }
        $full = Join-Path $Root $path.Replace('/', [IO.Path]::DirectorySeparatorChar)
        if (-not [IO.File]::Exists($full)) { throw "s8_producer_policy_refused: closure: $path is missing" }
        $refusal = "s8_producer_policy_refused: closure: $path loads code other than . (Join-Path `$PSScriptRoot '<script>.ps1')"
        $tokens = $null
        $errors = $null
        $ast = [Management.Automation.Language.Parser]::ParseFile($full, [ref]$tokens, [ref]$errors)
        # using module and using assembly load code at parse time, so they refuse before a parse error does.
        foreach ($using in @($ast.UsingStatements)) {
            if ($using.UsingStatementKind -ne ([int][Management.Automation.Language.UsingStatementKind]::Namespace)) { throw $refusal }
        }
        if (@($errors).Count -gt 0) { throw "s8_producer_policy_refused: closure: $path does not parse" }
        $directory = $path.Substring(0, $path.LastIndexOf('/', [StringComparison]::Ordinal))
        $admitted = [Collections.Generic.HashSet[object]]::new()
        foreach ($command in @($ast.FindAll({ param($node) $node -is [Management.Automation.Language.CommandAst] }, $true))) {
            if ($command.InvocationOperator -eq ([int][Management.Automation.Language.TokenKind]::Dot)) {
                $leaf = Get-VLiteS8ProducerDotSource $command $refusal
                $null = $admitted.Add($leaf)
                $pending.Enqueue("$directory/$($leaf.Value)")
                continue
            }
            $name = $command.GetCommandName()
            if ($null -ne $name -and ([Array]::IndexOf([string[]]@('import-module', 'ipmo'), [string]($name).ToLowerInvariant()) -ge 0)) { throw $refusal }
        }
        # Any other script name passed to a command runs it another way: & (Join-Path ...), -File, Start-Process.
        # A script name that is only assigned or compared is not a load, and is admitted.
        $strings = $ast.FindAll({ param($node) $node -is [Management.Automation.Language.StringConstantExpressionAst] -or
            $node -is [Management.Automation.Language.ExpandableStringExpressionAst] }, $true)
        foreach ($string in @($strings)) {
            if ($admitted.Contains($string) -or ($string.Value).ToLowerInvariant() -cnotmatch '\.ps[dm]?1\z') { continue }
            $parent = $string.Parent
            while ($parent -is [Management.Automation.Language.ArrayLiteralAst] -or $parent -is [Management.Automation.Language.ArrayExpressionAst] -or
                $parent -is [Management.Automation.Language.ParenExpressionAst] -or $parent -is [Management.Automation.Language.SubExpressionAst] -or
                $parent -is [Management.Automation.Language.PipelineAst] -or $parent -is [Management.Automation.Language.CommandExpressionAst] -or
                $parent -is [Management.Automation.Language.StatementBlockAst]) { $parent = $parent.Parent }
            if ($parent -is [Management.Automation.Language.CommandAst]) { throw $refusal }
        }
    }
    return ,([string[]]@($closure))
}

function Get-VLiteS8ProducerBlobIds([string]$Root, [string[]]$Paths) {
    # git hash-object applies each path's clean conversion (core.autocrlf and .gitattributes) in the checkout at
    # $Root, so a CRLF checkout of an LF blob gives the committed blob's ID. Without -w it writes nothing.
    foreach ($line in ((Invoke-VLiteS8Git (@('-C', $Root, 'hash-object', '--') + $Paths)) -csplit "`r?`n")) { $line }
}

function Get-VLiteS8ProducerResiduals([string]$Root) {
    # The C4 wire contract's residual bullets, in order, each one line of printable ASCII without its closing ; or .
    $refusal = 's8_producer_policy_refused: residuals'
    $full = Join-Path $Root $script:VLiteS8ProducerResidualSource.Replace('/', [IO.Path]::DirectorySeparatorChar)
    try { $text = [Text.UTF8Encoding]::new($false, $true).GetString([IO.File]::ReadAllBytes($full)) } catch { throw $refusal }
    if ($text.Length -gt 0 -and [string]::Equals($text[0], [char]0xfeff, [StringComparison]::Ordinal)) { $text = $text.Substring(1) }
    $lines = $text -csplit "`r?`n"
    # Ordinal: PowerShell's -ceq is culture-aware and ignores zero-width code points (U+FEFF on both shells, U+200B on pwsh).
    $starts = @(for ($index = 0; $index -lt $lines.Count; $index++) { if ([string]::Equals($lines[$index], '## Residuals', [StringComparison]::Ordinal)) { $index } })
    if ($starts.Count -ne 1) { throw $refusal }
    $items = [Collections.Generic.List[string]]::new()
    for ($index = $starts[0] + 1; $index -lt $lines.Count -and -not $lines[$index].StartsWith('## ', [StringComparison]::Ordinal); $index++) {
        $line = $lines[$index]
        # A wrapped bullet would be read short, so it refuses.
        if ($line.StartsWith(' ', [StringComparison]::Ordinal) -or $line.StartsWith("`t", [StringComparison]::Ordinal)) { throw $refusal }
        if (-not $line.StartsWith('- ', [StringComparison]::Ordinal)) { continue }
        $item = $line.Substring(2) -creplace '[;.]\z', ''
        if ($item.Length -eq 0 -or $item -cmatch '[^\x20-\x7e]' -or (-not [string]::Equals($item, $item.Trim(), [StringComparison]::Ordinal))) { throw $refusal }
        $items.Add($item)
    }
    if ($items.Count -eq 0) { throw $refusal }
    return ,$items.ToArray()
}

function Get-VLiteS8ProducerGrants([string]$Assignee) {
    # The assignee's grants from the plan's grant matrix, sorted by scope, then role. A keyed Array.Sort would bind
    # to a generic overload that sorts a converted copy of the items, so the keys alone are sorted and mapped back.
    $byKey = [Collections.Generic.Dictionary[string, object]]::new([StringComparer]::Ordinal)
    $index = 0
    foreach ($grant in @($script:VLiteS8GrantMatrix)) {
        if ([string]::Equals($grant[2], $Assignee, [StringComparison]::Ordinal)) {
            $byKey.Add(("{0}`n{1}`n{2:d6}" -f $grant[1], $grant[0], $index), [ordered]@{ role = [string]$grant[0]; scope = [string]$grant[1] })
        }
        $index++
    }
    $keys = [string[]]@($byKey.Keys)
    [Array]::Sort($keys, [StringComparer]::Ordinal)
    return ,([object[]]@(foreach ($key in $keys) { $byKey[$key] }))
}

function Get-VLiteS8ProducerDrv {
    # The admitted drv-step jobs. Get-VLiteS8DriverSteps admits the catalog first; its run ID only names the jobs. The
    # steps after the checkpoint are Get-VLiteS8ProducerRequests' (decision 41, W6).
    $run = '0123456789ab'
    $admitted = Get-VLiteS8DriverSteps $run
    $sample = Get-VLiteS8StepJobName $run 'step'
    if (-not $sample.EndsWith('-step', [StringComparison]::Ordinal) -or -not $sample.Contains($run)) { throw 's8_producer_policy_refused: drv' }
    $steps = @(foreach ($entry in $admitted) {
        $values = [ordered]@{}
        foreach ($name in @($entry.values.Keys)) { $values[$name] = [string]$script:VLiteS8StepValueGrammars[$entry.values[$name]] }
        [ordered]@{ step = [string]$entry.step; args = [string[]]@($entry.args); values = $values }
    })
    $secretNames = [string[]]@($script:VLiteS8SecretNames.drv)
    [Array]::Sort($secretNames, [StringComparer]::Ordinal)
    $verbs = [string[]]@($script:VLiteS8DriverVerbs)
    [Array]::Sort($verbs, [StringComparer]::Ordinal)
    $directories = [string[]]@($script:VLiteS8DriverDirectories)
    [Array]::Sort($directories, [StringComparer]::Ordinal)
    return [ordered]@{
        command = [string]$script:VLiteS8ServerCommand
        verbs = $verbs
        job = $sample.Substring(0, $sample.Length - 4).Replace($run, '<run>') + '<step>'
        max_concurrent = [int]$script:VLiteS8MaxConcurrentSteps
        secrets = @(foreach ($name in $secretNames) { [ordered]@{ name = $name; file = "$script:VLiteS8SecretMount/$($script:VLiteS8SecretFiles[$name])" } })
        directories = $directories
        steps = $steps
        requests = Get-VLiteS8ProducerRequests $run
        overrides = $script:VLiteS8ProducerRules.overrides
    }
}

function Get-VLiteS8ProducerRequests([string]$Run) {
    # Decision 41 (W6): drv's steps after the checkpoint, each in jobs pre-created one per planned (step, n) and reading
    # its values from a request at a fixed locator. Derived from the request-step table and the harness functions that
    # admit it, name its jobs, build their args, name its requests and build their envelope. A refusal from any of them,
    # or a disagreement with what is stated here, refuses drv.
    $refusal = 's8_producer_policy_refused: drv'
    try {
        $table = Get-VLiteS8RequestSteps $Run
        # The jobs' name: Get-VLiteS8StepJobName's for a sample step and n, the run, step and n made placeholders.
        $jobSample = Get-VLiteS8StepJobName $Run 'step-0'
        if (-not $jobSample.EndsWith('-step-0', [StringComparison]::Ordinal) -or -not $jobSample.Contains($Run)) {
            throw "${refusal}: the request jobs are not named as Get-VLiteS8StepJobName names them"
        }
        $job = $jobSample.Substring(0, $jobSample.Length - 6).Replace($Run, '<run>') + '<step>-<n>'
        # The locator: Get-VLiteS8RequestName's for a sample step and n, both made placeholders. Each planned one must be
        # among the evidence store's closed fixed names for this table, so the publisher admits it.
        $locatorSample = Get-VLiteS8RequestName 'step' 0
        if (-not $locatorSample.EndsWith('/step/0.json', [StringComparison]::Ordinal)) {
            throw "${refusal}: the request locator is not as Get-VLiteS8RequestName names it"
        }
        $locator = $locatorSample.Substring(0, $locatorSample.Length - 11) + '<step>/<n>.json'
        $fixedNames = Get-VLiteS8EvidenceFixedNames $table
        # A sample run, whose tenant and control object Get-VLiteS8RequestStepArgs puts in each job's args.
        $tenant = '0123456789abcdef0123456789abcdef'
        $object = 'object'
        $plan = @{ requestSteps = $table; tenantId = $tenant; documents = @{ 'gateway-config' = @{ json = @{ control_state = @{ object = $object } } } } }
        $steps = @(foreach ($definition in $table) {
            $step = [string]$definition.step
            # Its args exactly as each of its jobs carries them: its verb, the fixed args with the run's tenant and
            # control object as placeholders, then its request flag and <n>.
            $arguments = [string[]](@($definition.verb) + @($script:VLiteS8RequestStepArgs) + @([string]$definition.flag, '<n>'))
            if (@($definition.jobs).Count -ne $definition.pool) {
                throw "${refusal}: request step '$step' has $(@($definition.jobs).Count) jobs for its pool of $($definition.pool)"
            }
            for ($n = 0; $n -lt [int]$definition.pool; $n++) {
                $name = $job.Replace('<run>', $Run).Replace('<step>', $step).Replace('<n>', [string]$n)
                if (-not [string]::Equals([string]$definition.jobs[$n], $name, [StringComparison]::Ordinal)) {
                    throw "${refusal}: request step '$step' job $n is not $job"
                }
                $request = $locator.Replace('<step>', $step).Replace('<n>', [string]$n)
                if (-not $fixedNames.Contains($request)) { throw "${refusal}: the evidence store does not admit $request" }
                $carried = [string[]](Get-VLiteS8RequestStepArgs $plan @{ requestStep = $step; n = $n; name = $name })
                $filled = [string[]]@(foreach ($argument in $arguments) {
                    if ([string]::Equals($argument, '<tenant>', [StringComparison]::Ordinal)) { $tenant }
                    elseif ([string]::Equals($argument, '<object>', [StringComparison]::Ordinal)) { $object }
                    elseif ([string]::Equals($argument, '<n>', [StringComparison]::Ordinal)) { [string]$n }
                    else { $argument }
                })
                if (-not [string]::Equals(($carried -join "`n"), ($filled -join "`n"), [StringComparison]::Ordinal)) {
                    throw "${refusal}: request step '$step' job $n does not carry the stated args"
                }
            }
            $values = [Collections.Specialized.OrderedDictionary]::new([StringComparer]::Ordinal)
            foreach ($value in @($definition.values.Keys)) { $values.Add([string]$value, [string]$definition.values[$value]) }
            [ordered]@{ step = $step; args = $arguments; flag = [string]$definition.flag; pool = [int]$definition.pool; values = $values }
        })
        # Each value type in words: exactly the table's types, so none enters undescribed and no words outlive their type.
        $listed = [string[]]@($script:VLiteS8RequestValueTypes)
        $described = [string[]]@($script:VLiteS8ProducerRequestTypes.Keys)
        [Array]::Sort($listed, [StringComparer]::Ordinal)
        [Array]::Sort($described, [StringComparer]::Ordinal)
        foreach ($type in $listed) {
            if ([Array]::IndexOf($described, $type) -lt 0) { throw "${refusal}: request value type $type has no words" }
        }
        foreach ($type in $described) {
            if ([Array]::IndexOf($listed, $type) -lt 0) { throw "${refusal}: words for request value type $type, which the table does not name" }
        }
        $types = [Collections.Specialized.OrderedDictionary]::new([StringComparer]::Ordinal)
        foreach ($type in $listed) { $types.Add($type, [string]$script:VLiteS8ProducerRequestTypes[$type]) }
        # The envelope: ConvertTo-VLiteS8DrvRequest's for a sample step without values, read back, so its members, schema
        # and binding digest domain are what every request carries.
        $digest = [ordered]@{ algorithm = 'sha256'; domain = [string]$script:VLiteS8RequestBindingDomain; value = ('0' * 64) }
        $none = [Collections.Specialized.OrderedDictionary]::new([StringComparer]::Ordinal)
        $probe = [ordered]@{ step = 'step'; pool = 1; values = $none }
        $envelope = ConvertFrom-VLiteS8Json ([Text.Encoding]::ASCII.GetString((ConvertTo-VLiteS8DrvRequest $probe $Run $tenant $digest ([long]0) $none)))
        if ($envelope -isnot [Collections.IDictionary] -or $envelope['schema'] -isnot [string] -or
            $envelope['binding_digest'] -isnot [Collections.IDictionary] -or $envelope['binding_digest']['domain'] -isnot [string]) {
            throw "${refusal}: the request envelope is not as ConvertTo-VLiteS8DrvRequest builds it"
        }
        $members = [string[]]@($envelope.PSBase.Keys)
        [Array]::Sort($members, [StringComparer]::Ordinal)
        return [ordered]@{
            steps = $steps
            job = $job
            n = $script:VLiteS8ProducerRules.n
            envelope = [ordered]@{ schema = [string]$envelope['schema']; members = $members
                binding_domain = [string]$envelope['binding_digest']['domain']; locator = "$locator, relative to the evidence target's prefix" }
            bounds = [ordered]@{ envelope = [int]$script:VLiteS8RequestMaxBytes; artifact = [int]$script:VLiteS8RequestArtifactMaxBytes
                'route-artifact' = [int]$script:VLiteS8RequestRouteMaxBytes }
            types = $types
            start = $script:VLiteS8ProducerRules.start
        }
    } catch {
        # A harness function's refusal refuses drv, with its reason; drv's own refusals already name drv.
        if ($_.Exception.Message.StartsWith("${refusal}: ", [StringComparison]::Ordinal)) { throw }
        throw "${refusal}: $($_.Exception.Message)"
    }
}

function Get-VLiteS8ProducerBoundary {
    # Decision 35(b): the protocol participants are the run's workload identities and the authenticated run actor.
    $participants = [Collections.Generic.SortedSet[string]]::new([StringComparer]::Ordinal)
    foreach ($role in @($script:VLiteS8IdentityRoles)) { $null = $participants.Add([string]$role) }
    $null = $participants.Add('run')
    foreach ($grant in @($script:VLiteS8GrantMatrix)) {
        if (-not $participants.Contains([string]$grant[2])) {
            throw "s8_producer_policy_refused: trust-boundary: $($grant[2]) holds a grant but is not a protocol participant"
        }
    }
    return [ordered]@{
        participants = @(foreach ($name in $participants) {
            $kind = 'user-assigned-identity'
            if ([string]::Equals($name, 'run', [StringComparison]::Ordinal)) { $kind = 'run-actor' }
            [ordered]@{ name = $name; kind = $kind; binding = "principals.$name"; grants = (Get-VLiteS8ProducerGrants $name) }
        })
        bypass = $script:VLiteS8ProducerRules.bypass
        unledgered = $script:VLiteS8ProducerRules.unledgered
    }
}

function Get-VLiteS8ProducerEvidenceStore {
    # Decision 35(e): the run actor is the only participant that writes the evidence container; the others at most read it.
    $refusal = "s8_producer_policy_refused: evidence-store: only the run actor writes $script:VLiteS8ProducerEvidence, and others at most read it"
    if (([Array]::IndexOf([string[]]$script:VLiteS8Containers, [string]$script:VLiteS8ProducerEvidence) -lt 0)) { throw $refusal }
    $writers = [Collections.Generic.SortedSet[string]]::new([StringComparer]::Ordinal)
    $readers = [Collections.Generic.SortedSet[string]]::new([StringComparer]::Ordinal)
    foreach ($grant in @($script:VLiteS8GrantMatrix)) {
        if ((-not [string]::Equals($grant[1], $script:VLiteS8ProducerEvidence, [StringComparison]::Ordinal))) { continue }
        if ([string]::Equals($grant[0], 'Storage Blob Data Contributor', [StringComparison]::Ordinal)) { $null = $writers.Add([string]$grant[2]) }
        elseif ([string]::Equals($grant[0], 'Storage Blob Data Reader', [StringComparison]::Ordinal)) { $null = $readers.Add([string]$grant[2]) }
        else { throw $refusal }
    }
    if ((-not [string]::Equals((@($writers) -join ','), 'run', [StringComparison]::Ordinal))) { throw $refusal }
    return [ordered]@{
        container = $script:VLiteS8ProducerEvidence
        writers = [string[]]@($writers)
        readers = [string[]]@($readers)
        name = $script:VLiteS8ProducerRules.name
        placement = $script:VLiteS8ProducerRules.placement
        publish = $script:VLiteS8ProducerRules.publish
        republish = $script:VLiteS8ProducerRules.republish
        read = $script:VLiteS8ProducerRules.read
    }
}

function New-VLiteS8ProducerPolicy([string]$Root = $script:VLiteS8Repo, [scriptblock]$BlobIds = $null) {
    $paths = Get-VLiteS8ProducerClosure $Root
    if ($null -eq $BlobIds) { $blobs = @(Get-VLiteS8ProducerBlobIds $Root $paths) } else { $blobs = @(& $BlobIds $paths) }
    if ($blobs.Count -ne $paths.Count -or @($blobs | Where-Object { $_ -isnot [string] -or $_ -cnotmatch '\A[0-9a-f]{40}\z' }).Count -gt 0) {
        throw 's8_producer_policy_refused: blob'
    }
    return [ordered]@{
        schema = $script:VLiteS8ProducerPolicySchema
        predicate = $script:VLiteS8ProducerPredicate
        producer = [ordered]@{
            entry = $script:VLiteS8ProducerEntry
            scripts = @(for ($index = 0; $index -lt $paths.Count; $index++) { [ordered]@{ path = $paths[$index]; blob = $blobs[$index] } })
        }
        drv = Get-VLiteS8ProducerDrv
        trust_boundary = Get-VLiteS8ProducerBoundary
        evidence_store = Get-VLiteS8ProducerEvidenceStore
        residuals = Get-VLiteS8ProducerResiduals $Root
    }
}

function Get-VLiteS8ProducerPolicyBytes([string]$Root = $script:VLiteS8Repo, [scriptblock]$BlobIds = $null) {
    # C(policy) in the C4 restricted profile, which refuses anything but printable ASCII, so there is no line ending.
    return ,([Text.Encoding]::UTF8.GetBytes((ConvertTo-VLiteS8C4Canonical (New-VLiteS8ProducerPolicy -Root $Root -BlobIds $BlobIds))))
}

function Assert-VLiteS8ProducerPolicy([byte[]]$Approved, [string]$Root = $script:VLiteS8Repo, [scriptblock]$BlobIds = $null) {
    # Decision 35(g) at run time: the approved document must be exactly the running producer's policy. On a
    # difference, the refusal names what differs, the producer's scripts first.
    try {
        if ($null -eq $Approved -or $Approved.Length -eq 0) { throw 'empty' }
        $text = [Text.UTF8Encoding]::new($false, $true).GetString($Approved)
        $document = ConvertFrom-VLiteS8Json $text
        if ($document -isnot [Collections.IDictionary] -or -not [string]::Equals((ConvertTo-VLiteS8C4Canonical $document), $text, [StringComparison]::Ordinal)) { throw 'canonical' }
    } catch { throw 's8_producer_policy_refused: approved: not canonical JSON' }
    if ((-not [string]::Equals((Get-VLiteS8SortedKeys $document), $script:VLiteS8ProducerPolicyFields, [StringComparison]::Ordinal)) -or (-not [string]::Equals($document.schema, $script:VLiteS8ProducerPolicySchema, [StringComparison]::Ordinal))) {
        throw 's8_producer_policy_refused: approved: not vlite.s8-producer-policy/1'
    }
    $running = New-VLiteS8ProducerPolicy -Root $Root -BlobIds $BlobIds
    if ([string]::Equals((ConvertTo-VLiteS8C4Canonical $running), $text, [StringComparison]::Ordinal)) { return }
    $producer = $document.producer
    if ($producer -isnot [Collections.IDictionary] -or (-not [string]::Equals($producer.entry, $running.producer.entry, [StringComparison]::Ordinal))) {
        throw 's8_producer_policy_refused: producer: the entry differs'
    }
    $named = [Collections.Generic.Dictionary[string, object]]::new([StringComparer]::Ordinal)
    foreach ($entry in @($producer.scripts)) {
        if ($entry -is [Collections.IDictionary] -and $entry.path -is [string]) { $named[$entry.path] = $entry.blob }
    }
    $loaded = @(foreach ($entry in $running.producer.scripts) { $entry.path })
    $unnamed = @($loaded | Where-Object { -not $named.ContainsKey($_) })
    if ($unnamed.Count -gt 0) {
        throw "s8_producer_policy_refused: producer: the running producer loads $($unnamed -join ', '), which the approved policy does not name"
    }
    $unloaded = [string[]]@($named.Keys | Where-Object { ([Array]::IndexOf([string[]]$loaded, [string]$_) -lt 0) })
    [Array]::Sort($unloaded, [StringComparer]::Ordinal)
    if ($unloaded.Count -gt 0) {
        throw "s8_producer_policy_refused: producer: the approved policy names $($unloaded -join ', '), which the running producer does not load"
    }
    $changed = @(foreach ($entry in $running.producer.scripts) { if ((-not [string]::Equals($named[$entry.path], $entry.blob, [StringComparison]::Ordinal))) { $entry.path } })
    if ($changed.Count -gt 0) { throw "s8_producer_policy_refused: producer: not the approved blob: $($changed -join ', ')" }
    foreach ($section in @('producer', 'drv', 'trust_boundary', 'evidence_store', 'residuals', 'predicate')) {
        if (-not [string]::Equals((ConvertTo-VLiteS8Canonical $document[$section]), (ConvertTo-VLiteS8Canonical $running[$section]), [StringComparison]::Ordinal)) {
            throw "s8_producer_policy_refused: $section differs from the approved policy"
        }
    }
    throw 's8_producer_policy_refused: the approved policy differs'
}
