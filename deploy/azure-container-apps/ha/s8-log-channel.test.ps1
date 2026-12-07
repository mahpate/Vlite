#Requires -Version 5.1
param([switch]$Mutants, [string[]]$MutantIds = @())
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 's8-az-guard.test-helper.ps1')
$azGuard = Enter-VLiteS8AzGuard
. (Join-Path $PSScriptRoot 's8-log-channel.ps1')
. (Join-Path $PSScriptRoot 's8-body-fake.test-helper.ps1')
$script:Checks = 0
# Pre-go lane 1, F1: a live log sender is built for a go mode and candidate, and its first request checks that go itself
# (Assert-VLiteS8LiveGo, qualify-disposable-writer.ps1, whose own cases are in its suite). This suite's senders run
# offline. T2-2(c) (coordinator, batch 73): the check passes, each call recorded, only around the cases that send through
# a go-mode sender ($script:PassedGo, then $script:RealLiveGo again); everywhere else the real check stands.
$script:LiveGoChecks = [Collections.Generic.List[string]]::new()
$script:RealLiveGo = ${function:Assert-VLiteS8LiveGo}
$script:PassedGo = { param([string]$Mode, [string]$CandidateSha) $script:LiveGoChecks.Add("$Mode $CandidateSha") }
$liveCandidate = 'c' * 40
$noHandler = { throw 'fixture: the log handler was reached' }
function Assert($Value, [string]$Message) {
    $script:Checks++
    if (-not $Value) { throw $Message }
}
function Refuses([scriptblock]$Action, [string]$Rule) {
    $message = ''
    try { & $Action | Out-Null } catch { $message = $_.Exception.Message }
    Assert ($message -ceq "s8_log_refused: $Rule") "Expected $Rule, got '$message'"
}
function Get-Message([scriptblock]$Action) {
    try { & $Action | Out-Null } catch { return $_.Exception.Message }
    return ''
}

# S5's frozen marker lines, as s8-c4-evidence.test.ps1 pins them (campaign_binding.rs at 20952d5d and 2100cd80).
$script:GoldenProduct = 'vlite.dd009-product-binding/1 {"archive":{"account":"vhas8run","container":"s8-data","endpoint":"https://vhas8run.blob.core.windows.net","prefix":"seed/","resolver_id":"vlite.trusted-store/1"},"archive_target_digest":{"protocol":"vlite.archive-target-sha256/1","value":"2b7cea3d1053aafae79f7368e6c7a4e651104616f90f2c3696db660a488e7533"},"schema":"vlite.dd009-product-binding/1","scope":{"authority":{"account":"vhas8run","container":"s8-authority","endpoint":"https://vhas8run.blob.core.windows.net","prefix":"seed/","resolver_id":"vlite.trusted-store/1"},"installation_id":"installation","lineage":"0123456789abcdef","operations":{"account":"vhas8run","container":"s8-control","endpoint":"https://vhas8run.blob.core.windows.net","prefix":"control/tenant-operations/","resolver_id":"vlite.trusted-store/1"},"scope_id":"scope","tenant_id":"11111111111111111111111111111111"}}'
$script:AuthorizationBytes = [Text.Encoding]::UTF8.GetBytes('{"schema":"vlite.seed-no-readers-authorization/1"}')
function New-AuthorizationLine([byte[]]$Bytes, [string]$Tenant = ('1' * 32)) {
    'vlite.dd009-seed-authorization/1 ' + (ConvertTo-VLiteS8Canonical @{ schema = 'vlite.dd009-seed-authorization/1'; tenant_id = $Tenant
        name = "seed/seed-origins/v1/$Tenant/no-readers-authorization.json"; etag = '"0x8DD0000000000001"'
        raw_sha256 = (Get-VLiteS8Sha256 $Bytes); byte_length = [long]$Bytes.Length; bytes_base64 = [Convert]::ToBase64String($Bytes) })
}
$script:GoldenSeedIntent = 'vlite.dd009-seed-intent/1 {"byte_length":17,"bytes_base64":"eyJzZWVkIjoiaW50ZW50In0=","etag":"\"0x8DD0000000000002\"","name":"seed/seed-origins/v1/11111111111111111111111111111111/seed-intent.json","raw_sha256":"3d9654be9e8c4e28803cced7852796956c352029fee8b20bce2b623d9cf2500c","schema":"vlite.dd009-seed-intent/1","tenant_id":"11111111111111111111111111111111"}'
$script:GoldenSeedReceipt = 'vlite.dd009-seed-receipt/1 {"byte_length":18,"bytes_base64":"eyJzZWVkIjoicmVjZWlwdCJ9","etag":"\"0x8DD0000000000002\"","name":"seed/seed-origins/v1/11111111111111111111111111111111/seed-receipt.json","raw_sha256":"59e66f5cb4f95dabcdda7ff0585bcedaeaef9616b15e3de0a951068fb31855da","schema":"vlite.dd009-seed-receipt/1","tenant_id":"11111111111111111111111111111111"}'
$script:GoldenStage = 'vlite.dd009-c4-stage/1 {"attempt_id":"worker-0123456789abcdef0123456789abcdef","byte_length":17,"bytes_base64":"eyJyZXNlcnZhdGlvbiI6MX0=","etag":"\"0x8DD0000000000002\"","fence":3,"name":"control/tenant-operations/failover/reservation.json","operation_id":"22222222222222222222222222222222","raw_sha256":"a1de9716dddfe0b3cc2753f2f568654ef7b44895eca650a2a956fd86969c7142","schema":"vlite.dd009-c4-stage/1","tenant_id":"11111111111111111111111111111111"}'
$script:BindingLines = @($script:GoldenProduct, (New-AuthorizationLine $script:AuthorizationBytes), $script:GoldenSeedIntent, $script:GoldenSeedReceipt)
# campaign-binding's pretty report after its four lines, and other stdout: none of it claims a marker.
$script:Report = @('{', '  "report": "pretty, not part of the contract",', '  "echo": "vlite.dd009-product-binding/1 is printed first"', '}')
$script:Noise = '2026-12-03T10:00:04.000Z  INFO vlite_server::tenant_provisioning: campaign-binding read 4 objects'

# A driver step job (Get-VLiteS8StepJobName), an execution and a replica in the documented <job>-<suffix> and the
# ASSUMED <execution>-<suffix> forms.
$script:Workspace = '5c0b6a3e-8f1d-4e2a-9b7c-0d1e2f3a4b5c'
$script:Job = 'vha-s8-0123456789ab-drv-binding'
$script:Execution = "$script:Job-k3x9q2a"
$script:Replica = "$script:Execution-7zq4m"
$script:StageJob = 'vha-s8-0123456789ab-drv-stage'
$script:StageExecution = "$script:StageJob-p4w8r1c"
$script:StageReplica = "$script:StageExecution-q9t2x"
$script:BindingMarkers = @('vlite.dd009-product-binding/1', 'vlite.dd009-seed-authorization/1', 'vlite.dd009-seed-intent/1', 'vlite.dd009-seed-receipt/1')
$script:StageMarker = 'vlite.dd009-c4-stage/1'
$script:NotBefore = [DateTime]::new(2026, 12, 3, 10, 0, 0, [DateTimeKind]::Utc).AddMilliseconds(900)
$script:PollStart = [DateTime]::new(2026, 12, 3, 10, 6, 29, [DateTimeKind]::Utc).AddMilliseconds(500)

# The pinned request texts, written out by hand.
$script:EnvironmentLiteral = '/subscriptions/82506e98-9fdb-41f5-ab67-031005041a26/resourceGroups/vlite-ha-test-20261126/providers/Microsoft.App/managedEnvironments/vlite-ha-qual-env-20261128'
Assert ($script:VLiteS8EnvironmentId -ceq $script:EnvironmentLiteral) 'the query is scoped to the pinned qual environment'
$script:BindingQuery = "ContainerAppConsoleLogs | where _ResourceId =~ '$script:EnvironmentLiteral' | where JobName == 'vha-s8-0123456789ab-drv-binding'" +
    " | where ContainerGroupName startswith_cs 'vha-s8-0123456789ab-drv-binding-k3x9q2a-'" +
    " | where Log startswith_cs 'vlite.dd009-product-binding/1 ' or Log startswith_cs 'vlite.dd009-seed-authorization/1 '" +
    " or Log startswith_cs 'vlite.dd009-seed-intent/1 ' or Log startswith_cs 'vlite.dd009-seed-receipt/1 '" +
    ' | project TimeGenerated, JobName, ContainerGroupName, Log, _ResourceId, IngestedTime = ingestion_time() | order by TimeGenerated asc, ContainerGroupName asc, Log asc'
$script:StageQuery = "ContainerAppConsoleLogs | where _ResourceId =~ '$script:EnvironmentLiteral' | where JobName == 'vha-s8-0123456789ab-drv-stage'" +
    " | where ContainerGroupName startswith_cs 'vha-s8-0123456789ab-drv-stage-p4w8r1c-' | where Log startswith_cs 'vlite.dd009-c4-stage/1 '" +
    ' | project TimeGenerated, JobName, ContainerGroupName, Log, _ResourceId, IngestedTime = ingestion_time() | order by TimeGenerated asc, ContainerGroupName asc, Log asc'
# The first GET of a campaign-binding read: NotBefore 10:00:00.9 less 300 s, rounded down, to the poll at 10:06:29.5, rounded up.
$script:BindingUrl = "https://api.loganalytics.io/v1/workspaces/$script:Workspace/query?query=" +
    [Uri]::EscapeDataString($script:BindingQuery).Replace("'", '%27').Replace('(', '%28').Replace(')', '%29') +
    '&timespan=2026-12-03T09%3A55%3A00Z%2F2026-12-03T10%3A06%3A30Z'
$script:AccessQuery = 'ContainerAppConsoleLogs | take 0'
$script:AccessUrl = 'https://api.loganalytics.io/v1/workspaces/5c0b6a3e-8f1d-4e2a-9b7c-0d1e2f3a4b5c/query?query=ContainerAppConsoleLogs%20%7C%20take%200&timespan=PT1H'
$script:AccessRefusal = "s8_log_refused: the run actor cannot query the environment's Log Analytics workspace; phase 2 does not start (no grant is ever created for it)"

# Query API 200 bodies (Query - Get), in the documented member order.
$script:Columns = '[{"name":"TimeGenerated","type":"datetime"},{"name":"JobName","type":"string"},' +
    '{"name":"ContainerGroupName","type":"string"},{"name":"Log","type":"string"},' +
    '{"name":"_ResourceId","type":"string"},{"name":"IngestedTime","type":"datetime"}]'
function New-Row([string]$Line, [string]$Replica = $script:Replica, [string]$Job = $script:Job, [string]$Time = '2026-12-03T10:00:05.1000000Z',
    [string]$Environment = $script:VLiteS8EnvironmentId.ToLowerInvariant(), [string]$Ingested = '2026-12-03T10:04:05.1000000Z') {
    return @{ Time = $Time; Job = $Job; Replica = $Replica; Line = $Line; Environment = $Environment; Ingested = $Ingested }
}
function New-StageRow([string]$Line, [string]$Replica = $script:StageReplica, [string]$Job = $script:StageJob) {
    return (New-Row $Line $Replica $Job '2026-12-03T10:00:07.2000000Z')
}
function New-Bytes([string]$Text) { return ,([Text.UTF8Encoding]::new($false).GetBytes($Text)) }
function New-Json($Rows, [string]$Columns = $script:Columns) {
    $cells = @(foreach ($row in @($Rows)) {
        '[' + (@(foreach ($cell in @($row.Time, $row.Job, $row.Replica, $row.Line, $row.Environment, $row.Ingested)) { ConvertTo-VLiteS8JsonString $cell }) -join ',') + ']'
    })
    return '{"tables":[{"name":"PrimaryResult","columns":' + $Columns + ',"rows":[' + ($cells -join ',') + ']}]}'
}
function New-Response($Rows = @(), [int]$Status = 200, $Body = $null, [switch]$NoResponse, [string]$Throw = '') {
    # Throw is what the live sender throws instead of returning: a transport failure (no response) or its own refusal.
    if ($null -eq $Body) { $Body = New-Bytes (New-Json $Rows) }
    if ($NoResponse) { $Throw = 'fixture: no response' }
    return @{ Status = $Status; Body = [byte[]]$Body; Throw = $Throw }
}
# The resource-specific table's schema, independently pinned by the fake.
$script:TableColumns = @(@('TenantId', 'string'), @('TimeGenerated', 'datetime'), @('ContainerAppName', 'string'),
    @('ContainerGroupName', 'string'), @('JobName', 'string'), @('ContainerName', 'string'),
    @('Log', 'string'), @('RevisionName', 'string'), @('Stream', 'string'),
    @('Type', 'string'), @('_ResourceId', 'string'))
function New-SchemaBody($Columns = $script:TableColumns, [string]$Rows = '') {
    $json = @(foreach ($column in $Columns) { '{"name":' + (ConvertTo-VLiteS8JsonString $column[0]) + ',"type":' + (ConvertTo-VLiteS8JsonString $column[1]) + '}' })
    return (New-Bytes ('{"tables":[{"name":"PrimaryResult","columns":[' + ($json -join ',') + '],"rows":[' + $Rows + ']}]}'))
}

function New-Send($Responses) {
    # One scripted response per call, the last one again once the script runs out; every URL is recorded.
    $state = @{ Urls = [Collections.Generic.List[string]]::new(); Responses = @($Responses) }
    $send = {
        param([string]$Url)
        $state.Urls.Add($Url)
        $next = $state.Responses[[Math]::Min($state.Urls.Count, $state.Responses.Count) - 1]
        if ($next.Throw) { throw $next.Throw }
        return @{ StatusCode = $next.Status; Body = [byte[]]$next.Body.Clone() }
    }.GetNewClosure()
    return @{ State = $state; Send = $send }
}
function New-Clock([DateTime]$Start) {
    # One call per poll: Start, then 15 seconds later each time.
    $state = @{ Next = $Start; Calls = 0 }
    $clock = {
        $state.Calls++
        $now = $state.Next
        $state.Next = $now.AddSeconds(15)
        return $now
    }.GetNewClosure()
    return @{ State = $state; Clock = $clock }
}
function New-Sleep {
    $state = @{ Seconds = [Collections.Generic.List[int]]::new() }
    $sleep = { param($Seconds) $state.Seconds.Add($Seconds) }.GetNewClosure()
    return @{ State = $state; Sleep = $sleep }
}
function New-Publisher {
    # Create-only, as the evidence container's If-None-Match: * PUT: identical bytes reuse the first ETag,
    # different bytes under one name refuse.
    $store = @{}
    $publish = {
        param([string]$Name, [byte[]]$Bytes, [string]$MediaType)
        if ($store.ContainsKey($Name)) {
            if ((Get-VLiteS8Sha256 $store[$Name].bytes) -cne (Get-VLiteS8Sha256 $Bytes)) { throw 'fixture publisher: different bytes' }
            return $store[$Name].etag
        }
        $etag = '"0x8DD' + (Get-VLiteS8Sha256 $Bytes).Substring(0, 11).ToUpperInvariant() + '"'
        $store[$Name] = @{ bytes = [byte[]]$Bytes.Clone(); etag = $etag; media = $MediaType }
        return $etag
    }.GetNewClosure()
    return @{ Store = $store; Publish = $publish }
}
function New-Fixture($Responses) {
    $send = New-Send $Responses
    $clock = New-Clock $script:PollStart
    $sleep = New-Sleep
    $publisher = New-Publisher
    return @{ Send = $send; Clock = $clock; Sleep = $sleep; Publisher = $publisher; Retention = (New-VLiteS8C4Retention $publisher.Publish)
        Channel = (New-VLiteS8LogChannel $script:Workspace $send.Send $clock.Clock $sleep.Sleep) }
}
function Read-Binding($Fixture) {
    return (Read-VLiteS8StepOutput $Fixture.Channel $script:Job $script:Execution $script:BindingMarkers $script:NotBefore $Fixture.Retention)
}
function Read-Stage($Fixture) {
    return (Read-VLiteS8StepOutput $Fixture.Channel $script:StageJob $script:StageExecution @($script:StageMarker) $script:NotBefore $Fixture.Retention)
}
function Get-Retained($Fixture, $Ref) { return ,([byte[]]$Fixture.Publisher.Store[$Ref.name].bytes) }
function Test-Same([byte[]]$Left, [byte[]]$Right) { return ([Convert]::ToBase64String($Left) -ceq [Convert]::ToBase64String($Right)) }
function Assert-ReadRefuses($Responses, [string]$Rule, [string]$Case) {
    # A refusal is decided by the first response: no second GET, no wait.
    $fixture = New-Fixture $Responses
    Refuses { Read-Stage $fixture } $Rule
    Assert ($fixture.Send.State.Urls.Count -eq 1 -and $fixture.Sleep.State.Seconds.Count -eq 0 -and $fixture.Publisher.Store.Count -eq 0) "$Case refuses on its first response"
}
function Test-Access($Responses) {
    $fixture = New-Fixture $Responses
    $fixture.Result = $null
    $fixture.Message = Get-Message { $fixture.Result = Test-VLiteS8LogQueryAccess $fixture.Channel $fixture.Retention }
    return $fixture
}

# A resource-specific service has no legacy job rows. Against the old query this spends the
# full bound Pending; it must find the row on its first GET instead.
$resourceSend = {
    param($Url)
    $query = [Uri]::UnescapeDataString(($Url -split 'query=')[1].Split('&')[0])
    $cells = ''
    if ($query.StartsWith('ContainerAppConsoleLogs | where _ResourceId =~ ', [StringComparison]::Ordinal)) {
        $cells = '[' + (@(@('2026-12-03T10:00:07.2000000Z', $script:StageJob, $script:StageReplica,
            $script:GoldenStage, $script:VLiteS8EnvironmentId.ToLowerInvariant(), '2026-12-03T10:04:07.2000000Z') |
            ForEach-Object { ConvertTo-VLiteS8JsonString $_ }) -join ',') + ']'
    }
    $columns = '[{"name":"TimeGenerated","type":"datetime"},{"name":"JobName","type":"string"},' +
        '{"name":"ContainerGroupName","type":"string"},{"name":"Log","type":"string"},' +
        '{"name":"_ResourceId","type":"string"},{"name":"IngestedTime","type":"datetime"}]'
    # The legacy table exists too, but contains no rows for this environment's jobs.
    if ($query.StartsWith('ContainerAppConsoleLogs_CL ', [StringComparison]::Ordinal)) {
        $columns = '[{"name":"TimeGenerated","type":"datetime"},{"name":"ContainerJobName_s","type":"string"},' +
            '{"name":"ContainerGroupName_s","type":"string"},{"name":"Log_s","type":"string"}]'
    }
    return @{ StatusCode = 200; Body = (New-Bytes ('{"tables":[{"name":"PrimaryResult","columns":' + $columns + ',"rows":[' + $cells + ']}]}')) }
}
$resourceFixture = New-Fixture @((New-Response))
$resourceFixture.Channel.Send = $resourceSend
$resourceResult = Read-Stage $resourceFixture
Assert ($resourceResult.status -ceq 'Found' -and $resourceResult.attempts -eq 1) "resource-specific fake: expected Found in 1, got $($resourceResult.status) in $($resourceResult.attempts)"

# The exact KQL text and GET URL, byte for byte (the same literals on both shells).
Assert ((Get-VLiteS8LogQuery $script:Job $script:Execution $script:BindingMarkers) -ceq $script:BindingQuery) 'campaign-binding query text is pinned'
Assert ((Get-VLiteS8LogQuery $script:StageJob $script:StageExecution @($script:StageMarker)) -ceq $script:StageQuery) 'transfer-stage query text is pinned'
$encoded = $script:BindingUrl.Substring($script:BindingUrl.IndexOf('?query=') + 7)
Assert ([Uri]::UnescapeDataString($encoded.Substring(0, $encoded.IndexOf('&timespan='))) -ceq $script:BindingQuery) 'the pinned URL carries the pinned query'
Assert ($script:BindingUrl -cnotmatch '%[0-9A-F]?[a-f]' -and $script:AccessUrl -cnotmatch '%[0-9A-F]?[a-f]') 'pinned URLs use uppercase escapes'
Assert ((Assert-VLiteS8LogUrl $script:BindingUrl).AbsoluteUri -ceq $script:BindingUrl) 'the live sender gate admits the pinned URL unchanged'
# The longest URL the grammars admit still fits the GET form.
$longJob = 'v' + ('a' * 30) + 'b'
$longMarkers = @(1..8 | ForEach-Object { 'vlite.' + ('m' * 63) + $_ + '/9999' })
$longest = Get-VLiteS8LogUrl $script:Workspace (Get-VLiteS8LogQuery $longJob "$longJob-$('c' * 16)" $longMarkers) (Get-VLiteS8LogTimespan $script:NotBefore $script:PollStart)
Assert ($longest.Length -eq 1744 -and $longest.Length -le $script:VLiteS8LogMaxUrl) 'the longest output URL is 1744 characters, within the GET bound'
Assert ((Assert-VLiteS8LogUrl $longest).AbsoluteUri -ceq $longest) 'the gate admits the longest URL'
$c4 = [IO.File]::ReadAllText((Join-Path $PSScriptRoot 's8-c4-evidence.test.ps1'))
foreach ($golden in @($script:GoldenProduct, $script:GoldenSeedIntent, $script:GoldenSeedReceipt, $script:GoldenStage)) {
    Assert ($c4.Contains("'$golden'")) 'the goldens are the C4 suite''s frozen lines'
}

# Found on the first poll: campaign-binding's four lines, then its report.
$rows = @(for ($i = 0; $i -lt 4; $i++) { New-Row $script:BindingLines[$i] -Time "2026-12-03T10:00:05.$($i)000000Z" }) +
    @($script:Report | ForEach-Object { New-Row $_ -Time '2026-12-03T10:00:05.5000000Z' })
$f = New-Fixture @((New-Response $rows))
$result = Read-Binding $f
Assert ($result.status -ceq 'Found' -and $result.attempts -eq 1) 'Found on the first poll'
Assert ($f.Send.State.Urls.Count -eq 1 -and $f.Send.State.Urls[0] -ceq $script:BindingUrl) 'the one GET is the pinned URL'
Assert ($f.Sleep.State.Seconds.Count -eq 0 -and $f.Clock.State.Calls -eq 1) 'no wait when the lines are already there'
Assert ((@($result.lines.Keys) -join '|') -ceq ($script:BindingMarkers -join '|')) 'lines come in the requested marker order'
for ($i = 0; $i -lt 4; $i++) { Assert ($result.lines[$script:BindingMarkers[$i]] -ceq $script:BindingLines[$i]) "line $i is the golden line" }
Assert ($result.query.media_type -ceq 'text/plain' -and (Test-Same (Get-Retained $f $result.query) (New-Bytes $script:BindingQuery))) 'the query ArtifactRef holds the exact KQL text'
Assert ($result.query.raw_sha256 -ceq (Get-VLiteS8Sha256 (New-Bytes $script:BindingQuery))) 'the query ArtifactRef digests the KQL bytes'
Assert ($result.response.media_type -ceq 'application/json' -and (Test-Same (Get-Retained $f $result.response) $f.Send.State.Responses[0].Body)) 'the response ArtifactRef holds the deciding bytes'
$product = ConvertFrom-VLiteS8C4ProductLines ([string[]]@($result.lines.Values))
Assert ($product.scope.tenant_id -ceq ('1' * 32) -and $product.seed_receipt.name -clike '*/seed-receipt.json') 'the lines feed the campaign-binding consumer unchanged'

# Found after three polls without every line (ingestion delay), the rows out of time order among other stdout.
$scrambled = @((New-Row $script:BindingLines[3] -Time '2026-12-03T10:00:05.0000000Z'), (New-Row $script:Report[0]), (New-Row $script:BindingLines[1] -Time '2026-12-03T10:00:09.0000000Z'),
    (New-Row $script:Noise), (New-Row $script:BindingLines[0] -Time '2026-12-03T10:00:08.0000000Z'), (New-Row $script:Report[2]), (New-Row $script:BindingLines[2]), (New-Row $script:Report[3]))
$f = New-Fixture @((New-Response @()), (New-Response @((New-Row $script:Noise))), (New-Response @((New-Row $script:BindingLines[0]), (New-Row $script:BindingLines[2]))),
    (New-Response $scrambled))
$result = Read-Binding $f
Assert ($result.status -ceq 'Found' -and $result.attempts -eq 4 -and $f.Send.State.Urls.Count -eq 4) 'Found after three polls with exactly four GETs'
Assert ((@($f.Sleep.State.Seconds) -join ',') -ceq '15,15,15' -and $f.Clock.State.Calls -eq 4) 'one 15 s wait between polls'
Assert ($f.Send.State.Urls[3] -ceq $script:BindingUrl.Replace('10%3A06%3A30Z', '10%3A07%3A15Z')) 'each window ends at its own poll time'
for ($i = 0; $i -lt 4; $i++) { Assert ($result.lines[$script:BindingMarkers[$i]] -ceq $script:BindingLines[$i]) "scrambled line $i maps back to its marker" }
Assert ((@($result.lines.Keys) -join '|') -ceq ($script:BindingMarkers -join '|')) 'scrambled lines come back in the requested order'
Assert ((Test-Same (Get-Retained $f $result.response) $f.Send.State.Responses[3].Body) -and
    -not (Test-Same $f.Send.State.Responses[0].Body $f.Send.State.Responses[3].Body)) 'the retained response is the deciding fourth one'
foreach ($url in $f.Send.State.Urls) { Assert ((Assert-VLiteS8LogUrl $url).AbsoluteUri -ceq $url) 'every poll URL passes the live sender gate' }

# Pending after exactly the bound: 60 GETs, 59 waits, no lines, and the last response retained.
$first = New-Response @((New-Row $script:BindingLines[1]))
$partial = New-Response (@($script:BindingLines[0..2] | ForEach-Object { New-Row $_ }) + @((New-Row $script:Report[1])))
$f = New-Fixture (@($first) + @(1..58 | ForEach-Object { New-Response @() }) + @($partial))
$result = Read-Binding $f
Assert ($result.status -ceq 'Pending' -and $result.attempts -eq 60 -and $f.Send.State.Urls.Count -eq 60 -and $f.Clock.State.Calls -eq 60) 'Pending after exactly 60 GETs'
Assert ($f.Sleep.State.Seconds.Count -eq 59 -and @($f.Sleep.State.Seconds | Where-Object { $_ -ne 15 }).Count -eq 0) '59 waits of 15 s'
Assert ($result.lines -is [Collections.IDictionary] -and $result.lines.Count -eq 0) 'Pending has no lines: never a partial set, never a default'
Assert ((Test-Same (Get-Retained $f $result.response) $partial.Body) -and -not (Test-Same $partial.Body $first.Body)) 'Pending retains the last response'
Assert (Test-Same (Get-Retained $f $result.query) (New-Bytes $script:BindingQuery)) 'Pending retains the query text'

# transfer-stage: one marker; vlite.dd009-c4-stage/12 is another marker's line, and an indented copy claims nothing.
$f = New-Fixture @((New-Response @((New-StageRow 'vlite.dd009-c4-stage/12 {"schema":"vlite.dd009-c4-stage/12"}'), (New-StageRow ('  ' + $script:GoldenStage)),
    (New-StageRow $script:GoldenStage))))
$result = Read-Stage $f
Assert ($result.status -ceq 'Found' -and $result.lines[$script:StageMarker] -ceq $script:GoldenStage -and $result.lines.Count -eq 1) 'the transfer-stage line is found'
$binding = @{ scope = @{ tenant_id = ('1' * 32); operations = @{ prefix = 'control/tenant-operations/' } } }
$stage = ConvertFrom-VLiteS8C4StageLine @($result.lines[$script:StageMarker]) $binding ('2' * 32)
Assert ($stage.fence -eq 3 -and $stage.attempt_id -ceq 'worker-0123456789abcdef0123456789abcdef') 'the stage line feeds its consumer unchanged'
$long = "$script:StageMarker " + ('x' * (16384 - $script:StageMarker.Length - 1))
$f = New-Fixture @((New-Response @((New-StageRow $long))))
Assert ($long.Length -eq 16384 -and (Read-Stage $f).lines[$script:StageMarker] -ceq $long) 'a 16384-character line is accepted'

# Refusals, each decided by the first response.
Assert-ReadRefuses @((New-Response @((New-StageRow ($long + 'x'))))) 'line' 'a 16385-character line'
Assert-ReadRefuses @((New-Response @((New-StageRow $script:GoldenStage), (New-StageRow $script:GoldenStage)))) 'duplicate' 'an identical second line'
Assert-ReadRefuses @((New-Response @((New-StageRow $script:GoldenStage), (New-StageRow "$script:StageMarker {`"other`":1}")))) 'duplicate' 'a different second line'
Assert-ReadRefuses @((New-Response @((New-StageRow $script:GoldenStage), (New-StageRow $script:GoldenStage "$script:StageExecution-z8k3v")))) 'duplicate' 'a second replica''s line'
foreach ($bad in @("$script:StageMarker{`"a`":1}", $script:StageMarker, "$script:StageMarker ", "$script:StageMarker`t{`"a`":1}",
        "$script:StageMarker {`"a`":`"$([char]1)`"}", "$script:StageMarker {`"a`":`"$([char]0x7F)`"}", "$script:StageMarker {`"a`":`"$([char]0xE9)`"}")) {
    Assert-ReadRefuses @((New-Response @((New-StageRow $bad)))) 'line' 'a malformed marker line'
}
Assert-ReadRefuses @((New-Response @((New-StageRow $script:GoldenStage $script:StageReplica 'vha-s8-0123456789ab-drv-other')))) 'foreign' 'another job''s line'
Assert-ReadRefuses @((New-Response @((New-StageRow $script:Report[0] $script:StageReplica 'vha-s8-0123456789ab-drv-other')))) 'foreign' 'another job''s report line'
# (Script-scope loop variables never reuse a fixture's name: $replica would be $script:Replica.)
foreach ($otherReplica in @("$($script:StageExecution)x-q9t2x", "$script:StageJob-zzzzzzz-q9t2x", "$script:StageExecution-", $script:StageExecution)) {
    Assert-ReadRefuses @((New-Response @((New-StageRow $script:GoldenStage $otherReplica)))) 'foreign' "replica $otherReplica of another execution"
}
$good = New-Json @((New-StageRow $script:GoldenStage))
$table = $good.Substring(11, $good.Length - 13)
$invalid = New-Bytes (New-Json @((New-StageRow $script:GoldenStage), (New-StageRow 'report ~~~')))
$invalid[[Text.Encoding]::ASCII.GetString($invalid).IndexOf('~~~') + 1] = 0xFF
$cell = "`"$script:StageJob`",`"$script:StageReplica`""
foreach ($body in @((New-Bytes '{"tables":['), (New-Bytes '{}'), (New-Bytes '{"tables":{}}'), (New-Bytes '{"tables":[]}'), (New-Bytes "{`"tables`":[$table,$table]}"),
        (New-Bytes ('[' + $good + ']')), (New-Bytes ('{"tables":[],' + $good.Substring(1))), (New-Bytes (' ' + $good)),
        (New-Bytes ($good.Substring(0, $good.Length - 1) + ',"error":{"code":"PartialError","message":"partial"}}')),
        (New-Bytes ($good.Substring(0, $good.Length - 1) + ',"statistics":{}}')), (New-Bytes $good.Replace('"PrimaryResult"', '"Result"')),
        (New-Bytes $good.Replace('"name":"PrimaryResult",', '"name":"PrimaryResult","extra":1,')),
        (New-Bytes ('{"tables":[{"name":"PrimaryResult","columns":' + $script:Columns + ',"rows":{}}]}')),
        (New-Bytes ('{"tables":[{"name":"PrimaryResult","columns":' + $script:Columns + ',"rows":[["2026-12-03T10:00:07Z",' + $cell + ']]}]}')),
        (New-Bytes ('{"tables":[{"name":"PrimaryResult","columns":' + $script:Columns + ',"rows":[["2026-12-03T10:00:07Z",' + $cell + ',null]]}]}')),
        (New-Bytes ('{"tables":[{"name":"PrimaryResult","columns":' + $script:Columns + ',"rows":[["2026-12-03T10:00:07Z",' + $cell + ',5]]}]}')),
        (New-Bytes ('{"tables":[{"name":"PrimaryResult","columns":' + $script:Columns + ',"rows":[[null,' + $cell + ',"x"]]}]}')),
        (New-Bytes $good.Replace('"name":"Log"', '"name":"Message"')), (New-Bytes $good.Replace(',{"name":"Log","type":"string"}', '')),
        (New-Bytes $good.Replace('"name":"JobName"', '"name":"ContainerGroupName"').Replace('"name":"ContainerGroupName","type":"string"},{"name":"Log"', '"name":"JobName","type":"string"},{"name":"Log"')),
        (New-Bytes $good.Replace('"type":"datetime"', '"type":"string"')), (New-Bytes $good.Replace('{"name":"Log","type":"string"}', '{"name":"Log","type":"string","x":1}')),
        ([byte[]](@(0xEF, 0xBB, 0xBF) + [byte[]](New-Bytes $good))), $invalid)) {
    Assert-ReadRefuses @((New-Response -Body $body)) 'response' 'a malformed response'
}
Assert ((Read-Stage (New-Fixture @((New-Response -Body (New-Bytes $good))))).status -ceq 'Found') 'the unaltered body behind those cases is found'
$tokenBody = New-Bytes '{"error":{"code":"InsufficientAccessError","message":"Bearer eyJ0eXAiOiJKV1QiLCJhbGciOiJSUzI1NiJ9.fixture.token"}}'
foreach ($status in @(204, 301, 400, 401, 403, 404, 408, 429, 500, 503)) {
    Assert-ReadRefuses @((New-Response -Status $status -Body $tokenBody)) "http $status" "HTTP $status"
}
Assert-ReadRefuses @((New-Response -Body (New-Bytes ($good + (' ' * 16MB))))) 'oversized' 'a body over 16 MiB'
Assert-ReadRefuses @((New-Response -Body ([byte[]]::new(16MB)))) 'response' 'a 16 MiB body (not oversized; refused as malformed)'
foreach ($reply in @('not a response', @{ StatusCode = '200'; Body = (New-Bytes $good) }, @{ StatusCode = 200; Body = $good })) {
    $send = { param([string]$Url) $reply }.GetNewClosure()
    $channel = New-VLiteS8LogChannel $script:Workspace $send (New-Clock $script:PollStart).Clock (New-Sleep).Sleep
    Refuses { Read-VLiteS8StepOutput $channel $script:StageJob $script:StageExecution @($script:StageMarker) $script:NotBefore (New-VLiteS8C4Retention (New-Publisher).Publish) } 'response'
}

# Input grammars refuse before any request.
$f = New-Fixture @((New-Response @((New-StageRow $script:GoldenStage))))
foreach ($badJob in @('Vha-s8-0123456789ab-drv-stage', ('a' + ('b' * 31) + 'c'), '1ha-s8', 'vha-s8-', 'vha_s8', "vha's8", 'v', '', $null, 5)) {
    Refuses { Get-VLiteS8LogQuery $badJob "$badJob-abc1234" @($script:StageMarker) } 'job'
    Refuses { Read-VLiteS8StepOutput $f.Channel $badJob "$badJob-abc1234" @($script:StageMarker) $script:NotBefore $f.Retention } 'job'
}
$j = $script:StageJob
foreach ($badExecution in @('vha-s8-0123456789ab-drv-other-abc1234', ("$j-" + ('a' * 17)), "$j-ABC1234", "$j-abc-def", "$j-", $j, "$j-abc'1", "$j-abc 1", $null)) {
    Refuses { Get-VLiteS8LogQuery $j $badExecution @($script:StageMarker) } 'execution'
    Refuses { Read-VLiteS8StepOutput $f.Channel $j $badExecution @($script:StageMarker) $script:NotBefore $f.Retention } 'execution'
}
$nine = @(1..9 | ForEach-Object { "vlite.marker-$_/1" })
foreach ($markers in @(@(), $nine, @("vlite.dd009'x/1"), @('vlite.dd009 x/1'), @('Vlite.dd009-x/1'), @('vlite.dd009-x'), @('vlite.dd009-x/12345'), @('vlite./1'),
        @($script:StageMarker, $script:StageMarker), @(5))) {
    Refuses { Get-VLiteS8LogQuery $j "$j-abc1234" $markers } 'marker'
    Refuses { Read-VLiteS8StepOutput $f.Channel $j "$j-abc1234" $markers $script:NotBefore $f.Retention } 'marker'
}
Refuses { Get-VLiteS8LogQuery $j "$j-abc1234" $null } 'marker'
Assert ((Get-VLiteS8LogQuery $j "$j-abc1234" @($nine[0..7])).Length -gt 0) 'eight markers are admitted'
foreach ($badWorkspace in @('5C0B6A3E-8F1D-4E2A-9B7C-0D1E2F3A4B5C', '{5c0b6a3e-8f1d-4e2a-9b7c-0d1e2f3a4b5c}', 'workspace', '', $null)) {
    Refuses { New-VLiteS8LogChannel $badWorkspace { } { } { } } 'workspace'
    $channel = New-VLiteS8LogChannel $script:Workspace $f.Send.Send $f.Clock.Clock $f.Sleep.Sleep
    $channel.WorkspaceCustomerId = $badWorkspace
    Refuses { Read-Stage @{ Channel = $channel; Retention = $f.Retention } } 'workspace'
}
foreach ($tamper in @({ param($c) $c.Attempts = 59 }, { param($c) $c.IntervalSeconds = 1 }, { param($c) $c.Attempts = '60' }, { param($c) $c.Remove('Send') })) {
    $channel = New-VLiteS8LogChannel $script:Workspace $f.Send.Send $f.Clock.Clock $f.Sleep.Sleep
    & $tamper $channel
    Refuses { Read-Stage @{ Channel = $channel; Retention = $f.Retention } } 'channel'
}
Refuses { Read-Stage @{ Channel = 'channel'; Retention = $f.Retention } } 'channel'
foreach ($badNotBefore in @([DateTime]::new(2026, 12, 3, 10, 0, 0, [DateTimeKind]::Local), [DateTime]::new(2026, 12, 3, 10, 0, 0, [DateTimeKind]::Unspecified),
        '2026-12-03T10:00:00Z', $null)) {
    Refuses { Read-VLiteS8StepOutput $f.Channel $j $script:StageExecution @($script:StageMarker) $badNotBefore $f.Retention } 'not-before'
}
foreach ($retention in @($null, @{}, @{ Publish = 'publish' })) {
    Refuses { Read-VLiteS8StepOutput $f.Channel $j $script:StageExecution @($script:StageMarker) $script:NotBefore $retention } 'retention'
}
foreach ($clock in @({ [DateTime]::new(2026, 12, 3, 10, 6, 0, [DateTimeKind]::Local) }, { $script:NotBefore.AddSeconds(-301) }, { '2026-12-03T10:06:00Z' })) {
    $channel = New-VLiteS8LogChannel $script:Workspace $f.Send.Send $clock $f.Sleep.Sleep
    Refuses { Read-Stage @{ Channel = $channel; Retention = $f.Retention } } 'clock'
}
Assert ($f.Send.State.Urls.Count -eq 0 -and $f.Publisher.Store.Count -eq 0) 'no input refusal sends a request or retains anything'

# The capacity probe's bare line (dd009-s8-readiness.md section 8): drv's own job prints one compact JSON line and no
# marker. It is read in the same GET form, bound and deadline rule, and nothing is retained here: phase 2 keeps the
# query's and the deciding response's bytes, since its evidence container is not ready yet.
$script:ProbeJob = 'vha-s8-0123456789ab-drv'
$script:ProbeExecution = "$script:ProbeJob-k3x9q2a"
$script:ProbeReplica = "$script:ProbeExecution-7zq4m"
$script:ProbeLine = '{"schema":"vlite.writer-image-measurement/1","platform":{"os":"linux","architecture":"x86_64","filesystem":"ext4","binary_sha256":"' +
    ('b7' * 32) + '"},"volume":{"measured":"parent","total_bytes":21474836480,"available_bytes":19327352832,"total_inodes":1310720,"available_inodes":1300000}}'
$script:ProbeQuery = "ContainerAppConsoleLogs | where _ResourceId =~ '$script:EnvironmentLiteral' | where JobName == 'vha-s8-0123456789ab-drv'" +
    " | where ContainerGroupName startswith_cs 'vha-s8-0123456789ab-drv-k3x9q2a-'" +
    ' | project TimeGenerated, JobName, ContainerGroupName, Log, _ResourceId, IngestedTime = ingestion_time() | order by TimeGenerated asc, ContainerGroupName asc, Log asc'
$script:ProbeUrl = "https://api.loganalytics.io/v1/workspaces/$script:Workspace/query?query=" +
    [Uri]::EscapeDataString($script:ProbeQuery).Replace("'", '%27').Replace('(', '%28').Replace(')', '%29') +
    '&timespan=2026-12-03T09%3A55%3A00Z%2F2026-12-03T10%3A06%3A30Z'
function New-ProbeRow([string]$Line, [string]$Replica = $script:ProbeReplica, [string]$Job = $script:ProbeJob) { return (New-Row $Line $Replica $Job) }
function Read-Probe($Fixture) { return (Read-VLiteS8StepLine $Fixture.Channel $script:ProbeJob $script:ProbeExecution $script:NotBefore) }
function Assert-ProbeRefuses($Responses, [string]$Rule, [string]$Case) {
    # A refusal is decided by the first response: no second GET, no wait.
    $fixture = New-Fixture $Responses
    Refuses { Read-Probe $fixture } $Rule
    Assert ($fixture.Send.State.Urls.Count -eq 1 -and $fixture.Sleep.State.Seconds.Count -eq 0) "$Case refuses on its first response"
}
Assert ((Get-VLiteS8LogLineQuery $script:ProbeJob $script:ProbeExecution) -ceq $script:ProbeQuery) 'the probe''s query text is pinned: the execution''s rows with no marker filter'
Assert ((Get-VLiteS8LogQuery $script:ProbeJob $script:ProbeExecution @($script:StageMarker)).StartsWith($script:ProbeQuery.Substring(0, $script:ProbeQuery.IndexOf(' | project')), [StringComparison]::Ordinal)) 'the marker and line queries share the execution''s scope'
Assert ((Assert-VLiteS8LogUrl $script:ProbeUrl).AbsoluteUri -ceq $script:ProbeUrl) 'the live sender gate admits the probe''s URL unchanged'
# Found on the first GET: an empty Log is no line, and the record keeps the query's and the response's exact bytes.
$f = New-Fixture @((New-Response @((New-ProbeRow ''), (New-ProbeRow $script:ProbeLine))))
$line = Read-Probe $f
Assert ($line.status -ceq 'Found' -and $line.line -ceq $script:ProbeLine -and $line.attempts -eq 1 -and $f.Send.State.Urls.Count -eq 1 -and
    $f.Send.State.Urls[0] -ceq $script:ProbeUrl -and $f.Sleep.State.Seconds.Count -eq 0) 'the probe line is not found on its first GET, the pinned URL'
Assert ((Test-Same $line.query (New-Bytes $script:ProbeQuery)) -and (Test-Same $line.response $f.Send.State.Responses[0].Body) -and
    $line.responseSha256 -ceq (Get-VLiteS8Sha256 $f.Send.State.Responses[0].Body) -and $line.delaySeconds -eq 240 -and
    $f.Publisher.Store.Count -eq 0) 'the probe read does not keep the query''s and the deciding response''s exact bytes, or retained something'
Assert ((Get-VLiteS8SortedKeys $line) -ceq 'attempts,delaySeconds,line,query,response,responseSha256,status') 'the probe read record does not have exactly its fields'
# Found after two GETs without it (ingestion delay), 15 s apart, each window ending at its own poll.
$f = New-Fixture @((New-Response @()), (New-Response @((New-ProbeRow ''))), (New-Response @((New-ProbeRow $script:ProbeLine))))
$line = Read-Probe $f
Assert ($line.status -ceq 'Found' -and $line.attempts -eq 3 -and (@($f.Sleep.State.Seconds) -join ',') -ceq '15,15' -and $f.Clock.State.Calls -eq 3 -and
    $f.Send.State.Urls[2] -ceq $script:ProbeUrl.Replace('10%3A06%3A30Z', '10%3A07%3A00Z') -and (Test-Same $line.response $f.Send.State.Responses[2].Body)) 'the probe line is not found on its third GET'
# Pending after exactly the bound: 60 GETs, 59 waits, no line, and the last response kept.
$last = New-Response @((New-ProbeRow ''))
$f = New-Fixture (@(1..59 | ForEach-Object { New-Response @() }) + @($last))
$line = Read-Probe $f
Assert ($line.status -ceq 'Pending' -and $null -eq $line.line -and $line.attempts -eq 60 -and $f.Send.State.Urls.Count -eq 60 -and
    $f.Sleep.State.Seconds.Count -eq 59 -and @($f.Sleep.State.Seconds | Where-Object { $_ -ne 15 }).Count -eq 0 -and
    (Test-Same $line.response $last.Body) -and $null -eq $line.delaySeconds) 'the probe read is not Pending after exactly 60 GETs and 59 waits, keeping the last response'
# A body past its deadline is no answer: the read polls on, and with every body late it is Pending with no response.
$f = New-Fixture @((New-Response -Throw $script:VLiteS8BodyDeadlineError), (New-Response @((New-ProbeRow $script:ProbeLine))))
$line = Read-Probe $f
Assert ($line.status -ceq 'Found' -and $line.attempts -eq 2 -and (@($f.Sleep.State.Seconds) -join ',') -ceq '15') 'a late first body did not poll on to the probe line'
$f = New-Fixture @((New-Response -Throw $script:VLiteS8BodyDeadlineError))
$line = Read-Probe $f
Assert ($line.status -ceq 'Pending' -and $line.attempts -eq 60 -and $null -eq $line.response -and $null -eq $line.responseSha256) 'every late body did not end Pending with no response'
$f = New-Fixture @((New-Response -Throw 'fixture: no response'))
Assert ((Get-Message { Read-Probe $f }) -ceq 'fixture: no response' -and $f.Send.State.Urls.Count -eq 1) 'a transport failure other than the body deadline did not stop the probe read'
# Refusals, each decided by the first response: a second non-empty line, whatever it says, a line that is not printable
# ASCII within MAX_LINE, a row of another job, execution or environment, a status other than 200, a malformed body.
Assert-ProbeRefuses @((New-Response @((New-ProbeRow $script:ProbeLine), (New-ProbeRow $script:ProbeLine)))) 'line-count' 'the probe line twice'
Assert-ProbeRefuses @((New-Response @((New-ProbeRow $script:ProbeLine), (New-ProbeRow ' ')))) 'line-count' 'a blank-looking second line'
Assert-ProbeRefuses @((New-Response @((New-ProbeRow '{"error":"writer_image_root_unverified: x"}'), (New-ProbeRow $script:ProbeLine)))) 'line-count' 'an error line beside the manifest'
$longProbe = '{' + ('x' * 16382) + '}'
Assert ($longProbe.Length -eq 16384 -and (Read-Probe (New-Fixture @((New-Response @((New-ProbeRow $longProbe)))))).line -ceq $longProbe) 'a 16384-character probe line is not accepted'
Assert-ProbeRefuses @((New-Response @((New-ProbeRow ($longProbe + 'x'))))) 'line' 'a 16385-character probe line'
foreach ($bad in @("{`"a`":`"$([char]1)`"}", "{`"a`":`"$([char]0x7F)`"}", "{`"a`":`"$([char]0xE9)`"}", "{`"a`":1}`t")) {
    Assert-ProbeRefuses @((New-Response @((New-ProbeRow $bad)))) 'line' 'a probe line that is not printable ASCII'
}
Assert-ProbeRefuses @((New-Response @((New-ProbeRow $script:ProbeLine $script:ProbeReplica "$script:ProbeJob-seed")))) 'foreign' 'a step job''s line'
foreach ($otherReplica in @("$($script:ProbeExecution)x-7zq4m", "$script:ProbeJob-zzzzzzz-7zq4m", "$script:ProbeExecution-", $script:ProbeExecution)) {
    Assert-ProbeRefuses @((New-Response @((New-ProbeRow $script:ProbeLine $otherReplica)))) 'foreign' "probe replica $otherReplica of another execution"
}
Assert-ProbeRefuses @((New-Response @((New-Row $script:ProbeLine $script:ProbeReplica $script:ProbeJob -Environment '/subscriptions/x/resourcegroups/y/providers/microsoft.app/managedenvironments/z')))) 'foreign' 'another environment''s row'
Assert-ProbeRefuses @((New-Response -Status 403 -Body $tokenBody)) 'http 403' 'an HTTP 403'
Assert-ProbeRefuses @((New-Response -Body (New-Bytes '{"tables":[]}'))) 'response' 'a malformed response'
# Every input refuses before any request.
$f = New-Fixture @((New-Response @((New-ProbeRow $script:ProbeLine))))
foreach ($badJob in @('Vha-s8-0123456789ab-drv', 'vha_s8', '', $null, 5)) {
    Refuses { Get-VLiteS8LogLineQuery $badJob "$badJob-abc1234" } 'job'
    Refuses { Read-VLiteS8StepLine $f.Channel $badJob "$badJob-abc1234" $script:NotBefore } 'job'
}
foreach ($badExecution in @("$script:StageJob-abc1234", "$script:ProbeJob-ABC1234", "$script:ProbeJob-", $script:ProbeJob, "$script:ProbeJob-abc'1", $null)) {
    Refuses { Get-VLiteS8LogLineQuery $script:ProbeJob $badExecution } 'execution'
    Refuses { Read-VLiteS8StepLine $f.Channel $script:ProbeJob $badExecution $script:NotBefore } 'execution'
}
foreach ($badNotBefore in @([DateTime]::new(2026, 12, 3, 10, 0, 0, [DateTimeKind]::Local), '2026-12-03T10:00:00Z', $null)) {
    Refuses { Read-VLiteS8StepLine $f.Channel $script:ProbeJob $script:ProbeExecution $badNotBefore } 'not-before'
}
$channel = New-VLiteS8LogChannel $script:Workspace $f.Send.Send $f.Clock.Clock $f.Sleep.Sleep
$channel.Attempts = 59
Refuses { Read-VLiteS8StepLine $channel $script:ProbeJob $script:ProbeExecution $script:NotBefore } 'channel'
Assert ($f.Send.State.Urls.Count -eq 0) 'a probe input refusal sent a request'

# The live sender is GET-only and refuses every other URL before any token use.
Assert (((Get-VLiteS8LogTokenArguments) -join ' ') -ceq "account get-access-token --subscription $script:VLiteS8Subscription --resource https://api.loganalytics.io --query accessToken --output tsv --only-show-errors") 'the token is for the query API on the S8 subscription'
${function:Assert-VLiteS8LiveGo} = $script:PassedGo
$runner = @{ Calls = [Collections.Generic.List[string]]::new() }
$sender = New-VLiteS8LogSender -GoMode Rehearsal -CandidateSha $liveCandidate -Handler $noHandler -TokenRunner ({ param([string[]]$Arguments) $runner.Calls.Add($Arguments -join ' '); throw 'fixture: token runner reached' }.GetNewClosure())
Assert ($sender.Ast.ParamBlock.Parameters.Count -eq 1 -and $sender.Ast.ParamBlock.Parameters[0].Name.VariablePath.UserPath -ceq 'Url') 'the sender takes a URL and nothing else: no method'
$base = "https://api.loganalytics.io/v1/workspaces/$script:Workspace/query"
foreach ($url in @('https://management.azure.com/subscriptions/x/query?query=a&timespan=PT1H',
        "https://api.loganalytics.azure.com/v1/workspaces/$script:Workspace/query?query=a&timespan=PT1H",
        "http://api.loganalytics.io/v1/workspaces/$script:Workspace/query?query=a&timespan=PT1H",
        "https://api.loganalytics.io.example.com/v1/workspaces/$script:Workspace/query?query=a&timespan=PT1H",
        "https://API.loganalytics.io/v1/workspaces/$script:Workspace/query?query=a&timespan=PT1H",
        "https://api.loganalytics.io:443/v1/workspaces/$script:Workspace/query?query=a&timespan=PT1H",
        "https://user@api.loganalytics.io/v1/workspaces/$script:Workspace/query?query=a&timespan=PT1H",
        "https://api.loganalytics.io/v1/workspaces/$script:Workspace/search?query=a&timespan=PT1H",
        "https://api.loganalytics.io/v1/workspaces/$script:Workspace/metadata",
        "https://api.loganalytics.io/v2/workspaces/$script:Workspace/query?query=a&timespan=PT1H",
        "https://api.loganalytics.io/v1/workspaces/$($script:Workspace.ToUpperInvariant())/query?query=a&timespan=PT1H",
        ($base + '?query=a'), ($base + '?timespan=PT1H&query=a'), ($base + '?query=a&timespan=PT1H&workspaces=b'), ($base + '?query=a&timespan=PT1H#f'),
        ($base + '?query=a b&timespan=PT1H'), ($base + '?query=a%7cb&timespan=PT1H'), ($base + '?query=a%41b&timespan=PT1H'), ($base + '?query=a%FFb&timespan=PT1H'),
        ($base + '?query=&timespan=PT1H'), ($base + '?query=' + ('a' * (2049 - ($base + '?query=&timespan=PT1H').Length)) + '&timespan=PT1H'),
        "https://management.azure.com/subscriptions/$script:VLiteS8Subscription/resourceGroups/rg/providers/Microsoft.App/jobs/j/getAuthToken?api-version=2024-03-01",
        $null)) {
    Refuses { & $sender $url } 'url'
}
Assert ($runner.Calls.Count -eq 0) 'no refused URL reaches the token runner'
foreach ($url in @($script:BindingUrl, $longest, $script:AccessUrl)) {
    Assert ((Get-Message { & $sender $url }) -ceq 'fixture: token runner reached') 'a query API URL reaches the token runner'
}
Assert ($runner.Calls.Count -eq 3 -and $runner.Calls[0] -ceq ((Get-VLiteS8LogTokenArguments) -join ' ')) 'the token runner gets the pinned arguments'
foreach ($token in @('', 'two words', $null)) {
    $bad = New-VLiteS8LogSender -GoMode Rehearsal -CandidateSha $liveCandidate -Handler $noHandler -TokenRunner ({ param([string[]]$Arguments) $token }.GetNewClosure())
    Refuses { & $bad $script:BindingUrl } 'token'
}
# Pre-go lane 1, F1: the default channel has no sender without a go mode and candidate, so it refuses when built. A
# sender's first request checks its go before the URL and the token; a refusal is checked again next time, a pass not.
foreach ($case in @(@{}, @{ GoMode = 'Cleanup'; CandidateSha = $liveCandidate }, @{ GoMode = 'Image'; CandidateSha = 'HEAD' })) {
    Assert ((Get-Message { New-VLiteS8LogSender @case }) -cmatch '\As8_go_refused: live: no (go mode|candidate)') 'a log sender was built without a go mode and candidate'
}
Assert ((Get-Message { New-VLiteS8LogChannel $script:Workspace }) -ceq 's8_go_refused: live: no go mode ') 'the default channel built a sender without a go'
# T2-2 (coordinator, batch 73): the sender's own token runner (the Azure CLI) and handler are live defaults. In process,
# where only the command line sets the live switch (VLiteS8Live, qualify-disposable-writer.ps1), a sender missing either
# seam refuses once its go mode and candidate are admitted, before anything runs; with both it is built.
foreach ($seams in @(@{}, @{ TokenRunner = { param([string[]]$Arguments) 'fixture-log-token' } }, @{ Handler = $noHandler })) {
    Assert ((Get-Message { New-VLiteS8LogSender -GoMode Rehearsal -CandidateSha $liveCandidate @seams }) -ceq 's8_live_refused: the log sender (only the command line runs a live default)') "T2-2 a log sender missing a seam was built in process: $((@($seams.Keys)) -join ',')"
}
Assert ((New-VLiteS8LogSender -GoMode Run -CandidateSha $liveCandidate -Handler $noHandler -TokenRunner { param([string[]]$Arguments) 'fixture-log-token' }) -is [scriptblock]) 'T2-2 a log sender with both seams was refused'
$runner.Calls.Clear()
$goSeen = $script:LiveGoChecks.Count
& {
    function Assert-VLiteS8LiveGo([string]$Mode, [string]$CandidateSha) { $script:LiveGoChecks.Add("$Mode $CandidateSha"); throw 's8_go_refused: fixture' }
    $gated = New-VLiteS8LogSender -GoMode Image -CandidateSha $liveCandidate -Handler $noHandler -TokenRunner ({ param([string[]]$Arguments) $runner.Calls.Add('token'); 'fixture-log-token' }.GetNewClosure())
    foreach ($url in @('https://management.azure.com/subscriptions/x', $script:BindingUrl)) {
        Assert ((Get-Message { & $gated $url }) -ceq 's8_go_refused: fixture') 'a refused go did not stop the log sender first'
    }
}
Assert ($runner.Calls.Count -eq 0 -and (@($script:LiveGoChecks | Select-Object -Skip $goSeen) -join '|') -ceq "Image $liveCandidate|Image $liveCandidate") 'a refused go reached the token, or was kept as passed'
$goSeen = $script:LiveGoChecks.Count
foreach ($url in @($script:BindingUrl, $script:AccessUrl)) {
    Assert ((Get-Message { & $sender $url }) -ceq 'fixture: token runner reached') 'a passed go stopped the log sender'
}
Assert ($script:LiveGoChecks.Count -eq $goSeen) 'a passed go was checked again'
${function:Assert-VLiteS8LiveGo} = $script:RealLiveGo
# By construction: outside comments the module never names another method, ARM, the log stream or az monitor.
$source = [IO.File]::ReadAllText((Join-Path $PSScriptRoot 's8-log-channel.ps1'))
$tokens = $null
$errors = $null
$null = [Management.Automation.Language.Parser]::ParseInput($source, [ref]$tokens, [ref]$errors)
$chars = $source.ToCharArray()
foreach ($token in $tokens) {
    if ($token.Kind -eq [Management.Automation.Language.TokenKind]::Comment) {
        for ($i = $token.Extent.StartOffset; $i -lt $token.Extent.EndOffset; $i++) { $chars[$i] = ' ' }
    }
}
$code = [string]::new($chars)
Assert ($errors.Count -eq 0 -and $code -notmatch 'post') 'no POST outside comments'
Assert ($code -notmatch 'getAuthToken|management\.azure|Invoke-RestMethod|Invoke-WebRequest|HttpMethod\]::new') 'no log stream or other HTTP client outside comments'
$methods = @([regex]::Matches($code, 'HttpMethod\]::(\w+)') | ForEach-Object { $_.Groups[1].Value })
Assert ($methods.Count -eq 1 -and $methods[0] -ceq 'Get') 'the one HTTP method is GET'
foreach ($name in @('s8-log-channel.ps1', 's8-log-channel.test.ps1')) {
    $text = [Text.Encoding]::GetEncoding(28591).GetString([IO.File]::ReadAllBytes((Join-Path $PSScriptRoot $name)))
    Assert ($text -cnotmatch '[^\x09\x0A\x0D\x20-\x7E]') "$name is ASCII"
}

# The preflight: one pinned read, retried only on transient failures, one pinned refusal.
$schema = New-SchemaBody
$a = Test-Access @((New-Response -Body $schema))
Assert ($a.Message -ceq '' -and $a.Result.status -is [int] -and $a.Result.status -eq 200 -and $a.Result.attempts -eq 1) 'the preflight passes on its first GET'
Assert ($a.Send.State.Urls.Count -eq 1 -and $a.Send.State.Urls[0] -ceq $script:AccessUrl -and $a.Sleep.State.Seconds.Count -eq 0) 'its one GET is the pinned URL, with no wait'
Assert ((Assert-VLiteS8LogUrl $script:AccessUrl).AbsoluteUri -ceq $script:AccessUrl) 'the live sender gate admits the preflight URL'
Assert ((Get-VLiteS8SortedKeys $a.Result) -ceq 'attempts,query,response,responseSha256,status') 'the read record has exactly its fields'
Assert ($a.Result.query.media_type -ceq 'text/plain' -and (Test-Same (Get-Retained $a $a.Result.query) (New-Bytes $script:AccessQuery))) 'the record''s query is the exact pinned KQL text'
Assert ($a.Result.response.media_type -ceq 'application/json' -and (Test-Same (Get-Retained $a $a.Result.response) $schema)) 'the record''s response is the deciding bytes'
Assert ($a.Result.responseSha256 -ceq (Get-VLiteS8Sha256 $schema) -and $a.Result.response.raw_sha256 -ceq $a.Result.responseSha256) 'the record''s digest is the deciding bytes'' raw SHA-256'
$unavailable = New-Bytes '{"error":{"code":"ServiceUnavailable","message":"retry"}}'
foreach ($transient in @((New-Response -Status 503 -Body $unavailable), (New-Response -Status 408 -Body $unavailable), (New-Response -Status 429 -Body $unavailable),
        (New-Response -Status 500 -Body $unavailable), (New-Response -Status 599 -Body $unavailable), (New-Response -NoResponse))) {
    $a = Test-Access @($transient, (New-Response -Body $schema))
    Assert ($a.Message -ceq '' -and $a.Result.attempts -eq 2 -and $a.Send.State.Urls.Count -eq 2 -and (@($a.Sleep.State.Seconds) -join ',') -ceq '15') "the preflight passes after one transient failure ($($transient.Status))"
    Assert ((Test-Same (Get-Retained $a $a.Result.response) $schema) -and $a.Result.responseSha256 -ceq (Get-VLiteS8Sha256 $schema)) 'the record holds the deciding response, not the transient one'
}
foreach ($plan in @(@((New-Response -Status 503 -Body $unavailable), (New-Response -Status 503 -Body $unavailable), (New-Response -Status 503 -Body $unavailable)),
        @((New-Response -NoResponse), (New-Response -Status 408 -Body $unavailable), (New-Response -Status 599 -Body $unavailable)))) {
    $a = Test-Access (@($plan) + @((New-Response -Body $schema)))
    Assert ($a.Message -ceq $script:AccessRefusal) 'transient failures past the bound refuse with exactly the pinned message'
    Assert ($a.Send.State.Urls.Count -eq 3 -and (@($a.Sleep.State.Seconds) -join ',') -ceq '15,15' -and $a.Publisher.Store.Count -eq 0) 'exactly three GETs and two waits, nothing retained'
}
$refusals = @{}
foreach ($status in @(403, 401, 404, 400, 409, 204, 301)) { $refusals["HTTP $status"] = @((New-Response -Status $status -Body $tokenBody)) }
$refusals['HTTP 204 with the schema'] = @((New-Response -Status 204 -Body $schema))
foreach ($name in @('TimeGenerated', 'JobName', 'ContainerGroupName', 'Log', '_ResourceId')) {
    $refusals["no $name"] = @((New-Response -Body (New-SchemaBody @($script:TableColumns | Where-Object { $_[0] -cne $name }))))
    $duplicates = @($script:TableColumns) + @(,@($name, 'string'))
    $retyped = @($script:TableColumns | ForEach-Object { if ($_[0] -ceq $name) { ,@($name, 'long') } else { ,$_ } })
    $refusals["duplicate $name"] = @((New-Response -Body (New-SchemaBody $duplicates)))
    $refusals["retyped $name"] = @((New-Response -Body (New-SchemaBody $retyped)))
}
$refusals['Log spelled lowercase'] = @((New-Response -Body (New-SchemaBody @($script:TableColumns | ForEach-Object { if ($_[0] -ceq 'Log') { ,@('log', 'string') } else { ,$_ } }))))
$refusals['TimeGenerated as a string'] = @((New-Response -Body (New-SchemaBody @($script:TableColumns | ForEach-Object { if ($_[0] -ceq 'TimeGenerated') { ,@('TimeGenerated', 'string') } else { ,$_ } }))))
$refusals['extra legacy table'] = @((New-Response -Body (New-Bytes ([Text.Encoding]::UTF8.GetString($schema).Replace(']}]}', ']},{"name":"ContainerAppConsoleLogs_CL","columns":[],"rows":[]}]}')))))
$refusals['a row from take 0'] = @((New-Response -Body (New-SchemaBody $script:TableColumns '["x"]')))
$refusals['a PartialError member'] = @((New-Response -Body (New-Bytes ([Text.Encoding]::ASCII.GetString($schema).TrimEnd('}') + ',"error":{"code":"PartialError"}}'))))
$refusals['not JSON'] = @((New-Response -Body (New-Bytes 'denied')))
foreach ($rule in @('token', 'oversized', 'url')) { $refusals["the sender's $rule refusal"] = @((New-Response -Throw "s8_log_refused: $rule")) }
foreach ($case in $refusals.Keys) {
    $a = Test-Access (@($refusals[$case]) + @((New-Response -Body $schema)))
    Assert ($a.Message -ceq $script:AccessRefusal) "$case refuses with exactly the pinned message"
    Assert ($a.Send.State.Urls.Count -eq 1 -and $a.Sleep.State.Seconds.Count -eq 0 -and $a.Publisher.Store.Count -eq 0) "$case refuses at once"
}
Assert (-not $script:AccessRefusal.Contains('eyJ') -and -not $script:AccessRefusal.Contains('Bearer')) 'the pinned refusal carries no token'
$send = { param([string]$Url) 'not a response' }
$sleep = New-Sleep
$channel = New-VLiteS8LogChannel $script:Workspace $send (New-Clock $script:PollStart).Clock $sleep.Sleep
Assert ((Get-Message { Test-VLiteS8LogQueryAccess $channel (New-VLiteS8C4Retention (New-Publisher).Publish) }) -ceq $script:AccessRefusal -and $sleep.State.Seconds.Count -eq 0) 'a malformed Send result refuses at once'
$f = New-Fixture @((New-Response -Body $schema))
Refuses { Test-VLiteS8LogQueryAccess 'channel' $f.Retention } 'channel'
Refuses { Test-VLiteS8LogQueryAccess $f.Channel $null } 'retention'
Assert ($f.Send.State.Urls.Count -eq 0) 'malformed preflight inputs refuse before any request'

function Test-LogSchemaDrift([string]$Text) {
    return $Text -cnotmatch '_CL|_s'
}
Assert (Test-LogSchemaDrift $source) 'channel and witness reader must have no legacy table or suffixed columns, even in comments'
foreach ($legacy in @('ContainerAppConsoleLogs_CL', 'JobName_s', 'ContainerGroupName_s', 'Log_s', 'RevisionName_s')) {
    Assert (-not (Test-LogSchemaDrift ($source + "`n# $legacy"))) "the source drift guard detects $legacy"
}

# Exact scope is independently checked on the response as well as in KQL.
$foreignRow = New-Row $script:GoldenStage $script:StageReplica $script:StageJob -Environment '/subscriptions/other'
Assert-ReadRefuses @((New-Response @($foreignRow))) 'foreign' 'another environment'
$delayRow = New-Row $script:GoldenStage $script:StageReplica $script:StageJob -Time '2026-12-03T10:00:00Z' -Ingested '2026-12-03T10:03:50Z'
$delayResult = Read-Stage (New-Fixture @((New-Response @($delayRow))))
Assert ($delayResult.delaySeconds[$script:StageMarker] -eq 230 -and $delayResult.maxDelaySeconds -eq 230) 'the measured ingestion delay is retained per line and at step level'
$negativeRow = New-Row $script:GoldenStage $script:StageReplica $script:StageJob -Time '2026-12-03T10:00:00Z' -Ingested '2026-12-03T09:55:00Z'
$negativeResult = Read-Stage (New-Fixture @((New-Response @($negativeRow))))
Assert ($negativeResult.delaySeconds[$script:StageMarker] -eq -300 -and $negativeResult.maxDelaySeconds -eq -300) 'negative delay within pinned skew is retained, never clamped'
$negativeRow.Ingested = '2026-12-03T09:54:59Z'
Assert-ReadRefuses @((New-Response @($negativeRow))) 'delay' 'negative delay beyond skew'
foreach ($badTime in @('', 'yesterday', '2026-02-31T10:00:00Z', '2026-12-03T10:00:00+01:00')) {
    $delayRow.Ingested = $badTime
    Assert-ReadRefuses @((New-Response @($delayRow))) 'response' 'invalid ingestion timestamp'
}
$multi = @((New-Row $script:BindingLines[0] -Ingested '2026-12-03T10:03:05.1000000Z'),
    (New-Row $script:BindingLines[1]), (New-Row $script:BindingLines[2]), (New-Row $script:BindingLines[3]))
$multiResult = Read-Binding (New-Fixture @((New-Response $multi)))
Assert ($multiResult.delaySeconds.Count -eq 4 -and $multiResult.delaySeconds[$script:BindingMarkers[0]] -eq 180 -and
    $multiResult.delaySeconds[$script:BindingMarkers[1]] -eq 240 -and $multiResult.maxDelaySeconds -eq 240) 'each line keeps its own delay and the step keeps the maximum'
$pendingDelay = Read-Binding (New-Fixture @((New-Response @($multi[0])), (New-Response)))
Assert ($pendingDelay.status -ceq 'Pending' -and $pendingDelay.lines.Count -eq 0 -and
    $pendingDelay.delaySeconds[$script:BindingMarkers[0]] -eq 180) 'Pending retains observed delays without returning partial marker lines'

# The preflight makes exactly these three injected GETs, with no transport or write authority.
$script:WorkspaceArmId = '/subscriptions/82506e98-9fdb-41f5-ab67-031005041a26/resourceGroups/vlite-ha-test-20261126/providers/Microsoft.OperationalInsights/workspaces/workspace-vlitehatest202611267IQS'
$script:ArmPaths = @("$($script:EnvironmentLiteral)?api-version=2024-03-01",
    "$script:EnvironmentLiteral/providers/Microsoft.Insights/diagnosticSettings?api-version=2021-05-01-preview",
    "$($script:WorkspaceArmId)?api-version=2023-09-01")
Assert (((Get-VLiteS8LogPreflightRequests) -join '|') -ceq ($script:ArmPaths -join '|')) 'the three ARM request paths and versions are pinned'
$script:EnvironmentJson = '{"properties":{"appLogsConfiguration":{"destination":"azure-monitor","logAnalyticsConfiguration":null}}}'
$script:DiagnosticsJson = '{"value":[{"name":"vlite-ha-qual-env-20261128","properties":{"workspaceId":"' + $script:WorkspaceArmId +
    '","logs":[{"category":"ContainerAppConsoleLogs","enabled":true}]}}]}'
# D5 ruling: the workspace the setting names is the one whose customerId is the run's input (the channel's).
$script:WorkspaceJson = '{"id":"' + $script:WorkspaceArmId.Replace('/resourceGroups/', '/resourcegroups/') + '","properties":{"customerId":"' + $script:Workspace + '","sku":{"name":"PerGB2018"}}}'
function New-ArmRead([string]$Json, [int]$Status = 200) { return @{ status = $Status; bytes = (New-Bytes $Json) } }
function Test-FullPreflight($EnvironmentRead = (New-ArmRead $script:EnvironmentJson), $DiagnosticRead = (New-ArmRead $script:DiagnosticsJson),
    $WorkspaceRead = (New-ArmRead $script:WorkspaceJson), [switch]$Buffer) {
    $fixture = New-Fixture @((New-Response -Body (New-SchemaBody)))
    $state = @{ Paths = [Collections.Generic.List[string]]::new(); Responses = @($EnvironmentRead, $DiagnosticRead, $WorkspaceRead) }
    $paths = $script:ArmPaths
    $get = {
        param($Path)
        $state.Paths.Add($Path)
        if ($Path -cne $paths[$state.Paths.Count - 1]) { throw 'fixture: unexpected ARM path' }
        return $state.Responses[$state.Paths.Count - 1]
    }.GetNewClosure()
    $fixture.Arm = $state
    $retention = $fixture.Retention
    if ($Buffer) { $retention = $null }
    $fixture.Message = Get-Message { $fixture.Result = Test-VLiteS8LogPreflight $fixture.Channel $retention $get -Buffer:$Buffer }
    return $fixture
}
$full = Test-FullPreflight
Assert ($full.Message -ceq '' -and $full.Result.reads.Count -eq 3 -and $full.Send.State.Urls.Count -eq 1) 'whole preflight passes with exactly three ARM reads and a schema query'
for ($i = 0; $i -lt 3; $i++) {
    $read = $full.Result.reads[$i]
    Assert ($read.method -ceq 'GET' -and $read.request -ceq $script:ArmPaths[$i] -and $read.status -eq 200 -and
        $read.responseSha256 -ceq (Get-VLiteS8Sha256 $full.Arm.Responses[$i].bytes) -and -not $read.Contains('response')) 'each ARM read retains the exact request, status and response SHA-256'
}
Assert ($full.Result.reads[0].decidingFields.destination -ceq 'azure-monitor' -and
    $null -eq $full.Result.reads[0].decidingFields.logAnalyticsConfiguration -and
    $full.Result.reads[1].decidingFields.workspaceId -ceq $script:WorkspaceArmId -and
    $full.Result.reads[1].decidingFields.category -ceq 'ContainerAppConsoleLogs' -and
    $full.Result.reads[1].decidingFields.enabled -eq $true -and $full.Result.reads[1].decidingFields.settingCount -eq 1 -and
    $full.Result.reads[2].decidingFields.customerId -ceq $script:Workspace -and
    $full.Result.reads[2].decidingFields.id -ceq $script:WorkspaceArmId.Replace('/resourceGroups/', '/resourcegroups/')) 'ARM deciding fields are recorded'
$caseMatch = Test-FullPreflight -DiagnosticRead (New-ArmRead $script:DiagnosticsJson.Replace($script:WorkspaceArmId, $script:WorkspaceArmId.ToUpperInvariant()))
Assert ($caseMatch.Message -ceq '') 'original workspace ARM ID match is case-insensitive'
$upperCustomer = Test-FullPreflight -WorkspaceRead (New-ArmRead $script:WorkspaceJson.Replace($script:Workspace, $script:Workspace.ToUpperInvariant()))
Assert ($upperCustomer.Message -ceq '' -and $upperCustomer.Result.reads[2].decidingFields.customerId -ceq $script:Workspace) 'the customer IDs compare as lowercase canonical GUIDs'
foreach ($badEnvironment in @(
        $script:EnvironmentJson.Replace('azure-monitor', 'log-analytics'),
        $script:EnvironmentJson.Replace('azure-monitor', 'Azure-Monitor'),
        $script:EnvironmentJson.Replace('null', '{}'),
        $script:EnvironmentJson.Replace(',"logAnalyticsConfiguration":null', ''),
        '{}', '[]', '{', '{"properties":null}')) {
    $full = Test-FullPreflight (New-ArmRead $badEnvironment)
    Assert ($full.Message -ceq $script:AccessRefusal -and $full.Arm.Paths.Count -eq 1 -and $full.Send.State.Urls.Count -eq 0) 'invalid environment refuses exactly before diagnostics or schema query'
}
$settingJson = $script:DiagnosticsJson.Substring(10, $script:DiagnosticsJson.Length - 12)
foreach ($badDiagnostics in @(
        '{"value":[]}', ('{"value":[' + $settingJson + ',' + $settingJson + ']}'),
        $script:DiagnosticsJson.Replace($script:WorkspaceArmId, "$script:WorkspaceArmId-other"),
        $script:DiagnosticsJson.Replace('"enabled":true', '"enabled":false'),
        $script:DiagnosticsJson.Replace('"enabled":true', '"enabled":"true"'),
        $script:DiagnosticsJson.Replace('ContainerAppConsoleLogs', 'ContainerAppSystemLogs'),
        $script:DiagnosticsJson.Replace('"logs":[{"category":"ContainerAppConsoleLogs","enabled":true}]', '"logs":[]'),
        $script:DiagnosticsJson.Replace(']}', '],"nextLink":"https://unexpected"}'),
        '{}', '[]', '{')) {
    $full = Test-FullPreflight -DiagnosticRead (New-ArmRead $badDiagnostics)
    Assert ($full.Message -ceq $script:AccessRefusal -and $full.Arm.Paths.Count -eq 2 -and $full.Send.State.Urls.Count -eq 0) 'invalid diagnostic settings refuse exactly before the schema query'
}
foreach ($badRead in @((New-ArmRead $script:EnvironmentJson 403), (New-ArmRead $script:EnvironmentJson 500),
        @{ status = '200'; bytes = (New-Bytes '{}') }, @{ status = 200; bytes = '{}' }, $null)) {
    $full = Test-FullPreflight $badRead
    Assert ($full.Message -ceq $script:AccessRefusal -and $full.Arm.Paths.Count -eq 1) 'environment read failures refuse with the pinned message'
    $full = Test-FullPreflight -DiagnosticRead $badRead
    Assert ($full.Message -ceq $script:AccessRefusal -and $full.Arm.Paths.Count -eq 2) 'diagnostic read failures refuse with the pinned message'
    $full = Test-FullPreflight -WorkspaceRead $badRead
    Assert ($full.Message -ceq $script:AccessRefusal -and $full.Arm.Paths.Count -eq 3 -and $full.Send.State.Urls.Count -eq 0) 'workspace read failures refuse with the pinned message'
}
# D5 ruling: a setting that names the original workspace, whose customerId is not the run's, refuses before the query.
$otherCustomer = '0f0e0d0c-0b0a-4909-8807-060504030201'
foreach ($badWorkspace in @(
        $script:WorkspaceJson.Replace($script:Workspace, $otherCustomer),
        $script:WorkspaceJson.Replace($script:Workspace, $script:Workspace.Replace('-', '')),
        $script:WorkspaceJson.Replace($script:Workspace, "{$script:Workspace}"),
        $script:WorkspaceJson.Replace($script:Workspace, ''),
        $script:WorkspaceJson.Replace('"customerId":"' + $script:Workspace + '",', ''),
        $script:WorkspaceJson.Replace('"' + $script:Workspace + '"', '7'),
        $script:WorkspaceJson.Replace('workspace-vlitehatest202611267IQS', 'workspace-other'),
        $script:WorkspaceJson.Replace(',"properties":', ',"other":'),
        '{}', '[]', '{')) {
    $full = Test-FullPreflight -WorkspaceRead (New-ArmRead $badWorkspace)
    Assert ($full.Message -ceq $script:AccessRefusal -and $full.Arm.Paths.Count -eq 3 -and $full.Send.State.Urls.Count -eq 0) 'a workspace other than the run''s refuses exactly before the schema query'
}
# h-wiring D1: buffered, the preflight retains nothing and keeps each deciding byte for a later create-only publish.
$buffered = Test-FullPreflight -Buffer
Assert ($buffered.Message -ceq '' -and $buffered.Publisher.Store.Count -eq 0 -and $buffered.Result.reads.Count -eq 3) 'a buffered preflight passes and retains nothing'
for ($i = 0; $i -lt 3; $i++) {
    $read = $buffered.Result.reads[$i]
    Assert ($read.response -is [byte[]] -and (Test-Same $read.response $buffered.Arm.Responses[$i].bytes) -and
        $read.responseSha256 -ceq (Get-VLiteS8Sha256 $read.response)) 'each buffered ARM read keeps its exact bytes beside their SHA-256'
}
$access = $buffered.Result.queryAccess
Assert ((Get-VLiteS8SortedKeys $access) -ceq 'attempts,query,response,responseSha256,status' -and $access.query -is [byte[]] -and
    (Test-Same $access.query (New-Bytes $script:AccessQuery)) -and $access.response -is [byte[]] -and (Test-Same $access.response (New-SchemaBody)) -and
    $access.responseSha256 -ceq (Get-VLiteS8Sha256 $access.response) -and $access.status -eq 200 -and $access.attempts -eq 1) 'the buffered query record holds the exact query text and deciding response'
$buffered.Arm.Responses[0].bytes[0] = [byte]0x20
Assert ($buffered.Result.reads[0].response[0] -eq [byte]0x7B) 'a buffered read is a copy of the response bytes'
$f = New-Fixture @((New-Response -Body (New-SchemaBody)))
Refuses { Test-VLiteS8LogQueryAccess $f.Channel $f.Retention -Buffer } 'retention'
Refuses { Test-VLiteS8LogPreflight $f.Channel $f.Retention { throw 'fixture: never read' } -Buffer } 'retention'
Assert ($f.Send.State.Urls.Count -eq 0 -and $f.Publisher.Store.Count -eq 0) 'a buffered preflight with a retention refuses before any request'
$f = New-Fixture @((New-Response -Status 403 -Body $tokenBody))
Assert ((Get-Message { Test-VLiteS8LogQueryAccess $f.Channel $null -Buffer }) -ceq $script:AccessRefusal -and $f.Publisher.Store.Count -eq 0) 'a buffered refusal is the same pinned message'
$fullFixture = New-Fixture @((New-Response -Body (New-SchemaBody)))
Assert ((Get-Message { Test-VLiteS8LogPreflight $fullFixture.Channel $fullFixture.Retention { throw 'sensitive body' } }) -ceq $script:AccessRefusal) 'ARM callback errors are replaced with the pinned message'
Assert ((Get-Message { Test-VLiteS8LogPreflight $fullFixture.Channel $fullFixture.Retention $null }) -ceq $script:AccessRefusal) 'missing ARM callback refuses'

# The new app reader preserves the event parser's exact receipt/quarantine and run-identity checks.
$witnessApp = 'vha-s8-123456abcdef-w0'
$witnessRevision = "$witnessApp--abc"
$witnessReplica = "$witnessRevision-5d9f-pod1"
$identity = @{ installationId = 'a1b2c3d4e5f60718'; scopeId = 'scope-1'; lineage = '0123456789abcdef' }
$event = @{ event = 'writer_image_receipt'; installation_id = $identity.installationId; scope_id = $identity.scopeId; lineage = $identity.lineage
    epoch = 2; nonce = ('9' * 32); revision = ('f' * 32); etag = '"0x8DC0123456789AB"'
    base = @{ set_id = '20261202T090000Z-0123456789abcdef'; epoch = 1; sequence = 5; manifest_sha256 = ('c' * 64) }
    writer_id_prefix = '1a2b3c4d'; claim_epoch = 2; claim_revision = ('e' * 32); claimed_unix_ms = [long]1764670000000 }
$witnessLine = ConvertTo-VLiteS8Canonical $event
Assert ($witnessLine.StartsWith('{"base":', [StringComparison]::Ordinal)) 'the default witness marker is the actual sorted-key server prefix'
$witnessRow = @{ ContainerAppName = $witnessApp; RevisionName = $witnessRevision; ContainerGroupName = $witnessReplica
    Log = $witnessLine; _ResourceId = $script:EnvironmentLiteral.ToLowerInvariant() }
$witnessEvents = @(ConvertFrom-VLiteS8WitnessConsoleRows @($witnessRow) $identity $witnessApp)
Assert ($witnessEvents.Count -eq 1 -and $witnessEvents[0].replicaId -ceq $witnessReplica -and
    $witnessEvents[0].acaRevision -ceq $witnessRevision -and $witnessEvents[0].writerIdPrefix -ceq '1a2b3c4d' -and
    $witnessEvents[0].claimRevision -ceq ('e' * 32) -and $witnessEvents[0].authorityRevision -ceq ('f' * 32) -and
    $witnessEvents[0].base.sequence -eq 5 -and $witnessEvents[0].attemptId -ceq ('e-00000000000000000002/a-' + ('9' * 32))) 'object witness receipt keeps its run, attempt, revision and replica bindings'
$witnessColumns = @('ContainerAppName', 'RevisionName', 'ContainerGroupName', 'Log', '_ResourceId')
$witnessTable = @{ tables = @(@{ name = 'PrimaryResult'; columns = @($witnessColumns | ForEach-Object { @{ name = $_; type = 'string' } })
    rows = @(,@($witnessColumns | ForEach-Object { $witnessRow[$_] })) }) }
$tableEvents = @(ConvertFrom-VLiteS8WitnessConsoleRows $witnessTable $identity $witnessApp)
Assert ($tableEvents.Count -eq 1 -and $tableEvents[0].replicaId -ceq $witnessReplica -and $tableEvents[0].acaRevision -ceq $witnessRevision) 'query API table witness keeps revision and replica'
foreach ($requiredName in $witnessColumns) {
    $missingTable = @{ tables = @(@{ name = 'PrimaryResult'; rows = @()
        columns = @($witnessTable.tables[0].columns | Where-Object { $_.name -cne $requiredName }) }) }
    Refuses { ConvertFrom-VLiteS8WitnessConsoleRows $missingTable $identity $witnessApp } 'witness'
    $duplicateTable = @{ tables = @(@{ name = 'PrimaryResult'; rows = @()
        columns = @($witnessTable.tables[0].columns) + @(@{ name = $requiredName; type = 'string' }) }) }
    Refuses { ConvertFrom-VLiteS8WitnessConsoleRows $duplicateTable $identity $witnessApp } 'witness'
    $retypedTable = @{ tables = @(@{ name = 'PrimaryResult'; rows = @()
        columns = @($witnessTable.tables[0].columns | ForEach-Object {
            if ($_.name -ceq $requiredName) { @{ name = $requiredName; type = 'long' } } else { $_ }
        }) }) }
    Refuses { ConvertFrom-VLiteS8WitnessConsoleRows $retypedTable $identity $witnessApp } 'witness'
}
foreach ($badTable in @(@{ tables = @() }, @{ tables = @($witnessTable.tables[0], $witnessTable.tables[0]) },
        @{ tables = @(@{ name = 'PrimaryResult'; columns = $witnessTable.tables[0].columns; rows = @(,@('short')) }) },
        @{ tables = $witnessTable.tables; error = @{ code = 'PartialError' } },
        @{ tables = @(@{ name = 'ContainerAppConsoleLogs_CL'; columns = $witnessTable.tables[0].columns; rows = @() }) })) {
    Refuses { ConvertFrom-VLiteS8WitnessConsoleRows $badTable $identity $witnessApp } 'witness'
}
$quarantine = @{}
foreach ($key in $event.Keys) { if ($key -cnotin @('writer_id_prefix', 'claim_epoch', 'claim_revision', 'claimed_unix_ms')) { $quarantine[$key] = $event[$key] } }
$quarantine.event = 'writer_image_quarantined'; $quarantine.reason = 'writer_image_base_mismatch'
$quarantine.stage = 'restored'; $quarantine.quarantined_unix_ms = [long]1764670001000
$quarantineRow = $witnessRow.Clone(); $quarantineRow.Log = ConvertTo-VLiteS8Canonical $quarantine
$quarantined = @(ConvertFrom-VLiteS8WitnessConsoleRows @($quarantineRow) $identity $witnessApp)
Assert ($quarantined.Count -eq 1 -and $quarantined[0].reason -ceq 'writer_image_base_mismatch' -and
    $quarantined[0].stage -ceq 'restored' -and $quarantined[0].quarantinedUnixMs -eq 1764670001000) 'quarantine witness keeps reason, stage and timestamp'
foreach ($columnName in $witnessColumns) {
    foreach ($badValue in @($null, 5, @())) {
        $badRow = $witnessRow.Clone(); $badRow[$columnName] = $badValue
        Refuses { ConvertFrom-VLiteS8WitnessConsoleRows @($badRow) $identity $witnessApp } 'witness'
    }
    $badRow = $witnessRow.Clone(); $null = $badRow.Remove($columnName)
    Refuses { ConvertFrom-VLiteS8WitnessConsoleRows @($badRow) $identity $witnessApp } 'witness'
}
foreach ($pair in @(@('ContainerAppName', 'another-app'), @('_ResourceId', '/another/environment'),
        @('RevisionName', 'another-app--abc'), @('RevisionName', "$witnessApp--"), @('RevisionName', "$witnessApp--ABC"),
        @('ContainerGroupName', "$witnessApp--other-5d9f-pod1"), @('ContainerGroupName', "$witnessRevision-5d9f"),
        @('ContainerGroupName', "$witnessRevision-5d9f-pod1-extra"), @('ContainerGroupName', ' '))) {
    $badRow = $witnessRow.Clone(); $badRow[$pair[0]] = $pair[1]
    Refuses { ConvertFrom-VLiteS8WitnessConsoleRows @($badRow) $identity $witnessApp } 'witness'
}
# A matching replica on the wrong app revision still refuses.
$badRow = $witnessRow.Clone(); $badRow.RevisionName = 'another-app--abc'; $badRow.ContainerGroupName = 'another-app--abc-hash-pod'
Refuses { ConvertFrom-VLiteS8WitnessConsoleRows @($badRow) $identity $witnessApp } 'witness'
$noiseRow = $witnessRow.Clone(); $noiseRow.Log = 'listening'
Assert (@(ConvertFrom-VLiteS8WitnessConsoleRows @($noiseRow) $identity $witnessApp).Count -eq 0) 'non-witness stdout is ignored'
$foreignIdentity = $identity.Clone(); $foreignIdentity.scopeId = 'scope-2'
Assert ((Get-Message { ConvertFrom-VLiteS8WitnessConsoleRows @($witnessRow) $foreignIdentity $witnessApp }) -match 'scope_id') 'witness event identity is checked by the existing parser'
$secretRow = $witnessRow.Clone(); $secretRow.Log = $witnessLine.Replace('"event":', '"account_key":"secret","event":')
Assert ((Get-Message { ConvertFrom-VLiteS8WitnessConsoleRows @($secretRow) $identity $witnessApp }) -match 'key or secret field') 'witness event field checks are not weakened'
$witnessQuery = "ContainerAppConsoleLogs | where _ResourceId =~ '$script:EnvironmentLiteral' | where ContainerAppName == '$witnessApp'" +
    ' | where Log startswith_cs ''{"base":'' | project ContainerAppName, RevisionName, ContainerGroupName, Log, _ResourceId'
Assert ((Get-VLiteS8WitnessConsoleQuery $witnessApp) -ceq $witnessQuery) 'witness query pins table, environment first, app and exact server marker prefix'
Assert ((Get-VLiteS8WitnessConsoleQuery $witnessApp @('marker-a ', 'marker-b ')) -ceq
    ("ContainerAppConsoleLogs | where _ResourceId =~ '$script:EnvironmentLiteral' | where ContainerAppName == '$witnessApp'" +
        " | where Log startswith_cs 'marker-a ' or Log startswith_cs 'marker-b ' | project ContainerAppName, RevisionName, ContainerGroupName, Log, _ResourceId")) 'each witness marker has its own case-sensitive startswith predicate'
Refuses { Get-VLiteS8WitnessConsoleQuery "app' or true" } 'witness'
Refuses { Get-VLiteS8WitnessConsoleQuery $witnessApp @() } 'witness'
Refuses { Get-VLiteS8WitnessConsoleQuery $witnessApp @("bad`nline") } 'witness'

# Coordinator ruling 5: the sender reads its body within a deadline, and a body past it is no response: the read
# polls on within its bound and ends Pending there, and the preflight counts it as a transient failure. The stalls
# end at the fixture's outer bound, and each case runs on its own, so a red run reports every one.
$late = $script:VLiteS8BodyDeadlineError
$outer = $script:VLiteS8FakeBodyOuterMilliseconds
$deadlineFailures = [Collections.Generic.List[string]]::new()
function Deadline([string]$Name, [scriptblock]$Test) {
    try { & $Test } catch { $deadlineFailures.Add("$Name : $($_.Exception.Message)") }
}
${function:Assert-VLiteS8LiveGo} = $script:PassedGo
function New-FakeSender([object[]]$Responses, [int]$Deadline = 250) {
    # The live sender, its token a fixture's and its handler a FixtureHandler that answers $Responses in order.
    $handler = [VLiteS8BodyFake.FixtureHandler]::new()
    foreach ($response in $Responses) { $handler.Enqueue($response) }
    $send = New-VLiteS8LogSender -GoMode Rehearsal -CandidateSha $liveCandidate -TokenRunner ({ param([string[]]$Arguments) 'fixture-log-token' }) -Handler ({ $handler }.GetNewClosure()) -BodyDeadlineMilliseconds $Deadline
    # A sender without the handler seam would reach api.loganalytics.io: stop before any request.
    $limits = $send.Module.SessionState.PSVariable.GetValue('limits')
    if ($limits -isnot [Collections.IDictionary] -or $limits['Handler'] -isnot [scriptblock]) { throw 'fixture: the log sender took no handler seam; nothing was sent' }
    return @{ Handler = $handler; Send = $send }
}
Deadline 'the sender: a body that stalls after its headers is no response at its deadline' {
    $stalled = New-VLiteS8FakeBody (New-Bytes '{"tables":[') -Stall
    $response = New-VLiteS8FakeResponse 200 @{} $stalled
    $fake = New-FakeSender @($response)
    $outcome = Measure-VLiteS8Read { & $fake.Send $script:BindingUrl }
    Assert ($outcome.Message -ceq $late -and $outcome.Milliseconds -lt $outer) "the sender did not end at its body deadline: '$($outcome.Message)' after $($outcome.Milliseconds) ms"
    Assert (-not $late.StartsWith('s8_log_refused: ', [StringComparison]::Ordinal)) 'the body deadline is one of the sender''s refusals, not no response'
    Assert ($response.Content.Disposed -and $stalled.Disposed -and -not $stalled.OuterBoundReached) 'the sender left the stalled response undisposed'
    Assert ($fake.Handler.Requests.Count -eq 1 -and $fake.Handler.Requests[0] -ceq "GET $script:BindingUrl" -and
        $fake.Handler.Authorizations[0] -ceq 'Bearer fixture-log-token') 'the sender''s one request is not the GET of the pinned URL with the bearer token'
}
Deadline 'the sender: a slow body within the deadline is read whole, and its caps are its own' {
    $body = New-Bytes (New-Json @((New-StageRow $script:GoldenStage)))
    $fake = New-FakeSender @((New-VLiteS8FakeResponse 200 @{} (New-VLiteS8FakeBody $body -Chunk 64 -DelayMilliseconds 5))) 3000
    $answer = & $fake.Send $script:BindingUrl
    Assert ($answer.StatusCode -eq 200 -and $answer.Body -is [byte[]] -and (Test-Same $answer.Body $body)) 'the sender did not read a slow body whole'
    $unread = New-VLiteS8FakeBody ([byte[]]::new(16))
    $fake = New-FakeSender @((New-VLiteS8FakeResponse 200 @{ 'Content-Length' = [string](16MB + 1) } $unread))
    Refuses { & $fake.Send $script:BindingUrl } 'oversized'
    Assert ($unread.Reads -eq 0) 'the sender read a body whose declared length is over its cap'
    $fake = New-FakeSender @((New-VLiteS8FakeResponse 200 @{} (New-VLiteS8FakeBody ([byte[]]::new(16MB + 1)))))
    Refuses { & $fake.Send $script:BindingUrl } 'oversized'
}
Deadline 'the read: a body past its deadline is no response, so the read polls on to Found' {
    $stalled = New-VLiteS8FakeBody (New-Bytes '{"tables":[') -Stall
    $found = New-Response @((New-StageRow $script:GoldenStage))
    $fake = New-FakeSender @((New-VLiteS8FakeResponse 200 @{} $stalled), (New-VLiteS8FakeResponse 200 @{} (New-VLiteS8FakeBody $found.Body)))
    $sleep = New-Sleep
    $publisher = New-Publisher
    $channel = New-VLiteS8LogChannel $script:Workspace $fake.Send (New-Clock $script:PollStart).Clock $sleep.Sleep
    $result = Read-VLiteS8StepOutput $channel $script:StageJob $script:StageExecution @($script:StageMarker) $script:NotBefore (New-VLiteS8C4Retention $publisher.Publish)
    Assert ($result.status -ceq 'Found' -and $result.attempts -eq 2 -and $result.lines[$script:StageMarker] -ceq $script:GoldenStage) 'a stalled first GET did not poll on to Found'
    Assert ((@($sleep.State.Seconds) -join ',') -ceq '15' -and $fake.Handler.Requests.Count -eq 2 -and $stalled.Disposed) 'a stalled first GET was not one poll and one wait'
    Assert (Test-Same ([byte[]]$publisher.Store[$result.response.name].bytes) $found.Body) 'the retained response is not the second, deciding one'
}
Deadline 'the read: with every body past its deadline it is Pending at the bound, with no response to retain' {
    $f = New-Fixture @((New-Response -Throw $late))
    $result = Read-Stage $f
    Assert ($result.status -ceq 'Pending' -and $result.attempts -eq 60 -and $f.Send.State.Urls.Count -eq 60) 'a read whose every body stalls did not send exactly 60 GETs'
    Assert ($f.Sleep.State.Seconds.Count -eq 59 -and $result.lines -is [Collections.IDictionary] -and $result.lines.Count -eq 0) 'a read whose every body stalls did not wait 59 times, or has lines'
    Assert ($null -eq $result.response -and (Test-Same (Get-Retained $f $result.query) (New-Bytes $script:StageQuery)) -and $f.Publisher.Store.Count -eq 1) 'a read with no response retained a response, or not its query'
    # The bound's last GET stalls: Pending retains the last response that came.
    $last = New-Response @((New-StageRow 'stdout that claims no marker'))
    $f = New-Fixture (@(1..58 | ForEach-Object { New-Response @() }) + @($last) + @((New-Response -Throw $late)))
    $result = Read-Stage $f
    Assert ($result.status -ceq 'Pending' -and $result.attempts -eq 60 -and (Test-Same (Get-Retained $f $result.response) $last.Body)) 'Pending after a stalled last GET does not retain the last response that came'
}
Deadline 'the preflight: a body past its deadline is a transient failure, within its three GETs' {
    $a = Test-Access @((New-Response -Throw $late), (New-Response -Body $schema))
    Assert ($a.Message -ceq '' -and $a.Result.attempts -eq 2 -and (@($a.Sleep.State.Seconds) -join ',') -ceq '15') "the preflight did not pass after one stalled body: '$($a.Message)'"
    $a = Test-Access @((New-Response -Throw $late), (New-Response -Throw $late), (New-Response -Throw $late), (New-Response -Body $schema))
    Assert ($a.Message -ceq $script:AccessRefusal -and $a.Send.State.Urls.Count -eq 3 -and (@($a.Sleep.State.Seconds) -join ',') -ceq '15,15') 'three stalled bodies did not refuse after exactly three GETs'
    # Through the live sender: its first body stalls, its second passes.
    $stalled = New-VLiteS8FakeBody (New-Bytes '{"tables":[') -Stall
    $fake = New-FakeSender @((New-VLiteS8FakeResponse 200 @{} $stalled), (New-VLiteS8FakeResponse 200 @{} (New-VLiteS8FakeBody $schema)))
    $sleep = New-Sleep
    $channel = New-VLiteS8LogChannel $script:Workspace $fake.Send (New-Clock $script:PollStart).Clock $sleep.Sleep
    $record = Test-VLiteS8LogQueryAccess $channel (New-VLiteS8C4Retention (New-Publisher).Publish)
    Assert ($record.attempts -eq 2 -and $record.responseSha256 -ceq (Get-VLiteS8Sha256 $schema) -and (@($sleep.State.Seconds) -join ',') -ceq '15' -and
        $stalled.Disposed) 'the preflight through the live sender did not pass after one stalled body'
}
Deadline 'the read: delays measured before a late GET stay, and a late GET adds none' {
    $answered = New-Response @((New-Row $script:BindingLines[0] -Ingested '2026-12-03T10:03:05.1000000Z'))
    $f = New-Fixture @($answered, (New-Response -Throw $late))
    $result = Read-Binding $f
    Assert ($result.status -ceq 'Pending' -and $result.attempts -eq 60 -and $result.lines.Count -eq 0 -and $result.delaySeconds.Count -eq 1 -and
        $result.delaySeconds[$script:BindingMarkers[0]] -eq 180 -and $result.maxDelaySeconds -eq 180) 'a late GET lost the delay measured before it, or added one'
    Assert (Test-Same (Get-Retained $f $result.response) $answered.Body) 'Pending after late GETs does not retain the last response that came'
}
Deadline 'the whole preflight: an ARM read past its body deadline refuses at once, and a late query body is transient' {
    # Its three ARM reads are single GETs: one past its deadline stops the run before phase 2, as any failed read does.
    # Only its query access, which has its own bound, counts a late body as no response.
    $lateMessage = $late
    $reads = @((New-ArmRead $script:EnvironmentJson), (New-ArmRead $script:DiagnosticsJson), (New-ArmRead $script:WorkspaceJson))
    foreach ($stalledRead in 1, 2, 3) {
        $f = New-Fixture @((New-Response -Body $schema))
        $state = @{ Paths = [Collections.Generic.List[string]]::new() }
        $get = {
            param($Path)
            $state.Paths.Add($Path)
            if ($state.Paths.Count -eq $stalledRead) { throw $lateMessage }
            return $reads[$state.Paths.Count - 1]
        }.GetNewClosure()
        $message = Get-Message { Test-VLiteS8LogPreflight $f.Channel $f.Retention $get }
        Assert ($message -ceq $script:AccessRefusal -and $state.Paths.Count -eq $stalledRead -and $f.Send.State.Urls.Count -eq 0 -and
            $f.Sleep.State.Seconds.Count -eq 0) "ARM read $stalledRead past its body deadline did not refuse at once with the pinned message: '$message'"
    }
    $f = New-Fixture @((New-Response -Throw $late), (New-Response -Body $schema))
    $state = @{ Paths = [Collections.Generic.List[string]]::new() }
    $get = { param($Path) $state.Paths.Add($Path); return $reads[$state.Paths.Count - 1] }.GetNewClosure()
    $result = Test-VLiteS8LogPreflight $f.Channel $f.Retention $get
    Assert ($result.reads.Count -eq 3 -and ($state.Paths -join '|') -ceq ($script:ArmPaths -join '|') -and $result.queryAccess.attempts -eq 2 -and
        $f.Send.State.Urls.Count -eq 2 -and (@($f.Sleep.State.Seconds) -join ',') -ceq '15') 'the whole preflight did not pass after one late query body'
    # Phase 2's buffered preflight (h-wiring D1) is the same: the late body is no response, the next one decides.
    $f = New-Fixture @((New-Response -Throw $late), (New-Response -Body $schema))
    $state = @{ Paths = [Collections.Generic.List[string]]::new() }
    $get = { param($Path) $state.Paths.Add($Path); return $reads[$state.Paths.Count - 1] }.GetNewClosure()
    $result = Test-VLiteS8LogPreflight $f.Channel $null $get -Buffer
    Assert ($result.reads.Count -eq 3 -and $result.queryAccess.attempts -eq 2 -and (Test-Same $result.queryAccess.response $schema) -and
        $f.Send.State.Urls.Count -eq 2 -and $f.Publisher.Store.Count -eq 0) 'the buffered preflight did not pass after one late query body, keeping the deciding bytes'
}
if ($deadlineFailures.Count) { throw "ruling 5: $($deadlineFailures.Count) failing cases: $($deadlineFailures -join '; ')" }
${function:Assert-VLiteS8LiveGo} = $script:RealLiveGo
# T2-2(c): outside the regions that pass it, the go check is the real one, which refuses a mode that is not live.
$goRefusal = ''
try { Assert-VLiteS8LiveGo 'Postflight' ('0' * 40) } catch { $goRefusal = $_.Exception.Message }
Assert ($goRefusal -ceq 's8_go_refused: live: no go mode Postflight') "T2-2 the go passes outside the regions that need it: '$goRefusal'"

if (-not $Mutants) { Exit-VLiteS8AzGuard $azGuard }
Write-Output "s8-log-channel: $script:Checks checks passed"

if ($Mutants) {
    $changes = @(
        # The output read (Read-VLiteS8StepOutput).
        @('L01', 's8-log-channel.ps1', '-not $row.replica.StartsWith($prefix, [StringComparison]::Ordinal) -or', '$false -or'),
        @('L02', 's8-log-channel.ps1', ' | where ContainerGroupName startswith_cs ''$ExecutionName-''', ''),
        @('L03', 's8-log-channel.ps1', 'if ($found.Contains($marker)) { throw ''s8_log_refused: duplicate'' }', 'if ($false) { throw ''s8_log_refused: duplicate'' }'),
        @('L04', 's8-log-channel.ps1', 'if ($lines.Count -eq $list.Count)', 'if ($lines.Count -gt 0)'),
        @('L05', 's8-log-channel.ps1', '{ if ($found.Contains($marker)) { $lines[$marker] = $found[$marker].line } }', '{ if ($found.Contains($marker)) { $lines[$marker] = $found[$marker].line } else { $lines[$marker] = '''' } }'),
        @('L06', 's8-log-channel.ps1', '$attempt -le $script:VLiteS8LogAttempts;', '$attempt -le $script:VLiteS8LogAttempts + 1;'),
        @('L07', 's8-log-channel.ps1', '$attempt -le $script:VLiteS8LogAttempts;', '$attempt -lt $script:VLiteS8LogAttempts;'),
        @('L08', 's8-log-channel.ps1', '$line.Length -gt $script:VLiteS8LogMaxLine -or ', ''),
        @('L09', 's8-log-channel.ps1', '-not $line.StartsWith("$marker ", [StringComparison]::Ordinal) -or ', ''),
        @('L10', 's8-log-channel.ps1', '$deciding = $response.Body', 'if ($null -eq $deciding) { $deciding = $response.Body }'),
        @('L11', 's8-log-channel.ps1', 'try { $text = ConvertFrom-VLiteS8ArmBodyBytes $Body }', 'try { $text = [Text.Encoding]::UTF8.GetString($Body) }'),
        @('L12', 's8-arm-transport.ps1', '.Append($byte.ToString(''X2''))', '.Append($byte.ToString(''x2''))'),
        @('L13', 's8-log-channel.ps1', ' -or $line.Length -le $marker.Length + 1', ''),
        @('L14', 's8-log-channel.ps1', '$line -cmatch ''[^\x20-\x7e]'' -or', '$false -or'),
        @('L15', 's8-log-channel.ps1', '$row.job -cne $JobName -or ', ''),
        @('L16', 's8-log-channel.ps1', '"Log startswith_cs ''$marker ''"', '"Log startswith ''$marker ''"'),
        @('L17', 's8-log-channel.ps1', 'AddSeconds(-$script:VLiteS8LogSkewSeconds)', 'AddSeconds(0)'),
        @('L18', 's8-log-channel.ps1', '$uri = & $limits.AssertUrl $Url', '$uri = [Uri]::new($Url)'),
        @('L19', 's8-log-channel.ps1', 'if ($Response.StatusCode -ne 200)', 'if ($Response.StatusCode -ge 400)'),
        @('L20', 's8-log-channel.ps1', '(Get-VLiteS8SortedKeys $document[0]) -ceq ''tables'' -and', '$document[0].Contains(''tables'') -and'),
        @('L21', 's8-log-channel.ps1', 'if ($column[''name''] -cne $columns[$i][0] -or ', 'if ('),
        @('L22', 's8-log-channel.ps1', 'if ($Body.Length -gt $script:VLiteS8LogMaxBytes) { throw ''s8_log_refused: oversized'' }', ''),
        @('L23', 's8-log-channel.ps1', '$Body.Length -gt $script:VLiteS8LogMaxBytes', '$Body.Length -ge $script:VLiteS8LogMaxBytes'),
        @('L24', 's8-log-channel.ps1', '[a-z0-9.-]{1,64}/[0-9]{1,4}', '[^/]{1,64}/[0-9]{1,4}'),
        @('L25', 's8-log-channel.ps1', '$script:VLiteS8LogMaxMarkers = 8', '$script:VLiteS8LogMaxMarkers = 9'),
        @('L26', 's8-log-channel.ps1', 'if ($attempt -gt 1) { & $Channel.Sleep $script:VLiteS8LogIntervalSeconds }', '& $Channel.Sleep $script:VLiteS8LogIntervalSeconds'),
        @('L27', 's8-log-channel.ps1', '''Pending'' ([ordered]@{})', '''Pending'' $lines'),
        @('L28', 's8-log-channel.ps1', ' + ''(?![0-9])''', ''),
        @('L29', 's8-log-channel.ps1', '''\A[a-z0-9]{1,16}\z''', '''\A[a-z0-9-]{1,16}\z'''),
        @('L30', 's8-log-channel.ps1', '{0,30}', '{0,31}'),
        @('L31', 's8-log-channel.ps1', '$Channel.Attempts -ne $script:VLiteS8LogAttempts -or ', ''),
        @('L32', 's8-log-channel.ps1', ' -and $Url.Length -le $script:VLiteS8LogMaxUrl', ''),
        @('L33', 's8-log-channel.ps1', '$row.replica.Length -le $prefix.Length', '$false'),
        @('L34', 's8-log-channel.ps1', 'if ((ConvertTo-VLiteS8PercentEncoded ([Uri]::UnescapeDataString($value))) -cne $value) { throw ''s8_log_refused: url'' }', '$null = $value'),
        # The preflight (Test-VLiteS8LogQueryAccess).
        @('P01', 's8-log-channel.ps1', 'if ($hits.Count -ne 1 -or $hits[0][''type''] -cne $required[1]) { return $false }', '$null = $hits'),
        @('P02', 's8-log-channel.ps1', 'if ($status -eq 408 -or', 'if ($status -eq 403 -or $status -eq 408 -or'),
        @('P03', 's8-log-channel.ps1', '$attempt -le $script:VLiteS8LogAccessAttempts;', '$attempt -le $script:VLiteS8LogAccessAttempts + 1;'),
        @('P04', 's8-log-channel.ps1', '$attempt -le $script:VLiteS8LogAccessAttempts;', '$attempt -lt $script:VLiteS8LogAccessAttempts;'),
        @('P05', 's8-log-channel.ps1', 'try { $response = & $Channel.Send $url } catch { $refused = ', '$response = & $Channel.Send $url; if ($false) { $refused = '),
        @('P06', 's8-log-channel.ps1', 'if ($table[''rows''].Count -ne 0) { return $false }', ''),
        @('P07', 's8-log-channel.ps1', ' -or $hits[0][''type''] -cne $required[1]', ''),
        @('P08', 's8-log-channel.ps1', 'if ($hits.Count -ne 1 -or $hits[0][''type''] -cne $required[1])', 'if ($hits.Count -lt 1 -or $hits[0][''type''] -cne $required[1])'),
        @('P09', 's8-log-channel.ps1', '''phase 2 does not start (no grant is ever created for it)''', '''phase 2 does not start'''),
        @('P10', 's8-log-channel.ps1', '($status -ge 500 -and $status -le 599)', '($status -ge 500 -and $status -le 503)'),
        @('P11', 's8-log-channel.ps1', 'if ($status -ne 200 -or', 'if ($status -ge 300 -or'),
        @('P12', 's8-log-channel.ps1', 'if ($attempt -gt 1) { & $Channel.Sleep $script:VLiteS8LogAccessIntervalSeconds }', '& $Channel.Sleep $script:VLiteS8LogAccessIntervalSeconds'),
        @('P13', 's8-log-channel.ps1', 'if ($refused) { throw $script:VLiteS8LogAccessRefusal }', 'if ($false) { throw $script:VLiteS8LogAccessRefusal }'),
        @('T01', 's8-log-channel.ps1', ' | where _ResourceId =~ ''$script:VLiteS8EnvironmentId''', ''),
        @('T02', 's8-log-channel.ps1', '_ResourceId =~', '_ResourceId =='),
        @('T03', 's8-log-channel.ps1', 'Table = ''ContainerAppConsoleLogs''', 'Table = ''ContainerAppConsoleLogs_CL'''),
        @('T04', 's8-log-channel.ps1', '@(''JobName'', ''string'')', '@(''JobName_s'', ''string'')'),
        @('T05', 's8-log-channel.ps1', '$logs.destination -cne ''azure-monitor''', '$false'),
        @('T06', 's8-log-channel.ps1', '$document.value.Count -ne 1', '$document.value.Count -lt 1'),
        @('T07', 's8-log-channel.ps1', '$properties.workspaceId -ine $workspace[0].id', '$properties.workspaceId -cne $workspace[0].id'),
        @('T08', 's8-log-channel.ps1', '$categories.Count -ne 1 -or $categories[0].enabled -isnot [bool] -or -not $categories[0].enabled', '$false'),
        @('T09', 's8-log-channel.ps1', '$delays[$marker] = $found[$marker].delaySeconds', '$null = $found[$marker].delaySeconds'),
        @('T10', 's8-log-channel.ps1', '$row.RevisionName -cnotmatch (''\A'' + [regex]::Escape($AppName) + ''--[a-z0-9]+(?:-[a-z0-9]+)*\z'')', '$false'),
        @('T11', 's8-log-channel.test.ps1', 'return $Text -cnotmatch ''_CL|_s''', 'return $true'),
        # Coordinator ruling 5: the old unbounded read back in the sender, a body past its deadline ending the read early
        # or refusing it, an empty body retained when no response came, the sender refusing at its deadline, and the
        # whole preflight skipping an ARM read past its deadline instead of refusing.
        @('L35', 's8-log-channel.ps1', '$body = & $limits.ReadBody $response $limits.MaxBytes $limits.BodyDeadline ''s8_log_refused: oversized''', '$length = $response.Content.Headers.ContentLength; if ($null -ne $length -and $length -gt $limits.MaxBytes) { throw ''s8_log_refused: oversized'' }; $stream = $response.Content.ReadAsStreamAsync().GetAwaiter().GetResult(); $memory = [IO.MemoryStream]::new(); $buffer = New-Object byte[] 8192; while (($read = $stream.Read($buffer, 0, $buffer.Length)) -gt 0) { if ($memory.Length + $read -gt $limits.MaxBytes) { throw ''s8_log_refused: oversized'' }; $memory.Write($buffer, 0, $read) }; $body = $memory.ToArray()'),
        @('L36', 's8-log-channel.ps1', 'if ($late) { continue }', 'if ($late) { break }'),
        @('L37', 's8-log-channel.ps1', 'catch { if ($_.Exception.Message -cne $script:VLiteS8BodyDeadlineError) { throw }; $late = $true }', 'catch { throw }'),
        @('L38', 's8-log-channel.ps1', '$responseRef = $null', '$responseRef = New-VLiteS8C4Artifact ([byte[]]::new(0)) ''application/json'' $Retention'),
        @('P14', 's8-log-channel.ps1', '$body = & $limits.ReadBody $response $limits.MaxBytes $limits.BodyDeadline ''s8_log_refused: oversized''', 'try { $body = & $limits.ReadBody $response $limits.MaxBytes $limits.BodyDeadline ''s8_log_refused: oversized'' } catch { throw ''s8_log_refused: deadline'' }'),
        @('P15', 's8-log-channel.ps1', '} catch { throw $script:VLiteS8LogAccessRefusal }', '} catch { if ($_.Exception.Message -ceq $script:VLiteS8BodyDeadlineError) { continue }; throw $script:VLiteS8LogAccessRefusal }'),
        # The capacity probe's bare line (Read-VLiteS8StepLine, section 8): an empty Log counted as a line, a second
        # line, an overlong or unprintable line or a foreign row admitted, the bound changed, a late body ending the
        # read, the first response kept instead of the deciding one, the read going on after its line, a marker filter.
        @('L39', 's8-log-channel.ps1', 'if ($text.Length -eq 0) { continue }', ''),
        @('L40', 's8-log-channel.ps1', 'if ($null -ne $one) { throw ''s8_log_refused: line-count'' }', ''),
        @('L41', 's8-log-channel.ps1', '$text.Length -gt $script:VLiteS8LogMaxLine -or ', ''),
        @('L42', 's8-log-channel.ps1', '$text -cnotmatch ''\A[\x20-\x7e]+\z''', '$false'),
        @('L43', 's8-log-channel.ps1', '$poll -le $script:VLiteS8LogAttempts;', '$poll -lt $script:VLiteS8LogAttempts;'),
        @('L44', 's8-log-channel.ps1', 'if ($noAnswer) { continue }', 'if ($noAnswer) { break }'),
        @('L45', 's8-log-channel.ps1', '$decided = [byte[]]$answer.Body.Clone()', 'if ($null -eq $decided) { $decided = [byte[]]$answer.Body.Clone() }'),
        @('L46', 's8-log-channel.ps1', 'Assert-VLiteS8LogRow $entry $JobName $prefix', '$null = $entry'),
        @('L47', 's8-log-channel.ps1', 'if ($null -ne $one) { break }', ''),
        @('L48', 's8-log-channel.ps1', 'Get-VLiteS8LogExecutionQuery $JobName $ExecutionName '''')', 'Get-VLiteS8LogExecutionQuery $JobName $ExecutionName " | where Log startswith_cs ''{''")'),
        # Pre-go lane 1, F1: the sender's first request no longer checks the go.
        @('L49', 's8-log-channel.ps1', '& $limits.Check', '$null = $limits.Check')
    )
    $scratch = Join-Path ([IO.Path]::GetTempPath()) ('vlite-log-mutants-' + [guid]::NewGuid().ToString('N'))
    # From -File, "L01,L02" arrives as one string.
    $MutantIds = @($MutantIds | ForEach-Object { $_ -split ',' } | Where-Object { $_ })
    $unknownIds = @($MutantIds | Where-Object { $_ -cnotin (@('L00') + @($changes | ForEach-Object { $_[0] })) })
    if ($unknownIds.Count -gt 0) { throw "Unknown mutant IDs: $($unknownIds -join ',')" }
    $null = [IO.Directory]::CreateDirectory($scratch)
    try {
        $shell = (Get-Process -Id $PID).Path
        foreach ($change in ((,@('L00', '', '', '')) + $changes)) {
            # -MutantIds runs a subset, so batches can run in parallel; the default runs every mutant.
            if ($MutantIds.Count -gt 0 -and $change[0] -cnotin $MutantIds) { continue }
            $directory = Join-Path (Join-Path $scratch $change[0]) 'deploy\azure-container-apps\ha'
            $null = [IO.Directory]::CreateDirectory($directory)
            Copy-Item -Path (Join-Path $PSScriptRoot '*.ps1') -Destination $directory
            if ($change[0] -ceq 'L00') {
                Add-Content -LiteralPath (Join-Path $directory 's8-log-channel.ps1') -Value '# Comment-only control.' -Encoding ASCII
            } else {
                $path = Join-Path $directory $change[1]
                $source = [IO.File]::ReadAllText($path)
                $count = [regex]::Matches($source, [regex]::Escape($change[2])).Count
                $expected = 1
                if ($change[0] -cin @('T01', 'T02')) { $expected = 2 }
                if ($count -ne $expected) { throw "Mutant $($change[0]) target must match exactly $expected times, matched $($count): $($change[2])" }
                [IO.File]::WriteAllText($path, $source.Replace($change[2], $change[3]), [Text.UTF8Encoding]::new($false))
            }
            $process = [Diagnostics.Process]::new()
            $process.StartInfo.FileName = $shell
            $process.StartInfo.Arguments = '-NoProfile -NonInteractive -ExecutionPolicy Bypass -File "' + (Join-Path $directory 's8-log-channel.test.ps1') + '"'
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
            if ($change[0] -ceq 'L00') {
                Assert ($exitCode -eq 0) "L00 must survive: $output"
                Write-Output 'L00 SURVIVED'
            } else {
                Assert ($exitCode -ne 0 -and $output -notmatch 'ParserError|Unexpected token|Missing closing') "$($change[0]) must be behaviorally killed: $output"
                $deciding = @($output -split "`r?`n" | Where-Object { $_ -match 'Expected|must|pinned|refuses|refuse|retained|preflight|query text|scope|drift|delay' } | Select-Object -First 1)
                Write-Output "$($change[0]) KILLED $($deciding -join '')"
            }
        }
    } finally { Remove-Item -LiteralPath $scratch -Recurse -Force }
    Exit-VLiteS8AzGuard $azGuard
}
