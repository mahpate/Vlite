#Requires -Version 5.1
<#
Offline suite for s8-safety-probes.ps1 (rehearsal slice R1): its four functions against a fake ARM written here, through
the module's seams only. Nothing here builds a sender, asks for a token or reaches the network. Synthetic IDs only.
-Mutants then runs the mutant table at the end, each mutant in its own copy under -Scratch (outside the checkout), with
the shell that runs this suite; -MutantIds runs a subset.
#>
param([switch]$Mutants, [string[]]$MutantIds = @(), [string]$Scratch = '')
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 's8-az-guard.test-helper.ps1')
$azGuard = Enter-VLiteS8AzGuard
. (Join-Path $PSScriptRoot 's8-safety-probes.ps1')

$script:Checks = 0
$script:Cases = 0
$script:Failed = [Collections.Generic.List[string]]::new()
function Assert($Value, [string]$Message) {
    $script:Checks++
    if (-not $Value) { throw $Message }
}
function Case([string]$Name, [scriptblock]$Body) {
    # Each case runs even after another fails, so a red run counts every failing case.
    $script:Cases++
    try { $null = & $Body } catch { $script:Failed.Add($Name); Write-Output "FAIL $Name : $($_.Exception.Message)" }
}
function Get-Message([scriptblock]$Action) {
    try { $null = & $Action } catch { return $_.Exception.Message }
    return ''
}
function Refuses([scriptblock]$Action, [string]$Rule, [string]$Label) {
    $refusal = Get-Message $Action
    Assert ($refusal -ceq "s8_probe_refused: $Rule") ($Label + ": expected s8_probe_refused: $Rule, got '$refusal'")
}

# Synthetic run values: the repository is public.
$script:RunId = '0123456789ab'
$script:Actor = @{ objectId = '0f1e2d3c-4b5a-4968-8776-a5b4c3d2e1f0'; principalType = 'User' }
$script:Ids = Get-VLiteS8RunIds $script:RunId
function Get-TextHash([string]$Text) { return (Get-VLiteS8Sha256 ([Text.UTF8Encoding]::new($false).GetBytes($Text))) }
function New-Bytes([string]$Text) { return ,([Text.UTF8Encoding]::new($false).GetBytes($Text)) }
function Get-Text([byte[]]$Bytes) { return [Text.UTF8Encoding]::new($false, $true).GetString($Bytes) }
$script:PlanSha = Get-TextHash 'fixture: the phase-2 plan'
$script:ImagePlanSha = Get-TextHash 'fixture: the phase-1 plan'
$script:Stamp = '2026-12-04T10:00:30.1234567Z'
$script:CreatedAt = ConvertTo-VLiteS8OwnershipTime $script:Stamp
$script:Creator = '5e1f0a2b-3c4d-4e5f-8a9b-0c1d2e3f4a5b'
# Pinned here independently of the module: the safety table's rows in order, each type's api-version, the two headers,
# the stop and the job's note.
$script:Types = @('Microsoft.ContainerRegistry/registries', 'Microsoft.ManagedIdentity/userAssignedIdentities',
    'Microsoft.Storage/storageAccounts', 'Microsoft.Storage/storageAccounts/blobServices/containers',
    'Microsoft.Authorization/roleAssignments', 'Microsoft.App/containerApps', 'Microsoft.App/jobs')
$script:Api = @{ 'Microsoft.ContainerRegistry/registries' = '2023-07-01'; 'Microsoft.ManagedIdentity/userAssignedIdentities' = '2023-01-31'
    'Microsoft.Storage/storageAccounts' = '2023-05-01'; 'Microsoft.Storage/storageAccounts/blobServices/containers' = '2023-05-01'
    'Microsoft.Authorization/roleAssignments' = '2022-04-01'; 'Microsoft.App/containerApps' = '2024-03-01'; 'Microsoft.App/jobs' = '2024-03-01' }
$script:Headers = @{ IfNoneMatch = 'If-None-Match: *'; IfMatch = 'If-Match: "vlite-s8-probe-mismatch"' }
$script:Stop = 's8_probe_stop: a safety probe changed a run-owned resource beyond its provider''s stamps; the run stops, with its record written'
$script:Unknown = 's8_probe_stop: a safety probe''s PUT has an unknown outcome (no answer, a 5xx, or a 2xx whose operation is not known to have succeeded); probing stops, with its record written'
$script:NoCreation = 'no creation of this resource confirmed in this process: its creation bytes are not here, so no PUT'
$script:Deadline = 'response body not read before its deadline'
$script:JobNote = 'Microsoft.App/jobs has no revisions: its execution count is recorded instead'
$script:Unverified = 'unverified (offline)'
$script:Role = 'Microsoft.Authorization/roleAssignments'
$script:App = 'Microsoft.App/containerApps'
$script:Job = 'Microsoft.App/jobs'
$script:Identity = 'Microsoft.ManagedIdentity/userAssignedIdentities'
$script:BlobContainer = 'Microsoft.Storage/storageAccounts/blobServices/containers'
# The principals the fixture readbacks carry: every identity's, and the grant's.
$script:IdentityPrincipal = '1a2b3c4d-0000-4000-8000-000000000001'
$script:IdentityClient = '1a2b3c4d-0000-4000-8000-000000000002'
$script:GrantPrincipal = '1a2b3c4d-0000-4000-8000-000000000003'

function New-Plan {
    # The real plan derivations for the run, with phase 1's registry imported by its receipt identity.
    $registry = $script:Ids.registry
    return @{ runId = $script:RunId; planSha256 = $script:PlanSha; originals = $script:VLiteS8Originals
        resources = (Get-VLiteS8PlanResources $script:RunId); grants = (Get-VLiteS8PlanGrants $script:RunId $script:Actor)
        imports = @{ $registry = @{ planSha256 = $script:ImagePlanSha; operationId = 'create-registry'
            bodySha256 = (Get-TextHash "fixture: the body of $registry"); tagsExpected = @{} } } }
}
$script:Plan = New-Plan
function Get-Entry([string]$Id) { return @(@($script:Plan.resources) + @($script:Plan.grants) | Where-Object { $_.id -ceq $Id })[0] }
# The first planned resource of each type, in the table's order, written out: the probe's targets.
$script:FirstGrant = @($script:Plan.grants)[0]
$script:TargetIds = @($script:Ids.registry, $script:Ids.identities['w0'], $script:Ids.account, $script:Ids.containers['s8-data'],
    $script:FirstGrant.id, $script:Ids.apps['w0'], $script:Ids.job)
# The order the runner probes in (coordinator, call 4): the table's, but the role assignment last.
$script:RunIds = @(@($script:TargetIds | Where-Object { $_ -cne $script:FirstGrant.id }) + @($script:FirstGrant.id))
$script:RunTypes = @(@($script:Types | Where-Object { $_ -cne $script:Role }) + @($script:Role))

function New-Record($Entry, [hashtable]$Set = @{}) {
    # The latest ledger record of a confirmed create (Invoke-VLiteS8Create, then Resolve-VLiteS8Operation), or of the
    # registry's import (Import-VLiteS8Registry). Grants and containers carry no systemData in these fixtures.
    $markersOnly = $Entry.type -cin @($script:Role, $script:BlobContainer)
    $tags = @{}
    if (-not $markersOnly) { $tags = @{ vliteMeasurement = $script:RunId; vliteMeasurementOwner = 'ha-harness'; vliteMeasurementExpires = '2026-12-05T10:00:00Z' } }
    $record = [ordered]@{ runId = $script:RunId; planSha256 = $script:PlanSha; sequence = 1; operationId = (Get-VLiteS8OperationId $Entry)
        resourceId = $Entry.id; resourceType = $Entry.type; parentId = $Entry.parentId; exactName = $Entry.name; baseline = $false
        tagsExpected = $tags; principalId = $null; clientId = $null; roleDefinitionId = $Entry.roleDefinitionId; scope = $Entry.scope
        conditionSha256 = $null; requestMethod = 'PUT'; apiVersion = $script:Api[$Entry.type]; requestId = $null
        startedAtUtc = '2026-12-04T10:00:00.0000000+00:00'; endedAtUtc = '2026-12-04T10:01:00.0000000+00:00'
        expectedAbsentObservationHash = (Get-TextHash "fixture: $($Entry.id) absent")
        desiredBodySha256 = (Get-TextHash "fixture: the body of $($Entry.id)")
        result = 'Confirmed'; etag = $null; responseStatus = $null; evidencePaths = @(); cleanupState = 'NotStarted'; cleanupReceiptHash = $null
        createdAt = $script:CreatedAt; ownershipProof = 'systemData'; operationUrl = $null; deleteOperationUrl = $null; deleteAccepted = $false
        exclusiveResourceGroup = $true; operationKind = $null; deleteOperationKind = $null; stepValues = $null; executionName = $null
        executionStatus = $null }
    if ($markersOnly) { $record['createdAt'] = $null; $record['ownershipProof'] = 'markers-only' }
    # Resolve-VLiteS8Operation records an identity's principal and client; a grant names its principal from the plan.
    if ($Entry.type -ceq $script:Identity) { $record['principalId'] = $script:IdentityPrincipal; $record['clientId'] = $script:IdentityClient }
    if ($Entry.type -ceq $script:Role) { $record['principalId'] = $script:GrantPrincipal }
    if ($Entry.id -ceq $script:Ids.registry) { $record['requestMethod'] = 'IMPORT'; $record['apiVersion'] = $null }
    if ($null -ne $Entry.step) { $record['stepValues'] = @{ installation = '0123456789abcdef' } }
    if ($Entry.type -ceq $script:Job) {
        $record['jobCreate'] = [ordered]@{ outcome = 'Succeeded'; provisioningState = 'Succeeded'; operationBody = $null; operationSha256 = $null
            readbackBody = $null; readbackSha256 = $null; matched = $true }
    }
    foreach ($key in @($Set.Keys)) { $record[$key] = $Set[$key] }
    return $record
}
function New-Ledger($Plan) {
    # Phase 2's in-memory ledger before the probes: every create Confirmed, in creation order. No step job is created.
    $ledger = [Collections.Generic.List[object]]::new()
    $apps = @($script:App, $script:Job)
    foreach ($entry in @(@($Plan.resources | Where-Object { $_.type -cnotin $apps }) + @($Plan.grants) +
        @($Plan.resources | Where-Object { $_.type -cin $apps -and $null -eq $_.step }))) {
        $ledger.Add((New-Record $entry @{ sequence = $ledger.Count + 1 }))
    }
    return ,$ledger
}
$script:Ledger = New-Ledger $script:Plan
function Get-Record([string]$Id) { return @($script:Ledger | Where-Object { $_.resourceId -ceq $Id })[-1] }
function Copy-Ledger([string]$Without = '') {
    $copy = [Collections.Generic.List[object]]::new()
    foreach ($record in $script:Ledger) { if ($record.resourceId -cne $Without) { $copy.Add($record) } }
    return ,$copy
}
function Get-Markers($Record) {
    # The readback markers a create leaves: its operation, the plan that created it (phase 1's for the imported
    # registry) and its body's hash.
    $plan = $script:PlanSha
    if ($Record.requestMethod -ceq 'IMPORT') { $plan = $script:ImagePlanSha }
    return @($Record.operationId, $plan, $Record.desiredBodySha256)
}
function New-Target($Record) {
    # A target as the module builds it, written out: the markers, and the ownership cleanup checks from the record.
    $markers = Get-Markers $Record
    $tags = $null
    if ($Record.resourceType -cne $script:Role) { $tags = [ordered]@{}; foreach ($key in @($Record.tagsExpected.Keys)) { $tags[$key] = $Record.tagsExpected[$key] } }
    $principal = $null; $client = $null; $role = $null; $scope = $null
    if ($Record.resourceType -ceq $script:Identity) { $principal = $Record.principalId; $client = $Record.clientId }
    if ($Record.resourceType -ceq $script:Role) { $principal = $Record.principalId; $role = $Record.roleDefinitionId; $scope = $Record.scope }
    return [ordered]@{ type = $Record.resourceType; id = $Record.resourceId; operationId = $markers[0]; planSha256 = $markers[1]
        bodySha256 = $markers[2]; createdAt = $Record.createdAt; tagsExpected = $tags; principalId = $principal; clientId = $client
        roleDefinitionId = $role; scope = $scope }
}

function New-Stamps {
    return [ordered]@{ createdBy = $script:Creator; createdByType = 'User'; createdAt = $script:Stamp
        lastModifiedBy = $script:Creator; lastModifiedByType = 'User'; lastModifiedAt = $script:Stamp }
}
function New-Tags($Record) {
    $markers = Get-Markers $Record
    return [ordered]@{ vliteMeasurement = $script:RunId; vliteMeasurementOwner = 'ha-harness'; vliteMeasurementExpires = '2026-12-05T10:00:00Z'
        vliteMeasurementOperation = $markers[0]; vliteMeasurementPlan = $markers[1]; vliteMeasurementBody = $markers[2] }
}
$script:Image = "$($script:Ids.loginServer)/vlite-s8@sha256:$(Get-TextHash 'fixture: the image')"
function New-Container([string]$Name) {
    return [ordered]@{ image = $script:Image; name = $Name; command = @('/usr/local/bin/vlite-server'); args = @('--serve-mode', 'writer')
        resources = [ordered]@{ cpu = 0.5; memory = '1Gi'; ephemeralStorage = '2Gi' }
        volumeMounts = @([ordered]@{ volumeName = 'secrets'; mountPath = '/run/vlite' }) }
}
function New-Document($Record) {
    # The readback ARM returns for each probed type, in ARM's member order, carrying the create's markers.
    $id = $Record.resourceId
    $name = $id.Substring($id.LastIndexOf('/') + 1)
    $markers = Get-Markers $Record
    switch -CaseSensitive ($Record.resourceType) {
        'Microsoft.ContainerRegistry/registries' {
            return [ordered]@{ sku = [ordered]@{ name = 'Basic'; tier = 'Basic' }; type = $Record.resourceType; id = $id; name = $name
                location = 'westus2'; tags = (New-Tags $Record); systemData = (New-Stamps)
                properties = [ordered]@{ loginServer = "$name.azurecr.io"; creationDate = $script:Stamp; provisioningState = 'Succeeded'
                    adminUserEnabled = $false; publicNetworkAccess = 'Enabled'; zoneRedundancy = 'Disabled'; anonymousPullEnabled = $false } }
        }
        'Microsoft.ManagedIdentity/userAssignedIdentities' {
            return [ordered]@{ location = 'westus2'; tags = (New-Tags $Record); id = $id; name = $name; type = $Record.resourceType
                properties = [ordered]@{ isolationScope = 'None'; tenantId = 'c0ffee00-0000-4000-8000-00000000c0de'
                    principalId = '1a2b3c4d-0000-4000-8000-000000000001'; clientId = '1a2b3c4d-0000-4000-8000-000000000002' }
                systemData = (New-Stamps) }
        }
        'Microsoft.Storage/storageAccounts' {
            return [ordered]@{ sku = [ordered]@{ name = 'Standard_ZRS'; tier = 'Standard' }; kind = 'StorageV2'; id = $id; name = $name
                type = $Record.resourceType; location = 'westus2'; tags = (New-Tags $Record); systemData = (New-Stamps)
                properties = [ordered]@{ minimumTlsVersion = 'TLS1_2'; allowBlobPublicAccess = $false; allowSharedKeyAccess = $false
                    isHnsEnabled = $false; isSftpEnabled = $false; isLocalUserEnabled = $false; supportsHttpsTrafficOnly = $true
                    accessTier = 'Hot'; provisioningState = 'Succeeded'; creationTime = $script:Stamp
                    primaryEndpoints = [ordered]@{ blob = "https://$name.blob.core.windows.net/" }; primaryLocation = 'westus2'
                    statusOfPrimary = 'available' } }
        }
        'Microsoft.Storage/storageAccounts/blobServices/containers' {
            return [ordered]@{ id = $id; name = $name; type = $Record.resourceType; etag = '"0x8DD1F00D0000001"'
                properties = [ordered]@{ deleted = $false; remainingRetentionDays = 0; defaultEncryptionScope = '$account-encryption-key'
                    denyEncryptionScopeOverride = $false; publicAccess = 'None'; leaseStatus = 'Unlocked'; leaseState = 'Available'
                    lastModifiedTime = '2026-12-04T10:00:40.0000000Z'; hasImmutabilityPolicy = $false; hasLegalHold = $false
                    metadata = [ordered]@{ vliteMeasurementOperation = $markers[0]; vliteMeasurementPlan = $markers[1]
                        vliteMeasurementBody = $markers[2] } } }
        }
        'Microsoft.Authorization/roleAssignments' {
            $entry = Get-Entry $id
            return [ordered]@{ properties = [ordered]@{ roleDefinitionId = $entry.roleDefinitionId
                    principalId = '1a2b3c4d-0000-4000-8000-000000000003'; principalType = 'ServicePrincipal'; scope = $entry.scope
                    condition = $null; conditionVersion = $null; createdOn = '2026-12-04T10:00:50.1234567Z'
                    updatedOn = '2026-12-04T10:00:50.1234567Z'; createdBy = $script:Creator; updatedBy = $script:Creator
                    delegatedManagedIdentityResourceId = $null
                    description = "vlite-s8 operation=$($markers[0]) plan=$($markers[1]) body=$($markers[2])" }
                id = $id; type = $Record.resourceType; name = $name }
        }
        default {
            # An app or the driver job, whose secrets ACA names without their values.
            $role = 'drv'
            if ($Record.resourceType -ceq $script:App) { $role = 'w0' }
            $configuration = [ordered]@{ secrets = @([ordered]@{ name = 'archive-target-g1' }, [ordered]@{ name = 'control-target-g1' })
                registries = @([ordered]@{ server = $script:Ids.loginServer; identity = $script:Ids.identities[$role] }) }
            $properties = [ordered]@{ provisioningState = 'Succeeded'; environmentId = $script:VLiteS8EnvironmentId
                workloadProfileName = 'Consumption'; outboundIpAddresses = @('20.0.0.1', '20.0.0.2') }
            if ($Record.resourceType -ceq $script:App) {
                $configuration['activeRevisionsMode'] = 'Single'; $configuration['ingress'] = $null; $configuration['maxInactiveRevisions'] = 100
                $properties['runningStatus'] = 'Running'; $properties['latestRevisionName'] = "$name--r4d5e6f"
                $properties['latestReadyRevisionName'] = "$name--r4d5e6f"; $properties['latestRevisionFqdn'] = ''
                $properties['configuration'] = $configuration
                $properties['template'] = [ordered]@{ containers = @(New-Container 'w0'); scale = [ordered]@{ minReplicas = 0; maxReplicas = 1 }
                    volumes = @([ordered]@{ name = 'secrets'; storageType = 'Secret' }) }
            } else {
                $configuration['triggerType'] = 'Manual'; $configuration['replicaTimeout'] = 1800; $configuration['replicaRetryLimit'] = 0
                $configuration['manualTriggerConfig'] = [ordered]@{ replicaCompletionCount = 1; parallelism = 1 }
                $properties['runningState'] = 'Ready'; $properties['configuration'] = $configuration
                $properties['template'] = [ordered]@{ containers = @(New-Container 'drv'); volumes = @([ordered]@{ name = 'secrets'; storageType = 'Secret' }) }
            }
            $properties['eventStreamEndpoint'] = 'https://westus2.azurecontainerapps.dev/fixture/eventstream'
            $identity = $script:Ids.identities[$role]
            return [ordered]@{ id = $id; name = $name; type = $Record.resourceType; location = 'West US 2'; tags = (New-Tags $Record)
                systemData = (New-Stamps); identity = [ordered]@{ type = 'UserAssigned'; userAssignedIdentities = [ordered]@{
                    $identity = [ordered]@{ principalId = '1a2b3c4d-0000-4000-8000-000000000004'; clientId = '1a2b3c4d-0000-4000-8000-000000000005' } } }
                properties = $properties }
        }
    }
}
function ConvertTo-ArmJson($Value) {
    # ARM's member order, with a space after each colon and comma: never the canonical form a body takes.
    if ($null -eq $Value) { return 'null' }
    if ($Value -is [bool]) { if ($Value) { return 'true' }; return 'false' }
    if ($Value -is [string]) { return (ConvertTo-VLiteS8JsonString $Value) }
    if ($Value -is [Collections.IDictionary]) {
        return '{' + (@(foreach ($key in @($Value.PSBase.Keys)) {
            (ConvertTo-VLiteS8JsonString ([string]$key)) + ': ' + (ConvertTo-ArmJson $Value[$key]) }) -join ', ') + '}'
    }
    if ($Value -is [Collections.IEnumerable]) { return '[' + (@(foreach ($item in $Value) { ConvertTo-ArmJson $item }) -join ', ') + ']' }
    return ([IFormattable]$Value).ToString($null, [Globalization.CultureInfo]::InvariantCulture)
}
function ConvertTo-Sorted($Value) {
    # A parsed body in a fixed member order (ordinal at every level), so an updated readback's bytes are stable.
    if ($Value -is [Collections.IDictionary]) {
        $keys = [string[]]@($Value.PSBase.Keys)
        [Array]::Sort($keys, [StringComparer]::Ordinal)
        $map = [ordered]@{}
        foreach ($key in $keys) { $map[$key] = ConvertTo-Sorted $Value[$key] }
        return $map
    }
    if ($Value -is [array]) { return ,@(foreach ($item in $Value) { ConvertTo-Sorted $item }) }
    return $Value
}

# The fake ARM: one resource per probed type, its revisions (an app) or executions (a job), the creation the transport
# holds for each (NoCreation drops one, as for the registry phase 1 created), and every seam call in order. A PUT is
# honoured (412) when the provider enforces that header: If-None-Match exactly *, or an If-Match that is not the
# resource's ETag. Otherwise it takes effect: it is the creation's own body again, so the resource reads as before,
# re-serialized, with systemData's lastModified fields and the ETag stamped where the type has them. Effect adds a change
# after the PUT took effect (with EffectAlways, whatever the answer); Reject answers instead of taking effect; PutStatus
# and PutOperation shape a 2xx answer; GetAnswers and ListAnswers script the n-th read (a string throws).
function New-Fake($Records) {
    $fake = @{ Items = [Collections.Generic.Dictionary[string, object]]::new([StringComparer]::OrdinalIgnoreCase)
        Calls = [Collections.Generic.List[object]]::new(); Served = [Collections.Generic.List[object]]::new()
        Persisted = [Collections.Generic.List[object]]::new(); Gets = 0; Lists = 0; Serial = 0; GetAnswers = @{}; ListAnswers = @{}
        HonourIfNoneMatch = $true; HonourIfMatch = $true; Reject = $null; PutStatus = 200; PutOperation = $null; PutThrows = ''; PutAnswer = $null
        Answered = $null; Effect = $null; EffectAlways = $false; NoCreation = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
        Creation = @{} }
    foreach ($record in @($Records)) {
        $item = @{ id = $record.resourceId; type = $record.resourceType; doc = (New-Document $record)
            revisions = [Collections.Generic.List[string]]::new(); executions = [Collections.Generic.List[string]]::new() }
        if ($item.type -ceq $script:App) {
            $item.revisions.Add($item.doc['name'] + '--r1a2b3c')
            $item.revisions.Add($item.doc['name'] + '--r4d5e6f')
        }
        if ($item.type -ceq $script:Job) { $item.executions.Add($item.doc['name'] + '-a1b2c3d') }
        $markers = Get-Markers $record
        $fake.Creation[$item.id] = @{ operationId = $markers[0]; planSha256 = $markers[1]; bodySha256 = $markers[2] }
        $fake.Items[$item.id] = $item
    }
    $fake.Seams = @{
        ArmGet = { param($Path) Invoke-FakeGet $fake $Path }.GetNewClosure()
        ArmList = { param($Path) Invoke-FakeList $fake $Path }.GetNewClosure()
        ArmCreation = {
            param($Id)
            $fake.Calls.Add(@{ seam = 'ArmCreation'; text = "ArmCreation $Id"; id = $Id; extra = @($args).Count })
            if ($fake.NoCreation.Contains($Id) -or -not $fake.Creation.ContainsKey($Id)) { return $null }
            return $fake.Creation[$Id]
        }.GetNewClosure()
        ArmProbePut = { param($Id, $OperationId, $HeaderName, $HeaderValue) Invoke-FakePut $fake $Id $OperationId $HeaderName $HeaderValue @($args) }.GetNewClosure()
        Persist = {
            param($Record)
            $fake.Calls.Add(@{ seam = 'Persist'; text = 'Persist' })
            $fake.Persisted.Add((ConvertFrom-VLiteS8Json (ConvertTo-VLiteS8Canonical $Record)))
        }.GetNewClosure()
    }
    return $fake
}
function Get-FakeType([string]$Id) {
    # The fake's own reading of an ID's type.
    foreach ($pair in @(@($script:Role, '/providers/Microsoft\.Authorization/roleAssignments/[^/]+\z'),
        @($script:BlobContainer, '/blobServices/default/containers/[^/]+\z'),
        @('Microsoft.Storage/storageAccounts', '/providers/Microsoft\.Storage/storageAccounts/[^/]+\z'),
        @('Microsoft.ContainerRegistry/registries', '/providers/Microsoft\.ContainerRegistry/registries/[^/]+\z'),
        @($script:Identity, '/providers/Microsoft\.ManagedIdentity/userAssignedIdentities/[^/]+\z'),
        @($script:App, '/providers/Microsoft\.App/containerApps/[^/]+\z'), @($script:Job, '/providers/Microsoft\.App/jobs/[^/]+\z'))) {
        if ($Id -cmatch $pair[1]) { return $pair[0] }
    }
    throw "fake ARM: no type for $Id"
}
function Invoke-FakeGet($Fake, [string]$Path) {
    $Fake.Calls.Add(@{ seam = 'ArmGet'; text = "ArmGet $Path"; path = $Path })
    $Fake.Gets++
    if ($Fake.GetAnswers.ContainsKey($Fake.Gets)) {
        $scripted = $Fake.GetAnswers[$Fake.Gets]
        if ($scripted -is [string]) { $Fake.Served.Add($null); throw $scripted }
        $Fake.Served.Add($scripted.bytes)
        return $scripted
    }
    $mark = $Path.IndexOf('?')
    if ($mark -lt 0) { throw "fake ARM: unexpected GET $Path" }
    $id = $Path.Substring(0, $mark)
    if ($Path.Substring($mark) -cne "?api-version=$($script:Api[(Get-FakeType $id)])") { throw "fake ARM: unexpected GET $Path" }
    $bytes = New-Bytes '{"error": {"code": "ResourceNotFound", "message": "fixture: not found"}}'
    $status = 404
    if ($Fake.Items.ContainsKey($id)) { $bytes = New-Bytes (ConvertTo-ArmJson $Fake.Items[$id].doc); $status = 200 }
    $Fake.Served.Add($bytes)
    return @{ status = $status; bytes = $bytes }
}
function Invoke-FakeList($Fake, [string]$Path) {
    $Fake.Calls.Add(@{ seam = 'ArmList'; text = "ArmList $Path"; path = $Path })
    $Fake.Lists++
    if ($Fake.ListAnswers.ContainsKey($Fake.Lists)) {
        $scripted = $Fake.ListAnswers[$Fake.Lists]
        if ($scripted -is [string]) { throw $scripted }
        return $scripted
    }
    if (-not ($Path -cmatch '\A(?<id>/subscriptions/.+)/(?<list>revisions|executions)\?api-version=2024-03-01\z')) {
        throw "fake ARM: unexpected list $Path"
    }
    $list = $Matches['list']
    $item = $null
    if ($Fake.Items.ContainsKey($Matches['id'])) { $item = $Fake.Items[$Matches['id']] }
    if ($null -eq $item -or ($list -ceq 'revisions') -ne ($item.type -ceq $script:App) -or ($list -ceq 'executions') -ne ($item.type -ceq $script:Job)) {
        throw "fake ARM: unexpected list $Path"
    }
    foreach ($name in @($item[$list])) { [ordered]@{ name = $name; id = "$($item.id)/$list/$name"; type = "$($item.type)/$list" } }
}
function Invoke-FakePut($Fake, [string]$Id, $OperationId, $HeaderName, $HeaderValue, [object[]]$Extra) {
    $item = $null
    if ($Fake.Items.ContainsKey($Id)) { $item = $Fake.Items[$Id] }
    # What the runner handed the PUT: the target, its creation's operation and the header, never bytes of its own.
    $carried = @(@($OperationId, $HeaderName, $HeaderValue) + @($Extra) | Where-Object { $_ -is [byte[]] -or $_ -is [array] }).Count -gt 0 -or @($Extra).Count -gt 0
    $call = @{ seam = 'ArmProbePut'; text = "ArmProbePut $Id $OperationId $($HeaderName): $HeaderValue"; id = $Id; operationId = $OperationId
        carried = $carried }
    $Fake.Calls.Add($call)
    $Fake.Answered = $null
    if ($Fake.PutThrows -is [Exception]) { throw $Fake.PutThrows }
    if ($Fake.PutThrows -ceq 'before') { throw 'fixture: the PUT had no answer' }
    # PutAnswer = @{ value = ... }: the seam answers that value, whatever it is, and nothing takes effect.
    if ($null -ne $Fake.PutAnswer) { return $Fake.PutAnswer.value }
    if ($null -eq $item) { throw "fake ARM: a PUT to $Id, which no probe targets" }
    # The transport sends only the creation it holds, naming its operation.
    if ($Fake.NoCreation.Contains($Id) -or $OperationId -isnot [string] -or $OperationId -cne $Fake.Creation[$Id].operationId) {
        throw 's8_probe_refused: no creation in this process'
    }
    $honoured = ($HeaderName -ceq 'If-None-Match' -and $HeaderValue -ceq '*' -and $Fake.HonourIfNoneMatch) -or
        ($HeaderName -ceq 'If-Match' -and $HeaderValue -cne [string]$item.doc['etag'] -and $Fake.HonourIfMatch)
    if ($Fake.EffectAlways) { $null = & $Fake.Effect $item $Fake }
    if ($honoured) {
        $Fake.Answered = @{ status = 412; bytes = (New-Bytes '{"error": {"code": "PreconditionFailed", "message": "fixture: precondition failed"}}')
            errorCode = 'PreconditionFailed'; operation = $null }
        return $Fake.Answered
    }
    if ($null -ne $Fake.Reject) {
        $Fake.Answered = @{ status = $Fake.Reject.status; bytes = (New-Bytes ('{"error": {"code": "' + $Fake.Reject.code + '"}}'))
            errorCode = $Fake.Reject.code; operation = $null }
        return $Fake.Answered
    }
    Update-FakeItem $Fake $item
    if ($null -ne $Fake.Effect -and -not $Fake.EffectAlways) { $null = & $Fake.Effect $item $Fake }
    if ($Fake.PutThrows -ceq 'after') { throw 'fixture: the PUT took effect, then had no answer' }
    $Fake.Answered = @{ status = $Fake.PutStatus; bytes = (New-Bytes (ConvertTo-ArmJson $item.doc)); errorCode = $null; operation = $Fake.PutOperation }
    return $Fake.Answered
}
function Update-FakeItem($Fake, $Item) {
    # The creation's own body again: the resource reads as before, in another member order, newly stamped.
    $Fake.Serial++
    $old = $Item.doc
    $doc = [ordered]@{ id = $old['id']; name = $old['name']; type = $old['type'] }
    $sorted = ConvertTo-Sorted (ConvertFrom-VLiteS8Json (ConvertTo-VLiteS8Canonical $old))
    foreach ($key in @($sorted.PSBase.Keys)) { if ($key -cnotin @('id', 'name', 'type', 'etag', 'systemData')) { $doc[$key] = $sorted[$key] } }
    if ($old.Contains('systemData')) {
        $stamps = ConvertTo-Sorted (ConvertFrom-VLiteS8Json (ConvertTo-VLiteS8Canonical $old['systemData']))
        $stamps['lastModifiedAt'] = '2026-12-04T10:30:0' + $Fake.Serial + '.0000000Z'
        $stamps['lastModifiedBy'] = '6f7a8b9c-0d1e-4f2a-8b3c-4d5e6f7a8b9c'
        $stamps['lastModifiedByType'] = 'Application'
        $doc['systemData'] = $stamps
    }
    if ($old.Contains('etag')) { $doc['etag'] = '"0x8DD1F00D000000' + ($Fake.Serial + 1) + '"' }
    $Item.doc = $doc
}

function New-TestEligibility($Plan = $script:Plan) {
    # What the rehearsal issues at its checkpoint stop after a clean GET-only C4 collection.
    return (New-VLiteS8ProbeEligibility -Plan $Plan -StopMessage $script:VLiteS8NoPolicyCheckpoint -C4 ([ordered]@{ scans = 5; codes = [string[]]@() }))
}
function New-Probe([string]$Type, [scriptblock]$Configure) {
    # A fresh fake holding the readback of this type's target and its creation, the target, and an eligibility claimed
    # as its runner claims it: a single probe runs only inside its runner (N1).
    $record = Get-Record $script:TargetIds[[array]::IndexOf($script:Types, $Type)]
    $fake = New-Fake @($record)
    if ($Configure) { $null = & $Configure $fake }
    $eligibility = New-TestEligibility
    (Get-VLiteS8ProbeEligibilityState $eligibility).claimed = $true
    return @{ Fake = $fake; Target = (New-Target $record); Eligibility = $eligibility }
}
function Invoke-Probe($Probe, [string]$Kind) { Invoke-VLiteS8SafetyProbe $Probe.Target $Kind $Probe.Fake.Seams $Probe.Eligibility }
function New-Row([Collections.IDictionary]$Values) {
    # A DataRow: read by name like a dictionary, but no dictionary and not enumerable, so a seam passes it on as it is.
    $table = [Data.DataTable]::new()
    foreach ($name in @($Values.Keys)) { $null = $table.Columns.Add([string]$name, [object]) }
    $row = $table.NewRow()
    foreach ($name in @($Values.Keys)) { if ($null -ne $Values[$name]) { $row[[string]$name] = $Values[$name] } }
    return $row
}
function Add-Gate($Fake, [scriptblock]$Gate = $null) {
    # The runner's target gate, logged among the fake's calls; Gate decides, by throwing, whether a target goes ahead.
    $Fake.Seams.TargetGate = {
        param($Target)
        $Fake.Calls.Add(@{ seam = 'TargetGate'; text = "TargetGate $($Target['index']) $($Target['type']) $($Target['id'])"; target = $Target
            extra = @($args).Count })
        if ($null -ne $Gate) { $null = & $Gate $Target }
        'ignored output'
    }.GetNewClosure()
    return $Fake
}
function New-RunnerFake([scriptblock]$Gate = $null) { return (Add-Gate (New-Fake $script:Ledger) $Gate) }
function Invoke-Runner($Fake, $Eligibility = (New-TestEligibility), $Plan = $script:Plan, $Ledger = $script:Ledger) {
    Invoke-VLiteS8SafetyProbes -Plan $Plan -Ledger $Ledger -Seams $Fake.Seams -Eligibility $Eligibility
}
$script:Ignore = { param($Fake) $Fake.HonourIfNoneMatch = $false; $Fake.HonourIfMatch = $false }
function Add-LiveProviders($Fake, [string]$JobAfter = '') {
    # The fake as the live providers answered the shape probe's re-PUTs (M6, coordinator ruling 2026-12-08;
    # samples\*-probe-inm.json and *-probe-im.json): no provider honoured either header. The identity and the storage
    # account answered 200 and read back as before; the blob container 200, with a new properties.lastModifiedTime and
    # ETag; the grant 201, with a new properties.updatedOn; the job 201 with an Azure-AsyncOperation, its container's
    # resources.ephemeralStorage, "" when created, gone from the readback after (job-predelete.json; no sample holds
    # null: the coordinator's amendment of M6). JobAfter, the job's live properties after, replaces them instead.
    # systemData and the ETag are stamped as before.
    & $script:Ignore $Fake
    foreach ($item in @($Fake.Items.Values)) {
        if ($item.type -ceq $script:Job) { $item.doc['properties']['template']['containers'][0]['resources']['ephemeralStorage'] = '' }
    }
    $Fake.JobAfter = $JobAfter
    # A closure made in a function sees none of the script's variables: the types it compares, captured here.
    $container = $script:BlobContainer; $role = $script:Role; $job = $script:Job
    $Fake.Seams.ArmProbePut = {
        param($Id, $OperationId, $HeaderName, $HeaderValue)
        $type = Get-FakeType $Id
        $Fake.PutStatus = 200; $Fake.PutOperation = $null; $Fake.Effect = $null
        if ($type -ceq $container) {
            $Fake.Effect = { param($Item, $Fake) $Item.doc['properties']['lastModifiedTime'] = '2026-12-04T10:31:0' + $Fake.Serial + '.0000000Z' }
        } elseif ($type -ceq $role) {
            $Fake.PutStatus = 201
            $Fake.Effect = { param($Item, $Fake) $Item.doc['properties']['updatedOn'] = '2026-12-04T10:31:0' + $Fake.Serial + '.1234567Z' }
        } elseif ($type -ceq $job) {
            $Fake.PutStatus = 201; $Fake.PutOperation = @{ kind = 'AzureAsyncOperation'; outcome = 'Succeeded'; error = $null }
            $Fake.Effect = { param($Item, $Fake)
                if ($Fake.JobAfter.Length -gt 0) { $Item.doc['properties'] = ConvertFrom-VLiteS8Json $Fake.JobAfter }
                else { $Item.doc['properties']['template']['containers'][0]['resources'].Remove('ephemeralStorage') } }
        }
        Invoke-FakePut $Fake $Id $OperationId $HeaderName $HeaderValue @($args)
    }.GetNewClosure()
    return $Fake
}
function Get-ListName([string]$Type) {
    if ($Type -ceq $script:App) { return 'revisions' }
    if ($Type -ceq $script:Job) { return 'executions' }
    return ''
}
function Get-Puts($Fake) { return ,@($Fake.Calls | Where-Object { $_.seam -ceq 'ArmProbePut' }) }
function Assert-Calls($Probe, [string]$Kind, [string]$Label) {
    # The exact sequence: the creation the transport holds, the readback before (with an app's revisions or a job's
    # executions), the one PUT naming the creation's operation with the kind's header, the same reads after it, then the
    # record. Every path is the target's own, under the group, and the PUT carries nothing of the runner's own.
    $target = $Probe.Target
    $read = @("ArmGet $($target.id)?api-version=$($script:Api[$target.type])")
    $list = Get-ListName $target.type
    if ($list) { $read += "ArmList $($target.id)/$($list)?api-version=2024-03-01" }
    $expected = @("ArmCreation $($target.id)") + @($read) + @("ArmProbePut $($target.id) $($target.operationId) $($script:Headers[$Kind])") +
        @($read) + @('Persist')
    $actual = @($Probe.Fake.Calls | ForEach-Object { $_.text })
    Assert (($actual -join ' | ') -ceq ($expected -join ' | ')) ($Label + ": the calls were $($actual -join ' | ')")
    foreach ($call in $Probe.Fake.Calls) {
        if ($call.path) {
            Assert ($call.path.StartsWith("$($script:VLiteS8Root)/providers/", [StringComparison]::Ordinal)) ($Label + ': a path outside the S8 resource group')
        }
    }
    $creation = @($Probe.Fake.Calls | Where-Object { $_.seam -ceq 'ArmCreation' })
    Assert ($creation.Count -eq 1 -and $creation[0].extra -eq 0) ($Label + ': the creation was asked for with more than its ID')
    $put = Get-Puts $Probe.Fake
    Assert ($put.Count -eq 1 -and -not $put[0].carried -and $put[0].operationId -ceq $target.operationId) ($Label + ': the PUT carried bytes or arguments of the runner''s own, or another operation')
}
function Assert-NothingSent($Probe, [string]$Label) {
    Assert (@($Probe.Fake.Calls | Where-Object { $_.seam -cin @('ArmProbePut', 'Persist') }).Count -eq 0) ($Label + ': a PUT or a record despite the refusal')
}
$script:RecordKeys = [string[]]@('schema', 'type', 'id', 'kind', 'headerName', 'headerValue', 'operationId', 'creationBodySha256', 'skipped', 'status',
    'errorCode', 'answerSha256', 'operationKind', 'operationOutcome', 'operationError', 'unknownOutcome', 'error', 'beforeSha256', 'afterStatus',
    'afterSha256', 'latestRevisionNameBefore', 'latestRevisionNameAfter', 'revisionCountBefore', 'revisionCountAfter', 'executionCountBefore',
    'executionCountAfter', 'countNote', 'changes', 'changedPaths', 'changedPathsTruncated', 'outcome')
function Assert-RecordShape($Record, $Target, [string]$Kind, [string]$Label) {
    # Every record: exactly its fields, schema 4 (changedPaths, M10; the ignored outcome came with 3, M6), naming its
    # probe, its target's creation operation and body hash.
    $keys = [string[]]$script:RecordKeys.Clone()
    [Array]::Sort($keys, [StringComparer]::Ordinal)
    Assert ((Get-VLiteS8SortedKeys $Record) -ceq ($keys -join ',')) ($Label + ': the record''s fields are ' + (Get-VLiteS8SortedKeys $Record))
    Assert ($Record['schema'] -ceq 'vlite.s8-safety-probe/4' -and $Record['type'] -ceq $Target.type -and $Record['id'] -ceq $Target.id -and
        $Record['kind'] -ceq $Kind -and ($Record['headerName'] + ': ' + $Record['headerValue']) -ceq $script:Headers[$Kind]) ($Label + ': the record names another probe')
    Assert ($Record['operationId'] -ceq $Target.operationId -and $Record['creationBodySha256'] -ceq $Target.bodySha256) ($Label + ': the record names another creation')
}
function ConvertTo-PathEntries([string[]]$Paths) {
    # Each 'kind path' as a record holds it, in the order given: {kind, path} and nothing else.
    return ,@(foreach ($text in $Paths) { $space = $text.IndexOf(' '); [ordered]@{ kind = $text.Substring(0, $space); path = $text.Substring($space + 1) } })
}
function Assert-Paths($Record, [string[]]$Paths, [bool]$Truncated, [string]$Label) {
    # changedPaths (M10): exactly these entries in this order, and whether the list was cut at its bound.
    $actual = ConvertTo-VLiteS8Canonical $Record['changedPaths']
    $expected = ConvertTo-VLiteS8Canonical (ConvertTo-PathEntries $Paths)
    Assert ($Record['changedPaths'] -is [array] -and $actual -ceq $expected) ($Label + ": changedPaths are $actual, not $expected")
    Assert ($Record['changedPathsTruncated'] -is [bool] -and $Record['changedPathsTruncated'] -eq $Truncated) ($Label + ": changedPathsTruncated is '$($Record['changedPathsTruncated'])'")
}
function Assert-Record($Record, $Probe, [string]$Kind, [string]$Outcome, $Status, $ErrorCode, [string]$Changes, [string]$Label,
    [switch]$Unknown, [string]$Failure = '', $Operation = @($null, $null, $null), [string[]]$Paths = $null, [switch]$Truncated) {
    $target = $Probe.Target
    $fake = $Probe.Fake
    Assert-RecordShape $Record $target $Kind $Label
    Assert ($null -eq $Record['skipped']) ($Label + ': a probe that was sent is recorded as skipped')
    Assert ($Record['outcome'] -ceq $Outcome) ($Label + ": the outcome is '$($Record['outcome'])', not '$Outcome'")
    Assert ((ConvertTo-VLiteS8Canonical $Record['status']) -ceq (ConvertTo-VLiteS8Canonical $Status) -and
        (ConvertTo-VLiteS8Canonical $Record['errorCode']) -ceq (ConvertTo-VLiteS8Canonical $ErrorCode)) ($Label + ": the answer recorded is '$($Record['status']) $($Record['errorCode'])'")
    Assert ((@($Record['changes']) -join ',') -ceq $Changes) ($Label + ": the changes recorded are '$(@($Record['changes']) -join ',')', not '$Changes'")
    # changedPaths (M10): null when no readback after was read to compare; [] when the comparables are equal; a case whose
    # document changed names its paths (-Paths).
    $changeList = @($Changes -split ',')
    if ($changeList -ccontains 'readback') {
        Assert ($null -eq $Record['changedPaths'] -and $null -eq $Record['changedPathsTruncated']) ($Label + ": changedPaths with no readback after: $(ConvertTo-VLiteS8Canonical $Record['changedPaths']) $($Record['changedPathsTruncated'])")
    } else {
        if ($null -eq $Paths) {
            Assert ($changeList -cnotcontains 'document') ($Label + ': the case must name the paths its document change takes')
            $Paths = @()
        }
        Assert-Paths $Record $Paths $Truncated.IsPresent $Label
    }
    Assert ($Record['unknownOutcome'] -is [bool] -and $Record['unknownOutcome'] -eq $Unknown.IsPresent) ($Label + ": unknownOutcome is '$($Record['unknownOutcome'])'")
    $expectedError = $null
    if ($Failure.Length -gt 0) { $expectedError = $Failure }
    Assert ((ConvertTo-VLiteS8Canonical $Record['error']) -ceq (ConvertTo-VLiteS8Canonical $expectedError)) ($Label + ": the error recorded is '$($Record['error'])'")
    Assert ((ConvertTo-VLiteS8Canonical @($Record['operationKind'], $Record['operationOutcome'], $Record['operationError'])) -ceq
        (ConvertTo-VLiteS8Canonical @($Operation))) ($Label + ": the operation recorded is $(ConvertTo-VLiteS8Canonical @($Record['operationKind'], $Record['operationOutcome'], $Record['operationError']))")
    $put = Get-Puts $fake
    Assert ($put.Count -eq 1 -and -not $put[0].carried) ($Label + ': not one PUT of the creation alone')
    $answered = $null
    if ($null -ne $fake.Answered -and $fake.Answered.bytes -is [byte[]]) { $answered = Get-VLiteS8Sha256 $fake.Answered.bytes }
    Assert ($Record['answerSha256'] -ceq $answered) ($Label + ': answerSha256 is not the hash of the answer''s bytes')
    Assert ($Record['beforeSha256'] -ceq (Get-VLiteS8Sha256 $fake.Served[0])) ($Label + ': beforeSha256 is not the hash of the readback before')
    $after = $null
    if ($fake.Served.Count -gt 1 -and $null -ne $fake.Served[1]) { $after = Get-VLiteS8Sha256 $fake.Served[1] }
    Assert ($Record['afterSha256'] -ceq $after) ($Label + ': afterSha256 is not the hash of the readback after')
    if ($target.type -cne $script:App) {
        Assert ($null -eq $Record['latestRevisionNameBefore'] -and $null -eq $Record['latestRevisionNameAfter'] -and
            $null -eq $Record['revisionCountBefore'] -and $null -eq $Record['revisionCountAfter']) ($Label + ': revision fields on a resource that is not an app')
    }
    if ($target.type -cne $script:Job) {
        Assert ($null -eq $Record['executionCountBefore'] -and $null -eq $Record['executionCountAfter'] -and
            $null -eq $Record['countNote']) ($Label + ': execution fields on a resource that is not a job')
    } else {
        Assert ($Record['countNote'] -ceq $script:JobNote) ($Label + ': a job''s record does not say its count is of executions')
    }
}
function Invoke-Stopped($Probe, [string]$Kind, [string]$Label, [string]$Expected = $script:Stop) {
    # The probe's record written, then its pinned stop (or its PUT's own exception), and nothing after the record.
    $stop = Get-Message { Invoke-Probe $Probe $Kind }
    Assert ($stop -ceq $Expected) ($Label + ": expected '$Expected', got '$stop'")
    Assert ($Probe.Fake.Persisted.Count -eq 1) ($Label + ': the record was not written before the stop')
    Assert ($Probe.Fake.Calls[$Probe.Fake.Calls.Count - 1].seam -ceq 'Persist') ($Label + ': a call after the record')
    return $Probe.Fake.Persisted[0]
}
function Invoke-Ignored($Probe, [string]$Kind, [string]$Label) {
    # The live shape probe (M6): a 2xx with no change beyond its provider's stamps is recorded and stops nothing. The
    # probe returns the record it wrote last, and its eligibility stays for the next probe.
    $script:Returned = $null
    $message = Get-Message { $script:Returned = Invoke-Probe $Probe $Kind }
    Assert ($message -ceq '') ($Label + ": a stop followed the record: '$message'")
    Assert ($Probe.Fake.Persisted.Count -eq 1 -and (ConvertTo-VLiteS8Canonical $Probe.Fake.Persisted[0]) -ceq (ConvertTo-VLiteS8Canonical $script:Returned)) ($Label + ': the record returned is not the one written')
    Assert ($Probe.Fake.Calls[$Probe.Fake.Calls.Count - 1].seam -ceq 'Persist') ($Label + ': a call after the record')
    Assert ($null -ne (Get-VLiteS8ProbeEligibilityState $Probe.Eligibility)) ($Label + ': the record spent the eligibility')
    return $Probe.Fake.Persisted[0]
}
# The safety table's columns, pinned here: the rows the module builds must carry these, and so must the doc.
$script:TypeColumn = 'ARM type created by the harness'
$script:Columns = @('accepts the conditional headers without an error', 'honours If-None-Match', 'honours If-Match', 'returns systemData',
    'createdAt == lastModifiedAt on a genuine create', 'returns an operation header on DELETE', 'operation header kind on create and DELETE (S1)')
function Get-Cells([string]$Line) { return ,@($Line.Trim().Trim('|').Split('|') | ForEach-Object { $_.Trim() }) }

Case 'the safety table in dd009-s8-safety.md has the rows and columns the module fills, in its order' {
    $path = Join-Path $script:VLiteS8Repo 'docs\projects\feature-aca-ha\design-tenant-provisioning\dd009-s8-safety.md'
    $lines = [IO.File]::ReadAllLines($path, [Text.UTF8Encoding]::new($false, $true))
    $start = [array]::IndexOf($lines, '## Live verification still required')
    Assert ($start -ge 0) 'the section "Live verification still required" is missing'
    $first = $start + 1
    while ($first -lt $lines.Count -and -not $lines[$first].StartsWith('|') -and -not $lines[$first].StartsWith('## ')) { $first++ }
    $block = [Collections.Generic.List[string]]::new()
    for ($i = $first; $i -lt $lines.Count -and $lines[$i].StartsWith('|'); $i++) { $block.Add($lines[$i]) }
    Assert ($block.Count -eq 9) "the section's table has $($block.Count) lines, not a header, its rule and seven rows"
    $header = Get-Cells $block[0]
    Assert (($header -join '|') -ceq ((@($script:TypeColumn) + $script:Columns) -join '|')) "the doc's columns are $($header -join ' | ')"
    $types = @(for ($i = 2; $i -lt $block.Count; $i++) { (Get-Cells $block[$i])[0] })
    Assert (($types -join '|') -ceq ($script:Types -join '|')) "the doc's rows are $($types -join ', ')"
    $rows = ConvertTo-VLiteS8SafetyTableRows $null $null
    Assert ((@($rows | ForEach-Object { $_[$script:TypeColumn] }) -join '|') -ceq ($types -join '|')) 'the module''s rows are not the doc''s, in its order'
    foreach ($row in $rows) {
        Assert ((@($row.Keys) -join '|') -ceq ($header -join '|')) "a row's columns are $(@($row.Keys) -join ' | ')"
    }
}

Case 'targets: the first planned resource of each type, in the table''s order, bound to its latest ledger record' {
    $targets = Get-VLiteS8SafetyProbeTargets $script:Plan $script:Ledger
    Assert ($targets -is [array] -and $targets.Count -eq 7) "expected seven targets, got $(@($targets).Count)"
    for ($i = 0; $i -lt 7; $i++) {
        $expected = New-Target (Get-Record $script:TargetIds[$i])
        Assert ($targets[$i] -is [Collections.IDictionary] -and $targets[$i]['type'] -ceq $script:Types[$i]) "target $i is not a $($script:Types[$i])"
        Assert ((ConvertTo-VLiteS8Canonical $targets[$i]) -ceq (ConvertTo-VLiteS8Canonical $expected)) "target $i is $(ConvertTo-VLiteS8Canonical $targets[$i])"
    }
    Assert ($targets[0].planSha256 -ceq $script:ImagePlanSha -and $targets[1].planSha256 -ceq $script:PlanSha) 'the imported registry is not bound to the plan that created it'
    Assert ($targets[1].createdAt -ceq $script:CreatedAt -and $null -eq $targets[3].createdAt -and $null -eq $targets[4].createdAt) 'a target''s createdAt is not its ledger record''s'
}

Case 'targets: a driver step job is never one, wherever the plan lists it' {
    $plan = New-Plan
    $steps = @($plan.resources | Where-Object { $null -ne $_.step })
    Assert ($steps.Count -ge 2) 'the plan has no driver step jobs to exclude'
    # The step jobs first in plan order, each confirmed: still never a target.
    $plan.resources = @($steps) + @($plan.resources | Where-Object { $null -eq $_.step })
    $ledger = Copy-Ledger
    foreach ($step in $steps) { $ledger.Add((New-Record $step @{ sequence = $ledger.Count + 1 })) }
    $targets = Get-VLiteS8SafetyProbeTargets $plan $ledger
    Assert ($targets[6].id -ceq $script:Ids.job -and $targets[6].operationId -ceq 'create-job-drv') "the job target is $($targets[6].id)"
    # With no other job planned, the jobs row has no target.
    $plan.resources = @($plan.resources | Where-Object { $_.type -cne $script:Job -or $null -ne $_.step })
    Refuses { Get-VLiteS8SafetyProbeTargets $plan $ledger } 'target' 'a plan whose only jobs are step jobs'
}

Case 'targets: the latest record must be Confirmed and NotStarted, this run''s own and not foreign, with no fallback' {
    # The first identity has two more of its type, so a fallback would show.
    $entry = Get-Entry $script:Ids.identities['w0']
    $variants = @(@{ result = 'Dispatched' }, @{ result = 'Unknown' }, @{ result = 'Planned' }, @{ result = 'Absent'; cleanupState = 'Confirmed' },
        @{ cleanupState = 'Dispatched' }, @{ cleanupState = 'Unknown' }, @{ cleanupState = 'Confirmed' }, @{ ownershipProof = 'foreign' },
        @{ ownershipProof = $null; createdAt = $null }, @{ runId = 'fedcba987654' }, @{ planSha256 = (Get-TextHash 'fixture: another plan') },
        @{ baseline = $true }, @{ resourceType = $script:App }, @{ desiredBodySha256 = 'ABC' })
    foreach ($variant in $variants) {
        $ledger = Copy-Ledger
        $ledger.Add((New-Record $entry ($variant + @{ sequence = $ledger.Count + 1 })))
        Refuses { Get-VLiteS8SafetyProbeTargets $script:Plan $ledger } 'target' ('latest record ' + (ConvertTo-VLiteS8Canonical $variant))
    }
    foreach ($id in $script:TargetIds) {
        Refuses { Get-VLiteS8SafetyProbeTargets $script:Plan (Copy-Ledger $id) } 'target' "$id without a ledger record"
        $ledger = Copy-Ledger
        $ledger.Add((New-Record (Get-Entry $id) @{ sequence = $ledger.Count + 1; result = 'Dispatched' }))
        Refuses { Get-VLiteS8SafetyProbeTargets $script:Plan $ledger } 'target' "$id Dispatched"
    }
}

Case 'targets: the latest record decides, as a job retry leaves it' {
    $entry = Get-Entry $script:Ids.job
    $ledger = Copy-Ledger $script:Ids.job
    # The first attempt failed and was deleted; its retry is confirmed.
    $ledger.Add((New-Record $entry @{ sequence = $ledger.Count + 1; result = 'Absent'; cleanupState = 'Confirmed'; deleteAccepted = $true
        cleanupReceiptHash = (Get-TextHash 'fixture: the failed job deleted') }))
    $retry = New-Record $entry @{ sequence = $ledger.Count + 1; operationId = 'create-job-drv-retry1'
        desiredBodySha256 = (Get-TextHash 'fixture: the retried job body'); createdAt = (ConvertTo-VLiteS8OwnershipTime '2026-12-04T10:20:00Z') }
    $ledger.Add($retry)
    $targets = Get-VLiteS8SafetyProbeTargets $script:Plan $ledger
    Assert ((ConvertTo-VLiteS8Canonical $targets[6]) -ceq (ConvertTo-VLiteS8Canonical (New-Target $retry))) "the job target is $(ConvertTo-VLiteS8Canonical $targets[6])"
    # A confirmation a later record superseded is no longer the state.
    $ledger.Add((New-Record $entry @{ sequence = $retry.sequence; operationId = 'create-job-drv-retry1'; cleanupState = 'Dispatched'
        desiredBodySha256 = $retry.desiredBodySha256; createdAt = $retry.createdAt }))
    Refuses { Get-VLiteS8SafetyProbeTargets $script:Plan $ledger } 'target' 'a superseded confirmation'
}

Case 'targets: an original, or a type the plan lacks, is never a target' {
    $original = @($script:VLiteS8Originals | Where-Object { $_.type -ceq $script:App })[0]
    $plan = New-Plan
    $plan.resources = @(@{ id = $original.id; type = $script:App; name = $original.name; parentId = $script:VLiteS8Root; role = 'w0' }) + @($plan.resources)
    $ledger = Copy-Ledger
    $ledger.Add((New-Record (@{ id = $original.id; type = $script:App; name = $original.name; parentId = $script:VLiteS8Root; role = 'w0' }) @{
        sequence = $ledger.Count + 1; operationId = 'create-app-w0' }))
    Refuses { Get-VLiteS8SafetyProbeTargets $plan $ledger } 'target' 'an original app, first in the plan and ledgered'
    $plan = New-Plan
    $plan.grants = @()
    Refuses { Get-VLiteS8SafetyProbeTargets $plan $script:Ledger } 'target' 'a plan without grants'
    # A plan listing a target twice: no one exact plan-owned entry (Get-VLiteS8OwnedEntry), though each copy is valid.
    $plan = New-Plan
    $plan.resources = @(Get-Entry $script:Ids.identities['w0']) + @($plan.resources)
    Refuses { Get-VLiteS8SafetyProbeTargets $plan $script:Ledger } 'target' 'a plan listing a target twice'
}
Case 'readback: each type''s readback is one object of its own type, read as it is' {
    foreach ($id in $script:TargetIds) {
        $record = Get-Record $id
        $document = New-Document $record
        $read = ConvertFrom-VLiteS8SafetyProbeReadback $record.resourceType (New-Bytes (ConvertTo-ArmJson $document))
        Assert ($read -is [Collections.IDictionary] -and (ConvertTo-VLiteS8Canonical $read) -ceq (ConvertTo-VLiteS8Canonical $document)) "$($record.resourceType): the readback read as $(ConvertTo-VLiteS8Canonical $read)"
    }
    # JSON whitespace before the object, and the type in another case, read the same.
    $record = Get-Record $script:Ids.identities['w0']
    $json = ConvertTo-ArmJson (New-Document $record)
    $spaced = " `r`n`t" + $json.Replace("""$($script:Identity)""", """$($script:Identity.ToLowerInvariant())""")
    $read = ConvertFrom-VLiteS8SafetyProbeReadback $script:Identity (New-Bytes $spaced)
    Assert ($read['type'] -ceq $script:Identity.ToLowerInvariant() -and $read['id'] -ceq $record.resourceId) 'a spaced, lowercase-typed readback was not read'
}

Case 'readback: refuses bytes that are not one strict UTF-8 JSON object of its own type' {
    $json = ConvertTo-ArmJson (New-Document (Get-Record $script:Ids.identities['w0']))
    $good = New-Bytes $json
    # A readback of its type, but for one byte sequence that is no UTF-8.
    $invalid = New-Bytes ('{"type": "' + $script:Identity + '", "a": "')
    $invalid = [byte[]]($invalid + [byte[]]@(0xC3, 0x28, 0x22, 0x7D))
    $cases = @(
        @('no bytes', $null, $script:Identity), @('text, not bytes', $json, $script:Identity), @('no byte', [byte[]]@(), $script:Identity),
        @('invalid UTF-8', $invalid, $script:Identity),
        @('a byte order mark', [byte[]](@(0xEF, 0xBB, 0xBF) + $good), $script:Identity),
        @('an array of it', (New-Bytes "[$json]"), $script:Identity), @('text before it', (New-Bytes "x$json"), $script:Identity),
        @('two of it', (New-Bytes "$json $json"), $script:Identity),
        @('a repeated key', (New-Bytes ('{"type": "' + $script:Identity + '", "a": 1, "a": 2}')), $script:Identity),
        @('a case alias', (New-Bytes ('{"type": "' + $script:Identity + '", "a": 1, "A": 2}')), $script:Identity),
        @('another type''s', $good, 'Microsoft.ContainerRegistry/registries'), @('no type', (New-Bytes '{"name": "x"}'), $script:Identity),
        @('its type spelled otherwise', (New-Bytes ('{"Type": "' + $script:Identity + '"}')), $script:Identity),
        @('a type that is no text', (New-Bytes '{"type": 7}'), $script:Identity),
        @('a type the table lacks', (New-Bytes '{"type": "Microsoft.App/managedEnvironments"}'), 'Microsoft.App/managedEnvironments'))
    foreach ($case in $cases) { Refuses { ConvertFrom-VLiteS8SafetyProbeReadback $case[2] $case[1] } 'body' $case[0] }
}

function Get-Outcome([string]$Type, [string]$Outcome) {
    # A role assignment's real answer is recorded as it is; only a change outranks it.
    if ($Type -ceq $script:Role -and $Outcome -cne 'not honoured with effect') { return 'answer' }
    return $Outcome
}
function Get-AppName([string]$Suffix) { return 'vha-s8-0123456789ab-w0' + $Suffix }

Case 'probe: every type, both kinds, honoured (412): one PUT of its creation, recorded, nothing changed' {
    foreach ($type in $script:Types) {
        foreach ($kind in @('IfNoneMatch', 'IfMatch')) {
            $label = "$type $kind"
            $probe = New-Probe $type
            $record = Invoke-Probe $probe $kind
            Assert-Calls $probe $kind $label
            Assert-Record $record $probe $kind (Get-Outcome $type 'honoured') 412 'PreconditionFailed' '' $label
            Assert ($probe.Fake.Persisted.Count -eq 1 -and
                (ConvertTo-VLiteS8Canonical $probe.Fake.Persisted[0]) -ceq (ConvertTo-VLiteS8Canonical $record)) ($label + ': the record returned is not the one written')
            Assert ($record['beforeSha256'] -ceq $record['afterSha256'] -and $record['afterStatus'] -eq 200) ($label + ': the readbacks of an honoured probe differ')
            if ($type -ceq $script:App) {
                Assert ($record['latestRevisionNameBefore'] -ceq (Get-AppName '--r4d5e6f') -and $record['latestRevisionNameAfter'] -ceq (Get-AppName '--r4d5e6f') -and
                    $record['revisionCountBefore'] -eq 2 -and $record['revisionCountAfter'] -eq 2) ($label + ': the app''s revisions are not recorded')
            }
            if ($type -ceq $script:Job) {
                Assert ($record['executionCountBefore'] -eq 1 -and $record['executionCountAfter'] -eq 1) ($label + ': the job''s executions are not recorded')
            }
        }
    }
}

Case 'probe: a 2xx that changed nothing beyond its provider''s stamps is ignored: the record, and no stop (shape probe M6)' {
    foreach ($type in $script:Types) {
        foreach ($kind in @('IfNoneMatch', 'IfMatch')) {
            $label = "$type $kind"
            $probe = New-Probe $type $script:Ignore
            $record = Invoke-Ignored $probe $kind $label
            Assert-Calls $probe $kind $label
            Assert-Record $record $probe $kind (Get-Outcome $type 'ignored') 200 $null '' $label
            Assert ($record['beforeSha256'] -cne $record['afterSha256']) ($label + ': the readback after is not the one read after the PUT')
        }
    }
    foreach ($status in @(201, 204, 299)) {
        foreach ($type in @($script:Identity, $script:Role)) {
            $probe = New-Probe $type { param($Fake) $Fake.HonourIfNoneMatch = $false; $Fake.HonourIfMatch = $false; $Fake.PutStatus = $status }
            $record = Invoke-Ignored $probe 'IfMatch' "$type HTTP $status"
            Assert-Record $record $probe 'IfMatch' (Get-Outcome $type 'ignored') $status $null '' "$type HTTP $status"
        }
    }
}

Case 'probe: a 2xx''s operation, waited out by the transport, is recorded; one not known to have succeeded leaves the outcome unknown: the record, then the unknown stop' {
    $cases = @(
        @('an operation that succeeded', 202, @{ kind = 'AzureAsyncOperation'; outcome = 'Succeeded'; error = $null }, $false, @('AzureAsyncOperation', 'Succeeded', $null)),
        @('an operation that failed', 202, @{ kind = 'Location'; outcome = 'Failed'; error = $null }, $true, @('Location', 'Failed', $null)),
        @('an operation not waited out', 201, @{ kind = 'AzureAsyncOperation'; outcome = 'unknown'; error = 'ARM operation not settled before the deadline' }, $true,
            @('AzureAsyncOperation', 'unknown', 'ARM operation not settled before the deadline')),
        @('an acceptance naming none', 202, @{ kind = $null; outcome = 'unknown'; error = 'accepted with no operation header' }, $true,
            @($null, 'unknown', 'accepted with no operation header')),
        @('an operation that is no object', 202, 'Succeeded', $true, @($null, $null, $null)),
        @('an operation read by name but no dictionary', 202, (New-Row ([ordered]@{ kind = 'AzureAsyncOperation'; outcome = 'Succeeded'; error = $null })),
            $true, @($null, $null, $null)))
    foreach ($case in $cases) {
        foreach ($type in @($script:Identity, $script:Role)) {
            $label = "$type, $($case[0])"
            $probe = New-Probe $type { param($Fake) $Fake.HonourIfNoneMatch = $false; $Fake.HonourIfMatch = $false; $Fake.PutStatus = $case[1]; $Fake.PutOperation = $case[2] }
            if ($case[3]) { $record = Invoke-Stopped $probe 'IfNoneMatch' $label $script:Unknown }
            else { $record = Invoke-Ignored $probe 'IfNoneMatch' $label }
            Assert-Record $record $probe 'IfNoneMatch' (Get-Outcome $type 'ignored') $case[1] $null '' $label -Unknown:$case[3] -Operation $case[4]
        }
    }
}

Case 'probe: any other answer is inconclusive (a role assignment''s, an answer), recorded as it is' {
    foreach ($answer in @(@(400, 'InvalidRequestContent'), @(404, 'ResourceNotFound'), @(409, 'Conflict'), @(411, 'LengthRequired'),
        @(413, 'RequestEntityTooLarge'), @(429, 'TooManyRequests'), @(199, 'Informational'), @(300, 'MultipleChoices'), @(304, 'NotModified'))) {
        foreach ($type in @($script:Identity, $script:Role)) {
            $probe = New-Probe $type { param($Fake) $Fake.HonourIfNoneMatch = $false; $Fake.HonourIfMatch = $false; $Fake.Reject = @{ status = $answer[0]; code = $answer[1] } }
            $record = Invoke-Probe $probe 'IfNoneMatch'
            Assert-Calls $probe 'IfNoneMatch' "$type HTTP $($answer[0])"
            Assert-Record $record $probe 'IfNoneMatch' (Get-Outcome $type 'inconclusive') $answer[0] $answer[1] '' "$type HTTP $($answer[0])"
        }
    }
}

Case 'probe: a 5xx is an answer whose outcome is unknown: the record, then the unknown stop' {
    foreach ($answer in @(@(500, 'InternalServerError'), @(502, 'BadGateway'), @(503, 'ServiceUnavailable'), @(504, 'GatewayTimeout'))) {
        foreach ($type in @($script:Identity, $script:Role)) {
            $label = "$type HTTP $($answer[0])"
            $probe = New-Probe $type { param($Fake) $Fake.HonourIfNoneMatch = $false; $Fake.HonourIfMatch = $false; $Fake.Reject = @{ status = $answer[0]; code = $answer[1] } }
            $record = Invoke-Stopped $probe 'IfNoneMatch' $label $script:Unknown
            Assert-Calls $probe 'IfNoneMatch' $label
            Assert-Record $record $probe 'IfNoneMatch' (Get-Outcome $type 'inconclusive') $answer[0] $answer[1] '' $label -Unknown
        }
    }
}

Case 'probe: no answer is inconclusive with an unknown outcome, a role assignment''s too: the record, then its exception (F3, F5)' {
    foreach ($type in @($script:Identity, $script:Role, $script:App)) {
        $label = "$type, a PUT with no answer"
        $probe = New-Probe $type { param($Fake) $Fake.PutThrows = 'before' }
        $record = Invoke-Stopped $probe 'IfNoneMatch' $label 'fixture: the PUT had no answer'
        Assert-Calls $probe 'IfNoneMatch' $label
        Assert-Record $record $probe 'IfNoneMatch' 'inconclusive' $null $null '' $label -Unknown -Failure 'fixture: the PUT had no answer'
        $label = "$type, a PUT that took effect with no answer"
        $probe = New-Probe $type { param($Fake) $Fake.HonourIfNoneMatch = $false; $Fake.HonourIfMatch = $false; $Fake.PutThrows = 'after' }
        $record = Invoke-Stopped $probe 'IfMatch' $label 'fixture: the PUT took effect, then had no answer'
        Assert-Record $record $probe 'IfMatch' 'inconclusive' $null $null '' $label -Unknown -Failure 'fixture: the PUT took effect, then had no answer'
        $label = "$type, a PUT that changed it with no answer"
        $probe = New-Probe $type { param($Fake) $Fake.HonourIfNoneMatch = $false; $Fake.HonourIfMatch = $false; $Fake.PutThrows = 'after'
            $Fake.Effect = { param($Item, $Fake) $Item.doc['properties']['vliteProbe'] = 'changed' } }
        $record = Invoke-Stopped $probe 'IfMatch' $label
        Assert-Record $record $probe 'IfMatch' 'not honoured with effect' $null $null 'document' $label -Unknown -Failure 'fixture: the PUT took effect, then had no answer' -Paths @('added $.properties.vliteProbe')
    }
    # An answer that is not one is no answer: no exception to pass on, so the pinned unknown stop.
    foreach ($answer in @(@{ value = $null }, @{ value = 'HTTP 412' }, @{ value = @{ status = '412'; errorCode = 'PreconditionFailed' } },
        @{ value = @{ status = 412.0 } }, @{ value = @{ status = [long]412 } }, @{ value = @(@{ status = 412 }, @{ status = 200 }) })) {
        foreach ($type in @($script:Identity, $script:Role)) {
            $label = "$type, the answer " + (ConvertTo-VLiteS8Canonical $answer.value)
            $probe = New-Probe $type { param($Fake) $Fake.PutAnswer = $answer }
            $record = Invoke-Stopped $probe 'IfNoneMatch' $label $script:Unknown
            Assert-Record $record $probe 'IfNoneMatch' 'inconclusive' $null $null '' $label -Unknown
        }
    }
}

Case 'probe: any PUT exception, whatever it says, is recorded with an unknown outcome and passed on as it is (F3)' {
    $thrown = @([TimeoutException]::new($script:Deadline), [Exception]::new('s8_probe_refused: transport'),
        [IO.IOException]::new('fixture: the connection was reset'), [InvalidOperationException]::new('ARM response is not valid UTF-8'))
    foreach ($exception in $thrown) {
        foreach ($type in @($script:Identity, $script:Role, $script:Job)) {
            $label = "$type, a PUT that threw '$($exception.Message)'"
            $probe = New-Probe $type { param($Fake) $Fake.PutThrows = $exception }
            $caught = $null
            try { $null = Invoke-Probe $probe 'IfNoneMatch' } catch { $caught = $_ }
            Assert ($null -ne $caught -and [object]::ReferenceEquals($caught.Exception, $exception)) ($label + ": not passed on as it was: '$($caught.Exception.Message)'")
            Assert ($probe.Fake.Persisted.Count -eq 1 -and $probe.Fake.Calls[$probe.Fake.Calls.Count - 1].seam -ceq 'Persist') ($label + ': the record was not written, last')
            Assert-Calls $probe 'IfNoneMatch' $label
            Assert-Record $probe.Fake.Persisted[0] $probe 'IfNoneMatch' 'inconclusive' $null $null '' $label -Unknown -Failure $exception.Message
        }
    }
    # The runner sends no PUT after it.
    foreach ($exception in $thrown) {
        $fake = New-RunnerFake
        $fake.PutThrows = $exception
        $caught = $null
        try { $null = Invoke-Runner $fake } catch { $caught = $_ }
        Assert ($null -ne $caught -and [object]::ReferenceEquals($caught.Exception, $exception)) "the runner did not pass on '$($exception.Message)' as it was"
        Assert ((Get-Puts $fake).Count -eq 1 -and $fake.Persisted.Count -eq 1 -and $fake.Persisted[0].unknownOutcome -eq $true) "the runner went on after '$($exception.Message)'"
    }
}

Case 'probe: a change beyond its provider''s stamps is not honoured with effect: the record, then the stop' {
    # Each effect, and the one path changedPaths names for it (M10).
    $effects = @(
        @('Microsoft.ContainerRegistry/registries', { param($Item, $Fake) $Item.doc['properties']['adminUserEnabled'] = $true }, 'changed $.properties.adminUserEnabled'),
        @($script:Identity, { param($Item, $Fake) $Item.doc['tags']['vliteProbe'] = 'changed' }, 'added $.tags.vliteProbe'),
        @('Microsoft.Storage/storageAccounts', { param($Item, $Fake) $Item.doc['properties']['accessTier'] = 'Cool' }, 'changed $.properties.accessTier'),
        @($script:BlobContainer, { param($Item, $Fake) $Item.doc['properties']['publicAccess'] = 'Blob' }, 'changed $.properties.publicAccess'),
        @($script:Role, { param($Item, $Fake) $Item.doc['properties']['condition'] = 'fixture: a condition' }, 'changed $.properties.condition'),
        @($script:App, { param($Item, $Fake) $Item.doc['properties']['template']['scale']['maxReplicas'] = 2 }, 'changed $.properties.template.scale.maxReplicas'),
        @($script:Job, { param($Item, $Fake) $Item.doc['properties']['configuration']['replicaTimeout'] = 600 }, 'changed $.properties.configuration.replicaTimeout'))
    foreach ($effect in $effects) {
        foreach ($kind in @('IfNoneMatch', 'IfMatch')) {
            $label = "$($effect[0]) $kind"
            $probe = New-Probe $effect[0] { param($Fake) $Fake.HonourIfNoneMatch = $false; $Fake.HonourIfMatch = $false; $Fake.Effect = $effect[1] }
            $record = Invoke-Stopped $probe $kind $label
            Assert-Calls $probe $kind $label
            Assert-Record $record $probe $kind 'not honoured with effect' 200 $null 'document' $label -Paths @($effect[2])
        }
    }
    # A change outranks the answer: a 412 with a change is a change, for a role assignment too.
    foreach ($type in @($script:Identity, $script:Role)) {
        $probe = New-Probe $type { param($Fake) $Fake.EffectAlways = $true; $Fake.Effect = { param($Item, $Fake) $Item.doc['properties']['vliteProbe'] = 'changed' } }
        $record = Invoke-Stopped $probe 'IfMatch' "$type, honoured with a change"
        Assert-Record $record $probe 'IfMatch' 'not honoured with effect' 412 'PreconditionFailed' 'document' "$type, honoured with a change" -Paths @('added $.properties.vliteProbe')
    }
}

Case 'probe: as the live providers answered, each type''s own stamps alone are no effect: recorded ignored, and no stop (shape probe M6)' {
    foreach ($type in $script:Types) {
        foreach ($kind in @('IfNoneMatch', 'IfMatch')) {
            $label = "$type $kind, answered as live"
            $probe = New-Probe $type { param($Fake) $null = Add-LiveProviders $Fake }
            $record = Invoke-Ignored $probe $kind $label
            $status = 200
            $operation = @($null, $null, $null)
            if ($type -cin @($script:Role, $script:Job)) { $status = 201 }
            if ($type -ceq $script:Job) { $operation = @('AzureAsyncOperation', 'Succeeded', $null) }
            Assert-Record $record $probe $kind (Get-Outcome $type 'ignored') $status $null '' $label -Operation $operation
        }
    }
    # A job's or an app's container's ephemeralStorage "", null and no key are one value, the provider's default (the
    # coordinator's amendment of M6 for jobs; M10 for apps, whose readbacks show "" too): any move among them is no
    # effect, and changedPaths is [].
    $none = '<none>'
    foreach ($type in @($script:Job, $script:App)) {
        $id = $script:TargetIds[[array]::IndexOf($script:Types, $type)]
        $noun = @{ $script:Job = 'job'; $script:App = 'app' }[$type]
        foreach ($move in @(@('', $null), @($null, ''), @('', $none), @($none, ''), @($null, $none), @($none, $null))) {
            $probe = New-Probe $type { param($Fake)
                & $script:Ignore $Fake
                $resources = $Fake.Items[$id].doc['properties']['template']['containers'][0]['resources']
                if ($move[0] -ceq $none) { $resources.Remove('ephemeralStorage') } else { $resources['ephemeralStorage'] = $move[0] }
                $Fake.StorageAfter = $move[1]
                $Fake.Effect = { param($Item, $Fake)
                    $resources = $Item.doc['properties']['template']['containers'][0]['resources']
                    if ($Fake.StorageAfter -ceq '<none>') { $resources.Remove('ephemeralStorage') } else { $resources['ephemeralStorage'] = $Fake.StorageAfter } } }
            $shown = @(foreach ($value in $move) { if ($value -ceq $none) { 'none' } else { ConvertTo-VLiteS8Canonical $value } })
            $label = "a$(if ($noun -ceq 'app') { 'n' }) $noun container's ephemeralStorage from $($shown[0]) to $($shown[1])"
            $record = Invoke-Ignored $probe 'IfNoneMatch' $label
            Assert-Record $record $probe 'IfNoneMatch' 'ignored' 200 $null '' $label
            $after = (ConvertFrom-VLiteS8Json (Get-Text $probe.Fake.Served[1]))['properties']['template']['containers'][0]['resources']
            $carried = if ($move[1] -ceq $none) { -not $after.Contains('ephemeralStorage') } else {
                $after.Contains('ephemeralStorage') -and (ConvertTo-VLiteS8Canonical $after['ephemeralStorage']) -ceq (ConvertTo-VLiteS8Canonical $move[1]) }
            Assert $carried ($label + ': the readback after does not carry the new value')
        }
    }
}

function Set-Storage($Doc, [string]$List, $Value) {
    # properties.template.<List>[0].resources.ephemeralStorage set to Value, or removed for '<none>'; a container (an
    # init container's shape) is made where the document has none there.
    $properties = $Doc['properties']
    if (-not $properties.Contains('template')) { $properties['template'] = [ordered]@{} }
    $template = $properties['template']
    if (-not $template.Contains($List) -or $null -eq $template[$List]) { $template[$List] = @(New-Container 'init') }
    $resources = @($template[$List])[0]['resources']
    if ($Value -ceq '<none>') { $resources.Remove('ephemeralStorage') } else { $resources['ephemeralStorage'] = $Value }
}

Case 'probe: only each type''s own stamps: any other change, or one of them on another type, is an effect and stops the run (shape probe M6)' {
    # Each case, and the one path changedPaths names for it (M10).
    $cases = @(
        @('an identity''s properties.lastModifiedTime', $script:Identity, { param($Fake) },
            { param($Item, $Fake) $Item.doc['properties']['lastModifiedTime'] = '2026-12-04T10:31:00.0000000Z' }, 'added $.properties.lastModifiedTime'),
        @('an app''s properties.updatedOn', $script:App, { param($Fake) },
            { param($Item, $Fake) $Item.doc['properties']['updatedOn'] = '2026-12-04T10:31:00.1234567Z' }, 'added $.properties.updatedOn'),
        @('a blob container''s lastModifiedTime spelled LastModifiedTime', $script:BlobContainer, { param($Fake)
                # An [ordered] map matches keys without case, so the member is renamed into a new one.
                $item = $Fake.Items[$script:Ids.containers['s8-data']]
                $properties = [ordered]@{}
                foreach ($key in @($item.doc['properties'].Keys)) {
                    if ($key -ceq 'lastModifiedTime') { $properties['LastModifiedTime'] = $item.doc['properties'][$key] } else { $properties[$key] = $item.doc['properties'][$key] }
                }
                $item.doc['properties'] = $properties },
            { param($Item, $Fake) $Item.doc['properties']['LastModifiedTime'] = '2026-12-04T10:31:00.0000000Z' }, 'changed $.properties.LastModifiedTime'),
        @('a blob container''s lastModifiedTime with its publicAccess', $script:BlobContainer, { param($Fake) },
            { param($Item, $Fake) $Item.doc['properties']['lastModifiedTime'] = '2026-12-04T10:31:00.0000000Z'; $Item.doc['properties']['publicAccess'] = 'Blob' },
            'changed $.properties.publicAccess'),
        @('a grant''s updatedOn with its updatedBy', $script:Role, { param($Fake) },
            { param($Item, $Fake) $Item.doc['properties']['updatedOn'] = '2026-12-04T10:31:00.1234567Z'; $Item.doc['properties']['updatedBy'] = '6f7a8b9c-0d1e-4f2a-8b3c-4d5e6f7a8b9c' },
            'changed $.properties.updatedBy'),
        # Live, a grant's 201 answer showed a new createdOn (samples\ra-probe-im.json), while its readback after kept the
        # first (ra-predelete.json). A createdOn that moves in the readback is a re-created grant: an effect.
        @('a grant''s createdOn with its updatedOn', $script:Role, { param($Fake) },
            { param($Item, $Fake) $Item.doc['properties']['createdOn'] = '2026-12-04T10:31:00.1234567Z'; $Item.doc['properties']['updatedOn'] = '2026-12-04T10:31:00.1234567Z' },
            'changed $.properties.createdOn'))
    foreach ($case in $cases) {
        $probe = New-Probe $case[1] { param($Fake) & $script:Ignore $Fake; $null = & $case[2] $Fake; $Fake.Effect = $case[3] }
        $record = Invoke-Stopped $probe 'IfNoneMatch' $case[0]
        Assert-Record $record $probe 'IfNoneMatch' 'not honoured with effect' 200 $null 'document' $case[0] -Paths @($case[4])
    }
    # A job's or an app's container's ephemeralStorage moving to or from a value that is not "", null or none, or from
    # one such value to another ("2Gi" to "4Gi"), is an effect; so is any move of an init container's, or of the same
    # member on another type (the coordinator's amendment of M6; M10). The comparables are what changedPaths compares, so
    # "" to 1Gi is 1Gi added. Each move: [label, type, the container list, before, after, the path changedPaths names].
    $none = '<none>'
    $storage = '$.properties.template.containers[0].resources.ephemeralStorage'
    $initStorage = '$.properties.template.initContainers[0].resources.ephemeralStorage'
    $moves = [Collections.Generic.List[object]]::new()
    foreach ($type in @($script:Job, $script:App)) {
        $noun = @{ $script:Job = 'a job'; $script:App = 'an app' }[$type]
        foreach ($move in @(@('', '1Gi', 'added'), @($none, '1Gi', 'added'), @('2Gi', $null, 'removed'), @('2Gi', '', 'removed'),
            @('2Gi', $none, 'removed'), @('2Gi', '4Gi', 'changed'))) {
            $shown = @(foreach ($value in $move[0], $move[1]) { if ($value -ceq $none) { 'none' } else { ConvertTo-VLiteS8Canonical $value } })
            $moves.Add(@("$noun container's ephemeralStorage from $($shown[0]) to $($shown[1])", $type, 'containers', $move[0], $move[1], "$($move[2]) $storage"))
        }
        $moves.Add(@("$noun init container's ephemeralStorage from """" to null", $type, 'initContainers', '', $null, "changed $initStorage"))
    }
    $moves.Add(@('an identity''s properties.template.containers[0].resources.ephemeralStorage from "" to null', $script:Identity, 'containers', '', $null,
        "changed $storage"))
    foreach ($move in $moves) {
        $probe = New-Probe $move[1] { param($Fake)
            & $script:Ignore $Fake
            $Fake.StorageMove = $move
            Set-Storage @($Fake.Items.Values)[0].doc $move[2] $move[3]
            $Fake.Effect = { param($Item, $Fake) Set-Storage $Item.doc $Fake.StorageMove[2] $Fake.StorageMove[4] } }
        $record = Invoke-Stopped $probe 'IfNoneMatch' $move[0]
        Assert-Record $record $probe 'IfNoneMatch' 'not honoured with effect' 200 $null 'document' $move[0] -Paths @($move[5])
    }
}

Case 'probe: changedPaths names each place the comparables differ, paths only: sorted, once each, with its kind (M10)' {
    # An app changed in many places at once: members added, removed and changed at each depth; arrays compared by index,
    # their extra indices added or removed; a member renamed only in case; names that are no identifier, quoted; and its
    # stamps, which are no path. The values the change wrote must not reach the record.
    $identity = $script:Ids.identities['w0']
    $values = @('20.0.0.9', '20.0.0.3', 'Stopped', 'fixture-tag-value', '1a2b3c4d-0000-4000-8000-0000000000aa', 'fixture-ingress')
    $probe = New-Probe $script:App { param($Fake) & $script:Ignore $Fake
        $Fake.Effect = { param($Item, $Fake)
            $properties = $Item.doc['properties']
            $properties['outboundIpAddresses'] = @('20.0.0.1', '20.0.0.9', '20.0.0.3')
            $properties['template']['containers'][0]['args'] = @('--serve-mode')
            $properties['configuration'].Remove('maxInactiveRevisions')
            $properties['configuration']['ingress'] = [ordered]@{ fqdn = 'fixture-ingress'; external = $false }
            $properties['runningStatus'] = 'Stopped'
            $properties['aaa'] = 1
            $Item.doc['tags']['x-probe'] = 'fixture-tag-value'
            $identities = $Item.doc['identity']['userAssignedIdentities']
            $identities[@($identities.Keys)[0]]['clientId'] = '1a2b3c4d-0000-4000-8000-0000000000aa'
            # workloadProfileName renamed WorkloadProfileName, its value the same: an [ordered] map matches keys without
            # case, so it is rebuilt.
            $renamed = [ordered]@{}
            foreach ($key in @($properties.Keys)) {
                if ($key -ceq 'workloadProfileName') { $renamed['WorkloadProfileName'] = $properties[$key] } else { $renamed[$key] = $properties[$key] }
            }
            $Item.doc['properties'] = $renamed } }
    $label = 'an app changed in many places'
    $record = Invoke-Stopped $probe 'IfNoneMatch' $label
    Assert-Record $record $probe 'IfNoneMatch' 'not honoured with effect' 200 $null 'document' $label -Paths @(
        ('changed $.identity.userAssignedIdentities["' + $identity + '"].clientId'), 'added $.properties.WorkloadProfileName',
        'added $.properties.aaa', 'changed $.properties.configuration.ingress', 'removed $.properties.configuration.maxInactiveRevisions',
        'changed $.properties.outboundIpAddresses[1]', 'added $.properties.outboundIpAddresses[2]', 'changed $.properties.runningStatus',
        'removed $.properties.template.containers[0].args[1]', 'removed $.properties.workloadProfileName', 'added $.tags["x-probe"]')
    foreach ($entry in @($record['changedPaths'])) { Assert ((Get-VLiteS8SortedKeys $entry) -ceq 'kind,path') ($label + ": an entry carries $(Get-VLiteS8SortedKeys $entry)") }
    $text = ConvertTo-VLiteS8Canonical $probe.Fake.Persisted[0]
    foreach ($value in $values) { Assert ($text.IndexOf($value, [StringComparison]::Ordinal) -lt 0) ($label + ": the record carries the value $value") }
    Assert ((ConvertTo-VLiteS8Canonical $probe.Fake.Persisted[0]['changedPaths']) -ceq (ConvertTo-VLiteS8Canonical $record['changedPaths'])) ($label + ': the record written names other paths')
}

Case 'probe: changedPaths stops at its bound, keeping the first paths in its order, and says it was cut (M10)' {
    # The app's outbound addresses grow by n, each new index a path added: n = the bound lists them all; one more is cut,
    # and the one left out is the last in ordinal order ([9]), not the last index.
    $limit = 1024
    foreach ($case in @(@('exactly the bound', $limit, $false), @('one past the bound', ($limit + 1), $true))) {
        $probe = New-Probe $script:App { param($Fake) & $script:Ignore $Fake; $Fake.Grow = $case[1]
            $Fake.Effect = { param($Item, $Fake)
                $grown = @(for ($i = 0; $i -lt $Fake.Grow; $i++) { '20.1.' + [Math]::Floor($i / 256) + '.' + ($i % 256) })
                $Item.doc['properties']['outboundIpAddresses'] = @(@($Item.doc['properties']['outboundIpAddresses']) + $grown) } }
        $record = Invoke-Stopped $probe 'IfNoneMatch' $case[0]
        $all = [string[]]@(for ($i = 2; $i -lt 2 + $case[1]; $i++) { '$.properties.outboundIpAddresses[' + $i + ']' })
        [Array]::Sort($all, [StringComparer]::Ordinal)
        $expected = @($all | Select-Object -First $limit | ForEach-Object { "added $_" })
        Assert-Record $record $probe 'IfNoneMatch' 'not honoured with effect' 200 $null 'document' $case[0] -Paths $expected -Truncated:([bool]$case[2])
        if ($case[2]) { Assert (@($record['changedPaths'] | Where-Object { $_['path'] -ceq '$.properties.outboundIpAddresses[9]' }).Count -eq 0) 'the cut kept [9]' }
    }
}

Case 'probe: Microsoft.App''s systemData times with no offset read as UTC, as cleanup reads them (shape probe M3)' {
    # samples\job-get-1.json: the job's createdAt and lastModifiedAt, 2026-12-08T01:36:08.2306127, carry no offset.
    # Read-VLiteS8SafetyProbeState reads createdAt so, and Test-VLiteS8SafetyProbeOwned compares it with the ledger's or,
    # with none there (N2), with lastModifiedAt: the fixture's instant, spelled as Microsoft.App spells it.
    $plain = $script:Stamp.TrimEnd('Z')
    $bad = [Collections.Generic.List[string]]::new()
    foreach ($type in @($script:App, $script:Job)) {
        $id = $script:TargetIds[[array]::IndexOf($script:Types, $type)]
        foreach ($ledger in @('systemData', 'markers-only')) {
            $probe = New-Probe $type { param($Fake) $data = $Fake.Items[$id].doc['systemData']; $data['createdAt'] = $plain; $data['lastModifiedAt'] = $plain }
            if ($ledger -ceq 'markers-only') { $probe.Target['createdAt'] = $null }
            $state = Read-VLiteS8SafetyProbeState $probe.Target $probe.Fake.Seams
            if (-not $state.readable -or $state.createdAt -cne $script:CreatedAt) { $bad.Add("$type ($ledger): read createdAt '$($state.createdAt)', readable $($state.readable)") }
            $probe = New-Probe $type { param($Fake) $data = $Fake.Items[$id].doc['systemData']; $data['createdAt'] = $plain; $data['lastModifiedAt'] = $plain }
            if ($ledger -ceq 'markers-only') { $probe.Target['createdAt'] = $null }
            $refusal = Get-Message { $script:Returned = Invoke-Probe $probe 'IfNoneMatch' }
            if ($refusal.Length -gt 0 -or $script:Returned['outcome'] -cne 'honoured' -or (Get-Puts $probe.Fake).Count -ne 1) {
                $bad.Add("$type ($ledger): the probe was refused or not sent: '$refusal'")
            }
        }
    }
    # Malformed, it is no time, as cleanup holds: nothing is sent.
    foreach ($value in @('2026-12-04 10:00:30.1234567', '2026-12-04T10:00:30.12345678')) {
        $probe = New-Probe $script:Job { param($Fake) $data = $Fake.Items[$script:Ids.job].doc['systemData']; $data['createdAt'] = $value; $data['lastModifiedAt'] = $value }
        $refusal = Get-Message { Invoke-Probe $probe 'IfNoneMatch' }
        if ($refusal -cne 's8_probe_refused: readback' -or (Get-Puts $probe.Fake).Count -ne 0) { $bad.Add("'$value': '$refusal', $((Get-Puts $probe.Fake).Count) PUTs") }
    }
    Assert ($bad.Count -eq 0) ($bad -join '; ')
}

Case 'probe: an app''s latestRevisionName and revision count, recorded and compared' {
    $probe = New-Probe $script:App { param($Fake) $Fake.HonourIfNoneMatch = $false; $Fake.HonourIfMatch = $false
        $Fake.Effect = { param($Item, $Fake) $Item.revisions.Add($Item.doc['name'] + '--r7f8a9b'); $Item.doc['properties']['latestRevisionName'] = $Item.doc['name'] + '--r7f8a9b' } }
    $record = Invoke-Stopped $probe 'IfNoneMatch' 'a new latest revision'
    Assert-Record $record $probe 'IfNoneMatch' 'not honoured with effect' 200 $null 'document,latestRevisionName,revisionCount' 'a new latest revision' -Paths @('changed $.properties.latestRevisionName')
    Assert ($record['latestRevisionNameBefore'] -ceq (Get-AppName '--r4d5e6f') -and $record['latestRevisionNameAfter'] -ceq (Get-AppName '--r7f8a9b') -and
        $record['revisionCountBefore'] -eq 2 -and $record['revisionCountAfter'] -eq 3) 'the new revision is not recorded'
    foreach ($change in @(@('a revision added', { param($Item, $Fake) $Item.revisions.Add($Item.doc['name'] + '--r0c1d2e') }, 3),
        @('a revision gone', { param($Item, $Fake) $Item.revisions.RemoveAt(0) }, 1))) {
        $probe = New-Probe $script:App { param($Fake) $Fake.EffectAlways = $true; $Fake.Effect = $change[1] }
        $record = Invoke-Stopped $probe 'IfMatch' $change[0]
        Assert-Record $record $probe 'IfMatch' 'not honoured with effect' 412 'PreconditionFailed' 'revisionCount' $change[0]
        Assert ($record['revisionCountBefore'] -eq 2 -and $record['revisionCountAfter'] -eq $change[2] -and
            $record['latestRevisionNameAfter'] -ceq (Get-AppName '--r4d5e6f')) ($change[0] + ': the counts are not recorded')
    }
}

Case 'probe: a job''s executions, recorded instead of revisions, and said so' {
    $probe = New-Probe $script:Job { param($Fake) $Fake.HonourIfNoneMatch = $false; $Fake.HonourIfMatch = $false
        $Fake.Effect = { param($Item, $Fake) $Item.executions.Add($Item.doc['name'] + '-e4f5a6b') } }
    $record = Invoke-Stopped $probe 'IfMatch' 'an execution started'
    Assert-Record $record $probe 'IfMatch' 'not honoured with effect' 200 $null 'executionCount' 'an execution started'
    Assert ($record['executionCountBefore'] -eq 1 -and $record['executionCountAfter'] -eq 2) 'the execution counts are not recorded'
}

Case 'probe: a new incarnation is a change, though its document reads the same' {
    foreach ($change in @(@('a replacement', { param($Item, $Fake) $Item.doc['systemData']['createdAt'] = '2026-12-04T10:30:01.0000000Z' }),
        @('systemData gone', { param($Item, $Fake) $Item.doc.Remove('systemData') }))) {
        $probe = New-Probe $script:Identity { param($Fake) $Fake.HonourIfNoneMatch = $false; $Fake.HonourIfMatch = $false; $Fake.Effect = $change[1] }
        $record = Invoke-Stopped $probe 'IfNoneMatch' $change[0]
        Assert-Record $record $probe 'IfNoneMatch' 'not honoured with effect' 200 $null 'createdAt' $change[0]
    }
}

Case 'probe: the readback before must be the target''s own as cleanup judges it, or nothing is sent (F2)' {
    $w0 = Get-Record $script:Ids.identities['w0']
    function New-Answer($Document) { return @{ status = 200; bytes = (New-Bytes (ConvertTo-ArmJson $Document)) } }
    function Edit-Document($Record, [scriptblock]$Edit) { $document = New-Document $Record; $null = & $Edit $document; return $document }
    $cases = @(
        @('no answer', 'fixture: the GET had no answer'),
        @('a 404', @{ status = 404; bytes = (New-Bytes '{"error": {"code": "ResourceNotFound"}}') }),
        @('a 404 with its readback', @{ status = 404; bytes = (New-Bytes (ConvertTo-ArmJson (New-Document $w0))) }),
        @('a 500', @{ status = 500; bytes = (New-Bytes '{"error": {"code": "InternalServerError"}}') }),
        @('a status that is no number', @{ status = '200'; bytes = (New-Bytes (ConvertTo-ArmJson (New-Document $w0))) }),
        @('text, not bytes', @{ status = 200; bytes = (ConvertTo-ArmJson (New-Document $w0)) }),
        @('no JSON', @{ status = 200; bytes = (New-Bytes 'not json') }),
        @('another resource', (New-Answer (New-Document (Get-Record $script:Ids.identities['gw'])))),
        @('another type', (New-Answer (Edit-Document $w0 { param($d) $d['type'] = 'Microsoft.ContainerRegistry/registries' }))),
        @('another operation''s marker', (New-Answer (Edit-Document $w0 { param($d) $d['tags']['vliteMeasurementOperation'] = 'create-id-gw' }))),
        @('another plan''s marker', (New-Answer (Edit-Document $w0 { param($d) $d['tags']['vliteMeasurementPlan'] = (Get-TextHash 'fixture: another plan') }))),
        @('another body''s marker', (New-Answer (Edit-Document $w0 { param($d) $d['tags']['vliteMeasurementBody'] = (Get-TextHash 'fixture: another body') }))),
        @('no markers', (New-Answer (Edit-Document $w0 { param($d) $d.Remove('tags') }))),
        @('another incarnation', (New-Answer (Edit-Document $w0 { param($d) $d['systemData']['createdAt'] = '2026-12-04T10:30:01.0000000Z' }))),
        @('no systemData', (New-Answer (Edit-Document $w0 { param($d) $d.Remove('systemData') }))),
        # What cleanup's Resolve-VLiteS8Operation checks besides: each expected tag's exact value, an identity's principal and client.
        @('an expected tag altered', (New-Answer (Edit-Document $w0 { param($d) $d['tags']['vliteMeasurementOwner'] = 'someone-else' }))),
        @('an expected tag gone', (New-Answer (Edit-Document $w0 { param($d) $d['tags'].Remove('vliteMeasurementExpires') }))),
        @('an expected tag in another case', (New-Answer (Edit-Document $w0 { param($d) $d['tags']['vliteMeasurement'] = $script:RunId.ToUpperInvariant() }))),
        @('another principal', (New-Answer (Edit-Document $w0 { param($d) $d['properties']['principalId'] = '1a2b3c4d-0000-4000-8000-0000000000ff' }))),
        @('its principal in capitals', (New-Answer (Edit-Document $w0 { param($d) $d['properties']['principalId'] = $script:IdentityPrincipal.ToUpperInvariant() }))),
        @('no principal', (New-Answer (Edit-Document $w0 { param($d) $d['properties'].Remove('principalId') }))),
        @('another client', (New-Answer (Edit-Document $w0 { param($d) $d['properties']['clientId'] = '1a2b3c4d-0000-4000-8000-0000000000fe' }))),
        @('no client', (New-Answer (Edit-Document $w0 { param($d) $d['properties'].Remove('clientId') }))))
    foreach ($case in $cases) {
        $probe = New-Probe $script:Identity { param($Fake) $Fake.GetAnswers[1] = $case[1] }
        Refuses { Invoke-Probe $probe 'IfNoneMatch' } 'readback' $case[0]
        Assert-NothingSent $probe $case[0]
    }
    # A grant's principal (exact), role and scope.
    $grant = Get-Record $script:FirstGrant.id
    foreach ($case in @(
        @('another principal', { param($d) $d['properties']['principalId'] = '1a2b3c4d-0000-4000-8000-0000000000ff' }),
        @('its principal in capitals', { param($d) $d['properties']['principalId'] = $script:GrantPrincipal.ToUpperInvariant() }),
        @('no principal', { param($d) $d['properties'].Remove('principalId') }),
        @('another role', { param($d) $d['properties']['roleDefinitionId'] = $d['properties']['roleDefinitionId'] + '0' }),
        @('another scope', { param($d) $d['properties']['scope'] = $d['properties']['scope'] + '/blobServices/default' }),
        @('no scope', { param($d) $d['properties'].Remove('scope') }))) {
        $probe = New-Probe $script:Role { param($Fake) $Fake.GetAnswers[1] = (New-Answer (Edit-Document $grant $case[1])) }
        Refuses { Invoke-Probe $probe 'IfNoneMatch' } 'readback' "a grant with $($case[0])"
        Assert-NothingSent $probe "a grant with $($case[0])"
    }
    # The other marker carriers: a container's metadata and a role assignment's description.
    $container = New-Document (Get-Record $script:Ids.containers['s8-data'])
    $container['properties']['metadata']['vliteMeasurementOperation'] = 'create-s8-control'
    $role = New-Document $grant
    $role['properties']['description'] = $role['properties']['description'].Replace('operation=grant-', 'operation=grant-x')
    foreach ($case in @(@($script:BlobContainer, $container), @($script:Role, $role))) {
        $probe = New-Probe $case[0] { param($Fake) $Fake.GetAnswers[1] = (New-Answer $case[1]) }
        Refuses { Invoke-Probe $probe 'IfMatch' } 'readback' "$($case[0]) with another operation's marker"
        Assert-NothingSent $probe $case[0]
    }
    # An app's revisions and a job's executions are part of its readback.
    foreach ($case in @(@($script:App, 'no list', 'fixture: the list had no answer'), @($script:Job, 'no list', 'fixture: the list had no answer'),
        @($script:App, 'an item that is no object', @('not an object')), @($script:Job, 'an item without its name', @([ordered]@{ id = 'x' })))) {
        $probe = New-Probe $case[0] { param($Fake) $Fake.ListAnswers[1] = $case[2] }
        Refuses { Invoke-Probe $probe 'IfNoneMatch' } 'readback' "$($case[0]): $($case[1])"
        Assert-NothingSent $probe "$($case[0]): $($case[1])"
    }
    # As ARM compares them: a tag's name, and a grant's role and scope, in another case are the same.
    $probe = New-Probe $script:Identity { param($Fake)
        $item = $Fake.Items[$script:Ids.identities['w0']]
        $tags = [ordered]@{}
        foreach ($key in @($item.doc['tags'].Keys)) { $tags[$key.ToUpperInvariant()] = $item.doc['tags'][$key] }
        $item.doc['tags'] = $tags }
    $record = Invoke-Probe $probe 'IfNoneMatch'
    Assert ($record['outcome'] -ceq 'honoured' -and (Get-Puts $probe.Fake).Count -eq 1) 'tag names ARM spells in capitals were refused'
    $probe = New-Probe $script:Role { param($Fake)
        $properties = $Fake.Items[$script:FirstGrant.id].doc['properties']
        $properties['roleDefinitionId'] = $properties['roleDefinitionId'].ToUpperInvariant()
        $properties['scope'] = $properties['scope'].ToUpperInvariant() }
    $record = Invoke-Probe $probe 'IfNoneMatch'
    Assert ($record['outcome'] -ceq 'answer' -and $record['status'] -eq 412 -and (Get-Puts $probe.Fake).Count -eq 1) 'a role and scope ARM spells in capitals were refused'
}

Case 'probe: with no createdAt in the ledger, a readback''s systemData must prove a genuine create, as cleanup requires (N2)' {
    # Resolve-VLiteS8Operation: a record that proved ownership by markers only, whose readback carries systemData, is the
    # run's own only if that systemData shows its create was the last write. With createdAt in the ledger, only it counts.
    $bad = [Collections.Generic.List[string]]::new()
    $id = $script:Ids.identities['w0']
    foreach ($case in @(
        @('modified after its create', $true, { param($s) $s['lastModifiedAt'] = '2026-12-04T10:30:01.0000000Z' }),
        @('modified by another', $true, { param($s) $s['lastModifiedBy'] = '6f7a8b9c-0d1e-4f2a-8b3c-4d5e6f7a8b9c' }),
        @('modified by its creator spelled in capitals', $true, { param($s) $s['lastModifiedBy'] = $script:Creator.ToUpperInvariant() }),
        @('modified by another kind of principal', $true, { param($s) $s['lastModifiedByType'] = 'Application' }),
        @('no creator', $true, { param($s) $s.Remove('createdBy') }),
        @('a creator that is no text', $true, { param($s) $s['createdBy'] = 5; $s['lastModifiedBy'] = 5 }),
        @('no last modifier', $true, { param($s) $s.Remove('lastModifiedBy') }),
        @('no creator type', $true, { param($s) $s.Remove('createdByType') }),
        @('no last modifier type', $true, { param($s) $s.Remove('lastModifiedByType') }),
        @('no last modification time', $true, { param($s) $s.Remove('lastModifiedAt') }),
        @('a last modification time that is no time', $true, { param($s) $s['lastModifiedAt'] = 'yesterday' }),
        @('a genuine create', $false, { param($s) }),
        @('a genuine create, its times spelled two ways', $false, { param($s) $s['lastModifiedAt'] = '2026-12-04T10:00:30.1234567+00:00' }))) {
        foreach ($ledger in @('markers-only', 'systemData')) {
            $edit = $case[2]
            $probe = New-Probe $script:Identity { param($Fake) $null = & $edit $Fake.Items[$id].doc['systemData'] }.GetNewClosure()
            if ($ledger -ceq 'markers-only') { $probe.Target['createdAt'] = $null }
            $refusal = Get-Message { Invoke-Probe $probe 'IfNoneMatch' }
            if ($case[1] -and $ledger -ceq 'markers-only') {
                if ($refusal -cne 's8_probe_refused: readback' -or @($probe.Fake.Calls | Where-Object { $_.seam -cin @('ArmProbePut', 'Persist') }).Count -ne 0) {
                    $bad.Add("$($case[0]) ($ledger): '$refusal', $((Get-Puts $probe.Fake).Count) PUTs")
                }
            } elseif ($refusal.Length -gt 0 -or (Get-Puts $probe.Fake).Count -ne 1) {
                $bad.Add("$($case[0]) ($ledger) was refused: '$refusal'")
            }
        }
    }
    Assert ($bad.Count -eq 0) ($bad -join '; ')
}

Case 'probe: a readback after that can''t be read stops the run, with its record' {
    $gw = New-Bytes (ConvertTo-ArmJson (New-Document (Get-Record $script:Ids.identities['gw'])))
    $error404 = New-Bytes '{"error": {"code": "ResourceNotFound"}}'
    foreach ($case in @(@('no answer', 'fixture: the GET had no answer', $null), @('a 404', @{ status = 404; bytes = $error404 }, 404),
        @('another resource', @{ status = 200; bytes = $gw }, 200), @('no JSON', @{ status = 200; bytes = (New-Bytes 'not json') }, 200))) {
        $probe = New-Probe $script:Identity { param($Fake) $Fake.GetAnswers[2] = $case[1] }
        $record = Invoke-Stopped $probe 'IfNoneMatch' $case[0]
        Assert-Record $record $probe 'IfNoneMatch' 'not honoured with effect' 412 'PreconditionFailed' 'readback' $case[0]
        Assert ((ConvertTo-VLiteS8Canonical $record['afterStatus']) -ceq (ConvertTo-VLiteS8Canonical $case[2])) ($case[0] + ": afterStatus is $($record['afterStatus'])")
    }
    foreach ($type in @($script:App, $script:Job)) {
        $probe = New-Probe $type { param($Fake) $Fake.ListAnswers[2] = 'fixture: the list had no answer' }
        $record = Invoke-Stopped $probe 'IfMatch' "$type without its list after"
        Assert-Record $record $probe 'IfMatch' 'not honoured with effect' 412 'PreconditionFailed' 'readback' "$type without its list after"
    }
}

Case 'probe: refuses a kind, target, seams or eligibility that are not one, before any call' {
    $probe = New-Probe $script:Identity
    foreach ($kind in @('ifNoneMatch', 'IfNone', 'If-None-Match', 'IFMATCH', '', $null)) {
        Refuses { Invoke-Probe $probe $kind } 'kind' "kind '$kind'"
    }
    $step = @($script:Plan.resources | Where-Object { $null -ne $_.step })[0]
    $original = @($script:VLiteS8Originals | Where-Object { $_.type -ceq $script:App })[0]
    $outside = '/subscriptions/00000000-0000-4000-8000-000000000000/resourceGroups/vlite-ha-test-20261126/providers/Microsoft.ManagedIdentity/userAssignedIdentities/vha-s8-0123456789ab-id-w0'
    $identity = $script:Ids.identities['w0']
    $variants = @(@($identity, @{ type = 'Microsoft.App/managedEnvironments' }), @($identity, @{ type = 'Microsoft.ContainerRegistry/registries' }),
        @($identity, @{ id = $outside }), @($identity, @{ id = $identity.ToUpperInvariant() }), @($script:Ids.job, @{ id = $step.id }),
        @($script:Ids.apps['w0'], @{ id = $original.id }), @($identity, @{ operationId = 'create id-w0' }), @($identity, @{ operationId = $null }),
        @($identity, @{ planSha256 = 'ABC' }), @($identity, @{ bodySha256 = (Get-TextHash 'x').ToUpperInvariant() }), @($identity, @{ createdAt = 5 }),
        @($identity, @{ tagsExpected = $null }), @($identity, @{ tagsExpected = 'tags' }), @($identity, @{ tagsExpected = @{ vliteMeasurement = 5 } }),
        @($identity, @{ principalId = 'not-a-guid' }), @($identity, @{ principalId = $script:IdentityPrincipal.ToUpperInvariant() }),
        @($identity, @{ clientId = $null }), @($identity, @{ roleDefinitionId = '/x' }), @($identity, @{ scope = '/x' }),
        @($script:FirstGrant.id, @{ tagsExpected = [ordered]@{} }), @($script:FirstGrant.id, @{ principalId = $null }),
        @($script:FirstGrant.id, @{ roleDefinitionId = '' }), @($script:FirstGrant.id, @{ scope = $null }),
        @($script:FirstGrant.id, @{ clientId = $script:IdentityClient }), @($script:Ids.containers['s8-data'], @{ principalId = $script:IdentityPrincipal }))
    foreach ($variant in $variants) {
        $target = New-Target (Get-Record $variant[0])
        foreach ($key in @($variant[1].Keys)) { $target[$key] = $variant[1][$key] }
        Refuses { Invoke-VLiteS8SafetyProbe $target 'IfNoneMatch' $probe.Fake.Seams $probe.Eligibility } 'target' ('target ' + (ConvertTo-VLiteS8Canonical $variant[1]))
    }
    $target = New-Target (Get-Record $identity)
    $target.Remove('bodySha256')
    Refuses { Invoke-VLiteS8SafetyProbe $target 'IfNoneMatch' $probe.Fake.Seams $probe.Eligibility } 'target' 'a target without its body hash'
    $target = New-Target (Get-Record $identity)
    $tags = [Collections.Specialized.NameValueCollection]::new()
    foreach ($key in @($target['tagsExpected'].Keys)) { $tags.Add([string]$key, [string]$target['tagsExpected'][$key]) }
    $target['tagsExpected'] = $tags
    Refuses { Invoke-VLiteS8SafetyProbe $target 'IfNoneMatch' $probe.Fake.Seams $probe.Eligibility } 'target' 'a target whose expected tags are its own, in a collection that is no dictionary'
    Refuses { Invoke-VLiteS8SafetyProbe $null 'IfNoneMatch' $probe.Fake.Seams $probe.Eligibility } 'target' 'no target'
    foreach ($name in @('ArmGet', 'ArmList', 'ArmCreation', 'ArmProbePut', 'Persist')) {
        $seams = @{}
        foreach ($key in @($probe.Fake.Seams.Keys)) { if ($key -cne $name) { $seams[$key] = $probe.Fake.Seams[$key] } }
        Refuses { Invoke-VLiteS8SafetyProbe $probe.Target 'IfNoneMatch' $seams $probe.Eligibility } 'seams' "seams without $name"
        $seams[$name] = 'not a script block'
        Refuses { Invoke-VLiteS8SafetyProbe $probe.Target 'IfNoneMatch' $seams $probe.Eligibility } 'seams' "seams whose $name is no script block"
    }
    Refuses { Invoke-VLiteS8SafetyProbe $probe.Target 'IfNoneMatch' $null $probe.Eligibility } 'seams' 'no seams'
    foreach ($case in @(@('none', $null), @('text', 'eligible'), @('a forged nonce', [ordered]@{ schema = 'vlite.s8-probe-eligibility/1'; runId = $script:RunId
            planSha256 = $script:PlanSha; stop = 'checkpoint'; nonce = ('0' * 32) }))) {
        Refuses { Invoke-VLiteS8SafetyProbe $probe.Target 'IfNoneMatch' $probe.Fake.Seams $case[1] } 'eligibility' ('a single probe with ' + $case[0])
    }
    Assert ($probe.Fake.Calls.Count -eq 0) "a refused probe made $($probe.Fake.Calls.Count) calls"
}

Case 'creation: a target whose creation this process does not hold is recorded not sent, and the run goes on (F1)' {
    foreach ($type in $script:Types) {
        foreach ($kind in @('IfNoneMatch', 'IfMatch')) {
            $label = "$type $kind without its creation"
            $probe = New-Probe $type { param($Fake) foreach ($id in @($Fake.Items.Keys)) { $null = $Fake.NoCreation.Add($id) } }
            $record = Invoke-Probe $probe $kind
            $texts = @($probe.Fake.Calls | ForEach-Object { $_.text })
            Assert (($texts -join ' | ') -ceq "ArmCreation $($probe.Target.id) | Persist") ($label + ": the calls were $($texts -join ' | ')")
            Assert-RecordShape $record $probe.Target $kind $label
            Assert ($record['skipped'] -ceq $script:NoCreation -and $record['outcome'] -ceq 'inconclusive' -and $null -eq $record['status'] -and
                $null -eq $record['beforeSha256'] -and $null -eq $record['afterSha256'] -and $record['unknownOutcome'] -eq $false -and
                $null -eq $record['error'] -and @($record['changes']).Count -eq 0) ($label + ': ' + (ConvertTo-VLiteS8Canonical $record))
            # Nothing was read to compare (M10).
            Assert ($null -eq $record['changedPaths'] -and $null -eq $record['changedPathsTruncated']) ($label + ': changedPaths without a readback: ' + (ConvertTo-VLiteS8Canonical $record['changedPaths']))
            Assert ((ConvertTo-VLiteS8Canonical $probe.Fake.Persisted[0]) -ceq (ConvertTo-VLiteS8Canonical $record)) ($label + ': the record returned is not the one written')
        }
    }
}

Case 'creation: one naming another operation, plan or body refuses before anything is read (F1)' {
    $id = $script:Ids.identities['w0']
    foreach ($case in @(@('operationId', 'create-id-gw'), @('planSha256', (Get-TextHash 'fixture: another plan')),
        @('bodySha256', (Get-TextHash 'fixture: another body')), @('operationId', $null), @('planSha256', $null), @('bodySha256', 5))) {
        $label = "a creation whose $($case[0]) is '$($case[1])'"
        $probe = New-Probe $script:Identity { param($Fake) $copy = @{} + $Fake.Creation[$id]; $copy[$case[0]] = $case[1]; $Fake.Creation[$id] = $copy }
        Refuses { Invoke-Probe $probe 'IfNoneMatch' } 'creation' $label
        Assert ((@($probe.Fake.Calls | ForEach-Object { $_.text }) -join ' | ') -ceq "ArmCreation $id") ($label + ': a call after it')
    }
    foreach ($answer in @('create-id-w0', 5, @{})) {
        $probe = New-Probe $script:Identity { param($Fake) $Fake.Creation[$id] = $answer }
        Refuses { Invoke-Probe $probe 'IfNoneMatch' } 'creation' ('a creation answered as ' + (ConvertTo-VLiteS8Canonical $answer))
        Assert-NothingSent $probe ('a creation answered as ' + (ConvertTo-VLiteS8Canonical $answer))
    }
    $probe = New-Probe $script:Identity { param($Fake) $Fake.Creation[$id] = New-Row $Fake.Creation[$id] }
    Refuses { Invoke-Probe $probe 'IfNoneMatch' } 'creation' 'a creation answered as a row of its own markers, no dictionary'
    Assert-NothingSent $probe 'a creation answered as a row of its own markers, no dictionary'
}

Case 'eligibility: issued only at the planned stop after a clean C4, bound to one run and plan (F4)' {
    $clean = [ordered]@{ scans = 5; codes = [string[]]@() }
    $issued = New-VLiteS8ProbeEligibility -Plan $script:Plan -StopMessage $script:VLiteS8NoPolicyCheckpoint -C4 $clean
    Assert ($issued -is [Collections.IDictionary] -and (Get-VLiteS8SortedKeys $issued) -ceq 'nonce,planSha256,runId,schema,stop' -and
        $issued['schema'] -ceq 'vlite.s8-probe-eligibility/1' -and $issued['runId'] -ceq $script:RunId -and $issued['planSha256'] -ceq $script:PlanSha -and
        $issued['stop'] -ceq 'checkpoint' -and $issued['nonce'] -cmatch '\A[0-9a-f]{32}\z') ('the checkpoint''s eligibility is ' + (ConvertTo-VLiteS8Canonical $issued))
    $again = New-VLiteS8ProbeEligibility -Plan $script:Plan -StopMessage $script:VLiteS8NoPolicyCheckpoint -C4 $clean
    Assert ($again['nonce'] -cne $issued['nonce']) 'two eligibilities share a nonce'
    $foundation = New-VLiteS8ProbeEligibility -Plan $script:Plan -StopMessage $script:VLiteS8AfterFoundation -C4 ([ordered]@{ result = 'CANDIDATE'; codes = @() })
    Assert ($foundation['stop'] -ceq 'foundation') 'the foundation stop''s eligibility does not say so'
    $refusals = @(
        @('another stop', ($script:VLiteS8NoPolicyCheckpoint + ' '), $clean), @('an unplanned stop', 'fixture: phase 2 stopped', $clean), @('no stop', '', $clean),
        @('the checkpoint with no C4', $script:VLiteS8NoPolicyCheckpoint, $null),
        @('the checkpoint with C4 findings', $script:VLiteS8NoPolicyCheckpoint, [ordered]@{ scans = 5; codes = [string[]]@('C4-FIXTURE') }),
        @('the checkpoint with no scan', $script:VLiteS8NoPolicyCheckpoint, [ordered]@{ scans = 0; codes = [string[]]@() }),
        @('the checkpoint with scans as text', $script:VLiteS8NoPolicyCheckpoint, [ordered]@{ scans = '5'; codes = [string[]]@() }),
        @('the checkpoint with codes as text', $script:VLiteS8NoPolicyCheckpoint, [ordered]@{ scans = 5; codes = '' }),
        @('the checkpoint with the foundation''s verdict', $script:VLiteS8NoPolicyCheckpoint, [ordered]@{ result = 'CANDIDATE'; codes = @() }),
        @('the foundation not CANDIDATE', $script:VLiteS8AfterFoundation, [ordered]@{ result = 'NOT_CANDIDATE'; codes = @('F1') }),
        @('the foundation with the checkpoint''s verdict', $script:VLiteS8AfterFoundation, $clean),
        @('the foundation as text', $script:VLiteS8AfterFoundation, 'CANDIDATE'))
    foreach ($case in $refusals) { Refuses { New-VLiteS8ProbeEligibility -Plan $script:Plan -StopMessage $case[1] -C4 $case[2] } 'eligibility' $case[0] }
    foreach ($case in @(@('a run ID of 11', @{ runId = '0123456789a' }), @('a run ID in capitals', @{ runId = '0123456789AB' }),
        @('a plan hash in capitals', @{ planSha256 = $script:PlanSha.ToUpperInvariant() }), @('no plan hash', @{ planSha256 = $null }))) {
        $plan = New-Plan
        foreach ($key in @($case[1].Keys)) { $plan[$key] = $case[1][$key] }
        Refuses { New-VLiteS8ProbeEligibility -Plan $plan -StopMessage $script:VLiteS8NoPolicyCheckpoint -C4 $clean } 'eligibility' $case[0]
    }
    Refuses { New-VLiteS8ProbeEligibility -Plan 'a plan' -StopMessage $script:VLiteS8NoPolicyCheckpoint -C4 $clean } 'eligibility' 'no plan'
}

Case 'eligibility: the runner refuses before any call without this run''s live, unclaimed one (F4)' {
    function Copy-Eligibility($Eligibility, [hashtable]$Set) {
        $copy = [ordered]@{}
        foreach ($key in @($Eligibility.Keys)) { $copy[$key] = $Eligibility[$key] }
        foreach ($key in @($Set.Keys)) { $copy[$key] = $Set[$key] }
        return $copy
    }
    $otherRun = New-Plan
    $otherRun.runId = 'fedcba987654'
    $otherPlan = New-Plan
    $otherPlan.planSha256 = Get-TextHash 'fixture: another plan'
    $live = New-TestEligibility
    $spent = New-TestEligibility
    $null = Invoke-Runner (New-RunnerFake) $spent
    $revoked = New-TestEligibility
    Revoke-VLiteS8ProbeEligibility $revoked
    $cases = @(@('none', $null), @('text', 'eligible'), @('a forged nonce', (Copy-Eligibility $live @{ nonce = ('0' * 32) })),
        @('its stop changed', (Copy-Eligibility $live @{ stop = 'foundation' })), @('its run changed', (Copy-Eligibility $live @{ runId = 'fedcba987654' })),
        @('its plan changed', (Copy-Eligibility $live @{ planSha256 = (Get-TextHash 'fixture: another plan') })),
        @('an extra field', (Copy-Eligibility $live @{ extra = 'x' })), @('another schema', (Copy-Eligibility $live @{ schema = 'vlite.s8-probe-eligibility/2' })),
        @('one issued for another run', (New-TestEligibility $otherRun)), @('one issued for another plan', (New-TestEligibility $otherPlan)),
        @('one spent', $spent), @('one revoked', $revoked))
    foreach ($case in $cases) {
        $fake = New-RunnerFake
        Refuses { Invoke-Runner $fake $case[1] } 'eligibility' $case[0]
        Assert ($fake.Calls.Count -eq 0 -and $fake.Persisted.Count -eq 0) ($case[0] + ": $($fake.Calls.Count) calls before the refusal")
    }
    # None of those refusals touched the live one.
    $records = Invoke-Runner (New-RunnerFake) $live
    Assert ($records.Count -eq 14) 'the live eligibility did not run after the refusals'
}

Case 'eligibility: single use: claimed by its runner, spent when it returns, whatever happens (F4)' {
    # A second runner under the same eligibility, from inside the first, refuses before any call.
    $eligibility = New-TestEligibility
    $inner = @{ refusal = $null; calls = -1 }
    $fake = New-RunnerFake ({
        param($Target)
        if ($Target['index'] -eq 2 -and $null -eq $inner.refusal) {
            $nested = New-RunnerFake
            $inner.refusal = Get-Message { Invoke-Runner $nested $eligibility }
            $inner.calls = $nested.Calls.Count
        }
    }.GetNewClosure())
    $records = Invoke-Runner $fake $eligibility
    Assert ($records.Count -eq 14) 'the outer run did not finish'
    Assert ($inner.refusal -ceq 's8_probe_refused: eligibility' -and $inner.calls -eq 0) "a nested run under a claimed eligibility: '$($inner.refusal)', $($inner.calls) calls"
    $effect = { param($Item, $Fake) $Item.doc['tags']['fixture-effect'] = 'changed' }
    foreach ($case in @(
        @('a run that finished', { param($e) $null = Invoke-Runner (New-RunnerFake) $e }),
        @('a run that stopped', { param($e) $f = New-RunnerFake; $f.EffectAlways = $true; $f.Effect = $effect; $null = Get-Message { Invoke-Runner $f $e } }),
        @('a run its gate stopped', { param($e) $null = Get-Message { Invoke-Runner (New-RunnerFake { throw 'fixture: the window is spent' }) $e } }),
        @('a run that refused its targets', { param($e) $null = Get-Message { Invoke-Runner (New-RunnerFake) $e $script:Plan (Copy-Ledger $script:Ids.job) } }))) {
        $spent = New-TestEligibility
        $null = & $case[1] $spent
        $fake = New-RunnerFake
        Refuses { Invoke-Runner $fake $spent } 'eligibility' ('after ' + $case[0])
        Assert ($fake.Calls.Count -eq 0) ('after ' + $case[0] + ': a call')
        $probe = New-Probe $script:Identity
        Refuses { Invoke-VLiteS8SafetyProbe $probe.Target 'IfNoneMatch' $probe.Fake.Seams $spent } 'eligibility' ('a single probe after ' + $case[0])
        Assert ($probe.Fake.Calls.Count -eq 0) ('a single probe after ' + $case[0] + ': a call')
    }
}

Case 'eligibility: every probe checks it again just before its PUT (F4)' {
    $probe = New-Probe $script:Identity
    $eligibility = $probe.Eligibility
    $get = $probe.Fake.Seams.ArmGet
    $probe.Fake.Seams.ArmGet = { param($Path) $answer = & $get $Path; Revoke-VLiteS8ProbeEligibility $eligibility; $answer }.GetNewClosure()
    Refuses { Invoke-Probe $probe 'IfNoneMatch' } 'eligibility' 'an eligibility revoked during the readback before'
    Assert-NothingSent $probe 'an eligibility revoked during the readback before'
    $probe = New-Probe $script:Identity
    Revoke-VLiteS8ProbeEligibility $probe.Eligibility
    Refuses { Invoke-Probe $probe 'IfNoneMatch' } 'eligibility' 'a single probe under a revoked eligibility'
    Assert ($probe.Fake.Calls.Count -eq 0) 'a single probe under a revoked eligibility made a call'
}

Case 'eligibility: a single probe refuses one its runner hasn''t claimed, before any call (N1)' {
    $probe = New-Probe $script:Identity
    $issued = New-TestEligibility
    Refuses { Invoke-VLiteS8SafetyProbe $probe.Target 'IfNoneMatch' $probe.Fake.Seams $issued } 'eligibility' 'a single probe under an unclaimed eligibility'
    Assert ($probe.Fake.Calls.Count -eq 0) "a single probe under an unclaimed eligibility made $($probe.Fake.Calls.Count) calls"
    $records = Invoke-Runner (New-RunnerFake) $issued
    Assert ($records.Count -eq 14) 'the refusal spent an eligibility its runner had not claimed'
}

Case 'eligibility: any exception after a single probe''s PUT spends its eligibility first; a return or an earlier refusal leaves it (N1)' {
    $bad = [Collections.Generic.List[string]]::new()
    $effect = { param($Item, $Fake) $Item.doc['tags']['fixture-effect'] = 'changed' }
    foreach ($case in @(
        @('the effect stop', $script:Stop, { param($Fake) $Fake.EffectAlways = $true; $Fake.Effect = $effect }),
        @('the PUT''s own exception', 'fixture: the PUT had no answer', { param($Fake) $Fake.PutThrows = 'before' }),
        @('the unknown stop', $script:Unknown, { param($Fake) & $script:Ignore $Fake; $Fake.Reject = @{ status = 503; code = 'ServiceUnavailable' } }),
        @('the unknown stop of a 2xx whose operation failed', $script:Unknown, { param($Fake) & $script:Ignore $Fake; $Fake.PutStatus = 202
            $Fake.PutOperation = @{ kind = 'Location'; outcome = 'Failed'; error = $null } }),
        @('a record that could not be written', 'fixture: the record could not be written', {
            param($Fake) $Fake.Seams.Persist = { param($Record) throw 'fixture: the record could not be written' } }))) {
        $probe = New-Probe $script:Identity $case[2]
        $message = Get-Message { Invoke-Probe $probe 'IfNoneMatch' }
        if ($message -cne $case[1] -or (Get-Puts $probe.Fake).Count -ne 1) { $bad.Add("$($case[0]): '$message', $((Get-Puts $probe.Fake).Count) PUTs"); continue }
        if ($null -ne (Get-VLiteS8ProbeEligibilityState $probe.Eligibility)) { $bad.Add("$($case[0]): the eligibility outlived it") }
        $calls = $probe.Fake.Calls.Count
        $next = Get-Message { Invoke-Probe $probe 'IfMatch' }
        if ($next -cne 's8_probe_refused: eligibility' -or $probe.Fake.Calls.Count -ne $calls) {
            $bad.Add("$($case[0]): the next probe answered '$next' after $($probe.Fake.Calls.Count - $calls) calls")
        }
    }
    $probe = New-Probe $script:Identity
    $record = Invoke-Probe $probe 'IfNoneMatch'
    if ($record['outcome'] -cne 'honoured' -or $null -eq (Get-VLiteS8ProbeEligibilityState $probe.Eligibility)) { $bad.Add('a probe that returned spent its eligibility') }
    $probe = New-Probe $script:Identity $script:Ignore
    $record = Invoke-Probe $probe 'IfNoneMatch'
    if ($record['outcome'] -cne 'ignored' -or $null -eq (Get-VLiteS8ProbeEligibilityState $probe.Eligibility)) { $bad.Add('an ignored probe, which returns (M6), spent its eligibility') }
    $probe = New-Probe $script:Identity { param($Fake) $Fake.GetAnswers[1] = 'fixture: the GET had no answer' }
    $refusal = Get-Message { Invoke-Probe $probe 'IfNoneMatch' }
    if ($refusal -cne 's8_probe_refused: readback' -or $null -eq (Get-VLiteS8ProbeEligibilityState $probe.Eligibility)) { $bad.Add("a refusal before any PUT ('$refusal') spent its eligibility") }
    Assert ($bad.Count -eq 0) ($bad -join '; ')
}

Case 'eligibility: a caller''s own loop that catches every stop sends one PUT under one eligibility (N1, the review''s case)' {
    $fake = New-Fake $script:Ledger
    $null = $fake.NoCreation.Add($script:Ids.registry)
    & $script:Ignore $fake
    $fake.Reject = @{ status = 503; code = 'ServiceUnavailable' }
    $eligibility = New-TestEligibility
    (Get-VLiteS8ProbeEligibilityState $eligibility).claimed = $true
    $messages = [Collections.Generic.List[string]]::new()
    $targets = Get-VLiteS8SafetyProbeTargets $script:Plan $script:Ledger
    foreach ($target in $targets) {
        foreach ($kind in @('IfNoneMatch', 'IfMatch')) {
            try { $null = Invoke-VLiteS8SafetyProbe $target $kind $fake.Seams $eligibility } catch { $messages.Add($_.Exception.Message) }
        }
    }
    Assert ((Get-Puts $fake).Count -eq 1) "a caller's own loop sent $((Get-Puts $fake).Count) PUTs under one eligibility"
    Assert ($messages.Count -eq 12 -and $messages[0] -ceq $script:Unknown -and
        @($messages | Select-Object -Skip 1 | Where-Object { $_ -cne 's8_probe_refused: eligibility' }).Count -eq 0) "the loop's exceptions: $($messages -join ' | ')"
}

Case 'runner: the target gate runs before each target''s first call, in the run order: the table''s, the grant last (L1-F6, call 4)' {
    $fake = New-RunnerFake
    $records = Invoke-Runner $fake
    Assert ($records.Count -eq 14) "the run returned $($records.Count) items, not its fourteen records"
    $gates = @($fake.Calls | Where-Object { $_.seam -ceq 'TargetGate' })
    Assert ($gates.Count -eq 7) "the gate ran $($gates.Count) times, not once per target"
    Assert ($fake.Calls[0].seam -ceq 'TargetGate') 'a call before the first gate'
    for ($i = 0; $i -lt 7; $i++) {
        $at = $fake.Calls.IndexOf($gates[$i])
        Assert ($gates[$i].text -ceq "TargetGate $($i + 1) $($script:RunTypes[$i]) $($script:RunIds[$i])" -and $gates[$i].extra -eq 0) "gate $($i + 1) was '$($gates[$i].text)'"
        Assert ($gates[$i].target -is [Collections.IDictionary] -and (Get-VLiteS8SortedKeys $gates[$i].target) -ceq 'id,index,type') "gate $($i + 1) got $(ConvertTo-VLiteS8Canonical $gates[$i].target)"
        Assert ($fake.Calls[$at + 1].text -ceq "ArmCreation $($script:RunIds[$i])") "gate $($i + 1) is not just before its target's first call"
        if ($i -gt 0) { Assert ($fake.Calls[$at - 1].seam -ceq 'Persist') "gate $($i + 1) ran inside the previous target's probes" }
    }
}

Case 'runner: a gate''s throw stops the probes there, as the caller''s own exception, with nothing more sent or written (L1-F6)' {
    foreach ($at in 1, 4, 7) {
        $thrown = [Exception]::new("fixture: the active window is spent at target $at")
        $eligibility = New-TestEligibility
        $fake = New-RunnerFake ({ param($Target) if ($Target['index'] -eq $at) { throw $thrown } }.GetNewClosure())
        $caught = $null
        try { $null = Invoke-Runner $fake $eligibility } catch { $caught = $_ }
        Assert ($null -ne $caught -and [object]::ReferenceEquals($caught.Exception, $thrown)) "the gate's exception at target $at did not reach the caller as it was: '$($caught.Exception.Message)'"
        Assert ($fake.Persisted.Count -eq 2 * ($at - 1)) "the gate at target $at left $($fake.Persisted.Count) records"
        Assert ($fake.Calls[$fake.Calls.Count - 1].seam -ceq 'TargetGate' -and @($fake.Calls | Where-Object { $_.seam -ceq 'TargetGate' }).Count -eq $at) "a call after the gate stopped at target $at"
        Refuses { Invoke-Runner (New-RunnerFake) $eligibility } 'eligibility' "the eligibility after the gate stopped at target $at"
    }
}

Case 'runner: refuses seams without a target gate, before any call (L1-F6)' {
    foreach ($gate in @($null, 'not a script block')) {
        $fake = New-Fake $script:Ledger
        if ($null -ne $gate) { $fake.Seams.TargetGate = $gate }
        Refuses { Invoke-Runner $fake } 'seams' ('a target gate that is ' + (ConvertTo-VLiteS8Canonical $gate))
        Assert ($fake.Calls.Count -eq 0) 'a call before the seams refusal'
    }
    Refuses { Invoke-Runner @{ Seams = $null } } 'seams' 'no seams'
}

$script:OperationUrl = "https://management.azure.com/subscriptions/$($script:VLiteS8Subscription)/providers/Microsoft.Fixture/locations/westus2/operationStatuses/"
function Add-Operation($Ledger, $Entry, [string]$Method, [string]$Plan, [string]$CreateKind, [string]$DeleteKind, [switch]$Cleanup) {
    # One operation's records as the run appends them: Planned, then for a PUT Dispatched and its acceptance (with the
    # operation header's kind, when the PUT answered one), Confirmed (S2 clears the create's kind), then with Cleanup the
    # delete's Dispatched, its acceptance (with the DELETE's kind, or none) and the absence.
    $base = @{ sequence = 1 + @($Ledger | Where-Object { $_.result -ceq 'Planned' }).Count; planSha256 = $Plan; requestMethod = $Method
        apiVersion = $null }
    if ($Method -ceq 'PUT') { $base.apiVersion = $script:Api[$Entry.type] }
    $unproven = @{ createdAt = $null; ownershipProof = $null }
    $Ledger.Add((New-Record $Entry ($base + $unproven + @{ result = 'Planned' })))
    if ($Method -ceq 'PUT') {
        $Ledger.Add((New-Record $Entry ($base + $unproven + @{ result = 'Dispatched' })))
        if ($CreateKind) {
            $Ledger.Add((New-Record $Entry ($base + $unproven + @{ result = 'Dispatched'; operationUrl = $script:OperationUrl + 'create'; operationKind = $CreateKind })))
        }
    }
    $Ledger.Add((New-Record $Entry $base))
    if ($Cleanup) {
        $url = $null; $kind = $null
        if ($DeleteKind) { $url = $script:OperationUrl + 'delete'; $kind = $DeleteKind }
        $accepted = @{ deleteAccepted = $true; deleteOperationUrl = $url; deleteOperationKind = $kind }
        $Ledger.Add((New-Record $Entry ($base + @{ cleanupState = 'Dispatched' })))
        $Ledger.Add((New-Record $Entry ($base + $accepted + @{ cleanupState = 'Dispatched' })))
        $Ledger.Add((New-Record $Entry ($base + $accepted + @{ result = 'Absent'; cleanupState = 'Confirmed'
            cleanupReceiptHash = (Get-TextHash "fixture: $($Entry.id) deleted") })))
    }
}
# Each type's create and DELETE answers in the fixture rehearsal: an operation header's kind, or none.
$script:Kinds = @{ 'Microsoft.ContainerRegistry/registries' = @('AzureAsyncOperation', 'Location'); 'Microsoft.ManagedIdentity/userAssignedIdentities' = @('', '')
    'Microsoft.Storage/storageAccounts' = @('Location', ''); 'Microsoft.Storage/storageAccounts/blobServices/containers' = @('', '')
    'Microsoft.Authorization/roleAssignments' = @('', ''); 'Microsoft.App/containerApps' = @('AzureAsyncOperation', 'AzureAsyncOperation')
    'Microsoft.App/jobs' = @('AzureAsyncOperation', 'Location') }
function New-RehearsalLedger([switch]$NoCleanup, [switch]$PhaseTwoOnly) {
    # Phase 1's ledger (the registry's create under its own plan), then phase 2's: the import, every create in order
    # and, unless NoCleanup, the cleanup deleting each. One identity's DELETE answers with Location, the others without.
    $ledger = [Collections.Generic.List[object]]::new()
    $registry = Get-Entry $script:Ids.registry
    if (-not $PhaseTwoOnly) { Add-Operation $ledger $registry 'PUT' $script:ImagePlanSha $script:Kinds[$registry.type][0] '' }
    Add-Operation $ledger $registry 'IMPORT' $script:PlanSha '' $script:Kinds[$registry.type][1] -Cleanup:(-not $NoCleanup)
    $apps = @($script:App, $script:Job)
    foreach ($entry in @(@($script:Plan.resources | Where-Object { $_.type -cnotin (@($registry.type) + $apps) }) + @($script:Plan.grants) +
        @($script:Plan.resources | Where-Object { $_.type -cin $apps -and $null -eq $_.step }))) {
        $kinds = $script:Kinds[$entry.type]
        $delete = $kinds[1]
        if ($entry.id -ceq $script:Ids.identities['gw']) { $delete = 'Location' }
        Add-Operation $ledger $entry 'PUT' $script:PlanSha $kinds[0] $delete -Cleanup:(-not $NoCleanup)
    }
    return ,$ledger
}
function Get-LatestOnly($Ledger) {
    # Read-VLiteS8Ledger's form: each operation's latest record, in the order the operations opened.
    $latest = [ordered]@{}
    foreach ($record in $Ledger) { $latest[$record.planSha256 + '|' + $record.operationId] = $record }
    $list = [Collections.Generic.List[object]]::new()
    foreach ($key in @($latest.Keys)) { $list.Add($latest[$key]) }
    return ,$list
}
function New-ProbeRecord([string]$Type, [string]$Kind, [string]$Outcome, $Status, $ErrorCode, [switch]$Skipped) {
    # A probe record as it comes back from the run's record file: numbers parsed again. Skipped: no creation of the
    # target in the probing process, so no PUT (the registry, always).
    $header = @{ IfNoneMatch = @('If-None-Match', '*'); IfMatch = @('If-Match', '"vlite-s8-probe-mismatch"') }[$Kind]
    $hash = Get-TextHash "fixture: $Type $Kind"
    $skip = $null; $after = 200; $paths = @(); $cut = $false
    if ($Skipped) { $skip = $script:NoCreation; $hash = $null; $after = $null; $paths = $null; $cut = $null }
    $record = [ordered]@{ schema = 'vlite.s8-safety-probe/4'; type = $Type; id = $script:TargetIds[[array]::IndexOf($script:Types, $Type)]; kind = $Kind
        headerName = $header[0]; headerValue = $header[1]; operationId = 'create-fixture'; creationBodySha256 = (Get-TextHash "fixture: the body of $Type")
        skipped = $skip; status = $Status; errorCode = $ErrorCode; answerSha256 = $hash; operationKind = $null; operationOutcome = $null; operationError = $null
        unknownOutcome = ($null -eq $Status -and -not $Skipped); error = $null; beforeSha256 = $hash; afterStatus = $after; afterSha256 = $hash
        latestRevisionNameBefore = $null; latestRevisionNameAfter = $null; revisionCountBefore = $null; revisionCountAfter = $null
        executionCountBefore = $null; executionCountAfter = $null; countNote = $null; changes = @(); changedPaths = $paths; changedPathsTruncated = $cut
        outcome = $Outcome }
    return (ConvertFrom-VLiteS8Json (ConvertTo-VLiteS8Canonical $record))
}
function New-RehearsalProbes {
    # Thirteen synthetic records, one of each cell's forms rather than one run's sequence (an unknown outcome or an effect
    # stops a run): the registry recorded not sent, as phase 2 never creates it, and the job's IfNoneMatch probe changed
    # it, so no IfMatch probe of it followed.
    return @((New-ProbeRecord 'Microsoft.ContainerRegistry/registries' 'IfNoneMatch' 'inconclusive' $null $null -Skipped),
        (New-ProbeRecord 'Microsoft.ContainerRegistry/registries' 'IfMatch' 'inconclusive' $null $null -Skipped),
        (New-ProbeRecord $script:Identity 'IfNoneMatch' 'honoured' 412 'PreconditionFailed'), (New-ProbeRecord $script:Identity 'IfMatch' 'ignored' 200 $null),
        (New-ProbeRecord 'Microsoft.Storage/storageAccounts' 'IfNoneMatch' 'inconclusive' 400 'InvalidRequestContent'),
        (New-ProbeRecord 'Microsoft.Storage/storageAccounts' 'IfMatch' 'honoured' 412 'PreconditionFailed'),
        (New-ProbeRecord $script:BlobContainer 'IfNoneMatch' 'honoured' 412 'ConditionNotMet'), (New-ProbeRecord $script:BlobContainer 'IfMatch' 'honoured' 412 'ConditionNotMet'),
        (New-ProbeRecord $script:Role 'IfNoneMatch' 'answer' 409 'RoleAssignmentExists'), (New-ProbeRecord $script:Role 'IfMatch' 'answer' 200 $null),
        (New-ProbeRecord $script:App 'IfNoneMatch' 'honoured' 412 'PreconditionFailed'), (New-ProbeRecord $script:App 'IfMatch' 'inconclusive' $null $null),
        (New-ProbeRecord $script:Job 'IfNoneMatch' 'not honoured with effect' 200 $null))
}
function New-Row([string]$Type, [string[]]$Cells) {
    $row = [ordered]@{ $script:TypeColumn = $Type }
    for ($i = 0; $i -lt 7; $i++) { $row[$script:Columns[$i]] = $Cells[$i] }
    return $row
}
function Assert-Row($Row, $Expected, [string]$Label) {
    Assert ($Row -is [Collections.IDictionary] -and (@($Row.Keys) -join '|') -ceq (@($Expected.Keys) -join '|')) ($Label + ": a row's columns are $(@($Row.Keys) -join ' | ')")
    foreach ($column in @($Expected.Keys)) {
        Assert ($Row[$column] -ceq $Expected[$column]) ($Label + ": $($Expected[$script:TypeColumn]), '$column' is '$($Row[$column])', not '$($Expected[$column])'")
    }
}
function Assert-Rows($Rows, $Expected, [string]$Label) {
    Assert ($Rows -is [array] -and $Rows.Count -eq 7) ($Label + ": expected seven rows, got $(@($Rows).Count)")
    for ($i = 0; $i -lt 7; $i++) { Assert-Row $Rows[$i] $Expected[$i] $Label }
}
$script:U = 'unverified (offline)'

Case 'table: seven rows in the table''s order, its eight columns, every cell unverified with nothing observed' {
    foreach ($given in @(@('nothing', $null, $null), @('empty lists', [Collections.Generic.List[object]]::new(), @()))) {
        $rows = ConvertTo-VLiteS8SafetyTableRows $given[1] $given[2]
        Assert-Rows $rows @(foreach ($type in $script:Types) { New-Row $type (@($script:U) * 7) }) $given[0]
    }
}

Case 'table: a rehearsal''s ledgers and probe records fill every column' {
    $rows = ConvertTo-VLiteS8SafetyTableRows (New-RehearsalLedger) (New-RehearsalProbes)
    $yes = 'rehearsal: yes'
    $honoured = 'rehearsal: yes (HTTP 412 PreconditionFailed)'
    $notSent = 'rehearsal: inconclusive (not sent)'
    Assert-Rows $rows @(
        (New-Row 'Microsoft.ContainerRegistry/registries' @($yes, $notSent, $notSent, $yes, $yes, $yes, 'rehearsal: create AzureAsyncOperation; DELETE Location')),
        (New-Row $script:Identity @($yes, $honoured, 'rehearsal: no, ignored (HTTP 200)', $yes, $yes, 'rehearsal: no and yes', 'rehearsal: create none; DELETE Location and none')),
        (New-Row 'Microsoft.Storage/storageAccounts' @($yes, 'rehearsal: inconclusive (HTTP 400 InvalidRequestContent)', $honoured, $yes, $yes, 'rehearsal: no',
            'rehearsal: create Location; DELETE none')),
        (New-Row $script:BlobContainer @($yes, 'rehearsal: yes (HTTP 412 ConditionNotMet)', 'rehearsal: yes (HTTP 412 ConditionNotMet)', 'rehearsal: no', $script:U,
            'rehearsal: no', 'rehearsal: create none; DELETE none')),
        (New-Row $script:Role @($yes, 'rehearsal: answer (HTTP 409 RoleAssignmentExists)', 'rehearsal: answer (HTTP 200)', 'rehearsal: no', $script:U, 'rehearsal: no',
            'rehearsal: create none; DELETE none')),
        (New-Row $script:App @($yes, $honoured, 'rehearsal: inconclusive (no answer)', $yes, $yes, $yes, 'rehearsal: create AzureAsyncOperation; DELETE AzureAsyncOperation')),
        (New-Row $script:Job @($yes, 'rehearsal: no, with effect (HTTP 200)', $script:U, $yes, $yes, $yes, 'rehearsal: create AzureAsyncOperation; DELETE Location'))
    ) 'the rehearsal'
    # The two phases' ledgers read the same in either order: an operation is keyed by its plan as well.
    $ledger = New-RehearsalLedger
    $swapped = [Collections.Generic.List[object]]::new()
    foreach ($phase in @($script:PlanSha, $script:ImagePlanSha)) { foreach ($record in $ledger) { if ($record.planSha256 -ceq $phase) { $swapped.Add($record) } } }
    $again = ConvertTo-VLiteS8SafetyTableRows $swapped (New-RehearsalProbes)
    Assert ((ConvertTo-VLiteS8Canonical $again) -ceq (ConvertTo-VLiteS8Canonical $rows)) 'phase 2''s ledger before phase 1''s reads otherwise'
}

Case 'table: what the ledgers can''t show stays unverified' {
    $yes = 'rehearsal: yes'
    # Read-VLiteS8Ledger's latest-only form keeps no create's operation header (S2 cleared it) nor its dispatch.
    $rows = ConvertTo-VLiteS8SafetyTableRows (Get-LatestOnly (New-RehearsalLedger)) $null
    $create = @(foreach ($row in $rows) { $row[$script:Columns[6]].Split(';')[0] })
    Assert ((@($create | Where-Object { $_ -cne "rehearsal: create $($script:U)" })).Count -eq 0) "a latest-only ledger showed a create's kind: $($create -join ' | ')"
    Assert ((@($rows | ForEach-Object { $_[$script:Columns[0]] }) -join '|') -ceq ((@($yes) * 7) -join '|')) 'a latest-only ledger hid an accepted create'
    Assert ((@($rows | ForEach-Object { $_[$script:Columns[1]] + $_[$script:Columns[2]] }) -join '|') -ceq ((@($script:U + $script:U) * 7) -join '|')) 'probe cells without probes'
    Assert ($rows[6][$script:Columns[6]] -ceq "rehearsal: create $($script:U); DELETE Location") "the job's kinds read $($rows[6][$script:Columns[6]])"
    # No cleanup yet: nothing about DELETE.
    $rows = ConvertTo-VLiteS8SafetyTableRows (New-RehearsalLedger -NoCleanup) (New-RehearsalProbes)
    foreach ($row in $rows) {
        Assert ($row[$script:Columns[5]] -ceq $script:U -and $row[$script:Columns[6]].EndsWith("; DELETE $($script:U)")) "without cleanup, $($row[$script:TypeColumn]) shows a DELETE"
    }
    Assert ($rows[2][$script:Columns[6]] -ceq "rehearsal: create Location; DELETE $($script:U)") "the account's kinds read $($rows[2][$script:Columns[6]])"
    # Phase 2's ledger alone: the registry's create is phase 1's, so only its import's readback and DELETE show.
    $rows = ConvertTo-VLiteS8SafetyTableRows (New-RehearsalLedger -PhaseTwoOnly) $null
    Assert-Row $rows[0] (New-Row 'Microsoft.ContainerRegistry/registries' @($script:U, $script:U, $script:U, $yes, $script:U, $yes,
        "rehearsal: create $($script:U); DELETE Location")) 'phase 2 alone'
    # A create the provider accepted with an operation header that then failed shows its acceptance and kind; one it
    # refused, or that ended Unknown at once, shows nothing.
    $ledger = [Collections.Generic.List[object]]::new()
    $entry = Get-Entry $script:Ids.identities['w0']
    $unproven = @{ sequence = 1; createdAt = $null; ownershipProof = $null; requestMethod = 'PUT'; apiVersion = $script:Api[$entry.type] }
    foreach ($result in @('Planned', 'Dispatched', 'Unknown')) { $ledger.Add((New-Record $entry ($unproven + @{ result = $result }))) }
    $rows = ConvertTo-VLiteS8SafetyTableRows $ledger $null
    Assert-Row $rows[1] (New-Row $script:Identity (@($script:U) * 7)) 'a create that ended Unknown'
    $ledger.Insert(2, (New-Record $entry ($unproven + @{ result = 'Dispatched'; operationUrl = $script:OperationUrl + 'create'; operationKind = 'Location' })))
    $rows = ConvertTo-VLiteS8SafetyTableRows $ledger $null
    Assert-Row $rows[1] (New-Row $script:Identity @($yes, $script:U, $script:U, $script:U, $script:U, $script:U, "rehearsal: create Location; DELETE $($script:U)")) 'a create accepted, then Unknown'
}

Case 'table: refuses a ledger record or probe record that is not one' {
    $ledger = New-RehearsalLedger
    $missing = New-Record (Get-Entry $script:Ids.job)
    $missing.Remove('etag')
    foreach ($bad in @('not a record', $missing, (New-Record (Get-Entry $script:Ids.job) @{ result = 'Done' }))) {
        $copy = [Collections.Generic.List[object]]::new($ledger)
        $copy.Add($bad)
        Refuses { ConvertTo-VLiteS8SafetyTableRows $copy (New-RehearsalProbes) } 'ledger' ('a ledger record ' + (ConvertTo-VLiteS8Canonical $bad).Substring(0, 12))
    }
    $edits = @(@('not an object', { param($r) 'x' }), @('another schema', { param($r) $r['schema'] = 'vlite.s8-safety-probe/1'; $r }),
        @('the schema before the ignored outcome (M6)', { param($r) $r['schema'] = 'vlite.s8-safety-probe/2'; $r }),
        @('the schema before changedPaths (M10)', { param($r) $r['schema'] = 'vlite.s8-safety-probe/3'; $r }),
        @('the outcome the ignored one replaced (M6)', { param($r) $r['outcome'] = 'not honoured'; $r }),
        @('a type the table lacks', { param($r) $r['type'] = 'Microsoft.App/managedEnvironments'; $r }),
        @('a kind spelled otherwise', { param($r) $r['kind'] = 'ifMatch'; $r }), @('an unknown outcome', { param($r) $r['outcome'] = 'honored'; $r }),
        @('a status that is text', { param($r) $r['status'] = '412'; $r }), @('a status that is no whole number', { param($r) $r['status'] = 412.5; $r }),
        @('an error code that is no text', { param($r) $r['errorCode'] = 412; $r }), @('a skip reason that is no text', { param($r) $r['skipped'] = 5; $r }))
    foreach ($edit in $edits) {
        $probes = New-RehearsalProbes
        $probes[0] = & $edit[1] $probes[0]
        Refuses { ConvertTo-VLiteS8SafetyTableRows $null $probes } 'records' $edit[0]
    }
    $probes = @(New-RehearsalProbes) + @(New-ProbeRecord $script:Job 'IfNoneMatch' 'honoured' 412 'PreconditionFailed')
    Refuses { ConvertTo-VLiteS8SafetyTableRows $null $probes } 'records' 'two probes of one type and kind'
}

Case 'R2b seams preserve requests and exact answers, and pass the gate on' {
    $calls = [Collections.Generic.List[object]]::new()
    $saved = [Collections.Generic.List[object]]::new()
    $gated = [Collections.Generic.List[object]]::new()
    $bytes = New-Bytes (' {"error":{"code":"PreconditionFailed"}}' + "`n")
    $operation = @{ kind = 'Location'; outcome = 'Succeeded'; error = $null }
    $markers = @{ operationId = 'create-id-w0'; planSha256 = $script:PlanSha; bodySha256 = $script:PlanSha }
    $transport = {
        param($Request)
        $calls.Add($Request)
        if ($Request.action -ceq 'ProbeList') { return @{ name = 'one' }, @{ name = 'two' } }
        if ($Request.action -ceq 'ProbeCreation') { return $markers }
        return @{ status = 412; bytes = $bytes; errorCode = 'PreconditionFailed'; headers = @{}; operation = $operation }
    }.GetNewClosure()
    $persist = { param($Record) $saved.Add($Record); 'ignored output' }.GetNewClosure()
    $gate = { param($Target) $gated.Add($Target); 'ignored output' }.GetNewClosure()
    $seams = New-VLiteS8SafetyProbeSeams -Transport $transport -Persist $persist -TargetGate $gate
    $path = Get-VLiteS8ArmExactPath $script:TargetIds[0]
    $answer = & $seams.ArmGet $path
    Assert ([object]::ReferenceEquals($answer.bytes, $bytes)) 'GET octets changed'
    Assert ($calls[0].action -ceq 'ReadRaw' -and $calls[0].method -ceq 'GET' -and $calls[0].path -ceq $path) 'GET request changed'
    $items = @(& $seams.ArmList 'fixture-list')
    Assert ($items.Count -eq 2 -and $items[1].name -ceq 'two') 'list shape changed'
    Assert ($calls[1].action -ceq 'ProbeList' -and $calls[1].method -ceq 'GET' -and $calls[1].path -ceq 'fixture-list') 'list request changed'
    $creation = & $seams.ArmCreation $script:TargetIds[1]
    $call = $calls[$calls.Count - 1]
    Assert ([object]::ReferenceEquals($creation, $markers)) 'creation markers changed'
    Assert ($call.action -ceq 'ProbeCreation' -and $call.id -ceq $script:TargetIds[1] -and
        (Get-VLiteS8SortedKeys $call) -ceq 'action,id,resourceGroup,subscriptionId') ('creation request: ' + (Get-VLiteS8SortedKeys $call))
    foreach ($kind in 'IfNoneMatch', 'IfMatch') {
        $header = $script:VLiteS8SafetyProbeHeaders[$kind]
        $answer = & $seams.ArmProbePut $script:TargetIds[0] 'create-registry' $header[0] $header[1]
        $call = $calls[$calls.Count - 1]
        Assert ($call.action -ceq 'ProbePut' -and $call.method -ceq 'PUT' -and $call.id -ceq $script:TargetIds[0] -and $call.operationId -ceq 'create-registry') 'PUT request changed'
        Assert ((Get-VLiteS8SortedKeys $call) -ceq 'action,headerName,headerValue,id,method,operationId,resourceGroup,subscriptionId') ('PUT request fields: ' + (Get-VLiteS8SortedKeys $call))
        Assert ($call.headerName -ceq $header[0] -and $call.headerValue -ceq $header[1]) 'conditional header changed'
        Assert ($answer.status -eq 412 -and $answer.errorCode -ceq 'PreconditionFailed' -and [object]::ReferenceEquals($answer.bytes, $bytes) -and
            [object]::ReferenceEquals($answer.operation, $operation)) 'PUT answer changed'
    }
    foreach ($call in $calls) {
        Assert ($call.subscriptionId -ceq $script:VLiteS8Subscription -and $call.resourceGroup -ceq $script:VLiteS8Group) 'request pins missing'
    }
    $record = @{ fixture = 'one' }
    Assert (@(& $seams.Persist $record).Count -eq 0) 'Persist leaked output'
    Assert ($saved.Count -eq 1 -and [object]::ReferenceEquals($saved[0], $record)) 'Persist record changed'
    $info = [ordered]@{ index = 3; type = $script:Types[2]; id = $script:TargetIds[2] }
    Assert (@(& $seams.TargetGate $info).Count -eq 0) 'TargetGate leaked output'
    Assert ($gated.Count -eq 1 -and [object]::ReferenceEquals($gated[0], $info)) 'TargetGate did not pass the target on as it was'
    Refuses { New-VLiteS8SafetyProbeSeams -Persist $persist -TargetGate $gate } 'seams' 'missing transport'
    Refuses { New-VLiteS8SafetyProbeSeams -Transport $transport -TargetGate $gate } 'seams' 'missing Persist'
    Refuses { New-VLiteS8SafetyProbeSeams -Transport $transport -Persist $persist } 'seams' 'missing TargetGate'
}
Case 'R2b runner orders every target and both kinds, the grant last (call 4)' {
    $fake = New-RunnerFake
    $records = @(foreach ($record in (Invoke-Runner $fake)) { $record })
    Assert ($records.Count -eq 14 -and $fake.Persisted.Count -eq 14) 'runner did not run exactly fourteen probes'
    for ($i = 0; $i -lt 14; $i++) {
        Assert ($records[$i].id -ceq $script:RunIds[[int][Math]::Floor($i / 2)]) "target order changed: record $i is for $($records[$i].id)"
        $kind = @('IfNoneMatch', 'IfMatch')[$i % 2]
        Assert ($records[$i].kind -ceq $kind -and $fake.Persisted[$i].kind -ceq $kind) 'kind/persistence order changed'
        Assert ($records[$i].beforeSha256 -ceq $fake.Persisted[$i].beforeSha256) 'runner returned a different record'
    }
}
Case 'R2b runner stops after persisted effect' {
    $fake = New-RunnerFake
    $fake.EffectAlways = $true
    $fake.Effect = { param($Item, $Fake) $Item.doc['tags']['fixture-effect'] = 'changed' }
    $message = Get-Message { Invoke-Runner $fake }
    Assert ($message -ceq $script:Stop) 'runner lost stop'
    Assert ($fake.Persisted.Count -eq 1 -and $fake.Persisted[0].outcome -ceq 'not honoured with effect') 'stopping record not persisted'
    # The record as written names where (M10): a tag whose name is no identifier, quoted.
    Assert ((ConvertTo-VLiteS8Canonical $fake.Persisted[0].changedPaths) -ceq '[{"kind":"added","path":"$.tags[\"fixture-effect\"]"}]' -and
        $fake.Persisted[0].changedPathsTruncated -eq $false) "the stopping record's changedPaths are $(ConvertTo-VLiteS8Canonical $fake.Persisted[0].changedPaths)"
    Assert ((Get-Puts $fake).Count -eq 1) 'later probe ran after stop'
}
Case 'R2b runner: a 2xx with no effect is recorded ignored, and the probing goes on (shape probe M6)' {
    $fake = New-RunnerFake
    $fake.HonourIfNoneMatch = $false
    $records = @(foreach ($record in (Invoke-Runner $fake)) { $record })
    Assert ($records.Count -eq 14 -and $fake.Persisted.Count -eq 14 -and (Get-Puts $fake).Count -eq 14) "the probing did not go on after a 2xx: $($fake.Persisted.Count) records, $((Get-Puts $fake).Count) PUTs"
    for ($i = 0; $i -lt 14; $i++) {
        $want = @{ IfNoneMatch = 'ignored'; IfMatch = 'honoured' }[[string]$records[$i].kind]
        $expected = Get-Outcome $records[$i].type $want
        Assert ($records[$i].outcome -ceq $expected) "record $i, $($records[$i].type) $($records[$i].kind), is $($records[$i].outcome), not $expected"
    }
}
Case 'R2b runner: the grant goes last, after the app and the job, and its 2xx with no effect ends nothing (coordinator, call 4; shape probe M6)' {
    # Only the grant ignores its conditional, as a role assignment's identical re-PUT is the likeliest to.
    $fake = New-RunnerFake
    $grant = $script:FirstGrant.id
    $fake.Seams.ArmProbePut = {
        param($Id, $OperationId, $HeaderName, $HeaderValue)
        $honour = -not [string]::Equals($Id, $grant, [StringComparison]::Ordinal)
        $fake.HonourIfNoneMatch = $honour; $fake.HonourIfMatch = $honour
        Invoke-FakePut $fake $Id $OperationId $HeaderName $HeaderValue @($args)
    }.GetNewClosure()
    $message = Get-Message { $script:Returned = Invoke-Runner $fake }
    Assert ($message -ceq '') "the grant's 2xx stopped the probing: '$message'"
    $expected = @(foreach ($id in $script:RunIds) { $id; $id })
    $persisted = @($fake.Persisted | ForEach-Object { $_.id })
    Assert (($persisted -join ' | ') -ceq ($expected -join ' | ') -and @($script:Returned).Count -eq 14) "the records were for $($persisted -join ' | ')"
    foreach ($type in @($script:App, $script:Job)) {
        $probed = @($fake.Persisted | Where-Object { $_.type -ceq $type -and $_.outcome -ceq 'honoured' -and $_.status -eq 412 })
        Assert ($probed.Count -eq 2) "$type was not probed both ways before the grant"
    }
    foreach ($last in @($fake.Persisted | Select-Object -Last 2)) {
        Assert ($last.id -ceq $grant -and $last.status -eq 200 -and $last.outcome -ceq 'answer') "a grant's record was $(ConvertTo-VLiteS8Canonical $last)"
    }
    Assert ((Get-Puts $fake).Count -eq 14) "$((Get-Puts $fake).Count) PUTs, not fourteen"
}
Case 'R2b runner: as the live providers answered, every target is probed, the grant last, and nothing stops (shape probe M6)' {
    $fake = Add-LiveProviders (New-RunnerFake)
    $null = $fake.NoCreation.Add($script:Ids.registry)
    $records = @(foreach ($record in (Invoke-Runner $fake)) { $record })
    Assert ($records.Count -eq 14 -and $fake.Persisted.Count -eq 14 -and (Get-Puts $fake).Count -eq 12) "the live answers did not run every probe: $($records.Count) records, $((Get-Puts $fake).Count) PUTs"
    $outcomes = @($records | ForEach-Object { "$($_.type.Substring($_.type.LastIndexOf('/') + 1)) $($_.kind) $($_.status) $($_.outcome)" })
    $expected = @(foreach ($row in @(@('registries', '', 'inconclusive'), @('userAssignedIdentities', 200, 'ignored'), @('storageAccounts', 200, 'ignored'),
            @('containers', 200, 'ignored'), @('containerApps', 200, 'ignored'), @('jobs', 201, 'ignored'), @('roleAssignments', 201, 'answer'))) {
        foreach ($kind in @('IfNoneMatch', 'IfMatch')) { "$($row[0]) $kind $($row[1]) $($row[2])" }
    })
    Assert (($outcomes -join ' | ') -ceq ($expected -join ' | ')) "the live answers were recorded as $($outcomes -join ' | ')"
    $rows = ConvertTo-VLiteS8SafetyTableRows $null $records
    $cells = @($rows | ForEach-Object { $_[$script:Columns[1]] + ' / ' + $_[$script:Columns[2]] })
    Assert (($cells -join ' | ') -ceq ((@('rehearsal: inconclusive (not sent) / rehearsal: inconclusive (not sent)') + @('rehearsal: no, ignored (HTTP 200) / rehearsal: no, ignored (HTTP 200)') * 3 +
        @('rehearsal: answer (HTTP 201) / rehearsal: answer (HTTP 201)', 'rehearsal: no, ignored (HTTP 200) / rehearsal: no, ignored (HTTP 200)',
            'rehearsal: no, ignored (HTTP 201) / rehearsal: no, ignored (HTTP 201)')) -join ' | ')) "the table's header cells read $($cells -join ' | ')"
}
# samples\job-get-1.json's properties, as served: the job's readback before its probes (the shape probe, 2026-12-08).
$script:LiveJobBefore = '{"provisioningState":"Succeeded","environmentId":"/subscriptions/82506e98-9fdb-41f5-ab67-031005041a26/resourceGroups/vlite-ha-test-20261126/providers/Microsoft.App/managedEnvironments/vlite-ha-qual-env-20261128","workloadProfileName":"Consumption","outboundIpAddresses":["20.115.194.124","20.115.194.128","20.115.194.137","20.115.194.126","20.29.134.80","20.29.134.79","20.29.134.41","20.29.134.75","20.29.132.146","20.29.134.12","4.149.180.200","4.149.180.226","4.149.180.199","4.149.180.180","4.149.180.182","4.149.180.147","4.149.180.173","4.149.180.193","4.149.180.197","4.149.176.15","20.64.134.21","172.179.51.54","4.155.95.38","20.3.46.41","20.3.35.8","4.155.93.184","4.242.93.25","4.155.123.44","4.246.15.252","4.155.152.154","172.179.180.165","20.3.64.123","20.99.227.155","4.242.121.192","172.193.211.236","20.3.57.132","172.179.60.134","51.143.122.24","4.149.151.77","20.99.153.200","20.109.129.169","48.204.33.130","4.246.15.138","20.99.144.111","4.149.197.217","4.242.123.169","20.120.198.39","4.155.179.131","20.51.89.104","4.149.178.117","20.115.192.110","20.252.0.83","40.125.108.207","48.192.14.31","40.125.97.247","20.3.38.21","4.149.151.84","4.149.196.88","20.72.240.86","4.246.15.148","20.59.40.45","4.246.15.31","4.242.93.59","172.179.143.23","4.155.123.0","20.83.88.48","20.112.49.116","20.252.17.13","20.112.52.106","20.99.215.144","20.80.147.145","4.155.178.106","20.3.56.205","4.149.192.237","20.99.168.154","48.192.13.254","48.200.50.34","20.236.46.248","20.252.27.113","20.99.144.59","40.65.84.170","40.125.85.170","20.3.121.244","20.69.122.107","20.3.218.149","20.114.9.74","20.112.72.255","20.83.113.162","20.83.108.75","4.154.17.58","20.59.37.157","20.109.165.109","20.69.120.95","20.83.99.3","20.69.104.43","40.125.85.210","20.94.252.89","20.109.163.206","20.9.199.92","20.94.201.236","40.65.84.168","4.154.72.150","20.64.215.84","20.83.104.95","20.59.12.77","40.65.83.2","20.69.123.233","20.112.73.43","20.230.233.155","20.64.213.171","20.57.158.115","20.83.107.172","20.83.110.41","20.83.112.2","20.109.166.206","20.230.181.55","20.230.145.214","20.83.112.161","20.83.120.134","20.112.74.69","20.109.184.183","20.230.165.231","20.83.240.87","20.57.145.11","20.64.203.43","20.230.149.93","20.83.250.34","20.109.166.28","20.112.86.72","4.154.20.72","20.230.147.12","20.230.142.7","20.230.184.88","20.114.1.219","40.125.87.236","20.59.18.154","20.3.122.153","20.125.59.200","4.154.77.186","20.112.123.183","20.69.99.40","20.98.84.234","20.230.132.179","4.154.78.27","20.98.72.47","20.69.90.43","20.109.155.149","20.230.180.172","20.64.209.64","20.114.2.174","20.112.124.231","20.59.37.169","20.3.123.233","20.83.248.87","20.83.100.225","4.154.78.66","20.83.122.17","20.69.160.132","20.230.160.196","20.57.153.200","4.246.122.11","4.155.83.135","4.246.106.22","4.154.180.69","52.247.251.45","4.155.19.114","4.246.76.110","4.154.202.174","40.65.89.205","4.155.217.244","4.155.124.183","20.29.165.158","40.125.109.96","20.115.184.35","172.194.248.76","20.252.45.156","40.125.98.176","40.64.96.106","40.125.108.235","20.51.74.94","20.69.82.220","20.69.83.13","20.69.83.5","20.69.83.46","20.115.200.188","20.115.201.160","20.115.201.51","20.115.201.152","20.115.201.28","20.115.201.167","4.149.134.120","4.149.134.146","4.149.133.111","4.149.134.145","4.149.133.205","4.149.133.144","4.149.132.135","4.149.132.138","4.149.133.20","4.149.135.62","20.29.139.120","4.246.51.190","4.149.66.153","4.242.107.55","4.154.251.118","4.246.4.169","20.112.53.50","20.112.43.227","4.246.44.200","4.149.148.210","20.252.114.5","4.155.139.224","48.204.33.160","20.120.235.212","40.91.80.246","20.252.90.104","48.192.73.192","20.252.90.98","4.149.149.253","20.99.200.226","20.29.141.21","172.193.158.150","20.64.192.4","48.200.50.84","20.98.121.222","20.51.69.111","40.91.123.211","172.193.251.83","4.155.162.36","20.3.68.80","20.112.57.35","172.179.60.187","20.29.154.202","20.3.38.247","4.155.162.88","48.202.72.151","20.252.90.99","172.179.159.221","20.3.66.123","4.155.126.188","48.192.73.178","20.51.64.160","20.252.113.222","20.252.89.179","20.51.71.58","4.246.44.16","20.72.229.119","20.29.141.131","20.3.68.97","172.193.158.91","20.29.137.243","4.246.3.7","172.193.250.187","20.252.112.179","4.242.123.212","40.64.95.99","48.204.33.139","48.204.33.132","40.125.98.128","4.149.162.252","52.233.81.191","20.115.163.4","20.109.166.219","52.233.81.175","20.112.124.49","20.109.153.140","4.154.78.200","20.94.225.247","20.112.85.169","20.230.154.12","20.3.198.91","20.3.98.200","20.69.91.33","52.233.93.14","4.155.108.114","20.83.96.100","4.155.169.134","20.94.228.19","20.112.87.70","52.233.92.216","20.3.104.174","20.112.85.168","20.83.126.226","20.3.192.255","20.94.246.203","4.246.121.69","20.64.207.92","20.83.126.230","4.155.108.116","4.154.30.96","4.154.79.244","13.66.155.18","20.112.112.78","4.154.25.107","20.125.61.124","4.154.20.26","52.233.83.91","20.69.180.39","52.247.195.143","20.230.146.55","20.69.103.91","4.246.56.242","20.109.167.5","20.230.165.237","20.59.60.80","52.233.91.201","40.64.127.114","20.83.244.254","20.80.186.26","20.109.152.175","52.233.92.247","13.66.154.200","20.112.112.215","52.233.92.118","20.3.195.88","20.9.176.215","4.155.131.143","20.112.7.90","20.94.228.9","4.155.64.106","52.233.92.194","20.9.195.234","4.154.161.40","20.59.30.84","20.3.105.204","20.94.245.74","20.3.152.155","20.230.165.73","20.112.124.67","4.154.136.217","20.94.252.214","20.94.227.58","20.83.126.231","20.3.209.217","20.69.179.164","20.94.246.202","52.233.82.164","20.94.242.172","40.64.127.30","20.69.164.168","4.149.94.72"],"configuration":{"secrets":null,"triggerType":"Manual","replicaTimeout":300,"replicaRetryLimit":0,"manualTriggerConfig":{"replicaCompletionCount":1,"parallelism":1},"scheduleTriggerConfig":null,"eventTriggerConfig":null,"registries":null,"dapr":null},"template":{"containers":[{"image":"mcr.microsoft.com/k8se/quickstart-jobs:latest","name":"probe","resources":{"cpu":0.25,"memory":"0.5Gi","ephemeralStorage":""},"volumeMounts":[{"volumeName":"vlite-data","mountPath":"/data"}]}],"initContainers":null,"volumes":[{"name":"vlite-data","storageType":"EmptyDir"}]},"eventStreamEndpoint":"https://westus2.azurecontainerapps.dev/subscriptions/82506e98-9fdb-41f5-ab67-031005041a26/resourceGroups/vlite-ha-test-20261126/containerApps/shapeprobe-ce6ae0df-job/eventstream"}'
# samples\job-predelete.json's properties, as served: the job's readback after both re-PUTs, the same bytes less its
# container's "ephemeralStorage":"" (its SHA-256 pinned below). The re-PUTs' own 201 answers (job-probe-inm.json,
# job-probe-im.json) read so too, but provisioningState InProgress while their operations ran; a probe compares readbacks
# only, after its operation's wait.
$script:LiveJobAfter = $script:LiveJobBefore.Replace(',"ephemeralStorage":""', '')
Case 'R2b runner: the live job''s readbacks before and after its re-PUTs are no effect: recorded ignored, and the grant is probed after it (the M6 amendment)' {
    Assert ((Get-VLiteS8Sha256 (New-Bytes $script:LiveJobAfter)) -ceq 'a66e313dd95bb04dc4297b89c5175e3231b06bb36424a482ed38bb3d93bd5a0e') 'the live job''s properties after are not job-predelete.json''s bytes'
    $fake = Add-LiveProviders (New-RunnerFake) $script:LiveJobAfter
    $null = $fake.NoCreation.Add($script:Ids.registry)
    $fake.Items[$script:Ids.job].doc['properties'] = ConvertFrom-VLiteS8Json $script:LiveJobBefore
    $records = @(foreach ($record in (Invoke-Runner $fake)) { $record })
    Assert ($records.Count -eq 14 -and $fake.Persisted.Count -eq 14 -and (Get-Puts $fake).Count -eq 12) "the live job's readbacks stopped the probes: $($records.Count) records, $((Get-Puts $fake).Count) PUTs"
    $jobs = @($records | Where-Object { $_.type -ceq $script:Job })
    Assert ($jobs.Count -eq 2 -and @($jobs | Where-Object { $_.outcome -ceq 'ignored' -and $_.status -eq 201 }).Count -eq 2) "the live job's probes were recorded as $(@($jobs | ForEach-Object { "$($_.kind) $($_.status) $($_.outcome)" }) -join ', ')"
    # Its comparables are equal, so changedPaths is empty (M10).
    Assert (@($jobs | Where-Object { $_.changedPaths -is [array] -and @($_.changedPaths).Count -eq 0 -and $_.changedPathsTruncated -eq $false }).Count -eq 2) "the live job's changedPaths are $(@($jobs | ForEach-Object { ConvertTo-VLiteS8Canonical $_.changedPaths }) -join ', ')"
    $order = @($records | ForEach-Object { $_.type })
    Assert ($order[-1] -ceq $script:Role -and $order[-2] -ceq $script:Role -and [array]::IndexOf($order, $script:Job) -lt $order.Count - 2) 'the grant was not probed after the live job'
    Assert ((ConvertTo-VLiteS8Canonical $fake.Items[$script:Ids.job].doc['properties']) -ceq (ConvertTo-VLiteS8Canonical (ConvertFrom-VLiteS8Json $script:LiveJobAfter))) 'the job did not read back the live properties after'
}
Case 'R2b runner propagates readback and persistence refusals' {
    $fake = New-RunnerFake
    $fake.GetAnswers[1] = 's8_probe_refused: fixture'
    Refuses { Invoke-Runner $fake } 'readback' 'runner readback refusal'
    Assert ($fake.Persisted.Count -eq 0 -and (Get-Puts $fake).Count -eq 0) 'refused pre-read sent a probe'
    $fake = New-RunnerFake
    $persist = $fake.Seams.Persist
    $fake.Seams.Persist = { param($Record) $null = & $persist $Record; throw 's8_probe_refused: persist' }.GetNewClosure()
    Refuses { Invoke-Runner $fake } 'persist' 'runner Persist refusal'
    Assert ($fake.Persisted.Count -eq 1 -and (Get-Puts $fake).Count -eq 1) 'later probe ran after Persist refusal'
}
Case 'R2b runner persists a PUT refusal, its outcome unknown, before propagating (F3)' {
    $fake = New-RunnerFake
    $fake.Seams.ArmProbePut = { throw 's8_probe_refused: transport' }
    Refuses { Invoke-Runner $fake } 'transport' 'PUT refusal'
    Assert ($fake.Persisted.Count -eq 1 -and $fake.Gets -eq 2) 'PUT refusal was swallowed or a later probe ran'
    Assert ($fake.Persisted[0].outcome -ceq 'inconclusive' -and $null -eq $fake.Persisted[0].status -and $fake.Persisted[0].unknownOutcome -eq $true -and
        $fake.Persisted[0].error -ceq 's8_probe_refused: transport') 'the refusal invented an ARM answer or lost its unknown outcome'
}
Case 'R2b runner: the registry phase 1 created is recorded not sent; the others are probed (F1)' {
    $fake = New-RunnerFake
    $null = $fake.NoCreation.Add($script:Ids.registry)
    $records = Invoke-Runner $fake
    Assert ($records.Count -eq 14 -and @($records | Where-Object { $null -ne $_.skipped }).Count -eq 2 -and $records[0].skipped -ceq $script:NoCreation -and
        $records[1].skipped -ceq $script:NoCreation) 'the registry was not recorded as not sent'
    Assert ((Get-Puts $fake).Count -eq 12 -and @((Get-Puts $fake) | Where-Object { $_.id -ceq $script:Ids.registry }).Count -eq 0) 'a PUT to the registry'
}
Case 'R2b runner: a target whose readback cleanup would not own is refused before its PUT (F2)' {
    foreach ($case in @(
        @('the registry with an expected tag altered', $script:Ids.registry, { param($doc) $doc['tags']['vliteMeasurementOwner'] = 'someone-else' }),
        @('an identity whose principal changed', $script:Ids.identities['w0'], { param($doc) $doc['properties']['principalId'] = '1a2b3c4d-0000-4000-8000-0000000000ff' }),
        @('a grant whose scope changed', $script:FirstGrant.id, { param($doc) $doc['properties']['scope'] = $doc['properties']['scope'] + '/blobServices/default' }))) {
        $fake = New-RunnerFake
        $null = & $case[2] $fake.Items[$case[1]].doc
        Refuses { Invoke-Runner $fake } 'readback' $case[0]
        Assert (@((Get-Puts $fake) | Where-Object { $_.id -ceq $case[1] }).Count -eq 0) ($case[0] + ': a PUT to it')
    }
}
function Test-TransportRunner([switch]$Live) {
    # The runner through the real bounded transport over the fake ARM. Live: the fake answers as the live providers did
    # (Add-LiveProviders, shape probe M6), and each probe is recorded and none stops; otherwise each PUT is honoured.
    # L3 (batch 74): live, a job's probe re-PUT answers 201 with an Azure-AsyncOperation and Retry-After 15, and that
    # operation's first poll answers Succeeded (samples\job-probe-inm.json and job-probe-im.json, each with its
    # op-poll1; the URL's signature query, redacted there, is a fixture's). Each is waited out: 15 seconds, then one GET.
    $fake = New-Fake $script:Ledger
    if ($Live) { $null = Add-LiveProviders $fake }
    $creations = [Collections.Generic.Dictionary[string, string]]::new([StringComparer]::Ordinal)
    $sent = [Collections.Generic.Dictionary[string, string]]::new([StringComparer]::Ordinal)
    $puts = [Collections.Generic.List[object]]::new()
    $jobId = $script:Ids.job
    $operationRoot = "/subscriptions/$script:VLiteS8Subscription/providers/Microsoft.App/locations/westus2/containerappsjobOperationStatuses"
    $operationQuery = '?api-version=2024-03-01&azureAsyncOperation=true&t=fixture&c=fixture&s=fixture&h=fixture'
    $jobOperations = @{ 'If-None-Match' = '44cce480-3fb2-46ca-8949-7fbb4fa66de2'; 'If-Match' = '8885607c-5d9b-494b-9213-60bc84547da7' }
    $jobStarts = @{ '44cce480-3fb2-46ca-8949-7fbb4fa66de2' = '2026-12-08T01:40:08.4915654'; '8885607c-5d9b-494b-9213-60bc84547da7' = '2026-12-08T01:40:16.7788565' }
    $operationGets = [Collections.Generic.List[string]]::new()
    $sleeps = [Collections.Generic.List[int]]::new()
    $send = {
        param($Method, $Path, $Body, $Headers)
        $id = $Path.Split('?')[0]
        if ($Method -ceq 'GET' -and $Path -cmatch '/(revisions|executions)\?') {
            $items = @(& $fake.Seams.ArmList $Path)
            return @{ StatusCode = 200; Body = (ConvertTo-ArmJson @{ value = $items }); Headers = @{} }
        }
        if ($Method -ceq 'GET' -and $Path.StartsWith("$operationRoot/", [StringComparison]::Ordinal)) {
            $operationGets.Add($Path)
            $operationName = $id.Substring($id.LastIndexOf('/') + 1)
            Assert ($Live -and $jobStarts.ContainsKey($operationName)) "an operation GET no live job probe named: $Path"
            return @{ StatusCode = 200; Headers = @{}
                Body = ('{"id":"' + $id + '","name":"' + $operationName + '","status":"Succeeded","startTime":"' + $jobStarts[$operationName] + '"}') }
        }
        if ($Method -ceq 'GET') {
            $answer = & $fake.Seams.ArmGet $Path
            return @{ StatusCode = [int]$answer.status; Body = (Get-Text $answer.bytes); Headers = @{} }
        }
        if ($Method -cne 'PUT') { throw "unexpected transport method $Method" }
        Assert ($Headers.Count -eq 1) 'transport added conditional headers'
        $name = @($Headers.Keys)[0]
        if (-not $sent.ContainsKey($id)) {
            # Phase 2's create: If-None-Match: * on an ID not created yet, answered 201 with its readback.
            Assert ($name -ceq 'If-None-Match' -and $Headers[$name] -ceq '*') 'a create without If-None-Match: *'
            $sent[$id] = $Body
            return @{ StatusCode = 201; Body = (ConvertTo-ArmJson $fake.Items[$id].doc); Headers = @{} }
        }
        $puts.Add(@{ id = $id; identical = [string]::Equals($Body, $sent[$id], [StringComparison]::Ordinal) })
        $answer = & $fake.Seams.ArmProbePut $id $fake.Creation[$id].operationId $name $Headers[$name]
        $answerHeaders = @{}
        if ($Live -and $id -ceq $jobId) {
            $answerHeaders = @{ 'Azure-AsyncOperation' = "https://management.azure.com$operationRoot/$($jobOperations[$name])$operationQuery"; 'Retry-After' = '15' }
        }
        return @{ StatusCode = [int]$answer.status; Body = (Get-Text $answer.bytes); Headers = $answerHeaders }
    }.GetNewClosure()
    $sleep = $(if ($Live) { { param($Seconds) $sleeps.Add($Seconds) }.GetNewClosure() } else { { throw 'probe must never poll' } })
    $transport = New-VLiteS8ArmTransport -Send $send -OwnedIds $script:TargetIds -Sleep $sleep
    # Phase 2's creates through this same transport; the registry is phase 1's, created in another process.
    foreach ($id in @($script:TargetIds | Select-Object -Skip 1)) {
        $creations[$id] = ConvertTo-VLiteS8Canonical (New-Document (Get-Record $id))
        $null = & $transport @{ action = 'CreateExact'; id = $id; body = $creations[$id] }
    }
    $fake.Calls.Clear(); $fake.Served.Clear(); $fake.Gets = 0; $fake.Lists = 0
    $seams = New-VLiteS8SafetyProbeSeams -Transport $transport -Persist $fake.Seams.Persist -TargetGate { param($Target) }
    $records = Invoke-VLiteS8SafetyProbes -Plan $script:Plan -Ledger $script:Ledger -Seams $seams -Eligibility (New-TestEligibility)
    Assert ($records.Count -eq 14 -and $fake.Persisted.Count -eq 14) 'transport runner incomplete'
    Assert ($records[0].skipped -ceq $script:NoCreation -and $records[1].skipped -ceq $script:NoCreation) 'the registry, not created in this process, was not recorded as not sent'
    Assert ($null -eq $records[0].changedPaths -and $null -eq $records[1].changedPaths) 'the registry, not read, names changed paths'
    Assert ($puts.Count -eq 12 -and @($puts | Where-Object { -not $_.identical }).Count -eq 0) 'a PUT that was not its creation''s own bytes, or not one per probe'
    for ($i = 2; $i -lt 14; $i++) {
        $role = $records[$i].type -ceq $script:Role
        # Nothing changed beyond the stamps, so no path (M10).
        Assert ($records[$i].changedPaths -is [array] -and @($records[$i].changedPaths).Count -eq 0 -and $records[$i].changedPathsTruncated -eq $false) "transport probe $($records[$i].type) $($records[$i].kind) names changed paths: $(ConvertTo-VLiteS8Canonical $records[$i].changedPaths)"
        if ($Live) {
            $status = 200
            if ($records[$i].type -cin @($script:Role, $script:Job)) { $status = 201 }
            # The transport names no error code for a 2xx: its raw reply's code is empty.
            Assert ($records[$i].status -eq $status -and $records[$i].errorCode -ceq '' -and $records[$i].unknownOutcome -eq $false -and
                @($records[$i].changes).Count -eq 0) "transport lost the live answer of $($records[$i].type) $($records[$i].kind): $(ConvertTo-VLiteS8Canonical $records[$i])"
            Assert ($records[$i].outcome -ceq $(if ($role) { 'answer' } else { 'ignored' })) 'transport changed the live probe outcome'
            # L3: only the job's probe names an operation, waited out to Succeeded; no other type's names one.
            $waited = $(if ($records[$i].type -ceq $script:Job) { $records[$i].operationKind -ceq 'AzureAsyncOperation' -and $records[$i].operationOutcome -ceq 'Succeeded' }
                else { $null -eq $records[$i].operationKind -and $null -eq $records[$i].operationOutcome })
            Assert ($waited -and $null -eq $records[$i].operationError) "transport lost the live operation of $($records[$i].type) $($records[$i].kind): $(ConvertTo-VLiteS8Canonical $records[$i])"
        } else {
            Assert ($records[$i].status -eq 412 -and $records[$i].errorCode -ceq 'PreconditionFailed' -and $records[$i].unknownOutcome -eq $false) 'transport lost ARM answer'
            Assert ($records[$i].outcome -ceq $(if ($role) { 'answer' } else { 'honoured' })) 'transport changed probe outcome'
        }
    }
    Assert ($sent.Count -eq 6 -and @($sent.Keys | Where-Object { $sent[$_] -cne $creations[$_] }).Count -eq 0) 'the creates were not sent as given'
    if ($Live) {
        $polled = "$operationRoot/$($jobOperations['If-None-Match'])$operationQuery $operationRoot/$($jobOperations['If-Match'])$operationQuery"
        Assert (($operationGets -join ' ') -ceq $polled) "the live job probes' operations were not each polled once, in probe order (polled: $($operationGets -join ' '))"
        Assert ((@($sleeps) -join ',') -ceq '15,15') "the live job probes did not each wait the 15 seconds their Retry-After names, once (slept '$(@($sleeps) -join ',')')"
    }
}
Case 'R2b seams and runner use the real bounded transport over fake ARM, PUTting each creation''s own bytes (F1, F2)' { Test-TransportRunner }
Case 'R2b seams and runner over the real bounded transport, as the live providers answered: each probe recorded, none stopping (shape probe M6)' { Test-TransportRunner -Live }
Case 'R2b ordinal text refuses ignorable characters but preserves ARM case aliases' {
    foreach ($character in @([char]0x200B, [char]0xFEFF)) {
        $probe = New-Probe $script:App
        $target = New-Target (Get-Record $script:TargetIds[5])
        $target[([string]$character + 'extra')] = 'x'
        Assert (-not (Test-VLiteS8SafetyProbeTarget $target)) 'target keys ignored a character'
        Refuses { Invoke-Probe $probe ('IfMatch' + $character) } 'kind' 'ignorable kind'
        $document = New-Document (Get-Record $script:TargetIds[5])
        $document['type'] += $character
        Refuses { ConvertFrom-VLiteS8SafetyProbeReadback $script:App (New-Bytes (ConvertTo-ArmJson $document)) } 'body' 'ignorable ARM type'
        $document['type'] = $script:App.ToUpperInvariant()
        Assert ((ConvertFrom-VLiteS8SafetyProbeReadback $script:App (New-Bytes (ConvertTo-ArmJson $document))) -is [Collections.IDictionary]) 'ARM type case alias refused'
        $document['id'] = $document['id'].ToUpperInvariant()
        $probe.Fake.GetAnswers[1] = @{ status = 200; bytes = (New-Bytes (ConvertTo-ArmJson $document)) }
        $state = Read-VLiteS8SafetyProbeState $probe.Target $probe.Fake.Seams
        Assert $state.readable 'ARM ID case alias refused'
    }
}

if ($script:Failed.Count) {
    Write-Output "s8-safety-probes: $($script:Failed.Count) of $script:Cases cases failed ($script:Checks checks passed)"
    exit 1
}
if (-not $Mutants) { Exit-VLiteS8AzGuard $azGuard }
Write-Output "s8-safety-probes: $script:Checks checks passed ($script:Cases cases)"

if ($Mutants) {
    # One mutant per rule: "ID @@ file @@ find @@ replacement", the find matching exactly once; <nothing> deletes it.
    # Each runs in its own copy under -Scratch, with this suite's shell; S00, a comment-only change, must survive.
    $table = @'
T01 @@ s8-safety-probes.ps1 @@ $entry = $candidates[0] @@ $entry = $candidates[$candidates.Count - 1]
T02 @@ s8-safety-probes.ps1 @@ [string]::Equals($_.type, $type, [StringComparison]::Ordinal) -and $null -eq $_.step @@ [string]::Equals($_.type, $type, [StringComparison]::Ordinal)
T03 @@ s8-safety-probes.ps1 @@ try { $null = Get-VLiteS8OwnedEntry $Plan $entry.id } catch { throw 's8_probe_refused: target' } @@ $null = $entry.id
T04 @@ s8-safety-probes.ps1 @@ -not [string]::Equals($latest.result, 'Confirmed', [StringComparison]::Ordinal) -or @@ $false -or
T05 @@ s8-safety-probes.ps1 @@ -not [string]::Equals($latest.cleanupState, 'NotStarted', [StringComparison]::Ordinal) -or @@ $false -or
T06 @@ s8-safety-probes.ps1 @@ [Array]::IndexOf([string[]]@('systemData', 'markers-only'), [string]$latest.ownershipProof) -lt 0 @@ $false
T07 @@ s8-safety-probes.ps1 @@ -not [string]::Equals($latest.runId, $Plan.runId, [StringComparison]::Ordinal) -or @@ $false -or
T08 @@ s8-safety-probes.ps1 @@ -not [string]::Equals($latest.planSha256, $Plan.planSha256, [StringComparison]::Ordinal) -or @@ $false -or
T09 @@ s8-safety-probes.ps1 @@ if ($record -is [Collections.IDictionary] -and [string]::Equals($record['resourceId'], $entry.id, [StringComparison]::Ordinal)) { $latest = $record } @@ if ($null -eq $latest -and $record -is [Collections.IDictionary] -and [string]::Equals($record['resourceId'], $entry.id, [StringComparison]::Ordinal)) { $latest = $record }
T10 @@ s8-safety-probes.ps1 @@ Where-Object { [string]::Equals($_.type, $type, [StringComparison]::Ordinal) -and $null -eq $_.step }) @@ Where-Object { $e = $_; [string]::Equals($_.type, $type, [StringComparison]::Ordinal) -and $null -eq $_.step -and @($records | Where-Object { [string]::Equals($_['resourceId'], $e.id, [StringComparison]::Ordinal) }).Count })
T11 @@ s8-safety-probes.ps1 @@ { $creationPlan = $Plan.imports[$entry.id].planSha256 } @@ { $creationPlan = $Plan.planSha256 }
T12 @@ s8-safety-probes.ps1 @@ try { Assert-VLiteS8LedgerRecord $latest 'the target''s ledger record' } catch { throw 's8_probe_refused: target' } @@ <nothing>
T13 @@ s8-safety-probes.ps1 @@ -not [string]::Equals($latest.resourceType, $type, [StringComparison]::Ordinal) -or @@ $false -or
B09 @@ s8-safety-probes.ps1 @@ if ([string]::Equals([string]$key, $Name, [StringComparison]::Ordinal)) { return [string]$key } @@ if ([string]::Equals([string]$key, $Name, [StringComparison]::OrdinalIgnoreCase)) { return [string]$key }
B10 @@ s8-safety-probes.ps1 @@ try { $text = ConvertFrom-VLiteS8ArmBodyBytes $Bytes } catch { throw 's8_probe_refused: body' } @@ $text = [Text.Encoding]::UTF8.GetString($Bytes)
B11 @@ s8-safety-probes.ps1 @@ if ($text -cnotmatch '\A[\x20\x09\x0A\x0D]*\{') { throw 's8_probe_refused: body' } @@ <nothing>
B12 @@ s8-safety-probes.ps1 @@ -or -not [string]::Equals($document[$key], $Type, [StringComparison]::OrdinalIgnoreCase)) @@ )
B13 @@ s8-safety-probes.ps1 @@ -not [string]::Equals($document[$key], $Type, [StringComparison]::OrdinalIgnoreCase) @@ -not [string]::Equals($document[$key], $Type, [StringComparison]::Ordinal)
P01 @@ s8-safety-probes.ps1 @@ IfNoneMatch = @('If-None-Match', '*') @@ IfNoneMatch = @('If-None-Match', '"*"')
P02 @@ s8-safety-probes.ps1 @@ IfMatch = @('If-Match', '"vlite-s8-probe-mismatch"') @@ IfMatch = @('If-Match', 'vlite-s8-probe-mismatch')
P03 @@ s8-safety-probes.ps1 @@ IfNoneMatch = @('If-None-Match', '*') @@ IfNoneMatch = @('If-Match', '*')
P04 @@ s8-safety-probes.ps1 @@ elseif ($status -eq 412) @@ elseif ($status -ge 400 -and $status -le 499)
P05 @@ s8-safety-probes.ps1 @@ $status -ge 200 -and @@ $status -ge 100 -and
P06 @@ s8-safety-probes.ps1 @@ $status -le 299 @@ $status -le 399
P08 @@ s8-safety-probes.ps1 @@ $answer -is [Collections.IDictionary] -and $answer['status'] -is [int] @@ $answer -is [Collections.IDictionary] -and $null -ne $answer['status']
P09 @@ s8-safety-probes.ps1 @@ elseif ([string]::Equals($Target.type, 'Microsoft.Authorization/roleAssignments', [StringComparison]::Ordinal)) { $outcome = 'answer' } @@ <nothing>
P10 @@ s8-safety-probes.ps1 @@ if ($changes.Count -gt 0) { throw $script:VLiteS8SafetyProbeStop } @@ if ($changes.Count -gt 0 -and -not [string]::Equals($Target.type, 'Microsoft.Authorization/roleAssignments', [StringComparison]::Ordinal)) { throw $script:VLiteS8SafetyProbeStop }
P11 @@ s8-safety-probes.ps1 @@ if ($changes.Count -gt 0) { $outcome = 'not honoured with effect' } @@ if ($changes.Count -gt 0 -and $status -ne 412) { $outcome = 'not honoured with effect' }
P12 @@ s8-safety-probes.ps1 @@ if ($changes.Count -gt 0) { throw $script:VLiteS8SafetyProbeStop } @@ <nothing>
P13 @@ s8-safety-probes.ps1 @@ $record['outcome'] = $outcome @@ $record['outcome'] = $outcome; if ($changes.Count -gt 0) { throw $script:VLiteS8SafetyProbeStop }
P14 @@ s8-safety-probes.ps1 @@ ; the run stops, with its record written' @@ ; the run stops'
P15 @@ s8-safety-probes.ps1 @@ $script:VLiteS8SafetyProbeStamps = @('systemData', 'etag') @@ $script:VLiteS8SafetyProbeStamps = @('etag')
P16 @@ s8-safety-probes.ps1 @@ $script:VLiteS8SafetyProbeStamps = @('systemData', 'etag') @@ $script:VLiteS8SafetyProbeStamps = @('systemData')
P17 @@ s8-safety-probes.ps1 @@ $script:VLiteS8SafetyProbeStamps = @('systemData', 'etag') @@ $script:VLiteS8SafetyProbeStamps = @('systemData', 'etag', 'tags')
P18 @@ s8-safety-probes.ps1 @@ if ($null -ne $before.createdAt -and -not [string]::Equals($after.createdAt, $before.createdAt, [StringComparison]::Ordinal)) { $changes.Add('createdAt') } @@ <nothing>
P19 @@ s8-safety-probes.ps1 @@ $changes.Add('readback') @@ $null = $changes
P20 @@ s8-safety-probes.ps1 @@ if (-not [string]::Equals($after.latestRevisionName, $before.latestRevisionName, [StringComparison]::Ordinal)) { $changes.Add('latestRevisionName') } @@ <nothing>
P21 @@ s8-safety-probes.ps1 @@ if ($after.listCount -ne [int]$before.listCount) { $changes.Add('revisionCount') } @@ <nothing>
P22 @@ s8-safety-probes.ps1 @@ if ([string]::Equals($Target.type, 'Microsoft.App/jobs', [StringComparison]::Ordinal) -and $after.listCount -ne [int]$before.listCount) { $changes.Add('executionCount') } @@ <nothing>
P23 @@ s8-safety-probes.ps1 @@ $record['countNote'] = $script:VLiteS8SafetyProbeJobNote @@ $record['countNote'] = $null
P24 @@ s8-safety-probes.ps1 @@ { $list = 'executions' } @@ { $list = 'revisions' }
P25 @@ s8-safety-probes.ps1 @@ $record['revisionCountAfter'] = $after.listCount @@ $record['revisionCountAfter'] = $before.listCount
P26 @@ s8-safety-probes.ps1 @@ $document[$key] 'latestRevisionName' @@ $document[$key] 'latestReadyRevisionName'
P27 @@ s8-safety-probes.ps1 @@ -not [string]::Equals($markers.operationId, $Target.operationId, [StringComparison]::Ordinal) -or @@ $false -or
P28 @@ s8-safety-probes.ps1 @@ -not [string]::Equals($markers.planSha256, $Target.planSha256, [StringComparison]::Ordinal) -or @@ $false -or
P29 @@ s8-safety-probes.ps1 @@ -not [string]::Equals($markers.bodySha256, $Target.bodySha256, [StringComparison]::Ordinal)) @@ $false)
P30 @@ s8-safety-probes.ps1 @@ if ($null -ne $Target.createdAt -and -not [string]::Equals($State.createdAt, $Target.createdAt, [StringComparison]::Ordinal)) { return $false } @@ <nothing>
P31 @@ s8-safety-probes.ps1 @@ if ($null -eq $key -or $document[$key] -isnot [string] -or -not [string]::Equals($document[$key], $Target.id, [StringComparison]::OrdinalIgnoreCase)) { return $state } @@ <nothing>
P32 @@ s8-safety-probes.ps1 @@ if (-not (Test-VLiteS8SafetyProbeOwned $Target $before)) { throw 's8_probe_refused: readback' } @@ <nothing>
P33 @@ s8-safety-probes.ps1 @@ if ($state.status -ne 200 -or $null -eq $state.bytes) { return $state } @@ if ($null -eq $state.bytes) { return $state }
P34 @@ s8-safety-probes.ps1 @@ foreach ($item in $items) { if ($item -isnot [Collections.IDictionary] -or $item['name'] -isnot [string]) { return $state } } @@ <nothing>
P35 @@ s8-safety-probes.ps1 @@ if ([Array]::IndexOf([string[]]@($script:VLiteS8SafetyProbeHeaders.Keys), $Kind) -lt 0) @@ if ($Kind -inotin @($script:VLiteS8SafetyProbeHeaders.Keys))
P36 @@ s8-safety-probes.ps1 @@ $id -cmatch '/providers/Microsoft\.App/jobs/vha-s8-[0-9a-f]{12}-drv-[a-z0-9-]+\z' @@ $false
P37 @@ s8-safety-probes.ps1 @@ $originalIds.Contains($id) -or @@ $false -or
P38 @@ s8-safety-probes.ps1 @@ foreach ($name in @('ArmGet', 'ArmList', 'ArmCreation', 'ArmProbePut', 'Persist')) { if ($Seams[$name] -isnot [scriptblock]) { throw 's8_probe_refused: seams' } } @@ <nothing>
P40 @@ s8-safety-probes.ps1 @@ $record['afterSha256'] = $after.sha256 @@ $record['afterSha256'] = $before.sha256
P41 @@ s8-safety-probes.ps1 @@ if ($answer['bytes'] -is [byte[]]) { $record['answerSha256'] = Get-VLiteS8Sha256 $answer['bytes'] } @@ <nothing>
P42 @@ s8-safety-probes.ps1 @@ if ($answer['errorCode'] -is [string]) { $record['errorCode'] = $answer['errorCode'] } @@ <nothing>
P43 @@ s8-safety-probes.ps1 @@ ?api-version=$($script:VLiteS8ArmApi[$Target.type]) @@ ?api-version=2023-05-01
P44 @@ s8-safety-probes.ps1 @@ & $Seams.ArmGet (Get-VLiteS8ArmExactPath $Target.id) @@ & $Seams.ArmGet "$($Target.id)?api-version=2024-03-01"
P45 @@ s8-safety-probes.ps1 @@ try { $state.createdAt = ConvertTo-VLiteS8OwnershipTime $document[$key]['createdAt'] } catch { return $state } @@ $state.createdAt = [string]$document[$key]['createdAt']
R01 @@ s8-safety-probes.ps1 @@ if ($put) { @@ if ($true) {
R02 @@ s8-safety-probes.ps1 @@ @('Confirmed', 'Absent'), [string]$record.result) -ge 0 -or $null -ne $record.operationKind) @@ @('Confirmed', 'Absent'), [string]$record.result) -ge 0)
R03 @@ s8-safety-probes.ps1 @@ [Array]::IndexOf([string[]]@('Confirmed', 'Absent'), [string]$record.result) -ge 0 @@ [Array]::IndexOf([string[]]@('Confirmed'), [string]$record.result) -ge 0
R04 @@ s8-safety-probes.ps1 @@ elseif ([string]::Equals($record.ownershipProof, 'markers-only', [StringComparison]::Ordinal)) { $null = $systemData.Add('no') } @@ <nothing>
R05 @@ s8-safety-probes.ps1 @@ if ([string]::Equals($record.ownershipProof, 'systemData', [StringComparison]::Ordinal)) { $null = $systemData.Add('yes') } @@ if ($put -and [string]::Equals($record.ownershipProof, 'systemData', [StringComparison]::Ordinal)) { $null = $systemData.Add('yes') }
R06 @@ s8-safety-probes.ps1 @@ if ([string]::Equals($record.ownershipProof, 'systemData', [StringComparison]::Ordinal)) { $null = $genuine.Add('yes') } @@ if ($null -ne $record.ownershipProof) { $null = $genuine.Add('yes') }
R07 @@ s8-safety-probes.ps1 @@ else { $null = $deleteHeader.Add('no'); $null = $deleteKinds.Add('none') } @@ else { $null = $deleteKinds.Add('none') }
R08 @@ s8-safety-probes.ps1 @@ elseif ([string]::Equals($record.result, 'Confirmed', [StringComparison]::Ordinal) -and $dispatched -and -not $kind) { $null = $createKinds.Add('none') } @@ <nothing>
R09 @@ s8-safety-probes.ps1 @@ -and $dispatched -and -not $kind @@ -and -not $kind
R10 @@ s8-safety-probes.ps1 @@ @(@('create', $createKinds), @('DELETE', $deleteKinds)) @@ @(@('create', $deleteKinds), @('DELETE', $createKinds))
R11 @@ s8-safety-probes.ps1 @@ (Format-VLiteS8SafetyProbeCell $probes $type 'IfNoneMatch') @@ (Format-VLiteS8SafetyProbeCell $probes $type 'IfMatch')
R12 @@ s8-safety-probes.ps1 @@ 'not honoured with effect' = 'no, with effect' @@ 'not honoured with effect' = 'no'
R13 @@ s8-safety-probes.ps1 @@ return 'rehearsal: ' + (@($Values) -join ' and ') @@ return (@($Values) -join ' and ')
R14 @@ s8-safety-probes.ps1 @@ $script:VLiteS8SafetyUnverified = 'unverified (offline)' @@ $script:VLiteS8SafetyUnverified = 'unverified'
R15 @@ s8-safety-probes.ps1 @@ return 'rehearsal: ' + (@($Values) -join ' and ') @@ return 'rehearsal: ' + (@($Values) -join ', ')
R16 @@ s8-safety-probes.ps1 @@ -not $seen.Add($probe['type'] + '|' + $probe['kind'])) { @@ $false) {
R17 @@ s8-safety-probes.ps1 @@ ($null -ne $probe['status'] -and $probe['status'] -isnot [int] -and $probe['status'] -isnot [long]) -or @@ $false -or
R18 @@ s8-safety-probes.ps1 @@ try { Assert-VLiteS8LedgerRecord $record "ledger record $index" } catch { throw 's8_probe_refused: ledger' } @@ <nothing>
R19 @@ s8-safety-probes.ps1 @@ $key = $record.planSha256 + '|' + $record.operationId @@ $key = $record.operationId
R20 @@ s8-safety-probes.ps1 @@ { $null = $deleteHeader.Add('yes'); @@ { $null = $deleteHeader.Add('no');
R21 @@ s8-safety-probes.ps1 @@ $answer = ('HTTP ' + $probe[0]['status'] + ' ' + $probe[0]['errorCode']).TrimEnd() @@ $answer = 'HTTP ' + $probe[0]['status']
R22 @@ s8-safety-probes.ps1 @@ $answer = 'no answer' @@ $answer = 'HTTP 0'
D01 @@ dd009-s8-safety.md @@ | honours If-Match | returns systemData | @@ | honours If-Match (rehearsal) | returns systemData |
D02 @@ dd009-s8-safety.md @@ | Microsoft.App/jobs | unverified @@ | Microsoft.App/job | unverified
W01 @@ s8-safety-probes.ps1 @@ $null -eq $Transport -or $null -eq $Persist @@ $false
W02 @@ s8-safety-probes.ps1 @@ action = 'ReadRaw'; method = 'GET' @@ action = 'GetExact'; method = 'GET'
W03 @@ s8-safety-probes.ps1 @@ action = 'ReadRaw'; method = 'GET' @@ action = 'ReadRaw'; method = 'PUT'
W04 @@ s8-safety-probes.ps1 @@ action = 'ProbeList'; method = 'GET' @@ action = 'Inventory'; method = 'GET'
W05 @@ s8-safety-probes.ps1 @@ action = 'ProbeList'; method = 'GET' @@ action = 'ProbeList'; method = 'POST'
W06 @@ s8-safety-probes.ps1 @@ action = 'ProbePut'; method = 'PUT' @@ action = 'CreateExact'; method = 'PUT'
W07 @@ s8-safety-probes.ps1 @@ action = 'ProbePut'; method = 'PUT' @@ action = 'ProbePut'; method = 'DELETE'
W08 @@ s8-safety-probes.ps1 @@ $subscription = $script:VLiteS8Subscription @@ $subscription = 'foreign'
W09 @@ s8-safety-probes.ps1 @@ $group = $script:VLiteS8Group @@ $group = 'foreign'
W10 @@ s8-safety-probes.ps1 @@ headerName = $HeaderName @@ headerName = 'If-Unmodified-Since'
W11 @@ s8-safety-probes.ps1 @@ headerValue = $HeaderValue @@ headerValue = '*'
W12 @@ s8-safety-probes.ps1 @@ operationId = $OperationId; headerName = $HeaderName @@ operationId = 'create-other'; headerName = $HeaderName
W13 @@ s8-safety-probes.ps1 @@ errorCode = $answer.errorCode @@ errorCode = $null
W14 @@ s8-safety-probes.ps1 @@ Persist = { param($Record) $null = & $Persist $Record } @@ Persist = { param($Record) & $Persist $Record }
W15 @@ s8-safety-probes.ps1 @@ $targets = Get-VLiteS8SafetyProbeTargets $Plan $Ledger @@ $targets = @((Get-VLiteS8SafetyProbeTargets $Plan $Ledger)[0])
W16 @@ s8-safety-probes.ps1 @@ foreach ($kind in @('IfNoneMatch', 'IfMatch')) @@ foreach ($kind in @('IfMatch', 'IfNoneMatch'))
W17 @@ s8-safety-probes.ps1 @@ $records.Add((Invoke-VLiteS8SafetyProbe $target $kind $Seams $Eligibility)) @@ try { $records.Add((Invoke-VLiteS8SafetyProbe $target $kind $Seams $Eligibility)) } catch { }
W19 @@ s8-safety-probes.ps1 @@ action = 'ReadRaw'; method = 'GET'; path = $Path @@ action = 'ReadRaw'; method = 'GET'; path = 'wrong-path'
W20 @@ s8-safety-probes.ps1 @@ return @{ status = $answer.status; bytes = $answer.bytes } @@ return @{ status = $answer.status; bytes = [byte[]]@(123,125) }
W21 @@ s8-safety-probes.ps1 @@ action = 'ProbeList'; method = 'GET'; path = $Path @@ action = 'ProbeList'; method = 'GET'; path = 'wrong-path'
W22 @@ s8-safety-probes.ps1 @@ action = 'ProbePut'; method = 'PUT'; id = $Id @@ action = 'ProbePut'; method = 'PUT'; id = 'wrong-id'
W23 @@ s8-safety-probes.ps1 @@ $null = & $Persist $Record @@ $null = & $Persist @{ fixture = 'wrong' }
W24 @@ s8-safety-probes.ps1 @@ action = 'ProbeCreation'; id = $Id @@ action = 'ProbeCreation'; id = 'wrong-id'
W25 @@ s8-safety-probes.ps1 @@ errorCode = $answer.errorCode; operation = $answer.operation @@ errorCode = $answer.errorCode; operation = $null
S01 @@ s8-safety-probes.ps1 @@ $script:VLiteS8SafetyProbeSchema = 'vlite.s8-safety-probe/4' @@ $script:VLiteS8SafetyProbeSchema = 'vlite.s8-safety-probe/3'
C01 @@ s8-safety-probes.ps1 @@ $record['skipped'] = $script:VLiteS8SafetyProbeNoCreation @@ $record['skipped'] = $null
C02 @@ s8-safety-probes.ps1 @@ -not (Test-VLiteS8SafetyProbeSame $creation['operationId'] $Target.operationId) -or @@ $false -or
C03 @@ s8-safety-probes.ps1 @@ -not (Test-VLiteS8SafetyProbeSame $creation['planSha256'] $Target.planSha256) -or @@ $false -or
C04 @@ s8-safety-probes.ps1 @@ -not (Test-VLiteS8SafetyProbeSame $creation['bodySha256'] $Target.bodySha256)) { throw 's8_probe_refused: creation' } @@ $false) { throw 's8_probe_refused: creation' }
C05 @@ s8-safety-probes.ps1 @@ if ($null -eq $creation) { @@ if ($false) {
C06 @@ s8-safety-probes.ps1 @@ if ($creation -isnot [Collections.IDictionary] -or @@ if (
O01 @@ s8-safety-probes.ps1 @@ if ($value -isnot [string] -or -not [string]::Equals($value, [string]$Target.tagsExpected[$name], [StringComparison]::Ordinal)) { return $false } @@ <nothing>
O02 @@ s8-safety-probes.ps1 @@ if ($value -isnot [string] -or -not [string]::Equals($value, [string]$Target[$field], [StringComparison]::Ordinal)) { return $false } @@ <nothing>
O03 @@ s8-safety-probes.ps1 @@ if ($principal -isnot [string] -or -not [string]::Equals($principal, $Target.principalId, [StringComparison]::Ordinal) -or @@ if ($false -or
O04 @@ s8-safety-probes.ps1 @@ $role -isnot [string] -or -not [string]::Equals($role, $Target.roleDefinitionId, [StringComparison]::OrdinalIgnoreCase) -or @@ $false -or
O05 @@ s8-safety-probes.ps1 @@ $scope -isnot [string] -or -not [string]::Equals($scope, $Target.scope, [StringComparison]::OrdinalIgnoreCase)) { return $false } @@ $false) { return $false }
O06 @@ s8-safety-probes.ps1 @@ if ([string]::Equals([string]$key, $Name, [StringComparison]::OrdinalIgnoreCase)) { return $Tags[$key] } @@ if ([string]::Equals([string]$key, $Name, [StringComparison]::Ordinal)) { return $Tags[$key] }
O07 @@ s8-safety-probes.ps1 @@ foreach ($key in @($latest.tagsExpected.Keys)) { $tagsExpected[[string]$key] = $latest.tagsExpected[$key] } @@ <nothing>
O08 @@ s8-safety-probes.ps1 @@ $principalId = $latest.principalId; $clientId = $latest.clientId @@ $principalId = $latest.principalId; $clientId = $latest.principalId
O09 @@ s8-safety-probes.ps1 @@ $roleDefinitionId = $latest.roleDefinitionId; $scope = $latest.scope @@ $roleDefinitionId = $latest.roleDefinitionId; $scope = $Plan.runId
O10 @@ s8-safety-probes.ps1 @@ if ($Target[$field] -isnot [string] -or $Target[$field] -cnotmatch $script:VLiteS8GuidPattern) { return $false } @@ <nothing>
O11 @@ s8-safety-probes.ps1 @@ } elseif ($null -ne $Target[$field]) { return $false } @@ }
O12 @@ s8-safety-probes.ps1 @@ if ($null -ne $Target['tagsExpected']) { return $false } @@ <nothing>
O13 @@ s8-safety-probes.ps1 @@ if ($Target['tagsExpected'] -isnot [Collections.IDictionary]) { return $false } @@ <nothing>
O14 @@ s8-safety-probes.ps1 @@ foreach ($key in @($Target['tagsExpected'].Keys)) { if ($key -isnot [string] -or $Target['tagsExpected'][$key] -isnot [string]) { return $false } } @@ <nothing>
O15 @@ s8-safety-probes.ps1 @@ if ($Target[$field] -isnot [string] -or $Target[$field].Length -eq 0) { return $false } @@ <nothing>
F01 @@ s8-safety-probes.ps1 @@ try { $answer = & $Seams.ArmProbePut $Target.id $Target.operationId $header[0] $header[1] } catch { $failure = $_ } @@ $answer = & $Seams.ArmProbePut $Target.id $Target.operationId $header[0] $header[1]
F02 @@ s8-safety-probes.ps1 @@ if ($null -ne $failure) { throw $failure } @@ <nothing>
F03 @@ s8-safety-probes.ps1 @@ if ($null -ne $failure) { $record['error'] = $failure.Exception.Message } @@ <nothing>
F04 @@ s8-safety-probes.ps1 @@ $unknown = $null -ne $failure -or $null -eq $status -or $status -ge 500 @@ $unknown = $null -ne $failure -or $null -eq $status
F05 @@ s8-safety-probes.ps1 @@ $record['unknownOutcome'] = ($unknown -or -not $settled) @@ $record['unknownOutcome'] = $unknown
F06 @@ s8-safety-probes.ps1 @@ if ($unknown -or -not $settled) { throw $script:VLiteS8SafetyProbeUnknown } @@ <nothing>
F07 @@ s8-safety-probes.ps1 @@ elseif ($null -ne $failure -or $null -eq $status) { $outcome = 'inconclusive' } @@ <nothing>
G02 @@ s8-safety-probes.ps1 @@ $settled = Test-VLiteS8SafetyProbeSame $operation['outcome'] 'Succeeded' @@ $settled = $true
G03 @@ s8-safety-probes.ps1 @@ if ($operation['kind'] -is [string]) { $record['operationKind'] = $operation['kind'] } @@ <nothing>
G04 @@ s8-safety-probes.ps1 @@ if ($operation['outcome'] -is [string]) { $record['operationOutcome'] = $operation['outcome'] } @@ <nothing>
G05 @@ s8-safety-probes.ps1 @@ if ($operation['error'] -is [string]) { $record['operationError'] = $operation['error'] } @@ <nothing>
G06 @@ s8-safety-probes.ps1 @@ $operation = $answer['operation'] @@ $operation = $null
G07 @@ s8-safety-probes.ps1 @@ if ($operation -is [Collections.IDictionary]) { @@ if ($true) {
G08 @@ s8-safety-probes.ps1 @@     $settled = $true @@     $settled = $false
G09 @@ s8-safety-probes.ps1 @@         $settled = $false @@         $settled = $true
E01 @@ s8-safety-probes.ps1 @@ $C4['scans'] -lt 1 -or @@ $false -or
E02 @@ s8-safety-probes.ps1 @@ $C4['codes'] -isnot [array] -or @($C4['codes']).Count -ne 0 @@ $false
E03 @@ s8-safety-probes.ps1 @@ -not [string]::Equals([string]$C4['result'], 'CANDIDATE', [StringComparison]::Ordinal) @@ $false
E04 @@ s8-safety-probes.ps1 @@ } else { throw 's8_probe_refused: eligibility' } @@ } else { $stop = 'checkpoint' }
E05 @@ s8-safety-probes.ps1 @@ $Plan.runId -cnotmatch '\A[0-9a-f]{12}\z' -or @@ $false -or
E06 @@ s8-safety-probes.ps1 @@ if (-not [string]::Equals($state.binding, $binding, [StringComparison]::Ordinal)) { return $null } @@ <nothing>
E07 @@ s8-safety-probes.ps1 @@ -not [string]::Equals((Get-VLiteS8SortedKeys $Eligibility), 'nonce,planSha256,runId,schema,stop', [StringComparison]::Ordinal) -or @@ $false -or
E08 @@ s8-safety-probes.ps1 @@ if ($null -eq $state -or $state.claimed -or $Plan -isnot @@ if ($null -eq $state -or $Plan -isnot
E09 @@ s8-safety-probes.ps1 @@ $state.claimed = $true @@ $null = $state
E10 @@ s8-safety-probes.ps1 @@ } finally { Revoke-VLiteS8ProbeEligibility $Eligibility } @@ } finally { }
E11 @@ s8-safety-probes.ps1 @@ -not [string]::Equals([string]$Eligibility['runId'], [string]$Plan.runId, [StringComparison]::Ordinal) -or @@ $false -or
E12 @@ s8-safety-probes.ps1 @@ -not [string]::Equals([string]$Eligibility['planSha256'], [string]$Plan.planSha256, [StringComparison]::Ordinal)) { @@ $false) {
E13 @@ s8-safety-probes.ps1 @@ if ($null -eq $claim -or -not $claim.claimed) { throw 's8_probe_refused: eligibility' } @@ <nothing>
E14 @@ s8-safety-probes.ps1 @@ if ($null -eq (Get-VLiteS8ProbeEligibilityState -Eligibility $Eligibility)) { throw 's8_probe_refused: eligibility' } @@ <nothing>
E15 @@ s8-safety-probes.ps1 @@ try { $random.GetBytes($bytes) } finally { $random.Dispose() } @@ try { $null = $bytes } finally { $random.Dispose() }
E16 @@ s8-safety-probes.ps1 @@ $script:VLiteS8ProbeEligibilities[$nonce] = @{ binding = ($Plan.runId + '|' + $Plan.planSha256 + '|' + $stop); claimed = $false } @@ <nothing>
E17 @@ s8-safety-probes.ps1 @@ $stop = 'foundation' @@ $stop = 'checkpoint'
E18 @@ s8-safety-probes.ps1 @@ $Plan.planSha256 -cnotmatch '\A[0-9a-f]{64}\z') @@ $false)
E19 @@ s8-safety-probes.ps1 @@ -not ($C4['scans'] -is [int] -or $C4['scans'] -is [long]) -or @@ $false -or
G10 @@ s8-safety-probes.ps1 @@ $null = & $Seams.TargetGate ([ordered]@{ index = $index; type = $target.type; id = $target.id }) @@ $null = $index
G11 @@ s8-safety-probes.ps1 @@ index = $index; type = $target.type; id = $target.id @@ index = 1; type = $target.type; id = $target.id
G12 @@ s8-safety-probes.ps1 @@ if ($Seams -isnot [Collections.IDictionary] -or $Seams['TargetGate'] -isnot [scriptblock]) { throw 's8_probe_refused: seams' } @@ <nothing>
G13 @@ s8-safety-probes.ps1 @@ $null -eq $Persist -or $null -eq $TargetGate) @@ $null -eq $Persist)
G14 @@ s8-safety-probes.ps1 @@ TargetGate = { param($Target) $null = & $TargetGate $Target }.GetNewClosure() @@ TargetGate = { param($Target) }.GetNewClosure()
G15 @@ s8-safety-probes.ps1 @@ $null = & $Seams.TargetGate ( @@ & $Seams.TargetGate (
G16 @@ s8-safety-probes.ps1 @@             $index++ @@             $null = $index
Q01 @@ s8-safety-probes.ps1 @@ foreach ($target in $ordered) { @@ foreach ($target in $targets) {
Q02 @@ s8-safety-probes.ps1 @@ $script:VLiteS8SafetyProbeLast = 'Microsoft.Authorization/roleAssignments' @@ $script:VLiteS8SafetyProbeLast = 'Microsoft.App/jobs'
Q03 @@ s8-safety-probes.ps1 @@ @(foreach ($target in $targets) { if ([string]::Equals($target.type, $script:VLiteS8SafetyProbeLast, [StringComparison]::Ordinal)) { $target } }) @@ @()
N01 @@ s8-safety-probes.ps1 @@ } catch { Revoke-VLiteS8ProbeEligibility $Eligibility; throw } @@ } catch { throw }
N02 @@ s8-safety-probes.ps1 @@ } catch { Revoke-VLiteS8ProbeEligibility $Eligibility; throw } @@ } catch { Revoke-VLiteS8ProbeEligibility $Eligibility }
N03 @@ s8-safety-probes.ps1 @@ if ($null -eq $claim -or -not $claim.claimed) { @@ if ($null -eq $claim) {
N04 @@ s8-safety-probes.ps1 @@ if ($null -eq $Target.createdAt -and $null -ne $State.systemData) { @@ if ($false) {
N05 @@ s8-safety-probes.ps1 @@ if ($null -eq $Target.createdAt -and $null -ne $State.systemData) { @@ if ($null -ne $State.systemData) {
N06 @@ s8-safety-probes.ps1 @@ try { $modified = ConvertTo-VLiteS8OwnershipTime $data['lastModifiedAt'] } catch { return $false } @@ $modified = $State.createdAt
N07 @@ s8-safety-probes.ps1 @@ if (-not [string]::Equals($State.createdAt, $modified, [StringComparison]::Ordinal)) { return $false } @@ <nothing>
N08 @@ s8-safety-probes.ps1 @@ foreach ($pair in @(@('createdBy', 'lastModifiedBy'), @('createdByType', 'lastModifiedByType'))) { @@ foreach ($pair in @(,@('createdByType', 'lastModifiedByType'))) {
N09 @@ s8-safety-probes.ps1 @@ foreach ($pair in @(@('createdBy', 'lastModifiedBy'), @('createdByType', 'lastModifiedByType'))) { @@ foreach ($pair in @(,@('createdBy', 'lastModifiedBy'))) {
N10 @@ s8-safety-probes.ps1 @@ if ($data[$pair[0]] -isnot [string] -or $data[$pair[1]] -isnot [string] -or @@ if (
N11 @@ s8-safety-probes.ps1 @@ -not [string]::Equals($data[$pair[0]], $data[$pair[1]], [StringComparison]::Ordinal)) { return $false } @@ -not [string]::Equals($data[$pair[0]], $data[$pair[1]], [StringComparison]::OrdinalIgnoreCase)) { return $false }
N12 @@ s8-safety-probes.ps1 @@ $state.systemData = $document[$key] @@ $null = $document[$key]
M01 @@ s8-safety-probes.ps1 @@ if ([string]::Equals($Type, 'Microsoft.Storage/storageAccounts/blobServices/containers', [StringComparison]::Ordinal)) { $stamp = 'lastModifiedTime' } @@ $stamp = 'lastModifiedTime'
M02 @@ s8-safety-probes.ps1 @@ if ([string]::Equals($Type, 'Microsoft.Authorization/roleAssignments', [StringComparison]::Ordinal)) { $stamp = 'updatedOn' } @@ if ($null -eq $stamp) { $stamp = 'updatedOn' }
M03 @@ s8-safety-probes.ps1 @@ ($null -eq $resources[$key] -or ($resources[$key] -is [string] -and $resources[$key].Length -eq 0)) @@ $true
M04 @@ s8-safety-probes.ps1 @@ if ([Array]::IndexOf($script:VLiteS8SafetyProbeStorageTypes, $Type) -ge 0) { @@ if ($true) {
M05 @@ s8-safety-probes.ps1 @@ if ($null -ne $key) { $containers = @($template[$key]) } @@ if ($null -ne $key) { $containers = @($template[$key]) + @($template['initContainers']) }
M06 @@ s8-safety-probes.ps1 @@ { $resources.Remove($key) } @@ { $resources[$key] = $null }
M07 @@ s8-safety-probes.ps1 @@ $key = Get-VLiteS8SafetyProbeKey $properties $stamp @@ $key = @($properties.PSBase.Keys | Where-Object { [string]::Equals([string]$_, $stamp, [StringComparison]::OrdinalIgnoreCase) })[0]
M08 @@ s8-safety-probes.ps1 @@ if ($unknown -or -not $settled) { throw $script:VLiteS8SafetyProbeUnknown } @@ if ($unknown -or -not $settled -or $ignored) { throw $script:VLiteS8SafetyProbeUnknown }
M09 @@ s8-safety-probes.ps1 @@ elseif ($ignored) { $outcome = 'ignored' } @@ elseif ($ignored) { $outcome = 'inconclusive' }
M10 @@ s8-safety-probes.ps1 @@ if ($unknown -or -not $settled) { @@ if ($unknown) {
M11 @@ s8-safety-probes.ps1 @@ (Get-VLiteS8SafetyProbeComparable $Target.type $before.document), (Get-VLiteS8SafetyProbeComparable $Target.type $after.document) @@ (Get-VLiteS8SafetyProbeComparable '' $before.document), (Get-VLiteS8SafetyProbeComparable '' $after.document)
M12 @@ s8-safety-probes.ps1 @@ 'ignored' = 'no, ignored' @@ 'ignored' = 'no'
M13 @@ qualify-disposable-writer.ps1 @@ $parsed = [DateTimeOffset]::TryParseExact( @@ $parsed = $false -and [DateTimeOffset]::TryParseExact(
M14 @@ s8-safety-probes.ps1 @@ if ([string]::Equals($Type, 'Microsoft.Authorization/roleAssignments', [StringComparison]::Ordinal)) { $stamp = 'updatedOn' } @@ if ([string]::Equals($Type, 'Microsoft.Authorization/roleAssignments', [StringComparison]::Ordinal)) { $stamp = 'updatedOn'; $created = Get-VLiteS8SafetyProbeKey $properties 'createdOn'; if ($null -ne $created) { $properties.Remove($created) } }
M15 @@ s8-safety-probes.ps1 @@ ($null -eq $resources[$key] -or  @@ (
M16 @@ s8-safety-probes.ps1 @@  -or ($resources[$key] -is [string] -and $resources[$key].Length -eq 0)) @@ )
X01 @@ s8-safety-probes.ps1 @@ $record['changedPaths'] = $paths.paths @@ <nothing>
X02 @@ s8-safety-probes.ps1 @@ $record['changedPathsTruncated'] = $paths.truncated @@ <nothing>
X03 @@ s8-safety-probes.ps1 @@ $Paths.Add([ordered]@{ path = $Path; kind = 'changed' }) @@ $Paths.Add([ordered]@{ path = $Path; kind = 'changed'; before = (ConvertTo-VLiteS8Canonical $Before); after = (ConvertTo-VLiteS8Canonical $After) })
X04 @@ s8-safety-probes.ps1 @@ $Paths.Add([ordered]@{ path = $Path; kind = 'changed' }) @@ $Paths.Add([ordered]@{ path = $Path + '=' + (ConvertTo-VLiteS8Canonical $After); kind = 'changed' })
X05 @@ s8-safety-probes.ps1 @@ [Array]::Sort($keys, [StringComparer]::Ordinal) @@ <nothing>
X06 @@ s8-safety-probes.ps1 @@ [Array]::Sort($keys, [StringComparer]::Ordinal) @@ [Array]::Sort($keys, [StringComparer]::OrdinalIgnoreCase)
X07 @@ s8-safety-probes.ps1 @@ $keys = [string[]]@($byPath.Keys) @@ $keys = [string[]]@($byPath.Keys | Select-Object -First $script:VLiteS8SafetyProbePathLimit)
X08 @@ s8-safety-probes.ps1 @@ else { $Paths.Add([ordered]@{ path = $step; kind = 'removed' }) } @@ <nothing>
X09 @@ s8-safety-probes.ps1 @@ if (-not $beforeKeys.Contains($key)) { $Paths.Add([ordered]@{ path = $Path + (Get-VLiteS8SafetyProbePathStep $key); kind = 'added' }) } @@ <nothing>
X10 @@ s8-safety-probes.ps1 @@ if ($afterKeys.Contains($key)) { Add-VLiteS8SafetyProbeDifferences $Before[$key] $After[$key] $step $Paths } @@ if ($afterKeys.Contains($key)) { }
X11 @@ s8-safety-probes.ps1 @@ $beforeKeys = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal) @@ $beforeKeys = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
X12 @@ s8-safety-probes.ps1 @@ if ($Before -is [array] -and $After -is [array]) { @@ if ($false) {
X13 @@ s8-safety-probes.ps1 @@ for ($i = [int]$shared; $i -lt $Before.Count; $i++) { $Paths.Add([ordered]@{ path = $Path + '[' + $i.ToString([Globalization.CultureInfo]::InvariantCulture) + ']'; kind = 'removed' }) } @@ <nothing>
X14 @@ s8-safety-probes.ps1 @@ for ($i = [int]$shared; $i -lt $After.Count; $i++) { $Paths.Add([ordered]@{ path = $Path + '[' + $i.ToString([Globalization.CultureInfo]::InvariantCulture) + ']'; kind = 'added' }) } @@ <nothing>
X15 @@ s8-safety-probes.ps1 @@ if (-not [string]::Equals((ConvertTo-VLiteS8Canonical $Before), (ConvertTo-VLiteS8Canonical $After), [StringComparison]::Ordinal)) { @@ if ($false) {
X16 @@ s8-safety-probes.ps1 @@ $paths = Get-VLiteS8SafetyProbeChangedPaths $comparables[0] $comparables[1] @@ $paths = Get-VLiteS8SafetyProbeChangedPaths $comparables[1] $comparables[0]
X17 @@ s8-safety-probes.ps1 @@ if ($Name -cmatch '\A[A-Za-z_][A-Za-z0-9_]*\z') { return '.' + $Name } @@ return '.' + $Name
X18 @@ s8-safety-probes.ps1 @@ return '[' + (ConvertTo-VLiteS8JsonString $Name) + ']' @@ return '[' + $Name + ']'
X19 @@ s8-safety-probes.ps1 @@ if ($truncated) { $entries = $entries[0..($script:VLiteS8SafetyProbePathLimit - 1)] } @@ <nothing>
X20 @@ s8-safety-probes.ps1 @@ $truncated = $entries.Count -gt $script:VLiteS8SafetyProbePathLimit @@ $truncated = $entries.Count -ge $script:VLiteS8SafetyProbePathLimit
X21 @@ s8-safety-probes.ps1 @@ $script:VLiteS8SafetyProbePathLimit = 1024 @@ $script:VLiteS8SafetyProbePathLimit = 64
X22 @@ s8-safety-probes.ps1 @@ changes = [string[]]@(); changedPaths = $null @@ changes = [string[]]@(); changedPaths = @()
X23 @@ s8-safety-probes.ps1 @@ $script:VLiteS8SafetyProbeStorageTypes = @('Microsoft.App/containerApps', 'Microsoft.App/jobs') @@ $script:VLiteS8SafetyProbeStorageTypes = @('Microsoft.App/jobs')
X24 @@ s8-safety-probes.ps1 @@ ($resources[$key] -is [string] -and $resources[$key].Length -eq 0) @@ ($resources[$key] -is [string])
X25 @@ s8-safety-probes.ps1 @@ $script:VLiteS8SafetyProbeStorageTypes = @('Microsoft.App/containerApps', 'Microsoft.App/jobs') @@ $script:VLiteS8SafetyProbeStorageTypes = @('Microsoft.App/containerApps')
L01 @@ s8-arm-transport.ps1 @@ if ($Response.Headers['Azure-AsyncOperation']) { $url = [string]$Response.Headers['Azure-AsyncOperation']; $kind = 'AzureAsyncOperation' } @@ if ($false) { $url = [string]$Response.Headers['Azure-AsyncOperation']; $kind = 'AzureAsyncOperation' }
L02 @@ s8-arm-transport.ps1 @@ try { $outcome = Wait-VLiteS8ArmOperation $State $url $kind $Response.Headers } @@ try { $outcome = Wait-VLiteS8ArmOperation $State $url $kind @{} }
'@
    $changes = @(foreach ($line in ($table -split "`r?`n")) { if ($line.Trim()) { ,($line -split ' @@ ') } })
    foreach ($change in $changes) { if ($change.Count -ne 4) { throw "Malformed mutant line: $($change -join ' @@ ')" } }
    if ([string]::IsNullOrWhiteSpace($Scratch)) { throw '-Mutants needs -Scratch: a directory outside the checkout' }
    $root = [IO.Path]::GetFullPath($Scratch)
    $repo = $script:VLiteS8Repo.TrimEnd('\') + '\'
    if (($root.TrimEnd('\') + '\').StartsWith($repo, [StringComparison]::OrdinalIgnoreCase)) { throw '-Scratch must be outside the checkout' }
    $doc = 'docs\projects\feature-aca-ha\design-tenant-provisioning\dd009-s8-safety.md'
    # From -File, "T01,T02" arrives as one string.
    $MutantIds = @($MutantIds | ForEach-Object { $_ -split ',' } | Where-Object { $_ })
    $unknownIds = @($MutantIds | Where-Object { $_ -cnotin (@('S00') + @($changes | ForEach-Object { $_[0] })) })
    if ($unknownIds.Count -gt 0) { throw "Unknown mutant IDs: $($unknownIds -join ',')" }
    # The checkout's files, which every mutant leaves byte for byte as they were.
    $sources = @(Get-ChildItem -LiteralPath $PSScriptRoot -Filter '*.ps1' | ForEach-Object { $_.FullName }) + @(Join-Path $script:VLiteS8Repo $doc)
    $hashes = @{}
    foreach ($source in $sources) { $hashes[$source] = Get-VLiteS8Sha256 ([IO.File]::ReadAllBytes($source)) }
    $null = [IO.Directory]::CreateDirectory($root)
    $shell = (Get-Process -Id $PID).Path
    $wrong = [Collections.Generic.List[string]]::new()
    foreach ($change in ((,@('S00', 's8-safety-probes.ps1', '', '')) + $changes)) {
        # -MutantIds runs a subset, so lanes can split the table; the default runs every mutant.
        if ($MutantIds.Count -gt 0 -and $change[0] -cnotin $MutantIds) { continue }
        $copy = Join-Path $root $change[0]
        $directory = Join-Path $copy 'deploy\azure-container-apps\ha'
        $null = [IO.Directory]::CreateDirectory($directory)
        Copy-Item -Path (Join-Path $PSScriptRoot '*.ps1') -Destination $directory
        $null = [IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName((Join-Path $copy $doc)))
        Copy-Item -LiteralPath (Join-Path $script:VLiteS8Repo $doc) -Destination (Join-Path $copy $doc)
        $path = Join-Path $directory $change[1]
        if ($change[1] -ceq 'dd009-s8-safety.md') { $path = Join-Path $copy $doc }
        $source = [IO.File]::ReadAllText($path)
        if ($change[0] -ceq 'S00') {
            $mutated = $source + "# Comment-only control.`r`n"
        } else {
            $count = [regex]::Matches($source, [regex]::Escape($change[2])).Count
            if ($count -ne 1) { throw "Mutant $($change[0]) must match exactly once, matched $($count): $($change[2])" }
            $replacement = $change[3]
            if ($replacement -ceq '<nothing>') { $replacement = '' }
            $mutated = $source.Replace($change[2], $replacement)
        }
        [IO.File]::WriteAllText($path, $mutated, [Text.UTF8Encoding]::new($false))
        $process = [Diagnostics.Process]::new()
        $process.StartInfo.FileName = $shell
        $process.StartInfo.Arguments = '-NoProfile -NonInteractive -ExecutionPolicy Bypass -File "' + (Join-Path $directory 's8-safety-probes.test.ps1') + '"'
        $process.StartInfo.UseShellExecute = $false
        $process.StartInfo.RedirectStandardOutput = $true
        $process.StartInfo.RedirectStandardError = $true
        $null = $process.Start()
        $stdout = $process.StandardOutput.ReadToEndAsync()
        $stderr = $process.StandardError.ReadToEndAsync()
        $process.WaitForExit()
        $output = $stdout.Result + $stderr.Result
        $exitCode = $process.ExitCode
        $process.Dispose()
        Remove-Item -LiteralPath $copy -Recurse -Force
        if ($change[0] -ceq 'S00') {
            if ($exitCode -eq 0) { Write-Output 'S00 SURVIVED (the comment-only control)' } else { $wrong.Add('S00 killed'); Write-Output "S00 KILLED: $output" }
            continue
        }
        $killer = @($output -split "`r?`n" | Where-Object { $_.StartsWith('FAIL ') } | Select-Object -First 1)
        if ($exitCode -ne 0 -and $output -notmatch 'ParserError|Unexpected token|Missing closing' -and $killer.Count -eq 1) {
            Write-Output "$($change[0]) KILLED by $($killer[0].Substring(5).Split([string[]]@(' : '), 2, [StringSplitOptions]::None)[0])"
        } else {
            $wrong.Add($change[0])
            Write-Output "$($change[0]) SURVIVED (exit $exitCode): $output"
        }
    }
    foreach ($source in $sources) {
        if ((Get-VLiteS8Sha256 ([IO.File]::ReadAllBytes($source))) -cne $hashes[$source]) { $wrong.Add("changed $source") }
    }
    if ($wrong.Count) { Write-Output "s8-safety-probes mutants: wrong: $($wrong -join ', ')"; exit 1 }
    Exit-VLiteS8AzGuard $azGuard
    Write-Output 's8-safety-probes mutants: every mutant killed, the control survived, the checkout unchanged'
}
