#Requires -Version 5.1
<#
DD-009 S8 output channel (the coordinator's ruling on a driver step's output): the stdout marker lines
of one driver-step job execution, read back from the environment's Log Analytics workspace.

The ruling: a run-actor Log Analytics query, in the query API's GET form if it fits; never the Container
Apps log-stream getAuthToken, whose request mints a credential; the exact query text and the response
bytes retained as artifacts; a match by execution name plus an exact output marker line; ingestion polled
with a fixed bound; an absent line is Pending, never a default.

- Every request is one GET, and the sender takes only a URL, so there is no method to choose:
  https://api.loganalytics.io/v1/workspaces/<workspace customer ID>/query?query=<KQL>&timespan=<ISO 8601 period>
  with an Azure CLI token for https://api.loganalytics.io on the S8 subscription. It is a read-only
  data-plane query; the ruling ledgers only a POST query (as a read), and nothing here ever sends one.
  The preflight's injected ARM callback makes only its three pinned GETs; nothing calls the log-stream
  endpoints or `az monitor`. The workspace customer ID (the workspace's ARM properties.customerId) is an
  input, validated as a lowercase GUID, and the preflight's third GET reads the original workspace to
  check that its properties.customerId is that input (the h-wiring D5 ruling).
- Get-VLiteS8LogQuery is the exact KQL text, built only from inputs that passed their grammars. A driver
  step runs once in its own job vha-s8-<run>-drv-<step> (s8-driver-steps.ps1), and the harness knows the
  job's name and the execution name its start returned.
- Read-VLiteS8StepOutput polls with a fixed bound. Found needs every requested marker to have exactly one
  row, which must be that job's and that execution's and whose line is "<marker> <rest>" (rest at least
  one character), printable ASCII and at most 16384 characters (item 0's MAX_LINE). A second row for a
  marker, a claimed line that breaks those rules, or a row of another job or execution refuses at once.
  Lines that claim no marker, such as campaign-binding's pretty report after its four lines, are ignored.
  Until every marker has its line it polls again; after the bound it returns Pending with no lines.
  A GET whose body passes the sender's deadline (coordinator ruling 5) is no response: it counts toward the
  bound and decides nothing, so a bound in which no response came is Pending with response $null.
  The query text (text/plain) and the deciding response's bytes (application/json) are retained through
  the C4 retention context (New-VLiteS8C4Artifact), and their ArtifactRefs are returned.
- Read-VLiteS8StepLine reads the capacity probe's one bare stdout line (dd009-s8-readiness.md section 8) in
  the same GET form, with the same bound, waits and deadline rule. Get-VLiteS8LogLineQuery is the same
  execution query with no marker filter, since the probe prints one compact JSON line and nothing else on
  success. Found is exactly one non-empty line, printable ASCII and at most MAX_LINE; a second non-empty line
  refuses at once. It retains nothing, because phase 2 reads it before its evidence container is ready: the
  record keeps the query's and the deciding response's exact bytes for its caller.
- Test-VLiteS8LogQueryAccess is the preflight before phase 2 (the coordinator's ruling: the run actor gets
  no grant on the workspace, and none is ever created for it). One pinned read in the same GET form,
  `ContainerAppConsoleLogs | take 0`, proves that the run actor can query the workspace and that the
  table has every column the output query reads, by exact name and type. No response (a transport failure,
  or a body past the sender's deadline), a 408, a 429 or a 5xx is retried within a fixed bound; anything else
  that is not a pass, the sender's own refusals included, refuses at once. Every failure is one pinned message
  with nothing appended; a pass returns the read record, retained like the output.

Researched facts (the coordinator's live probe, 2026-12-04; Microsoft Learn, read 2026-12-03). A fact
marked ASSUMED is not documented definitively: it is pinned below as a named constant or rule, and the
first live rehearsal must confirm it.
1. The qual environment uses destination azure-monitor with a null logAnalyticsConfiguration. Its one
   diagnostic setting sends ContainerAppConsoleLogs, SystemLogs and HTTPLogs to the original workspace
   workspace-vlitehatest202611267IQS, whose customer ID is the run's input.
   The resource-specific table is ContainerAppConsoleLogs. Its pinned schema below uses unsuffixed
   columns. Probe vliteha-logprobe-98745657 printed two exact Log values; JobName was the job,
   ContainerGroupName was <execution>-<pod>, and _ResourceId was the lowercased environment ARM ID.
   Its rows were visible 296 seconds after start (TimeGenerated 08:52:48Z, ingestion 08:56:38Z).
   ContainerAppName and RevisionName were empty for this job; app witnesses use those app columns.
   ASSUMED: an execution suffix is 1-16 of [a-z0-9]; app replica names are <revision>-<hash>-<pod>.
2. Query API. Query - Get (https://learn.microsoft.com/rest/api/logsquery/query/get): GET
   {endpoint}/v1/workspaces/{workspaceId}/query?query={query}&timespan={timespan}, scope
   https://api.loganalytics.io/.default. timespan is an ISO 8601 period; a start/end pair is separated by /
   (https://learn.microsoft.com/azure/azure-monitor/logs/api/request-format). api.loganalytics.io is the
   legacy host, still supported, with the same token audience as api.loganalytics.azure.com
   (https://learn.microsoft.com/azure/azure-monitor/fundamentals/azure-monitor-rest-api-index). A 200 body
   is {"tables":[{"name","columns":[{"name","type"}],"rows":[[...]]}]}; a non-fatal error is still a 200,
   with an error member whose code is PartialError
   (https://learn.microsoft.com/azure/azure-monitor/logs/api/response-format), and is refused here. Limits:
   500,000 records, about 100 MiB, 10 minutes, 200 requests per 30 seconds
   (https://learn.microsoft.com/azure/azure-monitor/fundamentals/service-limits). No GET URL length is
   documented. ASSUMED: a URL of at most 2048 characters is accepted (the common default query-string
   limit, IIS requestLimits maxQueryString,
   https://learn.microsoft.com/iis/configuration/system.webserver/security/requestfiltering/requestlimits/).
   The longest output URL these grammars admit is 1744 characters, within this bound. ASSUMED: with no
   Prefer header a 200 has no render or statistics member, and its one table is PrimaryResult, as in
   every documented example. `take` returns up to the given number of rows
   (https://learn.microsoft.com/kusto/query/take-operator). ASSUMED: `take 0` returns no rows, and its
   columns still list every column of the table, its schema as the response format describes columns.
3. Ingestion and lines. "Expect a delay of several minutes before new ContainerAppConsoleLogs and
   ContainerAppSystemLogs records are queryable" (https://learn.microsoft.com/azure/container-apps/log-options).
   Azure Monitor's own average is under 10 seconds once data reaches it
   (https://learn.microsoft.com/azure/azure-monitor/logs/data-ingestion-time). measure.md records a
   reported 5 to 9.5 minute p95 for Container Apps console logs, and measure.ps1 waits about 12 minutes.
   ASSUMED: 60 polls 15 seconds apart (59 waits, 14.75 minutes) cover it. No maximum console line length
   or line splitting is documented for Container Apps; the Data Collector API truncates a field value over
   32 KB (service limits above), and Kusto truncates a string value over 1 MB at ingestion
   (https://learn.microsoft.com/kusto/query/scalar-data-types/string). ASSUMED: a stdout line of at most
   16384 printable ASCII characters arrives whole, as one Log value without its line terminator.
   TimeGenerated may lie up to two days before or a day after the received time (data-ingestion-time above).
   ASSUMED: for these records it is within 300 seconds of the harness's clock, so the window starts that much
   before NotBeforeUtc.
#>
. (Join-Path $PSScriptRoot 's8-c4-evidence.ps1')

$script:VLiteS8LogHost = 'https://api.loganalytics.io'
$script:VLiteS8LogResource = 'https://api.loganalytics.io'
# A step's few marker lines are far below this; the API itself returns up to about 100 MiB.
$script:VLiteS8LogMaxBytes = 16MB
# Coordinator ruling 5 (2026-12-04): the sender reads its body within this deadline as well as the cap, through the ARM
# transport's Read-VLiteS8BoundedBody. It is the sender's default timeout, so one GET ends within twice that. A body
# past it is no response: the read polls on within its bound and ends Pending there, and the preflight retries it.
$script:VLiteS8LogBodySeconds = 60
# ASSUMED (fact 2): the longest URL accepted; the longest output URL is 1744 characters.
$script:VLiteS8LogMaxUrl = 2048
# ASSUMED (fact 3): the fixed polling bound, 60 GETs with 15 seconds between them.
$script:VLiteS8LogAttempts = 60
$script:VLiteS8LogIntervalSeconds = 15
# ASSUMED (fact 3): the most TimeGenerated may precede NotBeforeUtc by harness/Azure clock skew.
$script:VLiteS8LogSkewSeconds = 300
# Item 0's MAX_LINE (ConvertFrom-VLiteS8C4MarkerLine): a marker line is at most 16 KiB.
$script:VLiteS8LogMaxLine = 16384
$script:VLiteS8LogMaxMarkers = 8
# The Container Apps job grammar (Get-VLiteS8StepJobName), and ASSUMED (fact 1) an execution's suffix.
$script:VLiteS8LogJobPattern = '\A[a-z][a-z0-9-]{0,30}[a-z0-9]\z'
$script:VLiteS8LogExecutionSuffixPattern = '\A[a-z0-9]{1,16}\z'
$script:VLiteS8LogMarkerPattern = '\Avlite\.[a-z0-9.-]{1,64}/[0-9]{1,4}\z'
# One definition for queries, schema validation and witness rows.
$script:VLiteS8LogSchema = @{
    Table = 'ContainerAppConsoleLogs'
    Columns = @(@('TimeGenerated', 'datetime'), @('JobName', 'string'), @('ContainerGroupName', 'string'),
        @('Log', 'string'), @('_ResourceId', 'string'))
    WitnessColumns = @(@('ContainerAppName', 'string'), @('RevisionName', 'string'),
        @('ContainerGroupName', 'string'), @('Log', 'string'), @('_ResourceId', 'string'))
    IngestionColumn = @('IngestedTime', 'datetime')
}
$script:VLiteS8LogColumns = $script:VLiteS8LogSchema.Columns
# One URL parameter value: unreserved characters and uppercase percent escapes (ConvertTo-VLiteS8PercentEncoded).
$script:VLiteS8LogEncoded = '(?:[A-Za-z0-9._~-]|%[0-9A-F]{2})+'
# The preflight's one pinned read: no rows, and the table's columns (fact 2). The timespan is a documented
# ISO 8601 duration; take 0 reads no row of it.
$script:VLiteS8LogAccessQuery = "$($script:VLiteS8LogSchema.Table) | take 0"
$script:VLiteS8LogAccessTimespan = 'PT1H'
# The preflight's fixed bound: at most three GETs, 15 seconds apart, and only after a transient failure.
$script:VLiteS8LogAccessAttempts = 3
$script:VLiteS8LogAccessIntervalSeconds = 15
$script:VLiteS8LogAccessRefusal = "s8_log_refused: the run actor cannot query the environment's Log Analytics workspace; " +
    'phase 2 does not start (no grant is ever created for it)'

function Assert-VLiteS8LogExecution($JobName, $ExecutionName) {
    # No grammar admits a quote, a backslash or whitespace, so each value is safe inside a KQL single-quoted
    # literal, where only a quote ends it and a backslash is the only escape
    # (https://learn.microsoft.com/kusto/query/scalar-data-types/string); anything else refuses before a query
    # exists.
    if ($JobName -isnot [string] -or $JobName -cnotmatch $script:VLiteS8LogJobPattern) { throw 's8_log_refused: job' }
    if ($ExecutionName -isnot [string] -or -not $ExecutionName.StartsWith("$JobName-", [StringComparison]::Ordinal) -or
        $ExecutionName.Substring($JobName.Length + 1) -cnotmatch $script:VLiteS8LogExecutionSuffixPattern) { throw 's8_log_refused: execution' }
}

function Assert-VLiteS8LogTarget($JobName, $ExecutionName, $Markers) {
    # The job and execution as Assert-VLiteS8LogExecution admits them, then the markers by their grammar. Returns the
    # markers in their requested order.
    Assert-VLiteS8LogExecution $JobName $ExecutionName
    $list = @($Markers)
    if ($null -eq $Markers -or $list.Count -lt 1 -or $list.Count -gt $script:VLiteS8LogMaxMarkers) { throw 's8_log_refused: marker' }
    $seen = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    foreach ($marker in $list) {
        if ($marker -isnot [string] -or $marker -cnotmatch $script:VLiteS8LogMarkerPattern -or -not $seen.Add($marker)) {
            throw 's8_log_refused: marker'
        }
    }
    return ,([string[]]$list)
}

function Get-VLiteS8LogExecutionQuery([string]$JobName, [string]$ExecutionName, [string]$Where) {
    # The exact KQL text over one admitted execution: that job, that execution's replicas, then the caller's own
    # filter clause (empty for a bare line), projected and ordered so one ingested state has one response. The
    # preflight proves each column exists. == and startswith_cs compare case-sensitively
    # (https://learn.microsoft.com/kusto/query/datatypes-string-operators,
    # https://learn.microsoft.com/kusto/query/startswith-cs-operator).
    $projection = (@($script:VLiteS8LogColumns | ForEach-Object { $_[0] }) -join ', ')
    return "$($script:VLiteS8LogSchema.Table) | where _ResourceId =~ '$script:VLiteS8EnvironmentId'" +
        " | where JobName == '$JobName' | where ContainerGroupName startswith_cs '$ExecutionName-'" + $Where +
        " | project $projection, $($script:VLiteS8LogSchema.IngestionColumn[0]) = ingestion_time()" +
        ' | order by TimeGenerated asc, ContainerGroupName asc, Log asc'
}

function Get-VLiteS8LogQuery($JobName, $ExecutionName, $Markers) {
    # A driver step's marker lines: the execution's rows whose line starts with a marker and one space.
    $list = Assert-VLiteS8LogTarget $JobName $ExecutionName $Markers
    $lines = @(foreach ($marker in $list) { "Log startswith_cs '$marker '" }) -join ' or '
    return (Get-VLiteS8LogExecutionQuery $JobName $ExecutionName " | where $lines")
}

function Get-VLiteS8LogLineQuery($JobName, $ExecutionName) {
    # The capacity probe's bare line (dd009-s8-readiness.md section 8): every row of that execution, with no marker
    # filter, since the probe prints one compact JSON line and nothing else on success (C2a).
    Assert-VLiteS8LogExecution $JobName $ExecutionName
    return (Get-VLiteS8LogExecutionQuery $JobName $ExecutionName '')
}

function Get-VLiteS8LogTimespan($NotBeforeUtc, $PollUtc) {
    # <start>/<end> in whole UTC seconds: NotBeforeUtc less the skew, rounded down, to the poll time, rounded up.
    if ($PollUtc -isnot [DateTime] -or $PollUtc.Kind -ne [DateTimeKind]::Utc) { throw 's8_log_refused: clock' }
    $second = [TimeSpan]::TicksPerSecond
    $start = $NotBeforeUtc.AddSeconds(-$script:VLiteS8LogSkewSeconds).Ticks
    $start = $start - $start % $second
    $end = $PollUtc.Ticks + ($second - $PollUtc.Ticks % $second) % $second
    if ($end -le $start) { throw 's8_log_refused: clock' }
    $format = "yyyy-MM-dd'T'HH':'mm':'ss'Z'"
    $culture = [Globalization.CultureInfo]::InvariantCulture
    return [DateTime]::new($start, [DateTimeKind]::Utc).ToString($format, $culture) + '/' +
        [DateTime]::new($end, [DateTimeKind]::Utc).ToString($format, $culture)
}

function Get-VLiteS8LogUrl($WorkspaceCustomerId, [string]$Query, [string]$Timespan) {
    # Query - Get on one workspace. The repository's encoder writes the same bytes on both editions.
    if ($WorkspaceCustomerId -isnot [string] -or $WorkspaceCustomerId -cnotmatch $script:VLiteS8GuidPattern) { throw 's8_log_refused: workspace' }
    return "$script:VLiteS8LogHost/v1/workspaces/$WorkspaceCustomerId/query?query=" + (ConvertTo-VLiteS8PercentEncoded $Query) +
        '&timespan=' + (ConvertTo-VLiteS8PercentEncoded $Timespan)
}

function Assert-VLiteS8LogUrl($Url) {
    # The sender's gate, ahead of any token use: the query API's one GET path on one workspace, with exactly query
    # and timespan, each in the encoder's own canonical form (PowerShell 7's System.Uri unescapes an escaped
    # unreserved character and Windows PowerShell's keeps it, so only that form is the same bytes on both), no
    # longer than VLiteS8LogMaxUrl, and a URL that System.Uri keeps byte for byte.
    $pattern = '\A' + [regex]::Escape("$script:VLiteS8LogHost/v1/workspaces/") + '[0-9a-f]{8}-(?:[0-9a-f]{4}-){3}[0-9a-f]{12}' +
        '/query\?query=(' + $script:VLiteS8LogEncoded + ')&timespan=(' + $script:VLiteS8LogEncoded + ')\z'
    $match = $null
    if ($Url -is [string] -and $Url.Length -le $script:VLiteS8LogMaxUrl) { $match = [regex]::Match($Url, $pattern) }
    if ($null -eq $match -or -not $match.Success) { throw 's8_log_refused: url' }
    foreach ($value in @($match.Groups[1].Value, $match.Groups[2].Value)) {
        if ((ConvertTo-VLiteS8PercentEncoded ([Uri]::UnescapeDataString($value))) -cne $value) { throw 's8_log_refused: url' }
    }
    $uri = $null
    if (-not [Uri]::TryCreate($Url, [UriKind]::Absolute, [ref]$uri) -or $uri.AbsoluteUri -cne $Url) { throw 's8_log_refused: url' }
    return $uri
}

function Get-VLiteS8LogTokenArguments {
    # The sender's token request: the query API's audience on the S8 subscription, never the CLI default.
    return @('account', 'get-access-token', '--subscription', $script:VLiteS8Subscription, '--resource', $script:VLiteS8LogResource,
        '--query', 'accessToken', '--output', 'tsv', '--only-show-errors')
}

function New-VLiteS8LogSender {
    # The live Send(Url) -> @{ StatusCode; Body = <byte[]> }, as New-VLiteS8ArmSender does it: a GET and nothing
    # else. The URL gate runs before the token runner, so a refused URL never uses a token. The Azure CLI token
    # is refreshed every four minutes, held only in this closure and never printed. One bounded HttpClient
    # request without redirects, its body read by Read-VLiteS8BoundedBody up to VLiteS8LogMaxBytes and within
    # BodyDeadlineMilliseconds (coordinator ruling 5). A body past its deadline throws VLiteS8BodyDeadlineError,
    # which is no response, not one of the sender's refusals. TokenRunner(arguments) and Handler (the
    # HttpMessageHandler for one request; by default the live HttpClientHandler) exist for the suites. Pre-go lane 1, F1:
    # only phase 2 sends through it, so it is always built for a go mode and candidate, and its first request checks the
    # go before anything else (New-VLiteS8LiveGoCheck, qualify-disposable-writer.ps1). T2-2 (coordinator, batch 73): a
    # sender missing either seam is a live default, built only under the command line's live switch (Assert-VLiteS8Live).
    param([ValidateRange(5, 300)][int]$TimeoutSeconds = 60, [scriptblock]$TokenRunner = $null, [scriptblock]$Handler = $null,
        [ValidateRange(1, 300000)][int]$BodyDeadlineMilliseconds = 1000 * $script:VLiteS8LogBodySeconds, [string]$GoMode, [string]$CandidateSha)
    $check = New-VLiteS8LiveGoCheck $GoMode $CandidateSha
    if ($null -eq $TokenRunner -or $null -eq $Handler) { Assert-VLiteS8Live 'the log sender' }
    if ($null -eq $TokenRunner) {
        $TokenRunner = {
            param([string[]]$Arguments)
            try { $output = & az @Arguments 2>$null } catch { throw 's8_log_refused: token' }
            if ($LASTEXITCODE -ne 0) { throw 's8_log_refused: token' }
            return ($output -join '').Trim()
        }
    }
    $limits = @{ AssertUrl = ${function:Assert-VLiteS8LogUrl}; TokenRunner = $TokenRunner; TokenArguments = (Get-VLiteS8LogTokenArguments)
        MaxBytes = $script:VLiteS8LogMaxBytes; Timeout = $TimeoutSeconds; Token = $null; TokenAt = [DateTime]::MinValue
        ReadBody = ${function:Read-VLiteS8BoundedBody}; BodyDeadline = $BodyDeadlineMilliseconds; Handler = $Handler; Check = $check }
    return {
        param([string]$Url)
        & $limits.Check
        $uri = & $limits.AssertUrl $Url
        if ($null -eq $limits.Token -or ([DateTime]::UtcNow - $limits.TokenAt).TotalMinutes -gt 4) {
            $limits.Token = $null
            $token = & $limits.TokenRunner $limits.TokenArguments
            if ($token -isnot [string] -or $token -cnotmatch '\A[\x21-\x7e]+\z') { throw 's8_log_refused: token' }
            $limits.Token = $token
            $limits.TokenAt = [DateTime]::UtcNow
        }
        if ($PSVersionTable.PSEdition -ceq 'Desktop') { Add-Type -AssemblyName System.Net.Http }
        if ($null -ne $limits.Handler) { $handler = & $limits.Handler }
        else {
            $handler = [Net.Http.HttpClientHandler]::new()
            $handler.AllowAutoRedirect = $false
        }
        $client = [Net.Http.HttpClient]::new($handler)
        $client.Timeout = [TimeSpan]::FromSeconds($limits.Timeout)
        try {
            $request = [Net.Http.HttpRequestMessage]::new([Net.Http.HttpMethod]::Get, $uri)
            $request.Headers.Authorization = [Net.Http.Headers.AuthenticationHeaderValue]::new('Bearer', $limits.Token)
            $request.Headers.Accept.ParseAdd('application/json')
            $response = $client.SendAsync($request, [Net.Http.HttpCompletionOption]::ResponseHeadersRead).GetAwaiter().GetResult()
            try {
                $body = & $limits.ReadBody $response $limits.MaxBytes $limits.BodyDeadline 's8_log_refused: oversized'
                return @{ StatusCode = [int]$response.StatusCode; Body = [byte[]]$body }
            } finally { $response.Dispose() }
        } finally { $client.Dispose(); $handler.Dispose() }
    }.GetNewClosure()
}

function New-VLiteS8LogChannel($WorkspaceCustomerId, [scriptblock]$Send = $null, [scriptblock]$Clock = $null, [scriptblock]$Sleep = $null) {
    # The workspace, the Send (the live GET sender unless injected), the UTC clock, the sleep, and the fixed bound.
    if ($WorkspaceCustomerId -isnot [string] -or $WorkspaceCustomerId -cnotmatch $script:VLiteS8GuidPattern) { throw 's8_log_refused: workspace' }
    if ($null -eq $Send) { $Send = New-VLiteS8LogSender }
    if ($null -eq $Clock) { $Clock = { [DateTime]::UtcNow } }
    if ($null -eq $Sleep) { $Sleep = { param($Seconds) Start-Sleep -Seconds $Seconds } }
    return @{ WorkspaceCustomerId = $WorkspaceCustomerId; Send = $Send; Clock = $Clock; Sleep = $Sleep
        Attempts = $script:VLiteS8LogAttempts; IntervalSeconds = $script:VLiteS8LogIntervalSeconds }
}

function Assert-VLiteS8LogChannel($Channel) {
    # The bound is fixed: a channel that carries any other bound is refused, never obeyed.
    if ($Channel -isnot [Collections.IDictionary]) { throw 's8_log_refused: channel' }
    if ($Channel.WorkspaceCustomerId -isnot [string] -or $Channel.WorkspaceCustomerId -cnotmatch $script:VLiteS8GuidPattern) {
        throw 's8_log_refused: workspace'
    }
    if ($Channel.Send -isnot [scriptblock] -or $Channel.Clock -isnot [scriptblock] -or $Channel.Sleep -isnot [scriptblock] -or
        $Channel.Attempts -isnot [int] -or $Channel.IntervalSeconds -isnot [int] -or
        $Channel.Attempts -ne $script:VLiteS8LogAttempts -or $Channel.IntervalSeconds -ne $script:VLiteS8LogIntervalSeconds) {
        throw 's8_log_refused: channel'
    }
}

function Get-VLiteS8LogTable([byte[]]$Body) {
    # A 200 body: strict UTF-8 JSON that is exactly {"tables":[one PrimaryResult table]} (fact 2), whose columns
    # are {name, type} objects and whose rows are an array. Anything else, a PartialError member included, refuses.
    if ($Body.Length -gt $script:VLiteS8LogMaxBytes) { throw 's8_log_refused: oversized' }
    try { $text = ConvertFrom-VLiteS8ArmBodyBytes $Body } catch { throw 's8_log_refused: response' }
    $document = @()
    if ($text.StartsWith('{', [StringComparison]::Ordinal)) {
        try { $document = @(ConvertFrom-VLiteS8Json $text) } catch { $document = @() }
    }
    $table = $null
    if ($document.Count -eq 1 -and $document[0] -is [Collections.IDictionary] -and (Get-VLiteS8SortedKeys $document[0]) -ceq 'tables' -and
        $document[0]['tables'] -is [array] -and $document[0]['tables'].Count -eq 1) { $table = $document[0]['tables'][0] }
    if ($table -isnot [Collections.IDictionary] -or (Get-VLiteS8SortedKeys $table) -cne 'columns,name,rows' -or
        $table['name'] -cne 'PrimaryResult' -or $table['columns'] -isnot [array] -or $table['rows'] -isnot [array]) { throw 's8_log_refused: response' }
    foreach ($column in $table['columns']) {
        if ($column -isnot [Collections.IDictionary] -or (Get-VLiteS8SortedKeys $column) -cne 'name,type' -or
            $column['name'] -isnot [string] -or $column['type'] -isnot [string]) { throw 's8_log_refused: response' }
    }
    return $table
}

function ConvertFrom-VLiteS8LogResponse($Response) {
    # One Send result: exactly the pinned projection and ingestion timestamp.
    if ($Response -isnot [Collections.IDictionary] -or $Response.StatusCode -isnot [int] -or $Response.Body -isnot [byte[]]) {
        throw 's8_log_refused: response'
    }
    if ($Response.StatusCode -ne 200) { throw "s8_log_refused: http $($Response.StatusCode)" }
    $table = Get-VLiteS8LogTable $Response.Body
    $columns = @($script:VLiteS8LogColumns) + @(,$script:VLiteS8LogSchema.IngestionColumn)
    if ($table['columns'].Count -ne $columns.Count) { throw 's8_log_refused: response' }
    for ($i = 0; $i -lt $columns.Count; $i++) {
        $column = $table['columns'][$i]
        if ($column['name'] -cne $columns[$i][0] -or $column['type'] -cne $columns[$i][1]) {
            throw 's8_log_refused: response'
        }
    }
    $rows = [Collections.Generic.List[object]]::new()
    foreach ($row in $table['rows']) {
        if ($row -isnot [array] -or $row.Count -ne $columns.Count -or
            $row[1] -isnot [string] -or $row[2] -isnot [string] -or $row[3] -isnot [string] -or
            $row[4] -isnot [string]) { throw 's8_log_refused: response' }
        $generated = ConvertTo-VLiteS8LogTimestamp $row[0]
        $ingested = ConvertTo-VLiteS8LogTimestamp $row[5]
        $delay = ($ingested - $generated).TotalSeconds
        if ($delay -lt -$script:VLiteS8LogSkewSeconds) { throw 's8_log_refused: delay' }
        $rows.Add(@{ job = $row[1]; replica = $row[2]; line = $row[3]; environment = $row[4]; delaySeconds = $delay })
    }
    return ,$rows.ToArray()
}

function Assert-VLiteS8LogRow($row, [string]$JobName, [string]$prefix) {
    # Every row must be the job's and one of the execution's replicas (<execution>-<suffix>), or the response is foreign.
    if ($row.environment -ine $script:VLiteS8EnvironmentId -or $row.job -cne $JobName -or -not $row.replica.StartsWith($prefix, [StringComparison]::Ordinal) -or
        $row.replica.Length -le $prefix.Length) { throw 's8_log_refused: foreign' }
}

function Find-VLiteS8LogLines($Rows, [string]$JobName, [string]$ExecutionName, [string[]]$Markers) {
    # Every row must be the job's and one of the execution's replicas (Assert-VLiteS8LogRow). A row claims a marker when
    # its line starts with it and no digit continues the version, so
    # vlite.x/12 is not vlite.x/1's. A claimed line must be "<marker> <rest>", printable ASCII, at most MAX_LINE,
    # and the only one for its marker. Unclaimed lines are ignored. Returns marker -> line and measured delay.
    $prefix = "$ExecutionName-"
    $found = [ordered]@{}
    foreach ($row in $Rows) {
        Assert-VLiteS8LogRow $row $JobName $prefix
        $line = $row.line
        foreach ($marker in $Markers) {
            if ($line -cnotmatch ('\A' + [regex]::Escape($marker) + '(?![0-9])')) { continue }
            if ($line.Length -gt $script:VLiteS8LogMaxLine -or $line -cmatch '[^\x20-\x7e]' -or
                -not $line.StartsWith("$marker ", [StringComparison]::Ordinal) -or $line.Length -le $marker.Length + 1) {
                throw 's8_log_refused: line'
            }
            if ($found.Contains($marker)) { throw 's8_log_refused: duplicate' }
            $found[$marker] = @{ line = $line; delaySeconds = $row.delaySeconds }
        }
    }
    return $found
}

function Complete-VLiteS8LogRead([string]$Status, $Lines, [string]$Query, [byte[]]$Response, [int]$Attempts, $Retention, $Delays) {
    # The exact query text and the deciding response's exact bytes, retained create-only as evidence objects. When no
    # GET's body came within its deadline there is no deciding response, and response is $null (coordinator ruling 5).
    $queryRef = New-VLiteS8C4Artifact ([Text.Encoding]::UTF8.GetBytes($Query)) 'text/plain' $Retention
    $responseRef = $null
    if ($null -ne $Response) { $responseRef = New-VLiteS8C4Artifact $Response 'application/json' $Retention }
    $maximum = $null
    if ($Delays.Count -gt 0) { $maximum = ($Delays.Values | Measure-Object -Maximum).Maximum }
    return @{ status = $Status; lines = $Lines; query = $queryRef; response = $responseRef; attempts = $Attempts
        delaySeconds = $Delays; maxDelaySeconds = $maximum }
}

function Read-VLiteS8StepOutput($Channel, $JobName, $ExecutionName, $Markers, $NotBeforeUtc, $Retention) {
    # One driver step's marker lines: @{ status = Found|Pending; lines = marker -> exact line in the requested
    # order (empty when Pending); query and response = ArtifactRefs; attempts = GETs sent }. NotBeforeUtc is a
    # UTC time no later than the job's start. Every input refuses before the first request.
    Assert-VLiteS8LogChannel $Channel
    $list = Assert-VLiteS8LogTarget $JobName $ExecutionName $Markers
    if ($NotBeforeUtc -isnot [DateTime] -or $NotBeforeUtc.Kind -ne [DateTimeKind]::Utc) { throw 's8_log_refused: not-before' }
    if ($Retention -isnot [Collections.IDictionary] -or $Retention.Publish -isnot [scriptblock]) { throw 's8_log_refused: retention' }
    $query = Get-VLiteS8LogQuery $JobName $ExecutionName $list
    $deciding = $null
    $requests = 0
    $delays = [ordered]@{}
    for ($attempt = 1; $attempt -le $script:VLiteS8LogAttempts; $attempt++) {
        if ($attempt -gt 1) { & $Channel.Sleep $script:VLiteS8LogIntervalSeconds }
        $url = Get-VLiteS8LogUrl $Channel.WorkspaceCustomerId $query (Get-VLiteS8LogTimespan $NotBeforeUtc (& $Channel.Clock))
        # A body past its deadline (coordinator ruling 5) is no response: a GET of the bound that decides nothing.
        $late = $false
        try { $response = & $Channel.Send $url } catch { if ($_.Exception.Message -cne $script:VLiteS8BodyDeadlineError) { throw }; $late = $true }
        $requests++
        if ($late) { continue }
        $rows = ConvertFrom-VLiteS8LogResponse $response
        $deciding = $response.Body
        $found = Find-VLiteS8LogLines $rows $JobName $ExecutionName $list
        foreach ($marker in $list) {
            if ($found.Contains($marker)) {
                $delays[$marker] = $found[$marker].delaySeconds
            }
        }
        $lines = [ordered]@{}
        foreach ($marker in $list) { if ($found.Contains($marker)) { $lines[$marker] = $found[$marker].line } }
        if ($lines.Count -eq $list.Count) { return (Complete-VLiteS8LogRead 'Found' $lines $query $deciding $requests $Retention $delays) }
    }
    # The bound is spent and a marker still has no line: Pending, with no lines at all.
    return (Complete-VLiteS8LogRead 'Pending' ([ordered]@{}) $query $deciding $requests $Retention $delays)
}

function Find-VLiteS8LogLine($Rows, [string]$JobName, [string]$ExecutionName) {
    # The capacity probe's bare line (section 8): every row must be the job's and one of the execution's replicas, as
    # for marker lines. An empty Log is skipped; the one non-empty line must be printable ASCII and at most MAX_LINE, and
    # a second one refuses at once, whatever it says. Returns the line and its measured delay, or $null before it arrives.
    $prefix = "$ExecutionName-"
    $one = $null
    foreach ($entry in $Rows) {
        Assert-VLiteS8LogRow $entry $JobName $prefix
        $text = $entry.line
        if ($text.Length -eq 0) { continue }
        if ($text.Length -gt $script:VLiteS8LogMaxLine -or $text -cnotmatch '\A[\x20-\x7e]+\z') { throw 's8_log_refused: line' }
        if ($null -ne $one) { throw 's8_log_refused: line-count' }
        $one = @{ line = $text; delaySeconds = $entry.delaySeconds }
    }
    return $one
}

function Read-VLiteS8StepLine($Channel, $JobName, $ExecutionName, $NotBeforeUtc) {
    # The capacity probe's one stdout line (dd009-s8-readiness.md section 8; C2a prints one compact JSON line and
    # nothing else on success): its execution's rows in Read-VLiteS8StepOutput's GET form, with the same fixed bound,
    # waits, window and body deadline rule, and no marker. Found is exactly one non-empty line; rows of another job or
    # execution, a second non-empty line, or a line that is not printable ASCII within MAX_LINE refuse at once. After
    # the bound with no line it is Pending, with no line. It retains nothing: phase 2 reads it before its evidence
    # container is ready, so the record keeps the query's exact bytes and the deciding response's (none when no GET's
    # body came within its deadline) for its caller. Every input refuses before the first request.
    # Returns @{ status = Found|Pending; line; query = <byte[]>; response = <byte[]> or $null; responseSha256;
    # attempts = GETs sent; delaySeconds }.
    Assert-VLiteS8LogChannel $Channel
    $query = Get-VLiteS8LogLineQuery $JobName $ExecutionName
    if ($NotBeforeUtc -isnot [DateTime] -or $NotBeforeUtc.Kind -ne [DateTimeKind]::Utc) { throw 's8_log_refused: not-before' }
    $decided = $null
    $sent = 0
    $one = $null
    for ($poll = 1; $poll -le $script:VLiteS8LogAttempts; $poll++) {
        if ($poll -gt 1) { & $Channel.Sleep $script:VLiteS8LogIntervalSeconds }
        $url = Get-VLiteS8LogUrl $Channel.WorkspaceCustomerId $query (Get-VLiteS8LogTimespan $NotBeforeUtc (& $Channel.Clock))
        # A body past its deadline (coordinator ruling 5) is no answer: a GET of the bound that decides nothing.
        $noAnswer = $false
        try { $answer = & $Channel.Send $url } catch {
            if (-not [string]::Equals($_.Exception.Message, $script:VLiteS8BodyDeadlineError, [StringComparison]::Ordinal)) { throw }
            $noAnswer = $true
        }
        $sent++
        if ($noAnswer) { continue }
        $rows = ConvertFrom-VLiteS8LogResponse $answer
        $decided = [byte[]]$answer.Body.Clone()
        $one = Find-VLiteS8LogLine $rows $JobName $ExecutionName
        if ($null -ne $one) { break }
    }
    $record = @{ status = 'Pending'; line = $null; query = [Text.Encoding]::UTF8.GetBytes($query); response = $decided
        responseSha256 = $null; attempts = $sent; delaySeconds = $null }
    if ($null -ne $decided) { $record.responseSha256 = Get-VLiteS8Sha256 $decided }
    if ($null -ne $one) { $record.status = 'Found'; $record.line = $one.line; $record.delaySeconds = $one.delaySeconds }
    return $record
}

function ConvertTo-VLiteS8LogTimestamp($Value) {
    if ($Value -is [DateTime] -and $Value.Kind -eq [DateTimeKind]::Utc) { return $Value }
    $parsed = [DateTimeOffset]::MinValue
    if ($Value -isnot [string] -or $Value -cnotmatch '\A\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d(?:\.\d{1,7})?Z\z' -or
        -not [DateTimeOffset]::TryParse($Value, [Globalization.CultureInfo]::InvariantCulture,
            [Globalization.DateTimeStyles]::None, [ref]$parsed)) { throw 's8_log_refused: response' }
    return $parsed.UtcDateTime
}

function Test-VLiteS8LogAccessColumns([byte[]]$Body) {
    # take 0's body: no rows, and among the table's columns every column the output query reads, exactly once, by
    # exact name and with the type its response check requires.
    try { $table = Get-VLiteS8LogTable $Body } catch { return $false }
    if ($table['rows'].Count -ne 0) { return $false }
    foreach ($required in $script:VLiteS8LogColumns) {
        $hits = @($table['columns'] | Where-Object { $_['name'] -ceq $required[0] })
        if ($hits.Count -ne 1 -or $hits[0]['type'] -cne $required[1]) { return $false }
    }
    return $true
}

function Test-VLiteS8LogQueryAccess($Channel, $Retention, [switch]$Buffer) {
    # The preflight before phase 2. The run actor has no grant on the workspace and gets none, so one pinned read
    # in the output's GET form proves it can query the workspace and that the output query's columns exist. No
    # response, a 408, a 429 or a 5xx is retried within the fixed bound; any other non-pass, the sender's own refusals
    # included, refuses at once. Every
    # failure is the one pinned message with nothing appended; malformed inputs refuse first, as Read's do. A pass
    # returns the read record: the query text's and the deciding response's ArtifactRefs, the status, the response's
    # raw SHA-256 and the GETs sent. It reads, retains and returns; it creates nothing in Azure.
    # -Buffer (h-wiring D1: phase 2 runs this before its evidence container exists) takes no retention and retains
    # nothing: the record holds the query's and the deciding response's exact bytes where the references go.
    Assert-VLiteS8LogChannel $Channel
    if ($Buffer) { if ($null -ne $Retention) { throw 's8_log_refused: retention' } }
    elseif ($Retention -isnot [Collections.IDictionary] -or $Retention.Publish -isnot [scriptblock]) { throw 's8_log_refused: retention' }
    $url = Get-VLiteS8LogUrl $Channel.WorkspaceCustomerId $script:VLiteS8LogAccessQuery $script:VLiteS8LogAccessTimespan
    for ($attempt = 1; $attempt -le $script:VLiteS8LogAccessAttempts; $attempt++) {
        if ($attempt -gt 1) { & $Channel.Sleep $script:VLiteS8LogAccessIntervalSeconds }
        $response = $null
        $refused = $false
        try { $response = & $Channel.Send $url } catch { $refused = $_.Exception.Message.StartsWith('s8_log_refused: ', [StringComparison]::Ordinal) }
        # The sender's own refusals (its URL gate, its token request, an oversized body) are not transient; a
        # transport failure, such as a timeout or a body past its deadline, is no response.
        if ($refused) { throw $script:VLiteS8LogAccessRefusal }
        if ($null -eq $response) { continue }
        if ($response -isnot [Collections.IDictionary] -or $response.StatusCode -isnot [int] -or $response.Body -isnot [byte[]]) {
            throw $script:VLiteS8LogAccessRefusal
        }

        $status = $response.StatusCode
        if ($status -eq 408 -or $status -eq 429 -or ($status -ge 500 -and $status -le 599)) { continue }
        if ($status -ne 200 -or -not (Test-VLiteS8LogAccessColumns $response.Body)) { throw $script:VLiteS8LogAccessRefusal }
        if ($Buffer) {
            return @{ query = [Text.Encoding]::UTF8.GetBytes($script:VLiteS8LogAccessQuery); status = $status; response = [byte[]]$response.Body.Clone()
                responseSha256 = (Get-VLiteS8Sha256 $response.Body); attempts = $attempt }
        }
        $queryRef = New-VLiteS8C4Artifact ([Text.Encoding]::UTF8.GetBytes($script:VLiteS8LogAccessQuery)) 'text/plain' $Retention
        $responseRef = New-VLiteS8C4Artifact $response.Body 'application/json' $Retention
        return @{ query = $queryRef; status = $status; response = $responseRef; responseSha256 = (Get-VLiteS8Sha256 $response.Body)
            attempts = $attempt }
    }
    throw $script:VLiteS8LogAccessRefusal
}

function Get-VLiteS8LogPreflightRequests {
    # Managed Environments - Get, the harness's Microsoft.App version.
    # Diagnostic Settings - List:
    # https://learn.microsoft.com/rest/api/monitor/diagnostic-settings/list?view=rest-monitor-2021-05-01-preview
    # Workspaces - Get, the harness's Microsoft.OperationalInsights version (D5 ruling: the settings must resolve to the
    # workspace whose properties.customerId is the run's input).
    $workspace = @($script:VLiteS8Originals | Where-Object { $_.type -ceq 'Microsoft.OperationalInsights/workspaces' })
    return @("$($script:VLiteS8EnvironmentId)?api-version=2024-03-01",
        "$script:VLiteS8EnvironmentId/providers/Microsoft.Insights/diagnosticSettings?api-version=2021-05-01-preview",
        "$($workspace[0].id)?api-version=2023-09-01")
}

function Test-VLiteS8LogPreflight($Channel, $Retention, [scriptblock]$ArmGet, [switch]$Buffer) {
    # ArmGet(exact path) -> @{ status = <int>; bytes = <byte[]> }; the owner records these as reads. The third read
    # is the original workspace: its properties.customerId must be the channel's workspace, as lowercase canonical
    # GUIDs. -Buffer (h-wiring D1) retains nothing: each read and the query record keep their exact bytes instead.
    Assert-VLiteS8LogChannel $Channel
    if ($Buffer) { if ($null -ne $Retention) { throw 's8_log_refused: retention' } }
    elseif ($Retention -isnot [Collections.IDictionary] -or $Retention.Publish -isnot [scriptblock]) { throw 's8_log_refused: retention' }
    if ($null -eq $ArmGet) { throw $script:VLiteS8LogAccessRefusal }
    $workspace = @($script:VLiteS8Originals | Where-Object { $_.type -ceq 'Microsoft.OperationalInsights/workspaces' })
    if ($workspace.Count -ne 1) { throw $script:VLiteS8LogAccessRefusal }
    $reads = [Collections.Generic.List[object]]::new()
    foreach ($path in (Get-VLiteS8LogPreflightRequests)) {
        try {
            $response = & $ArmGet $path
            if ($response -isnot [Collections.IDictionary] -or $response.status -isnot [int] -or
                $response.status -ne 200 -or $response.bytes -isnot [byte[]] -or
                $response.bytes.Length -gt $script:VLiteS8LogMaxBytes) { throw $script:VLiteS8LogAccessRefusal }
            $text = ConvertFrom-VLiteS8ArmBodyBytes $response.bytes
            $documents = @(ConvertFrom-VLiteS8Json $text)
            if ($documents.Count -ne 1 -or $documents[0] -isnot [Collections.IDictionary]) { throw $script:VLiteS8LogAccessRefusal }
            $document = $documents[0]
            if ($reads.Count -eq 0) {
                $logs = $document.properties.appLogsConfiguration
                if ($logs -isnot [Collections.IDictionary] -or $logs.destination -cne 'azure-monitor' -or
                    -not $logs.Contains('logAnalyticsConfiguration') -or $null -ne $logs.logAnalyticsConfiguration) {
                    throw $script:VLiteS8LogAccessRefusal
                }
                $fields = @{ destination = $logs.destination; logAnalyticsConfiguration = $logs.logAnalyticsConfiguration }
            } elseif ($reads.Count -eq 1) {
                if ($document.value -isnot [array] -or $document.value.Count -ne 1 -or $document.Contains('nextLink')) {
                    throw $script:VLiteS8LogAccessRefusal
                }
                $setting = $document.value[0]
                $properties = $setting.properties
                if ($properties.workspaceId -isnot [string] -or $properties.workspaceId -ine $workspace[0].id -or
                    $properties.logs -isnot [array]) { throw $script:VLiteS8LogAccessRefusal }
                $categories = @($properties.logs | Where-Object { $_.category -ceq $script:VLiteS8LogSchema.Table })
                if ($categories.Count -ne 1 -or $categories[0].enabled -isnot [bool] -or -not $categories[0].enabled) {
                    throw $script:VLiteS8LogAccessRefusal
                }
                $fields = @{ name = $setting.name; workspaceId = $properties.workspaceId
                    category = $categories[0].category; enabled = $categories[0].enabled; settingCount = $document.value.Count }
            } else {
                $customer = [guid]::Empty
                if ($document.id -isnot [string] -or $document.id -ine $workspace[0].id -or $document.properties -isnot [Collections.IDictionary] -or
                    $document.properties.customerId -isnot [string] -or
                    -not [guid]::TryParseExact($document.properties.customerId, 'D', [ref]$customer) -or
                    $customer.ToString('D') -cne $Channel.WorkspaceCustomerId) { throw $script:VLiteS8LogAccessRefusal }
                $fields = @{ id = $document.id; customerId = $customer.ToString('D') }
            }
            $read = @{ method = 'GET'; request = $path; status = $response.status
                responseSha256 = (Get-VLiteS8Sha256 $response.bytes); decidingFields = $fields }
            if ($Buffer) { $read.response = [byte[]]$response.bytes.Clone() }
            $reads.Add($read)
        } catch { throw $script:VLiteS8LogAccessRefusal }
    }
    return @{ reads = $reads.ToArray(); queryAccess = (Test-VLiteS8LogQueryAccess $Channel $Retention -Buffer:$Buffer) }
}

function Assert-VLiteS8WitnessConsoleApp($AppName) {
    if ($AppName -isnot [string] -or $AppName -cnotmatch $script:VLiteS8LogJobPattern) { throw 's8_log_refused: witness' }
}

function Get-VLiteS8WitnessConsoleQuery($AppName, [string[]]$Markers = @('{"base":')) {
    Assert-VLiteS8WitnessConsoleApp $AppName
    # Both server witness events start with the sorted-key base field. Callers may pin narrower
    # prefixes; event, run identity and replica checks still happen on each returned row.
    if ($Markers.Count -lt 1 -or $Markers.Count -gt $script:VLiteS8LogMaxMarkers) { throw 's8_log_refused: witness' }
    $predicates = @(foreach ($marker in $Markers) {
        if ([string]::IsNullOrEmpty($marker) -or $marker.Length -gt $script:VLiteS8LogMaxLine -or
            $marker -cmatch '[^\x20-\x7e]') { throw 's8_log_refused: witness' }
        "Log startswith_cs '" + $marker.Replace('\', '\\').Replace("'", "\'") + "'"
    })
    $projection = (@($script:VLiteS8LogSchema.WitnessColumns | ForEach-Object { $_[0] }) -join ', ')
    return "$($script:VLiteS8LogSchema.Table) | where _ResourceId =~ '$script:VLiteS8EnvironmentId'" +
        " | where ContainerAppName == '$AppName' | where " + ($predicates -join ' or ') + " | project $projection"
}

function ConvertFrom-VLiteS8WitnessConsoleRows($Result, $Identity, $AppName) {
    Assert-VLiteS8WitnessConsoleApp $AppName
    Assert-VLiteS8RunIdentity $Identity
    $rows = @($Result)
    if ($Result -is [Collections.IDictionary] -and $Result.Contains('tables')) {
        if ((Get-VLiteS8SortedKeys $Result) -cne 'tables' -or
            $Result.tables -isnot [array] -or $Result.tables.Count -ne 1) { throw 's8_log_refused: witness' }
        $table = $Result.tables[0]
        if ($table -isnot [Collections.IDictionary] -or (Get-VLiteS8SortedKeys $table) -cne 'columns,name,rows' -or
            $table.name -cne 'PrimaryResult' -or $table.columns -isnot [array] -or $table.rows -isnot [array]) {
            throw 's8_log_refused: witness'
        }
        $names = @($table.columns | ForEach-Object { $_.name })
        foreach ($required in $script:VLiteS8LogSchema.WitnessColumns) {
            $hits = @($table.columns | Where-Object { $_.name -ceq $required[0] })
            if ($hits.Count -ne 1 -or $hits[0].type -cne $required[1]) { throw 's8_log_refused: witness' }
        }
        if (@($names | Select-Object -Unique).Count -ne $names.Count) { throw 's8_log_refused: witness' }
        $rows = @(foreach ($cells in $table.rows) {
            if ($cells -isnot [array] -or $cells.Count -ne $names.Count) { throw 's8_log_refused: witness' }
            $map = @{}
            for ($i = 0; $i -lt $names.Count; $i++) { $map[$names[$i]] = $cells[$i] }
            $map
        })
    }
    foreach ($row in $rows) {
        foreach ($required in $script:VLiteS8LogSchema.WitnessColumns) {
            if ($row -isnot [Collections.IDictionary] -or $row[$required[0]] -isnot [string]) { throw 's8_log_refused: witness' }
        }
        if ($row._ResourceId -ine $script:VLiteS8EnvironmentId -or $row.ContainerAppName -cne $AppName -or
            $row.RevisionName -cnotmatch ('\A' + [regex]::Escape($AppName) + '--[a-z0-9]+(?:-[a-z0-9]+)*\z') -or
            $row.ContainerGroupName -cnotmatch ('\A' + [regex]::Escape($row.RevisionName) + '-[a-z0-9]+-[a-z0-9]+\z')) {
            throw 's8_log_refused: witness'
        }
        ConvertFrom-VLiteS8WitnessLog @($row.Log) $row.ContainerGroupName $Identity $row.RevisionName
    }
}
