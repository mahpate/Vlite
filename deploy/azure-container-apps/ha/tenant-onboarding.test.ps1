#Requires -Version 7.4
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
. (Join-Path $PSScriptRoot 'tenant-onboarding.ps1')
. (Join-Path $PSScriptRoot 'tenant-installer-profile.test.ps1')
$script:replyEdit = $null
$params.Principal = 'admin_token'
$reader = @{
    RequestId = 'abcdef01-2345-4678-8abc-0123456789ab'
    Endpoint = 'https://reader.private.example'
    Generation = 1; MinReplicas = 1; MaxReplicas = 2; Cpu = 0.5; Memory = '1Gi'
    CapacityBytes = 1073741824; StalenessBoundMs = 10000; ReaderPollIntervalMs = 100
    ReaderIdentityResourceId = "$scope/Microsoft.ManagedIdentity/userAssignedIdentities/reader-a"
    ReaderIdentityClientId = '11111111-2222-4333-8444-55555555abcd'
    GatewayVerificationBundle = @{
        schema_version = 1; delivery_generation = 1
        keys = @(@{ kid = 'gateway'; public_key = '11qYAYKxCrfVS_7TyWQHOg7hcvPapiMlrwIaaPcHURo' })
    }
}
$pair = @{ Writer = $params; Reader = $reader; Controller = 'https://admin.private.example' }
$token = [securestring]::new()
$token.AppendChar('x')
$tenant = 'fedcba9876543210fedcba9876543210'
$validatorPublic = 'A' * 43
$requests = [Collections.Generic.List[object]]::new()
$fault = ''
$duplicate = $false

function Invoke-WebRequest {
    param($Method, $Uri, $Authentication, $Token, $MaximumRedirection, $MaximumRetryCount,
          $ConnectionTimeoutSeconds, $OperationTimeoutSeconds, $Body, $ContentType, [switch]$SkipHttpErrorCheck, [switch]$SkipCertificateCheck, $ErrorAction)
    Assert ($Authentication -ceq 'Bearer' -and $Token -is [securestring] -and $MaximumRedirection -eq 0 -and
        $MaximumRetryCount -eq 0 -and $ConnectionTimeoutSeconds -gt 0 -and $OperationTimeoutSeconds -gt 0 -and
        -not $SkipCertificateCheck) 'Requests must be bounded without redirects or retries.'
    $requests.Add(@{ method = $Method; uri = $Uri; body = $Body })
    if ($Method -ceq 'GET') {
        Assert ($Uri -ceq "$($pair.Controller)/v1/capabilities") 'Expected capabilities before acceptance.'
        $kind = if ($fault -ceq 'actor') { 'open' } else { 'super_admin' }
        $features = @{ tenants = $true; tenant_deployments = $true }
        $identity = @{ kind = $kind }
        if ($fault -ceq 'identity-array') { $identity = @($identity) }
        if ($fault -ceq 'features-array') { $features = @($features) }
        if ($fault -ceq 'disabled') { $features.tenant_deployments = 'true' }
        if ($fault -ceq 'no-tenants') { $features.tenants = $false }
        return @{ StatusCode = 200; Content = Json @{ role = 'admin'; identity = $identity; features = $features } }
    }
    $submission = $Body | ConvertFrom-Json -AsHashtable
    $desired = $submission.request
    $create = $desired.kind -ceq 'create'
    if ($create) { $desired.secret_versions = $desired.secret_versions.Count }
    $operation = @{
        operation_id = if ($create) { '759f0e134a992c669853206386126dec' } else { 'f881473c025a2bab8208d79ab9ef501a' }
        tenant_id = $script:tenant; kind = $desired.kind; desired = $desired
        phase = if ($create) { 'reserved' } else { 'accepted' }
        observed = @{ reserved = $create; routed = $false; terminal = $false; uncertain_steps = 0; cancellation_requested = $false; release_pending = $false }
    }
    if ($create) {
        $trust = @{
            schema_version = 1; delivery_generation = 1
            keys = @($script:reader.GatewayVerificationBundle['keys'][0].Clone(),
                @{ kid = "validator-$script:tenant"; public_key = $script:validatorPublic })
        }
        $operation.request_digest = '1' * 64
        switch ($fault) {
            'trust-missing' { $trust = $null }
            'trust-array' { $trust = @($trust) }
            'trust-generation' { $trust.delivery_generation = 2 }
            'trust-schema' { $trust.schema_version = '1' }
            'trust-single' { $trust['keys'] = @($trust['keys'][0]) }
            'trust-encoding' { $trust['keys'][1].public_key = 'A' * 42 + 'B' }
            'gateway' { $trust['keys'][0].public_key = 'B' * 42 + 'A' }
            'gateway-id' { $trust['keys'][0].kid += [char]0xad }
            'validator' { $trust['keys'][1].kid = 'validator-' + ('a' * 32) }
            'validator-key' { $trust['keys'][1].public_key = $trust['keys'][0].public_key }
            'validator-array' { $trust['keys'][1].kid = @($trust['keys'][1].kid) }
            'validator-extra' { $trust['keys'][1].extra = 'unexpected' }
            'desired-array' { $operation.desired = @($desired) }
            'operation' { $operation.operation_id += [char]0xad }
            'operation-array' { $operation = @($operation) }
            'observed-array' { $operation.observed = @($operation.observed) }
            'tenant' { $operation.tenant_id = @($script:tenant) }
            'binding' { $desired.archive_target.prefix = 'tenants/other/' }
            'uncertain' { $operation.observed.uncertain_steps = 1 }
            'routed' { $operation.observed.routed = $true }
            'cancel' { $operation.observed.cancellation_requested = $true }
            'release' { $operation.observed.release_pending = $true }
            'digest' { $operation.request_digest = @($operation.request_digest) }
            'digest-upper' { $operation.request_digest = 'A' * 64 }
            'terminal' { return @{ StatusCode = 200; Content = 'response must not escape' } }
            'duplicate-field' { return @{ StatusCode = 202; Content = '{"duplicate":false,"duplicate":true}' } }
            'ambiguous' { throw 'transport detail must not escape' }
        }
    } else {
        if ($fault -ceq 'reader-tenant') { $operation.tenant_id = 'a' * 32 }
        if ($fault -ceq 'reader-binding') { $desired.fleet.read_routing = 'readers' }
        if ($fault -ceq 'reader-flags') { $operation.observed.reserved = 'false' }
        if ($fault -ceq 'reader-lost') { throw 'transport detail must not escape' }
        if ($fault -ceq 'reader-conflict') { return @{ StatusCode = 409; Content = 'response must not escape' } }
    }
    $response = @{ operation = $operation; duplicate = $duplicate }
    if ($create -and $null -ne $trust) { $response.reader_trust = $trust }
    @{ StatusCode = 202; Content = Json $response }
}

$preview = Invoke-VLiteHaTenantOnboarding @pair
Assert ($requests.Count -eq 0 -and $preview.Stage -ceq 'Plan' -and $preview.ReaderAppId.EndsWith('/reader-0274b7bcdce04863')) 'Preview must not contact the controller.'
$submitPair = { Invoke-VLiteHaTenantOnboarding @pair -Execute -AdminToken $token }
foreach ($duplicate in $false, $true) {
    $result = & $submitPair
    Assert ($result.Stage -ceq 'IntentsOnly' -and $result.TenantId -ceq $tenant -and $result.WriterDuplicate -eq $duplicate -and
        $result.ReaderDuplicate -eq $duplicate -and $result.WriterPhase -ceq 'reserved' -and $result.ReaderPhase -ceq 'accepted') 'Receipt must distinguish intents from deployment.'
    Assert ($result.WriterRequestDigest -ceq ('1' * 64)) 'The operator needs the exact server request digest for independent review.'
}
Assert ($requests.Count -eq 6 -and $requests[1].uri -ceq "$($pair.Controller)/v1/admin/tenant-deployments?reader_trust=true" -and
    $requests[2].uri -ceq "$($pair.Controller)/v1/admin/tenant-deployments/$tenant/readers" -and $requests[1].body -ceq $requests[4].body -and
    $requests[2].body -ceq $requests[5].body) 'Expected an identical pair on explicit replay.'
$sent = $requests[2].body | ConvertFrom-Json -AsHashtable
$profile = $sent.contents[0] | ConvertFrom-Json -AsHashtable
$public = $profile.files[3].content['keys']
Assert ($public.Count -eq 2 -and $public[1].kid -ceq "validator-$tenant" -and $public[1].public_key -ceq $validatorPublic -and
    $reader.GatewayVerificationBundle['keys'].Count -eq 1) 'Use the tenant validator without changing caller inputs.'
Assert ($sent.request.tenant_id -ceq $tenant -and $sent.request.fleet.read_routing -ceq 'writer_only' -and
    $profile.tenant_id -ceq $tenant -and $profile.audience -ceq "backend-$tenant" -and $profile.environment_id -ceq $envId -and
    $profile.files[2].content.prefix -ceq $params.ArchivePrefix -and $profile.files[2].content.coordination_container -ceq $params.CoordinationContainer -and
    $profile.files[2].content.client_id -ceq $reader.ReaderIdentityClientId -and $profile.files[4].content.prefix -ceq $params.ControlPrefix -and
    $profile.resources[1].body.properties.template.containers[0].image -ceq $params.Image) 'Reader must derive from the exact writer and allocated tenant.'
$grant = New-VLiteHaReaderStorageGrants -SubscriptionId '00000000-0000-0000-0000-000000000000' `
    -ResourceGroup 'rg-1' -PrincipalId '00000000-0000-4000-8000-0000000000aa' -SiblingPrefixes @('tenants/other/') `
    -Target $profile.files[2].content -ControlProjection $profile.files[4].content
$projectionPath = $params.ControlPrefix + $profile.files[1].content.control_projection.store.object
Assert ($grant.assignments.Count -eq 3 -and
    $grant.assignments[2].scope.EndsWith("/$($params.ControlCoordinationContainer)", [StringComparison]::Ordinal) -and
    $grant.assignments[2].condition.Contains(":path] StringEquals '$projectionPath'", [StringComparison]::Ordinal)) `
    'Read the exact generated control object under the control prefix, not the archive prefix.'
$draft = $result.ReaderApprovalDraft
Assert ($draft.approval.delivery['verify-g1'] -ceq (Get-VLiteHaTenantTextDigest (Json $profile.files[3].content))) 'Approval must cover both public keys.'
Assert ($draft.deployment_id -ceq $params.DeploymentId -and $draft.generation -eq 1 -and
    $draft.approval.tenant_id -ceq $tenant -and $draft.approval.reader_profile -ceq $sent.request.fleet.reader_profile -and
    $draft.approval.scaling_rule -ceq $sent.request.fleet.scaling_rule -and $draft.approval.delivery.Count -eq 5 -and
    -not $sent.Contains('approval') -and -not $sent.request.Contains('approval')) 'The review draft must stay separate from both requests.'
$writerDefault = ($requests[1].body | ConvertFrom-Json -AsHashtable).contents[0] | ConvertFrom-Json -AsHashtable
Assert (-not $writerDefault.resources[0].body.properties.configuration.Contains('registries') -and
    -not $profile.resources[1].body.properties.configuration.Contains('registries')) 'Neither submitted profile gets a registry by default.'
Assert ($profile.schema -ceq 'vlite.reader-profile/1' -and $profile.endpoint -ceq $reader.Endpoint -and
    $draft.approval.endpoint -ceq $reader.Endpoint -and $profile.resources[0].body.Count -eq 1 -and
    $profile.resources[0].body.location -ceq $params.Location) 'Explicit origins must retain the v1 profile and approval.'

$explicitWriter = $requests[1].body
$requests.Clear()
$internalReader = $reader.Clone()
$internalReader.Remove('Endpoint')
$domain = 'blue-1.westus2.azurecontainerapps.io'
$internalReader.EnvironmentDefaultDomain = $domain
$pair.Reader = $internalReader
$internalPreview = Invoke-VLiteHaTenantOnboarding @pair
Assert ($requests.Count -eq 0 -and (Json $internalPreview) -ceq (Json $preview)) 'Internal origin preview must remain offline with identical operation and app IDs.'
$internalResult = & $submitPair
$null = & $submitPair
Assert ($requests.Count -eq 6 -and $requests[1].body -ceq $explicitWriter -and
    $requests[1].body -ceq $requests[4].body -and $requests[2].body -ceq $requests[5].body) 'Internal origin submissions must preserve the writer and replay byte-for-byte.'
$internalSent = $requests[2].body | ConvertFrom-Json -AsHashtable
$internalProfile = $internalSent.contents[0] | ConvertFrom-Json -AsHashtable
$internalDraft = $internalResult.ReaderApprovalDraft.approval
$endpoint = "https://reader-0274b7bcdce04863.internal.$domain"
Assert ($internalProfile.schema -ceq 'vlite.reader-profile/1-aca-internal' -and
    $internalProfile.endpoint -ceq $endpoint -and $internalProfile.reader_app_id -ceq $preview.ReaderAppId -and
    (Json $internalProfile.resources[0]) -ceq (Json ([ordered]@{
        body = [ordered]@{ location = 'westus2'; properties = [ordered]@{ defaultDomain = $domain } }
        id = $envId; ownership = 'verified'
    })) -and (Json $internalProfile.resources[1]) -ceq (Json $profile.resources[1]) -and
    (Json $internalProfile.files) -ceq (Json $profile.files) -and
    $internalSent.contents[1] -ceq $sent.contents[1]) 'Only the verified environment, endpoint and schema may change in submitted reader documents.'
Assert ($internalDraft.endpoint -ceq $endpoint -and
    $internalDraft.reader_profile -ceq $internalSent.request.fleet.reader_profile -and
    $internalDraft.reader_profile -ceq (Get-VLiteHaTenantTextDigest $internalSent.contents[0]) -and
    $internalDraft.scaling_rule -ceq $draft.approval.scaling_rule -and
    (Json $internalDraft.delivery) -ceq (Json $draft.approval.delivery) -and
    -not $internalSent.Contains('approval') -and -not $internalSent.request.Contains('approval')) 'The separate approval must bind the submitted internal origin and profile digest.'

$requests.Clear()
foreach ($badDomain in @($null, (,$domain), 'blue-1.westus3.azurecontainerapps.io', "$domain/",
    "$domain$([char]0xad)", 'Blue-1.westus2.azurecontainerapps.io', 'reader.private.example')) {
    $pair.Reader = $internalReader.Clone()
    $pair.Reader.EnvironmentDefaultDomain = $badDomain
    Refuses $submitPair 'EnvironmentDefaultDomain'
}
$pair.Reader = $internalReader.Clone()
$pair.Reader.Endpoint = $reader.Endpoint
$pair.Reader.Remove('Generation') # Still exactly 13 keys.
Refuses $submitPair 'reader settings'
$pair.Reader = $reader.Clone()
$pair.Reader.Remove('Endpoint')
$pair.Reader.Extra = $domain # Still exactly 13 keys.
Refuses $submitPair 'reader settings'
Assert ($requests.Count -eq 0) 'Invalid internal origin settings must fail before contacting the controller.'
$pair.Reader = $reader

$requests.Clear()
$params.ImageRegistryServer = 'example.azurecr.io'
$null = & $submitPair
$null = & $submitPair
Assert ($requests.Count -eq 6 -and $requests[1].body -ceq $requests[4].body -and
    $requests[2].body -ceq $requests[5].body) 'Private paired submissions must repeat byte-for-byte.'
$writerSent = $requests[1].body | ConvertFrom-Json -AsHashtable
$readerSent = $requests[2].body | ConvertFrom-Json -AsHashtable
$writerBody = ($writerSent.contents[0] | ConvertFrom-Json -AsHashtable).resources[0].body
$readerBody = ($readerSent.contents[0] | ConvertFrom-Json -AsHashtable).resources[1].body
foreach ($item in @(
    @{ body = $writerBody; identity = $params.WriterIdentityId },
    @{ body = $readerBody; identity = $reader.ReaderIdentityResourceId }
)) {
    $registries = $item.body.properties.configuration.registries
    Assert ($registries.Count -eq 1 -and $registries[0].Count -eq 2 -and
        $registries[0].server -ceq $params.ImageRegistryServer -and $registries[0].identity -ceq $item.identity -and
        $item.body.identity.userAssignedIdentities.Count -eq 1 -and
        $item.body.identity.userAssignedIdentities.Contains($item.identity)) 'Each submitted app must pull with only its own UAMI.'
}
Assert ($params.WriterIdentityId -cne $reader.ReaderIdentityResourceId -and
    $writerBody.properties.template.initContainers[0].image -ceq $params.Image -and
    $writerSent.request.writer_profile -ceq (Get-VLiteHaTenantTextDigest $writerSent.contents[0]) -and
    $readerSent.request.fleet.reader_profile -ceq (Get-VLiteHaTenantTextDigest $readerSent.contents[0])) 'Submitted hashes must cover the respective profiles and writer init image.'
$requests.Clear()
foreach ($server in @('', $null, 'EXAMPLE.azurecr.io', 'other01.azurecr.io', 'example.azurecr.io.evil')) {
    $params.ImageRegistryServer = $server
    Refuses $submitPair 'ImageRegistryServer'
}
Assert ($requests.Count -eq 0) 'Invalid registry settings must fail before contacting the controller.'
$null = $params.Remove('ImageRegistryServer')

$capabilityFaults = @('actor','disabled','no-tenants','identity-array','features-array')
foreach ($fault in $capabilityFaults + @('operation','operation-array','observed-array','tenant','binding','uncertain','routed','cancel','release','digest',
    'digest-upper','desired-array','trust-missing','trust-array','trust-generation','trust-schema','trust-single','trust-encoding',
    'gateway','gateway-id','validator','validator-key','validator-array','validator-extra',
    'terminal','duplicate-field','ambiguous','reader-tenant','reader-binding','reader-flags','reader-lost','reader-conflict')) {
    $requests.Clear()
    $failure = $null
    try { $null = & $submitPair } catch { $failure = $_.Exception.Message }
    $expected = if ($fault -in $capabilityFaults) { 1 } elseif ($fault.StartsWith('reader-')) { 3 } else { 2 }
    Assert ($failure -and $failure -cnotmatch 'must not escape' -and $requests.Count -eq $expected) "Must stop without retry or disclosure at $fault."
    if ($expected -gt 1) { Assert ($failure.Contains($preview.WriterOperationId) -and $failure.Contains($preview.ReaderOperationId)) 'Missing reconciliation IDs.' }
}
$requests.Clear()
$fault = ''
$reserved = @{ kid = "validator-$tenant"; public_key = $validatorPublic }
foreach ($override in @(
    @{ GatewayVerificationBundle = @{ schema_version = 1; delivery_generation = 1; keys = @($reserved) } },
    @{ GatewayVerificationBundle = @{ schema_version = 1; delivery_generation = 1; keys = @($reader.GatewayVerificationBundle['keys'][0], $reserved) } },
    @{ RequestId = $key }, @{ TenantId = $tenant }, @{ ReaderCreateOperation = 'a' * 32 },
    @{ ImageRegistryServer = 'example.azurecr.io' },
    @{ ReaderIdentityClientId = [guid]::Empty.ToString() },
    @{ ReaderIdentityClientId = $params.WriterClientId }, @{ Endpoint = 'https://reader.azurecontainerapps.io' }
)) {
    $bad = $reader.Clone()
    foreach ($field in $override.Keys) { $bad[$field] = $override[$field] }
    $pair.Reader = $bad
    Refuses $submitPair 'reader|request|identity|Endpoint'
}
Assert ($requests.Count -eq 0) 'Invalid reader settings must fail before the first request.'
$pair.Reader = $reader
$params.ArchiveGeneration = '3'
$reader.Generation = 2
$changed = & $submitPair
Assert ($changed.ReaderApprovalDraft.generation -eq 3 -and $changed.ReaderApprovalDraft.approval.token_secret_ref -ceq 'backend-token-g2' -and
    $changed.ReaderApprovalDraft.approval.delivery.Contains('reader-config-g2')) 'Archive and runtime generations must remain independent.'
$requests.Clear()
$pair.Controller = 'http://admin.private.example'
Refuses $submitPair 'HTTPS'
Assert ($requests.Count -eq 0) 'Invalid plans must fail before reservation.'
Write-Host 'tenant-onboarding tests passed'
