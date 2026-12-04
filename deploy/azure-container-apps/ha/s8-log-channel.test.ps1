#Requires -Version 5.1
param([switch]$Mutants, [string[]]$MutantIds = @())
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 's8-log-channel.ps1')
$script:Checks = 0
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
$script:BindingQuery = "ContainerAppConsoleLogs_CL | where ContainerJobName_s == 'vha-s8-0123456789ab-drv-binding'" +
    " | where ContainerGroupName_s startswith_cs 'vha-s8-0123456789ab-drv-binding-k3x9q2a-'" +
    " | where Log_s startswith_cs 'vlite.dd009-product-binding/1 ' or Log_s startswith_cs 'vlite.dd009-seed-authorization/1 '" +
    " or Log_s startswith_cs 'vlite.dd009-seed-intent/1 ' or Log_s startswith_cs 'vlite.dd009-seed-receipt/1 '" +
    ' | project TimeGenerated, ContainerJobName_s, ContainerGroupName_s, Log_s | order by TimeGenerated asc, ContainerGroupName_s asc, Log_s asc'
$script:StageQuery = "ContainerAppConsoleLogs_CL | where ContainerJobName_s == 'vha-s8-0123456789ab-drv-stage'" +
    " | where ContainerGroupName_s startswith_cs 'vha-s8-0123456789ab-drv-stage-p4w8r1c-' | where Log_s startswith_cs 'vlite.dd009-c4-stage/1 '" +
    ' | project TimeGenerated, ContainerJobName_s, ContainerGroupName_s, Log_s | order by TimeGenerated asc, ContainerGroupName_s asc, Log_s asc'
# The first GET of a campaign-binding read: NotBefore 10:00:00.9 less 300 s, rounded down, to the poll at 10:06:29.5, rounded up.
$script:BindingUrl = 'https://api.loganalytics.io/v1/workspaces/5c0b6a3e-8f1d-4e2a-9b7c-0d1e2f3a4b5c/query?query=ContainerAppConsole' +
    'Logs_CL%20%7C%20where%20ContainerJobName_s%20%3D%3D%20%27vha-s8-0123456789ab-drv-binding%27%20%7C%20where%20Co' +
    'ntainerGroupName_s%20startswith_cs%20%27vha-s8-0123456789ab-drv-binding-k3x9q2a-%27%20%7C%20where%20Log_s%20st' +
    'artswith_cs%20%27vlite.dd009-product-binding%2F1%20%27%20or%20Log_s%20startswith_cs%20%27vlite.dd009-seed-auth' +
    'orization%2F1%20%27%20or%20Log_s%20startswith_cs%20%27vlite.dd009-seed-intent%2F1%20%27%20or%20Log_s%20startsw' +
    'ith_cs%20%27vlite.dd009-seed-receipt%2F1%20%27%20%7C%20project%20TimeGenerated%2C%20ContainerJobName_s%2C%20Co' +
    'ntainerGroupName_s%2C%20Log_s%20%7C%20order%20by%20TimeGenerated%20asc%2C%20ContainerGroupName_s%20asc%2C%20Lo' +
    'g_s%20asc&timespan=2026-12-03T09%3A55%3A00Z%2F2026-12-03T10%3A06%3A30Z'
$script:AccessQuery = 'ContainerAppConsoleLogs_CL | take 0'
$script:AccessUrl = 'https://api.loganalytics.io/v1/workspaces/5c0b6a3e-8f1d-4e2a-9b7c-0d1e2f3a4b5c/query?query=ContainerAppConsoleLogs_CL%20%7C%20take%200&timespan=PT1H'
$script:AccessRefusal = "s8_log_refused: the run actor cannot query the environment's Log Analytics workspace; phase 2 does not start (no grant is ever created for it)"

# Query API 200 bodies (Query - Get), in the documented member order.
$script:Columns = '[{"name":"TimeGenerated","type":"datetime"},{"name":"ContainerJobName_s","type":"string"},' +
    '{"name":"ContainerGroupName_s","type":"string"},{"name":"Log_s","type":"string"}]'
function New-Row([string]$Line, [string]$Replica = $script:Replica, [string]$Job = $script:Job, [string]$Time = '2026-12-03T10:00:05.1000000Z') {
    return @{ Time = $Time; Job = $Job; Replica = $Replica; Line = $Line }
}
function New-StageRow([string]$Line, [string]$Replica = $script:StageReplica, [string]$Job = $script:StageJob) {
    return (New-Row $Line $Replica $Job '2026-12-03T10:00:07.2000000Z')
}
function New-Bytes([string]$Text) { return ,([Text.UTF8Encoding]::new($false).GetBytes($Text)) }
function New-Json($Rows, [string]$Columns = $script:Columns) {
    $cells = @(foreach ($row in @($Rows)) {
        '[' + (@(foreach ($cell in @($row.Time, $row.Job, $row.Replica, $row.Line)) { ConvertTo-VLiteS8JsonString $cell }) -join ',') + ']'
    })
    return '{"tables":[{"name":"PrimaryResult","columns":' + $Columns + ',"rows":[' + ($cells -join ',') + ']}]}'
}
function New-Response($Rows = @(), [int]$Status = 200, $Body = $null, [switch]$NoResponse, [string]$Throw = '') {
    # Throw is what the live sender throws instead of returning: a transport failure (no response) or its own refusal.
    if ($null -eq $Body) { $Body = New-Bytes (New-Json $Rows) }
    if ($NoResponse) { $Throw = 'fixture: no response' }
    return @{ Status = $Status; Body = [byte[]]$Body; Throw = $Throw }
}
# The table's columns as `ContainerAppConsoleLogs_CL | take 0` would list them.
$script:TableColumns = @(@('TenantId', 'string'), @('SourceSystem', 'string'), @('TimeGenerated', 'datetime'), @('ContainerAppName_s', 'string'),
    @('ContainerGroupId_g', 'guid'), @('ContainerGroupName_s', 'string'), @('ContainerJobName_s', 'string'), @('ContainerName_s', 'string'),
    @('EnvironmentName_s', 'string'), @('Log_s', 'string'), @('RevisionName_s', 'string'), @('Stream_s', 'string'), @('_timestamp_d', 'real'),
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
Assert ($longest.Length -eq 1511 -and $longest.Length -le $script:VLiteS8LogMaxUrl) 'the longest URL is 1511 characters, within the GET bound'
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
        (New-Bytes $good.Replace('"name":"Log_s"', '"name":"Message"')), (New-Bytes $good.Replace(',{"name":"Log_s","type":"string"}', '')),
        (New-Bytes $good.Replace('"name":"ContainerJobName_s"', '"name":"ContainerGroupName_s"').Replace('"name":"ContainerGroupName_s","type":"string"},{"name":"Log_s"', '"name":"ContainerJobName_s","type":"string"},{"name":"Log_s"')),
        (New-Bytes $good.Replace('"type":"datetime"', '"type":"string"')), (New-Bytes $good.Replace('{"name":"Log_s","type":"string"}', '{"name":"Log_s","type":"string","x":1}')),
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

# The live sender is GET-only and refuses every other URL before any token use.
Assert (((Get-VLiteS8LogTokenArguments) -join ' ') -ceq "account get-access-token --subscription $script:VLiteS8Subscription --resource https://api.loganalytics.io --query accessToken --output tsv --only-show-errors") 'the token is for the query API on the S8 subscription'
$runner = @{ Calls = [Collections.Generic.List[string]]::new() }
$sender = New-VLiteS8LogSender -TokenRunner ({ param([string[]]$Arguments) $runner.Calls.Add($Arguments -join ' '); throw 'fixture: token runner reached' }.GetNewClosure())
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
    $bad = New-VLiteS8LogSender -TokenRunner ({ param([string[]]$Arguments) $token }.GetNewClosure())
    Refuses { & $bad $script:BindingUrl } 'token'
}
$live = New-VLiteS8LogChannel $script:Workspace
Assert ($live.Send.Ast.ParamBlock.Parameters.Count -eq 1 -and $live.Send.Ast.ParamBlock.Parameters[0].Name.VariablePath.UserPath -ceq 'Url') 'the default channel sends through the GET-only sender'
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
Assert ($code -notmatch 'getAuthToken|monitor|management\.azure|Invoke-RestMethod|Invoke-WebRequest|HttpMethod\]::new') 'no ARM, log stream or other client outside comments'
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
foreach ($name in @('TimeGenerated', 'ContainerJobName_s', 'ContainerGroupName_s', 'Log_s')) {
    $refusals["no $name"] = @((New-Response -Body (New-SchemaBody @($script:TableColumns | Where-Object { $_[0] -cne $name }))))
}
$refusals['log_s spelled lowercase'] = @((New-Response -Body (New-SchemaBody @($script:TableColumns | ForEach-Object { if ($_[0] -ceq 'Log_s') { ,@('log_s', 'string') } else { ,$_ } }))))
$refusals['TimeGenerated as a string'] = @((New-Response -Body (New-SchemaBody @($script:TableColumns | ForEach-Object { if ($_[0] -ceq 'TimeGenerated') { ,@('TimeGenerated', 'string') } else { ,$_ } }))))
$refusals['Log_s twice'] = @((New-Response -Body (New-SchemaBody (@($script:TableColumns) + @(,@('Log_s', 'string'))))))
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

Write-Output "s8-log-channel: $script:Checks checks passed"

if ($Mutants) {
    $changes = @(
        # The output read (Read-VLiteS8StepOutput).
        @('L01', 's8-log-channel.ps1', '-not $row.replica.StartsWith($prefix, [StringComparison]::Ordinal) -or', '$false -or'),
        @('L02', 's8-log-channel.ps1', ' | where ContainerGroupName_s startswith_cs ''$ExecutionName-''', ''),
        @('L03', 's8-log-channel.ps1', 'if ($found.Contains($marker)) { throw ''s8_log_refused: duplicate'' }', 'if ($false) { throw ''s8_log_refused: duplicate'' }'),
        @('L04', 's8-log-channel.ps1', 'if ($lines.Count -eq $list.Count)', 'if ($lines.Count -gt 0)'),
        @('L05', 's8-log-channel.ps1', '{ if ($found.Contains($marker)) { $lines[$marker] = $found[$marker] } }', '{ if ($found.Contains($marker)) { $lines[$marker] = $found[$marker] } else { $lines[$marker] = '''' } }'),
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
        @('L16', 's8-log-channel.ps1', '"Log_s startswith_cs ''$marker ''"', '"Log_s startswith ''$marker ''"'),
        @('L17', 's8-log-channel.ps1', 'AddSeconds(-$script:VLiteS8LogSkewSeconds)', 'AddSeconds(0)'),
        @('L18', 's8-log-channel.ps1', '$uri = & $limits.AssertUrl $Url', '$uri = [Uri]::new($Url)'),
        @('L19', 's8-log-channel.ps1', 'if ($Response.StatusCode -ne 200)', 'if ($Response.StatusCode -ge 400)'),
        @('L20', 's8-log-channel.ps1', '(Get-VLiteS8SortedKeys $document[0]) -ceq ''tables'' -and', '$document[0].Contains(''tables'') -and'),
        @('L21', 's8-log-channel.ps1', 'if ($column[''name''] -cne $script:VLiteS8LogColumns[$i][0] -or ', 'if ('),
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
        @('P08', 's8-log-channel.ps1', '$hits.Count -ne 1', '$hits.Count -lt 1'),
        @('P09', 's8-log-channel.ps1', '''phase 2 does not start (no grant is ever created for it)''', '''phase 2 does not start'''),
        @('P10', 's8-log-channel.ps1', '($status -ge 500 -and $status -le 599)', '($status -ge 500 -and $status -le 503)'),
        @('P11', 's8-log-channel.ps1', 'if ($status -ne 200 -or', 'if ($status -ge 300 -or'),
        @('P12', 's8-log-channel.ps1', 'if ($attempt -gt 1) { & $Channel.Sleep $script:VLiteS8LogAccessIntervalSeconds }', '& $Channel.Sleep $script:VLiteS8LogAccessIntervalSeconds'),
        @('P13', 's8-log-channel.ps1', 'if ($refused) { throw $script:VLiteS8LogAccessRefusal }', 'if ($false) { throw $script:VLiteS8LogAccessRefusal }')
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
            if ($change[0] -cne 'L00') {
                $path = Join-Path $directory $change[1]
                $source = [IO.File]::ReadAllText($path)
                $count = [regex]::Matches($source, [regex]::Escape($change[2])).Count
                if ($count -ne 1) { throw "Mutant $($change[0]) target must match exactly once, matched $($count): $($change[2])" }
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
                Write-Output "$($change[0]) KILLED"
            }
        }
    } finally { Remove-Item -LiteralPath $scratch -Recurse -Force }
}
