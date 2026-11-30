# Target-bound, name-only ACA secret observation for recovery. This performs one ARM GET and
# never returns, logs or persists secret values; it does not apply or qualify app revisions.
. (Join-Path $PSScriptRoot 'secret-materialization.ps1')

$script:VLiteHaSecretObservationApiVersion = '2026-07-01'
$script:VLiteHaSecretObservationMaxResponseBytes = 1048576

function Get-VLiteHaSecretObservationJsonObject {
    param(
        [Parameter(Mandatory)][System.Text.Json.JsonElement]$Parent,
        [Parameter(Mandatory)][string]$Name
    )
    $value = [System.Text.Json.JsonElement]::new()
    if (-not $Parent.TryGetProperty($Name, [ref]$value) -or
        $value.ValueKind -ne [System.Text.Json.JsonValueKind]::Object) {
        throw 'secret_observation_incomplete: ARM response lacks a required object.'
    }
    $value
}

function Get-VLiteHaSecretObservationJsonString {
    param(
        [Parameter(Mandatory)][System.Text.Json.JsonElement]$Parent,
        [Parameter(Mandatory)][string]$Name
    )
    $value = [System.Text.Json.JsonElement]::new()
    if (-not $Parent.TryGetProperty($Name, [ref]$value) -or
        $value.ValueKind -ne [System.Text.Json.JsonValueKind]::String) {
        throw 'secret_observation_incomplete: ARM response lacks a required string.'
    }
    $value.GetString()
}

function ConvertFrom-VLiteHaSecretNameArmResponse {
    param(
        [Parameter(Mandatory)][int]$StatusCode,
        [Parameter(Mandatory)][string]$Body,
        [Parameter(Mandatory)]$Plan,
        [Parameter(Mandatory)][string]$ResourceId
    )
    Assert-VLiteHaSecretMaterializationPlan $Plan | Out-Null
    if ($StatusCode -eq 404) {
        # Only the exact ARM ResourceNotFound code proves the bound app is absent; any other 404
        # (for example ResourceGroupNotFound) is a target problem, not an absence observation.
        $code = $null
        try {
            $errorDocument = [System.Text.Json.JsonDocument]::Parse($Body)
            try {
                $errorRoot = $errorDocument.RootElement
                $errorObject = [System.Text.Json.JsonElement]::new()
                $codeElement = [System.Text.Json.JsonElement]::new()
                if ($errorRoot.ValueKind -eq [System.Text.Json.JsonValueKind]::Object -and
                    $errorRoot.TryGetProperty('error', [ref]$errorObject) -and
                    $errorObject.ValueKind -eq [System.Text.Json.JsonValueKind]::Object -and
                    $errorObject.TryGetProperty('code', [ref]$codeElement) -and
                    $codeElement.ValueKind -eq [System.Text.Json.JsonValueKind]::String) {
                    $code = $codeElement.GetString()
                }
            } finally { $errorDocument.Dispose() }
        } catch { $code = $null }
        if ($code -cne 'ResourceNotFound') {
            throw 'secret_observation_unavailable: ARM GET returned 404 without an exact ResourceNotFound code.'
        }
        return [ordered]@{
            schema = 'vlite.ha-secret-name-observation/1'
            statusCode = 404
            complete = $true
            deploymentId = $Plan.binding.deploymentId
            appName = $Plan.binding.appName
            environmentId = $Plan.binding.environmentId
            names = @()
        }
    }
    if ($StatusCode -ne 200) {
        throw 'secret_observation_unavailable: ARM GET did not return HTTP 200.'
    }
    if ([Text.Encoding]::UTF8.GetByteCount($Body) -gt $script:VLiteHaSecretObservationMaxResponseBytes) {
        throw 'secret_observation_incomplete: ARM response exceeds the bounded size.'
    }
    try {
        $document = [System.Text.Json.JsonDocument]::Parse($Body)
    } catch {
        throw 'secret_observation_incomplete: ARM response is not valid JSON; contents are withheld.'
    }
    try {
        $root = $document.RootElement
        if ($root.ValueKind -ne [System.Text.Json.JsonValueKind]::Object) {
            throw 'secret_observation_incomplete: ARM response root is not an object.'
        }
        $id = Get-VLiteHaSecretObservationJsonString $root 'id'
        if (-not [StringComparer]::OrdinalIgnoreCase.Equals($id, $ResourceId)) {
            throw 'secret_observation_binding_mismatch: ARM resource ID differs from the requested app.'
        }
        $properties = Get-VLiteHaSecretObservationJsonObject $root 'properties'
        $environmentId = Get-VLiteHaSecretObservationJsonString $properties 'environmentId'
        if (-not [StringComparer]::OrdinalIgnoreCase.Equals($environmentId, $Plan.binding.environmentId)) {
            throw 'secret_observation_binding_mismatch: ACA environment differs from the pinned plan.'
        }
        $tags = Get-VLiteHaSecretObservationJsonObject $root 'tags'
        $deploymentId = Get-VLiteHaSecretObservationJsonString $tags 'vliteHaDeployment'
        $role = Get-VLiteHaSecretObservationJsonString $tags 'vliteHaRole'
        if ($deploymentId -cne $Plan.binding.deploymentId -or $role -cne $Plan.binding.role) {
            throw 'secret_observation_binding_mismatch: deployment or role tag differs from the pinned plan.'
        }
        $nextLink = [System.Text.Json.JsonElement]::new()
        if ($root.TryGetProperty('nextLink', [ref]$nextLink) -and
            $nextLink.ValueKind -ne [System.Text.Json.JsonValueKind]::Null -and
            ($nextLink.ValueKind -ne [System.Text.Json.JsonValueKind]::String -or
                -not [string]::IsNullOrEmpty($nextLink.GetString()))) {
            throw 'secret_observation_incomplete: unexpected continuation link in resource GET.'
        }
        $configuration = Get-VLiteHaSecretObservationJsonObject $properties 'configuration'
        $secrets = [System.Text.Json.JsonElement]::new()
        if (-not $configuration.TryGetProperty('secrets', [ref]$secrets) -or
            $secrets.ValueKind -ne [System.Text.Json.JsonValueKind]::Array) {
            throw 'secret_observation_incomplete: ARM response lacks the complete secret-name array.'
        }
        $names = [Collections.Generic.List[string]]::new()
        $seen = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
        foreach ($secret in $secrets.EnumerateArray()) {
            if ($secret.ValueKind -ne [System.Text.Json.JsonValueKind]::Object) {
                throw 'secret_observation_incomplete: secret metadata entry is not an object.'
            }
            foreach ($property in $secret.EnumerateObject()) {
                if ($property.Name -ieq 'value') {
                    throw 'secret_observation_value_field_refused: ARM response unexpectedly contains a value field.'
                }
            }
            $name = Get-VLiteHaSecretObservationJsonString $secret 'name'
            if ([string]::IsNullOrWhiteSpace($name) -or -not $seen.Add($name)) {
                throw 'secret_observation_incomplete: secret names are empty or duplicated.'
            }
            $names.Add($name)
        }
        [ordered]@{
            schema = 'vlite.ha-secret-name-observation/1'
            statusCode = 200
            complete = $true
            deploymentId = $Plan.binding.deploymentId
            appName = $Plan.binding.appName
            environmentId = $Plan.binding.environmentId
            names = @($names)
        }
    } finally {
        $document.Dispose()
    }
}

function Get-VLiteHaSecretObservationUri {
    param([Parameter(Mandatory)][string]$ResourceId)
    # Braces are required: PowerShell otherwise reads `$ResourceId?api` as one variable name.
    [Uri]::new("https://management.azure.com${ResourceId}?api-version=$($script:VLiteHaSecretObservationApiVersion)")
}

function Get-VLiteHaSecretNameObservation {
    param(
        [Parameter(Mandatory)][string]$StateDirectory,
        [Parameter(Mandatory)]$Plan,
        [Parameter(Mandatory)][string]$SubscriptionId,
        [Parameter(Mandatory)][string]$ResourceGroup,
        [ValidateRange(1, 120)][int]$TimeoutSeconds = 30
    )
    Assert-VLiteHaSecretMaterializationPlan $Plan | Out-Null
    Assert-VLiteHaMaterializationStateCurrent $StateDirectory $Plan
    if ($SubscriptionId -cnotmatch '^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}$' -or
        $ResourceGroup -cnotmatch '^[A-Za-z0-9._()-]{1,90}$' -or
        $Plan.binding.appName -cnotmatch '^[a-z0-9](?:[a-z0-9-]{0,30}[a-z0-9])?$') {
        throw 'secret_observation_binding_mismatch: explicit Azure subscription and resource group are required.'
    }
    $fullStateDirectory = [IO.Path]::GetFullPath($StateDirectory)
    $parent = Split-Path -Parent $fullStateDirectory
    $stateResourceGroup = Split-Path -Leaf $parent
    $stateSubscription = Split-Path -Leaf (Split-Path -Parent $parent)
    $stateRoot = Split-Path -Leaf (Split-Path -Parent (Split-Path -Parent $parent))
    $pathComparison = if ($IsWindows) { [StringComparison]::OrdinalIgnoreCase } else { [StringComparison]::Ordinal }
    if (-not [string]::Equals((Split-Path -Leaf $fullStateDirectory), $Plan.binding.deploymentId, [StringComparison]::Ordinal) -or
        -not [string]::Equals($stateResourceGroup, $ResourceGroup, $pathComparison) -or
        -not [string]::Equals($stateSubscription, $SubscriptionId, $pathComparison) -or
        -not [string]::Equals($stateRoot, 'azure-ha', $pathComparison)) {
        throw 'secret_observation_binding_mismatch: private state path differs from the explicit Azure target.'
    }

    $resourceId = "/subscriptions/$SubscriptionId/resourceGroups/$ResourceGroup/providers/Microsoft.App/containerApps/$($Plan.binding.appName)"
    $uri = Get-VLiteHaSecretObservationUri $resourceId
    $tokenOutput = & az account get-access-token --subscription $SubscriptionId `
        --resource 'https://management.azure.com/' --query accessToken --output tsv --only-show-errors 2>$null
    if ($LASTEXITCODE -ne 0) {
        throw 'secret_observation_unavailable: Azure CLI could not acquire an ARM token for the explicit subscription.'
    }
    $token = ($tokenOutput -join '').Trim()
    if ([string]::IsNullOrWhiteSpace($token)) {
        throw 'secret_observation_unavailable: Azure CLI returned no ARM token.'
    }

    $handler = [Net.Http.HttpClientHandler]::new()
    $handler.AllowAutoRedirect = $false
    $client = [Net.Http.HttpClient]::new($handler)
    $client.Timeout = [TimeSpan]::FromSeconds($TimeoutSeconds)
    $request = [Net.Http.HttpRequestMessage]::new([Net.Http.HttpMethod]::Get, $uri)
    $request.Headers.Authorization = [Net.Http.Headers.AuthenticationHeaderValue]::new('Bearer', $token)
    $request.Headers.Accept.ParseAdd('application/json')
    try {
        try {
            $response = $client.SendAsync($request, [Net.Http.HttpCompletionOption]::ResponseHeadersRead).
                GetAwaiter().GetResult()
        } catch {
            throw 'secret_observation_unavailable: ARM GET failed; response details are withheld.'
        }
        try {
            $status = [int]$response.StatusCode
            if ($status -ne 200 -and $status -ne 404) {
                throw 'secret_observation_unavailable: ARM GET did not return HTTP 200.'
            }
            $length = $response.Content.Headers.ContentLength
            if ($null -ne $length -and $length -gt $script:VLiteHaSecretObservationMaxResponseBytes) {
                throw 'secret_observation_incomplete: ARM response exceeds the bounded size.'
            }
            try {
                $body = $response.Content.ReadAsStringAsync().GetAwaiter().GetResult()
            } catch {
                throw 'secret_observation_unavailable: ARM response body could not be read.'
            }
            ConvertFrom-VLiteHaSecretNameArmResponse -StatusCode $status -Body $body -Plan $Plan -ResourceId $resourceId
        } finally {
            $response.Dispose()
        }
    } finally {
        $token = $null
        $request.Dispose()
        $client.Dispose()
        $handler.Dispose()
    }
}
