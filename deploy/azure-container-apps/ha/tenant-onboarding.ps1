#Requires -Version 7.4

. (Join-Path $PSScriptRoot 'tenant-installer-profile.ps1')
. (Join-Path $PSScriptRoot 'tenant-reader-profile.ps1')
. (Join-Path $PSScriptRoot 'secret-projection-collection.ps1')

function Invoke-VLiteHaTenantOnboarding {
    <#
    .SYNOPSIS
    Plan or submit a new encrypted writer and its separate reader intent.
    .DESCRIPTION
    Use the original two UUIDs for reconciliation. The two POSTs are not a
    transaction. This never approves delivery, creates an ACA app or routes traffic.
    See docs/HA-ACA.md for the writer and reader parameter dictionaries.
    #>
    [CmdletBinding(PositionalBinding = $false)]
    param(
        [Parameter(Mandatory)][string]$Controller,
        [Parameter(Mandatory)][Collections.IDictionary]$Writer,
        [Parameter(Mandatory)][Collections.IDictionary]$Reader,
        [securestring]$AdminToken,
        [switch]$Execute
    )
    $ErrorActionPreference = 'Stop'
    if ($Controller -cnotmatch '\Ahttps://[a-zA-Z0-9.-]+(?::[1-9][0-9]{0,4})?\z' -or
        -not [uri]::IsWellFormedUriString($Controller, [UriKind]::Absolute)) {
        throw 'Controller must be the trusted HTTPS admin origin, without a path or trailing slash.'
    }
    if (-not [object]::Equals($Writer['Principal'], 'admin_token')) {
        throw 'This helper requires the bootstrap administrator (Principal = admin_token).'
    }
    $required = [string[]]@('RequestId','Generation','MinReplicas','MaxReplicas','Cpu','Memory',
        'CapacityBytes','StalenessBoundMs','ReaderPollIntervalMs','ReaderIdentityResourceId',
        'ReaderIdentityClientId','GatewayVerificationBundle')
    $originFields = [string[]]@('Endpoint', 'EnvironmentDefaultDomain')
    $allowed = $required + $originFields
    $keys = @($Reader.psbase.Keys)
    if ($Reader.Count -ne ($required.Length + 1) -or
        $keys.Where({ [array]::IndexOf($allowed, $_) -lt 0 }).Count -or
        $keys.Where({ [array]::IndexOf($originFields, $_) -ge 0 }).Count -ne 1) {
        throw "Supply exactly these reader settings: $($required -join ', '), and exactly one of Endpoint and EnvironmentDefaultDomain."
    }
    $create = New-VLiteHaTenantInstallerProfile @Writer
    $binding = $create.Submission.request.archive_target
    $archive = [ordered]@{ account = $binding.account; container = $binding.container; prefix = $binding.prefix }
    if ($binding.Contains('coordination_container')) { $archive.coordination_container = $binding.coordination_container }
    $namespace = "tenants/$($binding.deployment_id)/"
    foreach ($target in $archive, $binding.control_projection) {
        if (-not $target.prefix.StartsWith($namespace, [StringComparison]::Ordinal)) {
            throw "New reader storage must use the preallocated $namespace prefix."
        }
    }
    $app = (ConvertFrom-VLiteHaCollectionJson $create.Dashboard.writer 'Invalid generated writer.').resources[0].body
    $common = @{
        Principal = $create.Principal; EnvironmentId = $app.properties.environmentId
        Location = $app.location; Image = $app.properties.template.containers[0].image
        ProjectionDeploymentId = $binding.deployment_id; Archive = $archive
        ControlProjection = $binding.control_projection; WriterIdentities = $binding.writer_identities
    }
    if ($app.properties.configuration.Contains('registries')) {
        $common.ImageRegistryServer = $app.properties.configuration.registries[0].server
    }
    # Validate both plans before consuming a reservation. App and operation
    # names depend only on the principal and request UUID, not the tenant.
    $preview = New-VLiteHaTenantReaderProfile @common @Reader -TenantId ('0' * 32)
    $operator = $Reader.GatewayVerificationBundle
    $gateway = $operator['keys'][0]
    if ($operator['keys'].Count -ne 1 -or $gateway.kid.StartsWith('validator-', [StringComparison]::Ordinal)) {
        throw 'Paired reader onboarding requires one independent operator gateway key.'
    }
    if ([object]::Equals($preview.OperationId, $create.OperationId)) {
        throw 'Writer and reader require distinct request UUIDs.'
    }
    $result = [ordered]@{
        Stage = 'Plan'; WriterOperationId = $create.OperationId; ReaderOperationId = $preview.OperationId
        WriterAppId = $create.Submission.request.resources[0]; ReaderAppId = $preview.ReaderAppId
    }
    if (-not $Execute) { return [pscustomobject]$result }
    if (-not $AdminToken -or $AdminToken.Length -eq 0) { throw 'Execution requires a secure administrator token.' }

    function Request([string]$Path, $Submission) {
        $options = @{
            Uri = "$Controller$Path"; Authentication = 'Bearer'; Token = $AdminToken
            MaximumRedirection = 0; MaximumRetryCount = 0; ConnectionTimeoutSeconds = 30; OperationTimeoutSeconds = 30
            Method = 'GET'; SkipHttpErrorCheck = $true
        }
        $expected = 200
        if ($Submission) {
            $options.Method = 'POST'
            $options.ContentType = 'application/json; charset=utf-8'
            $options.Body = ConvertTo-Json -InputObject $Submission -Depth 20 -Compress -WarningAction Stop
            $expected = 202
        }
        try { $response = Invoke-WebRequest @options }
        catch { throw 'No confirmed HTTPS response; transport details withheld.' }
        if ($response.StatusCode -ne $expected) { throw "Unexpected HTTP $($response.StatusCode)." }
        ConvertFrom-VLiteHaCollectionJson $response.Content 'Malformed controller response.'
    }

    function CheckReceipt($Reply, $Plan, [bool]$IsCreate) {
        $op = $Reply.operation
        $expected = [ordered]@{} + $Plan.Submission.request
        $phase = if ($IsCreate) { 'reserved' } else { 'accepted' }
        if ($IsCreate) { $expected.secret_versions = $expected.secret_versions.Count }
        if ($op -isnot [Collections.IDictionary] -or $op.observed -isnot [Collections.IDictionary] -or
            $op.desired -isnot [Collections.IDictionary] -or $Reply.duplicate -isnot [bool] -or
            -not [object]::Equals($op.operation_id, $Plan.OperationId) -or
            ($IsCreate -and ($op.request_digest -isnot [string] -or $op.request_digest -cnotmatch '\A[0-9a-f]{64}\z')) -or
            -not [object]::Equals($op.kind, $expected.kind) -or -not [object]::Equals($op.phase, $phase) -or
            $op.tenant_id -isnot [string] -or $op.tenant_id -cnotmatch '\A[0-9a-f]{32}\z' -or
            (-not $IsCreate -and -not [object]::Equals($op.tenant_id, $expected.tenant_id)) -or
            -not [object]::Equals($op.observed.reserved, $IsCreate) -or
            -not [object]::Equals($op.observed.routed, $false) -or
            -not [object]::Equals($op.observed.terminal, $false) -or
            -not [object]::Equals($op.observed.cancellation_requested, $false) -or
            -not [object]::Equals($op.observed.release_pending, $false) -or
            -not [object]::Equals($op.observed.uncertain_steps, 0) -or
            -not [System.Text.Json.Nodes.JsonNode]::DeepEquals(
                [System.Text.Json.Nodes.JsonNode]::Parse((ConvertTo-Json -InputObject $expected -Depth 20 -Compress)),
                [System.Text.Json.Nodes.JsonNode]::Parse((ConvertTo-Json -InputObject $op.desired -Depth 20 -Compress)))) {
            throw 'Unexpected operation identity, desired inputs or lifecycle state.'
        }
    }

    $caps = Request '/v1/capabilities' $null
    if ($caps.identity -isnot [Collections.IDictionary] -or $caps.features -isnot [Collections.IDictionary] -or
        -not [object]::Equals($caps.role, 'admin') -or -not [object]::Equals($caps.identity.kind, 'super_admin') -or
        -not [object]::Equals($caps.features.tenants, $true) -or
        -not [object]::Equals($caps.features.tenant_deployments, $true)) {
        throw 'Expected an authenticated bootstrap administrator on a managed tenant controller.'
    }
    $step = 'create'
    try {
        $first = Request '/v1/admin/tenant-deployments?reader_trust=true' $create.Submission
        CheckReceipt $first $create $true
        $result.TenantId = $first.operation.tenant_id
        $result.WriterRequestDigest = $first.operation.request_digest
        $trust = $first.reader_trust
        if ($trust -isnot [Collections.IDictionary]) { throw 'Missing public verification bundle.' }
        # The generator validates the exact schema, field types and canonical key encodings.
        $settings = [ordered]@{} + $Reader
        $settings.GatewayVerificationBundle = $trust
        $fleet = New-VLiteHaTenantReaderProfile @common @settings -TenantId $result.TenantId -IncludeSubmission `
            -ApprovalArchiveGeneration $binding.generation
        $keys = $trust['keys']
        if ($keys.Count -ne 2 -or [uint64]$trust.delivery_generation -ne [uint64]$operator.delivery_generation -or
            -not [object]::Equals($gateway.kid, $keys[0].kid) -or
            -not [object]::Equals($gateway.public_key, $keys[0].public_key) -or
            -not [object]::Equals("validator-$($result.TenantId)", $keys[1].kid) -or
            [object]::Equals($gateway.public_key, $keys[1].public_key)) {
            throw 'Unexpected operator or tenant validator key.'
        }
        $step = 'set_readers'
        $second = Request $fleet.Path $fleet.Submission
        CheckReceipt $second $fleet $false
    } catch {
        throw ("$step stopped without a verified receipt. Check operations $($create.OperationId) and " +
            "$($preview.OperationId) on this controller before retrying with the original UUIDs and inputs.")
    }
    $result.Stage = 'IntentsOnly'
    $result.WriterPhase = $first.operation.phase
    $result.ReaderPhase = $second.operation.phase
    $result.WriterDuplicate = $first.duplicate
    $result.ReaderDuplicate = $second.duplicate
    $result.ReaderApprovalDraft = $fleet.ApprovalDraft
    [pscustomobject]$result
}
