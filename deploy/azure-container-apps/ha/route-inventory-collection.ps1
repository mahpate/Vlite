#Requires -Version 7.2
# Read-only route_inventory evidence collector for the HA qualification protocol
# (design-tenant-provisioning PRD section 15, "Executable HA qualification evidence protocol").
#
# For one explicit subscription / resource group / managed environment it issues exactly one ARM
# GET of the environment's HTTP route configurations
# (Microsoft.App/managedEnvironments/{env}/httpRouteConfigs, api-version 2026-07-01) through an
# injected transport and returns a vlite.ha-qualification-evidence/1 envelope for the
# route_inventory gate. Routes are recorded by name and id only. Inputs are validated before any
# network call; a non-200 status, oversized, non-JSON or duplicate-key body, a continuation link,
# or any route not provably under this exact environment throws a coded refusal; there is no
# partial or success-shaped failure result.
#
# The envelope is evidence, not qualification: the protocol still blocks overall, nothing here
# writes, deploys or calls Azure itself, deploy.ps1 does not reference this file, and
# Assert-VLiteHaQualification still refuses. A live caller must supply a transport whose Get
# performs an authenticated, bounded ARM GET returning @{ StatusCode = <int>; Body = <string> }
# (for example the Get of New-VLiteHaSecretProjectionCollectionTransport); live collection has not
# been exercised.

$script:VLiteHaRouteInventoryApiVersion = '2026-07-01'
$script:VLiteHaRouteInventoryMaxBytes = 1048576
$script:VLiteHaRouteInventoryCollectorPath = $PSCommandPath

function Test-VLiteHaRouteInventoryUniqueJson([System.Text.Json.JsonElement]$Element) {
    switch ($Element.ValueKind) {
        ([System.Text.Json.JsonValueKind]::Object) {
            $seen = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
            foreach ($property in $Element.EnumerateObject()) {
                if (-not $seen.Add($property.Name)) { return $false }
                if (-not (Test-VLiteHaRouteInventoryUniqueJson $property.Value)) { return $false }
            }
        }
        ([System.Text.Json.JsonValueKind]::Array) {
            foreach ($item in $Element.EnumerateArray()) {
                if (-not (Test-VLiteHaRouteInventoryUniqueJson $item)) { return $false }
            }
        }
    }
    $true
}

function ConvertTo-VLiteHaRouteInventoryObservation([string]$EnvironmentId, $Response) {
    $incomplete = 'route_inventory_collection_incomplete'
    if ($null -eq $Response -or $Response.StatusCode -isnot [int]) {
        throw 'route_inventory_collection_unavailable: ARM GET returned no status; details are withheld.'
    }
    if ($Response.StatusCode -ne 200) {
        throw 'route_inventory_collection_unavailable: ARM GET did not return HTTP 200.'
    }
    if ($Response.Body -isnot [string] -or
        [Text.Encoding]::UTF8.GetByteCount($Response.Body) -gt $script:VLiteHaRouteInventoryMaxBytes) {
        throw "${incomplete}: ARM response is missing or exceeds the bounded size."
    }
    $refusal = "${incomplete}: ARM response is not one unique-key JSON object; contents are withheld."
    # Fields are read from the System.Text.Json document itself, not PowerShell's JSON cmdlet: the
    # script declares PowerShell 7.2, whose cmdlet has no date-kind switch (added in 7.5) and
    # coerces date-like strings. Only JSON strings are accepted for route fields and the
    # continuation link.
    $string = [System.Text.Json.JsonValueKind]::String
    try { $document = [System.Text.Json.JsonDocument]::Parse($Response.Body) } catch { throw $refusal }
    try {
        $root = $document.RootElement
        if ($root.ValueKind -ne [System.Text.Json.JsonValueKind]::Object -or
            -not (Test-VLiteHaRouteInventoryUniqueJson $root)) {
            throw $refusal
        }
        # Unique keys are already enforced case-insensitively; match nextLink the same way.
        foreach ($property in $root.EnumerateObject()) {
            if ([StringComparer]::OrdinalIgnoreCase.Equals($property.Name, 'nextLink') -and
                $property.Value.ValueKind -ne [System.Text.Json.JsonValueKind]::Null -and
                -not ($property.Value.ValueKind -eq $string -and $property.Value.GetString().Length -eq 0)) {
                throw "${incomplete}: continuation link present; a paged list is not a complete observation."
            }
        }
        $list = [System.Text.Json.JsonElement]::new()
        if (-not $root.TryGetProperty('value', [ref]$list) -or $list.ValueKind -ne [System.Text.Json.JsonValueKind]::Array) {
            throw "${incomplete}: ARM list lacks a value array."
        }
        $prefix = "$EnvironmentId/httpRouteConfigs/"
        $routes = foreach ($item in $list.EnumerateArray()) {
            $name = [System.Text.Json.JsonElement]::new()
            $id = [System.Text.Json.JsonElement]::new()
            if ($item.ValueKind -ne [System.Text.Json.JsonValueKind]::Object -or
                -not $item.TryGetProperty('name', [ref]$name) -or $name.ValueKind -ne $string -or
                -not $item.TryGetProperty('id', [ref]$id) -or $id.ValueKind -ne $string) {
                throw "${incomplete}: a route is not identifiable under this exact environment."
            }
            $routeName = $name.GetString()
            $routeId = $id.GetString()
            if ([string]::IsNullOrWhiteSpace($routeName) -or $routeName.Contains('/') -or
                -not [StringComparer]::OrdinalIgnoreCase.Equals($routeId, $prefix + $routeName)) {
                throw "${incomplete}: a route is not identifiable under this exact environment."
            }
            [ordered]@{ name = $routeName; id = $routeId }
        }
    } finally { $document.Dispose() }
    @{ httpStatus = 200; routes = @($routes); nextLink = $null; environmentId = $EnvironmentId }
}

function Invoke-VLiteHaRouteInventoryCollection {
    param(
        [Parameter(Mandatory)][AllowEmptyString()][string]$SubscriptionId,
        [Parameter(Mandatory)][AllowEmptyString()][string]$ResourceGroup,
        [Parameter(Mandatory)][AllowEmptyString()][string]$EnvironmentName,
        [Parameter(Mandatory)][AllowEmptyString()][string]$DeploymentId,
        # Immutable source identity: <registry>/<repository>@sha256:<64 lowercase hex>, no tag.
        [Parameter(Mandatory)][AllowEmptyString()][string]$ImageDigest,
        [Parameter(Mandatory)][hashtable]$Transport,
        [DateTimeOffset]$Now = [DateTimeOffset]::UtcNow
    )
    $invalid = 'route_inventory_collection_target_invalid'
    if ($SubscriptionId -cnotmatch '^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$') {
        throw "${invalid}: an explicit lowercase subscription GUID is required."
    }
    if ($ResourceGroup -cnotmatch '^[A-Za-z0-9._()-]{1,90}$' -or $ResourceGroup.EndsWith('.') -or $ResourceGroup.Contains('..')) {
        throw "${invalid}: resource group name is unsafe."
    }
    if ($EnvironmentName -cnotmatch '^[a-z][a-z0-9-]{1,30}[a-z0-9]$' -or $EnvironmentName.Contains('--')) {
        throw "${invalid}: environment name is invalid."
    }
    if ($DeploymentId -cnotmatch '^[a-zA-Z0-9][a-zA-Z0-9_.-]*$' -or $DeploymentId.EndsWith('.')) {
        throw "${invalid}: DeploymentId is unsafe."
    }
    if ($ImageDigest -cnotmatch '^[a-z0-9]([a-z0-9-]*[a-z0-9])?(\.[a-z0-9]([a-z0-9-]*[a-z0-9])?)+(:[0-9]{1,5})?(/[a-z0-9]+([._-][a-z0-9]+)*)+@sha256:[0-9a-f]{64}$') {
        throw "${invalid}: the image must be a registry-qualified, tag-free sha256 digest reference."
    }
    if ($Transport.Get -isnot [scriptblock]) {
        throw 'route_inventory_collection_transport_invalid: a Get transport is required.'
    }

    $environmentId = "/subscriptions/$SubscriptionId/resourceGroups/$ResourceGroup/providers/Microsoft.App/managedEnvironments/$EnvironmentName"
    try { $response = & $Transport.Get "$environmentId/httpRouteConfigs?api-version=$($script:VLiteHaRouteInventoryApiVersion)" } catch {
        throw 'route_inventory_collection_unavailable: ARM GET failed; details are withheld.'
    }
    $observation = ConvertTo-VLiteHaRouteInventoryObservation $environmentId $response
    $collectorSha256 = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData(
        [IO.File]::ReadAllBytes($script:VLiteHaRouteInventoryCollectorPath))).ToLowerInvariant()
    [ordered]@{
        schema = 'vlite.ha-qualification-evidence/1'
        gate = 'route_inventory'
        deploymentId = $DeploymentId
        imageDigest = $ImageDigest
        collectedAt = $Now.ToString('o')
        collector = [ordered]@{ name = 'route-inventory-collection'; version = '1'; sha256 = $collectorSha256 }
        observation = $observation
    }
}
