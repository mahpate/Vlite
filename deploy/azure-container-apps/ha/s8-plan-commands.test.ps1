#Requires -Version 5.1
# DD-009 S8 batch 74: -Mode Run's d9 reads in Plan and scope (dd009-s8-run-composition.md sections 5.3 and 5.4), offline.
# d9's output reads by their URL templates (Get-VLiteS8D9QueryUrls, s8-plan-commands.ps1), each checked against the URL
# the D9 step's reader sends (New-VLiteS8D9StepReader, s8-d9-step.ps1); the composition's commands
# (Get-VLiteS8RunCompositionCommands) under Assert-VLiteS8CommandScope -Campaign; and the refusals around both. Batch 74
# B2: the safety probes' poll and comment say what the shape probe's M6, as amended in batch 73, does, and Plan's
# rehearsal= line (QDW's own Format-VLiteS8Result) prints the poll's text exactly.
# -Mutation <name> runs the suite against one mutant of s8-plan-commands.ps1; -Mutants runs every mutant in its own process.
param([string]$Mutation = '', [switch]$Mutants)
$ErrorActionPreference = 'Stop'
# Under -Mutation, the deciding failure on one line, from the error's first stack frame: the suite's Assert, or a
# module's refusal thrown outside this file. The error then ends the run as before.
trap {
    if ($Mutation) {
        $frame = [string]@(([string]$_.ScriptStackTrace) -split "`r?`n")[0]
        $comma = $frame.IndexOf(', ', [StringComparison]::Ordinal)
        $where = ''
        if ($frame.StartsWith('at ', [StringComparison]::Ordinal) -and $comma -gt 3) { $where = $frame.Substring(3, $comma - 3) }
        $kind = 'other'
        if ([string]::Equals($where, 'Assert', [StringComparison]::Ordinal) -and $frame.Contains($PSCommandPath)) { $kind = 'assertion' }
        elseif (-not $frame.Contains($PSCommandPath) -and $_.Exception.Message -cmatch '\As8_[a-z0-9_]+_(refused|stopped): ') { $kind = "refusal ($where)" }
        [Console]::Out.WriteLine("DECIDING $kind :: " + ($_.Exception.Message -replace '\s+', ' '))
    }
    break
}
. (Join-Path $PSScriptRoot 's8-az-guard.test-helper.ps1')
$azGuard = Enter-VLiteS8AzGuard
$modulePath = Join-Path $PSScriptRoot 's8-plan-commands.ps1'
$mutantTable = [ordered]@{
    control = @('# Batch 74: d9''s output reads, each by its URL template', '# Batch 74 (comment-only control): d9''s output reads, each by its URL template')
    stepOrdinal = @('-not [string]::Equals([string]$entry[''requestStep''], ''d9'', [StringComparison]::Ordinal)) { continue }', '-not ([string]$entry[''requestStep''] -ceq ''d9'')) { continue }')
    stepCase = @('-not [string]::Equals([string]$entry[''requestStep''], ''d9'', [StringComparison]::Ordinal)) { continue }', '-not [string]::Equals([string]$entry[''requestStep''], ''d9'', [StringComparison]::OrdinalIgnoreCase)) { continue }')
    poolStep = @('[string]::Equals([string]$_[''step''], ''d9'', [StringComparison]::Ordinal) })', '[string]::Equals([string]$_[''step''], ''xfer'', [StringComparison]::Ordinal) })')
    poolCount = @('if ($pools.Count -ne 1 -or [long]$jobs.Count -ne [long]$pools[0][''pool'']) { throw $script:VLiteS8D9QueryRefusal }', 'if ($pools.Count -ne 1) { throw $script:VLiteS8D9QueryRefusal }')
    numbered = @('[long]$n -ne [long]$jobs.Count -or ', '')
    numberType = @('(($n -isnot [int] -and $n -isnot [long]) -or ', '($false -or ')
    markerOrder = @('$script:VLiteS8D9QueryMarkers = @(''vlite.dd009-d9-accepted/1'', ''vlite.dd009-d9-refused/1'')', '$script:VLiteS8D9QueryMarkers = @(''vlite.dd009-d9-refused/1'', ''vlite.dd009-d9-accepted/1'')')
    markerText = @('$script:VLiteS8D9QueryMarkers = @(''vlite.dd009-d9-accepted/1'', ''vlite.dd009-d9-refused/1'')', '$script:VLiteS8D9QueryMarkers = @(''vlite.dd009-d9-accept/1'', ''vlite.dd009-d9-refused/1'')')
    oneMarker = @('$urls.Add((Get-VLiteS8ScopeQueryTemplate $Plan (Get-VLiteS8LogQuery $job "$job-0" @($marker)) "$job-0"))', '$urls.Add((Get-VLiteS8ScopeQueryTemplate $Plan (Get-VLiteS8LogQuery $job "$job-0" $script:VLiteS8D9QueryMarkers) "$job-0"))')
    noExecution = @('$urls.Add((Get-VLiteS8ScopeQueryTemplate $Plan (Get-VLiteS8LogQuery $job "$job-0" @($marker)) "$job-0"))', '$urls.Add((Get-VLiteS8ScopeQueryTemplate $Plan (Get-VLiteS8LogQuery $job "$job-0" @($marker)) ''''))')
    scopeD9 = @('foreach ($url in (Get-VLiteS8D9QueryUrls $Plan)) { $null = $queries.Add($url) }', '')
    scopeAlways = @('if ($Campaign) {', 'if ($true) {')
    templateAngle = @('if ($url.IndexOfAny([char[]]@(''<'', ''>'')) -ge 0) { throw $refusal }', '')
    templateOnce = @('if ($at -lt 0 -or $url.IndexOf("$Execution-", $at + 1, [StringComparison]::Ordinal) -ge 0) { throw $refusal }', 'if ($at -lt 0) { throw $refusal }')
    templateTimespan = @('return "$url&timespan=$script:VLiteS8TimespanPlaceholder"', 'return "$url&timespan=P1D"')
    refusalText = @('$script:VLiteS8D9QueryRefusal = ''d9''''s reads: the plan''''s d9 jobs are not exactly its pool, numbered from 0 in plan order''', '$script:VLiteS8D9QueryRefusal = ''d9''''s reads''')
    # Batch 74 B2: the poll's text before the shape probe's M6; the rehearsal's list without the probes; the grant not
    # moved last.
    probeWhen = @('waited out with GETs only (residual R-PROBE-LOCATION); then the reads after. A 2xx whose reads after differ from those before only in the provider''''s stamps is recorded ignored, and the probing goes on; a change beyond the stamps, or an unknown outcome, stops the run''', 'waited out with GETs only; then the reads after, and the probing stops''')
    rehearsalProbes = @('$commands += Get-VLiteS8SafetyProbeCommands $Plan', '$null = Get-VLiteS8SafetyProbeCommands $Plan')
    grantLast = @('foreach ($entry in $ordered) {', 'foreach ($entry in $targets) {')
    # Batch 81 (run D's finding): W7's fixed locator, admitted under -Campaign only, by its exact URL.
    w7Scope = @('$null = $requestUrls.Add((Get-VLiteS8EvidenceUrl $Plan ''receipts/v1/image.json''))', '$null = 0')
    w7Always = @('if ($Campaign) {', '$null = $requestUrls.Add((Get-VLiteS8EvidenceUrl $Plan ''receipts/v1/image.json'')); if ($Campaign) {')
    requestUrlsCase = @('$requestUrls = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)', '$requestUrls = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)')
    requestUrlsCulture = @('$requestUrls = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)', '$requestUrls = [Collections.Generic.HashSet[string]]::new([StringComparer]::InvariantCulture)')
}
if ($Mutants) {
    $ErrorActionPreference = 'Continue'
    $shell = (Get-Process -Id $PID).Path
    $failures = [Collections.Generic.List[string]]::new()
    foreach ($name in @($mutantTable.Keys)) {
        $output = @(& $shell -NoProfile -NonInteractive -ExecutionPolicy Bypass -File $PSCommandPath -Mutation $name 2>&1 | ForEach-Object { [string]$_ })
        $code = $LASTEXITCODE
        $text = $output -join "`n"
        if ([string]::Equals($name, 'control', [StringComparison]::Ordinal)) {
            if ($code -ne 0) { $failures.Add("control did not survive: $($output | Select-Object -Last 3)") }
            Write-Output "control SURVIVED ($($output | Select-Object -Last 1))"
        } elseif ($code -eq 0) { $failures.Add("$name survived"); Write-Output "$name SURVIVED" }
        elseif ($text -cmatch 'ParserError|Unexpected token|Missing closing|Mutant anchor') { $failures.Add("$name did not load: $($output | Select-Object -Last 2)"); Write-Output "$name BROKEN" }
        else {
            # Only a suite assertion or a module's refusal decides; anything else is the suite's own scaffolding.
            $deciding = @($output | Where-Object { $_.StartsWith('DECIDING ', [StringComparison]::Ordinal) })
            $line = ''
            if ($deciding.Count -eq 1) { $line = $deciding[0].Substring(9) }
            if (-not ($line.StartsWith('assertion :: ', [StringComparison]::Ordinal) -or $line.StartsWith('refusal (', [StringComparison]::Ordinal))) {
                $failures.Add("$name was not killed by an assertion or a module's refusal: $(@($deciding) + @($output | Select-Object -Last 1))")
                Write-Output "$name SCAFFOLD"
            } else {
                $cut = $line.IndexOf(" (got '", [StringComparison]::Ordinal)
                if ($cut -gt 0) { $line = $line.Substring(0, $cut) }
                if ($line.Length -gt 240) { $line = $line.Substring(0, 240) + '...' }
                Write-Output "$name KILLED by $line"
            }
        }
    }
    if ($failures.Count -gt 0) { throw ("s8-plan-commands mutants: " + ($failures -join '; ')) }
    Exit-VLiteS8AzGuard $azGuard
    Write-Output "s8-plan-commands mutants: $($mutantTable.Count - 1) killed, the control survives"
    return
}
# The composition module loads QDW (and with it this module) and s8-d9-step.ps1. Under -Mutation, the mutant of this
# module is loaded over it.
. (Join-Path $PSScriptRoot 's8-run-composition.ps1')
if ($Mutation) {
    if (-not $mutantTable.Contains($Mutation)) { throw "Unknown mutant $Mutation" }
    $source = [IO.File]::ReadAllText($modulePath)
    $pair = @([string]$mutantTable[$Mutation][0], [string]$mutantTable[$Mutation][1])
    $at = $source.IndexOf($pair[0], [StringComparison]::Ordinal)
    if ($at -lt 0 -or $source.IndexOf($pair[0], $at + 1, [StringComparison]::Ordinal) -ge 0) { throw "Mutant anchor must match exactly once: $Mutation" }
    $source = $source.Replace($pair[0], $pair[1])
    $source = $source.Replace('$PSScriptRoot', ("'" + $PSScriptRoot.Replace("'", "''") + "'"))
    . ([scriptblock]::Create($source))
}

$script:Checks = 0
function Assert($Value, [string]$Message) {
    $script:Checks++
    if (-not $Value) { throw $Message }
}
function Same($Actual, $Expected, [string]$Message) {
    Assert ([string]::Equals([string]$Actual, [string]$Expected, [StringComparison]::Ordinal)) "$Message (got '$Actual', wanted '$Expected')"
}
function Get-Refusal([scriptblock]$Action) {
    try { $null = & $Action } catch { return [string]$_.Exception.Message }
    return ''
}
function Count-Of([string]$Text, [string]$Part) {
    $count = 0
    $at = $Text.IndexOf($Part, [StringComparison]::Ordinal)
    while ($at -ge 0) { $count++; $at = $Text.IndexOf($Part, $at + $Part.Length, [StringComparison]::Ordinal) }
    return $count
}

# --- 1. The builder exists, and its markers are S5's d9-accept contract's ------------------------------------------
Assert (Test-Path -LiteralPath Function:\Get-VLiteS8D9QueryUrls) 'Get-VLiteS8D9QueryUrls is defined (s8-plan-commands.ps1)'
Same ($script:VLiteS8D9QueryMarkers -join ',') "$($script:VLiteS8D9StepContract.acceptedMarker),$($script:VLiteS8D9StepContract.refusedMarker)" 'd9''s markers are the contract''s, the accepted one first'

# --- Fixtures: a phase-2 plan from the run's own tables, as New-VLiteS8Plan builds them, with the approval Run requires
$runId = '0123456789ab'
$ids = Get-VLiteS8RunIds $runId
$actor = @{ objectId = (New-VLiteS8Guid 'b74-run-actor'); principalType = 'User' }
function New-Plan {
    return @{ runId = $runId; subscriptionId = $script:VLiteS8Subscription; resourceGroup = $script:VLiteS8Group
        environmentId = $script:VLiteS8EnvironmentId; logWorkspaceCustomerId = (New-VLiteS8Guid 'b74-workspace')
        resources = (Get-VLiteS8PlanResources $runId); grants = (Get-VLiteS8PlanGrants $runId $actor); runActor = $actor
        imports = @{ $ids.registry = @{ planSha256 = ('ab' * 32) } }; driverSteps = (Get-VLiteS8DriverSteps $runId)
        requestSteps = (Get-VLiteS8RequestSteps $runId); image = @{ reference = "$($ids.loginServer)/vlite-s8@sha256:$('cd' * 32)"
            digest = "sha256:$('cd' * 32)"; loginServer = $ids.loginServer; registryId = $ids.registry }
        producerPolicyApproval = @{ path = $script:VLiteS8ProducerPolicyPath; sha256 = ('d' * 64); commit = ('e' * 40) } }
}
$plan = New-Plan
$d9Jobs = @(@($plan.resources) | Where-Object { $_.requestStep -is [string] -and [string]::Equals($_.requestStep, 'd9', [StringComparison]::Ordinal) })
Same (@($d9Jobs | ForEach-Object { "$($_.n):$($_.name)" }) -join ',') "0:vha-s8-$runId-drv-d9-0,1:vha-s8-$runId-drv-d9-1" 'fixture: the plan''s d9 pool'
$work = @(@($plan.resources) | Where-Object { $_.requestStep -is [string] -and [string]::Equals($_.requestStep, 'work', [StringComparison]::Ordinal) })[0]

# --- 2. The templates: four, d9-0's then d9-1's, each the accepted marker's then the refused one's ------------------
$urls = @()
Same (Get-Refusal { $script:urls = [string[]](Get-VLiteS8D9QueryUrls $plan) }) '' 'the plan''s d9 reads build'
$urls = $script:urls
Same $urls.Count 4 'four d9 reads: two markers on each of d9''s two jobs'
for ($index = 0; $index -lt $urls.Count; $index++) {
    $url = [string]$urls[$index]
    Assert ($url.EndsWith("&timespan=$script:VLiteS8TimespanPlaceholder", [StringComparison]::Ordinal)) "template $index ends with its timespan"
    Same (Count-Of $url $script:VLiteS8TimespanPlaceholder) 1 "template $index names its timespan once"
    Same (Count-Of $url "$($script:VLiteS8ExecutionPlaceholder)-") 1 "template $index names its execution once"
    $rest = $url.Replace($script:VLiteS8ExecutionPlaceholder, '').Replace($script:VLiteS8TimespanPlaceholder, '')
    Same $rest.IndexOfAny([char[]]@('<', '>')) -1 "template $index has no other placeholder"
    $job = [string]$d9Jobs[[int][Math]::Floor($index / 2)].name
    Same (Count-Of $url "%27$job%27") 1 "template $index reads d9-$([int][Math]::Floor($index / 2))'s job"
    $marker = [string]$script:VLiteS8D9QueryMarkers[$index % 2]
    Same (Count-Of $url (ConvertTo-VLiteS8PercentEncoded "'$marker '")) 1 "template $index reads its one marker"
    Same (Count-Of $url (ConvertTo-VLiteS8PercentEncoded "'$([string]$script:VLiteS8D9QueryMarkers[1 - $index % 2]) '")) 0 "template $index reads no other marker"
}
Same ((Get-VLiteS8D9QueryUrls (New-Plan)) -join "`n") ($urls -join "`n") 'the same plan gives the same templates'

# --- 3. They are what the D9 step's reader sends: its one GET per attempt, with the execution and timespan in place --
$sent = [Collections.Generic.List[string]]::new()
$notBefore = [DateTime]::new(2026, 12, 7, 10, 0, 0, [DateTimeKind]::Utc)
$clockNow = $notBefore.AddMinutes(20)
$send = { param([string]$Url) $sent.Add($Url); throw 'fixture: one GET is enough' }.GetNewClosure()
$channel = New-VLiteS8LogChannel $plan.logWorkspaceCustomerId $send { $clockNow }.GetNewClosure() { param($Seconds) }
$reader = New-VLiteS8D9StepReader $channel $notBefore @{ Publish = { param($Name, $Bytes, $MediaType) '"0x8DD1"' } }
$index = 0
foreach ($entry in $d9Jobs) {
    foreach ($status in @('Succeeded', 'Failed')) {
        $execution = "$($entry.name)-a1b2c3"
        $sent.Clear()
        Same (Get-Refusal { & $reader @{ status = $status; job = [string]$entry.id; execution = $execution } }) 'fixture: one GET is enough' "the reader sends for d9-$($entry.n) after $status"
        Same $sent.Count 1 "one GET for d9-$($entry.n) after $status"
        $real = $sent[0]
        Same (Count-Of $real "$execution-") 1 "the reader's GET names its execution once (d9-$($entry.n), $status)"
        $cut = $real.LastIndexOf('&timespan=', [StringComparison]::Ordinal)
        $normal = $real.Substring(0, $cut).Replace("$execution-", "$($script:VLiteS8ExecutionPlaceholder)-") + "&timespan=$script:VLiteS8TimespanPlaceholder"
        Same $normal $urls[$index] "template $index is the reader's GET for d9-$($entry.n) after $status"
        $index++
    }
}

# --- 4. The plan's d9 jobs must be exactly its pool; a step name that only looks like d9's is not d9's ---------------
function Plan-With([scriptblock]$Change, $Argument) {
    $changed = New-Plan
    $list = [Collections.Generic.List[object]]::new()
    foreach ($entry in @($changed.resources)) { $list.Add($entry) }
    & $Change $list $Argument
    $changed.resources = $list.ToArray()
    return $changed
}
function Find-Entry($List, [string]$Name) {
    for ($i = 0; $i -lt $List.Count; $i++) { if ([string]::Equals([string]$List[$i].name, $Name, [StringComparison]::Ordinal)) { return $i } }
    throw "fixture: no entry $Name"
}
function Copy-Entry($Entry, [hashtable]$Changes) {
    $copy = @{}
    foreach ($key in @($Entry.Keys)) { $copy[$key] = $Entry[$key] }
    foreach ($key in @($Changes.Keys)) { $copy[$key] = $Changes[$key] }
    return $copy
}
$poolRefusal = $script:VLiteS8D9QueryRefusal
Same $poolRefusal 'd9''s reads: the plan''s d9 jobs are not exactly its pool, numbered from 0 in plan order' 'the pool refusal'
$d9First = [string]$d9Jobs[0].name
$d9Last = [string]$d9Jobs[1].name
$d9Third = "vha-s8-$runId-drv-d9-2"
foreach ($case in @(
    @('a plan without d9-1', { param($list) $list.RemoveAt((Find-Entry $list $d9Last)) }),
    @('a plan with no d9 job', { param($list) $list.RemoveAt((Find-Entry $list $d9Last)); $list.RemoveAt((Find-Entry $list $d9First)) }),
    @('a third d9 job', { param($list) $list.Add((Copy-Entry $list[(Find-Entry $list $d9Last)] @{ n = 2; name = $d9Third; id = "$($script:VLiteS8Root)/providers/Microsoft.App/jobs/$d9Third" })) }),
    @('d9''s jobs out of order', { param($list) $a = Find-Entry $list $d9First; $b = Find-Entry $list $d9Last; $held = $list[$a]; $list[$a] = $list[$b]; $list[$b] = $held }),
    @('a d9 job numbered as text', { param($list) $at = Find-Entry $list $d9First; $list[$at] = (Copy-Entry $list[$at] @{ n = '0' }) }),
    @('a d9 job without its name', { param($list) $at = Find-Entry $list $d9Last; $list[$at] = (Copy-Entry $list[$at] @{ name = $null }) })
)) {
    $changed = Plan-With $case[1]
    Same (Get-Refusal { Get-VLiteS8D9QueryUrls $changed }) $poolRefusal "refused: $($case[0])"
}
foreach ($case in @(
    @('d9 with a soft hyphen', ('d9' + [char]0x00AD)),
    @('d9 with a zero-width space', ('d9' + [char]0x200B)),
    @('D9', 'D9'),
    @('d9 with a trailing space', 'd9 ')
)) {
    $changed = Plan-With { param($list, $look) $list.Add((Copy-Entry $work @{ requestStep = $look; n = 2; name = $d9Third; id = "$($script:VLiteS8Root)/providers/Microsoft.App/jobs/$d9Third" })) } ([string]$case[1])
    $script:got = ''
    Same (Get-Refusal { $script:got = (Get-VLiteS8D9QueryUrls $changed) -join "`n" }) '' "an entry whose step is $($case[0]) is not d9's, so the pool stands"
    Same $script:got ($urls -join "`n") "an entry whose step is $($case[0]) adds no d9 read"
}

# --- 5. The template rules refuse a builder that would widen d9's reads ---------------------------------------------
$widen = $script:VLiteS8ScopeQueryRefusal
& {
    function Get-VLiteS8LogQuery($JobName, $ExecutionName, $Markers) { "x | where a == '$ExecutionName-' or b == '$ExecutionName-'" }
    Same (Get-Refusal { Get-VLiteS8D9QueryUrls $plan }) $widen 'a d9 query naming its execution twice refuses'
}
& {
    function Get-VLiteS8LogQuery($JobName, $ExecutionName, $Markers) { "x | where a == '$JobName'" }
    Same (Get-Refusal { Get-VLiteS8D9QueryUrls $plan }) $widen 'a d9 query without its execution refuses'
}
& {
    function Get-VLiteS8LogUrl($WorkspaceCustomerId, [string]$Query, [string]$Timespan) { "https://api.loganalytics.io/v1/workspaces/$WorkspaceCustomerId/query?query=<$Query>&timespan=$Timespan" }
    Same (Get-Refusal { Get-VLiteS8D9QueryUrls $plan }) $widen 'a d9 URL with a placeholder of its own refuses'
}

# --- 6. The scope: the composition's commands pass under -Campaign only, and only with d9's exact reads -------------
$commands = Get-VLiteS8RunCompositionCommands $plan
$outputs = @($commands | Where-Object { $_.Contains('url') -and [string]::Equals([string]$_.purpose, 'output', [StringComparison]::Ordinal) })
Same (@($outputs | ForEach-Object { $_.url }) -join "`n") ($urls -join "`n") 'the composition lists d9''s reads by these templates'
Same (Get-Refusal { Assert-VLiteS8CommandScope $plan $commands -Campaign }) '' 'the composition''s commands pass the scope under -Campaign'
$beyond = "the command list queries beyond the run's Log Analytics workspace: GET $($urls[0])"
# Batch 81 (run D's finding): W7, the run's own phase-1 receipt, at its fixed locator: the composition lists its
# create-only PUT and its readback before d9's reads, and they are -Campaign's alone, so without it the list refuses
# first there. Without W7's two, it refuses at d9's first read, as before.
$w7Url = Get-VLiteS8EvidenceUrl $plan 'receipts/v1/image.json'
function Test-W7Url($Command) { return ($Command.Contains('url') -and [string]::Equals([string]$Command['url'], $w7Url, [StringComparison]::Ordinal)) }
function Show-Command($Command) {
    $headers = 'none'
    if ($Command['headers'] -is [Collections.IDictionary]) { $headers = ConvertTo-VLiteS8Canonical $Command['headers'] }
    return "$($Command['method']) $($Command['purpose']) $headers"
}
Same (@($commands | Where-Object { Test-W7Url $_ } | ForEach-Object { Show-Command $_ }) -join ',') 'PUT publish {"If-None-Match":"*"},GET readback none' 'batch 81: the composition lists W7''s create-only PUT and its readback'
$w7Beyond = "the command list reaches beyond the run's evidence container: PUT $w7Url"
Same (Get-Refusal { Assert-VLiteS8CommandScope $plan $commands }) $w7Beyond 'batch 81: the composition''s commands refuse without -Campaign, first at W7''s PUT'
Same (Get-Refusal { Assert-VLiteS8CommandScope $plan $commands -Rehearsal }) $w7Beyond 'batch 81: and under -Rehearsal'
$withoutW7 = @($commands | Where-Object { -not (Test-W7Url $_) })
Same ($commands.Count - $withoutW7.Count) 2 'batch 81: W7''s two commands'
Same (Get-Refusal { Assert-VLiteS8CommandScope $plan $withoutW7 }) $beyond 'the composition''s commands refuse without -Campaign, at d9''s first read'
Same (Get-Refusal { Assert-VLiteS8CommandScope $plan $withoutW7 -Rehearsal }) $beyond 'the composition''s commands refuse under -Rehearsal, at d9''s first read'
# Under -Campaign, only W7's exact two: no other receipt name, nor its name in another case or with an ignorable
# character, and no PUT that could replace it, nor a DELETE.
function W7-Command([string]$Method, [string]$Url, $Headers) {
    $command = New-VLiteS8UrlCommand 'run' 'composition' $Method $Url 'publish'
    if ($null -ne $Headers) { $command.headers = $Headers }
    return $command
}
foreach ($case in @(
    @('another receipt name', 'PUT', (Get-VLiteS8EvidenceUrl $plan 'receipts/v1/image2.json'), @{ 'If-None-Match' = '*' }),
    @('the name in another case', 'PUT', (Get-VLiteS8EvidenceUrl $plan 'receipts/v1/Image.json'), @{ 'If-None-Match' = '*' }),
    @('a soft hyphen in the name', 'PUT', (Get-VLiteS8EvidenceUrl $plan ('receipts/v1/im' + [char]0x00AD + 'age.json')), @{ 'If-None-Match' = '*' }),
    @('a GET of another receipt name', 'GET', (Get-VLiteS8EvidenceUrl $plan 'receipts/v1/image2.json'), $null),
    @('a PUT that could replace it', 'PUT', $w7Url, $null),
    @('a PUT on its ETag', 'PUT', $w7Url, @{ 'If-Match' = '*' }),
    @('a DELETE', 'DELETE', $w7Url, $null)
)) {
    $extra = W7-Command $case[1] $case[2] $case[3]
    $refusal = "the command list reaches beyond the run's evidence container: $($case[1]) $($case[2])"
    Same (Get-Refusal { Assert-VLiteS8CommandScope $plan (@($commands) + @($extra)) -Campaign }) $refusal "batch 81: refused under -Campaign: $($case[0])"
}
$campaign = Get-VLiteS8CampaignCommands $plan
Same (Get-Refusal { Assert-VLiteS8CommandScope $plan (@($campaign) + @($commands)) -Campaign }) '' 'the campaign''s and the composition''s commands pass together under -Campaign'
Same (Get-VLiteS8CampaignScopeQueryUrls $plan).Count 18 'the campaign''s own templates stay its 18: d9''s are the composition''s'
$workJob = [string]$work.name
function D9-Read([string]$Url) { return (New-VLiteS8UrlCommand 'run' 'd9' 'GET' $Url 'output') }
$d9Job = [string]$d9Jobs[0].name
$accepted = [string]$script:VLiteS8D9QueryMarkers[0]
$refused = [string]$script:VLiteS8D9QueryMarkers[1]
foreach ($case in @(
    @('one read for both markers', (Get-VLiteS8ScopeQueryTemplate $plan (Get-VLiteS8LogQuery $d9Job "$d9Job-0" @($accepted, $refused)) "$d9Job-0")),
    @('d9''s accepted line on work''s job', (Get-VLiteS8ScopeQueryTemplate $plan (Get-VLiteS8LogQuery $workJob "$workJob-0" @($accepted)) "$workJob-0")),
    @('every line of d9''s execution', (Get-VLiteS8ScopeQueryTemplate $plan (Get-VLiteS8LogLineQuery $d9Job "$d9Job-0") "$d9Job-0")),
    @('another workspace', $urls[0].Replace([string]$plan.logWorkspaceCustomerId, '00000000-0000-4000-8000-000000000000')),
    @('its timespan fixed', $urls[0].Replace($script:VLiteS8TimespanPlaceholder, 'P30D')),
    @('its job a placeholder too', $urls[0].Replace("%27$d9Job%27", "%27$($script:VLiteS8ExecutionPlaceholder)%27")),
    @('a soft hyphen in it', $urls[0].Replace('d9-accepted', 'd9-accep' + [char]0x00AD + 'ted')),
    @('a zero-width space in it', ($urls[0] + [char]0x200B))
)) {
    $label = "the command list queries beyond the run's Log Analytics workspace: GET $($case[1])"
    Same (Get-Refusal { Assert-VLiteS8CommandScope $plan (@($commands) + @(D9-Read $case[1])) -Campaign }) $label "refused under -Campaign: a d9 read with $($case[0])"
}

# --- 7. The safety probes, as the shape probe's M6 (amended in batch 73) left them: an ignored 2xx stops nothing ----
# The probe's poll still waits out the operation a 2xx names (residual R-PROBE-LOCATION), and the grant is probed last.
$probeWhen = 'only after a 2xx naming an operation (the conditional ignored): Azure-AsyncOperation by status, else Location, waited out with GETs only (residual R-PROBE-LOCATION); then the reads after. A 2xx whose reads after differ from those before only in the provider''s stamps is recorded ignored, and the probing goes on; a change beyond the stamps, or an unknown outcome, stops the run'
$probes = Get-VLiteS8SafetyProbeCommands $plan
$puts = @($probes | Where-Object { [string]::Equals([string]$_.purpose, 'probe', [StringComparison]::Ordinal) })
$polls = @($probes | Where-Object { [string]::Equals([string]$_.purpose, 'until-operation-terminal', [StringComparison]::Ordinal) })
Same "$($puts.Count) $($polls.Count)" '12 12' 'six targets (the imported registry has none), two kinds each: a PUT and its poll'
foreach ($poll in $polls) { Same $poll.when $probeWhen "the $($poll.kind) poll says an ignored 2xx stops nothing, and what still stops the run" }
$targets = Get-VLiteS8SafetyProbePlanTargets $plan
$grantTarget = @($targets | Where-Object { [string]::Equals([string]$_.type, $script:VLiteS8SafetyProbeLast, [StringComparison]::Ordinal) })
Same $grantTarget.Count 1 'fixture: one grant among the probe targets'
$grant = [string](Get-VLiteS8ArmExactPath ([string]$grantTarget[0].id))
Same "$($puts[10].path) $($puts[11].path)" "$grant $grant" 'the grant is probed last, both kinds'
Assert (@($puts[0..9] | Where-Object { [string]::Equals([string]$_.path, $grant, [StringComparison]::Ordinal) }).Count -eq 0) 'and only last'
# The function's comment says the same: the module's own text, its comment lines joined.
$flat = ([IO.File]::ReadAllText($modulePath).Replace("`r", '') -replace "\n[ ]*# ", ' ')
Same (Count-Of $flat 'A 2xx whose reads after differ from those before only in the provider''s stamps is recorded ignored, and the probing goes on (the shape probe''s M6, as amended); a change beyond the stamps, or an unknown outcome, stops the run. The targets come in the runner''s order: the table''s, with the grant ($script:VLiteS8SafetyProbeLast) last') 1 'Get-VLiteS8SafetyProbeCommands'' comment says what M6 as amended does'
Same "$(Count-Of $flat 'any 2xx, stops the probing') $(Count-Of $flat 'and the probing stops')" '0 0' 'no text says any 2xx stops the probing'
# The emitted text (batch 73's final review, Low 1): Plan prints the rehearsal's list through QDW's own
# Format-VLiteS8Result as its rehearsal= line, the list the coordinator approves. Each poll's when is there exactly.
$printed = @(Format-VLiteS8Result ([ordered]@{ status = 'S8_PLAN'; azureCalls = 0; reasons = @(); plan = @{}; commands = @()
            rehearsal = (Get-VLiteS8RehearsalCommands $plan) }) | Where-Object { ([string]$_).StartsWith('rehearsal=', [StringComparison]::Ordinal) })
Same $printed.Count 1 'Plan prints one rehearsal= line'
$emittedWhen = '"when":"only after a 2xx naming an operation (the conditional ignored): Azure-AsyncOperation by status, else Location, waited out with GETs only (residual R-PROBE-LOCATION); then the reads after. A 2xx whose reads after differ from those before only in the provider''s stamps is recorded ignored, and the probing goes on; a change beyond the stamps, or an unknown outcome, stops the run"'
Same (Count-Of ([string]$printed[0]) $emittedWhen) 12 'the rehearsal= line carries each poll''s when exactly'
Same (Count-Of ([string]$printed[0]) 'and the probing stops') 0 'and never the old text'

Exit-VLiteS8AzGuard $azGuard
Write-Output "s8-plan-commands: $script:Checks checks passed"
