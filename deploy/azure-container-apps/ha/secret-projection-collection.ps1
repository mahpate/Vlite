#Requires -Version 7.2
# Plan-bound, read-only ACA per-replica collector for the value-free /ready secret-projection
# witness (design-tenant-provisioning PRD section 15).
#
# For one Writer or Reader materialization plan it: validates the plan, the private state it was
# derived from, and the explicit subscription/resource-group/state-path target before any network
# call (including a registry-qualified, tag-free sha256 image digest as source identity); reads
# the exact app (environment, deployment and role tags, Single revision mode, one `vlite`
# container running exactly that image digest with the plan's projection env binding, latest ==
# latest ready revision), the revision list (exactly that one active revision, whose template
# runs the same digest, healthy and running; no other revision holding
# replicas) and its replica list (nonempty, complete against the revision's replica count, every
# replica Running with one started, ready `vlite` container); acquires the ACA exec token
# (POST getAuthToken, the only non-GET); runs the in-image loopback probe
# /usr/local/bin/vlite-ready-probe (src/bin/vlite-ready-probe.rs) inside each exact replica over
# ACA exec; accepts only one clean probe line of stdout per replica and validates it against the
# same plan with Test-VLiteHaSecretProjectionReport; then re-reads app, revisions and replicas and
# requires the identical revision and replica set (names, creation times, container IDs and
# restart counts).
#
# Every uncertainty throws; there is no partial or success-shaped failure result. The result is
# value-free, marked CollectedNotQualified with qualified=$false and action=Stop: it is evidence
# for the qualification protocol, not qualification. Exec frames carry only the probe line (names
# and digests); the exec token is never returned or logged. Nothing here reads secret values,
# calls listSecrets, writes, deploys, or changes Assert-VLiteHaQualification; deploy.ps1 does not
# reference this file.
. (Join-Path $PSScriptRoot 'secret-application.ps1')
. (Join-Path $PSScriptRoot 'secret-projection.ps1')

$script:VLiteHaCollectionArmMaxBytes = 1048576
$script:VLiteHaCollectionStdoutMaxBytes = 4096
$script:VLiteHaCollectionExecMaxBytes = 65536
$script:VLiteHaReadyProbeCommand = '/usr/local/bin/vlite-ready-probe'
$script:VLiteHaReadyProbeMarker = 'vlite.ha-ready-probe/1 '

function ConvertFrom-VLiteHaJsonElement([System.Text.Json.JsonElement]$Element) {
    # Builds the same shapes ConvertFrom-Json -AsHashtable would (case-insensitive dictionaries,
    # object[] arrays, int/long numbers) without its date coercion: every JSON string stays the
    # exact string, on every PowerShell 7.2+ host (-DateKind needs 7.5). Duplicate keys, including
    # case variants that one dictionary cannot hold, throw instead of keeping the last value.
    switch ($Element.ValueKind) {
        ([System.Text.Json.JsonValueKind]::Object) {
            $map = [Collections.Specialized.OrderedDictionary]::new([StringComparer]::OrdinalIgnoreCase)
            foreach ($property in $Element.EnumerateObject()) {
                if ($map.Contains($property.Name)) { throw 'duplicate JSON key' }
                $map.Add($property.Name, (ConvertFrom-VLiteHaJsonElement $property.Value))
            }
            return , $map
        }
        ([System.Text.Json.JsonValueKind]::Array) {
            $items = [Collections.Generic.List[object]]::new()
            foreach ($item in $Element.EnumerateArray()) { $items.Add((ConvertFrom-VLiteHaJsonElement $item)) }
            return , $items.ToArray()
        }
        ([System.Text.Json.JsonValueKind]::String) { return $Element.GetString() }
        ([System.Text.Json.JsonValueKind]::Number) {
            [long]$whole = 0
            if ($Element.TryGetInt64([ref]$whole)) {
                if ($whole -ge [int]::MinValue -and $whole -le [int]::MaxValue) { return [int]$whole }
                return $whole
            }
            return $Element.GetDouble()
        }
        ([System.Text.Json.JsonValueKind]::True) { return $true }
        ([System.Text.Json.JsonValueKind]::False) { return $false }
        ([System.Text.Json.JsonValueKind]::Null) { return $null }
    }
    throw 'unsupported JSON value'
}

function ConvertFrom-VLiteHaCollectionJson([string]$Text, [string]$Refusal) {
    # One strict System.Text.Json parse (no comments, trailing commas or duplicate keys) into a
    # top-level dictionary; anything else is the caller's refusal.
    try {
        $document = [System.Text.Json.JsonDocument]::Parse($Text)
    } catch { throw $Refusal }
    try {
        if ($document.RootElement.ValueKind -ne [System.Text.Json.JsonValueKind]::Object) { throw $Refusal }
        try { $value = ConvertFrom-VLiteHaJsonElement $document.RootElement } catch { throw $Refusal }
    } finally { $document.Dispose() }
    , $value
}

function Invoke-VLiteHaCollectionArmGet($Transport, [string]$Path) {
    try { $response = & $Transport.Get $Path } catch {
        throw 'secret_projection_collection_unavailable: ARM GET failed; response details are withheld.'
    }
    if ($null -eq $response -or $response.StatusCode -isnot [int] -or $response.StatusCode -ne 200) {
        throw 'secret_projection_collection_unavailable: ARM GET did not return HTTP 200.'
    }
    if ($response.Body -isnot [string] -or
        [Text.Encoding]::UTF8.GetByteCount($response.Body) -gt $script:VLiteHaCollectionArmMaxBytes) {
        throw 'secret_projection_collection_incomplete: ARM response is missing or exceeds the bounded size.'
    }
    $value = ConvertFrom-VLiteHaCollectionJson $response.Body 'secret_projection_collection_incomplete: ARM response is not one unique-key JSON object; contents are withheld.'
    if ($value.Contains('nextLink') -and -not [string]::IsNullOrEmpty([string]$value.nextLink)) {
        throw 'secret_projection_collection_incomplete: unexpected continuation link; a paged list is not a complete observation.'
    }
    $value
}

function Get-VLiteHaCollectionList($Value) {
    if ($Value -isnot [Collections.IDictionary] -or -not $Value.Contains('value') -or
        ($null -ne $Value.value -and $Value.value -isnot [Collections.IList])) {
        throw 'secret_projection_collection_incomplete: ARM list lacks a value array.'
    }
    @($Value.value)
}

function Test-VLiteHaCollectionName([string]$Name, [string]$Prefix) {
    $Name -cmatch '^[a-z0-9][a-z0-9-]{0,252}$' -and $Name.Length -gt $Prefix.Length -and $Name.StartsWith($Prefix, [StringComparison]::Ordinal)
}

function Test-VLiteHaCollectionImageContainers($Containers, [string]$Image) {
    # Exactly one `vlite` container whose image string is byte-identical to the pinned digest ref.
    $list = @($Containers)
    $list.Count -eq 1 -and $list[0] -is [Collections.IDictionary] -and $list[0].name -ceq 'vlite' -and
        $list[0].image -is [string] -and $list[0].image -ceq $Image
}

function Get-VLiteHaCollectionSnapshot($Transport, [string]$AppPath, $Plan, [string]$Query, [string]$Image) {
    $mismatch = 'secret_projection_collection_binding_mismatch: the live app differs from the pinned plan.'
    $imageMismatch = 'secret_projection_collection_image_mismatch: the app or active revision does not run exactly the pinned image digest.'
    $settle = 'secret_projection_collection_not_settled: the app has no single settled latest ready revision.'
    $app = Invoke-VLiteHaCollectionArmGet $Transport "$AppPath$Query"
    $properties = $app.properties
    if ($app.id -isnot [string] -or -not [StringComparer]::OrdinalIgnoreCase.Equals($app.id, $AppPath) -or
        $app.name -cne $Plan.binding.appName -or $properties -isnot [Collections.IDictionary] -or
        $app.tags -isnot [Collections.IDictionary] -or
        $app.tags.vliteHaDeployment -cne $Plan.binding.deploymentId -or $app.tags.vliteHaRole -cne $Plan.binding.role) {
        throw $mismatch
    }
    $environment = if ($properties.managedEnvironmentId -is [string]) { $properties.managedEnvironmentId } else { $properties.environmentId }
    if ($environment -isnot [string] -or -not [StringComparer]::OrdinalIgnoreCase.Equals($environment, $Plan.binding.environmentId)) {
        throw $mismatch
    }
    if ($properties.configuration -isnot [Collections.IDictionary] -or $properties.configuration.activeRevisionsMode -cne 'Single') {
        throw 'secret_projection_collection_revision_mode_refused: activeRevisionsMode must be Single.'
    }
    $containers = @($properties.template.containers)
    if ($properties.template -isnot [Collections.IDictionary] -or $containers.Count -ne 1 -or
        $containers[0] -isnot [Collections.IDictionary] -or $containers[0].name -cne 'vlite' -or
        -not (Test-VLiteHaSecretProjectionEnv $Plan @(@($containers[0].env) | Where-Object { $_.name -clike 'VLITE_HA_PROJECTION_*' })) -or
        @(@($containers[0].env) | Where-Object { $_ -isnot [Collections.IDictionary] }).Count) {
        throw $mismatch
    }
    if (-not (Test-VLiteHaCollectionImageContainers $containers $Image)) { throw $imageMismatch }
    $revision = $properties.latestReadyRevisionName
    if ($properties.provisioningState -cne 'Succeeded' -or $revision -isnot [string] -or
        -not (Test-VLiteHaCollectionName $revision "$($Plan.binding.appName)--") -or
        $properties.latestRevisionName -cne $revision) {
        throw $settle
    }

    $revisions = @(Get-VLiteHaCollectionList (Invoke-VLiteHaCollectionArmGet $Transport "$AppPath/revisions$Query"))
    $active = @($revisions | Where-Object { $_ -is [Collections.IDictionary] -and $_.properties.active -eq $true })
    if ($active.Count -ne 1 -or $active[0].name -cne $revision) {
        throw 'secret_projection_collection_revision_refused: exactly the latest ready revision must be active.'
    }
    foreach ($other in $revisions) {
        if ($other -isnot [Collections.IDictionary] -or $other.properties -isnot [Collections.IDictionary] -or
            ($other.name -cne $revision -and ($other.properties.replicas -isnot [long] -and $other.properties.replicas -isnot [int] -or
                $other.properties.replicas -ne 0))) {
            throw 'secret_projection_collection_revision_refused: another revision still holds replicas.'
        }
    }
    $current = $active[0].properties
    # The app template is the desired state; the active revision template is what its replicas run.
    if ($current.template -isnot [Collections.IDictionary] -or
        -not (Test-VLiteHaCollectionImageContainers $current.template.containers $Image)) {
        throw $imageMismatch
    }
    if ($current.healthState -cne 'Healthy' -or $current.runningState -cne 'Running' -or $current.provisioningState -cne 'Provisioned') {
        throw $settle
    }
    $expectedCount = $current.replicas
    if (($expectedCount -isnot [long] -and $expectedCount -isnot [int]) -or $expectedCount -lt 1) {
        throw 'secret_projection_collection_replica_set_incomplete: the revision reports no running replica.'
    }

    $replicas = @(Get-VLiteHaCollectionList (Invoke-VLiteHaCollectionArmGet $Transport "$AppPath/revisions/$revision/replicas$Query"))
    if ($replicas.Count -ne $expectedCount) {
        throw 'secret_projection_collection_replica_set_incomplete: the replica list differs from the revision replica count.'
    }
    $seen = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    $entries = foreach ($replica in $replicas) {
        if ($replica -isnot [Collections.IDictionary] -or $replica.properties -isnot [Collections.IDictionary] -or
            $replica.name -isnot [string] -or -not (Test-VLiteHaCollectionName $replica.name "$revision-") -or
            -not $seen.Add($replica.name) -or @($replica.properties.initContainers).Where({ $null -ne $_ }).Count) {
            throw $mismatch
        }
        $replicaContainers = @($replica.properties.containers)
        if ($replicaContainers.Count -ne 1 -or $replicaContainers[0] -isnot [Collections.IDictionary] -or
            $replicaContainers[0].name -cne 'vlite') {
            throw $mismatch
        }
        $container = $replicaContainers[0]
        if ($replica.properties.runningState -cne 'Running' -or $container.runningState -cne 'Running' -or
            $container.ready -ne $true -or $container.started -ne $true -or $container.ready -isnot [bool] -or $container.started -isnot [bool]) {
            throw "secret_projection_collection_replica_not_running: replica $($replica.name) is not a Running, ready replica."
        }
        $endpoint = $null
        $prefix = "$AppPath/revisions/$revision/replicas/$($replica.name)/" -replace '/providers/Microsoft\.App/containerApps/', '/containerApps/'
        if ($container.logStreamEndpoint -isnot [string] -or
            -not [Uri]::TryCreate($container.logStreamEndpoint, [UriKind]::Absolute, [ref]$endpoint) -or
            $endpoint.Scheme -cne 'https' -or -not $endpoint.IsDefaultPort -or -not [string]::IsNullOrEmpty($endpoint.UserInfo) -or
            $endpoint.Host -cnotmatch '^[a-z0-9-]+(\.[a-z0-9-]+)*\.azurecontainerapps\.dev$' -or
            -not $endpoint.AbsolutePath.StartsWith($prefix, [StringComparison]::OrdinalIgnoreCase)) {
            throw "secret_projection_collection_endpoint_refused: replica $($replica.name) has no exact ACA exec endpoint."
        }
        [ordered]@{
            name = $replica.name; host = $endpoint.Host
            identity = "$($replica.name)|$($replica.properties.createdTime)|$($container.containerId)|$($container.restartCount)"
        }
    }
    $entries = @($entries | Sort-Object -Property { $_.name } -CaseSensitive)
    [ordered]@{
        revision = $revision
        replicas = $entries
        fingerprint = (@("$revision|$($properties.latestRevisionName)|$expectedCount|$Image") + @($entries | ForEach-Object { $_.identity })) -join "`n"
    }
}

function ConvertFrom-VLiteHaReadyProbeFrames($Frames, $Plan, [string]$Replica) {
    $failed = "secret_projection_collection_exec_failed: exec on replica $Replica did not return only probe stdout; output is withheld."
    $invalid = "secret_projection_collection_report_invalid: replica $Replica did not return one bounded probe line; output is withheld."
    $stdout = [IO.MemoryStream]::new()
    $total = 0
    foreach ($frame in @($Frames)) {
        if ($frame -isnot [byte[]] -or $frame.Length -lt 1) { throw $failed }
        $total += $frame.Length
        if ($total -gt $script:VLiteHaCollectionExecMaxBytes) { throw $invalid }
        switch ($frame[0]) {
            1 { continue }  # proxy information (for example, "connected"): not command output.
            0 {
                if ($frame.Length -lt 2 -or $frame[1] -ne 1) { throw $failed }  # stderr or unknown channel.
                $stdout.Write($frame, 2, $frame.Length - 2)
            }
            default { throw $failed }  # proxy error or unknown control byte.
        }
    }
    if ($total -eq 0) { throw $failed }
    if ($stdout.Length -gt $script:VLiteHaCollectionStdoutMaxBytes) { throw $invalid }
    try {
        $text = [Text.UTF8Encoding]::new($false, $true).GetString($stdout.ToArray())
    } catch { throw $invalid }
    $text = $text.Replace("`r", '')
    if ($text.EndsWith("`n")) { $text = $text.Substring(0, $text.Length - 1) }
    if ($text.Contains("`n") -or -not $text.StartsWith($script:VLiteHaReadyProbeMarker, [StringComparison]::Ordinal)) {
        throw $invalid
    }
    $report = ConvertFrom-VLiteHaCollectionJson $text.Substring($script:VLiteHaReadyProbeMarker.Length) $invalid
    try {
        Test-VLiteHaSecretProjectionReport -Plan $Plan -Report $report
    } catch {
        throw "secret_projection_collection_report_refused: replica ${Replica}: $($_.Exception.Message)"
    }
}

function Get-VLiteHaCollectionExecToken($Transport, [string]$AppPath) {
    $query = "?api-version=$($script:VLiteHaSecretObservationApiVersion)"
    try { $tokenResponse = & $Transport.ExecToken "$AppPath/getAuthToken$query" } catch {
        throw 'secret_projection_collection_unavailable: ACA exec auth failed; details are withheld.'
    }
    $token = $null
    if ($null -ne $tokenResponse -and $tokenResponse.StatusCode -is [int] -and
        $tokenResponse.StatusCode -eq 200 -and $tokenResponse.Body -is [string] -and
        [Text.Encoding]::UTF8.GetByteCount($tokenResponse.Body) -le $script:VLiteHaCollectionArmMaxBytes) {
        try {
            $tokenDocument = ConvertFrom-VLiteHaCollectionJson $tokenResponse.Body 'secret_projection_collection_unavailable: ACA exec auth response was not valid unique-key JSON.'
            if ($tokenDocument.properties -is [Collections.IDictionary]) { $token = $tokenDocument.properties.token }
        } catch { $token = $null }
    }
    if ($token -isnot [string] -or [string]::IsNullOrWhiteSpace($token)) {
        throw 'secret_projection_collection_unavailable: ACA exec auth returned no token.'
    }
    $token
}

function Invoke-VLiteHaSecretProjectionCollection {
    param(
        [Parameter(Mandatory)][string]$StateDirectory,
        [Parameter(Mandatory)]$Plan,
        [Parameter(Mandatory)][string]$SubscriptionId,
        [Parameter(Mandatory)][string]$ResourceGroup,
        # Immutable source identity: <registry>/<repository>@sha256:<64 lowercase hex>, no tag.
        [Parameter(Mandatory)][AllowEmptyString()][string]$ExpectedImage,
        # Live callers pass New-VLiteHaSecretProjectionCollectionTransport; tests pass a mock.
        [Parameter(Mandatory)][hashtable]$Transport
    )
    $role = Assert-VLiteHaSecretMaterializationPlan $Plan
    if ($role -cne 'writer' -and $role -cne 'reader') {
        throw 'secret_projection_collection_role_refused: only writer and reader roles report a /ready secret projection.'
    }
    Assert-VLiteHaMaterializationStateCurrent $StateDirectory $Plan
    if ($SubscriptionId -cnotmatch '^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$') {
        throw 'secret_projection_collection_target_mismatch: an explicit lowercase subscription GUID is required.'
    }
    try { Assert-VLiteHaSecretApplicationTarget $StateDirectory $Plan $SubscriptionId $ResourceGroup } catch {
        throw 'secret_projection_collection_target_mismatch: explicit Azure target differs from the plan or private state path.'
    }
    if ($ExpectedImage -cnotmatch '^[a-z0-9]([a-z0-9-]*[a-z0-9])?(\.[a-z0-9]([a-z0-9-]*[a-z0-9])?)+(:[0-9]{1,5})?(/[a-z0-9]+([._-][a-z0-9]+)*)+@sha256:[0-9a-f]{64}$') {
        throw 'secret_projection_collection_image_refused: the expected image must be a registry-qualified, tag-free sha256 digest reference.'
    }
    foreach ($key in @('Get', 'ExecToken', 'Exec')) {
        if ($Transport[$key] -isnot [scriptblock]) {
            throw 'secret_projection_collection_transport_invalid: Get, ExecToken and Exec are required.'
        }
    }

    $query = "?api-version=$($script:VLiteHaSecretObservationApiVersion)"
    $appPath = "/subscriptions/$SubscriptionId/resourceGroups/$ResourceGroup/providers/Microsoft.App/containerApps/$($Plan.binding.appName)"
    $before = Get-VLiteHaCollectionSnapshot $Transport $appPath $Plan $query $ExpectedImage

    $token = Get-VLiteHaCollectionExecToken $Transport $appPath

    $digest = $null
    try {
        foreach ($replica in $before.replicas) {
            $uri = [Uri]::new("wss://$($replica.host)/subscriptions/$SubscriptionId/resourceGroups/$ResourceGroup/containerApps/" +
                "$($Plan.binding.appName)/revisions/$($before.revision)/replicas/$($replica.name)/containers/vlite/exec" +
                "?command=$([Uri]::EscapeDataString($script:VLiteHaReadyProbeCommand))")
            try { $frames = & $Transport.Exec $uri $token } catch {
                throw "secret_projection_collection_exec_failed: exec on replica $($replica.name) failed; details are withheld."
            }
            $outcome = ConvertFrom-VLiteHaReadyProbeFrames $frames $Plan $replica.name
            if ($null -ne $digest -and $outcome.projectionSha256 -cne $digest) {
                throw 'secret_projection_collection_report_refused: replicas reported different projections.'
            }
            $digest = $outcome.projectionSha256
        }
    } finally { $token = $null }

    $after = Get-VLiteHaCollectionSnapshot $Transport $appPath $Plan $query $ExpectedImage
    if ($after.fingerprint -cne $before.fingerprint) {
        throw 'secret_projection_collection_set_changed: the revision or replica set changed during collection.'
    }
    [ordered]@{
        schema = 'vlite.ha-secret-projection-collection/1'
        result = 'CollectedNotQualified'
        reason = 'qualification_not_claimed'
        action = 'Stop'
        qualified = $false
        subscriptionId = $SubscriptionId
        resourceGroup = $ResourceGroup
        deploymentId = $Plan.binding.deploymentId
        environmentId = $Plan.binding.environmentId
        appName = $Plan.binding.appName
        role = $role
        generation = [int]$Plan.binding.generation
        image = $ExpectedImage
        planSha256 = $Plan.planSha256
        projectionSha256 = $digest
        revisionName = $before.revision
        replicaCount = $before.replicas.Count
        replicas = @($before.replicas | ForEach-Object { $_.name })
    }
}

function New-VLiteHaSecretProjectionCollectionTransport {
    # Live transport: ARM GETs and the one getAuthToken POST to management.azure.com with an Azure
    # CLI token for the explicit subscription, and an ACA exec WebSocket that sends only the
    # terminal resize frame before reading output; received frames are bounded in count, size and
    # time.
    param(
        [Parameter(Mandatory)][string]$SubscriptionId,
        [ValidateRange(1, 120)][int]$TimeoutSeconds = 30
    )
    $limits = @{ Arm = $script:VLiteHaCollectionArmMaxBytes; Exec = $script:VLiteHaCollectionExecMaxBytes; Timeout = $TimeoutSeconds; Subscription = $SubscriptionId }
    $send = {
        param([string]$Method, [string]$Path)
        if (-not $Path.StartsWith('/subscriptions/', [StringComparison]::Ordinal)) { throw 'invalid ARM path' }
        $tokenOutput = & az account get-access-token --subscription $limits.Subscription `
            --resource 'https://management.azure.com/' --query accessToken --output tsv --only-show-errors 2>$null
        if ($LASTEXITCODE -ne 0 -or [string]::IsNullOrWhiteSpace(($tokenOutput -join ''))) { throw 'no ARM token' }
        $handler = [Net.Http.HttpClientHandler]::new(); $handler.AllowAutoRedirect = $false
        $client = [Net.Http.HttpClient]::new($handler); $client.Timeout = [TimeSpan]::FromSeconds($limits.Timeout)
        $verb = if ($Method -ceq 'POST') { [Net.Http.HttpMethod]::Post } else { [Net.Http.HttpMethod]::Get }
        $request = [Net.Http.HttpRequestMessage]::new($verb, [Uri]::new("https://management.azure.com$Path"))
        $request.Headers.Authorization = [Net.Http.Headers.AuthenticationHeaderValue]::new('Bearer', ($tokenOutput -join '').Trim())
        $request.Headers.Accept.ParseAdd('application/json')
        if ($Method -ceq 'POST') { $request.Content = [Net.Http.StringContent]::new('{}', [Text.Encoding]::UTF8, 'application/json') }
        try {
            $response = $client.SendAsync($request, [Net.Http.HttpCompletionOption]::ResponseHeadersRead).GetAwaiter().GetResult()
            try {
                $length = $response.Content.Headers.ContentLength
                if ($null -ne $length -and $length -gt $limits.Arm) { throw 'oversized ARM response' }
                $stream = $response.Content.ReadAsStreamAsync().GetAwaiter().GetResult()
                $memory = [IO.MemoryStream]::new()
                $buffer = [byte[]]::new(8192)
                try {
                    while ($true) {
                        $read = $stream.Read($buffer, 0, $buffer.Length)
                        if ($read -eq 0) { break }
                        if ($memory.Length + $read -gt $limits.Arm) { throw 'oversized ARM response' }
                        $memory.Write($buffer, 0, $read)
                    }
                    $body = [Text.Encoding]::UTF8.GetString($memory.ToArray())
                } finally {
                    $memory.Dispose()
                    $stream.Dispose()
                }
                @{ StatusCode = [int]$response.StatusCode; Body = $body }
            } finally { $response.Dispose() }
        } finally {
            $tokenOutput = $null
            $request.Dispose(); $client.Dispose(); $handler.Dispose()
        }
    }.GetNewClosure()
    @{
        Get = { param([string]$Path) & $send 'GET' $Path }.GetNewClosure()
        ExecToken = {
            param([string]$Path)
            if ($Path -cnotmatch '^/subscriptions/[^/]+/resourceGroups/[^/]+/providers/Microsoft\.App/containerApps/[^/?]+/getAuthToken\?api-version=[0-9a-z-]+$') {
                throw 'only getAuthToken may be posted'
            }
            & $send 'POST' $Path
        }.GetNewClosure()
        Exec = {
            param([Uri]$Uri, [string]$Token)
            $socket = [Net.WebSockets.ClientWebSocket]::new()
            $socket.Options.SetRequestHeader('Authorization', "Bearer $Token")
            $cancel = [Threading.CancellationTokenSource]::new([TimeSpan]::FromSeconds($limits.Timeout))
            try {
                # These tasks are Task<VoidTaskResult> at runtime, so GetResult() would emit a
                # VoidTaskResult into the output stream ahead of the frames; discard it.
                $null = $socket.ConnectAsync($Uri, $cancel.Token).GetAwaiter().GetResult()
                $resize = [byte[]]@(0, 4) + [Text.Encoding]::UTF8.GetBytes('{"Width":121, "Height":40}')
                $null = $socket.SendAsync(
                    [ArraySegment[byte]]::new($resize),
                    [Net.WebSockets.WebSocketMessageType]::Text,
                    $true,
                    $cancel.Token
                ).GetAwaiter().GetResult()
                $frames = [Collections.Generic.List[byte[]]]::new()
                $buffer = [byte[]]::new(8192)
                $message = [IO.MemoryStream]::new()
                $total = 0
                $partial = $false
                while ($true) {
                    $received = $socket.ReceiveAsync([ArraySegment[byte]]::new($buffer), $cancel.Token).GetAwaiter().GetResult()
                    if ($received.MessageType -eq [Net.WebSockets.WebSocketMessageType]::Close) {
                        if ($partial) { throw 'incomplete exec message' }
                        break
                    }
                    $partial = -not $received.EndOfMessage
                    $total += $received.Count
                    if ($total -gt $limits.Exec -or $frames.Count -ge 256) { throw 'exec output exceeds the bound' }
                    $message.Write($buffer, 0, $received.Count)
                    if ($received.EndOfMessage) { $frames.Add($message.ToArray()); $message.SetLength(0) }
                }
                , $frames.ToArray()
            } finally {
                $cancel.Dispose(); $socket.Dispose()
            }
        }.GetNewClosure()
    }
}
