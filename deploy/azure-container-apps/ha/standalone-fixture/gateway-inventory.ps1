#Requires -Version 7.4
# Offline only. Inputs are caller-supplied ARM objects, not a collection operation.
# Lists are ARM { value = [...]; nextLink = ... } envelopes; ReplicaInventories
# contains one { revisionName; inventory } per listed revision, including empty
# inventories. Completeness and contemporaneity of these observations are caller
# responsibilities. No secret values are returned or included in errors.
. (Join-Path $PSScriptRoot '..\templates.ps1')
. (Join-Path $PSScriptRoot 'process-observation.ps1')

function ConvertTo-VLiteGatewayInventoryObject($Value) {
    if ($Value -is [Collections.IDictionary] -or
        ($null -ne $Value -and $Value.GetType() -eq [Management.Automation.PSCustomObject])) {
        $result = @{}
        if ($Value -is [Collections.IDictionary]) {
            # PSBase: an entry named Keys or Count must not stand in for the dictionary's own members.
            foreach ($key in $Value.PSBase.Keys) {
                if ($key -isnot [string] -or $result.ContainsKey($key)) { throw 'duplicate key' }
                $result[$key] = ConvertTo-VLiteGatewayInventoryObject $Value[$key]
            }
        } else {
            foreach ($property in $Value.PSObject.Properties) {
                if ($result.ContainsKey($property.Name)) { throw 'duplicate key' }
                $result[$property.Name] = ConvertTo-VLiteGatewayInventoryObject $property.Value
            }
        }
        return , $result
    }
    if ($Value -is [Collections.IList]) {
        $items = [Collections.Generic.List[object]]::new()
        foreach ($item in $Value) { $items.Add((ConvertTo-VLiteGatewayInventoryObject $item)) }
        return , $items.ToArray()
    }
    # Any other enumerable (Queue, Stack, HashSet, ...) is not an inventory shape, and
    # returning it would let the pipeline unroll it into its items: refuse it instead.
    if ($Value -is [Collections.IEnumerable] -and $Value -isnot [string]) { throw 'unsupported shape' }
    return $Value
}

function Test-VLiteGatewayInventoryEqual($Actual, $Expected) {
    if ($Expected -is [string]) {
        return $Actual -is [string] -and [string]::Equals($Actual, $Expected, [StringComparison]::Ordinal)
    }
    if ($Expected -is [bool]) { return $Actual -is [bool] -and $Actual -eq $Expected }
    if ($Expected -is [int] -or $Expected -is [long]) {
        return ($Actual -is [int] -or $Actual -is [long]) -and $Actual -eq $Expected
    }
    if ($Expected -is [Collections.IDictionary]) {
        if ($Actual -isnot [Collections.IDictionary] -or $Actual.PSBase.Count -ne $Expected.PSBase.Count) { return $false }
        foreach ($key in $Expected.PSBase.Keys) {
            # Do not let case-insensitive PowerShell dictionaries relax the contract.
            $matches = @($Actual.PSBase.Keys | Where-Object { $_ -is [string] -and [string]::Equals($_, $key, [StringComparison]::Ordinal) })
            if ($matches.Count -ne 1 -or -not (Test-VLiteGatewayInventoryEqual $Actual[$matches[0]] $Expected[$key])) { return $false }
        }
        return $true
    }
    if ($Expected -is [Collections.IList]) {
        if ($Actual -isnot [Collections.IList] -or $Actual.Count -ne $Expected.Count) { return $false }
        for ($i = 0; $i -lt $Expected.Count; $i++) {
            if (-not (Test-VLiteGatewayInventoryEqual $Actual[$i] $Expected[$i])) { return $false }
        }
        return $true
    }
    if ($null -eq $Expected) { return $null -eq $Actual }
    return ($null -ne $Actual -and $Actual.GetType() -eq $Expected.GetType() -and $Actual -eq $Expected)
}

function Get-VLiteGatewayInventoryList($Envelope) {
    if ($Envelope -isnot [Collections.IDictionary] -or $Envelope.value -isnot [Collections.IList] -or
        ($Envelope.Contains('nextLink') -and $null -ne $Envelope.nextLink -and
            ($Envelope.nextLink -isnot [string] -or $Envelope.nextLink.Length -ne 0))) { throw 'incomplete list' }
    return , $Envelope.value
}

function Assert-VLiteGatewayInventoryJsonKeys([System.Text.Json.JsonElement]$Element) {
    if ($Element.ValueKind -eq [System.Text.Json.JsonValueKind]::Object) {
        $keys = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
        foreach ($property in $Element.EnumerateObject()) {
            if (-not $keys.Add($property.Name)) { throw 'duplicate key' }
            Assert-VLiteGatewayInventoryJsonKeys $property.Value
        }
    } elseif ($Element.ValueKind -eq [System.Text.Json.JsonValueKind]::Array) {
        foreach ($item in $Element.EnumerateArray()) { Assert-VLiteGatewayInventoryJsonKeys $item }
    }
}

# Canonical lowercase hyphenated UUID, as written to the installed vlite-session tag.
function Test-VLiteStandaloneSessionId($Value) {
    return $Value -is [string] -and $Value -cmatch '\A[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\z'
}

# ACA's documented ephemeralStorage default for resources stated without one,
# as delivery.rs ephemeral_default: 0.25 vCPU 1Gi, 0.5 2Gi, 1 4Gi, more 8Gi.
# Any other cpu, or stated storage, has none.
function Add-VLiteEphemeralDefault($Resources) {
    if ($Resources -isnot [Collections.IDictionary] -or $Resources.Contains('ephemeralStorage') -or
        $Resources['cpu'] -isnot [double]) { throw 'resource binding' }
    $cpu = $Resources['cpu']
    $size = if ($cpu -eq 0.25) { '1Gi' } elseif ($cpu -eq 0.5) { '2Gi' } elseif ($cpu -eq 1.0) { '4Gi' } elseif ($cpu -gt 1.0) { '8Gi' }
    if ($null -eq $size) { throw 'resource binding' }
    $result = ConvertTo-VLiteGatewayInventoryObject $Resources
    $result['ephemeralStorage'] = $size
    return , $result
}

# Init containers are refused unless the caller explicitly selects the installed
# writer, which must carry exactly its one generated seed-install init container.
function Assert-VLiteGatewayInventoryTemplate($Actual, $Expected, [string]$Image, [switch]$InstalledSeedInit) {
    if ($Actual -isnot [Collections.IDictionary] -or $Actual.containers -isnot [Collections.IList] -or
        $Actual.containers.Count -ne 1 -or $Actual.containers[0] -isnot [Collections.IDictionary]) {
        throw 'container shape'
    }
    # In every mode the main resources key is matched ordinally, so a differently
    # cased key cannot stand in for it through case-insensitive lookup.
    if ([Array]::IndexOf(@($Actual.containers[0].PSBase.Keys), 'resources') -lt 0) { throw 'resource binding' }
    if ($InstalledSeedInit) {
        if ($Expected.initContainers -isnot [Collections.IList] -or $Expected.initContainers.Count -ne 1 -or
            $Actual.initContainers -isnot [Collections.IList] -or $Actual.initContainers.Count -ne 1) { throw 'init binding' }
        # The main resources bind too. As delivery.rs init_bound, readback may add
        # the default only as a pair: on the main and on every init, each at the
        # size for its own stated cpu; every other field and value is exact.
        $resources = $Expected.containers[0].resources
        $init = $Expected.initContainers
        if (-not (Test-VLiteGatewayInventoryEqual $Actual.containers[0].resources $resources)) {
            $resources = Add-VLiteEphemeralDefault $resources
            $init = @(foreach ($c in $Expected.initContainers) {
                    $copy = ConvertTo-VLiteGatewayInventoryObject $c
                    $copy['resources'] = Add-VLiteEphemeralDefault $c['resources']
                    $copy
                })
        }
        if (-not (Test-VLiteGatewayInventoryEqual $Actual.containers[0].resources $resources) -or
            -not (Test-VLiteGatewayInventoryEqual $Actual.initContainers $init)) { throw 'init binding' }
    } else {
        if ($null -ne $Actual.initContainers -and
            ($Actual.initContainers -isnot [Collections.IList] -or $Actual.initContainers.Count -ne 0)) {
            throw 'container shape'
        }
        # Without an init container the main resources bind alone: exactly as rendered,
        # or with only ACA's documented ephemeralStorage default for the rendered cpu
        # added, in each template independently (live readback adds it on the app, not
        # on the active revision).
        $main = $Actual.containers[0]
        $resources = $Expected.containers[0].resources
        if (-not (Test-VLiteGatewayInventoryEqual $main.resources $resources) -and
            -not (Test-VLiteGatewayInventoryEqual $main.resources (Add-VLiteEphemeralDefault $resources))) {
            throw 'resource binding'
        }
    }
    $a = $Actual.containers[0]; $e = $Expected.containers[0]
    foreach ($field in @('name', 'image', 'command', 'args', 'env', 'volumeMounts')) {
        if (-not (Test-VLiteGatewayInventoryEqual $a[$field] $e[$field])) { throw 'container binding' }
    }
    # ACA can reorder probes. Require each distinct generated probe exactly once.
    if ($a.probes -isnot [Collections.IList] -or $a.probes.Count -ne $e.probes.Count) { throw 'probe count' }
    foreach ($probe in $e.probes) {
        if (@($a.probes | Where-Object { Test-VLiteGatewayInventoryEqual $_ $probe }).Count -ne 1) { throw 'probe binding' }
    }
    # Scale binds whole: replica limits, every rule name, type and threshold, and no
    # other field. Where no rule is rendered, ACA reads the empty list back as an
    # explicit null; only that null, under the exact key, stands for it.
    if ([Array]::IndexOf(@($Actual.PSBase.Keys), 'scale') -lt 0) { throw 'scale binding' }
    $scale = $Expected.scale
    if ($scale.rules -is [Collections.IList] -and $scale.rules.Count -eq 0 -and $Actual.scale -is [Collections.IDictionary] -and
        [Array]::IndexOf(@($Actual.scale.PSBase.Keys), 'rules') -ge 0 -and $null -eq $Actual.scale['rules']) {
        $scale = ConvertTo-VLiteGatewayInventoryObject $scale
        $scale['rules'] = $null
    }
    if (-not (Test-VLiteGatewayInventoryEqual $Actual.scale $scale)) { throw 'scale binding' }
    if (-not (Test-VLiteGatewayInventoryEqual $a.image $Image) -or
        -not (Test-VLiteGatewayInventoryEqual $Actual.volumes $Expected.volumes)) { throw 'projection binding' }
}

function Assert-VLiteGatewayInventoryCore {
    param($App, $Revisions, $ReplicaInventories, $Render, $Config, $ExpectedImage, $ExpectedRevision, $ExpectedFqdn, $ConfigurationAttested, $ObservationStorageName, $LaunchLedgerStorageName, $ExpectedSessionId, [switch]$PinGatewayConfig)
    $sessionBound = $PSBoundParameters.ContainsKey('ExpectedSessionId')
    if (($sessionBound -and -not (Test-VLiteStandaloneSessionId $ExpectedSessionId)) -or
        $Config -isnot [hashtable] -or $Render -isnot [Collections.IDictionary] -or
        $App -isnot [Collections.IDictionary] -or $ReplicaInventories -isnot [Collections.IList] -or
        $ExpectedImage -isnot [string] -or $ExpectedImage -cnotmatch '\A[a-z0-9][a-z0-9.-]*(?::[0-9]+)?/[a-z0-9][a-z0-9._/-]*@sha256:[0-9a-f]{64}\z' -or
        $ExpectedRevision -isnot [string] -or $ExpectedRevision -cnotmatch '\A[a-z0-9][a-z0-9-]{0,62}\z' -or
        $ExpectedFqdn -isnot [string] -or $ExpectedFqdn -cnotmatch '\A[a-z0-9](?:[a-z0-9.-]*[a-z0-9])?\z' -or
        $ConfigurationAttested -isnot [bool]) { throw 'input shape' }

    $prefix = "$($Config.GatewayName)--"
    if (-not $ExpectedRevision.StartsWith($prefix, [StringComparison]::Ordinal)) { throw 'revision binding' }
    $suffix = $ExpectedRevision.Substring($prefix.Length)
    if ($Render.properties.configuration.secrets -isnot [Collections.IList]) { throw 'render secrets' }
    $secrets = @{}
    foreach ($secret in $Render.properties.configuration.secrets) {
        if ($secret -isnot [Collections.IDictionary] -or $secret.name -isnot [string] -or
            $secret.value -isnot [string] -or $secrets.ContainsKey($secret.name)) { throw 'render secrets' }
        $secrets[$secret.name] = $secret.value
    }
    $document = [System.Text.Json.JsonDocument]::Parse($secrets["gateway-config-g$([int]$Config.SecretGeneration)"])
    try { Assert-VLiteGatewayInventoryJsonKeys $document.RootElement } finally { $document.Dispose() }
    # Rebuild from the supplied config and exact render secrets. The builder checks
    # the complete runtime document using New-VLiteHaGatewayConfig and
    # Assert-VLiteHaConfigDocument, including the non-default read policy.
    $generated = New-VLiteHaGatewayTemplate -Config $Config -EnvironmentId $Render.properties.managedEnvironmentId `
        -Secrets $secrets -Revision $suffix -ReaderOnlyQualification
    # Accept the base template and prepare.ps1's tagged fixture, never a mixture.
    # A vlite-session tag is accepted only with -ExpectedSessionId, on the tagged
    # fixture, with exactly that value and no other tag.
    if (-not $sessionBound -and ($Render.tags.Contains('vlite-session') -or $App.tags.Contains('vlite-session'))) { throw 'session tag' }
    if ($sessionBound -or $Render.tags.Contains('vliteHaFixture') -or $Render.tags.Contains('vliteHaQualification') -or
        $App.tags.Contains('vliteHaFixture') -or $App.tags.Contains('vliteHaQualification')) {
        Set-VLiteStandaloneFixtureTags $generated
        if ($sessionBound) { $generated.tags['vlite-session'] = $ExpectedSessionId }
        if (-not (Test-VLiteGatewayInventoryEqual $App.tags $generated.tags)) { throw 'fixture tags' }
    }
    if ($null -ne $ObservationStorageName) {
        Assert-VLiteObservationStorage $Config $ObservationStorageName
        Add-VLiteProcessObservation $generated.properties.template $ObservationStorageName $LaunchLedgerStorageName
    }
    # The caller's -PinGatewayConfig alone selects the pin over the render's own bytes.
    if ($PinGatewayConfig) {
        if ($null -eq $ObservationStorageName -or $null -eq $LaunchLedgerStorageName) { throw 'pin mode' }
        Add-VLiteGatewayConfigPin $generated.properties.template $secrets["gateway-config-g$([int]$Config.SecretGeneration)"]
    }
    if (-not (Test-VLiteGatewayInventoryEqual $Config.Image $ExpectedImage) -or
        -not (Test-VLiteGatewayInventoryEqual $Render $generated)) { throw 'render binding' }

    $p = $App.properties
    if ($p -isnot [Collections.IDictionary] -or $App.id -isnot [string] -or
        -not $App.id.Equals("/subscriptions/$($Config.SubscriptionId)/resourceGroups/$($Config.ResourceGroup)/providers/Microsoft.App/containerApps/$($generated.name)", [StringComparison]::OrdinalIgnoreCase) -or
        -not (Test-VLiteGatewayInventoryEqual $App.name $generated.name) -or
        $App.tags -isnot [Collections.IDictionary] -or
        -not (Test-VLiteGatewayInventoryEqual $App.tags.vliteHaRole 'gateway') -or
        -not (Test-VLiteGatewayInventoryEqual $App.tags.vliteHaDeployment $generated.tags.vliteHaDeployment) -or
        -not (Test-VLiteGatewayInventoryEqual $p.provisioningState 'Succeeded') -or
        -not (Test-VLiteGatewayInventoryEqual $p.latestRevisionName $ExpectedRevision) -or
        -not (Test-VLiteGatewayInventoryEqual $p.latestReadyRevisionName $ExpectedRevision) -or
        -not (Test-VLiteGatewayInventoryEqual $p.configuration.activeRevisionsMode 'Single') -or
        -not (Test-VLiteGatewayInventoryEqual $p.configuration.ingress.fqdn $ExpectedFqdn)) { throw 'app binding' }
    $envId = if ($null -ne $p.managedEnvironmentId) { $p.managedEnvironmentId } else { $p.environmentId }
    if (-not (Test-VLiteGatewayInventoryEqual $envId $generated.properties.managedEnvironmentId) -or
        ($null -ne $p.environmentId -and -not (Test-VLiteGatewayInventoryEqual $p.environmentId $generated.properties.managedEnvironmentId))) {
        throw 'environment binding'
    }
    $ingress = $p.configuration.ingress
    foreach ($field in @('external', 'targetPort', 'transport', 'allowInsecure')) {
        if ($field -eq 'transport' -and (Test-VLiteGatewayInventoryEqual $ingress.transport 'Http') -and
            (Test-VLiteGatewayInventoryEqual $generated.properties.configuration.ingress.transport 'http')) { continue }
        if (-not (Test-VLiteGatewayInventoryEqual $ingress[$field] $generated.properties.configuration.ingress[$field])) { throw 'ingress binding' }
    }
    if ($null -ne $ingress.additionalPortMappings -and
        ($ingress.additionalPortMappings -isnot [Collections.IList] -or $ingress.additionalPortMappings.Count -ne 0)) { throw 'ingress binding' }
    $traffic = $p.configuration.ingress.traffic
    if ($traffic -isnot [Collections.IList] -or $traffic.Count -ne 1 -or
        $traffic[0] -isnot [Collections.IDictionary] -or
        ($traffic[0].weight -isnot [int] -and $traffic[0].weight -isnot [long]) -or $traffic[0].weight -ne 100 -or
        ($traffic[0].Contains('latestRevision') -and $traffic[0].latestRevision -isnot [bool]) -or
        ($null -ne $traffic[0].revisionName -and -not (Test-VLiteGatewayInventoryEqual $traffic[0].revisionName $ExpectedRevision)) -or
        ($null -eq $traffic[0].revisionName -and $traffic[0].latestRevision -cne $true)) { throw 'traffic' }
    Assert-VLiteGatewayInventoryTemplate $p.template $generated.properties.template $ExpectedImage
    $appSecrets = $p.configuration.secrets
    if ($appSecrets -isnot [Collections.IList] -or $appSecrets.Count -ne $secrets.PSBase.Count) { throw 'secret names' }
    $names = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    foreach ($s in $appSecrets) {
        if ($s -isnot [Collections.IDictionary] -or $s.name -isnot [string] -or -not $names.Add($s.name)) { throw 'secret names' }
    }
    foreach ($s in $generated.properties.configuration.secrets) {
        if (-not $names.Contains($s.name)) { throw 'secret names' }
    }
    $minimumLaunches = Assert-VLiteStandaloneReplicas $App $Revisions $ReplicaInventories $generated `
        $ExpectedImage $ExpectedRevision $ObservationStorageName
    $result = [ordered]@{
        status = $(if ($ConfigurationAttested) { 'InventoryValidatedConfigurationAttested' } else { 'PartialConfigurationUnverified' })
        configurationAttestedByCaller = $ConfigurationAttested
        fleetFallbackCounterProven = $false
        qualified = $false
    }
    if ($null -ne $ObservationStorageName) { $result.minimumLaunches = $minimumLaunches }
    if ($sessionBound) { $result.sessionTagBound = $true }
    return $result
}

# Replica init state is not interpreted. The installed writer may list at most
# its one seed-install init container by name; nothing else is accepted.
function Test-VLiteStandaloneReplicaInit($InitContainers, [bool]$InstalledSeedInit) {
    if ($null -eq $InitContainers) { return $true }
    if ($InitContainers -isnot [Collections.IList]) { return $false }
    if ($InitContainers.Count -eq 0) { return $true }
    return $InstalledSeedInit -and $InitContainers.Count -eq 1 -and $InitContainers[0] -is [Collections.IDictionary] -and
        (Test-VLiteGatewayInventoryEqual $InitContainers[0].name 'seed-install')
}

function Assert-VLiteStandaloneReplicas {
    param($App, $Revisions, $ReplicaInventories, $Generated, $ExpectedImage, $ExpectedRevision, $ObservationStorageName, [switch]$InstalledSeedInit)
    $prefix = "$($Generated.name)--"
    $list = Get-VLiteGatewayInventoryList $Revisions
    if ($list.Count -eq 0 -or $ReplicaInventories -isnot [Collections.IList] -or
        $ReplicaInventories.Count -ne $list.Count) { throw 'revision inventory' }
    $seen = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    $activeCount = 0
    $minimumLaunches = [ordered]@{}
    $remainingLaunches = 4096
    foreach ($revision in $list) {
        if ($revision -isnot [Collections.IDictionary] -or $revision.name -isnot [string] -or
            -not $revision.name.StartsWith($prefix, [StringComparison]::Ordinal) -or
            -not $seen.Add($revision.name) -or $revision.id -isnot [string] -or
            -not $revision.id.Equals("$($App.id)/revisions/$($revision.name)", [StringComparison]::OrdinalIgnoreCase) -or
            $revision.properties -isnot [Collections.IDictionary] -or $revision.properties.active -isnot [bool] -or
            ($revision.properties.replicas -isnot [int] -and $revision.properties.replicas -isnot [long]) -or
            $revision.properties.replicas -lt 0) { throw 'revision binding' }
        $rp = $revision.properties
        if ($rp.active) { $activeCount++ }
        if ($revision.name.Equals($ExpectedRevision, [StringComparison]::Ordinal)) {
            $scale = $Generated.properties.template.scale
            $atMax = (Test-VLiteGatewayInventoryEqual $rp.runningState 'RunningAtMaxScale') -and $rp.replicas -eq $scale.maxReplicas
            if (-not $rp.active -or $rp.replicas -lt $scale.minReplicas -or $rp.replicas -gt $scale.maxReplicas -or
                -not (Test-VLiteGatewayInventoryEqual $rp.healthState 'Healthy') -or
                (-not $atMax -and -not (Test-VLiteGatewayInventoryEqual $rp.runningState 'Running')) -or
                -not (Test-VLiteGatewayInventoryEqual $rp.provisioningState 'Provisioned')) { throw 'revision readiness' }
            Assert-VLiteGatewayInventoryTemplate $rp.template $Generated.properties.template $ExpectedImage -InstalledSeedInit:$InstalledSeedInit
        } elseif ($rp.active -or $rp.replicas -ne 0) { throw 'other revision' }
        $inventories = @($ReplicaInventories | Where-Object {
            $_ -is [Collections.IDictionary] -and (Test-VLiteGatewayInventoryEqual $_.revisionName $revision.name)
        })
        if ($inventories.Count -ne 1) { throw 'replica inventory' }
        $replicas = Get-VLiteGatewayInventoryList $inventories[0].inventory
        if ($replicas.Count -ne $rp.replicas) { throw 'replica count' }
        $replicaNames = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
        foreach ($replica in $replicas) {
            if ($replica -isnot [Collections.IDictionary] -or $replica.name -isnot [string] -or
                -not $replica.name.StartsWith("$($revision.name)-", [StringComparison]::Ordinal) -or
                $replica.name.Length -le $revision.name.Length + 1 -or -not $replicaNames.Add($replica.name) -or
                $replica.id -isnot [string] -or -not $replica.id.Equals("$($revision.id)/replicas/$($replica.name)", [StringComparison]::OrdinalIgnoreCase) -or
                $replica.properties -isnot [Collections.IDictionary] -or
                -not (Test-VLiteGatewayInventoryEqual $replica.properties.runningState 'Running') -or
                $replica.properties.containers -isnot [Collections.IList] -or $replica.properties.containers.Count -ne 1 -or
                -not (Test-VLiteStandaloneReplicaInit $replica.properties.initContainers $InstalledSeedInit.IsPresent)) { throw 'replica binding' }
            $c = $replica.properties.containers[0]
            if ($c -isnot [Collections.IDictionary] -or -not (Test-VLiteGatewayInventoryEqual $c.name 'vlite') -or
                -not (Test-VLiteGatewayInventoryEqual $c.runningState 'Running') -or
                $c.ready -isnot [bool] -or -not $c.ready -or $c.started -isnot [bool] -or -not $c.started) { throw 'replica readiness' }
            if ($null -ne $ObservationStorageName) {
                $restarts = $c.restartCount
                if (($restarts -isnot [int] -and $restarts -isnot [long]) -or
                    $restarts -lt 0 -or $restarts -ge $remainingLaunches -or
                    $replica.name.Substring($revision.name.Length + 1) -cnotmatch '\A[a-z0-9-]{1,120}\z') { throw 'replica launch evidence' }
                $minimumLaunches[$replica.name] = 1 + $restarts
                $remainingLaunches -= 1 + $restarts
            }
        }
    }
    if ($activeCount -ne 1 -or -not $seen.Contains($ExpectedRevision)) { throw 'active revisions' }
    return $minimumLaunches
}

function Test-VLiteHaStandaloneGatewayInventory {
    <#
    .SYNOPSIS
    Validates one synthetic gateway inventory without I/O.
    .DESCRIPTION
    Accepts dictionaries or PSCustomObjects, including ConvertFrom-Json output.
    Revision and replica inventories use complete ARM list envelopes, and
    ReplicaInventories associates every revision name with one such envelope.
    ConfigurationAttested is a caller assertion that the actual deployed gateway
    configuration matches the rendered document, not evidence collected here.
    With no such assertion the result is explicitly partial. Neither result
    proves a fleet fallback counter or qualification. Throws a value-free error
    on any malformed or contradictory inventory.
    Optional ExpectedSessionId (canonical lowercase UUID, supplied independently
    of the recording) selects the installed gateway: the tags must be exactly the
    role, deployment and both fixture tags plus vlite-session equal to it. Without
    it, any vlite-session tag is refused. sessionTagBound reports only that tag
    equality, not who installed the gateway or when.
    -PinGatewayConfig (synthetic, ledger-gated observed render only) is the caller's
    selection, never inferred from the recording: the render, app and active
    revision must each end the strict arguments with --require-gateway-config-pin
    and carry VLITE_GATEWAY_CONFIG_SHA256 equal to the lowercase SHA-256 of the
    exact UTF-8 bytes of the render's own gateway-config secret. It binds only
    those configuration bytes and proves neither execution nor qualification.
    #>
    [CmdletBinding()]
    param(
        $App, $Revisions, $ReplicaInventories, $Render, $Config,
        $ExpectedImage, $ExpectedRevision, $ExpectedFqdn,
        $ConfigurationAttested = $false, $ObservationStorageName, $LaunchLedgerStorageName, $ExpectedSessionId,
        [switch]$PinGatewayConfig
    )
    try {
        if ($PSBoundParameters.ContainsKey('LaunchLedgerStorageName')) {
            if ($null -eq $ObservationStorageName) { throw 'missing observation mapping' }
            Assert-VLiteLaunchLedgerStorage $Config $LaunchLedgerStorageName
        }
        $session = @{}
        if ($PSBoundParameters.ContainsKey('ExpectedSessionId')) { $session.ExpectedSessionId = $ExpectedSessionId }
        Assert-VLiteGatewayInventoryCore @session -App (ConvertTo-VLiteGatewayInventoryObject $App) `
            -Revisions (ConvertTo-VLiteGatewayInventoryObject $Revisions) `
            -ReplicaInventories (ConvertTo-VLiteGatewayInventoryObject $ReplicaInventories) `
            -Render (ConvertTo-VLiteGatewayInventoryObject $Render) -Config (ConvertTo-VLiteGatewayInventoryObject $Config) `
            -ExpectedImage $ExpectedImage -ExpectedRevision $ExpectedRevision `
            -ExpectedFqdn $ExpectedFqdn -ConfigurationAttested $ConfigurationAttested -ObservationStorageName $ObservationStorageName `
            -LaunchLedgerStorageName $LaunchLedgerStorageName -PinGatewayConfig:$PinGatewayConfig
    } catch {
        throw 'gateway_inventory_refused: invalid, incomplete, or contradictory evidence; details withheld.'
    }
}
