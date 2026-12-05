#Requires -Version 5.1
<#
Offline suite for s8-safety-probes.ps1 (rehearsal slice R1): its four functions against a fake ARM written here, through
the module's seams only. Nothing here builds a sender, asks for a token or reaches the network. Synthetic IDs only.
-Mutants then runs the mutant table at the end, each mutant in its own copy under -Scratch (outside the checkout), with
the shell that runs this suite; -MutantIds runs a subset.
#>
param([switch]$Mutants, [string[]]$MutantIds = @(), [string]$Scratch = '')
$ErrorActionPreference = 'Stop'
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
$script:Stop = 's8_probe_stop: a safety probe changed a run-owned resource beyond systemData and etag; the run stops, with its record written'
$script:JobNote = 'Microsoft.App/jobs has no revisions: its execution count is recorded instead'
$script:Unverified = 'unverified (offline)'
$script:Role = 'Microsoft.Authorization/roleAssignments'
$script:App = 'Microsoft.App/containerApps'
$script:Job = 'Microsoft.App/jobs'
$script:Identity = 'Microsoft.ManagedIdentity/userAssignedIdentities'
$script:BlobContainer = 'Microsoft.Storage/storageAccounts/blobServices/containers'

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
    $markers = Get-Markers $Record
    return [ordered]@{ type = $Record.resourceType; id = $Record.resourceId; operationId = $markers[0]; planSha256 = $markers[1]
        bodySha256 = $markers[2]; createdAt = $Record.createdAt }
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
function Get-IdenticalBody($Document) {
    # The oracle: the readback less its top-level id, name, type, etag and systemData and its properties.provisioningState,
    # each spelled exactly so, and nothing else, in canonical form.
    $copy = ConvertFrom-VLiteS8Json (ConvertTo-VLiteS8Canonical $Document)
    foreach ($key in @($copy.PSBase.Keys)) { if ($key -cin @('id', 'name', 'type', 'etag', 'systemData')) { $copy.Remove($key) } }
    foreach ($key in @($copy.PSBase.Keys)) {
        if ($key -ceq 'properties' -and $copy[$key] -is [Collections.IDictionary]) {
            $inner = $copy[$key]
            foreach ($name in @($inner.PSBase.Keys)) { if ($name -ceq 'provisioningState') { $inner.Remove($name) } }
        }
    }
    return (ConvertTo-VLiteS8Canonical $copy)
}

# The fake ARM: one resource per probed type, its revisions (an app) or executions (a job), and every seam call in
# order. A PUT is honoured (412) when the provider enforces that header: If-None-Match exactly *, or an If-Match
# that is not the resource's ETag. Otherwise it takes effect: the body becomes the resource, which keeps its
# provisioning state, and systemData's lastModified fields and the ETag are stamped where the type has them. Effect
# adds a change after the PUT took effect (with EffectAlways, whatever the answer); Reject answers instead of taking
# effect; GetAnswers and ListAnswers script the n-th read (a string throws).
function New-Fake($Records) {
    $fake = @{ Items = [Collections.Generic.Dictionary[string, object]]::new([StringComparer]::OrdinalIgnoreCase)
        Calls = [Collections.Generic.List[object]]::new(); Served = [Collections.Generic.List[object]]::new()
        Persisted = [Collections.Generic.List[object]]::new(); Gets = 0; Lists = 0; Serial = 0; GetAnswers = @{}; ListAnswers = @{}
        HonourIfNoneMatch = $true; HonourIfMatch = $true; Reject = $null; PutStatus = 200; PutThrows = ''; PutAnswer = $null
        Answered = $null; Effect = $null; EffectAlways = $false }
    foreach ($record in @($Records)) {
        $item = @{ id = $record.resourceId; type = $record.resourceType; doc = (New-Document $record)
            revisions = [Collections.Generic.List[string]]::new(); executions = [Collections.Generic.List[string]]::new() }
        if ($item.type -ceq $script:App) {
            $item.revisions.Add($item.doc['name'] + '--r1a2b3c')
            $item.revisions.Add($item.doc['name'] + '--r4d5e6f')
        }
        if ($item.type -ceq $script:Job) { $item.executions.Add($item.doc['name'] + '-a1b2c3d') }
        $fake.Items[$item.id] = $item
    }
    $fake.Seams = @{
        ArmGet = { param($Path) Invoke-FakeGet $fake $Path }.GetNewClosure()
        ArmList = { param($Path) Invoke-FakeList $fake $Path }.GetNewClosure()
        ArmProbePut = { param($Id, $HeaderName, $HeaderValue, $BodyBytes) Invoke-FakePut $fake $Id $HeaderName $HeaderValue $BodyBytes }.GetNewClosure()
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
function Invoke-FakePut($Fake, [string]$Id, [string]$HeaderName, [string]$HeaderValue, $BodyBytes) {
    $item = $null
    if ($Fake.Items.ContainsKey($Id)) { $item = $Fake.Items[$Id] }
    # Whether the body sent is exactly the readback the probe read (the fake's current resource), less the six fields.
    $call = @{ seam = 'ArmProbePut'; text = "ArmProbePut $Id $($HeaderName): $HeaderValue"; id = $Id; body = $BodyBytes; identical = $false }
    if ($null -ne $item -and $BodyBytes -is [byte[]]) { $call.identical = (Get-Text $BodyBytes) -ceq (Get-IdenticalBody $item.doc) }
    $Fake.Calls.Add($call)
    $Fake.Answered = $null
    if ($Fake.PutThrows -ceq 'before') { throw 'fixture: the PUT had no answer' }
    # PutAnswer = @{ value = ... }: the seam answers that value, whatever it is, and nothing takes effect.
    if ($null -ne $Fake.PutAnswer) { return $Fake.PutAnswer.value }
    if ($null -eq $item) { throw "fake ARM: a PUT to $Id, which no probe targets" }
    $honoured = ($HeaderName -ceq 'If-None-Match' -and $HeaderValue -ceq '*' -and $Fake.HonourIfNoneMatch) -or
        ($HeaderName -ceq 'If-Match' -and $HeaderValue -cne [string]$item.doc['etag'] -and $Fake.HonourIfMatch)
    if ($Fake.EffectAlways) { $null = & $Fake.Effect $item $Fake }
    if ($honoured) {
        $Fake.Answered = @{ status = 412; bytes = (New-Bytes '{"error": {"code": "PreconditionFailed", "message": "fixture: precondition failed"}}')
            errorCode = 'PreconditionFailed' }
        return $Fake.Answered
    }
    if ($null -ne $Fake.Reject) {
        $Fake.Answered = @{ status = $Fake.Reject.status; bytes = (New-Bytes ('{"error": {"code": "' + $Fake.Reject.code + '"}}'))
            errorCode = $Fake.Reject.code }
        return $Fake.Answered
    }
    Update-FakeItem $Fake $item $BodyBytes
    if ($null -ne $Fake.Effect -and -not $Fake.EffectAlways) { $null = & $Fake.Effect $item $Fake }
    if ($Fake.PutThrows -ceq 'after') { throw 'fixture: the PUT took effect, then had no answer' }
    $Fake.Answered = @{ status = $Fake.PutStatus; bytes = (New-Bytes (ConvertTo-ArmJson $item.doc)); errorCode = $null }
    return $Fake.Answered
}
function Update-FakeItem($Fake, $Item, [byte[]]$Body) {
    $sent = ConvertFrom-VLiteS8Json (Get-Text $Body)
    $Fake.Serial++
    $old = $Item.doc
    $doc = [ordered]@{ id = $old['id']; name = $old['name']; type = $old['type'] }
    $sorted = ConvertTo-Sorted $sent
    foreach ($key in @($sorted.PSBase.Keys)) { $doc[$key] = $sorted[$key] }
    if ($old['properties'] -is [Collections.IDictionary] -and $old['properties'].Contains('provisioningState') -and
        $doc['properties'] -is [Collections.IDictionary]) { $doc['properties']['provisioningState'] = $old['properties']['provisioningState'] }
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

function New-Probe([string]$Type, [scriptblock]$Configure) {
    # A fresh fake holding the readback of this type's target, and the target.
    $record = Get-Record $script:TargetIds[[array]::IndexOf($script:Types, $Type)]
    $fake = New-Fake @($record)
    if ($Configure) { $null = & $Configure $fake }
    return @{ Fake = $fake; Target = (New-Target $record) }
}
$script:Ignore = { param($Fake) $Fake.HonourIfNoneMatch = $false; $Fake.HonourIfMatch = $false }
function Get-ListName([string]$Type) {
    if ($Type -ceq $script:App) { return 'revisions' }
    if ($Type -ceq $script:Job) { return 'executions' }
    return ''
}
function Assert-Calls($Probe, [string]$Kind, [string]$Label) {
    # The exact sequence: the readback before (with an app's revisions or a job's executions), the one PUT with the
    # kind's header, the same reads after it, then the record. Every path is the target's own, under the group.
    $target = $Probe.Target
    $read = @("ArmGet $($target.id)?api-version=$($script:Api[$target.type])")
    $list = Get-ListName $target.type
    if ($list) { $read += "ArmList $($target.id)/$($list)?api-version=2024-03-01" }
    $expected = @($read) + @("ArmProbePut $($target.id) $($script:Headers[$Kind])") + @($read) + @('Persist')
    $actual = @($Probe.Fake.Calls | ForEach-Object { $_.text })
    Assert (($actual -join ' | ') -ceq ($expected -join ' | ')) ($Label + ": the calls were $($actual -join ' | ')")
    foreach ($call in $Probe.Fake.Calls) {
        if ($call.path) {
            Assert ($call.path.StartsWith("$($script:VLiteS8Root)/providers/", [StringComparison]::Ordinal)) ($Label + ': a path outside the S8 resource group')
        }
    }
    $put = @($Probe.Fake.Calls | Where-Object { $_.seam -ceq 'ArmProbePut' })
    Assert ($put[0].identical) ($Label + ': the body sent is not the readback before it less exactly the six fields')
}
function Assert-NothingSent($Probe, [string]$Label) {
    Assert (@($Probe.Fake.Calls | Where-Object { $_.seam -cin @('ArmProbePut', 'Persist') }).Count -eq 0) ($Label + ': a PUT or a record despite the refusal')
}
function Assert-Record($Record, $Probe, [string]$Kind, [string]$Outcome, $Status, $ErrorCode, [string]$Changes, [string]$Label) {
    $keys = [string[]]@('schema', 'type', 'id', 'kind', 'headerName', 'headerValue', 'probeBodySha256', 'status', 'errorCode', 'answerSha256',
        'beforeSha256', 'afterStatus', 'afterSha256', 'latestRevisionNameBefore', 'latestRevisionNameAfter', 'revisionCountBefore',
        'revisionCountAfter', 'executionCountBefore', 'executionCountAfter', 'countNote', 'changes', 'outcome')
    [Array]::Sort($keys, [StringComparer]::Ordinal)
    Assert ((Get-VLiteS8SortedKeys $Record) -ceq ($keys -join ',')) ($Label + ': the record''s fields are ' + (Get-VLiteS8SortedKeys $Record))
    $target = $Probe.Target
    $fake = $Probe.Fake
    Assert ($Record['schema'] -ceq 'vlite.s8-safety-probe/1' -and $Record['type'] -ceq $target.type -and $Record['id'] -ceq $target.id -and
        $Record['kind'] -ceq $Kind -and ($Record['headerName'] + ': ' + $Record['headerValue']) -ceq $script:Headers[$Kind]) ($Label + ': the record names another probe')
    Assert ($Record['outcome'] -ceq $Outcome) ($Label + ": the outcome is '$($Record['outcome'])', not '$Outcome'")
    Assert ((ConvertTo-VLiteS8Canonical $Record['status']) -ceq (ConvertTo-VLiteS8Canonical $Status) -and
        (ConvertTo-VLiteS8Canonical $Record['errorCode']) -ceq (ConvertTo-VLiteS8Canonical $ErrorCode)) ($Label + ": the answer recorded is '$($Record['status']) $($Record['errorCode'])'")
    Assert ((@($Record['changes']) -join ',') -ceq $Changes) ($Label + ": the changes recorded are '$(@($Record['changes']) -join ',')', not '$Changes'")
    $put = @($fake.Calls | Where-Object { $_.seam -ceq 'ArmProbePut' })
    Assert ($put.Count -eq 1 -and $Record['probeBodySha256'] -ceq (Get-VLiteS8Sha256 $put[0].body)) ($Label + ': the record does not hash the body sent')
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
function Invoke-Stopped($Probe, [string]$Kind, [string]$Label) {
    # An effect: the pinned stop, after the one record was written, and nothing after it.
    $stop = Get-Message { Invoke-VLiteS8SafetyProbe $Probe.Target $Kind $Probe.Fake.Seams }
    Assert ($stop -ceq $script:Stop) ($Label + ": expected the pinned stop, got '$stop'")
    Assert ($Probe.Fake.Persisted.Count -eq 1) ($Label + ': the record was not written before the stop')
    Assert ($Probe.Fake.Calls[$Probe.Fake.Calls.Count - 1].seam -ceq 'Persist') ($Label + ': a call after the record')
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
}
Case 'body: each type''s readback less exactly the six fields, in canonical UTF-8' {
    foreach ($id in $script:TargetIds) {
        $record = Get-Record $id
        $document = New-Document $record
        $body = Get-VLiteS8SafetyProbeBody $record.resourceType (New-Bytes (ConvertTo-ArmJson $document))
        Assert ($body -is [byte[]] -and $body.Length -gt 2 -and $body[0] -eq 0x7B) "$($record.resourceType): the body is not UTF-8 bytes of one object, without a BOM"
        Assert ((Get-Text $body) -ceq (Get-IdenticalBody $document)) "$($record.resourceType): the body is $(Get-Text $body)"
    }
    # Two written out in full, so the suite's own derivation can't drift with the module's.
    $identity = Get-Record $script:Ids.identities['w0']
    $expected = '{"location":"westus2","properties":{"clientId":"1a2b3c4d-0000-4000-8000-000000000002","isolationScope":"None",' +
        '"principalId":"1a2b3c4d-0000-4000-8000-000000000001","tenantId":"c0ffee00-0000-4000-8000-00000000c0de"},"tags":{' +
        '"vliteMeasurement":"0123456789ab","vliteMeasurementBody":"' + $identity.desiredBodySha256 + '","vliteMeasurementExpires":"2026-12-05T10:00:00Z",' +
        '"vliteMeasurementOperation":"create-id-w0","vliteMeasurementOwner":"ha-harness","vliteMeasurementPlan":"' + $script:PlanSha + '"}}'
    $text = Get-Text (Get-VLiteS8SafetyProbeBody $script:Identity (New-Bytes (ConvertTo-ArmJson (New-Document $identity))))
    Assert ($text -ceq $expected) "the identity's body is $text"
    $container = Get-Record $script:Ids.containers['s8-data']
    $expected = '{"properties":{"defaultEncryptionScope":"$account-encryption-key","deleted":false,"denyEncryptionScopeOverride":false,' +
        '"hasImmutabilityPolicy":false,"hasLegalHold":false,"lastModifiedTime":"2026-12-04T10:00:40.0000000Z","leaseState":"Available",' +
        '"leaseStatus":"Unlocked","metadata":{"vliteMeasurementBody":"' + $container.desiredBodySha256 + '","vliteMeasurementOperation":"create-s8-data",' +
        '"vliteMeasurementPlan":"' + $script:PlanSha + '"},"publicAccess":"None","remainingRetentionDays":0}}'
    $text = Get-Text (Get-VLiteS8SafetyProbeBody $script:BlobContainer (New-Bytes (ConvertTo-ArmJson (New-Document $container))))
    Assert ($text -ceq $expected) "the container's body is $text"
}

Case 'body: only those six spellings drop, and only where they are' {
    $document = [ordered]@{ ID = 'kept: spelled otherwise'; Name = 'kept'; Etag = 'kept'; SystemData = [ordered]@{ createdAt = 'kept' }
        type = $script:Identity; provisioningState = 'kept: not under properties'
        properties = [ordered]@{ ProvisioningState = 'kept: spelled otherwise'; id = 'kept: nested'; name = 'kept'; type = 'kept'; etag = 'kept'
            systemData = 'kept'; configuration = [ordered]@{ provisioningState = 'kept: nested deeper' }; numbers = @(0, -1, 0.5, 100, 2147483648)
            flags = @($true, $false, $null); empty = [ordered]@{}; none = @(); text = "caf$([char]0xE9) line$([char]0x2028)end ""quoted"" back\slash" }
        tags = [ordered]@{} }
    $expected = '{"Etag":"kept","ID":"kept: spelled otherwise","Name":"kept","SystemData":{"createdAt":"kept"},"properties":{' +
        '"ProvisioningState":"kept: spelled otherwise","configuration":{"provisioningState":"kept: nested deeper"},"empty":{},"etag":"kept",' +
        '"flags":[true,false,null],"id":"kept: nested","name":"kept","none":[],"numbers":[0,-1,0.5,100,2147483648],"systemData":"kept",' +
        '"text":"caf' + [char]0xE9 + ' line\u2028end \"quoted\" back\\slash","type":"kept"},"provisioningState":"kept: not under properties","tags":{}}'
    $text = Get-Text (Get-VLiteS8SafetyProbeBody $script:Identity (New-Bytes (ConvertTo-ArmJson $document)))
    Assert ($text -ceq $expected) "the body is $text"
    # properties that are no object keep what they are.
    $document = [ordered]@{ id = 'x'; type = $script:Identity; properties = 'text, not an object' }
    $text = Get-Text (Get-VLiteS8SafetyProbeBody $script:Identity (New-Bytes (ConvertTo-ArmJson $document)))
    Assert ($text -ceq '{"properties":"text, not an object"}') "a text properties became $text"
    # JSON whitespace before the object, and the type in another case, read the same.
    $record = Get-Record $script:Ids.identities['w0']
    $json = ConvertTo-ArmJson (New-Document $record)
    $spaced = " `r`n`t" + $json.Replace("""$($script:Identity)""", """$($script:Identity.ToLowerInvariant())""")
    $text = Get-Text (Get-VLiteS8SafetyProbeBody $script:Identity (New-Bytes $spaced))
    Assert ($text -ceq (Get-IdenticalBody (New-Document $record))) "a spaced, lowercase-typed readback became $text"
}

Case 'body: a readback''s secrets stay as read back, never invented' {
    foreach ($id in @($script:Ids.apps['w0'], $script:Ids.job)) {
        $record = Get-Record $id
        $body = ConvertFrom-VLiteS8Json (Get-Text (Get-VLiteS8SafetyProbeBody $record.resourceType (New-Bytes (ConvertTo-ArmJson (New-Document $record)))))
        $secrets = ConvertTo-VLiteS8Canonical $body.properties.configuration.secrets
        Assert ($secrets -ceq '[{"name":"archive-target-g1"},{"name":"control-target-g1"}]') "$($record.resourceType): the secrets are $secrets"
    }
    $document = New-Document (Get-Record $script:Ids.apps['w0'])
    $document['properties']['configuration'].Remove('secrets')
    $body = ConvertFrom-VLiteS8Json (Get-Text (Get-VLiteS8SafetyProbeBody $script:App (New-Bytes (ConvertTo-ArmJson $document))))
    Assert (-not $body.properties.configuration.ContainsKey('secrets')) 'secrets the readback lacked were invented'
}

Case 'body: refuses bytes that are not one strict UTF-8 JSON object of its own type' {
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
    foreach ($case in $cases) { Refuses { Get-VLiteS8SafetyProbeBody $case[2] $case[1] } 'body' $case[0] }
}

function Get-Outcome([string]$Type, [string]$Outcome) {
    # A role assignment's answer is recorded as it is; only a change outranks it.
    if ($Type -ceq $script:Role -and $Outcome -cne 'not honoured with effect') { return 'answer' }
    return $Outcome
}
function Get-AppName([string]$Suffix) { return 'vha-s8-0123456789ab-w0' + $Suffix }

Case 'probe: every type, both kinds, honoured (412): one PUT of the readback, recorded, nothing changed' {
    foreach ($type in $script:Types) {
        foreach ($kind in @('IfNoneMatch', 'IfMatch')) {
            $label = "$type $kind"
            $probe = New-Probe $type
            $record = Invoke-VLiteS8SafetyProbe $probe.Target $kind $probe.Fake.Seams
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

Case 'probe: a 2xx that changed nothing beyond systemData and etag is not honoured' {
    foreach ($type in $script:Types) {
        foreach ($kind in @('IfNoneMatch', 'IfMatch')) {
            $label = "$type $kind"
            $probe = New-Probe $type $script:Ignore
            $record = Invoke-VLiteS8SafetyProbe $probe.Target $kind $probe.Fake.Seams
            Assert-Calls $probe $kind $label
            Assert-Record $record $probe $kind (Get-Outcome $type 'not honoured') 200 $null '' $label
            Assert ($record['beforeSha256'] -cne $record['afterSha256']) ($label + ': the readback after is not the one read after the PUT')
        }
    }
    foreach ($status in @(201, 202, 204, 299)) {
        foreach ($type in @($script:Identity, $script:Role)) {
            $probe = New-Probe $type { param($Fake) $Fake.HonourIfNoneMatch = $false; $Fake.HonourIfMatch = $false; $Fake.PutStatus = $status }
            $record = Invoke-VLiteS8SafetyProbe $probe.Target 'IfMatch' $probe.Fake.Seams
            Assert-Record $record $probe 'IfMatch' (Get-Outcome $type 'not honoured') $status $null '' "$type HTTP $status"
        }
    }
}

Case 'probe: any other answer is inconclusive, recorded as it is' {
    foreach ($answer in @(@(400, 'InvalidRequestContent'), @(404, 'ResourceNotFound'), @(409, 'Conflict'), @(411, 'LengthRequired'),
        @(413, 'RequestEntityTooLarge'), @(429, 'TooManyRequests'), @(500, 'InternalServerError'), @(199, 'Informational'),
        @(300, 'MultipleChoices'), @(304, 'NotModified'))) {
        foreach ($type in @($script:Identity, $script:Role)) {
            $probe = New-Probe $type { param($Fake) $Fake.HonourIfNoneMatch = $false; $Fake.HonourIfMatch = $false; $Fake.Reject = @{ status = $answer[0]; code = $answer[1] } }
            $record = Invoke-VLiteS8SafetyProbe $probe.Target 'IfNoneMatch' $probe.Fake.Seams
            Assert-Calls $probe 'IfNoneMatch' "$type HTTP $($answer[0])"
            Assert-Record $record $probe 'IfNoneMatch' (Get-Outcome $type 'inconclusive') $answer[0] $answer[1] '' "$type HTTP $($answer[0])"
        }
    }
}

Case 'probe: no answer is inconclusive, and the readback after decides' {
    foreach ($type in @($script:Identity, $script:Role, $script:App)) {
        $probe = New-Probe $type { param($Fake) $Fake.PutThrows = 'before' }
        $record = Invoke-VLiteS8SafetyProbe $probe.Target 'IfNoneMatch' $probe.Fake.Seams
        Assert-Calls $probe 'IfNoneMatch' "$type, a PUT with no answer"
        Assert-Record $record $probe 'IfNoneMatch' (Get-Outcome $type 'inconclusive') $null $null '' "$type, a PUT with no answer"
        $probe = New-Probe $type { param($Fake) $Fake.HonourIfNoneMatch = $false; $Fake.HonourIfMatch = $false; $Fake.PutThrows = 'after' }
        $record = Invoke-VLiteS8SafetyProbe $probe.Target 'IfMatch' $probe.Fake.Seams
        Assert-Record $record $probe 'IfMatch' (Get-Outcome $type 'inconclusive') $null $null '' "$type, a PUT that took effect with no answer"
        $probe = New-Probe $type { param($Fake) $Fake.HonourIfNoneMatch = $false; $Fake.HonourIfMatch = $false; $Fake.PutThrows = 'after'
            $Fake.Effect = { param($Item, $Fake) $Item.doc['properties']['vliteProbe'] = 'changed' } }
        $record = Invoke-Stopped $probe 'IfMatch' "$type, a PUT that changed it with no answer"
        Assert-Record $record $probe 'IfMatch' 'not honoured with effect' $null $null 'document' "$type, a PUT that changed it with no answer"
    }
    # An answer that is not one is no answer.
    foreach ($answer in @(@{ value = $null }, @{ value = 'HTTP 412' }, @{ value = @{ status = '412'; errorCode = 'PreconditionFailed' } },
        @{ value = @{ status = 412.0 } }, @{ value = @{ status = [long]412 } }, @{ value = @(@{ status = 412 }, @{ status = 200 }) })) {
        $probe = New-Probe $script:Identity { param($Fake) $Fake.PutAnswer = $answer }
        $record = Invoke-VLiteS8SafetyProbe $probe.Target 'IfNoneMatch' $probe.Fake.Seams
        Assert-Record $record $probe 'IfNoneMatch' 'inconclusive' $null $null '' ('the answer ' + (ConvertTo-VLiteS8Canonical $answer.value))
    }
}

Case 'probe: a change beyond systemData and etag is not honoured with effect: the record, then the stop' {
    $effects = @(
        @('Microsoft.ContainerRegistry/registries', { param($Item, $Fake) $Item.doc['properties']['adminUserEnabled'] = $true }),
        @($script:Identity, { param($Item, $Fake) $Item.doc['tags']['vliteProbe'] = 'changed' }),
        @('Microsoft.Storage/storageAccounts', { param($Item, $Fake) $Item.doc['properties']['accessTier'] = 'Cool' }),
        @($script:BlobContainer, { param($Item, $Fake) $Item.doc['properties']['lastModifiedTime'] = '2026-12-04T10:30:01.0000000Z' }),
        @($script:Role, { param($Item, $Fake) $Item.doc['properties']['updatedOn'] = '2026-12-04T10:30:01.1234567Z' }),
        @($script:App, { param($Item, $Fake) $Item.doc['properties']['template']['scale']['maxReplicas'] = 2 }),
        @($script:Job, { param($Item, $Fake) $Item.doc['properties']['configuration']['replicaTimeout'] = 600 }))
    foreach ($effect in $effects) {
        foreach ($kind in @('IfNoneMatch', 'IfMatch')) {
            $label = "$($effect[0]) $kind"
            $probe = New-Probe $effect[0] { param($Fake) $Fake.HonourIfNoneMatch = $false; $Fake.HonourIfMatch = $false; $Fake.Effect = $effect[1] }
            $record = Invoke-Stopped $probe $kind $label
            Assert-Calls $probe $kind $label
            Assert-Record $record $probe $kind 'not honoured with effect' 200 $null 'document' $label
        }
    }
    # A change outranks the answer: a 412 with a change is a change, for a role assignment too.
    foreach ($type in @($script:Identity, $script:Role)) {
        $probe = New-Probe $type { param($Fake) $Fake.EffectAlways = $true; $Fake.Effect = { param($Item, $Fake) $Item.doc['properties']['vliteProbe'] = 'changed' } }
        $record = Invoke-Stopped $probe 'IfMatch' "$type, honoured with a change"
        Assert-Record $record $probe 'IfMatch' 'not honoured with effect' 412 'PreconditionFailed' 'document' "$type, honoured with a change"
    }
}

Case 'probe: an app''s latestRevisionName and revision count, recorded and compared' {
    $probe = New-Probe $script:App { param($Fake) $Fake.HonourIfNoneMatch = $false; $Fake.HonourIfMatch = $false
        $Fake.Effect = { param($Item, $Fake) $Item.revisions.Add($Item.doc['name'] + '--r7f8a9b'); $Item.doc['properties']['latestRevisionName'] = $Item.doc['name'] + '--r7f8a9b' } }
    $record = Invoke-Stopped $probe 'IfNoneMatch' 'a new latest revision'
    Assert-Record $record $probe 'IfNoneMatch' 'not honoured with effect' 200 $null 'document,latestRevisionName,revisionCount' 'a new latest revision'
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

Case 'probe: the readback before must be the target''s own, or nothing is sent' {
    $w0 = Get-Record $script:Ids.identities['w0']
    function New-Answer($Document) { return @{ status = 200; bytes = (New-Bytes (ConvertTo-ArmJson $Document)) } }
    function Edit-Document([scriptblock]$Edit) { $document = New-Document $w0; $null = & $Edit $document; return $document }
    $cases = @(
        @('no answer', 'fixture: the GET had no answer'),
        @('a 404', @{ status = 404; bytes = (New-Bytes '{"error": {"code": "ResourceNotFound"}}') }),
        @('a 404 with its readback', @{ status = 404; bytes = (New-Bytes (ConvertTo-ArmJson (New-Document $w0))) }),
        @('a 500', @{ status = 500; bytes = (New-Bytes '{"error": {"code": "InternalServerError"}}') }),
        @('a status that is no number', @{ status = '200'; bytes = (New-Bytes (ConvertTo-ArmJson (New-Document $w0))) }),
        @('text, not bytes', @{ status = 200; bytes = (ConvertTo-ArmJson (New-Document $w0)) }),
        @('no JSON', @{ status = 200; bytes = (New-Bytes 'not json') }),
        @('another resource', (New-Answer (New-Document (Get-Record $script:Ids.identities['gw'])))),
        @('another type', (New-Answer (Edit-Document { param($d) $d['type'] = 'Microsoft.ContainerRegistry/registries' }))),
        @('another operation''s marker', (New-Answer (Edit-Document { param($d) $d['tags']['vliteMeasurementOperation'] = 'create-id-gw' }))),
        @('another plan''s marker', (New-Answer (Edit-Document { param($d) $d['tags']['vliteMeasurementPlan'] = (Get-TextHash 'fixture: another plan') }))),
        @('another body''s marker', (New-Answer (Edit-Document { param($d) $d['tags']['vliteMeasurementBody'] = (Get-TextHash 'fixture: another body') }))),
        @('no markers', (New-Answer (Edit-Document { param($d) $d.Remove('tags') }))),
        @('another incarnation', (New-Answer (Edit-Document { param($d) $d['systemData']['createdAt'] = '2026-12-04T10:30:01.0000000Z' }))),
        @('no systemData', (New-Answer (Edit-Document { param($d) $d.Remove('systemData') }))))
    foreach ($case in $cases) {
        $probe = New-Probe $script:Identity { param($Fake) $Fake.GetAnswers[1] = $case[1] }
        Refuses { Invoke-VLiteS8SafetyProbe $probe.Target 'IfNoneMatch' $probe.Fake.Seams } 'readback' $case[0]
        Assert-NothingSent $probe $case[0]
    }
    # The other marker carriers: a container's metadata and a role assignment's description.
    $container = New-Document (Get-Record $script:Ids.containers['s8-data'])
    $container['properties']['metadata']['vliteMeasurementOperation'] = 'create-s8-control'
    $role = New-Document (Get-Record $script:FirstGrant.id)
    $role['properties']['description'] = $role['properties']['description'].Replace('operation=grant-', 'operation=grant-x')
    foreach ($case in @(@($script:BlobContainer, $container), @($script:Role, $role))) {
        $probe = New-Probe $case[0] { param($Fake) $Fake.GetAnswers[1] = (New-Answer $case[1]) }
        Refuses { Invoke-VLiteS8SafetyProbe $probe.Target 'IfMatch' $probe.Fake.Seams } 'readback' "$($case[0]) with another operation's marker"
        Assert-NothingSent $probe $case[0]
    }
    # An app's revisions and a job's executions are part of its readback.
    foreach ($case in @(@($script:App, 'no list', 'fixture: the list had no answer'), @($script:Job, 'no list', 'fixture: the list had no answer'),
        @($script:App, 'an item that is no object', @('not an object')), @($script:Job, 'an item without its name', @([ordered]@{ id = 'x' })))) {
        $probe = New-Probe $case[0] { param($Fake) $Fake.ListAnswers[1] = $case[2] }
        Refuses { Invoke-VLiteS8SafetyProbe $probe.Target 'IfNoneMatch' $probe.Fake.Seams } 'readback' "$($case[0]): $($case[1])"
        Assert-NothingSent $probe "$($case[0]): $($case[1])"
    }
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

Case 'probe: refuses a kind, target or seams that are not one, before any call' {
    $probe = New-Probe $script:Identity
    foreach ($kind in @('ifNoneMatch', 'IfNone', 'If-None-Match', 'IFMATCH', '', $null)) {
        Refuses { Invoke-VLiteS8SafetyProbe $probe.Target $kind $probe.Fake.Seams } 'kind' "kind '$kind'"
    }
    $step = @($script:Plan.resources | Where-Object { $null -ne $_.step })[0]
    $original = @($script:VLiteS8Originals | Where-Object { $_.type -ceq $script:App })[0]
    $outside = '/subscriptions/00000000-0000-4000-8000-000000000000/resourceGroups/vlite-ha-test-20261126/providers/Microsoft.ManagedIdentity/userAssignedIdentities/vha-s8-0123456789ab-id-w0'
    $variants = @(@{ type = 'Microsoft.App/managedEnvironments' }, @{ type = 'Microsoft.ContainerRegistry/registries' }, @{ id = $outside },
        @{ id = $script:Ids.identities['w0'].ToUpperInvariant() }, @{ type = $script:Job; id = $step.id }, @{ type = $script:App; id = $original.id },
        @{ operationId = 'create id-w0' }, @{ operationId = $null }, @{ planSha256 = 'ABC' }, @{ bodySha256 = (Get-TextHash 'x').ToUpperInvariant() },
        @{ createdAt = 5 })
    foreach ($variant in $variants) {
        $target = New-Target (Get-Record $script:Ids.identities['w0'])
        foreach ($key in @($variant.Keys)) { $target[$key] = $variant[$key] }
        Refuses { Invoke-VLiteS8SafetyProbe $target 'IfNoneMatch' $probe.Fake.Seams } 'target' ('target ' + (ConvertTo-VLiteS8Canonical $variant))
    }
    $target = New-Target (Get-Record $script:Ids.identities['w0'])
    $target.Remove('bodySha256')
    Refuses { Invoke-VLiteS8SafetyProbe $target 'IfNoneMatch' $probe.Fake.Seams } 'target' 'a target without its body hash'
    Refuses { Invoke-VLiteS8SafetyProbe $null 'IfNoneMatch' $probe.Fake.Seams } 'target' 'no target'
    foreach ($name in @('ArmGet', 'ArmList', 'ArmProbePut', 'Persist')) {
        $seams = @{}
        foreach ($key in @($probe.Fake.Seams.Keys)) { if ($key -cne $name) { $seams[$key] = $probe.Fake.Seams[$key] } }
        Refuses { Invoke-VLiteS8SafetyProbe $probe.Target 'IfNoneMatch' $seams } 'seams' "seams without $name"
        $seams[$name] = 'not a script block'
        Refuses { Invoke-VLiteS8SafetyProbe $probe.Target 'IfNoneMatch' $seams } 'seams' "seams whose $name is no script block"
    }
    Refuses { Invoke-VLiteS8SafetyProbe $probe.Target 'IfNoneMatch' $null } 'seams' 'no seams'
    Assert ($probe.Fake.Calls.Count -eq 0) "a refused probe made $($probe.Fake.Calls.Count) calls"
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
function New-ProbeRecord([string]$Type, [string]$Kind, [string]$Outcome, $Status, $ErrorCode) {
    # A probe record as it comes back from the run's record file: numbers parsed again.
    $header = @{ IfNoneMatch = @('If-None-Match', '*'); IfMatch = @('If-Match', '"vlite-s8-probe-mismatch"') }[$Kind]
    $hash = Get-TextHash "fixture: $Type $Kind"
    $record = [ordered]@{ schema = 'vlite.s8-safety-probe/1'; type = $Type; id = $script:TargetIds[[array]::IndexOf($script:Types, $Type)]; kind = $Kind
        headerName = $header[0]; headerValue = $header[1]; probeBodySha256 = $hash; status = $Status; errorCode = $ErrorCode; answerSha256 = $hash
        beforeSha256 = $hash; afterStatus = 200; afterSha256 = $hash; latestRevisionNameBefore = $null; latestRevisionNameAfter = $null
        revisionCountBefore = $null; revisionCountAfter = $null; executionCountBefore = $null; executionCountAfter = $null; countNote = $null
        changes = @(); outcome = $Outcome }
    return (ConvertFrom-VLiteS8Json (ConvertTo-VLiteS8Canonical $record))
}
function New-RehearsalProbes {
    # Thirteen probes: the job's IfNoneMatch probe changed it, so the run stopped before its IfMatch probe.
    return @((New-ProbeRecord 'Microsoft.ContainerRegistry/registries' 'IfNoneMatch' 'honoured' 412 'PreconditionFailed'),
        (New-ProbeRecord 'Microsoft.ContainerRegistry/registries' 'IfMatch' 'honoured' 412 'PreconditionFailed'),
        (New-ProbeRecord $script:Identity 'IfNoneMatch' 'honoured' 412 'PreconditionFailed'), (New-ProbeRecord $script:Identity 'IfMatch' 'not honoured' 200 $null),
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
    Assert-Rows $rows @(
        (New-Row 'Microsoft.ContainerRegistry/registries' @($yes, $honoured, $honoured, $yes, $yes, $yes, 'rehearsal: create AzureAsyncOperation; DELETE Location')),
        (New-Row $script:Identity @($yes, $honoured, 'rehearsal: no (HTTP 200)', $yes, $yes, 'rehearsal: no and yes', 'rehearsal: create none; DELETE Location and none')),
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
    $edits = @(@('not an object', { param($r) 'x' }), @('another schema', { param($r) $r['schema'] = 'vlite.s8-safety-probe/2'; $r }),
        @('a type the table lacks', { param($r) $r['type'] = 'Microsoft.App/managedEnvironments'; $r }),
        @('a kind spelled otherwise', { param($r) $r['kind'] = 'ifMatch'; $r }), @('an unknown outcome', { param($r) $r['outcome'] = 'honored'; $r }),
        @('a status that is text', { param($r) $r['status'] = '412'; $r }), @('a status that is no whole number', { param($r) $r['status'] = 412.5; $r }),
        @('an error code that is no text', { param($r) $r['errorCode'] = 412; $r }))
    foreach ($edit in $edits) {
        $probes = New-RehearsalProbes
        $probes[0] = & $edit[1] $probes[0]
        Refuses { ConvertTo-VLiteS8SafetyTableRows $null $probes } 'records' $edit[0]
    }
    $probes = @(New-RehearsalProbes) + @(New-ProbeRecord $script:Job 'IfNoneMatch' 'honoured' 412 'PreconditionFailed')
    Refuses { ConvertTo-VLiteS8SafetyTableRows $null $probes } 'records' 'two probes of one type and kind'
}

Case 'R2b seams preserve requests and exact answers' {
    $calls = [Collections.Generic.List[object]]::new()
    $saved = [Collections.Generic.List[object]]::new()
    $bytes = New-Bytes (' {"error":{"code":"PreconditionFailed"}}' + "`n")
    $transport = {
        param($Request)
        $calls.Add($Request)
        if ($Request.action -ceq 'ProbeList') { return @{ name = 'one' }, @{ name = 'two' } }
        return @{ status = 412; bytes = $bytes; errorCode = 'PreconditionFailed'; headers = @{} }
    }.GetNewClosure()
    $persist = { param($Record) $saved.Add($Record); 'ignored output' }.GetNewClosure()
    $seams = New-VLiteS8SafetyProbeSeams -Transport $transport -Persist $persist
    $path = Get-VLiteS8ArmExactPath $script:TargetIds[0]
    $answer = & $seams.ArmGet $path
    Assert ([object]::ReferenceEquals($answer.bytes, $bytes)) 'GET octets changed'
    Assert ($calls[0].action -ceq 'ReadRaw' -and $calls[0].method -ceq 'GET' -and $calls[0].path -ceq $path) 'GET request changed'
    $items = @(& $seams.ArmList 'fixture-list')
    Assert ($items.Count -eq 2 -and $items[1].name -ceq 'two') 'list shape changed'
    Assert ($calls[1].action -ceq 'ProbeList' -and $calls[1].method -ceq 'GET' -and $calls[1].path -ceq 'fixture-list') 'list request changed'
    foreach ($kind in 'IfNoneMatch', 'IfMatch') {
        $header = $script:VLiteS8SafetyProbeHeaders[$kind]
        $answer = & $seams.ArmProbePut $script:TargetIds[0] $header[0] $header[1] $bytes
        $call = $calls[$calls.Count - 1]
        Assert ($call.action -ceq 'ProbePut' -and $call.method -ceq 'PUT' -and $call.id -ceq $script:TargetIds[0]) 'PUT request changed'
        Assert ($call.headerName -ceq $header[0] -and $call.headerValue -ceq $header[1]) 'conditional header changed'
        Assert ([object]::ReferenceEquals($call.bodyBytes, $bytes)) 'PUT body octets changed'
        Assert ($answer.status -eq 412 -and $answer.errorCode -ceq 'PreconditionFailed' -and [object]::ReferenceEquals($answer.bytes, $bytes)) 'PUT answer changed'
    }
    foreach ($call in $calls) {
        Assert ($call.subscriptionId -ceq $script:VLiteS8Subscription -and $call.resourceGroup -ceq $script:VLiteS8Group) 'request pins missing'
    }
    $record = @{ fixture = 'one' }
    Assert (@(& $seams.Persist $record).Count -eq 0) 'Persist leaked output'
    Assert ($saved.Count -eq 1 -and [object]::ReferenceEquals($saved[0], $record)) 'Persist record changed'
    Refuses { New-VLiteS8SafetyProbeSeams -Persist $persist } 'seams' 'missing transport'
    Refuses { New-VLiteS8SafetyProbeSeams -Transport $transport } 'seams' 'missing Persist'
}
Case 'R2b runner orders every target and both kinds' {
    $fake = New-Fake $script:Ledger
    $records = @(foreach ($record in (Invoke-VLiteS8SafetyProbes -Plan $script:Plan -Ledger $script:Ledger -Seams $fake.Seams)) { $record })
    Assert ($records.Count -eq 14 -and $fake.Persisted.Count -eq 14) 'runner did not run exactly fourteen probes'
    for ($i = 0; $i -lt 14; $i++) {
        Assert ($records[$i].id -ceq $script:TargetIds[[int][Math]::Floor($i / 2)]) 'target order changed'
        $kind = @('IfNoneMatch', 'IfMatch')[$i % 2]
        Assert ($records[$i].kind -ceq $kind -and $fake.Persisted[$i].kind -ceq $kind) 'kind/persistence order changed'
        Assert ($records[$i].beforeSha256 -ceq $fake.Persisted[$i].beforeSha256) 'runner returned a different record'
    }
}
Case 'R2b runner stops after persisted effect' {
    $fake = New-Fake $script:Ledger
    $fake.EffectAlways = $true
    $fake.Effect = { param($Item, $Fake) $Item.doc['tags']['fixture-effect'] = 'changed' }
    $message = Get-Message { Invoke-VLiteS8SafetyProbes -Plan $script:Plan -Ledger $script:Ledger -Seams $fake.Seams }
    Assert ($message -ceq $script:Stop) 'runner lost stop'
    Assert ($fake.Persisted.Count -eq 1 -and $fake.Persisted[0].outcome -ceq 'not honoured with effect') 'stopping record not persisted'
    Assert (@($fake.Calls | Where-Object { $_.seam -ceq 'ArmProbePut' }).Count -eq 1) 'later probe ran after stop'
}
Case 'R2b runner propagates readback and persistence refusals' {
    $fake = New-Fake $script:Ledger
    $fake.GetAnswers[1] = 's8_probe_refused: fixture'
    Refuses { Invoke-VLiteS8SafetyProbes -Plan $script:Plan -Ledger $script:Ledger -Seams $fake.Seams } 'readback' 'runner readback refusal'
    Assert ($fake.Persisted.Count -eq 0 -and @($fake.Calls | Where-Object { $_.seam -ceq 'ArmProbePut' }).Count -eq 0) 'refused pre-read sent a probe'
    $fake = New-Fake $script:Ledger
    $persist = $fake.Seams.Persist
    $fake.Seams.Persist = { param($Record) $null = & $persist $Record; throw 's8_probe_refused: persist' }.GetNewClosure()
    Refuses { Invoke-VLiteS8SafetyProbes -Plan $script:Plan -Ledger $script:Ledger -Seams $fake.Seams } 'persist' 'runner Persist refusal'
    Assert ($fake.Persisted.Count -eq 1 -and @($fake.Calls | Where-Object { $_.seam -ceq 'ArmProbePut' }).Count -eq 1) 'later probe ran after Persist refusal'
}
Case 'R2b runner persists a PUT refusal before propagating' {
    $fake = New-Fake $script:Ledger
    $fake.Seams.ArmProbePut = { throw 's8_probe_refused: transport' }
    Refuses { Invoke-VLiteS8SafetyProbes -Plan $script:Plan -Ledger $script:Ledger -Seams $fake.Seams } 'transport' 'PUT refusal'
    Assert ($fake.Persisted.Count -eq 1 -and $fake.Gets -eq 2) 'PUT refusal was swallowed or a later probe ran'
    Assert ($fake.Persisted[0].outcome -ceq 'inconclusive' -and $null -eq $fake.Persisted[0].status) 'refusal invented an ARM answer'
}
Case 'R2b seams and runner use the real bounded transport over fake ARM' {
    $fake = New-Fake $script:Ledger
    $send = {
        param($Method, $Path, $Body, $Headers)
        if ($Method -ceq 'GET' -and $Path -cmatch '/(revisions|executions)\?') {
            $items = @(& $fake.Seams.ArmList $Path)
            return @{ StatusCode = 200; Body = (ConvertTo-ArmJson @{ value = $items }); Headers = @{} }
        }
        if ($Method -ceq 'GET') {
            $answer = & $fake.Seams.ArmGet $Path
        } elseif ($Method -ceq 'PUT') {
            Assert ($Headers.Count -eq 1) 'transport added conditional headers'
            $name = @($Headers.Keys)[0]
            $answer = & $fake.Seams.ArmProbePut $Path.Split('?')[0] $name $Headers[$name] (New-Bytes $Body)
        } else { throw "unexpected transport method $Method" }
        return @{ StatusCode = [int]$answer.status; Body = (Get-Text $answer.bytes); Headers = @{} }
    }.GetNewClosure()
    $transport = New-VLiteS8ArmTransport -Send $send -OwnedIds $script:TargetIds -Sleep { throw 'probe must never poll' }
    $seams = New-VLiteS8SafetyProbeSeams -Transport $transport -Persist $fake.Seams.Persist
    $records = Invoke-VLiteS8SafetyProbes -Plan $script:Plan -Ledger $script:Ledger -Seams $seams
    Assert ($records.Count -eq 14 -and $fake.Persisted.Count -eq 14) 'transport runner incomplete'
    Assert (@($fake.Calls | Where-Object { $_.seam -ceq 'ArmProbePut' }).Count -eq 14) 'transport replayed or skipped a PUT'
    foreach ($record in $records) {
        Assert ($record.status -eq 412 -and $record.errorCode -ceq 'PreconditionFailed') 'transport lost ARM answer'
        Assert ($record.outcome -ceq $(if ($record.type -ceq $script:Role) { 'answer' } else { 'honoured' })) 'transport changed probe outcome'
    }
    foreach ($call in @($fake.Calls | Where-Object { $_.seam -ceq 'ArmProbePut' })) {
        Assert $call.identical 'transport changed identical body bytes'
    }
}
Case 'R2b ordinal text refuses ignorable characters but preserves ARM case aliases' {
    foreach ($character in @([char]0x200B, [char]0xFEFF)) {
        $probe = New-Probe $script:App
        Assert (-not (Test-VLiteS8SafetyProbeTarget (@{ type = $script:App; id = $probe.Target.id; operationId = 'one'
            planSha256 = $script:PlanSha; bodySha256 = $script:PlanSha; createdAt = $null; ([string]$character + 'extra') = 'x' }))) 'target keys ignored a character'
        Refuses { Invoke-VLiteS8SafetyProbe $probe.Target ('IfMatch' + $character) $probe.Fake.Seams } 'kind' 'ignorable kind'
        $document = New-Document (Get-Record $script:TargetIds[5])
        $document['type'] += $character
        Refuses { Get-VLiteS8SafetyProbeBody $script:App (New-Bytes (ConvertTo-ArmJson $document)) } 'body' 'ignorable ARM type'
        $document['type'] = $script:App.ToUpperInvariant()
        Assert ((Get-VLiteS8SafetyProbeBody $script:App (New-Bytes (ConvertTo-ArmJson $document))).Length -gt 0) 'ARM type case alias refused'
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
B01 @@ s8-safety-probes.ps1 @@ @('id', 'name', 'type', 'etag', 'systemData', 'properties.provisioningState') @@ @('name', 'type', 'etag', 'systemData', 'properties.provisioningState')
B02 @@ s8-safety-probes.ps1 @@ @('id', 'name', 'type', 'etag', 'systemData', 'properties.provisioningState') @@ @('id', 'type', 'etag', 'systemData', 'properties.provisioningState')
B03 @@ s8-safety-probes.ps1 @@ @('id', 'name', 'type', 'etag', 'systemData', 'properties.provisioningState') @@ @('id', 'name', 'etag', 'systemData', 'properties.provisioningState')
B04 @@ s8-safety-probes.ps1 @@ @('id', 'name', 'type', 'etag', 'systemData', 'properties.provisioningState') @@ @('id', 'name', 'type', 'systemData', 'properties.provisioningState')
B05 @@ s8-safety-probes.ps1 @@ @('id', 'name', 'type', 'etag', 'systemData', 'properties.provisioningState') @@ @('id', 'name', 'type', 'etag', 'properties.provisioningState')
B06 @@ s8-safety-probes.ps1 @@ @('id', 'name', 'type', 'etag', 'systemData', 'properties.provisioningState') @@ @('id', 'name', 'type', 'etag', 'systemData')
B07 @@ s8-safety-probes.ps1 @@ @('id', 'name', 'type', 'etag', 'systemData', 'properties.provisioningState') @@ @('id', 'name', 'type', 'etag', 'systemData', 'properties.provisioningState', 'location')
B08 @@ s8-safety-probes.ps1 @@ @('id', 'name', 'type', 'etag', 'systemData', 'properties.provisioningState') @@ @('id', 'name', 'type', 'etag', 'systemData', 'provisioningState')
B09 @@ s8-safety-probes.ps1 @@ if ([string]::Equals([string]$key, $Name, [StringComparison]::Ordinal)) { return [string]$key } @@ if ([string]::Equals([string]$key, $Name, [StringComparison]::OrdinalIgnoreCase)) { return [string]$key }
B10 @@ s8-safety-probes.ps1 @@ try { $text = ConvertFrom-VLiteS8ArmBodyBytes $Bytes } catch { throw 's8_probe_refused: body' } @@ $text = [Text.Encoding]::UTF8.GetString($Bytes)
B11 @@ s8-safety-probes.ps1 @@ if ($text -cnotmatch '\A[\x20\x09\x0A\x0D]*\{') { throw 's8_probe_refused: body' } @@ <nothing>
B12 @@ s8-safety-probes.ps1 @@ -or -not [string]::Equals($document[$key], $Type, [StringComparison]::OrdinalIgnoreCase)) @@ )
B13 @@ s8-safety-probes.ps1 @@ -not [string]::Equals($document[$key], $Type, [StringComparison]::OrdinalIgnoreCase) @@ -not [string]::Equals($document[$key], $Type, [StringComparison]::Ordinal)
B14 @@ s8-safety-probes.ps1 @@ GetBytes((ConvertTo-VLiteS8Canonical $document)) @@ GetBytes(($document | ConvertTo-Json -Depth 50 -Compress))
B15 @@ s8-safety-probes.ps1 @@ return ,([Text.UTF8Encoding]::new($false).GetBytes( @@ if ([string]::Equals($Type, 'Microsoft.App/containerApps', [StringComparison]::Ordinal)) { foreach ($secret in @($document['properties']['configuration']['secrets'])) { $secret['value'] = '' } }; return ,([Text.UTF8Encoding]::new($false).GetBytes(
P01 @@ s8-safety-probes.ps1 @@ IfNoneMatch = @('If-None-Match', '*') @@ IfNoneMatch = @('If-None-Match', '"*"')
P02 @@ s8-safety-probes.ps1 @@ IfMatch = @('If-Match', '"vlite-s8-probe-mismatch"') @@ IfMatch = @('If-Match', 'vlite-s8-probe-mismatch')
P03 @@ s8-safety-probes.ps1 @@ IfNoneMatch = @('If-None-Match', '*') @@ IfNoneMatch = @('If-Match', '*')
P04 @@ s8-safety-probes.ps1 @@ elseif ($status -eq 412) @@ elseif ($status -ge 400 -and $status -le 499)
P05 @@ s8-safety-probes.ps1 @@ $status -ge 200 -and @@ $status -ge 100 -and
P06 @@ s8-safety-probes.ps1 @@ $status -le 299 @@ $status -le 399
P07 @@ s8-safety-probes.ps1 @@         $answer = $null @@         $answer = @{ status = 412 }
P08 @@ s8-safety-probes.ps1 @@ $answer -is [Collections.IDictionary] -and $answer['status'] -is [int] @@ $answer -is [Collections.IDictionary] -and $null -ne $answer['status']
P09 @@ s8-safety-probes.ps1 @@ elseif ([string]::Equals($Target.type, 'Microsoft.Authorization/roleAssignments', [StringComparison]::Ordinal)) { $outcome = 'answer' } @@ <nothing>
P10 @@ s8-safety-probes.ps1 @@ if ($changes.Count -gt 0) { throw $script:VLiteS8SafetyProbeStop } @@ if ($changes.Count -gt 0 -and -not [string]::Equals($Target.type, 'Microsoft.Authorization/roleAssignments', [StringComparison]::Ordinal)) { throw $script:VLiteS8SafetyProbeStop }
P11 @@ s8-safety-probes.ps1 @@ if ($changes.Count -gt 0) { $outcome = 'not honoured with effect' } @@ if ($changes.Count -gt 0 -and $status -ne 412) { $outcome = 'not honoured with effect' }
P12 @@ s8-safety-probes.ps1 @@ if ($changes.Count -gt 0) { throw $script:VLiteS8SafetyProbeStop } @@ <nothing>
P13 @@ s8-safety-probes.ps1 @@ $null = & $Seams.Persist $record @@ if ($changes.Count -gt 0) { throw $script:VLiteS8SafetyProbeStop }; $null = & $Seams.Persist $record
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
P30 @@ s8-safety-probes.ps1 @@ return ($null -eq $Target.createdAt -or [string]::Equals($State.createdAt, $Target.createdAt, [StringComparison]::Ordinal)) @@ return $true
P31 @@ s8-safety-probes.ps1 @@ if ($null -eq $key -or $document[$key] -isnot [string] -or -not [string]::Equals($document[$key], $Target.id, [StringComparison]::OrdinalIgnoreCase)) { return $state } @@ <nothing>
P32 @@ s8-safety-probes.ps1 @@ if (-not (Test-VLiteS8SafetyProbeOwned $Target $before)) { throw 's8_probe_refused: readback' } @@ <nothing>
P33 @@ s8-safety-probes.ps1 @@ if ($state.status -ne 200 -or $null -eq $state.bytes) { return $state } @@ if ($null -eq $state.bytes) { return $state }
P34 @@ s8-safety-probes.ps1 @@ foreach ($item in $items) { if ($item -isnot [Collections.IDictionary] -or $item['name'] -isnot [string]) { return $state } } @@ <nothing>
P35 @@ s8-safety-probes.ps1 @@ if ([Array]::IndexOf([string[]]@($script:VLiteS8SafetyProbeHeaders.Keys), $Kind) -lt 0) @@ if ($Kind -inotin @($script:VLiteS8SafetyProbeHeaders.Keys))
P36 @@ s8-safety-probes.ps1 @@ $id -cmatch '/providers/Microsoft\.App/jobs/vha-s8-[0-9a-f]{12}-drv-[a-z0-9-]+\z' @@ $false
P37 @@ s8-safety-probes.ps1 @@ $originalIds.Contains($id) -or @@ $false -or
P38 @@ s8-safety-probes.ps1 @@ foreach ($name in @('ArmGet', 'ArmList', 'ArmProbePut', 'Persist')) { if ($Seams[$name] -isnot [scriptblock]) { throw 's8_probe_refused: seams' } } @@ <nothing>
P39 @@ s8-safety-probes.ps1 @@ probeBodySha256 = (Get-VLiteS8Sha256 $body) @@ probeBodySha256 = $before.sha256
P40 @@ s8-safety-probes.ps1 @@ afterSha256 = $after.sha256 @@ afterSha256 = $before.sha256
P41 @@ s8-safety-probes.ps1 @@ if ($answer['bytes'] -is [byte[]]) { $answerSha256 = Get-VLiteS8Sha256 $answer['bytes'] } @@ <nothing>
P42 @@ s8-safety-probes.ps1 @@ if ($answer['errorCode'] -is [string]) { $errorCode = $answer['errorCode'] } @@ <nothing>
P43 @@ s8-safety-probes.ps1 @@ ?api-version=$($script:VLiteS8ArmApi[$Target.type]) @@ ?api-version=2023-05-01
P44 @@ s8-safety-probes.ps1 @@ & $Seams.ArmGet (Get-VLiteS8ArmExactPath $Target.id) @@ & $Seams.ArmGet "$($Target.id)?api-version=2024-03-01"
P45 @@ s8-safety-probes.ps1 @@ try { $state.createdAt = ConvertTo-VLiteS8OwnershipTime $document[$key]['createdAt'] } catch { return $state } @@ $state.createdAt = [string]$document[$key]['createdAt']
P46 @@ s8-safety-probes.ps1 @@ $body = Get-VLiteS8SafetyProbeBody $Target.type $before.bytes @@ $body = [Text.UTF8Encoding]::new($false).GetBytes((Get-VLiteS8SafetyProbeComparable $before.document))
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
R16 @@ s8-safety-probes.ps1 @@ -or -not $seen.Add($probe['type'] + '|' + $probe['kind'])) @@ )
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
W12 @@ s8-safety-probes.ps1 @@ bodyBytes = $BodyBytes @@ bodyBytes = [byte[]]@(123,125)
W13 @@ s8-safety-probes.ps1 @@ errorCode = $answer.errorCode @@ errorCode = $null
W14 @@ s8-safety-probes.ps1 @@ Persist = { param($Record) $null = & $Persist $Record } @@ Persist = { param($Record) & $Persist $Record }
W15 @@ s8-safety-probes.ps1 @@ foreach ($target in (Get-VLiteS8SafetyProbeTargets $Plan $Ledger)) @@ foreach ($target in @((Get-VLiteS8SafetyProbeTargets $Plan $Ledger)[0]))
W16 @@ s8-safety-probes.ps1 @@ foreach ($kind in @('IfNoneMatch', 'IfMatch')) @@ foreach ($kind in @('IfMatch', 'IfNoneMatch'))
W17 @@ s8-safety-probes.ps1 @@ $records.Add((Invoke-VLiteS8SafetyProbe $target $kind $Seams)) @@ try { $records.Add((Invoke-VLiteS8SafetyProbe $target $kind $Seams)) } catch { }
W18 @@ s8-safety-probes.ps1 @@ if ($null -ne $refusal) { throw $refusal } @@ <nothing>
W19 @@ s8-safety-probes.ps1 @@ action = 'ReadRaw'; method = 'GET'; path = $Path @@ action = 'ReadRaw'; method = 'GET'; path = 'wrong-path'
W20 @@ s8-safety-probes.ps1 @@ return @{ status = $answer.status; bytes = $answer.bytes } @@ return @{ status = $answer.status; bytes = [byte[]]@(123,125) }
W21 @@ s8-safety-probes.ps1 @@ action = 'ProbeList'; method = 'GET'; path = $Path @@ action = 'ProbeList'; method = 'GET'; path = 'wrong-path'
W22 @@ s8-safety-probes.ps1 @@ action = 'ProbePut'; method = 'PUT'; id = $Id @@ action = 'ProbePut'; method = 'PUT'; id = 'wrong-id'
W23 @@ s8-safety-probes.ps1 @@ $null = & $Persist $Record @@ $null = & $Persist @{ fixture = 'wrong' }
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
    Write-Output 's8-safety-probes mutants: every mutant killed, the control survived, the checkout unchanged'
}
