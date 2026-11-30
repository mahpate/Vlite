#Requires -Version 7.2
# Fail-closed HA qualification evidence protocol (design-tenant-provisioning PRD section 15,
# "Executable HA qualification evidence protocol"). Offline verifier only:
# - it evaluates collector-produced evidence files; it does not run collectors or call Azure;
# - missing, malformed, unbound, stale or failing evidence is Blocked;
# - the best possible result is EvidenceCompleteAwaitingGateOwner, never a qualification;
# - deploy.ps1 does not reference this file and Assert-VLiteHaQualification still refuses.

$script:VLiteHaEvidenceSchema = 'vlite.ha-qualification-evidence/1'
$script:VLiteHaRequiredServerFlags = @('--serve-mode', '--gateway-trust-file', '--authority-target-file',
    '--archive-policy-file', '--reader-apply-file')
$script:VLiteHaBlobDataRoles = @('Storage Blob Data Reader', 'Storage Blob Data Contributor')
$script:VLiteHaContainerScope = '^/subscriptions/[^/]+/resourceGroups/[^/]+/providers/Microsoft\.Storage/storageAccounts/[^/]+/blobServices/default/containers/[^/]+$'

# Open blockers that no evidence file can clear today; each needs an owner decision or a new proof.
$script:VLiteHaOpenBlockers = @{
    quota_storage = @('quota_unproven')                              # OD-006: no authoritative quota/budget source.
    recovery_authority = @('actuator_fence_unproven')                # OD-002: no prior-actuator/stopped proof.
    secret_materialization = @('runtime_projection_collection_unproven') # No authenticated per-replica collector.
}

function Get-VLiteHaQualificationGates {
    @('runtime_capability', 'route_inventory', 'effective_grants', 'quota_storage',
        'writer_only_routing', 'recovery_authority', 'secret_materialization')
}

function Test-VLiteHaIsList($Value) { $null -ne $Value -and ($Value -is [array] -or $Value -is [Collections.IList]) }
function Test-VLiteHaIsNumber($Value) { $Value -is [int] -or $Value -is [long] -or $Value -is [double] -or $Value -is [decimal] }
function Test-VLiteHaIsText($Value) { $Value -is [string] -and -not [string]::IsNullOrWhiteSpace($Value) }

function Test-VLiteHaQualificationCriteria {
    param(
        [Parameter(Mandatory)][string]$Gate,
        [Parameter(Mandatory)][AllowEmptyCollection()][hashtable]$Observation,
        [Parameter(Mandatory)][string]$ImageDigest
    )
    $o = $Observation
    $reasons = [Collections.Generic.List[string]]::new()
    switch ($Gate) {
        'runtime_capability' {
            if ($o.imageReference -cne $ImageDigest -or "$($o.imageReference)" -cnotmatch '@sha256:[0-9a-f]{64}$') {
                $reasons.Add('runtime_image_not_digest_bound')
            }
            if ($o.platform -isnot [hashtable] -or $o.platform.os -cne 'linux' -or $o.platform.architecture -cne 'amd64') {
                $reasons.Add('runtime_platform_mismatch')
            }
            if (-not (Test-VLiteHaIsList $o.serverFlags) -or
                @($script:VLiteHaRequiredServerFlags | Where-Object { $o.serverFlags -cnotcontains $_ }).Count) {
                $reasons.Add('runtime_capability_missing')
            }
        }
        'route_inventory' {
            if ($o.httpStatus -ne 200 -or -not (Test-VLiteHaIsList $o.routes) -or -not $o.ContainsKey('nextLink') -or
                -not [string]::IsNullOrEmpty($o.nextLink)) {
                $reasons.Add('route_inventory_incomplete')
            } elseif (@($o.routes).Count -ne 0) {
                $reasons.Add('environment_routes_present')
            }
        }
        'effective_grants' {
            $roles = @{}
            $complete = (Test-VLiteHaIsList $o.principals) -and (Test-VLiteHaIsList $o.assignments) -and @($o.assignments).Count
            if ($complete) {
                foreach ($p in $o.principals) {
                    if ($p -isnot [hashtable] -or $p.role -cnotin @('gateway', 'writer', 'reader', 'worker') -or
                        -not (Test-VLiteHaIsText $p.principalId) -or -not $p.ContainsKey('groupMemberships') -or
                        -not ($p.groupMemberships -is [array] -or $p.groupMemberships -is [Collections.IList])) {
                        $complete = $false; break
                    }
                    $roles[$p.role] = $true
                }
            }
            if (-not $complete -or -not $roles.gateway -or -not $roles.writer) {
                $reasons.Add('grant_inventory_incomplete')
                break
            }
            $writerWrite = $false
            foreach ($a in $o.assignments) {
                if ($a -isnot [hashtable] -or -not $roles.ContainsKey("$($a.role)") -or -not (Test-VLiteHaIsText $a.scope) -or
                    $a.inherited -isnot [bool]) {
                    $reasons.Add('grant_inventory_incomplete'); continue
                }
                if ($a.roleDefinitionName -cnotin $script:VLiteHaBlobDataRoles) { $reasons.Add('grant_role_unrecognized'); continue }
                if ($a.scope -notmatch $script:VLiteHaContainerScope) { $reasons.Add('grant_scope_broader_than_container') }
                if ($a.roleDefinitionName -ceq 'Storage Blob Data Contributor') {
                    switch ($a.role) {
                        'gateway' { $reasons.Add('gateway_write_grant') }
                        'reader' { $reasons.Add('reader_pin_scope_unproven') }  # ITEM-008 / OD-005
                        'worker' { $reasons.Add('worker_write_grant') }
                        'writer' { $writerWrite = $true }
                    }
                }
            }
            if (-not $writerWrite) { $reasons.Add('writer_data_grant_missing') }
        }
        'quota_storage' {
            $q = $o.coreQuota
            if ($q -isnot [hashtable] -or -not (Test-VLiteHaIsNumber $q.limit) -or -not (Test-VLiteHaIsNumber $q.currentValue) -or
                -not (Test-VLiteHaIsNumber $o.plannedCores) -or $o.plannedCores -le 0) {
                $reasons.Add('quota_observation_incomplete')
            } elseif ($q.limit - $q.currentValue -lt $o.plannedCores) {
                $reasons.Add('core_quota_insufficient')
            }
            $s = $o.storage
            if ($s -isnot [hashtable] -or $s.sku -cne 'Standard_ZRS' -or $s.httpsOnly -isnot [bool] -or -not $s.httpsOnly -or
                $s.minimumTlsVersion -cne 'TLS1_2' -or $s.allowSharedKeyAccess -isnot [bool] -or $s.allowSharedKeyAccess) {
                $reasons.Add('storage_profile_unqualified')
            }
        }
        'writer_only_routing' {
            if (-not (Test-VLiteHaIsText $o.writerBackend) -or -not (Test-VLiteHaIsList $o.routes) -or @($o.routes).Count -eq 0 -or
                -not (Test-VLiteHaIsList $o.readerEndpoints)) {
                $reasons.Add('control_directory_unobserved')
                break
            }
            if (@($o.routes | Where-Object { $_ -isnot [hashtable] -or $_.backend -cne $o.writerBackend }).Count) {
                $reasons.Add('non_writer_route')
            }
            if (@($o.readerEndpoints).Count) { $reasons.Add('reader_endpoint_published') }
        }
        'recovery_authority' {
            if ($o.quiesce -isnot [hashtable] -or $o.quiesce.flushed -isnot [bool] -or -not $o.quiesce.flushed -or
                -not (Test-VLiteHaIsText $o.quiesce.lossReport)) {
                $reasons.Add('quiesce_unacknowledged')
            }
            if ($o.authorityInit -isnot [hashtable] -or $o.authorityInit.firstCreate -cne 'Created' -or
                $o.authorityInit.secondCreate -cne 'AlreadyExists') {
                $reasons.Add('authority_init_not_create_only')
            }
            if (-not (Test-VLiteHaIsList $o.oldRevisions) -or @($o.oldRevisions).Count -eq 0 -or
                @($o.oldRevisions | Where-Object { $_ -isnot [hashtable] -or -not (Test-VLiteHaIsNumber $_.replicas) -or $_.replicas -ne 0 }).Count) {
                $reasons.Add('old_writer_replicas_running')
            }
            $h = $o.handoff
            if ($h -isnot [hashtable] -or -not (Test-VLiteHaIsNumber $h.expectedEpoch) -or -not (Test-VLiteHaIsNumber $h.newEpoch) -or
                $h.newEpoch -ne $h.expectedEpoch + 1 -or $h.result -cne 'Committed') {
                $reasons.Add('epoch_not_successor')
            }
        }
        'secret_materialization' {
            if (-not (Test-VLiteHaIsList $o.planSha256) -or @($o.planSha256).Count -eq 0 -or
                @($o.planSha256 | Where-Object { "$_" -cnotmatch '^[0-9a-f]{64}$' }).Count -or
                -not (Test-VLiteHaIsList $o.liveSecretNames)) {
                $reasons.Add('secret_observation_incomplete')
            }
        }
        default { throw "qualification_gate_unknown: $Gate" }
    }
    $reasons | Select-Object -Unique
}

function Read-VLiteHaQualificationEvidence([string]$Path, [string]$Gate, [string]$DeploymentId, [string]$ImageDigest,
    [DateTimeOffset]$Now, [TimeSpan]$MaxEvidenceAge) {
    if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) { return @{ reason = 'evidence_missing' } }
    if ((Get-Item -LiteralPath $Path -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) {
        return @{ reason = 'evidence_malformed' }
    }
    $bytes = [IO.File]::ReadAllBytes($Path)
    $digest = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($bytes)).ToLowerInvariant()
    try {
        $e = [Text.UTF8Encoding]::new($false, $true).GetString($bytes) | ConvertFrom-Json -AsHashtable -ErrorAction Stop
    } catch { return @{ reason = 'evidence_malformed'; sha256 = $digest } }
    if ($e -isnot [hashtable] -or $e.observation -isnot [hashtable]) { return @{ reason = 'evidence_malformed'; sha256 = $digest } }
    if ($e.schema -cne $script:VLiteHaEvidenceSchema) { return @{ reason = 'evidence_schema_unknown'; sha256 = $digest } }
    if ($e.gate -cne $Gate -or $e.deploymentId -cne $DeploymentId -or $e.imageDigest -cne $ImageDigest) {
        return @{ reason = 'evidence_binding_mismatch'; sha256 = $digest }
    }
    $collected = $null
    if ($e.collectedAt -is [DateTime] -and $e.collectedAt.Kind -ne [DateTimeKind]::Unspecified) {
        $collected = [DateTimeOffset]$e.collectedAt.ToUniversalTime()
    } elseif ($e.collectedAt -is [string]) {
        $parsed = [DateTimeOffset]::MinValue
        if ($e.collectedAt -match '(Z|[+-]\d{2}:\d{2})$' -and [DateTimeOffset]::TryParse($e.collectedAt,
                [Globalization.CultureInfo]::InvariantCulture, [Globalization.DateTimeStyles]::None, [ref]$parsed)) {
            $collected = $parsed
        }
    }
    if ($null -eq $collected) { return @{ reason = 'evidence_malformed'; sha256 = $digest } }
    if ($collected - $Now -gt [TimeSpan]::FromMinutes(5)) { return @{ reason = 'evidence_from_future'; sha256 = $digest } }
    if ($Now - $collected -gt $MaxEvidenceAge) { return @{ reason = 'evidence_stale'; sha256 = $digest } }
    $c = $e.collector
    if ($c -isnot [hashtable] -or -not (Test-VLiteHaIsText $c.name) -or -not (Test-VLiteHaIsText $c.version) -or
        "$($c.sha256)" -cnotmatch '^[0-9a-f]{64}$') {
        return @{ reason = 'evidence_collector_unbound'; sha256 = $digest }
    }
    @{ reason = $null; sha256 = $digest; observation = $e.observation }
}

function Test-VLiteHaQualificationEvidence {
    param(
        [Parameter(Mandatory)][string]$EvidenceDirectory,
        [Parameter(Mandatory)][string]$DeploymentId,
        [Parameter(Mandatory)][string]$ImageDigest,
        [DateTimeOffset]$Now = [DateTimeOffset]::UtcNow,
        [TimeSpan]$MaxEvidenceAge = [TimeSpan]::FromHours(1)
    )
    $gates = foreach ($gate in Get-VLiteHaQualificationGates) {
        $evidence = Read-VLiteHaQualificationEvidence (Join-Path $EvidenceDirectory "$gate.json") $gate $DeploymentId `
            $ImageDigest $Now $MaxEvidenceAge
        $criteria = @()
        $reasons = @()
        if ($evidence.reason) {
            $reasons = @($evidence.reason)
        } else {
            $criteria = @(Test-VLiteHaQualificationCriteria -Gate $gate -Observation $evidence.observation -ImageDigest $ImageDigest)
            $reasons = @($criteria + @($script:VLiteHaOpenBlockers[$gate] | Where-Object { $_ }))
        }
        [ordered]@{
            gate = $gate
            status = if ($reasons.Count) { 'Blocked' } else { 'CriteriaMetAwaitingGateOwner' }
            reasons = $reasons
            criteriaReasons = $criteria
            evidenceSha256 = $evidence.sha256
        }
    }
    [ordered]@{
        result = if (@($gates | Where-Object { $_.status -cne 'CriteriaMetAwaitingGateOwner' }).Count) {
            'Blocked'
        } else { 'EvidenceCompleteAwaitingGateOwner' }
        deploymentId = $DeploymentId
        imageDigest = $ImageDigest
        evaluatedAt = $Now.ToString('o')
        gates = @($gates)
    }
}
