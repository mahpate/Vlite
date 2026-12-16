#Requires -Version 7.4

function Get-VLiteHaStandaloneSnapshotField($Document, [string]$Name, [StringComparison]$Comparison = 'Ordinal') {
    $match = $null
    foreach ($key in $Document.psbase.Keys) {
        if ($key -is [string] -and [string]::Equals($key, $Name, [StringComparison]::OrdinalIgnoreCase)) {
            if ($null -ne $match) { throw 'gateway_snapshot_refused: malformed ARM response.' }
            $match = $key
        }
    }
    if ($null -ne $match -and [string]::Equals($match, $Name, $Comparison)) { return ,$Document[$match] }
}

function Invoke-VLiteHaStandaloneSnapshotGet([scriptblock]$Get, [string]$Url) {
    $ErrorActionPreference = 'Stop'
    $ProgressPreference = 'SilentlyContinue'
    try { $reply = @(& $Get $Url *>&1) } catch {
        throw 'gateway_snapshot_refused: ARM GET failed.'
    }
    if ($reply.Count -ne 1 -or $reply[0] -isnot [Collections.IDictionary]) {
        throw 'gateway_snapshot_refused: expected one ARM dictionary.'
    }
    return $reply[0]
}

function Assert-VLiteHaStandaloneSnapshotId($Document, [string]$ExpectedId) {
    $id = Get-VLiteHaStandaloneSnapshotField $Document 'id'
    if ($id -isnot [string] -or -not [string]::Equals($id, $ExpectedId, [StringComparison]::OrdinalIgnoreCase)) {
        throw 'gateway_snapshot_refused: unexpected ARM resource identity.'
    }
}

function Get-VLiteHaStandaloneSnapshotItems($Envelope) {
    $next = Get-VLiteHaStandaloneSnapshotField $Envelope 'nextLink' OrdinalIgnoreCase
    if ($null -ne $next -and ($next -isnot [string] -or $next.Length -ne 0)) {
        throw 'gateway_snapshot_refused: ARM list is not complete.'
    }
    $items = Get-VLiteHaStandaloneSnapshotField $Envelope 'value'
    if ($items -isnot [Collections.IList] -or ($items -is [array] -and $items.Rank -ne 1)) {
        throw 'gateway_snapshot_refused: malformed ARM list.'
    }
    return ,$items
}

function Get-VLiteHaStandaloneSnapshotNames($Envelope, [string]$ParentId, [string]$Pattern) {
    $seen = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
    foreach ($item in (Get-VLiteHaStandaloneSnapshotItems $Envelope)) {
        if ($item -isnot [Collections.IDictionary]) { throw 'gateway_snapshot_refused: malformed ARM list item.' }
        $name = Get-VLiteHaStandaloneSnapshotField $item 'name'
        if ($name -isnot [string] -or $name.Length -gt 128 -or $name -cnotmatch $Pattern) {
            throw 'gateway_snapshot_refused: malformed ARM resource name.'
        }
        Assert-VLiteHaStandaloneSnapshotId $item "$ParentId/$name"
        if (-not $seen.Add($name)) { throw 'gateway_snapshot_refused: duplicate ARM resource.' }
        $name
    }
}

function ConvertTo-VLiteHaStandaloneSnapshotAppState($App, [string]$AppName, [string]$AppId) {
    Assert-VLiteHaStandaloneSnapshotId $App $AppId
    $name = Get-VLiteHaStandaloneSnapshotField $App 'name'
    if ($name -isnot [string] -or -not [string]::Equals($name, $AppName, [StringComparison]::Ordinal) -or
        (Get-VLiteHaStandaloneSnapshotField $App 'properties') -isnot [Collections.IDictionary]) {
        throw 'gateway_snapshot_refused: malformed ARM app.'
    }
    try {
        $json = ConvertTo-Json -InputObject $App -Depth 100 -Compress -WarningAction Stop -ErrorAction Stop
        $document = [System.Text.Json.JsonDocument]::Parse($json)
        try { return $document.RootElement.Clone() } finally { $document.Dispose() }
    } catch {
        throw 'gateway_snapshot_refused: malformed ARM app.'
    }
}

function Test-VLiteHaStandaloneSnapshotAppState([System.Text.Json.JsonElement]$Before, [System.Text.Json.JsonElement]$After) {
    if ($Before.ValueKind -ne $After.ValueKind) { return $false }
    switch ($Before.ValueKind) {
        ([System.Text.Json.JsonValueKind]::Object) {
            $count = 0
            foreach ($property in $Before.EnumerateObject()) {
                $value = [System.Text.Json.JsonElement]::new()
                if (-not $After.TryGetProperty($property.Name, [ref]$value) -or
                    -not (Test-VLiteHaStandaloneSnapshotAppState $property.Value $value)) { return $false }
                $count++
            }
            return $count -eq @($After.EnumerateObject()).Count
        }
        ([System.Text.Json.JsonValueKind]::Array) {
            if ($Before.GetArrayLength() -ne $After.GetArrayLength()) { return $false }
            $index = 0
            foreach ($item in $Before.EnumerateArray()) {
                if (-not (Test-VLiteHaStandaloneSnapshotAppState $item $After[$index])) { return $false }
                $index++
            }
            return $true
        }
        default { return [string]::Equals($Before.GetRawText(), $After.GetRawText(), [StringComparison]::Ordinal) }
    }
}

function Get-VLiteHaStandaloneGatewaySnapshot {
    param(
        [Parameter(Mandatory)][AllowNull()][AllowEmptyString()]$SubscriptionId,
        [Parameter(Mandatory)][AllowNull()][AllowEmptyString()]$ResourceGroup,
        [Parameter(Mandatory)][AllowNull()][AllowEmptyString()]$GatewayName,
        [Parameter(Mandatory)][scriptblock]$Get
    )

    if ($SubscriptionId -isnot [string] -or $SubscriptionId -cnotmatch '\A[0-9A-Fa-f]{8}(?:-[0-9A-Fa-f]{4}){3}-[0-9A-Fa-f]{12}\z' -or
        $ResourceGroup -isnot [string] -or $ResourceGroup -cnotmatch '\A[A-Za-z0-9._()-]{1,90}\z' -or $ResourceGroup.EndsWith('.', [StringComparison]::Ordinal) -or
        $GatewayName -isnot [string] -or $GatewayName -cnotmatch '\A[a-z](?:[a-z0-9-]{0,30}[a-z0-9])?\z' -or $GatewayName.Contains('--')) {
        throw 'gateway_snapshot_refused: invalid ARM target.'
    }

    $appId = "/subscriptions/$SubscriptionId/resourceGroups/$ResourceGroup/providers/Microsoft.App/containerApps/$GatewayName"
    $appUrl = "https://management.azure.com$appId"
    $query = '?api-version=2024-03-01'
    $app = Invoke-VLiteHaStandaloneSnapshotGet $Get "$appUrl$query"
    $before = ConvertTo-VLiteHaStandaloneSnapshotAppState $app $GatewayName $appId

    # ARM lists active and inactive revisions when no filter is supplied.
    $revisions = Invoke-VLiteHaStandaloneSnapshotGet $Get "$appUrl/revisions$query"
    $revisionPattern = '\A' + [regex]::Escape($GatewayName) + '--[a-z0-9]+(?:-[a-z0-9]+)*\z'
    $names = @(Get-VLiteHaStandaloneSnapshotNames $revisions "$appId/revisions" $revisionPattern)
    $inventories = @(foreach ($name in $names) {
        $suffix = "/revisions/$name/replicas"
        $inventory = Invoke-VLiteHaStandaloneSnapshotGet $Get "$appUrl$suffix$query"
        $null = Get-VLiteHaStandaloneSnapshotNames $inventory "$appId$suffix" '\A[a-z0-9]+(?:-+[a-z0-9]+)*\z'
        @{ revisionName = $name; inventory = $inventory }
    })

    $latest = Invoke-VLiteHaStandaloneSnapshotGet $Get "$appUrl$query"
    $after = ConvertTo-VLiteHaStandaloneSnapshotAppState $latest $GatewayName $appId
    if (-not (Test-VLiteHaStandaloneSnapshotAppState $before $after)) {
        throw 'gateway_snapshot_refused: ARM app changed during collection.'
    }
    @{ App = $app; Revisions = $revisions; ReplicaInventories = $inventories }
}
