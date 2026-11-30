#Requires -Version 7.2
# Runtime secret-projection witness validator (design-tenant-provisioning PRD section 15,
# "ACA app-secret materialization contract and qualification evidence protocol").
#
# A role started with the VLITE_HA_PROJECTION_* binding (templates.ps1) reports, on /ready, a
# value-free `secret_projection` object: its deployment ID, app name, role, generation, the
# mounted file names and one SHA-256 over a canonical text of those plus each mounted file's
# byte digest (src/server/secret_projection.rs). This file recomputes that digest from the
# generation-bound materialization plan's per-entry digests and compares. Assumption carried from
# the PRD: an ACA Secret volume projects the secret's UTF-8 value bytes as the file content.
#
# Scope: pure and offline. Nothing here calls Azure or a replica, reads secret bytes, applies,
# rotates or qualifies. A matching report proves only that ONE unauthenticated /ready answer
# matched the plan: it does not prove which replica answered, that every replica was observed,
# or that the answer was not replayed. The result therefore stays action=Stop with reason
# per_replica_collection_unproven; deploy.ps1 does not reference this file and its
# Assert-VLiteHaQualification gate is unchanged.

$script:VLiteHaProjectionSchema = 'vlite.ha-secret-projection/1'

function Get-VLiteHaSecretProjectionDigest($Plan) {
    $role = Assert-VLiteHaSecretMaterializationPlan $Plan
    $byPath = @{}
    foreach ($entry in $Plan.entries) { $byPath[[string]$entry.path] = [string]$entry.sha256 }
    $paths = [string[]]@($byPath.Keys)
    [Array]::Sort($paths, [StringComparer]::Ordinal)
    $text = [Text.StringBuilder]::new()
    [void]$text.Append("$script:VLiteHaProjectionSchema`n")
    [void]$text.Append("deployment_id=$($Plan.binding.deploymentId)`n")
    [void]$text.Append("app_name=$($Plan.binding.appName)`n")
    [void]$text.Append("role=$role`n")
    [void]$text.Append("generation=$([int]$Plan.binding.generation)`n")
    foreach ($path in $paths) { [void]$text.Append("file=$path sha256=$($byPath[$path])`n") }
    [pscustomobject]@{
        files = $paths
        sha256 = Get-VLiteHaSha256Hex ([Text.UTF8Encoding]::new($false).GetBytes($text.ToString()))
    }
}

function Test-VLiteHaSecretProjectionReport {
    param([Parameter(Mandatory)]$Plan, [Parameter(Mandatory)][AllowNull()]$Report)
    $expected = Get-VLiteHaSecretProjectionDigest $Plan
    $keys = 'app_name,deployment_id,files,generation,projection_sha256,role,schema'
    if ($Report -isnot [Collections.IDictionary]) {
        throw 'secret_projection_report_invalid: the report must be a JSON object.'
    }
    $actualKeys = [string[]]@($Report.Keys | ForEach-Object { [string]$_ })
    [Array]::Sort($actualKeys, [StringComparer]::Ordinal)
    if (($actualKeys -join ',') -cne $keys -or $Report.schema -cne $script:VLiteHaProjectionSchema) {
        throw 'secret_projection_report_invalid: the report must contain exactly the vlite.ha-secret-projection/1 fields.'
    }
    $generation = $Report.generation
    if (($generation -isnot [int] -and $generation -isnot [long]) -or
        $Report.deployment_id -isnot [string] -or $Report.app_name -isnot [string] -or $Report.role -isnot [string]) {
        throw 'secret_projection_report_invalid: binding fields have the wrong types.'
    }
    if ($Report.deployment_id -cne $Plan.binding.deploymentId -or $Report.app_name -cne $Plan.binding.appName -or
        $Report.role -cne $Plan.binding.role -or [long]$generation -ne [long]$Plan.binding.generation) {
        throw 'secret_projection_binding_mismatch: the report is bound to a different deployment, app, role or generation than the plan.'
    }
    $files = $Report.files
    if ($files -isnot [Collections.IList] -or @($files | Where-Object { $_ -isnot [string] }).Count) {
        throw 'secret_projection_report_invalid: files must be a list of names.'
    }
    $reported = [Collections.Generic.HashSet[string]]::new([string[]]@($files), [StringComparer]::Ordinal)
    if ($reported.Count -ne $files.Count) {
        throw 'secret_projection_report_invalid: files must not repeat.'
    }
    foreach ($path in $expected.files) {
        if (-not $reported.Contains($path)) { throw "secret_projection_file_missing: the report lacks planned file $path." }
    }
    if ($files.Count -ne $expected.files.Count) {
        throw 'secret_projection_file_unplanned: the report names a file outside the plan.'
    }
    if ((([string[]]@($files)) -join "`n") -cne ($expected.files -join "`n")) {
        throw 'secret_projection_report_invalid: files must be listed in byte order.'
    }
    $digest = $Report.projection_sha256
    if ($digest -isnot [string] -or $digest -cnotmatch '^[0-9a-f]{64}$') {
        throw 'secret_projection_report_invalid: projection_sha256 must be 64 lowercase hex digits.'
    }
    if ($digest -cne $expected.sha256) {
        throw 'secret_projection_digest_mismatch: mounted file bytes differ from the materialization plan.'
    }
    [ordered]@{
        result = 'ProjectionDigestMatchesPlan'
        reason = 'per_replica_collection_unproven'
        action = 'Stop'
        planSha256 = $Plan.planSha256
        projectionSha256 = $expected.sha256
    }
}
