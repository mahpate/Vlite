#Requires -Version 7.4
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
. (Join-Path $PSScriptRoot 'standalone-fixture\gateway-snapshot.ps1')

function Assert($Condition, [string]$Message) {
    if (-not $Condition) { throw $Message }
}

$subscription = '11111111-2222-3333-4444-555555555555'
$group = 'Synthetic.Group'
$gateway = 'fixture-gateway'
$appId = "/subscriptions/$subscription/resourceGroups/$group/providers/Microsoft.App/containerApps/$gateway"
$old = "$gateway--old"
$current = "$gateway--current"
$replica = "$current-123-test"
$query = '?api-version=2024-03-01'
$url = "https://management.azure.com$appId"
$expected = @("$url$query", "$url/revisions$query", "$url/revisions/$current/replicas$query",
    "$url/revisions/$old/replicas$query", "$url$query")

function New-Fixture {
    $app = [ordered]@{
        id = $appId; name = $gateway; location = 'synthetic'
        properties = @{ latestRevisionName = $current; configuration = @{ activeRevisionsMode = 'Multiple'; syntheticArray = @('first', $null) } }
    }
    $revisions = @{
        value = @(
            @{ name = $current; id = "$appId/revisions/$current"; properties = @{ active = $true } }
            @{ name = $old; id = "$appId/revisions/$old"; properties = @{ active = $false } }
        )
        nextLink = $null
        marker = 'retain revision envelope'
    }
    $replicas = @{
        value = @(@{ name = $replica; id = "$appId/revisions/$current/replicas/$replica"; properties = @{ runningState = 'Running' } })
        nextLink = ''
        marker = 'retain replica envelope'
    }
    $empty = @{ value = @(); marker = 'retain empty envelope' }
    $reread = [ordered]@{ location = 'synthetic'; properties = $app['properties'].Clone(); name = $gateway; id = $appId }
    $responses = @($app, $revisions, $replicas, $empty, $reread)
    $requests = [Collections.Generic.List[string]]::new()
    $get = {
        param([string]$Url)
        $i = $requests.Count
        $requests.Add($Url)
        if ($i -ge $responses.Count) { throw 'Unexpected request.' }
        $reply = $responses[$i]
        if ($reply -is [scriptblock]) { & $reply } else { $reply }
    }.GetNewClosure()
    @{ Responses = $responses; Requests = $requests; Get = $get }
}

function Assert-Requests($Fixture, [int]$Count, [string]$Case) {
    Assert ($Fixture.Requests.Count -eq $Count) "$Case`: wrong request count"
    for ($i = 0; $i -lt $Count; $i++) {
        Assert ([string]::Equals($Fixture.Requests[$i], $expected[$i], [StringComparison]::Ordinal)) "$Case`: wrong URL at index $i"
    }
}

$fixture = New-Fixture
$target = @{ SubscriptionId = $subscription; ResourceGroup = $group; GatewayName = $gateway }
$output = @(Get-VLiteHaStandaloneGatewaySnapshot @target -Get $fixture.Get)
Assert-Requests $fixture 5 'success'
Assert ($output.Count -eq 1 -and $output[0] -is [Collections.IDictionary] -and $output[0].Count -eq 3) 'Expected one three-field dictionary.'
$snapshot = $output[0]
Assert ([object]::ReferenceEquals($snapshot.App, $fixture.Responses[0])) 'The full initial app object was not retained.'
Assert ([object]::ReferenceEquals($snapshot.Revisions, $fixture.Responses[1])) 'The full revisions envelope was not retained.'
Assert ($snapshot.ReplicaInventories -is [array] -and $snapshot.ReplicaInventories.Count -eq 2) 'Expected two replica inventories.'
for ($i = 0; $i -lt 2; $i++) {
    $entry = $snapshot.ReplicaInventories[$i]
    Assert ([string]::Equals($entry.revisionName, $snapshot.Revisions.value[$i].name, [StringComparison]::Ordinal) -and
        [object]::ReferenceEquals($entry.inventory, $fixture.Responses[$i + 2])) 'The revision or complete replica envelope was not retained.'
}
Assert ($snapshot.Revisions.value[1].properties.active -eq $false -and $snapshot.ReplicaInventories[1].inventory.value.Count -eq 0) 'The inactive revision must retain an empty inventory.'

$cases = @(
    @{ Label = 'wrong app resource ID'; Calls = 1; Change = { $r[0].id = "$appId-other" } }
    @{ Label = 'array app name'; Calls = 1; Change = { $r[0].name = @($gateway) } }
    @{ Label = 'invisible character in app name'; Calls = 1; Change = { $r[0].name = "$gateway$([char]0x200B)" } }
    @{ Label = 'missing app properties'; Calls = 1; Change = { $r[0].Remove('properties') } }
    @{ Label = 'throwing transport'; Calls = 1; Change = { $r[0] = { throw 'private-sentinel' } } }
    @{ Label = 'transport writes another stream'; Calls = 1; Change = { $app = $r[0]; $r[0] = { Write-Warning 'private-sentinel'; $app }.GetNewClosure() } }
    @{ Label = 'extra success output'; Calls = 1; Change = { $app = $r[0]; $r[0] = { 'private-sentinel'; $app }.GetNewClosure() } }
    @{ Label = 'missing success output'; Calls = 1; Change = { $r[0] = {} } }
    @{ Label = 'null revisions value'; Calls = 2; Change = { $r[1].value = $null } }
    @{ Label = 'scalar revisions value'; Calls = 2; Change = { $r[1].value = $r[1].value[0] } }
    @{ Label = 'paged revisions'; Calls = 2; Change = { $r[1].nextLink = 'https://other.invalid/private-sentinel' } }
    @{ Label = 'malformed nextLink'; Calls = 2; Change = { $r[1].nextLink = @('') } }
    @{ Label = 'duplicate revisions'; Calls = 2; Change = { $r[1].value[1] = $r[1].value[0] } }
    @{ Label = 'malformed revision item'; Calls = 2; Change = { $r[1].value[1] = $null } }
    @{ Label = 'scalar revision name required'; Calls = 2; Change = { $r[1].value[1].name = @($old) } }
    @{ Label = 'revision name traversal'; Calls = 2; Change = { $r[1].value[1].name = "$old/../../private-sentinel" } }
    @{ Label = 'missing revision ID'; Calls = 2; Change = { $r[1].value[1].Remove('id') } }
    @{ Label = 'ambiguous revision ID'; Calls = 2; Change = {
        $r[1].value[1] = ConvertFrom-Json -AsHashtable ('{"name":"' + $old + '","id":"' + "$appId/revisions/$old" + '","ID":"private-sentinel"}')
    } }
    @{ Label = 'wrong revision ID'; Calls = 2; Change = { $r[1].value[1].id = "$appId-other/revisions/$old" } }
    @{ Label = 'invisible character in revision ID'; Calls = 2; Change = { $r[1].value[1].id += [char]0x200B } }
    @{ Label = 'paged replicas'; Calls = 3; Change = { $r[2] = [ordered]@{ value = @(); NextLink = '/private-sentinel' } } }
    @{ Label = 'wrong replica ID'; Calls = 3; Change = { $r[2].value[0].id = "$appId/revisions/$old/replicas/$replica" } }
    @{ Label = 'duplicate replicas'; Calls = 3; Change = { $r[2].value += $r[2].value[0] } }
    @{ Label = 'missing empty replica envelope'; Calls = 4; Change = { $r[3] = @{} } }
    @{ Label = 'app drift'; Calls = 5; Change = { $r[4].properties.latestRevisionName = 'private-sentinel' }; Error = 'ARM app changed during collection.' }
    @{ Label = 'app null field renamed'; Calls = 5; Change = { $r[0].properties.before = $null; $r[4].properties.after = $null }; Error = 'ARM app changed during collection.' }
    @{ Label = 'in-place app drift'; Calls = 5; Change = { $app = $r[0]; $r[4] = { $app.location += [char]0x200B; $app }.GetNewClosure() }; Error = 'ARM app changed during collection.' }
    @{ Label = 'final GET failure'; Calls = 5; Change = { $r[4] = { Write-Error 'private-sentinel' } } }
    @{ Label = 'invalid subscription'; Calls = 0; Change = { $target.SubscriptionId += "`n" } }
    @{ Label = 'invalid group'; Calls = 0; Change = { $target.ResourceGroup = 'group%2Fprivate-sentinel' } }
    @{ Label = 'array gateway'; Calls = 0; Change = { $target.GatewayName = @($gateway) } }
)

foreach ($case in $cases) {
    $fixture = New-Fixture
    & {
        $target = $target.Clone()
        $r = $fixture.Responses
        . $case.Change
        $failure = $null
        $emitted = [Collections.Generic.List[object]]::new()
        try {
            Get-VLiteHaStandaloneGatewaySnapshot @target -Get $fixture.Get *>&1 | ForEach-Object { $emitted.Add($_) }
        } catch { $failure = $_.Exception.Message }
        Assert ($emitted.Count -eq 0 -and $null -ne $failure -and
            $failure.StartsWith('gateway_snapshot_refused: ', [StringComparison]::Ordinal) -and
            -not $failure.Contains('private-sentinel', [StringComparison]::Ordinal)) "$($case.Label): expected a value-free refusal and no partial output"
        if ($case.ContainsKey('Error')) {
            Assert ([string]::Equals($failure, "gateway_snapshot_refused: $($case.Error)", [StringComparison]::Ordinal)) "$($case.Label): wrong refusal"
        }
        Assert-Requests $fixture $case.Calls $case.Label
    }
}

"PASS: standalone gateway snapshot (1 success, $($cases.Count) refusals)."
