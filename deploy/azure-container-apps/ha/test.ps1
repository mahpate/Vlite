#Requires -Version 7.2
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'deploy.ps1')
. (Join-Path $PSScriptRoot 'archive-authority.test-helper.ps1')

function Assert($Condition, [string]$Message) {
    if (-not $Condition) { throw $Message }
}

function Assert-Throws([scriptblock]$Action, [string]$Pattern) {
    $failure = $null
    try { & $Action | Out-Null } catch { $failure = $_.Exception.Message }
    Assert ($failure -and $failure -match $Pattern) "Expected refusal /$Pattern/; received: $failure"
}

function Assert-Keys($Value, [string[]]$Expected, [string]$Label) {
    Assert ((@($Value.Keys | Sort-Object -CaseSensitive) -join ',') -ceq
        (@($Expected | Sort-Object -CaseSensitive) -join ',')) "$Label field set differs."
}

function Get-RustFields([string]$File, [string]$Struct) {
    $source = Get-Content -Raw -LiteralPath $File
    $body = [regex]::Match($source, "(?s)struct $Struct \{(.*?)\n\}").Groups[1].Value
    Assert ($body.Length -gt 0) "Missing Rust schema $Struct."
    @([regex]::Matches($body, '(?m)^\s+(?:pub(?:\([a-z]+\))?\s+)?([a-z_]+):') | ForEach-Object { $_.Groups[1].Value })
}

$repo = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..' '..' '..')).Path
function Get-RustSource([string[]]$Parts) {
    $path = $repo
    foreach ($part in $Parts) { $path = Join-Path $path $part }
    if (-not (Test-Path -LiteralPath $path -PathType Leaf)) {
        throw "Rust schema source not found: $($Parts -join '/'); run from a full checkout"
    }
    $path
}

$config = @{
    EnableHa = $true; AllowUnqualifiedWriterStorage = $true; EnableReaders = $true
    SubscriptionId = 'test-sub'; ResourceGroup = 'test-rg'; Location = 'test-region'
    DeploymentId = 'test-ha'; Environment = 'test-ha-env'
    SubnetId = '/subscriptions/test-sub/resourceGroups/test-rg/providers/Microsoft.Network/virtualNetworks/test-vnet/subnets/test-subnet'
    GatewayName = 'test-gateway'; WriterName = 'test-writer'; ReaderName = 'test-reader'
    StorageAccount = 'teststorage'; ShareName = 'test-ha-share'; WriterStorageName = 'test-ha-storage'
    Image = ('example.invalid/vlite@sha256:' + ('a' * 64)); WorkloadProfileName = 'Consumption'
    GatewayMinReplicas = 2; GatewayMaxReplicas = 4; GatewayHttpConcurrency = 5
    ReaderMinReplicas = 1; ReaderMaxReplicas = 3; ReaderHttpConcurrency = 5
    ReaderCapacityBytes = 1048576; ReaderStalenessBoundMs = 10000; ReaderPollIntervalMs = 100
    SCtlMs = 5000; PollIntervalMs = 100; EnvelopeLifetimeMs = 1000; MaxLifetimeMs = 1000
    SkewMs = 100; ReadinessPropagationMs = 1000; DrainTimeoutMs = 1000; SafetyMarginMs = 1000
    GatewayTerminationGracePeriodSeconds = 4; WriterTerminationGracePeriodSeconds = 4
    ReaderTerminationGracePeriodSeconds = 4
    GatewayStartupBudgetSeconds = 100; WriterStartupBudgetSeconds = 100; ReaderStartupBudgetSeconds = 100
    WriterStopBudgetMs = 1000; ReaderStopBudgetMs = 1000
    MaxRequestBytes = 1024; MaxInFlight = 10; UpstreamTimeoutMs = 1000; MaxBuckets = 10
    SecretGeneration = 7; ActiveKid = 'test-key'; WriterAudience = 'test-writer'; ReaderAudience = 'test-reader'
    TimeoutSeconds = 1
    ControlTargetFile = '/run/vlite/control-target.json'; ControlObject = 'control.json'
    SigningKeyFile = '/run/vlite/signing-key'; PublicKeyBundleFile = '/run/vlite/public-keys.json'
    ReaderTargetFile = '/run/vlite/archive-target.json'; FollowerDir = '/data'
}
$groupId = '/subscriptions/test-sub/resourceGroups/test-rg'
$environmentId = "$groupId/providers/Microsoft.App/managedEnvironments/test-ha-env"
foreach ($role in @('Gateway', 'Writer', 'Reader')) {
    $config["${role}IdentityId"] = "$groupId/providers/Microsoft.ManagedIdentity/userAssignedIdentities/test-$($role.ToLowerInvariant())"
    $config["${role}Cpu"] = 0.25
    $config["${role}Memory"] = '0.5Gi'
}
$config.ControlTarget = @{
    account = 'teststorage'; container = 'test-control'; coordination_container = 'test-control-coordination'
    prefix = 'test/control/'; auth = 'managed_identity'; client_id = 'test-gateway-client'
}
$config.ArchiveTarget = @{
    account = 'teststorage'; container = 'test-data'; coordination_container = 'test-coordination'
    prefix = 'test/tenant/'; auth = 'managed_identity'; client_id = 'test-writer-client'
}
# The writer archive target is resolved from the store-recorded deployment-to-tenant link through a
# test-only stand-in for `vlite-server tenant-deployment archive-target --deployment` (no store).
$script:archiveRoot = Join-Path ([IO.Path]::GetTempPath()) "vlite-ha-archive-$([Guid]::NewGuid().ToString('N'))"
[IO.Directory]::CreateDirectory($script:archiveRoot) | Out-Null
$archive = New-TestArchiveAuthority $script:archiveRoot
$config.ArchiveAuthority = $archive.Authority
function Set-ArchiveEdit([scriptblock]$Edit) {
    $binding = [ordered]@{} + $archive.Binding
    $binding.writer_identities = @($archive.Binding.writer_identities | ForEach-Object { [ordered]@{} + $_ })
    $binding.control_projection = [ordered]@{} + $archive.Binding.control_projection
    & $Edit $binding
    Set-TestArchiveResponse $archive $binding
}

$script:calls = [Collections.Generic.List[string]]::new()
$script:argv = [Collections.Generic.List[object]]::new()
$script:allArgv = [Collections.Generic.List[object]]::new()
$script:allSecretValues = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
$script:handlers = @{}
$script:unexpected = [Collections.Generic.List[string]]::new()
function Add-Az([string[]]$Arguments, [scriptblock]$Handler) {
    $script:handlers[$Arguments -join [char]31] = $Handler
}
function Invoke-VLiteAz([string[]]$Arguments) {
    $script:calls.Add(($Arguments -join ' '))
    $script:argv.Add($Arguments.Clone())
    $script:allArgv.Add($Arguments.Clone())
    $lookup = $Arguments.Clone()
    if ($lookup.Count -eq 10 -and $lookup[0] -ceq 'containerapp' -and
        $lookup[1] -cin @('create', 'update') -and $lookup[8] -ceq '--yaml') {
        Assert (Test-Path -LiteralPath $lookup[9] -PathType Leaf) 'Manifest missing at apply.'
        $lookup[9] = '<manifest>'
    }
    $key = $lookup -join [char]31
    if (-not $script:handlers.ContainsKey($key)) {
        $script:unexpected.Add(($Arguments -join ' '))
        throw "Unexpected Azure operation: $($Arguments -join ' ')"
    }
    $result = & $script:handlers[$key] $Arguments
    if ($null -ne $result) { return ,$result }
}
# Any accidental direct native invocation is also blocked.
function az {
    $script:unexpected.Add('Direct native Azure CLI invocation')
    throw 'Real Azure CLI is forbidden in these tests.'
}

function New-TestSecrets([string]$Role, [hashtable]$Candidate = $config, [switch]$IsolatedPins) {
    $g = "g$($Candidate.SecretGeneration)"
    $secrets = @{ "verify-$g" = '{"test_only":"public-bundle"}'; "control-target-$g" = '{"test_only":"control"}' }
    if ($Role -eq 'Gateway') {
        $secrets["gw-seed-$g"] = 'TEST-ONLY-PRIVATE-SEED'
        $secrets["gateway-config-$g"] = New-VLiteHaGatewayConfig $Candidate | ConvertTo-Json -Depth 30 -Compress
    } else {
        $trust = $Candidate.Clone()
        $trust.Audience = $Candidate["${Role}Audience"]
        $secrets["backend-trust-$g"] = New-VLiteHaTrustConfig $trust | ConvertTo-Json -Depth 30 -Compress
        # W-AUTH: every gateway-trusted backend gets its inert startup token (a fixed test value).
        $secrets["backend-token-$g"] = '0123456789abcdef' * 4
        if ($Role -eq 'Writer') {
            $secrets["archive-target-$g"] = $Candidate.ArchiveTarget | ConvertTo-Json -Depth 30 -Compress
            $secrets["archive-policy-$g"] = New-VLiteHaWriterArchivePolicy $Candidate | ConvertTo-Json -Depth 30 -Compress
        } elseif ($Role -eq 'Reader') {
            $secrets["archive-target-$g"] = '{"test_only":"archive"}'
            $secrets["reader-config-$g"] = New-VLiteHaReaderApplyConfig $Candidate -IsolatedPins:$IsolatedPins |
                ConvertTo-Json -Depth 30 -Compress
        }
    }
    return $secrets
}

Assert (Test-VLiteHaParameters $config) 'Valid fixture rejected.'
$objectNameFixture = Get-Content -Raw -LiteralPath (Join-Path $repo 'tests/fixtures/ha/control-object-name-cases.json') |
    ConvertFrom-Json -AsHashtable
Assert ($objectNameFixture.cases.Count -gt 0) 'Control-object name fixture is empty.'
foreach ($case in $objectNameFixture.cases) {
    $name = [string]$case.name
    if ($case.ContainsKey('repeat')) { $name = ($name * [int]$case.repeat) -join '' }
    $candidate = $config.Clone()
    $candidate.ControlObject = $name
    if ($case.valid) {
        try { New-VLiteHaGatewayConfig $candidate | Out-Null }
        catch { throw "PowerShell rejected valid control-object name $($name | ConvertTo-Json -Compress): $($_.Exception.Message)" }
    } else {
        Assert-Throws { New-VLiteHaGatewayConfig $candidate } 'ControlObject'
    }
}
$prefixFixture = Get-Content -Raw -LiteralPath (Join-Path $repo 'tests/fixtures/ha/storage-prefix-cases.json') |
    ConvertFrom-Json -AsHashtable
Assert ($prefixFixture.cases.Count -gt 0) 'Storage-prefix fixture is empty.'
foreach ($case in $prefixFixture.cases) {
    $prefix = [string]$case.prefix
    if ($case.ContainsKey('repeat')) { $prefix = ($prefix * [int]$case.repeat) -join '' }
    if ($case.ContainsKey('suffix')) { $prefix += [string]$case.suffix }
    if ($case.valid) {
        try { Assert-VLiteHaBlobPrefix $prefix 'fixture' }
        catch { throw "PowerShell rejected valid storage prefix $($prefix | ConvertTo-Json -Compress): $($_.Exception.Message)" }
    } else {
        Assert-Throws { Assert-VLiteHaBlobPrefix $prefix 'fixture' } 'prefix'
    }
}
$gatewayConfig = New-VLiteHaGatewayConfig $config
$trustConfig = $config.Clone(); $trustConfig.Audience = $config.WriterAudience
$trust = New-VLiteHaTrustConfig $trustConfig
# dashboard is the opt-in OD-004 sign-in block (default off, unqualified on
# ACA); the HA template does not emit it.
$gatewayFields = @(Get-RustFields (Get-RustSource @('src', 'server', 'gateway_mode.rs')) 'GatewayFile' |
    Where-Object { $_ -cne 'dashboard' })
Assert-Keys $gatewayConfig @($gatewayFields | Where-Object { $_ -cne 'read_policy' }) 'Gateway Rust'
Assert-Keys (New-VLiteHaGatewayConfig $config -ReaderOnlyQualification) $gatewayFields 'Qualification gateway Rust'
# control_projection is the mutually exclusive tenant-projection alternative to
# control_state (EPIC-003, default off); the HA template emits control_state.
Assert-Keys $trust @(Get-RustFields (Get-RustSource @('src', 'server', 'gateway_trust.rs')) 'TrustFile' |
    Where-Object { $_ -cne 'control_projection' }) 'Trust Rust'
# Blob target field list (shared by deploy.ps1 and templates.ps1). endpoint is
# the loopback-emulator override; HA targets are real accounts and never emit it.
Assert ((@($script:VLiteHaBlobTargetFields | Sort-Object -CaseSensitive) -join ',') -ceq
    (@(Get-RustFields (Get-RustSource @('src', 'server', 'cloud_backup.rs')) 'Target' |
        Where-Object { $_ -cne 'endpoint' } | Sort-Object -CaseSensitive) -join ',')) 'Blob target Rust field set differs.'
# Protected singleton names must match resource_id.rs SINGLETON.
$singletonSource = Get-Content -Raw -LiteralPath (Get-RustSource @('src', 'server', 'tenant_provisioning', 'resource_id.rs'))
$singletonMatch = [regex]::Match($singletonSource, 'const SINGLETON: \[&str; \d+\] = \[([^\]]*)\]')
Assert $singletonMatch.Success 'Missing Rust SINGLETON constant.'
$rustSingletons = @([regex]::Matches($singletonMatch.Groups[1].Value, '"([^"]*)"') | ForEach-Object { $_.Groups[1].Value })
Assert ($rustSingletons.Count -gt 0 -and (@($rustSingletons | Sort-Object -CaseSensitive) -join ',') -ceq
    (@($script:VLiteHaSingletonNames | Sort-Object -CaseSensitive) -join ',')) 'Protected singleton names differ from resource_id.rs SINGLETON.'
Assert-Keys (New-VLiteHaReaderApplyConfig $config) @(
    'target_file', 'follower_dir', 'capacity_bytes', 'staleness_bound_ms', 'poll_interval_ms'
) 'Reader apply configuration'
$readerApplyFields = Get-RustFields (Get-RustSource @('src', 'server', 'reader_apply', 'follower.rs')) 'ReaderApplyConfig'
Assert ($readerApplyFields -ccontains 'isolated_pins') 'ReaderApplyConfig no longer exposes isolated_pins.'
Assert (-not (New-VLiteHaReaderApplyConfig $config).ContainsKey('isolated_pins')) 'Legacy reader config must leave isolated pins disabled.'
$isolatedReaderConfig = New-VLiteHaReaderApplyConfig $config -IsolatedPins
Assert ($isolatedReaderConfig.isolated_pins -ceq $true) 'Explicit isolated reader pin mode was not emitted.'
$overCapacity = $config.Clone(); $overCapacity.ReaderCapacityBytes = 1073741825
Assert-Throws { New-VLiteHaReaderApplyConfig $overCapacity } 'ReaderCapacityBytes'
$overBound = $config.Clone(); $overBound.ReaderStalenessBoundMs = 3600001
Assert-Throws { New-VLiteHaReaderApplyConfig $overBound } 'ReaderStalenessBoundMs'

# Tenant-scoped reader storage grants (design-tenant-provisioning ITEM-008):
# offline ABAC template only; effective Azure enforcement is unqualified.
$grantSub = '00000000-0000-4000-8000-000000000001'
$grantPrincipal = '00000000-0000-4000-8000-0000000000aa'
$grantArgs = @{
    SubscriptionId = $grantSub; ResourceGroup = 'test-rg'; Target = $config.ArchiveTarget.Clone()
    PrincipalId = $grantPrincipal; SiblingPrefixes = @('test/other/', 'test/tenant-b/')
}
$grants = New-VLiteHaReaderStorageGrants @grantArgs
$accountScope = "/subscriptions/$grantSub/resourceGroups/test-rg/providers/Microsoft.Storage/storageAccounts/teststorage/blobServices/default/containers"
Assert ($grants.qualification -ceq 'offline_template_effective_access_unqualified') 'Grant template claimed qualification.'
Assert ($grants.sibling_inventory -ceq 'operator_asserted_complete') 'Sibling inventory provenance drifted.'
$pinRole = $grants.roleDefinition
Assert ((@($pinRole.dataActions) -join ',') -ceq (@(
    'Microsoft.Storage/storageAccounts/blobServices/containers/blobs/read',
    'Microsoft.Storage/storageAccounts/blobServices/containers/blobs/write',
    'Microsoft.Storage/storageAccounts/blobServices/containers/blobs/add/action',
    'Microsoft.Storage/storageAccounts/blobServices/containers/blobs/delete') -join ',')) 'Pin role data actions drifted.'
Assert (@($pinRole.actions).Count -eq 0 -and @($pinRole.notActions).Count -eq 0) 'Pin role must have no control-plane actions (no container delete/write, no user delegation keys).'
Assert ((@($pinRole.assignableScopes) -join ',') -ceq "/subscriptions/$grantSub/resourceGroups/test-rg") 'Pin role scope drifted.'
Assert (@($grants.assignments).Count -eq 2) 'Expected exactly two reader grants.'
$pinGrant = $grants.assignments[0]
$dataGrant = $grants.assignments[1]
Assert ($pinGrant.scope -ceq "$accountScope/test-coordination" -and $dataGrant.scope -ceq "$accountScope/test-data") 'Grant scopes drifted.'
$roleIds = "/subscriptions/$grantSub/providers/Microsoft.Authorization/roleDefinitions"
Assert ($pinRole.name -cmatch '^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\z' -and
    $pinRole.roleName -ceq "VLite HA Reader Pin Writer $($pinRole.name.Substring(0, 8))") 'Pin role identity must be a GUID with a scope-unique name.'
Assert ($pinGrant.roleDefinitionId -ceq "$roleIds/$($pinRole.name)" -and
    $dataGrant.roleDefinitionId -ceq "$roleIds/2a2b9908-6ea1-4ae2-8e65-a410df84e7d1" -and
    -not $pinGrant.Contains('roleDefinitionName') -and -not $dataGrant.Contains('roleDefinitionName')) 'Grant roles drifted (pin writer custom role; data container built-in Storage Blob Data Reader).'
$again = New-VLiteHaReaderStorageGrants @grantArgs
$otherGroupArgs = $grantArgs.Clone(); $otherGroupArgs.ResourceGroup = 'test-rg-2'
$otherGroup = New-VLiteHaReaderStorageGrants @otherGroupArgs
$caseGroupArgs = $grantArgs.Clone(); $caseGroupArgs.ResourceGroup = 'TEST-RG'
Assert ($again.roleDefinition.name -ceq $pinRole.name -and
    (New-VLiteHaReaderStorageGrants @caseGroupArgs).roleDefinition.name -ceq $pinRole.name) 'Pin role GUID must be deterministic per (case-insensitive) group scope.'
Assert ($otherGroup.roleDefinition.name -cne $pinRole.name -and
    $otherGroup.roleDefinition.roleName -cne $pinRole.roleName) 'Pin role identity must differ between resource groups.'
# Reader grant assignment names: deterministic per (scope, principal, role) so
# a rebuild addresses the same role assignments.
$grantNames = @($grants.assignments | ForEach-Object { $_.name })
Assert (@($grantNames | Where-Object { $_ -cmatch '^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\z' }).Count -eq 2 -and
    $grantNames[0] -cne $grantNames[1]) 'Reader grant assignments need distinct GUID names.'
Assert ((@($again.assignments | ForEach-Object { $_.name }) -join ',') -ceq ($grantNames -join ',') -and
    (@((New-VLiteHaReaderStorageGrants @caseGroupArgs).assignments | ForEach-Object { $_.name }) -join ',') -ceq
    ($grantNames -join ',')) 'Reader grant assignment names must be deterministic (case-insensitive scope).'
$otherPrincipalArgs = $grantArgs.Clone(); $otherPrincipalArgs.PrincipalId = '00000000-0000-4000-8000-0000000000bb'
$otherPrincipalNames = @((New-VLiteHaReaderStorageGrants @otherPrincipalArgs).assignments | ForEach-Object { $_.name })
Assert (@($otherPrincipalNames | Where-Object { $_ -cin $grantNames }).Count -eq 0 -and
    @($otherGroup.assignments | Where-Object { $_.name -cin $grantNames }).Count -eq 0) 'Reader grant assignment names must differ per principal and scope.'
foreach ($grant in $grants.assignments) {
    Assert ($grant.principalId -ceq $grantPrincipal -and $grant.principalType -ceq 'ServicePrincipal' -and
        $grant.conditionVersion -ceq '2.0') 'Grant principal/condition version drifted.'
    Assert ($grant.condition -cnotmatch "(?i)shared.?key|\bsas\b|\*") 'Grant condition mentions shared keys/SAS or wildcards.'
}

# Structural ABAC checks (ITEM-008 follow-up). The rendered conditions are
# parsed into a tree and checked for what they constrain, so a privilege change
# fails with a named reason. The parser accepts only the generated subset and
# refuses mixed AND/OR without parentheses, so no operator precedence is
# assumed. The checks read each clause '(gate) OR (constraint)' with gate
# '!(actions)' as "a matching request must satisfy the constraint" (boolean
# logic only); action/sub-operation matching, attribute values and Azure
# enforcement are not evaluated here, so passing is not cloud qualification.
function ConvertFrom-AbacCondition([string]$Text) {
    $rx = [regex]::new("\G\s*(?:(?<p>[()])|(?<neg>!)|(?<kw>AND|OR|NOT)(?![A-Za-z])|" +
        "(?<fn>ActionMatches|SubOperationMatches)\{'(?<fv>[^']*)'\}|(?<attr>@[A-Za-z]+\[[^\]]+\])|" +
        "(?<op>String[A-Za-z]+)|'(?<lit>[^']*)')")
    $tokens = [Collections.Generic.List[hashtable]]::new()
    $at = 0
    while ($at -lt $Text.Length) {
        $m = $rx.Match($Text, $at)
        if (-not $m.Success -or $m.Length -eq 0) { throw "ABAC parse: unexpected text at offset $at" }
        $at += $m.Length
        if ($m.Groups['p'].Success) { $tokens.Add(@{ k = $m.Groups['p'].Value }) }
        elseif ($m.Groups['neg'].Success -or $m.Groups['kw'].Value -ceq 'NOT') { $tokens.Add(@{ k = 'not' }) }
        elseif ($m.Groups['kw'].Success) { $tokens.Add(@{ k = $m.Groups['kw'].Value.ToLowerInvariant() }) }
        elseif ($m.Groups['fn'].Success) {
            $kind = if ($m.Groups['fn'].Value -ceq 'ActionMatches') { 'action' } else { 'subop' }
            $tokens.Add(@{ k = $kind; v = $m.Groups['fv'].Value })
        }
        elseif ($m.Groups['attr'].Success) { $tokens.Add(@{ k = 'attr'; v = $m.Groups['attr'].Value }) }
        elseif ($m.Groups['op'].Success) { $tokens.Add(@{ k = 'op'; v = $m.Groups['op'].Value }) }
        else { $tokens.Add(@{ k = 'lit'; v = $m.Groups['lit'].Value }) }
    }
    $state = @{ t = $tokens; i = 0 }
    $tree = Read-AbacExpression $state
    if ($state.i -ne $tokens.Count) { throw 'ABAC parse: trailing tokens' }
    $tree
}
function Read-AbacExpression($State) {
    $items = [Collections.Generic.List[object]]::new()
    $items.Add((Read-AbacTerm $State))
    $joiner = $null
    while ($State.i -lt $State.t.Count -and $State.t[$State.i].k -cin @('and', 'or')) {
        $kind = $State.t[$State.i].k
        if ($joiner -and $kind -cne $joiner) { throw 'ABAC parse: AND/OR mixed without parentheses' }
        $joiner = $kind; $State.i++
        $items.Add((Read-AbacTerm $State))
    }
    if (-not $joiner) { return $items[0] }
    @{ k = $joiner; items = @($items) }
}
function Read-AbacTerm($State) {
    if ($State.i -ge $State.t.Count) { throw 'ABAC parse: unexpected end' }
    $token = $State.t[$State.i]; $State.i++
    if ($token.k -ceq 'not') { return @{ k = 'not'; x = (Read-AbacTerm $State) } }
    if ($token.k -ceq '(') {
        $inner = Read-AbacExpression $State
        if ($State.i -ge $State.t.Count -or $State.t[$State.i].k -cne ')') { throw 'ABAC parse: missing )' }
        $State.i++
        return $inner
    }
    if ($token.k -cin @('action', 'subop')) { return $token }
    if ($token.k -ceq 'attr' -and $State.i + 1 -lt $State.t.Count -and
        $State.t[$State.i].k -ceq 'op' -and $State.t[$State.i + 1].k -ceq 'lit') {
        $node = @{ k = 'cmp'; attr = $token.v; op = $State.t[$State.i].v; v = $State.t[$State.i + 1].v }
        $State.i += 2
        return $node
    }
    throw "ABAC parse: unexpected token '$($token.k)'"
}
# Clauses of a condition: each '(gate) OR (constraint)' becomes the actions the
# gate selects (sub = '*' any, '+X' only sub-operation X, '-X' all but X) and
# the attribute comparisons the constraint requires (a pure conjunction).
function Get-AbacClauses([string]$Condition) {
    $tree = ConvertFrom-AbacCondition $Condition
    $clauses = if ($tree.k -ceq 'and') { $tree.items } else { @($tree) }
    foreach ($clause in $clauses) {
        if ($clause.k -cne 'or' -or $clause.items.Count -ne 2) { throw 'ABAC clause is not (gate) OR (constraint).' }
        $gate = $clause.items[0]
        $selectors = foreach ($part in @(if ($gate.k -ceq 'and') { $gate.items } else { $gate })) {
            $x = $part.x
            if ($part.k -cne 'not') { throw 'ABAC gate must negate action matches.' }
            if ($x.k -ceq 'action') { @{ action = $x.v; sub = '*' }; continue }
            if ($x.k -ceq 'and' -and $x.items.Count -eq 2 -and $x.items[0].k -ceq 'action') {
                $sub = $x.items[1]
                if ($sub.k -ceq 'subop') { @{ action = $x.items[0].v; sub = "+$($sub.v)" }; continue }
                if ($sub.k -ceq 'not' -and $sub.x.k -ceq 'subop') { @{ action = $x.items[0].v; sub = "-$($sub.x.v)" }; continue }
            }
            throw 'ABAC gate has an unrecognised shape.'
        }
        $constraint = $clause.items[1]
        $comparisons = @(if ($constraint.k -ceq 'and') { $constraint.items } else { $constraint })
        if (@($comparisons | Where-Object { $_.k -cne 'cmp' }).Count) {
            throw 'ABAC constraint must be a conjunction of attribute comparisons.'
        }
        @{ selectors = @($selectors); comparisons = $comparisons }
    }
}
function Assert-ReaderGrantStructure($Grants, [string]$SubscriptionId, [hashtable]$Target,
    [string]$PrincipalId, [string[]]$Siblings) {
    $blob = 'Microsoft.Storage/storageAccounts/blobServices/containers/blobs'
    $read = "$blob/read"
    $writes = @("$blob/write", "$blob/add/action", "$blob/delete")
    $prefix = $Target.prefix
    $containers = "/subscriptions/$SubscriptionId/resourceGroups/test-rg/providers/Microsoft.Storage/storageAccounts/$($Target.account)/blobServices/default/containers"
    $roleIds = "/subscriptions/$SubscriptionId/providers/Microsoft.Authorization/roleDefinitions"
    $assignments = @($Grants.assignments)
    if ($assignments.Count -ne 2) { throw 'Structure: expected exactly two assignments.' }
    $expected = @(
        @{ container = $Target.coordination_container; role = "$roleIds/$($Grants.roleDefinition.name)"
            actions = @($Grants.roleDefinition.dataActions); writable = $true },
        # Built-in Storage Blob Data Reader: its action list is not available
        # offline, so only the read gates its condition carries are checked.
        @{ container = $Target.container; role = "$roleIds/2a2b9908-6ea1-4ae2-8e65-a410df84e7d1"
            actions = @($read); writable = $false })
    for ($n = 0; $n -lt 2; $n++) {
        $grant = $assignments[$n]; $want = $expected[$n]
        if ($grant.scope -cne "$containers/$($want.container)") { throw "Structure: assignment $n scope is not container '$($want.container)'." }
        if ($grant.roleDefinitionId -cne $want.role) { throw "Structure: assignment $n role drifted." }
        if ($grant.principalId -cne $PrincipalId -or $grant.principalType -cne 'ServicePrincipal') {
            throw "Structure: assignment $n principal binding drifted."
        }
        $covered = @{}
        foreach ($clause in @(Get-AbacClauses $grant.condition)) {
            $kinds = @{}
            foreach ($cmp in $clause.comparisons) {
                $kind = switch -CaseSensitive ($cmp.attr) {
                    '@Resource[Microsoft.Storage/storageAccounts/blobServices/containers:name]' { 'container'; break }
                    "@Resource[$($blob):path]" { 'path'; break }
                    "@Request[$($blob):prefix]" { 'list'; break }
                    default { throw "Structure: unexpected attribute $($cmp.attr) (only container name, blob path and list prefix are bound)." }
                }
                $op = if ($kind -ceq 'container') { 'StringEquals' } else { 'StringStartsWith' }
                if ($cmp.op -cne $op -or $kinds.ContainsKey($kind)) { throw "Structure: $kind comparison drifted or repeated." }
                $kinds[$kind] = $cmp.v
            }
            if ($kinds.container -cne $want.container) {
                throw "Structure: assignment $n constraint binds container '$($kinds.container)', not its scope '$($want.container)'."
            }
            foreach ($value in @($kinds.path, $kinds.list) | Where-Object { $null -ne $_ }) {
                foreach ($sibling in $Siblings) {
                    if ($sibling.StartsWith($value, [StringComparison]::Ordinal) -or $value.StartsWith($sibling, [StringComparison]::Ordinal)) {
                        throw "Structure: prefix '$value' reaches sibling tenant prefix '$sibling'."
                    }
                }
            }
            foreach ($selector in $clause.selectors) {
                $label = "$($selector.action)$($selector.sub)"
                if ($selector.action -cin $writes -and $selector.sub -ceq '*') {
                    if (-not $want.writable) { throw "Structure: read-only data container grant gates write $label." }
                    if ($kinds.path -cne "$($prefix)reader-pins/" -or $kinds.ContainsKey('list')) {
                        throw "Structure: write $label is not confined to '$($prefix)reader-pins/'."
                    }
                } elseif ($selector.action -ceq $read -and $selector.sub -ceq '-Blob.List') {
                    if ($kinds.path -cne $prefix -or $kinds.ContainsKey('list')) { throw "Structure: blob read is not confined to tenant prefix '$prefix'." }
                } elseif ($selector.action -ceq $read -and $selector.sub -ceq '+Blob.List') {
                    if ($kinds.list -cne $prefix -or $kinds.ContainsKey('path')) { throw "Structure: list is not confined to tenant prefix '$prefix'." }
                } else {
                    throw "Structure: unexpected gate $label."
                }
                $covered[$label] = $true
            }
        }
        foreach ($action in $want.actions) {
            $ok = if ($action -ceq $read) { $covered["$read-Blob.List"] -and $covered["$read+Blob.List"] } else { $covered["$action*"] }
            if (-not $ok) { throw "Structure: assignment $n leaves data action $action unconstrained." }
        }
    }
}
Assert-ReaderGrantStructure $grants $grantSub $grantArgs.Target $grantPrincipal $grantArgs.SiblingPrefixes
# A second tenant on the same account binds only its own prefix and principal.
$tenantBArgs = $grantArgs.Clone(); $tenantBArgs.Target = $config.ArchiveTarget.Clone()
$tenantBArgs.Target.prefix = 'test/tenant-b/'; $tenantBArgs.PrincipalId = '00000000-0000-4000-8000-0000000000bb'
$tenantBArgs.SiblingPrefixes = @('test/other/', 'test/tenant/')
Assert-ReaderGrantStructure (New-VLiteHaReaderStorageGrants @tenantBArgs) $grantSub $tenantBArgs.Target `
    $tenantBArgs.PrincipalId $tenantBArgs.SiblingPrefixes
# Representative adverse mutations of the rendered grants must be refused.
$blobAction = 'Microsoft.Storage/storageAccounts/blobServices/containers/blobs'
$listClause = " AND ((!(ActionMatches{'$blobAction/read'} AND SubOperationMatches{'Blob.List'}))"
foreach ($mutation in @(
        @{ Pattern = 'write .* not confined'; Edit = { param($g) $g.assignments[0].condition = $g.assignments[0].condition.Replace("'test/tenant/reader-pins/'", "'test/tenant/'") } },
        @{ Pattern = 'sibling'; Edit = { param($g) $g.assignments[0].condition = $g.assignments[0].condition.Replace("StringStartsWith 'test/tenant/'))", "StringStartsWith 'test/'))") } },
        @{ Pattern = 'not confined to tenant prefix'; Edit = { param($g) $g.assignments[1].condition = $g.assignments[1].condition.Replace("path] StringStartsWith 'test/tenant/'", "path] StringStartsWith 'test/tenant-c/'") } },
        @{ Pattern = 'unconstrained'; Edit = { param($g) $c = $g.assignments[1].condition; $g.assignments[1].condition = $c.Substring(0, $c.IndexOf($listClause)) } },
        @{ Pattern = 'unconstrained'; Edit = { param($g) $g.assignments[0].condition = $g.assignments[0].condition.Replace(" AND !(ActionMatches{'$blobAction/delete'})", '') } },
        @{ Pattern = 'unconstrained'; Edit = { param($g) $g.roleDefinition.dataActions += "$blobAction/deleteBlobVersion/action" } },
        @{ Pattern = 'binds container'; Edit = { param($g) $g.assignments[0].condition = $g.assignments[0].condition.Replace("StringEquals 'test-coordination' AND @Resource", "StringEquals 'test-data' AND @Resource") } },
        @{ Pattern = 'conjunction'; Edit = { param($g) $g.assignments[1].condition = $g.assignments[1].condition.Replace("'test-data' AND @Resource", "'test-data' OR @Resource") } },
        @{ Pattern = 'read-only'; Edit = { param($g) $g.assignments[1].condition = "((!(ActionMatches{'$blobAction/write'})) OR (@Resource[Microsoft.Storage/storageAccounts/blobServices/containers:name] StringEquals 'test-data' AND @Resource[$($blobAction):path] StringStartsWith 'test/tenant/reader-pins/')) AND " + $g.assignments[1].condition } },
        @{ Pattern = 'unexpected attribute'; Edit = { param($g) $g.assignments[1].condition = $g.assignments[1].condition.Replace("StringEquals 'test-data' AND", "StringEquals 'test-data' AND @Principal[Microsoft.Directory/CustomSecurityAttributes/Attributes:x] StringEquals 'y' AND") } },
        @{ Pattern = 'principal'; Edit = { param($g) $g.assignments[1].principalId = '00000000-0000-4000-8000-0000000000bb' } })) {
    $mutant = $grants | ConvertTo-Json -Depth 10 | ConvertFrom-Json -AsHashtable
    & $mutation.Edit $mutant
    Assert ((ConvertTo-Json $mutant -Depth 10 -Compress) -cne (ConvertTo-Json $grants -Depth 10 -Compress)) "Mutation /$($mutation.Pattern)/ did not change the grants."
    Assert-Throws { Assert-ReaderGrantStructure $mutant $grantSub $grantArgs.Target $grantPrincipal $grantArgs.SiblingPrefixes } $mutation.Pattern
}
$blobs = 'Microsoft.Storage/storageAccounts/blobServices/containers/blobs'
$containerName = "@Resource[Microsoft.Storage/storageAccounts/blobServices/containers:name] StringEquals"
$path = "@Resource[$($blobs):path] StringStartsWith"
$listPrefix = "@Request[$($blobs):prefix] StringStartsWith"
$expectedPin = "((!(ActionMatches{'$blobs/write'}) AND !(ActionMatches{'$blobs/add/action'}) AND !(ActionMatches{'$blobs/delete'})) OR " +
    "($containerName 'test-coordination' AND $path 'test/tenant/reader-pins/')) AND " +
    "((!(ActionMatches{'$blobs/read'} AND NOT SubOperationMatches{'Blob.List'})) OR " +
    "($containerName 'test-coordination' AND $path 'test/tenant/')) AND " +
    "((!(ActionMatches{'$blobs/read'} AND SubOperationMatches{'Blob.List'})) OR " +
    "($containerName 'test-coordination' AND $listPrefix 'test/tenant/'))"
Assert ($pinGrant.condition -ceq $expectedPin) "Pin grant condition drifted: $($pinGrant.condition)"
$expectedData = "((!(ActionMatches{'$blobs/read'} AND NOT SubOperationMatches{'Blob.List'})) OR " +
    "($containerName 'test-data' AND $path 'test/tenant/')) AND " +
    "((!(ActionMatches{'$blobs/read'} AND SubOperationMatches{'Blob.List'})) OR " +
    "($containerName 'test-data' AND $listPrefix 'test/tenant/'))"
Assert ($dataGrant.condition -ceq $expectedData) "Data grant condition drifted: $($dataGrant.condition)"
foreach ($case in @(
        @{ Field = 'SiblingPrefixes'; Value = @('test/'); Pattern = 'nest' },
        @{ Field = 'SiblingPrefixes'; Value = @('test/tenant/a/'); Pattern = 'nest' },
        @{ Field = 'SiblingPrefixes'; Value = @('test/tenant/'); Pattern = 'nest' },
        @{ Field = 'SiblingPrefixes'; Value = @('bad'); Pattern = 'prefix' },
        @{ Field = 'SubscriptionId'; Value = 'test-sub'; Pattern = 'SubscriptionId' },
        @{ Field = 'PrincipalId'; Value = "x' OR 'a"; Pattern = 'PrincipalId' },
        @{ Field = 'PrincipalId'; Value = "$grantPrincipal`n"; Pattern = 'PrincipalId' },
        @{ Field = 'SubscriptionId'; Value = "$grantSub`n"; Pattern = 'SubscriptionId' },
        @{ Field = 'ResourceGroup'; Value = "test-rg`n"; Pattern = 'ResourceGroup' },
        @{ Field = 'SiblingPrefixes'; Value = @("test/other/`n"); Pattern = 'prefix' },
        @{ Field = 'ResourceGroup'; Value = "rg'"; Pattern = 'ResourceGroup' })) {
    $bad = $grantArgs.Clone(); $bad[$case.Field] = $case.Value
    Assert-Throws { New-VLiteHaReaderStorageGrants @bad } $case.Pattern
}
foreach ($case in @(
        @{ Key = 'prefix'; Value = "test/x' OR 'a/"; Pattern = 'prefix' },
        @{ Key = 'prefix'; Value = 'test/../x/'; Pattern = 'prefix' },
        @{ Key = 'prefix'; Value = 'test/tenant'; Pattern = 'prefix' },
        @{ Key = 'auth'; Value = 'shared_key'; Pattern = 'managed_identity' },
        @{ Key = 'shared_key_file'; Value = '/run/key'; Pattern = 'shared' },
        @{ Key = 'container'; Value = 'test-coordination'; Pattern = 'distinct' },
        @{ Key = 'account'; Value = 'Test_Storage'; Pattern = 'account' },
        @{ Key = 'account'; Value = "teststorage`n"; Pattern = 'account' },
        @{ Key = 'container'; Value = "test-data`n"; Pattern = 'container' },
        @{ Key = 'prefix'; Value = "test/tenant/`n"; Pattern = 'prefix' })) {
    $bad = $grantArgs.Clone(); $bad.Target = $config.ArchiveTarget.Clone(); $bad.Target[$case.Key] = $case.Value
    Assert-Throws { New-VLiteHaReaderStorageGrants @bad } $case.Pattern
}
$noSiblings = $grantArgs.Clone(); $noSiblings.SiblingPrefixes = @()
Assert ((New-VLiteHaReaderStorageGrants @noSiblings).assignments.Count -eq 2) 'An explicit empty sibling inventory must be accepted.'

# Opt-in control projection GET (ITEM-008): a generated encrypted tenant reader
# reads exactly '<prefix>control/projection.json' from its approved control
# projection; no list, sibling path or write. Absent, output is unchanged.
$tenantClient = '00000000-0000-4000-8000-0000000000c1'
$tenantTarget = @{
    account = 'teststorage'; container = 'test-data'; coordination_container = 'test-coordination'
    prefix = 'tenants/contoso/'; auth = 'managed_identity'; client_id = $tenantClient
}
$projection = [ordered]@{
    account = 'teststorage'; auth = 'managed_identity'; client_id = $tenantClient
    container = 'test-reader-control'; coordination_container = 'test-reader-control-coordination'; prefix = 'tenants/contoso/'
}
$projArgs = @{
    SubscriptionId = $grantSub; ResourceGroup = 'test-rg'; Target = $tenantTarget
    PrincipalId = $grantPrincipal; SiblingPrefixes = @('tenants/other/', 'tenants/contoso-b/')
}
$baseJson = New-VLiteHaReaderStorageGrants @projArgs | ConvertTo-Json -Depth 10 -Compress
$withProj = New-VLiteHaReaderStorageGrants @projArgs -ControlProjection $projection
Assert (@($withProj.assignments).Count -eq 3) 'Control projection must add exactly one assignment.'
$withProjBase = [ordered]@{}
foreach ($key in $withProj.Keys) { $withProjBase[$key] = $withProj[$key] }
$withProjBase.assignments = @($withProj.assignments[0], $withProj.assignments[1])
Assert ((ConvertTo-Json $withProjBase -Depth 10 -Compress) -ceq $baseJson) 'Control projection changed the archive/pin grants or role.'
Assert-ReaderGrantStructure (New-VLiteHaReaderStorageGrants @projArgs) $grantSub $tenantTarget $grantPrincipal $projArgs.SiblingPrefixes
$controlGrant = $withProj.assignments[2]
$expectedControl = "((!(ActionMatches{'$blobs/read'} AND NOT SubOperationMatches{'Blob.List'})) OR " +
    "($containerName 'test-reader-control-coordination' AND @Resource[$($blobs):path] StringEquals 'tenants/contoso/control/projection.json')) AND " +
    "(!(ActionMatches{'$blobs/read'} AND SubOperationMatches{'Blob.List'}))"
Assert ((@($controlGrant.Keys) -join ',') -ceq 'name,roleDefinitionId,scope,principalId,principalType,conditionVersion,condition' -and
    $controlGrant.scope -ceq "$accountScope/test-reader-control-coordination" -and
    $controlGrant.roleDefinitionId -ceq "$roleIds/2a2b9908-6ea1-4ae2-8e65-a410df84e7d1" -and
    $controlGrant.principalId -ceq $grantPrincipal -and $controlGrant.principalType -ceq 'ServicePrincipal' -and
    $controlGrant.conditionVersion -ceq '2.0' -and $controlGrant.condition -ceq $expectedControl -and
    $controlGrant.name -cmatch '^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\z' -and
    $controlGrant.name -cnotin @($withProj.assignments[0].name, $withProj.assignments[1].name)) "Control projection grant drifted: $($controlGrant | ConvertTo-Json -Compress)"
Assert ($controlGrant.condition -cnotmatch 'write|add/action|delete|StringStartsWith|@Request') 'Control grant must not allow writes, prefix paths or lists.'
Assert ((ConvertTo-Json (New-VLiteHaReaderStorageGrants @projArgs -ControlProjection $projection) -Depth 10 -Compress) -ceq
    (ConvertTo-Json $withProj -Depth 10 -Compress)) 'Control projection grants must replay deterministically.'
$plainProjection = @{}
foreach ($key in $projection.Keys) { $plainProjection[$key] = $projection[$key] }
Assert ((ConvertTo-Json (New-VLiteHaReaderStorageGrants @projArgs -ControlProjection $plainProjection) -Depth 10 -Compress) -ceq
    (ConvertTo-Json $withProj -Depth 10 -Compress)) 'Control projection output must not depend on dictionary order.'
$fallback = [ordered]@{}
foreach ($key in $projection.Keys) { if ($key -cne 'coordination_container') { $fallback[$key] = $projection[$key] } }
$fallbackGrant = (New-VLiteHaReaderStorageGrants @projArgs -ControlProjection $fallback).assignments[2]
Assert ($fallbackGrant.scope -ceq "$accountScope/test-reader-control" -and
    $fallbackGrant.condition -ceq $expectedControl.Replace("'test-reader-control-coordination'", "'test-reader-control'") -and
    $fallbackGrant.name -cne $controlGrant.name) 'Without coordination_container the GET must bind the control container.'

# The built-in role is an explicit disposable-test exception, not a fallback
# on a shared container or a substitute for the qualification proof.
$trialArgs = $projArgs.Clone()
$trialArgs.SiblingPrefixes = @()
$trialArgs.Target = $tenantTarget.Clone()
$trialArgs.Target.coordination_container = 'ha-test-1234567890abcdef1234567890abcdef'
$trialScope = "$accountScope/$($trialArgs.Target.coordination_container)"
$strict = New-VLiteHaReaderStorageGrants @trialArgs -ControlProjection $projection
$trial = New-VLiteHaReaderStorageGrants @trialArgs -ControlProjection $projection -DisposableTestCoordinationScope $trialScope
$trialPin = $trial.assignments[0]
Assert ($trial.schema -ceq 'vlite-ha-reader-storage-test-grants/1' -and
    $trial.qualification -ceq 'disposable_test_only_container_management_unqualified' -and
    $trial.sibling_inventory -ceq 'operator_asserted_empty' -and
    $null -eq $trial.roleDefinition -and $trial.assignments.Count -eq 3) 'Test grants must not create a custom role or claim qualification.'
Assert ($trialPin.scope.Equals($trialScope, [StringComparison]::Ordinal) -and
    $trialPin.roleDefinitionId -ceq "$roleIds/ba92f5b4-2d11-453d-a403-e96b0029c9fe" -and
    $trialPin.name -cne $strict.assignments[0].name -and $trialPin.conditionVersion -ceq '2.0' -and
    $trialPin.principalId -ceq $grantPrincipal -and $trialPin.principalType -ceq 'ServicePrincipal') 'Expected the test contributor only on the named coordination container.'
Assert ($trialPin.condition.Equals("($($strict.assignments[0].condition)) AND (!(ActionMatches{'$blobs/move/action'}))", [StringComparison]::Ordinal)) `
    'The test condition must keep all pin and list constraints and refuse moves.'
Assert ((ConvertTo-Json $trial.assignments[1..2] -Depth 10 -Compress) -ceq
    (ConvertTo-Json $strict.assignments[1..2] -Depth 10 -Compress)) 'The trial must not change data or control reads.'
Assert ((New-VLiteHaReaderStorageGrants @trialArgs -ControlProjection $projection -DisposableTestCoordinationScope $trialScope).assignments[0].name -ceq
    $trialPin.name) 'The test assignment must be stable across replays.'
foreach ($wrong in @($null, '', (,$trialScope), $accountScope, "$accountScope/test-data", "$accountScope/test-reader-control",
        "$trialScope$([char]0xad)", "$trialScope`n", "$trialScope-other")) {
    Assert-Throws { New-VLiteHaReaderStorageGrants @trialArgs -ControlProjection $projection -DisposableTestCoordinationScope $wrong } 'DisposableTestCoordinationScope'
}
$shared = $trialArgs.Clone(); $shared.Target = $tenantTarget
Assert-Throws { New-VLiteHaReaderStorageGrants @shared -ControlProjection $projection -DisposableTestCoordinationScope "$accountScope/test-coordination" } 'DisposableTestCoordinationScope'
$shared = $trialArgs.Clone(); $shared.SiblingPrefixes = $projArgs.SiblingPrefixes
Assert-Throws { New-VLiteHaReaderStorageGrants @shared -ControlProjection $projection -DisposableTestCoordinationScope $trialScope } 'sibling'
Assert-Throws { New-VLiteHaReaderStorageGrants @trialArgs -DisposableTestCoordinationScope $trialScope } 'ControlProjection'
Assert ((New-VLiteHaReaderStorageGrants @trialArgs -ControlProjection $projection).roleDefinition.name -ceq $pinRole.name) `
    'A previous test call must not relax later grants.'
foreach ($case in @(
        @{ Edit = { param($p) $p.account = 'otherstorage' }; Pattern = 'account' },
        @{ Edit = { param($p) $p.account = "test$([char]0xad)storage" }; Pattern = 'account' },
        @{ Edit = { param($p) $p["pre$([char]0x200d)fix"] = 'invalid' }; Pattern = 'not a control projection field' },
        @{ Edit = { param($p) $p.auth = "managed$([char]0xad)_identity" }; Pattern = 'managed_identity' },
        @{ Edit = { param($p) $p.auth = 'shared_key' }; Pattern = 'managed_identity' },
        @{ Edit = { param($p) $p.client_id = '00000000-0000-4000-8000-0000000000c2' }; Pattern = 'client_id' },
        @{ Edit = { param($p) $p.client_id = $tenantClient.ToUpperInvariant() }; Pattern = 'client_id' },
        @{ Edit = { param($p) $p.client_id = "$tenantClient`n" }; Pattern = 'client_id' },
        @{ Edit = { param($p) $p.prefix = 'tenants/other/' }; Pattern = 'prefix' },
        @{ Edit = { param($p) $p.prefix = 'tenants/contoso-other/control/' }; Pattern = 'prefix' },
        @{ Edit = { param($p) $p.prefix = 'tenants/contoso/../control/' }; Pattern = 'prefix' },
        @{ Edit = { param($p) $p.prefix = "tenants/contoso/a'b/" }; Pattern = 'prefix' },
        @{ Edit = { param($p) $p.container = 'test-data' }; Pattern = 'overlap' },
        @{ Edit = { param($p) $p.container = 'test-coordination' }; Pattern = 'overlap' },
        @{ Edit = { param($p) $p.coordination_container = 'test-data' }; Pattern = 'overlap' },
        @{ Edit = { param($p) $p.coordination_container = 'test-coordination' }; Pattern = 'overlap' },
        @{ Edit = { param($p) $p.coordination_container = 'test-reader-control' }; Pattern = 'distinct' },
        @{ Edit = { param($p) $p.container = "test-reader-control`n" }; Pattern = 'container' },
        @{ Edit = { param($p) $p.container = "x' OR 'a" }; Pattern = 'container' },
        @{ Edit = { param($p) $p.coordination_container = $null }; Pattern = 'string' },
        @{ Edit = { param($p) $p.account = @('teststorage') }; Pattern = 'string' },
        @{ Edit = { param($p) $p.Remove('client_id') }; Pattern = 'client_id' },
        @{ Edit = { param($p) $p.Remove('container') }; Pattern = 'container' },
        @{ Edit = { param($p) $p.shared_key_file = '/run/key' }; Pattern = 'not a control projection field' },
        @{ Edit = { param($p) $p.endpoint = 'http://127.0.0.1:10000' }; Pattern = 'not a control projection field' },
        @{ Edit = { param($p) $p.Remove('account'); $p.Account = 'teststorage' }; Pattern = 'not a control projection field' })) {
    $bad = [ordered]@{}
    foreach ($key in $projection.Keys) { $bad[$key] = $projection[$key] }
    & $case.Edit $bad
    Assert-Throws { New-VLiteHaReaderStorageGrants @projArgs -ControlProjection $bad } $case.Pattern
}
$caseKeys = [Collections.Generic.Dictionary[object, object]]::new()
foreach ($key in $projection.Keys) { $caseKeys[$key] = $projection[$key] }
$caseKeys[1] = 'x'
Assert-Throws { New-VLiteHaReaderStorageGrants @projArgs -ControlProjection $caseKeys } 'not a control projection field'
foreach ($badProjection in @($null, 'tenants/contoso/', @($projection))) {
    Assert-Throws { New-VLiteHaReaderStorageGrants @projArgs -ControlProjection $badProjection } 'ControlProjection must be a dictionary'
}
foreach ($case in @(
        @{ Key = 'prefix'; Value = 'test/tenant/'; Pattern = 'tenants/' },
        @{ Key = 'prefix'; Value = 'tenants/'; Pattern = 'prefix' },
        @{ Key = 'prefix'; Value = 'tenants/bad.name/'; Pattern = 'tenants/' },
        @{ Key = 'client_id'; Value = 'test-reader-client'; Pattern = 'client_id' })) {
    $bad = $projArgs.Clone(); $bad.Target = $tenantTarget.Clone(); $bad.Target[$case.Key] = $case.Value
    $badProj = [ordered]@{}
    foreach ($key in $projection.Keys) { $badProj[$key] = $projection[$key] }
    $badProj[$case.Key] = $case.Value
    Assert-Throws { New-VLiteHaReaderStorageGrants @bad -ControlProjection $badProj } $case.Pattern
}
$nested = $projArgs.Clone(); $nested.SiblingPrefixes = @('tenants/contoso/x/')
Assert-Throws { New-VLiteHaReaderStorageGrants @nested -ControlProjection $projection } 'nest'
$bad = $projArgs.Clone(); $bad.Target = $tenantTarget.Clone(); $bad.Target.auth = @('managed_identity')
Assert-Throws { New-VLiteHaReaderStorageGrants @bad -ControlProjection $projection } 'Target.auth'
# The historical pre-ITEM-008 target (non-GUID client_id, non-tenants prefix)
# is still accepted unchanged when no projection is requested.
Assert ((New-VLiteHaReaderStorageGrants @grantArgs | ConvertTo-Json -Depth 10 -Compress) -ceq
    ($grants | ConvertTo-Json -Depth 10 -Compress)) 'Grants without a control projection drifted.'

$templates = @{}
foreach ($role in @('Gateway', 'Writer', 'Reader')) {
    $templates[$role] = & "New-VLiteHa${role}Template" $config $environmentId (New-TestSecrets $role) 'g7-test'
}
$gateway = $templates.Gateway
$writer = $templates.Writer
$reader = $templates.Reader
Assert ($gateway.properties.template.scale.minReplicas -ge 2 -and
    $gateway.properties.template.scale.maxReplicas -eq $gatewayConfig.max_replicas) 'Gateway scale/config mismatch.'
Assert ($gateway.properties.template.volumes.Count -eq 1 -and
    $gateway.properties.template.volumes[0].storageType -ceq 'Secret') 'Gateway has a data volume.'
Assert ($gateway.properties.configuration.ingress.external -and
    -not $gateway.properties.configuration.ingress.allowInsecure) 'Gateway ingress is not HTTPS-only external.'
Assert (($gateway.properties.template.containers[0].args -join ' ') -ceq
    'gateway --config /run/vlite/gateway.json') 'Gateway invocation changed.'
Assert ($writer.properties.template.scale.minReplicas -eq 1 -and
    $writer.properties.template.scale.maxReplicas -eq 1 -and
    $writer.properties.template.scale.rules.Count -eq 0) 'Writer can scale out.'
Assert ($writer.properties.template.containers[0].args -notcontains '--create-if-missing') 'Restart initializes a database.'
Assert (($writer.properties.template.containers[0].args -join ' ') -match '--durability full') 'Writer lost full durability.'
foreach ($flag in @('--authority-target-file', '--archive-policy-file')) {
    Assert (@($writer.properties.template.containers[0].args | Where-Object { $_ -ceq $flag }).Count -eq 1) "Writer needs exactly one $flag."
}
Assert (($writer.properties.template.containers[0].args -join ' ') -match
    '--authority-target-file /run/vlite/archive-target.json --archive-policy-file /run/vlite/archive-policy.json') 'Writer archive arguments missing.'
$writerPolicy = New-VLiteHaWriterArchivePolicy $config
Assert ($writerPolicy.target.client_id -ceq $config.ArchiveTarget.client_id) 'Writer policy lost identity.'
Assert-VLiteHaConfigDocument -Json @($writer.properties.configuration.secrets |
    Where-Object { $_.name -ceq 'archive-policy-g7' })[0].value `
    -Expected $writerPolicy -Label 'Mounted writer policy'
$wrongPolicySecrets = New-TestSecrets 'Writer'
$wrongPolicy = New-VLiteHaWriterArchivePolicy $config
$wrongPolicy.target.client_id = 'wrong-writer-client'
$wrongPolicySecrets['archive-policy-g7'] = $wrongPolicy | ConvertTo-Json -Depth 30 -Compress
Assert-Throws {
    New-VLiteHaWriterTemplate $config $environmentId $wrongPolicySecrets 'g7-test'
} 'must match the validated Config value'
foreach ($case in @(
    @('WriterBackupIntervalSecs', 299), @('WriterBackupKeepSets', 2),
    @('WriterBackupKeepDays', 29), @('WriterBackupOrphanGraceHours', 0),
    @('WriterBackupDrillEvery', 101), @('WriterArchiveIntervalSecs', 59),
    @('WriterBackupIntervalSecs', 604801), @('WriterBackupKeepSets', 1001),
    @('WriterBackupKeepDays', 3651), @('WriterBackupOrphanGraceHours', 721),
    @('WriterBackupDrillEvery', -1), @('WriterArchiveIntervalSecs', 86401)
)) {
    $invalidPolicy = $config.Clone(); $invalidPolicy[$case[0]] = $case[1]
    Assert-Throws { New-VLiteHaWriterArchivePolicy $invalidPolicy } 'must be an integer'
}
Assert (@($writer.properties.template.volumes | Where-Object {
    $_.storageType -ceq 'AzureFile' -and $_.storageName -ceq $config.WriterStorageName
}).Count -eq 1) 'Writer share binding missing.'
$init = $config.Clone(); $init.InitializeTenant = $true; $init.Dimensions = 8; $init.CreateFormat = 4
$initWriter = New-VLiteHaWriterTemplate $init $environmentId (New-TestSecrets 'Writer' $init) 'g7-init'
Assert (($initWriter.properties.template.containers[0].args -join ' ') -match
    '--create-if-missing 8 --create-format 4$') 'Explicit initialization flags missing.'
$format3 = $init.Clone(); $format3.CreateFormat = 3
Assert-Throws { New-VLiteHaWriterTemplate $format3 $environmentId (New-TestSecrets 'Writer' $format3) 'g7-init' } 'CreateFormat'
Assert (@($reader.properties.template.volumes | Where-Object { $_.storageType -ceq 'EmptyDir' }).Count -eq 1) 'Reader scratch is not private EmptyDir.'
Assert (($reader | ConvertTo-Json -Depth 30) -notmatch 'AzureFile|test-ha-storage|test-ha-share') 'Reader can mount writer storage.'
$readerArgs = $reader.properties.template.containers[0].args -join ' '
Assert ($reader.properties.template.containers[0].args[0] -ceq '/data/reader-a/database.vlite') 'Reader positional path is not slot A.'
Assert ($readerArgs -match '--reader-apply-file /run/vlite/reader.json$') 'Reader apply contract missing.'
Assert ($readerArgs -notmatch '--(create|durability|group-commit|admin|grpc|ann-snapshot)') 'Reader has prohibited flags.'
# The Rust reader inputs resolve this shared fixture (R-WAUTH-READER-ADOPTION); it must stay the generated layout.
$readerFixture = Get-Content -Raw -LiteralPath (Join-Path $repo 'tests/fixtures/ha/reader-template-g7.json') |
    ConvertFrom-Json -AsHashtable
$readerContainer = $reader.properties.template.containers[0]
function ConvertTo-SortedJson($Value) {
    if ($null -eq $Value) { return 'null' }
    if ($Value -is [System.Collections.IDictionary]) {
        $keys = @($Value.Keys | Sort-Object -CaseSensitive)
        return '{' + (@($keys | ForEach-Object { (ConvertTo-Json -InputObject ([string]$_) -Compress) + ':' + (ConvertTo-SortedJson $Value[$_]) }) -join ',') + '}'
    }
    if ($Value -is [System.Management.Automation.PSCustomObject]) {
        $table = [ordered]@{}; foreach ($p in $Value.PSObject.Properties) { $table[$p.Name] = $p.Value }
        return ConvertTo-SortedJson $table
    }
    if ($Value -is [string]) { return ConvertTo-Json -InputObject $Value -Compress }
    if ($Value -is [System.Collections.IEnumerable]) {
        return '[' + (@($Value | ForEach-Object { ConvertTo-SortedJson $_ }) -join ',') + ']'
    }
    return ConvertTo-Json -InputObject $Value -Compress
}
# -ceq ignores U+00AD/U+200D; the fixture gate must compare ordinally.
function Test-ReaderFixture($Fixture) {
    foreach ($pair in @(
        @('volumes', $reader.properties.template.volumes), @('volumeMounts', $readerContainer.volumeMounts),
        @('args', $readerContainer.args), @('env', $readerContainer.env),
        @('secrets', @($reader.properties.configuration.secrets.name))
    )) {
        $actual = ConvertTo-SortedJson @($pair[1])
        $expected = ConvertTo-SortedJson @($Fixture[$pair[0]])
        if (-not [string]::Equals($actual, $expected, [StringComparison]::Ordinal)) {
            return "Reader $($pair[0]) differs from tests/fixtures/ha/reader-template-g7.json: $actual"
        }
    }
    if (-not ([string]::Equals($reader.name, $Fixture.app_name, [StringComparison]::Ordinal) -and
        [string]::Equals($config.DeploymentId, $Fixture.deployment_id, [StringComparison]::Ordinal))) {
        return 'Reader fixture binding differs.'
    }
    return $null
}
$fixtureFailure = Test-ReaderFixture $readerFixture
Assert ($null -eq $fixtureFailure) "$fixtureFailure"
foreach ($mark in @([char]0x00AD, [char]0x200D)) {
    $tampered = $readerFixture.Clone(); $names = @($readerFixture.secrets); $names[-1] = $names[-1] + $mark
    $tampered.secrets = $names
    Assert ((Test-ReaderFixture $tampered) -clike 'Reader secrets differs*') "Fixture gate accepts U+$(([int]$mark).ToString('X4')) in a secret name."
    $tampered = $readerFixture.Clone(); $tampered.app_name = $readerFixture.app_name + $mark
    Assert ((Test-ReaderFixture $tampered) -ceq 'Reader fixture binding differs.') "Fixture gate accepts U+$(([int]$mark).ToString('X4')) in the app name."
}
foreach ($role in @('Gateway', 'Writer', 'Reader')) {
    $template = $templates[$role]
    $props = $template.properties
    Assert ($props.configuration.activeRevisionsMode -ceq 'Single') "$role is not Single revision mode."
    Assert ($props.configuration.ingress.stickySessions.affinity -ceq 'none') "$role uses sticky sessions."
    Assert ($props.configuration.ingress.additionalPortMappings.Count -eq 0) "$role exposes extra ports."
    Assert ($props.configuration.ingress.transport -ceq 'http' -and
        $props.configuration.ingress.targetPort -eq 8080) "$role ingress protocol differs."
    if ($role -ne 'Gateway') { Assert (-not $props.configuration.ingress.external) 'Backend is public.' }
    Assert ($template.tags.vliteHaRole -ceq $role.ToLowerInvariant() -and
        $template.tags.vliteHaDeployment -ceq $config.DeploymentId -and
        $template.tags.vliteHaProduction -ceq 'false') "$role ownership/evaluation tags missing."
    Assert ($props.template.terminationGracePeriodSeconds -eq $config["${role}TerminationGracePeriodSeconds"]) "$role grace ignored."
    $envPairs = @($props.template.containers[0].env | ForEach-Object {
        Assert ((@($_.Keys | Sort-Object -CaseSensitive) -join ',') -ceq 'name,value') "$role env must be plain name/value entries."
        "$($_.name)=$($_.value)"
    }) -join ';'
    $expectedEnv = "VLITE_HA_PROJECTION_DEPLOYMENT_ID=$($config.DeploymentId);VLITE_HA_PROJECTION_APP_NAME=$($config["${role}Name"]);" +
        "VLITE_HA_PROJECTION_ROLE=$($role.ToLowerInvariant());VLITE_HA_PROJECTION_GENERATION=7"
    Assert ($envPairs -ceq $expectedEnv) "$role env must be exactly the non-secret projection-witness binding; got $envPairs."
    Assert (($template | ConvertTo-Json -Depth 30) -notmatch 'admin-token|VLITE_ADMIN_DIR|VLITE_AUTH_TOKEN') "$role contains admin credentials."
    $projection = @($props.template.volumes | Where-Object { $_.name -ceq 'vlite-config' })[0]
    $expectedPaths = @{
        'verify-g7' = 'public-keys.json'; 'control-target-g7' = 'control-target.json'
    }
    if ($role -eq 'Gateway') {
        $expectedPaths['gw-seed-g7'] = 'signing-key'
        $expectedPaths['gateway-config-g7'] = 'gateway.json'
    } else {
        $expectedPaths['backend-trust-g7'] = 'trust.json'
        if ($role -eq 'Writer') {
            $expectedPaths['archive-target-g7'] = 'archive-target.json'
            $expectedPaths['archive-policy-g7'] = 'archive-policy.json'
        } elseif ($role -eq 'Reader') {
            $expectedPaths['archive-target-g7'] = 'archive-target.json'
            $expectedPaths['reader-config-g7'] = 'reader.json'
        }
    }
    # W-AUTH: a backend's startup token is an app secret its own vlite-token volume projects, never vlite-config.
    $allowedSecrets = @{} + $expectedPaths
    $tokenSecrets = 0
    if ($role -ne 'Gateway') { $allowedSecrets['backend-token-g7'] = 'backend.token'; $tokenSecrets = 1 }
    Assert-Keys $allowedSecrets @($props.configuration.secrets.name) "$role role-specific secret allowlist"
    Assert ($projection.secrets.Count -eq $props.configuration.secrets.Count - $tokenSecrets) "$role projects all/unmatched secrets."
    foreach ($item in $projection.secrets) {
        Assert-Keys $item @('secretRef', 'path') "$role secret projection"
        Assert (@($props.configuration.secrets | Where-Object { $_.name -ceq $item.secretRef }).Count -eq 1) 'Unknown secretRef.'
        Assert ($item.secretRef -match '-g7$' -and $item.path -notmatch '[/\\]') 'Projection generation/path changed.'
        Assert ($item.path -ceq $expectedPaths[$item.secretRef]) "$role secret maps to the wrong file."
    }
    $probes = $props.template.containers[0].probes
    foreach ($type in @('Startup', 'Readiness', 'Liveness')) {
        $probe = @($probes | Where-Object { $_.type -ceq $type })
        $path = if ($type -eq 'Liveness') { '/health' } else { '/ready' }
        Assert ($probe.Count -eq 1 -and $probe[0].httpGet.path -ceq $path -and
            $probe[0].httpGet.port -eq 8080 -and $probe[0].successThreshold -eq 1) "$role $type probe differs."
    }
}
Assert ($gateway.properties.template.scale.rules[0].http.metadata.concurrentRequests -ceq '5') 'Gateway HTTP scaling missing.'
Assert ($reader.properties.template.scale.maxReplicas -eq 3 -and
    $reader.properties.template.scale.rules[0].http.metadata.concurrentRequests -ceq '5') 'Reader scaling missing.'

$refusals = @(
    @{ Key = 'EnableHa'; Value = $false; Error = 'opt-in' },
    @{ Key = 'Image'; Value = 'example.invalid/vlite:latest'; Error = 'sha256' },
    @{ Key = 'GatewayMinReplicas'; Value = 1; Error = 'replicas' },
    @{ Key = 'GatewayMaxReplicas'; Value = 1; Error = 'replicas' },
    @{ Key = 'GatewayMaxReplicas'; Value = 1001; Error = 'replicas' },
    @{ Key = 'GatewayTerminationGracePeriodSeconds'; Value = 3; Error = 'must exceed' },
    @{ Key = 'WriterTerminationGracePeriodSeconds'; Value = 3; Error = 'must exceed' },
    @{ Key = 'ReaderTerminationGracePeriodSeconds'; Value = 3; Error = 'must exceed' },
    @{ Key = 'WriterStopBudgetMs'; Value = 3000; Error = 'also cover' },
    @{ Key = 'PollIntervalMs'; Value = 5000; Error = 'below SCtlMs' },
    @{ Key = 'PollIntervalMs'; Value = 0; Error = 'positive integer' },
    @{ Key = 'ReaderPollIntervalMs'; Value = 5000; Error = 'below Config.SCtlMs' },
    @{ Key = 'AllowUnqualifiedWriterStorage'; Value = $false; Error = 'unqualified' },
    @{ Key = 'Rotate'; Value = $true; Error = 'Automatic rotation is unsupported' },
    @{ Key = 'ReadRouting'; Value = 'readers'; Error = 'writer_only' },
    @{ Key = 'Dimensions'; Value = 8; Error = 'require explicit' },
    @{ Key = 'ReaderSharedKeyFile'; Value = 'secret'; Error = 'managed identity' }
)
foreach ($key in @('Environment', 'GatewayName', 'WriterName', 'ReaderName', 'ShareName', 'WriterStorageName')) {
    foreach ($name in $rustSingletons) {
        $refusals += @{ Key = $key; Value = $name; Error = 'singleton' }
    }
}
foreach ($key in @('GatewayMaxReplicas', 'ReaderMaxReplicas', 'SafetyMarginMs', 'SkewMs',
    'GatewayStartupBudgetSeconds', 'WriterStopBudgetMs')) {
    $refusals += @{ Key = $key; Remove = $true; Error = 'required|Required' }
}
# Missing or widened archive authority (a caller-named tenant/operation) refuses before Azure.
$refusals += @{ Key = 'ArchiveAuthority'; Remove = $true; Error = 'secret_materialization_archive_unverified' }
foreach ($extra in @('OperationId', 'TenantId', 'DeploymentId')) {
    $widened = @{} + $archive.Authority; $widened[$extra] = 'b' * 32
    $refusals += @{ Key = 'ArchiveAuthority'; Value = $widened; Error = 'secret_materialization_archive_unverified' }
}
$refusals += @{ Key = 'ArchiveAuthority'; Value = 'not-a-table'; Error = 'secret_materialization_archive_unverified' }
foreach ($case in $refusals) {
    $candidate = $config.Clone()
    if ($case.ContainsKey('Remove')) { $candidate.Remove($case.Key) } else { $candidate[$case.Key] = $case.Value }
    $script:calls.Clear()
    Assert-Throws { Invoke-VLiteHaDeployment $candidate } $case.Error
    Assert ($script:calls.Count -eq 0) "Azure contacted before parameter refusal: $($case.Key)"
}
$format3 = $config.Clone(); $format3.InitializeTenant = $true; $format3.Dimensions = 8; $format3.CreateFormat = 3
$script:calls.Clear()
Assert-Throws { Invoke-VLiteHaDeployment $format3 } 'CreateFormat'
Assert ($script:calls.Count -eq 0) 'Azure contacted before create-format refusal.'
Assert-Throws { & (Join-Path $PSScriptRoot 'deploy.ps1') -Config $config } 'opt-in'
$badSecrets = New-TestSecrets 'Gateway'
$badGateway = $gatewayConfig.Clone(); $badGateway.max_replicas = 5
$badSecrets['gateway-config-g7'] = $badGateway | ConvertTo-Json -Depth 30
Assert-Throws { New-VLiteHaGatewayTemplate $config $environmentId $badSecrets 'g7-test' } 'must match'
$badSecrets = New-TestSecrets 'Gateway'; $badSecrets['admin-token'] = 'TEST-ONLY-ADMIN'
Assert-Throws { New-VLiteHaGatewayTemplate $config $environmentId $badSecrets 'g7-test' } 'extra secrets'
$disabled = $config.Clone(); $disabled.EnableReaders = $false
Assert-Throws { New-VLiteHaReaderTemplate $disabled $environmentId (New-TestSecrets 'Reader') 'g7-test' } 'EnableReaders'
$policySecrets = New-TestSecrets 'Gateway'
Assert-Throws { New-VLiteHaGatewayTemplate $disabled $environmentId $policySecrets 'g7-test' -ReaderOnlyQualification } 'requires a gateway with readers'
Assert-Throws { New-VLiteHaGatewayTemplate $config $environmentId $policySecrets 'g7-test' -ReaderOnlyQualification } 'exactly the generated runtime fields'
$strictGateway = New-VLiteHaGatewayConfig $config -ReaderOnlyQualification
$policySecrets['gateway-config-g7'] = $strictGateway | ConvertTo-Json -Depth 30
Assert-Throws { New-VLiteHaGatewayTemplate $config $environmentId $policySecrets 'g7-test' } 'exactly the generated runtime fields'
foreach ($policy in @('normal', $null, "reader_only_qualifica$([char]0x200d)tion")) {
    $strictGateway.read_policy = $policy
    $policySecrets['gateway-config-g7'] = $strictGateway | ConvertTo-Json -Depth 30
    Assert-Throws { New-VLiteHaGatewayTemplate $config $environmentId $policySecrets 'g7-test' -ReaderOnlyQualification } 'read_policy must match'
}
$isolatedReaderSecrets = New-TestSecrets 'Reader' $config -IsolatedPins
$isolatedReader = New-VLiteHaReaderTemplate $config $environmentId $isolatedReaderSecrets 'g7-isolated' -IsolatedReaderPins
$isolatedProjection = ConvertFrom-Json -InputObject $isolatedReaderSecrets['reader-config-g7'] -AsHashtable
Assert ($isolatedProjection.isolated_pins -ceq $true -and $isolatedReader.name -ceq 'test-reader') `
    'Isolated reader pin projection was not validated and rendered.'
Assert-Throws {
    New-VLiteHaAppTemplate -Config $config -EnvironmentId $environmentId -Secrets (New-TestSecrets 'Writer') `
        -Revision 'g7-test' -Role Writer -IsolatedReaderPins
} 'only for the Reader role'

# Control worker ACA Job (design-tenant-provisioning ITEM-022, TEST-014): offline
# render only. One manual, never-retried replica runs the worker verb once as a
# dedicated identity with only its control-target projection; deploy.ps1 never
# renders or applies it and the qualification gate still refuses.
$workerConfig = $config.Clone()
$workerConfig.WorkerJobName = 'test-worker'
$workerConfig.WorkerIdentityId = "$groupId/providers/Microsoft.ManagedIdentity/userAssignedIdentities/test-worker"
$workerConfig.WorkerCpu = 0.25
$workerConfig.WorkerMemory = '0.5Gi'
# Worker client IDs are Entra GUIDs; the shared fixture's placeholder IDs are
# not, so the worker fixture carries GUID-valued control/archive client IDs.
$controlClient = '00000000-0000-4000-8000-0000000000c1'
$archiveClient = '00000000-0000-4000-8000-0000000000c2'
$workerClient = '00000000-0000-4000-8000-0000000000c3'
$workerConfig.ControlTarget = $config.ControlTarget.Clone(); $workerConfig.ControlTarget.client_id = $controlClient
$workerConfig.ArchiveTarget = $config.ArchiveTarget.Clone(); $workerConfig.ArchiveTarget.client_id = $archiveClient
function New-WorkerSecrets([hashtable]$Change = @{}) {
    $target = $workerConfig.ControlTarget.Clone()
    $target.client_id = $workerClient
    foreach ($key in $Change.Keys) { $target[$key] = $Change[$key] }
    @{ 'control-target-g7' = ($target | ConvertTo-Json -Compress) }
}
$job = New-VLiteHaWorkerJobTemplate $workerConfig $environmentId (New-WorkerSecrets)
$jobProps = $job.properties
$jobConfig = $jobProps.configuration
Assert-Keys $job @('name', 'location', 'tags', 'identity', 'properties') 'Worker Job'
Assert-Keys $jobProps @('environmentId', 'workloadProfileName', 'configuration', 'template') 'Worker Job properties'
Assert-Keys $jobConfig @('triggerType', 'replicaTimeout', 'replicaRetryLimit', 'manualTriggerConfig', 'secrets') 'Worker Job configuration'
Assert-Keys $jobConfig.manualTriggerConfig @('parallelism', 'replicaCompletionCount') 'Worker manual trigger'
Assert ($job.name -ceq 'test-worker' -and $jobProps.environmentId -ceq $environmentId -and
    $jobProps.workloadProfileName -ceq 'Consumption') 'Worker Job name/environment differs.'
Assert ($jobConfig.triggerType -ceq 'Manual' -and $jobConfig.manualTriggerConfig.parallelism -eq 1 -and
    $jobConfig.manualTriggerConfig.replicaCompletionCount -eq 1 -and
    $jobConfig.replicaRetryLimit -eq 0) 'Worker Job must be one manual replica that is never retried.'
Assert ($jobConfig.replicaTimeout -eq 1800) 'Worker replica timeout default differs.'
Assert ($job.tags.vliteHaRole -ceq 'worker' -and $job.tags.vliteHaDeployment -ceq $config.DeploymentId -and
    $job.tags.vliteHaProduction -ceq 'false' -and
    $job.tags.vliteHaStorage -ceq $templates.Writer.tags.vliteHaStorage -and
    $job.tags.vliteHaStorage -ceq 'unqualified-azure-files') 'Worker ownership/evaluation tags missing.'
$jobIdentities = @($job.identity.userAssignedIdentities.Keys)
Assert ($job.identity.type -ceq 'UserAssigned' -and $jobIdentities.Count -eq 1 -and
    $jobIdentities[0] -ceq $workerConfig.WorkerIdentityId) 'Worker Job must run as exactly its own identity.'
foreach ($role in @('Gateway', 'Writer', 'Reader')) {
    Assert (@($templates[$role].identity.userAssignedIdentities.Keys) -notcontains
        $workerConfig.WorkerIdentityId) "$role holds the worker identity."
    $shared = $workerConfig.Clone(); $shared.WorkerIdentityId = $config["${role}IdentityId"].ToUpperInvariant()
    Assert-Throws { New-VLiteHaWorkerJobTemplate $shared $environmentId (New-WorkerSecrets) } 'no serving role'
}
$jobContainers = @($jobProps.template.containers)
$jobContainer = $jobContainers[0]
Assert ($jobContainers.Count -eq 1 -and $jobContainer.image -ceq $config.Image -and
    ($jobContainer.command -join ' ') -ceq '/usr/local/bin/vlite-server') 'Worker image/command differs.'
Assert (($jobContainer.args -join ' ') -ceq
    ('tenant-deployment work --target-file /run/vlite/control-target.json --object control.json --admin-dir /data ' +
    '--aca-job /subscriptions/test-sub/resourceGroups/test-rg/providers/Microsoft.App/jobs/test-worker')) 'Worker invocation changed.'
Assert ($jobContainer.env.Count -eq 0 -and -not $jobContainer.ContainsKey('probes')) 'Worker has environment variables or serving probes.'
Assert ($jobContainer.resources.cpu -eq 0.25 -and $jobContainer.resources.memory -ceq '0.5Gi') 'Worker resources differ.'
$adminSource = Get-Content -Raw -LiteralPath (Get-RustSource @('src', 'server', 'tenant_provisioning', 'admin.rs'))
Assert ($adminSource.Contains('| work [--operation <id>] [--aca-job <job resource id>] |') -and
    $adminSource.Contains('--target-file <file> --object <name> --admin-dir <dir>')) 'Worker Job invokes a CLI the server does not parse.'
Assert ((@($jobConfig.secrets.name) -join ',') -ceq 'control-target-g7') 'Worker secret allowlist differs.'
$jobVolumes = @($jobProps.template.volumes)
$jobProjection = @($jobVolumes | Where-Object { $_.storageType -ceq 'Secret' })
Assert ($jobVolumes.Count -eq 2 -and $jobProjection.Count -eq 1 -and $jobProjection[0].secrets.Count -eq 1 -and
    $jobProjection[0].secrets[0].secretRef -ceq 'control-target-g7' -and
    $jobProjection[0].secrets[0].path -ceq 'control-target.json') 'Worker projects more than its control target.'
Assert (@($jobVolumes | Where-Object { $_.storageType -ceq 'EmptyDir' -and $_.name -ceq 'vlite-data' }).Count -eq 1 -and
    (@($jobContainer.volumeMounts | ForEach-Object { "$($_.volumeName)=$($_.mountPath)" }) -join ',') -ceq
    'vlite-config=/run/vlite,vlite-data=/data') 'Worker admin directory is not the private EmptyDir.'
Assert (($job | ConvertTo-Json -Depth 30) -notmatch
    'AzureFile|admin-token|VLITE_ADMIN_DIR|VLITE_AUTH_TOKEN|shared_key|gw-seed|trust|archive|ingress') 'Worker Job carries serving or admin material.'
$extra = New-WorkerSecrets; $extra['admin-token'] = 'TEST-ONLY-ADMIN'
Assert-Throws { New-VLiteHaWorkerJobTemplate $workerConfig $environmentId $extra } 'extra secrets'
Assert-Throws {
    New-VLiteHaWorkerJobTemplate $workerConfig $environmentId @{ 'control-target-g6' = (New-WorkerSecrets)['control-target-g7'] }
} 'only the control-target-g7'
Assert-Throws { New-VLiteHaWorkerJobTemplate $workerConfig $environmentId @{ 'control-target-g7' = '{"account":' } } 'valid JSON'
foreach ($change in @(
    @{ shared_key_file = '/run/vlite/shared-key' }, @{ connection_string = 'TEST-ONLY' }, @{ auth = 'shared_key' },
    @{ client_id = '' }, @{ client_id = 'not-a-guid' }, @{ client_id = $workerClient.ToUpperInvariant() },
    @{ client_id = "$workerClient " }, @{ client_id = "{$workerClient}" }, @{ client_id = "$workerClient`n" },
    @{ client_id = $controlClient }, @{ client_id = $controlClient.ToUpperInvariant() },
    @{ client_id = $archiveClient }, @{ client_id = $archiveClient.ToUpperInvariant() },
    @{ account = 'otherstorage' }, @{ prefix = 'test/other/' }, @{ container = 'test-data' }
)) {
    Assert-Throws { New-VLiteHaWorkerJobTemplate $workerConfig $environmentId (New-WorkerSecrets $change) } 'bound to the worker identity'
}
# Case-variant control/archive IDs are refused even when the config holds the
# uppercase spelling, and an absent ArchiveTarget still renders.
$upperClients = $workerConfig.Clone()
$upperClients.ControlTarget = $workerConfig.ControlTarget.Clone(); $upperClients.ControlTarget.client_id = $controlClient.ToUpperInvariant()
$upperClients.ArchiveTarget = $workerConfig.ArchiveTarget.Clone(); $upperClients.ArchiveTarget.client_id = $archiveClient.ToUpperInvariant()
foreach ($client in @($controlClient, $archiveClient)) {
    $target = $upperClients.ControlTarget.Clone(); $target.client_id = $client
    Assert-Throws {
        New-VLiteHaWorkerJobTemplate $upperClients $environmentId @{ 'control-target-g7' = ($target | ConvertTo-Json -Compress) }
    } 'bound to the worker identity'
}
$noArchive = $workerConfig.Clone(); $noArchive.Remove('ArchiveTarget')
Assert ((New-VLiteHaWorkerJobTemplate $noArchive $environmentId (New-WorkerSecrets @{ client_id = $archiveClient })).name -ceq 'test-worker') 'Worker Job without ArchiveTarget refused a distinct client ID.'
# The emitted secret is the validated object: a duplicate JSON key cannot
# smuggle a value past the checks.
$emitted = ConvertFrom-Json -InputObject $jobConfig.secrets[0].value -AsHashtable
Assert-Keys $emitted $script:VLiteHaBlobTargetFields 'Worker projection'
Assert ($emitted.client_id -ceq $workerClient -and $emitted.prefix -ceq $workerConfig.ControlTarget.prefix) 'Worker projection lost its validated values.'
$duplicate = (New-WorkerSecrets)['control-target-g7'] -replace '^\{', "{`"client_id`":`"$controlClient`","
$dupJob = New-VLiteHaWorkerJobTemplate $workerConfig $environmentId @{ 'control-target-g7' = $duplicate }
Assert (-not $dupJob.properties.configuration.secrets[0].value.Contains($controlClient) -and
    $dupJob.properties.configuration.secrets[0].value.Contains($workerClient)) 'Worker projection re-emitted unvalidated duplicate-key JSON.'
foreach ($case in @(
    @('WorkerJobName', 'test-gateway', 'must differ'), @('WorkerJobName', 'test-ha-env', 'must differ'),
    @('WorkerJobName', 'Test_Worker', 'lowercase ACA name'), @('WorkerJobName', 'vlite-app', 'lowercase ACA name'),
    @('WorkerJobName', "test-worker`n", 'lowercase ACA name'),
    @('WorkerIdentityId', "$($workerConfig.WorkerIdentityId)`n", 'user-assigned managed identity'),
    @('WorkerIdentityId', 'test-worker', 'user-assigned managed identity'),
    @('WorkerCpu', 3, 'WorkerCpu'), @('WorkerMemory', '1Gi', 'WorkerMemory'),
    @('WorkerReplicaTimeoutSeconds', 299, 'integer'), @('WorkerReplicaTimeoutSeconds', 14401, 'integer'),
    @('ControlTarget', 'test-control', 'Config.ControlTarget')
)) {
    $bad = $workerConfig.Clone(); $bad[$case[0]] = $case[1]
    Assert-Throws { New-VLiteHaWorkerJobTemplate $bad $environmentId (New-WorkerSecrets) } $case[2]
}
foreach ($key in @('WorkerJobName', 'WorkerIdentityId', 'WorkerCpu', 'WorkerMemory')) {
    $bad = $workerConfig.Clone(); $bad.Remove($key)
    Assert-Throws { New-VLiteHaWorkerJobTemplate $bad $environmentId (New-WorkerSecrets) } 'is required'
}
# The rendered --aca-job must satisfy the server's exact grammar.
$longGroup = $workerConfig.Clone(); $longGroup.ResourceGroup = 'r' * 91
Assert-Throws {
    New-VLiteHaWorkerJobTemplate $longGroup "/subscriptions/test-sub/resourceGroups/$('r' * 91)/providers/Microsoft.App/managedEnvironments/test-ha-env" (New-WorkerSecrets)
} 'worker Job resource ID'
$timed = $workerConfig.Clone(); $timed.WorkerReplicaTimeoutSeconds = 600
Assert ((New-VLiteHaWorkerJobTemplate $timed $environmentId (New-WorkerSecrets)).properties.configuration.replicaTimeout -eq 600) 'Worker replica timeout ignored.'
Assert-Throws {
    New-VLiteHaWorkerJobTemplate $workerConfig ($environmentId -replace 'test-ha-env$', 'other-env') (New-WorkerSecrets)
} 'EnvironmentId'
$deploySource = Get-Content -Raw -LiteralPath (Join-Path $PSScriptRoot 'deploy.ps1')
Assert ($deploySource -notmatch 'New-VLiteHaWorkerJobTemplate|WorkerJobName|WorkerIdentityId|containerapp job|Microsoft\.App/jobs') 'deploy.ps1 must not render or apply the worker Job.'
$templatesSource = Get-Content -Raw -LiteralPath (Join-Path $PSScriptRoot 'templates.ps1')
$fieldListLiteral = "'coordination_container',\s*'prefix',\s*'auth',\s*'client_id'"
Assert ($deploySource -notmatch $fieldListLiteral -and
    [regex]::Matches($templatesSource, $fieldListLiteral).Count -eq 1) 'Blob target field list must be defined once ($script:VLiteHaBlobTargetFields).'
Assert-Throws { Assert-VLiteHaQualification $workerConfig } 'HA deployment is blocked'

# Offline maintenance ACA Job: one manual, never-retried replica runs
# `vlite-server maintenance run` against the legacy writer's NFS volume as the
# writer identity, with only the writer's authority target projected.
$nfsWriter = New-VLiteHaWriterTemplate (& { $c = $config.Clone(); $c.WriterStorageType = 'NfsAzureFile'; $c }) $environmentId (New-TestSecrets 'Writer') 'g7-nfs'
$nfsVolume = @($nfsWriter.properties.template.volumes | Where-Object { $_.name -ceq 'vlite-data' })
Assert ($nfsVolume.Count -eq 1 -and $nfsVolume[0].storageType -ceq 'NfsAzureFile' -and
    $nfsVolume[0].storageName -ceq $config.WriterStorageName -and -not $nfsVolume[0].ContainsKey('mountOptions')) 'NFS writer volume differs.'
$smbConfig = $config.Clone(); $smbConfig.WriterStorageType = 'AzureFile'
Assert ((New-VLiteHaWriterTemplate $smbConfig $environmentId (New-TestSecrets 'Writer') 'g7-test' | ConvertTo-Json -Depth 30) -ceq
    ($writer | ConvertTo-Json -Depth 30)) 'Explicit AzureFile changed the default writer template.'
foreach ($bad in @('azurefile', 'Nfs', 'NfsAzureFile ')) {
    $c = $config.Clone(); $c.WriterStorageType = $bad
    Assert-Throws { New-VLiteHaWriterTemplate $c $environmentId (New-TestSecrets 'Writer') 'g7-test' } 'AzureFile or NfsAzureFile'
}
# A private registry is pulled with each role's own identity, never an extra one.
Assert ($null -eq $writer.properties.configuration.registries) 'A registry appeared without ImageRegistryServer.'
$acrConfig = $config.Clone(); $acrConfig.ImageRegistryServer = 'testacr01.azurecr.io'; $acrConfig.Image = 'testacr01.azurecr.io/vlite@sha256:' + ('a' * 64)
foreach ($role in @('Gateway', 'Writer')) {
    $app = New-VLiteHaAppTemplate -Config $acrConfig -EnvironmentId $environmentId -Secrets (New-TestSecrets $role) -Revision 'g7-acr' -Role $role
    $registries = @($app.properties.configuration.registries)
    Assert ($registries.Count -eq 1 -and $registries[0].server -ceq 'testacr01.azurecr.io' -and
        $registries[0].identity -ceq $acrConfig["${role}IdentityId"] -and @($app.identity.userAssignedIdentities.Keys).Count -eq 1) "$role registry pull identity differs."
}
$acrConfig.Image = 'other01.azurecr.io/vlite@sha256:' + ('a' * 64)
Assert-Throws { Test-VLiteHaParameters -Config $acrConfig } 'ImageRegistryServer'
$maintConfig = $config.Clone()
$maintConfig.WriterStorageType = 'NfsAzureFile'
$maintConfig.MaintenanceJobName = 'test-maintain'
$maintConfig.MaintenanceCpu = 1
$maintConfig.MaintenanceMemory = '2Gi'
$maintOp = '0123456789abcdef0123456789abcdef'
function New-MaintSecrets([hashtable]$Candidate = $maintConfig) {
    @{ "archive-target-g$($Candidate.SecretGeneration)" = ($Candidate.ArchiveTarget | ConvertTo-Json -Compress) }
}
$mjob = New-VLiteHaMaintenanceJobTemplate $maintConfig $environmentId (New-MaintSecrets) $maintOp
$mprops = $mjob.properties; $mconf = $mprops.configuration
Assert-Keys $mconf @('triggerType', 'replicaTimeout', 'replicaRetryLimit', 'manualTriggerConfig', 'secrets') 'Maintenance Job configuration'
Assert ($mjob.name -ceq 'test-maintain' -and $mconf.triggerType -ceq 'Manual' -and $mconf.replicaRetryLimit -eq 0 -and
    $mconf.manualTriggerConfig.parallelism -eq 1 -and $mconf.manualTriggerConfig.replicaCompletionCount -eq 1 -and
    $mconf.replicaTimeout -eq 3600) 'Maintenance Job must be one manual replica that is never retried.'
Assert ($mjob.tags.vliteHaRole -ceq 'maintenance' -and $mjob.tags.vliteHaProduction -ceq 'false') 'Maintenance tags differ.'
Assert ((@($mjob.identity.userAssignedIdentities.Keys) -join ',') -ceq $config.WriterIdentityId) 'Maintenance Job must act as the writer identity only.'
$mcont = @($mprops.template.containers)
Assert ($mcont.Count -eq 1 -and $mcont[0].image -ceq $config.Image -and $mcont[0].env.Count -eq 0 -and
    -not $mcont[0].ContainsKey('probes') -and $mcont[0].resources.cpu -eq 1 -and $mcont[0].resources.memory -ceq '2Gi') 'Maintenance container differs.'
Assert (($mcont[0].args -join ' ') -ceq
    "maintenance run --target-file /run/vlite/archive-target.json --operation-id $maintOp --database /data/vectors.vlite --writer-stopped confirmed") 'Maintenance invocation changed.'
Assert ($mcont[0].args[7] -ceq $nfsWriter.properties.template.containers[0].args[0]) 'Maintenance database is not the writer database.'
$jobSource = Get-Content -Raw -LiteralPath (Get-RustSource @('src', 'server', 'writer_authority', 'maintenance_job.rs'))
Assert ($jobSource.Contains('[run and recover-claim: --writer-stopped confirmed (required)]') -and
    $jobSource.Contains('--window HH:MM-HH:MM (UTC)')) 'Maintenance Job invokes a CLI the server does not parse.'
$mvol = @($mprops.template.volumes)
Assert ($mvol.Count -eq 2 -and ($mvol[1] | ConvertTo-Json -Compress) -ceq ($nfsVolume[0] | ConvertTo-Json -Compress) -and
    $mvol[0].secrets.Count -eq 1 -and $mvol[0].secrets[0].path -ceq 'archive-target.json' -and
    (@($mcont[0].volumeMounts | ForEach-Object { "$($_.volumeName)=$($_.mountPath)" }) -join ',') -ceq
    'vlite-config=/run/vlite,vlite-data=/data') 'Maintenance Job does not mount exactly the writer NFS volume and authority target.'
Assert ((@($mconf.secrets.name) -join ',') -ceq 'archive-target-g7') 'Maintenance secret allowlist differs.'
Assert (($mjob | ConvertTo-Json -Depth 30) -notmatch 'admin-token|VLITE_AUTH_TOKEN|shared_key|gw-seed|trust|ingress|backend-token') 'Maintenance Job carries serving or admin material.'
$windowed = $maintConfig.Clone(); $windowed.MaintenanceWindow = '23:30-01:00'; $windowed.MaintenanceReplicaTimeoutSeconds = 7200
$wjob = New-VLiteHaMaintenanceJobTemplate $windowed $environmentId (New-MaintSecrets) $maintOp
Assert (($wjob.properties.template.containers[0].args -join ' ').EndsWith('--writer-stopped confirmed --window 23:30-01:00') -and
    $wjob.properties.configuration.replicaTimeout -eq 7200) 'Maintenance window or timeout ignored.'
$rev = 'fedcba9876543210fedcba9876543210'
$phaseCases = [ordered]@{
    freeze = @{ Args = "--expected-epoch 41 --expected-revision $rev"; Data = $false; Extra = @{ ExpectedEpoch = '41'; ExpectedRevision = $rev } }
    abort = @{ Args = '--database /data/vectors.vlite'; Data = $true; Extra = @{} }
    finalize = @{ Args = '--database /data/vectors.vlite'; Data = $true; Extra = @{} }
    discard = @{ Args = '--acknowledge-unarchived-loss discard'; Data = $false; Extra = @{ AcknowledgeUnarchivedLoss = $true } }
    status = @{ Args = ''; Data = $false; Extra = @{} }
}
foreach ($phase in $phaseCases.Keys) {
    $case = $phaseCases[$phase]; $extra = $case.Extra
    $pjob = New-VLiteHaMaintenanceJobTemplate $windowed $environmentId (New-MaintSecrets) $maintOp -Phase $phase @extra
    $pc = $pjob.properties.template.containers[0]
    Assert ((("maintenance $phase --target-file /run/vlite/archive-target.json --operation-id $maintOp " + $case.Args).TrimEnd()) -ceq ($pc.args -join ' ')) "Maintenance $phase invocation differs: $($pc.args -join ' ')"
    Assert ((@($pjob.properties.template.volumes).Count -eq 2) -eq $case.Data -and
        (@($pc.volumeMounts).Count -eq 2) -eq $case.Data) "Maintenance $phase database mount differs."
}
$sched = $windowed.Clone(); $sched.MaintenanceSchedule = '*/15 * * * *'
$sjob = New-VLiteHaMaintenanceJobTemplate $sched $environmentId (New-MaintSecrets) -Phase scheduled
$sconf = $sjob.properties.configuration; $sc = $sjob.properties.template.containers[0]
Assert ($sjob.name -ceq 'test-maintain-sched' -and $sjob.name -cne $mjob.name) 'The scheduled maintenance Job must have its own deterministic name.'
Assert-Keys $sconf @('triggerType', 'replicaTimeout', 'replicaRetryLimit', 'scheduleTriggerConfig', 'secrets') 'Scheduled maintenance configuration'
Assert-Keys $sconf.scheduleTriggerConfig @('cronExpression', 'parallelism', 'replicaCompletionCount') 'Scheduled maintenance trigger'
Assert ($sconf.triggerType -ceq 'Schedule' -and $sconf.scheduleTriggerConfig.cronExpression -ceq '*/15 * * * *' -and
    $sconf.scheduleTriggerConfig.parallelism -eq 1 -and $sconf.scheduleTriggerConfig.replicaCompletionCount -eq 1 -and
    $sconf.replicaRetryLimit -eq 0 -and $sconf.replicaTimeout -eq 7200) 'Scheduled maintenance must be one never-retried cron replica.'
Assert (($sc.args -join ' ') -ceq
    'maintenance scheduled --target-file /run/vlite/archive-target.json --database /data/vectors.vlite --window 23:30-01:00') "Scheduled maintenance invocation differs: $($sc.args -join ' ')"
Assert (@($sjob.properties.template.volumes).Count -eq 2 -and @($sc.volumeMounts).Count -eq 2) 'Scheduled maintenance must mount the writer database.'
Assert ($jobSource.Contains('maintenance scheduled') -and $jobSource.Contains('--min-interval-hours')) 'Scheduled maintenance invokes a CLI the server does not parse.'
Assert-Throws { New-VLiteHaMaintenanceJobTemplate $sched $environmentId (New-MaintSecrets) $maintOp -Phase scheduled } 'takes no OperationId'
$unwindowed = $maintConfig.Clone(); $unwindowed.MaintenanceSchedule = '0 * * * *'
Assert-Throws { New-VLiteHaMaintenanceJobTemplate $unwindowed $environmentId (New-MaintSecrets) -Phase scheduled } 'requires Config.MaintenanceWindow'
foreach ($cron in @($null, '', '* * * *', '* * * * * *', "0 * * * *`n", '0 * * * MON', 7)) {
    $bad = $windowed.Clone(); if ($null -ne $cron) { $bad.MaintenanceSchedule = $cron }
    Assert-Throws { New-VLiteHaMaintenanceJobTemplate $bad $environmentId (New-MaintSecrets) -Phase scheduled } 'MaintenanceSchedule'
}
$manualFromSched = New-VLiteHaMaintenanceJobTemplate $sched $environmentId (New-MaintSecrets) $maintOp
Assert ($manualFromSched.properties.configuration.triggerType -ceq 'Manual' -and
    -not $manualFromSched.properties.configuration.ContainsKey('scheduleTriggerConfig')) 'A manual phase must ignore MaintenanceSchedule.'
foreach ($bad in @(@{ ExpectedEpoch = '41' }, @{ ExpectedRevision = $rev }, @{ ExpectedEpoch = '01'; ExpectedRevision = $rev },
        @{ ExpectedEpoch = '-1'; ExpectedRevision = $rev }, @{ ExpectedEpoch = '1'; ExpectedRevision = $rev.ToUpperInvariant() })) {
    Assert-Throws { New-VLiteHaMaintenanceJobTemplate $maintConfig $environmentId (New-MaintSecrets) $maintOp -Phase freeze @bad } 'freeze requires'
}
Assert-Throws { New-VLiteHaMaintenanceJobTemplate $maintConfig $environmentId (New-MaintSecrets) $maintOp -ExpectedEpoch 1 } 'only for freeze'
Assert-Throws { New-VLiteHaMaintenanceJobTemplate $maintConfig $environmentId (New-MaintSecrets) $maintOp -Phase discard } 'AcknowledgeUnarchivedLoss'
Assert-Throws { New-VLiteHaMaintenanceJobTemplate $maintConfig $environmentId (New-MaintSecrets) $maintOp -AcknowledgeUnarchivedLoss } 'AcknowledgeUnarchivedLoss'
foreach ($bad in @('Run', 'compact', '')) {
    Assert-Throws { New-VLiteHaMaintenanceJobTemplate $maintConfig $environmentId (New-MaintSecrets) $maintOp -Phase $bad } 'Phase must be'
}
foreach ($case in @(
    @('MaintenanceWindow', '24:00-01:00', 'HH:MM-HH:MM'), @('MaintenanceWindow', '01:00-01:00', 'HH:MM-HH:MM'),
    @('MaintenanceWindow', '1:00-02:00', 'HH:MM-HH:MM'), @('MaintenanceWindow', "01:00-02:00`n", 'HH:MM-HH:MM'),
    @('MaintenanceReplicaTimeoutSeconds', 299, 'integer'), @('MaintenanceReplicaTimeoutSeconds', 86401, 'integer'),
    @('MaintenanceJobName', 'test-writer', 'must differ'), @('MaintenanceJobName', 'vlite-app', 'lowercase ACA name'),
    @('MaintenanceJobName', ('m' * 27), 'lowercase ACA name'), @('ReaderName', 'test-maintain-sched', 'must differ'),
    @('MaintenanceCpu', 3, 'MaintenanceCpu'), @('MaintenanceMemory', '1Gi', 'MaintenanceMemory'),
    @('WriterStorageType', 'AzureFile', 'must be NfsAzureFile')
)) {
    $bad = $maintConfig.Clone(); $bad[$case[0]] = $case[1]
    Assert-Throws { New-VLiteHaMaintenanceJobTemplate $bad $environmentId (New-MaintSecrets) $maintOp } $case[2]
}
$noType = $maintConfig.Clone(); $noType.Remove('WriterStorageType')
Assert-Throws { New-VLiteHaMaintenanceJobTemplate $noType $environmentId (New-MaintSecrets) $maintOp } 'must be NfsAzureFile'
foreach ($key in @('MaintenanceJobName', 'MaintenanceCpu', 'MaintenanceMemory')) {
    $bad = $maintConfig.Clone(); $bad.Remove($key)
    Assert-Throws { New-VLiteHaMaintenanceJobTemplate $bad $environmentId (New-MaintSecrets) $maintOp } 'is required'
}
foreach ($op in @('', '0123456789ABCDEF0123456789ABCDEF', ('0' * 31), ('0' * 33), "$maintOp`n")) {
    Assert-Throws { New-VLiteHaMaintenanceJobTemplate $maintConfig $environmentId (New-MaintSecrets) $op } 'OperationId'
}
$extraM = New-MaintSecrets; $extraM['admin-token'] = 'TEST-ONLY-ADMIN'
Assert-Throws { New-VLiteHaMaintenanceJobTemplate $maintConfig $environmentId $extraM $maintOp } 'extra secrets'
$otherTarget = $maintConfig.ArchiveTarget.Clone(); $otherTarget.prefix = 'test/other/'
Assert-Throws {
    New-VLiteHaMaintenanceJobTemplate $maintConfig $environmentId @{ 'archive-target-g7' = ($otherTarget | ConvertTo-Json -Compress) } $maintOp
} 'must match the validated Config value'
$sharedKey = $maintConfig.Clone(); $sharedKey.ArchiveTarget = $maintConfig.ArchiveTarget.Clone(); $sharedKey.ArchiveTarget.auth = 'shared_key'
Assert-Throws { New-VLiteHaMaintenanceJobTemplate $sharedKey $environmentId (New-MaintSecrets $sharedKey) $maintOp } 'managed_identity'
Assert-Throws {
    New-VLiteHaMaintenanceJobTemplate $maintConfig ($environmentId -replace 'test-ha-env$', 'other-env') (New-MaintSecrets) $maintOp
} 'EnvironmentId'
Assert ($deploySource -notmatch 'New-VLiteHaMaintenanceJobTemplate|MaintenanceJobName') 'deploy.ps1 must not render or apply the maintenance Job.'
# Encrypted writers: run, abort and scheduled receive the writer's own key variable through a Job
# secretRef (never argv, never a value in env); every other phase stays keyless.
$encConfig = $sched.Clone(); $encConfig.WriterEncrypted = $true
$hexKey = 'ab' * 32
function New-EncSecrets([string]$Value = $hexKey) { $s = New-MaintSecrets $encConfig; $s['encryption-key-g7'] = $Value; $s }
foreach ($phase in @('run', 'abort', 'scheduled')) {
    $opArgs = if ($phase -ceq 'scheduled') { @{} } else { @{ OperationId = $maintOp } }
    $plain = New-VLiteHaMaintenanceJobTemplate $sched $environmentId (New-MaintSecrets) -Phase $phase @opArgs
    foreach ($variable in @('VLITE_ENCRYPTION_KEY_HEX', 'VLITE_ENCRYPTION_KEY')) {
        $ejob = New-VLiteHaMaintenanceJobTemplate $encConfig $environmentId (New-EncSecrets) -Phase $phase -EncryptionKeyVariable $variable @opArgs
        $ec = $ejob.properties.template.containers[0]
        Assert ([string]::Equals(($ec.args -join ' '), ($plain.properties.template.containers[0].args -join ' '), [StringComparison]::Ordinal)) "Encrypted $phase argv differs from plaintext."
        Assert (@($ec.env).Count -eq 1 -and [string]::Equals($ec.env[0].name, $variable, [StringComparison]::Ordinal) -and
            [string]::Equals($ec.env[0].secretRef, 'encryption-key-g7', [StringComparison]::Ordinal) -and @($ec.env[0].Keys).Count -eq 2) "Encrypted $phase key env differs."
        Assert ([string]::Equals((@($ejob.properties.configuration.secrets.name) -join ','), 'archive-target-g7,encryption-key-g7', [StringComparison]::Ordinal)) "Encrypted $phase secret allowlist differs."
        Assert ([string]::Equals(@($ejob.properties.configuration.secrets | Where-Object { $_.name -ceq 'encryption-key-g7' })[0].value, $hexKey, [StringComparison]::Ordinal)) "Encrypted $phase key value differs."
        Assert (([regex]::Matches(($ejob | ConvertTo-Json -Depth 30), $hexKey)).Count -eq 1) "Encrypted $phase key appears outside its secret."
        Assert ((@($ejob.properties.template.volumes) | ConvertTo-Json -Depth 10 -Compress) -ceq (@($plain.properties.template.volumes) | ConvertTo-Json -Depth 10 -Compress)) "Encrypted $phase volumes differ."
    }
}
foreach ($case in $phaseCases.GetEnumerator() | Where-Object { $_.Key -cne 'abort' }) {
    $extra = $case.Value.Extra
    $kjob = New-VLiteHaMaintenanceJobTemplate $encConfig $environmentId (New-MaintSecrets $encConfig) $maintOp -Phase $case.Key @extra
    Assert (@($kjob.properties.template.containers[0].env).Count -eq 0 -and @($kjob.properties.configuration.secrets).Count -eq 1) "Encrypted $($case.Key) must stay keyless."
    Assert-Throws { New-VLiteHaMaintenanceJobTemplate $encConfig $environmentId (New-EncSecrets) $maintOp -Phase $case.Key @extra } 'extra secrets'
    Assert-Throws { New-VLiteHaMaintenanceJobTemplate $encConfig $environmentId (New-MaintSecrets $encConfig) $maintOp -Phase $case.Key -EncryptionKeyVariable VLITE_ENCRYPTION_KEY_HEX @extra } 'only run, abort, recover-claim and scheduled'
}
Assert-Throws { New-VLiteHaMaintenanceJobTemplate $encConfig $environmentId (New-MaintSecrets $encConfig) $maintOp } 'needs the writer''s key'
Assert-Throws { New-VLiteHaMaintenanceJobTemplate $encConfig $environmentId (New-MaintSecrets $encConfig) $maintOp -Phase abort } 'needs the writer''s key'
Assert-Throws { New-VLiteHaMaintenanceJobTemplate $encConfig $environmentId (New-MaintSecrets $encConfig) -Phase scheduled } 'needs the writer''s key'
Assert-Throws { New-VLiteHaMaintenanceJobTemplate $encConfig $environmentId (New-EncSecrets) $maintOp } 'needs the writer''s key'
Assert-Throws { New-VLiteHaMaintenanceJobTemplate $encConfig $environmentId (New-MaintSecrets $encConfig) $maintOp -EncryptionKeyVariable VLITE_ENCRYPTION_KEY_HEX } 'encryption-key-g7'
Assert-Throws { New-VLiteHaMaintenanceJobTemplate $sched $environmentId (New-EncSecrets) $maintOp -EncryptionKeyVariable VLITE_ENCRYPTION_KEY_HEX } 'WriterEncrypted'
foreach ($variable in @('VLITE_ENCRYPTION_KEY_FILE', 'vlite_encryption_key_hex', "VLITE_ENCRYPTION_KEY_HEX$([char]0xAD)", "VLITE_ENCRYPTION_KEY$([char]0x200D)", '')) {
    Assert-Throws { New-VLiteHaMaintenanceJobTemplate $encConfig $environmentId (New-EncSecrets) $maintOp -EncryptionKeyVariable $variable } 'EncryptionKeyVariable'
}
foreach ($bad in @(('ab' * 31), ('zz' * 32), ('ab' * 32 + 'a'), ('ab' * 31 + "a$([char]0xAD)b"), ('ab' * 32 + "`n"), '')) {
    Assert-Throws { New-VLiteHaMaintenanceJobTemplate $encConfig $environmentId (New-EncSecrets $bad) $maintOp -EncryptionKeyVariable VLITE_ENCRYPTION_KEY_HEX } '64 hexadecimal'
}
Assert-Throws { New-VLiteHaMaintenanceJobTemplate $encConfig $environmentId (New-EncSecrets '') $maintOp -EncryptionKeyVariable VLITE_ENCRYPTION_KEY } 'nonempty'
foreach ($flag in @('true', 1, $null)) {
    $bad = $sched.Clone(); $bad.WriterEncrypted = $flag
    Assert-Throws { New-VLiteHaMaintenanceJobTemplate $bad $environmentId (New-MaintSecrets $bad) $maintOp } 'WriterEncrypted must be'
}
$explicitPlain = $sched.Clone(); $explicitPlain.WriterEncrypted = $false
Assert (((New-VLiteHaMaintenanceJobTemplate $explicitPlain $environmentId (New-MaintSecrets) $maintOp) | ConvertTo-Json -Depth 30) -ceq
    ((New-VLiteHaMaintenanceJobTemplate $sched $environmentId (New-MaintSecrets) $maintOp) | ConvertTo-Json -Depth 30)) 'WriterEncrypted = $false changed the plaintext Job.'
# Opt-in encrypted planned maintenance: only freeze and scheduled append exactly --planned-cut encrypted-v1;
# absent or $false leaves every phase byte-identical, and no phase gains a key from the option.
$cutConfig = $encConfig.Clone(); $cutConfig.PlannedMaintenanceCut = $true
$cutFalse = $encConfig.Clone(); $cutFalse.PlannedMaintenanceCut = $false
$keyedPhases = @('run', 'abort', 'scheduled')
foreach ($phase in @('freeze', 'run', 'abort', 'finalize', 'discard', 'status', 'scheduled')) {
    $extra = if ($phaseCases.Contains($phase)) { $phaseCases[$phase].Extra.Clone() } else { @{} }
    if ($phase -cne 'scheduled') { $extra.OperationId = $maintOp }
    $secretsFor = if ($phase -cin $keyedPhases) { { New-EncSecrets } } else { { New-MaintSecrets $encConfig } }
    if ($phase -cin $keyedPhases) { $extra.EncryptionKeyVariable = 'VLITE_ENCRYPTION_KEY_HEX' }
    $legacyJson = New-VLiteHaMaintenanceJobTemplate $encConfig $environmentId (& $secretsFor) -Phase $phase @extra | ConvertTo-Json -Depth 30
    Assert ((New-VLiteHaMaintenanceJobTemplate $cutFalse $environmentId (& $secretsFor) -Phase $phase @extra | ConvertTo-Json -Depth 30) -ceq $legacyJson) "PlannedMaintenanceCut = `$false changed $phase."
    $legacy = $legacyJson | ConvertFrom-Json -AsHashtable
    $cut = New-VLiteHaMaintenanceJobTemplate $cutConfig $environmentId (& $secretsFor) -Phase $phase @extra
    $cutArgs = $cut.properties.template.containers[0].args -join ' '
    $legacyArgs = $legacy.properties.template.containers[0].args -join ' '
    $expectedArgs = if ($phase -cin @('freeze', 'scheduled')) { "$legacyArgs --planned-cut encrypted-v1" } else { $legacyArgs }
    Assert ($cutArgs -ceq $expectedArgs) "PlannedMaintenanceCut $phase argv differs: $cutArgs"
    Assert ((@($cut.properties.template.containers[0].env) | ConvertTo-Json -Depth 5 -Compress) -ceq (@($legacy.properties.template.containers[0].env) | ConvertTo-Json -Depth 5 -Compress) -and
        (@($cut.properties.configuration.secrets.name) -join ',') -ceq (@($legacy.properties.configuration.secrets.name) -join ',')) "PlannedMaintenanceCut changed $phase key custody."
}
$freezeExtra = $phaseCases.freeze.Extra
$cutFreeze = New-VLiteHaMaintenanceJobTemplate $cutConfig $environmentId (New-MaintSecrets $encConfig) $maintOp -Phase freeze @freezeExtra
Assert (@($cutFreeze.properties.template.containers[0].env).Count -eq 0 -and @($cutFreeze.properties.configuration.secrets).Count -eq 1) 'A planned-cut freeze received a key.'
Assert-Throws { New-VLiteHaMaintenanceJobTemplate $cutConfig $environmentId (New-EncSecrets) $maintOp -Phase freeze -EncryptionKeyVariable VLITE_ENCRYPTION_KEY_HEX @freezeExtra } 'only run, abort, recover-claim and scheduled'
foreach ($flag in @('true', 1, $null, @($true), 'encrypted-v1')) {
    $bad = $cutConfig.Clone(); $bad.PlannedMaintenanceCut = $flag
    Assert-Throws { New-VLiteHaMaintenanceJobTemplate $bad $environmentId (New-MaintSecrets $bad) $maintOp -Phase status } 'PlannedMaintenanceCut must be'
}
foreach ($writerFlag in @('absent', $false, 'true')) {
    $bad = $sched.Clone(); $bad.PlannedMaintenanceCut = $true
    if ($writerFlag -cne 'absent') { $bad.WriterEncrypted = $writerFlag }
    Assert-Throws { New-VLiteHaMaintenanceJobTemplate $bad $environmentId (New-MaintSecrets $bad) -Phase scheduled } 'requires Config.WriterEncrypted = \$true'
}
$disposableCut = $cutConfig.Clone(); $disposableCut.WriterProfile = 'disposable-v1'
Assert-Throws { Test-VLiteHaPlannedMaintenanceCut $disposableCut } 'unsupported for disposable-v1'

function Add-WriterRevision([string]$Revision, [bool]$Active) {
    $script:writerRevisions.Add($Revision)
    $script:active[$Revision] = $Active
    Add-Az @('containerapp', 'revision', 'deactivate', '--name', 'test-writer', '--subscription', 'test-sub',
        '--resource-group', 'test-rg', '--revision', $Revision) {
        param($a)
        $script:active[$a[10]] = $false
    }
    Add-Az @('containerapp', 'replica', 'list', '--name', 'test-writer', '--subscription', 'test-sub',
        '--resource-group', 'test-rg', '--revision', $Revision) {
        param($a)
        $script:stopChecks[$a[10]] = $true
        if ($script:busy -or $script:active[$a[10]]) { return ,@(@{ name = 'still-running' }) }
        ,@()
    }
}

function Reset-Mock([switch]$FreshWriter) {
    $script:calls.Clear(); $script:argv.Clear(); $script:handlers = @{}
    $script:apps = @{}; $script:captured = [Collections.Generic.List[object]]::new()
    $script:paths = [Collections.Generic.List[string]]::new()
    $script:busy = $false; $script:failApply = $false; $script:unready = $false; $script:applyBudget = [int]::MaxValue
    $script:extraWriterReplicas = 0
    $script:routes = @(); $script:stopChecks = @{}; $script:active = @{}
    $script:writerRevisions = [Collections.Generic.List[string]]::new()
    $script:qualificationCalls = 0; $script:postStopBlocked = $false
    Set-TestArchiveResponse $archive $archive.Binding
    Set-Content -LiteralPath (Join-Path $archive.Dir 'mode.txt') -Value 'ok'
    Add-Az @('account', 'show') { @{ id = 'test-sub' } }
    Add-Az @('containerapp', 'env', 'show', '--subscription', 'test-sub', '--resource-group', 'test-rg', '--name', 'test-ha-env') {
        @{ id = $environmentId; location = 'test-region'; tags = @{ vliteHaDeployment = 'test-ha' }; properties = @{
            zoneRedundant = $true; provisioningState = 'Succeeded'
            vnetConfiguration = @{ infrastructureSubnetId = $config.SubnetId }
            workloadProfiles = @(@{ name = 'Consumption'; workloadProfileType = 'Consumption' })
        } }
    }
    Add-Az @('network', 'vnet', 'subnet', 'show', '--ids', $config.SubnetId, '--subscription', 'test-sub') {
        @{ id = $config.SubnetId; delegations = @(@{ serviceName = 'Microsoft.App/environments' }) }
    }
    Add-Az @('storage', 'account', 'show', '--subscription', 'test-sub', '--resource-group', 'test-rg', '--name', 'teststorage') {
        @{ id = "$groupId/providers/Microsoft.Storage/storageAccounts/teststorage"
            primaryLocation = 'test-region'; sku = @{ name = 'Standard_ZRS' }; enableHttpsTrafficOnly = $true }
    }
    Add-Az @('storage', 'share-rm', 'show', '--subscription', 'test-sub', '--resource-group', 'test-rg',
        '--storage-account', 'teststorage', '--name', 'test-ha-share') { @{ metadata = @{ vliteHaDeployment = 'test-ha' } } }
    Add-Az @('containerapp', 'env', 'storage', 'show', '--subscription', 'test-sub', '--resource-group', 'test-rg',
        '--name', 'test-ha-env', '--storage-name', 'test-ha-storage') {
        @{ properties = @{ azureFile = @{ accountName = 'teststorage'; shareName = 'test-ha-share'; accessMode = 'ReadWrite' } } }
    }
    foreach ($role in @('Gateway', 'Writer', 'Reader')) {
        Add-Az @('identity', 'show', '--ids', $config["${role}IdentityId"], '--subscription', 'test-sub') {
            param($a)
            $role = ($a[3] -split '-')[-1]
            @{ id = $a[3]; clientId = "test-$role-client"; principalId = "test-$role-principal" }
        }
    }
    # The record's reader control projection containers (and a moved one, for the restart drift case).
    foreach ($container in @('test-control', 'test-control-coordination', 'test-data', 'test-coordination',
        'test-reader-control', 'test-reader-control-coordination', 'test-reader-control-moved')) {
        Add-Az @('storage', 'container', 'show', '--account-name', 'teststorage', '--name', $container,
            '--auth-mode', 'login', '--subscription', 'test-sub') { param($a) @{ name = $a[6] } }
    }
    Add-Az @('containerapp', 'list', '--subscription', 'test-sub', '--resource-group', 'test-rg') { ,@($script:apps.Values) }
    Add-Az @('containerapp', 'env', 'http-route-config', 'list', '--subscription', 'test-sub',
        '--resource-group', 'test-rg', '--name', 'test-ha-env') { ,$script:routes }
    foreach ($role in @('Gateway', 'Writer', 'Reader')) {
        foreach ($verb in @('create', 'update')) {
            Add-Az @('containerapp', $verb, '--subscription', 'test-sub', '--resource-group', 'test-rg',
                '--name', $config["${role}Name"], '--yaml', '<manifest>') {
                param($a)
                $path = $a[9]
                $script:paths.Add($path)
                $manifest = Get-Content -Raw -LiteralPath $path | ConvertFrom-Json -AsHashtable
                $script:captured.Add($manifest)
                if ($script:failApply -or $script:captured.Count -gt $script:applyBudget) { throw 'Simulated apply failure' }
                $script:apps[$a[7]] = $manifest
                @{}
            }
        }
        Add-Az @('containerapp', 'show', '--subscription', 'test-sub', '--resource-group', 'test-rg',
            '--name', $config["${role}Name"]) {
            param($a)
            $manifest = $script:apps[$a[7]]
            $revision = "$($a[7])--$($manifest.properties.template.revisionSuffix)"
            @{ properties = @{ latestRevisionName = $revision; latestReadyRevisionName = $revision } }
        }
    }
    # Readiness revision suffixes are generated dynamically; register exact argv
    # only after the manifest has supplied the suffix, never a wildcard handler.
    $script:applyHandlers = $script:handlers.Clone()
    foreach ($key in @($script:handlers.Keys)) {
        if ($key -match ('^containerapp' + [char]31 + '(create|update)' + [char]31)) {
            $script:handlers[$key] = {
                param($a)
                $lookup = $a.Clone(); $lookup[9] = '<manifest>'
                & $script:applyHandlers[$lookup -join [char]31] $a | Out-Null
                $manifest = $script:apps[$a[7]]
                foreach ($secret in $manifest.properties.configuration.secrets) {
                    $script:allSecretValues.Add($secret.value) | Out-Null
                }
                $revision = "$($a[7])--$($manifest.properties.template.revisionSuffix)"
                Add-Az @('containerapp', 'replica', 'list', '--subscription', 'test-sub', '--resource-group', 'test-rg',
                    '--name', $a[7], '--revision', $revision) {
                    param($argsForReplica)
                    $manifest = $script:apps[$argsForReplica[8]]
                    $count = $manifest.properties.template.scale.minReplicas
                    if ($argsForReplica[8] -ceq 'test-writer') { $count += $script:extraWriterReplicas }
                    ,@(1..$count | ForEach-Object {
                        @{ properties = @{ containers = @(@{ name = 'vlite'; ready = (-not $script:unready); started = $true }) } }
                    })
                }
                if ($a[7] -ceq 'test-writer') { Add-WriterRevision $revision $true }
                @{}
            }
        }
    }
    Add-Az @('containerapp', 'revision', 'list', '--name', 'test-writer', '--subscription', 'test-sub', '--resource-group', 'test-rg', '--all') {
        ,@($script:writerRevisions | ForEach-Object {
            @{ name = $_; properties = @{ active = $script:active[$_] } }
        })
    }
    if (-not $FreshWriter) {
        foreach ($revision in @('old-a', 'old-b', 'old-inactive')) {
            Add-WriterRevision $revision ($revision -ne 'old-inactive')
        }
    }
}

function Assert-NoMutation {
    Assert (-not @($script:calls | Where-Object { $_ -match ' (create|update|set|deactivate|activate|delete|upload) ' }).Count) 'Mutation before refusal.'
}
function Assert-NoManifests {
    Assert (-not @(Get-ChildItem -LiteralPath $script:testRoot -Recurse -Filter 'manifest-*.json').Count) 'Private manifest retained.'
    foreach ($path in $script:paths) { Assert (-not (Test-Path -LiteralPath $path)) 'Submitted manifest retained.' }
}

# Private state needs atomic owner-only creation. A Unix runtime without .NET 7
# UnixFileMode/UnixCreateMode must refuse before any directory or file exists;
# a supported runtime is checked by simulating the probe result.
$realPrivateRuntime = ${function:Test-VLitePrivateStateRuntime}
$runtimeSupported = Test-VLitePrivateStateRuntime
Assert ($runtimeSupported -is [bool] -and
    $runtimeSupported -eq ($IsWindows -or [Environment]::Version.Major -ge 7)) 'Private-state runtime probe is wrong.'
$runtimeProbe = Join-Path ([IO.Path]::GetTempPath()) "vlite-ha-runtime-$([Guid]::NewGuid().ToString('N'))"
try {
    if ($runtimeSupported) { function Test-VLitePrivateStateRuntime { $false } }
    Assert-Throws { Set-VLitePrivateDirectory (Join-Path $runtimeProbe 'private') } 'requires \.NET 7'
    Assert (-not (Test-Path -LiteralPath $runtimeProbe)) 'Unsupported runtime created a private directory.'
    Assert-Throws { Write-VLiteHaPrivateJson "$runtimeProbe.json" @{ secret = 'TEST-ONLY-SECRET' } } 'requires \.NET 7'
    Assert (-not (Test-Path -LiteralPath "$runtimeProbe.json")) 'Unsupported runtime wrote a secret-bearing file.'
} finally {
    ${function:Test-VLitePrivateStateRuntime} = $realPrivateRuntime
    foreach ($path in @($runtimeProbe, "$runtimeProbe.json")) {
        if (Test-Path -LiteralPath $path) { Remove-Item -LiteralPath $path -Recurse -Force }
    }
}
if (-not $runtimeSupported) {
    Write-Host 'Unsupported-runtime private-state refusal verified; nothing was created.'
    throw 'Recording-mock deployment safety tests need private state, which requires .NET 7+ (PowerShell 7.3+) on Linux/macOS.'
}

$script:testRoot = Join-Path ([IO.Path]::GetTempPath()) "vlite-ha-tests-$([Guid]::NewGuid().ToString('N'))"
$realQualification = ${function:Assert-VLiteHaQualification}
function Get-VLiteHaStateRoot { Join-Path $script:testRoot 'state' }
try {
    Set-VLitePrivateDirectory $script:testRoot
    $script:seed = Join-Path $script:testRoot 'test-only-seed'
    $script:bundle = Join-Path $script:testRoot 'test-only-bundle'
    [IO.File]::WriteAllText($script:seed, 'TEST-ONLY-PRIVATE-SEED')
    [IO.File]::WriteAllText($script:bundle, '{"test_only":"public-bundle"}')
    $config.SigningKeySourceFile = $script:seed; $config.PublicKeyBundleSourceFile = $script:bundle

    Reset-Mock
    Add-Az @('account', 'show') { @{ id = 'wrong-subscription' } }
    Assert-Throws { Invoke-VLiteHaDeployment $config } 'does not match'
    Assert ($script:calls.Count -eq 1) 'Subscription mismatch queried more resources.'
    Assert-NoMutation
    Reset-Mock
    Add-Az @('containerapp', 'env', 'show', '--subscription', 'test-sub', '--resource-group', 'test-rg', '--name', 'test-ha-env') {
        @{ tags = @{ vliteHaDeployment = 'someone-else' } }
    }
    Assert-Throws { Invoke-VLiteHaDeployment $config } 'unowned'
    Assert-NoMutation
    Reset-Mock
    $script:apps['test-writer'] = @{ name = 'test-writer'; tags = @{ vliteHaDeployment = 'someone-else' } }
    Assert-Throws { Invoke-VLiteHaDeployment $config } 'unowned'
    Assert-NoMutation
    Reset-Mock
    Assert-Throws { Invoke-VLiteHaDeployment $config } 'HA deployment is blocked'
    Assert-NoMutation
    Assert (-not (Test-Path -LiteralPath (Get-VLiteHaStateRoot))) 'Blocked capabilities wrote local state.'
    Assert (@(Get-TestArchiveCalls $archive)[-1] -ceq "tenant-deployment archive-target --deployment test-ha --target-file /run/vlite/control-target.json --object control.json --admin-dir $($archive.Authority.AdminDir)") 'Deploy must resolve the archive by its own DeploymentId.'

    # The store-linked binding is checked before the qualification gate, any state or any mutation:
    # an unreadable store, a foreign deployment/tenant link, a retargeted archive or an unbound
    # writer identity refuses; nothing operator-supplied can stand in for the store record.
    $archiveRefusals = @(
        @{ Mode = 'fail'; Error = 'secret_materialization_archive_unverified' },
        @{ Edit = { param($b) $b.deployment_id = 'other-ha' }; Error = 'secret_materialization_archive_unverified' },
        @{ Edit = { param($b) $b.Remove('deployment_id') }; Error = 'secret_materialization_archive_unverified' },
        @{ Edit = { param($b) $b.tenant_id = 'T' * 32 }; Error = 'secret_materialization_archive_unverified' },
        @{ Edit = { param($b) $b.writer_identities[0].client_id = 'other-client' }; Error = 'secret_materialization_archive_identity_mismatch' },
        @{ Edit = { param($b) $b.writer_identities[0].resource_id = '/subscriptions/test-sub/other' }; Error = 'secret_materialization_archive_identity_mismatch' }
    )
    foreach ($key in @('account', 'container', 'coordination_container', 'prefix')) {
        $archiveRefusals += @{ Edit = [scriptblock]::Create("param(`$b) `$b.$key = 'other'"); Error = 'secret_materialization_archive_mismatch' }
    }
    # Readers take their control target only from the same record's projection: an unbound, malformed
    # or archive-sharing projection, one outside the approved account, or one sharing the control-plane
    # store's containers refuses before any state or mutation.
    $archiveRefusals += @(
        @{ Edit = { param($b) $b.control_projection = $null }; Error = 'secret_materialization_archive_projection_unbound' },
        @{ Edit = { param($b) $b.Remove('control_projection') }; Error = 'secret_materialization_archive_unverified' },
        @{ Edit = { param($b) $b.control_projection.Remove('prefix') }; Error = 'secret_materialization_archive_unverified' },
        @{ Edit = { param($b) $b.control_projection.container = 'test-data' }; Error = 'secret_materialization_archive_unverified' },
        @{ Edit = { param($b) $b.control_projection.account = 'otherstorage' }; Error = 'secret_materialization_archive_projection_mismatch' },
        @{ Edit = { param($b) $b.control_projection.container = 'test-control' }; Error = 'secret_materialization_archive_projection_mismatch' },
        @{ Edit = { param($b) $b.control_projection.coordination_container = 'test-control-coordination' }; Error = 'secret_materialization_archive_projection_mismatch' }
    )
    foreach ($case in $archiveRefusals) {
        Reset-Mock
        if ($case.Mode) { Set-Content -LiteralPath (Join-Path $archive.Dir 'mode.txt') -Value $case.Mode }
        if ($case.Edit) { Set-ArchiveEdit $case.Edit }
        Assert-Throws { Invoke-VLiteHaDeployment $config } $case.Error
        Assert-NoMutation
        Assert (-not (Test-Path -LiteralPath (Get-VLiteHaStateRoot))) "Archive refusal $($case.Error) wrote local state."
    }
    Reset-Mock
    try {
        # The qualification gate still refuses first on an unsupported runtime.
        function Test-VLitePrivateStateRuntime { $false }
        Assert-Throws { Invoke-VLiteHaDeployment $config } 'HA deployment is blocked'
        Assert-NoMutation
        Assert (-not (Test-Path -LiteralPath (Get-VLiteHaStateRoot))) 'Unsupported runtime bypassed qualification.'
    } finally { ${function:Test-VLitePrivateStateRuntime} = $realPrivateRuntime }
    Reset-Mock
    $writerOnly = $config.Clone(); $writerOnly.EnableReaders = $false
    foreach ($key in @($writerOnly.Keys | Where-Object { $_ -match '^Reader' })) { $writerOnly.Remove($key) }
    Assert-Throws { Invoke-VLiteHaDeployment $writerOnly } 'HA deployment is blocked'
    Assert-NoMutation
    Assert (-not @($script:calls | Where-Object { $_ -match 'test-reader' }).Count) 'Readers were enabled implicitly.'
    # A writer-only deployment does not consume the projection: an unbound one still reaches the gate.
    Reset-Mock
    Set-ArchiveEdit { param($b) $b.control_projection = $null }
    Assert-Throws { Invoke-VLiteHaDeployment $writerOnly } 'HA deployment is blocked'
    Assert-NoMutation
    Assert (-not @($script:calls | Where-Object { $_ -match 'test-reader-control' }).Count) 'Writer-only deploy inspected the reader projection.'

    Reset-Mock
    $isolatedDeploy = $config.Clone(); $isolatedDeploy.IsolatedReaderPins = $true
    $badPins = $config.Clone(); $badPins.IsolatedReaderPins = 'true'
    Assert-Throws { Invoke-VLiteHaDeployment $badPins } 'IsolatedReaderPins.*explicit Boolean'
    $badPins = $writerOnly.Clone(); $badPins.IsolatedReaderPins = $true
    Assert-Throws { Invoke-VLiteHaDeployment $badPins } 'IsolatedReaderPins.*EnableReaders'
    Assert ($script:calls.Count -eq 0) 'Invalid reader pin option reached preflight.'
    Assert-Throws { Invoke-VLiteHaDeployment $isolatedDeploy } 'HA deployment is blocked'
    Assert-NoMutation
    Assert (-not (Test-Path -LiteralPath (Get-VLiteHaStateRoot))) 'Isolated reader pins bypassed qualification.'

    foreach ($case in @('public', 'insecure', 'ports', 'missing-ingress', 'wrong-environment', 'routes', 'null-routes', 'unknown-backend')) {
        Reset-Mock
        $script:apps['test-writer'] = New-VLiteHaWriterTemplate $config $environmentId (New-TestSecrets 'Writer') 'g7-test'
        $app = $script:apps['test-writer']
        switch ($case) {
            'public' { $app.properties.configuration.ingress.external = $true }
            'insecure' { $app.properties.configuration.ingress.allowInsecure = $true }
            'ports' { $app.properties.configuration.ingress.additionalPortMappings = @(@{ external = $true }) }
            'missing-ingress' { $app.properties.configuration.ingress = $null }
            'wrong-environment' { $app.properties.managedEnvironmentId = 'wrong' }
            'routes' { $script:routes = @(@{ name = 'route-to-old-writer-label' }) }
            'null-routes' { $script:routes = $null }
            'unknown-backend' {
                $script:apps['unknown'] = @{ name = 'unknown'; tags = @{ vliteHaDeployment = 'test-ha'; vliteHaRole = 'reader' } }
            }
        }
        Assert-Throws { Assert-VLiteHaIsolation $config $environmentId @('test-writer') } 'ingress|environment|routes|inventory|Unknown owned backend'
        Assert-NoMutation
    }

    # Only the synthetic orchestration cases bypass the deliberately unwired
    # operational verifier. This is not a production parameter or attestation.
    function Assert-VLiteHaQualification([hashtable]$Config) {
        $script:qualificationCalls++
        if ($script:postStopBlocked -and $script:qualificationCalls -gt 1) { throw 'Post-stop authority CAS refused' }
    }
    function Get-CallIndex([string]$Pattern) {
        for ($i = 0; $i -lt $script:calls.Count; $i++) { if ($script:calls[$i] -match $Pattern) { return $i } }
        -1
    }
    function Test-CreateFlags($Manifest) {
        $writerArgs = @($Manifest.properties.template.containers[0].args)
        ($writerArgs -contains '--create-if-missing') -or ($writerArgs -contains '--create-format')
    }
    $initial = $config.Clone(); $initial.InitializeTenant = $true; $initial.Dimensions = 8; $initial.CreateFormat = 4

    # Past qualification, an unsupported runtime refuses before private state,
    # secret material, manifests, or any Azure mutation.
    Reset-Mock -FreshWriter
    try {
        function Test-VLitePrivateStateRuntime { $false }
        Assert-Throws { Invoke-VLiteHaDeployment $initial } 'requires \.NET 7'
        Assert-NoMutation
        Assert (-not (Test-Path -LiteralPath (Get-VLiteHaStateRoot))) 'Unsupported runtime created private state.'
        Assert ($script:captured.Count -eq 0) 'Unsupported runtime submitted a manifest.'
    } finally { ${function:Test-VLitePrivateStateRuntime} = $realPrivateRuntime }

    # If the flagless replacement cannot be applied, the run fails closed before
    # readers/gateway, and a rerun without InitializeTenant replaces the init writer.
    foreach ($case in @('post-stop', 'apply-failure')) {
        Reset-Mock -FreshWriter
        switch ($case) {
            'post-stop' { $script:postStopBlocked = $true }
            'apply-failure' { $script:applyBudget = 1 }
        }
        Assert-Throws { Invoke-VLiteHaDeployment $initial } 'Initialization writer revision .* still carries --create-if-missing'
        Assert (Test-CreateFlags $script:captured[0]) "$case did not apply the init writer first."
        $initRevision = "test-writer--$($script:captured[0].properties.template.revisionSuffix)"
        Assert ($script:active[$initRevision] -eq $false) "$case left the create-flag writer revision active."
        Assert (-not @($script:calls | Where-Object { $_ -match '^containerapp (create|update) .*--name test-(reader|gateway) ' }).Count) "$case deployed readers/gateway."
        Assert (-not @($script:calls | Where-Object { $_ -match 'revision activate|rollback' }).Count) "$case reactivated a writer."
        Assert-NoManifests
        $failedApps = $script:apps.Clone()
        Assert (Test-CreateFlags $failedApps['test-writer']) "$case did not model the retained init writer."

        Reset-Mock -FreshWriter; $script:apps = $failedApps
        Add-WriterRevision $initRevision $false
        Invoke-VLiteHaDeployment $config -WarningAction SilentlyContinue
        Assert (($script:captured.tags.vliteHaRole -join ',') -ceq 'writer,reader,gateway') "$case recovery order changed."
        Assert (-not (Test-CreateFlags $script:captured[0]) -and -not (Test-CreateFlags $script:apps['test-writer'])) "$case recovery retained create flags."
        Assert ($script:stopChecks[$initRevision] -and (Get-CallIndex "replica list --name test-writer .*--revision $initRevision$") -lt (Get-CallIndex '^containerapp update .*--name test-writer ')) "$case recovery did not drain the init writer first."
        Assert (-not @($script:calls | Where-Object { $_ -match 'revision activate|rollback' }).Count) "$case recovery reactivated a writer."
        Assert-NoManifests
        Remove-Item -LiteralPath (Get-VLiteHaStateRoot) -Recurse -Force
    }

    Reset-Mock -FreshWriter
    $initialOutput = Invoke-VLiteHaDeployment $initial -WarningAction SilentlyContinue *>&1 | Out-String
    Assert (($script:captured.tags.vliteHaRole -join ',') -ceq 'writer,writer,reader,gateway') 'Apply order is not init writer/flagless writer/readers/gateway.'
    $initArgs = @($script:captured[0].properties.template.containers[0].args)
    Assert ($initArgs -contains '--create-if-missing' -and $initArgs -contains '--create-format') 'Initial deployment did not initialize explicitly.'
    Assert (-not (Test-CreateFlags $script:captured[1])) 'Replacement writer revision retained create flags.'
    $firstSecrets = $script:captured[0].properties.configuration.secrets | ConvertTo-Json -Depth 30 -Compress
    $replacementSecrets = $script:captured[1].properties.configuration.secrets | ConvertTo-Json -Depth 30 -Compress
    Assert ($firstSecrets -ceq $replacementSecrets) 'Replacement writer changed immutable archive secrets.'
    Assert (-not (Test-CreateFlags $script:apps['test-writer'])) 'Live writer manifest retained create flags.'
    $initRevision = "test-writer--$($script:captured[0].properties.template.revisionSuffix)"
    $flaglessRevision = "test-writer--$($script:apps['test-writer'].properties.template.revisionSuffix)"
    Assert ($flaglessRevision -cne $initRevision -and $script:active[$flaglessRevision]) 'Flagless writer revision is not live.'
    Assert ($script:active[$initRevision] -eq $false -and $script:stopChecks[$initRevision]) 'Create-flag writer revision was not deactivated and drained.'
    Assert (@($script:calls | Where-Object { $_ -match '^containerapp create ' }).Count -eq 3) 'New apps did not use create.'
    Assert (@($script:calls | Where-Object { $_ -match '^containerapp update ' }).Count -eq 1) 'Init writer was not replaced exactly once.'
    $order = @(
        '^containerapp create .*--name test-writer ',
        "^containerapp replica list --subscription .*--revision $initRevision$",
        "^containerapp revision deactivate .*--revision $initRevision$",
        "^containerapp replica list --name test-writer .*--revision $initRevision$",
        '^containerapp update .*--name test-writer ',
        "^containerapp replica list --subscription .*--revision $flaglessRevision$",
        '^containerapp create .*--name test-reader ',
        '^containerapp create .*--name test-gateway '
    ) | ForEach-Object { Get-CallIndex $_ }
    for ($i = 0; $i -lt $order.Count; $i++) {
        Assert ($order[$i] -ge 0 -and ($i -eq 0 -or $order[$i] -gt $order[$i - 1])) "Init ordering step $i is missing or out of order."
    }
    Assert ($script:qualificationCalls -eq 2) 'Missing post-stop authority gate before replacing the init writer.'
    Assert-NoManifests
    $private = Join-Path (Get-VLiteHaStateRoot) 'azure-ha' 'test-sub' 'test-rg' 'test-ha'
    $generationPath = Join-Path $private 'generation-g7.json'
    $statePath = Join-Path $private 'deployment.json'
    # W-AUTH (ruling B): the first deploy draws the backends' startup token once, 64 lowercase hex characters, into the
    # private generation file beside the seed. The writer (both its revisions) and the reader carry it; the gateway, the
    # deployment state and the deploy's own output do not.
    $firstToken = (Read-VLiteHaPrivateJson $generationPath)['backend-token-g7']
    Assert ($firstToken -is [string] -and $firstToken -cmatch '\A[0-9a-f]{64}\z') 'The first deploy did not write a 64-hex backend token.'
    foreach ($manifest in $script:captured) {
        $tokens = @($manifest.properties.configuration.secrets | Where-Object { $_.name -ceq 'backend-token-g7' })
        if ($manifest.tags.vliteHaRole -ceq 'gateway') {
            Assert ($tokens.Count -eq 0 -and -not ($manifest | ConvertTo-Json -Depth 30 -Compress).Contains($firstToken)) 'The gateway received the backend token.'
        } else {
            Assert ($tokens.Count -eq 1 -and $tokens[0].value -ceq $firstToken) "The $($manifest.tags.vliteHaRole) does not carry the generation's backend token."
        }
    }
    Assert (-not [IO.File]::ReadAllText($statePath).Contains($firstToken) -and -not $initialOutput.Contains($firstToken)) 'The backend token reached the deployment state or the deploy output.'
    # The writer archive-target secret is derived from the store binding and the private state
    # records the binding it was derived from (the restart drift check below re-reads the store).
    $writerArchive = $script:captured[0].properties.configuration.secrets |
        Where-Object { $_.name -ceq 'archive-target-g7' } | Select-Object -ExpandProperty value
    Assert ($writerArchive -ceq '{"account":"teststorage","auth":"managed_identity","client_id":"test-writer-client","container":"test-data","coordination_container":"test-coordination","prefix":"test/tenant/"}') "Writer archive target is not the store binding: $writerArchive"
    $recordedArchive = (Read-VLiteHaPrivateJson $statePath).ArchiveBinding
    $responseText = [IO.File]::ReadAllText((Join-Path $archive.Dir 'response.json'))
    Assert ($recordedArchive.deploymentId -ceq 'test-ha' -and $recordedArchive.tenantId -ceq ('a' * 32) -and
        $recordedArchive.operationId -ceq ('b' * 32) -and $recordedArchive.requestDigest -ceq ('c' * 64) -and
        $recordedArchive.generation -eq 1 -and
        $recordedArchive.bindingSha256 -ceq (Get-VLiteHaSha256Hex ([Text.UTF8Encoding]::new($false).GetBytes($responseText)))) 'Deployment state must record the store archive binding.'
    # The reader archive-target secret is the same store binding under the reader's own identity, and
    # the reader consumer refuses any other location, extra key, foreign or bound-writer identity.
    $readerArchive = @($script:captured | Where-Object { $_.tags.vliteHaRole -ceq 'reader' })[0].properties.configuration.secrets |
        Where-Object { $_.name -ceq 'archive-target-g7' } | Select-Object -ExpandProperty value
    Assert ($readerArchive -ceq '{"account":"teststorage","auth":"managed_identity","client_id":"test-reader-client","container":"test-data","coordination_container":"test-coordination","prefix":"test/tenant/"}') "Reader archive target is not the store binding: $readerArchive"
    $storeBinding = ($responseText | ConvertFrom-Json -AsHashtable).archive_target
    Assert-VLiteHaReaderArchiveSecret $storeBinding $readerArchive 'test-reader-client'
    $readerRefusals = @(
        @{ Edit = { param($s) $s.prefix = 'test/other/' }; Error = 'secret_materialization_archive_mismatch' },
        @{ Edit = { param($s) $s.container = 'test-control' }; Error = 'secret_materialization_archive_mismatch' },
        @{ Edit = { param($s) $s.Remove('coordination_container') }; Error = 'secret_materialization_archive_mismatch' },
        @{ Edit = { param($s) $s.endpoint = 'https://elsewhere.invalid' }; Error = 'secret_materialization_archive_mismatch' },
        @{ Edit = { param($s) $s.client_id = 'test-writer-client' }; Error = 'secret_materialization_archive_identity_mismatch' },
        @{ Edit = { param($s) $s.client_id = 'other-client' }; Error = 'secret_materialization_archive_identity_mismatch' }
    )
    foreach ($case in $readerRefusals) {
        $secret = $readerArchive | ConvertFrom-Json -AsHashtable
        & $case.Edit $secret
        Assert-Throws { Assert-VLiteHaReaderArchiveSecret $storeBinding ($secret | ConvertTo-Json -Compress) 'test-reader-client' } $case.Error
    }
    Assert-Throws { Assert-VLiteHaReaderArchiveSecret $storeBinding $writerArchive 'test-writer-client' } 'secret_materialization_archive_identity_mismatch'
    # The reader control target is the same record's projection under the reader identity, never the
    # shared control-plane store target; the writer and gateway keep the operator ControlTarget.
    $controlSecret = { param($Role) @($script:captured | Where-Object { $_.tags.vliteHaRole -ceq $Role })[0].properties.configuration.secrets |
        Where-Object { $_.name -ceq 'control-target-g7' } | Select-Object -ExpandProperty value }
    $readerControl = & $controlSecret 'reader'
    Assert ($readerControl -ceq '{"account":"teststorage","auth":"managed_identity","client_id":"test-reader-client","container":"test-reader-control","coordination_container":"test-reader-control-coordination","prefix":"test/tenant/"}') "Reader control target is not the store projection: $readerControl"
    Assert ((& $controlSecret 'writer') -ceq '{"account":"teststorage","auth":"managed_identity","client_id":"test-writer-client","container":"test-control","coordination_container":"test-control-coordination","prefix":"test/control/"}') 'Writer control target must stay the operator ControlTarget.'
    Assert ((& $controlSecret 'gateway') -ceq '{"account":"teststorage","auth":"managed_identity","client_id":"test-gateway-client","container":"test-control","coordination_container":"test-control-coordination","prefix":"test/control/"}') 'Gateway control target must stay the operator ControlTarget.'
    Assert (@($script:calls | Where-Object { $_ -match '^storage container show .*--name test-reader-control(-coordination)? ' }).Count -eq 2) 'Deploy did not verify the projection containers.'
    $originalMaterial = [IO.File]::ReadAllText($generationPath)
    $originalState = [IO.File]::ReadAllText($statePath)
    $ownedApps = $script:apps.Clone()
    $legacyReader = $ownedApps['test-reader'].properties.configuration.secrets |
        Where-Object { $_.name -ceq 'reader-config-g7' } | Select-Object -ExpandProperty value |
        ConvertFrom-Json -AsHashtable
    Assert (-not $legacyReader.Contains('isolated_pins')) 'Legacy deploy must not emit isolated_pins.'

    Reset-Mock; $script:apps = $ownedApps.Clone()
    Assert-Throws { Invoke-VLiteHaDeployment $isolatedDeploy } 'Generation-suffixed configuration is immutable'
    Assert-NoMutation

    $legacyRoot = $script:testRoot
    try {
        $script:testRoot = Join-Path $legacyRoot 'isolated-reader'
        Set-VLitePrivateDirectory $script:testRoot
        Reset-Mock -FreshWriter
        $isolatedInitial = $initial.Clone(); $isolatedInitial.IsolatedReaderPins = $true
        Invoke-VLiteHaDeployment $isolatedInitial -WarningAction SilentlyContinue
        $readerPins = $script:apps['test-reader'].properties.configuration.secrets |
            Where-Object { $_.name -ceq 'reader-config-g7' } | Select-Object -ExpandProperty value |
            ConvertFrom-Json -AsHashtable
        Assert ($readerPins.isolated_pins -is [bool] -and $readerPins.isolated_pins) 'Deploy dropped the reader pin opt-in.'
        Assert (($script:captured.tags.vliteHaRole -join ',') -ceq 'writer,writer,reader,gateway') 'Isolated pins changed app rollout order.'
        Assert (-not @($script:calls | Where-Object { $_ -match '^role (assignment|definition) (create|update)' }).Count) 'Deployment attempted to grant permissions.'
        # W-AUTH: another deployment's first deploy draws its own token, never derived from shared material.
        $isolatedToken = (Read-VLiteHaPrivateJson (Join-Path (Get-VLiteHaStateRoot) 'azure-ha' 'test-sub' 'test-rg' 'test-ha' 'generation-g7.json'))['backend-token-g7']
        Assert ($isolatedToken -is [string] -and $isolatedToken -cmatch '\A[0-9a-f]{64}\z' -and $isolatedToken -cne $firstToken) 'Another deployment''s first deploy did not draw its own backend token.'
    } finally { $script:testRoot = $legacyRoot }

    Reset-Mock; $script:apps = $ownedApps.Clone()
    Invoke-VLiteHaDeployment $config -WarningAction SilentlyContinue
    Assert (($script:captured.tags.vliteHaRole -join ',') -ceq 'writer,reader,gateway') 'Update order changed.'
    Assert (@($script:calls | Where-Object { $_ -match '^containerapp update ' }).Count -eq 3) 'Existing apps did not use update.'
    Assert ($script:captured[0].properties.template.containers[0].args -notcontains '--create-if-missing') 'Restart retained initialization.'
    Assert ([IO.File]::ReadAllText($generationPath) -ceq $originalMaterial) 'Rerun rotated immutable material.'
    # W-AUTH (ruling B): the rerun reuses the generation's token byte for byte and draws none.
    foreach ($manifest in $script:captured) {
        $tokens = @($manifest.properties.configuration.secrets | Where-Object { $_.name -ceq 'backend-token-g7' })
        Assert (($manifest.tags.vliteHaRole -ceq 'gateway' -and $tokens.Count -eq 0) -or
            ($manifest.tags.vliteHaRole -cne 'gateway' -and $tokens.Count -eq 1 -and $tokens[0].value -ceq $firstToken)) "The rerun's $($manifest.tags.vliteHaRole) does not reuse the generation's backend token."
    }
    $updateIndex = $script:calls.FindIndex([Predicate[string]]{ param($s) $s -match '^containerapp update ' })
    foreach ($revision in @('old-a', 'old-b')) {
        $index = $script:calls.FindIndex([Predicate[string]]{ param($s) $s -match "revision deactivate .*--revision $revision$" })
        Assert ($index -ge 0 -and $index -lt $updateIndex) 'Not all active revisions stopped before update.'
    }
    foreach ($revision in @('old-a', 'old-b', 'old-inactive')) {
        $index = $script:calls.FindIndex([Predicate[string]]{ param($s) $s -match "replica list .*--revision $revision$" })
        Assert ($index -ge 0 -and $index -lt $updateIndex -and $script:stopChecks[$revision]) 'Every revision must have zero replicas before update.'
    }
    $lastDeactivate = $script:calls.FindLastIndex([Predicate[string]]{ param($s) $s -match 'revision deactivate ' })
    $firstReplica = $script:calls.FindIndex([Predicate[string]]{ param($s) $s -match 'replica list ' })
    Assert ($lastDeactivate -lt $firstReplica) 'Replica drain began before deactivating every active revision.'
    Assert ($script:qualificationCalls -eq 2) 'Missing post-stop authority gate.'
    Assert-NoManifests
    foreach ($case in @('busy', 'apply-failure', 'unready', 'two-writers', 'post-stop', 'missing-state', 'missing-generation', 'changed-generation', 'reinitialize',
        'archive-rebound', 'archive-replaced-tenant', 'archive-regenerated', 'archive-retargeted', 'archive-provenance-missing', 'archive-provenance-tampered',
        'reader-archive-tampered', 'projection-moved', 'projection-unbound', 'reader-control-tampered',
        'token-missing', 'token-uppercase', 'token-short', 'token-long', 'token-newline', 'token-nonhex', 'token-empty', 'token-number')) {
        Reset-Mock; $script:apps = $ownedApps.Clone()
        $candidate = $config.Clone()
        $pattern = ''
        switch ($case) {
            'busy' { $script:busy = $true; $pattern = 'Refusing a second database owner' }
            'apply-failure' { $script:failApply = $true; $pattern = 'Simulated apply failure' }
            'unready' { $script:unready = $true; $pattern = 'Exact HA revision replicas did not become ready' }
            # Writer scale is pinned min=max=1: two ready replicas of the new revision are refused, not announced ready.
            'two-writers' { $script:extraWriterReplicas = 1; $pattern = 'exactly one writer replica of test-writer--\S+; found 2' }
            'post-stop' { $script:postStopBlocked = $true; $pattern = 'authority CAS refused' }
            'missing-state' { Remove-Item -LiteralPath $statePath; $pattern = 'Original deployment state is missing' }
            'missing-generation' { Remove-Item -LiteralPath $generationPath; $pattern = 'Original generation material is missing' }
            'changed-generation' { $candidate.SecretGeneration = 8; $pattern = 'binding/generation differs' }
            'reinitialize' {
                $candidate.InitializeTenant = $true; $candidate.Dimensions = 8; $candidate.CreateFormat = 4
                $pattern = 'brand-new deployment'
            }
            # Restart: the store link is re-read and must still be the one this state was derived from.
            'archive-rebound' { Set-ArchiveEdit { param($b) $b.operation_id = 'd' * 32 }; $pattern = 'secret_materialization_archive_drift' }
            'archive-replaced-tenant' { Set-ArchiveEdit { param($b) $b.tenant_id = 'e' * 32 }; $pattern = 'secret_materialization_archive_drift' }
            'archive-regenerated' { Set-ArchiveEdit { param($b) $b.generation = 2 }; $pattern = 'secret_materialization_archive_drift' }
            'archive-retargeted' {
                Set-ArchiveEdit { param($b) $b.prefix = 'test/other/' }
                $candidate.ArchiveTarget = $config.ArchiveTarget.Clone(); $candidate.ArchiveTarget.prefix = 'test/other/'
                $pattern = 'secret_materialization_archive_drift|immutable'
            }
            'archive-provenance-missing' {
                $stateValue = Read-VLiteHaPrivateJson $statePath; $stateValue.Remove('ArchiveBinding')
                Remove-Item -LiteralPath $statePath; Write-VLiteHaPrivateJson $statePath $stateValue
                $pattern = 'secret_materialization_archive_drift'
            }
            'archive-provenance-tampered' {
                $stateValue = Read-VLiteHaPrivateJson $statePath; $stateValue.ArchiveBinding.operationId = 'd' * 32
                Remove-Item -LiteralPath $statePath; Write-VLiteHaPrivateJson $statePath $stateValue
                $pattern = 'secret_materialization_archive_drift'
            }
            # Restart: retained reader material naming a bound writer identity is never reused.
            'reader-archive-tampered' {
                $material = Read-VLiteHaPrivateJson $generationPath
                $material['reader-archive-target-g7'] = $writerArchive
                Remove-Item -LiteralPath $generationPath; Write-VLiteHaPrivateJson $generationPath $material
                $pattern = 'immutable'
            }
            # Restart: a moved or since-unbound projection is drift/refusal, and retained reader control
            # material pointing at the shared control-plane store is never reused.
            'projection-moved' {
                Set-ArchiveEdit { param($b) $b.control_projection.container = 'test-reader-control-moved' }
                $pattern = 'secret_materialization_archive_drift'
            }
            'projection-unbound' {
                Set-ArchiveEdit { param($b) $b.control_projection = $null }
                $pattern = 'secret_materialization_archive_projection_unbound'
            }
            'reader-control-tampered' {
                $material = Read-VLiteHaPrivateJson $generationPath
                $shared = $config.ControlTarget.Clone(); $shared.client_id = 'test-reader-client'
                $material['reader-control-target-g7'] = ConvertTo-VLiteHaOrderedValue $shared | ConvertTo-Json -Compress
                Remove-Item -LiteralPath $generationPath; Write-VLiteHaPrivateJson $generationPath $material
                $pattern = 'immutable'
            }
            # W-AUTH (ruling B): a rerun never draws a token. Material without the generation's token, or with one
            # changed to any other shape, refuses before an app is touched.
            { $_ -clike 'token-*' } {
                $material = Read-VLiteHaPrivateJson $generationPath
                $pattern = 'Original generation material has a malformed backend token \(not 64 lowercase hexadecimal characters\); use the reviewed manual rotation procedure'
                switch ($case) {
                    'token-missing' {
                        $material.Remove('backend-token-g7')
                        $pattern = 'Original generation material lacks the backend token; use the reviewed manual rotation procedure'
                    }
                    'token-uppercase' { $material['backend-token-g7'] = 'ABCDEF0123456789' * 4 }
                    'token-short' { $material['backend-token-g7'] = $firstToken.Substring(1) }
                    'token-long' { $material['backend-token-g7'] = $firstToken + 'a' }
                    'token-newline' { $material['backend-token-g7'] = "$firstToken`n" }
                    'token-nonhex' { $material['backend-token-g7'] = $firstToken.Substring(1) + 'g' }
                    'token-empty' { $material['backend-token-g7'] = ''; $pattern = 'Invalid original immutable generation material' }
                    'token-number' { $material['backend-token-g7'] = 7; $pattern = 'Invalid original immutable generation material' }
                }
                Remove-Item -LiteralPath $generationPath; Write-VLiteHaPrivateJson $generationPath $material
            }
        }
        try {
            Assert-Throws { Invoke-VLiteHaDeployment $candidate } $pattern
            Assert-NoManifests
            if ($case -notin @('apply-failure', 'unready', 'two-writers')) {
                Assert (-not @($script:calls | Where-Object { $_ -match '^containerapp (create|update) ' }).Count) "$case updated an app."
            } else {
                Assert ($script:captured.Count -eq 1 -and $script:captured[0].tags.vliteHaRole -ceq 'writer') 'Failure did not stop subsequent app rollout.'
            }
            if ($case -ceq 'two-writers') {
                Assert ($script:calls[-1] -match '^containerapp replica list --subscription .*--name test-writer --revision test-writer--' -and
                    @($script:calls -match '^containerapp replica list --subscription ').Count -eq 1) "Two writers were not refused on the first readiness poll: $($script:calls -join ' | ')"
            }
            foreach ($a in $script:allArgv) {
                $text = $a -join ' '
                foreach ($value in $script:allSecretValues) {
                    Assert (-not $text.Contains($value)) 'Secret/config value leaked into argv.'
                }
                Assert ($text -notmatch '--secrets|keys list|account set|--overwrite|revision activate') 'Forbidden operation or credential argv.'
            }
            Assert (-not @($script:calls | Where-Object { $_ -match 'revision activate|rollback' }).Count) 'Failure reactivated old writer.'
        } finally {
            if ($case -like 'archive-provenance-*') { Remove-Item -LiteralPath $statePath }
            if ($case -cin @('reader-archive-tampered', 'reader-control-tampered') -or $case -clike 'token-*') { Remove-Item -LiteralPath $generationPath }
            if (-not (Test-Path -LiteralPath $statePath)) { [IO.File]::WriteAllText($statePath, $originalState) }
            if (-not (Test-Path -LiteralPath $generationPath)) { [IO.File]::WriteAllText($generationPath, $originalMaterial) }
        }
    }
    Assert ($script:unexpected.Count -eq 0) 'An unexpected Azure operation was attempted.'
} finally {
    ${function:Assert-VLiteHaQualification} = $realQualification
    if (Test-Path -LiteralPath $script:testRoot) { Remove-Item -LiteralPath $script:testRoot -Recurse -Force }
    if (Test-Path -LiteralPath $script:archiveRoot) { Remove-Item -LiteralPath $script:archiveRoot -Recurse -Force }
}
Write-Host 'HA native assertions and recording-mock deployment safety tests passed; no Azure access.'
