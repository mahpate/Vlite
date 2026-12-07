#Requires -Version 5.1
# DD-009 S8 campaign (s8-campaign.ps1, dd009-s8-campaign.md), offline. The product lines the campaign reads, pinned
# against their sources; the refusal, admission and console readers; S8-03's two refusal rows under AD-C1 and AD-C2;
# S8-02's live rules; the revision and replica readers; S8-01's repetitions under AD-C4 through a fake world; the
# campaign-driver row; and the table's rows the campaign never drives. -Mutation <name> runs the suite against one
# mutant; -Mutants runs every mutant in its own process.
param([string]$Mutation = '', [switch]$Mutants)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 's8-az-guard.test-helper.ps1')
$azGuard = Enter-VLiteS8AzGuard
$modulePath = Join-Path $PSScriptRoot 's8-campaign.ps1'
# name -> exact text, found once in the module, and its replacement.
$mutantTable = [ordered]@{
    control = @('DD-009 S8 campaign: the scenario driver', 'DD-009 S8 campaign (comment-only control): the scenario driver')
    # Time.
    timeOffset = @('(?:Z|[+-][0-9]{2}:[0-9]{2})\z', '(?:Z|[+-][0-9]{2}:[0-9]{2})?\z')
    timeParse = @('try { return [DateTimeOffset]::Parse($Value, [Globalization.CultureInfo]::InvariantCulture, $styles) } catch { throw ''s8_campaign_refused: time'' }', 'return [DateTimeOffset]::Parse($Value, [Globalization.CultureInfo]::InvariantCulture, $styles)')
    timeLocal = @('if ([int]$Value.Kind -ne [int][DateTimeKind]::Utc) { throw ''s8_campaign_refused: time'' }', 'if ($false) { throw ''s8_campaign_refused: time'' }')
    # The readers.
    objectMembers = @('if (-not [string]::Equals((Get-VLiteS8SortedKeys $parsed[0]), ($names -join '',''), [StringComparison]::Ordinal)) { return $null }', 'if ($false) { return $null }')
    refusalPrefix = @('-not $value.error.StartsWith($value.code + '': '', [StringComparison]::Ordinal) -or', '$false -or')
    refusalRange = @('$value.status -lt 400 -or $value.status -gt 599', '$false')
    refusalType = @('($value.status -isnot [int] -and $value.status -isnot [long]) -or', '$false -or')
    refusalCode = @('$value.code -cnotmatch ''\A[a-z0-9_]{1,64}\z''', '$value.code -cnotmatch ''\A[A-Za-z0-9_-]{1,64}\z''')
    admissionReason = @('if ($null -eq $value) { $value = ConvertFrom-VLiteS8CampaignObject $text (@($script:VLiteS8CampaignAdmissionFields) + ''reason'') }', '$null = $text')
    admissionEvent = @('$value.event -cnotmatch ''\Awriter_[a-z_]{1,64}\z''', '$value.event -cnotmatch ''\A[a-z_]{1,64}\z''')
    admissionPrefix = @('$value.attempt_prefix -cnotmatch ''\A[0-9a-f]{8}\z''', '$value.attempt_prefix -cnotmatch ''\A[0-9a-fA-F]{7,8}\z''')
    queryClosed = @('[Array]::IndexOf($known, [string]$marker) -lt 0 -or', '$false -or')
    queryOnce = @('-not $seen.Add($marker)) {', '-not ($seen.Add($marker) -or $true)) {')
    consoleEnv = @('-not [string]::Equals($row[''_ResourceId''], $script:VLiteS8EnvironmentId, [StringComparison]::OrdinalIgnoreCase) -or', '$false -or')
    consoleApp = @('-not [string]::Equals($row[''ContainerAppName''], $App, [StringComparison]::Ordinal) -or', '$false -or')
    consoleRevision = @('$row[''RevisionName''] -cnotmatch $revisionPattern -or', '$false -or')
    consoleReplica = @('$row[''ContainerGroupName''] -cnotmatch (''\A'' + [regex]::Escape($row[''RevisionName'']) + ''-[a-z0-9]+-[a-z0-9]+\z'')) {', '$false) {')
    consoleSort = @('while ($at -gt 0 -and [long]$sorted[$at - 1].time.UtcTicks -gt [long]$time.UtcTicks) { $at-- }', '$null = $at')
    consoleStable = @('.time.UtcTicks -gt [long]$time.UtcTicks) { $at-- }', '.time.UtcTicks -ge [long]$time.UtcTicks) { $at-- }')
    witnessUnreadable = @('if ($null -eq $events -or $events.Count -gt 1) { $entry.kind = ''unreadable'' }', 'if ($false) { $entry.kind = ''unreadable'' }')
    markerTracked = @('if ($log.StartsWith($script:VLiteS8CampaignMarkers[$name], [StringComparison]::Ordinal)) { $entry.marker = $name }', 'if ($false) { $entry.marker = $name }')
    consoleRead = @('if ($read -isnot [Collections.IDictionary] -or -not $read.Contains(''rows'') -or $read[''rows''] -isnot [array]) { throw ''s8_campaign_refused: console read'' }', 'if ($read -isnot [Collections.IDictionary]) { throw ''s8_campaign_refused: console read'' }')
    outcomeStatus = @('if ([Array]::IndexOf([string[]]$script:VLiteS8CampaignStatuses, $Status) -lt 0) { throw ''s8_campaign_refused: status'' }', 'if ($false) { throw ''s8_campaign_refused: status'' }')
    # Claims (AD-C7).
    claimReceipt = @('if ([string]::Equals([string]$Line.event.event, ''writer_image_receipt'', [StringComparison]::Ordinal)) { return $true }', 'if ($false) { return $true }')
    claimQuarantine = @('[string]::Equals([string]$Line.event.stage, ''claimed'', [StringComparison]::Ordinal))', '$false)')
    # S8-03's two refusal rows (AD-C1, AD-C2).
    seedMargin = @('$script:VLiteS8CampaignMarginSeconds = 60', '$script:VLiteS8CampaignMarginSeconds = 0')
    seedBefore = @('if ([long]$ticks -lt [long]$before) { $first.Add($line) }', 'if ([long]$ticks -le [long]$before) { $first.Add($line) }')
    seedAfter = @('elseif ([long]$ticks -gt [long]$after) { $second.Add($line) }', 'elseif ([long]$ticks -ge [long]$after) { $second.Add($line) }')
    seedWindowOrder = @('if ([long]$end.UtcTicks -lt [long]$start.UtcTicks) { throw ''s8_campaign_refused: seed window'' }', 'if ($false) { throw ''s8_campaign_refused: seed window'' }')
    seedClaims = @('if ($claims.Count -gt 0) { $outcome = New-VLiteS8CampaignOutcome ''FAIL'' ''a claim before T'' $seen }', 'if ($false) { $outcome = New-VLiteS8CampaignOutcome ''FAIL'' ''a claim before T'' $seen }')
    seedHiddenSkip = @('if (Test-VLiteS8CampaignUnreadable $line ''witness'') { $hidden.Add($line); continue }', 'if ($false) { $hidden.Add($line); continue }')
    seedOther = @('-and -not (Test-VLiteS8CampaignRefusalIs $_ $expected) }).Count -gt 0) {', '-and $false }).Count -gt 0) {')
    seedHidden = @('} elseif ($hidden.Count -gt 0) { $outcome', '} elseif ($false) { $outcome')
    seedExpected = @('elseif (@($judged | Where-Object { Test-VLiteS8CampaignRefusalIs $_ $expected }).Count -eq 0) {', 'elseif ($false) {')
    seedUnreadable = @('} elseif (@($judged | Where-Object { Test-VLiteS8CampaignUnreadable $_ ''refusal'' }).Count -gt 0) {', '} elseif ($false) {')
    claimedWait = @('$script:VLiteS8CampaignClaimedWaitSeconds = 900', '$script:VLiteS8CampaignClaimedWaitSeconds = 0')
    pollInterval = @('$script:VLiteS8CampaignConsolePollSeconds = 30', '$script:VLiteS8CampaignConsolePollSeconds = 31')
    pollStop = @('if (-not [string]::Equals([string]$rows[''S8-03-seed-claimed''].status, ''INCOMPLETE'', [StringComparison]::Ordinal) -or', 'if ($false -or')
    # S8-02.
    appId = @('if ($App[''id''] -isnot [string] -or -not [string]::Equals($App[''id''], $ids.apps[$Role], [StringComparison]::OrdinalIgnoreCase)) {', 'if ($false) {')
    appIdentityType = @('-not [string]::Equals([string]$identity[''type''], ''UserAssigned'', [StringComparison]::Ordinal) -or', '$false -or')
    appIdentityCount = @('$assigned.Count -ne 1 -or -not', '-not')
    appIdentityWhich = @('-not [string]::Equals([string]$assigned[0], $ids.identities[$Role], [StringComparison]::OrdinalIgnoreCase)) {', '$false) {')
    appVolumeType = @('[Array]::IndexOf([string[]]@(''Secret'', ''EmptyDir''), [string]$volume[''storageType'']) -lt 0) {', '$false) {')
    appStorageName = @('} elseif ($volume[''storageName''] -is [string] -and $volume[''storageName''].Length -gt 0) {', '} elseif ($false) {')
    appContainers = @('if ($containers.Count -ne 1 -or $containers[0] -isnot [Collections.IDictionary]) {', 'if ($containers[0] -isnot [Collections.IDictionary]) {')
    appEnvSecret = @('if ($variable -isnot [Collections.IDictionary] -or ($variable.Contains(''secretRef'') -and $null -ne $variable[''secretRef''])) {', 'if ($variable -isnot [Collections.IDictionary]) {')
    appSecretRepeat = @('if (-not $fresh -or', 'if ($false -or')
    appSecretValue = @('($secret.Contains(''value'') -and $null -ne $secret[''value'']) -or', '$false -or')
    appSecretVault = @(' -or ($secret.Contains(''keyVaultUrl'') -and $null -ne $secret[''keyVaultUrl''])) {', ') {')
    appProjection = @('try { Assert-VLiteS8SecretProjection $Role $names $volumes $container $label } catch { & $add ([string]$_.Exception.Message) }', '$null = $names')
    appDataVolume = @('try { $null = Get-VLiteS8DataVolume $App $label } catch { & $add ([string]$_.Exception.Message) }', '$null = $label')
    appFlagOnce = @('if ($flags -ne 1 -or -not (Test-VLiteS8ArgPair', 'if ($false -or -not (Test-VLiteS8ArgPair')
    appFlagPair = @('-not (Test-VLiteS8ArgPair $arguments ''--writer-image-capacity-file'' $script:VLiteS8CapacityFilePath)) {', '$false) {')
    appGwFlag = @('} elseif ($flags -ne 0) {', '} elseif ($false) {')
    appOnce = @('if (-not $violations.Contains($Rule)) { $violations.Add($Rule) }', '$violations.Add($Rule)')
    s802Readback = @('if ($Apps -isnot [Collections.IDictionary] -or $null -eq $Apps[$role]) {', 'if ($Apps -isnot [Collections.IDictionary]) {')
    s802Violations = @('if ($violations.Count -gt 0) { return (New-VLiteS8CampaignOutcome ''FAIL''', 'if ($false) { return (New-VLiteS8CampaignOutcome ''FAIL''')
    s802Retained = @('-not [string]::Equals((Get-VLiteS8Sha256 $Capacity[''fileBytes'']), $file[''raw_sha256''], [StringComparison]::Ordinal)) {', '$false) {')
    s802BaseMissing = @('$reaching = @($script:VLiteS8CampaignMissing, $script:VLiteS8CampaignClaimed, $script:VLiteS8CampaignBaseMissing)', '$reaching = @($script:VLiteS8CampaignMissing, $script:VLiteS8CampaignClaimed)')
    s802Claim = @('$line = $_; (Test-VLiteS8CampaignClaim $line) -or', '$line = $_; $false -or')
    s802Reached = @('if ($reached -eq 0) {', 'if ($false) {')
    # The ARM readers.
    readStatus = @('$Read[''status''] -ne 200 -or', '$false -or')
    readStrict = @('[Text.UTF8Encoding]::new($false, $true).GetString($Read[''bytes''])', '[Text.UTF8Encoding]::new($false, $false).GetString($Read[''bytes''])')
    readObject = @('if (-not $text.StartsWith(''{'', [StringComparison]::Ordinal)) { return $null }', '$null = $text')
    revisionGrammar = @('$revision[''name''] -isnot [string] -or $revision[''name''] -cnotmatch $pattern -or', '$revision[''name''] -isnot [string] -or')
    revisionCount = @('if ($revisions.Count -ne 1) {', 'if ($revisions.Count -lt 1) {')
    revisionActive = @('if (-not $revision[''properties''][''active'']) {', 'if ($false) {')
    revisionImage = @('-not [string]::Equals([string]$containers[0][''image''], $Image, [StringComparison]::Ordinal)) {', '$false) {')
    replicaGrammar = @('$replica[''name''] -isnot [string] -or $replica[''name''] -cnotmatch $pattern -or', '$replica[''name''] -isnot [string] -or')
    replicaReady = @('$container[''ready''] -isnot [bool] -or', '$false -or')
    replicaKey = @('return ($Replica.name + ''|'' + (@($Replica.containers | ForEach-Object { [string]$_.containerId }) -join '',''))', 'return $Replica.name')
    # S8-01 (AD-C4).
    faultUnknownName = @('catch { throw ''s8_campaign_refused: fault'' }', 'catch { throw }')
    faultScope = @('try { Assert-VLiteS8FaultActionScope $plan $actions } catch { throw ''s8_campaign_refused: fault action'' }', '$null = $actions')
    faultW0Violation = @('if ($null -ne $revision.violation) {', 'if ($false) {')
    faultSubstitution = @('$path = $action.path.Substring(0, $at) + "/revisions/$($revision.name)/" + $action.path.Substring($at + $marker.Length)', '$path = $action.path')
    faultUnknown = @('if ($null -eq $code) { $repetition.reason = ''the fault''''s outcome is unknown''; return $repetition }', '$null = $code')
    faultAccepted = @('if ([Array]::IndexOf([long[]]@(200, 202, 204), [long]$code) -lt 0) {', 'if ($false) {')
    faultDeactivateWait = @('if ($null -ne $now -and $now.Count -eq 0) { break }', 'break')
    faultFresh = @('$fresh = @($now | Where-Object { -not $known.Contains((Get-VLiteS8CampaignReplicaKey $_)) })', '$fresh = @($now)')
    faultReady = @('if (@($fresh | Where-Object { @($_.containers | Where-Object { $_.ready -eq $true }).Count -gt 0 }).Count -gt 0) {', 'if ($false) {')
    faultReplicaWait = @('$script:VLiteS8CampaignReplicaWaitSeconds = 600', '$script:VLiteS8CampaignReplicaWaitSeconds = 300')
    faultOwnName = @('[Array]::IndexOf($names, [string]$_.replica) -ge 0 -and', '$true -and')
    faultSameName = @('([Array]::IndexOf($knownNames, [string]$_.replica) -lt 0 -or [long]$_.time.UtcTicks -gt $after) })', '($true) })')
    faultUncertainty = @('$script:VLiteS8CampaignUncertaintySeconds = 5', '$script:VLiteS8CampaignUncertaintySeconds = 0')
    faultOwnClaim = @('if (@($own | Where-Object { Test-VLiteS8CampaignClaim $_ }).Count -gt 0) {', 'if ($false) {')
    faultOwnUnreadable = @('if (@($own | Where-Object { Test-VLiteS8CampaignUnreadable $_ ''witness'' }).Count -gt 0) {', 'if ($false) {')
    faultGwViolation = @('if ($null -ne $gwRevision.violation) {', 'if ($false) {')
    # campaign-driver.
    driverShape = @('if ($job -isnot [string] -or $list -isnot [array] -or @($list | Where-Object { $_ -isnot [string] }).Count -gt 0) { throw ''s8_campaign_refused: executions'' }', '$null = $list')
    driverLatest = @('$latest[$record[''operationId'']] = $record', 'if (-not $latest.ContainsKey($record[''operationId''])) { $latest[$record[''operationId'']] = $record }')
    driverTerminal = @('[Array]::IndexOf([string[]]@(''Succeeded'', ''Failed''), [string]$record[''executionStatus'']) -lt 0', '[Array]::IndexOf([string[]]@(''Succeeded'', ''Failed'', ''Stopped''), [string]$record[''executionStatus'']) -lt 0')
    driverOne = @('if ($names.Count -ne 1 -or', 'if ($false -or')
    driverForeign = @('if (-not $startedJobs.Contains([string]$job) -and @($Executions[$job]).Count -gt 0) { $foreign.Add([string]$job) }', '$null = $job')
    driverFailFirst = @('if ($foreign.Count -gt 0) {', 'if ($foreign.Count -gt 0 -and $unknown.Count -eq 0) {')
    # The table's rows.
    rowsLanded = @('-or [Array]::IndexOf([string[]]$script:VLiteS8ScenarioPrerequisites, $item) -lt 0) { throw ''s8_campaign_refused: landed'' }', ') { throw ''s8_campaign_refused: landed'' }')
    rowsBlocked = @('$row.reason = ''blocked by decision 33(d)''', '$row.reason = ''blocked''')
    rowsCarried = @('''not-passed'' = ''NOT PASSED''', '''not-passed'' = ''NOT-PASSED''')
    rowsResidual = @('} elseif ($script:VLiteS8CampaignResiduals.Contains([string]$scenario.id)) {', '} elseif ($false) {')
    rowsWaiting = @('if ($waiting.Count -gt 0) { $row.status = ''NOT EXECUTED''; $row.reason = ''waits for '' + ($waiting -join '', '') }', '$null = $waiting')
}
if ($Mutants) {
    # Each mutant runs the whole suite in a new process of this shell; the comment-only control must survive. A
    # child's stderr is data here: under Stop, Windows PowerShell 5.1 would turn it into a terminating error.
    $ErrorActionPreference = 'Continue'
    $shell = (Get-Process -Id $PID).Path
    $failures = [Collections.Generic.List[string]]::new()
    foreach ($name in @($mutantTable.Keys)) {
        $output = @(& $shell -NoProfile -NonInteractive -ExecutionPolicy Bypass -File $PSCommandPath -Mutation $name 2>&1 | ForEach-Object { [string]$_ })
        $code = $LASTEXITCODE
        $text = $output -join "`n"
        if ($name -ceq 'control') {
            if ($code -ne 0) { $failures.Add("control did not survive: $($output | Select-Object -Last 3)") }
            Write-Output "control SURVIVED ($($output | Select-Object -Last 1))"
        } elseif ($code -eq 0) { $failures.Add("$name survived"); Write-Output "$name SURVIVED" }
        elseif ($text -match 'ParserError|Unexpected token|Missing closing|Mutant anchor') { $failures.Add("$name did not load: $($output | Select-Object -Last 2)"); Write-Output "$name BROKEN" }
        else { Write-Output "$name KILLED ($($output | Select-Object -Last 1))" }
    }
    if ($failures.Count -gt 0) { throw ("s8-campaign mutants: " + ($failures -join '; ')) }
    Exit-VLiteS8AzGuard $azGuard
    Write-Output "s8-campaign mutants: $($mutantTable.Count - 1) killed, the control survives"
    return
}
# The module reads functions qualify-disposable-writer.ps1 loads (its header names them).
. (Join-Path $PSScriptRoot 'qualify-disposable-writer.ps1')
if ($Mutation) {
    if (-not $mutantTable.Contains($Mutation)) { throw "Unknown mutant $Mutation" }
    $source = [IO.File]::ReadAllText($modulePath)
    $pair = $mutantTable[$Mutation]
    $at = $source.IndexOf($pair[0], [StringComparison]::Ordinal)
    if ($at -lt 0) {
        # The checkout's line endings: try the anchor with LF, then with CRLF.
        $pair = @($pair[0].Replace("`r`n", "`n"), $pair[1].Replace("`r`n", "`n"))
        $at = $source.IndexOf($pair[0], [StringComparison]::Ordinal)
        if ($at -lt 0) {
            $pair = @($pair[0].Replace("`n", "`r`n"), $pair[1].Replace("`n", "`r`n"))
            $at = $source.IndexOf($pair[0], [StringComparison]::Ordinal)
        }
    }
    if ($at -lt 0 -or $source.IndexOf($pair[0], $at + 1, [StringComparison]::Ordinal) -ge 0) { throw "Mutant anchor must match exactly once: $Mutation" }
    $source = $source.Replace($pair[0], $pair[1])
    # A dynamically compiled block has no script filename, hence no automatic PSScriptRoot.
    $source = $source.Replace('$PSScriptRoot', ("'" + $PSScriptRoot.Replace("'", "''") + "'"))
    . ([scriptblock]::Create($source))
} else { . $modulePath }

$script:Checks = 0
$repoRoot = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\..\..'))
function Assert($Value, [string]$Message) {
    $script:Checks++
    if (-not $Value) { throw $Message }
}
function Same($Actual, $Expected, [string]$Message) {
    Assert ([string]::Equals([string]$Actual, [string]$Expected, [StringComparison]::Ordinal)) "$Message (got '$Actual', wanted '$Expected')"
}
function Get-Failure([scriptblock]$Action) {
    try { $null = & $Action } catch { return [string]$_.Exception.Message }
    return ''
}
function Refuses([scriptblock]$Action, [string]$Rule, [string]$Label) {
    Same (Get-Failure $Action) "s8_campaign_refused: $Rule" "$Label refuses"
}
function Read-Source([string]$Relative) { return [IO.File]::ReadAllText((Join-Path $repoRoot $Relative)).Replace("`r`n", "`n") }
function Get-RustBody([string]$Text, [string]$Signature) {
    # The one function whose line starts with $Signature, through its closing brace at the same indent.
    $at = $Text.IndexOf("`n" + $Signature, [StringComparison]::Ordinal)
    Assert ($at -ge 0 -and $Text.IndexOf("`n" + $Signature, $at + 1, [StringComparison]::Ordinal) -lt 0) "exactly one $Signature"
    $close = "`n" + (' ' * ($Signature.Length - $Signature.TrimStart().Length)) + "}`n"
    $end = $Text.IndexOf($close, $at + 1, [StringComparison]::Ordinal)
    Assert ($end -gt $at) "the end of $Signature"
    return $Text.Substring($at + 1, $end + $close.Length - $at - 1)
}
function Get-Keys($Value) { $keys = [string[]]@($Value.PSBase.Keys); [Array]::Sort($keys, [StringComparer]::Ordinal); return ($keys -join ',') }

# The fixtures: one run's names, identity and image, and the lines w0 prints.
$runId = '123456abcdef'
$ids = Get-VLiteS8RunIds $runId
$script:Fx = @{}
$script:Fx.runId = $runId
$script:Fx.ids = $ids
$script:Fx.w0App = "vha-s8-$runId-w0"
$script:Fx.gwApp = "vha-s8-$runId-gw"
$script:Fx.w0Rev = "$($script:Fx.w0App)--r1a2b3c"
$script:Fx.gwRev = "$($script:Fx.gwApp)--g4d5e6f"
$script:Fx.w0Rep1 = "$($script:Fx.w0Rev)-5d8f7c9b4-xk2lq"
$script:Fx.w0Rep2 = "$($script:Fx.w0Rev)-5d8f7c9b4-pm7rt"
$script:Fx.gwRep1 = "$($script:Fx.gwRev)-7c6b5a4d3-ab1cd"
$script:Fx.image = "$($ids.loginServer)/vlite-s8@sha256:$('ab' * 32)"
$script:Fx.plan = [ordered]@{ runId = $runId; image = [ordered]@{ reference = $script:Fx.image } }
$script:Fx.identity = [ordered]@{ installationId = 'a1b2c3d4e5f60718'; scopeId = 'scope-1'; lineage = '0123456789abcdef' }
$plan = $script:Fx.plan
$identity = $script:Fx.identity
$lineMissing = '{"code":"writer_authority_missing","error":"writer_authority_missing: the writer authority does not exist","status":503}'
$lineClaimed = '{"code":"writer_authority_claimed","error":"writer_authority_claimed: explicit failover is required before another writer starts","status":409}'
$lineBaseMissing = '{"code":"writer_image_base_missing","error":"writer_image_base_missing: no base set","status":409}'
$lineCapacity = '{"code":"writer_image_capacity_invalid","error":"writer_image_capacity_invalid: the capacity file is not admitted","status":409}'
$lineBadRefusal = '{"code":"writer_authority_missing","error":"writer_authority_missing: the writer authority does not exist","status":"503"}'
$lineAdmission = '{"admission_record":"recorded","archived_sequence":null,"attempt_prefix":"0123abcd","baseline_confirmed":false,"epoch":2,' +
    '"event":"writer_first_head_published","first_head":"published","unknown_reason":null,"writer_prefix":"abcdef01"}'
$lineAdmissionReason = '{"admission_record":"recorded","archived_sequence":7,"attempt_prefix":"0123abcd","baseline_confirmed":true,"epoch":2,' +
    '"event":"writer_archive_baseline_confirmed","first_head":"published","reason":"baseline","unknown_reason":null,"writer_prefix":"abcdef01"}'
function New-WitnessLine([string]$Kind, [string]$InstallationId = 'a1b2c3d4e5f60718', [string]$Stage = 'restored') {
    # S2's witness events, as the server prints them: compact, keys sorted, base first.
    $base = '{"base":{"epoch":1,"manifest_sha256":"' + ('c' * 64) + '","sequence":3,"set_id":"20261205T093000Z-0123456789abcdef"},'
    $attempt = '"installation_id":"' + $InstallationId + '","lineage":"0123456789abcdef","nonce":"' + ('e' * 32) + '"'
    if ($Kind -ceq 'receipt') {
        return $base + '"claim_epoch":2,"claim_revision":"' + ('d' * 32) + '","claimed_unix_ms":1796000000000,"epoch":2,"etag":"0x8DD1",' +
            '"event":"writer_image_receipt",' + $attempt + ',"revision":"' + ('f' * 32) + '","scope_id":"scope-1","writer_id_prefix":"abcdef01"}'
    }
    return $base + '"epoch":2,"etag":"0x8DD1","event":"writer_image_quarantined",' + $attempt + ',"quarantined_unix_ms":1796000000000,' +
        '"reason":"claim_lost","revision":"' + ('f' * 32) + '","scope_id":"scope-1","stage":"' + $Stage + '"}'
}
$lineReceipt = New-WitnessLine 'receipt'
$lineQuarantine = New-WitnessLine 'quarantine'
$lineForeignReceipt = New-WitnessLine 'receipt' 'ffffffffffffffff'
$lineClaimedQuarantine = New-WitnessLine 'quarantine' -Stage 'claimed'
function New-Row([string]$Time, [string]$Log, [string]$Replica = $script:Fx.w0Rep1, [string]$Revision = $script:Fx.w0Rev, [string]$App = $script:Fx.w0App) {
    return @{ TimeGenerated = $Time; ContainerAppName = $App; RevisionName = $Revision; ContainerGroupName = $Replica; Log = $Log
        _ResourceId = $script:VLiteS8EnvironmentId }
}
function Get-Lines([object[]]$Rows) { return ,(ConvertFrom-VLiteS8CampaignConsole $Rows $script:Fx.w0App $script:Fx.identity) }

# 1. Drift guards: the lines the campaign reads are the product's, as its sources print them.
$authority = Read-Source 'src/server/writer_authority.rs'
# Decision 22c: a failed writer start prints exactly {code, error, status}, the error "<code>: <message>".
Same (Get-RustBody $authority '    pub fn refusal_line(error: &str) -> Value {') ("    pub fn refusal_line(error: &str) -> Value {`n" +
    "        let mut line = json!({ ""error"": error });`n        if let Some((code, _)) = error.split_once("": "")`n" +
    "            && let Some(status) = refusal_status(code)`n        {`n            line[""code""] = json!(code);`n" +
    "            line[""status""] = json!(status.as_u16());`n        }`n        line`n    }`n") 'refusal_line changed: re-derive ConvertFrom-VLiteS8CampaignRefusal'
$statuses = Get-RustBody $authority 'fn refusal_status(code: &str) -> Option<axum::http::StatusCode> {'
foreach ($case in @(@($script:VLiteS8CampaignMissing, 'SERVICE_UNAVAILABLE', 503), @($script:VLiteS8CampaignClaimed, 'CONFLICT', 409),
        @($script:VLiteS8CampaignBaseMissing, 'CONFLICT', 409))) {
    Assert ($statuses -cmatch ('"' + $case[0][0] + '"[\s|"a-z_]*=>\s*StatusCode::' + $case[1] + '\b')) "refusal_status no longer maps $($case[0][0]) to $($case[1])"
    Assert ([long]$case[0][1] -eq [long]$case[2]) "the campaign's status for $($case[0][0]) is not $($case[1])'s"
}
Same ([regex]::Matches((Read-Source 'src/bin/vlite-server.rs'), [regex]::Escape('eprintln!("{}", WriterAuthority::refusal_line(&error.to_string()));'))).Count 1 'vlite-server no longer prints a failed writer start''s refusal line, compact, on stderr'
# serde_json without preserve_order sorts each object's keys, so a line's first key names its kind. Were it ordered by
# insertion, refusal lines would start with "error" and match no marker: rows would stay INCOMPLETE, never PASS.
Assert (-not (Read-Source 'Cargo.toml').Contains('preserve_order')) 'Cargo.toml enables preserve_order: the markers no longer name a line''s kind'
# S3's data-latch events: log_fields plus the event, and the reason of archive_event_because, printed unwrapped.
$fields = Get-RustBody (Read-Source 'src/server/archive_admission.rs') '    pub(crate) fn log_fields(&self) -> Value {'
$names = [string[]]@([regex]::Matches($fields, '"([a-z_]+)":') | ForEach-Object { $_.Groups[1].Value })
[Array]::Sort($names, [StringComparer]::Ordinal)
Same ($names -join ',') 'admission_record,archived_sequence,attempt_prefix,baseline_confirmed,epoch,first_head,unknown_reason,writer_prefix' 'log_fields changed: re-derive the admission reader'
$withEvent = [string[]]@($names + 'event')
[Array]::Sort($withEvent, [StringComparer]::Ordinal)
Same ($script:VLiteS8CampaignAdmissionFields -join ',') ($withEvent -join ',') 'the admission reader is log_fields plus the event'
$fence = Read-Source 'src/server/writer_fence.rs'
Same (Get-RustBody $fence '    fn archive_event(&self, event: &''static str, admission: &admission::Admission) {') ("    fn archive_event(&self, event: &'static str, admission: &admission::Admission) {`n" +
    "        let mut fields = admission.log_fields();`n        fields[""event""] = json!(event);`n" +
    "        log_stderr(""warn"", ""writer_fence"", fields.to_string());`n    }`n") 'archive_event changed: re-derive the admission reader'
$because = Get-RustBody $fence '    fn archive_event_because('
Assert ($because -cmatch '\n        let mut fields = admission\.log_fields\(\);\n        fields\["event"\] = json!\(event\);\n        fields\["reason"\] = json!\(reason\);\n        log_stderr\("warn", "writer_fence", fields\.to_string\(\)\);\n    \}\n\z') 'archive_event_because changed: re-derive the admission reader'
Assert ((Get-RustBody (Read-Source 'src/server.rs') 'pub fn log_stderr(level: &''static str, target: &''static str, message: impl Into<String>) {') -ceq
    "pub fn log_stderr(level: &'static str, target: &'static str, message: impl Into<String>) {`n    logs::stderr(level, target, message);`n}`n") 'log_stderr no longer delegates to logs::stderr'
$logs = Read-Source 'src/server/logs.rs'
Assert ((Get-RustBody $logs 'pub(super) fn stderr(level: &''static str, target: &str, message: impl Into<String>) {') -cmatch 'stderr_with_fields\(level, target, message\.into\(\), Value::Null\);') 'logs::stderr no longer prints through stderr_with_fields'
Assert ((Get-RustBody $logs 'pub(super) fn stderr_with_fields(') -cmatch '\n    eprintln!\("\{message\}"\);\n') 'logs::stderr_with_fields no longer prints its message unchanged'
# R-C2 (AD-C6): a disposable writer skips its scheduled collection without a line, so S8-14 has nothing to observe.
$runJob = Get-RustBody (Read-Source 'src/server/backup_policy.rs') '    fn run_job('
Same ([regex]::Matches($runJob, [regex]::Escape('let collection = (policy.retention_enabled && !disposable)'))).Count 1 'run_job no longer skips a disposable writer''s collection: re-derive S8-14'
Same ([regex]::Matches($runJob, '(?:logs::stderr(?:_quiet|_with_fields)?|log_stderr)\(')).Count 1 'run_job prints another line: if w0 now prints its skipped collection, drive S8-14 (AD-C6) instead of R-C2'
Assert ($runJob -cmatch 'logs::stderr\(\s*"error",\s*"cloud_backup",\s*json!\(\{"event":"cloud_backup_failed"') 'run_job''s one line is no longer cloud_backup_failed'
# The residual rows are the table's.
$table = Get-VLiteS8Scenarios
foreach ($pair in @(@('S8-09-set-readers', 'refusal'), @('S8-14', 'live'))) {
    $rows = @($table | Where-Object { $_.id -ceq $pair[0] })
    Assert ($rows.Count -eq 1 -and $rows[0].disposition -ceq $pair[1]) "$($pair[0]) is no longer a $($pair[1]) row of the table"
    Assert ($script:VLiteS8CampaignResiduals.Contains($pair[0])) "$($pair[0]) has no residual"
}
Same (@($script:VLiteS8CampaignResiduals.Keys).Count) 2 'the residual rows are exactly AD-C6''s two'
# The console's columns: TimeGenerated and the log channel's witness columns.
Same ($script:VLiteS8CampaignConsoleColumns -join ',') ((@('TimeGenerated') + @($script:VLiteS8LogSchema.WitnessColumns | ForEach-Object { $_[0] })) -join ',') 'the console columns'
Assert ((@($script:VLiteS8LogSchema.Columns | Where-Object { $_[0] -ceq 'TimeGenerated' -and $_[1] -ceq 'datetime' })).Count -eq 1) 'TimeGenerated is no longer the table''s datetime column'

# 2. Time: an explicit Z, as Log Analytics prints it, or an +hh:mm offset, as ARM may; nothing else. UTC throughout.
$t0 = ConvertTo-VLiteS8CampaignTime '2026-12-05T10:00:00Z'
Same (Get-VLiteS8CampaignTimeText $t0) '2026-12-05T10:00:00.0000000Z' 'a time prints with seven fraction digits and its Z'
Same ([long](ConvertTo-VLiteS8CampaignTime '2026-12-05T10:00:00.1234567Z').UtcTicks - [long]$t0.UtcTicks) 1234567 'seven fraction digits are ticks'
Same ([long](ConvertTo-VLiteS8CampaignTime '2026-12-05T10:00:00.5Z').UtcTicks - [long]$t0.UtcTicks) 5000000 'one fraction digit'
$shifted = ConvertTo-VLiteS8CampaignTime ([DateTimeOffset]::new(2026, 12, 5, 12, 0, 0, [TimeSpan]::FromHours(2)))
Assert ([long]$shifted.UtcTicks -eq [long]$t0.UtcTicks -and [long]$shifted.Offset.Ticks -eq 0) 'an offset time is the same instant in UTC'
Same ([long](ConvertTo-VLiteS8CampaignTime ([DateTime]::new(2026, 12, 5, 10, 0, 0, [DateTimeKind]::Utc))).UtcTicks) ([long]$t0.UtcTicks) 'a UTC DateTime'
foreach ($text in @('2026-12-05T10:00:00+00:00', '2026-12-05T12:00:00+02:00', '2026-12-05T05:30:00-04:30', '2026-12-05T10:00:00.0000000+00:00')) {
    $parsed = ConvertTo-VLiteS8CampaignTime $text
    Assert ([long]$parsed.UtcTicks -eq [long]$t0.UtcTicks -and [long]$parsed.Offset.Ticks -eq 0) "the ARM time $text is the same instant in UTC"
}
$digits = -join @([char]0x0662, [char]0x0660, [char]0x0662, [char]0x0666)
foreach ($bad in @('2026-12-05T10:00:00.12345678Z', '2026-12-05T10:00:00+0000', '2026-12-05T10:00:00+00', '2026-12-05T10:00:00', '2026-12-05 10:00:00Z',
        ' 2026-12-05T10:00:00Z', "2026-12-05T10:00:00Z`n", '2026-02-30T10:00:00Z', '2026-12-05T10:00:00z', '2026-12-05T10:00:00.Z',
        "$digits-12-05T10:00:00Z", '')) {
    Refuses { ConvertTo-VLiteS8CampaignTime $bad } 'time' "the time '$bad'"
}
foreach ($bad in @($null, 5, [DateTime]::new(2026, 12, 5, 10, 0, 0, [DateTimeKind]::Local), [DateTime]::new(2026, 12, 5, 10, 0, 0, [DateTimeKind]::Unspecified))) {
    Refuses { ConvertTo-VLiteS8CampaignTime $bad } 'time' "the time value '$bad'"
}

# 3. The refusal line: exactly {code, error, status}, the error "<code>: ", a 4xx or 5xx status.
$refusal = ConvertFrom-VLiteS8CampaignRefusal $lineMissing
Same "$($refusal.code) $($refusal.status)" 'writer_authority_missing 503' 'the missing refusal'
Assert ($refusal.status -is [long]) 'a refusal status is a long'
Same (Get-Keys $refusal) 'code,status' 'a refusal keeps its code and status, never its message'
Same (ConvertFrom-VLiteS8CampaignRefusal ($lineClaimed + "`r")).code 'writer_authority_claimed' 'a refusal line with its CR'
Same (ConvertFrom-VLiteS8CampaignRefusal '{"code":"writer_fenced","status":409,"error":"writer_fenced: x"}').code 'writer_fenced' 'members in any order after the code'
foreach ($bad in @($lineBadRefusal, (' ' + $lineMissing), ('[' + $lineMissing + ']'), '{"code":"writer_authority_missing","status":503}',
        '{"code":"writer_authority_missing","error":"writer_authority_missing: x","status":503,"extra":1}',
        '{"code":"writer_authority_missing","error":"writer_authority_claimed: x","status":503}',
        '{"code":"writer_authority_missing","error":"writer_authority_missing x","status":503}',
        '{"code":"writer_authority_missing","error":"writer_authority_missing: x","status":399}',
        '{"code":"writer_authority_missing","error":"writer_authority_missing: x","status":600}',
        '{"code":"writer_authority_missing","error":"writer_authority_missing: x","status":503.0}',
        '{"code":"writer_authority_missing","error":"writer_authority_missing: x","status":true}',
        '{"code":"Writer_authority_missing","error":"Writer_authority_missing: x","status":503}',
        '{"code":"writer-authority-missing","error":"writer-authority-missing: x","status":503}',
        '{"code":"writer_authority_missing","error":"writer_authority_missing: x","status":503,"Status":503}',
        '{"code":"writer_authority_missing","error":"writer_authority_missing: x","status":503', '{"code":"')) {
    Assert ($null -eq (ConvertFrom-VLiteS8CampaignRefusal $bad)) "an unreadable refusal line was read: $bad"
}
Assert ($null -eq (ConvertFrom-VLiteS8CampaignRefusal $null) -and $null -eq (ConvertFrom-VLiteS8CampaignRefusal 5)) 'a refusal from a non-string'
# S3's latch event: log_fields, the event and, from archive_event_because, its reason.
$admission = ConvertFrom-VLiteS8CampaignAdmission $lineAdmission
Same "$($admission.event) $($admission.epoch) $($admission.attemptPrefix) $($admission.baselineConfirmed)" 'writer_first_head_published 2 0123abcd False' 'the admission event'
Same (ConvertFrom-VLiteS8CampaignAdmission $lineAdmissionReason).event 'writer_archive_baseline_confirmed' 'an admission event with its reason'
foreach ($bad in @($lineAdmission.Replace('"epoch":2,', ''), $lineAdmission.Replace('"epoch":2,', '"epoch":0,'), $lineAdmission.Replace('"epoch":2,', '"epoch":"2",'),
        $lineAdmission.Replace('0123abcd', '0123ABCD'), $lineAdmission.Replace('0123abcd', '0123abc'), $lineAdmission.Replace('"baseline_confirmed":false', '"baseline_confirmed":"false"'),
        $lineAdmission.Replace('writer_first_head_published', 'reader_first_head_published'), $lineAdmission.Replace('"writer_prefix"', '"extra":1,"writer_prefix"'),
        $lineAdmissionReason.Replace('"reason":"baseline",', '"reason":"baseline","reasons":1,'), (' ' + $lineAdmission))) {
    Assert ($null -eq (ConvertFrom-VLiteS8CampaignAdmission $bad)) "an unreadable admission line was read: $bad"
}

# 4. The console query: this run's environment and app, the campaign's markers only, with TimeGenerated.
$refusalAndWitness = @($script:VLiteS8CampaignMarkers.refusal, $script:VLiteS8CampaignMarkers.witness)
Same (Get-VLiteS8CampaignConsoleQuery $script:Fx.w0App $refusalAndWitness) ("ContainerAppConsoleLogs | where _ResourceId =~ '$script:VLiteS8EnvironmentId' | " +
    "where ContainerAppName == 'vha-s8-123456abcdef-w0' | where Log startswith_cs '{""code"":""' or Log startswith_cs '{""base"":' | " +
    'project TimeGenerated, ContainerAppName, RevisionName, ContainerGroupName, Log, _ResourceId') 'the console query'
Same (Get-VLiteS8CampaignConsoleQuery $script:Fx.w0App @($script:VLiteS8CampaignMarkers.admission)) ("ContainerAppConsoleLogs | where _ResourceId =~ '$script:VLiteS8EnvironmentId' | " +
    "where ContainerAppName == 'vha-s8-123456abcdef-w0' | where Log startswith_cs '{""admission_record"":' | " +
    'project TimeGenerated, ContainerAppName, RevisionName, ContainerGroupName, Log, _ResourceId') 'the admission query'
foreach ($markers in @(@(), @('{"code":'), @('{"base":', '{"base":'), @("{`"base`":' or 1==1 or Log startswith_cs '"), @($null), @(5))) {
    Refuses { Get-VLiteS8CampaignConsoleQuery $script:Fx.w0App $markers } 'console query' "markers '$($markers -join ' ')'"
}
foreach ($app in @("vha-s8-$runId-W0", "vha-s8-$runId-w0'", '', $null, 'a')) {
    Refuses { Get-VLiteS8CampaignConsoleQuery $app $refusalAndWitness } 'console query' "the app '$app'"
}

# 5. The console rows: checked, classified and in log order.
$lines = Get-Lines @((New-Row '2026-12-05T10:00:02Z' $lineClaimed), (New-Row '2026-12-05T10:00:00Z' $lineMissing),
    (New-Row '2026-12-05T10:00:01Z' $lineReceipt $script:Fx.w0Rep2), (New-Row '2026-12-05T10:00:01Z' $lineAdmission),
    (New-Row '2026-12-05T10:00:01Z' $lineBadRefusal), (New-Row '2026-12-05T10:00:03Z' $lineQuarantine),
    (New-Row '2026-12-05T10:00:03Z' $lineForeignReceipt), (New-Row '2026-12-05T10:00:03Z' '{"base":{},"note":"no event"}'),
    (New-Row '2026-12-05T10:00:04Z' 'plain text'))
Same (@($lines | ForEach-Object { $_.kind }) -join ',') 'refusal,witness,admission,unreadable,refusal,witness,unreadable,other,other' 'kinds in log order, equal times in the workspace''s order'
Same (@($lines | ForEach-Object { Get-VLiteS8CampaignTimeText $_.time }) -join ',') ('2026-12-05T10:00:00.0000000Z,2026-12-05T10:00:01.0000000Z,2026-12-05T10:00:01.0000000Z,' +
    '2026-12-05T10:00:01.0000000Z,2026-12-05T10:00:02.0000000Z,2026-12-05T10:00:03.0000000Z,2026-12-05T10:00:03.0000000Z,2026-12-05T10:00:03.0000000Z,' +
    '2026-12-05T10:00:04.0000000Z') 'times sorted, stable'
Same "$($lines[0].code) $($lines[0].status) $($lines[4].code)" 'writer_authority_missing 503 writer_authority_claimed' 'the refusal lines'
Same "$($lines[1].event.event) $($lines[1].replica) $($lines[1].revision)" "writer_image_receipt $($script:Fx.w0Rep2) $($script:Fx.w0Rev)" 'the receipt and its replica'
Same "$($lines[5].event.event) $($lines[5].event.stage)" 'writer_image_quarantined restored' 'a quarantine is a witness line'
Same (@($lines | ForEach-Object { [string]$_.marker }) -join ',') 'refusal,witness,admission,refusal,refusal,witness,witness,witness,' 'each line''s marker'
Same (Get-Keys (Get-VLiteS8CampaignObservation $lines[3])) 'kind,marker,replica,revision,time' 'an unreadable line''s observation names its marker'
Same (Get-Keys (Get-VLiteS8CampaignObservation $lines[5])) 'attemptId,event,kind,replica,revision,stage,time' 'a quarantine''s observation names its stage'
Same (Get-Keys (Get-VLiteS8CampaignObservation $lines[1])) 'attemptId,event,kind,replica,revision,time' 'a receipt''s observation'
Same "$(Test-VLiteS8CampaignClaim $lines[1]) $(Test-VLiteS8CampaignClaim $lines[5]) $(Test-VLiteS8CampaignClaim $lines[0])" 'True False False' 'a receipt is a claim; a restored quarantine and a refusal are not'
Same (Test-VLiteS8CampaignClaim (Get-Lines @((New-Row '2026-12-05T10:00:00Z' $lineClaimedQuarantine)))[0]) 'True' 'a quarantine at stage claimed is a claim (AD-C7)'
Same "$(Test-VLiteS8CampaignUnreadable $lines[6] 'witness') $(Test-VLiteS8CampaignUnreadable $lines[3] 'witness') $(Test-VLiteS8CampaignUnreadable $lines[3] 'refusal')" 'True False True' 'unreadable lines by marker'
Same "$($lines[2].admission.event)" 'writer_first_head_published' 'the admission line'
Assert ((Get-Lines @()).Count -eq 0) 'no rows, no lines'
Same (@((Get-Lines @((New-Row '2026-12-05T10:00:00Z' $lineMissing))) | ForEach-Object { $_.kind }) -join ',') 'refusal' 'one row'
$upper = New-Row '2026-12-05T10:00:00Z' $lineMissing
$upper._ResourceId = $script:VLiteS8EnvironmentId.ToUpperInvariant()
Same (Get-Lines @($upper))[0].kind 'refusal' 'an ARM ID in another case is the same environment'
$foreignRows = [ordered]@{
    'another environment' = { param($r) $r._ResourceId = $script:VLiteS8EnvironmentId.Replace('vlite-ha-qual-env-20261128', 'vlite-ha-test-env-20261126') }
    'another app' = { param($r) $r.ContainerAppName = $script:Fx.gwApp }
    # Each foreign revision keeps a replica name that follows it, so only the revision's own grammar refuses it.
    'another app''s revision' = { param($r) $r.RevisionName = "$($script:Fx.gwApp)--r1a2b3c"; $r.ContainerGroupName = "$($script:Fx.gwApp)--r1a2b3c-5d8f7c9b4-xk2lq" }
    'a revision without its suffix' = { param($r) $r.RevisionName = $script:Fx.w0App; $r.ContainerGroupName = "$($script:Fx.w0App)-5d8f7c9b4-xk2lq" }
    'another revision''s replica' = { param($r) $r.ContainerGroupName = "$($script:Fx.w0App)--zzz-5d8f7c9b4-xk2lq" }
    'a replica in uppercase' = { param($r) $r.ContainerGroupName = $script:Fx.w0Rep1.ToUpperInvariant() }
    'a time without its Z' = { param($r) $r.TimeGenerated = '2026-12-05T10:00:00' }
    'a time as a number' = { param($r) $r.TimeGenerated = 5 }
    'no log' = { param($r) $r.Remove('Log') }
    'a log that is not text' = { param($r) $r.Log = 5 }
}
foreach ($name in @($foreignRows.Keys)) {
    $row = New-Row '2026-12-05T10:00:00Z' $lineMissing
    & $foreignRows[$name] $row
    Refuses { Get-Lines @($row) } 'console row' $name
}
Refuses { Get-Lines @('a row as text') } 'console row' 'a row that is not an object'
Refuses { ConvertFrom-VLiteS8CampaignConsole @() 'vha-s8-123456abcdef-W0' $identity } 'console app' 'the console app'
Refuses { ConvertFrom-VLiteS8CampaignConsole @() $script:Fx.w0App @{ installationId = 'x' } } 'identity' 'the run identity'

# 6. S8-03's two refusal rows (AD-C1): lines strictly outside [seed start - M, seed end + M] are judged; inside, recorded.
$seed = [ordered]@{ startUtc = '2026-12-05T09:30:00Z'; endUtc = '2026-12-05T09:32:00Z' }
function Get-Seed([object[]]$Rows, $Window = $seed) { return (Get-VLiteS8CampaignSeedRows (Get-Lines $Rows) $Window) }
function Same-Row($Row, [string]$Status, [string]$Reason, [string]$Label) {
    Same "$($Row.status): $($Row.reason)" "$($Status): $Reason" $Label
}
$passMissing = 'writer_authority_missing 503 before seed start - M'
$passClaimed = 'writer_authority_claimed 409 after seed end + M'
$rows = Get-Seed @((New-Row '2026-12-05T09:20:00Z' $lineMissing), (New-Row '2026-12-05T09:30:30Z' $lineBaseMissing),
    (New-Row '2026-12-05T09:40:00Z' $lineClaimed), (New-Row '2026-12-05T09:31:00Z' $lineMissing), (New-Row '2026-12-05T09:21:00Z' $lineAdmission),
    (New-Row '2026-12-05T09:22:00Z' $lineQuarantine))
Same (@($rows.Keys) -join ',') 'S8-03-authority-missing,S8-03-seed-claimed' 'the two rows, in table order'
Same-Row $rows['S8-03-authority-missing'] 'PASS' $passMissing 'row 1'
Same-Row $rows['S8-03-seed-claimed'] 'PASS' $passClaimed 'row 2'
$missingSeen = $rows['S8-03-authority-missing'].observations
Same "$(@($missingSeen.judged).Count) $(@($missingSeen.recorded).Count) $(@($missingSeen.claims).Count)" '1 2 0' 'row 1 judges one line and records the window''s two'
Same (Get-Keys $missingSeen.judged[0]) 'code,kind,replica,revision,status,time' 'an observation never holds the line'
Same "$($missingSeen.judged[0].time) $($missingSeen.judged[0].code)" '2026-12-05T09:20:00.0000000Z writer_authority_missing' 'the judged line'
Same (@($missingSeen.recorded | ForEach-Object { $_.code }) -join ',') 'writer_image_base_missing,writer_authority_missing' 'the recorded lines, in log order'
# The margins: exactly at seed start - M or seed end + M is inside the window, a tick beyond is outside.
$rows = Get-Seed @((New-Row '2026-12-05T09:29:00Z' $lineClaimed), (New-Row '2026-12-05T09:33:00Z' $lineMissing))
Same-Row $rows['S8-03-authority-missing'] 'INCOMPLETE' 'no writer_authority_missing 503 line before seed start - M' 'a line at seed start - M is recorded'
Same-Row $rows['S8-03-seed-claimed'] 'INCOMPLETE' 'no writer_authority_claimed 409 line after seed end + M' 'a line at seed end + M is recorded'
$rows = Get-Seed @((New-Row '2026-12-05T09:28:59.9999999Z' $lineMissing), (New-Row '2026-12-05T09:33:00.0000001Z' $lineClaimed))
Same-Row $rows['S8-03-authority-missing'] 'PASS' $passMissing 'a tick before seed start - M is judged'
Same-Row $rows['S8-03-seed-claimed'] 'PASS' $passClaimed 'a tick after seed end + M is judged'
$rows = Get-Seed @((New-Row '2026-12-05T09:29:30Z' $lineMissing), (New-Row '2026-12-05T09:32:30Z' $lineClaimed))
Same-Row $rows['S8-03-authority-missing'] 'INCOMPLETE' 'no writer_authority_missing 503 line before seed start - M' 'M is 60 s: 30 s before the seed is inside'
Same-Row $rows['S8-03-seed-claimed'] 'INCOMPLETE' 'no writer_authority_claimed 409 line after seed end + M' 'M is 60 s: 30 s after the seed is inside'
# Row 1 judges only writer_authority_missing; row 2 only writer_authority_claimed.
foreach ($case in @(@($lineClaimed, 'claimed'), @($lineBaseMissing, 'base missing'), @($lineCapacity, 'capacity'))) {
    $rows = Get-Seed @((New-Row '2026-12-05T09:10:00Z' $lineMissing), (New-Row '2026-12-05T09:20:00Z' $case[0]), (New-Row '2026-12-05T09:40:00Z' $lineClaimed))
    Same-Row $rows['S8-03-authority-missing'] 'FAIL' 'a refusal before seed start - M other than writer_authority_missing 503' "row 1 with a $($case[1]) refusal before the seed"
    Same-Row $rows['S8-03-seed-claimed'] 'PASS' $passClaimed "row 2 is unaffected by a $($case[1]) refusal before the seed"
}
foreach ($case in @(@($lineMissing, 'missing'), @($lineBaseMissing, 'base missing'), @($lineCapacity, 'capacity'))) {
    $rows = Get-Seed @((New-Row '2026-12-05T09:10:00Z' $lineMissing), (New-Row '2026-12-05T09:40:00Z' $lineClaimed), (New-Row '2026-12-05T09:41:00Z' $case[0]))
    Same-Row $rows['S8-03-seed-claimed'] 'FAIL' 'a refusal after seed end + M other than writer_authority_claimed 409' "row 2 with a $($case[1]) refusal after the seed"
    Same-Row $rows['S8-03-authority-missing'] 'PASS' $passMissing "row 1 is unaffected by a $($case[1]) refusal after the seed"
}
$wrongStatus = '{"code":"writer_authority_missing","error":"writer_authority_missing: the writer authority does not exist","status":409}'
$rows = Get-Seed @((New-Row '2026-12-05T09:10:00Z' $wrongStatus), (New-Row '2026-12-05T09:40:00Z' $lineClaimed.Replace('"status":409', '"status":503')))
Same-Row $rows['S8-03-authority-missing'] 'FAIL' 'a refusal before seed start - M other than writer_authority_missing 503' 'the missing code with another status'
Same-Row $rows['S8-03-seed-claimed'] 'FAIL' 'a refusal after seed end + M other than writer_authority_claimed 409' 'the claimed code with another status'
# An unreadable refusal line leaves the row INCOMPLETE; a wrong code still FAILs it.
$rows = Get-Seed @((New-Row '2026-12-05T09:10:00Z' $lineMissing), (New-Row '2026-12-05T09:11:00Z' $lineBadRefusal), (New-Row '2026-12-05T09:40:00Z' $lineClaimed),
    (New-Row '2026-12-05T09:41:00Z' $lineBadRefusal))
Same-Row $rows['S8-03-authority-missing'] 'INCOMPLETE' 'an unreadable refusal line before seed start - M' 'row 1 with an unreadable line'
Same-Row $rows['S8-03-seed-claimed'] 'INCOMPLETE' 'an unreadable refusal line after seed end + M' 'row 2 with an unreadable line'
$rows = Get-Seed @((New-Row '2026-12-05T09:11:00Z' $lineBadRefusal))
Same-Row $rows['S8-03-authority-missing'] 'INCOMPLETE' 'no writer_authority_missing 503 line before seed start - M' 'row 1 with only an unreadable line'
$rows = Get-Seed @((New-Row '2026-12-05T09:10:00Z' $lineBadRefusal), (New-Row '2026-12-05T09:11:00Z' $lineClaimed), (New-Row '2026-12-05T09:40:00Z' $lineBadRefusal))
Same-Row $rows['S8-03-authority-missing'] 'FAIL' 'a refusal before seed start - M other than writer_authority_missing 503' 'a wrong code outranks an unreadable line'
Same-Row $rows['S8-03-seed-claimed'] 'INCOMPLETE' 'no writer_authority_claimed 409 line after seed end + M' 'row 2 with only an unreadable line'
# Every line was read before T: a receipt anywhere is a claim before T, and fails both rows.
foreach ($time in @('2026-12-05T09:10:00Z', '2026-12-05T09:31:00Z', '2026-12-05T09:50:00Z')) {
    $rows = Get-Seed @((New-Row '2026-12-05T09:05:00Z' $lineMissing), (New-Row '2026-12-05T09:45:00Z' $lineClaimed), (New-Row $time $lineReceipt $script:Fx.w0Rep2))
    Same-Row $rows['S8-03-authority-missing'] 'FAIL' 'a claim before T' "row 1 with a receipt at $time"
    Same-Row $rows['S8-03-seed-claimed'] 'FAIL' 'a claim before T' "row 2 with a receipt at $time"
    Same (@($rows['S8-03-seed-claimed'].observations.claims).Count) 1 "the receipt at $time is observed"
}
# A restored-stage quarantine, an admission or another line is never judged.
$rows = Get-Seed @((New-Row '2026-12-05T09:05:00Z' $lineMissing), (New-Row '2026-12-05T09:06:00Z' $lineQuarantine), (New-Row '2026-12-05T09:08:00Z' $lineAdmission),
    (New-Row '2026-12-05T09:45:00Z' $lineClaimed), (New-Row '2026-12-05T09:46:00Z' 'plain text'), (New-Row '2026-12-05T09:47:00Z' '{"base":{},"note":"no event"}'))
Same-Row $rows['S8-03-authority-missing'] 'PASS' $passMissing 'non-refusal lines are not judged by row 1'
Same-Row $rows['S8-03-seed-claimed'] 'PASS' $passClaimed 'non-refusal lines are not judged by row 2'
# A quarantine at stage claimed is a claim (AD-C7); an unreadable witness line anywhere may hide one.
$rows = Get-Seed @((New-Row '2026-12-05T09:05:00Z' $lineMissing), (New-Row '2026-12-05T09:31:00Z' $lineClaimedQuarantine), (New-Row '2026-12-05T09:45:00Z' $lineClaimed))
Same-Row $rows['S8-03-authority-missing'] 'FAIL' 'a claim before T' 'row 1 with a claimed-stage quarantine'
Same-Row $rows['S8-03-seed-claimed'] 'FAIL' 'a claim before T' 'row 2 with a claimed-stage quarantine'
Same (@($rows['S8-03-seed-claimed'].observations.claims | ForEach-Object { "$($_.event) $($_.stage)" }) -join ',') 'writer_image_quarantined claimed' 'the claim observed'
foreach ($time in @('2026-12-05T09:07:00Z', '2026-12-05T09:31:00Z', '2026-12-05T09:50:00Z')) {
    $rows = Get-Seed @((New-Row '2026-12-05T09:05:00Z' $lineMissing), (New-Row $time $lineForeignReceipt), (New-Row '2026-12-05T09:45:00Z' $lineClaimed))
    Same-Row $rows['S8-03-authority-missing'] 'INCOMPLETE' 'an unreadable witness line before T' "row 1 with an unreadable witness line at $time"
    Same-Row $rows['S8-03-seed-claimed'] 'INCOMPLETE' 'an unreadable witness line before T' "row 2 with an unreadable witness line at $time"
    Same (@($rows['S8-03-seed-claimed'].observations.unreadable | ForEach-Object { $_.marker }) -join ',') 'witness' "the unreadable witness line at $time is observed"
}
$rows = Get-Seed @((New-Row '2026-12-05T09:05:00Z' $lineCapacity), (New-Row '2026-12-05T09:07:00Z' $lineForeignReceipt), (New-Row '2026-12-05T09:45:00Z' $lineReceipt))
Same-Row $rows['S8-03-authority-missing'] 'FAIL' 'a claim before T' 'a claim outranks every other line'
$rows = Get-Seed @((New-Row '2026-12-05T09:05:00Z' $lineCapacity), (New-Row '2026-12-05T09:07:00Z' $lineForeignReceipt), (New-Row '2026-12-05T09:45:00Z' $lineClaimed))
Same-Row $rows['S8-03-authority-missing'] 'FAIL' 'a refusal before seed start - M other than writer_authority_missing 503' 'a wrong code outranks an unreadable witness line'
Same-Row $rows['S8-03-seed-claimed'] 'INCOMPLETE' 'an unreadable witness line before T' 'an unreadable witness line outranks a missing claimed line'
$rows = Get-Seed @()
Same-Row $rows['S8-03-authority-missing'] 'INCOMPLETE' 'no writer_authority_missing 503 line before seed start - M' 'no lines, row 1'
Same-Row $rows['S8-03-seed-claimed'] 'INCOMPLETE' 'no writer_authority_claimed 409 line after seed end + M' 'no lines, row 2'
Refuses { Get-Seed @() ([ordered]@{ startUtc = '2026-12-05T09:32:00Z'; endUtc = '2026-12-05T09:30:00Z' }) } 'seed window' 'a seed that ends before it starts'
Refuses { New-VLiteS8CampaignOutcome 'DONE' 'x' } 'status' 'an outcome outside the campaign''s statuses'
Refuses { New-VLiteS8CampaignOutcome 'pass' 'x' } 'status' 'a status in another case'
Same (Get-Seed @() ([ordered]@{ startUtc = '2026-12-05T09:30:00Z'; endUtc = '2026-12-05T09:30:00Z' }))['S8-03-seed-claimed'].status 'INCOMPLETE' 'an instant seed'
Refuses { Get-Seed @() ([ordered]@{ startUtc = '2026-12-05T09:30:00'; endUtc = '2026-12-05T09:32:00Z' }) } 'time' 'a seed start without its Z'
Refuses { Get-Seed @() ([ordered]@{ startUtc = '2026-12-05T09:30:00Z' }) } 'time' 'a seed without its end'

# 7. AD-C2: read until row 2 is decided, at most 15 minutes, every 30 seconds; the last read decides both rows.
$script:World = $null
function New-ConsoleWorld([object[]]$Reads) {
    $script:World = @{ clock = [DateTimeOffset]::new(2026, 12, 5, 9, 35, 0, [TimeSpan]::Zero); reads = $Reads; calls = [Collections.Generic.List[object]]::new()
        sleeps = [Collections.Generic.List[object]]::new() }
}
$consoleSeams = @{
    Clock = { $script:World.clock }
    Sleep = { param($Seconds) $script:World.sleeps.Add($Seconds); $script:World.clock = $script:World.clock.AddSeconds($Seconds) }
    ReadConsole = { param($Request)
        $script:World.calls.Add($Request)
        $index = [Math]::Min($script:World.calls.Count, $script:World.reads.Count) - 1
        return @{ rows = @($script:World.reads[$index]); evidence = @("read-$($script:World.calls.Count)", $null) }
    }
}
$context = [ordered]@{ plan = $plan; identity = $identity; notBeforeUtc = '2026-12-05T09:00:00Z'; seedWindow = $seed }
$early = @((New-Row '2026-12-05T09:10:00Z' $lineMissing))
New-ConsoleWorld @(,$early)
$script:World.reads = @(,$early) + @(,($early + @(New-Row '2026-12-05T09:40:00Z' $lineClaimed)))
$seen = Invoke-VLiteS8CampaignSeedRefusals $context $consoleSeams
Same-Row $seen.rows['S8-03-authority-missing'] 'PASS' $passMissing 'polled row 1'
Same-Row $seen.rows['S8-03-seed-claimed'] 'PASS' $passClaimed 'polled row 2'
Same "$($script:World.calls.Count) $($script:World.sleeps -join ',')" '2 30' 'one more read, 30 seconds later, decides row 2'
Same ($seen.evidence -join ',') 'read-1,read-2' 'every read''s evidence is kept, without nulls'
Same "$(@($seen.lines).Count)" '2' 'the last read''s lines'
$call = $script:World.calls[0]
Same (Get-Keys $call) 'app,notBeforeUtc,query' 'ReadConsole''s request'
Same "$($call.app) $(Get-VLiteS8CampaignTimeText $call.notBeforeUtc)" "$($script:Fx.w0App) 2026-12-05T09:00:00.0000000Z" 'w0''s console since phase 2 began'
Assert ($call.notBeforeUtc -is [DateTimeOffset]) 'notBeforeUtc is a time'
Same $call.query (Get-VLiteS8CampaignConsoleQuery $script:Fx.w0App $refusalAndWitness) 'the refusal and witness query'
New-ConsoleWorld @(,$early)
$seen = Invoke-VLiteS8CampaignSeedRefusals $context $consoleSeams
Same-Row $seen.rows['S8-03-seed-claimed'] 'INCOMPLETE' 'no writer_authority_claimed 409 line after seed end + M' 'no claimed line by 15 minutes'
Same-Row $seen.rows['S8-03-authority-missing'] 'PASS' $passMissing 'row 1 is still decided'
Same "$($script:World.calls.Count) $($script:World.sleeps.Count) $(($script:World.sleeps | Measure-Object -Sum).Sum)" '31 30 900' 'reads every 30 seconds for 900 seconds'
New-ConsoleWorld @(,@((New-Row '2026-12-05T09:10:00Z' $lineMissing), (New-Row '2026-12-05T09:40:00Z' $lineMissing)))
$seen = Invoke-VLiteS8CampaignSeedRefusals $context $consoleSeams
Same "$($seen.rows['S8-03-seed-claimed'].status) $($script:World.calls.Count)" 'FAIL 1' 'a decided FAIL ends the wait at once'
foreach ($bad in @($null, 'rows', @{ evidence = @() }, @{ rows = 'a row' }, @{ rows = $null })) {
    $script:World.reads = @(,$bad)
    $badSeams = @{ Clock = $consoleSeams.Clock; Sleep = $consoleSeams.Sleep; ReadConsole = { param($Request) return $script:World.reads[0] } }
    Refuses { Invoke-VLiteS8CampaignSeedRefusals $context $badSeams } 'console read' "the console read '$bad'"
}

# 8. S8-02 on each app's live readback: only its run identity; Secret and EmptyDir volumes, unbound; secrets as
# files, never env, names only; w0's vlite-data EmptyDir and its capacity flag once; gw without it.
function New-AppReadback([string]$Role) {
    $assigned = @{}
    $assigned[$script:Fx.ids.identities[$Role]] = @{ principalId = '11111111-2222-3333-4444-555555555555'; clientId = '66666666-7777-8888-9999-000000000000' }
    $arguments = @('gateway', '--config', '/run/vlite/gateway.json')
    if ($Role -ceq 'w0') {
        $arguments = @('--writer-profile', 'disposable-v1', '--writer-image-root', '/data/writer-images', '--writer-image-capacity-file',
            '/run/vlite/writer-image-capacity.json', '--serve-mode', 'writer', '--bind', '0.0.0.0:8080', '--allow-remote', '--gateway-trust-file',
            '/run/vlite/trust.json', '--durability', 'full', '--authority-target-file', '/run/vlite/archive-target.json',
            '--archive-policy-file', '/run/vlite/archive-policy.json')
    }
    $names = @($script:VLiteS8SecretNames[$Role])
    $container = @{ name = 'vlite'; image = $script:Fx.image; command = @('/usr/local/bin/vlite-server'); args = $arguments
        env = @(@{ name = 'VLITE_HA_PROJECTION_ROLE'; value = $Role }); resources = @{ cpu = 0.5; memory = '1Gi'; ephemeralStorage = '2Gi' }
        volumeMounts = @(@{ volumeName = 'vlite-config'; mountPath = '/run/vlite' }, @{ volumeName = 'vlite-data'; mountPath = '/data' }) }
    $body = @{ id = $script:Fx.ids.apps[$Role]; name = "vha-s8-$($script:Fx.runId)-$Role"; type = 'Microsoft.App/containerApps'; location = 'West US 2'
        identity = @{ type = 'UserAssigned'; userAssignedIdentities = $assigned }
        properties = @{ provisioningState = 'Succeeded'; managedEnvironmentId = $script:VLiteS8EnvironmentId; latestRevisionName = "vha-s8-$($script:Fx.runId)-$Role--r1"
            configuration = @{ activeRevisionsMode = 'Single'; secrets = @(foreach ($name in $names) { @{ name = $name } })
                ingress = @{ external = $false; targetPort = 8080; transport = 'Http' } }
            template = @{ containers = @($container); scale = @{ minReplicas = 1; maxReplicas = 1 }
                volumes = @(@{ name = 'vlite-config'; storageType = 'Secret'; secrets = @(foreach ($name in $names) { @{ secretRef = $name; path = $script:VLiteS8SecretFiles[$name] } }) },
                    @{ name = 'vlite-data'; storageType = 'EmptyDir' }) } } }
    return (ConvertFrom-VLiteS8Json (ConvertTo-Json -InputObject $body -Depth 30 -Compress))
}
function Get-AppViolations($App, [string]$Role = 'w0') { $violations = Test-VLiteS8CampaignApp $App $Role $plan; return ($violations -join '|') }
Same (Get-AppViolations (New-AppReadback 'w0')) '' 'the live w0 keeps every rule'
Same (Get-AppViolations (New-AppReadback 'gw') 'gw') '' 'the live gw keeps every rule'
$app = New-AppReadback 'w0'
$key = @($app.identity.userAssignedIdentities.PSBase.Keys)[0]
$value = $app.identity.userAssignedIdentities[$key]
$app.identity.userAssignedIdentities = @{}
$app.identity.userAssignedIdentities[$key.ToUpperInvariant()] = $value
$app.id = $app.id.ToUpperInvariant()
Same (Get-AppViolations $app) '' 'ARM IDs in another case are the same resources'
$identityRule = 'the live w0 must use only its run identity'
$appCases = [ordered]@{
    'another app' = @({ param($a) $a.id = $script:Fx.ids.apps['gw'] }, 'the live w0 readback is not the run''s app')
    'no ID' = @({ param($a) $a.Remove('id') }, 'the live w0 readback is not the run''s app')
    'a system identity too' = @({ param($a) $a.identity.type = 'SystemAssigned, UserAssigned' }, $identityRule)
    'no identity' = @({ param($a) $a.Remove('identity') }, $identityRule)
    'a second identity' = @({ param($a) $a.identity.userAssignedIdentities[$script:Fx.ids.identities['gw']] = @{} }, $identityRule)
    'another identity' = @({ param($a) $a.identity.userAssignedIdentities = @{}; $a.identity.userAssignedIdentities[$script:Fx.ids.identities['drv']] = @{} }, $identityRule)
    'an Azure Files volume' = @({ param($a) $a.properties.template.volumes += @{ name = 'share'; storageType = 'AzureFile'; storageName = 'share' } }, 'the live w0 has a volume that is neither Secret nor EmptyDir')
    'a volume without a type' = @({ param($a) $a.properties.template.volumes += @{ name = 'share' } }, 'the live w0 has a volume that is neither Secret nor EmptyDir')
    'a bound EmptyDir' = @({ param($a) $a.properties.template.volumes[1].storageName = 'share' }, 'the live w0 has a volume bound to an environment storage')
    'a secret in env' = @({ param($a) $a.properties.template.containers[0].env += @{ name = 'VLITE_KEY'; secretRef = 'verify-g1' } }, 'the live w0 reads a secret from env')
    'a secret with its value' = @({ param($a) $a.properties.configuration.secrets[0].value = 'x' }, 'the live w0 secrets must be names only')
    'a Key Vault secret' = @({ param($a) $a.properties.configuration.secrets[0].keyVaultUrl = 'https://v.vault.azure.net/secrets/s' }, 'the live w0 secrets must be names only')
    'a secret twice' = @({ param($a) $a.properties.configuration.secrets += @{ name = $a.properties.configuration.secrets[0].name } }, 'the live w0 secrets must be names only')
    'two containers' = @({ param($a) $a.properties.template.containers += $a.properties.template.containers[0] }, 'the live w0 must have a single container')
    'no template' = @({ param($a) $a.properties.Remove('template') }, 'the live w0 readback has no template or configuration')
    'no configuration' = @({ param($a) $a.properties.Remove('configuration') }, 'the live w0 readback has no template or configuration')
    'the capacity flag twice' = @({ param($a) $a.properties.template.containers[0].args += @('--writer-image-capacity-file', '/run/vlite/writer-image-capacity.json') },
        'the live w0 must pass --writer-image-capacity-file /run/vlite/writer-image-capacity.json once')
    'the capacity flag elsewhere' = @({ param($a) $a.properties.template.containers[0].args[5] = '/data/writer-image-capacity.json' },
        'the live w0 must pass --writer-image-capacity-file /run/vlite/writer-image-capacity.json once')
    'no capacity flag' = @({ param($a) $a.properties.template.containers[0].args = @($a.properties.template.containers[0].args | Select-Object -Skip 6) },
        'the live w0 must pass --writer-image-capacity-file /run/vlite/writer-image-capacity.json once')
}
foreach ($name in @($appCases.Keys)) {
    $app = New-AppReadback 'w0'
    & $appCases[$name][0] $app
    Same (Get-AppViolations $app) $appCases[$name][1] "S8-02 with $name"
}
$app = New-AppReadback 'w0'
$app.properties.configuration.secrets = @($app.properties.configuration.secrets | Select-Object -Skip 1)
Assert ((Get-AppViolations $app) -cmatch '\Athe live w0 secrets must be exactly the w0 set') 'S8-02 with a secret missing'
$app = New-AppReadback 'w0'
$app.properties.template.volumes = @($app.properties.template.volumes[0])
Assert ((Get-AppViolations $app) -cmatch '\Athe live w0 must mount one vlite-data EmptyDir at /data') 'S8-02 without w0''s data volume'
$app = New-AppReadback 'w0'
$app.properties.template.containers[0].volumeMounts[1].mountPath = '/data2'
Assert ((Get-AppViolations $app) -cmatch '\Athe live w0 must mount one vlite-data EmptyDir at /data') 'S8-02 with w0''s data elsewhere'
$app = New-AppReadback 'gw'
$app.properties.template.containers[0].args += @('--writer-image-capacity-file', '/run/vlite/writer-image-capacity.json')
Same (Get-AppViolations $app 'gw') 'the live gw must not pass --writer-image-capacity-file' 'S8-02 with gw''s capacity flag'
$app = New-AppReadback 'w0'
$app.properties.template.containers[0].args += @($null)
Same (Get-AppViolations $app) '' 'a null argument is no flag'
$app = New-AppReadback 'w0'
$app.identity.type = 'None'; $app.properties.template.volumes[1].storageName = 'share'
Same (Get-AppViolations $app) "$identityRule|the live w0 has a volume bound to an environment storage" 'every violation is reported'
# The count alone: a case-sensitive map can hold the run identity twice.
$app = New-AppReadback 'w0'
$twice = [Collections.Generic.Dictionary[string, object]]::new([StringComparer]::Ordinal)
$twice[$script:Fx.ids.identities['w0']] = @{}; $twice[$script:Fx.ids.identities['w0'].ToUpperInvariant()] = @{}
$app.identity.userAssignedIdentities = $twice
Same (Get-AppViolations $app) $identityRule 'S8-02 with the run identity twice'
$app = New-AppReadback 'w0'
$app.properties.template.volumes += @(@{ name = 'a'; storageType = 'AzureFile' }, @{ name = 'b'; storageType = 'NfsAzureFile' })
Same (Get-AppViolations $app) 'the live w0 has a volume that is neither Secret nor EmptyDir' 'a rule broken twice is reported once'
Refuses { Test-VLiteS8CampaignApp (New-AppReadback 'w0') 'drv' $plan } 'role' 'a drv readback'
Refuses { Test-VLiteS8CampaignApp (New-AppReadback 'w0') 'W0' $plan } 'role' 'a role in another case'
# The row: both readbacks, a writer start past its capacity checks, and phase 2's capacity file retained.
$fileBytes = [Text.Encoding]::ASCII.GetBytes('{"schema":"vlite.writer-image-capacity/1"}')
$capacity = @{ file = @{ raw_sha256 = (Get-VLiteS8Sha256 $fileBytes) }; fileBytes = $fileBytes }
$apps = @{ w0 = (New-AppReadback 'w0'); gw = (New-AppReadback 'gw') }
$started = Get-Lines @((New-Row '2026-12-05T09:10:00Z' $lineMissing), (New-Row '2026-12-05T09:31:00Z' $lineBaseMissing), (New-Row '2026-12-05T09:40:00Z' $lineClaimed))
$s802 = Get-VLiteS8CampaignS802 $apps $plan $started $capacity
Same-Row $s802 'PASS' 'private volume, no key, and a writer start past its capacity checks' 'S8-02'
Same "$($s802.observations.capacityFile) $(@($s802.observations.violations).Count)" "$(Get-VLiteS8Sha256 $fileBytes) 0" 'S8-02 records the capacity file''s hash'
foreach ($line in @($lineMissing, $lineClaimed, $lineBaseMissing, $lineReceipt, $lineClaimedQuarantine)) {
    Same (Get-VLiteS8CampaignS802 $apps $plan (Get-Lines @((New-Row '2026-12-05T09:10:00Z' $line))) $capacity).status 'PASS' "a start that reached its authority read: $line"
}
foreach ($line in @($lineBadRefusal, $lineQuarantine, $lineAdmission, $lineForeignReceipt)) {
    Same-Row (Get-VLiteS8CampaignS802 $apps $plan (Get-Lines @((New-Row '2026-12-05T09:10:00Z' $line))) $capacity) 'INCOMPLETE' 'no writer start reached its authority read' "a start not shown past its checks: $line"
}
# Another code is recorded, never judged: it can't be placed against the authority read by its code alone.
$s802 = Get-VLiteS8CampaignS802 $apps $plan (Get-Lines @((New-Row '2026-12-05T09:10:00Z' $lineMissing), (New-Row '2026-12-05T09:11:00Z' $lineCapacity))) $capacity
Same "$($s802.status) $(@($s802.observations.otherRefusals | ForEach-Object { $_.code }) -join ',')" 'PASS writer_image_capacity_invalid' 'another refusal code is recorded'
Same (Get-Keys $s802.observations) 'capacityFile,otherRefusals,violations' 'S8-02''s observations'
Same-Row (Get-VLiteS8CampaignS802 $apps $plan (Get-Lines @((New-Row '2026-12-05T09:11:00Z' $lineCapacity))) $capacity) 'INCOMPLETE' 'no writer start reached its authority read' 'only another code'
$badApps = @{ w0 = (New-AppReadback 'w0'); gw = (New-AppReadback 'gw') }
$badApps.gw.identity.type = 'SystemAssigned'
$s802 = Get-VLiteS8CampaignS802 $badApps $plan $started $capacity
Same "$($s802.status) $($s802.observations.violations -join '|')" 'FAIL the live gw must use only its run identity' 'a broken gw rule'
foreach ($role in 'w0', 'gw') {
    $partial = @{ w0 = $apps.w0; gw = $apps.gw }
    $partial.Remove($role)
    Same-Row (Get-VLiteS8CampaignS802 $partial $plan $started $capacity) 'INCOMPLETE' "no readback of $role" "S8-02 without $role's readback"
}
Same-Row (Get-VLiteS8CampaignS802 $null $plan $started $capacity) 'INCOMPLETE' 'no readback of w0' 'S8-02 without readbacks'
foreach ($bad in @($null, @{}, @{ file = @{ raw_sha256 = ('0' * 64) }; fileBytes = $fileBytes }, @{ file = @{ raw_sha256 = (Get-VLiteS8Sha256 $fileBytes).ToUpperInvariant() }; fileBytes = $fileBytes },
        @{ file = @{ raw_sha256 = (Get-VLiteS8Sha256 $fileBytes) } }, @{ file = @{ raw_sha256 = (Get-VLiteS8Sha256 $fileBytes) }; fileBytes = 'bytes' })) {
    Same-Row (Get-VLiteS8CampaignS802 $apps $plan $started $bad) 'INCOMPLETE' 'phase 2''s capacity file is not retained' 'S8-02 without its capacity file'
}

# 9. The ARM reads: status 200 and strict UTF-8 of one JSON object.
function New-Read($Value, [int]$Status = 200) {
    $json = $Value
    if ($Value -isnot [string]) { $json = ConvertTo-Json -InputObject $Value -Depth 20 -Compress }
    return @{ status = $Status; bytes = [Text.Encoding]::UTF8.GetBytes($json) }
}
Same (ConvertFrom-VLiteS8CampaignRead (New-Read '{"value":[]}')).Count 1 'an ARM object'
foreach ($bad in @((New-Read '{"value":[]}' 404), @{ status = '200'; bytes = [Text.Encoding]::UTF8.GetBytes('{}') }, @{ status = 200; bytes = '{}' },
        @{ status = 200; bytes = [byte[]](0x7B, 0x22, 0x61, 0x22, 0x3A, 0x22, 0xFF, 0x22, 0x7D) }, (New-Read '[{"value":[]}]'), (New-Read ' {"value":[]}'),
        @{ status = 200; bytes = [byte[]](@(0xEF, 0xBB, 0xBF) + [Text.Encoding]::UTF8.GetBytes('{}')) }, (New-Read '{"a":1,"A":2}'), (New-Read '{'), $null, 'read')) {
    Assert ($null -eq (ConvertFrom-VLiteS8CampaignRead $bad)) "an unreadable ARM read was read: $bad"
}
function New-RevisionRead([string]$App, [object[]]$Revisions) {
    return (New-Read ([ordered]@{ value = @(foreach ($revision in $Revisions) { [ordered]@{ name = $revision[0]; properties = [ordered]@{ active = $revision[1]
                    template = [ordered]@{ containers = @([ordered]@{ name = 'vlite'; image = $revision[2] }) } } } }) }))
}
$revision = Get-VLiteS8CampaignRevision (New-RevisionRead $script:Fx.w0App @(,@($script:Fx.w0Rev, $true, $script:Fx.image))) $script:Fx.w0App $script:Fx.image
Same "$($revision.name) [$($revision.violation)]" "$($script:Fx.w0Rev) []" 'w0''s one active revision'
foreach ($case in @(@(@(), 'vha-s8-123456abcdef-w0 has 0 revisions, not one'),
        @(@(@($script:Fx.w0Rev, $true, $script:Fx.image), @("$($script:Fx.w0App)--x9y8z7", $false, $script:Fx.image)), 'vha-s8-123456abcdef-w0 has 2 revisions, not one'),
        @(@(,@($script:Fx.w0Rev, $false, $script:Fx.image)), 'vha-s8-123456abcdef-w0''s revision is not active'),
        @(@(,@($script:Fx.w0Rev, $true, $script:Fx.image.Replace('ab', 'cd'))), 'vha-s8-123456abcdef-w0''s revision does not run the phase-1 image'))) {
    Same (Get-VLiteS8CampaignRevision (New-RevisionRead $script:Fx.w0App $case[0]) $script:Fx.w0App $script:Fx.image).violation $case[1] $case[1]
}
foreach ($bad in @((New-RevisionRead $script:Fx.w0App @(,@("$($script:Fx.gwApp)--r1a2b3c", $true, $script:Fx.image))),
        (New-RevisionRead $script:Fx.w0App @(,@($script:Fx.w0Rev, 'true', $script:Fx.image))), (New-Read '{"values":[]}'), (New-Read '{"value":"x"}'), (New-Read '{"value":[]}' 500))) {
    Assert ($null -eq (Get-VLiteS8CampaignRevision $bad $script:Fx.w0App $script:Fx.image)) 'an unreadable revisions list was read'
}
function New-ReplicaRead([object[]]$Replicas) {
    return (New-Read ([ordered]@{ value = @(foreach ($replica in $Replicas) { [ordered]@{ name = $replica[0]; properties = [ordered]@{ createdTime = '2026-12-05T10:00:00Z'
                    runningState = 'Running'; containers = @([ordered]@{ name = 'vlite'; containerId = $replica[1]; ready = $replica[2]; restartCount = 0; runningState = 'Running' }) } } }) }))
}
$replicas = Get-VLiteS8CampaignReplicas (New-ReplicaRead @(@($script:Fx.w0Rep1, 'c1', $false), @($script:Fx.w0Rep2, $null, $true))) $script:Fx.w0Rev
Same (@($replicas | ForEach-Object { "$($_.name)=$(Get-VLiteS8CampaignReplicaKey $_)=$($_.containers[0].ready)" }) -join ';') "$($script:Fx.w0Rep1)=$($script:Fx.w0Rep1)|c1=False;$($script:Fx.w0Rep2)=$($script:Fx.w0Rep2)|=True" 'the replicas and their keys'
$none = Get-VLiteS8CampaignReplicas (New-ReplicaRead @()) $script:Fx.w0Rev
Assert ($null -ne $none -and $none.Count -eq 0) 'no replicas is an empty list, not unreadable'
foreach ($bad in @((New-ReplicaRead @(,@("$($script:Fx.gwRev)-7c6b5a4d3-ab1cd", 'c1', $false))), (New-ReplicaRead @(,@($script:Fx.w0Rep1, 'c1', 'false'))),
        (New-ReplicaRead @(,@($script:Fx.w0Rep1, 7, $false))), (New-Read '{"replicas":[]}'), (New-Read '{"value":[]}' 404))) {
    Assert ($null -eq (Get-VLiteS8CampaignReplicas $bad $script:Fx.w0Rev)) 'an unreadable replicas list was read'
}

# 10. S8-01's repetitions on w0 (AD-C4), through a fake world: the revision, its replicas, the fault's actions, a
# post-fault replica and its refusal, then gw. PENDING is the end; a claim or a ready post-fault replica FAILs.
function New-FaultWorld([string]$Fault) {
    $script:World = @{ clock = [DateTimeOffset]::new(2026, 12, 5, 10, 0, 0, [TimeSpan]::Zero); actions = 1
        posts = [Collections.Generic.List[object]]::new(); statuses = @(202, 202); throwOnPost = $false; sleeps = 0
        consoleCalls = [Collections.Generic.List[object]]::new(); armReads = [Collections.Generic.List[object]]::new()
        w0Revisions = @(,@($script:Fx.w0Rev, $true, $script:Fx.image)); gwRevisions = @(,@($script:Fx.gwRev, $true, $script:Fx.image))
        before = @(,@($script:Fx.w0Rep1, 'c1', $false)); between = @(); after = @(,@($script:Fx.w0Rep2, 'c2', $false))
        gwReplicas = @(,@($script:Fx.gwRep1, 'g1', $true)); unreadable = ''
        rows = @(New-Row '2026-12-05T10:00:20Z' $script:Fx.lineClaimed $script:Fx.w0Rep2) }
    if ($Fault -ceq 'scale-zero-one') { $script:World.actions = 2 }
}
$script:Fx.lineClaimed = $lineClaimed
$faultSeams = @{
    Clock = { $script:World.clock }
    Sleep = { param($Seconds) $script:World.sleeps++; $script:World.clock = $script:World.clock.AddSeconds($Seconds) }
    ArmGet = { param($Request)
        $script:World.armReads.Add($Request)
        if ($script:World.unreadable -ceq "revisions-$($Request.role)") { return @{ status = 500; bytes = [byte[]]@() } }
        if ($Request.role -ceq 'w0') { return (New-RevisionRead $script:Fx.w0App $script:World.w0Revisions) }
        return (New-RevisionRead $script:Fx.gwApp $script:World.gwRevisions)
    }
    ReadReplicas = { param($Request)
        if ($script:World.unreadable -ceq "replicas-$($Request.role)") { return @{ status = 500; bytes = [byte[]]@() } }
        if ($Request.role -ceq 'gw') { return (New-ReplicaRead $script:World.gwReplicas) }
        if ($script:World.posts.Count -eq 0) { return (New-ReplicaRead $script:World.before) }
        if ($script:World.posts.Count -lt $script:World.actions) { return (New-ReplicaRead $script:World.between) }
        return (New-ReplicaRead $script:World.after)
    }
    Fault = { param($Request)
        $script:World.posts.Add($Request)
        if ($script:World.throwOnPost) { throw 'the connection dropped' }
        return @{ StatusCode = $script:World.statuses[$script:World.posts.Count - 1]; Body = ''; Headers = @{} }
    }
    ReadConsole = { param($Request)
        $script:World.consoleCalls.Add($Request)
        return @{ rows = @($script:World.rows); evidence = @("console-$($script:World.consoleCalls.Count)") }
    }
}
$faultContext = [ordered]@{ plan = $plan; identity = $identity; notBeforeUtc = '2026-12-05T09:00:00Z'; seedWindow = $seed; suffixState = 'suffix evidence pending' }
$pending = 'PENDING: the restarted writer refused writer_authority_claimed; the bootstrap stays Pending (33(b), 33(d))'
function Invoke-Fault([string]$Fault = 'revision-restart') { return (Invoke-VLiteS8CampaignFault $faultContext $faultSeams $Fault) }
$api = $script:VLiteS8ArmApi['Microsoft.App/containerApps']
foreach ($fault in @('revision-restart', 'replica-deletion', 'emptydir-loss', 'scale-zero-one')) {
    New-FaultWorld $fault
    $repetition = Invoke-Fault $fault
    Same "$($repetition.status): $($repetition.reason)" $pending "$fault ends Pending"
    $expected = @(foreach ($action in $script:VLiteS8PlatformFaults[$fault]) { "POST $($script:Fx.ids.apps['w0'])/revisions/$($script:Fx.w0Rev)/$action`?api-version=$api" })
    Same (@($script:World.posts | ForEach-Object { "$($_.method) $($_.path)" }) -join '|') ($expected -join '|') "$fault sends its actions on w0's one revision"
    Same (@($repetition.actions | ForEach-Object { "$($_.method) $($_.path)" }) -join '|') ($expected -join '|') "$fault records its actions"
    Same ($repetition.responses -join ',') (@($expected | ForEach-Object { '202' }) -join ',') "$fault records each response"
    Same "$($repetition.fault) $($repetition.revision) $($repetition.refusal.code) $($repetition.refusal.status) $($repetition.refusal.replica)" "$fault $($script:Fx.w0Rev) writer_authority_claimed 409 $($script:Fx.w0Rep2)" "$fault's refusal"
    Same "$($repetition.gw.revision) $(@($repetition.gw.replicas | ForEach-Object { $_.name }) -join ',')" "$($script:Fx.gwRev) $($script:Fx.gwRep1)" "$fault records gw's identity"
    Same "$(@($repetition.before | ForEach-Object { $_.name }) -join ',') $(@($repetition.after | ForEach-Object { $_.name }) -join ',')" "$($script:Fx.w0Rep1) $($script:Fx.w0Rep2)" "$fault records w0's replicas"
    Same "$($repetition.suffix) $($repetition.evidence -join ',')" 'suffix evidence pending console-1' "$fault records the suffix state and its evidence"
    Same (Get-Keys $repetition) 'actions,after,before,evidence,fault,gw,lines,reason,refusal,responses,revision,status,suffix' "$fault's record"
    Same (@($repetition.lines | ForEach-Object { $_.code }) -join ',') 'writer_authority_claimed' "$fault records its post-fault lines"
    Same (Get-VLiteS8CampaignTimeText $script:World.consoleCalls[0].notBeforeUtc) '2026-12-05T10:00:00.0000000Z' "$fault reads the console from the fault on"
    Same $script:World.consoleCalls[0].query (Get-VLiteS8CampaignConsoleQuery $script:Fx.w0App $refusalAndWitness) "$fault reads w0's refusal and witness lines"
    Same (@($script:World.armReads | ForEach-Object { "$($_.kind)/$($_.role)" }) -join ',') 'revisions/w0,revisions/gw' "$fault reads both apps' revisions"
}
Same $script:World.posts.Count 2 'scale 0 then 1 is two actions'
foreach ($status in 200, 204) {
    New-FaultWorld 'revision-restart'; $script:World.statuses = @($status)
    Same "$((Invoke-Fault).status)" 'PENDING' "a fault answered $status"
}
New-FaultWorld 'revision-restart'; $script:World.throwOnPost = $true
$repetition = Invoke-Fault
Same "$($repetition.status): $($repetition.reason) [$(@($repetition.responses).Count)]" 'INCOMPLETE: the fault''s outcome is unknown [1]' 'a fault whose call threw'
New-FaultWorld 'scale-zero-one'; $script:World.statuses = @(202, 409)
$repetition = Invoke-Fault 'scale-zero-one'
Same "$($repetition.status): $($repetition.reason) $($repetition.responses -join ',')" 'INCOMPLETE: the fault was refused with 409 202,409' 'a refused activate'
New-FaultWorld 'scale-zero-one'; $script:World.between = $script:World.before
$repetition = Invoke-Fault 'scale-zero-one'
Same "$($repetition.status): $($repetition.reason) $($script:World.posts.Count) $($script:World.sleeps)" 'INCOMPLETE: w0 kept a replica after deactivate 1 60' 'a replica that outlives deactivate: no activate'
# Stops before any action: w0's revision and replicas.
foreach ($case in @(@({ $script:World.unreadable = 'revisions-w0' }, 'INCOMPLETE: w0''s revisions are unreadable'),
        @({ $script:World.w0Revisions = @(@($script:Fx.w0Rev, $true, $script:Fx.image), @("$($script:Fx.w0App)--x9y8z7", $true, $script:Fx.image)) }, 'FAIL: vha-s8-123456abcdef-w0 has 2 revisions, not one'),
        @({ $script:World.w0Revisions = @(,@($script:Fx.w0Rev, $true, "$($script:Fx.ids.loginServer)/vlite-s8@sha256:$('cd' * 32)")) }, 'FAIL: vha-s8-123456abcdef-w0''s revision does not run the phase-1 image'),
        @({ $script:World.unreadable = 'replicas-w0' }, 'INCOMPLETE: w0''s replicas are unreadable before the fault'))) {
    New-FaultWorld 'revision-restart'
    & $case[0]
    $repetition = Invoke-Fault
    Same "$($repetition.status): $($repetition.reason) $($script:World.posts.Count)" "$($case[1]) 0" "$($case[1]), and nothing is sent"
}
# The post-fault replica: ready FAILs; none by the bound is INCOMPLETE.
New-FaultWorld 'revision-restart'; $script:World.after = @(,@($script:Fx.w0Rep2, 'c2', $true))
Same-Row (Invoke-Fault) 'FAIL' 'a post-fault replica answered ready' 'a ready post-fault replica'
New-FaultWorld 'revision-restart'; $script:World.after = $script:World.before
$repetition = Invoke-Fault
Same "$($repetition.status): $($repetition.reason) $($script:World.sleeps) $($script:World.consoleCalls.Count)" 'INCOMPLETE: no post-fault replica by the bound 60 0' 'no post-fault replica in 600 seconds'
New-FaultWorld 'revision-restart'; $script:World.after = @(@($script:Fx.w0Rep1, 'c1', $true), @($script:Fx.w0Rep2, 'c2', $false))
Same "$((Invoke-Fault).status)" 'PENDING' 'a ready replica from before the fault is not post-fault'
# In place: the same replica with a new container is post-fault, and only its lines after the fault + U count.
foreach ($case in @(@('2026-12-05T10:00:03Z', 'INCOMPLETE'), @('2026-12-05T10:00:05Z', 'INCOMPLETE'), @('2026-12-05T10:00:05.0000001Z', 'PENDING'), @('2026-12-05T10:00:06Z', 'PENDING'))) {
    New-FaultWorld 'revision-restart'; $script:World.after = @(,@($script:Fx.w0Rep1, 'c9', $false))
    $script:World.rows = @(New-Row $case[0] $lineClaimed $script:Fx.w0Rep1)
    $repetition = Invoke-Fault
    Same "$($repetition.status)" $case[1] "an in-place restart's line at $($case[0])"
}
Same "$($repetition.refusal.replica) $($repetition.refusal.time)" "$($script:Fx.w0Rep1) 2026-12-05T10:00:06.0000000Z" 'the in-place refusal'
New-FaultWorld 'revision-restart'; $script:World.after = @(@($script:Fx.w0Rep1, 'c1', $false), @($script:Fx.w0Rep2, 'c2', $false))
$script:World.rows = @(New-Row '2026-12-05T10:00:20Z' $lineClaimed $script:Fx.w0Rep1)
$repetition = Invoke-Fault
Same "$($repetition.status): $($repetition.reason) $($script:World.consoleCalls.Count)" 'INCOMPLETE: no writer_authority_claimed line from a post-fault replica by the bound 21' 'a refusal from a replica that predates the fault does not count'
# Its lines: a claim FAILs; an unreadable witness line may hide one; another refusal is not the expected one.
foreach ($case in @(@($lineReceipt, 'FAIL: a post-fault replica claimed again'), @($lineClaimedQuarantine, 'FAIL: a post-fault replica claimed again'),
        @($lineForeignReceipt, 'INCOMPLETE: an unreadable witness line from a post-fault replica'),
        @($lineMissing, 'INCOMPLETE: no writer_authority_claimed line from a post-fault replica by the bound'),
        @($lineQuarantine, 'INCOMPLETE: no writer_authority_claimed line from a post-fault replica by the bound'))) {
    New-FaultWorld 'revision-restart'
    $script:World.rows = @((New-Row '2026-12-05T10:00:10Z' $case[0] $script:Fx.w0Rep2), (New-Row '2026-12-05T10:00:20Z' $lineClaimed $script:Fx.w0Rep2))
    if ($case[1] -cmatch 'by the bound\z') { $script:World.rows = @(New-Row '2026-12-05T10:00:10Z' $case[0] $script:Fx.w0Rep2) }
    $repetition = Invoke-Fault
    Same "$($repetition.status): $($repetition.reason)" $case[1] "a post-fault line: $($case[1])"
}
New-FaultWorld 'revision-restart'
$script:World.rows = @((New-Row '2026-12-05T09:59:00Z' $lineReceipt $script:Fx.w0Rep1), (New-Row '2026-12-05T10:00:20Z' $lineClaimed $script:Fx.w0Rep2))
Same "$((Invoke-Fault).status)" 'PENDING' 'a claim by a replica that predates the fault is not this repetition''s'
New-FaultWorld 'revision-restart'; $script:World.rows = @()
$script:World.after = @(,@($script:Fx.w0Rep2, 'c2', $false))
$repetition = Invoke-Fault
Same "$($repetition.status) $($repetition.evidence -join ',')" 'INCOMPLETE console-1,console-2,console-3,console-4,console-5,console-6,console-7,console-8,console-9,console-10,console-11,console-12,console-13,console-14,console-15,console-16,console-17,console-18,console-19,console-20,console-21' 'every console read''s evidence is kept'
# gw at the same repetition.
foreach ($case in @(@({ $script:World.unreadable = 'revisions-gw' }, 'INCOMPLETE: gw''s revisions are unreadable'),
        @({ $script:World.gwRevisions = @(@($script:Fx.gwRev, $true, $script:Fx.image), @("$($script:Fx.gwApp)--x9y8z7", $false, $script:Fx.image)) }, 'FAIL: vha-s8-123456abcdef-gw has 2 revisions, not one'),
        @({ $script:World.unreadable = 'replicas-gw' }, 'INCOMPLETE: gw''s replicas are unreadable'))) {
    New-FaultWorld 'revision-restart'
    & $case[0]
    $repetition = Invoke-Fault
    Same "$($repetition.status): $($repetition.reason)" $case[1] $case[1]
}
# Refusals before any call: an unknown fault, an action beyond w0 and gw, and a broken console read.
New-FaultWorld 'revision-restart'
Refuses { Invoke-Fault 'replica-kill' } 'fault' 'an unknown fault'
Refuses { Invoke-Fault 'Revision-Restart' } 'fault' 'a fault in another case'
$realActions = ${function:Get-VLiteS8FaultActions}
try {
    ${function:Get-VLiteS8FaultActions} = { param($Plan, $Fault)
        [ordered]@{ method = 'POST'; path = "$($script:Fx.ids.apps['w0'].Replace('-w0', '-rd'))/revisions/<revision>/restart?api-version=$($script:VLiteS8ArmApi['Microsoft.App/containerApps'])" } }
    Refuses { Invoke-Fault } 'fault action' 'an action on another app'
    ${function:Get-VLiteS8FaultActions} = { param($Plan, $Fault)
        [ordered]@{ method = 'POST'; path = "$($script:Fx.ids.apps['w0'])/revisions/<revision>/restart?api-version=2023-05-01" } }
    Refuses { Invoke-Fault } 'fault action' 'an action at another API version'
} finally { ${function:Get-VLiteS8FaultActions} = $realActions }
Same "$($script:World.posts.Count) $($script:World.armReads.Count)" '0 0' 'a refused fault reads and sends nothing'
New-FaultWorld 'revision-restart'
$brokenSeams = @{ Clock = $faultSeams.Clock; Sleep = $faultSeams.Sleep; ArmGet = $faultSeams.ArmGet; ReadReplicas = $faultSeams.ReadReplicas; Fault = $faultSeams.Fault
    ReadConsole = { param($Request) return @{ rows = 'not rows' } } }
Refuses { Invoke-VLiteS8CampaignFault $faultContext $brokenSeams 'revision-restart' } 'console read' 'a broken console read'

# 11. campaign-driver: every drv start has its one execution and a terminal status; the latest record decides.
$jobs = "$($script:VLiteS8Root)/providers/Microsoft.App/jobs"
function New-LedgerRecord([string]$Operation, [string]$Type, [string]$Id, $Name, $Status) {
    return [ordered]@{ operationId = $Operation; resourceType = $Type; resourceId = $Id; executionName = $Name; executionStatus = $Status }
}
$seedJob = "$jobs/vha-s8-$runId-seed"; $bindingJob = "$jobs/vha-s8-$runId-binding"; $xferJob = "$jobs/vha-s8-$runId-xfer-0"
$ledger = @((New-LedgerRecord 'create-w0' 'Microsoft.App/containerApps' $ids.apps['w0'] $null $null),
    (New-LedgerRecord 'step-seed' 'Microsoft.App/jobs' $seedJob $null $null), (New-LedgerRecord 'step-seed' 'Microsoft.App/jobs' $seedJob $null 'Dispatched'),
    (New-LedgerRecord 'step-seed' 'Microsoft.App/jobs' $seedJob 'vha-s8-123456abcdef-seed-a1b2c3' 'Running'),
    (New-LedgerRecord 'step-seed' 'Microsoft.App/jobs' $seedJob 'vha-s8-123456abcdef-seed-a1b2c3' 'Succeeded'),
    (New-LedgerRecord 'step-binding' 'Microsoft.App/jobs' $bindingJob 'vha-s8-123456abcdef-binding-d4e5f6' 'Failed'),
    (New-LedgerRecord 'request-xfer-0' 'Microsoft.App/jobs' $xferJob $null $null))
$driver = Get-VLiteS8CampaignDriverRow $ledger @{}
Same-Row $driver 'PASS' 'every drv start has its one execution and a terminal status' 'campaign-driver'
Same (@($driver.observations.executions | ForEach-Object { "$($_.execution)=$($_.status)" }) -join ',') 'vha-s8-123456abcdef-seed-a1b2c3=Succeeded,vha-s8-123456abcdef-binding-d4e5f6=Failed' 'each start and its status'
Same-Row (Get-VLiteS8CampaignDriverRow $ledger @{ $xferJob = @(); $seedJob = @('vha-s8-123456abcdef-seed-a1b2c3') }) 'PASS' 'every drv start has its one execution and a terminal status' 'listed jobs that agree'
foreach ($case in @(@{ $seedJob = @('vha-s8-123456abcdef-seed-a1b2c3', 'vha-s8-123456abcdef-seed-z9y8x7') }, @{ $seedJob = @('vha-s8-123456abcdef-seed-z9y8x7') },
        @{ $seedJob = @() }, @{ $xferJob = @('vha-s8-123456abcdef-xfer-0-a1b2c3') })) {
    Same-Row (Get-VLiteS8CampaignDriverRow $ledger $case) 'FAIL' 'a drv job shows an execution beside its one start, or without one' "the listing $(@($case.Keys)[0]) = $(@($case.Values)[0] -join ',')"
}
foreach ($status in 'Dispatched', 'Running', 'Processing', 'Unknown', 'Stopped', 'Degraded') {
    Same-Row (Get-VLiteS8CampaignDriverRow ($ledger + @(New-LedgerRecord 'step-binding' 'Microsoft.App/jobs' $bindingJob 'vha-s8-123456abcdef-binding-d4e5f6' $status)) @{}) 'INCOMPLETE' 'a drv start is Unknown or has no terminal status' "a start whose latest status is $status"
}
Same-Row (Get-VLiteS8CampaignDriverRow ($ledger + @(New-LedgerRecord 'step-binding' 'Microsoft.App/jobs' $bindingJob 'vha-s8-123456abcdef-binding-d4e5f6' 'Running')) @{ $xferJob = @('x') }) 'FAIL' 'a drv job shows an execution beside its one start, or without one' 'FAIL outranks INCOMPLETE'
Same-Row (Get-VLiteS8CampaignDriverRow @() @{}) 'PASS' 'every drv start has its one execution and a terminal status' 'no drv start'
foreach ($bad in @($null, 'executions', @{ $seedJob = 'vha-s8-123456abcdef-seed-a1b2c3' }, @{ $seedJob = @(5) })) {
    Refuses { Get-VLiteS8CampaignDriverRow $ledger $bad } 'executions' "the executions '$bad'"
}
Refuses { Get-VLiteS8CampaignDriverRow @('a record') @{} } 'ledger' 'a ledger record that is not an object'
Refuses { Get-VLiteS8CampaignDriverRow @([ordered]@{ operationId = 5 }) @{} } 'ledger' 'a ledger record without its operation'

# 12. The table's rows: those the campaign never drives are decided before it starts, in table order.
$table = Get-VLiteS8Scenarios
$all = New-VLiteS8CampaignRows @()
Same (@($all | ForEach-Object { $_.id }) -join ',') (@($table | ForEach-Object { $_.id }) -join ',') 'every row of the table, in its order'
Same (Get-Keys $all[0]) 'disposition,evidence,id,observations,reason,status' 'a row''s shape'
$byId = @{}
foreach ($row in $all) { $byId[$row.id] = $row }
foreach ($case in @(@('S8-05', 'NOT EXECUTED', 'blocked by decision 33(d)'), @('S8-12', 'NOT EXECUTED', 'blocked by decision 33(d)'),
        @('S8-02-isolation', 'INCOMPLETE', 'not driven live: its disposition stands'), @('S8-06B', 'OFFLINE', 'not driven live: its disposition stands'),
        @('campaign-od-006', 'NOT PASSED', 'not driven live: its disposition stands'), @('S8-09', 'NOT PASSED', 'not driven live: its disposition stands'),
        @('S8-09-set-readers', 'NOT EXECUTED', $script:VLiteS8CampaignResiduals['S8-09-set-readers']), @('S8-14', 'NOT EXECUTED', $script:VLiteS8CampaignResiduals['S8-14']),
        @('campaign-driver', 'NOT EXECUTED', 'waits for S5 slice E'), @('S8-03-seed-claimed', 'NOT EXECUTED', 'waits for S5 slice E'))) {
    Same-Row $byId[$case[0]] $case[1] $case[2] $case[0]
}
Same (@($all | Where-Object { $null -eq $_.status } | ForEach-Object { $_.id }) -join ',') 'S8-02,S8-03-authority-missing' 'without its prerequisites, the campaign drives only the rows that need none'
Same (@($all | Where-Object { $null -ne $_.status } | ForEach-Object { [Array]::IndexOf([string[]]$script:VLiteS8CampaignStatuses, [string]$_.status) -ge 0 }) -join '') ('True' * 28) 'every decided row has a campaign status'
$all = New-VLiteS8CampaignRows @('S5 slice E', 'K2b')
Same (@($all | Where-Object { $null -eq $_.status } | ForEach-Object { $_.id }) -join ',') 'campaign-driver,S8-01,S8-02,S8-03,S8-03-authority-missing,S8-03-seed-claimed,S8-04' 'the rows the campaign drives'
Same "$(@($all | Where-Object { $_.id -ceq 'S8-14' })[0].status)" 'NOT EXECUTED' 'R-C2 stands once its prerequisites land'
Same (@((New-VLiteS8CampaignRows @('S5 slice E', 'S5 slice E')) | Where-Object { $null -eq $_.status }).Count) 7 'a prerequisite named twice'
foreach ($bad in @(@('S5 slice F'), @('s5 slice e'), @(5), @($null))) {
    Refuses { New-VLiteS8CampaignRows $bad } 'landed' "the prerequisite '$bad'"
}

Exit-VLiteS8AzGuard $azGuard
Write-Output "s8-campaign: $script:Checks checks passed"
