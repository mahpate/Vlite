#Requires -Version 7.2
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'tenant-reader-profile.ps1')

function Assert($Condition, [string]$Message) {
    if (-not $Condition) { throw $Message }
}

$tenant = 'fedcba9876543210fedcba9876543210'
$scope = '/subscriptions/12345678-9abc-def0-1234-56789abcdef0/resourceGroups/Tenant-RG/providers'
$envId = "$scope/Microsoft.App/managedEnvironments/TestEnv"
$identityScope = "$scope/Microsoft.ManagedIdentity/userAssignedIdentities"
$readerIdentity = "$identityScope/TenantReader"
$readerClient = '11111111-2222-3333-4444-555555555555'
$publicKey = '11qYAYKxCrfVS_7TyWQHOg7hcvPapiMlrwIaaPcHURo'
$image = 'registry.example/vlite@sha256:' + ('a' * 64)
$archive = @{ account = 'tenantstore'; container = 'sets'; coordination_container = 'pins'; prefix = "tenants/$tenant/" }
$control = @{ account = 'tenantstore'; container = "projection-$tenant"; prefix = 'control/' }
$publicBundle = @{ schema_version = 1; delivery_generation = 3; keys = @(@{ kid = 'verify_1'; public_key = $publicKey }) }
$fixture = @{
    TenantId = $tenant
    Principal = 'user:0123456789abcdef0123456789abcdef'
    RequestId = 'abcdef01-2345-4678-8abc-0123456789ab'
    EnvironmentId = $envId
    Location = 'westus3'
    Endpoint = 'https://reader.private.example:8443'
    Image = $image
    ProjectionDeploymentId = 'dashboard-ha'
    Generation = 7
    MinReplicas = 1
    MaxReplicas = 2
    Cpu = 0.5
    Memory = '1Gi'
    CapacityBytes = 1073741824
    StalenessBoundMs = 30000
    ReaderPollIntervalMs = 2000
    Archive = $archive
    ControlProjection = $control
    ReaderIdentityResourceId = $readerIdentity
    ReaderIdentityClientId = $readerClient
    WriterIdentities = @(@{ resource_id = "$identityScope/TenantWriter"; client_id = 'aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee' })
    GatewayVerificationBundle = $publicBundle
}

# Fixed vectors computed independently with Python hashlib over NUL-joined UTF-8.
$appId = "$scope/Microsoft.App/containerApps/reader-3024687a1286daf0"
$keyRef = 'k98433d0f4fc87d0b-g1'
$result = New-VLiteHaTenantReaderProfile @fixture
Assert (($result.PSObject.Properties.Name -join ',') -ceq 'ReaderProfile,ScalingRule,OperationId,ReaderAppId,KeySecretRef') 'Unexpected result envelope.'
Assert ($result.OperationId -ceq 'd005a34d84d9afcb86f233cd6c234efe') 'Operation ID vector mismatch.'
Assert ($result.ReaderAppId -ceq $appId) 'Reader ARM ID vector mismatch.'
Assert ($result.KeySecretRef -ceq $keyRef) 'Encryption-key reference vector mismatch.'

# Compare the entire allowlist (including field spelling, array order, and JSON types).
$expected = @"
{
  "audience":"backend-$tenant","endpoint":"https://reader.private.example:8443","environment_id":"$envId","files":[
    {"content":{"capacity_bytes":1073741824,"follower_dir":"/data","isolated_pins":true,"poll_interval_ms":2000,"staleness_bound_ms":30000,"target_file":"/run/vlite/archive-target.json"},"kind":"reader_apply","path":"/run/vlite/reader.json"},
    {"content":{"audience":"backend-$tenant","control_projection":{"store":{"object":"control/projection.json","target_file":"/run/vlite/control-target.json"},"tenant":"$tenant"},"max_lifetime_ms":60000,"poll_interval_ms":1000,"public_key_bundle_file":"/run/vlite/public-keys.json","readiness_propagation_ms":5000,"s_ctl_ms":10000,"skew_ms":1000},"kind":"gateway_trust","path":"/run/vlite/trust.json"},
    {"content":{"account":"tenantstore","auth":"managed_identity","client_id":"$readerClient","container":"sets","coordination_container":"pins","prefix":"tenants/$tenant/"},"kind":"storage_target","path":"/run/vlite/archive-target.json"},
    {"content":{"delivery_generation":3,"keys":[{"kid":"verify_1","public_key":"$publicKey"}],"schema_version":1},"kind":"public_key_bundle","path":"/run/vlite/public-keys.json"},
    {"content":{"account":"tenantstore","auth":"managed_identity","client_id":"$readerClient","container":"projection-$tenant","prefix":"control/"},"kind":"storage_target","path":"/run/vlite/control-target.json"}
  ],"reader_app_id":"$appId","resources":[
    {"body":{"location":"westus3"},"id":"$envId","ownership":"verified"},
    {"body":{"identity":{"type":"UserAssigned","userAssignedIdentities":{"$readerIdentity":{}}},"location":"westus3","properties":{
      "configuration":{"activeRevisionsMode":"Single","ingress":{"allowInsecure":false,"external":false,"targetPort":8080}},
      "managedEnvironmentId":"$envId","template":{
        "containers":[{"args":["/data/reader-a/database.vlite","--serve-mode","reader","--bind","0.0.0.0:8080","--allow-remote","--gateway-trust-file","/run/vlite/trust.json","--token-file","/run/vlite-token/backend.token","--reader-apply-file","/run/vlite/reader.json"],
          "env":[{"name":"VLITE_HA_PROJECTION_DEPLOYMENT_ID","value":"dashboard-ha"},{"name":"VLITE_HA_PROJECTION_APP_NAME","value":"reader-3024687a1286daf0"},{"name":"VLITE_HA_PROJECTION_ROLE","value":"reader"},{"name":"VLITE_HA_PROJECTION_GENERATION","value":"7"},{"name":"VLITE_ENCRYPTION_KEY_HEX","secretRef":"$keyRef"}],
          "image":"$image","name":"vlite","resources":{"cpu":0.5,"memory":"1Gi"},"volumeMounts":[{"mountPath":"/run/vlite","volumeName":"vlite-config"},{"mountPath":"/run/vlite-token","volumeName":"vlite-token"},{"mountPath":"/data","volumeName":"vlite-data"}]}],
        "scale":{"maxReplicas":2,"minReplicas":1},"volumes":[
          {"name":"vlite-config","secrets":[{"path":"archive-target.json","secretRef":"archive-target-g7"},{"path":"trust.json","secretRef":"backend-trust-g7"},{"path":"control-target.json","secretRef":"control-target-g7"},{"path":"reader.json","secretRef":"reader-config-g7"},{"path":"public-keys.json","secretRef":"verify-g7"}],"storageType":"Secret"},
          {"name":"vlite-token","secrets":[{"path":"backend.token","secretRef":"backend-token-g7"}],"storageType":"Secret"},
          {"name":"vlite-data","storageType":"EmptyDir"}
        ]}}},"id":"$appId","ownership":"owned"}
  ],"schema":"vlite.reader-profile/1","tenant_id":"$tenant"
}
"@
Assert ($result.ReaderProfile -ceq ($expected -replace '\s', '')) 'Unexpected reader profile JSON.'
Assert (-not (($result.ReaderProfile | ConvertFrom-Json -AsHashtable).resources[1].body.properties.configuration.Contains('registries'))) 'A registry must not appear by default.'
$expectedScale = '{"max_replicas":2,"min_replicas":1,"reader_app_id":"' + $appId + '","schema":"vlite.reader-scaling/1"}'
Assert ($result.ScalingRule -ceq $expectedScale) 'Unexpected scaling JSON.'

$scale = $fixture.Clone()
$scale.RequestId = 'abcdef01-2345-4678-8abc-0123456789ac'
$scale.ReaderCreateOperation = $result.OperationId
$scale.MaxReplicas = 1
$scaled = New-VLiteHaTenantReaderProfile @scale
Assert (-not [string]::Equals($scaled.OperationId, $result.OperationId, [StringComparison]::Ordinal)) 'Scaling requires a new request.'
Assert ($scaled.ReaderProfile -ceq $result.ReaderProfile.Replace('"maxReplicas":2', '"maxReplicas":1')) 'Scaling must retain the original reader runtime and key.'
Assert ($scaled.ScalingRule -ceq $expectedScale.Replace('"max_replicas":2', '"max_replicas":1')) 'Scaling must retain the original app.'

$internal = $fixture.Clone()
$internal.Remove('Endpoint')
$domain = 'blue-1.westus3.azurecontainerapps.io'
$internal.EnvironmentDefaultDomain = $domain
$endpoint = "https://reader-3024687a1286daf0.internal.$domain"
$aca = New-VLiteHaTenantReaderProfile @internal
$expectedInternal = $result.ReaderProfile.Replace($fixture.Endpoint, $endpoint).
    Replace('"body":{"location":"westus3"}', ('"body":{"location":"westus3","properties":{"defaultDomain":"' + $domain + '"}}')).
    Replace('"vlite.reader-profile/1"', '"vlite.reader-profile/1-aca-internal"')
Assert ($aca.ReaderProfile -ceq $expectedInternal -and $aca.ScalingRule -ceq $expectedScale -and
    $aca.OperationId -ceq $result.OperationId -and $aca.ReaderAppId -ceq $appId -and
    $aca.KeySecretRef -ceq $keyRef) 'Internal origins must change only the endpoint, verified environment and profile schema.'
$internalScale = $internal.Clone()
$internalScale.RequestId = $scale.RequestId
$internalScale.ReaderCreateOperation = $aca.OperationId
$internalScale.MaxReplicas = 1
$acaScaled = New-VLiteHaTenantReaderProfile @internalScale -IncludeSubmission -ApprovalArchiveGeneration 1
Assert ($acaScaled.OperationId -ceq $scaled.OperationId -and $acaScaled.ReaderAppId -ceq $appId -and
    $acaScaled.ReaderProfile -ceq $expectedInternal.Replace('"maxReplicas":2', '"maxReplicas":1') -and
    $acaScaled.ScalingRule -ceq $scaled.ScalingRule -and $acaScaled.ApprovalDraft.approval.endpoint -ceq $endpoint) 'Internal scaling must keep the original app and origin, including in the approval draft.'
foreach ($label in @('a', ('a' + ('-' * 61) + 'z'))) {
    $boundary = $internal.Clone()
    $boundary.EnvironmentDefaultDomain = "$label.westus3.azurecontainerapps.io"
    $boundaryProfile = (New-VLiteHaTenantReaderProfile @boundary).ReaderProfile | ConvertFrom-Json -AsHashtable
    Assert ($boundaryProfile.resources[0].body.properties.defaultDomain -ceq $boundary.EnvironmentDefaultDomain) 'Accept DNS labels of length 1 and 63.'
}

# The dashboard's exact set_readers POST body. Digests computed independently with
# Python hashlib over each exact UTF-8 document; the documents are ASCII without
# backslashes, so escaping quotes is their complete JSON string encoding.
function Get-ExpectedSubmission($Built, [string]$Key, [int]$Max, [string]$ProfileDigest, [string]$ScaleDigest) {
    $documents = @($Built.ReaderProfile, $Built.ScalingRule)
    Assert (-not ($documents -cmatch '[\\\x00-\x1f\x7f-\uffff]')) 'Expected-value helper requires plain ASCII documents.'
    '{"idempotency_key":"' + $Key + '","request":{"kind":"set_readers","tenant_id":"' + $tenant +
        '","fleet":{"state":"present","min_replicas":1,"max_replicas":' + $Max + ',"reader_profile":"' + $ProfileDigest +
        '","scaling_rule":"' + $ScaleDigest + '","read_routing":"writer_only"}},"contents":["' +
        $documents[0].Replace('"', '\"') + '","' + $documents[1].Replace('"', '\"') + '"]}'
}
$readersPath = "/v1/admin/tenant-deployments/$tenant/readers"
$plain = New-VLiteHaTenantReaderProfile @fixture -IncludeSubmission:$false
Assert ((ConvertTo-Json $plain -Compress) -ceq (ConvertTo-Json $result -Compress)) 'An unrequested submission must leave the output unchanged.'
$submitted = New-VLiteHaTenantReaderProfile @fixture -IncludeSubmission
Assert (($submitted.PSObject.Properties.Name -join ',') -ceq 'ReaderProfile,ScalingRule,OperationId,ReaderAppId,KeySecretRef,Submission,Path') 'Unexpected submission envelope.'
foreach ($name in $result.PSObject.Properties.Name) {
    Assert ($submitted.$name -ceq $result.$name) "Requesting a submission must not change $name."
}
Assert ($submitted.Path -ceq $readersPath) 'Unexpected readers route.'
function SubmissionJson($Built) { ConvertTo-Json -InputObject $Built.Submission -Depth 8 -Compress }
Assert ((SubmissionJson $submitted) -ceq (Get-ExpectedSubmission $result $fixture.RequestId 2 '5c19c975a2ae7c6ef0f3683c9f98bdfd90b9f25a82e073a76e150d75187255f4' 'de653a438bad4bef0ef02e4ba3ac01683fe8725deb167ccce53f9475b3f5e71a')) 'Unexpected set_readers submission.'
$body = $submitted.Submission
Assert ($body.contents.Count -eq 2 -and $body.contents[0] -ceq $result.ReaderProfile -and $body.contents[1] -ceq $result.ScalingRule) 'Contents must be the exact documents in order.'
$retry = New-VLiteHaTenantReaderProfile @fixture -IncludeSubmission
Assert ((SubmissionJson $retry) -ceq (SubmissionJson $submitted) -and $retry.Path -ceq $submitted.Path) 'A retry must resend the identical request under the same key.'
$privateFixture = $fixture.Clone()
$privateFixture.Image = 'example.azurecr.io/vlite@sha256:' + ('a' * 64)
$privateFixture.ImageRegistryServer = 'example.azurecr.io'
$private = New-VLiteHaTenantReaderProfile @privateFixture -IncludeSubmission
$privateBody = ($private.Submission.contents[0] | ConvertFrom-Json -AsHashtable).resources[1].body
$privateRegistry = $privateBody.properties.configuration.registries
$privateDigest = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData([Text.Encoding]::UTF8.GetBytes($private.Submission.contents[0]))).ToLowerInvariant()
Assert ($privateRegistry.Count -eq 1 -and $privateRegistry[0].Count -eq 2 -and
    $privateRegistry[0].server -ceq 'example.azurecr.io' -and $privateRegistry[0].identity -ceq $readerIdentity -and
    $privateBody.identity.userAssignedIdentities.Count -eq 1 -and $privateBody.identity.userAssignedIdentities.Contains($readerIdentity) -and
    $private.Submission.request.fleet.reader_profile -ceq $privateDigest -and
    (SubmissionJson (New-VLiteHaTenantReaderProfile @privateFixture -IncludeSubmission)) -ceq (SubmissionJson $private)) 'Private reader must bind only its own identity deterministically.'
$scaledSubmission = New-VLiteHaTenantReaderProfile @scale -IncludeSubmission
Assert ($scaledSubmission.Path -ceq $readersPath) 'Scaling uses the same readers route.'
Assert ((SubmissionJson $scaledSubmission) -ceq (Get-ExpectedSubmission $scaled $scale.RequestId 1 '68807fbf2c0f7aa0d363f83c3f70b844b8eb9ec3906c52cad4e1ba9e0c6b30f6' 'c91a183ba0839e47d4fd2b20422669dcf0bcad06b8ed0d748fad402b07e5f4fb')) 'Unexpected scale submission.'
$variant = $fixture.Clone()
$variant.Image = 'registry.example/vlite@sha256:' + ('b' * 64)
$reimaged = New-VLiteHaTenantReaderProfile @variant -IncludeSubmission
Assert ((SubmissionJson $reimaged) -ceq (Get-ExpectedSubmission $reimaged $fixture.RequestId 2 'fd21ae036e2e0129386fd1018242738e3d40127d4f85d2992963dba1b234ae3a' 'de653a438bad4bef0ef02e4ba3ac01683fe8725deb167ccce53f9475b3f5e71a')) 'Each digest must follow its own exact document.'

$variant = $fixture.Clone()
$variant.Principal = 'admin_token'
$variant.EnvironmentId = $envId.ToUpperInvariant()
$admin = New-VLiteHaTenantReaderProfile @variant
Assert ($admin.OperationId -ceq 'f881473c025a2bab8208d79ab9ef501a') 'Admin operation vector mismatch.'
Assert ($admin.ReaderAppId.EndsWith('/containerApps/reader-0274b7bcdce04863', [StringComparison]::Ordinal)) 'Admin app vector mismatch.'
Assert ($admin.KeySecretRef -ceq 'kadc9271d6db498b0-g1') 'Key reference must hash the invariant lowercase ARM ID.'

$variant = $fixture.Clone()
$variant.ControlProjection = @{ account = 'tenantstore'; container = 'projections'; prefix = "tenants/$tenant/" }
$variant.GatewayVerificationBundle = @{
    schema_version = 1; delivery_generation = 4
    keys = @($publicBundle['keys'][0], @{ kid = 'verify_2'; public_key = ('A' * 43) })
}
$rotated = (New-VLiteHaTenantReaderProfile @variant).ReaderProfile | ConvertFrom-Json -AsHashtable
Assert ($rotated.files[3].content['keys'].Count -eq 2) 'The public bundle must support two keys during rotation.'
Assert ($rotated.files[4].content.prefix -ceq "tenants/$tenant/") 'The control location must retain its tenant-bound prefix.'

$variant = $fixture.Clone()
$variant.Archive = $archive.Clone()
$variant.Archive.prefix = 'tenants/dashboard-ha/'
$variant.ControlProjection = $control.Clone()
$variant.ControlProjection.prefix = 'tenants/dashboard-ha/control/'
$preallocated = (New-VLiteHaTenantReaderProfile @variant).ReaderProfile | ConvertFrom-Json -AsHashtable
Assert ($preallocated.files[2].content.prefix -ceq 'tenants/dashboard-ha/') 'The writer preallocates the archive before tenant ID assignment.'

function Assert-Refused([hashtable]$Override, [string]$Pattern, [hashtable]$Base = $fixture) {
    $params = $Base.Clone()
    foreach ($name in $Override.Keys) { $params[$name] = $Override[$name] }
    $emitted = [Collections.Generic.List[object]]::new()
    $failure = $null
    try { New-VLiteHaTenantReaderProfile @params | ForEach-Object { $emitted.Add($_) } }
    catch { $failure = $_.Exception.Message }
    Assert ($emitted.Count -eq 0 -and $failure -cmatch $Pattern) "Expected refusal /$Pattern/ with no output; received: $failure"
}

Assert-Refused @{ TenantId = $tenant.ToUpperInvariant() } 'TenantId'
Assert-Refused @{ TenantId = $tenant.ToUpperInvariant(); IncludeSubmission = $true } 'TenantId'
Assert-Refused @{ MinReplicas = 3; IncludeSubmission = $true } 'MinReplicas must not exceed'
Assert-Refused @{ Principal = "admin_token`n" } 'Principal'
Assert-Refused @{ RequestId = 'abcdef01-2345-5678-8abc-0123456789ab' } 'RequestId'
Assert-Refused @{ RequestId = 'abcdef01-2345-4678-7abc-0123456789ab' } 'RequestId'
Assert-Refused @{ ReaderCreateOperation = $result.OperationId } 'new request'
Assert-Refused @{ ReaderCreateOperation = $result.OperationId.ToUpperInvariant() } 'ReaderCreateOperation'
Assert-Refused @{ ReaderCreateOperation = @($result.OperationId) } 'ReaderCreateOperation'
Assert-Refused @{ ReadRouting = 'reader_preferred' } 'ReadRouting'
Assert-Refused @{ EnvironmentId = "$envId/storages/data" } 'EnvironmentId'
Assert-Refused @{ Image = 'registry.example/vlite:latest' } 'Image'
Assert-Refused @{ Image = $image.Replace('registry.example/', 'registry.example//') } 'Image'
foreach ($server in @('', $null, 'EXAMPLE.azurecr.io', 'example.example.com', 'abcd.azurecr.io',
    (('a' * 51) + '.azurecr.io'), 'other01.azurecr.io',
    'example.azurecr.io/', "example.azurecr.io$([char]0xad)")) {
    Assert-Refused @{ Image = $privateFixture.Image; ImageRegistryServer = $server } 'ImageRegistryServer'
}
Assert-Refused @{ Image = 'example.azurecr.io.evil/vlite@sha256:' + ('a' * 64); ImageRegistryServer = 'example.azurecr.io' } 'ImageRegistryServer'
Assert-Refused @{ ProjectionDeploymentId = 'Dashboard-HA' } 'ProjectionDeploymentId'
Assert-Refused @{ Generation = 10000 } 'Generation'
Assert-Refused @{ MinReplicas = 0 } 'MinReplicas'
Assert-Refused @{ MinReplicas = 1.5 } 'MinReplicas'
Assert-Refused @{ MinReplicas = 3 } 'MinReplicas must not exceed'
Assert-Refused @{ Cpu = [double]::NaN } 'Cpu'
Assert-Refused @{ Memory = '0.0Gi' } 'Memory'
Assert-Refused @{ CapacityBytes = 1073741825 } 'CapacityBytes'
Assert-Refused @{ ReaderPollIntervalMs = 30000 } 'ReaderPollIntervalMs'
foreach ($origin in @('http://reader.private.example', 'https://reader.private.example/',
    'https://reader.private.example:443', 'https://reader.private.example:65536', 'https://192.0.2.1',
    'https://reader.private.example?x=1', 'https://user@reader.private.example', 'https://reader.internal.azurecontainerapps.io',
    'https://azurecontainerapps.io', $endpoint, $null, (,$fixture.Endpoint))) {
    Assert-Refused @{ Endpoint = $origin } 'Endpoint'
}
Assert-Refused @{ EnvironmentDefaultDomain = $domain } 'exactly one.*Endpoint.*EnvironmentDefaultDomain'
Assert-Refused @{ Endpoint = $null; EnvironmentDefaultDomain = $domain } 'exactly one.*Endpoint.*EnvironmentDefaultDomain'
$neither = $internal.Clone()
$neither.Remove('EnvironmentDefaultDomain')
Assert-Refused @{} 'exactly one.*Endpoint.*EnvironmentDefaultDomain' $neither
$longLocation = 'a' * 64
Assert-Refused @{ Location = $longLocation; EnvironmentDefaultDomain = "blue-1.$longLocation.azurecontainerapps.io" } 'Location' $internal
foreach ($badDomain in @($null, '', (,$domain), 123, "https://$domain", "$domain/", "$domain.",
    "$domain`n", "$domain$([char]0xad)", "blue-1.westus$([char]0xad)3.azurecontainerapps.io",
    'blue-1.westus2.azurecontainerapps.io', 'blue-1.WESTUS3.azurecontainerapps.io',
    'Blue-1.westus3.azurecontainerapps.io', 'blue-1.westus3.AzureContainerApps.io',
    'blue.1.westus3.azurecontainerapps.io', '-blue.westus3.azurecontainerapps.io',
    'blue-.westus3.azurecontainerapps.io', 'blue_1.westus3.azurecontainerapps.io',
    (('a' * 64) + '.westus3.azurecontainerapps.io'), 'westus3.azurecontainerapps.io', 'reader.private.example')) {
    Assert-Refused @{ EnvironmentDefaultDomain = $badDomain } 'EnvironmentDefaultDomain' $internal
}
Assert-Refused @{ ReaderIdentityResourceId = $fixture.WriterIdentities[0].resource_id.ToUpperInvariant() } 'distinct'
Assert-Refused @{ ReaderIdentityClientId = $fixture.WriterIdentities[0].client_id } 'distinct'
Assert-Refused @{ ReaderIdentityClientId = [guid]::Empty.ToString() } 'identity client_id'
Assert-Refused @{ WriterIdentities = @(@{ resource_id = $fixture.WriterIdentities[0].resource_id; client_id = [guid]::Empty.ToString() }) } 'identity client_id'
Assert-Refused @{ Archive = $archive + @{ endpoint = 'https://custom.example' } } 'Unexpected'
Assert-Refused @{ Archive = @{ account = 'tenantstore'; container = 'sets'; prefix = 'shared/' } } 'scope'
Assert-Refused @{ Archive = @{ account = 'tenantstore'; container = 'sets'; prefix = 'tenants/dashboard-ha-other/' } } 'scope'
Assert-Refused @{ ControlProjection = @{ account = 'tenantstore'; container = 'pins'; prefix = "tenants/$tenant/" } } 'share'
Assert-Refused @{ ControlProjection = @{ account = 'tenantstore'; container = "projection-$tenant"; prefix = 'control/../' } } 'prefix'
Assert-Refused @{ GatewayVerificationBundle = $publicBundle + @{ signing_key = 'synthetic-forbidden' } } 'Unexpected'
Assert-Refused @{ GatewayVerificationBundle = @{
    schema_version = 1; delivery_generation = 1; keys = @(@{ kid = 'verify_1'; public_key = $publicKey; seed = 'synthetic-forbidden' })
} } 'Unexpected'
Assert-Refused @{ GatewayVerificationBundle = @{
    schema_version = 1; delivery_generation = 1; keys = @(@{ kid = 'verify_1'; public_key = $publicKey.Substring(0, 42) + 'B' })
} } 'public_key'
Assert-Refused @{ GatewayVerificationBundle = @{
    schema_version = 1; delivery_generation = 1; keys = @($publicBundle['keys'][0], $publicBundle['keys'][0])
} } 'Duplicate'
Assert-Refused @{ GatewayVerificationBundle = @{
    Schema_version = 1; delivery_generation = 1; keys = $publicBundle['keys']
} } 'Unexpected'
Assert-Refused @{ EncryptionKeyHex = 'synthetic-forbidden' } 'cannot be found'
Assert-Refused @{ ImageRegistryPassword = 'not-a-secret' } 'cannot be found'

Write-Output 'Tenant reader profile tests passed.'
