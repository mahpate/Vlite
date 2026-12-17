#Requires -Version 7.4
. (Join-Path $PSScriptRoot 'collector-inventory.ps1')
. (Join-Path $PSScriptRoot 'collector-protocol.ps1')
. (Join-Path $PSScriptRoot 'gateway-snapshot.ps1')
. (Join-Path $PSScriptRoot '..\s8-secrets.ps1')

function Get-VLiteHaCollectorTarget($SubscriptionId, $ResourceGroup, $ExpectedApp, $Run, $Transport) {
    $scope = "/subscriptions/$SubscriptionId/resourceGroups/$ResourceGroup"
    $environment = $ExpectedApp.properties.managedEnvironmentId
    $plan = ConvertFrom-VLiteHaCollectionJson $ExpectedApp.properties.configuration.secrets[1].value 'collector_plan_refused'
    if ($environment -isnot [string] -or
        -not $environment.StartsWith("$scope/providers/Microsoft.App/managedEnvironments/", [StringComparison]::Ordinal) -or
        -not (Test-VLiteGatewayInventoryEqual $plan.run $Run)) { throw 'collector_plan_refused' }

    $origin = 'https://management.azure.com'
    $prefix = "$origin$scope/providers/Microsoft.App/containerApps/$($ExpectedApp.name)"
    $collectorRevisionName = "$($ExpectedApp.name)--$($ExpectedApp.properties.template.revisionSuffix)"
    $query = '?api-version=2024-03-01'
    $snapshot = Get-VLiteHaStandaloneGatewaySnapshot -SubscriptionId $SubscriptionId -ResourceGroup $ResourceGroup `
        -GatewayName $ExpectedApp.name -Get {
            param($url)
            if (-not $url.Equals("$prefix$query", [StringComparison]::Ordinal) -and
                -not $url.Equals("$prefix/revisions$query", [StringComparison]::Ordinal) -and
                -not $url.Equals("$prefix/revisions/$collectorRevisionName/replicas$query", [StringComparison]::Ordinal)) {
                throw 'collector_scope_refused'
            }
            Invoke-VLiteHaCollectionArmGet $Transport $url.Substring($origin.Length)
        }
    $target = Test-VLiteHaCollectorInventory -ExpectedApp $ExpectedApp -Snapshot $snapshot
    $container = $snapshot.ReplicaInventories[0].inventory.value[0].properties.containers[0]
    # Construct both URLs from the independently rendered region and the verified replica.
    $route = "$($ExpectedApp.location).azurecontainerapps.dev$scope/containerApps/$($target.app)" +
        "/revisions/$($target.revision)/replicas/$($target.replica)/containers/collector"
    $target.endpoint = "wss://$route/exec"
    if (-not (Test-VLiteGatewayInventoryEqual $container.logStreamEndpoint "https://$route/logstream") -or
        ($container.Contains('execEndpoint') -and -not (Test-VLiteGatewayInventoryEqual $container.execEndpoint $target.endpoint))) {
        throw 'collector_endpoint_refused'
    }
    $target.run = $Run
    $target.environment = $environment
    $target.registryIdentity = $ExpectedApp.properties.configuration.registries[0].identity
    $target.session = $ExpectedApp.tags.'vlite-session'
    $target.image = $ExpectedApp.properties.template.containers[0].image
    $target.planSha256 = $ExpectedApp.properties.template.containers[0].env[1].value
    $target.controllerSha256 = $ExpectedApp.properties.template.containers[0].env[0].value
    $target
}

function Write-VLiteHaCollectorFile([string]$Path, [byte[]]$Bytes) {
    $stream = [IO.File]::Open($Path, [IO.FileMode]::CreateNew, [IO.FileAccess]::ReadWrite, [IO.FileShare]::None)
    try {
        $stream.Write($Bytes, 0, $Bytes.Length)
        $stream.Flush($true)
        $stream.Position = 0
        $hash = [Security.Cryptography.SHA256]::HashData($stream)
        if (-not [Security.Cryptography.CryptographicOperations]::FixedTimeEquals($hash, [Security.Cryptography.SHA256]::HashData($Bytes))) {
            throw 'readback'
        }
        [Convert]::ToHexString($hash).ToLowerInvariant()
    } finally { $stream.Dispose() }
}

function Invoke-VLiteHaCollectorCommand {
    <#
    .SYNOPSIS
    Bind the first ready status to a single synthetic collector. Supply its
    returned Target on every subsequent operation. Never retry a lost signal.
    .DESCRIPTION
    Keep ExpectedApp private. For export supply a new absolute directory under
    an operator-owned parent, chronological writer/gateway Snapshots and
    independent manual/scheduled Records instead of Arguments. Pin the returned
    operatorSha256 separately and require a subsequent offline replay.
    #>
    [CmdletBinding(PositionalBinding = $false)]
    param($SubscriptionId, $ResourceGroup, $ExpectedApp, $Run, $Target, $Transport,
        [Parameter(Mandatory, ParameterSetName = 'Signal')]$Arguments,
        [Parameter(Mandatory, ParameterSetName = 'Export')]$ExportDirectory,
        [Parameter(Mandatory, ParameterSetName = 'Export')]$Snapshots,
        [Parameter(Mandatory, ParameterSetName = 'Export')]$Records)

    $ErrorActionPreference = 'Stop'
    $export = $PSCmdlet.ParameterSetName -eq 'Export'
    $initial = -not $PSBoundParameters.ContainsKey('Target')
    Assert-VLiteHaCollectorRun $Run
    if ($export) {
        if ($initial -or $ExportDirectory -isnot [string] -or -not [IO.Path]::IsPathFullyQualified($ExportDirectory) -or
            (Test-Path -LiteralPath $ExportDirectory)) { throw 'collector_export_refused: new private directory required.' }
        # Freeze the same case-sensitive dictionaries that the offline Python replay will read.
        try {
            $snapshotsCopy = Get-VLiteCollectorObject (Copy-VLiteCollectorInventory $Snapshots)
            $recordsCopy = Get-VLiteCollectorObject (Copy-VLiteCollectorInventory $Records)
        } catch { throw 'collector_export_refused: invalid operator inputs.' }
        if ($snapshotsCopy.PSBase.Count -ne 2 -or $snapshotsCopy['writer'] -isnot [array] -or
            $snapshotsCopy['gateway'] -isnot [array] -or $recordsCopy.PSBase.Count -ne 2 -or
            $recordsCopy['manual'] -isnot [Collections.IDictionary] -or $recordsCopy['scheduled'] -isnot [Collections.IDictionary]) {
            throw 'collector_export_refused: expected independent snapshots and native records.'
        }
    } else {
        $verbs = ConvertTo-VLiteHaCollectorArguments $Arguments
        if ($verbs[0] -ceq 'chunk' -or ($initial -and $verbs[0] -cne 'status')) {
            throw 'collector_command_refused: pin the ready replica first and retrieve only complete exports.'
        }
    }
    if (-not $PSBoundParameters.ContainsKey('Transport')) {
        $Transport = New-VLiteHaSecretProjectionCollectionTransport -SubscriptionId $SubscriptionId
    }
    try {
        $before = Get-VLiteHaCollectorTarget $SubscriptionId $ResourceGroup $ExpectedApp $Run $Transport
        if (-not $initial -and -not (Test-VLiteGatewayInventoryEqual $Target $before)) { throw 'changed target' }
        if ($export) {
            $facts = [ordered]@{
                target = $before
                planJson = $ExpectedApp.properties.configuration.secrets[1].value
                snapshots = $snapshotsCopy
                records = $recordsCopy
            }
        }
        $appPath = "/subscriptions/$SubscriptionId/resourceGroups/$ResourceGroup/providers/Microsoft.App/containerApps/$($before.app)"
        $access = Get-VLiteHaCollectionExecToken $Transport $appPath
    } catch { throw 'collector_target_refused: collector binding or authentication failed.' }
    try {
        $invoke = {
            param($operation)
            $command = New-VLiteHaCollectorCommand -Run $Run -Arguments $operation
            $uri = [Uri]::new("$($before.endpoint)?command=$([Uri]::EscapeDataString($command))")
            try { $frames = & $Transport.Exec $uri $access *>&1 } catch {
                throw 'collector_exec_failed: no confirmed reply; do not repeat a signal.'
            }
            ConvertFrom-VLiteHaCollectorFrames -Run $Run -Arguments $operation -Frames $frames
        }
        if ($export) {
            $result = Receive-VLiteHaCollectorExport -Invoke $invoke
        } else {
            $reply = & $invoke $verbs
            if ($initial -and $reply -cne 'ready') { throw 'collector_target_refused: expected the initial ready state.' }
        }
    } finally { $access = $null }
    try {
        $after = Get-VLiteHaCollectorTarget $SubscriptionId $ResourceGroup $ExpectedApp $Run $Transport
        if (-not (Test-VLiteGatewayInventoryEqual $after $before)) { throw 'changed target' }
    } catch { throw 'collector_target_refused: unconfirmed replica continuity; do not repeat a signal.' }
    if (-not $export) { return [ordered]@{ target = $before; reply = $reply; qualified = $false } }

    try {
        $facts.sha256 = $result.sha256
        $json = ConvertTo-Json -InputObject $facts -Depth 40 -Compress -WarningAction Stop
        $bytes = [Text.Encoding]::UTF8.GetBytes($json)
        if ($bytes.Length -gt $script:VLiteHaCollectorMaxBytes) { throw 'too large' }
        New-VLiteS8PrivateDirectory $ExportDirectory
        $hash = Write-VLiteHaCollectorFile (Join-Path $ExportDirectory 'closed.json.gz') $result.archive
        if ($hash -cne $result.sha256) { throw 'readback' }
        $operatorHash = Write-VLiteHaCollectorFile (Join-Path $ExportDirectory 'operator.json') $bytes
    } catch { throw 'collector_export_refused: private retention failed; discard any partial file.' }
    [ordered]@{ target = $before; operatorSha256 = $operatorHash; sha256 = $hash; bytes = $result.archive.Length; qualified = $false }
}
