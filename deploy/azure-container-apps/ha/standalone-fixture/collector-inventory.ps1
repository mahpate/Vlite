#Requires -Version 7.4
. (Join-Path $PSScriptRoot 'gateway-inventory.ps1')
. (Join-Path $PSScriptRoot '..\secret-projection-collection.ps1')

function New-VLiteHaCollectorApp {
    <#
    .SYNOPSIS
    Renders a private, in-memory manifest for a synthetic standalone collector.
    .DESCRIPTION
    The returned manifest contains secret values. Supply it privately to the
    caller's transport and retain an independent copy for inventory. This
    command checks the deployment binding; collect.py validates the complete plan.
    #>
    [CmdletBinding()]
    param($DeploymentId, $SessionId, $Location, $EnvironmentId, $Image, $RegistryIdentityId, $PlanJson, $ReaderToken,
        $RevisionSuffix = 'collector')

    $failure = 'collector_render_refused: invalid synthetic collector inputs; details withheld.'
    $subscription = '[0-9A-Fa-f]{8}(?:-[0-9A-Fa-f]{4}){3}-[0-9A-Fa-f]{12}'
    $group = "/subscriptions/$subscription/resourceGroups/[A-Za-z0-9._()-]{1,90}(?<!\.)"
    if ($DeploymentId -isnot [string] -or $DeploymentId -cnotmatch '\Aha-si-(?!-)(?:[a-z0-9]|-(?!-)){0,15}[a-z0-9]\z' -or
        -not (Test-VLiteStandaloneSessionId $SessionId) -or
        $Location -isnot [string] -or $Location -cnotmatch '\A[a-z0-9][a-z0-9-]{0,63}\z' -or
        $EnvironmentId -isnot [string] -or $EnvironmentId -cnotmatch "\A$group/providers/Microsoft\.App/managedEnvironments/[a-z0-9-]{2,60}\z" -or
        $RegistryIdentityId -isnot [string] -or $RegistryIdentityId -cnotmatch "\A$group/providers/Microsoft\.ManagedIdentity/userAssignedIdentities/[A-Za-z0-9][A-Za-z0-9_-]{0,127}\z" -or
        -not $RegistryIdentityId.StartsWith($EnvironmentId.Substring(0, $EnvironmentId.IndexOf('/providers/', [StringComparison]::Ordinal)) + '/providers/', [StringComparison]::Ordinal) -or
        $Image -isnot [string] -or $Image -cnotmatch '\A([a-z0-9]{5,50}\.azurecr\.io)/(?:[a-z0-9]+(?:[._-]+[a-z0-9]+)*/)*[a-z0-9]+(?:[._-]+[a-z0-9]+)*@sha256:[0-9a-f]{64}\z') {
        throw $failure
    }
    $registry = $Matches[1]
    if ($PlanJson -isnot [string] -or [string]::IsNullOrWhiteSpace($PlanJson) -or
        $ReaderToken -isnot [string] -or $ReaderToken -cnotmatch '\Avlk_[a-z2-7]{12}_[a-zA-Z0-9_-]{43}\z' -or
        $RevisionSuffix -isnot [string] -or $RevisionSuffix -cnotmatch '\A[a-z][a-z0-9]*(?:-[a-z0-9]+)*\z' -or
        $RevisionSuffix.Length + $DeploymentId.Length + '-collector--'.Length -gt 64) {
        throw $failure
    }

    try {
        $plan = Copy-VLiteCollectorInventory (ConvertFrom-VLiteHaCollectionJson $PlanJson $failure)
        if ($plan['run'] -isnot [string] -or $plan['run'] -cnotmatch '\A[0-9a-f]{32}\z') { throw $failure }
        $pins = Get-VLiteCollectorObject $plan['pins']
        if ($pins.PSBase.Count -ne 2) { throw $failure }
        foreach ($role in 'writer', 'gateway') {
            $pin = Get-VLiteCollectorObject $pins[$role]
            Assert-VLiteCollectorEqual $pin['deployment'] $DeploymentId
        }
        $utf8 = [Text.UTF8Encoding]::new($false, $true)
        $controller = $utf8.GetString([IO.File]::ReadAllBytes((Join-Path $PSScriptRoot 'collect.py'))).Replace("`r`n", "`n")
        $controllerPin = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($utf8.GetBytes($controller))).ToLowerInvariant()
        $planPin = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($utf8.GetBytes($PlanJson))).ToLowerInvariant()
    } catch {
        throw $failure
    }

    $app = @{
        name = "$DeploymentId-collector"
        location = $Location
        tags = @{
            'vlite-session' = $SessionId
            vliteHaDeployment = $DeploymentId; vliteHaRole = 'collector'
            vliteHaProduction = 'false'; vliteHaStorage = 'unqualified-azure-files'
        }
        identity = @{ type = 'UserAssigned'; userAssignedIdentities = @{ $RegistryIdentityId = @{} } }
        properties = @{
            managedEnvironmentId = $EnvironmentId
            workloadProfileName = 'Consumption'
            configuration = @{
                activeRevisionsMode = 'Single'
                registries = @(@{ server = $registry; identity = $RegistryIdentityId })
                secrets = @(
                    @{ name = 'collector-script'; value = $controller }
                    @{ name = 'collector-plan'; value = $PlanJson }
                    @{ name = 'collector-reader-token'; value = $ReaderToken }
                )
            }
            template = @{
                revisionSuffix = $RevisionSuffix
                scale = @{ minReplicas = 1; maxReplicas = 1 }
                volumes = @(
                    @{ name = 'config'; storageType = 'Secret'; secrets = @(
                        @{ secretRef = 'collector-script'; path = 'collect.py' }
                        @{ secretRef = 'collector-plan'; path = 'plan.json' }
                        @{ secretRef = 'collector-reader-token'; path = 'reader.token' }
                    ) }
                    @{ name = 'receipts'; storageType = 'NfsAzureFile'; storageName = "$DeploymentId-obs" }
                    @{ name = 'starts'; storageType = 'NfsAzureFile'; storageName = "$DeploymentId-collector" }
                    @{ name = 'evidence'; storageType = 'NfsAzureFile'; storageName = "$DeploymentId-evidence" }
                )
                containers = @(@{
                    name = 'collector'; image = $Image
                    command = @('/usr/bin/python3', '-I', '-B', '/run/vlite-collector/collect.py')
                    resources = @{ cpu = 0.25; memory = '0.5Gi' }
                    env = @(
                        @{ name = 'VLITE_COLLECTOR_SHA256'; value = $controllerPin }
                        @{ name = 'VLITE_COLLECTOR_PLAN_SHA256'; value = $planPin }
                    )
                    volumeMounts = @(
                        @{ volumeName = 'config'; mountPath = '/run/vlite-collector' }
                        @{ volumeName = 'receipts'; mountPath = '/measurement/cutover' }
                        @{ volumeName = 'starts'; mountPath = '/measurement/starts' }
                        @{ volumeName = 'evidence'; mountPath = '/independent' }
                    )
                })
            }
        }
    }
    Set-VLiteStandaloneFixtureTags $app
    return $app
}

# Keep array boundaries and key spelling intact while making a private copy
# for stripping known ARM defaults. Never normalize malformed objects.
function Copy-VLiteCollectorInventory($Value, [int]$Depth = 0) {
    if ($Depth -gt 32) { throw 'inventory depth' }
    if ($Value -is [Collections.IDictionary]) {
        $copy = [Collections.Generic.Dictionary[string, object]]::new([StringComparer]::Ordinal)
        $seen = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
        foreach ($key in $Value.PSBase.Keys) {
            if ($key -isnot [string] -or $key -match '\p{Cf}' -or -not $seen.Add($key)) { throw 'inventory key' }
            $copy.Add($key, (Copy-VLiteCollectorInventory $Value[$key] ($Depth + 1)))
        }
        return ,$copy
    }
    if ($Value -is [Collections.IList]) {
        if ($Value -is [array] -and ($Value.Rank -ne 1 -or $Value.GetLowerBound(0) -ne 0)) { throw 'inventory array' }
        $copy = [object[]]::new($Value.Count)
        for ($i = 0; $i -lt $copy.Length; $i++) { $copy[$i] = Copy-VLiteCollectorInventory $Value[$i] ($Depth + 1) }
        return ,$copy
    }
    # Wrap even non-JSON scalars to avoid pipeline enumeration/coercion.
    return ,$Value
}

function Assert-VLiteCollectorEqual($Actual, $Expected) {
    if (-not (Test-VLiteGatewayInventoryEqual $Actual $Expected)) { throw 'inventory binding' }
}

function Get-VLiteCollectorObject($Value) {
    if ($Value -isnot [Collections.IDictionary]) { throw 'inventory object' }
    return ,$Value
}

function Get-VLiteCollectorSingle($Value) {
    if ($Value -isnot [array] -or $Value.Length -ne 1) { throw 'inventory singleton' }
    return Get-VLiteCollectorObject $Value[0]
}

function Get-VLiteCollectorInventoryItem($Envelope) {
    $envelope = Get-VLiteCollectorObject $Envelope
    foreach ($k in $envelope.PSBase.Keys) {
        if ($k -cnotin @('nextLink', 'value')) { throw 'inventory envelope' }
    }
    $next = $envelope['nextLink']
    if ($null -ne $next) { Assert-VLiteCollectorEqual $next '' }
    return Get-VLiteCollectorSingle $envelope['value']
}

function Remove-VLiteCollectorDefault($Object, [string]$Key, $Default, [switch]$AllowNull) {
    if ($Object.ContainsKey($Key)) {
        if (-not ($AllowNull -and $null -eq $Object[$Key])) { Assert-VLiteCollectorEqual $Object[$Key] $Default }
        [void]$Object.Remove($Key)
    }
}

function Assert-VLiteCollectorTemplate($Template, $Expected) {
    $template = Get-VLiteCollectorObject $Template
    $c = Get-VLiteCollectorSingle $template['containers']
    foreach ($key in 'args', 'probes') { Remove-VLiteCollectorDefault $c $key @() -AllowNull }
    foreach ($key in 'terminationGracePeriodSeconds', 'serviceBinds') { Remove-VLiteCollectorDefault $template $key $null }
    Remove-VLiteCollectorDefault $template 'initContainers' @() -AllowNull
    Remove-VLiteCollectorDefault (Get-VLiteCollectorObject $template['scale']) 'rules' @() -AllowNull
    $resources = Get-VLiteCollectorObject $c['resources']
    if ($resources.ContainsKey('ephemeralStorage') -and
        (Test-VLiteGatewayInventoryEqual $resources['ephemeralStorage'] '')) {
        [void]$resources.Remove('ephemeralStorage')
    }
    Remove-VLiteCollectorDefault $resources 'ephemeralStorage' '1Gi'
    Assert-VLiteCollectorEqual $template $Expected
}

function Test-VLiteHaCollectorInventory {
    <#
    .SYNOPSIS
    Matches a fresh synthetic collector snapshot against an independent render.
    .DESCRIPTION
    Accepts the output of Get-VLiteHaStandaloneGatewaySnapshot (with the
    collector name as GatewayName). The collector is in the environment's
    resource group. Preserve createdTime as a string when decoding ARM JSON.
    This verifies ARM readback, not registry permissions, effective mounts or
    mounted content. Never returns secrets.
    #>
    [CmdletBinding()]
    param($ExpectedApp, $Snapshot)

    try {
        $ErrorActionPreference = 'Stop'
        $expected = Get-VLiteCollectorObject (Copy-VLiteCollectorInventory $ExpectedApp)
        $snapshotCopy = Get-VLiteCollectorObject (Copy-VLiteCollectorInventory $Snapshot)
        $ep = Get-VLiteCollectorObject $expected['properties']
        $et = Get-VLiteCollectorObject $ep['template']
        $ec = Get-VLiteCollectorObject $ep['configuration']
        $reg = Get-VLiteCollectorSingle $ec['registries']
        $secrets = $ec['secrets']
        if ($secrets -isnot [array] -or $secrets.Length -ne 3) { throw 'inventory secrets' }
        $plan = Get-VLiteCollectorObject $secrets[1]
        $token = Get-VLiteCollectorObject $secrets[2]
        $inputs = @{
            DeploymentId = (Get-VLiteCollectorObject $expected['tags'])['vliteHaDeployment']
            SessionId = $expected['tags']['vlite-session']
            Location = $expected['location']; EnvironmentId = $ep['managedEnvironmentId']
            Image = (Get-VLiteCollectorSingle $et['containers'])['image']
            RegistryIdentityId = $reg['identity']; RevisionSuffix = $et['revisionSuffix']
            PlanJson = $plan['value']; ReaderToken = $token['value']
        }
        $render = New-VLiteHaCollectorApp @inputs
        Assert-VLiteCollectorEqual $expected $render

        $app = Get-VLiteCollectorObject $snapshotCopy['App']
        $p = Get-VLiteCollectorObject $app['properties']
        $cfg = Get-VLiteCollectorObject $p['configuration']
        $name = $render.name
        $revisionName = "$name--$($inputs.RevisionSuffix)"
        $group = $inputs.EnvironmentId.Substring(0, $inputs.EnvironmentId.IndexOf('/providers/', [StringComparison]::Ordinal))
        $appId = "$group/providers/Microsoft.App/containerApps/$name"
        # The app GET lowercases the resource type, unlike revision and replica IDs.
        if (-not (Test-VLiteGatewayInventoryEqual $app['id'] "$group/providers/Microsoft.App/containerapps/$name")) {
            Assert-VLiteCollectorEqual $app['id'] $appId
        }
        $location = $app['location']
        if ($location -isnot [string] -or $location -cnotmatch '\A[A-Za-z0-9-]+(?: [A-Za-z0-9-]+)*\z') {
            throw 'inventory region'
        }
        $app['location'] = $location.Replace(' ', '').ToLowerInvariant()
        Remove-VLiteCollectorDefault $app 'type' 'Microsoft.App/containerApps'
        Assert-VLiteCollectorEqual $p['provisioningState'] 'Succeeded'
        Assert-VLiteCollectorEqual $p['latestRevisionName'] $revisionName
        Assert-VLiteCollectorEqual $p['latestReadyRevisionName'] $revisionName
        $environment = $p['managedEnvironmentId'] ?? $p['environmentId']
        Assert-VLiteCollectorEqual $environment $inputs.EnvironmentId
        Remove-VLiteCollectorDefault $p 'environmentId' $inputs.EnvironmentId -AllowNull
        $p['managedEnvironmentId'] = $inputs.EnvironmentId
        Remove-VLiteCollectorDefault $p 'latestRevisionFqdn' '' -AllowNull
        Remove-VLiteCollectorDefault $p 'runningStatus' 'Running'
        Remove-VLiteCollectorDefault $p 'delegatedIdentities' @()
        if ($p.ContainsKey('customDomainVerificationId')) {
            if ($p['customDomainVerificationId'] -isnot [string] -or
                $p['customDomainVerificationId'] -cnotmatch '\A[0-9A-Fa-f]{64}\z') { throw 'inventory domain metadata' }
            [void]$p.Remove('customDomainVerificationId')
        }
        Remove-VLiteCollectorDefault $cfg 'ingress' $null
        Remove-VLiteCollectorDefault $cfg 'dapr' $null
        Remove-VLiteCollectorDefault $cfg 'service' $null
        Remove-VLiteCollectorDefault $cfg 'maxInactiveRevisions' 100 -AllowNull

        $identity = Get-VLiteCollectorObject $app['identity']
        $assignments = Get-VLiteCollectorObject $identity['userAssignedIdentities']
        $providerId = $inputs.RegistryIdentityId.Replace('/resourceGroups/', '/resourcegroups/')
        if ($assignments.ContainsKey($providerId)) {
            $assignments.Add($inputs.RegistryIdentityId, $assignments[$providerId])
            [void]$assignments.Remove($providerId)
        }
        $assignment = Get-VLiteCollectorObject $assignments[$inputs.RegistryIdentityId]
        foreach ($key in 'principalId', 'clientId') {
            if ($assignment.ContainsKey($key)) {
                if ($assignment[$key] -isnot [string] -or
                    $assignment[$key] -cnotmatch '\A[0-9A-Fa-f]{8}(?:-[0-9A-Fa-f]{4}){3}-[0-9A-Fa-f]{12}\z') {
                    throw 'inventory identity metadata'
                }
                [void]$assignment.Remove($key)
            }
        }
        $registry = Get-VLiteCollectorSingle $cfg['registries']
        foreach ($key in 'username', 'passwordSecretRef') { Remove-VLiteCollectorDefault $registry $key '' -AllowNull }

        $names = $cfg['secrets']
        if ($names -isnot [array] -or $names.Length -ne $secrets.Length) { throw 'inventory secret names' }
        $seen = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
        foreach ($row in $names) {
            $entry = Get-VLiteCollectorObject $row
            if ($entry.PSBase.Count -ne 1 -or $entry['name'] -isnot [string] -or -not $seen.Add($entry['name'])) {
                throw 'inventory secret name'
            }
        }
        foreach ($secret in $secrets) { if (-not $seen.Contains($secret['name'])) { throw 'inventory secret name' } }
        Assert-VLiteCollectorTemplate $p['template'] $et
        $p['template'] = $et
        $cfg['secrets'] = $secrets
        foreach ($key in 'id', 'systemData') { [void]$app.Remove($key) }
        foreach ($key in 'provisioningState', 'latestRevisionName', 'latestReadyRevisionName', 'outboundIpAddresses', 'eventStreamEndpoint') {
            [void]$p.Remove($key)
        }
        Assert-VLiteCollectorEqual $app $expected

        $revision = Get-VLiteCollectorInventoryItem $snapshotCopy['Revisions']
        $revisionId = "$appId/revisions/$revisionName"
        Assert-VLiteCollectorEqual $revision['id'] $revisionId
        Assert-VLiteCollectorEqual $revision['name'] $revisionName
        $rp = Get-VLiteCollectorObject $revision['properties']
        Assert-VLiteCollectorEqual $rp['active'] $true
        Assert-VLiteCollectorEqual $rp['replicas'] 1
        Assert-VLiteCollectorEqual $rp['healthState'] 'Healthy'
        Assert-VLiteCollectorEqual $rp['provisioningState'] 'Provisioned'
        if (-not (Test-VLiteGatewayInventoryEqual $rp['runningState'] 'RunningAtMaxScale')) {
            Assert-VLiteCollectorEqual $rp['runningState'] 'Running'
        }
        # ACA returns a null suffix on the revision itself, whose full ID and name matched above.
        $revisionTemplate = Get-VLiteCollectorObject $rp['template']
        if ($revisionTemplate.ContainsKey('revisionSuffix') -and $null -eq $revisionTemplate['revisionSuffix']) {
            $revisionTemplate['revisionSuffix'] = $inputs.RevisionSuffix
        }
        Assert-VLiteCollectorTemplate $revisionTemplate $et

        $inventory = Get-VLiteCollectorSingle $snapshotCopy['ReplicaInventories']
        Assert-VLiteCollectorEqual $inventory['revisionName'] $revisionName
        $replica = Get-VLiteCollectorInventoryItem $inventory['inventory']
        $replicaName = $replica['name']
        $replicaPattern = '\A' + [regex]::Escape($revisionName) + '-[a-z0-9]+(?:-[a-z0-9]+)*\z'
        if ($replicaName -isnot [string] -or $replicaName.Length -gt 128 -or $replicaName -cnotmatch $replicaPattern) {
            throw 'inventory replica name'
        }
        Assert-VLiteCollectorEqual $replica['id'] "$revisionId/replicas/$replicaName"
        $rep = Get-VLiteCollectorObject $replica['properties']
        Assert-VLiteCollectorEqual $rep['runningState'] 'Running'
        foreach ($key in $rep.PSBase.Keys) {
            if ($key -ieq 'initContainers' -and $key -cne 'initContainers') { throw 'inventory init casing' }
        }
        Remove-VLiteCollectorDefault $rep 'initContainers' @() -AllowNull
        $c = Get-VLiteCollectorSingle $rep['containers']
        Assert-VLiteCollectorEqual $c['name'] 'collector'
        Assert-VLiteCollectorEqual $c['runningState'] 'Running'
        Assert-VLiteCollectorEqual $c['started'] $true
        Assert-VLiteCollectorEqual $c['ready'] $true
        Assert-VLiteCollectorEqual $c['restartCount'] 0
        $containerId = $c['containerId']
        $createdTime = $rep['createdTime']
        $timestamp = [DateTimeOffset]::MinValue
        if ($containerId -isnot [string] -or $containerId -cnotmatch '\A(?:[a-z][a-z0-9+.-]*://)?[a-zA-Z0-9][a-zA-Z0-9_.-]{0,127}\z' -or
            $createdTime -isnot [string] -or
            $createdTime -cnotmatch '\A[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}(?:\.[0-9]{1,7})?(?:Z|[+-][0-9]{2}:[0-9]{2})\z' -or
            -not [DateTimeOffset]::TryParse($createdTime, [Globalization.CultureInfo]::InvariantCulture,
                [Globalization.DateTimeStyles]::None, [ref]$timestamp)) {
            throw 'inventory replica identity'
        }
        return [ordered]@{
            app = $name; revision = $revisionName; replica = $replicaName
            containerId = $containerId; createdTime = $createdTime; qualified = $false
        }
    } catch {
        throw 'collector_inventory_refused: invalid, incomplete, or contradictory evidence; details withheld.'
    }
}
