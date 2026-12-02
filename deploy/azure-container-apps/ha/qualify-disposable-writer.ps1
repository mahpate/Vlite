#Requires -Version 5.1
<#
Offline S8 input/plan and exact-ID transport primitives. No live transport exists.
CLI: -Mode ValidateInputs|Plan|Run -Manifest <external s8-inputs.json>.
Schema s8-inputs/version 1 is exercised in the adjacent fixture: seven slices
with source mappings, passing/count records and failing-first records; nine
configuration/help file digests; exact originals/ME_ and temporary allowlists;
explicit identity, limits, retention and approval records. Paths in retained
records are relative to the external manifest directory. Source mappings are
repository-relative Git paths, hashed from exact Git blobs (not text pipelines).
Input validation checks artifacts, not the truth of an approval or test report.
The isolated seam and S2-S7 semantic/barrier interfaces still require review.

createdAt is offset-bearing, at most one hour old/five minutes ahead; expires
is derived from it, never from a later Plan call. Required slice artifact IDs:
S1 property/interleavings; S2 preparedImage/privateRoot/profileDescriptor/
bootstrapReceipt/cli; S3 archiveAuthorization/dataAdmission/budgetAccounting;
S4 readerEnrollment/routing; S5 lifecycleHold/operationReconciliation/regressions;
S6 quarantine; S7 twoProcess/template/integration. Each artifact maps
id/path/symbol/sha/sha256; each test maps selector/artifactIds/expected/passed/
ignored/record. Records map path/sha256. Exact selectors are owner inputs,
not inferred CLI/test names. Configuration schema semantics remain an S2-S7
interface, not a claim established by hashing their bytes.

Transport requests are Inventory, GetExact(id), DeleteExact(id), explicitly
subscription/RG-scoped. Inventory returns complete/resources/groups/assignments/
routes/safety/sharedReferences. GETs return id/status/settled and, for Present,
operationId/planSha256/bodySha256/tags. "settled" must represent reconciled
provider operations, not just HTTP success. Persistence callbacks must append
and fsync exact ledger records outside the checkout; failure blocks dispatch.
Cleanup preconditions are trusted controller observations bound to planSha256
and the exported evidenceManifestSha256, never WriterFenceProof/ActuatorStopped.
#>
[CmdletBinding()]
param(
    [ValidateSet('ValidateInputs', 'Plan', 'Run')][string]$Mode = 'ValidateInputs',
    [Alias('Manifest')][string]$InputManifest
)

. (Join-Path $PSScriptRoot 's8-disposable-writer-evidence.ps1')
$script:VLiteS8Subscription = '82506e98-9fdb-41f5-ab67-031005041a26'
$script:VLiteS8Group = 'vlite-ha-test-20261126'
$script:VLiteS8Root = "/subscriptions/$script:VLiteS8Subscription/resourceGroups/$script:VLiteS8Group"
$script:VLiteS8Repo = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\..\..'))

function Invoke-VLiteS8Git([string[]]$Arguments, [switch]$Bytes) {
    foreach ($argument in $Arguments) {
        if ($argument -match '["\r\n]') { throw 'unsafe git argument' }
    }
    $info = [Diagnostics.ProcessStartInfo]::new()
    $info.FileName = 'git'
    $info.WorkingDirectory = $script:VLiteS8Repo
    $info.Arguments = (($Arguments | ForEach-Object { '"' + $_ + '"' }) -join ' ')
    $info.UseShellExecute = $false
    $info.CreateNoWindow = $true
    $info.RedirectStandardOutput = $true
    $info.RedirectStandardError = $true
    $process = [Diagnostics.Process]::new()
    $process.StartInfo = $info
    $buffer = [IO.MemoryStream]::new()
    try {
        $null = $process.Start()
        $errorRead = $process.StandardError.ReadToEndAsync()
        $process.StandardOutput.BaseStream.CopyTo($buffer)
        $process.WaitForExit()
        $errorText = $errorRead.GetAwaiter().GetResult()
        if ($process.ExitCode -ne 0) { throw "git $($Arguments[0]) failed: $errorText" }
        if ($Bytes) { return ,$buffer.ToArray() }
        return [Text.Encoding]::UTF8.GetString($buffer.ToArray()).TrimEnd("`r", "`n")
    } finally { $buffer.Dispose(); $process.Dispose() }
}

function Get-VLiteS8GitHash([string]$Sha, [string]$Path) {
    if ($Sha -cnotmatch '\A[0-9a-f]{40}\z' -or $Path -cnotmatch '\A[A-Za-z0-9_.-]+(?:/[A-Za-z0-9_.-]+)*\z' -or
        $Path -match '(^|/)\.\.?(/|$)') { throw 'malformed source SHA/path' }
    Get-VLiteS8Sha256 (Invoke-VLiteS8Git @('cat-file', 'blob', "${Sha}:$Path") -Bytes)
}

function Get-VLiteS8LocalState {
    @{ head = (Invoke-VLiteS8Git @('rev-parse', '--verify', 'HEAD'))
        dirty = [bool](Invoke-VLiteS8Git @('status', '--porcelain', '--untracked-files=all')) }
}

function Assert-VLiteS8Originals($Originals, [string]$ManagedGroupId) {
    if ($Originals -isnot [array] -or $Originals.Count -ne 7) { throw 'baseline requires exact seven originals' }
    $expectedTypes = @{
        'Microsoft.App/containerApps' = 1; 'Microsoft.App/managedEnvironments' = 2
        'Microsoft.Network/networkSecurityGroups' = 2; 'Microsoft.Network/virtualNetworks' = 1
        'Microsoft.OperationalInsights/workspaces' = 1
    }
    $counts = @{}
    $ids = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
    foreach ($item in $Originals) {
        if ($item -isnot [Collections.IDictionary] -or $item.type -isnot [string] -or $item.name -isnot [string] -or
            $item.name -cnotmatch '\A[A-Za-z0-9][A-Za-z0-9_.-]*\z' -or -not $expectedTypes.ContainsKey($item.type) -or
            $item.id -cne "$script:VLiteS8Root/providers/$($item.type)/$($item.name)" -or -not $ids.Add($item.id)) {
            throw 'baseline original ID/type/name mismatch or duplicate'
        }
        $counts[$item.type]++
    }
    foreach ($type in $expectedTypes.Keys) {
        if ($counts[$type] -ne $expectedTypes[$type]) { throw "baseline original type count mismatch: $type" }
    }
    if ($ManagedGroupId -cnotmatch ("\A/subscriptions/" + $script:VLiteS8Subscription + '/resourceGroups/ME_[A-Za-z0-9_.-]+\z')) {
        throw 'baseline managed ME_ group ID missing or malformed'
    }
}

function Test-VLiteS8Inputs {
    param($Inputs, [string]$InputRoot, [Collections.IDictionary]$LocalState)
    $reasons = [Collections.Generic.List[string]]::new()
    $sourceHashes = @{}
    $ancestors = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    function Check-Ancestor([string]$Sha) {
        if ($ancestors.Add($Sha)) { $null = Invoke-VLiteS8Git @('merge-base', '--is-ancestor', $Sha, $Inputs.candidateSha) }
    }
    function Source-Hash([string]$Sha, [string]$Path) {
        $key = "${Sha}:$Path"
        if (-not $sourceHashes.ContainsKey($key)) { $sourceHashes[$key] = Get-VLiteS8GitHash $Sha $Path }
        return $sourceHashes[$key]
    }
    function Require($Value, [string]$Label) {
        if ($null -eq $Value -or ($Value -is [string] -and [string]::IsNullOrWhiteSpace($Value))) {
            throw "missing required input: $Label"
        }
    }
    function Check-Fields($Object, [string[]]$Fields, [string]$Label) {
        if ($Object -isnot [Collections.IDictionary]) { throw "missing object: $Label" }
        foreach ($field in $Fields) { Require $Object[$field] "$Label.$field" }
    }
    function Check-Sha($Value, [string]$Label) {
        if ($Value -isnot [string] -or $Value -cnotmatch '\A[0-9a-f]{40}\z') { throw "$Label must be a full lowercase Git SHA" }
    }
    function Check-Placeholders($Value, [string]$Label) {
        if ($Value -is [Collections.IDictionary]) {
            foreach ($key in $Value.Keys) { Check-Placeholders $Value[$key] "$Label.$key" }
        } elseif ($Value -is [array]) {
            foreach ($item in $Value) { Check-Placeholders $item $Label }
        } elseif ($Value -is [string] -and
            ($Value -match '(?i)(<[^>]*>|\$\{|\{\{|UNVERIFIED|PLACEHOLDER|\bTODO\b|\bTBD\b|\bREPLACE[_ -]?ME\b)' -or
                [string]::IsNullOrWhiteSpace($Value))) { throw "unresolved placeholder/empty input: $Label" }
    }
    function Check-Record($Record, [string]$Label) {
        Check-Fields $Record @('path', 'sha256') $Label
        Assert-VLiteS8Hash $Record.sha256 "$Label.sha256"
        $path = Resolve-VLiteS8EvidencePath $InputRoot $Record.path
        if ((Get-VLiteS8Sha256 ([IO.File]::ReadAllBytes($path))) -cne $Record.sha256) { throw "$Label hash mismatch" }
    }
    function Check-Source($Artifact, [string]$Sha, [string]$Label) {
        Check-Fields $Artifact @('path', 'symbol', 'sha', 'sha256') $Label
        Check-Sha $Artifact.sha "$Label.sha"
        Assert-VLiteS8Hash $Artifact.sha256 "$Label.sha256"
        if ($Artifact.sha -cne $Sha) { throw "$Label source SHA mismatch" }
        if ((Source-Hash $Inputs.candidateSha $Artifact.path) -cne $Artifact.sha256 -or
            (Source-Hash $Artifact.sha $Artifact.path) -cne $Artifact.sha256) { throw "$Label source hash mismatch" }
    }
    try {
        Check-Fields $Inputs @('schema', 'version', 'createdAt', 'candidateSha', 'harnessSha', 'runId', 'image', 'collector',
            'protocolVersion', 'profileVersion', 'slices', 'configurations', 'identity', 'testHook', 'infrastructure',
            'limits', 'retention', 'approvals', 'flags') 's8-inputs'
        if ($Inputs.schema -cne 's8-inputs' -or ($Inputs.version -isnot [int] -and $Inputs.version -isnot [long]) -or $Inputs.version -ne 1) {
            throw 'unknown s8-inputs schema/version'
        }
        Check-Placeholders $Inputs 's8-inputs'
        $created = ConvertTo-VLiteS8InputTime $Inputs.createdAt
        $now = [DateTimeOffset]::UtcNow
        if (($now - $created).TotalSeconds -gt 3600 -or ($created - $now).TotalSeconds -gt 300) {
            throw 's8-inputs createdAt stale/future (one hour age, five minute skew)'
        }
        Check-Sha $Inputs.candidateSha 'candidateSha'
        Check-Sha $Inputs.harnessSha 'harnessSha'
        if ($Inputs.runId -cnotmatch '\A[0-9a-f]{12}\z') { throw 'runId must be 12 lowercase hex characters' }
        if ($null -eq $LocalState) { $LocalState = Get-VLiteS8LocalState }
        if ($LocalState.dirty -isnot [bool] -or $LocalState.dirty) { throw 'dirty/unverified campaign checkout' }
        if ($LocalState.head -cne $Inputs.candidateSha) { throw 'candidateSha does not match local HEAD' }
        Check-Ancestor $Inputs.harnessSha
        Check-Fields $Inputs.image @('reference', 'platform', 'provenance', 'buildContextSha256') 'image'
        if (-not (Test-VLiteS8ImageReference $Inputs.image.reference) -or
            $Inputs.image.platform -cne 'linux/amd64') { throw 'image must be repository@sha256 digest for linux/amd64' }
        Assert-VLiteS8Hash $Inputs.image.buildContextSha256 'image.buildContextSha256'
        Check-Record $Inputs.image.provenance 'image.provenance'
        Check-Fields $Inputs.collector @('name', 'version', 'path', 'sha256') 'collector'
        Assert-VLiteS8Hash $Inputs.collector.sha256 'collector.sha256'
        Check-Record $Inputs.collector 'collector'
        foreach ($flag in '--serve-mode', '--gateway-trust-file', '--authority-target-file', '--archive-policy-file', '--reader-apply-file') {
            if ($Inputs.flags -isnot [array] -or $flag -cnotin $Inputs.flags) { throw "missing runtime flag: $flag" }
        }
        Check-Fields $Inputs.identity @('deploymentId', 'tenantId', 'incarnationId', 'authorityId', 'lineage', 'profileSha256') 'identity'
        Assert-VLiteS8Hash $Inputs.identity.profileSha256 'identity.profileSha256'
        Check-Fields $Inputs.configurations @('profile', 'writer', 'archiveAuthority', 'trustGateway', 'reader', 'lifecycleFault',
            'capacity', 'budget', 'localImageHelp') 'configurations'
        foreach ($name in $Inputs.configurations.Keys) { Check-Record $Inputs.configurations[$name] "configurations.$name" }
        if ($Inputs.identity.profileSha256 -cne $Inputs.configurations.profile.sha256) { throw 'profile digest/identity mismatch' }
        Check-Fields $Inputs.slices @('S1', 'S2', 'S3', 'S4', 'S5', 'S6', 'S7') 'slices'
        $requiredArtifacts = @{
            S1 = @('property', 'interleavings')
            S2 = @('preparedImage', 'privateRoot', 'profileDescriptor', 'bootstrapReceipt', 'cli')
            S3 = @('archiveAuthorization', 'dataAdmission', 'budgetAccounting')
            S4 = @('readerEnrollment', 'routing')
            S5 = @('lifecycleHold', 'operationReconciliation', 'regressions')
            S6 = @('quarantine')
            S7 = @('twoProcess', 'template', 'integration')
        }
        foreach ($slice in 'S1', 'S2', 'S3', 'S4', 'S5', 'S6', 'S7') {
            $row = $Inputs.slices[$slice]
            Check-Fields $row @('sha', 'artifacts', 'tests', 'failingFirst') $slice
            Check-Sha $row.sha "$slice.sha"
            Check-Ancestor $row.sha
            if ($row.artifacts -isnot [array] -or $row.artifacts.Count -eq 0) { throw "$slice artifact mappings missing" }
            $ids = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
            foreach ($artifact in $row.artifacts) {
                Require $artifact.id "$slice.artifact.id"
                if (-not $ids.Add($artifact.id)) { throw "$slice duplicate artifact ID" }
                Check-Source $artifact $row.sha "$slice.$($artifact.id)"
            }
            foreach ($id in $requiredArtifacts[$slice]) {
                if (-not $ids.Contains($id)) { throw "$slice missing logical artifact mapping: $id" }
            }
            if ($row.tests -isnot [array] -or $row.tests.Count -eq 0) { throw "$slice exact tests missing" }
            $covered = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
            foreach ($test in $row.tests) {
                Check-Fields $test @('selector', 'artifactIds', 'expected', 'passed', 'ignored', 'record') "$slice.tests"
                if (($test.expected -isnot [int] -and $test.expected -isnot [long]) -or $test.expected -le 0 -or
                    ($test.passed -isnot [int] -and $test.passed -isnot [long]) -or $test.passed -ne $test.expected -or
                    ($test.ignored -isnot [int] -and $test.ignored -isnot [long]) -or $test.ignored -ne 0) {
                    throw "$slice test count mismatch/not passed"
                }
                if ($test.artifactIds -isnot [array]) { throw "$slice test artifactIds must be an array" }
                foreach ($id in $test.artifactIds) {
                    if (-not $ids.Contains($id)) { throw "$slice test refers to unknown artifact ID: $id" }
                    $null = $covered.Add($id)
                }
                Check-Record $test.record "$slice.tests.$($test.selector)"
            }
            foreach ($id in $ids) {
                if (-not $covered.Contains($id)) { throw "$slice missing mapped tests for artifact: $id" }
            }
            Check-Record $row.failingFirst "$slice.failingFirst"
        }
        Check-Source $Inputs.testHook $Inputs.candidateSha 'testHook'
        if ($Inputs.testHook.isolated -isnot [bool] -or -not $Inputs.testHook.isolated -or
            $Inputs.testHook.productionMutation -isnot [bool] -or $Inputs.testHook.productionMutation -or
            $Inputs.testHook.mintsStoppedProof -isnot [bool] -or $Inputs.testHook.mintsStoppedProof) {
            throw 'approved isolated P-test seam required (no production mutation/stopped proof)'
        }
        Check-Fields $Inputs.infrastructure @('subscriptionId', 'resourceGroup', 'originals', 'managedGroupId',
            'environmentId', 'resources', 'grants') 'infrastructure'
        if ($Inputs.infrastructure.subscriptionId -cne $script:VLiteS8Subscription -or
            $Inputs.infrastructure.resourceGroup -cne $script:VLiteS8Group) { throw 'infrastructure subscription/RG mismatch' }
        Assert-VLiteS8Originals $Inputs.infrastructure.originals $Inputs.infrastructure.managedGroupId
        if (@($Inputs.infrastructure.originals | Where-Object {
            $_.id -ceq $Inputs.infrastructure.environmentId -and $_.type -ceq 'Microsoft.App/managedEnvironments'
        }).Count -ne 1) { throw 'approved baseline environment mismatch' }
        $null = New-VLiteS8Plan $Inputs
        if (@($Inputs.infrastructure.resources | Where-Object { $_.type -ceq 'Microsoft.ContainerRegistry/registries' }).Count) {
            Check-Record $Inputs.infrastructure.registryApproval 'infrastructure.registryApproval'
        }
        Check-Fields $Inputs.limits @('commitBudget', 'byteBudget', 'reserveBytes', 'maxReplicas', 'costUsd',
            'activeSeconds', 'cleanupSeconds') 'limits'
        foreach ($name in $Inputs.limits.Keys) {
            $value = $Inputs.limits[$name]
            if (($value -isnot [int] -and $value -isnot [long] -and $value -isnot [decimal] -and $value -isnot [double]) -or
                [double]::IsNaN([double]$value) -or [double]::IsInfinity([double]$value) -or $value -le 0) {
                throw "explicit positive limit required: $name"
            }
        }
        Check-Fields $Inputs.retention @('location', 'durationDays', 'acl', 'reviewer') 'retention'
        Check-Record $Inputs.approvals 'approvals'
    } catch { $reasons.Add($_.Exception.Message) }
    return @{ Valid = ($reasons.Count -eq 0); Reasons = @($reasons.ToArray()) }
}

function New-VLiteS8Plan($Inputs) {
    if ($Inputs.infrastructure.subscriptionId -cne $script:VLiteS8Subscription -or
        $Inputs.infrastructure.resourceGroup -cne $script:VLiteS8Group) { throw 'plan subscription/RG mismatch' }
    Assert-VLiteS8Originals $Inputs.infrastructure.originals $Inputs.infrastructure.managedGroupId
    if ($Inputs.runId -cnotmatch '\A[0-9a-f]{12}\z') { throw 'invalid runId' }
    $resources = $Inputs.infrastructure.resources
    $grants = $Inputs.infrastructure.grants
    if ($resources -isnot [array] -or $grants -isnot [array]) { throw 'plan resources/grants must be explicit arrays' }
    $allowed = @{}
    $r = $Inputs.runId
    function Allow([string]$Type, [string]$Name) {
        $id = "$script:VLiteS8Root/providers/$Type/$Name"
        $allowed[$id] = @{ id = $id; type = $Type; name = $Name; parentId = $script:VLiteS8Root }
    }
    foreach ($role in 'w0', 'w1', 'rd', 'gw') { Allow 'Microsoft.App/containerApps' "vha-s8-$r-$role" }
    Allow 'Microsoft.App/jobs' "vha-s8-$r-drv"
    foreach ($role in 'w0', 'w1', 'rd', 'gw', 'drv') { Allow 'Microsoft.ManagedIdentity/userAssignedIdentities' "vha-s8-$r-id-$role" }
    Allow 'Microsoft.Storage/storageAccounts' "vhas8$r"
    $accountId = "$script:VLiteS8Root/providers/Microsoft.Storage/storageAccounts/vhas8$r"
    foreach ($container in 's8-data', 's8-authority', 's8-pins', 's8-control', 's8-reader-control') {
        $allowed["$accountId/blobServices/default/containers/$container"] = @{
            id = "$accountId/blobServices/default/containers/$container"
            type = 'Microsoft.Storage/storageAccounts/blobServices/containers'
            name = "vhas8$r/default/$container"; parentId = "$accountId/blobServices/default"
        }
    }
    if ($Inputs.infrastructure.registryApproval -is [Collections.IDictionary] -and
        $Inputs.infrastructure.registryApproval.path -and $Inputs.infrastructure.registryApproval.sha256) {
        Allow 'Microsoft.ContainerRegistry/registries' "vhas8${r}acr"
    }
    $ids = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
    foreach ($resource in $resources) {
        if ($resource -isnot [Collections.IDictionary] -or $resource.id -isnot [string] -or -not $allowed.ContainsKey($resource.id) -or
            $resource.id -cne $allowed[$resource.id].id -or $resource.type -cne $allowed[$resource.id].type -or
            $resource.name -cne $allowed[$resource.id].name -or
            $resource.parentId -cne $allowed[$resource.id].parentId -or -not $ids.Add($resource.id)) {
            throw 'plan contains duplicate/foreign resource ID or unsupported resource'
        }
        foreach ($original in $Inputs.infrastructure.originals) {
            if ($resource.id -ieq $original.id) { throw 'plan resource is an original' }
        }
    }
    foreach ($resource in $resources) {
        if ($resource.type -ceq 'Microsoft.Storage/storageAccounts/blobServices/containers' -and -not $ids.Contains($accountId)) {
            throw 'plan container missing run-owned parent account'
        }
    }
    foreach ($grant in $grants) {
        if ($grant.scope -isnot [string] -or -not $grant.scope.StartsWith("$script:VLiteS8Root/providers/", [StringComparison]::Ordinal) -or
            $grant.id -cnotmatch ('\A' + [regex]::Escape($grant.scope) + '/providers/Microsoft.Authorization/roleAssignments/' +
                '[0-9a-f]{8}-(?:[0-9a-f]{4}-){3}[0-9a-f]{12}\z') -or
            -not $ids.Add($grant.id)) { throw 'plan grant exact-ID/scope mismatch' }
        if ($grant.scope -cnotin @($resources | ForEach-Object { $_.id })) { throw 'plan grant scope is not a run-owned resource' }
        $scopeEntry = @($resources | Where-Object { $_.id -ceq $grant.scope })[0]
        if ($scopeEntry.type -cnotin @('Microsoft.Storage/storageAccounts/blobServices/containers', 'Microsoft.ContainerRegistry/registries')) {
            throw 'plan grant must use an exact run container or registry scope'
        }
        foreach ($field in 'principalId', 'roleDefinitionId', 'conditionSha256') {
            if ([string]::IsNullOrWhiteSpace($grant[$field])) { throw "plan grant missing $field" }
        }
        Assert-VLiteS8Hash $grant.conditionSha256 'grant condition'
        if ($grant.principalId -cnotmatch '\A[0-9a-f]{8}-(?:[0-9a-f]{4}-){3}[0-9a-f]{12}\z' -or
            $grant.roleDefinitionId -cnotmatch ('\A/subscriptions/' + $script:VLiteS8Subscription +
                '/providers/Microsoft.Authorization/roleDefinitions/[0-9a-f]{8}-(?:[0-9a-f]{4}-){3}[0-9a-f]{12}\z')) {
            throw 'plan grant principal/role definition ID malformed'
        }
    }
    $planHash = Get-VLiteS8Sha256 ([Text.Encoding]::UTF8.GetBytes((ConvertTo-VLiteS8Canonical $Inputs)))
    $grantEntries = @(foreach ($grant in $grants) {
        $copy = ConvertFrom-VLiteS8Json ($grant | ConvertTo-Json -Depth 50)
        $copy.type = 'Microsoft.Authorization/roleAssignments'
        $copy.name = $grant.id.Substring($grant.id.LastIndexOf('/') + 1)
        $copy.parentId = $grant.scope
        $copy
    })
    return @{ runId = $r; planSha256 = $planHash; subscriptionId = $script:VLiteS8Subscription
        resourceGroup = $script:VLiteS8Group; originals = $Inputs.infrastructure.originals
        managedGroupId = $Inputs.infrastructure.managedGroupId; environmentId = $Inputs.infrastructure.environmentId
        resources = $resources; grants = $grantEntries
        expires = (ConvertTo-VLiteS8InputTime $Inputs.createdAt).ToUniversalTime().AddDays(1).ToString('yyyy-MM-ddTHH:mm:ssZ') }
}

function ConvertTo-VLiteS8InputTime($Value) {
    $time = [DateTimeOffset]::MinValue
    if ($Value -isnot [string] -or
        $Value -cnotmatch 'T\d{2}:\d{2}:\d{2}(?:\.\d+)?(?:Z|[+-]\d{2}:\d{2})\z' -or
        -not [DateTimeOffset]::TryParse($Value, [Globalization.CultureInfo]::InvariantCulture,
            [Globalization.DateTimeStyles]::None, [ref]$time)) { throw 'createdAt requires an offset-bearing time' }
    return $time
}

function ConvertTo-VLiteS8Canonical($Value) {
    if ($Value -is [Collections.IDictionary]) {
        $keys = [string[]]@($Value.Keys)
        [Array]::Sort($keys, [StringComparer]::Ordinal)
        $pairs = @(foreach ($key in $keys) {
            ($key | ConvertTo-Json -Compress) + ':' + (ConvertTo-VLiteS8Canonical $Value[$key])
        })
        return '{' + ($pairs -join ',') + '}'
    }
    if ($Value -is [array]) { return '[' + (@(foreach ($item in $Value) { ConvertTo-VLiteS8Canonical $item }) -join ',') + ']' }
    return (ConvertTo-Json -InputObject $Value -Compress -Depth 50)
}

function Invoke-VLiteS8Transport([string]$Mode, [scriptblock]$Transport, [Collections.IDictionary]$Request, $Plan, $Intent) {
    if ($Mode -cne 'Transport') { throw "offline $Mode prohibits Azure transport" }
    if ($null -eq $Transport) { throw 'no Azure transport implemented' }
    if ($Request.action -cnotin @('Inventory', 'GetExact', 'DeleteExact')) { throw 'unsupported/broad transport operation' }
    $Request.subscriptionId = $script:VLiteS8Subscription
    $Request.resourceGroup = $script:VLiteS8Group
    if ($Request.action -cne 'Inventory' -and
        ($Request.id -isnot [string] -or -not $Request.id.StartsWith("$script:VLiteS8Root/providers/", [StringComparison]::Ordinal))) {
        throw 'exact resource ID required; group/broad operations refused'
    }
    if ($Request.action -ceq 'DeleteExact') {
        if ($null -eq $Plan -or $null -eq $Intent) { throw 'ledger-owned delete authorization required' }
        $null = Get-VLiteS8OwnedEntry $Plan $Request.id
        if ($Intent.resourceId -cne $Request.id -or $Intent.planSha256 -cne $Plan.planSha256 -or
            $Intent.runId -cne $Plan.runId -or $Intent.baseline -isnot [bool] -or $Intent.baseline -or
            $Intent.result -cne 'Confirmed' -or $Intent.cleanupState -cne 'Dispatched') {
            throw 'delete is not a dispatched ledger-owned exact ID'
        }
    }
    & $Transport $Request
}

function Read-VLiteS8Baseline($Plan, [scriptblock]$Transport) {
    Assert-VLiteS8Originals $Plan.originals $Plan.managedGroupId
    $inventory = Invoke-VLiteS8Transport Transport $Transport @{ action = 'Inventory'; environmentId = $Plan.environmentId }
    if ($inventory -isnot [Collections.IDictionary] -or $inventory.complete -isnot [bool] -or -not $inventory.complete) {
        throw 'incomplete/truncated baseline inventory'
    }
    foreach ($field in 'resources', 'groups', 'assignments', 'routes', 'sharedReferences') {
        if ($inventory[$field] -isnot [array]) { throw "baseline inventory $field must be a complete array" }
    }
    Assert-VLiteS8Originals $inventory.resources $Plan.managedGroupId
    foreach ($original in $Plan.originals) {
        if (@($inventory.resources | Where-Object {
            $_.id -ceq $original.id -and $_.type -ceq $original.type -and $_.name -ceq $original.name
        }).Count -ne 1) { throw 'baseline original exact ID/type/name mismatch' }
    }
    $seen = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
    foreach ($item in @($inventory.resources) + @($inventory.groups)) {
        if ($item -isnot [Collections.IDictionary] -or $item.id -isnot [string] -or -not $seen.Add($item.id)) {
            throw 'baseline inventory duplicate/malformed ID'
        }
        if ($item.tags -isnot [Collections.IDictionary]) { throw 'baseline inventory missing tags projection' }
        foreach ($key in $item.tags.Keys) {
            if ($key -ieq 'vliteMeasurement') { throw 'baseline measurement tag present' }
        }
    }
    $managed = @($inventory.groups | Where-Object { $_.name -clike 'ME_*' })
    if ($managed.Count -ne 1 -or $managed[0].id -cne $Plan.managedGroupId -or
        $managed[0].id -cne "/subscriptions/$script:VLiteS8Subscription/resourceGroups/$($managed[0].name)") {
        throw 'baseline managed group mismatch'
    }
    if (@($inventory.groups | Where-Object { $_.id -ceq $script:VLiteS8Root }).Count -ne 1) {
        throw 'baseline target group absent from inventory'
    }
    $grantIds = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
    foreach ($grant in $inventory.assignments) {
        if ($grant -isnot [Collections.IDictionary] -or $grant.id -isnot [string] -or
            $grant.scope -isnot [string] -or -not $grantIds.Add($grant.id) -or
            $grant.id -cnotmatch ('\A' + [regex]::Escape($grant.scope.TrimEnd('/')) +
                '/providers/Microsoft.Authorization/roleAssignments/[0-9a-f]{8}-(?:[0-9a-f]{4}-){3}[0-9a-f]{12}\z')) {
            throw 'malformed/duplicate grant inventory ID/scope'
        }
        if ($grant.scope -ieq $script:VLiteS8Root -or
            $grant.scope.StartsWith("$script:VLiteS8Root/", [StringComparison]::OrdinalIgnoreCase)) {
            throw 'baseline RG/descendant grant present'
        }
        if ($grant.scope -ine "/subscriptions/$script:VLiteS8Subscription" -and $grant.scope -cne '/') {
            throw 'foreign/unverified grant scope'
        }
    }
    if ($inventory.routes.Count -ne 0) { throw 'baseline environment HTTP routes present' }
    if ($inventory.sharedReferences.Count -ne 0) { throw 'baseline shared references remain' }
    if ($inventory.safety -isnot [Collections.IDictionary] -or $inventory.safety.Count -eq 0) {
        throw 'baseline safety/config projection missing'
    }
    # Detach the snapshot from a stateful fake or caller-owned mutable collections.
    return (ConvertFrom-VLiteS8Json ($inventory | ConvertTo-Json -Depth 50))
}

function Get-VLiteS8OwnedEntry($Plan, [string]$Id) {
    $entries = @(@($Plan.resources) + @($Plan.grants) | Where-Object { $_.id -ceq $Id })
    if ($entries.Count -ne 1 -or $Id -cnotlike "$script:VLiteS8Root/providers/*" -or
        $Id -cin @($Plan.originals | ForEach-Object { $_.id })) { throw 'ID is not exact plan-owned (or is original)' }
    return $entries[0]
}

function Add-VLiteS8LedgerIntent($Plan, [Collections.Generic.List[object]]$Ledger, [string]$ResourceId,
    [string]$OperationId, [string]$DesiredBodySha256, [scriptblock]$Transport,
    [scriptblock]$Flush = { param($entry) throw 'durable ledger flush callback required before dispatch' }) {
    $entry = Get-VLiteS8OwnedEntry $Plan $ResourceId
    Assert-VLiteS8Hash $DesiredBodySha256 'desired body projection'
    if ([string]::IsNullOrWhiteSpace($OperationId) -or
        @($Ledger | Where-Object { $_.operationId -ceq $OperationId -or $_.resourceId -ieq $ResourceId }).Count) {
        throw 'duplicate/missing ledger operation or resource ID'
    }
    $isGrant = $ResourceId -cin @($Plan.grants | ForEach-Object { $_.id })
    if ($entry.parentId -cne $script:VLiteS8Root -or $isGrant) {
        $parentId = if ($isGrant) { $entry.scope } else { $entry.parentId -replace '/blobServices/default$', '' }
        if (@($Ledger | Where-Object { $_.resourceId -ceq $parentId -and $_.result -ceq 'Confirmed' }).Count -ne 1) {
            throw 'child/grant parent ownership not ledger-confirmed'
        }
    }
    $absent = Invoke-VLiteS8Transport Transport $Transport @{ action = 'GetExact'; id = $ResourceId }
    if ($absent.id -cne $ResourceId -or $absent.status -cne 'Absent' -or $absent.settled -isnot [bool] -or -not $absent.settled) {
        throw 'exact absence preflight unconfirmed; name collision or unknown create'
    }
    $intent = @{ runId = $Plan.runId; planSha256 = $Plan.planSha256; sequence = $Ledger.Count + 1
        operationId = $OperationId; resourceId = $ResourceId; resourceType = $entry.type
        parentId = $entry.parentId; exactName = $entry.name; baseline = $false
        tagsExpected = @{}
        principalId = $entry.principalId; clientId = $entry.clientId; roleDefinitionId = $entry.roleDefinitionId
        scope = $entry.scope; conditionSha256 = $entry.conditionSha256
        requestMethod = 'PUT'; apiVersion = $null; requestId = $null
        startedAtUtc = [DateTimeOffset]::UtcNow.ToString('o'); endedAtUtc = $null
        expectedAbsentObservationHash = (Get-VLiteS8Sha256 ([Text.Encoding]::UTF8.GetBytes((ConvertTo-VLiteS8Canonical $absent))))
        desiredBodySha256 = $DesiredBodySha256; result = 'Planned'; etag = $null
        responseStatus = $null; evidencePaths = @(); cleanupState = 'NotStarted'; cleanupReceiptHash = $null }
    if (-not $isGrant -and $entry.type -cne 'Microsoft.Storage/storageAccounts/blobServices/containers') {
        $intent.tagsExpected = @{ vliteMeasurement = $Plan.runId; vliteMeasurementOwner = 'ha-harness'; vliteMeasurementExpires = $Plan.expires }
    }
    $null = & $Flush $intent
    $Ledger.Add($intent)
    # No create is dispatched by this core. A future dispatcher must flush Dispatched
    # before its request, and append each reconciliation/cleanup transition as well.
    return $intent
}

function Resolve-VLiteS8Operation($Plan, $Intent, [scriptblock]$Transport,
    [scriptblock]$Persist = { param($entry) throw 'durable ledger persist callback required' }) {
    $null = Get-VLiteS8OwnedEntry $Plan $Intent.resourceId
    if ($Intent.runId -cne $Plan.runId -or $Intent.planSha256 -cne $Plan.planSha256 -or $Intent.baseline -ne $false) {
        throw 'foreign ledger identity'
    }
    $readback = Invoke-VLiteS8Transport Transport $Transport @{ action = 'GetExact'; id = $Intent.resourceId }
    if ($readback.id -cne $Intent.resourceId) { throw 'foreign readback identity' }
    if ($Intent.cleanupState -cin @('Dispatched', 'Unknown')) { throw 'Unknown/pending delete requires settled operation reconciliation' }
    $next = ConvertFrom-VLiteS8Json ($Intent | ConvertTo-Json -Depth 50)
    if ($readback.status -ceq 'Present') {
        if ($readback.settled -isnot [bool] -or -not $readback.settled -or $readback.operationId -cne $Intent.operationId -or
            $readback.planSha256 -cne $Plan.planSha256 -or $readback.bodySha256 -cne $Intent.desiredBodySha256) {
            throw 'foreign/conflicting readback identity or body'
        }
        if ($Intent.resourceId -cin @($Plan.resources | ForEach-Object { $_.id })) {
            foreach ($key in $Intent.tagsExpected.Keys) {
                if ($readback.tags[$key] -cne $Intent.tagsExpected[$key]) { throw 'foreign resource ownership tags' }
            }
        }
        $next.result = 'Confirmed'
    } elseif ($readback.status -ceq 'Absent' -and $readback.settled -is [bool] -and $readback.settled -and
        $Intent.result -ceq 'Absent') {
        return $Intent
    } else {
        # A GET 404 cannot exclude a delayed create. Do not retry create or clean up.
        $next.result = 'Unknown'
    }
    $null = & $Persist $next
    $Intent.result = $next.result
    return $Intent
}

function Remove-VLiteS8Run($Plan, [Collections.Generic.List[object]]$Ledger, $Baseline, [scriptblock]$Transport,
    $Preconditions, [scriptblock]$Persist = { param($entry) throw 'durable ledger persist callback required' }) {
    if ($Preconditions -isnot [Collections.IDictionary] -or $Preconditions.planSha256 -cne $Plan.planSha256) {
        throw 'cleanup preconditions (export/process/handle/pin/operation evidence) required'
    }
    foreach ($field in 'evidenceExported', 'processesStopped', 'handlesClosed', 'pinsSettled', 'operationsSettled') {
        if ($Preconditions[$field] -isnot [bool] -or -not $Preconditions[$field]) { throw "cleanup precondition missing: $field" }
    }
    Assert-VLiteS8Hash $Preconditions.evidenceManifestSha256 'cleanup exported evidence manifest'
    foreach ($intent in $Ledger) {
        $null = Get-VLiteS8OwnedEntry $Plan $intent.resourceId
        if ($intent.result -cnotin @('Confirmed', 'Absent') -or $intent.runId -cne $Plan.runId -or
            $intent.planSha256 -cne $Plan.planSha256 -or $intent.baseline -ne $false -or
            $intent.cleanupState -cin @('Dispatched', 'Unknown')) {
            throw 'pending/Unknown/unresolved or foreign ledger; refusing cleanup'
        }
    }
    # Verify the original snapshot before any delete; foreign additions are untouched.
    $current = Invoke-VLiteS8Transport Transport $Transport @{ action = 'Inventory'; environmentId = $Plan.environmentId }
    if ($current.complete -isnot [bool] -or -not $current.complete) { throw 'incomplete cleanup inventory' }
    foreach ($field in 'resources', 'groups', 'assignments', 'routes', 'sharedReferences') {
        if ($current[$field] -isnot [array]) { throw "incomplete cleanup inventory: $field" }
    }
    foreach ($original in $Baseline.resources) {
        if (@($current.resources | Where-Object { $_.id -ceq $original.id -and $_.type -ceq $original.type -and $_.name -ceq $original.name }).Count -ne 1) {
            throw 'baseline original drift; refusing cleanup'
        }
        $shown = @($current.resources | Where-Object { $_.id -ceq $original.id })[0]
        if ($shown.tags -isnot [Collections.IDictionary] -or @($shown.tags.Keys | Where-Object { $_ -ieq 'vliteMeasurement' }).Count) {
            throw 'baseline original tag drift; refusing cleanup'
        }
    }
    if ((ConvertTo-VLiteS8Canonical $current.safety) -cne (ConvertTo-VLiteS8Canonical $Baseline.safety)) {
        throw 'baseline safety projection drift; refusing cleanup'
    }
    $managed = @($current.groups | Where-Object { $_.name -clike 'ME_*' })
    if ($managed.Count -ne 1 -or $managed[0].id -cne $Plan.managedGroupId -or
        $managed[0].name -cne @($Baseline.groups | Where-Object { $_.id -ceq $Plan.managedGroupId })[0].name) {
        throw 'managed group drift; refusing cleanup'
    }
    if ($current.routes.Count -ne 0 -or $current.sharedReferences.Count -ne 0) { throw 'cleanup routes/pins/shared references unsettled' }
    $groupIds = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
    foreach ($group in $current.groups) {
        if ($group.id -isnot [string] -or -not $groupIds.Add($group.id) -or $group.tags -isnot [Collections.IDictionary] -or
            @($group.tags.Keys | Where-Object { $_ -ieq 'vliteMeasurement' }).Count) {
            throw 'cleanup group inventory duplicate/malformed/tagged'
        }
    }
    if (-not $groupIds.Contains($script:VLiteS8Root)) { throw 'cleanup target group missing' }
    $ownedIds = @($Ledger | ForEach-Object { $_.resourceId })
    foreach ($resource in $current.resources) {
        if ($resource.id -cnotin @($Baseline.resources | ForEach-Object { $_.id }) -and $resource.id -cnotin $ownedIds) {
            throw 'foreign cleanup resource left untouched'
        }
    }
    $grantIds = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
    foreach ($grant in $current.assignments) {
        if ($grant.id -isnot [string] -or -not $grantIds.Add($grant.id) -or
            ($grant.id -cnotin @($Baseline.assignments | ForEach-Object { $_.id }) -and $grant.id -cnotin $ownedIds)) {
            throw 'foreign/malformed cleanup grant left untouched'
        }
    }
    # Grant, job, app, identity, registry, storage: dependents before parents.
    $ordered = @($Ledger | Sort-Object @{ Expression = {
        if ($_.resourceId -match '/roleAssignments/') { 0 }
        elseif ($_.resourceId -match '/Microsoft.App/jobs/') { 1 }
        elseif ($_.resourceId -match '/Microsoft.App/containerApps/') { 2 }
        elseif ($_.resourceId -match '/userAssignedIdentities/') { 3 }
        elseif ($_.resourceId -match '/blobServices/default/containers/') { 4 }
        elseif ($_.resourceId -match '/registries/') { 5 } else { 6 }
    } })
    foreach ($intent in $ordered) {
        if ($intent.result -ceq 'Absent') { continue }
        # A parent cannot disappear while an unledgered/delayed child or grant
        # can still exist; an absent ledger entry is not an absence observation.
        $dependents = @(@($Plan.resources) + @($Plan.grants) | Where-Object {
            $_.id.StartsWith($intent.resourceId + '/', [StringComparison]::Ordinal)
        })
        if ($intent.resourceType -cne 'Microsoft.Authorization/roleAssignments') { $dependents += @($Plan.grants) }
        if ($intent.resourceType -cin @('Microsoft.ManagedIdentity/userAssignedIdentities',
            'Microsoft.ContainerRegistry/registries', 'Microsoft.Storage/storageAccounts')) {
            $dependents += @($Plan.resources | Where-Object { $_.type -cin @('Microsoft.App/jobs', 'Microsoft.App/containerApps') })
        }
        foreach ($dependent in $dependents) {
            $state = Invoke-VLiteS8Transport Transport $Transport @{ action = 'GetExact'; id = $dependent.id }
            if ($state.id -cne $dependent.id -or $state.status -cne 'Absent' -or $state.settled -isnot [bool] -or -not $state.settled) {
                throw 'cleanup dependent not confirmed absent; parent retained'
            }
        }
        $null = Resolve-VLiteS8Operation $Plan $intent $Transport $Persist
        if ($intent.result -cne 'Confirmed') { throw 'unresolved cleanup identity' }
        $next = ConvertFrom-VLiteS8Json ($intent | ConvertTo-Json -Depth 50)
        $next.cleanupState = 'Dispatched'
        $null = & $Persist $next
        $intent.cleanupState = 'Dispatched'
        try {
            $deleted = Invoke-VLiteS8Transport Transport $Transport @{ action = 'DeleteExact'; id = $intent.resourceId } $Plan $intent
            if ($deleted.id -cne $intent.resourceId -or $deleted.status -cne 'Absent' -or
                $deleted.settled -isnot [bool] -or -not $deleted.settled) {
                throw 'failed/pending or foreign cleanup receipt'
            }
            $check = Invoke-VLiteS8Transport Transport $Transport @{ action = 'GetExact'; id = $intent.resourceId }
            if ($check.id -cne $intent.resourceId -or $check.status -cne 'Absent' -or
                $check.settled -isnot [bool] -or -not $check.settled) {
                throw 'cleanup absence not confirmed'
            }
            $next.result = 'Absent'; $next.cleanupState = 'Confirmed'
            $next.cleanupReceiptHash = Get-VLiteS8Sha256 ([Text.Encoding]::UTF8.GetBytes((ConvertTo-VLiteS8Canonical $check)))
            $null = & $Persist $next
            $intent.result = $next.result; $intent.cleanupState = $next.cleanupState
            $intent.cleanupReceiptHash = $next.cleanupReceiptHash
        } catch {
            $intent.cleanupState = 'Unknown'
            $null = & $Persist $intent
            throw
        }
    }
}

function Test-VLiteS8Postflight($Plan, $Baseline, [Collections.Generic.List[object]]$Ledger, [scriptblock]$Transport) {
    foreach ($intent in $Ledger) {
        $null = Get-VLiteS8OwnedEntry $Plan $intent.resourceId
        if ($intent.result -cne 'Absent' -or $intent.cleanupState -cne 'Confirmed' -or
            $intent.runId -cne $Plan.runId -or $intent.planSha256 -cne $Plan.planSha256) {
            throw 'cleanup ledger not confirmed absent/bound to plan'
        }
        $check = Invoke-VLiteS8Transport Transport $Transport @{ action = 'GetExact'; id = $intent.resourceId }
        if ($check.id -cne $intent.resourceId -or $check.status -cne 'Absent' -or $check.settled -ne $true) {
            throw 'cleanup postflight resource not absent'
        }
        foreach ($entry in @($Plan.resources) + @($Plan.grants)) {
            $check = Invoke-VLiteS8Transport Transport $Transport @{ action = 'GetExact'; id = $entry.id }
            if ($check.id -cne $entry.id -or $check.status -cne 'Absent' -or $check.settled -isnot [bool] -or -not $check.settled) {
                throw 'planned/unledgered resource or assignment not absent'
            }
        }
    }
    $after = Read-VLiteS8Baseline $Plan $Transport
    if ((ConvertTo-VLiteS8Canonical $after.safety) -cne (ConvertTo-VLiteS8Canonical $Baseline.safety)) {
        throw 'original safety/config projection changed'
    }
    return $true
}

function Invoke-VLiteS8Qualification([string]$Mode, $Inputs, [string]$InputRoot,
    [Collections.IDictionary]$LocalState, [scriptblock]$Transport = { throw 'offline Azure transport forbidden' }) {
    $validation = Test-VLiteS8Inputs $Inputs $InputRoot $LocalState
    $reasons = @($validation.Reasons)
    if ($Mode -ceq 'Run') { $reasons += 'scenario driver not implemented (needs S2-S7 barrier interface)' }
    if ($Mode -cnotin @('ValidateInputs', 'Plan', 'Run')) { $reasons += 'unknown mode' }
    $result = @{ status = 'S8_REFUSED'; qualification = 'INCOMPLETE'; azureCalls = 0; reasons = $reasons }
    if ($reasons.Count -eq 0) {
        $result.status = if ($Mode -ceq 'Plan') { 'S8_PLAN' } else { 'S8_INPUTS_VALID' }
        if ($Mode -ceq 'Plan') { $result.plan = New-VLiteS8Plan $Inputs }
    }
    return $result
}

function Format-VLiteS8Result($Result) {
    $Result.status
    'qualification=INCOMPLETE'
    'azureCalls=0'
    'reasons=' + (ConvertTo-Json -InputObject @($Result.reasons) -Compress)
    if ($Result.status -ceq 'S8_PLAN') { ConvertTo-VLiteS8Canonical $Result.plan }
}

if ($MyInvocation.InvocationName -ne '.') {
    $ErrorActionPreference = 'Stop'
    try {
        if ([string]::IsNullOrWhiteSpace($InputManifest)) { throw 'missing required input: Manifest' }
        $path = Assert-VLiteS8NoLink $InputManifest
        $root = $script:VLiteS8Repo.TrimEnd('\') + '\'
        if ($path.StartsWith($root, [StringComparison]::OrdinalIgnoreCase)) { throw 'manifest must be outside checkout' }
        $inputs = Read-VLiteS8Json $path
        $result = Invoke-VLiteS8Qualification $Mode $inputs ([IO.Path]::GetDirectoryName($path)) $null
    } catch {
        $reasons = @($_.Exception.Message)
        if ($Mode -ceq 'Run') { $reasons += 'scenario driver not implemented (needs S2-S7 barrier interface)' }
        $result = @{ status = 'S8_REFUSED'; qualification = 'INCOMPLETE'; azureCalls = 0; reasons = $reasons }
    }
    Format-VLiteS8Result $result
    if ($result.status -ceq 'S8_REFUSED') { exit 1 }
}
