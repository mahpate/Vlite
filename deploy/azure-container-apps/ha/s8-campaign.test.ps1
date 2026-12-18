#Requires -Version 5.1
# DD-009 S8 campaign (s8-campaign.ps1, dd009-s8-campaign.md), offline. The product lines the campaign reads, pinned
# against their sources; the refusal, admission, witness and console readers, and Feed::poll_once's event line (M11);
# S8-03's two refusal rows under AD-C1, AD-C2 and AD-C8; S8-02's live rules; the revision and replica readers; S8-01's
# repetitions and its window under AD-C4 and the review of 73b32006, through a fake world; the campaign-driver row; the
# table's rows the campaign never drives; the transfer under S5's contract and amendment A; S8-03 and S8-04; the
# campaign end to end; and its -Mode Plan commands.
# -Mutation <name> runs the suite against one mutant of the module, or of a product source it pins (a source mutant);
# -Mutants runs every mutant in its own process.
param([string]$Mutation = '', [switch]$Mutants)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 's8-az-guard.test-helper.ps1')
$azGuard = Enter-VLiteS8AzGuard
$modulePath = Join-Path $PSScriptRoot 's8-campaign.ps1'
# name -> exact text, found once in the module, and its replacement; an entry of several such pairs is one mutant that
# changes each place, in turn.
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
    consoleEnv = @(('-not [string]::Equals($row[''_ResourceId''], $script:VLiteS8EnvironmentId, [StringComparison]::OrdinalIgnoreCase) -or' + "`n" + '            -not [string]::Equals($row[''ContainerAppName''], $App, [StringComparison]::Ordinal)'), ('$false -or' + "`n" + '            -not [string]::Equals($row[''ContainerAppName''], $App, [StringComparison]::Ordinal)'))
    consoleApp = @('-not [string]::Equals($row[''ContainerAppName''], $App, [StringComparison]::Ordinal) -or', '$false -or')
    consoleRevision = @('$row[''RevisionName''] -cnotmatch $revisionPattern -or', '$false -or')
    consoleReplica = @('$row[''ContainerGroupName''] -cnotmatch (''\A'' + [regex]::Escape($row[''RevisionName'']) + ''-[a-z0-9]+-[a-z0-9]+\z'')) {', '$false) {')
    consoleSort = @('while ($at -gt 0 -and [long]$sorted[$at - 1].time.UtcTicks -gt [long]$time.UtcTicks) { $at-- }', '$null = $at')
    consoleStable = @('.time.UtcTicks -gt [long]$time.UtcTicks) { $at-- }', '.time.UtcTicks -ge [long]$time.UtcTicks) { $at-- }')
    witnessUnreadable = @(('$entry.kind = ''unreadable''' + "`n" + '            $events = $null'), ('$entry.kind = ''other''' + "`n" + '            $events = $null'))
    witnessInterpreted = @('$events.Count -eq 1 -and $events[0].interpreted -eq $true) {', '$events.Count -eq 1) {')
    witnessParse = @('try { $events = @(ConvertFrom-VLiteS8WitnessLog @($log) $row[''ContainerGroupName''] $Identity $row[''RevisionName'']) } catch { $events = $null }', '$events = @(ConvertFrom-VLiteS8WitnessLog @($log) $row[''ContainerGroupName''] $Identity $row[''RevisionName''])')
    markerTracked = @('if ($log.StartsWith($script:VLiteS8CampaignMarkers[$name], [StringComparison]::Ordinal)) { $entry.marker = $name }', 'if ($false) { $entry.marker = $name }')
    consoleRead = @('if ($Read -isnot [Collections.IDictionary] -or -not $Read.Contains(''rows'') -or $Read[''rows''] -isnot [array]) { throw ''s8_campaign_refused: console read'' }', 'if ($Read -isnot [Collections.IDictionary]) { throw ''s8_campaign_refused: console read'' }')
    outcomeStatus = @('if ([Array]::IndexOf([string[]]$script:VLiteS8CampaignStatuses, $Status) -lt 0) { throw ''s8_campaign_refused: status'' }', 'if ($false) { throw ''s8_campaign_refused: status'' }')
    # Claims (AD-C7).
    claimReceipt = @('if ([string]::Equals([string]$Line.event.event, ''writer_image_receipt'', [StringComparison]::Ordinal)) { return $true }', 'if ($false) { return $true }')
    claimQuarantine = @('[string]::Equals([string]$Line.event.stage, ''claimed'', [StringComparison]::Ordinal))', '$false)')
    # AD-C8: a quarantine at stage restored may be a landed claim.
    maybeStage = @('[string]::Equals([string]$Line.event.stage, ''restored'', [StringComparison]::Ordinal))', '$true)')
    # S8-03's two refusal rows (AD-C1, AD-C2).
    seedMargin = @('$script:VLiteS8CampaignMarginSeconds = 60', '$script:VLiteS8CampaignMarginSeconds = 0')
    seedBefore = @('if ([long]$ticks -lt [long]$before) { $first.Add($line) }', 'if ([long]$ticks -le [long]$before) { $first.Add($line) }')
    seedAfter = @('elseif ([long]$ticks -gt [long]$after) { $second.Add($line) }', 'elseif ([long]$ticks -ge [long]$after) { $second.Add($line) }')
    seedWindowOrder = @('if ([long]$end.UtcTicks -lt [long]$start.UtcTicks) { throw ''s8_campaign_refused: seed window'' }', 'if ($false) { throw ''s8_campaign_refused: seed window'' }')
    seedClaims = @('if ($claims.Count -gt 0) { $outcome = New-VLiteS8CampaignOutcome ''FAIL'' ''a claim before T'' $seen }', 'if ($false) { $outcome = New-VLiteS8CampaignOutcome ''FAIL'' ''a claim before T'' $seen }')
    seedHiddenSkip = @('if (Test-VLiteS8CampaignUnreadable $line ''witness'') { $hidden.Add($line); continue }', 'if ($false) { $hidden.Add($line); continue }')
    seedOther = @('-and -not (Test-VLiteS8CampaignRefusalIs $_ $expected) }).Count -gt 0) {', '-and $false }).Count -gt 0) {')
    seedHidden = @('} elseif ($hidden.Count -gt 0) { $outcome', '} elseif ($false) { $outcome')
    seedMaybe = @('elseif ($maybe.Count -gt 0) { $outcome', 'elseif ($false) { $outcome')
    seedExpected = @('elseif (-not $Lowering -and @($judged | Where-Object { Test-VLiteS8CampaignRefusalIs $_ $expected }).Count -eq 0) {', 'elseif ($false) {')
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
    s802Readback = @('if ($Apps -isnot [Collections.IDictionary] -or -not $Apps.Contains($role)) {', 'if ($Apps -isnot [Collections.IDictionary]) {')
    s802Violations = @('if ($violations.Count -gt 0) { return (New-VLiteS8CampaignOutcome ''FAIL''', 'if ($false) { return (New-VLiteS8CampaignOutcome ''FAIL''')
    s802Retained = @('-not [string]::Equals((Get-VLiteS8Sha256 $Capacity[''fileBytes'']), $file[''raw_sha256''], [StringComparison]::Ordinal)) {', '$false) {')
    s802BaseMissing = @('$reaching = @($script:VLiteS8CampaignMissing, $script:VLiteS8CampaignClaimed, $script:VLiteS8CampaignBaseMissing)', '$reaching = @($script:VLiteS8CampaignMissing, $script:VLiteS8CampaignClaimed)')
    s802Claim = @('$line = $_; (Test-VLiteS8CampaignClaim $line) -or', '$line = $_; $false -or')
    s802Reached = @('if ($reached -eq 0) {', 'if ($false) {')
    # Ruling 2 (the review of 75c4e78b): every readback read is judged before an unread or unreadable one answers
    # INCOMPLETE, and the row records which roles went unread and which were unreadable.
    s802ReadFirst = @('$unread.Add($role); if ($null -eq $missing) { $missing = "no readback of $role" }; continue', 'return (New-VLiteS8CampaignOutcome ''INCOMPLETE'' "no readback of $role" $null)')
    s802UnreadFirst = @('if ($null -eq $missing) { $missing = "no readback of $role" }', '$missing = "no readback of $role"')
    s802UnreadAnswer = @('if ($null -ne $missing) { return (New-VLiteS8CampaignOutcome ''INCOMPLETE'' $missing $observations) }', 'if ($false) { return (New-VLiteS8CampaignOutcome ''INCOMPLETE'' $missing $observations) }')
    s802UnreadOrder = @(("    if (`$violations.Count -gt 0) { return (New-VLiteS8CampaignOutcome 'FAIL' 'a private-volume, no-key or capacity rule is broken' `$observations) }" + "`n" +
            "    if (`$null -ne `$missing) { return (New-VLiteS8CampaignOutcome 'INCOMPLETE' `$missing `$observations) }"),
        ("    if (`$null -ne `$missing) { return (New-VLiteS8CampaignOutcome 'INCOMPLETE' `$missing `$observations) }" + "`n" +
            "    if (`$violations.Count -gt 0) { return (New-VLiteS8CampaignOutcome 'FAIL' 'a private-volume, no-key or capacity rule is broken' `$observations) }"))
    s802UnreadRecord = @('$unread.Add($role); if', '$null = $role; if')
    s802UnreadableRecord = @('$unreadable.Add($role); if', '$null = $role; if')
    s802UnreadableFirst = @('if ($null -eq $missing) { $missing = "an unreadable readback of $role" }', '$missing = "an unreadable readback of $role"')
    s802UnreadableFail = @('if ($null -eq $found) { $unreadable.Add($role);', 'if ($null -eq $found) { $violations.Add("$role is unreadable");')
    # E-N1 (the review of 750c2554): a role the campaign read whose answer isn't one JSON object is unreadable, not unread:
    # S8-02 mapping it back to unread, the campaign dropping its entry, and the message swapped.
    s802AnswerUnread = @('-or -not $Apps.Contains($role)) {', '-or $null -eq $Apps[$role]) {')
    campaignAppAnswer = @('$apps[$role] = ConvertFrom-VLiteS8CampaignRead (Invoke-VLiteS8CampaignSeam $read802 $Seams.ArmGet @{ kind = ''app''; role = $role })',
        '$readback = ConvertFrom-VLiteS8CampaignRead (Invoke-VLiteS8CampaignSeam $read802 $Seams.ArmGet @{ kind = ''app''; role = $role }); if ($null -ne $readback) { $apps[$role] = $readback }')
    s802UnreadableMessage = @('if ($null -eq $missing) { $missing = "an unreadable readback of $role" }', 'if ($null -eq $missing) { $missing = "no readback of $role" }')
    # The coordinator's ruling (the review of 75c4e78b): a 200 readback without its template or configuration is unreadable
    # for its role, never a broken rule.
    appUnreadableFail = @(('        return $null' + "`n" + '    }' + "`n" + '    if ($App[''id''] -isnot [string]'), ('        return ,@("$label readback has no template or configuration")' + "`n" + '    }' + "`n" + '    if ($App[''id''] -isnot [string]'))
    appReadable = @(('        return $null' + "`n" + '    }' + "`n" + '    if ($App[''id''] -isnot [string]'), ('        $null = $App' + "`n" + '    }' + "`n" + '    if ($App[''id''] -isnot [string]'))
    appReadableObject = @('if ($App -isnot [Collections.IDictionary] -or $App[''properties''] -isnot [Collections.IDictionary] -or', 'if ($App[''properties''] -isnot [Collections.IDictionary] -or')
    appReadableProperties = @('if ($App -isnot [Collections.IDictionary] -or $App[''properties''] -isnot [Collections.IDictionary] -or', 'if ($App -isnot [Collections.IDictionary] -or')
    appReadableTemplate = @('$App[''properties''][''template''] -isnot [Collections.IDictionary] -or $App[''properties''][''configuration'']', '$App[''properties''][''configuration'']')
    appReadableConfiguration = @(' -or $App[''properties''][''configuration''] -isnot [Collections.IDictionary]) {', ') {')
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
    revisionPaged = @(('[Collections.IDictionary]) -or' + "`n" + '        ($list.Contains(''nextLink'') -and $null -ne $list[''nextLink''])) { return $null }'), ('[Collections.IDictionary]) -or' + "`n" + '        $false) { return $null }'))
    replicaPaged = @('-not $list.Contains(''value'') -or ($list.Contains(''nextLink'') -and $null -ne $list[''nextLink''])) { return $null }', '-not $list.Contains(''value'')) { return $null }')
    replicaPagedNull = @('-not $list.Contains(''value'') -or ($list.Contains(''nextLink'') -and $null -ne $list[''nextLink''])) { return $null }', '-not $list.Contains(''value'') -or $list.Contains(''nextLink'')) { return $null }')
    readyKey = @('$key = [string]$replica.name + ''|'' + [string]$container.name + ''|'' + [string]$container.containerId', '$key = [string]$replica.name + ''|'' + [string]$container.name')
    readyOnly = @('if ($container.ready -ne $true) { continue }', '$null = $container')
    readyKept = @('if ($null -ne $Before -and $Before.Contains($key)) { $kept++ } else { $new++ }', 'if ($null -ne $Before) { $kept++ } else { $new++ }')
    # S8-01 (AD-C4).
    faultUnknownName = @('catch { throw ''s8_campaign_refused: fault'' }', 'catch { throw }')
    faultScope = @('try { Assert-VLiteS8FaultActionScope $plan $actions } catch { throw ''s8_campaign_refused: fault action'' }', '$null = $actions')
    faultW0Violation = @('if ($null -ne $revision.violation) {', 'if ($false) {')
    faultSubstitution = @('$path = $action.path.Substring(0, $at) + "/revisions/$($revision.name)/" + $action.path.Substring($at + $marker.Length)', '$path = $action.path')
    faultSink = @('if ($null -ne $Sink) { $Sink.Add($repetition) }', '$null = $Sink')
    faultCatch = @('$response = Invoke-VLiteS8CampaignSeam $repetition $Seams.Fault @{ method = ''POST''; path = $path }', 'try { $response = Invoke-VLiteS8CampaignSeam $repetition $Seams.Fault @{ method = ''POST''; path = $path } } catch { $response = $null }')
    armGetCatch = @('$revision = Get-VLiteS8CampaignRevision (Invoke-VLiteS8CampaignSeam $repetition $Seams.ArmGet @{ kind = ''revisions''; role = ''w0'' }) $app $plan.image.reference', '$revision = Get-VLiteS8CampaignRevision $(try { Invoke-VLiteS8CampaignSeam $repetition $Seams.ArmGet @{ kind = ''revisions''; role = ''w0'' } } catch { $null }) $app $plan.image.reference')
    replicasCatch = @('$before = Get-VLiteS8CampaignReplicas (Invoke-VLiteS8CampaignSeam $repetition $Seams.ReadReplicas @{ role = ''w0''; revision = $revision.name }) $revision.name', '$before = Get-VLiteS8CampaignReplicas $(try { Invoke-VLiteS8CampaignSeam $repetition $Seams.ReadReplicas @{ role = ''w0''; revision = $revision.name } } catch { $null }) $revision.name')
    seamCatch = @('    $answer = & $Seam $Request', '    try { $answer = & $Seam $Request } catch { $answer = $null }')
    seamEvidence = @('    Add-VLiteS8CampaignEvidence $Holder $answer', '    $null = $Holder')
    evidenceAdd = @('$Holder[''evidence''] = @(@($Holder[''evidence'']) + @($Answer[''evidence'']) | Where-Object { $null -ne $_ })', '$Holder[''evidence''] = @(@($Holder[''evidence'']) | Where-Object { $null -ne $_ })')
    evidenceNulls = @('$Holder[''evidence''] = @(@($Holder[''evidence'']) + @($Answer[''evidence'']) | Where-Object { $null -ne $_ })', '$Holder[''evidence''] = @(@($Holder[''evidence'']) + @($Answer[''evidence'']))')
    evidenceShape = @('if ($Answer -isnot [Collections.IDictionary] -or -not $Answer.Contains(''evidence'')) { return }', 'if ($false) { return }')
    faultConsoleEvidence = @('$from $Context.identity -Holder $repetition', '$from $Context.identity -Holder ([ordered]@{ evidence = @() })')
    readinessRevisionEvidence = @('Get-VLiteS8CampaignRevision (Invoke-VLiteS8CampaignSeam $Result $Seams.ArmGet', 'Get-VLiteS8CampaignRevision (Invoke-VLiteS8CampaignSeam ([ordered]@{}) $Seams.ArmGet')
    readinessSampleEvidence = @('Get-VLiteS8CampaignReplicas (Invoke-VLiteS8CampaignSeam $Result $Seams.ReadReplicas', 'Get-VLiteS8CampaignReplicas (Invoke-VLiteS8CampaignSeam ([ordered]@{}) $Seams.ReadReplicas')
    s802Evidence = @('& $set ''S8-02'' (Get-VLiteS8CampaignS802 $apps $state.plan $lines $Context.phase2[''writerImageCapacity'']) $read802.evidence', '& $set ''S8-02'' (Get-VLiteS8CampaignS802 $apps $state.plan $lines $Context.phase2[''writerImageCapacity''])')
    s802Apps = @('ConvertFrom-VLiteS8CampaignRead (Invoke-VLiteS8CampaignSeam $read802 $Seams.ArmGet', 'ConvertFrom-VLiteS8CampaignRead (Invoke-VLiteS8CampaignSeam ([ordered]@{}) $Seams.ArmGet')
    s802Lines = @('Add-VLiteS8CampaignEvidence $read802 $seedRead', '$null = $seedRead')
    s803Steps = @('foreach ($record in $steps) { Add-VLiteS8CampaignEvidence $evidence803 $record }', '$null = $steps')
    s803Serving = @('Add-VLiteS8CampaignEvidence $evidence803 $serving', '$null = $serving')
    s804Readiness = @('Add-VLiteS8CampaignEvidence $evidence804 $record[''readiness'']', '$null = $evidence804')
    s804Serving = @('Add-VLiteS8CampaignEvidence $evidence804 $serving', '$null = $serving')
    s801Repetitions = @('foreach ($repetition in $live) { Add-VLiteS8CampaignEvidence $evidence801 $repetition }', '$null = $live')
    s801Sweep = @('Add-VLiteS8CampaignEvidence $evidence801 $s801.observations.sweep', '$null = $s801')
    seedWindowEnd = @('$window = [ordered]@{ startUtc = $seed[''startTime'']; endUtc = $seed[''endTime''] }', '$window = [ordered]@{ startUtc = $seed[''startTime'']; endUtc = $seed[''startTime''] }')
    seedWindowSeed = @('if ($seed -isnot [Collections.IDictionary]) { throw ''s8_campaign_refused: seed window'' }', 'if ($false) { throw ''s8_campaign_refused: seed window'' }')
    coverageReadable = @('$readable = @(@($Samples) | Where-Object { $_.readable -eq $true })', '$readable = @(@($Samples) | Where-Object { $true })')
    coverageFirst = @('if ([long]$readable[$i].requestUtc.UtcTicks -le [long]$From.UtcTicks) { $start = $i }', 'if ([long]$readable[$i].requestUtc.UtcTicks -lt [long]$From.UtcTicks) { $start = $i }')
    coverageLast = @('if ([long]$readable[$i].requestUtc.UtcTicks -le [long]$From.UtcTicks) { $start = $i }', 'if ([long]$readable[$i].requestUtc.UtcTicks -le [long]$From.UtcTicks -and $start -lt 0) { $start = $i }')
    coverageEmpty = @('if ($start -lt 0) { return $From }', 'if ($false) { return $From }')
    coverageGap = @('if ([long]$readable[$i].requestUtc.UtcTicks - [long]$previous.UtcTicks -gt [long]$gap) { break }', 'if ([long]$readable[$i].requestUtc.UtcTicks - [long]$previous.UtcTicks -ge [long]$gap) { break }')
    coverageThrough = @('if ([long]$previous.UtcTicks -ge [long]$Through.UtcTicks) { return $null }', 'if ([long]$previous.UtcTicks -gt [long]$Through.UtcTicks) { return $null }')
    coverageClamp = @('if ([long]$previous.UtcTicks -lt [long]$From.UtcTicks) { return $From }', 'if ($false) { return $From }')
    coverageApplied = @('if ($null -ne $uncovered) { return (New-VLiteS8CampaignOutcome ''INCOMPLETE'' "window not covered from $(Get-VLiteS8CampaignTimeText $uncovered)" $observations) }', 'if ($false) { return $null }')
    s801StopIncomplete = @('$live801 -is [Collections.Generic.List[object]] -and $live801.Count -gt 0) {', '$false) {')
    s801StopEvidence = @('foreach ($repetition in $live801) { Add-VLiteS8CampaignEvidence $byId[''S8-01''] $repetition }', '$null = $live801')
    campaignShell = @('shell = "$($PSVersionTable.PSEdition) $($PSVersionTable.PSVersion)"', 'shell = ''pwsh''')
    # The review of d511bed0. N1: a stop at S8-01 keeps a repetition's FAIL.
    s801StopFail = @('if ($failed.Count -gt 0) { $byId[''S8-01''].status = ''FAIL''', 'if ($false) { $byId[''S8-01''].status = ''FAIL''')
    s801StopFailOnly = @('$failed = @(@($live801) | Where-Object { [string]::Equals([string]$_.status, ''FAIL'', [StringComparison]::Ordinal) })', '$failed = @(@($live801) | Where-Object { $true })')
    # N2: S8-03 through the final sweep, which reads from phase 2's start.
    servingThrough = @('s803 = $lines.ToArray(); evidence = @($Holder.evidence); through = (Get-VLiteS8CampaignTimeText $polled) }', 's803 = $lines.ToArray(); evidence = @($Holder.evidence); through = (Get-VLiteS8CampaignTimeText (ConvertTo-VLiteS8CampaignTime $Context.notBeforeUtc)) }')
    s803Judged = @('$s803.row.observations.judged = [ordered]@{ by = ''the serving reads''', '$null = [ordered]@{ by = ''the serving reads''')
    s803SweepApplied = @('if ($null -ne $s801.observations.sweep) { Update-VLiteS8CampaignS803', 'if ($false) { Update-VLiteS8CampaignS803')
    s803SweepClaim = @('if (@($judged.claims).Count -gt 0) {', 'if ($false) {')
    s803SweepFailKeep = @('if (-not [string]::Equals([string]$Row.status, ''FAIL'', [StringComparison]::Ordinal)) {', 'if ($true) {')
    s803SweepCapped = @('} elseif (@($judged.capped).Count -gt 0 -and [string]::Equals([string]$Row.status, ''PASS'', [StringComparison]::Ordinal)) {', '} elseif ($false) {')
    s803SweepCappedPass = @('@($judged.capped).Count -gt 0 -and [string]::Equals([string]$Row.status, ''PASS'', [StringComparison]::Ordinal)) {', '@($judged.capped).Count -gt 0) {')
    s803SweepJudged = @('$Row.observations.judged = [ordered]@{ by = ''the final sweep''', '$null = [ordered]@{ by = ''the final sweep''')
    s803SweepLines = @('$Row.observations.sweep = [ordered]@{ lineCount', '$null = [ordered]@{ lineCount')
    s803SweepEvidence = @('    Add-VLiteS8CampaignEvidence $Row $Sweep', '    $null = $Sweep')
    sweepSince = @('$since = ConvertTo-VLiteS8CampaignTime $State.notBeforeUtc', '$since = $from')
    sweepReadSince = @('$script:VLiteS8CampaignMarkers.witness) $since $State.identity', '$script:VLiteS8CampaignMarkers.witness) $from $State.identity')
    sweep803Since = @('s803 = (Get-VLiteS8CampaignWindowVerdict $own $Since $Serving)', 's803 = (Get-VLiteS8CampaignWindowVerdict $own $First $Serving)')
    sweep803Serving = @('s803 = (Get-VLiteS8CampaignWindowVerdict $own $Since $Serving)', 's803 = (Get-VLiteS8CampaignWindowVerdict $own $Since $null)')
    # N4: each S8-04 bound on the side of the sample that proves it.
    s804SwapEarly = @('[long]$_.responseUtc.UtcTicks -lt $early', '[long]$_.requestUtc.UtcTicks -lt $early')
    s804SwapFrom = @('[long]$_.requestUtc.UtcTicks -ge $from -and', '[long]$_.responseUtc.UtcTicks -ge $from -and')
    s804SwapUntil = @('[long]$_.responseUtc.UtcTicks -le $until', '[long]$_.requestUtc.UtcTicks -le $until')
    s804SwapAfter = @('[long]$_.requestUtc.UtcTicks -ge $after', '[long]$_.responseUtc.UtcTicks -ge $after')
    # N5: X1 at each S8-01 call site (faultCatch, armGetCatch and replicasCatch above cover the fault, w0's revisions and its
    # replicas before the fault).
    gateCatch = @('$null = & $Seams.StepGate $fault', 'try { $null = & $Seams.StepGate $fault } catch { }')
    startClockCatch = @(('$start = ConvertTo-VLiteS8CampaignTime (& $Seams.Clock)' + "`n" + '    $repetition = [ordered]@{ fault = $Fault'), ('$start = ConvertTo-VLiteS8CampaignTime $(try { & $Seams.Clock } catch { [DateTimeOffset]::UtcNow })' + "`n" + '    $repetition = [ordered]@{ fault = $Fault'))
    drainDeadlineCatch = @('$deadline = [long](ConvertTo-VLiteS8CampaignTime (& $Seams.Clock)).AddSeconds($script:VLiteS8CampaignReplicaWaitSeconds).UtcTicks', '$deadline = [long](ConvertTo-VLiteS8CampaignTime $(try { & $Seams.Clock } catch { [DateTimeOffset]::UtcNow })).AddSeconds($script:VLiteS8CampaignReplicaWaitSeconds).UtcTicks')
    drainReplicasCatch = @(('$now = Get-VLiteS8CampaignReplicas (Invoke-VLiteS8CampaignSeam $repetition $Seams.ReadReplicas @{ role = ''w0''; revision = $revision.name }) $revision.name' + "`n" + '                if ($null -ne $now -and $now.Count -eq 0) { break }'), ('$now = Get-VLiteS8CampaignReplicas $(try { Invoke-VLiteS8CampaignSeam $repetition $Seams.ReadReplicas @{ role = ''w0''; revision = $revision.name } } catch { $null }) $revision.name' + "`n" + '                if ($null -ne $now -and $now.Count -eq 0) { break }'))
    drainClockCatch = @('if ([long](ConvertTo-VLiteS8CampaignTime (& $Seams.Clock)).UtcTicks -ge $deadline) { $repetition.reason = ''w0 kept a replica after deactivate''', 'if ([long](ConvertTo-VLiteS8CampaignTime $(try { & $Seams.Clock } catch { [DateTimeOffset]::UtcNow })).UtcTicks -ge $deadline) { $repetition.reason = ''w0 kept a replica after deactivate''')
    drainSleepCatch = @(('''w0 kept a replica after deactivate''; return $repetition }' + "`n" + '                & $Seams.Sleep $script:VLiteS8CampaignReplicaPollSeconds'), ('''w0 kept a replica after deactivate''; return $repetition }' + "`n" + '                try { & $Seams.Sleep $script:VLiteS8CampaignReplicaPollSeconds } catch { }'))
    faultClockCatch = @('$faultAt = ConvertTo-VLiteS8CampaignTime (& $Seams.Clock)', '$faultAt = ConvertTo-VLiteS8CampaignTime $(try { & $Seams.Clock } catch { [DateTimeOffset]::UtcNow })')
    windowReplicasCatch = @(('$now = Get-VLiteS8CampaignReplicas (Invoke-VLiteS8CampaignSeam $repetition $Seams.ReadReplicas @{ role = ''w0''; revision = $revision.name }) $revision.name' + "`n" + '        if ($null -ne $now) {'), ('$now = Get-VLiteS8CampaignReplicas $(try { Invoke-VLiteS8CampaignSeam $repetition $Seams.ReadReplicas @{ role = ''w0''; revision = $revision.name } } catch { $null }) $revision.name' + "`n" + '        if ($null -ne $now) {'))
    windowClockCatch = @('$clock = ConvertTo-VLiteS8CampaignTime (& $Seams.Clock)', '$clock = ConvertTo-VLiteS8CampaignTime $(try { & $Seams.Clock } catch { [DateTimeOffset]::UtcNow })')
    windowConsoleCatch = @('$read = Read-VLiteS8CampaignConsole $Seams $app @($script:VLiteS8CampaignMarkers.refusal, $script:VLiteS8CampaignMarkers.witness) $from $Context.identity -Holder $repetition', '$read = $(try { Read-VLiteS8CampaignConsole $Seams $app @($script:VLiteS8CampaignMarkers.refusal, $script:VLiteS8CampaignMarkers.witness) $from $Context.identity -Holder $repetition } catch { [ordered]@{ lines = @(); evidence = @() } })')
    windowSleepCatch = @(('if ([long]$clock.UtcTicks -ge $deadline) { break }' + "`n" + '        & $Seams.Sleep $script:VLiteS8CampaignReplicaPollSeconds'), ('if ([long]$clock.UtcTicks -ge $deadline) { break }' + "`n" + '        try { & $Seams.Sleep $script:VLiteS8CampaignReplicaPollSeconds } catch { }'))
    lastReplicasCatch = @('$last = Get-VLiteS8CampaignReplicas (Invoke-VLiteS8CampaignSeam $repetition $Seams.ReadReplicas @{ role = ''w0''; revision = $revision.name }) $revision.name', '$last = Get-VLiteS8CampaignReplicas $(try { Invoke-VLiteS8CampaignSeam $repetition $Seams.ReadReplicas @{ role = ''w0''; revision = $revision.name } } catch { $null }) $revision.name')
    gwArmGetCatch = @('$gwRevision = Get-VLiteS8CampaignRevision (Invoke-VLiteS8CampaignSeam $repetition $Seams.ArmGet @{ kind = ''revisions''; role = ''gw'' }) $gwApp $plan.image.reference', '$gwRevision = Get-VLiteS8CampaignRevision $(try { Invoke-VLiteS8CampaignSeam $repetition $Seams.ArmGet @{ kind = ''revisions''; role = ''gw'' } } catch { $null }) $gwApp $plan.image.reference')
    gwReplicasCatch = @('$gwReplicas = Get-VLiteS8CampaignReplicas (Invoke-VLiteS8CampaignSeam $repetition $Seams.ReadReplicas @{ role = ''gw''; revision = $gwRevision.name }) $gwRevision.name', '$gwReplicas = Get-VLiteS8CampaignReplicas $(try { Invoke-VLiteS8CampaignSeam $repetition $Seams.ReadReplicas @{ role = ''gw''; revision = $gwRevision.name } } catch { $null }) $gwRevision.name')
    sweepSleepCatch = @(('& $Seams.Sleep $script:VLiteS8CampaignConsolePollSeconds' + "`n" + '        $from = (ConvertTo-VLiteS8CampaignTime $faulted[0]'), ('try { & $Seams.Sleep $script:VLiteS8CampaignConsolePollSeconds } catch { }' + "`n" + '        $from = (ConvertTo-VLiteS8CampaignTime $faulted[0]'))
    sweepConsoleCatch = @('$read = Read-VLiteS8CampaignConsole $Seams "vha-s8-$($State.plan.runId)-w0" @($script:VLiteS8CampaignMarkers.refusal, $script:VLiteS8CampaignMarkers.witness) $since $State.identity -Holder $hold', '$read = $(try { Read-VLiteS8CampaignConsole $Seams "vha-s8-$($State.plan.runId)-w0" @($script:VLiteS8CampaignMarkers.refusal, $script:VLiteS8CampaignMarkers.witness) $since $State.identity -Holder $hold } catch { [ordered]@{ lines = @(); evidence = @() } })')
    # N7: T's epoch before an unrecorded journal.
    workUnrecordedEpoch = @('if ([Array]::IndexOf([string[]]@(''landed'', ''unrecorded''), [string]$work.outcome) -ge 0) {', 'if ([Array]::IndexOf([string[]]@(''landed''), [string]$work.outcome) -ge 0) {')
    faultRefused = @('if ($null -ne $code -and [long]$code -ge 400 -and [long]$code -le 499) {', 'if ($false) {')
    faultRefusedRange = @('[long]$code -ge 400 -and [long]$code -le 499) {', '[long]$code -ge 400 -and [long]$code -le 599) {')
    faultUnknown = @('if ($null -eq $code -or [Array]::IndexOf([long[]]@(200, 202, 204), [long]$code) -lt 0) {', 'if ($null -eq $code) {')
    faultAccepted = @('[Array]::IndexOf([long[]]@(200, 202, 204), [long]$code) -lt 0) {', '[Array]::IndexOf([long[]]@(200, 201, 202, 204), [long]$code) -lt 0) {')
    faultStop = @('throw "the $Fault fault''s outcome is unknown, so no further fault is sent"', 'return $repetition')
    faultDeactivateWait = @('if ($null -ne $now -and $now.Count -eq 0) { break }', 'break')
    faultNames = @('foreach ($replica in $before) { $null = $names.Add([string]$replica.name) }', '$null = $before')
    faultReadyBefore = @('foreach ($key in (Get-VLiteS8CampaignReady $before $null).list) { $null = $readyBefore.Add($key) }', '$null = $before')
    faultReadyNew = @('if ((Get-VLiteS8CampaignReady $now $readyBefore).new -gt 0) {', 'if ($false) {')
    faultReadyLast = @('if ($ready.new -gt 0) {', 'if ($false) {')
    faultKept = @('elseif ($ready.kept -gt 0) {', 'elseif ($false) {')
    faultReplicaWait = @('$script:VLiteS8CampaignReplicaWaitSeconds = 600', '$script:VLiteS8CampaignReplicaWaitSeconds = 300')
    faultFromU = @('$from = $start.AddSeconds(-$script:VLiteS8CampaignUncertaintySeconds)', '$from = $start')
    faultAfterU = @('$after = [long]$faultAt.AddSeconds($script:VLiteS8CampaignUncertaintySeconds).UtcTicks', '$after = [long]$faultAt.UtcTicks')
    faultConsolePoll = @('$next = [long]$clock.AddSeconds($script:VLiteS8CampaignConsolePollSeconds).UtcTicks', '$next = [long]$clock.UtcTicks')
    faultServing = @('$verdict = Get-VLiteS8CampaignWindowVerdict $read.lines $from $Context.servingAttempt', '$verdict = Get-VLiteS8CampaignWindowVerdict $read.lines $from $null')
    faultClaim = @('if (@($verdict.claims).Count -gt 0) { $repetition.status = ''FAIL''', 'if ($false) { $repetition.status = ''FAIL''')
    faultRefusalNew = @('Where-Object { -not $names.Contains([string]$_.replica) -and [long]$_.time.UtcTicks -gt $after -and', 'Where-Object { [long]$_.time.UtcTicks -gt $after -and')
    faultRefusalAfter = @('[long]$_.time.UtcTicks -gt $after -and', '[long]$_.time.UtcTicks -ge $after -and')
    faultRefusalIs = @('(Test-VLiteS8CampaignRefusalIs $_ $script:VLiteS8CampaignClaimed) })', '$true })')
    faultRefusalClose = @('if ($refusals.Count -gt 0) { $repetition.refusal = Get-VLiteS8CampaignObservation $refusals[0]; break }', '$null = $refusals')
    faultUncertainty = @('$script:VLiteS8CampaignUncertaintySeconds = 5', '$script:VLiteS8CampaignUncertaintySeconds = 0')
    faultCapped = @('elseif (@($verdict.capped).Count -gt 0) { $repetition.reason', 'elseif ($false) { $repetition.reason')
    # S8-01's window (the review of 73b32006).
    windowFrom = @('if ([long]$line.time.UtcTicks -lt [long]$From.UtcTicks) { continue }', 'if ($false) { continue }')
    windowFromEdge = @('-lt [long]$From.UtcTicks) { continue }', '-le [long]$From.UtcTicks) { continue }')
    windowServing = @('[string]::Equals([string]$line.event.nonce, [string]$Serving, [StringComparison]::Ordinal)) { continue }', '$false) { continue }')
    windowServingNonce = @('[string]::Equals([string]$line.event.nonce, [string]$Serving, [StringComparison]::Ordinal)) { continue }', '$true) { continue }')
    windowClaim = @('if (Test-VLiteS8CampaignClaim $line) { $claims.Add($line) }', 'if ($false) { $claims.Add($line) }')
    windowUnreadable = @('elseif ((Test-VLiteS8CampaignUnreadable $line ''witness'') -or (Test-VLiteS8CampaignMaybeClaim $line)) { $capped.Add($line) }', 'elseif (Test-VLiteS8CampaignMaybeClaim $line) { $capped.Add($line) }')
    windowMaybe = @('elseif ((Test-VLiteS8CampaignUnreadable $line ''witness'') -or (Test-VLiteS8CampaignMaybeClaim $line)) { $capped.Add($line) }', 'elseif (Test-VLiteS8CampaignUnreadable $line ''witness'') { $capped.Add($line) }')
    faultGwViolation = @('if ($null -ne $gwRevision.violation) {', 'if ($false) {')
    # campaign-driver.
    driverShape = @('if ($job -isnot [string] -or $list -isnot [array] -or @($list | Where-Object { $_ -isnot [string] }).Count -gt 0 -or $listed.ContainsKey($job)) {', 'if ($listed.ContainsKey($job)) {')
    driverCaseDup = @('-gt 0 -or $listed.ContainsKey($job)) {', '-gt 0) {')
    driverCaseMap = @('$listed = [Collections.Generic.Dictionary[string, object]]::new([StringComparer]::OrdinalIgnoreCase)', '$listed = [Collections.Generic.Dictionary[string, object]]::new([StringComparer]::Ordinal)')
    driverLatest = @('$latest[$record[''operationId'']] = $record', 'if (-not $latest.ContainsKey($record[''operationId''])) { $latest[$record[''operationId'']] = $record }')
    driverTerminal = @('[Array]::IndexOf([string[]]@(''Succeeded'', ''Failed''), [string]$record[''executionStatus'']) -lt 0', '[Array]::IndexOf([string[]]@(''Succeeded'', ''Failed'', ''Stopped''), [string]$record[''executionStatus'']) -lt 0')
    driverOne = @('if ($names.Count -ne 1 -or', 'if ($false -or')
    driverForeign = @('if (-not $startedJobs.Contains($job) -and @($listed[$job]).Count -gt 0) { $foreign.Add($job) }', '$null = $job')
    driverStartedCase = @('$startedJobs = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)', '$startedJobs = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)')
    driverNoStarts = @('if ($started.Count -eq 0) {', 'if ($false) {')
    driverUnlisted = @('if ($unlisted.Count -gt 0) {', 'if ($false) {')
    driverAbsent = @('-not ([string]::Equals([string]$record[''result''], ''Absent'', [StringComparison]::Ordinal) -and', '-not ($true -and')
    driverAbsentCase = @('[string]::Equals([string]$record[''result''], ''Absent'', [StringComparison]::Ordinal) -and', '[string]::Equals([string]$record[''result''], ''Absent'', [StringComparison]::OrdinalIgnoreCase) -and')
    driverCleanup = @('[string]::Equals([string]$record[''cleanupState''], ''Confirmed'', [StringComparison]::Ordinal))) { $unlisted.Add($job) }', '$true)) { $unlisted.Add($job) }')
    driverCleanupCase = @('[string]::Equals([string]$record[''cleanupState''], ''Confirmed'', [StringComparison]::Ordinal))) { $unlisted.Add($job) }', '[string]::Equals([string]$record[''cleanupState''], ''Confirmed'', [StringComparison]::OrdinalIgnoreCase))) { $unlisted.Add($job) }')
    driverFailFirst = @('if ($foreign.Count -gt 0) {', 'if ($foreign.Count -gt 0 -and $unknown.Count -eq 0) {')
    # Phase 2's own capacity-probe job (run E): known by the plan's exact ID, given by the campaign, and a listing of it
    # still judges it.
    driverProbe = @('} elseif ($null -ne $Probe -and [string]::Equals($job, $Probe, [StringComparison]::Ordinal)) {', '} elseif ($false) {')
    driverProbeCase = @('[string]::Equals($job, $Probe, [StringComparison]::Ordinal)) {', '[string]::Equals($job, $Probe, [StringComparison]::OrdinalIgnoreCase)) {')
    driverProbeShape = @('if ($null -ne $Probe -and ($Probe -isnot [string] -or $Probe.Length -eq 0)) {', 'if ($false) {')
    driverProbeEmpty = @('($Probe -isnot [string] -or $Probe.Length -eq 0)) {', '($Probe -isnot [string])) {')
    driverProbeListing = @('        if ($listed.ContainsKey($job)) {', '        if ($listed.ContainsKey($job) -and -not [string]::Equals($job, [string]$Probe, [StringComparison]::Ordinal)) {')
    driverProbePassed = @('$unreadable.ToArray() $probeJob) $driverHold.evidence', '$unreadable.ToArray()) $driverHold.evidence')
    driverProbeId = @('$probeJob = [string](Get-VLiteS8RunIds ([string]$state.plan[''runId''])).job', '$probeJob = [string](Get-VLiteS8RunIds ([string]$state.plan[''runId''])).apps[''w0'']')
    # The table's rows.
    rowsLanded = @('-or [Array]::IndexOf([string[]]$script:VLiteS8ScenarioPrerequisites, $item) -lt 0) { throw ''s8_campaign_refused: landed'' }', ') { throw ''s8_campaign_refused: landed'' }')
    rowsBlocked = @('$row.reason = ''blocked by decision 33(d)''', '$row.reason = ''blocked''')
    rowsCarried = @('''not-passed'' = ''NOT PASSED''', '''not-passed'' = ''NOT-PASSED''')
    rowsResidual = @('} elseif ($script:VLiteS8CampaignResiduals.Contains([string]$scenario.id)) {', '} elseif ($false) {')
    rowsWaiting = @('if ($waiting.Count -gt 0) { $row.status = ''NOT EXECUTED''; $row.reason = ''waits for '' + ($waiting -join '', '') }', '$null = $waiting')
    # Slice 2: the lines (amendment A) and their constants.
    reportMarker = @('$script:VLiteS8CampaignReportMarker = ''vlite.dd009-transfer-report/1''', '$script:VLiteS8CampaignReportMarker = ''vlite.dd009-transfer-report/2''')
    workMarker = @('$script:VLiteS8CampaignWorkMarker = ''vlite.dd009-drv-work/1''', '$script:VLiteS8CampaignWorkMarker = ''vlite.dd009-drv-work/2''')
    workOutcomes = @('$script:VLiteS8CampaignWorkOutcomes = @(''blocked'', ''transferred'', ''unknown'')', '$script:VLiteS8CampaignWorkOutcomes = @(''blocked'', ''transferred'', ''unknown'', ''landed'')')
    errorMarker = @('$script:VLiteS8CampaignErrorMarker = ''{"error":''', '$script:VLiteS8CampaignErrorMarker = ''{"error":"''')
    lineLength = @('$Line.Length -gt $script:VLiteS8CampaignLineMax -or', '$false -or')
    linePrintable = @('$Line -cmatch ''[^\x20-\x7e]'' -or', '$false -or')
    lineMarker = @('-not $Line.StartsWith($Marker + '' '', [StringComparison]::Ordinal)) { return $null }', '$false) { return $null }')
    lineCanonical = @('if (-not [string]::Equals($canonical, $json, [StringComparison]::Ordinal) -or', 'if ($false -or')
    lineSchema = @('-not [string]::Equals([string]$value[''schema''], $Marker, [StringComparison]::Ordinal)) { return $null }', '$false) { return $null }')
    # The run identity, the prefix, the operation ID and 23(d).
    identityValue = @('if ($Value[$pair[0]] -isnot [string] -or -not [string]::Equals($Value[$pair[0]], [string]$Identity[$pair[1]], [StringComparison]::Ordinal)) { return $false }', 'if ($Value[$pair[0]] -isnot [string]) { return $false }')
    prefixEmpty = @('if ($Prefix.Length -eq 0) { return $true }', 'if ($Prefix.Length -eq 0) { return $false }')
    prefixGrammar = @('if ($Prefix -cnotmatch ''\A(?:[A-Za-z0-9._-]+/)+\z'') { return $false }', 'if ($Prefix -cnotmatch ''\A(?:[A-Za-z0-9._-]*/)+\z'') { return $false }')
    prefixDot = @('if ([string]::Equals($component, ''.'', [StringComparison]::Ordinal) -or [string]::Equals($component, ''..'', [StringComparison]::Ordinal)) { return $false }', 'if ([string]::Equals($component, ''..'', [StringComparison]::Ordinal)) { return $false }')
    prefixDotDot = @('if ([string]::Equals($component, ''.'', [StringComparison]::Ordinal) -or [string]::Equals($component, ''..'', [StringComparison]::Ordinal)) { return $false }', 'if ([string]::Equals($component, ''.'', [StringComparison]::Ordinal)) { return $false }')
    opSchema = @('$script:VLiteS8CampaignOperationSchema = ''vlite.tenant-operation/1''', '$script:VLiteS8CampaignOperationSchema = ''vlite.tenant-operation/2''')
    opActor = @('$script:VLiteS8CampaignCliActor = ''cli:tenant-deployment''', '$script:VLiteS8CampaignCliActor = ''cli:tenant-deployments''')
    opKey = @('if ($Key -cnotmatch ''\A[A-Za-z0-9._-]{1,256}\z'') { throw ''s8_campaign_refused: idempotency key'' }', 'if ($false) { throw ''s8_campaign_refused: idempotency key'' }')
    opNul = @('$script:VLiteS8CampaignCliActor + [char]0 + $Key', '$script:VLiteS8CampaignCliActor + [char]10 + $Key')
    opLength = @('return (Get-VLiteS8Sha256 ([Text.Encoding]::UTF8.GetBytes($text))).Substring(0, 32)', 'return (Get-VLiteS8Sha256 ([Text.Encoding]::UTF8.GetBytes($text))).Substring(32, 32)')
    notActivated = @('$script:VLiteS8CampaignNotActivated = ''vlite.not-activated/1''', '$script:VLiteS8CampaignNotActivated = ''vlite.not-activated/2''')
    routeForm = @('if ($SeedReceiptDigest -cnotmatch ''\A[0-9a-f]{64}\z'') { throw ''s8_campaign_refused: seed receipt digest'' }', 'if ($false) { throw ''s8_campaign_refused: seed receipt digest'' }')
    routeLf = @('$script:VLiteS8CampaignNotActivated + "`n" + $SeedReceiptDigest', '$script:VLiteS8CampaignNotActivated + "`r`n" + $SeedReceiptDigest')
    # The seed receipt (batch 78): seed-receipt.json's exact bytes, their binding, and the intent that names them.
    seedSchemaValue = @('$script:VLiteS8CampaignSeedReceiptSchema = ''vlite.tenant-seed-receipt/1''', '$script:VLiteS8CampaignSeedReceiptSchema = ''vlite.tenant-seed-receipt/2''')
    seedMembers = @('''lineage'', ''database_digest'')', '''lineage'')')
    seedScopeForm = @('try { Assert-VLiteS8C4Schema $scope ''scope'' } catch { throw $refusal }', '$null = $scope')
    seedTenant = @('-not [string]::Equals([string]$scope[''tenant_id''], $TenantId, [StringComparison]::Ordinal) -or $Identity', '$false -or $Identity')
    seedIdentityType = @('$TenantId, [StringComparison]::Ordinal) -or $Identity -isnot [Collections.IDictionary] -or', '$TenantId, [StringComparison]::Ordinal) -or')
    seedIdentity = @('-not (Test-VLiteS8CampaignIdentity $scope $Identity) -or', '$false -or')
    seedReceiptType = @('$receipt -isnot [Collections.IDictionary] -or $receipt[''bytes''] -isnot [byte[]] -or', '$false -or')
    seedIntentType = @('$intent -isnot [Collections.IDictionary] -or $intent[''bytes''] -isnot [byte[]] -or', '$false -or')
    seedName = @('-not [string]::Equals([string]$receipt[''name''], "$($scope[''authority''][''prefix''])seed-origins/v1/$TenantId/seed-receipt.json", [StringComparison]::Ordinal)) {', '$false) {')
    seedDecode = @('$strict = [Text.UTF8Encoding]::new($false, $true)', '$strict = [Text.UTF8Encoding]::new($false, $false)')
    seedOperationForm = @('$value[''operation_id''] -cnotmatch ''\A[0-9a-f]{32}\z''', '$value[''operation_id''] -cnotmatch ''\A[0-9a-fA-F]{31,32}\z''')
    seedConfigurationForm = @('$value[''configuration_digest''] -cnotmatch ''\A[0-9a-f]{64}\z''', '$value[''configuration_digest''] -cnotmatch ''\A[0-9a-fA-F]{63,64}\z''')
    seedDatabaseForm = @('$value[''database_digest''] -cnotmatch ''\A[0-9a-f]{64}\z''', '$value[''database_digest''] -cnotmatch ''\A[0-9a-fA-F]{63,64}\z''')
    seedEngineHead = @('if ($text.StartsWith($head, [StringComparison]::Ordinal) -and $text.EndsWith(', 'if ($text.EndsWith(')
    seedEngineTail = @(' -and $text.EndsWith($tail, [StringComparison]::Ordinal)) {', ') {')
    seedEngineLf = @('$value[''database_digest''] + ''"}'' + "`n"', '$value[''database_digest''] + ''"}'' + "`r`n"')
    seedLineageLong = @('$lineage = [UInt64]0', '$lineage = [Int64]0', '-not [UInt64]::TryParse(', '-not [Int64]::TryParse(')
    seedLineageZero = @('$digits -cnotmatch ''\A[1-9][0-9]{0,19}\z''', '$digits -cnotmatch ''\A(?:0|[1-9][0-9]{0,19})\z''')
    seedLineageLeadingZero = @('$digits -cnotmatch ''\A[1-9][0-9]{0,19}\z''', '$digits -cnotmatch ''\A[0-9]{1,20}\z''')
    seedLineageHex = @('-not [string]::Equals($lineage.ToString(''x16'', [Globalization.CultureInfo]::InvariantCulture), [string]$Identity[''lineage''], [StringComparison]::Ordinal)) {', '$false) {')
    seedLineagePad = @('$lineage.ToString(''x16'', [Globalization.CultureInfo]::InvariantCulture)', '$lineage.ToString(''x'', [Globalization.CultureInfo]::InvariantCulture)')
    seedLineageDouble = @('-not [string]::Equals($lineage.ToString(''x16'', [Globalization.CultureInfo]::InvariantCulture), [string]$Identity[''lineage''], [StringComparison]::Ordinal)) {',
        '[double]$digits -ne [double][UInt64]::Parse([string]$Identity[''lineage''], [Globalization.NumberStyles]::AllowHexSpecifier)) {')
    seedDigestNoLf = @('$digest = Get-VLiteS8Sha256 $receipt[''bytes'']', '$digest = Get-VLiteS8Sha256 ([Text.Encoding]::UTF8.GetBytes($text.TrimEnd("`n")))')
    seedDigestUtf16 = @('$digest = Get-VLiteS8Sha256 $receipt[''bytes'']', '$digest = Get-VLiteS8Sha256 ([Text.Encoding]::Unicode.GetBytes($text))')
    # The same two with the intent's binding gone, so only run B's golden digest can kill them (F5).
    seedDigestNoLfUnbound = @('$digest = Get-VLiteS8Sha256 $receipt[''bytes'']', '$digest = Get-VLiteS8Sha256 ([Text.Encoding]::UTF8.GetBytes($text.TrimEnd("`n")))',
        ('-not [string]::Equals((ConvertTo-VLiteS8Canonical $named[''seed_receipt'']), (ConvertTo-VLiteS8Canonical ([ordered]@{ etag = $receipt[''etag'']; name = $receipt[''name'']; sha256 = $digest })),' + "`n" + '            [StringComparison]::Ordinal)) {'), '$false) {')
    seedDigestUtf16Unbound = @('$digest = Get-VLiteS8Sha256 $receipt[''bytes'']', '$digest = Get-VLiteS8Sha256 ([Text.Encoding]::Unicode.GetBytes($text))',
        ('-not [string]::Equals((ConvertTo-VLiteS8Canonical $named[''seed_receipt'']), (ConvertTo-VLiteS8Canonical ([ordered]@{ etag = $receipt[''etag'']; name = $receipt[''name'']; sha256 = $digest })),' + "`n" + '            [StringComparison]::Ordinal)) {'), '$false) {')
    intentMembers = @('$script:VLiteS8CampaignSeedIntentMembers = @(''schema'', ''tenant_id'', ''installation_id'', ''scope_id'', ''seed_id'',', '$script:VLiteS8CampaignSeedIntentMembers = @(''schema'', ''tenant_id'', ''installation_id'', ''scope_id'',')
    intentSchema = @('$script:VLiteS8CampaignSeedIntentSchema = ''vlite.seed-absent-intent/1''', '$script:VLiteS8CampaignSeedIntentSchema = ''vlite.seed-absent-intent/2''')
    intentSchemaType = @('$named[''schema''] -isnot [string] -or', '$false -or')
    intentSchemaValue = @('-not [string]::Equals($named[''schema''], $script:VLiteS8CampaignSeedIntentSchema, [StringComparison]::Ordinal) -or', '$false -or')
    intentRef = @(('-not [string]::Equals((ConvertTo-VLiteS8Canonical $named[''seed_receipt'']), (ConvertTo-VLiteS8Canonical ([ordered]@{ etag = $receipt[''etag'']; name = $receipt[''name'']; sha256 = $digest })),' + "`n" + '            [StringComparison]::Ordinal)) {'), '$false) {')
    intentRefEtag = @('etag = $receipt[''etag'']; name', 'etag = $named[''seed_receipt''][''etag'']; name')
    # transfer-report's line.
    reportCode = @('$null -ne $value[''code''] -or $value[''schema''] -isnot [string] -or', '$value[''schema''] -isnot [string] -or')
    reportSchemaType = @('$value[''schema''] -isnot [string] -or', '$false -or')
    reportProfileType = @('$value[''profile''] -isnot [string] -or -not', '-not')
    reportProfile = @('-not [string]::Equals($value[''profile''], ''disposable-v1'', [StringComparison]::Ordinal) -or', '$false -or')
    reportTenantIdType = @('$value[''tenant_id''] -isnot [string] -or -not', '-not')
    reportTenantId = @(('-not [string]::Equals($value[''tenant_id''], $TenantId, [StringComparison]::Ordinal) -or' + "`n" + '        $tenant -isnot [Collections.IDictionary]'), ('$false -or' + "`n" + '        $tenant -isnot [Collections.IDictionary]'))
    reportTenantKeys = @('-not [string]::Equals((Get-VLiteS8SortedKeys $tenant), ''reserved,routed'', [StringComparison]::Ordinal) -or', '$false -or')
    reportReservedType = @('$tenant[''reserved''] -isnot [bool] -or $tenant[''reserved''] -or', '$tenant[''reserved''] -or')
    reportReserved = @('$tenant[''reserved''] -isnot [bool] -or $tenant[''reserved''] -or', '$tenant[''reserved''] -isnot [bool] -or')
    reportRoutedType = @('$tenant[''routed''] -isnot [bool] -or $tenant[''routed''] -or', '$tenant[''routed''] -or')
    reportRouted = @('$tenant[''routed''] -isnot [bool] -or $tenant[''routed''] -or', '$tenant[''routed''] -isnot [bool] -or')
    reportAckKeys = @('-not [string]::Equals((Get-VLiteS8SortedKeys $ack), ''expected_epoch,expected_revision,report_id'', [StringComparison]::Ordinal) -or', '$false -or')
    reportAckEpochType = @('$ack[''expected_epoch''] -isnot [string] -or -not', '-not')
    reportAckEpoch = @('-not [string]::Equals($ack[''expected_epoch''], ''1'', [StringComparison]::Ordinal) -or', '$false -or')
    reportAckRevision = @('$ack[''expected_revision''] -isnot [string] -or $ack[''expected_revision''] -cnotmatch ''\A[0-9a-f]{32}\z'' -or', '$ack[''expected_revision''] -isnot [string] -or')
    reportAckId = @('$ack[''report_id''] -isnot [string] -or $ack[''report_id''] -cnotmatch ''\A[0-9a-f]{64}\z'' -or', '$ack[''report_id''] -isnot [string] -or')
    reportTargetKeys = @('-not [string]::Equals((Get-VLiteS8SortedKeys $target), ($script:VLiteS8CampaignReportTarget -join '',''), [StringComparison]::Ordinal) -or', '$false -or')
    reportTargetIdentity = @('-not (Test-VLiteS8CampaignIdentity $target $Identity) -or', '$false -or')
    reportStoreId = @('$target[''authority_store_id''] -isnot [string] -or $target[''authority_store_id''] -cnotmatch ''\A[\x21-\x7e]{1,512}\z'' -or', '$target[''authority_store_id''] -isnot [string] -or')
    reportPrefix = @('-not (Test-VLiteS8CampaignPrefix $target[''authority_prefix'']) -or', '$false -or')
    reportGenerationType = @('$target[''lifecycle_generation''] -isnot [string] -or -not', '-not')
    reportGeneration = @('-not [string]::Equals($target[''lifecycle_generation''], ''1'', [StringComparison]::Ordinal) -or', '$false -or')
    # R-AUDIT-F6: the nested report is exactly the loss report, as the bootstrap's report_from writes it.
    reportLossMembers = @('$script:VLiteS8CampaignLossReportMembers = @(''archive_status'', ', '$script:VLiteS8CampaignLossReportMembers = @(')
    reportMembers = @('-not [string]::Equals((Get-VLiteS8SortedKeys $report), ($script:VLiteS8CampaignLossReportMembers -join '',''), [StringComparison]::Ordinal) -or', '$false -or')
    reportMemberCount = @('$report.PSBase.Count -ne $script:VLiteS8CampaignLossReportMembers.Count -or', '$false -or')
    reportArchiveStatus = @('$null -ne $report[''archive_status''] -or ', '')
    reportArchivedAt = @('$null -ne $report[''archived_unix_ms''] -or ', '')
    reportObservation = @('$null -ne $report[''observation''] -or', '$false -or')
    reportLoss = @('-not [string]::Equals((ConvertTo-VLiteS8Canonical $report[''loss'']), ''{"kind":"unknown"}'', [StringComparison]::Ordinal) -or', '$false -or')
    reportLossCase = @('''{"kind":"unknown"}'', [StringComparison]::Ordinal)', '''{"kind":"unknown"}'', [StringComparison]::OrdinalIgnoreCase)')
    reportIdType = @('$report[''report_id''] -isnot [string] -or -not', '-not')
    reportId = @('-not [string]::Equals($report[''report_id''], $ack[''report_id''], [StringComparison]::Ordinal) -or', '$false -or')
    reportEpochType = @('($report[''epoch''] -isnot [int] -and $report[''epoch''] -isnot [long]) -or', '$false -or')
    reportEpoch = @('[long]$report[''epoch''] -ne 1 -or', '[long]$report[''epoch''] -lt 1 -or')
    reportRevisionType = @('$report[''revision''] -isnot [string] -or -not', '-not')
    reportRevision = @('-not [string]::Equals($report[''revision''], $ack[''expected_revision''], [StringComparison]::Ordinal) -or', '$false -or')
    reportScopeType = @('$report[''scope_id''] -isnot [string] -or -not', '-not')
    reportScope = @('-not [string]::Equals($report[''scope_id''], $target[''scope_id''], [StringComparison]::Ordinal) -or', '$false -or')
    reportLineageType = @('$report[''lineage''] -isnot [string] -or -not', '-not')
    reportLineage = @('-not [string]::Equals($report[''lineage''], $target[''lineage''], [StringComparison]::Ordinal)) {', '$false) {')
    # xfer's TransferRequest.
    requestRunIds = @('try { $ids = Get-VLiteS8RunIds ([string]$Plan.runId) } catch { throw ''s8_campaign_refused: transfer request'' }', '$ids = Get-VLiteS8RunIds ([string]$Plan.runId)')
    requestTenant = @('$Plan.tenantId -isnot [string] -or $Plan.tenantId -cnotmatch ''\A[0-9a-f]{32}\z'' -or', '$Plan.tenantId -isnot [string] -or')
    requestEnvironmentType = @('$environment -isnot [string] -or -not', '-not')
    requestEnvironment = @('-not [string]::Equals($environment, $script:VLiteS8EnvironmentId, [StringComparison]::OrdinalIgnoreCase) -or', '$false -or')
    requestRoute = @('$RouteReceiptDigest -cnotmatch ''\A[0-9a-f]{64}\z'' -or $Key', '$Key')
    requestKey = @('-or $Key -cnotmatch ''\A[A-Za-z0-9._-]{1,256}\z'') {', ') {')
    # R-AUDIT-F4: the request carries the plan's spelling of the environment, not the harness's.
    requestEnvValue = @('environment_resource_id = $script:VLiteS8EnvironmentId;', 'environment_resource_id = $environment;')
    requestTargetId = @('target_id = "vha-s8-$($Plan.runId)-w0" }', 'target_id = "vha-s8-$($Plan.runId)-gw" }')
    # work's drv line and its outcome.
    workAttemptForm = @('($null -ne $attempt -and ($attempt -isnot [string] -or $attempt -cnotmatch ''\A[A-Za-z0-9._-]{1,128}\z'')) -or', '$false -or')
    workCodeForm = @('($null -ne $code -and ($code -isnot [string] -or $code -cnotmatch ''\A[a-z0-9_]{1,64}\z'')) -or', '$false -or')
    workOperationForm = @('($null -ne $operation -and ($operation -isnot [string] -or $operation -cnotmatch ''\A[0-9a-f]{32}\z'')) -or', '$false -or')
    workOutcomeForm = @('($null -ne $outcome -and [Array]::IndexOf([string[]]$script:VLiteS8CampaignWorkOutcomes, [string]$outcome) -lt 0) -or', '$false -or')
    workTenantForm = @('($null -ne $tenant -and ($tenant -isnot [string] -or $tenant -cnotmatch ''\A[0-9a-f]{32}\z'')) -or', '$false -or')
    workAttemptXor = @('(($null -eq $attempt) -xor ($null -eq $operation)) -or', '$false -or')
    workNullCode = @('($null -eq $code -and ($null -eq $operation -or $null -eq $outcome -or $null -eq $tenant)) -or', '$false -or')
    workEarly = @('($null -eq $operation -and ($null -eq $code -or $null -ne $outcome -or $null -ne $tenant -or $null -ne $transfer))) {', '$false) {')
    workTransferKeys = @('-not [string]::Equals((Get-VLiteS8SortedKeys $transfer), ($script:VLiteS8CampaignWorkTransfer -join '',''), [StringComparison]::Ordinal) -or', '$false -or')
    workTransferOutcome = @('-not [string]::Equals([string]$outcome, ''transferred'', [StringComparison]::Ordinal) -or', '$false -or')
    workEndedType = @('$transfer[''ended''] -isnot [bool] -or $transfer[''journal_recorded'']', '$transfer[''journal_recorded'']')
    workJournalType = @(' -or $transfer[''journal_recorded''] -isnot [bool] -or', ' -or')
    workEpochType = @('($transfer[''epoch''] -isnot [int] -and $transfer[''epoch''] -isnot [long]) -or', '$false -or')
    workEpoch = @('[long]$transfer[''epoch''] -lt 1 -or', '[long]$transfer[''epoch''] -lt 0 -or')
    workPhaseTwo = @('$transfer[''phase_two_operation_id''] -isnot [string] -or $transfer[''phase_two_operation_id''] -cnotmatch ''\A[0-9a-f]{64}\z'' -or', '$transfer[''phase_two_operation_id''] -isnot [string] -or')
    workReceipt = @('$transfer[''receipt_digest''] -isnot [string] -or $transfer[''receipt_digest''] -cnotmatch ''\A[0-9a-f]{64}\z'' -or', '$transfer[''receipt_digest''] -isnot [string] -or')
    workPending = @('($null -ne $transfer[''suffix_pending''] -and ($transfer[''suffix_pending''] -isnot [string] -or $transfer[''suffix_pending''] -cnotmatch ''\A[\x20-\x7e]{1,256}\z'')))) {', '$false)) {')
    outcomeTerminal = @('if (-not $succeeded -and -not [string]::Equals($status, ''Failed'', [StringComparison]::Ordinal)) {', 'if ($false) {')
    outcomeFound = @('if ($Read -isnot [Collections.IDictionary] -or -not [string]::Equals([string]$Read[''status''], ''Found'', [StringComparison]::Ordinal) -or', 'if ($Read -isnot [Collections.IDictionary] -or')
    outcomeOneLine = @('if (@($Read[''lines''].PSBase.Keys).Count -eq 1) { $value = ConvertFrom-VLiteS8CampaignWork $Read[''lines''][$script:VLiteS8CampaignWorkMarker] }', '$value = ConvertFrom-VLiteS8CampaignWork $Read[''lines''][$script:VLiteS8CampaignWorkMarker]')
    outcomeExit = @('if ($succeeded -xor ($null -eq $value[''code''])) {', 'if ($false) {')
    outcomeOperation = @('if (($null -ne $value[''operation_id''] -and -not [string]::Equals([string]$value[''operation_id''], $OperationId, [StringComparison]::Ordinal)) -or', 'if ($false -or')
    outcomeTenant = @('($null -ne $value[''tenant_id''] -and -not [string]::Equals([string]$value[''tenant_id''], $TenantId, [StringComparison]::Ordinal))) {', '$false) {')
    outcomeRefused = @('if ($null -eq $value[''outcome'']) { $result.outcome = ''refused''', 'if ($false) { $result.outcome = ''refused''')
    outcomeNoT = @('if ($null -eq $value[''transfer'']) { $result.reason = ''its drv-work line says transferred without T''; return $result }', 'if ($false) { $result.reason = ''its drv-work line says transferred without T''; return $result }')
    outcomeJournal = @('if (-not $value[''transfer''][''journal_recorded'']) {', 'if ($false) {')
    outcomeBlocked = @('if ([string]::Equals($result.outcome, ''blocked'', [StringComparison]::Ordinal)) { $result.reason = ''T was not dispatched and cannot be'' }', 'if ($false) { $result.reason = ''T was not dispatched and cannot be'' }')
    # AD-C9: a refused xfer's or stage's line, and its verdict.
    stepQueryGrammar = @('try { Assert-VLiteS8LogExecution $JobName $ExecutionName } catch { throw ''s8_campaign_refused: step query'' }', '$null = $JobName')
    stepRowShape = @('if ($row -isnot [Collections.IDictionary]) { throw ''s8_campaign_refused: step row'' }', 'if ($false) { throw ''s8_campaign_refused: step row'' }')
    stepRowColumns = @('if ($row[$column] -isnot [string]) { throw ''s8_campaign_refused: step row'' }', 'if ($false) { throw ''s8_campaign_refused: step row'' }')
    stepRowEnv = @(('-not [string]::Equals($row[''_ResourceId''], $script:VLiteS8EnvironmentId, [StringComparison]::OrdinalIgnoreCase) -or' + "`n" + '            -not [string]::Equals($row[''JobName''], $JobName, [StringComparison]::Ordinal) -or'), ('$false -or' + "`n" + '            -not [string]::Equals($row[''JobName''], $JobName, [StringComparison]::Ordinal) -or'))
    stepRowJob = @('-not [string]::Equals($row[''JobName''], $JobName, [StringComparison]::Ordinal) -or', '$false -or')
    stepRowExecution = @('-not $row[''ContainerGroupName''].StartsWith($ExecutionName + ''-'', [StringComparison]::Ordinal) -or', '$false -or')
    stepRowReplica = @('$row[''ContainerGroupName''].Length -le $ExecutionName.Length + 1) {', '$false) {')
    stepErrorMarker = @('if (-not $log.StartsWith($script:VLiteS8CampaignErrorMarker, [StringComparison]::Ordinal)) { continue }', 'if ($false) { continue }')
    stepErrorType = @('if ($null -ne $value -and $value[''error''] -is [string]) {', 'if ($null -ne $value) {')
    stepErrorCode = @('$match = [regex]::Match($value[''error''], ''\A([a-z0-9_]{1,64}): '')', '$match = [regex]::Match($value[''error''], ''\A([A-Za-z0-9_]{1,64}): '')')
    stepTwo = @('if ($unreadable -or $codes.Count -gt 1) {', 'if ($unreadable) {')
    stepPollStop = @('if (-not [string]::Equals($found.status, ''None'', [StringComparison]::Ordinal) -or', 'if ($false -or')
    stepLineWait = @('$script:VLiteS8CampaignStepLineWaitSeconds = 900', '$script:VLiteS8CampaignStepLineWaitSeconds = 600')
    retryLater = @('$script:VLiteS8CampaignRetryLater = @(''admin_dir_busy'', ''drv_request_missing'', ''drv_request_unavailable'')', '$script:VLiteS8CampaignRetryLater = @(''drv_request_missing'', ''drv_request_unavailable'')')
    indeterminateList = @('return ([Array]::IndexOf([string[]]$script:VLiteS8CampaignRetryLater, $Code) -ge 0 -or $Code -cmatch', 'return ($Code -cmatch')
    indeterminateSuffix = @(' -or $Code -cmatch ''_(?:unavailable|indeterminate)\z'')', ')')
    indeterminateAnchor = @('''_(?:unavailable|indeterminate)\z''', '''_(?:unavailable|indeterminate)''')
    verdictNone = @('if ([string]::Equals([string]$Refusal.status, ''None'', [StringComparison]::Ordinal)) {', 'if ($false) {')
    verdictFound = @('if (-not [string]::Equals([string]$Refusal.status, ''Found'', [StringComparison]::Ordinal)) {', 'if ($false) {')
    verdictRetry = @('return [ordered]@{ retry = $true; status = ''INCOMPLETE''', 'return [ordered]@{ retry = $false; status = ''INCOMPLETE''')
    # The request steps and w0's readiness (AD-C10, R-C3).
    attempts = @('$script:VLiteS8CampaignAttempts = 2', '$script:VLiteS8CampaignAttempts = 1')
    requestGate = @('$null = & $Seams.StepGate $Step', '$null = $Step')
    requestRecorded = @('    $Steps.Add($record)', '    $null = $record')
    requestResultStep = @('if ($result -isnot [Collections.IDictionary] -or -not [string]::Equals([string]$result[''step''], $Step, [StringComparison]::Ordinal) -or', 'if ($result -isnot [Collections.IDictionary] -or')
    requestResultN = @('($result[''n''] -isnot [int] -and $result[''n''] -isnot [long]) -or $result[''n''] -lt 0 -or $result[''n''] -gt 9 -or', '$false -or')
    requestResultFields = @('$result[''job''] -isnot [string] -or $result[''execution''] -isnot [string] -or $result[''status''] -isnot [string]) {', '$false) {')
    readyRevision = @('if ($null -eq $revision -or $null -ne $revision.violation) {', 'if ($null -eq $revision) {')
    readyAny = @('$ready = ($null -ne $replicas -and @($replicas | Where-Object { @($_.containers | Where-Object { $_.ready -eq $true }).Count -gt 0 }).Count -gt 0)', '$ready = ($null -ne $replicas -and @($replicas | Where-Object { @($_.containers | Where-Object { $null -ne $_.ready }).Count -gt 0 }).Count -gt 0)')
    readyFirst = @('if ($ready -and $null -eq $firstReady) { $firstReady = $response }', 'if ($ready) { $firstReady = $response }')
    readyStop = @('if ($ready -and [long]$request.UtcTicks -ge [long]$firstReady.AddSeconds(2 * $script:VLiteS8CampaignUncertaintySeconds).UtcTicks) { break }', 'if ($ready) { break }')
    readyDeadline = @('if ([long]$response.UtcTicks -ge $deadline) { break }', 'if ([long]$response.UtcTicks -gt $deadline) { break }')
    readySeconds = @('$script:VLiteS8CampaignReadinessSeconds = 2', '$script:VLiteS8CampaignReadinessSeconds = 3')
    readyWait = @('$script:VLiteS8CampaignReadyWaitSeconds = 900', '$script:VLiteS8CampaignReadyWaitSeconds = 600')
    # The transfer: xfer, work, stage and the suffix.
    xferAccepted = @('$attempt.record.outcome = ''accepted''; $accepted = $true; break', '$attempt.record.outcome = ''accepted''; $accepted = $false; break')
    xferTerminal = @('$attempt.record.outcome = ''unknown''; $transfer.reason = ''xfer''''s execution has no terminal status''; return $transfer', '$attempt.record.outcome = ''unknown''')
    xferRetry = @(('        if (-not $verdict.retry) { break }' + "`n" + '    }' + "`n" + '    if (-not $accepted)'), ('        break' + "`n" + '    }' + "`n" + '    if (-not $accepted)'))
    xferVerdict = @('if (-not $accepted) { $transfer.status = $verdict.status;', 'if (-not $accepted) { $transfer.status = ''FAIL'';')
    workReadiness = @('if ([Array]::IndexOf([string[]]@(''Succeeded'', ''Failed''), [string]$attempt.result[''status'']) -ge 0) {', '$null = $attempt; if ($true) {')
    workRetryRefused = @('if (-not ([string]::Equals($work.outcome, ''refused'', [StringComparison]::Ordinal) -and', 'if (-not ($true -and')
    workRetryCode = @('(Test-VLiteS8CampaignIndeterminate $work.code))) { break }', '$true)) { break }')
    # F13a: before the fix, only S5's retry-later codes took the next n.
    workRetryLaterOnly = @('(Test-VLiteS8CampaignIndeterminate $work.code))) { break }', '[Array]::IndexOf([string[]]$script:VLiteS8CampaignRetryLater, [string]$work.code) -ge 0)) { break }')
    workUnrecordedWhere = @('if ([Array]::IndexOf([string[]]@(''landed'', ''unrecorded''), [string]$work.outcome) -ge 0) {', 'if ([Array]::IndexOf([string[]]@(''landed''), [string]$work.outcome) -ge 0) {')
    workVerdictBlocked = @('if ([string]::Equals($work.outcome, ''blocked'', [StringComparison]::Ordinal) -or', 'if ($false -or')
    workVerdictRefused = @('([string]::Equals($work.outcome, ''refused'', [StringComparison]::Ordinal) -and -not (Test-VLiteS8CampaignIndeterminate $work.code))) { $transfer.status = ''FAIL'' }', '$false) { $transfer.status = ''FAIL'' }')
    workEpochTwo = @('if ([long]$transfer.epoch -ne 2) {', 'if ($false) {')
    stageCatch = @('try { $stage = ConvertFrom-VLiteS8C4StageLine ([string[]]@($read[''lines''][$script:VLiteS8CampaignStageMarker])) $State.binding $State.operationId } catch { $stage = $null }', '$stage = ConvertFrom-VLiteS8C4StageLine ([string[]]@($read[''lines''][$script:VLiteS8CampaignStageMarker])) $State.binding $State.operationId')
    stageTerminal = @('if (-not [string]::Equals($status, ''Failed'', [StringComparison]::Ordinal)) { $attempt.record.outcome = ''unknown''; $transfer.suffixState = ''stage unknown''; break }', 'if ($false) { $attempt.record.outcome = ''unknown''; $transfer.suffixState = ''stage unknown''; break }')
    stageRetry = @(('        $transfer.suffixState = $verdict.reason' + "`n" + '        if (-not $verdict.retry) { break }'), ('        $transfer.suffixState = $verdict.reason' + "`n" + '        break'))
    suffixRouteEpoch = @('$State.lineage $transfer.epoch $State.appResourceId', '$State.lineage 3 $State.appResourceId')
    suffixLive = @('if ($packet -isnot [Collections.IDictionary] -or $packet[''Ref''] -isnot [Collections.IDictionary] -or $packet[''Bytes''] -isnot [byte[]] -or', 'if ($false -or')
    suffixFence = @('suffix_fence = [long]$stage.fence;', 'suffix_fence = [long]$stage.fence + 1;')
    suffixRefusedState = @('if ([string]::Equals($suffix.outcome, ''refused'', [StringComparison]::Ordinal)) { $transfer.suffixState = "suffix refused $($suffix.code)" }', 'if ($false) { $transfer.suffixState = "suffix refused $($suffix.code)" }')
    suffixPending = @('if ($null -ne $line[''suffix_pending'']) { $transfer.suffixState = [string]$line[''suffix_pending''] }', 'if ($false) { $transfer.suffixState = [string]$line[''suffix_pending''] }')
    suffixEnded = @('elseif ($line[''ended'']) { $transfer.suffixState = ''ended'' }', 'elseif ($false) { $transfer.suffixState = ''ended'' }')
    # F12 (coordinator ruling, 2026-12-09): the suffix's own failures are contained; its Unknown start or status still stops.
    f12Prepare = @('$transfer.suffixState = "suffix $phase failed: $($_.Exception.Message)"', 'throw')
    f12Phase = @('$phase = ''live''', '$null = ''live''')
    f12PrepareRecord = @('$Steps.Add([ordered]@{ step = ''suffix''; n = $null;', '$null = ([ordered]@{ step = ''suffix''; n = $null;')
    f12PrepareReturn = @(('            reason = $transfer.suffixState; evidence = @(); collections = $collections })' + "`n" + '        return $transfer'), '            reason = $transfer.suffixState; evidence = @(); collections = $collections })')
    f12ReadTerminal = @('if ([Array]::IndexOf([string[]]@(''Succeeded'', ''Failed''), [string]$attempt.result[''status'']) -lt 0) { throw }', 'if ($false) { throw }')
    f12Read = @('$attempt.record.outcome = ''failed''; $attempt.record.reason = "suffix read failed: $($_.Exception.Message)"', 'throw')
    f12Start = @('    $attempt = Invoke-VLiteS8CampaignRequest $Seams ''suffix'' $values $Steps $collections', '    try { $attempt = Invoke-VLiteS8CampaignRequest $Seams ''suffix'' $values $Steps $collections } catch { $transfer.suffixState = "suffix start failed: $($_.Exception.Message)"; return $transfer }')
    # Batch 80 (coordinator ruling 3, 2026-12-09): the suffix's live packet is fresh by the campaign's clock before its
    # request step, or collected again at most twice; three stale ones are contained, and a stale one is never dispatched.
    suffixUnguarded = @('if ([string]::Equals($check.verdict, ''fresh'', [StringComparison]::Ordinal)) { $live = $packet }', 'if ($true) { $live = $packet }')
    suffixRecollectOff = @('elseif ($collections.Count -gt [int]$script:VLiteS8C4LiveRecollections) { throw', 'else { throw')
    suffixUnbounded = @('elseif ($collections.Count -gt [int]$script:VLiteS8C4LiveRecollections) { throw', 'elseif ($false) { throw')
    suffixRecollectBound = @('elseif ($collections.Count -gt [int]$script:VLiteS8C4LiveRecollections) { throw', 'elseif ($collections.Count -gt ([int]$script:VLiteS8C4LiveRecollections + 1)) { throw')
    suffixLiveSha = @('-not [string]::Equals((Get-VLiteS8Sha256 $packet[''Bytes'']), [string]$packet[''Ref''][''raw_sha256''], [StringComparison]::Ordinal)) {', '$false) {')
    suffixClockOnce = @(('        $live = $null' + "`n" + '        while ($null -eq $live) {'), ('        $live = $null; $suffixClock = & $Seams.Clock' + "`n" + '        while ($null -eq $live) {'),
        '$check = Get-VLiteS8C4LiveCheck $packet[''Bytes''] (& $Seams.Clock)', '$check = Get-VLiteS8C4LiveCheck $packet[''Bytes''] $suffixClock')
    suffixStartRecord = @('    $attempt = Invoke-VLiteS8CampaignRequest $Seams ''suffix'' $values $Steps $collections', '    $attempt = Invoke-VLiteS8CampaignRequest $Seams ''suffix'' $values $Steps')
    suffixFailedRecord = @('reason = $transfer.suffixState; evidence = @(); collections = $collections })', 'reason = $transfer.suffixState; evidence = @() })')
    suffixRequestRecord = @('if ($null -ne $Collections) { $record[''collections''] = $Collections }', '$null = $Collections')
    # Rows 9 and 10: the serving read, S8-03 and S8-04.
    receiptWait = @('$script:VLiteS8CampaignReceiptWaitSeconds = 1200', '$script:VLiteS8CampaignReceiptWaitSeconds = 600')
    servingEpoch = @('[string]::Equals([string]$_.event.event, ''writer_image_receipt'', [StringComparison]::Ordinal) -and [long]$_.event.E -eq 2 }) | Select-Object -First 1', '[string]::Equals([string]$_.event.event, ''writer_image_receipt'', [StringComparison]::Ordinal) -and [long]$_.event.E -ge 2 }) | Select-Object -First 1')
    servingConfirmed = @('[string]::Equals([string]$_.admission.event, ''writer_archive_baseline_confirmed'', [StringComparison]::Ordinal) -and', '[string]::Equals([string]$_.admission.event, ''writer_first_head_published'', [StringComparison]::Ordinal) -and')
    servingAttempt = @('[string]::Equals([string]$_.admission.attemptPrefix, $prefix, [StringComparison]::Ordinal) }).Count -gt 0', '$true }).Count -gt 0')
    servingDeadline = @('if ($done -or [long]$polled.UtcTicks -ge $deadline) {', 'if ($done -or [long]$polled.UtcTicks -gt $deadline) {')
    s803Landed = @('if (-not $Transfer.landed) { return', 'if ($false) { return')
    s803AtTwo = @('$atTwo = @($claims | Where-Object { [long]$_.event.E -eq 2 })', '$atTwo = @($claims | Where-Object { [long]$_.event.E -ge 2 })')
    s803Nonce = @('$null = $attempts.Add([string]$claim.event.nonce)', '$null = $attempts.Add([string]$claim.event.E)')
    s803OtherEpoch = @('if ($atTwo.Count -lt $claims.Count) {', 'if ($false) {')
    s803Second = @('elseif ($attempts.Count -gt 1) {', 'elseif ($attempts.Count -gt 2) {')
    s803NoReceipt = @('elseif ($atTwo.Count -gt 0 -and $null -eq $receipt) {', 'elseif ($false) {')
    s803Hidden = @('elseif ($hidden.Count -gt 0) { $row = New-VLiteS8CampaignOutcome ''INCOMPLETE'' ''an unreadable witness line'' $observations }', 'elseif ($false) { $row = New-VLiteS8CampaignOutcome ''INCOMPLETE'' ''an unreadable witness line'' $observations }')
    s803Maybe = @('elseif ($maybe.Count -gt 0) { $row', 'elseif ($false) { $row')
    s803Receipt = @('if (-not [string]::Equals([string]$row.status, ''PASS'', [StringComparison]::Ordinal)) { $receipt = $null }', 'if ($false) { $receipt = $null }')
    s804NoReceipt = @('if ($null -eq $Receipt) { return', 'if ($false) { return')
    s804ElsewhereEpoch = @('[long]$_.admission.epoch -ne 2 -or -not', '-not')
    s804ElsewhereAttempt = @('-or -not [string]::Equals([string]$_.admission.attemptPrefix, $prefix, [StringComparison]::Ordinal) })', '})')
    s804Early = @('if (@($samples | Where-Object { $_.ready -eq $true -and [long]$_.responseUtc.UtcTicks -lt $early }).Count -gt 0) {', 'if ($false) {')
    s804EarlyBound = @('[long]$_.responseUtc.UtcTicks -lt $early', '[long]$_.responseUtc.UtcTicks -le $early')
    s804EarlyU = @('$early = [long]$confirmed.time.AddSeconds(-$u).UtcTicks', '$early = [long]$confirmed.time.UtcTicks')
    s804Unreadable = @('if (@(@($Lines) | Where-Object { Test-VLiteS8CampaignUnreadable $_ ''admission'' }).Count -gt 0) {', 'if ($false) {')
    s804Head = @('if ($null -eq $head -or $null -eq $confirmed) {', 'if ($null -eq $confirmed) {')
    s804Order = @('if ([long]$confirmed.time.UtcTicks -lt [long]$head.time.UtcTicks) {', 'if ($false) {')
    s804From = @('$from = [long]$Receipt.time.AddSeconds($u).UtcTicks', '$from = [long]$Receipt.time.UtcTicks')
    s804Until = @('$until = [long]$confirmed.time.AddSeconds(-$u).UtcTicks', '$until = [long]$confirmed.time.UtcTicks')
    s804After = @('$after = [long]$confirmed.time.AddSeconds($u).UtcTicks', '$after = [long]$confirmed.time.UtcTicks')
    s804Readable = @('$_.readable -eq $true -and $_.ready -eq $false -and', '$_.ready -eq $false -and')
    # S8-01's sequence, phase 2's report line, the inputs and the campaign.
    faultOrder = @('$script:VLiteS8CampaignFaults = @(''revision-restart'', ''replica-deletion'', ''emptydir-loss'', ''scale-zero-one'')', '$script:VLiteS8CampaignFaults = @(''replica-deletion'', ''revision-restart'', ''emptydir-loss'', ''scale-zero-one'')')
    s801Gate = @('$null = & $Seams.StepGate $fault', '$null = $fault')
    # C2's edge (the review of 75c4e78b: ruling 3, with D-N1's bound): the first repetition waits, after its gate, until
    # strictly after the last serving read plus 2U.
    attributionWait = @('if ($null -ne $attributed) { Wait-VLiteS8CampaignUntil $Seams $attributed; $attributed = $null }', 'if ($false) { Wait-VLiteS8CampaignUntil $Seams $attributed; $attributed = $null }')
    attributionOnce = @('Wait-VLiteS8CampaignUntil $Seams $attributed; $attributed = $null }', 'Wait-VLiteS8CampaignUntil $Seams $attributed }')
    attributionBeforeGate = @(('$null = & $Seams.StepGate $fault' + "`n" + '        if ($null -ne $attributed) { Wait-VLiteS8CampaignUntil $Seams $attributed; $attributed = $null }'),
        ('if ($null -ne $attributed) { Wait-VLiteS8CampaignUntil $Seams $attributed; $attributed = $null }' + "`n" + '        $null = & $Seams.StepGate $fault'))
    attributionOneU = @('(ConvertTo-VLiteS8CampaignTime $State.servingThrough).AddSeconds(2 * $script:VLiteS8CampaignUncertaintySeconds)', '(ConvertTo-VLiteS8CampaignTime $State.servingThrough).AddSeconds($script:VLiteS8CampaignUncertaintySeconds)')
    attributionNoU = @('(ConvertTo-VLiteS8CampaignTime $State.servingThrough).AddSeconds(2 * $script:VLiteS8CampaignUncertaintySeconds)', '(ConvertTo-VLiteS8CampaignTime $State.servingThrough).AddSeconds(0)')
    attributionSource = @('(ConvertTo-VLiteS8CampaignTime $State.servingThrough).AddSeconds(', '(ConvertTo-VLiteS8CampaignTime $State.notBeforeUtc).AddSeconds(')
    attributionThrough = @('$state.servingThrough = $serving.through', '$state.servingThrough = $null')
    attributionSleep = @('{ & $Seams.Sleep ([int][Math]::Floor(($Until - $now).TotalSeconds) + 1) }', '{ $null = $now }')
    attributionStep = @('[Math]::Floor(($Until - $now).TotalSeconds) + 1)', '[Math]::Ceiling(($Until - $now).TotalSeconds))')
    attributionPlusOne = @('[Math]::Floor(($Until - $now).TotalSeconds) + 1)', '[Math]::Floor(($Until - $now).TotalSeconds))')
    attributionStrict = @('if ([long]$now.UtcTicks -le [long]$Until.UtcTicks) {', 'if ([long]$now.UtcTicks -lt [long]$Until.UtcTicks) {')
    s801Stop = @('if (-not [string]::Equals([string]$repetition.status, ''PENDING'', [StringComparison]::Ordinal)) {', 'if ($false) {')
    s801Live = @('$list = $Repetitions', '$list = $null')
    sweepAny = @('if ($faulted.Count -gt 0) {', 'if ($true) {')
    sweepFaulted = @('Where-Object { @($_.actions).Count -gt 0 })', 'Where-Object { $true })')
    sweepSleep = @(('& $Seams.Sleep $script:VLiteS8CampaignConsolePollSeconds' + "`n" + '        $from = (ConvertTo-VLiteS8CampaignTime $faulted[0]'), ('$null = $Seams' + "`n" + '        $from = (ConvertTo-VLiteS8CampaignTime $faulted[0]'))
    sweepFrom = @('$from = (ConvertTo-VLiteS8CampaignTime $faulted[0].windowStart)', '$from = (ConvertTo-VLiteS8CampaignTime $faulted[$faulted.Count - 1].windowStart)')
    sweepFromU = @('$faulted[0].windowStart).AddSeconds(-$script:VLiteS8CampaignUncertaintySeconds)', '$faulted[0].windowStart).AddSeconds(0)')
    sweepServing = @('$s801 = Get-VLiteS8CampaignWindowVerdict $Lines $First $Serving', '$s801 = Get-VLiteS8CampaignWindowVerdict $Lines $First $null')
    sweepClaim = @(('if (@($verdict.claims).Count -gt 0) {' + "`n" + '            if (-not'), ('if ($false) {' + "`n" + '            if (-not'))
    sweepFailKeep = @('if (-not [string]::Equals($status, ''FAIL'', [StringComparison]::Ordinal)) { $status = ''FAIL''', 'if ($true) { $status = ''FAIL''')
    sweepCapped = @('} elseif (@($verdict.capped).Count -gt 0 -and [string]::Equals($status, ''PENDING'', [StringComparison]::Ordinal)) {', '} elseif ($false) {')
    sweepCappedPending = @('-gt 0 -and [string]::Equals($status, ''PENDING'', [StringComparison]::Ordinal)) {', '-gt 0) {')
    reportLineSha = @('if (-not [string]::Equals([string]$ref[''raw_sha256''], (Get-VLiteS8Sha256 $bytes), [StringComparison]::Ordinal) -or', 'if ($false -or')
    reportLineLengthType = @('($ref[''byte_length''] -isnot [int] -and $ref[''byte_length''] -isnot [long]) -or', '$false -or')
    reportLineLength = @('[long]$ref[''byte_length''] -ne $bytes.Length) {', '$false) {')
    seamFault = @('''D9Step'', ''Fault'', ''ReadConsole''', '''D9Step'', ''ReadConsole''')
    inputsSeams = @('foreach ($name in $script:VLiteS8CampaignSeams) { if ($Seams[$name] -isnot [scriptblock]) { throw "s8_campaign_refused: $name" } }', '$null = $Seams')
    inputsRetention = @('if ($retention -isnot [Collections.IDictionary] -or $retention[''Publish''] -isnot [scriptblock] -or $retention[''refs''] -isnot [Collections.IDictionary] -or', 'if ($retention -isnot [Collections.IDictionary] -or')
    inputsPlanRun = @('$plan[''runId''] -isnot [string] -or $plan[''runId''] -cnotmatch ''\A[0-9a-f]{12}\z'' -or', '$plan[''runId''] -isnot [string] -or')
    inputsPlanTenant = @('$plan[''tenantId''] -isnot [string] -or $plan[''tenantId''] -cnotmatch ''\A[0-9a-f]{32}\z'' -or $plan[''image'']', '$plan[''tenantId''] -isnot [string] -or $plan[''image'']')
    inputsPlanImage = @('$plan[''image''][''reference''] -isnot [string]) { throw ''s8_campaign_refused: plan'' }', '$false) { throw ''s8_campaign_refused: plan'' }')
    inputsLedger = @('if ($Context[''ledger''] -isnot [Collections.Generic.List[object]]) { throw ''s8_campaign_refused: ledger'' }', 'if ($false) { throw ''s8_campaign_refused: ledger'' }')
    inputsIdentity = @('try { Assert-VLiteS8RunIdentity $Context[''identity''] } catch { throw ''s8_campaign_refused: identity'' }', '$null = $Context[''identity'']')
    inputsNotBefore = @('$null = ConvertTo-VLiteS8CampaignTime $Context[''notBeforeUtc'']', '$null = $Context[''notBeforeUtc'']')
    inputsWindowOrder = @('-lt [long](ConvertTo-VLiteS8CampaignTime $window[''startUtc'']).UtcTicks) {', '-lt [long](ConvertTo-VLiteS8CampaignTime $window[''endUtc'']).UtcTicks) {')
    inputsBinding = @('if ($Context[''bindingRef''] -isnot [Collections.IDictionary]) { throw ''s8_campaign_refused: bindingRef'' }', 'if ($false) { throw ''s8_campaign_refused: bindingRef'' }')
    inputsFoundation = @('if ($foundation -isnot [Collections.IDictionary] -or -not [string]::Equals([string]$foundation[''result''], ''CANDIDATE'', [StringComparison]::Ordinal) -or', 'if ($foundation -isnot [Collections.IDictionary] -or')
    inputsFoundationParts = @('$foundation[''packet''] -isnot [Collections.IDictionary] -or $foundation[''binding''] -isnot [Collections.IDictionary]) { throw ''s8_campaign_refused: phase2'' }', '$false) { throw ''s8_campaign_refused: phase2'' }')
    inputsRoute = @('try { $null = ConvertTo-VLiteS8SuccessorRoute $plan[''tenantId''] (''https://'' + [string]$successor[''fqdn'']) $successor[''audience''] ([string]$identity[''lineage'']) 2 $app }', 'try { $null = $app }')
    inputsKey = @('$key = "vlite-s8-$($plan[''runId''])-bootstrap"', '$key = "vlite-s8-$($plan[''runId''])-bootstrap2"')
    campaignGateD9 = @('$null = & $Seams.StepGate ''d9''', '$null = ''d9''')
    campaignAcceptance = @('if ($d9 -isnot [Collections.IDictionary] -or $d9[''acceptance''] -isnot [Collections.IDictionary]) { throw ''D9 returned no acceptance'' }', 'if ($false) { throw ''D9 returned no acceptance'' }')
    campaignOpenTransfer = @('if ((& $open ''S8-03'') -or (& $open ''S8-04'') -or (& $open ''S8-01'')) {', 'if ($false) {')
    campaignServingLanded = @('if ($transfer.landed) { $serving = Read-VLiteS8CampaignServing $Context $Seams $servingHold -Transfer $transfer -Seed $state.seed; $servingLines = $serving.lines; $servingOwn = $serving.s803 }', '$serving = Read-VLiteS8CampaignServing $Context $Seams $servingHold -Transfer $transfer -Seed $state.seed; $servingLines = $serving.lines; $servingOwn = $serving.s803')
    campaignS804Landed = @('if ($transfer.landed) { & $set ''S8-04''', 'if ($true) { & $set ''S8-04''')
    campaignS801Receipt = @('                if ($null -ne $s803.receipt) {', '                if ($true) {')
    campaignServing = @('$state.servingAttempt = [string]$s803.receipt.event.nonce', '$state.servingAttempt = $null')
    campaignLive = @('$byId[''S8-01''].observations = [ordered]@{ repetitions = $live }', '$null = $live')
    campaignDriverJobs = @('foreach ($job in @(@($state.plan[''resources'']) | Where-Object { $_ -is [Collections.IDictionary] -and $null -ne $_[''requestStep''] })) {', 'foreach ($job in @(@($state.plan[''resources'']) | Where-Object { $_ -is [Collections.IDictionary] -and $null -eq $_[''requestStep''] })) {')
    campaignStopRows = @(('        foreach ($row in $rows) {' + "`n" + '            if ($null -ne $row.status) { continue }'), ('        foreach ($row in @()) {' + "`n" + '            if ($null -ne $row.status) { continue }'))
    campaignStopAt = @('$at = ''transfer''', '$at = ''d9''')
    # -Mode Plan's campaign commands.
    queryTimespanCut = @('$url = $url.Substring(0, $url.LastIndexOf(''&timespan='', [StringComparison]::Ordinal))', '$url = $url.Substring(0, $url.LastIndexOf(''&timespan='', [StringComparison]::Ordinal) + 1)')
    queryExecution = @('if ($Execution.Length -gt 0) { $url = $url.Replace("$Execution-", "$script:VLiteS8ExecutionPlaceholder-") }', '$null = $Execution')
    queryWitness = @('$urls[''w0-witness''] = Get-VLiteS8CampaignQueryUrl $Plan (Get-VLiteS8CampaignConsoleQuery $w0 @($script:VLiteS8CampaignMarkers.witness)) ''''', '$urls[''w0-witness''] = Get-VLiteS8CampaignQueryUrl $Plan (Get-VLiteS8CampaignConsoleQuery $w0 @($script:VLiteS8CampaignMarkers.refusal, $script:VLiteS8CampaignMarkers.witness)) ''''')
    queryAdmission = @('$urls[''w0-admission''] = Get-VLiteS8CampaignQueryUrl $Plan (Get-VLiteS8CampaignConsoleQuery $w0 @($script:VLiteS8CampaignMarkers.admission)) ''''', '$urls[''w0-admission''] = Get-VLiteS8CampaignQueryUrl $Plan (Get-VLiteS8CampaignConsoleQuery $w0 @($script:VLiteS8CampaignMarkers.witness, $script:VLiteS8CampaignMarkers.admission)) ''''')
    servingReads = @('foreach ($name in @(''witness'', ''admission'')) {', 'foreach ($name in @(''admission'', ''witness'')) {')
    servingOneRead = @('foreach ($name in @(''witness'', ''admission'')) {', 'foreach ($name in @(''witness'')) {')
    servingFilter = @('$own = @(@($read.lines) | Where-Object { [string]::Equals([string]$_.marker, $name, [StringComparison]::Ordinal) })', '$own = @(@($read.lines) | Where-Object { $true })')
    servingFilterKind = @('$own = @(@($read.lines) | Where-Object { [string]::Equals([string]$_.marker, $name, [StringComparison]::Ordinal) })', '$own = @(@($read.lines) | Where-Object { [string]::Equals([string]$_.kind, $name, [StringComparison]::Ordinal) })')
    servingMarker = @('$read = Read-VLiteS8CampaignConsole $Seams $app @($script:VLiteS8CampaignMarkers[$name]) $Context.notBeforeUtc $Context.identity -Holder $Holder', '$read = Read-VLiteS8CampaignConsole $Seams $app @($script:VLiteS8CampaignMarkers.refusal, $script:VLiteS8CampaignMarkers[$name]) $Context.notBeforeUtc $Context.identity -Holder $Holder')
    commandWitnessRow = @('$serving = New-VLiteS8UrlCommand ''run'' ''S8-03'' ''GET'' $urls[''w0-witness''] ''console''', '$serving = New-VLiteS8UrlCommand ''run'' ''S8-04'' ''GET'' $urls[''w0-witness''] ''console''')
    commandAdmissionRow = @('$serving = New-VLiteS8UrlCommand ''run'' ''S8-04'' ''GET'' $urls[''w0-admission''] ''console''', '$serving = New-VLiteS8UrlCommand ''run'' ''S8-03'' ''GET'' $urls[''w0-admission''] ''console''')
    queryRefusalSteps = @('if ([Array]::IndexOf([string[]]@(''xfer'', ''stage''), $step) -ge 0) {', 'if ([Array]::IndexOf([string[]]@(''xfer'', ''stage'', ''work''), $step) -ge 0) {')
    queryOutputs = @('$outputs = [ordered]@{ work = $script:VLiteS8CampaignWorkMarker; stage = $script:VLiteS8CampaignStageMarker; suffix = $script:VLiteS8CampaignWorkMarker }', '$outputs = [ordered]@{ work = $script:VLiteS8CampaignWorkMarker; stage = $script:VLiteS8CampaignStageMarker }')
    commandsS802 = @('foreach ($role in @(''w0'', ''gw'')) { $commands.Add((New-VLiteS8ArmCommand ''run'' ''S8-02'' ''GET'' (Get-VLiteS8ArmExactPath $ids.apps[$role]) ''app'')) }', '$null = $ids')
    commandsRefusal = @('if ($name.EndsWith(''-refusal'', [StringComparison]::Ordinal)) {', 'if ($false) {')
    commandsPublish = @('foreach ($object in @(''the transfer request'', ''the successor route'', ''the reservation claim'')) {', 'foreach ($object in @(''the transfer request'', ''the successor route'')) {')
    commandsFaultTarget = @('foreach ($action in @(Get-VLiteS8FaultActions $Plan ([ordered]@{ fault = $fault; target = ''w0'' }))) {', 'foreach ($action in @(Get-VLiteS8FaultActions $Plan ([ordered]@{ fault = $fault; target = ''gw'' }))) {')
    commandsGw = @('foreach ($role in @(''w0'', ''gw'')) { $commands.Add((New-VLiteS8ArmCommand ''run'' ''S8-01'' ''GET'' $revisions[$role] ''revisions'')) }', '$commands.Add((New-VLiteS8ArmCommand ''run'' ''S8-01'' ''GET'' $revisions[''w0''] ''revisions''))')
    commandsGwReplicas = @('$commands.Add((New-VLiteS8ArmCommand ''run'' ''S8-01'' ''GET'' $replicas[''gw''] ''replicas''))', '$null = $replicas')
    commandsDriver = @('$commands.Add((New-VLiteS8ArmCommand ''run'' ''campaign-driver'' ''GET'' (Get-VLiteS8ArmJobPath ([string]$entry[''id'']) ''executions'') ''executions''))', '$null = $entry')
    rvbS804AllSwap = @('[long]$_.responseUtc.UtcTicks -lt $early', '[long]$_.requestUtc.UtcTicks -lt $early', '[long]$_.requestUtc.UtcTicks -ge $from -and [long]$_.responseUtc.UtcTicks -le $until', '[long]$_.responseUtc.UtcTicks -ge $from -and [long]$_.requestUtc.UtcTicks -le $until', '[long]$_.requestUtc.UtcTicks -ge $after', '[long]$_.responseUtc.UtcTicks -ge $after', 'if ([long]$readable[$i].requestUtc.UtcTicks -le [long]$From.UtcTicks) { $start = $i }', 'if ([long]$readable[$i].responseUtc.UtcTicks -le [long]$From.UtcTicks) { $start = $i }', '$previous = $readable[$start].requestUtc', '$previous = $readable[$start].responseUtc', 'if ([long]$readable[$i].requestUtc.UtcTicks - [long]$previous.UtcTicks -gt [long]$gap) { break }', 'if ([long]$readable[$i].responseUtc.UtcTicks - [long]$previous.UtcTicks -gt [long]$gap) { break }', '$previous = $readable[$i].requestUtc', '$previous = $readable[$i].responseUtc')
    rvbCoverageResponse = @('if ([long]$readable[$i].requestUtc.UtcTicks -le [long]$From.UtcTicks) { $start = $i }', 'if ([long]$readable[$i].responseUtc.UtcTicks -le [long]$From.UtcTicks) { $start = $i }', '$previous = $readable[$start].requestUtc', '$previous = $readable[$start].responseUtc', 'if ([long]$readable[$i].requestUtc.UtcTicks - [long]$previous.UtcTicks -gt [long]$gap) { break }', 'if ([long]$readable[$i].responseUtc.UtcTicks - [long]$previous.UtcTicks -gt [long]$gap) { break }', '$previous = $readable[$i].requestUtc', '$previous = $readable[$i].responseUtc')
    rvbFirstSampleResponse = @('if ([long]$readable[$i].requestUtc.UtcTicks -le [long]$From.UtcTicks) { $start = $i }', 'if ([long]$readable[$i].responseUtc.UtcTicks -le [long]$From.UtcTicks) { $start = $i }')
    rvbGapSeconds = @('if ([long]$readable[$i].requestUtc.UtcTicks - [long]$previous.UtcTicks -gt [long]$gap) { break }', 'if ([math]::Floor(([long]$readable[$i].requestUtc.UtcTicks - [long]$previous.UtcTicks) / 10000000) -gt $script:VLiteS8CampaignUncertaintySeconds) { break }')
    coverageStartSeconds = @('if ([long]$readable[$i].requestUtc.UtcTicks -le [long]$From.UtcTicks) { $start = $i }', 'if ([math]::Floor([long]$readable[$i].requestUtc.UtcTicks / 10000000) -le [math]::Floor([long]$From.UtcTicks / 10000000)) { $start = $i }')
    rvbSeedFallback = @('$seed = $phase2[''seed'']', '$seed = $phase2[''seed'']; if ($seed -isnot [Collections.IDictionary] -and $Context[''seedWindow''] -is [Collections.IDictionary]) { $seed = @{ startTime = $Context[''seedWindow''][''startUtc'']; endTime = $Context[''seedWindow''][''endUtc''] } }')
    rvbSeedStartDefault = @('$window = [ordered]@{ startUtc = $seed[''startTime'']; endUtc = $seed[''endTime''] }', '$window = [ordered]@{ startUtc = $(if ($null -eq $seed[''startTime'']) { $Context[''notBeforeUtc''] } else { $seed[''startTime''] }); endUtc = $seed[''endTime''] }')
    consoleEvidenceFirst = @("    if (`$null -ne `$Holder) { Add-VLiteS8CampaignEvidence `$Holder `$read }`n    Assert-VLiteS8CampaignConsoleRead `$read", "    Assert-VLiteS8CampaignConsoleRead `$read`n    `$null = ConvertFrom-VLiteS8CampaignConsole `$read['rows'] `$App `$Identity`n    if (`$null -ne `$Holder) { Add-VLiteS8CampaignEvidence `$Holder `$read }")
    stepEvidenceFirst = @("        Add-VLiteS8CampaignEvidence `$Holder `$read`n        Assert-VLiteS8CampaignConsoleRead `$read`n        `$found = ConvertFrom-VLiteS8CampaignStepRefusal `$read['rows'] `$name `$Step['execution']", "        Assert-VLiteS8CampaignConsoleRead `$read`n        `$found = ConvertFrom-VLiteS8CampaignStepRefusal `$read['rows'] `$name `$Step['execution']`n        Add-VLiteS8CampaignEvidence `$Holder `$read")
    seedHoldPass = @('Invoke-VLiteS8CampaignSeedRefusals $state $Seams $seedHold', 'Invoke-VLiteS8CampaignSeedRefusals $state $Seams')
    servingHoldPass = @('Read-VLiteS8CampaignServing $Context $Seams $servingHold', 'Read-VLiteS8CampaignServing $Context $Seams')
    sweepHoldPass = @('Invoke-VLiteS8CampaignS801 $state $Seams $live $sweepHold', 'Invoke-VLiteS8CampaignS801 $state $Seams $live')
    xferHoldPass = @(('$attempt.start $attempt.record' + "`n" + '        $verdict = Get-VLiteS8CampaignRefusalVerdict ''xfer'''), ('$attempt.start' + "`n" + '        $verdict = Get-VLiteS8CampaignRefusalVerdict ''xfer'''))
    stageHoldPass = @(('$attempt.start $attempt.record' + "`n" + '        $verdict = Get-VLiteS8CampaignRefusalVerdict ''stage'''), ('$attempt.start' + "`n" + '        $verdict = Get-VLiteS8CampaignRefusalVerdict ''stage'''))
    readinessPerRun = @('foreach ($record in $steps) { if ($record.Contains(''readiness'')) { Add-VLiteS8CampaignEvidence $evidence804 $record[''readiness''] } }', 'Add-VLiteS8CampaignEvidence $evidence804 $transfer.readiness')
    readinessOnRecord = @('$transfer.readiness = Invoke-VLiteS8CampaignReadiness $Context $Seams $attempt.record[''readiness'']', '$transfer.readiness = Invoke-VLiteS8CampaignReadiness $Context $Seams')
    readinessReset = @("        `$transfer.readiness = `$null`n", "        `$null = `$transfer`n")
    workEndedRecorded = @('$Result.workEnded = Get-VLiteS8CampaignTimeText $started', '$null = $started')
    s804WorkEnded = @('$workEnded = $Readiness.workEnded', '$null = $Readiness.workEnded')
    keepSeed = @('foreach ($id in @(''S8-03-authority-missing'', ''S8-03-seed-claimed'')) { & $keep $id $seedHold }', '$null = $seedHold')
    keep802 = @('& $keep ''S8-02'' $read802', '$null = $read802')
    keepSteps = @('foreach ($record in $steps) { & $keep ''S8-03'' $record }', '$null = $steps')
    keepReadiness = @('foreach ($record in $steps) { if ($record.Contains(''readiness'')) { & $keep ''S8-04'' $record[''readiness''] } }', '$null = $steps')
    keepServing = @('foreach ($id in @(''S8-03'', ''S8-04'')) { & $keep $id $servingHold }', '$null = $servingHold')
    keepSweep = @('            Add-VLiteS8CampaignEvidence $byId[''S8-01''] $sweepHold', '            $null = $sweepHold')
    keepUndecided = @('if ($null -eq $byId[$Id].status) { Add-VLiteS8CampaignEvidence $byId[$Id] $Holder }', 'Add-VLiteS8CampaignEvidence $byId[$Id] $Holder')
    planReservation = @('foreach ($object in @(''the transfer request'', ''the successor route'', ''the reservation claim''))', 'foreach ($object in @(''the transfer request'', ''the successor route''))')
    # Commit D (coordinator, the readings of 2fe27f76). Reading 4, refined: a stop's undecided row that was read for is
    # INCOMPLETE with the stop as its reason; one with nothing read for it is NOT EXECUTED.
    stopIncompleteRevert = @('if (@($row.evidence).Count -gt 0) { $row.status = ''INCOMPLETE''; $row.reason = $message }', 'if ($false) { $row.status = ''INCOMPLETE''; $row.reason = $message }')
    stopEvidenceless = @('if (@($row.evidence).Count -gt 0) {', 'if ($true) {')
    stopIncompleteReason = @('$row.status = ''INCOMPLETE''; $row.reason = $message }', '$row.status = ''INCOMPLETE''; $row.reason = "stopped at $at" }')
    stopDecided = @('            if ($null -ne $row.status) { continue }', '            if ($false) { continue }')
    # Reading 6: row 14 reads each request job's executions listing through ArmGet's 'executions' kind, judged from its
    # bytes; ListExecutions leaves the seam set.
    listingNextLink = @('if ($null -eq $list -or $list[''value''] -isnot [array] -or ($list.Contains(''nextLink'') -and $null -ne $list[''nextLink''])) { return $result }', 'if ($null -eq $list -or $list[''value''] -isnot [array]) { return $result }')
    # Paging (coordinator, from the review of S3's 98100077): a member beyond one complete page's admitted, or one
    # matched without regard to case.
    listingKeys = @('foreach ($key in @($list.PSBase.Keys)) {', 'foreach ($key in @()) {')
    listingKeyCase = @('[string]::Equals([string]$key, ''value'', [StringComparison]::Ordinal)', '[string]::Equals([string]$key, ''value'', [StringComparison]::OrdinalIgnoreCase)')
    # D-N2 (the review of 75c4e78b): nextLink by its ordinal name too, so a NextLink member is unreadable.
    listingNextLinkCase = @('[string]::Equals([string]$key, ''nextLink'', [StringComparison]::Ordinal)', '[string]::Equals([string]$key, ''nextLink'', [StringComparison]::OrdinalIgnoreCase)')
    listingEvidence = @('Invoke-VLiteS8CampaignSeam $driverHold $Seams.ArmGet @{ kind = ''executions''', 'Invoke-VLiteS8CampaignSeam ([ordered]@{ evidence = @() }) $Seams.ArmGet @{ kind = ''executions''')
    listingAbsent = @('        $result.state = ''absent''', '        $result.state = ''unreadable''')
    listingAbsentListed = @('        $result.state = ''absent''', '        $result.state = ''listed''')
    listingStatus = @('-and $Read[''status''] -eq 404) {', '-and $Read[''status''] -ge 400) {')
    listingValueArray = @('-or $list[''value''] -isnot [array] -or ($list.Contains(''nextLink'')', '-or $false -or ($list.Contains(''nextLink'')')
    listingItem = @('if ($execution -isnot [Collections.IDictionary] -or $execution[''name''] -isnot [string] -or', 'if ($execution[''name''] -isnot [string] -or')
    listingNameString = @('$execution[''name''] -isnot [string] -or $execution[''name''].Length -eq 0', '$execution[''name''].Length -eq 0')
    listingNameEmpty = @('-or $execution[''name''].Length -eq 0) { return $result }', ') { return $result }')
    listingUnreadable = @('elseif ([string]::Equals($listing.state, ''unreadable'', [StringComparison]::Ordinal)) {', 'elseif ($false) {')
    listingListed = @('if ([string]::Equals($listing.state, ''listed'', [StringComparison]::Ordinal)) {', 'if ($true) {')
    listingJobName = @('job = [string]$job[''name''] })', 'job = [string]$job[''id''] })')
    keepDriver = @('        & $keep ''campaign-driver'' $driverHold', '        $null = $driverHold')
    driverUnreadable = @('if ($unreadableJobs.Count -gt 0) {', 'if ($false) {')
    driverUnreadableShape = @('if ($job -isnot [string]) { throw ''s8_campaign_refused: executions'' }', 'if ($false) { throw ''s8_campaign_refused: executions'' }')
    driverUnreadableFirst = @('if ($foreign.Count -gt 0) {', 'if ($foreign.Count -gt 0 -and $unreadableJobs.Count -eq 0) {')
    driverUnreadableBeforeUnlisted = @('if ($unreadableJobs.Count -gt 0) {', 'if ($unreadableJobs.Count -gt 0 -and $unlisted.Count -eq 0) {')
    driverUnreadableObserved = @('unreadable = $unreadableJobs.ToArray() }', 'unreadable = @() }')
    seamListExecutions = @('''Fault'', ''ReadConsole'', ''ReadOutput'', ''ReadReplicas'',', '''Fault'', ''ListExecutions'', ''ReadConsole'', ''ReadOutput'', ''ReadReplicas'',')
    # Commit D, the review of 2fe27f76. C1: the console reader's holder is its last parameter, optional and passed by name.
    holderPositional = @('function Read-VLiteS8CampaignConsole($Seams, [string]$App, $Markers, $NotBeforeUtc, $Identity, $Holder = $null) {', 'function Read-VLiteS8CampaignConsole($Seams, $Holder, [string]$App, $Markers, $NotBeforeUtc, $Identity) {')
    holderNullGuard = @('    if ($null -ne $Holder) { Add-VLiteS8CampaignEvidence $Holder $read }', '    Add-VLiteS8CampaignEvidence $Holder $read')
    # C2: each of the final sweep's lines is one row's: S8-03's before S8-01's first window less U, S8-01's from there on.
    sweep803All = @('$own = @(@($Lines) | Where-Object { $null -eq $First -or [long]$_.time.UtcTicks -lt [long]$First.UtcTicks })', '$own = @($Lines)')
    sweepCutInclusive = @('[long]$_.time.UtcTicks -lt [long]$First.UtcTicks })', '[long]$_.time.UtcTicks -le [long]$First.UtcTicks })')
    sweep801Early30 = @('$s801 = Get-VLiteS8CampaignWindowVerdict $Lines $First $Serving', '$s801 = Get-VLiteS8CampaignWindowVerdict $Lines $First.AddSeconds(-30) $Serving')
    sweepNoWindow = @('Where-Object { $null -eq $First -or [long]', 'Where-Object { [long]')
    sweepNoWindowS801 = @('if ($null -ne $First) { $s801 = ', 'if ($true) { $s801 = ')
    s803BeforeSweep = @('before = (Get-VLiteS8CampaignTimeText $from)', 'before = (Get-VLiteS8CampaignTimeText $since)')
    s803BeforeRow = @('before = $judged.before }', 'before = $judged.from }')
    # C3: S8-04, NOT EXECUTED without T, keeps its readiness reads.
    s804NotLandedEvidence = @('(New-VLiteS8CampaignOutcome ''NOT EXECUTED'' ''needs T landed'') $evidence804.evidence', '(New-VLiteS8CampaignOutcome ''NOT EXECUTED'' ''needs T landed'')')
    # C5: the reviewer's rvcKeepLastReadiness, the catch keeping only the last run's readiness; its rvcSweep801Early30 is
    # sweep801Early30 above.
    keepLastReadiness = @('foreach ($record in $steps) { if ($record.Contains(''readiness'')) { & $keep ''S8-04'' $record[''readiness''] } }', 'foreach ($record in @(@($steps | Where-Object { $_.Contains(''readiness'') }) | Select-Object -Last 1)) { & $keep ''S8-04'' $record[''readiness''] }')
    # Ruling 6: a stop keeps a FAIL its row's reads already decided, which no later read could undo.
    seedHoldRows = @("        `$Holder['rows'] = `$rows", "        `$null = `$rows")
    servingJudged = @("if (`$null -ne `$Transfer) { `$Holder['judged'] = Get-VLiteS8CampaignS803 `$Transfer (@(`$latest.witness) + @(`$latest.admission)) }", "`$null = `$Transfer")
    servingLatest = @('$latest[$name] = $mine', '$latest[$name] = @()')
    servingJudgedPass = @('$servingHold -Transfer $transfer -Seed $state.seed;', '$servingHold -Seed $state.seed;')
    driverJudged = @("`$driverHold['judged'] = Get-VLiteS8CampaignDriverRow `$Context.ledger `$executions `$unreadable.ToArray() `$probeJob", "`$null = `$executions")
    s803StandsEpoch = @('''a claim at another epoch'' $observations; $stands = $true }', '''a claim at another epoch'' $observations }')
    s803StandsSecond = @('''a second claim at E=2'' $observations; $stands = $true }', '''a second claim at E=2'' $observations }')
    s803StandsReceipt = @('''w0 claimed E=2 without its receipt'' $observations }', '''w0 claimed E=2 without its receipt'' $observations; $stands = $true }')
    standSeed = @("if (`$seedHold['rows'] -is [Collections.IDictionary]) {", 'if ($false) {')
    standServing = @("if (`$null -ne `$servingHold['judged'] -and `$servingHold['judged'].stands -eq `$true) {", 'if ($false) {')
    standServingAny = @("-and `$servingHold['judged'].stands -eq `$true) {", ') {')
    standDriver = @("if (`$null -ne `$driverHold['judged']) {", 'if ($false) {')
    # Ruling 2 (the review of 75c4e78b): S8-02's judgment over the readbacks so far is held, and its FAIL stands.
    s802Held = @('$read802[''judged''] = Get-VLiteS8CampaignS802 $apps $state.plan $lines $Context.phase2[''writerImageCapacity'']', '$null = $apps')
    standS802 = @("if (`$null -ne `$read802['judged']) {", 'if ($false) {')
    # Ruling 1 (the review of 75c4e78b): a non-monotonic criterion made to stand. The serving reads' lines are held, and the
    # catch keeps S8-04's judgment over them, whose FAIL a later serving line could withdraw.
    standS804 = @('if ($null -ne $Transfer) { $Holder[''judged''] = Get-VLiteS8CampaignS803 $Transfer (@($latest.witness) + @($latest.admission)) }',
        'if ($null -ne $Transfer) { $Holder[''judged''] = Get-VLiteS8CampaignS803 $Transfer (@($latest.witness) + @($latest.admission)); $Holder[''lines''] = @(@($latest.witness) + @($latest.admission)) }',
        'if ($null -ne $driverHold[''judged'']) { $standing[''campaign-driver''] = $driverHold[''judged''] }',
        'if ($null -ne $driverHold[''judged'']) { $standing[''campaign-driver''] = $driverHold[''judged''] }; if ($null -ne $servingHold[''judged''] -and $null -ne $servingHold[''judged''].receipt) { $standing[''S8-04''] = Get-VLiteS8CampaignS804 $servingHold[''judged''].receipt $servingHold[''lines''] $null }')
    standFailOnly = @('if ($null -ne $fail -and [string]::Equals([string]$fail.status, ''FAIL'', [StringComparison]::Ordinal)) {', 'if ($null -ne $fail) {')
    standReason = @('$row.reason = "$($fail.reason); then $message"', '$row.reason = $message')
    standObservations = @('; $row.observations = $fail.observations', '')
    # D-N4 (coordinator, the review of 75c4e78b, placed by D-N1's rule): D9 begins strictly after rows 1 and 2's last read
    # plus 2U, and b, d9At less U, divides their lines from S8-03's.
    seedThrough = @('lines = $read.lines; evidence = @($Holder.evidence); through = (Get-VLiteS8CampaignTimeText $polled) }', 'lines = $read.lines; evidence = @($Holder.evidence); through = $Context.notBeforeUtc }')
    seedWaitOneU = @('Wait-VLiteS8CampaignUntil $Seams (ConvertTo-VLiteS8CampaignTime $seedRead.through).AddSeconds(2 * $script:VLiteS8CampaignUncertaintySeconds)', 'Wait-VLiteS8CampaignUntil $Seams (ConvertTo-VLiteS8CampaignTime $seedRead.through).AddSeconds($script:VLiteS8CampaignUncertaintySeconds)')
    seedWaitNone = @('Wait-VLiteS8CampaignUntil $Seams (ConvertTo-VLiteS8CampaignTime $seedRead.through).AddSeconds(2 * $script:VLiteS8CampaignUncertaintySeconds)', '$null = $seedRead')
    d9AtBeforeWait = @('Wait-VLiteS8CampaignUntil $Seams (ConvertTo-VLiteS8CampaignTime $seedRead.through).AddSeconds(2 * $script:VLiteS8CampaignUncertaintySeconds)', '$null = $seedRead',
        '$d9At = ConvertTo-VLiteS8CampaignTime (& $Seams.Clock)', '$d9At = ConvertTo-VLiteS8CampaignTime (& $Seams.Clock); Wait-VLiteS8CampaignUntil $Seams (ConvertTo-VLiteS8CampaignTime $seedRead.through).AddSeconds(2 * $script:VLiteS8CampaignUncertaintySeconds)')
    seedBeforeC = @('before = $d9At.AddSeconds(-$script:VLiteS8CampaignUncertaintySeconds)', 'before = (ConvertTo-VLiteS8CampaignTime $seedRead.through)')
    seedAlways = @('if ($seedPolled.Count -gt 0) {', 'if ($true) {')
    seedPolledOnly = @('$seedPolled[$id] = $byId[$id]', '$null = $byId[$id]')
    seedJudgedBefore = @('before = (Get-VLiteS8CampaignTimeText $state.seed.before) }', 'through = $seedRead.through }')
    d9AtRecorded = @('$campaign.d9At = Get-VLiteS8CampaignTimeText $d9At', '$null = $d9At')
    s803FromB = @('if ($null -ne $state.seed) { $from803 = Get-VLiteS8CampaignTimeText $state.seed.before }', '$null = $state.seed')
    servingSeed = @('$servingHold -Transfer $transfer -Seed $state.seed;', '$servingHold -Transfer $transfer;')
    s803OwnLines = @('$s803 = Get-VLiteS8CampaignS803 $transfer $servingOwn', '$s803 = Get-VLiteS8CampaignS803 $transfer $servingLines')
    s804AllLines = @('Get-VLiteS8CampaignS804 $s803.receipt $servingLines $transfer.readiness', 'Get-VLiteS8CampaignS804 $s803.receipt $servingOwn $transfer.readiness')
    servingFromStart = @('if ($null -ne $Seed) { $since = $Seed.before }', '$null = $Seed')
    servingCutExclusive = @('$null -eq $since -or [long]$_.time.UtcTicks -ge [long]$since.UtcTicks', '$null -eq $since -or [long]$_.time.UtcTicks -gt [long]$since.UtcTicks')
    seedCutInclusive = @('@($own | Where-Object { [long]$_.time.UtcTicks -lt [long]$Seed.before.UtcTicks })', '@($own | Where-Object { [long]$_.time.UtcTicks -le [long]$Seed.before.UtcTicks })')
    servingNoLower = @('Update-VLiteS8CampaignSeedRows $Seed @($own | Where-Object { [long]$_.time.UtcTicks -lt [long]$Seed.before.UtcTicks }) $read ''the serving reads''', '$null = $read')
    servingStopAll = @('$receipt = @($lines | Where-Object {', '$receipt = @($all | Where-Object {', '$done = @($lines | Where-Object {', '$done = @($all | Where-Object {')
    sweepSeedCutInclusive = @('$seed = @(@($Lines) | Where-Object { [long]$_.time.UtcTicks -lt [long]$Before.UtcTicks })', '$seed = @(@($Lines) | Where-Object { [long]$_.time.UtcTicks -le [long]$Before.UtcTicks })')
    sweepFromStart = @('if ($null -ne $State.seed) { $from803 = $State.seed.before; $before = $State.seed.before }', 'if ($null -ne $State.seed) { $before = $State.seed.before }')
    sweepNoLower = @('Update-VLiteS8CampaignSeedRows $State.seed $split.seed $read ''the final sweep''', '$null = $split')
    # Later reads only lower rows 1 and 2: every lowering criterion of the poll, no presence criterion, and no PASS.
    seedLoweringPresence = @('elseif (-not $Lowering -and @($judged | Where-Object { Test-VLiteS8CampaignRefusalIs $_ $expected }).Count -eq 0) {', 'elseif (@($judged | Where-Object { Test-VLiteS8CampaignRefusalIs $_ $expected }).Count -eq 0) {')
    seedLoweringPass = @('} elseif (-not $Lowering) { $outcome = New-VLiteS8CampaignOutcome ''PASS''', '} else { $outcome = New-VLiteS8CampaignOutcome ''PASS''')
    seedRaise = @('$lowered = Get-VLiteS8CampaignSeedRows $Lines $Seed.window -Lowering', '$lowered = Get-VLiteS8CampaignSeedRows $Lines $Seed.window',
        '} elseif ([string]::Equals([string]$row.status, ''PASS'', [StringComparison]::Ordinal)) {', '} elseif ($true) {')
    seedCapPassOnly = @('} elseif ([string]::Equals([string]$row.status, ''PASS'', [StringComparison]::Ordinal)) {', '} elseif ($true) {')
    seedFailKeep = @('if (-not [string]::Equals([string]$row.status, ''FAIL'', [StringComparison]::Ordinal)) { $row.status = ''FAIL''', 'if ($true) { $row.status = ''FAIL''')
    seedLaterEvidence = @('Add-VLiteS8CampaignEvidence $row $Read', '$null = $Read')
    seedLaterObservations = @('$row.status = ''FAIL''; $row.reason = "${By}: $($low.reason)"; $row.observations[''later''] = $low.observations', '$row.status = ''FAIL''; $row.reason = "${By}: $($low.reason)"')
    seedByReason = @('$row.status = $low.status; $row.reason = "${By}: $($low.reason)"', '$row.status = $low.status; $row.reason = $low.reason')
    seedNullSeed = @('if ($null -eq $Seed) { return }', '$null = $Seed')
    # G (the live shape probe's R2): S8-01's first fault waits for w0 to settle.
    settledEmpty = @('if ($listed.Count -eq 0) { return $false }', 'if ($false) { return $false }')
    settledNoContainer = @('if ($containers.Count -eq 0) { return $false }', 'if ($false) { return $false }')
    settledReady = @('foreach ($container in $containers) { if ($container.ready -ne $true) { return $false } }', '$null = $containers')
    settledAny = @('foreach ($container in $containers) { if ($container.ready -ne $true) { return $false } }', 'if (@($containers | Where-Object { $_.ready -eq $true }).Count -gt 0) { return $true }')
    settledFirstReplica = @('foreach ($replica in $listed) {', 'foreach ($replica in @($listed[0])) {')
    settleNone = @('if (-not $Settle -or (Test-VLiteS8CampaignSettled $before)) { break }', 'if ($true) { break }')
    settleAlways = @('if (-not $Settle -or (Test-VLiteS8CampaignSettled $before)) { break }', 'if (Test-VLiteS8CampaignSettled $before) { break }')
    settleBound = @('$settleBy = [long]$start.AddSeconds($script:VLiteS8CampaignReplicaWaitSeconds).UtcTicks', '$settleBy = [long]$start.AddSeconds($script:VLiteS8CampaignReplicaPollSeconds).UtcTicks')
    settleBoundStrict = @('(& $Seams.Clock)).UtcTicks -ge $settleBy) {', '(& $Seams.Clock)).UtcTicks -gt $settleBy) {')
    settleCadence = @(('            return $repetition' + "`n" + '        }' + "`n" + '        & $Seams.Sleep $script:VLiteS8CampaignReplicaPollSeconds'),
        ('            return $repetition' + "`n" + '        }' + "`n" + '        & $Seams.Sleep $script:VLiteS8CampaignConsolePollSeconds'))
    settleNamesLast = @('foreach ($replica in $before) { $null = $names.Add([string]$replica.name) }', '$names.Clear(); foreach ($replica in $before) { $null = $names.Add([string]$replica.name) }')
    settleRecordFirst = @('$repetition.before = $before', 'if (@($repetition.before).Count -eq 0) { $repetition.before = $before }')
    s801SettleFirst = @('$settle = $true', '$settle = $false')
    s801SettleOnce = @('$settle = $false', '$null = $settle')
    # M11 (coordinator, 2026-12-08): Feed::poll_once's line is an event only when exact, and no row judges an event: any
    # event value, its case ignored, extra members or any code read as one; one read as a refusal; and events in rows 1
    # and 2's spans, satisfying or FAILing a row, or neither recorded nor observed with their code.
    pollEventAny = @('-not [string]::Equals($value.event, $script:VLiteS8CampaignPollFailed, [StringComparison]::Ordinal) -or', '')
    pollEventCase = @('[string]::Equals($value.event, $script:VLiteS8CampaignPollFailed, [StringComparison]::Ordinal)', '[string]::Equals($value.event, $script:VLiteS8CampaignPollFailed, [StringComparison]::OrdinalIgnoreCase)')
    pollExtraKeys = @('$value = ConvertFrom-VLiteS8CampaignObject $Log.TrimEnd() @(''code'', ''event'')',
        '$value = $null; try { $parsed = @(ConvertFrom-VLiteS8Json $Log.TrimEnd()); if ($parsed.Count -eq 1 -and $parsed[0] -is [Collections.IDictionary] -and $parsed[0].Contains(''code'') -and $parsed[0].Contains(''event'')) { $value = $parsed[0] } } catch { $value = $null }')
    pollCodeGrammar = @(' -or $value.code -cnotmatch ''\A[a-z][a-z0-9_]*\z''', '')
    pollAsRefusal = @('{ $entry.kind = ''event''; $entry.code = $pollFailed.code }', '{ $entry.kind = ''refusal''; $entry.code = $pollFailed.code }')
    pollInSpan = @('{ $events.Add($line); continue }', '{ $events.Add($line) }',
        'if (-not ([string]::Equals([string]$line.kind, ''refusal'', [StringComparison]::Ordinal) -or (Test-VLiteS8CampaignUnreadable $line ''refusal''))) { continue }',
        'if (-not ([string]::Equals([string]$line.kind, ''refusal'', [StringComparison]::Ordinal) -or [string]::Equals([string]$line.kind, ''event'', [StringComparison]::Ordinal) -or (Test-VLiteS8CampaignUnreadable $line ''refusal''))) { continue }')
    pollJudged = @('{ $events.Add($line); continue }', '{ $events.Add($line) }',
        'if (-not ([string]::Equals([string]$line.kind, ''refusal'', [StringComparison]::Ordinal) -or (Test-VLiteS8CampaignUnreadable $line ''refusal''))) { continue }',
        'if (-not ([string]::Equals([string]$line.kind, ''refusal'', [StringComparison]::Ordinal) -or [string]::Equals([string]$line.kind, ''event'', [StringComparison]::Ordinal) -or (Test-VLiteS8CampaignUnreadable $line ''refusal''))) { continue }',
        'elseif (-not $Lowering -and @($judged | Where-Object { Test-VLiteS8CampaignRefusalIs $_ $expected }).Count -eq 0) {',
        'elseif (-not $Lowering -and @($judged | Where-Object { (Test-VLiteS8CampaignRefusalIs $_ $expected) -or ([string]::Equals([string]$_.kind, ''event'', [StringComparison]::Ordinal) -and [string]::Equals([string]$_.code, [string]$expected[0], [StringComparison]::Ordinal)) }).Count -eq 0) {')
    pollFails = @('{ $events.Add($line); continue }', '{ $events.Add($line) }',
        'if (-not ([string]::Equals([string]$line.kind, ''refusal'', [StringComparison]::Ordinal) -or (Test-VLiteS8CampaignUnreadable $line ''refusal''))) { continue }',
        'if (-not ([string]::Equals([string]$line.kind, ''refusal'', [StringComparison]::Ordinal) -or [string]::Equals([string]$line.kind, ''event'', [StringComparison]::Ordinal) -or (Test-VLiteS8CampaignUnreadable $line ''refusal''))) { continue }',
        '@($judged | Where-Object { [string]::Equals([string]$_.kind, ''refusal'', [StringComparison]::Ordinal) -and -not (Test-VLiteS8CampaignRefusalIs $_ $expected) })',
        '@($judged | Where-Object { ([string]::Equals([string]$_.kind, ''refusal'', [StringComparison]::Ordinal) -or [string]::Equals([string]$_.kind, ''event'', [StringComparison]::Ordinal)) -and -not (Test-VLiteS8CampaignRefusalIs $_ $expected) })')
    pollUnrecorded = @('events = @($events | ForEach-Object { Get-VLiteS8CampaignObservation $_ })', 'events = @()')
    pollObservedCode = @('if ([string]::Equals([string]$Line.kind, ''event'', [StringComparison]::Ordinal)) { $observation.code = $Line.code }', 'if ($false) { $observation.code = $Line.code }')
}
# Source mutants (M11): name -> a product source the suite pins, an exact text found once in it, and its replacement. Each
# drifts only Read-Source's copy and leaves the module as it is, so only the pin can kill it: each stands for the pin's
# removal, which it would survive.
$sourceMutants = [ordered]@{
    # Feed::poll_once's line gains a member: the console reader would read it as an unreadable refusal line again.
    pollPinDrift = @('src/server/control_state.rs', 'json!({"event":"control_state_poll_failed","code":error.code}).to_string(),',
        'json!({"event":"control_state_poll_failed","code":error.code,"status":error.status.as_u16()}).to_string(),')
    # Batch 78: seed-receipt.json's sources drift; each pin in section 15 is the only thing that can kill its drift.
    seedOrderDrift = @('src/server/tenant_provisioning/seed.rs', "pub(super) struct SeedReceipt {`n    pub(super) schema: String,`n    pub(super) operation_id: String,`n    pub(super) configuration_digest: String,`n",
        "pub(super) struct SeedReceipt {`n    pub(super) schema: String,`n    pub(super) configuration_digest: String,`n    pub(super) operation_id: String,`n")
    seedLineageDrift = @('src/server/tenant_provisioning/seed.rs', "    pub(super) lineage: u64,`n", "    pub(super) lineage: String,`n")
    seedLfDrift = @('src/server/tenant_provisioning/seed.rs', "    let mut body = serde_json::to_vec(receipt).expect(""serializing to memory cannot fail"");`n    body.push(b'\n');`n",
        "    let mut body = serde_json::to_vec(receipt).expect(""serializing to memory cannot fail"");`n")
    seedRefDrift = @('src/server/tenant_provisioning/seed/no_readers_authorization.rs', "        seed_receipt_digest: seed_ref.sha256.clone(),`n", "        seed_receipt_digest: published.seed_receipt_digest.clone(),`n")
    seedLeafDrift = @('src/server/tenant_provisioning/seed/no_readers_authorization.rs', ('    "seed-receipt.json",' + "`n" + '    "seed-intent.json",' + "`n"), ('    "seed-intent.json",' + "`n" + '    "seed-receipt.json",' + "`n"))
    # The F1 extras (the CI child's audit): the product's reader admits lineage 0, or lineage_hex drops its padding.
    seedNonzeroDrift = @('src/server/tenant_provisioning/seed/no_readers_authorization.rs', "    if seed.lineage == 0 || cloud::lineage_hex(seed.lineage) != origin.lineage {`n",
        "    if cloud::lineage_hex(seed.lineage) != origin.lineage {`n")
    seedHexDrift = @('src/server/cloud_backup.rs', "    format!(""{lineage:016x}"")`n", "    format!(""{lineage:x}"")`n")
    # R-AUDIT-F6: the bootstrap's report reads an archive status, or a loss serializes untagged; section 13b's pins kill each.
    reportBootstrapDrift = @('src/server/tenant_provisioning/transfer.rs', "    let report = failover::report_from(&observed, None, None)`n",
        "    let report = failover::report_from(&observed, archive_status.as_ref(), None)`n")
    lossTagDrift = @('src/server/failover.rs', "#[serde(tag = ""kind"", rename_all = ""snake_case"")]`npub(super) enum Loss {`n",
        "#[serde(rename_all = ""snake_case"")]`npub(super) enum Loss {`n")
}
if ($Mutants) {
    # Each mutant runs the whole suite in a new process of this shell; the comment-only control must survive. A
    # child's stderr is data here: under Stop, Windows PowerShell 5.1 would turn it into a terminating error.
    $ErrorActionPreference = 'Continue'
    $shell = (Get-Process -Id $PID).Path
    $failures = [Collections.Generic.List[string]]::new()
    foreach ($name in @(@($mutantTable.Keys) + @($sourceMutants.Keys))) {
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
    Write-Output "s8-campaign mutants: $($mutantTable.Count - 1 + $sourceMutants.Count) killed, the control survives"
    return
}
# The module reads functions qualify-disposable-writer.ps1 loads (its header names them).
. (Join-Path $PSScriptRoot 'qualify-disposable-writer.ps1')
$script:SourceMutant = $null
if ($Mutation -and $sourceMutants.Contains($Mutation)) {
    if ($mutantTable.Contains($Mutation)) { throw "Mutant anchor must match exactly once: $Mutation names two mutants" }
    # Read-Source applies it; the module is loaded as it is.
    $script:SourceMutant = @($sourceMutants[$Mutation])
    . $modulePath
} elseif ($Mutation) {
    if (-not $mutantTable.Contains($Mutation)) { throw "Unknown mutant $Mutation" }
    $source = [IO.File]::ReadAllText($modulePath)
    $mutantEntry = @($mutantTable[$Mutation])
    if ($mutantEntry.Count -lt 2 -or $mutantEntry.Count % 2 -ne 0) { throw "Mutant anchor must match exactly once: $Mutation" }
    for ($mutantIndex = 0; $mutantIndex -lt $mutantEntry.Count; $mutantIndex += 2) {
        $pair = @([string]$mutantEntry[$mutantIndex], [string]$mutantEntry[$mutantIndex + 1])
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
    }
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
function Read-Source([string]$Relative) {
    $text = [IO.File]::ReadAllText((Join-Path $repoRoot $Relative)).Replace("`r`n", "`n")
    if ($null -ne $script:SourceMutant -and [string]::Equals($Relative, [string]$script:SourceMutant[0], [StringComparison]::Ordinal)) {
        $anchor = [string]$script:SourceMutant[1]
        $at = $text.IndexOf($anchor, [StringComparison]::Ordinal)
        if ($at -lt 0 -or $text.IndexOf($anchor, $at + 1, [StringComparison]::Ordinal) -ge 0) { throw "Mutant anchor must match exactly once: $Mutation" }
        $text = $text.Replace($anchor, [string]$script:SourceMutant[2])
    }
    return $text
}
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
$lineIntentQuarantine = New-WitnessLine 'quarantine' -Stage 'intent'
$lineReceiptOther = $lineReceipt.Replace(('e' * 32), ('7' * 32))
function New-Row([string]$Time, [string]$Log, [string]$Replica = $script:Fx.w0Rep1, [string]$Revision = $script:Fx.w0Rev, [string]$App = $script:Fx.w0App) {
    return @{ TimeGenerated = $Time; ContainerAppName = $App; RevisionName = $Revision; ContainerGroupName = $Replica; Log = $Log
        _ResourceId = $script:VLiteS8EnvironmentId }
}
function Get-Lines([object[]]$Rows) { return ,(ConvertFrom-VLiteS8CampaignConsole $Rows $script:Fx.w0App $script:Fx.identity) }
function Move-Rows([object[]]$Rows, [int]$Seconds) {
    # Copies of Rows, each logged Seconds later: a world whose rows 1 and 2 poll longer reaches T later, so its post-T lines
    # are logged later too.
    return ,@(foreach ($row in $Rows) {
            $copy = @{} + $row
            $copy.TimeGenerated = Get-VLiteS8CampaignTimeText (ConvertTo-VLiteS8CampaignTime $row.TimeGenerated).AddSeconds($Seconds)
            $copy
        })
}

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
# M11 (coordinator, 2026-12-08): Feed::poll_once logs each failed control-state poll as exactly {code, event}, its keys
# sorted, so the line starts with the refusal marker. The console reader reads that exact line as an event.
$pollFailedLine = 'json!({"event":"control_state_poll_failed","code":error.code}).to_string(),'
Same (@((Read-Source 'src/server/control_state.rs').Split("`n") | Where-Object { [string]::Equals($_.Trim(), $pollFailedLine, [StringComparison]::Ordinal) }).Count) 1 'Feed::poll_once''s control_state_poll_failed line changed: re-derive the console reader''s event line (M11)'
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
# S2's witness lines (AD-C7, AD-C8, the review of 73b32006): event()'s keys and every key an event adds sort after "base",
# so each line starts with the witness marker; receipt and quarantined are its only events, the ones the parser
# interprets; claimed() moves to stage claimed before receipt.json; and a quarantine prints the stage it reached.
$image = Read-Source 'src/server/writer_authority/image.rs'
$witnessKeys = [Collections.Generic.List[string]]::new()
foreach ($match in [regex]::Matches((Get-RustBody $image '    fn event(&self, event: &str) -> Value {'), '(?m)^            "([a-z_]+)":')) { $witnessKeys.Add($match.Groups[1].Value) }
foreach ($match in [regex]::Matches($image, 'event\["([a-z_]+)"\] = ')) { $witnessKeys.Add($match.Groups[1].Value) }
Assert ($witnessKeys.Contains('base') -and $witnessKeys.Contains('event') -and $witnessKeys.Contains('stage') -and $witnessKeys.Count -ge 16) 'event() and its additions were not read: re-derive the witness marker'
foreach ($key in $witnessKeys) {
    Assert ([string]::Equals($key, 'base', [StringComparison]::Ordinal) -or [string]::CompareOrdinal('base', $key) -lt 0) "the witness key $key sorts before base: re-derive the witness marker"
}
$witnessEvents = [string[]]@([regex]::Matches($image, 'self\.event\("([a-z_]+)"\)') | ForEach-Object { $_.Groups[1].Value })
[Array]::Sort($witnessEvents, [StringComparer]::Ordinal)
Same ($witnessEvents -join ',') 'writer_image_quarantined,writer_image_receipt' 'S2 prints another witness event: re-derive the claim rules (AD-C7, AD-C8)'
$interpreted = [string[]]@($script:VLiteS8WitnessEventFields.Keys)
[Array]::Sort($interpreted, [StringComparer]::Ordinal)
Same ($interpreted -join ',') ($witnessEvents -join ',') 'the witness parser interprets exactly the events S2 prints'
$claimedBody = Get-RustBody $image '    pub(in crate::server) fn claimed(&mut self, receipt: &ClaimReceipt) -> Result<(), String> {'
$stageAt = $claimedBody.IndexOf('self.image.stage = Stage::Claimed;', [StringComparison]::Ordinal)
Assert ($stageAt -gt 0 -and $claimedBody.IndexOf('write_new(&self.dir, RECEIPT_FILE, &receipt.bytes)', [StringComparison]::Ordinal) -gt $stageAt) 'claimed() no longer moves to stage claimed before receipt.json: re-derive AD-C7'
Assert $claimedBody.Contains('crate::server::log_stderr("info", "writer_image", event.to_string());') 'the receipt no longer prints through log_stderr'
$quarantineBody = Get-RustBody $image '    pub(in crate::server) fn quarantine(&mut self, error: String, now_ms: u64) -> String {'
Assert ($quarantineBody.Contains("        let reached = self.image.stage;`n") -and $quarantineBody.Contains('event["stage"] = json!(reached);') -and
    $quarantineBody.Contains('crate::server::logs::stderr_quiet("warn", "writer_image", event.to_string());')) 'a quarantine no longer prints the stage it reached: re-derive AD-C7 and AD-C8'
Assert ((Get-RustBody $logs 'pub(super) fn stderr_quiet(level: &''static str, target: &str, message: String) {') -cmatch '\n    let _ = writeln!\(std::io::stderr\(\)\.lock\(\), "\{message\}"\);\n') 'logs::stderr_quiet no longer prints its message unchanged'
Assert ((Read-Source 'src/server/writer_authority/image/witness.rs').Contains("#[serde(rename_all = ""snake_case"")]`npub(in crate::server) enum Stage {`n    Intent,`n    Restored,`n    Claimed,`n    Quarantined,`n}`n")) 'witness.rs Stage changed: re-derive the stage names'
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
Same (@($lines | ForEach-Object { $_.kind }) -join ',') 'refusal,witness,admission,unreadable,refusal,witness,unreadable,unreadable,other' 'kinds in log order, equal times in the workspace''s order'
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
# AD-C8: a quarantine at stage restored may be a landed claim; at stage intent or claimed, or a receipt, it is not one that may.
$stages = Get-Lines @((New-Row '2026-12-05T10:00:00Z' $lineQuarantine), (New-Row '2026-12-05T10:00:01Z' $lineIntentQuarantine), (New-Row '2026-12-05T10:00:02Z' $lineClaimedQuarantine),
    (New-Row '2026-12-05T10:00:03Z' $lineReceipt), (New-Row '2026-12-05T10:00:04Z' $lineMissing), (New-Row '2026-12-05T10:00:05Z' $lineForeignReceipt))
Same (@($stages | ForEach-Object { Test-VLiteS8CampaignMaybeClaim $_ }) -join ',') 'True,False,False,False,False,False' 'only a quarantine at stage restored may be a landed claim (AD-C8)'
# A witness-marked line that is not exactly one event S2 prints may hide a claim (the review of 73b32006, drift-probe).
$unknownEvent = $lineReceipt.Replace('writer_image_receipt', 'writer_image_claim_unconfirmed').Replace(',"writer_id_prefix":"abcdef01"', '')
Same (@((Get-Lines @((New-Row '2026-12-05T10:00:00Z' $unknownEvent), (New-Row '2026-12-05T10:00:01Z' '{"base":{},"note":"no event"}'))) | ForEach-Object { "$($_.kind)/$($_.marker)" }) -join ',') 'unreadable/witness,unreadable/witness' 'a witness-marked line naming no event S2 prints is unreadable'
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
# M11 (coordinator, 2026-12-08, batch 75): Feed::poll_once's line for a failed control-state poll,
# {"code":<code>,"event":"control_state_poll_failed"}, starts with the refusal marker but is the product's own event, not
# a refusal line: an event, which rows 1 and 2 record and no row judges. Before the control step publishes, each w0 start
# prints it, then main's startup_or_shutdown_failure and {"error"} lines, which carry no marker. The run-3-shaped world:
# run 3's seed window, and w0 starting before the seed, between seed end + M and the publish, and after the publish.
$pollMissing = '{"code":"control_state_missing","event":"control_state_poll_failed"}'
$pollUnavailable = '{"code":"control_state_unavailable","event":"control_state_poll_failed"}'
$failMissing = '{"event":"startup_or_shutdown_failure","message":"control_state_missing: control state is not published"}'
$errorMissing = '{"error":"control_state_missing: control state is not published"}'
$failClaimed = '{"event":"startup_or_shutdown_failure","message":"writer_authority_claimed: explicit failover is required before another writer starts"}'
$run3Window = [ordered]@{ startUtc = '2026-12-08T20:08:08Z'; endUtc = '2026-12-08T20:08:45Z' }
$run3 = @((New-Row '2026-12-08T20:03:02Z' $pollMissing), (New-Row '2026-12-08T20:03:02Z' $failMissing), (New-Row '2026-12-08T20:03:02Z' $errorMissing),
    (New-Row '2026-12-08T20:11:30Z' $pollMissing), (New-Row '2026-12-08T20:11:30Z' $failMissing), (New-Row '2026-12-08T20:11:30Z' $errorMissing),
    (New-Row '2026-12-08T20:18:40Z' $lineClaimed), (New-Row '2026-12-08T20:18:40Z' $failClaimed))
$run3Rows = Get-Seed $run3 $run3Window
Same-Row $run3Rows['S8-03-seed-claimed'] 'PASS' $passClaimed 'M11: the run-3-shaped world, with a w0 start between seed end + M and the publish'
Same-Row $run3Rows['S8-03-authority-missing'] 'INCOMPLETE' 'no writer_authority_missing 503 line before seed start - M' 'M11: row 1 still needs its writer_authority_missing line'
# An exact event line is never judged: whatever its code, before the seed, inside its window or after it, it neither
# satisfies a row nor FAILs or caps one, so row 1 stays INCOMPLETE without its writer_authority_missing line and row 2
# without its writer_authority_claimed line.
foreach ($code in @('writer_authority_missing', 'writer_authority_claimed', 'control_state_missing')) {
    $eventLine = '{"code":"' + $code + '","event":"control_state_poll_failed"}'
    $rows = Get-Seed @((New-Row '2026-12-05T09:10:00Z' $eventLine), (New-Row '2026-12-05T09:31:00Z' $eventLine), (New-Row '2026-12-05T09:40:00Z' $eventLine))
    Same-Row $rows['S8-03-authority-missing'] 'INCOMPLETE' 'no writer_authority_missing 503 line before seed start - M' "M11: a $code event line never satisfies row 1"
    Same-Row $rows['S8-03-seed-claimed'] 'INCOMPLETE' 'no writer_authority_claimed 409 line after seed end + M' "M11: a $code event line never satisfies row 2"
    $rows = Get-Seed @((New-Row '2026-12-05T09:10:00Z' $lineMissing), (New-Row '2026-12-05T09:11:00Z' $eventLine), (New-Row '2026-12-05T09:31:00Z' $eventLine),
        (New-Row '2026-12-05T09:40:00Z' $lineClaimed), (New-Row '2026-12-05T09:41:00Z' $eventLine))
    Same-Row $rows['S8-03-authority-missing'] 'PASS' $passMissing "M11: a $code event line never FAILs or caps row 1"
    Same-Row $rows['S8-03-seed-claimed'] 'PASS' $passClaimed "M11: a $code event line never FAILs or caps row 2"
    Same (@($rows['S8-03-seed-claimed'].observations.events | ForEach-Object { "$($_.time) $($_.code)" }) -join ',') ("2026-12-05T09:11:00.0000000Z $code," +
        "2026-12-05T09:31:00.0000000Z $code,2026-12-05T09:41:00.0000000Z $code") "M11: the $code event lines are recorded as events, in log order"
}
# D-N4: a later read's event lines before b lower neither row.
$lowered = Get-VLiteS8CampaignSeedRows (Get-Lines @((New-Row '2026-12-05T09:10:00Z' $pollMissing), (New-Row '2026-12-05T09:31:00Z' $pollMissing),
        (New-Row '2026-12-05T09:40:00Z' $pollMissing))) $seed -Lowering
Assert ($null -eq $lowered['S8-03-authority-missing'] -and $null -eq $lowered['S8-03-seed-claimed']) 'M11: a later read''s event lines lower neither row (D-N4)'
# What rows 1 and 2 record of the run-3-shaped world's event lines.
$run3Seen = $run3Rows['S8-03-seed-claimed'].observations
Same (@($run3Seen.events | ForEach-Object { "$($_.time) $($_.kind) $($_.code) $($_.replica)" }) -join ',') ("2026-12-08T20:03:02.0000000Z event control_state_missing $($script:Fx.w0Rep1)," +
    "2026-12-08T20:11:30.0000000Z event control_state_missing $($script:Fx.w0Rep1)") 'M11: row 2 records the event lines, each by its time, code and replica'
Same (Get-Keys @($run3Seen.events)[0]) 'code,kind,replica,revision,time' 'M11: an event''s observation never holds the line'
Same "$(@($run3Seen.refusals | ForEach-Object { $_.code }) -join ',') | $(@($run3Seen.recorded).Count) $(@($run3Seen.unreadable).Count)" 'writer_authority_claimed | 0 0' 'M11: no event line is among the refusals row 2 judged, those it recorded or the unreadable lines'
Same (@($run3Rows['S8-03-authority-missing'].observations.events | ForEach-Object { $_.time }) -join ',') '2026-12-08T20:03:02.0000000Z,2026-12-08T20:11:30.0000000Z' 'M11: row 1 records them too'
Assert ($pollFailedLine.Contains('"event":"' + $script:VLiteS8CampaignPollFailed + '"')) 'M11: the event the console reader reads is the one Feed::poll_once prints'
# The exact line is an event, with its code and the refusal marker, a CR after it included; main's two lines carry no marker.
$m11Lines = Get-Lines @((New-Row '2026-12-08T20:03:02Z' $pollMissing), (New-Row '2026-12-08T20:03:03Z' $pollUnavailable), (New-Row '2026-12-08T20:03:04Z' ($pollMissing + "`r")),
    (New-Row '2026-12-08T20:03:05Z' $failMissing), (New-Row '2026-12-08T20:03:06Z' $errorMissing))
Same (@($m11Lines | ForEach-Object { "$($_.kind)/$($_.marker)/$($_.code)" }) -join ',') ('event/refusal/control_state_missing,event/refusal/control_state_unavailable,' +
    'event/refusal/control_state_missing,other//,other//') 'M11: the exact event line is an event, with its code and the refusal marker'
Same (Get-Keys $m11Lines[0]) 'code,kind,marker,replica,revision,time' 'M11: an event line has its code and no status'
# Anything else that starts with the refusal marker keeps the refusal reader's path, so it stays an unreadable refusal line:
# another event, in another case or with a space; no event or one that isn't a string; an extra or case-alias member; a
# code outside the grammar, escaped or not; and a malformed body.
foreach ($bad in @('{"code":"control_state_missing","event":"control_state_poll_succeeded"}', '{"code":"control_state_missing","event":"Control_State_Poll_Failed"}',
        '{"code":"control_state_missing","event":"CONTROL_STATE_POLL_FAILED"}', '{"code":"control_state_missing","event":"control_state_poll_failed "}',
        '{"code":"control_state_missing","event":5}', '{"code":"control_state_missing","event":null}', '{"code":"control_state_missing"}',
        '{"code":"control_state_missing","event":"control_state_poll_failed","status":503}',
        '{"code":"control_state_missing","error":"control_state_missing: x","event":"control_state_poll_failed"}',
        '{"code":"control_state_missing","event":"control_state_poll_failed","Event":"control_state_poll_failed"}',
        '{"code":"Control_state_missing","event":"control_state_poll_failed"}', '{"code":"CONTROL_STATE_MISSING","event":"control_state_poll_failed"}',
        '{"code":"\u0043ontrol_state_missing","event":"control_state_poll_failed"}', '{"code":"1control_state_missing","event":"control_state_poll_failed"}',
        '{"code":"_control_state_missing","event":"control_state_poll_failed"}', '{"code":"control-state-missing","event":"control_state_poll_failed"}',
        '{"code":"control state missing","event":"control_state_poll_failed"}', '{"code":"","event":"control_state_poll_failed"}',
        '{"code":"control_state_missing\n","event":"control_state_poll_failed"}',
        '{"code":"control_state_missing","code":"control_state_missing","event":"control_state_poll_failed"}',
        '{"code":"control_state_missing","event":"control_state_poll_failed"', '{"code":"control_state_missing","event":"control_state_poll_failed"}{}', '{"code":"')) {
    Same (@((Get-Lines @((New-Row '2026-12-08T20:03:02Z' $bad))) | ForEach-Object { "$($_.kind)/$($_.marker)" }) -join ',') 'unreadable/refusal' "M11: an unreadable refusal line, not an event: $bad"
}
# A code that isn't a string carries no refusal marker: it is never an event, and the campaign's query never returns it.
Same (@((Get-Lines @((New-Row '2026-12-08T20:03:02Z' '{"code":5,"event":"control_state_poll_failed"}'), (New-Row '2026-12-08T20:03:03Z' '{"code":null,"event":"control_state_poll_failed"}'))) |
        ForEach-Object { "$($_.kind)/$($_.marker)" }) -join ',') 'other/,other/' 'M11: a code that isn''t a string carries no marker'
$rows = Get-Seed @((New-Row '2026-12-05T09:20:00Z' $lineMissing), (New-Row '2026-12-05T09:30:30Z' $lineBaseMissing),
    (New-Row '2026-12-05T09:40:00Z' $lineClaimed), (New-Row '2026-12-05T09:31:00Z' $lineMissing), (New-Row '2026-12-05T09:21:00Z' $lineAdmission),
    (New-Row '2026-12-05T09:22:00Z' $lineIntentQuarantine))
Same (@($rows.Keys) -join ',') 'S8-03-authority-missing,S8-03-seed-claimed' 'the two rows, in table order'
Same-Row $rows['S8-03-authority-missing'] 'PASS' $passMissing 'row 1'
Same-Row $rows['S8-03-seed-claimed'] 'PASS' $passClaimed 'row 2'
$missingSeen = $rows['S8-03-authority-missing'].observations
# The lines it judged are its refusals (D-N4 renames them, so its judged span can be recorded).
Same "$(Get-Keys $missingSeen) | $(@($missingSeen.refusals).Count) $(@($missingSeen.recorded).Count) $(@($missingSeen.claims).Count)" 'claims,events,maybeClaims,recorded,refusals,unreadable | 1 2 0' 'row 1 judges one line and records the window''s two'
$firstRefusal = @($missingSeen.refusals)[0]
Same (Get-Keys $firstRefusal) 'code,kind,replica,revision,status,time' 'an observation never holds the line'
Same "$($firstRefusal.time) $($firstRefusal.code)" '2026-12-05T09:20:00.0000000Z writer_authority_missing' 'the judged line'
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
# A quarantine at stage intent, an admission or a line with no marker is never judged.
$rows = Get-Seed @((New-Row '2026-12-05T09:05:00Z' $lineMissing), (New-Row '2026-12-05T09:06:00Z' $lineIntentQuarantine), (New-Row '2026-12-05T09:08:00Z' $lineAdmission),
    (New-Row '2026-12-05T09:45:00Z' $lineClaimed), (New-Row '2026-12-05T09:46:00Z' 'plain text'))
Same-Row $rows['S8-03-authority-missing'] 'PASS' $passMissing 'non-refusal lines are not judged by row 1'
Same-Row $rows['S8-03-seed-claimed'] 'PASS' $passClaimed 'non-refusal lines are not judged by row 2'
# AD-C8: a quarantine at stage restored may be a landed claim, so anywhere before T it leaves both rows INCOMPLETE, below a
# claim, a wrong code and an unreadable witness line (a witness-marked line with no event is one).
$restoredReason = 'a quarantine at stage restored before T, which may be a landed claim (AD-C8)'
foreach ($time in @('2026-12-05T09:06:00Z', '2026-12-05T09:31:00Z', '2026-12-05T09:50:00Z')) {
    $rows = Get-Seed @((New-Row '2026-12-05T09:05:00Z' $lineMissing), (New-Row $time $lineQuarantine), (New-Row '2026-12-05T09:45:00Z' $lineClaimed))
    Same-Row $rows['S8-03-authority-missing'] 'INCOMPLETE' $restoredReason "row 1 with a restored-stage quarantine at $time"
    Same-Row $rows['S8-03-seed-claimed'] 'INCOMPLETE' $restoredReason "row 2 with a restored-stage quarantine at $time"
    Same (@($rows['S8-03-seed-claimed'].observations.maybeClaims | ForEach-Object { "$($_.event) $($_.stage)" }) -join ',') 'writer_image_quarantined restored' "the quarantine at $time is observed"
}
$rows = Get-Seed @((New-Row '2026-12-05T09:05:00Z' $lineCapacity), (New-Row '2026-12-05T09:06:00Z' $lineQuarantine), (New-Row '2026-12-05T09:45:00Z' $lineClaimed))
Same-Row $rows['S8-03-authority-missing'] 'FAIL' 'a refusal before seed start - M other than writer_authority_missing 503' 'a wrong code outranks a restored-stage quarantine'
Same-Row $rows['S8-03-seed-claimed'] 'INCOMPLETE' $restoredReason 'row 2 is capped by it'
$rows = Get-Seed @((New-Row '2026-12-05T09:05:00Z' $lineMissing), (New-Row '2026-12-05T09:06:00Z' $lineQuarantine), (New-Row '2026-12-05T09:07:00Z' $lineClaimedQuarantine),
    (New-Row '2026-12-05T09:45:00Z' $lineClaimed))
Same-Row $rows['S8-03-seed-claimed'] 'FAIL' 'a claim before T' 'a claim outranks a restored-stage quarantine'
$rows = Get-Seed @((New-Row '2026-12-05T09:05:00Z' $lineMissing), (New-Row '2026-12-05T09:06:00Z' $lineQuarantine), (New-Row '2026-12-05T09:07:00Z' '{"base":{},"note":"no event"}'),
    (New-Row '2026-12-05T09:45:00Z' $lineClaimed))
Same-Row $rows['S8-03-seed-claimed'] 'INCOMPLETE' 'an unreadable witness line before T' 'a witness-marked line with no event is unreadable, above a restored-stage quarantine'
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
Same $seen.through '2026-12-05T09:35:30.0000000Z' 'the poll''s span runs through the clock after its last read, c (D-N4)'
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
Same $seen.through '2026-12-05T09:50:00.0000000Z' 'c is the clock after the bound''s last read'
New-ConsoleWorld @(,@((New-Row '2026-12-05T09:10:00Z' $lineMissing), (New-Row '2026-12-05T09:40:00Z' $lineMissing)))
$seen = Invoke-VLiteS8CampaignSeedRefusals $context $consoleSeams
Same "$($seen.rows['S8-03-seed-claimed'].status) $($script:World.calls.Count)" 'FAIL 1' 'a decided FAIL ends the wait at once'
foreach ($bad in @($null, 'rows', @{ evidence = @() }, @{ rows = 'a row' }, @{ rows = $null })) {
    $script:World.reads = @(,$bad)
    $badSeams = @{ Clock = $consoleSeams.Clock; Sleep = $consoleSeams.Sleep; ReadConsole = { param($Request) return $script:World.reads[0] } }
    Refuses { Invoke-VLiteS8CampaignSeedRefusals $context $badSeams } 'console read' "the console read '$bad'"
}
# C1 (the review of 2fe27f76): the holder is Read-VLiteS8CampaignConsole's last parameter, optional and passed by name, so
# S3's positional call (s8-campaign-seams.test.ps1:707) reads as it did before B2: its lines and evidence, with no holder,
# and a $null holder is the same. With one, the read's evidence joins it.
New-ConsoleWorld @(,$early)
$script:Pinned = $null
Same (Get-Failure { $script:Pinned = Read-VLiteS8CampaignConsole $consoleSeams $script:Fx.w0App $refusalAndWitness '2026-12-05T09:00:00Z' $identity }) '' 'S3''s positional call reads without a holder'
Same "$(@($script:Pinned.lines | ForEach-Object { $_.code }) -join ',') $($script:Pinned.evidence -join ',') $($script:World.calls[0].app)" "writer_authority_missing read-1 $($script:Fx.w0App)" 'its lines and its evidence, without nulls'
Same (Get-Failure { $script:Pinned = Read-VLiteS8CampaignConsole $consoleSeams $script:Fx.w0App $refusalAndWitness '2026-12-05T09:00:00Z' $identity -Holder $null }) '' 'a $null holder is no holder'
$hold = [ordered]@{ evidence = @('x') }
$null = Read-VLiteS8CampaignConsole $consoleSeams $script:Fx.w0App $refusalAndWitness '2026-12-05T09:00:00Z' $identity -Holder $hold
Same "$($hold.evidence -join ',') $($script:Pinned.evidence -join ',')" 'x,read-3 read-2' 'with a holder, the read''s evidence joins it'
# Ruling 6 (the review of 2fe27f76): the poll's holder keeps both rows as each read judged them, so a stop keeps a FAIL
# that no later read can undo.
New-ConsoleWorld @(,@((New-Row '2026-12-05T09:10:00Z' $lineClaimed)))
$hold = [ordered]@{ evidence = @() }
$seen = Invoke-VLiteS8CampaignSeedRefusals $context $consoleSeams $hold
Same "$($hold.rows.'S8-03-authority-missing'.status) $($hold.rows.'S8-03-seed-claimed'.status) $([object]::ReferenceEquals($hold.rows, $seen.rows)) $($script:World.calls.Count)" 'FAIL INCOMPLETE True 31' 'the holder keeps the rows its last read judged'
# D-N4 (coordinator, the review of 75c4e78b): rows 1 and 2 own every line before b, D9's first clock read less U, in each
# later read too, and a later read only lowers them. Lowering applies the poll's lowering criteria to each row's span: a
# claim, or a refusal in a row's span with another code or status, FAILs; an unreadable witness line, a quarantine at stage
# restored or an unreadable refusal line in its span caps. A missing expected line is no criterion there, no row passes,
# and a row nothing lowers is $null.
function Get-Lowered([object[]]$Rows) { return (Get-VLiteS8CampaignSeedRows (Get-Lines $Rows) $seed -Lowering) }
function Format-Lowered($Rows) {
    return (@(foreach ($id in @('S8-03-authority-missing', 'S8-03-seed-claimed')) { if ($null -eq $Rows[$id]) { '-' } else { "$($Rows[$id].status): $($Rows[$id].reason)" } }) -join ' | ')
}
Same (Format-Lowered (Get-VLiteS8CampaignSeedRows (Get-Lines @()) $seed -Lowering)) '- | -' 'lowering: no lines lower neither row'
foreach ($case in @(
        @(@((New-Row '2026-12-05T09:10:00Z' $lineMissing), (New-Row '2026-12-05T09:40:00Z' $lineClaimed), (New-Row '2026-12-05T09:31:00Z' $lineBaseMissing), (New-Row '2026-12-05T10:00:00Z' $lineIntentQuarantine)),
            '- | -', 'the expected refusals, a recorded one and an intent quarantine'),
        @(@((New-Row '2026-12-05T09:10:00Z' $lineMissing), (New-Row '2026-12-05T09:11:00Z' $lineAdmission)), '- | -', 'no claimed line: a missing expected line is no criterion'),
        @(@((New-Row '2026-12-05T10:00:00Z' $lineReceipt), (New-Row '2026-12-05T10:00:01Z' $lineMissing)), 'FAIL: a claim before T | FAIL: a claim before T', 'a claim'),
        @(@((New-Row '2026-12-05T09:10:00Z' $lineCapacity), (New-Row '2026-12-05T09:11:00Z' $lineMissing)), 'FAIL: a refusal before seed start - M other than writer_authority_missing 503 | -', 'a wrong refusal in row 1''s span'),
        @(@((New-Row '2026-12-05T10:00:00Z' $lineBaseMissing), (New-Row '2026-12-05T10:01:00Z' $lineClaimed)), '- | FAIL: a refusal after seed end + M other than writer_authority_claimed 409', 'a wrong refusal in row 2''s span'),
        @(@((New-Row '2026-12-05T10:00:00Z' $lineForeignReceipt), (New-Row '2026-12-05T10:01:00Z' $lineClaimed)), 'INCOMPLETE: an unreadable witness line before T | INCOMPLETE: an unreadable witness line before T', 'an unreadable witness line'),
        @(@((New-Row '2026-12-05T10:00:00Z' $lineQuarantine), (New-Row '2026-12-05T10:01:00Z' $lineClaimed)), "INCOMPLETE: $restoredReason | INCOMPLETE: $restoredReason", 'a quarantine at stage restored'),
        @(@((New-Row '2026-12-05T09:10:00Z' $lineBadRefusal), (New-Row '2026-12-05T10:01:00Z' $lineClaimed)), 'INCOMPLETE: an unreadable refusal line before seed start - M | -', 'an unreadable refusal line in row 1''s span'),
        @(@((New-Row '2026-12-05T10:00:00Z' $lineBadRefusal), (New-Row '2026-12-05T09:10:00Z' $lineMissing)), '- | INCOMPLETE: an unreadable refusal line after seed end + M', 'an unreadable refusal line in row 2''s span'))) {
    Same (Format-Lowered (Get-Lowered $case[0])) $case[1] "lowering: $($case[2])"
}
# Update-VLiteS8CampaignSeedRows lowers the rows this run's poll decided as each later read arrives, naming the read, and
# each lists the read. A FAIL keeps its reason, a cap lowers only a PASS, and nothing raises a row.
function New-SeedState([string[]]$Statuses) {
    # Rows 1 and 2 as this run's poll decided them, a status each ('' for a row decided before the run), and b at 10:59:55.
    $rows = [ordered]@{}
    $seedIds = @('S8-03-authority-missing', 'S8-03-seed-claimed')
    for ($i = 0; $i -lt 2; $i++) {
        if ($Statuses[$i].Length -eq 0) { continue }
        $rows[$seedIds[$i]] = [ordered]@{ id = $seedIds[$i]; status = $Statuses[$i]; reason = "the poll's $($Statuses[$i])"; observations = @{ refusals = @() }; evidence = @('console-1') }
    }
    return [ordered]@{ before = (ConvertTo-VLiteS8CampaignTime '2026-12-05T10:59:55Z'); window = $seed; rows = $rows }
}
function Format-SeedState($State) {
    return (@(foreach ($id in @($State.rows.Keys)) { $row = $State.rows[$id]; "$($row.status): $($row.reason) [$($row.evidence -join ',')] $($row.observations.Contains('later'))" }) -join ' | ')
}
$laterRead = [ordered]@{ evidence = @('console-2') }
Same (Get-Failure { Update-VLiteS8CampaignSeedRows $null (Get-Lines @((New-Row '2026-12-05T10:00:00Z' $lineReceipt))) $laterRead 'the serving reads' }) '' 'without a poll in this run there is no b, and a later read lowers nothing'
$seedState = New-SeedState @('PASS', 'PASS')
Update-VLiteS8CampaignSeedRows $seedState (Get-Lines @()) $laterRead 'the serving reads'
Same (Format-SeedState $seedState) "PASS: the poll's PASS [console-1,console-2] False | PASS: the poll's PASS [console-1,console-2] False" 'a read with no line before b lowers neither row, and both list it'
$seedState = New-SeedState @('PASS', 'INCOMPLETE')
Update-VLiteS8CampaignSeedRows $seedState (Get-Lines @((New-Row '2026-12-05T10:00:00Z' $lineForeignReceipt))) $laterRead 'the serving reads'
Same (Format-SeedState $seedState) "INCOMPLETE: the serving reads: an unreadable witness line before T [console-1,console-2] True | INCOMPLETE: the poll's INCOMPLETE [console-1,console-2] False" 'a cap lowers a PASS, naming the read; an INCOMPLETE keeps its reason'
Same (@($seedState.rows['S8-03-authority-missing'].observations.later.unreadable | ForEach-Object { $_.time }) -join ',') '2026-12-05T10:00:00.0000000Z' 'the row records what lowered it (later)'
$seedState = New-SeedState @('FAIL', 'PASS')
Update-VLiteS8CampaignSeedRows $seedState (Get-Lines @((New-Row '2026-12-05T10:00:00Z' $lineReceipt))) $laterRead 'the final sweep'
Same (Format-SeedState $seedState) "FAIL: the poll's FAIL [console-1,console-2] False | FAIL: the final sweep: a claim before T [console-1,console-2] True" 'a claim FAILs a PASS; a FAIL keeps its reason'
Same (@($seedState.rows['S8-03-seed-claimed'].observations.later.claims | ForEach-Object { "$($_.event)@$($_.time)" }) -join ',') 'writer_image_receipt@2026-12-05T10:00:00.0000000Z' 'the claim is recorded'
$seedState = New-SeedState @('INCOMPLETE', 'PASS')
Update-VLiteS8CampaignSeedRows $seedState (Get-Lines @((New-Row '2026-12-05T09:10:00Z' $lineCapacity))) $laterRead 'the final sweep'
Same (Format-SeedState $seedState) "FAIL: the final sweep: a refusal before seed start - M other than writer_authority_missing 503 [console-1,console-2] True | PASS: the poll's PASS [console-1,console-2] False" 'a wrong refusal in row 1''s span FAILs it, though it was INCOMPLETE; row 2 is not lowered'
$seedState = New-SeedState @('PASS', 'INCOMPLETE')
Update-VLiteS8CampaignSeedRows $seedState (Get-Lines @((New-Row '2026-12-05T09:10:00Z' $lineMissing), (New-Row '2026-12-05T10:00:00Z' $lineClaimed))) $laterRead 'the final sweep'
Same (Format-SeedState $seedState) "PASS: the poll's PASS [console-1,console-2] False | INCOMPLETE: the poll's INCOMPLETE [console-1,console-2] False" 'no later read raises a row: row 2''s late claimed line leaves it INCOMPLETE'
$seedState = New-SeedState @('PASS', '')
Update-VLiteS8CampaignSeedRows $seedState (Get-Lines @((New-Row '2026-12-05T10:00:00Z' $lineReceipt))) $laterRead 'the serving reads'
Same "$(@($seedState.rows.Keys) -join ',') | $(Format-SeedState $seedState)" 'S8-03-authority-missing | FAIL: the serving reads: a claim before T [console-1,console-2] True' 'only the rows this run''s poll decided are lowered'

# 8. S8-02 on each app's live readback: only its run identity; Secret and EmptyDir volumes, unbound; secrets as
# files, never env, names only; w0's vlite-data EmptyDir and its capacity flag once; gw without it.
function New-AppReadback([string]$Role) {
    $assigned = @{}
    $assigned[$script:Fx.ids.identities[$Role]] = @{ principalId = '11111111-2222-3333-4444-555555555555'; clientId = '66666666-7777-8888-9999-000000000000' }
    $arguments = @('gateway', '--config', '/run/vlite/gateway.json')
    if ($Role -ceq 'w0') {
        $arguments = @('--writer-profile', 'disposable-v1', '--writer-image-root', '/data/writer-images', '--writer-image-capacity-file',
            '/run/vlite/writer-image-capacity.json', '--serve-mode', 'writer', '--bind', '0.0.0.0:8080', '--allow-remote', '--gateway-trust-file',
            '/run/vlite/trust.json', '--token-file', '/run/vlite-token/backend.token', '--durability', 'full', '--authority-target-file',
            '/run/vlite/archive-target.json', '--archive-policy-file', '/run/vlite/archive-policy.json')
    }
    $names = @($script:VLiteS8SecretNames[$Role])
    # W-AUTH: w0's startup token has its own Secret volume and mount, between the config and data ones, as templates.ps1
    # orders them; the config volume projects every other secret.
    $projected = @($names | Where-Object { $_ -cne 'backend-token-g1' })
    $volumes = @(@{ name = 'vlite-config'; storageType = 'Secret'; secrets = @(foreach ($name in $projected) { @{ secretRef = $name; path = $script:VLiteS8SecretFiles[$name] } }) })
    $mounts = @(@{ volumeName = 'vlite-config'; mountPath = '/run/vlite' })
    if ($Role -ceq 'w0') {
        $volumes += @{ name = 'vlite-token'; storageType = 'Secret'; secrets = @(@{ secretRef = 'backend-token-g1'; path = 'backend.token' }) }
        $mounts += @{ volumeName = 'vlite-token'; mountPath = '/run/vlite-token' }
    }
    $volumes += @{ name = 'vlite-data'; storageType = 'EmptyDir' }
    $mounts += @{ volumeName = 'vlite-data'; mountPath = '/data' }
    $container = @{ name = 'vlite'; image = $script:Fx.image; command = @('/usr/local/bin/vlite-server'); args = $arguments
        env = @(@{ name = 'VLITE_HA_PROJECTION_ROLE'; value = $Role }); resources = @{ cpu = 0.5; memory = '1Gi'; ephemeralStorage = '2Gi' }
        volumeMounts = $mounts }
    $body = @{ id = $script:Fx.ids.apps[$Role]; name = "vha-s8-$($script:Fx.runId)-$Role"; type = 'Microsoft.App/containerApps'; location = 'West US 2'
        identity = @{ type = 'UserAssigned'; userAssignedIdentities = $assigned }
        properties = @{ provisioningState = 'Succeeded'; managedEnvironmentId = $script:VLiteS8EnvironmentId; latestRevisionName = "vha-s8-$($script:Fx.runId)-$Role--r1"
            configuration = @{ activeRevisionsMode = 'Single'; secrets = @(foreach ($name in $names) { @{ name = $name } })
                ingress = @{ external = $false; targetPort = 8080; transport = 'Http' } }
            template = @{ containers = @($container); scale = @{ minReplicas = 1; maxReplicas = 1 }; volumes = $volumes } } }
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
    'a bound EmptyDir' = @({ param($a) $v = @($a.properties.template.volumes | Where-Object { $_.name -ceq 'vlite-data' })[0]; $v.storageName = 'share' }, 'the live w0 has a volume bound to an environment storage')
    'a secret in env' = @({ param($a) $a.properties.template.containers[0].env += @{ name = 'VLITE_KEY'; secretRef = 'verify-g1' } }, 'the live w0 reads a secret from env')
    'a secret with its value' = @({ param($a) $a.properties.configuration.secrets[0].value = 'x' }, 'the live w0 secrets must be names only')
    'a Key Vault secret' = @({ param($a) $a.properties.configuration.secrets[0].keyVaultUrl = 'https://v.vault.azure.net/secrets/s' }, 'the live w0 secrets must be names only')
    'a secret twice' = @({ param($a) $a.properties.configuration.secrets += @{ name = $a.properties.configuration.secrets[0].name } }, 'the live w0 secrets must be names only')
    'two containers' = @({ param($a) $a.properties.template.containers += $a.properties.template.containers[0] }, 'the live w0 must have a single container')
    'the capacity flag twice' = @({ param($a) $a.properties.template.containers[0].args += @('--writer-image-capacity-file', '/run/vlite/writer-image-capacity.json') },
        'the live w0 must pass --writer-image-capacity-file /run/vlite/writer-image-capacity.json once')
    'the capacity flag elsewhere' = @({ param($a) $a.properties.template.containers[0].args[5] = '/data/writer-image-capacity.json' },
        'the live w0 must pass --writer-image-capacity-file /run/vlite/writer-image-capacity.json once')
    'no capacity flag' = @({ param($a) $a.properties.template.containers[0].args = @($a.properties.template.containers[0].args | Select-Object -Skip 6) },
        'the live w0 must pass --writer-image-capacity-file /run/vlite/writer-image-capacity.json once')
    # W-AUTH: w0's startup token is projected alone by vlite-token at /run/vlite-token, never under /run/vlite.
    'no token volume' = @({ param($a) $a.properties.template.volumes = @($a.properties.template.volumes | Where-Object { $_.name -cne 'vlite-token' }); $a.properties.template.containers[0].volumeMounts = @($a.properties.template.containers[0].volumeMounts | Where-Object { $_.volumeName -cne 'vlite-token' }) },
        'the live w0 needs exactly two Secret volumes: one for its secrets at /run/vlite, and vlite-token for its startup token alone (W-AUTH)')
    'the token under /run/vlite' = @({ param($a) $v = $a.properties.template.volumes[0]; $v.secrets += @{ secretRef = 'backend-token-g1'; path = 'backend.token' } },
        'the live w0 projects its startup token only by vlite-token at /run/vlite-token, never under /run/vlite, whose /ready witness refuses an unplanned file (W-AUTH)')
    'the token volume under /run/vlite' = @({ param($a) $m = @($a.properties.template.containers[0].volumeMounts | Where-Object { $_.volumeName -ceq 'vlite-token' })[0]; $m.mountPath = '/run/vlite/token' },
        'the live w0 must mount vlite-token once at /run/vlite-token, outside /run/vlite (W-AUTH)')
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
$app.properties.template.volumes = @($app.properties.template.volumes | Where-Object { $_.name -cne 'vlite-data' })
Assert ((Get-AppViolations $app) -cmatch '\Athe live w0 must mount one vlite-data EmptyDir at /data') 'S8-02 without w0''s data volume'
$app = New-AppReadback 'w0'
$dataMount = @($app.properties.template.containers[0].volumeMounts | Where-Object { $_.volumeName -ceq 'vlite-data' })[0]
$dataMount.mountPath = '/data2'
Assert ((Get-AppViolations $app) -cmatch '\Athe live w0 must mount one vlite-data EmptyDir at /data') 'S8-02 with w0''s data elsewhere'
$app = New-AppReadback 'gw'
$app.properties.configuration.secrets += @{ name = 'backend-token-g1' }
$app.properties.template.volumes += @{ name = 'vlite-token'; storageType = 'Secret'; secrets = @(@{ secretRef = 'backend-token-g1'; path = 'backend.token' }) }
$app.properties.template.containers[0].volumeMounts += @{ volumeName = 'vlite-token'; mountPath = '/run/vlite-token' }
Assert ((Get-AppViolations $app 'gw') -cmatch '\Athe live gw secrets must be exactly the gw set') 'S8-02 with a token on gw (W-AUTH)'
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
# The coordinator's ruling (the review of 75c4e78b): a readback without its template or configuration is unreadable, so it
# breaks no rule. A throw is no reading.
$unreadableApps = [ordered]@{
    'no template' = { param($a) $a.properties.Remove('template') }
    'no configuration' = { param($a) $a.properties.Remove('configuration') }
    'a template that is no object' = { param($a) $a.properties.template = 'template' }
    'no properties' = { param($a) $a.Remove('properties') }
}
$foundText = { param($App, [string]$Role) try { $found = Test-VLiteS8CampaignApp $App $Role $plan; if ($null -eq $found) { 'unreadable' } else { "violations [$(@($found) -join '|')]" } } catch { "threw: $($_.Exception.Message)" } }
foreach ($name in @($unreadableApps.Keys)) {
    $app = New-AppReadback 'w0'
    & $unreadableApps[$name] $app
    Same (& $foundText $app 'w0') 'unreadable' "a readback with $name is unreadable, never a broken rule"
}
Same "$(& $foundText 'readback' 'gw') $(& $foundText $null 'gw')" 'unreadable unreadable' 'a readback that is no object, or none, is unreadable'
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
Same (Get-Keys $s802.observations) 'capacityFile,otherRefusals,unread,unreadable,violations' 'S8-02''s observations'
Same-Row (Get-VLiteS8CampaignS802 $apps $plan (Get-Lines @((New-Row '2026-12-05T09:11:00Z' $lineCapacity))) $capacity) 'INCOMPLETE' 'no writer start reached its authority read' 'only another code'
$badApps = @{ w0 = (New-AppReadback 'w0'); gw = (New-AppReadback 'gw') }
$badApps.gw.identity.type = 'SystemAssigned'
$s802 = Get-VLiteS8CampaignS802 $badApps $plan $started $capacity
Same "$($s802.status) $($s802.observations.violations -join '|')" 'FAIL the live gw must use only its run identity' 'a broken gw rule'
foreach ($role in 'w0', 'gw') {
    $partial = @{ w0 = $apps.w0; gw = $apps.gw }
    $partial.Remove($role)
    $s802 = Get-VLiteS8CampaignS802 $partial $plan $started $capacity
    Same-Row $s802 'INCOMPLETE' "no readback of $role" "S8-02 without $role's readback"
    Same "[$(@($s802.observations.unread) -join ',')] [$(@($s802.observations.unreadable) -join ',')] [$(@($s802.observations.violations) -join ',')]" "[$role] [] []" "S8-02 records $role as unread (ruling 2)"
}
$s802 = Get-VLiteS8CampaignS802 $null $plan $started $capacity
Same-Row $s802 'INCOMPLETE' 'no readback of w0' 'S8-02 without readbacks'
Same "[$(@($s802.observations.unread) -join ',')] [$(@($s802.observations.unreadable) -join ',')]" '[w0,gw] []' 'S8-02 records both roles as unread, in order'
# Ruling 2 (coordinator, the review of 75c4e78b): a rule broken in a readback that was read FAILs the row though the other
# role's readback is missing, since it is an observed violation no later read can undo. With every readback that was read
# clean, the missing one leaves the row INCOMPLETE (above). The row records which role went unread.
foreach ($case in @(@('w0', 'gw'), @('gw', 'w0'))) {
    $broken = @{}
    $broken[$case[0]] = New-AppReadback $case[0]
    $broken[$case[0]].identity.type = 'SystemAssigned'
    $s802 = Get-VLiteS8CampaignS802 $broken $plan $started $capacity
    Same "$($s802.status): $($s802.reason) | $($s802.observations.violations -join '|') | [$(@($s802.observations.unread) -join ',')]" (
        "FAIL: a private-volume, no-key or capacity rule is broken | the live $($case[0]) must use only its run identity | [$($case[1])]") "$($case[0]) breaks a rule and $($case[1]) is unread: FAIL (ruling 2)"
}
# The coordinator's ruling on an unreadable readback (the review of 75c4e78b): a 200 without its template or configuration
# contributes INCOMPLETE for its role, never a FAIL. It answers for the first such role in order, unread or unreadable, and
# a rule broken in the other role's readback still FAILs the row.
$noTemplate = New-AppReadback 'w0'
$noTemplate.properties.Remove('template')
$noConfiguration = New-AppReadback 'gw'
$noConfiguration.properties.Remove('configuration')
$brokenGw = New-AppReadback 'gw'
$brokenGw.identity.type = 'SystemAssigned'
foreach ($case in @(@(@{ w0 = $noTemplate; gw = $apps.gw }, 'INCOMPLETE: an unreadable readback of w0 | [] [w0] []'),
        @(@{ w0 = $apps.w0; gw = $noConfiguration }, 'INCOMPLETE: an unreadable readback of gw | [] [gw] []'),
        @(@{ w0 = $noTemplate; gw = $noConfiguration }, 'INCOMPLETE: an unreadable readback of w0 | [] [w0,gw] []'),
        @(@{ gw = $noConfiguration }, 'INCOMPLETE: no readback of w0 | [w0] [gw] []'),
        @(@{ w0 = $noTemplate }, 'INCOMPLETE: an unreadable readback of w0 | [gw] [w0] []'),
        @(@{ w0 = $noTemplate; gw = $brokenGw }, 'FAIL: a private-volume, no-key or capacity rule is broken | [] [w0] [the live gw must use only its run identity]'))) {
    $s802 = Get-VLiteS8CampaignS802 $case[0] $plan $started $capacity
    Same "$($s802.status): $($s802.reason) | [$(@($s802.observations.unread) -join ',')] [$(@($s802.observations.unreadable) -join ',')] [$(@($s802.observations.violations) -join '|')]" $case[1] "S8-02 over $(@($case[0].Keys | Sort-Object) -join ' and '): $($case[1])"
}
# E-N1 (coordinator, the review of 750c2554): a role the campaign read has an entry, with no readback ($null) when its
# answer isn't one JSON object, and it is unreadable; only a role with no entry, never read, is unread.
foreach ($case in @(@(@{ w0 = $null; gw = $apps.gw }, 'INCOMPLETE: an unreadable readback of w0 | [] [w0] []'),
        @(@{ w0 = $apps.w0; gw = $null }, 'INCOMPLETE: an unreadable readback of gw | [] [gw] []'),
        @(@{ w0 = $null; gw = $null }, 'INCOMPLETE: an unreadable readback of w0 | [] [w0,gw] []'),
        @(@{ gw = $null }, 'INCOMPLETE: no readback of w0 | [w0] [gw] []'),
        @(@{ w0 = $null }, 'INCOMPLETE: an unreadable readback of w0 | [gw] [w0] []'),
        @(@{ w0 = $null; gw = $brokenGw }, 'FAIL: a private-volume, no-key or capacity rule is broken | [] [w0] [the live gw must use only its run identity]'))) {
    $s802 = Get-VLiteS8CampaignS802 $case[0] $plan $started $capacity
    $readRoles = @(foreach ($role in @($case[0].Keys | Sort-Object)) { if ($null -eq $case[0][$role]) { "$role (read, no readback)" } else { $role } }) -join ' and '
    Same "$($s802.status): $($s802.reason) | [$(@($s802.observations.unread) -join ',')] [$(@($s802.observations.unreadable) -join ',')] [$(@($s802.observations.violations) -join '|')]" $case[1] "S8-02 over $readRoles (E-N1): $($case[1])"
}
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
# A list ARM pages (a nextLink) is unreadable: one page can't show "exactly one" (the review of 73b32006).
$revisionList = [ordered]@{ nextLink = 'https://management.azure.com/next'; value = @([ordered]@{ name = $script:Fx.w0Rev; properties = [ordered]@{ active = $true
            template = [ordered]@{ containers = @([ordered]@{ name = 'vlite'; image = $script:Fx.image }) } } }) }
Assert ($null -eq (Get-VLiteS8CampaignRevision (New-Read $revisionList) $script:Fx.w0App $script:Fx.image)) 'a paged revisions list is unreadable'
$revisionList.nextLink = $null
Same (Get-VLiteS8CampaignRevision (New-Read $revisionList) $script:Fx.w0App $script:Fx.image).name $script:Fx.w0Rev 'a null nextLink is the last page'
function New-ReplicaRead([object[]]$Replicas) {
    return (New-Read ([ordered]@{ value = @(foreach ($replica in $Replicas) { [ordered]@{ name = $replica[0]; properties = [ordered]@{ createdTime = '2026-12-05T10:00:00Z'
                    runningState = 'Running'; containers = @([ordered]@{ name = 'vlite'; containerId = $replica[1]; ready = $replica[2]; restartCount = 0; runningState = 'Running' }) } } }) }))
}
function New-LiveReplica([string]$Replica, [string]$ContainerId = '', [bool]$Ready = $false) {
    # go-1b's live replica bodies (G; Q:\vlite-s8-runs\56b72561f7e0\checks\reactivation-2.txt, command 13, and the shape
    # probe's Running keys). Without a container ID, the replica is NotRunning and its container Waiting on its image pull,
    # unstarted and without a containerId, as 6 s after ARM's Succeeded; with one, Running and started, ready or not.
    $base = "westus2.azurecontainerapps.dev/subscriptions/$('0' * 8)/resourceGroups/rg/containerApps/$($script:Fx.w0App)/revisions/$($script:Fx.w0Rev)/replicas/$Replica"
    if ($ContainerId.Length -eq 0) {
        $container = [ordered]@{ debugEndpoint = "wss://$base/debug?targetContainer=vlite"; execEndpoint = "wss://$base/containers/vlite/exec"
            logStreamEndpoint = "https://$base/containers/vlite/logstream"; name = 'vlite'; ready = $false; restartCount = 0; runningState = 'Waiting'
            runningStateDetails = 'Container is waiting with reason: PullingImage on legion.'; started = $false }
        $state = 'NotRunning'
    } else {
        $container = [ordered]@{ name = 'vlite'; containerId = $ContainerId; ready = $Ready; started = $true; restartCount = 0; runningState = 'Running'
            runningStateDetails = ''; logStreamEndpoint = "https://$base/containers/vlite/logstream"; execEndpoint = "wss://$base/containers/vlite/exec" }
        $state = 'Running'
    }
    return [ordered]@{ id = "/subscriptions/$('0' * 8)/resourceGroups/rg/providers/Microsoft.App/containerApps/$($script:Fx.w0App)/revisions/$($script:Fx.w0Rev)/replicas/$Replica"
        name = $Replica; properties = [ordered]@{ containers = @($container); createdTime = '2026-12-05T09:59:50Z'; initContainers = @(); runningState = $state
            runningStateDetails = '' }; type = 'Microsoft.App/containerapps/revisions/replicas' }
}
function New-LiveReplicaRead([object[]]$Replicas) { return (New-Read ([ordered]@{ value = @($Replicas) })) }
$replicas = Get-VLiteS8CampaignReplicas (New-ReplicaRead @(@($script:Fx.w0Rep1, 'c1', $false), @($script:Fx.w0Rep2, $null, $true))) $script:Fx.w0Rev
Same (@($replicas | ForEach-Object { "$($_.name)=$($_.containers[0].containerId)=$($_.containers[0].ready)" }) -join ';') "$($script:Fx.w0Rep1)=c1=False;$($script:Fx.w0Rep2)==True" 'the replicas and their containers'
# A ready container by replica, container and container ID: a restart in place keeps the name and changes the ID.
$ready = Get-VLiteS8CampaignReady $replicas $null
Same "$($ready.list -join ';') $($ready.kept) $($ready.new)" "$($script:Fx.w0Rep2)|vlite| 0 1" 'one ready container, new'
$readyBefore = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
$null = $readyBefore.Add("$($script:Fx.w0Rep2)|vlite|")
$ready = Get-VLiteS8CampaignReady $replicas $readyBefore
Same "$($ready.kept) $($ready.new)" '1 0' 'the same container, kept'
$ready = Get-VLiteS8CampaignReady (Get-VLiteS8CampaignReplicas (New-ReplicaRead @(,@($script:Fx.w0Rep2, 'c3', $true))) $script:Fx.w0Rev) $readyBefore
Same "$($ready.kept) $($ready.new)" '0 1' 'the same replica with a new container ID is new'
$ready = Get-VLiteS8CampaignReady @() $readyBefore
Same "$(@($ready.list).Count) $($ready.kept) $($ready.new)" '0 0 0' 'no replicas, nothing ready'
$none = Get-VLiteS8CampaignReplicas (New-ReplicaRead @()) $script:Fx.w0Rev
Assert ($null -ne $none -and $none.Count -eq 0) 'no replicas is an empty list, not unreadable'
foreach ($bad in @((New-ReplicaRead @(,@("$($script:Fx.gwRev)-7c6b5a4d3-ab1cd", 'c1', $false))), (New-ReplicaRead @(,@($script:Fx.w0Rep1, 'c1', 'false'))),
        (New-ReplicaRead @(,@($script:Fx.w0Rep1, 7, $false))), (New-Read '{"replicas":[]}'), (New-Read '{"value":[]}' 404))) {
    Assert ($null -eq (Get-VLiteS8CampaignReplicas $bad $script:Fx.w0Rev)) 'an unreadable replicas list was read'
}
$replicaList = [ordered]@{ nextLink = 'https://management.azure.com/next'; value = @() }
Assert ($null -eq (Get-VLiteS8CampaignReplicas (New-Read $replicaList) $script:Fx.w0Rev)) 'a paged replicas list is unreadable'
$replicaList.nextLink = $null
$none = Get-VLiteS8CampaignReplicas (New-Read $replicaList) $script:Fx.w0Rev
Assert ($null -ne $none -and $none.Count -eq 0) 'a null nextLink is the last page'
# G: go-1b's live bodies read as they are: a NotRunning replica whose container waits, unstarted and without a container
# ID, is listed and not ready; a Running one with every key the shape probe saw is listed with its ID.
$liveBodies = Get-VLiteS8CampaignReplicas (New-LiveReplicaRead @((New-LiveReplica $script:Fx.w0Rep1), (New-LiveReplica $script:Fx.w0Rep2 'c2' $true))) $script:Fx.w0Rev
Same (@($liveBodies | ForEach-Object { "$($_.name)/$($_.runningState)/$($_.containers[0].name)=$($_.containers[0].containerId)=$($_.containers[0].ready)=$($_.containers[0].runningState)" }) -join ';') (
    "$($script:Fx.w0Rep1)/NotRunning/vlite==False=Waiting;$($script:Fx.w0Rep2)/Running/vlite=c2=True=Running") 'go-1b''s live replica bodies (G)'

# 10. S8-01's repetitions on w0 (AD-C4; the review of 73b32006), through a fake world whose console lines arrive at their
# TimeGenerated: the revision, its replicas, the fault's actions, then w0's whole post-fault window from any replica, with
# its replicas' readiness, until a refusal from a replica listed after the fault; then readiness once more, and gw.
# PENDING is the end; a claim, or a container ready after the fault, FAILs; a fault whose outcome is unknown stops.
$script:Fx.w0Rep3 = "$($script:Fx.w0Rev)-77aa66bb5-qz4wd"
function New-FaultWorld([string]$Fault) {
    $script:World = @{ clock = [DateTimeOffset]::new(2026, 12, 5, 10, 0, 0, [TimeSpan]::Zero); actions = 1; postSeconds = 0
        posts = [Collections.Generic.List[object]]::new(); statuses = @(202, 202); throwOnPost = $false; sleeps = 0; replicaReads = 0
        consoleCalls = [Collections.Generic.List[object]]::new(); armReads = [Collections.Generic.List[object]]::new()
        w0Revisions = @(,@($script:Fx.w0Rev, $true, $script:Fx.image)); gwRevisions = @(,@($script:Fx.gwRev, $true, $script:Fx.image))
        before = @(,@($script:Fx.w0Rep1, 'c1', $false)); between = @(); after = @(,@($script:Fx.w0Rep2, 'c2', $false)); at = @{}; beforeReads = 0; beforeAt = @{}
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
        if ($script:World.posts.Count -eq 0) {
            # Before the fault, the n-th read is beforeAt[n] when the world names it, else before: a list, an ARM read as
            # it is (go-1b's live bodies), or a string for an unreadable read (G).
            $script:World.beforeReads++
            $listed = $script:World.before
            if ($script:World.beforeAt.ContainsKey($script:World.beforeReads)) { $listed = $script:World.beforeAt[$script:World.beforeReads] }
            if ($listed -is [Collections.IDictionary]) { return $listed }
            if ($listed -is [string]) { return @{ status = 500; bytes = [byte[]]@() } }
            return (New-ReplicaRead $listed)
        }
        if ($script:World.posts.Count -lt $script:World.actions) { return (New-ReplicaRead $script:World.between) }
        # After the fault, the n-th read is at[n] when the world names it (a list, or a string for an unreadable read).
        $script:World.replicaReads++
        $listed = $script:World.after
        if ($script:World.at.ContainsKey($script:World.replicaReads)) { $listed = $script:World.at[$script:World.replicaReads] }
        if ($listed -is [string]) { return @{ status = 500; bytes = [byte[]]@() } }
        return (New-ReplicaRead $listed)
    }
    Fault = { param($Request)
        $script:World.posts.Add($Request)
        $script:World.clock = $script:World.clock.AddSeconds($script:World.postSeconds)
        if ($script:World.throwOnPost) { throw 's8_campaign_seam_refused: fault' }
        return @{ StatusCode = $script:World.statuses[$script:World.posts.Count - 1]; Body = ''; Headers = @{} }
    }
    ReadConsole = { param($Request)
        # A line arrives at its TimeGenerated.
        $script:World.consoleCalls.Add($Request)
        $now = $script:World.clock
        return @{ rows = @(@($script:World.rows) | Where-Object { [long](ConvertTo-VLiteS8CampaignTime $_.TimeGenerated).UtcTicks -le [long]$now.UtcTicks })
            evidence = @("console-$($script:World.consoleCalls.Count)") }
    }
}
# The rows' evidence (section 3): each seam answer's evidence joins its holder's, in call order, without nulls.
$holder = [ordered]@{ evidence = @('a') }
Add-VLiteS8CampaignEvidence $holder @{ evidence = @($null, 'b') }
Add-VLiteS8CampaignEvidence $holder @{ status = 200 }
Add-VLiteS8CampaignEvidence $holder $null
Add-VLiteS8CampaignEvidence $holder ([ordered]@{ evidence = 'c' })
Same "$(@($holder.evidence).Count) $($holder.evidence -join ',')" '3 a,b,c' 'an answer''s evidence joins its holder''s, without nulls; an answer without any adds none'
function Add-SeamEvidence($Seams, $Refs = $null) {
    # A copy of the seams whose ArmGet, ReadReplicas and Fault answers each carry their own evidence, "<seam>-<n>" in call
    # order, on a copy of the answer; each reference handed out joins Refs, when given.
    $copy = @{}
    foreach ($name in @($Seams.Keys)) { $copy[$name] = $Seams[$name] }
    $counts = @{}
    foreach ($name in @('ArmGet', 'ReadReplicas', 'Fault')) {
        if ($Seams[$name] -isnot [scriptblock]) { continue }
        $counts[$name] = 0
        $copy[$name] = & { param([string]$Name, [scriptblock]$Seam, $Counts, $Refs)
            return {
                $answer = & $Seam @args
                $Counts[$Name]++
                if ($answer -isnot [Collections.IDictionary]) { return $answer }
                $marked = @{}
                foreach ($key in @($answer.Keys)) { $marked[$key] = $answer[$key] }
                $ref = "$($Name.Replace('ArmGet', 'arm').Replace('ReadReplicas', 'replicas').Replace('Fault', 'fault'))-$($Counts[$Name])"
                if ($null -ne $Refs) { $Refs.Add($ref) }
                $marked['evidence'] = @($ref)
                return $marked
            }.GetNewClosure()
        } $name $Seams[$name] $counts $Refs
    }
    return $copy
}
$faultContext = [ordered]@{ plan = $plan; identity = $identity; notBeforeUtc = '2026-12-05T09:00:00Z'; seedWindow = $seed; suffixState = 'suffix evidence pending'
    servingAttempt = $null }
$pending = 'PENDING: the restarted writer refused writer_authority_claimed; the bootstrap stays Pending (33(b), 33(d))'
$script:Sink = [Collections.Generic.List[object]]::new()
function Invoke-Fault([string]$Fault = 'revision-restart') { $script:Sink.Clear(); return (Invoke-VLiteS8CampaignFault $faultContext $faultSeams $Fault $script:Sink) }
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
    Same "$(@($repetition.before | ForEach-Object { $_.name }) -join ',') $(@($repetition.after | ForEach-Object { $_.name }) -join ',') $($repetition.newReplicas -join ',')" "$($script:Fx.w0Rep1) $($script:Fx.w0Rep2) $($script:Fx.w0Rep2)" "$fault records w0's replicas"
    Same "$($repetition.suffix) $($repetition.evidence -join ',')" 'suffix evidence pending console-1,console-2' "$fault records the suffix state and its evidence"
    Same (Get-Keys $repetition) 'actions,after,before,evidence,fault,gw,lineCount,lines,newReplicas,reason,refusal,responses,revision,status,suffix,windowStart' "$fault's record"
    Same "$($repetition.windowStart) $($repetition.lineCount) $(@($repetition.lines).Count)" '2026-12-05T10:00:00.0000000Z 1 0' "$fault's window: its start, one line judged, none to record"
    Same (Get-VLiteS8CampaignTimeText $script:World.consoleCalls[0].notBeforeUtc) '2026-12-05T09:59:55.0000000Z' "$fault reads the console from its start less U"
    Same $script:World.consoleCalls[0].query (Get-VLiteS8CampaignConsoleQuery $script:Fx.w0App $refusalAndWitness) "$fault reads w0's refusal and witness lines"
    Same (@($script:World.armReads | ForEach-Object { "$($_.kind)/$($_.role)" }) -join ',') 'revisions/w0,revisions/gw' "$fault reads both apps' revisions"
    Same "$($script:Sink.Count) $([object]::ReferenceEquals($script:Sink[0], $repetition)) $($script:World.replicaReads) $($script:World.sleeps)" '1 True 5 3' "$fault joins the sink; w0's replicas every 10 seconds, the console every 30, then the replicas once more"
}
Same $script:World.posts.Count 2 'scale 0 then 1 is two actions'
# Each repetition lists every seam answer's evidence, the fault's included, in call order (section 3).
New-FaultWorld 'revision-restart'
$repetition = Invoke-VLiteS8CampaignFault $faultContext (Add-SeamEvidence $faultSeams) 'revision-restart'
Same ($repetition.evidence -join ',') 'arm-1,replicas-1,fault-1,replicas-2,console-1,replicas-3,replicas-4,replicas-5,console-2,replicas-6,arm-2,replicas-7' 'a repetition''s evidence: w0''s revisions and replicas, the fault, the window''s reads, then gw''s'
New-FaultWorld 'scale-zero-one'
$repetition = Invoke-VLiteS8CampaignFault $faultContext (Add-SeamEvidence $faultSeams) 'scale-zero-one'
Same (@($repetition.evidence)[0..4] -join ',') 'arm-1,replicas-1,fault-1,replicas-2,fault-2' 'the deactivate, its wait for no replicas, then the activate'
foreach ($status in 200, 204) {
    New-FaultWorld 'revision-restart'; $script:World.statuses = @($status)
    Same "$((Invoke-Fault).status)" 'PENDING' "a fault answered $status"
}
# A 4xx refused the fault: INCOMPLETE. Any other answer, or none, leaves its outcome unknown: the campaign stops, and no
# further fault is sent (section 3; the review of 73b32006).
foreach ($status in 400, 409, 499) {
    New-FaultWorld 'revision-restart'; $script:World.statuses = @($status)
    $repetition = Invoke-Fault
    Same "$($repetition.status): $($repetition.reason) $($script:World.consoleCalls.Count)" "INCOMPLETE: the fault was refused with $status 0" "a fault refused with $status"
}
$unknownFault = 'the revision-restart fault''s outcome is unknown, so no further fault is sent'
foreach ($status in @(500, 503, 399, 302, 201, 100, 600, $null, 'x')) {
    New-FaultWorld 'revision-restart'; $script:World.statuses = @($status)
    Same (Get-Failure { Invoke-Fault }) $unknownFault "a fault answered '$status' stops"
    $recorded = ''
    if ($status -is [int]) { $recorded = [string]$status }
    Same "$($script:Sink.Count) $($script:Sink[0].status): $($script:Sink[0].reason) [$($script:Sink[0].responses -join ',')] $(@($script:Sink[0].responses).Count) $($script:World.consoleCalls.Count)" "1 INCOMPLETE: the fault's outcome is unknown [$recorded] 1 0" "the answer '$status' is recorded"
}
# X1 (coordinator, 2026-12-06; S3's F1): a throw is the seam's refusal. Nothing catches it: it stops with its own message,
# and nothing follows it. The repetition keeps the attempted action and no answer.
New-FaultWorld 'revision-restart'; $script:World.throwOnPost = $true
Same (Get-Failure { Invoke-Fault }) 's8_campaign_seam_refused: fault' 'a Fault seam''s throw stops with its own message'
Same "$($script:Sink[0].status) [$($script:Sink[0].reason)] $(@($script:Sink[0].responses).Count) $(@($script:Sink[0].actions).Count) $($script:World.posts.Count) $($script:World.consoleCalls.Count) $($script:World.replicaReads)" 'INCOMPLETE [] 0 1 1 0 0' 'its repetition keeps the attempted action and no answer, and no read follows it'
New-FaultWorld 'scale-zero-one'; $script:World.statuses = @(503)
Same (Get-Failure { Invoke-Fault 'scale-zero-one' }) 'the scale-zero-one fault''s outcome is unknown, so no further fault is sent' 'a deactivate whose outcome is unknown stops'
Same "$($script:Sink[0].responses -join ',') $($script:World.posts.Count)" '503 1' 'no activate after it'
New-FaultWorld 'scale-zero-one'; $script:World.statuses = @(202, 500)
Same (Get-Failure { Invoke-Fault 'scale-zero-one' }) 'the scale-zero-one fault''s outcome is unknown, so no further fault is sent' 'an activate whose outcome is unknown stops'
Same "$($script:Sink[0].responses -join ',') $(@($script:Sink[0].actions).Count)" '202,500 2' 'both answers recorded'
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
    Same "$($repetition.status): $($repetition.reason) $($script:World.posts.Count) $($script:Sink.Count)" "$($case[1]) 0 1" "$($case[1]), and nothing is sent"
}
# The window: every w0 line from the repetition's start less U, from any replica, is judged. A claim FAILs at once.
$claimedAgain = 'FAIL: a w0 replica claimed after the fault'
foreach ($case in @(@((New-Row '2026-12-05T10:00:15Z' $lineReceiptOther $script:Fx.w0Rep2), $claimedAgain, 'a receipt from the post-fault replica'),
        @((New-Row '2026-12-05T10:00:15Z' $lineClaimedQuarantine $script:Fx.w0Rep1), $claimedAgain, 'a claimed-stage quarantine from the pre-fault replica'),
        @((New-Row '2026-12-05T09:59:55Z' $lineReceiptOther $script:Fx.w0Rep1), $claimedAgain, 'a receipt at the window''s start less U'),
        @((New-Row '2026-12-05T09:59:54.9999999Z' $lineReceiptOther $script:Fx.w0Rep1), $pending, 'a receipt before the window'))) {
    New-FaultWorld 'revision-restart'
    $script:World.rows = @($case[0], (New-Row '2026-12-05T10:00:20Z' $lineClaimed $script:Fx.w0Rep2))
    $repetition = Invoke-Fault
    Same "$($repetition.status): $($repetition.reason)" $case[1] $case[2]
}
New-FaultWorld 'revision-restart'; $script:World.rows = @(New-Row '2026-12-05T10:00:15Z' $lineReceiptOther $script:Fx.w0Rep2)
$repetition = Invoke-Fault
Same "$(@($repetition.lines | ForEach-Object { "$($_.event)@$($_.replica)" }) -join ',') $($repetition.lineCount) $($script:World.consoleCalls.Count) $($script:World.replicaReads)" "writer_image_receipt@$($script:Fx.w0Rep2) 1 2 4" 'the claim is recorded, at the read it arrives by'
# The review's case (fault-probe): from repetition 2 on, w0's pre-fault replica crash-loops, so its container churns in
# place before the fault's new replica is listed. The new replica's claim is still read, and FAILs.
New-FaultWorld 'replica-deletion'
$script:World.before = @(,@($script:Fx.w0Rep2, 'c5', $false))
$script:World.at = @{ 1 = @(,@($script:Fx.w0Rep2, 'c6', $false)) }
$script:World.after = @(@($script:Fx.w0Rep2, 'c6', $false), @($script:Fx.w0Rep3, 'c7', $false))
$script:World.rows = @((New-Row '2026-12-05T10:00:15Z' $lineReceiptOther $script:Fx.w0Rep3), (New-Row '2026-12-05T10:00:20Z' $lineClaimed $script:Fx.w0Rep2))
$repetition = Invoke-Fault 'replica-deletion'
Same "$($repetition.status): $($repetition.reason) [$($repetition.newReplicas -join ',')]" "$($claimedAgain) [$($script:Fx.w0Rep3)]" 'a late-listed replica''s claim FAILs'
# A restart in place keeps its replica's name, so its refusal never closes the window: PENDING needs a replica no read
# before the fault listed.
New-FaultWorld 'replica-deletion'
$script:World.before = @(,@($script:Fx.w0Rep2, 'c5', $false)); $script:World.after = @(,@($script:Fx.w0Rep2, 'c6', $false))
$script:World.rows = @((New-Row '2026-12-05T10:00:20Z' $lineClaimed $script:Fx.w0Rep2), (New-Row '2026-12-05T10:01:20Z' $lineClaimed $script:Fx.w0Rep2))
$repetition = Invoke-Fault 'replica-deletion'
Same "$($repetition.status): $($repetition.reason) [$($repetition.newReplicas -join ',')] $($script:World.consoleCalls.Count) $($repetition.lineCount)" 'INCOMPLETE: no writer_authority_claimed line from a replica listed after the fault, by the bound [] 21 2' 'in-place refusals never close the window'
New-FaultWorld 'replica-deletion'
$script:World.before = @(,@($script:Fx.w0Rep2, 'c5', $false)); $script:World.after = @(@($script:Fx.w0Rep2, 'c6', $false), @($script:Fx.w0Rep3, 'c7', $false))
$script:World.rows = @((New-Row '2026-12-05T10:00:20Z' $lineClaimed $script:Fx.w0Rep2), (New-Row '2026-12-05T10:01:10Z' $lineClaimed $script:Fx.w0Rep3))
$repetition = Invoke-Fault 'replica-deletion'
Same "$($repetition.status) $($repetition.refusal.replica) $($repetition.refusal.time) $($script:World.consoleCalls.Count)" "PENDING $($script:Fx.w0Rep3) 2026-12-05T10:01:10.0000000Z 4" 'a new replica''s refusal does'
# Only writer_authority_claimed closes it: another refusal from a new replica does not.
New-FaultWorld 'replica-deletion'
$script:World.rows = @(New-Row '2026-12-05T10:00:20Z' $lineMissing $script:Fx.w0Rep2)
$repetition = Invoke-Fault 'replica-deletion'
Same "$($repetition.status): $($repetition.reason) $($script:World.consoleCalls.Count)" 'INCOMPLETE: no writer_authority_claimed line from a replica listed after the fault, by the bound 21' 'another refusal from a new replica never closes the window'
# Its refusal must follow the fault's last action by more than U.
foreach ($case in @(@('2026-12-05T10:00:08Z', 'INCOMPLETE'), @('2026-12-05T10:00:08.0000001Z', 'PENDING'))) {
    New-FaultWorld 'revision-restart'; $script:World.postSeconds = 3; $script:World.rows = @(New-Row $case[0] $lineClaimed $script:Fx.w0Rep2)
    $repetition = Invoke-Fault
    Same "$($repetition.status) $($repetition.windowStart)" "$($case[1]) 2026-12-05T10:00:00.0000000Z" "a new replica's refusal at $($case[0]), the fault's action answered at 10:00:03"
}
# Readiness: a container ready after the fault that was not ready, unchanged, before it FAILs at once; one ready before the
# fault and still ready, unchanged, at the end was never taken down (AD-C11): INCOMPLETE.
New-FaultWorld 'revision-restart'; $script:World.after = @(,@($script:Fx.w0Rep2, 'c2', $true))
$repetition = Invoke-Fault
Same "$($repetition.status): $($repetition.reason) $($script:World.replicaReads) $($script:World.consoleCalls.Count)" 'FAIL: a w0 container answered ready after the fault 1 0' 'a ready post-fault replica FAILs at its first read'
New-FaultWorld 'revision-restart'; $script:World.after = @(,@($script:Fx.w0Rep1, 'c9', $true))
Same-Row (Invoke-Fault) 'FAIL' 'a w0 container answered ready after the fault' 'a ready restart in place'
New-FaultWorld 'revision-restart'; $script:World.before = @(,@($script:Fx.w0Rep1, 'c1', $true))
Same "$((Invoke-Fault).status)" 'PENDING' 'the serving container, gone after the fault'
New-FaultWorld 'revision-restart'; $script:World.before = @(,@($script:Fx.w0Rep1, 'c1', $true))
$script:World.after = @(@($script:Fx.w0Rep1, 'c1', $true), @($script:Fx.w0Rep2, 'c2', $false)); $script:World.at = @{ 5 = @(,@($script:Fx.w0Rep2, 'c2', $false)) }
Same "$((Invoke-Fault).status)" 'PENDING' 'the serving container, still ready while the new replica starts, then gone'
New-FaultWorld 'revision-restart'; $script:World.before = @(,@($script:Fx.w0Rep1, 'c1', $true))
$script:World.after = @(@($script:Fx.w0Rep1, 'c1', $true), @($script:Fx.w0Rep2, 'c2', $false))
Same-Row (Invoke-Fault) 'INCOMPLETE' 'a container ready before the fault still is: the fault never took it down (AD-C11)' 'the serving container, still ready at the end'
New-FaultWorld 'revision-restart'; $script:World.before = @(,@($script:Fx.w0Rep1, 'c1', $true))
$script:World.after = @(@($script:Fx.w0Rep1, 'c1', $false), @($script:Fx.w0Rep2, 'c2', $false))
Same "$((Invoke-Fault).status)" 'PENDING' 'the serving container, listed but not ready'
New-FaultWorld 'revision-restart'; $script:World.at = @{ 5 = @(,@($script:Fx.w0Rep2, 'c2', $true)) }
Same-Row (Invoke-Fault) 'FAIL' 'a w0 container answered ready after the fault' 'ready only at the window''s end'
New-FaultWorld 'revision-restart'; $script:World.at = @{ 5 = 'unreadable' }
Same-Row (Invoke-Fault) 'INCOMPLETE' 'w0''s replicas are unreadable at the end of the window' 'unreadable at the window''s end'
New-FaultWorld 'revision-restart'; $script:World.at = @{ 1 = 'unreadable'; 2 = 'unreadable' }
Same "$((Invoke-Fault).status)" 'PENDING' 'an unreadable read inside the window is passed over'
# Lines that may hide a claim (AD-C7, AD-C8) cap the repetition at INCOMPLETE, from any replica; the window still runs to
# its refusal, so a claim after them FAILs.
$capReason = 'an unreadable witness line or a quarantine at stage restored in the window, which may hide a claim (AD-C7, AD-C8)'
foreach ($case in @(@($lineQuarantine, 'witness', 'a restored-stage quarantine'), @($lineForeignReceipt, 'unreadable', 'an unreadable witness line'))) {
    New-FaultWorld 'revision-restart'
    $script:World.rows = @((New-Row '2026-12-05T10:00:10Z' $case[0] $script:Fx.w0Rep1), (New-Row '2026-12-05T10:00:20Z' $lineClaimed $script:Fx.w0Rep2))
    $repetition = Invoke-Fault
    Same "$($repetition.status): $($repetition.reason) [$($repetition.refusal.replica)] $(@($repetition.lines | ForEach-Object { $_.kind }) -join ',')" "INCOMPLETE: $capReason [$($script:Fx.w0Rep2)] $($case[1])" $case[2]
}
New-FaultWorld 'revision-restart'
$script:World.rows = @((New-Row '2026-12-05T10:00:10Z' $lineQuarantine $script:Fx.w0Rep1), (New-Row '2026-12-05T10:00:25Z' $lineClaimed $script:Fx.w0Rep2),
    (New-Row '2026-12-05T10:00:25Z' $lineReceiptOther $script:Fx.w0Rep3))
Same-Row (Invoke-Fault) 'FAIL' 'a w0 replica claimed after the fault' 'a claim outranks a line that may hide one'
New-FaultWorld 'revision-restart'; $script:World.rows = @((New-Row '2026-12-05T10:00:10Z' $lineIntentQuarantine $script:Fx.w0Rep1), (New-Row '2026-12-05T10:00:20Z' $lineClaimed $script:Fx.w0Rep2))
Same "$((Invoke-Fault).status)" 'PENDING' 'a quarantine at stage intent hides no claim'
# S8-03's serving attempt: its own lines are not a post-fault claim.
$faultContext.servingAttempt = 'e' * 32
foreach ($case in @(@($lineReceipt, 'PENDING'), @($lineClaimedQuarantine, 'PENDING'), @($lineReceiptOther, 'FAIL'))) {
    New-FaultWorld 'revision-restart'
    $script:World.rows = @((New-Row '2026-12-05T10:00:10Z' $case[0] $script:Fx.w0Rep1), (New-Row '2026-12-05T10:00:20Z' $lineClaimed $script:Fx.w0Rep2))
    Same "$((Invoke-Fault).status)" $case[1] "a line of attempt $(([string]$case[0]).Substring(([string]$case[0]).IndexOf('"nonce":"') + 9, 4)) with the serving attempt set"
}
$faultContext.servingAttempt = $null
# The window's verdict alone: a claim of the serving attempt is not one; From bounds it.
$windowLines = Get-Lines @((New-Row '2026-12-05T10:00:00Z' $lineReceipt), (New-Row '2026-12-05T10:00:01Z' $lineQuarantine), (New-Row '2026-12-05T10:00:02Z' $lineForeignReceipt),
    (New-Row '2026-12-05T10:00:03Z' $lineClaimed), (New-Row '2026-12-05T09:59:59Z' $lineReceiptOther))
$verdict = Get-VLiteS8CampaignWindowVerdict $windowLines (ConvertTo-VLiteS8CampaignTime '2026-12-05T10:00:00Z') ('e' * 32)
Same "$(@($verdict.claims).Count) $(@($verdict.capped).Count) $(@($verdict.lines).Count)" '0 1 4' 'from 10:00:00, the serving attempt''s lines aside'
$verdict = Get-VLiteS8CampaignWindowVerdict $windowLines (ConvertTo-VLiteS8CampaignTime '2026-12-05T09:59:59Z') $null
Same "$(@($verdict.claims | ForEach-Object { $_.event.nonce.Substring(0, 1) }) -join ',') $(@($verdict.capped).Count) $(@($verdict.lines).Count)" '7,e 2 5' 'from 09:59:59, with no serving attempt'
# Every console read's evidence is kept.
New-FaultWorld 'revision-restart'; $script:World.rows = @()
$repetition = Invoke-Fault
Same "$($repetition.status) $($repetition.evidence -join ',')" ('INCOMPLETE ' + ((1..21 | ForEach-Object { "console-$_" }) -join ',')) 'every console read''s evidence is kept'
# gw at the same repetition.
foreach ($case in @(@({ $script:World.unreadable = 'revisions-gw' }, 'INCOMPLETE: gw''s revisions are unreadable'),
        @({ $script:World.gwRevisions = @(@($script:Fx.gwRev, $true, $script:Fx.image), @("$($script:Fx.gwApp)--x9y8z7", $false, $script:Fx.image)) }, 'FAIL: vha-s8-123456abcdef-gw has 2 revisions, not one'),
        @({ $script:World.unreadable = 'replicas-gw' }, 'INCOMPLETE: gw''s replicas are unreadable'))) {
    New-FaultWorld 'revision-restart'
    & $case[0]
    $repetition = Invoke-Fault
    Same "$($repetition.status): $($repetition.reason)" $case[1] $case[1]
}
New-FaultWorld 'revision-restart'; $script:World.unreadable = 'revisions-gw'; $script:World.rows = @()
Same-Row (Invoke-Fault) 'INCOMPLETE' 'no writer_authority_claimed line from a replica listed after the fault, by the bound' 'w0''s own reason comes before gw''s'
# Refusals before any call: an unknown fault, an action beyond w0 and gw, and a broken console read.
New-FaultWorld 'revision-restart'
$script:Sink.Clear()
Refuses { Invoke-VLiteS8CampaignFault $faultContext $faultSeams 'replica-kill' $script:Sink } 'fault' 'an unknown fault'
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
Same "$($script:World.posts.Count) $($script:World.armReads.Count) $($script:Sink.Count)" '0 0 0' 'a refused fault reads and sends nothing, and joins no sink'
New-FaultWorld 'revision-restart'
$brokenSeams = @{ Clock = $faultSeams.Clock; Sleep = $faultSeams.Sleep; ArmGet = $faultSeams.ArmGet; ReadReplicas = $faultSeams.ReadReplicas; Fault = $faultSeams.Fault
    ReadConsole = { param($Request) return @{ rows = 'not rows' } } }
Refuses { Invoke-VLiteS8CampaignFault $faultContext $brokenSeams 'revision-restart' } 'console read' 'a broken console read'

# 11. campaign-driver: every drv start has its one execution and a terminal status; the latest record decides.
$jobs = "$($script:VLiteS8Root)/providers/Microsoft.App/jobs"
function New-LedgerRecord([string]$Operation, [string]$Type, [string]$Id, $Name, $Status, [string]$Result = 'Confirmed', [string]$Cleanup = 'NotStarted') {
    return [ordered]@{ operationId = $Operation; resourceType = $Type; resourceId = $Id; executionName = $Name; executionStatus = $Status; result = $Result
        cleanupState = $Cleanup }
}
# A driver step's job is deleted by its own step once its execution ends (Absent, cleanup Confirmed); a request step's job
# stays until cleanup (Confirmed, cleanup NotStarted).
$seedJob = "$jobs/vha-s8-$runId-seed"; $bindingJob = "$jobs/vha-s8-$runId-binding"; $xferJob = "$jobs/vha-s8-$runId-xfer-0"
$ledger = @((New-LedgerRecord 'create-w0' 'Microsoft.App/containerApps' $ids.apps['w0'] $null $null),
    (New-LedgerRecord 'step-seed' 'Microsoft.App/jobs' $seedJob $null $null), (New-LedgerRecord 'step-seed' 'Microsoft.App/jobs' $seedJob $null 'Dispatched'),
    (New-LedgerRecord 'step-seed' 'Microsoft.App/jobs' $seedJob 'vha-s8-123456abcdef-seed-a1b2c3' 'Running'),
    (New-LedgerRecord 'step-seed' 'Microsoft.App/jobs' $seedJob 'vha-s8-123456abcdef-seed-a1b2c3' 'Succeeded' 'Absent' 'Confirmed'),
    (New-LedgerRecord 'step-binding' 'Microsoft.App/jobs' $bindingJob 'vha-s8-123456abcdef-binding-d4e5f6' 'Failed' 'Absent' 'Confirmed'),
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
Same-Row (Get-VLiteS8CampaignDriverRow @() @{}) 'INCOMPLETE' 'no drv start was recorded' 'no drv start (the review of 73b32006)'
Same-Row (Get-VLiteS8CampaignDriverRow @($ledger[0]) @{}) 'INCOMPLETE' 'no drv start was recorded' 'no drv job started'
# A started job that still exists needs its listing (the review of 73b32006, driver-probe); its own step listed a deleted one.
$pass14 = 'every drv start has its one execution and a terminal status'
$unlisted = 'a started drv job that still exists has no executions listing'
$startedXfer = $ledger + @(New-LedgerRecord 'request-xfer-0' 'Microsoft.App/jobs' $xferJob 'vha-s8-123456abcdef-xfer-0-a1b2c3' 'Succeeded')
Same-Row (Get-VLiteS8CampaignDriverRow $startedXfer @{}) 'INCOMPLETE' $unlisted 'a started request job, unlisted'
Same-Row (Get-VLiteS8CampaignDriverRow $startedXfer @{ $xferJob = @('vha-s8-123456abcdef-xfer-0-a1b2c3') }) 'PASS' $pass14 'listed with its one execution'
Same-Row (Get-VLiteS8CampaignDriverRow ($startedXfer + @(New-LedgerRecord 'request-xfer-0' 'Microsoft.App/jobs' $xferJob 'vha-s8-123456abcdef-xfer-0-a1b2c3' 'Succeeded' 'Absent' 'Confirmed')) @{}) 'PASS' $pass14 'deleted after its run'
foreach ($state in @(@('Absent', 'NotStarted'), @('Confirmed', 'Confirmed'), @('Absent', 'Dispatched'), @('Unknown', 'Confirmed'), @('absent', 'Confirmed'),
        @('Absent', 'confirmed'))) {
    $record = New-LedgerRecord 'request-xfer-0' 'Microsoft.App/jobs' $xferJob 'vha-s8-123456abcdef-xfer-0-a1b2c3' 'Succeeded' $state[0] $state[1]
    Same-Row (Get-VLiteS8CampaignDriverRow ($ledger + @($record)) @{}) 'INCOMPLETE' $unlisted "a job $($state -join '/') still needs its listing"
}
Same-Row (Get-VLiteS8CampaignDriverRow ($startedXfer + @(New-LedgerRecord 'step-binding' 'Microsoft.App/jobs' $bindingJob 'vha-s8-123456abcdef-binding-d4e5f6' 'Running')) @{}) 'INCOMPLETE' 'a drv start is Unknown or has no terminal status' 'an Unknown start comes before an unlisted job'
# Phase 2's own capacity-probe job (section 8; run E, 59b862cb3f2b): phase 2's probe starts it once, lists its executions
# after its end and stops unless it shows exactly its one, and the transport refuses any start of it once an app exists
# (qualify-disposable-writer.ps1). It stays until cleanup, and the seam lists only request jobs, so row 14 knows it by the
# plan's own ID, Get-VLiteS8RunIds' job, and takes phase 2's listing for it. A listing, if any, still judges it, and every
# other started job that still exists still needs its own.
$probeJob = (Get-VLiteS8RunIds $runId).job
$probeLedger = $startedXfer + @(New-LedgerRecord 'create-job-drv' 'Microsoft.App/jobs' $probeJob "vha-s8-$runId-drv-7pkgk9k" 'Succeeded')
$xferListed = @{ $xferJob = @('vha-s8-123456abcdef-xfer-0-a1b2c3') }
Same-Row (Get-VLiteS8CampaignDriverRow $probeLedger $xferListed @() $probeJob) 'PASS' $pass14 'phase 2''s probe job, started and still existing, takes phase 2''s listing'
Same-Row (Get-VLiteS8CampaignDriverRow $probeLedger $xferListed) 'INCOMPLETE' $unlisted 'with no probe job named, it needs its listing'
Same-Row (Get-VLiteS8CampaignDriverRow $probeLedger $xferListed @() $probeJob.ToUpperInvariant()) 'INCOMPLETE' $unlisted 'the probe job is the plan''s exact ID'
Same-Row (Get-VLiteS8CampaignDriverRow $probeLedger @{} @() $probeJob) 'INCOMPLETE' $unlisted 'a started request job beside it still needs its listing'
Same-Row (Get-VLiteS8CampaignDriverRow ($probeLedger + @(New-LedgerRecord 'create-job-drv' 'Microsoft.App/jobs' $probeJob "vha-s8-$runId-drv-7pkgk9k" 'Running')) $xferListed @() $probeJob) 'INCOMPLETE' 'a drv start is Unknown or has no terminal status' 'a probe with no terminal status'
$probeListed = @{ $xferJob = @('vha-s8-123456abcdef-xfer-0-a1b2c3'); $probeJob = @("vha-s8-$runId-drv-7pkgk9k", "vha-s8-$runId-drv-zz9yx8") }
Same-Row (Get-VLiteS8CampaignDriverRow $probeLedger $probeListed @() $probeJob) 'FAIL' 'a drv job shows an execution beside its one start, or without one' 'a listing of the probe job still judges it'
foreach ($bad in @('', 5, @($probeJob))) {
    Refuses { Get-VLiteS8CampaignDriverRow $probeLedger $xferListed @() $bad } 'probe' "the probe job '$bad'"
}
# Any dictionary: one keyed by ordinal strings is read without regard to case, as ARM compares IDs (driver-probe).
$ordinal = [Collections.Generic.Dictionary[string, object]]::new([StringComparer]::Ordinal)
$ordinal[$xferJob.ToUpperInvariant()] = [object[]]@('vha-s8-123456abcdef-xfer-0-a1b2c3', 'vha-s8-123456abcdef-xfer-0-z9y8x7')
Same-Row (Get-VLiteS8CampaignDriverRow $startedXfer $ordinal) 'FAIL' 'a drv job shows an execution beside its one start, or without one' 'two executions listed under the ID in another case'
$ordinal = [Collections.Generic.Dictionary[string, object]]::new([StringComparer]::Ordinal)
$ordinal[$xferJob.ToUpperInvariant()] = [object[]]@('vha-s8-123456abcdef-xfer-0-a1b2c3')
Same-Row (Get-VLiteS8CampaignDriverRow $startedXfer $ordinal) 'PASS' $pass14 'its one execution listed under the ID in another case'
$ordinal = [Collections.Generic.Dictionary[string, object]]::new([StringComparer]::Ordinal)
$ordinal[$xferJob] = [object[]]@('vha-s8-123456abcdef-xfer-0-a1b2c3')
Same-Row (Get-VLiteS8CampaignDriverRow $startedXfer $ordinal) 'PASS' $pass14 'an ordinal Dictionary'
$ordinal[$xferJob.ToUpperInvariant()] = [object[]]@()
Refuses { Get-VLiteS8CampaignDriverRow $startedXfer $ordinal } 'executions' 'one job listed twice, in two cases'
$sorted = [Collections.Generic.SortedDictionary[string, object]]::new([StringComparer]::Ordinal)
$sorted[$xferJob] = [object[]]@('vha-s8-123456abcdef-xfer-0-a1b2c3')
Same-Row (Get-VLiteS8CampaignDriverRow $startedXfer $sorted) 'PASS' $pass14 'a SortedDictionary'
foreach ($bad in @($null, 'executions', @{ $seedJob = 'vha-s8-123456abcdef-seed-a1b2c3' }, @{ $seedJob = @(5) })) {
    Refuses { Get-VLiteS8CampaignDriverRow $ledger $bad } 'executions' "the executions '$bad'"
}
Refuses { Get-VLiteS8CampaignDriverRow @('a record') @{} } 'ledger' 'a ledger record that is not an object'
Refuses { Get-VLiteS8CampaignDriverRow @([ordered]@{ operationId = 5 }) @{} } 'ledger' 'a ledger record without its operation'
# Row 14's listing (coordinator, the readings of 2fe27f76): a request job's executions, read through ArmGet's 'executions'
# kind and judged from its bytes. A 404 is a job that is absent. Status 200 and one JSON object whose value lists each
# execution by its string name, on one page, is its listing. A nextLink, a malformed body, another status or no answer
# is unreadable. Paging (coordinator, from the review of S3's 98100077): S3's seam returns a further page as it came, so
# this reader is what keeps a partial list from passing. One complete page has exactly ARM's members, value and at most
# a null nextLink; any other member, another paging token or a member in another case, is unreadable.
function Get-ListingText($Read) { $listing = ConvertFrom-VLiteS8CampaignExecutions $Read; return "$($listing.state) [$(@($listing.names) -join ',')]" }
Same (Get-ListingText (New-Read '{"value":[{"name":"vha-s8-123456abcdef-xfer-0-a1b2c3","properties":{"status":"Succeeded"}}]}')) 'listed [vha-s8-123456abcdef-xfer-0-a1b2c3]' 'a listing''s execution names'
Same (Get-ListingText (New-Read '{"value":[{"name":"a"},{"name":"b"}]}')) 'listed [a,b]' 'every execution listed, in its order'
Same (Get-ListingText (New-Read '{"value":[]}')) 'listed []' 'a job with no execution'
Same (Get-ListingText (New-Read '{"nextLink":null,"value":[]}')) 'listed []' 'a null nextLink is one page'
Same (Get-ListingText (New-Read '{"error":{"code":"ResourceNotFound"}}' 404)) 'absent []' 'a 404: the job is absent'
Same (Get-ListingText @{ status = [long]404 }) 'absent []' 'a 404 without a body'
foreach ($bad in @((New-Read '{"nextLink":"https://management.azure.com/next","value":[{"name":"a"}]}'), (New-Read '{"value":[{"name":"a"}]}' 500),
        (New-Read '{"value":[{"name":"a"}]}' 403), @{ evidence = @('arm-1') }, @{ status = '404' }, @{ status = 200 }, $null, 'read', (New-Read '{}'),
        (New-Read '{"value":null}'), (New-Read '{"value":{"name":"a"}}'), (New-Read '{"value":["a"]}'), (New-Read '{"value":[{}]}'), (New-Read '{"value":[{"name":1}]}'),
        (New-Read '{"value":[{"name":""}]}'), (New-Read '{"value":[{"name":null}]}'), (New-Read '{"value":[null]}'), (New-Read '[{"name":"a"}]'), (New-Read '{"value":[{"name":"a"}]'),
        (New-Read '{"@odata.nextLink":"https://management.azure.com/next","value":[{"name":"a"}]}'), (New-Read '{"value":[{"name":"a"}],"skipToken":"x"}'),
        (New-Read '{"Value":[{"name":"a"}]}'), (New-Read '{"nextLink":null,"value":[{"name":"a"}],"count":1}'), (New-Read '{"NextLink":null,"value":[{"name":"a"}]}'))) {
    $shown = $bad
    if ($bad -is [Collections.IDictionary] -and $bad['bytes'] -is [byte[]]) { $shown = "$($bad['status']) $([Text.Encoding]::UTF8.GetString($bad['bytes']))" }
    # A throw is no reading: the parser answers unreadable for any body, a null execution included.
    $got = try { Get-ListingText $bad } catch { "threw: $($_.Exception.Message)" }
    Same $got 'unreadable []' "an unreadable listing: $shown"
}
# A listing the campaign could not read leaves row 14 INCOMPLETE once its FAILs are judged: no PASS can rule out an
# execution there. An Unknown start is reported first, and an unreadable listing before an unlisted job.
$unreadable14 = 'a request job''s executions listing is unreadable'
Same-Row (Get-VLiteS8CampaignDriverRow $startedXfer @{} @($xferJob)) 'INCOMPLETE' $unreadable14 'a started job whose listing is unreadable'
Same-Row (Get-VLiteS8CampaignDriverRow $ledger @{} @($xferJob)) 'INCOMPLETE' $unreadable14 'a job never started, its listing unreadable: an execution there is not ruled out'
Same-Row (Get-VLiteS8CampaignDriverRow $ledger @{ $seedJob = @() } @($xferJob)) 'FAIL' 'a drv job shows an execution beside its one start, or without one' 'FAIL outranks an unreadable listing'
Same-Row (Get-VLiteS8CampaignDriverRow ($startedXfer + @(New-LedgerRecord 'step-binding' 'Microsoft.App/jobs' $bindingJob 'vha-s8-123456abcdef-binding-d4e5f6' 'Running')) @{} @($xferJob)) 'INCOMPLETE' 'a drv start is Unknown or has no terminal status' 'an Unknown start comes before an unreadable listing'
Same (@((Get-VLiteS8CampaignDriverRow $ledger @{} @($xferJob)).observations.unreadable) -join ',') $xferJob 'the unreadable listings are recorded'
Same-Row (Get-VLiteS8CampaignDriverRow $startedXfer @{ $xferJob = @('vha-s8-123456abcdef-xfer-0-a1b2c3') } @()) 'PASS' $pass14 'no unreadable listing'
foreach ($bad in @($null, @(5), @(@{}), @($xferJob, $null))) {
    Refuses { Get-VLiteS8CampaignDriverRow $ledger @{} $bad } 'executions' "the unreadable listings '$bad'"
}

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

# 13. The transfer's product sources (S5's contract): the operation ID, xfer's success, and its refusal line.
$tenantProvisioningSource = Read-Source 'src/server/tenant_provisioning.rs'
$adminSource = Read-Source 'src/server/tenant_provisioning/admin.rs'
$serverSource = Read-Source 'src/bin/vlite-server.rs'
Assert $tenantProvisioningSource.Contains("pub(super) const SCHEMA: &str = ""vlite.tenant-operation/1"";`n") 'the operation schema is vlite.tenant-operation/1'
Assert $tenantProvisioningSource.Contains(("    pub(super) fn operation_id(principal: &str, key: &str) -> String {`n" +
    "        sha256_hex(format!(""{SCHEMA}\0{principal}\0{key}"").as_bytes())[..32].to_owned()`n    }`n")) 'an operation ID is the first 32 hex of SHA-256(schema NUL principal NUL key)'
Assert $adminSource.Contains("const CLI_ACTOR: &str = ""cli:tenant-deployment"";`n") 'the command line''s principal'
Assert $adminSource.Contains((@('            let intent = &accepted.intent;',
        '            transfer::reserve(&deployments.ops, &deployments.objects, intent, &marked, now)',
        '                .and_then(|()| {',
        '                    transfer::bind(&deployments.ops, &deployments.objects, &authority, intent)',
        '                })',
        '                .map_err(|mut error| {',
        '                    error.message = format!(',
        '                        "{}; transfer operation {} was accepted: read its status",',
        '                        error.message, intent.operation_id',
        '                    );',
        '                    error',
        '                })?;',
        '            Ok(json!({"duplicate": accepted.duplicate, "operation": view(deployments, intent)?}))') -join "`n")) 'xfer exits 0 only after its reserve and its bind'
# Amendment A (S5's f723e5e3) runs the verb through run_to, with its line's writer; the refusal's form is the same.
Assert ($adminSource -cmatch '\n    run(?:_to)?\(&deployments, &store, Some\(&log\), command, now\(\)(?:, out)?\)\n        \.map_err\(\|error\| format!\("\{\}: \{\}", error\.code, error\.message\)\)\n\}\n') 'a tenant-deployment refusal is "<code>: <message>"'
Assert $serverSource.Contains('            eprintln!("{}", json!({"error":message}));') 'printed as one compact {"error"} line on stderr (AD-C8)'

# 13b. The lines' grammar (campaign_binding.rs line(), since the stage line) and the loss report transfer-report's line
# carries (failover.rs); then decision 41 amendment A (values doc section J, S5's f723e5e3): work's drv line and
# transfer-report's line, their markers, member sets and forms, pinned once the checkout carries them (batch 73).
$bindingSource = Read-Source 'src/server/tenant_provisioning/campaign_binding.rs'
$failoverSource = Read-Source 'src/server/failover.rs'
Assert ($bindingSource.Contains("pub(super) const MAX_LINE: usize = 16 * 1024;`n") -and $script:VLiteS8CampaignLineMax -eq 16384) 'a line is at most MAX_LINE, 16 KiB'
Assert $bindingSource.Contains(("    let line = format!(""{marker} {json}"");`n" +
    "    if line.len() > MAX_LINE || !line.bytes().all(|b| b == b' ' || b.is_ascii_graphic()) {`n")) 'a line is "<marker> <JSON>" in printable ASCII'
function Get-RustMembers([string]$Text, [string]$Signature) {
    # The field names of the struct whose line starts with $Signature, sorted as its serialized keys are.
    $names = [string[]]@([regex]::Matches((Get-RustBody $Text $Signature), '(?m)^    (?:pub(?:\([^)]*\))? )?([a-z_]+): ') | ForEach-Object { $_.Groups[1].Value })
    [Array]::Sort($names, [StringComparer]::Ordinal)
    return ($names -join ',')
}
$lossReportMembers = 'archive_status,archived,archived_unix_ms,epoch,lineage,loss,observation,phase,report_id,revision,scope_id,writer_id_prefix'
Same (Get-RustMembers $failoverSource 'pub(super) struct LossReport {') $lossReportMembers 'the loss report''s members'
Same ($script:VLiteS8CampaignLossReportMembers -join ',') $lossReportMembers 'transfer-report''s report is closed to the loss report''s members'
Assert $failoverSource.Contains(("#[serde(tag = ""kind"", rename_all = ""snake_case"")]`npub(super) enum Loss {`n" +
    "    Known { commits: u64 },`n    Unknown,`n}`n")) 'an unknown loss is {"kind":"unknown"}, and only a known loss carries commits'
$lossReport = Get-RustBody $failoverSource 'pub(super) struct LossReport {'
Assert ($lossReport.Contains("    pub epoch: u64,`n") -and $lossReport.Contains("    pub revision: String,`n")) 'its epoch is a number and its revision text'
Assert (Read-Source 'src/server/authority.rs').Contains("            || !hex_id(&self.revision, 32)`n") 'a revision is 32 lowercase hex'
Assert (Get-RustBody $failoverSource '    fn digest(&self) -> Result<String, FailoverError> {').Contains('Ok(format!("{:x}", Sha256::digest(bytes)))') 'a report ID is 64 lowercase hex'
$script:AmendmentA = 'pending: the checkout predates S5''s f723e5e3'
if ($adminSource.Contains('DRV_WORK_MARKER')) {
    $transferSource = Read-Source 'src/server/tenant_provisioning/transfer.rs'
    Assert $adminSource.Contains("pub(super) const DRV_WORK_MARKER: &str = ""$($script:VLiteS8CampaignWorkMarker)"";`n") 'work''s drv line marker'
    Assert $transferSource.Contains("pub(super) const REPORT_MARKER: &str = ""$($script:VLiteS8CampaignReportMarker)"";`n") 'transfer-report''s line marker'
    Same (Get-RustMembers $adminSource "struct WorkLine<'a> {") ($script:VLiteS8CampaignWorkMembers -join ',') 'WorkLine''s members'
    Same (Get-RustMembers $adminSource "struct TransferLine<'a> {") ($script:VLiteS8CampaignWorkTransfer -join ',') 'TransferLine''s members'
    $transferLine = Get-RustBody $adminSource "struct TransferLine<'a> {"
    Assert ($transferLine.Contains("    ended: bool,`n    epoch: u64,`n    journal_recorded: bool,`n") -and $transferLine.Contains("    suffix_pending: Option<&'static str>,`n")) 'T''s flags, its epoch a number, and its suffix''s reason or null'
    Same (Get-RustMembers $transferSource "struct ReportLine<'a> {") ($script:VLiteS8CampaignReportMembers -join ',') 'ReportLine''s members'
    Same (Get-RustMembers $transferSource 'struct ReportedTarget {') ($script:VLiteS8CampaignReportTarget -join ',') 'ReportedTarget''s members'
    Same (Get-RustMembers $transferSource 'struct ReportedTenant {') 'reserved,routed' 'ReportedTenant''s members'
    Same (Get-RustMembers $transferSource "struct ReportAcknowledgement<'a> {") 'expected_epoch,expected_revision,report_id' 'ReportAcknowledgement''s members'
    Assert ($transferSource.Contains("    expected_epoch: DecimalU64,`n") -and $transferSource.Contains("    lifecycle_generation: DecimalU64,`n")) 'the acknowledged epoch and the generation are decimal text'
    Assert $transferSource.Contains("    report: Option<&'a failover::LossReport>,`n") 'the line''s report is the loss report'
    Assert $transferSource.Contains("    let report = failover::report_from(&observed, None, None)`n") 'the bootstrap''s report reads no archive status and no observation, so its loss is unknown'
    # outcome_of's literals, each once (it returns unknown from two arms).
    $outcomes = [Collections.Generic.SortedSet[string]]::new([StringComparer]::Ordinal)
    foreach ($match in [regex]::Matches((Get-RustBody $adminSource 'fn outcome_of('), '"([a-z]+)"')) { $null = $outcomes.Add($match.Groups[1].Value) }
    Same (@($outcomes) -join ',') ($script:VLiteS8CampaignWorkOutcomes -join ',') 'work''s outcomes'
    Assert $adminSource.Contains("            attempt: worked.operation_id.as_ref().map(|_| attempt),`n") 'an attempt only with its operation'
    Assert $adminSource.Contains("                &WorkLine::of(&Worked::default(), """", Some(code)),`n") 'an early refusal: its code alone'
    Assert $adminSource.Contains(("                Some(t) if !t.journaled => {`n" +
        "                    ""; T landed but is not recorded in this operation's journal, so the transfer stays reserved""`n")) 'T unrecorded in its journal leaves the transfer reserved'
    $refused = Get-RustBody $transferSource "    fn refused(code: &'a str) -> Self {"
    Assert ($refused.Contains('code: Some(code),') -and $refused.Contains('schema: REPORT_MARKER,') -and ([regex]::Matches($refused, ': None,')).Count -eq 6) 'a refused report: its code alone'
    $script:AmendmentA = 'enforced'
}

# 14. The golden vectors (Python's hashlib): the bootstrap operation's ID, and 23(d)'s route receipt digest over the digest
# of section 15's fixture receipt (batch 78: SHA-256 over its 294 bytes).
$tenant = '0f1e2d3c4b5a69788796a5b4c3d2e1f0'
$operation = 'f46dbb99a933d2a976fa4df1cd30c849'
$seedDigest = '600171c3f3038183171dbca52500bf19053bfb095b56b3b6518cd7b34221c503'
$routeDigest = '14bc126614a4a5fd948cebb42a5b6d7eb45da00fc73406f5e4ba04fa242d4926'
$reportId = '563f0cac5a0c492b4f316460650d3aec8c680fc930994d02f4fefb10f365a013'
$reportRevision = '305ac8fc2595c216010adf08ae3585b9'
$bootstrapKey = "vlite-s8-$runId-bootstrap"
Same (Get-VLiteS8CampaignOperationId $bootstrapKey) $operation 'the bootstrap operation''s ID'
foreach ($bad in @('', 'a b', "$bootstrapKey`n", 'a/b', ('k' * 257))) { Refuses { Get-VLiteS8CampaignOperationId $bad } 'idempotency key' "the key '$bad'" }
Same (Get-VLiteS8CampaignOperationId ('k' * 256)).Length 32 'a key of 256 characters'
Same (Get-VLiteS8CampaignRouteReceiptDigest $seedDigest) $routeDigest '23(d)''s route receipt digest'
foreach ($bad in @($seedDigest.ToUpperInvariant(), $seedDigest.Substring(1), "$seedDigest`n", '')) {
    Refuses { Get-VLiteS8CampaignRouteReceiptDigest $bad } 'seed receipt digest' 'a seed digest out of form'
}

# 15. The seed receipt (batch 78): seed-receipt.json, the engine's create-only receipt of the seeded database, which
# campaign-binding's product half carries as its fourth line (vlite.dd009-seed-receipt/1). Decision 23(d)'s digest is
# SHA-256 over its exact bytes, LF included: the value no_readers_authorization.rs requires the /2 publish receipt to carry
# as its seed_receipt_digest. Run B (2ab6c08d5013) stopped at its input check because S2's reader took these bytes for the
# /2 receipt; its real lines, read as phase 2 reads them, are the golden vector.
function Get-SeedDigest($Product, [string]$Tenant, $Identity, [string]$Label) {
    # The digest, after asserting that the read did not refuse, so a refusal fails this assertion.
    $script:SeedRead = $null
    Same (Get-Failure { $script:SeedRead = Get-VLiteS8CampaignSeedReceiptDigest $Product $Tenant $Identity }) '' "$Label is read"
    return $script:SeedRead
}
$runBLines = [string[]]@(
    'vlite.dd009-product-binding/1 {"archive":{"account":"vhas82ab6c08d5013","container":"s8-data","endpoint":"https://vhas82ab6c08d5013.blob.core.windows.net","prefix":"tenants/synthetic-1/","resolver_id":"vlite.trusted-store/1"},"archive_target_digest":{"protocol":"vlite.archive-target-sha256/1","value":"9b2580d48935cedbac0934f64fa1d636111fd4e4ec7b81fc8fd887158a075115"},"schema":"vlite.dd009-product-binding/1","scope":{"authority":{"account":"vhas82ab6c08d5013","container":"s8-authority","endpoint":"https://vhas82ab6c08d5013.blob.core.windows.net","prefix":"tenants/synthetic-1/","resolver_id":"vlite.trusted-store/1"},"installation_id":"0da8f3b6e6d69d5b","lineage":"48eb73fb59dc0eeb","operations":{"account":"vhas82ab6c08d5013","container":"s8-control","endpoint":"https://vhas82ab6c08d5013.blob.core.windows.net","prefix":"tenants/synthetic-1/tenant-operations/","resolver_id":"vlite.trusted-store/1"},"scope_id":"s8-scope-2ab6c08d5013","tenant_id":"7268a46c720aaab21bebdf6fc9e71a65"}}',
    'vlite.dd009-seed-authorization/1 {"byte_length":1574,"bytes_base64":"eyJzY2hlbWEiOiJ2bGl0ZS5zZWVkLW5vLXJlYWRlcnMtYXV0aG9yaXphdGlvbi8xIiwidGVuYW50X2lkIjoiNzI2OGE0NmM3MjBhYWFiMjFiZWJkZjZmYzllNzFhNjUiLCJpbnN0YWxsYXRpb25faWQiOiIwZGE4ZjNiNmU2ZDY5ZDViIiwic2NvcGVfaWQiOiJzOC1zY29wZS0yYWI2YzA4ZDUwMTMiLCJzZWVkX2lkIjoiMzZlOTZlNTc2MzkyNTg4YWQzODJhYjc2MWMzMjA5NDIiLCJsaW5lYWdlIjoiNDhlYjczZmI1OWRjMGVlYiIsImFyY2hpdmVfdGFyZ2V0Ijp7ImFjY291bnQiOiJ2aGFzODJhYjZjMDhkNTAxMyIsImNvbnRhaW5lciI6InM4LWRhdGEiLCJjb29yZGluYXRpb25fY29udGFpbmVyIjoiczgtYXV0aG9yaXR5IiwicHJlZml4IjoidGVuYW50cy9zeW50aGV0aWMtMS8iLCJlbmRwb2ludCI6bnVsbH0sImFyY2hpdmVfdGFyZ2V0X3NoYTI1NiI6IjliMjU4MGQ0ODkzNWNlZGJhYzA5MzRmNjRmYTFkNjM2MTExZmQ0ZTRlYzdiODFmYzhmZDg4NzE1OGEwNzUxMTUiLCJzZWVkX2NvbmZpZ3VyYXRpb25fZGlnZXN0IjoiYWJmOGNlYTYwNmZkZTc2ZTA1Y2ZmMGIyNjBmM2JjZWFjYjRiOWRjZDYwMzEzMzQzMDc1N2YwNWQzMTBmMjE4NSIsIm5vX3JlYWRlcnNfYXBwcm92YWwiOnsic2NoZW1hIjoidmxpdGUuc2VlZC1uby1yZWFkZXJzLWFwcHJvdmFsLzEiLCJtb2RlIjoiYWJzZW50In0sImFwcHJvdmFsX3JlcXVlc3QiOnsibmFtZSI6InRlbmFudHMvc3ludGhldGljLTEvc2VlZC1vcmlnaW5zL3YxLzcyNjhhNDZjNzIwYWFhYjIxYmViZGY2ZmM5ZTcxYTY1L2FwcHJvdmFsLXJlcXVlc3QuanNvbiIsInNoYTI1NiI6IjE3NmNhMjhmODcyNTZmMWJhMjg2NGU0NTNhZDk2YmJhYjE2NzQzYmI4ZDg1ZGQwZWRiNzJjM2YwYzM4ZjEzNDEiLCJldGFnIjoiXCIweDhERjU1QzAzNDE2NjQ3NFwiIn0sInNlZWRfaW50ZW50Ijp7Im5hbWUiOiJ0ZW5hbnRzL3N5bnRoZXRpYy0xL3NlZWQtb3JpZ2lucy92MS83MjY4YTQ2YzcyMGFhYWIyMWJlYmRmNmZjOWU3MWE2NS9zZWVkLWludGVudC5qc29uIiwic2hhMjU2IjoiNGNiZGQ0ZmEyNDEyZTMxNzRmZDE0MGUxNDQ1MGYwZjQ1YWExZGFmMGNjNTI1MGM1M2VkYThjNzgwYmM4ODcxNSIsImV0YWciOiJcIjB4OERGNTVDMDM0M0FFNjQzXCIifSwic2VlZF9yZWNlaXB0Ijp7Im5hbWUiOiJ0ZW5hbnRzL3N5bnRoZXRpYy0xL3NlZWQtb3JpZ2lucy92MS83MjY4YTQ2YzcyMGFhYWIyMWJlYmRmNmZjOWU3MWE2NS9zZWVkLXJlY2VpcHQuanNvbiIsInNoYTI1NiI6ImViMGNkNWJmNmYzZmE2MmViYzliN2ViNzJhMTZkNmI0Y2QwNDFiODU2YTA0YmE4ZDdlMjMwNDFmMDg2ZTExODgiLCJldGFnIjoiXCIweDhERjU1QzAzNDI4MTA2OFwiIn0sInNlZWRfcHVibGlzaF9yZWNlaXB0Ijp7Im5hbWUiOiJ0ZW5hbnRzL3N5bnRoZXRpYy0xL3NlZWQtb3JpZ2lucy92MS83MjY4YTQ2YzcyMGFhYWIyMWJlYmRmNmZjOWU3MWE2NS9zZWVkLXB1Ymxpc2gtcmVjZWlwdC5qc29uIiwic2hhMjU2IjoiYzZlNmZkMWNhOGRmNTFkNzA0NjliODc4NTYyMGY5OTJiYmI4OTk2NjFiN2JlYjgwMWY3ZmQxYzk2YTY3ODQ5YSIsImV0YWciOiJcIjB4OERGNTVDMDM0NjUyRUVCXCIifX0=","etag":"\"0x8DF55C0348886FA\"","name":"tenants/synthetic-1/seed-origins/v1/7268a46c720aaab21bebdf6fc9e71a65/no-readers-authorization.json","raw_sha256":"72a22ab75bfc8b0bdf1290d8384f01eca9feaa72e99f41291e32c52e4ba51319","schema":"vlite.dd009-seed-authorization/1","tenant_id":"7268a46c720aaab21bebdf6fc9e71a65"}',
    'vlite.dd009-seed-intent/1 {"byte_length":1194,"bytes_base64":"eyJzY2hlbWEiOiJ2bGl0ZS5zZWVkLWFic2VudC1pbnRlbnQvMSIsInRlbmFudF9pZCI6IjcyNjhhNDZjNzIwYWFhYjIxYmViZGY2ZmM5ZTcxYTY1IiwiaW5zdGFsbGF0aW9uX2lkIjoiMGRhOGYzYjZlNmQ2OWQ1YiIsInNjb3BlX2lkIjoiczgtc2NvcGUtMmFiNmMwOGQ1MDEzIiwic2VlZF9pZCI6IjM2ZTk2ZTU3NjM5MjU4OGFkMzgyYWI3NjFjMzIwOTQyIiwibGluZWFnZSI6IjQ4ZWI3M2ZiNTlkYzBlZWIiLCJhcmNoaXZlX3RhcmdldCI6eyJhY2NvdW50IjoidmhhczgyYWI2YzA4ZDUwMTMiLCJjb250YWluZXIiOiJzOC1kYXRhIiwiY29vcmRpbmF0aW9uX2NvbnRhaW5lciI6InM4LWF1dGhvcml0eSIsInByZWZpeCI6InRlbmFudHMvc3ludGhldGljLTEvIiwiZW5kcG9pbnQiOm51bGx9LCJhcmNoaXZlX3RhcmdldF9zaGEyNTYiOiI5YjI1ODBkNDg5MzVjZWRiYWMwOTM0ZjY0ZmExZDYzNjExMWZkNGU0ZWM3YjgxZmM4ZmQ4ODcxNThhMDc1MTE1Iiwic2VlZF9jb25maWd1cmF0aW9uX2RpZ2VzdCI6ImFiZjhjZWE2MDZmZGU3NmUwNWNmZjBiMjYwZjNiY2VhY2I0YjlkY2Q2MDMxMzM0MzA3NTdmMDVkMzEwZjIxODUiLCJkYXRhYmFzZV9kaWdlc3QiOiI1YjIyMjkyZWE4MjlkZDAyMTA3MjIxNDI1YjE3YjJlOTc5MWRjMmQ0OTRlYjA4NDRjOTAzOWNmNjQ0YjVmMGFlIiwibm9fcmVhZGVyc19hcHByb3ZhbCI6eyJzY2hlbWEiOiJ2bGl0ZS5zZWVkLW5vLXJlYWRlcnMtYXBwcm92YWwvMSIsIm1vZGUiOiJhYnNlbnQifSwiYXBwcm92YWxfcmVxdWVzdCI6eyJuYW1lIjoidGVuYW50cy9zeW50aGV0aWMtMS9zZWVkLW9yaWdpbnMvdjEvNzI2OGE0NmM3MjBhYWFiMjFiZWJkZjZmYzllNzFhNjUvYXBwcm92YWwtcmVxdWVzdC5qc29uIiwic2hhMjU2IjoiMTc2Y2EyOGY4NzI1NmYxYmEyODY0ZTQ1M2FkOTZiYmFiMTY3NDNiYjhkODVkZDBlZGI3MmMzZjBjMzhmMTM0MSIsImV0YWciOiJcIjB4OERGNTVDMDM0MTY2NDc0XCIifSwic2VlZF9yZWNlaXB0Ijp7Im5hbWUiOiJ0ZW5hbnRzL3N5bnRoZXRpYy0xL3NlZWQtb3JpZ2lucy92MS83MjY4YTQ2YzcyMGFhYWIyMWJlYmRmNmZjOWU3MWE2NS9zZWVkLXJlY2VpcHQuanNvbiIsInNoYTI1NiI6ImViMGNkNWJmNmYzZmE2MmViYzliN2ViNzJhMTZkNmI0Y2QwNDFiODU2YTA0YmE4ZDdlMjMwNDFmMDg2ZTExODgiLCJldGFnIjoiXCIweDhERjU1QzAzNDI4MTA2OFwiIn19","etag":"\"0x8DF55C0343AE643\"","name":"tenants/synthetic-1/seed-origins/v1/7268a46c720aaab21bebdf6fc9e71a65/seed-intent.json","raw_sha256":"4cbdd4fa2412e3174fd140e14450f0f45aa1daf0cc5250c53eda8c780bc88715","schema":"vlite.dd009-seed-intent/1","tenant_id":"7268a46c720aaab21bebdf6fc9e71a65"}',
    'vlite.dd009-seed-receipt/1 {"byte_length":296,"bytes_base64":"eyJzY2hlbWEiOiJ2bGl0ZS50ZW5hbnQtc2VlZC1yZWNlaXB0LzEiLCJvcGVyYXRpb25faWQiOiIzNmU5NmU1NzYzOTI1ODhhZDM4MmFiNzYxYzMyMDk0MiIsImNvbmZpZ3VyYXRpb25fZGlnZXN0IjoiYWJmOGNlYTYwNmZkZTc2ZTA1Y2ZmMGIyNjBmM2JjZWFjYjRiOWRjZDYwMzEzMzQzMDc1N2YwNWQzMTBmMjE4NSIsImxpbmVhZ2UiOjUyNTQ0MjA5MTM2MzkzOTUwNTEsImRhdGFiYXNlX2RpZ2VzdCI6IjViMjIyOTJlYTgyOWRkMDIxMDcyMjE0MjViMTdiMmU5NzkxZGMyZDQ5NGViMDg0NGM5MDM5Y2Y2NDRiNWYwYWUifQo=","etag":"\"0x8DF55C034281068\"","name":"tenants/synthetic-1/seed-origins/v1/7268a46c720aaab21bebdf6fc9e71a65/seed-receipt.json","raw_sha256":"eb0cd5bf6f3fa62ebc9b7eb72a16d6b4cd041b856a04ba8d7e23041f086e1188","schema":"vlite.dd009-seed-receipt/1","tenant_id":"7268a46c720aaab21bebdf6fc9e71a65"}')
$runBTenant = '7268a46c720aaab21bebdf6fc9e71a65'
$runBIdentity = [ordered]@{ installationId = '0da8f3b6e6d69d5b'; scopeId = 's8-scope-2ab6c08d5013'; lineage = '48eb73fb59dc0eeb' }
$runBDigest = 'eb0cd5bf6f3fa62ebc9b7eb72a16d6b4cd041b856a04ba8d7e23041f086e1188'
$runBProduct = ConvertFrom-VLiteS8C4ProductLines $runBLines
$runBReceipt = [byte[]]$runBProduct.seed_receipt.bytes
Same "$($runBReceipt.Length) $(Get-VLiteS8Sha256 $runBReceipt) $($runBReceipt[$runBReceipt.Length - 1])" "296 $runBDigest 10" 'run B''s seed-receipt.json: its 296 bytes, ending in LF'
Same (Get-SeedDigest $runBProduct $runBTenant $runBIdentity 'run B''s product half') $runBDigest 'run B''s seed receipt digest: SHA-256 over its exact bytes'
Same (Get-VLiteS8CampaignRouteReceiptDigest $runBDigest) '659c06e53a40a8a6917c32c102bd0efcbc5b49ecaa0ccc15670f5fd77740b7c3' 'run B''s route receipt digest (Python''s hashlib)'
# Its sources. seed.rs writes seed-receipt.json create-only: serde_json's compact form of SeedReceipt's five members in
# their declaration order, its lineage a u64, then LF. WP-B1 retains those bytes as the second of its five objects, at the
# authority's seed-origins/v1/<tenant>/seed-receipt.json; the seed intent names that object, and the /2 publish receipt's
# seed_receipt_digest is the reference's SHA-256, its blob's (no_readers_authorization.rs).
$seedSource = Read-Source 'src/server/tenant_provisioning/seed.rs'
$nraSource = Read-Source 'src/server/tenant_provisioning/seed/no_readers_authorization.rs'
function Get-RustFields([string]$Text, [string]$Signature) {
    # The field names of the struct whose line starts with $Signature, in their declaration order, digits included (section
    # 13b's Get-RustMembers sorts them and reads none with a digit, such as sha256).
    return (@([regex]::Matches((Get-RustBody $Text $Signature), '(?m)^    (?:pub(?:\([^)]*\))? )?([a-z][a-z0-9_]*): ') | ForEach-Object { $_.Groups[1].Value }) -join ',')
}
Assert $seedSource.Contains("pub(super) const RECEIPT_SCHEMA: &str = ""$($script:VLiteS8CampaignSeedReceiptSchema)"";`n") 'seed-receipt.json''s schema'
$receiptStruct = Get-RustBody $seedSource 'pub(super) struct SeedReceipt {'
Same (Get-RustFields $seedSource 'pub(super) struct SeedReceipt {') ($script:VLiteS8CampaignSeedReceiptMembers -join ',') 'SeedReceipt''s members, in their declaration order'
Assert $receiptStruct.Contains("    pub(super) lineage: u64,`n") 'its lineage is a u64'
Assert (Get-RustBody $seedSource 'fn create_receipt(').Contains(("    let mut body = serde_json::to_vec(receipt).expect(""serializing to memory cannot fail"");`n" +
    "    body.push(b'\n');`n")) 'its bytes: serde_json''s compact form, then LF'
Assert $nraSource.Contains(("const LEAVES: [&str; 5] = [`n" + '    "approval-request.json",' + "`n" + '    "seed-receipt.json",' + "`n")) 'WP-B1''s second object is seed-receipt.json'
Assert $nraSource.Contains('    LEAVES.map(|leaf| format!("{prefix}seed-origins/v1/{tenant}/{leaf}"))') 'at <prefix>seed-origins/v1/<tenant>/'
Assert $nraSource.Contains('    let seed_ref = retain(store.as_ref(), &paths[1], &seed_bytes)?;') 'retained as the engine wrote them'
Assert $nraSource.Contains("            sha256: sha256_hex(&blob.bytes),`n") 'a reference''s sha256 is its blob''s'
Assert ($nraSource.Contains("        schema: ""$($script:VLiteS8CampaignSeedIntentSchema)"".into(),`n") -and $nraSource.Contains("        seed_receipt: seed_ref.clone(),`n")) 'the seed intent names it'
Assert $nraSource.Contains("        seed_receipt_digest: seed_ref.sha256.clone(),`n") 'the /2 publish receipt''s seed_receipt_digest is its SHA-256 (decision 23(d))'
Same (Get-RustFields $nraSource 'struct Intent {') ($script:VLiteS8CampaignSeedIntentMembers -join ',') 'the seed intent''s members, in their declaration order'
Same (Get-RustFields (Read-Source 'src/server/reader_apply/closure.rs') 'pub(in crate::server) struct ObjectRef {') 'name,sha256,etag' 'a reference''s members'
# The fixture: this run's seed receipt as the engine writes it, its lineage the identity's (0123456789abcdef as a u64), the
# seed intent naming it, and the product half campaign-binding prints for them, read as phase 2 reads it. Section 14's
# digest is over the receipt's 294 bytes.
$seedOrigins = "authority/seed-origins/v1/$tenant/"
$seedOperation = '2a86946d68dedbf501061905a9466239'
function New-SeedReceiptText([string]$Lineage = '81985529216486895') {
    return ('{"schema":"vlite.tenant-seed-receipt/1","operation_id":"' + $seedOperation + '","configuration_digest":"' + ('ab' * 32) + '","lineage":' + $Lineage +
        ',"database_digest":"' + ('cd' * 32) + '"}' + "`n")
}
function New-SeedIntent([byte[]]$Receipt, [scriptblock]$Edit = {}, [string]$Lineage = '0123456789abcdef') {
    $intent = [ordered]@{ schema = 'vlite.seed-absent-intent/1'; tenant_id = $tenant; installation_id = $identity.installationId; scope_id = $identity.scopeId
        seed_id = $seedOperation; lineage = $Lineage
        archive_target = [ordered]@{ account = "vhas8$runId"; container = 's8-data'; coordination_container = 's8-authority'; prefix = 'authority/'; endpoint = $null }
        archive_target_sha256 = ('1' * 64); seed_configuration_digest = ('ab' * 32); database_digest = ('cd' * 32)
        no_readers_approval = [ordered]@{ schema = 'vlite.seed-no-readers-approval/1'; mode = 'absent' }
        approval_request = [ordered]@{ name = "${seedOrigins}approval-request.json"; sha256 = ('2' * 64); etag = '"0x8DD1"' }
        seed_receipt = [ordered]@{ name = "${seedOrigins}seed-receipt.json"; sha256 = (Get-VLiteS8Sha256 $Receipt); etag = '"0x8DD2"' } }
    & $Edit $intent
    return $intent
}
function New-SeedObjectLine([string]$Marker, [string]$Leaf, [byte[]]$Bytes, [string]$Etag) {
    return ($Marker + ' ' + (ConvertTo-VLiteS8C4Canonical ([ordered]@{ byte_length = $Bytes.Length; bytes_base64 = [Convert]::ToBase64String($Bytes); etag = $Etag
        name = "$seedOrigins$Leaf"; raw_sha256 = (Get-VLiteS8Sha256 $Bytes); schema = $Marker; tenant_id = $tenant })))
}
function New-SeedProduct([byte[]]$Receipt = $null, [scriptblock]$Intent = {}, [string]$Lineage = '0123456789abcdef', [byte[]]$IntentBytes = $null) {
    if ($null -eq $Receipt) { $Receipt = [Text.Encoding]::ASCII.GetBytes((New-SeedReceiptText)) }
    if ($null -eq $IntentBytes) { $IntentBytes = [Text.Encoding]::ASCII.GetBytes((ConvertTo-VLiteS8Canonical (New-SeedIntent $Receipt $Intent $Lineage))) }
    $store = { param([string]$Container, [string]$Prefix)
        [ordered]@{ account = "vhas8$runId"; container = $Container; endpoint = "https://vhas8$runId.blob.core.windows.net"; prefix = $Prefix; resolver_id = 'vlite.trusted-store/1' } }
    $binding = [ordered]@{ archive = (& $store 's8-data' 'authority/'); archive_target_digest = [ordered]@{ protocol = 'vlite.archive-target-sha256/1'; value = ('1' * 64) }
        schema = 'vlite.dd009-product-binding/1'
        scope = [ordered]@{ authority = (& $store 's8-authority' 'authority/'); installation_id = $identity.installationId; lineage = $Lineage
            operations = (& $store 's8-control' 'authority/tenant-operations/'); scope_id = $identity.scopeId; tenant_id = $tenant } }
    $authorization = [Text.Encoding]::ASCII.GetBytes('{"schema":"vlite.seed-no-readers-authorization/1"}')
    return (ConvertFrom-VLiteS8C4ProductLines ([string[]]@(('vlite.dd009-product-binding/1 ' + (ConvertTo-VLiteS8C4Canonical $binding)),
        (New-SeedObjectLine 'vlite.dd009-seed-authorization/1' 'no-readers-authorization.json' $authorization '"0x8DD3"'),
        (New-SeedObjectLine 'vlite.dd009-seed-intent/1' 'seed-intent.json' $IntentBytes '"0x8DD4"'),
        (New-SeedObjectLine 'vlite.dd009-seed-receipt/1' 'seed-receipt.json' $Receipt '"0x8DD2"'))))
}
function Edit-SeedProduct([scriptblock]$Edit) { $product = New-SeedProduct; & $Edit $product; return $product }
$seedText = New-SeedReceiptText
$seedBytes = [Text.Encoding]::ASCII.GetBytes($seedText)
Same "$($seedBytes.Length) $(Get-VLiteS8Sha256 $seedBytes)" "294 $seedDigest" 'the fixture''s receipt is the 294 bytes Python hashed'
$seedProduct = New-SeedProduct
Same "$($seedProduct.GetType().Name) $($seedProduct.scope -is [Collections.IDictionary]) $($seedProduct.seed_receipt.bytes -is [byte[]]) $($seedProduct.seed_receipt.name)" "Hashtable True True ${seedOrigins}seed-receipt.json" 'the product half, as ConvertFrom-VLiteS8C4ProductLines returns it'
Same (Get-SeedDigest $seedProduct $tenant $identity 'the fixture''s product half') $seedDigest 'the fixture''s seed receipt digest'
# The receipt's own bytes: anything but the engine's exact form of exactly its members refuses. The intent names each, so
# only the receipt's form decides. The /2 publish receipt is what run B's check expected.
$configurationDigest = 'ab' * 32
$databaseDigest = 'cd' * 32
$slashTwo = '{"archive_target":"azure:vhas8' + $runId + '/s8-data/tenants/t/","archive_target_sha256":"' + ('1' * 64) + '","epoch":1,"head":{"epoch":1,"sequence":3},' +
    '"installation_id":"' + $identity.installationId + '","lineage":"' + $identity.lineage + '","no_readers_approval":"' + ('2' * 64) + '",' +
    '"schema":"vlite.tenant-seed-publish-receipt/2","scope_id":"' + $identity.scopeId + '","seed_id":"seed-1","seed_intent":"' + ('3' * 64) + '",' +
    '"seed_receipt_digest":"' + $seedDigest + '","tenant_id":"' + $tenant + '","writer_id":"' + ('4' * 32) + '"}'
foreach ($case in @(
        @($slashTwo, 'the /2 publish receipt'),
        @($seedText.Replace('vlite.tenant-seed-receipt/1', 'vlite.tenant-seed-receipt/2'), 'another schema'),
        @($seedText.Replace(',"database_digest":"' + $databaseDigest + '"', ''), 'a missing member'),
        @($seedText.Replace('"}' + "`n", '","extra":1}' + "`n"), 'an extra member'),
        @($seedText.Replace('"}' + "`n", '","database_digest":"' + $databaseDigest + '"}' + "`n"), 'a member twice'),
        @(('{"operation_id":"' + $seedOperation + '","schema":"vlite.tenant-seed-receipt/1","configuration_digest":"' + $configurationDigest +
            '","lineage":81985529216486895,"database_digest":"' + $databaseDigest + '"}' + "`n"), 'its members in another order'),
        @($seedText.Replace('","', '", "'), 'whitespace between members'),
        @($seedText.Replace("`n", "`r`n"), 'CRLF'),
        @($seedText.Replace("`n", ' '), 'a space for its LF'),
        @($seedText.Replace("`n", "`r"), 'a CR for its LF'),
        @($seedText.Substring(0, $seedText.Length - 1), 'no LF'),
        @($seedText + "`n", 'two LFs'),
        @($seedText.Replace($seedOperation, $seedOperation.ToUpperInvariant()), 'an uppercase operation ID'),
        @($seedText.Replace($seedOperation, $seedOperation.Substring(1)), 'an operation ID of 31 hex'),
        @($seedText.Replace($configurationDigest, $configurationDigest.ToUpperInvariant()), 'an uppercase configuration digest'),
        @($seedText.Replace($configurationDigest, $configurationDigest.Substring(1)), 'a configuration digest of 63 hex'),
        @($seedText.Replace($databaseDigest, $databaseDigest.ToUpperInvariant()), 'an uppercase database digest'),
        @($seedText.Replace($databaseDigest, $databaseDigest.Substring(1)), 'a database digest of 63 hex'),
        @($seedText.Replace('81985529216486895', '81985529216486896'), 'a lineage one above the identity''s'),
        @($seedText.Replace('81985529216486895', '81985529216486894'), 'a lineage one below it'),
        @($seedText.Replace('81985529216486895', '"0123456789abcdef"'), 'the lineage as hex text'),
        @($seedText.Replace('81985529216486895', '"81985529216486895"'), 'the lineage as decimal text'),
        @($seedText.Replace('81985529216486895', '081985529216486895'), 'the lineage with a leading zero'),
        @($seedText.Replace('81985529216486895', '81985529216486895.0'), 'the lineage with a fraction'),
        @($seedText.Replace('81985529216486895', '8.1985529216486895e16'), 'the lineage with an exponent'))) {
    Refuses { Get-VLiteS8CampaignSeedReceiptDigest (New-SeedProduct ([Text.Encoding]::UTF8.GetBytes([string]$case[0]))) $tenant $identity } 'seed receipt' "a receipt: $($case[1])"
}
$notUtf8 = [byte[]]$seedBytes.Clone()
$notUtf8[$seedText.IndexOf('tenant-seed', [StringComparison]::Ordinal)] = 0xFF
foreach ($case in @(@([byte[]](@(0xEF, 0xBB, 0xBF) + $seedBytes), 'a receipt after a byte order mark'), @($notUtf8, 'a receipt that is not UTF-8'))) {
    Refuses { Get-VLiteS8CampaignSeedReceiptDigest (New-SeedProduct ([byte[]]$case[0])) $tenant $identity } 'seed receipt' $case[1]
}
# The product half's binding: its scope this tenant and run identity in C4's form, the receipt where WP-B1 keeps it, and
# both objects' bytes.
foreach ($case in @(
        @({ param($p) $p.scope.tenant_id = ('f' * 32) }, 'a scope of another tenant'),
        @({ param($p) $p.scope.installation_id = 'ffffffffffffffff' }, 'a scope of another installation'),
        @({ param($p) $p.scope.scope_id = 'scope-2' }, 'another scope'),
        @({ param($p) $p.scope.lineage = 'fedcba9876543210' }, 'a scope of another lineage'),
        @({ param($p) $p.scope.authority.resolver_id = 'vlite.trusted-store/2' }, 'a scope out of C4''s form'),
        @({ param($p) $p.scope = 'scope' }, 'a scope that is not a map'),
        @({ param($p) $p.Remove('scope') }, 'no scope'),
        @({ param($p) $p.seed_receipt.bytes = [int[]]@($p.seed_receipt.bytes) }, 'receipt bytes that are not bytes'),
        @({ param($p) $p.seed_intent.bytes = [int[]]@($p.seed_intent.bytes) }, 'intent bytes that are not bytes'),
        @({ param($p) $p.seed_intent.bytes = [Text.Encoding]::ASCII.GetString($p.seed_intent.bytes) }, 'intent bytes as text'),
        @({ param($p) $p.seed_receipt = 'seed-receipt.json' }, 'a receipt that is not a map'),
        @({ param($p) $p.Remove('seed_receipt') }, 'no receipt'),
        @({ param($p) $p.Remove('seed_intent') }, 'no intent'))) {
    Refuses { Get-VLiteS8CampaignSeedReceiptDigest (Edit-SeedProduct $case[0]) $tenant $identity } 'seed receipt' $case[1]
}
foreach ($name in @("${seedOrigins}seed-publish-receipt.json", "authority/seed-origins/v1/$('f' * 32)/seed-receipt.json", "other/seed-origins/v1/$tenant/seed-receipt.json",
        "authority/seed-origins/v2/$tenant/seed-receipt.json", "${seedOrigins}SEED-RECEIPT.json")) {
    # The intent names the same object, so only the receipt's place decides.
    $named = New-SeedProduct -Intent ([scriptblock]::Create("param(`$i) `$i.seed_receipt.name = '$name'"))
    $named.seed_receipt.name = $name
    Refuses { Get-VLiteS8CampaignSeedReceiptDigest $named $tenant $identity } 'seed receipt' "a receipt at $name"
}
Refuses { Get-VLiteS8CampaignSeedReceiptDigest (New-SeedProduct) ('f' * 32) $identity } 'seed receipt' 'the product half, for another tenant'
foreach ($field in @('installationId', 'scopeId', 'lineage')) {
    $other = [ordered]@{ installationId = $identity.installationId; scopeId = $identity.scopeId; lineage = $identity.lineage }
    $other[$field] = (@{ installationId = 'ffffffffffffffff'; scopeId = 'scope-2'; lineage = 'fedcba9876543210' })[$field]
    Refuses { Get-VLiteS8CampaignSeedReceiptDigest (New-SeedProduct) $tenant $other } 'seed receipt' "the product half, for another run's $field"
}
foreach ($bad in @($null, 'text', @{})) { Refuses { Get-VLiteS8CampaignSeedReceiptDigest $bad $tenant $identity } 'seed receipt' 'an unreadable product half' }
foreach ($bad in @($null, 'identity')) { Refuses { Get-VLiteS8CampaignSeedReceiptDigest (New-SeedProduct) $tenant $bad } 'seed receipt' 'a run identity that is not a map' }
# The seed intent names exactly these bytes: its schema and exactly its members, and its seed_receipt reference exactly
# the receipt's name, ETag and digest (no_readers_authorization.rs check_ref).
foreach ($case in @(
        @({ param($i) $i.schema = 'vlite.seed-absent-intent/2' }, 'an intent of another schema'),
        @({ param($i) $i.schema = @('vlite.seed-absent-intent/1') }, 'an intent schema in an array'),
        @({ param($i) $i.Remove('seed_id') }, 'an intent without a member'),
        @({ param($i) $i.extra = 1 }, 'an intent with an extra member'),
        @({ param($i) $i.seed_receipt.sha256 = ('0' * 64) }, 'an intent naming other bytes'),
        @({ param($i) $i.seed_receipt.name = "${seedOrigins}seed-receipt-2.json" }, 'an intent naming another object'),
        @({ param($i) $i.seed_receipt.etag = '"0x8DD9"' }, 'an intent naming another ETag'),
        @({ param($i) $i.seed_receipt.extra = 'x' }, 'a reference with an extra member'),
        @({ param($i) $i.seed_receipt.Remove('etag') }, 'a reference without its ETag'),
        @({ param($i) $i.seed_receipt.sha256 = @($i.seed_receipt.sha256) }, 'a reference digest in an array'),
        @({ param($i) $i.seed_receipt = $null }, 'no reference'))) {
    Refuses { Get-VLiteS8CampaignSeedReceiptDigest (New-SeedProduct -Intent $case[0]) $tenant $identity } 'seed receipt' $case[1]
}
$intentText = ConvertTo-VLiteS8Canonical (New-SeedIntent $seedBytes)
$intentNotUtf8 = [Text.Encoding]::ASCII.GetBytes($intentText)
$intentNotUtf8[$intentText.IndexOf($seedOperation, [StringComparison]::Ordinal)] = 0xFF
foreach ($case in @(@($intentNotUtf8, 'an intent that is not UTF-8'), @([Text.Encoding]::ASCII.GetBytes($intentText.Replace('"seed_id":', '"seed_id":"x","seed_id":')), 'an intent with a member twice'),
        @([Text.Encoding]::ASCII.GetBytes('[]'), 'an intent that is not an object'))) {
    Refuses { Get-VLiteS8CampaignSeedReceiptDigest (New-SeedProduct -IntentBytes ([byte[]]$case[0])) $tenant $identity } 'seed receipt' $case[1]
}
# The lineage over the whole u64 range (seed.rs: lineage: u64; a uniformly random nonzero u64, format.rs, so about half of
# all runs are at or above 2^63): exact on both shells, never read through a JSON number (pwsh reads one at or above 2^63
# as a BigInteger, Windows PowerShell 5.1 as a Decimal) and never as a signed long. Each value's digest is Python's.
foreach ($case in @(
        @('0020000000000001', '9007199254740993', 'bfecda188f830c8de4f3752105502103b21a5d21ffd0c37684898677d0fe6898', @('9007199254740992', '9007199254740994')),
        @('8000000000000000', '9223372036854775808', '8c2f2bfa52fad3e0e21649751fcb9a57cc199c6949c6da03642d3bc1c9dc542a', @('9223372036854775807', '-9223372036854775808', '9223372036854775809')),
        @('8000000000000001', '9223372036854775809', '1870db1455c815ab1debf0588b655c905ece42c7f05bea18bcc655936d84a507', @('9223372036854775808', '-9223372036854775807')),
        @('ffffffffffffffff', '18446744073709551615', '57ce6c936428a3e414985681fdcd253b9e8796ee4f0a496389a4ebb391937309', @('18446744073709551614', '18446744073709551616', '99999999999999999999', '-1')))) {
    $high = [ordered]@{ installationId = $identity.installationId; scopeId = $identity.scopeId; lineage = $case[0] }
    $highProduct = New-SeedProduct ([Text.Encoding]::ASCII.GetBytes((New-SeedReceiptText $case[1]))) -Lineage $case[0]
    Same (Get-SeedDigest $highProduct $tenant $high "lineage $($case[0])") $case[2] "lineage $($case[0]) is $($case[1])"
    foreach ($wrong in $case[3]) {
        Refuses { Get-VLiteS8CampaignSeedReceiptDigest (New-SeedProduct ([Text.Encoding]::ASCII.GetBytes((New-SeedReceiptText $wrong))) -Lineage $case[0]) $tenant $high } 'seed receipt' "lineage $($case[0]) is not $wrong"
    }
}
# As the product's reader checks it (no_readers_authorization.rs; the CI child's audit, F1): a nonzero u64 whose 16-hex
# form, cloud_backup.rs lineage_hex, is the run's lineage.
Assert $nraSource.Contains("    if seed.lineage == 0 || cloud::lineage_hex(seed.lineage) != origin.lineage {`n") 'the product''s reader refuses lineage 0 and binds its 16-hex form'
Assert (Read-Source 'src/server/cloud_backup.rs').Contains("pub(super) fn lineage_hex(lineage: u64) -> String {`n    format!(""{lineage:016x}"")`n}`n") 'lineage_hex: 16 lowercase hex'
$zero = [ordered]@{ installationId = $identity.installationId; scopeId = $identity.scopeId; lineage = '0000000000000000' }
Refuses { Get-VLiteS8CampaignSeedReceiptDigest (New-SeedProduct ([Text.Encoding]::ASCII.GetBytes((New-SeedReceiptText '0'))) -Lineage '0000000000000000') $tenant $zero } 'seed receipt' 'lineage 0, which the product''s reader refuses'
$one = [ordered]@{ installationId = $identity.installationId; scopeId = $identity.scopeId; lineage = '0000000000000001' }
$oneBytes = [Text.Encoding]::ASCII.GetBytes((New-SeedReceiptText '1'))
Same (Get-SeedDigest (New-SeedProduct $oneBytes -Lineage '0000000000000001') $tenant $one 'lineage 1') (Get-VLiteS8Sha256 $oneBytes) 'lineage 1, the least it admits'

# 16. transfer-report's line (amendment A): the bootstrap's acknowledgement and target, in campaign-binding's grammar.
function New-ReportValue {
    return [ordered]@{ acknowledgement = [ordered]@{ expected_epoch = '1'; expected_revision = $reportRevision; report_id = $reportId }; code = $null
        profile = 'disposable-v1'
        # The loss report as failover.rs serializes it (section 13b pins its members): the seed's record at E=1, diagnostic-free
        # as the bootstrap's report_from writes it (no archive status, no observation, an unknown loss).
        report = [ordered]@{ archive_status = $null
            archived = [ordered]@{ chain_sha256 = ('5' * 64); epoch = 1; index_sha256 = $null; manifest_sha256 = ('6' * 64); sequence = 3; set_id = 'set-0001' }
            archived_unix_ms = $null; epoch = 1; lineage = $identity.lineage; loss = [ordered]@{ kind = 'unknown' }; observation = $null; phase = 'serving'
            report_id = $reportId; revision = $reportRevision; scope_id = $identity.scopeId; writer_id_prefix = 'a1b2c3d4' }
        schema = 'vlite.dd009-transfer-report/1'
        target = [ordered]@{ authority_prefix = 'authority/'; authority_store_id = "azure:vhas8$runId/s8-authority"; installation_id = $identity.installationId
            lifecycle_generation = '1'; lineage = $identity.lineage; scope_id = $identity.scopeId }
        tenant = [ordered]@{ reserved = $false; routed = $false }; tenant_id = $tenant }
}
function New-ReportLine([scriptblock]$Edit = {}) {
    $value = New-ReportValue
    & $Edit $value
    return ('vlite.dd009-transfer-report/1 ' + (ConvertTo-VLiteS8Canonical $value))
}
$reportLine = New-ReportLine
$report = ConvertFrom-VLiteS8CampaignReport $reportLine $tenant $identity
Same (Get-Keys (New-ReportValue).report) $lossReportMembers 'the fixture''s report has the loss report''s members'
Same (ConvertTo-VLiteS8Canonical $report) ('{"acknowledgement":{"expected_epoch":"1","expected_revision":"' + $reportRevision + '","report_id":"' + $reportId + '"},' +
    '"target":{"authority_prefix":"authority/","authority_store_id":"azure:vhas8' + $runId + '/s8-authority","installation_id":"a1b2c3d4e5f60718",' +
    '"lifecycle_generation":"1","lineage":"0123456789abcdef","scope_id":"scope-1"}}') 'the acknowledgement and the six target fields'
foreach ($prefix in @('', 'a.b/c_d-e/')) {
    Same (ConvertFrom-VLiteS8CampaignReport (New-ReportLine ([scriptblock]::Create("param(`$v) `$v.target.authority_prefix = '$prefix'"))) $tenant $identity).target.authority_prefix $prefix "valid_prefix admits '$prefix'"
}
# A member's name may hold the join's comma: one member 'archive_status,archived' in place of those two joins as the twelve
# do, so only the report's member count tells it apart.
$joinedReport = (New-ReportValue).report
$joinedReport['archive_status,archived'] = $joinedReport.archived; $joinedReport.Remove('archive_status'); $joinedReport.Remove('archived')
Same (Get-VLiteS8SortedKeys $joinedReport) $lossReportMembers 'one member ''archive_status,archived'' joins as archive_status and archived do'
foreach ($case in @(
        @({ param($v) $v.code = 'lifecycle_target_mismatch' }, 'a refusal''s code'),
        @({ param($v) $v.profile = 'legacy' }, 'a legacy profile'),
        @({ param($v) $v.profile = @('disposable-v1') }, 'the profile in an array'),
        @({ param($v) $v.tenant_id = ('f' * 32) }, 'another tenant'),
        @({ param($v) $v.tenant_id = @($tenant) }, 'the tenant in an array'),
        @({ param($v) $v.tenant.routed = $true }, 'a routed tenant'),
        @({ param($v) $v.tenant.reserved = $true }, 'a reserved tenant'),
        @({ param($v) $v.tenant.routed = 0 }, 'routed as a number'),
        @({ param($v) $v.tenant.reserved = 0 }, 'reserved as a number'),
        @({ param($v) $v.tenant.extra = $false }, 'a tenant member beside reserved and routed'),
        @({ param($v) $v.tenant = $null }, 'no tenant'),
        @({ param($v) $v.acknowledgement.expected_epoch = '2' }, 'an acknowledgement at E=2'),
        @({ param($v) $v.acknowledgement.expected_epoch = 1 }, 'an epoch that is not decimal text'),
        @({ param($v) $v.acknowledgement.expected_revision = $reportRevision.ToUpperInvariant(); $v.report.revision = $reportRevision.ToUpperInvariant() }, 'an uppercase revision'),
        @({ param($v) $v.acknowledgement.report_id = $reportId.Substring(1); $v.report.report_id = $reportId.Substring(1) }, 'a short report ID'),
        @({ param($v) $v.acknowledgement.extra = 'x' }, 'an acknowledgement member beside its three'),
        @({ param($v) $v.acknowledgement = $null }, 'no acknowledgement'),
        @({ param($v) $v.target.extra = 'x' }, 'a target member beside its six'),
        @({ param($v) $v.target.installation_id = 'ffffffffffffffff' }, 'another installation'),
        @({ param($v) $v.target.scope_id = 'scope-2'; $v.report.scope_id = 'scope-2' }, 'another scope'),
        @({ param($v) $v.target.lineage = 'fedcba9876543210'; $v.report.lineage = 'fedcba9876543210' }, 'another lineage'),
        @({ param($v) $v.target.authority_store_id = 'azure:a b' }, 'a store ID with a space'),
        @({ param($v) $v.target.authority_store_id = 7 }, 'a store ID that is not text'),
        @({ param($v) $v.target.authority_prefix = '/authority/' }, 'a prefix with a leading slash'),
        @({ param($v) $v.target.authority_prefix = 'authority' }, 'a prefix with no closing slash'),
        @({ param($v) $v.target.authority_prefix = 'a/../' }, 'a prefix with a .. component'),
        @({ param($v) $v.target.authority_prefix = './' }, 'a prefix with a . component'),
        @({ param($v) $v.target.authority_prefix = 'a//' }, 'a prefix with an empty component'),
        @({ param($v) $v.target.authority_prefix = 7 }, 'a prefix that is not text'),
        @({ param($v) $v.target.lifecycle_generation = '2' }, 'lifecycle generation 2'),
        @({ param($v) $v.target.lifecycle_generation = 1 }, 'lifecycle generation 1 as a number'),
        @({ param($v) $v.target.lifecycle_generation = @('1') }, 'lifecycle generation 1 in an array'),
        @({ param($v) $v.target = $null }, 'no target'),
        @({ param($v) $v.report.report_id = ('9' * 64) }, 'a report that is not the acknowledgement''s'),
        @({ param($v) $v.report.report_id = @($reportId) }, 'a report ID in an array'),
        @({ param($v) $v.report.epoch = 2 }, 'a report at E=2'),
        @({ param($v) $v.report.epoch = '1' }, 'a report epoch as text'),
        @({ param($v) $v.report.revision = ('9' * 32) }, 'a report revision that is not the acknowledgement''s'),
        @({ param($v) $v.report.revision = @($reportRevision) }, 'a report revision in an array'),
        @({ param($v) $v.report.scope_id = 'scope-2' }, 'a report of another scope'),
        @({ param($v) $v.report.scope_id = @($identity.scopeId) }, 'a report scope in an array'),
        @({ param($v) $v.report.lineage = 'fedcba9876543210' }, 'a report of another lineage'),
        @({ param($v) $v.report.lineage = @($identity.lineage) }, 'a report lineage in an array'),
        # R-AUDIT-F6: exactly the loss report's members, diagnostic-free as the bootstrap's report_from(observed, None, None) writes it.
        @({ param($v) $v.report.Remove('observation') }, 'a report with no observation member, which reads as null'),
        @({ param($v) $v.report.extra = $null }, 'a report member beside the loss report''s twelve'),
        @({ param($v) $v.report.Remove('observation'); $v.report.observed = $null }, 'a report of twelve members with another in place of observation'),
        @({ param($v) $v.report['archive_status,archived'] = $v.report.archived; $v.report.Remove('archive_status'); $v.report.Remove('archived') },
            'one report member ''archive_status,archived'' in place of archive_status and archived'),
        @({ param($v) $v.report.archive_status = [ordered]@{ failures = 0; last_checkpoint_sequence = 3; last_checkpoint_unix_ms = 1; last_error_code = $null; unpublished_commits = $null } },
            'a report that read an archive status'),
        @({ param($v) $v.report.archived_unix_ms = 1 }, 'a report with an archive time'),
        @({ param($v) $v.report.observation = [ordered]@{ observed_unix_ms = 1; sequence = 3 } }, 'a report that observed the writer'),
        @({ param($v) $v.report.loss = [ordered]@{ commits = 0; kind = 'known' } }, 'a known loss'),
        @({ param($v) $v.report.loss.kind = 'Unknown' }, 'an unknown loss in another case'),
        @({ param($v) $v.report.loss.kind = @('unknown') }, 'a loss kind in an array'),
        @({ param($v) $v.report.loss.commits = 0 }, 'an unknown loss with commits'),
        @({ param($v) $v.report.loss = 'unknown' }, 'a loss that is not an object'),
        @({ param($v) $v.report.loss = $null }, 'no loss'),
        @({ param($v) $v.report = $null }, 'no report'),
        @({ param($v) $v.schema = 'vlite.dd009-transfer-report/2' }, 'another schema under the marker'),
        @({ param($v) $v.schema = @('vlite.dd009-transfer-report/1') }, 'the schema in an array'),
        @({ param($v) $v.report.phase = ('servi' + [char]0xE9 + 'g') }, 'a character beyond printable ASCII, where no other rule reads it'),
        @({ param($v) $v.extra = 1 }, 'a member beside the line''s eight'))) {
    Refuses { ConvertFrom-VLiteS8CampaignReport (New-ReportLine $case[0]) $tenant $identity } 'transfer report' $case[1]
}
# S5's refused line (admin/tests/transfer_requests.rs): every member null but its code and schema.
$refusedReport = 'vlite.dd009-transfer-report/1 {"acknowledgement":null,"code":"lifecycle_target_mismatch","profile":null,"report":null,"schema":"vlite.dd009-transfer-report/1","target":null,"tenant":null,"tenant_id":null}'
$longReport = New-ReportLine ([scriptblock]::Create("param(`$v) `$v.target.authority_prefix = '$('a/' * 8000)'"))
foreach ($bad in @($refusedReport, $reportLine.Replace('{"acknowledgement":', '{ "acknowledgement":'), ($reportLine + ' '), $reportLine.Replace('/1 {', '/1  {'),
        $reportLine.Replace('vlite.dd009-transfer-report/1 ', 'vlite.dd009-transfer-report/2 '), $reportLine.Replace('authority/', ('authorit' + [char]0xE9 + '/')),
        $longReport, $null, 7)) {
    Refuses { ConvertFrom-VLiteS8CampaignReport $bad $tenant $identity } 'transfer report' 'a line out of the grammar'
}
Assert ($longReport.Length -gt 16384) 'the long line is over MAX_LINE'

# 17. xfer's TransferRequest: the report's acknowledgement and target, and the plan's four fields, byte for byte as
# Python's json.dumps(sort_keys, compact) writes the same values.
$campaignPlan = [ordered]@{ runId = $runId; tenantId = $tenant; environmentId = $script:VLiteS8EnvironmentId; image = [ordered]@{ reference = $script:Fx.image }
    resources = (Get-VLiteS8PlanResources $runId) }
function Copy-Map($Map) { $copy = [ordered]@{}; foreach ($key in @($Map.Keys)) { $copy[$key] = $Map[$key] }; return $copy }
$requestSha = 'cfcd1c74b015cf4ffb152a190928bce53e764a1e9a310bba7a7eb310b96ce4a2'
$requestBytes = New-VLiteS8CampaignTransferRequest $report $campaignPlan $routeDigest $bootstrapKey
Same "$($requestBytes.Length) $(Get-VLiteS8Sha256 $requestBytes)" "1023 $requestSha" 'xfer''s TransferRequest, byte for byte'
$upper = Copy-Map $campaignPlan; $upper.environmentId = $script:VLiteS8EnvironmentId.ToUpperInvariant()
# R-AUDIT-F4: the plan may name the environment in another case, as ARM compares it, but the product compares the
# request's environment ID exactly (failover_proof.rs check_target), so the request carries the harness's own spelling.
$upperBytes = New-VLiteS8CampaignTransferRequest $report $upper $routeDigest $bootstrapKey
Same ([Convert]::ToBase64String($upperBytes)) ([Convert]::ToBase64String($requestBytes)) 'the qual environment''s ID in another case gives the same request, byte for byte'
foreach ($case in @(
        @({ param($p) $p.tenantId = $tenant.ToUpperInvariant() }, 'an uppercase tenant'),
        @({ param($p) $p.environmentId = $script:VLiteS8EnvironmentId.Replace('qual-env', 'other-env') }, 'another environment'),
        # R-AUDIT-F4: a JSON string, not an array of one that [string] would read as the ID.
        @({ param($p) $p.environmentId = @($script:VLiteS8EnvironmentId) }, 'the qual environment''s ID in an array of one'),
        @({ param($p) $p.environmentId = $null }, 'no environment'),
        @({ param($p) $p.runId = 'xyz' }, 'a run ID out of form'))) {
    $edited = Copy-Map $campaignPlan
    & $case[0] $edited
    Refuses { New-VLiteS8CampaignTransferRequest $report $edited $routeDigest $bootstrapKey } 'transfer request' $case[1]
}
Refuses { New-VLiteS8CampaignTransferRequest $report $campaignPlan $routeDigest.ToUpperInvariant() $bootstrapKey } 'transfer request' 'an uppercase route digest'
Refuses { New-VLiteS8CampaignTransferRequest $report $campaignPlan $routeDigest 'a b' } 'transfer request' 'a key out of form'
Refuses { New-VLiteS8CampaignTransferRequest @{ target = $report.target } $campaignPlan $routeDigest $bootstrapKey } 'transfer request' 'a report without its acknowledgement'
Refuses { New-VLiteS8CampaignTransferRequest @{ acknowledgement = $report.acknowledgement } $campaignPlan $routeDigest $bootstrapKey } 'transfer request' 'a report without its target'

# 18. work's drv-form line (amendment A): its members, their forms, and WorkLine's consistency.
$attemptId = 'worker-' + ('0123456789abcdef' * 2)
function New-WorkValue([string]$Kind = 'routed') {
    $transferValue = [ordered]@{ ended = $false; epoch = 2; journal_recorded = $true; phase_two_operation_id = ('9' * 64); receipt_digest = ('8' * 64); suffix_pending = $null }
    $value = [ordered]@{ attempt = $attemptId; code = 'qualification_missing'; operation_id = $operation; outcome = 'transferred'; schema = 'vlite.dd009-drv-work/1'
        tenant_id = $tenant; transfer = $transferValue }
    if ($Kind -ceq 'ended') { $value.code = $null; $transferValue.ended = $true }
    if ($Kind -ceq 'pending') { $value.code = $null; $transferValue.suffix_pending = 'suffix evidence pending' }
    if ($Kind -ceq 'blocked') { $value.code = 'transfer_refused'; $value.outcome = 'blocked'; $value.transfer = $null }
    if ($Kind -ceq 'unknown') { $value.code = 'transfer_indeterminate'; $value.outcome = 'unknown'; $value.transfer = $null }
    if ($Kind -ceq 'refused') { $value.code = 'drv_request_consumed'; $value.outcome = $null; $value.transfer = $null }
    if ($Kind -ceq 'early') { $value = [ordered]@{ attempt = $null; code = 'drv_request_missing'; operation_id = $null; outcome = $null; schema = 'vlite.dd009-drv-work/1'; tenant_id = $null; transfer = $null } }
    return $value
}
function New-WorkLine([string]$Kind = 'routed', [scriptblock]$Edit = {}) {
    $value = New-WorkValue $Kind
    & $Edit $value
    return ('vlite.dd009-drv-work/1 ' + (ConvertTo-VLiteS8Canonical $value))
}
# S5's line for a refusal before the operation is named (amendment A): its code, every other member null.
$earlyLiteral = 'vlite.dd009-drv-work/1 {"attempt":null,"code":"drv_request_missing","operation_id":null,"outcome":null,"schema":"vlite.dd009-drv-work/1","tenant_id":null,"transfer":null}'
Same (New-WorkLine 'early') $earlyLiteral 'the fixture writes S5''s line byte for byte'
foreach ($kind in @('routed', 'ended', 'pending', 'blocked', 'unknown', 'refused', 'early')) {
    Assert ($null -ne (ConvertFrom-VLiteS8CampaignWork (New-WorkLine $kind))) "a $kind drv-work line reads"
}
foreach ($case in @(
        @('routed', { param($v) $v.operation_id = $null }, 'an attempt without its operation'),
        @('routed', { param($v) $v.attempt = $null }, 'an operation without its attempt'),
        @('refused', { param($v) $v.code = $null }, 'no code and no outcome'),
        @('early', { param($v) $v.code = $null }, 'no code and no operation'),
        @('early', { param($v) $v.outcome = 'blocked' }, 'an outcome before the operation'),
        @('early', { param($v) $v.tenant_id = $tenant }, 'a tenant before the operation'),
        @('ended', { param($v) $v.tenant_id = $null }, 'a success without its tenant'),
        @('blocked', { param($v) $v.transfer = (New-WorkValue).transfer }, 'a transfer for a blocked T'),
        @('routed', { param($v) $v.transfer.extra = 1 }, 'a transfer member beside its six'),
        @('routed', { param($v) $v.transfer.Remove('journal_recorded') }, 'a transfer without journal_recorded'),
        @('routed', { param($v) $v.transfer.ended = 'false' }, 'ended as text'),
        @('routed', { param($v) $v.transfer.journal_recorded = 1 }, 'journal_recorded as a number'),
        @('routed', { param($v) $v.transfer.epoch = 0 }, 'epoch 0'),
        @('routed', { param($v) $v.transfer.epoch = '2' }, 'an epoch as text'),
        @('routed', { param($v) $v.transfer.phase_two_operation_id = ('9' * 32) }, 'a 32-hex phase-two operation'),
        @('routed', { param($v) $v.transfer.receipt_digest = ('A' * 64) }, 'an uppercase receipt digest'),
        @('pending', { param($v) $v.transfer.suffix_pending = 5 }, 'suffix_pending as a number'),
        @('pending', { param($v) $v.transfer.suffix_pending = '' }, 'an empty suffix_pending'),
        @('routed', { param($v) $v.outcome = 'landed' }, 'an outcome outside the three'),
        @('blocked', { param($v) $v.outcome = 'landed' }, 'an outcome outside the three, without T'),
        @('routed', { param($v) $v.code = 'Qualification_missing' }, 'a code out of form'),
        @('routed', { param($v) $v.operation_id = $operation.Substring(1) }, 'a 31-hex operation'),
        @('routed', { param($v) $v.tenant_id = $tenant.Substring(1) }, 'a 31-hex tenant'),
        @('routed', { param($v) $v.attempt = 'worker 1' }, 'an attempt out of form'),
        @('routed', { param($v) $v.schema = 'vlite.dd009-drv-work/2' }, 'another schema under the marker'),
        @('routed', { param($v) $v.extra = 1 }, 'a member beside the seven'))) {
    Assert ($null -eq (ConvertFrom-VLiteS8CampaignWork (New-WorkLine $case[0] $case[1]))) "a drv-work line with $($case[2]) was read"
}
foreach ($bad in @((New-WorkLine).Replace('{"attempt":', '{ "attempt":'), (New-WorkLine).Replace('vlite.dd009-drv-work/1 ', 'vlite.dd009-drv-work/2 '), $null)) {
    Assert ($null -eq (ConvertFrom-VLiteS8CampaignWork $bad)) 'a drv-work line out of the grammar was read'
}

# 19. One work or suffix run, from its execution's status and its line.
$workMarker = 'vlite.dd009-drv-work/1'
function New-Found([string]$Marker, $Line) { $lines = [ordered]@{}; $lines[$Marker] = $Line; return @{ status = 'Found'; lines = $lines; query = 'q'; response = 'r' } }
function Get-Work([string]$Status, $Read) { return (Get-VLiteS8CampaignWorkOutcome @{ status = $Status } $Read $operation $tenant) }
function Same-Work($Outcome, [string]$Expected, [string]$Label) { Same "$($Outcome.outcome) [$($Outcome.code)]: $($Outcome.reason)" $Expected $Label }
Same-Work (Get-Work 'Failed' (New-Found $workMarker (New-WorkLine))) 'landed [qualification_missing]: T landed' 'production''s routed T: exit 1, and T landed'
Same-Work (Get-Work 'Succeeded' (New-Found $workMarker (New-WorkLine 'ended'))) 'landed []: T landed' 'a T that ended'
Same-Work (Get-Work 'Failed' (New-Found $workMarker (New-WorkLine 'blocked'))) 'blocked [transfer_refused]: T was not dispatched and cannot be' 'a blocked T'
Same-Work (Get-Work 'Failed' (New-Found $workMarker (New-WorkLine 'unknown'))) 'unknown [transfer_indeterminate]: T may have been dispatched' 'an unknown T'
Same-Work (Get-Work 'Failed' (New-Found $workMarker $earlyLiteral)) 'refused [drv_request_missing]: refused drv_request_missing' 'a refusal before the operation'
Same-Work (Get-Work 'Failed' (New-Found $workMarker (New-WorkLine 'refused'))) 'refused [drv_request_consumed]: refused drv_request_consumed' 'a refusal of the operation before T'
Same-Work (Get-Work 'Stopped' (New-Found $workMarker (New-WorkLine))) 'unknown []: its execution has no terminal status' 'a Stopped run'
Same-Work (Get-Work 'Failed' @{ status = 'Pending'; lines = [ordered]@{} }) 'unknown []: no drv-work line came within the log bound' 'no line'
Same-Work (Get-Work 'Failed' $null) 'unknown []: no drv-work line came within the log bound' 'no read'
Same-Work (Get-Work 'Failed' (New-Found $workMarker 'vlite.dd009-drv-work/1 {}')) 'unreadable []: its drv-work line is unreadable' 'an unreadable line'
$two = New-Found $workMarker (New-WorkLine); $two.lines['vlite.other/1'] = 'vlite.other/1 {}'
Same-Work (Get-Work 'Failed' $two) 'unreadable []: its drv-work line is unreadable' 'a read with another marker''s line'
Same-Work (Get-Work 'Succeeded' (New-Found $workMarker (New-WorkLine))) 'unreadable [qualification_missing]: its drv-work line contradicts its exit status' 'exit 0 with a code'
Same-Work (Get-Work 'Failed' (New-Found $workMarker (New-WorkLine 'ended'))) 'unreadable []: its drv-work line contradicts its exit status' 'exit 1 without a code'
Same-Work (Get-Work 'Failed' (New-Found $workMarker (New-WorkLine 'routed' { param($v) $v.operation_id = ('7' * 32) }))) 'unreadable [qualification_missing]: its drv-work line names another operation or tenant' 'another operation'
Same-Work (Get-Work 'Failed' (New-Found $workMarker (New-WorkLine 'routed' { param($v) $v.tenant_id = ('7' * 32) }))) 'unreadable [qualification_missing]: its drv-work line names another operation or tenant' 'another tenant'
Same-Work (Get-Work 'Failed' (New-Found $workMarker (New-WorkLine 'routed' { param($v) $v.transfer = $null }))) 'unreadable [qualification_missing]: its drv-work line says transferred without T' 'transferred without T'
# Section J: T landed only once this operation's journal records it; a refused record after T leaves the transfer reserved.
$unrecordedLine = New-WorkLine 'routed' { param($v) $v.code = 'cloud_store_unavailable'; $v.transfer.journal_recorded = $false }
Same-Work (Get-Work 'Failed' (New-Found $workMarker $unrecordedLine)) 'unrecorded [cloud_store_unavailable]: T landed, but this operation''s journal does not record it' 'T landed but unrecorded'
Same-Work (Get-Work 'Succeeded' (New-Found $workMarker (New-WorkLine 'pending' { param($v) $v.transfer.journal_recorded = $false }))) 'unrecorded []: T landed, but this operation''s journal does not record it' 'a suffix run over an unrecorded T'

# 20. AD-C8: a Failed xfer's or stage's refusal, its one {"error"} line in that execution's rows, polled to its bound.
$xferJob = "vha-s8-$runId-drv-xfer-0"
$xferExecution = "$xferJob-k3m9p"
Same (Get-VLiteS8CampaignStepRefusalQuery $xferJob $xferExecution) ("ContainerAppConsoleLogs | where _ResourceId =~ '$($script:VLiteS8EnvironmentId)'" +
    " | where JobName == '$xferJob' | where ContainerGroupName startswith_cs '$xferExecution-' | where Log startswith_cs '{""error"":'" +
    ' | project TimeGenerated, JobName, ContainerGroupName, Log, _ResourceId, IngestedTime = ingestion_time() | order by TimeGenerated asc, ContainerGroupName asc, Log asc') 'the refusal line''s query'
Refuses { Get-VLiteS8CampaignStepRefusalQuery $xferJob 'vha-s8-other-k3m9p' } 'step query' 'an execution of another job'
Refuses { Get-VLiteS8CampaignStepRefusalQuery "vha'x" "vha'x-k3m9p" } 'step query' 'a job out of its grammar'
function New-StepRow([string]$Log, [string]$Job = $xferJob, [string]$Group = "$xferExecution-x1y2z", [string]$Environment = $script:VLiteS8EnvironmentId) {
    return @{ TimeGenerated = '2026-12-05T11:01:00Z'; JobName = $Job; ContainerGroupName = $Group; Log = $Log; _ResourceId = $Environment }
}
function Get-StepRefusal([object[]]$Rows) { $found = ConvertFrom-VLiteS8CampaignStepRefusal $Rows $xferJob $xferExecution; return "$($found.status) [$($found.code)]" }
$errorLine = '{"error":"lifecycle_target_mismatch: the authority record is another target''s"}'
Same (Get-StepRefusal @((New-StepRow 'usage: tenant-deployment'), (New-StepRow $errorLine))) 'Found [lifecycle_target_mismatch]' 'the refusal line, among other lines'
Same (Get-StepRefusal @((New-StepRow ($errorLine + "`r`n")))) 'Found [lifecycle_target_mismatch]' 'a refusal line with its line ending'
Same (Get-StepRefusal @((New-StepRow $errorLine $xferJob "$xferExecution-x1y2z" $script:VLiteS8EnvironmentId.ToUpperInvariant()))) 'Found [lifecycle_target_mismatch]' 'the environment ID in another case'
Same (Get-StepRefusal @()) 'None []' 'no rows yet'
Same (Get-StepRefusal @((New-StepRow '{"x":1}'))) 'None []' 'no refusal line yet'
Same (Get-StepRefusal @((New-StepRow $errorLine), (New-StepRow '{"error":"admin_dir_busy: busy"}'))) 'Unreadable []' 'two refusal lines'
foreach ($bad in @('{"error":"no code here"}', '{"error":7}', '{"error":["admin_dir_busy: x"]}', '{"error":"x: y","extra":1}', '{"error":"lifecycle_target_mismatch: x"', '{"error":"Bad_Code: x"}')) {
    Same (Get-StepRefusal @((New-StepRow $bad))) 'Unreadable []' "the refusal line $bad"
}
foreach ($bad in @((New-StepRow $errorLine "vha-s8-$runId-drv-work-0"), (New-StepRow $errorLine $xferJob "$xferJob-other1-x1y2z"), (New-StepRow $errorLine $xferJob "$xferExecution-"),
        (New-StepRow $errorLine $xferJob "$xferExecution-x1y2z" '/subscriptions/x/other'), @{ Log = $errorLine }, 'row')) {
    Refuses { ConvertFrom-VLiteS8CampaignStepRefusal @(,$bad) $xferJob $xferExecution } 'step row' 'a row of another job, execution or environment'
}
$timed = New-StepRow $errorLine
$timed.TimeGenerated = [DateTime]::new(2026, 12, 5, 11, 1, 0, [DateTimeKind]::Utc)
Refuses { ConvertFrom-VLiteS8CampaignStepRefusal @(,$timed) $xferJob $xferExecution } 'step row' 'a row whose time is not text'
$named = [Collections.Specialized.NameValueCollection]::new()
foreach ($key in @((New-StepRow $errorLine).Keys)) { $named[$key] = (New-StepRow $errorLine)[$key] }
Refuses { ConvertFrom-VLiteS8CampaignStepRefusal @(,$named) $xferJob $xferExecution } 'step row' 'a row that is not a map, though it indexes by name'
foreach ($code in @('admin_dir_busy', 'drv_request_missing', 'drv_request_unavailable', 'cloud_store_unavailable', 'transfer_indeterminate')) {
    Assert (Test-VLiteS8CampaignIndeterminate $code) "$code says nothing about the product"
}
foreach ($code in @('drv_request_consumed', 'lifecycle_target_mismatch', 'operation_request_conflict', 'unavailable', 'transfer_unavailable_x', 'drv_request_invalid')) {
    Assert (-not (Test-VLiteS8CampaignIndeterminate $code)) "$code is the product's refusal"
}
function Same-Verdict($Verdict, [string]$Expected, [string]$Label) { Same "$($Verdict.retry) $($Verdict.status): $($Verdict.reason)" $Expected $Label }
Same-Verdict (Get-VLiteS8CampaignRefusalVerdict 'xfer' @{ status = 'Found'; code = 'lifecycle_target_mismatch' }) 'False FAIL: xfer refused lifecycle_target_mismatch' 'a definitive refusal'
Same-Verdict (Get-VLiteS8CampaignRefusalVerdict 'xfer' @{ status = 'Found'; code = 'admin_dir_busy' }) 'True INCOMPLETE: xfer refused admin_dir_busy, which says nothing about the product' 'a retry-later refusal'
Same-Verdict (Get-VLiteS8CampaignRefusalVerdict 'stage' @{ status = 'None'; code = $null }) 'False INCOMPLETE: stage failed with no refusal line' 'no refusal line'
Same-Verdict (Get-VLiteS8CampaignRefusalVerdict 'stage' @{ status = 'Unreadable'; code = $null }) 'False INCOMPLETE: stage failed with an unreadable refusal line' 'an unreadable refusal line'
$stepResult = [ordered]@{ step = 'xfer'; n = 0; job = "$($script:VLiteS8Root)/providers/Microsoft.App/jobs/$xferJob"; execution = $xferExecution; status = 'Failed' }
New-ConsoleWorld @(@(), @((New-StepRow $errorLine)))
$found = Read-VLiteS8CampaignStepRefusal $consoleSeams $stepResult '2026-12-05T11:00:00Z'
Same "$($found.status) $($found.code) $($script:World.calls.Count) $($script:World.sleeps -join ',') $($found.evidence -join ',')" 'Found lifecycle_target_mismatch 2 30 read-1,read-2' 'polled every 30 seconds until the refusal line'
$call = $script:World.calls[0]
Same (Get-Keys $call) 'execution,job,notBeforeUtc,query' 'ReadConsole''s job request'
Same "$($call.job) $($call.execution) $(Get-VLiteS8CampaignTimeText $call.notBeforeUtc)" "$xferJob $xferExecution 2026-12-05T11:00:00.0000000Z" 'the step''s job and execution, from its start'
Same $call.query (Get-VLiteS8CampaignStepRefusalQuery $xferJob $xferExecution) 'the refusal line''s query'
New-ConsoleWorld @(,@())
$found = Read-VLiteS8CampaignStepRefusal $consoleSeams $stepResult '2026-12-05T11:00:00Z'
Same "$($found.status) $($script:World.calls.Count) $(($script:World.sleeps | Measure-Object -Sum).Sum)" 'None 31 900' 'no refusal line: at most 900 seconds'
foreach ($bad in @($null, @{ rows = 'x' }, @{ evidence = @() })) {
    $script:World.reads = @(,$bad)
    $badSeams = @{ Clock = $consoleSeams.Clock; Sleep = $consoleSeams.Sleep; ReadConsole = { param($Request) return $script:World.reads[0] } }
    Refuses { Read-VLiteS8CampaignStepRefusal $badSeams $stepResult '2026-12-05T11:00:00Z' } 'console read' 'a malformed console read'
}

# 21. AD-C3 with R-C3: w0's readiness every 2 seconds, until a ready sample 2U after the first, at most 900 seconds.
$notReadyRead = New-ReplicaRead @(,@($script:Fx.w0Rep1, 'c1', $false))
$readyRead = New-ReplicaRead @(,@($script:Fx.w0Rep1, 'c1', $true))
function New-ReadyWorld([int]$NotReady, [string]$Unreadable = '') {
    $script:World = @{ clock = [DateTimeOffset]::new(2026, 12, 5, 11, 2, 0, [TimeSpan]::Zero); samples = 0; notReady = $NotReady; unreadable = $Unreadable
        sleeps = [Collections.Generic.List[object]]::new(); replicaCalls = [Collections.Generic.List[object]]::new() }
}
$readySeams = @{
    Clock = { $script:World.clock }
    Sleep = { param($Seconds) $script:World.sleeps.Add($Seconds); $script:World.clock = $script:World.clock.AddSeconds($Seconds) }
    ArmGet = { param($Request)
        if ($script:World.unreadable -ceq 'revisions') { return @{ status = 500; bytes = [byte[]]@() } }
        if ($script:World.unreadable -ceq 'two') {
            return (New-RevisionRead $script:Fx.w0App @(@($script:Fx.w0Rev, $true, $script:Fx.image), @("$($script:Fx.w0App)--x9y8z7", $true, $script:Fx.image)))
        }
        return (New-RevisionRead $script:Fx.w0App @(,@($script:Fx.w0Rev, $true, $script:Fx.image)))
    }
    ReadReplicas = { param($Request)
        $script:World.replicaCalls.Add($Request)
        $script:World.samples++
        if ($script:World.unreadable -ceq 'replicas') { return @{ status = 500; bytes = [byte[]]@() } }
        if ($script:World.samples -gt $script:World.notReady) { return $readyRead }
        return $notReadyRead
    }
}
New-ReadyWorld 30
$readiness = Invoke-VLiteS8CampaignReadiness @{ plan = $campaignPlan } $readySeams
Same "$($readiness.revision) $($readiness.samples.Count) $(@($readiness.samples | Where-Object { $_.ready }).Count) $(($script:World.sleeps | Measure-Object -Sum).Sum)" "$($script:Fx.w0Rev) 36 6 70" 'sampled until a ready sample 2U after the first ready one'
Same "$(Get-VLiteS8CampaignTimeText $readiness.samples[0].requestUtc) $(Get-VLiteS8CampaignTimeText $readiness.samples[35].responseUtc)" '2026-12-05T11:02:00.0000000Z 2026-12-05T11:03:10.0000000Z' 'each sample''s request and response times (R-C3)'
Same "$($readiness.workEnded) $(Get-Keys $readiness)" '2026-12-05T11:02:00.0000000Z evidence,reason,revision,samples,workEnded' 'sampling begins as work''s RequestStep returns: its end as the campaign saw it (R-C6)'
Same "$(Get-Keys $script:World.replicaCalls[0]) $($script:World.replicaCalls[0].role) $($script:World.replicaCalls[0].revision)" "revision,role w0 $($script:Fx.w0Rev)" 'w0''s one active revision''s replicas'
New-ReadyWorld 30
$readiness = Invoke-VLiteS8CampaignReadiness @{ plan = $campaignPlan } (Add-SeamEvidence $readySeams)
$readyEvidence = @($readiness.evidence)
Same "$($readyEvidence.Count) $($readyEvidence[0]) $($readyEvidence[1]) $($readyEvidence[36])" '37 arm-1 replicas-1 replicas-36' 'readiness lists its revisions read and every sample''s (section 3)'
New-ReadyWorld 0 'revisions'
$readiness = Invoke-VLiteS8CampaignReadiness @{ plan = $campaignPlan } (Add-SeamEvidence $readySeams)
Same ($readiness.evidence -join ',') 'arm-1' 'an unreadable revisions read is still evidence'
New-ReadyWorld 100000
$readiness = Invoke-VLiteS8CampaignReadiness @{ plan = $campaignPlan } $readySeams
Same "$($readiness.samples.Count) $(($script:World.sleeps | Measure-Object -Sum).Sum)" '451 900' 'never ready: every 2 seconds for 900 seconds'
New-ReadyWorld 0 'replicas'
$readiness = Invoke-VLiteS8CampaignReadiness @{ plan = $campaignPlan } $readySeams
Same "$($readiness.samples.Count) $($readiness.samples[0].readable) $($readiness.samples[0].ready)" '451 False False' 'an unreadable sample is neither ready nor not ready'
New-ReadyWorld 0 'revisions'
$readiness = Invoke-VLiteS8CampaignReadiness @{ plan = $campaignPlan } $readySeams
Same "$($readiness.samples.Count) $($script:World.replicaCalls.Count) $($readiness.reason) $($readiness.workEnded)" '0 0 w0''s revision is unreadable or not its one active revision 2026-12-05T11:02:00.0000000Z' 'no revision, no samples, and when sampling began'
New-ReadyWorld 0 'two'
$readiness = Invoke-VLiteS8CampaignReadiness @{ plan = $campaignPlan } $readySeams
Same "$($readiness.samples.Count) $($script:World.replicaCalls.Count) $($readiness.reason)" '0 0 w0''s revision is unreadable or not its one active revision' 'two active revisions, no samples'

# 22. S8-03: T landed at E=2, then one claim at E=2 with its receipt; a claim elsewhere or a second attempt FAILs.
$landedTransfer = [ordered]@{ operationId = $operation; landed = $true; status = 'INCOMPLETE'; reason = ''; epoch = 2; phaseTwo = ('9' * 64); receipt = ('8' * 64)
    suffixState = 'suffix evidence pending' }
$receiptRow = New-Row '2026-12-05T11:02:10Z' $lineReceipt
$pass803 = 'T landed at E=2, and w0 restored the seed''s base and claimed once'
function Get-S803([object[]]$Rows, $Transfer = $landedTransfer) { return (Get-VLiteS8CampaignS803 $Transfer (Get-Lines $Rows)) }
$s803 = Get-S803 @($receiptRow)
Same-Row $s803.row 'PASS' $pass803 'S8-03 passes'
Same "$($s803.receipt.event.nonce) $($s803.row.observations.suffix) $($s803.row.observations.base.epoch) $($s803.row.observations.operationId)" "$('e' * 32) suffix evidence pending 1 $operation" 'the receipt, the suffix''s state, the base and the operation'
$lineReceiptE3 = $lineReceipt.Replace('"claim_epoch":2', '"claim_epoch":3').Replace('"epoch":2,"etag"', '"epoch":3,"etag"')
$lineReceipt2 = $lineReceipt.Replace(('e' * 32), ('1' * 32))
Same-Row (Get-S803 @((New-Row '2026-12-05T11:02:10Z' $lineReceiptE3))).row 'FAIL' 'a claim at another epoch' 'a claim at E=3'
Same-Row (Get-S803 @($receiptRow, (New-Row '2026-12-05T11:02:20Z' $lineReceipt2))).row 'FAIL' 'a second claim at E=2' 'two attempts claimed E=2'
Same-Row (Get-S803 @((New-Row '2026-12-05T11:02:10Z' $lineClaimedQuarantine))).row 'FAIL' 'w0 claimed E=2 without its receipt' 'a claimed quarantine without its receipt'
Same-Row (Get-S803 @($receiptRow, (New-Row '2026-12-05T11:02:30Z' $lineClaimedQuarantine))).row 'PASS' $pass803 'the receipt''s own attempt quarantined after it is still one claim'
Same-Row (Get-S803 @($receiptRow, (New-Row '2026-12-05T11:02:20Z' $lineForeignReceipt))).row 'INCOMPLETE' 'an unreadable witness line' 'an unreadable witness line may hide a claim'
Same-Row (Get-S803 @((New-Row '2026-12-05T11:02:20Z' $lineIntentQuarantine))).row 'INCOMPLETE' 'no receipt at E=2 by the bound' 'a quarantine at stage intent is no claim'
# AD-C8: a quarantine at stage restored may be a landed claim, beside the receipt or alone.
$restored803 = 'a quarantine at stage restored, which may be a landed claim (AD-C8)'
Same-Row (Get-S803 @((New-Row '2026-12-05T11:02:00Z' $lineQuarantine.Replace(('e' * 32), ('1' * 32))), $receiptRow)).row 'INCOMPLETE' $restored803 'another attempt''s restored-stage quarantine before the receipt'
Same-Row (Get-S803 @((New-Row '2026-12-05T11:02:20Z' $lineQuarantine))).row 'INCOMPLETE' $restored803 'a restored-stage quarantine alone'
Same-Row (Get-S803 @($receiptRow, (New-Row '2026-12-05T11:02:20Z' $lineQuarantine), (New-Row '2026-12-05T11:02:30Z' $lineReceipt2))).row 'FAIL' 'a second claim at E=2' 'a second claim outranks it'
Same-Row (Get-S803 @($receiptRow, (New-Row '2026-12-05T11:02:20Z' $lineQuarantine), (New-Row '2026-12-05T11:02:30Z' $lineForeignReceipt))).row 'INCOMPLETE' 'an unreadable witness line' 'an unreadable witness line comes first'
Same-Row (Get-S803 @($receiptRow, (New-Row '2026-12-05T11:02:00Z' $lineIntentQuarantine.Replace(('e' * 32), ('1' * 32))))).row 'PASS' $pass803 'a quarantine at stage intent beside the receipt'
Same (@((Get-S803 @((New-Row '2026-12-05T11:02:20Z' $lineQuarantine))).row.observations.maybeClaims | ForEach-Object { $_.stage }) -join ',') 'restored' 'the restored-stage quarantine is observed'
$s803 = Get-S803 @()
Same-Row $s803.row 'INCOMPLETE' 'no receipt at E=2 by the bound' 'no receipt'
Assert ($null -eq $s803.receipt -and $null -eq (Get-S803 @((New-Row '2026-12-05T11:02:10Z' $lineReceiptE3))).receipt -and
    $null -eq (Get-S803 @($receiptRow, (New-Row '2026-12-05T11:02:20Z' $lineForeignReceipt))).receipt) 'a row that does not pass gives no receipt'
$notLanded = [ordered]@{ operationId = $operation; landed = $false; status = 'FAIL'; reason = 'xfer refused lifecycle_target_mismatch'; epoch = $null; phaseTwo = $null
    receipt = $null; suffixState = 'not run' }
$s803 = Get-S803 @($receiptRow) $notLanded
Same-Row $s803.row 'FAIL' 'xfer refused lifecycle_target_mismatch' 'T did not land: the transfer''s own verdict'
Assert ($null -eq $s803.receipt) 'no receipt without T'
# N2 (the review of d511bed0): S8-03's one claim holds through S8-01's final sweep, the campaign's last console read.
# Another attempt's claim there FAILs the row, whatever it was; a line that may hide one leaves a PASS INCOMPLETE; a FAIL
# keeps its reason. The row records the span it was judged over, the sweep's lines and the sweep's evidence.
function New-SweepRecord([object[]]$Claims, [object[]]$Capped) {
    return [ordered]@{ from = '2026-12-05T11:04:55.0000000Z'; lineCount = 2; lines = @(); evidence = @('console-9')
        s803 = [ordered]@{ from = '2026-12-05T09:00:00.0000000Z'; before = '2026-12-05T11:04:55.0000000Z'; lineCount = 4; claims = $Claims; capped = $Capped } }
}
$sweptLine = [ordered]@{ time = '2026-12-05T11:07:00.0000000Z'; kind = 'witness'; event = 'writer_image_receipt' }
$sweepFail = 'FAIL: the final sweep: another attempt claimed, so w0 did not claim once'
$sweepCapped = 'INCOMPLETE: the final sweep: an unreadable witness line or a quarantine at stage restored, which may hide another claim (AD-C7, AD-C8)'
foreach ($case in @(@('PASS', @(), @(), 'PASS: p'), @('PASS', @($sweptLine), @(), $sweepFail), @('PASS', @(), @($sweptLine), $sweepCapped),
        @('PASS', @($sweptLine), @($sweptLine), $sweepFail), @('INCOMPLETE', @($sweptLine), @(), $sweepFail), @('INCOMPLETE', @(), @($sweptLine), 'INCOMPLETE: p'),
        @('FAIL', @($sweptLine), @(), 'FAIL: p'))) {
    $row = [ordered]@{ status = $case[0]; reason = 'p'; observations = @{ judged = $null; sweep = $null }; evidence = @('query-1') }
    Update-VLiteS8CampaignS803 $row (New-SweepRecord $case[1] $case[2])
    Same "$($row.status): $($row.reason)" $case[3] "a $($case[0]) row, and a sweep with $(@($case[1]).Count) claims and $(@($case[2]).Count) lines that may hide one"
}
Same ("$(Get-Keys $row.observations.judged) $($row.observations.judged.by) $($row.observations.judged.from) $($row.observations.judged.before) | " +
    "$(Get-Keys $row.observations.sweep) $($row.observations.sweep.lineCount) $(@($row.observations.sweep.claims).Count) | $($row.evidence -join ',')") ('before,by,from the final sweep ' +
    '2026-12-05T09:00:00.0000000Z 2026-12-05T11:04:55.0000000Z | capped,claims,lineCount 4 1 | query-1,console-9') 'the span it was judged over, up to S8-01''s first window less U (C2), the sweep''s lines, and the sweep''s evidence after its own'
# C2 (the review of 2fe27f76): each of the sweep's lines is one row's. S8-03 judges [its start, S8-01's first window less
# U), and S8-01 the rest: a line one tick before the cut is S8-03's alone, one exactly at it S8-01's alone. With no window,
# S8-03 judges them all.
$cut = [DateTimeOffset]::new(2026, 12, 5, 11, 4, 55, [TimeSpan]::Zero)
$sweepLines = Get-Lines @((New-Row '2026-12-05T11:04:54.9999999Z' $lineReceipt2), (New-Row '2026-12-05T11:04:55Z' $lineReceiptE3.Replace(('e' * 32), ('2' * 32))),
    (New-Row '2026-12-05T11:06:00Z' $lineQuarantine.Replace(('e' * 32), ('3' * 32))))
$split = Split-VLiteS8CampaignSweep $sweepLines ([DateTimeOffset]::new(2026, 12, 5, 9, 0, 0, [TimeSpan]::Zero)) $cut ('e' * 32)
Same ("$(@($split.s803.lines).Count) $(@($split.s803.claims | ForEach-Object { $_.event.nonce.Substring(0, 1) }) -join ',') $(@($split.s803.capped).Count) | " +
    "$(@($split.s801.lines).Count) $(@($split.s801.claims | ForEach-Object { $_.event.E }) -join ',') $(@($split.s801.capped).Count)") '1 1 0 | 2 3 1' 'a line one tick before the cut is S8-03''s; one at the cut, and after it, S8-01''s'
$split = Split-VLiteS8CampaignSweep $sweepLines ([DateTimeOffset]::new(2026, 12, 5, 9, 0, 0, [TimeSpan]::Zero)) $null ('e' * 32)
Same "$(@($split.s803.lines).Count) $(@($split.s803.claims).Count) $(@($split.s803.capped).Count) $($null -eq $split.s801)" '3 2 1 True' 'with no window, S8-03 judges every line, to the sweep''s end'
# Ruling 6 (the review of 2fe27f76): which of S8-03's FAILs stands, so a stop keeps it. A claim at another epoch or a
# second claim at E=2 does; a claim without its receipt does not, since its receipt line may still arrive (image.rs
# claimed() logs it before the write that can quarantine the attempt at stage claimed).
foreach ($case in @(@(@((New-Row '2026-12-05T11:02:10Z' $lineReceiptE3)), 'FAIL True'), @(@($receiptRow, (New-Row '2026-12-05T11:02:20Z' $lineReceipt2)), 'FAIL True'),
        @(@((New-Row '2026-12-05T11:02:10Z' $lineClaimedQuarantine)), 'FAIL False'), @(@($receiptRow), 'PASS False'), @(@(), 'INCOMPLETE False'))) {
    $judged = Get-S803 $case[0]
    Same "$($judged.row.status) $($judged.stands)" $case[1] "$($judged.row.reason): stands $($case[1])"
}
Same (Get-Keys (Get-S803 @($receiptRow) $notLanded)) 'receipt,row,stands' 'without T, the same members, and nothing stands'

# 23. S8-04 (AD-C3, R-C3): the receipt R, then S3's first head and baseline confirmation C for its attempt at E=2; a
# not-ready sample in [R + U, C - U], none ready before C - U, and a ready one at C + U or later.
$lineHead = $lineAdmission.Replace('0123abcd', ('e' * 8))
$lineConfirmed = $lineAdmissionReason.Replace('0123abcd', ('e' * 8))
$servingRows = @($receiptRow, (New-Row '2026-12-05T11:02:30Z' $lineHead), (New-Row '2026-12-05T11:02:50Z' $lineConfirmed))
function New-Samples([string[]]$Spec) {
    # Each "<seconds after 11:02:00>:<r|n|u>" is a ready, not-ready or unreadable sample, answered at once, and each
    # "<request>-<response>:<r|n|u>" one answered later.
    $base = [DateTimeOffset]::new(2026, 12, 5, 11, 2, 0, [TimeSpan]::Zero)
    return @{ reason = ''; samples = @(foreach ($item in $Spec) {
                $parts = $item.Split(':'); $times = $parts[0].Split('-')
                [ordered]@{ requestUtc = $base.AddSeconds([int]$times[0]); responseUtc = $base.AddSeconds([int]$times[$times.Count - 1])
                    readable = ($parts[1] -cne 'u'); ready = ($parts[1] -ceq 'r'); replicas = @() } }) }
}
function Get-S804([object[]]$Rows, $Readiness) {
    $lines = Get-Lines $Rows
    return (Get-VLiteS8CampaignS804 (Get-VLiteS8CampaignS803 $landedTransfer $lines).receipt $lines $Readiness)
}
$pass804 = 'w0 stayed not ready from its receipt until its baseline was confirmed, then served (R-C3: corroborates S3''s offline latch tests)'
function Get-Dense([int]$From, [int]$To, [int]$ReadyAt) {
    # A sample every 2 seconds from From to To after 11:02:00, ready from ReadyAt on.
    return [string[]]@(for ($at = $From; $at -le $To; $at += 2) { "${at}:" + $(if ($at -ge $ReadyAt) { 'r' } else { 'n' }) })
}
$s804 = Get-S804 $servingRows (New-Samples (Get-Dense 0 60 56))
Same-Row $s804 'PASS' $pass804 'S8-04 passes'
Same "$($s804.observations.firstHead) $($s804.observations.confirmed) $(@($s804.observations.samples).Count) $($s804.observations.samples[30].requestUtc)" '2026-12-05T11:02:30.0000000Z 2026-12-05T11:02:50.0000000Z 31 2026-12-05T11:03:00.0000000Z' 'the latch''s times and every sample'
Assert ($s804.observations.residual.StartsWith('R-C3: ', [StringComparison]::Ordinal) -and $s804.observations.receipt.event -ceq 'writer_image_receipt') 'R-C3 and the receipt are recorded'
# AD-C10's coverage rule (coordinator, 2026-12-06): PASS claims only what was sampled. The readable samples' request times
# start at or before R + U and are at most U apart through C + U; otherwise the row is INCOMPLETE from where coverage
# ends, every sample still recorded. The window starts at the last readable sample at or before R + U, so a gap wholly
# before it is outside the window (S2's reading). Here R + U is 11:02:15, C - U 11:02:45 and C + U 11:02:55.
$uncovered = 'window not covered from 2026-12-05T11:02:'
foreach ($case in @(@((Get-Dense 15 55 55), 'PASS', $pass804, 'covered from exactly R + U, a ready sample at exactly C + U'),
        @((@(@(15, 20, 25, 30, 35, 40, 45, 50) | ForEach-Object { "${_}:n" }) + @('55:r')), 'PASS', $pass804, 'samples exactly U apart'),
        @((@(Get-Dense 15 55 55) + @('70:r')), 'PASS', $pass804, 'a gap after C + U is not judged'),
        @((Get-Dense 15 60 45), 'PASS', $pass804, 'a ready answer at C - U'),
        @((Get-Dense 16 60 56), 'INCOMPLETE', "${uncovered}15.0000000Z", 'the receipt before the first sample: the window from R + U is not covered'),
        @((@('15:n', '21:n') + (Get-Dense 23 60 56)), 'INCOMPLETE', "${uncovered}15.0000000Z", 'a gap larger than U inside the window'),
        @((@('15:n', '17:u', '19:u', '21:n') + (Get-Dense 23 60 56)), 'INCOMPLETE', "${uncovered}15.0000000Z", 'unreadable samples cover nothing'),
        @((Get-Dense 15 53 99), 'INCOMPLETE', "${uncovered}53.0000000Z", 'samples that end before C + U'),
        @(@('0:n', '14:n', '56:r'), 'INCOMPLETE', "${uncovered}15.0000000Z", 'sparse samples: a gap across R + U leaves the window uncovered from R + U'),
        @((@('0:n') + (Get-Dense 14 60 56)), 'PASS', $pass804, 'a gap wholly before R + U is outside the window'),
        @((Get-Dense 15 60 99), 'INCOMPLETE', 'no ready sample after the confirmation', 'never ready, every sample read'),
        @((@(Get-Dense 15 49 99) + @('51:r', '53:r') + (Get-Dense 55 61 99)), 'INCOMPLETE', 'no ready sample after the confirmation', 'ready only inside [C, C + U) is not after the confirmation'),
        @((Get-Dense 14 60 44), 'FAIL', 'w0 answered ready before its baseline was confirmed', 'ready before C - U'),
        @(@('30:n', '44:r', '56:r'), 'FAIL', 'w0 answered ready before its baseline was confirmed', 'an early ready answer FAILs before coverage is judged'))) {
    Same-Row (Get-S804 $servingRows (New-Samples $case[0])) $case[1] $case[2] $case[3]
}
Same (@((Get-S804 $servingRows (New-Samples (Get-Dense 16 60 56))).observations.samples).Count) 23 'every sample is recorded when the window is not covered'
# The coverage rule reads request times (the review of 6559039a, N4): a sample answered late still covers from when it
# was sent. A first sample sent at R + U and answered after it starts the window; samples sent U apart cover it, though an
# answer came more than U after the one before; and the last sample sent before C + U ends the coverage there, though it
# was answered after C + U.
foreach ($case in @(@(@('15-17:n', '20:n', '25:n', '30:n', '35:n', '40:n', '45:n', '50:n', '55:r'), 'PASS', $pass804, 'a first sample sent at R + U and answered after it starts the window'),
        @(@('15:n', '20-24:n', '25:n', '30:n', '35:n', '40:n', '45:n', '50:n', '55:r'), 'PASS', $pass804, 'samples sent U apart cover the window, though one answer came more than U after the one before'),
        @(@('15:n', '20:n', '25:n', '30:n', '35:n', '40:n', '45:n', '50:n', '53-56:r'), 'INCOMPLETE', "${uncovered}53.0000000Z", 'a last sample sent before C + U ends the coverage there, though answered after it'))) {
    Same-Row (Get-S804 $servingRows (New-Samples $case[0])) $case[1] $case[2] $case[3]
}
# B5 (the review of 6559039a): the coverage bounds hold to the tick. A gap of U plus one tick breaks the chain, and a first
# sample one tick after R + U leaves the window uncovered from R + U.
function New-TickSamples([object[]]$Spec) {
    # Each @(<seconds after 11:02:00>, <ticks more>, <r|n>), answered at once.
    $base = [DateTimeOffset]::new(2026, 12, 5, 11, 2, 0, [TimeSpan]::Zero)
    return @{ reason = ''; samples = @(foreach ($item in $Spec) { $at = $base.AddSeconds([int]$item[0]).AddTicks([long]$item[1])
                [ordered]@{ requestUtc = $at; responseUtc = $at; readable = $true; ready = ($item[2] -ceq 'r'); replicas = @() } }) }
}
$tickMiddle = @(20, 25, 30, 35, 40, 45, 50)
Same-Row (Get-S804 $servingRows (New-TickSamples (@(,@(15, 0, 'n')) + @(foreach ($at in $tickMiddle) { ,@($at, 1, 'n') }) + @(,@(55, 1, 'r'))))) 'INCOMPLETE' "${uncovered}15.0000000Z" 'a gap of U plus one tick inside the window'
Same-Row (Get-S804 $servingRows (New-TickSamples (@(,@(15, 1, 'n')) + @(foreach ($at in $tickMiddle) { ,@($at, 0, 'n') }) + @(,@(55, 0, 'r'))))) 'INCOMPLETE' "${uncovered}15.0000000Z" 'a first sample one tick after R + U'
Same-Row (Get-S804 $servingRows (New-TickSamples (@(,@(15, 0, 'n')) + @(foreach ($at in $tickMiddle) { ,@($at, 0, 'n') }) + @(,@(55, 0, 'r'))))) 'PASS' $pass804 'the same samples, exactly U apart from exactly R + U'
# A confirmation 2U after the receipt makes [R + U, C - U] one instant, 11:02:15, so only a sample there is latch evidence.
$tightRows = @($receiptRow, (New-Row '2026-12-05T11:02:15Z' $lineHead), (New-Row '2026-12-05T11:02:20Z' $lineConfirmed))
foreach ($case in @(@((Get-Dense 11 25 25), 'PASS', $pass804, 'a not-ready sample at exactly R + U = C - U, a ready one at exactly C + U'),
        @(@('11:n', '13:n', '14:n', '16:n', '18:n', '20:n', '22:n', '24:n', '25:r'), 'INCOMPLETE', 'no not-ready sample between the receipt and the confirmation', 'not ready only before R + U and after C - U'),
        @(@('11:n', '13:n', '15:u', '17:n', '19:n', '21:n', '23:n', '25:r'), 'INCOMPLETE', 'no not-ready sample between the receipt and the confirmation', 'an unreadable sample is not latch evidence'))) {
    Same-Row (Get-S804 $tightRows (New-Samples $case[0])) $case[1] $case[2] $case[3]
}
# Each bound compares the side of a sample that proves it (the review of d511bed0, N4). A ready answer FAILs only when it
# came back before C - U; a not-ready one is latch evidence only when sent at or after R + U and answered by C - U; and a
# ready one is after the confirmation only when sent at or after C + U.
Same (@((New-Samples @('26-28:r')).samples | ForEach-Object { "$(Get-VLiteS8CampaignTimeText $_.requestUtc) $(Get-VLiteS8CampaignTimeText $_.responseUtc) $($_.ready)" }) -join '') '2026-12-05T11:02:26.0000000Z 2026-12-05T11:02:28.0000000Z True' 'a sample sent at 26 and answered at 28'
Same-Row (Get-S804 $servingRows (New-Samples (@(Get-Dense 15 41 99) + @('43-46:r') + (Get-Dense 47 61 47)))) 'PASS' $pass804 'a ready sample sent before C - U and answered after it is not an early ready'
# With the confirmation at 11:02:22, R + U is 11:02:15, C - U 11:02:17 and C + U 11:02:27.
$shortRows = @($receiptRow, (New-Row '2026-12-05T11:02:15Z' $lineHead), (New-Row '2026-12-05T11:02:22Z' $lineConfirmed))
foreach ($case in @(@(@('14-16:n', '18:n', '20:n', '22:n', '24:n', '26:n', '27:r'), 'no not-ready sample between the receipt and the confirmation', 'a not-ready sample sent before R + U and answered after it'),
        @(@('14:n', '16-18:n', '19:n', '21:n', '23:n', '25:n', '27:r'), 'no not-ready sample between the receipt and the confirmation', 'a not-ready sample sent by C - U and answered after it'),
        @(@('15:n', '19:n', '23:n', '26-28:r', '28:n'), 'no ready sample after the confirmation', 'a ready sample sent before C + U and answered after it'))) {
    Same-Row (Get-S804 $shortRows (New-Samples $case[0])) 'INCOMPLETE' $case[1] $case[2]
}
$goodSamples = New-Samples @('30:n', '56:r')
$earlyReady = New-Samples @('30:n', '40:r', '56:r')
Same-Row (Get-S804 @($servingRows + @(New-Row '2026-12-05T11:02:40Z' $lineHead.Replace('"epoch":2', '"epoch":3'))) $goodSamples) 'FAIL' 'an S3 event at another epoch or attempt' 'an S3 event at E=3'
Same-Row (Get-S804 @($servingRows + @(New-Row '2026-12-05T11:02:40Z' $lineAdmission)) $goodSamples) 'FAIL' 'an S3 event at another epoch or attempt' 'an S3 event of another attempt'
Same-Row (Get-S804 @($servingRows + @(New-Row '2026-12-05T11:02:40Z' '{"admission_record":"x"}')) $goodSamples) 'INCOMPLETE' 'an unreadable S3 line' 'an unreadable S3 line'
Same-Row (Get-S804 @($servingRows + @(New-Row '2026-12-05T11:02:40Z' '{"admission_record":"x"}')) $earlyReady) 'FAIL' 'w0 answered ready before its baseline was confirmed' 'an early ready answer FAILs before an unreadable line caps the row'
Same-Row (Get-S804 @($servingRows[0], $servingRows[1]) $earlyReady) 'INCOMPLETE' 'no first head or baseline confirmation at E=2 by the bound' 'no confirmation: an early ready answer is not judged'
Same-Row (Get-S804 @($servingRows[0], $servingRows[2]) $goodSamples) 'INCOMPLETE' 'no first head or baseline confirmation at E=2 by the bound' 'no first head'
Same-Row (Get-S804 @($receiptRow, (New-Row '2026-12-05T11:02:50Z' $lineHead), (New-Row '2026-12-05T11:02:30Z' $lineConfirmed)) $goodSamples) 'INCOMPLETE' 'the baseline confirmation precedes its first head' 'a confirmation before its first head'
Same-Row (Get-S804 @($servingRows[1], $servingRows[2]) $goodSamples) 'INCOMPLETE' 'no receipt at E=2 to time the latch from' 'no receipt'
$s804 = Get-S804 $servingRows $null
Same-Row $s804 'INCOMPLETE' "${uncovered}15.0000000Z" 'no readiness at all'
Same $s804.observations.sampling 'no readiness sampled' 'and the row says so'

# 23b. Rows 9 and 10's read: w0's witness lines and its S3 lines since phase 2 began, in S3's two admitted console reads
# each poll, (w0, witness) then (w0, admission), polled every 30 seconds until a receipt at E=2 and its own attempt's
# baseline confirmation are both read, at most 1200 seconds. Each read keeps only its own marker's lines, an unreadable
# one included (coordinator, item 1).
function Test-QueryNames([string]$Query, [string]$Log) {
    # Whether a console query selects this line, as the workspace's startswith_cs does.
    foreach ($marker in @($script:VLiteS8CampaignMarkers.Values)) {
        if ($Log.StartsWith($marker, [StringComparison]::Ordinal) -and $Query.Contains("Log startswith_cs '$marker'")) { return $true }
    }
    return $false
}
function Read-Serving([object[]]$Rows, [switch]$ByQuery, $Holder = $null, $Transfer = $null) {
    # ByQuery answers each query with only the lines it selects; otherwise every read answers every row.
    $script:SW = @{ clock = [DateTimeOffset]::new(2026, 12, 5, 11, 3, 0, [TimeSpan]::Zero); reads = 0; slept = 0; rows = $Rows; byQuery = [bool]$ByQuery
        requests = [Collections.Generic.List[object]]::new(); read = $null }
    $seams = @{ Clock = { $script:SW.clock }; Sleep = { param($Seconds) $script:SW.slept += $Seconds; $script:SW.clock = $script:SW.clock.AddSeconds($Seconds) }
        ReadConsole = { param($Request) $script:SW.reads++; $script:SW.requests.Add($Request)
            $rows = @($script:SW.rows)
            if ($script:SW.byQuery) { $rows = @($rows | Where-Object { Test-QueryNames $Request.query $_.Log }) }
            return @{ rows = $rows; evidence = @("serving-$($script:SW.reads)") } } }
    $extra = @{}
    if ($null -ne $Transfer) { $extra.Transfer = $Transfer }
    $script:SW.read = Read-VLiteS8CampaignServing @{ plan = $campaignPlan; notBeforeUtc = '2026-12-05T09:00:00Z'; identity = $identity } $seams $Holder @extra
    return "$($script:SW.reads) $($script:SW.slept) $(@($script:SW.read.lines).Count) $(@($script:SW.read.evidence).Count)"
}
$witnessQuery = Get-VLiteS8CampaignConsoleQuery $script:Fx.w0App @($script:VLiteS8CampaignMarkers.witness)
$admissionQuery = Get-VLiteS8CampaignConsoleQuery $script:Fx.w0App @($script:VLiteS8CampaignMarkers.admission)
Same (Read-Serving $servingRows) '2 0 3 2' 'the receipt and its confirmation at the first poll, in its two reads'
Same $script:SW.read.through '2026-12-05T11:03:00.0000000Z' 'it ends at the clock after its last poll: the span S8-03 judged (N2)'
Same (@($script:SW.requests | ForEach-Object { "$(Get-Keys $_) $($_.app) $(Get-VLiteS8CampaignTimeText $_.notBeforeUtc)" }) -join '|') (@(1, 2 | ForEach-Object { "app,notBeforeUtc,query $($script:Fx.w0App) 2026-12-05T09:00:00.0000000Z" }) -join '|') 'w0''s console since phase 2 began, in the admitted request form'
Same "$($script:SW.requests[0].query -ceq $witnessQuery) $($script:SW.requests[1].query -ceq $admissionQuery)" 'True True' 'S3''s admitted reads: (w0, witness), then (w0, admission)'
Same (@($script:SW.read.evidence) -join ',') 'serving-1,serving-2' 'both reads'' evidence'
Same (@($script:SW.read.lines | ForEach-Object { "$($_.kind)/$($_.marker)" }) -join ',') 'witness/witness,admission/admission,admission/admission' 'its witness lines, then its S3 lines'
Same (Read-Serving $servingRows -ByQuery) '2 0 3 2' 'a workspace that answers each query with only its lines'
Same (@($script:SW.read.lines | ForEach-Object { "$($_.kind)/$($_.marker)" }) -join ',') 'witness/witness,admission/admission,admission/admission' 'the same lines from it'
Same (Read-Serving @($servingRows + @((New-Row '2026-12-05T11:02:20Z' '{"base":"x"}'), (New-Row '2026-12-05T11:02:25Z' $lineClaimed)))) '2 0 4 2' 'an unreadable witness line is kept, and a refusal line is neither read''s'
Same (@($script:SW.read.lines | ForEach-Object { "$($_.kind)/$($_.marker)" }) -join ',') 'witness/witness,unreadable/witness,admission/admission,admission/admission' 'each read''s lines by their marker, in its log order'
Same (Read-Serving @($receiptRow)) '82 1200 1 82' 'no confirmation: both reads every 30 seconds for 1200 seconds'
Same $script:SW.read.through '2026-12-05T11:23:00.0000000Z' 'its span ends at the bound'
# Ruling 6 (the review of 2fe27f76): with the transfer, the holder keeps S8-03's judgment over the reads so far, each
# marker's latest, so a stop keeps a FAIL that no later line can undo; without it, there is none.
$hold = [ordered]@{ evidence = @() }
$null = Read-Serving @((New-Row '2026-12-05T11:02:10Z' $lineReceiptE3)) -Holder $hold -Transfer $landedTransfer
Same "$($hold.judged.row.status) $($hold.judged.stands): $($hold.judged.row.reason) | $(@($hold.evidence).Count)" 'FAIL True: a claim at another epoch | 82' 'the holder keeps S8-03''s judgment, a FAIL that stands, beside every read''s evidence'
$hold = [ordered]@{ evidence = @() }
$null = Read-Serving $servingRows -Holder $hold -Transfer $landedTransfer
Same "$($hold.judged.row.status) $($hold.judged.stands) $(@($hold.judged.row.observations.claims).Count)" 'PASS False 1' 'the last read''s judgment: its receipt, one claim'
$hold = [ordered]@{ evidence = @() }
$null = Read-Serving $servingRows -Holder $hold
Assert (-not $hold.Contains('judged')) 'without the transfer, the holder keeps no judgment'
Same (Read-Serving @($receiptRow, (New-Row '2026-12-05T11:02:30Z' $lineHead))) '82 1200 2 82' 'a first head is not the confirmation'
Same (Read-Serving @($receiptRow, (New-Row '2026-12-05T11:02:50Z' $lineAdmissionReason))) '82 1200 2 82' 'another attempt''s confirmation'
Same (Read-Serving @((New-Row '2026-12-05T11:02:10Z' $lineReceiptE3), (New-Row '2026-12-05T11:02:50Z' $lineConfirmed))) '82 1200 2 82' 'a receipt at E=3'
Same (Read-Serving @((New-Row '2026-12-05T11:02:30Z' $lineHead), (New-Row '2026-12-05T11:02:50Z' $lineConfirmed)) -ByQuery) '82 1200 2 82' 'a confirmation without its receipt'

# 24. S8-01's sequence (row 11): its four repetitions in order, each behind the gate and joining the row's live list; the
# first that isn't PENDING ends it; then a sweep of w0's lines, a poll later, from the first fault's window on.
$script:Gates = [Collections.Generic.List[string]]::new()
$script:Edit = @{}
$s801Seams = @{} + $faultSeams
# G: the first repetition faults S8-03's serving writer, so the gate's world for it lists that writer's container ready
# before the fault; from repetition 2 on, the default world's pre-fault container is the refused writer's, not ready.
$s801Seams.StepGate = { param($Step) $script:Gates.Add($Step); New-FaultWorld $Step
    if ($Step -ceq 'revision-restart') { $script:World.before = @(,@($script:Fx.w0Rep1, 'c1', $true)) }
    if ($script:Edit.Contains($Step)) { & $script:Edit[$Step] } }
$s801Pending = 'every repetition''s restarted writer refused writer_authority_claimed; the bootstrap stays Pending (33(b), 33(d))'
$live = [Collections.Generic.List[object]]::new()
# The gate builds each repetition's world; one is built first too, so a sequence that skipped the gate would run on, in
# that world, and be caught by the checks below rather than by a missing world.
New-FaultWorld 'revision-restart'
$s801 = Invoke-VLiteS8CampaignS801 $faultContext $s801Seams $live
Same-Row $s801 'PENDING' $s801Pending 'S8-01 ends Pending'
Same ($script:Gates -join ',') 'revision-restart,replica-deletion,emptydir-loss,scale-zero-one' 'each repetition behind its gate, in order'
Same (@($s801.observations.repetitions | ForEach-Object { "$($_.fault)=$($_.status)" }) -join ',') 'revision-restart=PENDING,replica-deletion=PENDING,emptydir-loss=PENDING,scale-zero-one=PENDING' 'every repetition is recorded'
Same "$($live.Count) $(Get-Keys $s801.observations) $($s801.observations.sweep.from) $($s801.observations.sweep.lineCount) $(@($s801.observations.sweep.evidence) -join ',') $($script:World.sleeps)" '4 repetitions,sweep 2026-12-05T09:59:55.0000000Z 1 console-3 4' 'the live list, and the sweep from the first fault''s window, a poll after the last'
$sweepRead = $script:World.consoleCalls[$script:World.consoleCalls.Count - 1]
Same "$(Get-VLiteS8CampaignTimeText $sweepRead.notBeforeUtc) $($s801.observations.sweep.s803.from)" '2026-12-05T09:00:00.0000000Z 2026-12-05T09:00:00.0000000Z' 'the sweep reads w0''s lines from phase 2''s start, and judges S8-03''s from there (N2)'
$script:Gates.Clear()
$script:Edit = @{ 'replica-deletion' = { $script:World.rows = @((New-Row '2026-12-05T10:00:20Z' $lineReceiptOther $script:Fx.w0Rep2)) } }
$s801 = Invoke-VLiteS8CampaignS801 $faultContext $s801Seams
Same-Row $s801 'FAIL' 'replica-deletion: a w0 replica claimed after the fault' 'a FAIL ends the row'
Same "$($script:Gates -join ',') $(@($s801.observations.repetitions).Count)" 'revision-restart,replica-deletion 2' 'no fault after it'
$script:Gates.Clear()
$script:Edit = @{ 'revision-restart' = { $script:World.unreadable = 'replicas-w0' } }
$s801 = Invoke-VLiteS8CampaignS801 $faultContext $s801Seams
Same-Row $s801 'INCOMPLETE' 'revision-restart: w0''s replicas are unreadable before the fault' 'an INCOMPLETE repetition ends the row'
Same "$($script:Gates -join ',') $(@($s801.observations.repetitions).Count) [$($s801.observations.sweep)] $($script:World.consoleCalls.Count)" 'revision-restart 1 [] 0' 'no fault after it either, and no sweep without a fault'
# The sweep: a claim whose line arrives after its repetition closed FAILs the row; a line that may hide one leaves a
# PENDING row INCOMPLETE, never more.
foreach ($case in @(@($lineReceiptOther, 'FAIL', 'the final sweep: a w0 replica claimed during S8-01'),
        @($lineQuarantine, 'INCOMPLETE', 'the final sweep: an unreadable witness line or a quarantine at stage restored, which may hide a claim (AD-C7, AD-C8)'),
        @($lineIntentQuarantine, 'PENDING', $s801Pending))) {
    $script:Gates.Clear()
    $script:Late = $case[0]
    $script:Edit = @{ 'scale-zero-one' = { $script:World.rows = @($script:World.rows) + @(New-Row '2026-12-05T10:00:45Z' $script:Late $script:Fx.w0Rep3) } }
    $s801 = Invoke-VLiteS8CampaignS801 $faultContext $s801Seams
    Same-Row $s801 $case[1] $case[2] "a line arriving after the last window closed: $($case[1])"
    Same (@($s801.observations.repetitions | ForEach-Object { $_.status }) -join ',') 'PENDING,PENDING,PENDING,PENDING' 'its repetitions each closed PENDING'
}
$script:Gates.Clear()
$script:Edit = @{ 'replica-deletion' = { $script:World.statuses = @(409); $script:World.rows = @($script:World.rows) + @(New-Row '2026-12-05T10:00:15Z' $lineReceiptOther $script:Fx.w0Rep3) } }
$s801 = Invoke-VLiteS8CampaignS801 $faultContext $s801Seams
Same-Row $s801 'FAIL' 'the final sweep: a w0 replica claimed during S8-01' 'a claim the sweep reads FAILs an INCOMPLETE row too'
# The sweep reads from the first fault's window, however late the last repetition started.
$script:Gates.Clear()
$script:Edit = @{ 'scale-zero-one' = { $script:World.clock = $script:World.clock.AddMinutes(30)
        $script:World.rows = @((New-Row '2026-12-05T10:30:20Z' $lineClaimed $script:Fx.w0Rep2), (New-Row '2026-12-05T10:00:45Z' $lineReceiptOther $script:Fx.w0Rep3)) } }
$s801 = Invoke-VLiteS8CampaignS801 $faultContext $s801Seams
Same-Row $s801 'FAIL' 'the final sweep: a w0 replica claimed during S8-01' 'a claim before the last repetition''s window, read by the sweep'
Same "$(@($s801.observations.repetitions | ForEach-Object { "$($_.status)@$($_.windowStart.Substring(11, 5))" }) -join ',') $($s801.observations.sweep.from)" 'PENDING@10:00,PENDING@10:00,PENDING@10:00,PENDING@10:30 2026-12-05T09:59:55.0000000Z' 'the last repetition, 30 minutes on, PENDING; the sweep from the first'
$script:Gates.Clear()
$script:Edit = @{ 'replica-deletion' = { $script:World.statuses = @(409); $script:World.rows = @($script:World.rows) + @(New-Row '2026-12-05T10:00:15Z' $lineQuarantine $script:Fx.w0Rep3) } }
$s801 = Invoke-VLiteS8CampaignS801 $faultContext $s801Seams
Same-Row $s801 'INCOMPLETE' 'replica-deletion: the fault was refused with 409' 'a line that may hide a claim keeps an INCOMPLETE row''s reason'
$script:Gates.Clear()
$script:Edit = @{ 'replica-deletion' = { $script:World.rows = @((New-Row '2026-12-05T10:00:20Z' $lineReceiptOther $script:Fx.w0Rep2)) } }
$s801 = Invoke-VLiteS8CampaignS801 $faultContext $s801Seams
Same "$($s801.reason) $(@($s801.observations.sweep.lines | ForEach-Object { $_.event }) -join ',')" 'replica-deletion: a w0 replica claimed after the fault writer_image_receipt' 'a FAIL keeps its own reason; the sweep records the claim'
# A stop inside a repetition (a fault answered without a status, so its outcome is unknown) leaves the live list with every
# repetition so far.
$script:Gates.Clear()
$script:Edit = @{ 'replica-deletion' = { $script:World.statuses = @($null) } }
$live = [Collections.Generic.List[object]]::new()
Same (Get-Failure { Invoke-VLiteS8CampaignS801 $faultContext $s801Seams $live }) 'the replica-deletion fault''s outcome is unknown, so no further fault is sent' 'an unknown fault stops the row'
Same "$(@($live | ForEach-Object { "$($_.fault)=$($_.status)" }) -join ',') $($script:Gates -join ',')" 'revision-restart=PENDING,replica-deletion=INCOMPLETE revision-restart,replica-deletion' 'the live list keeps both repetitions; no fault after it'
$script:Edit = @{}
# G (the live shape probe's R2): the first repetition faults S8-03's serving writer, so w0 must have settled first: a read
# listing at least one replica, each with a container, every one ready. Until then w0's replicas are read again every
# 10 s, at most 600 s from the repetition's start, and the fault waits: a container listed but not ready, or not listed
# yet, may be the serving writer's own, still starting, and would answer ready after the fault though no post-fault writer.
# The later repetitions start where the PENDING one before left w0: its restarted writer refused, so not ready, and no
# writer is left that may answer ready but one that served after that refusal, which still FAILs.
$notSettled = 'w0 had not settled before the fault by the bound: its last read listed a container not ready, or no replica or container'
function Get-PreFaultReads($Repetitions) {
    # Each repetition's reads of w0's replicas before its first fault action, from its evidence, in call order (section 3).
    return (@(foreach ($repetition in @($Repetitions)) {
                $count = 0
                foreach ($ref in @($repetition.evidence)) { if ([string]$ref -like 'fault-*') { break }; if ([string]$ref -like 'replicas-*') { $count++ } }
                $count
            }) -join ',')
}
function Invoke-S801Settle([hashtable]$Edit) {
    # S8-01's sequence over the gate's worlds with Edit's changes, each seam answer carrying its evidence.
    $script:Gates.Clear()
    $script:Edit = $Edit
    $script:SettleLive = [Collections.Generic.List[object]]::new()
    return (Invoke-VLiteS8CampaignS801 $faultContext (Add-SeamEvidence $s801Seams) $script:SettleLive)
}
function Format-Before($Repetition) { return (@($Repetition.before | ForEach-Object { "$($_.name)/$($_.runningState)=$($_.containers[0].containerId)=$($_.containers[0].ready)" }) -join ';') }
$s801 = Invoke-S801Settle @{}
Same "$($s801.status) $(Get-PreFaultReads $script:SettleLive)" 'PENDING 1,1,1,1' 'G: w0 settled at its first read; each later repetition reads its replicas once before its fault, without waiting'
# The coordinator's case: go-1b's live NotRunning replica, its container waiting on its image pull, then the serving
# container started and not ready, then ready. At commit F that first read was the baseline, and the container ready
# after the fault FAILed the row.
$s801 = Invoke-S801Settle @{ 'revision-restart' = {
        $script:World.before = New-LiveReplicaRead @(,(New-LiveReplica $script:Fx.w0Rep1))
        $script:World.beforeAt = @{ 2 = (New-LiveReplicaRead @(,(New-LiveReplica $script:Fx.w0Rep1 'c1' $false))); 3 = (New-LiveReplicaRead @(,(New-LiveReplica $script:Fx.w0Rep1 'c1' $true))) }
        $script:World.after = @(@($script:Fx.w0Rep1, 'c1', $true), @($script:Fx.w0Rep2, 'c2', $false)); $script:World.at = @{ 5 = @(,@($script:Fx.w0Rep2, 'c2', $false)) }
        $script:World.rows = @(New-Row '2026-12-05T10:00:40Z' $lineClaimed $script:Fx.w0Rep2) } }
Same-Row $s801 'PENDING' $s801Pending 'G: w0 settles on its third read before the first fault; its serving container, ready beside the new replica, is no post-fault writer'
$first = $script:SettleLive[0]
Same "$(Get-PreFaultReads $script:SettleLive) | $($first.windowStart) $(@($first.evidence)[0..5] -join ',') | $(Format-Before $first) | $($first.refusal.replica)" (
    "3,1,1,1 | 2026-12-05T10:00:00.0000000Z arm-1,replicas-1,replicas-2,replicas-3,fault-1,replicas-4 | $($script:Fx.w0Rep1)/Running=c1=True | $($script:Fx.w0Rep2)") 'G: each read before the first fault joins its evidence; the window still opens at the repetition''s start; the settled read is its before'
$s801 = Invoke-S801Settle @{ 'revision-restart' = { $script:World.before = New-LiveReplicaRead @(,(New-LiveReplica $script:Fx.w0Rep1)) } }
Same-Row $s801 'INCOMPLETE' "revision-restart: $notSettled" 'G: w0 never settles before the first fault: INCOMPLETE, never a FAIL'
$first = $script:SettleLive[0]
Same ("$($script:Gates -join ',') $(Get-PreFaultReads $script:SettleLive) $($script:World.posts.Count) $($script:World.sleeps) $($script:World.clock.ToString('HH:mm:ss')) [$($s801.observations.sweep)] | " +
    "$($first.status) $(@($first.actions).Count) $(@($first.evidence).Count) $(@($first.evidence)[-1]) | $(Format-Before $first)") (
    "revision-restart 61 0 60 10:10:00 [] | INCOMPLETE 0 62 replicas-61 | $($script:Fx.w0Rep1)/NotRunning==False") 'G: w0''s replicas read every 10 s through 600 s from the repetition''s start; no fault sent, no sweep, and the last read is its before'
# The bound: a read at the repetition's start plus 600 s still counts; there is none after it.
foreach ($case in @(@(61, 'PENDING', '61,1,1,1', 'POST'), @(62, 'INCOMPLETE', '61', ''))) {
    $script:SettleAt = $case[0]
    $s801 = Invoke-S801Settle @{ 'revision-restart' = {
            $script:World.before = New-LiveReplicaRead @(,(New-LiveReplica $script:Fx.w0Rep1))
            $script:World.beforeAt = @{ $script:SettleAt = @(,@($script:Fx.w0Rep1, 'c1', $true)) }
            $script:World.rows = @(New-Row '2026-12-05T10:10:20Z' $lineClaimed $script:Fx.w0Rep2) } }
    $first = $script:SettleLive[0]
    Same "$($s801.status) $(Get-PreFaultReads $script:SettleLive) [$(@($first.actions | ForEach-Object { $_.method }) -join ',')] $($first.windowStart)" (
        "$($case[1]) $($case[2]) [$($case[3])] 2026-12-05T10:00:00.0000000Z") "G: w0 ready first at read $($case[0]), the repetition's start plus $(($case[0] - 1) * 10) s"
}
foreach ($case in @(@('no replica', @()),
        @('a replica without a container', (New-Read ([ordered]@{ value = @([ordered]@{ name = $script:Fx.w0Rep1; properties = [ordered]@{ containers = @()
                            createdTime = '2026-12-05T09:59:50Z'; initContainers = @(); runningState = 'NotRunning'; runningStateDetails = '' } }) }))),
        @('a ready replica beside a NotRunning one', (New-LiveReplicaRead @((New-LiveReplica $script:Fx.w0Rep1 'c1' $true), (New-LiveReplica $script:Fx.w0Rep3)))),
        @('a started container not ready', (New-LiveReplicaRead @(,(New-LiveReplica $script:Fx.w0Rep1 'c1' $false)))))) {
    $script:Unsettled = $case[1]
    $s801 = Invoke-S801Settle @{ 'revision-restart' = { $script:World.before = $script:Unsettled } }
    Same "$($s801.status): $($s801.reason) $(Get-PreFaultReads $script:SettleLive) $($script:World.posts.Count)" "INCOMPLETE: revision-restart: $notSettled 61 0" "G: $($case[0]) before the first fault is not settled"
}
$s801 = Invoke-S801Settle @{ 'revision-restart' = { $script:World.before = New-LiveReplicaRead @(,(New-LiveReplica $script:Fx.w0Rep1)); $script:World.beforeAt = @{ 2 = 'unreadable' } } }
Same "$($s801.status): $($s801.reason) $(Get-PreFaultReads $script:SettleLive) $($script:World.posts.Count)" 'INCOMPLETE: revision-restart: w0''s replicas are unreadable before the fault 2 0' 'G: an unreadable read while w0 settles'
# Every read before the fault lists the replicas that were there before it: one only an earlier read listed is not the
# fault's new replica, so its refusal never closes the window.
$s801 = Invoke-S801Settle @{ 'revision-restart' = {
        $script:World.before = New-LiveReplicaRead @(,(New-LiveReplica $script:Fx.w0Rep1))
        $script:World.beforeAt = @{ 2 = (New-LiveReplicaRead @((New-LiveReplica $script:Fx.w0Rep1 'c1' $false), (New-LiveReplica $script:Fx.w0Rep3))); 3 = @(,@($script:Fx.w0Rep1, 'c1', $true)) }
        $script:World.rows = @((New-Row '2026-12-05T10:00:40Z' $lineClaimed $script:Fx.w0Rep3), (New-Row '2026-12-05T10:01:10Z' $lineClaimed $script:Fx.w0Rep2)) } }
$first = $script:SettleLive[0]
Same "$($s801.status) $($first.status) $($first.refusal.replica) $($first.refusal.time) [$($first.newReplicas -join ',')] $(@($first.before | ForEach-Object { $_.name }) -join ',')" (
    "PENDING PENDING $($script:Fx.w0Rep2) 2026-12-05T10:01:10.0000000Z [$($script:Fx.w0Rep2)] $($script:Fx.w0Rep1)") 'G: a replica only an earlier read before the fault listed is no new replica; its refusal never closes the window'
# From repetition 2 on, a container ready after the fault that wasn't ready before it still FAILs: no writer is left that
# may answer ready but one that served after the refusal before.
$s801 = Invoke-S801Settle @{ 'replica-deletion' = { $script:World.before = @(,@($script:Fx.w0Rep2, 'c5', $false)); $script:World.after = @(,@($script:Fx.w0Rep2, 'c5', $true)) } }
Same "$($s801.status): $($s801.reason) $(Get-PreFaultReads $script:SettleLive)" 'FAIL: replica-deletion: a w0 container answered ready after the fault 1,1' 'G: from repetition 2 on, the refused writer''s container answering ready after the fault FAILs, as before'
$script:Edit = @{}

# 25. The transfer and the campaign through a fake world of the seams: request steps with scripted ends and lines, w0's
# console before and after T, its replicas' readiness, and the gate, D9, the retention and the live packet.
$suffixAttempt = 'worker-' + ('fedcba9876543210' * 2)
$stageBinding = @{ scope = @{ tenant_id = $tenant; operations = @{ prefix = 'control/tenant-operations/' } } }
$stageLine = 'vlite.dd009-c4-stage/1 ' + (ConvertTo-VLiteS8Canonical ([ordered]@{ attempt_id = $suffixAttempt; byte_length = 17
    bytes_base64 = 'eyJyZXNlcnZhdGlvbiI6MX0='; etag = '"0x8DD0000000000002"'; fence = 3; name = 'control/tenant-operations/failover/reservation.json'
    operation_id = $operation; raw_sha256 = 'a1de9716dddfe0b3cc2753f2f568654ef7b44895eca650a2a956fd86969c7142'; schema = 'vlite.dd009-c4-stage/1'; tenant_id = $tenant }))
# G refuses qualification_missing under the draft W1b: after the suffix's marker, before its claim.
$suffixRefused = New-WorkLine 'routed' { param($v) $v.outcome = $null; $v.transfer = $null }
$preT = @((New-Row '2026-12-05T09:10:00Z' $lineMissing), (New-Row '2026-12-05T09:40:00Z' $lineClaimed))
$postT = @((New-Row '2026-12-05T11:02:10Z' $lineReceipt), (New-Row '2026-12-05T11:02:30Z' $lineHead), (New-Row '2026-12-05T11:02:50Z' $lineConfirmed))
$campaignSeams = @{
    Clock = { $script:CW.clock }
    Sleep = { param($Seconds) $script:CW.clock = $script:CW.clock.AddSeconds($Seconds) }
    StepGate = { param($Step)
        $script:CW.gates.Add($Step)
        # A fault's gate is human-paced: gateSeconds, then gateTicks, pass behind it.
        if ([Array]::IndexOf([string[]]$script:VLiteS8CampaignFaults, [string]$Step) -ge 0) {
            $script:CW.phase = $Step; $script:CW.posts = 0; $script:CW.clock = $script:CW.clock.AddSeconds($script:CW.gateSeconds).AddTicks($script:CW.gateTicks)
        }
        if ($script:CW.stopAt -ceq $Step) { throw "the window closed before $Step" }
    }
    D9Step = { if ($script:CW.d9 -is [string]) { throw $script:CW.d9 }; return $script:CW.d9 }
    RequestStep = { param($Step, $Values)
        $w = $script:CW
        $w.calls.Add([ordered]@{ step = $Step; values = $Values })
        $n = 0
        if ($w.used.ContainsKey($Step)) { $n = $w.used[$Step] }
        $w.used[$Step] = $n + 1
        $item = $w.script[$Step][$n]
        if ($null -ne $item.throw) { throw $item.throw }
        $job = "$($script:VLiteS8Root)/providers/Microsoft.App/jobs/vha-s8-$runId-drv-$Step-$n"
        $execution = "vha-s8-$runId-drv-$Step-$n-e$n"
        $w.current = $item
        $w.clock = $w.clock.AddSeconds(60)
        $w.ledger.Add(@{ operationId = "op-$Step-$n"; resourceType = 'Microsoft.App/jobs'; resourceId = $job; executionName = $execution; executionStatus = $item.status })
        $w.executions[$job] = @($execution)
        if ($null -ne $item.result) { return $item.result }
        return [ordered]@{ step = $Step; n = $n; job = $job; operationId = "op-$Step-$n"; request = [ordered]@{ name = "requests/v1/$Step/$n.json" }; execution = $execution
            status = $item.status }
    }
    ReadOutput = { param($Request)
        $script:CW.outputs.Add($Request)
        # F12: the world's readThrow knob on a step's script item makes the harness's read of that run throw.
        if ($null -ne $script:CW.current.readThrow) { throw $script:CW.current.readThrow }
        $count = $script:CW.outputs.Count
        $line = $script:CW.current.line
        $script:CW.refs.Add("query-$count")
        if ($null -eq $line) { return @{ status = 'Pending'; lines = [ordered]@{}; query = "query-$count"; response = $null } }
        $script:CW.refs.Add("response-$count")
        $lines = [ordered]@{}
        $lines[[string]$Request.markers[0]] = $line
        return @{ status = 'Found'; lines = $lines; query = "query-$count"; response = "response-$count" }
    }
    ReadConsole = { param($Request)
        $script:CW.consoles.Add($Request)
        $count = $script:CW.consoles.Count
        if ($Request.Contains('job')) {
            $rows = @()
            # stepForeign answers a row of another job, which the reader refuses.
            $jobName = $Request.job
            if ($script:CW.stepForeign) { $jobName = "vha-s8-$runId-drv-work-9" }
            if ($null -ne $script:CW.current.error) {
                $rows = @(@{ TimeGenerated = '2026-12-05T11:01:00Z'; JobName = $jobName; ContainerGroupName = "$($Request.execution)-x1y2z"
                        Log = '{"error":"' + $script:CW.current.error + ': refused"}'; _ResourceId = $script:VLiteS8EnvironmentId })
            }
            $script:CW.refs.Add("step-console-$count")
            return @{ rows = $rows; evidence = @("step-console-$count") }
        }
        $rows = @($script:CW.pre)
        if ($script:CW.used.ContainsKey('work')) { $rows = @($script:CW.pre) + @($script:CW.post) }
        # S8-01's lines once it began, unless the world holds them back from its next s801Hold reads.
        if ($script:CW.phase -cne '') {
            if ($script:CW.s801Hold -gt 0) { $script:CW.s801Hold-- } else { $rows = @($rows) + @($script:CW.s801Rows) }
        }
        # The workspace answers the lines since the read's notBeforeUtc. The world's consoleRows knob may answer its Nth read
        # otherwise; it is handed the read's request too.
        $since = [long](ConvertTo-VLiteS8CampaignTime $Request.notBeforeUtc).UtcTicks
        if ($script:CW.consoleRows -is [scriptblock]) { $rows = & $script:CW.consoleRows $count $rows $Request }
        $script:CW.refs.Add("console-$count")
        return @{ rows = @(@($rows) | Where-Object { [long](ConvertTo-VLiteS8CampaignTime $_.TimeGenerated).UtcTicks -ge $since }); evidence = @("console-$count") }
    }
    ArmGet = { param($Request)
        if ($Request.kind -ceq 'app') {
            # The world's appEdit knob may change a readback, so it breaks a rule; appTicks pass on the clock per read. Its
            # appAnswers knob may answer a role's read otherwise: a 200 whose body is no JSON object, another status, or no
            # answer (E-N1).
            $script:CW.clock = $script:CW.clock.AddTicks($script:CW.appTicks)
            if ($script:CW.appAnswers -is [Collections.IDictionary] -and $script:CW.appAnswers.Contains($Request.role)) { return $script:CW.appAnswers[$Request.role] }
            $app = New-AppReadback $Request.role
            if ($script:CW.appEdit -is [scriptblock]) { & $script:CW.appEdit $Request.role $app }
            return (New-Read $app)
        }
        if ($Request.kind -ceq 'executions') {
            # Row 14's listing of the request job named, as S3's seam reads it: the GET of its executions, by its ID, with
            # every execution the world started there. The world's listing knob may answer otherwise.
            $entry = @(@($campaignPlan.resources) | Where-Object { $null -ne $_['requestStep'] -and [string]::Equals([string]$_['name'], [string]$Request.job, [StringComparison]::Ordinal) })
            if ($entry.Count -ne 1 -or @($Request.Keys).Count -ne 2) { throw 's8_campaign_seam_refused: executions' }
            $id = [string]$entry[0]['id']
            $script:CW.listings.Add($id)
            $default = New-Read ([ordered]@{ value = @(foreach ($name in @($script:CW.executions[$id] | Where-Object { $null -ne $_ })) {
                            [ordered]@{ name = $name; properties = [ordered]@{ status = 'Succeeded' } } }) })
            if ($script:CW.listing -is [scriptblock]) { return (& $script:CW.listing $id $default) }
            return $default
        }
        if ($Request.role -ceq 'w0') { return (New-RevisionRead $script:Fx.w0App @(,@($script:Fx.w0Rev, $true, $script:Fx.image))) }
        return (New-RevisionRead $script:Fx.gwApp @(,@($script:Fx.gwRev, $true, $script:Fx.image)))
    }
    ReadReplicas = { param($Request)
        # S8-01's phase: w0's replicas are unreadable, so its first repetition is INCOMPLETE and ends the row; or, on
        # demand, one replica before each fault and another after it, and none between a deactivate and its activate.
        if ($script:CW.phase -cne '') {
            if (-not $script:CW.s801Readable) { return @{ status = 500; bytes = [byte[]]@() } }
            if ($Request.role -ceq 'gw') { return (New-ReplicaRead @(,@($script:Fx.gwRep1, 'g1', $true))) }
            # After a deactivate, w0 still lists a replica for the next drain reads.
            if ($script:CW.deactivated) {
                if ($script:CW.drain -gt 0) { $script:CW.drain--; return (New-ReplicaRead @(,@($script:Fx.w0Rep1, 'c1', $false))) }
                return (New-ReplicaRead @())
            }
            if ($script:CW.posts -eq 0) {
                # G: before the first fault, S8-03's serving writer's container, ready, unless the world holds w0
                # unsettled for its next unsettled reads with go-1b's live NotRunning replica; before a later fault, the
                # refused writer's, not ready.
                if ($script:CW.faults -gt 0) { return (New-ReplicaRead @(,@($script:Fx.w0Rep1, 'c1', $false))) }
                $script:CW.beforeReads++
                if ($script:CW.unsettled -gt 0) { $script:CW.unsettled--; return (New-LiveReplicaRead @(,(New-LiveReplica $script:Fx.w0Rep1))) }
                return (New-ReplicaRead @(,@($script:Fx.w0Rep1, 'c1', $true)))
            }
            # G: that container, still listed ready beside the fault's new replica for the next servingAfter reads.
            if ($script:CW.servingAfter -gt 0) { $script:CW.servingAfter--; return (New-ReplicaRead @(@($script:Fx.w0Rep1, 'c1', $true), @($script:Fx.w0Rep2, 'c2', $false))) }
            return (New-ReplicaRead @(,@($script:Fx.w0Rep2, 'c2', $false)))
        }
        $script:CW.samples++
        if ($script:CW.samples -gt $script:CW.notReady) { return $readyRead }
        return $notReadyRead
    }
    Fault = { param($Request)
        if (-not $script:CW.faultable) { throw 's8_campaign_seam_refused: fault' }
        $script:CW.faults++
        if ($script:CW.faultNoStatus) { $script:CW.posts++; return @{ Body = '' } }
        $script:CW.posts++
        $script:CW.deactivated = ([string]$Request.path).Contains('/deactivate?')
        return @{ StatusCode = 202; Body = ''; Headers = @{} }
    }
    CollectLive = { param($Stage)
        $script:CW.live.Add($Stage)
        if ($null -ne $script:CW.liveThrow) { throw $script:CW.liveThrow }
        if ($script:CW.liveBroken) { return @{ Bytes = [byte[]]@() } }
        # Batch 80: a live packet observed at the world's clock, retained with its Ref. The world's liveAges knob makes the
        # Nth one that many seconds old already; its liveTakes knob makes the Nth collection take that long, observed from
        # its start; liveRefWrong gives a Ref that is not the bytes'.
        $count = $script:CW.live.Count
        if ($count -gt 6) { throw 'fixture collector: collected past any bound' }
        $from = $script:CW.clock
        if ($script:CW.liveAges.Count -ge $count) { $from = $from.AddSeconds(-$script:CW.liveAges[$count - 1]) }
        if ($script:CW.liveTakes.Count -ge $count) { $script:CW.clock = $script:CW.clock.AddSeconds($script:CW.liveTakes[$count - 1]) }
        $observed = $from.UtcDateTime.ToString('yyyy-MM-ddTHH:mm:ssZ', [Globalization.CultureInfo]::InvariantCulture)
        $bytes = [byte[]][Text.Encoding]::ASCII.GetBytes('{"invocation_id":"' + ('{0:d32}' -f $count) + '","observed_from":"' + $observed + '","observed_to":"' + $observed +
            '","schema":"vlite.s8-c4-live/1"}')
        $sha = Get-VLiteS8Sha256 $bytes
        $ref = [ordered]@{ name = "objects/$sha"; raw_sha256 = $sha; byte_length = [long]$bytes.Length; media_type = 'application/json'; retention_revision = '"0x8DDC"' }
        if ($script:CW.liveRefWrong) { $ref.raw_sha256 = 'c' * 64 }
        $script:CW.liveRefs.Add($ref)
        return @{ Bytes = $bytes; Ref = $ref }
    }
}
function New-CampaignWorld([hashtable]$Script, [int]$NotReady = 25) {
    # The clock starts 11 s before 11:00:00. Rows 1 and 2's poll ends at once there (c), and D9 begins strictly after c
    # plus 2U (D-N4), at 11:00:00: d9At, so b is 10:59:55, and every later time is as before the wait.
    $script:CW = @{ clock = [DateTimeOffset]::new(2026, 12, 5, 10, 59, 49, [TimeSpan]::Zero); script = $Script; used = @{}; notReady = $NotReady; samples = 0
        calls = [Collections.Generic.List[object]]::new(); outputs = [Collections.Generic.List[object]]::new(); consoles = [Collections.Generic.List[object]]::new()
        gates = [Collections.Generic.List[string]]::new(); published = [Collections.Generic.List[object]]::new(); live = [Collections.Generic.List[object]]::new()
        ledger = [Collections.Generic.List[object]]::new(); executions = @{}; current = $null; phase = ''; stopAt = ''; liveBroken = $false
        d9 = @{ acceptance = @{ name = 'acceptance' } }; pre = $preT; post = $postT; posts = 0; deactivated = $false; s801Readable = $false; faultable = $false; s801Rows = @()
        faultNoStatus = $false; gateSeconds = 0; gateTicks = 0; s801Hold = 0; drain = 0; refs = [Collections.Generic.List[string]]::new(); stepForeign = $false
        listings = [Collections.Generic.List[string]]::new(); listing = $null; consoleRows = $null; appEdit = $null; appTicks = 0; appAnswers = $null
        unsettled = 0; servingAfter = 0; beforeReads = 0; faults = 0; liveThrow = $null; publishFail = 0
        liveAges = @(); liveTakes = @(); liveRefWrong = $false; liveRefs = [Collections.Generic.List[object]]::new() }
    $campaignSeams.Retention = New-VLiteS8C4Retention { param($Name, $Bytes, $MediaType)
        # F12: the world's publishFail knob refuses that publish, counting from 1.
        if ($script:CW.publishFail -eq ($script:CW.published.Count + 1)) { throw "the retention refused publish $($script:CW.publishFail)" }
        $script:CW.published.Add([ordered]@{ name = $Name; bytes = $Bytes; type = $MediaType }); return ('"0x8DD' + $script:CW.published.Count + '"') }
}
$reportBytes = [Text.Encoding]::UTF8.GetBytes($reportLine)
$bindingRef = @{ name = 'objects/' + ('b' * 64); raw_sha256 = ('b' * 64); byte_length = [long]100; media_type = 'application/json'; retention_revision = '"0x8DDB"' }
$foundationRef = @{ name = 'objects/' + ('f' * 64); raw_sha256 = ('f' * 64); byte_length = [long]200; media_type = 'application/json'; retention_revision = '"0x8DDF"' }
function New-CampaignContext {
    return [ordered]@{ plan = $campaignPlan; ledger = $script:CW.ledger; identity = $identity; landed = @('S5 slice E', 'K2b')
        phase2 = [ordered]@{ seed = [ordered]@{ step = 'seed'; status = 'Succeeded'; startTime = '2026-12-05T09:30:00+00:00'; endTime = '2026-12-05T09:32:00+00:00' }
            product = (New-SeedProduct)
            report = @{ output = @{ status = 'Found'; lines = [ordered]@{ 'vlite.dd009-transfer-report/1' = $reportLine } } }
            transferReport = @{ name = "objects/$(Get-VLiteS8Sha256 $reportBytes)"; raw_sha256 = (Get-VLiteS8Sha256 $reportBytes); byte_length = [long]$reportBytes.Length
                media_type = 'text/plain'; retention_revision = '"0x8DDA"' }
            foundation = [ordered]@{ result = 'CANDIDATE'; codes = @(); packet = $foundationRef; digest = ('d' * 64); binding = $stageBinding }
            writerImageCapacity = $capacity }
        notBeforeUtc = '2026-12-05T09:00:00Z'; bindingRef = $bindingRef
        successor = @{ fqdn = "vha-s8-$runId-w0.kindwave-1a2b3c4d.westus2.azurecontainerapps.io"; audience = 'api://vlite-s8-writer' } }
}
$ok = @{ status = 'Succeeded' }
$landedWork = @{ status = 'Failed'; line = (New-WorkLine) }
$staged = @{ status = 'Succeeded'; line = $stageLine }
$happy = @{ xfer = @($ok); work = @($landedWork); stage = @($staged); suffix = @(@{ status = 'Failed'; line = $suffixRefused }) }
function Invoke-Transfer([hashtable]$Script, [int]$NotReady = 0, [scriptblock]$Knob = {}) {
    New-CampaignWorld $Script $NotReady
    & $Knob
    # The transfer alone has no D9 wait before it: it starts at 11:00:00, where the campaign's D9 begins.
    $script:CW.clock = [DateTimeOffset]::new(2026, 12, 5, 11, 0, 0, [TimeSpan]::Zero)
    $script:TransferSteps = [Collections.Generic.List[object]]::new()
    $context = New-CampaignContext
    $state = Assert-VLiteS8CampaignInputs $context $campaignSeams
    return (Invoke-VLiteS8CampaignTransfer $context $campaignSeams $state $script:TransferSteps)
}
function Same-Transfer($Transfer, [string]$Expected, [string]$Label) {
    $trail = @($script:TransferSteps | ForEach-Object { "$($_.step)/$($_.n)=$($_.outcome)" }) -join ','
    Same "$($Transfer.landed) $($Transfer.status): $($Transfer.reason) | $($Transfer.suffixState) | $trail" $Expected $Label
}
$refusedStage = @{ status = 'Failed'; error = 'suffix_headless' }
Same-Transfer (Invoke-Transfer $happy) 'True INCOMPLETE:  | suffix refused qualification_missing | xfer/0=accepted,work/0=landed,stage/0=staged,suffix/0=refused' 'the bootstrap lands; its suffix is refused under the draft W1b'
Same-Transfer (Invoke-Transfer @{ xfer = @(@{ status = 'Failed'; error = 'lifecycle_target_mismatch' }) }) 'False FAIL: xfer refused lifecycle_target_mismatch | not run | xfer/0=refused' 'a definitive xfer refusal ends the transfer'
Same "$($script:TransferSteps[0].code) $($script:TransferSteps[0].evidence -join ',')" 'lifecycle_target_mismatch step-console-1' 'its code and its read are recorded'
Same-Transfer (Invoke-Transfer @{ xfer = @(@{ status = 'Failed'; error = 'admin_dir_busy' }, $ok); work = @($landedWork); stage = @($refusedStage) }) 'True INCOMPLETE:  | stage refused suffix_headless | xfer/0=refused,xfer/1=accepted,work/0=landed,stage/0=refused' 'a retry-later xfer takes its next n'
Assert ([string]::Equals($script:CW.calls[0].values.request.raw_sha256, $script:CW.calls[1].values.request.raw_sha256, [StringComparison]::Ordinal) -and
    [string]::Equals($script:CW.calls[1].values.request.raw_sha256, $requestSha, [StringComparison]::Ordinal)) 'both xfer runs name the one TransferRequest'
Same-Transfer (Invoke-Transfer @{ xfer = @(@{ status = 'Failed'; error = 'drv_request_unavailable' }, @{ status = 'Failed'; error = 'drv_request_unavailable' }) }) 'False INCOMPLETE: xfer refused drv_request_unavailable, which says nothing about the product | not run | xfer/0=refused,xfer/1=refused' 'at most two xfer runs'
Same-Transfer (Invoke-Transfer @{ xfer = @(@{ status = 'Failed' }) }) 'False INCOMPLETE: xfer failed with no refusal line | not run | xfer/0=refused' 'a Failed xfer with no refusal line'
Same-Transfer (Invoke-Transfer @{ xfer = @(@{ status = 'Stopped' }) }) 'False INCOMPLETE: xfer''s execution has no terminal status | not run | xfer/0=unknown' 'a Stopped xfer'
Same-Transfer (Invoke-Transfer @{ xfer = @($ok); work = @(@{ status = 'Failed'; line = (New-WorkLine 'blocked') }) }) 'False FAIL: work: T was not dispatched and cannot be | not run | xfer/0=accepted,work/0=blocked' 'a blocked T FAILs'
Same-Transfer (Invoke-Transfer @{ xfer = @($ok); work = @(@{ status = 'Failed'; line = (New-WorkLine 'unknown') }, $landedWork); stage = @($refusedStage) }) 'False INCOMPLETE: work: T may have been dispatched | not run | xfer/0=accepted,work/0=unknown' 'an unknown T is INCOMPLETE, never retried, though a next n is scripted'
# F13a (coordinator, 2026-12-09; the CI child's audit): a work refusal before T, its line's null outcome, with a code that
# says nothing about the product (an unavailable or indeterminate store as much as a retry-later code) takes the next n, as
# xfer's and stage's do; at most two runs, and INCOMPLETE if both refuse. Only such a refusal: a product refusal, and T
# unrecorded under an unavailable store, take none though a next n is scripted. These and the unknown T before them script
# a next n that must not be taken, so a mutant that retries more dies on their assertions, not on a world's missing run.
$storeRefused = @{ status = 'Failed'; line = $earlyLiteral.Replace('drv_request_missing', 'operation_store_unavailable') }
Same-Transfer (Invoke-Transfer @{ xfer = @($ok); work = @($storeRefused, $landedWork); stage = @($refusedStage) }) 'True INCOMPLETE:  | stage refused suffix_headless | xfer/0=accepted,work/0=refused,work/1=landed,stage/0=refused' 'F13a: an unavailable store before T takes the next n, and T lands'
Same-Transfer (Invoke-Transfer @{ xfer = @($ok); work = @($storeRefused, @{ status = 'Failed'; line = $earlyLiteral.Replace('drv_request_missing', 'cloud_store_unavailable') }) }) 'False INCOMPLETE: work: refused cloud_store_unavailable | not run | xfer/0=accepted,work/0=refused,work/1=refused' 'F13a: an unavailable store twice is INCOMPLETE, after at most two runs'
Same-Transfer (Invoke-Transfer @{ xfer = @($ok); work = @(@{ status = 'Failed'; line = (New-WorkLine 'refused') }, $landedWork); stage = @($refusedStage) }) 'False FAIL: work: refused drv_request_consumed | not run | xfer/0=accepted,work/0=refused' 'F13a: a product refusal before T takes no next n, though one is scripted'
Same-Transfer (Invoke-Transfer @{ xfer = @($ok); work = @(@{ status = 'Failed'; line = $unrecordedLine }, $landedWork); stage = @($refusedStage) }) 'False INCOMPLETE: work: T landed, but this operation''s journal does not record it | not run | xfer/0=accepted,work/0=unrecorded' 'F13a: T unrecorded under an unavailable store takes no next n, though one is scripted'
$transfer = Invoke-Transfer @{ xfer = @($ok); work = @(@{ status = 'Failed'; line = $earlyLiteral }, $landedWork); stage = @($refusedStage) }
Same-Transfer $transfer 'True INCOMPLETE:  | stage refused suffix_headless | xfer/0=accepted,work/0=refused,work/1=landed,stage/0=refused' 'a retry-later work refusal before T takes the next n'
# B1 (the review of 6559039a): each work run's readiness is its own, on its step record, so a retry keeps the first run's
# samples and reads; the transfer's readiness, the one S8-04 judges, is the last run's. Each records when its sampling
# began, as its run's RequestStep returned (R-C6).
$works = @($script:TransferSteps | Where-Object { $_.step -ceq 'work' })
Same "$(@($works | ForEach-Object { "$(@($_.readiness.samples).Count)@$($_.readiness.workEnded)" }) -join ',') $([object]::ReferenceEquals($transfer.readiness, $works[1].readiness))" '6@2026-12-05T11:02:00.0000000Z,6@2026-12-05T11:03:10.0000000Z True' 'each work run keeps its own readiness; the transfer''s is the last run''s'
$transfer = Invoke-Transfer @{ xfer = @($ok); work = @(@{ status = 'Failed'; line = $earlyLiteral }, @{ status = 'Stopped'; line = (New-WorkLine) }) }
$works = @($script:TransferSteps | Where-Object { $_.step -ceq 'work' })
Same-Transfer $transfer 'False INCOMPLETE: work: its execution has no terminal status | not run | xfer/0=accepted,work/0=refused,work/1=unknown' 'a retried work run that never ended'
Same "$(@($works[0].readiness.samples).Count) $($works[1].Contains('readiness')) $($null -eq $transfer.readiness)" '6 False True' 'the first run keeps its readiness; the last, unsampled, leaves the transfer''s empty'
Same-Transfer (Invoke-Transfer @{ xfer = @($ok); work = @(@{ status = 'Failed'; line = (New-WorkLine 'refused') }) }) 'False FAIL: work: refused drv_request_consumed | not run | xfer/0=accepted,work/0=refused' 'a definitive work refusal FAILs'
Same-Transfer (Invoke-Transfer @{ xfer = @($ok); work = @(@{ status = 'Failed'; line = $earlyLiteral }, @{ status = 'Failed'; line = $earlyLiteral }) }) 'False INCOMPLETE: work: refused drv_request_missing | not run | xfer/0=accepted,work/0=refused,work/1=refused' 'at most two work runs'
Same-Transfer (Invoke-Transfer @{ xfer = @($ok); work = @(@{ status = 'Failed'; line = (New-WorkLine 'routed' { param($v) $v.transfer.epoch = 3 }) }); stage = @($refusedStage) }) 'False FAIL: T landed at epoch 3, not 2 | not run | xfer/0=accepted,work/0=landed' 'T must land at E=2, and no stage follows'
# N7 (the review of d511bed0): T at an epoch other than 2 FAILs row 6, whatever journal_recorded says.
Same-Transfer (Invoke-Transfer @{ xfer = @($ok); work = @(@{ status = 'Failed'; line = (New-WorkLine 'routed' { param($v) $v.code = 'cloud_store_unavailable'; $v.transfer.journal_recorded = $false; $v.transfer.epoch = 3 }) }) }) 'False FAIL: T landed at epoch 3, not 2 | not run | xfer/0=accepted,work/0=unrecorded' 'T at epoch 3 FAILs, unrecorded or not'
$transfer = Invoke-Transfer @{ xfer = @($ok); work = @(@{ status = 'Failed'; line = $unrecordedLine }) }
Same-Transfer $transfer 'False INCOMPLETE: work: T landed, but this operation''s journal does not record it | not run | xfer/0=accepted,work/0=unrecorded' 'an unrecorded T: no stage, and no second work'
Same "$($transfer.epoch) $($transfer.phaseTwo) $($transfer.receipt)" "2 $('9' * 64) $('8' * 64)" 'where T stands is still recorded'
Same-Transfer (Invoke-Transfer @{ xfer = @($ok); work = @(@{ status = 'Succeeded'; line = $earlyLiteral }) }) 'False INCOMPLETE: work: its drv-work line contradicts its exit status | not run | xfer/0=accepted,work/0=unreadable' 'an unreadable work line is not retried, whatever its code'
$transfer = Invoke-Transfer @{ xfer = @($ok); work = @(@{ status = 'Stopped'; line = (New-WorkLine) }) }
Same-Transfer $transfer 'False INCOMPLETE: work: its execution has no terminal status | not run | xfer/0=accepted,work/0=unknown' 'a Stopped work run'
Assert ($null -eq $transfer.readiness -and $script:CW.samples -eq 0) 'readiness is sampled only after a run that ended'
Same-Transfer (Invoke-Transfer @{ xfer = @($ok); work = @(@{ status = 'Failed' }) }) 'False INCOMPLETE: work: no drv-work line came within the log bound | not run | xfer/0=accepted,work/0=unknown' 'no drv-work line'
Same-Transfer (Invoke-Transfer @{ xfer = @($ok); work = @($landedWork); stage = @(@{ status = 'Succeeded' }) }) 'True INCOMPLETE:  | stage pending | xfer/0=accepted,work/0=landed,stage/0=pending' 'a stage line that never came'
Same-Transfer (Invoke-Transfer @{ xfer = @($ok); work = @($landedWork); stage = @(@{ status = 'Succeeded'; line = $stageLine.Replace($operation, ('7' * 32)) }) }) 'True INCOMPLETE:  | stage unreadable | xfer/0=accepted,work/0=landed,stage/0=unreadable' 'a stage line for another operation'
Same-Transfer (Invoke-Transfer @{ xfer = @($ok); work = @($landedWork); stage = @(@{ status = 'Failed'; error = 'transfer_indeterminate' }, $staged); suffix = @(@{ status = 'Succeeded'; line = (New-WorkLine 'pending') }) }) 'True INCOMPLETE:  | suffix evidence pending | xfer/0=accepted,work/0=landed,stage/0=refused,stage/1=staged,suffix/0=landed' 'a retried stage, then the suffix''s pending evidence'
Same-Transfer (Invoke-Transfer @{ xfer = @($ok); work = @($landedWork); stage = @(@{ status = 'Stopped' }) }) 'True INCOMPLETE:  | stage unknown | xfer/0=accepted,work/0=landed,stage/0=unknown' 'a Stopped stage'
Same-Transfer (Invoke-Transfer @{ xfer = @($ok); work = @($landedWork); stage = @($staged); suffix = @(@{ status = 'Succeeded'; line = (New-WorkLine 'ended') }) }) 'True INCOMPLETE:  | ended | xfer/0=accepted,work/0=landed,stage/0=staged,suffix/0=landed' 'a suffix that ended'
Same-Transfer (Invoke-Transfer @{ xfer = @($ok); work = @($landedWork); stage = @($staged); suffix = @(@{ status = 'Succeeded'; line = (New-WorkLine 'ended' { param($v) $v.transfer.ended = $false }) }) }) 'True INCOMPLETE:  | suffix landed, not ended | xfer/0=accepted,work/0=landed,stage/0=staged,suffix/0=landed' 'a suffix that neither ended nor waits'
Same-Transfer (Invoke-Transfer @{ xfer = @($ok); work = @($landedWork); stage = @($staged); suffix = @(@{ status = 'Stopped' }) }) 'True INCOMPLETE:  | suffix unknown | xfer/0=accepted,work/0=landed,stage/0=staged,suffix/0=unknown' 'a Stopped suffix'
Same (Get-Failure { Invoke-Transfer @{ xfer = @(@{ status = 'Succeeded'; result = @{ step = 'xfer' } }) } }) 'the xfer step''s result is malformed' 'a malformed step result stops'
foreach ($bad in @([ordered]@{ step = 'work'; n = 0; job = 'j'; execution = 'e'; status = 'Succeeded' }, [ordered]@{ step = 'xfer'; n = 10; job = 'j'; execution = 'e'; status = 'Succeeded' },
        [ordered]@{ step = 'xfer'; n = 0; execution = 'e'; status = 'Succeeded' })) {
    Same (Get-Failure { Invoke-Transfer @{ xfer = @(@{ status = 'Succeeded'; result = $bad }) } }) 'the xfer step''s result is malformed' "the result $(Get-Keys $bad) of $($bad.step)/$($bad.n) stops"
}
Same (Get-Failure { Invoke-Transfer @{ xfer = @(@{ throw = 'request step job x''s start is Unknown (lost)' }) } }) 'request step job x''s start is Unknown (lost)' 'an Unknown start stops'
Same "$($script:TransferSteps.Count) $($script:TransferSteps[0].outcome)" '1 started' 'and its step is recorded as started'
# F12 (coordinator ruling, 2026-12-09): the suffix is only recorded (33(b)) and has never run live, so the harness's own
# failure while preparing it (its route, the route's retention, the live packet's stage, CollectLive or the packet's form),
# or while reading a suffix run that ended (Succeeded or Failed), is contained: "suffix <phase> failed: <message>" becomes
# its state and its step's record, and the campaign goes on to S8-03. Its request step's Unknown start or status, and a
# read of a run with no terminal status, still stop.
function Invoke-Contained([string]$Label, [scriptblock]$Knob, [hashtable]$Script = $happy) {
    $script:Contained = $null
    Same (Get-Failure { $script:Contained = Invoke-Transfer $Script 0 $Knob }) '' "F12: $Label is contained"
    return $script:Contained
}
$beforeSuffix = 'xfer/0=accepted,work/0=landed,stage/0=staged'
Same-Transfer (Invoke-Contained 'a malformed live packet' { $script:CW.liveBroken = $true }) "True INCOMPLETE:  | suffix live failed: the suffix's live C4 packet is malformed | $beforeSuffix,suffix/=failed" 'F12: a malformed live packet, before any suffix request'
Same "$($script:CW.used.ContainsKey('suffix')) $(@($script:CW.live).Count) $($script:TransferSteps[3].reason) $(@($script:TransferSteps[3].evidence).Count)" "False 1 suffix live failed: the suffix's live C4 packet is malformed 0" 'no suffix request starts; the step''s record holds the failure'
Same-Transfer (Invoke-Contained 'CollectLive''s throw' { $script:CW.liveThrow = 's8_c4_refused: live-collect' }) "True INCOMPLETE:  | suffix live failed: s8_c4_refused: live-collect | $beforeSuffix,suffix/=failed" 'F12: CollectLive throws'
Same-Transfer (Invoke-Contained 'the route''s retention' { $script:CW.publishFail = 2 }) "True INCOMPLETE:  | suffix route failed: the retention refused publish 2 | $beforeSuffix,suffix/=failed" 'F12: the route''s retention refuses'
Same-Transfer (Invoke-Contained 'the live stage''s retention' { $script:CW.publishFail = 3 }) "True INCOMPLETE:  | suffix live failed: the retention refused publish 3 | $beforeSuffix,suffix/=failed" 'F12: the live stage''s retention refuses'
Same "$(@($script:CW.live).Count) $($script:CW.used.ContainsKey('suffix'))" '0 False' 'CollectLive is never called with a stage that was not retained'
foreach ($status in @('Succeeded', 'Failed')) {
    $suffixScript = @{ xfer = @($ok); work = @($landedWork); stage = @($staged); suffix = @(@{ status = $status; readThrow = 's8_log_refused: query' }) }
    Same-Transfer (Invoke-Contained "the read of a $status suffix run" {} $suffixScript) "True INCOMPLETE:  | suffix read failed: s8_log_refused: query | $beforeSuffix,suffix/0=failed" "F12: the harness can't read a $status suffix run"
    Same "$($script:TransferSteps[3].status) $($script:TransferSteps[3].reason)" "$status suffix read failed: s8_log_refused: query" 'its step''s record keeps its status and the failure'
}
Same-Transfer (Invoke-Contained 'an unreadable line after Succeeded' {} @{ xfer = @($ok); work = @($landedWork); stage = @($staged); suffix = @(@{ status = 'Succeeded'; line = 'vlite.dd009-drv-work/1 {' }) }) "True INCOMPLETE:  | suffix unreadable | $beforeSuffix,suffix/0=unreadable" 'F12: an unreadable suffix line after Succeeded is recorded, as before F12'
Same (Get-Failure { Invoke-Transfer @{ xfer = @($ok); work = @($landedWork); stage = @($staged); suffix = @(@{ status = 'Stopped'; readThrow = 's8_log_refused: query' }) } }) 's8_log_refused: query' 'F12: a failed read of a suffix run with no terminal status still stops'
Same (Get-Failure { Invoke-Transfer @{ xfer = @($ok); work = @($landedWork); stage = @($staged); suffix = @(@{ throw = 'request step job x''s start is Unknown (lost)' }) } }) 'request step job x''s start is Unknown (lost)' 'F12: the suffix''s Unknown start still stops'
Same "$($script:TransferSteps.Count) $($script:TransferSteps[3].step) $($script:TransferSteps[3].outcome)" '4 suffix started' 'and its step is recorded as started'
# Batch 80 (coordinator ruling 3, 2026-12-09): the suffix's live packet must be within 180 s of its observed_from by the
# campaign's clock, read last before its request step. A stale one is recorded and collected again, at most twice; three
# stale ones are the harness's own failure before dispatch, which F12 contains, naming B's 300 s window. Each collection
# goes on the suffix step's record.
$staleReason = ('3 live C4 packets collected, none within 180 s of its observed_from at its request step; B consumes a live packet only within ' +
    'the product''s 300 s window (no_reader_sources.rs), so none was dispatched')
function Show-Collections($Record) { return (@($Record['collections'] | ForEach-Object { "$($_.age_seconds) $($_.verdict)" }) -join ',') }
Same-Transfer (Invoke-Contained 'two slow collections, then one of 180 s' { $script:CW.liveTakes = @(181, 181, 180) }) "True INCOMPLETE:  | suffix refused qualification_missing | $beforeSuffix,suffix/0=refused" 'batch 80: a stale suffix packet is collected again, and the fresh one is dispatched'
Same "$(@($script:CW.live).Count) $(Show-Collections $script:TransferSteps[3]) | $($script:CW.calls[3].values.c4_live.raw_sha256)" "3 181 stale,181 stale,180 fresh | $($script:CW.liveRefs[2].raw_sha256)" 'batch 80: the suffix''s record keeps each collection, and its request names the fresh packet'
$first = $script:TransferSteps[3]['collections'][0]
Same "$(Get-Keys $first) $($first.c4_packet.raw_sha256)" "age_seconds,c4_packet,checked_at,observed_from,observed_to,verdict $($script:CW.liveRefs[0].raw_sha256)" 'batch 80: a collection''s record names its packet'
Same-Transfer (Invoke-Contained 'a packet 180 s old' { $script:CW.liveAges = @(180) }) "True INCOMPLETE:  | suffix refused qualification_missing | $beforeSuffix,suffix/0=refused" 'batch 80: a suffix packet 180 s old is fresh'
Same "$(@($script:CW.live).Count) $(Show-Collections $script:TransferSteps[3])" '1 180 fresh' 'batch 80: one collection, fresh at 180 s'
Same-Transfer (Invoke-Contained 'three stale packets' { $script:CW.liveAges = @(181, 181, 181) }) "True INCOMPLETE:  | suffix live failed: s8_c4_live_stale: $staleReason | $beforeSuffix,suffix/=failed" 'batch 80: three stale suffix packets are contained'
Same "$($script:CW.used.ContainsKey('suffix')) $(@($script:CW.live).Count) $(Show-Collections $script:TransferSteps[3])" 'False 3 181 stale,181 stale,181 stale' 'batch 80: no suffix request starts, and the failed step keeps its three collections'
Same-Transfer (Invoke-Contained 'a packet whose Ref is not its bytes' { $script:CW.liveRefWrong = $true }) "True INCOMPLETE:  | suffix live failed: the suffix's live C4 packet is malformed | $beforeSuffix,suffix/=failed" 'batch 80: a live packet whose Ref is not its bytes is malformed'

# The campaign end to end.
function Get-CampaignRows($Campaign) { $byRow = @{}; foreach ($row in $Campaign.rows) { $byRow[[string]$row.id] = $row }; return $byRow }
# F12 end to end: CollectLive's throw is contained, the campaign goes on, and S8-03, S8-04 and S8-01 are judged as on the
# happy path; the suffix's Unknown start still stops it.
New-CampaignWorld $happy 25
$script:CW.liveThrow = 's8_c4_refused: live-collect'
$script:F12Result = $null
Same (Get-Failure { $script:F12Result = Invoke-VLiteS8Campaign -Context (New-CampaignContext) -Seams $campaignSeams }) '' 'F12: the campaign goes on past a contained suffix'
$f12Rows = Get-CampaignRows $script:F12Result.campaign
Same "[$($script:F12Result.campaign.stop)] $($f12Rows['S8-03'].status) $($f12Rows['S8-04'].status) $($f12Rows['S8-01'].status): $($f12Rows['S8-01'].reason)" '[] PASS PASS INCOMPLETE: revision-restart: w0''s replicas are unreadable before the fault' 'F12: S8-03, S8-04 and S8-01 are judged'
Same "$($f12Rows['S8-03'].observations.suffix) | $($script:CW.gates -join ',') | $(@($script:F12Result.campaign.steps | ForEach-Object { "$($_.step)=$($_.outcome)" }) -join ',')" ('suffix live failed: s8_c4_refused: live-collect | ' +
    'd9,xfer,work,stage,revision-restart | d9=accepted,xfer=accepted,work=landed,stage=staged,suffix=failed') 'F12: the suffix''s state is recorded, and no suffix request starts'
New-CampaignWorld @{ xfer = @($ok); work = @($landedWork); stage = @($staged); suffix = @(@{ throw = 'request step job x''s start is Unknown (lost)' }) } 25
$f12Stop = [ordered]@{}
Same (Get-Failure { $null = Invoke-VLiteS8Campaign -Context (New-CampaignContext) -Seams $campaignSeams -Result $f12Stop }) 's8_campaign_stopped: transfer: request step job x''s start is Unknown (lost)' 'F12: an Unknown suffix start still stops the campaign'
Same $f12Stop.campaign.stop 's8_campaign_stopped: transfer: request step job x''s start is Unknown (lost)' 'and it is the campaign''s stop'
# Batch 80 end to end: three stale suffix packets are contained, and S8-03, S8-04 and S8-01 are judged as on the happy path.
New-CampaignWorld $happy 25
$script:CW.liveAges = @(181, 181, 181)
$script:B80Result = $null
Same (Get-Failure { $script:B80Result = Invoke-VLiteS8Campaign -Context (New-CampaignContext) -Seams $campaignSeams }) '' 'batch 80: the campaign goes on past three stale suffix packets'
$b80Rows = Get-CampaignRows $script:B80Result.campaign
Same "[$($script:B80Result.campaign.stop)] $($b80Rows['S8-03'].status) $($b80Rows['S8-04'].status) $($b80Rows['S8-01'].status) | $($b80Rows['S8-03'].observations.suffix)" "[] PASS PASS INCOMPLETE | suffix live failed: s8_c4_live_stale: $staleReason" 'batch 80: S8-03, S8-04 and S8-01 are judged, and S8-03 records the suffix''s state'
Same (@($script:B80Result.campaign.steps | ForEach-Object { "$($_.step)=$($_.outcome)" }) -join ',') 'd9=accepted,xfer=accepted,work=landed,stage=staged,suffix=failed' 'batch 80: no suffix request starts'
New-CampaignWorld $happy 25
$campaignContext = New-CampaignContext
$result = Invoke-VLiteS8Campaign -Context $campaignContext -Seams $campaignSeams
$campaign = $result.campaign
$byRow = Get-CampaignRows $campaign
Same "$($campaign.schema) [$($campaign.stop)] $(@($campaign.rows).Count)" "vlite.s8-campaign/1 [] $((Get-VLiteS8Scenarios).Count)" 'the campaign''s result'
Same $campaign.shell "$($PSVersionTable.PSEdition) $($PSVersionTable.PSVersion)" 'the shell whose JSON reader parsed the product''s lines (R-C4)'
Same-Row $byRow['S8-03-authority-missing'] 'PASS' $passMissing 'row 1'
Same-Row $byRow['S8-03-seed-claimed'] 'PASS' $passClaimed 'row 2'
Same-Row $byRow['S8-02'] 'PASS' 'private volume, no key, and a writer start past its capacity checks' 'S8-02'
Same-Row $byRow['S8-03'] 'PASS' $pass803 'S8-03'
Same-Row $byRow['S8-04'] 'PASS' $pass804 'S8-04'
Same-Row $byRow['S8-01'] 'INCOMPLETE' 'revision-restart: w0''s replicas are unreadable before the fault' 'S8-01'
Same-Row $byRow['campaign-driver'] 'PASS' 'every drv start has its one execution and a terminal status' 'campaign-driver'
Same "$($byRow['S8-03'].observations.suffix) | $($byRow['S8-03'].evidence -join ',')" 'suffix refused qualification_missing | query-1,response-1,query-2,response-2,query-3,response-3,console-2,console-3' 'the suffix''s state, and S8-03''s evidence: its steps'' reads, then the serving reads'''
# D-N4 (coordinator, the review of 75c4e78b): D9 begins at d9At, strictly after the poll's last read (c, 10:59:49) plus 2U.
# Rows 1 and 2 judge every line before b, d9At less U, in their poll and in the serving reads' witness read, which they
# list; S8-03 judges from b.
$judgedSeed = $byRow['S8-03-seed-claimed'].observations.judged
Same ("$($campaign.d9At) | $($judgedSeed.by) $($judgedSeed.from) $($judgedSeed.before) | $($byRow['S8-03-authority-missing'].evidence -join ',') $($byRow['S8-03-seed-claimed'].evidence -join ',') | " +
    "$($byRow['S8-03'].observations.judged.from)") ('2026-12-05T11:00:00.0000000Z | the poll and later reads 2026-12-05T09:00:00.0000000Z 2026-12-05T10:59:55.0000000Z | console-1,console-2 console-1,console-2 | ' +
    '2026-12-05T10:59:55.0000000Z') 'd9At, rows 1 and 2''s span before b and their reads, and S8-03''s span from b (D-N4)'
Same "$((Get-Keys $byRow['S8-03-authority-missing'].observations.judged)) $((Get-Keys $byRow['S8-03-authority-missing'].observations))" 'before,by,from claims,events,judged,maybeClaims,recorded,refusals,unreadable' 'rows 1 and 2 record the span they judged'
Same (@($script:CW.consoles[1..2] | ForEach-Object { $_.query }) -join '|') ((Get-VLiteS8CampaignConsoleQuery $script:Fx.w0App @($script:VLiteS8CampaignMarkers.witness)) + '|' +
    (Get-VLiteS8CampaignConsoleQuery $script:Fx.w0App @($script:VLiteS8CampaignMarkers.admission))) 'the serving reads are S3''s (w0, witness) and (w0, admission)'
Same ($script:CW.gates -join ',') 'd9,xfer,work,stage,suffix,revision-restart' 'the gate before each step that starts Azure work'
Same (@($campaign.steps | ForEach-Object { "$($_.step)=$($_.outcome)" }) -join ',') 'd9=accepted,xfer=accepted,work=landed,stage=staged,suffix=refused' 'each step''s outcome'
$xferValues = $script:CW.calls[0].values
Same "$(Get-Keys $xferValues) $(Get-Keys $xferValues.request) $($xferValues.request.name) $($xferValues.request.byte_length)" "request byte_length,media_type,name,raw_sha256,retention_revision objects/$requestSha 1023" 'xfer names the retained TransferRequest'
Same (@($script:CW.calls | ForEach-Object { "$($_.step):$(Get-Keys $_.values)" }) -join ' ') ('xfer:request work:operation_id stage:operation_id ' +
    'suffix:c4_foundation,c4_live,campaign_binding,operation_id,successor_route,suffix_attempt,suffix_fence') 'each step''s values'
Same "$($script:CW.calls[1].values.operation_id) $($script:CW.calls[2].values.operation_id) $($script:CW.calls[3].values.operation_id)" "$operation $operation $operation" 'work, stage and suffix name the operation xfer accepted'
$suffixValues = $script:CW.calls[3].values
Same "$($suffixValues.suffix_attempt) $($suffixValues.suffix_fence) $($suffixValues.campaign_binding.raw_sha256) $($suffixValues.c4_foundation.raw_sha256) $($suffixValues.c4_live.raw_sha256)" "$suffixAttempt 3 $('b' * 64) $('f' * 64) $($script:CW.liveRefs[0].raw_sha256)" 'the stage''s attempt and fence, and the binding and both C4 packets'
$routeBytes = ConvertTo-VLiteS8SuccessorRoute $tenant ('https://' + $campaignContext.successor.fqdn) $campaignContext.successor.audience $identity.lineage 2 $script:Fx.ids.apps['w0']
Same "$($suffixValues.successor_route.raw_sha256) $(@($script:CW.published | ForEach-Object { $_.name }) -join ',')" "$(Get-VLiteS8Sha256 $routeBytes) objects/$requestSha,objects/$(Get-VLiteS8Sha256 $routeBytes),objects/a1de9716dddfe0b3cc2753f2f568654ef7b44895eca650a2a956fd86969c7142" 'the request, the route at T''s epoch and the reservation''s bytes are retained'
Same "$(@($script:CW.live).Count) $($script:CW.live[0].kind) $($script:CW.live[0].operation_id) $($script:CW.live[0].attempt_id) $($script:CW.live[0].fence)" "1 suffix-live $operation $suffixAttempt 3" 'the live packet''s stage is this stage'
$outputCall = $script:CW.outputs[0]
Same "$(Get-Keys $outputCall) $($outputCall.job) $($outputCall.execution) $($outputCall.markers -join ',') $($outputCall.notBeforeUtc.ToString('o'))" "execution,job,markers,notBeforeUtc vha-s8-$runId-drv-work-0 vha-s8-$runId-drv-work-0-e0 vlite.dd009-drv-work/1 2026-12-05T11:01:00.0000000Z" 'work''s line, from its start'
Assert ($outputCall.notBeforeUtc -is [DateTime] -and $outputCall.notBeforeUtc.Kind -eq [DateTimeKind]::Utc) 'as a UTC DateTime, as Read-VLiteS8StepOutput takes it'
Same "$(@($campaign.transfer.readiness.samples).Count) $(Get-VLiteS8CampaignTimeText $campaign.transfer.readiness.samples[0].requestUtc)" '31 2026-12-05T11:02:00.0000000Z' 'readiness sampled from work''s end (AD-C9)'
$observed804 = $byRow['S8-04'].observations
Same "$($observed804.workEnded) $($observed804.receipt.time) $($observed804.confirmed) $($observed804.samples[0].requestUtc)" ('2026-12-05T11:02:00.0000000Z 2026-12-05T11:02:10.0000000Z ' +
    '2026-12-05T11:02:50.0000000Z 2026-12-05T11:02:00.0000000Z') 'S8-04 records work''s end, the receipt and the confirmation, beside its first sample (R-C6)'
Same (@(@($campaign.steps | Where-Object { $_.step -ceq 'work' })[0].evidence) -join ',') 'query-1,response-1' 'work''s read is its evidence'
# Stops: the rows already decided stand, every other with nothing read for it is NOT EXECUTED, and the stop names its place
# (reading 4, refined: coordinator, the readings of 2fe27f76).
foreach ($case in @(@({ $script:CW.script = @{ xfer = @($ok); work = @(@{ throw = 'request step job w''s start is Unknown (lost)' }) } }, 'transfer', 'request step job w''s start is Unknown (lost)'),
        @({ $script:CW.d9 = 's8_d9_step_stopped: exhausted (pending) after 2 d9 attempts, the pool''s bound; the run stops' }, 'd9', 's8_d9_step_stopped: exhausted (pending) after 2 d9 attempts, the pool''s bound; the run stops'),
        @({ $script:CW.d9 = @{ acceptance = $null } }, 'd9', 'D9 returned no acceptance'),
        @({ $script:CW.stopAt = 'xfer' }, 'transfer', 'the window closed before xfer'),
        @({ $script:CW.stopAt = 'revision-restart' }, 'S8-01', 'the window closed before revision-restart'))) {
    New-CampaignWorld $happy 25
    & $case[0]
    $partial = [ordered]@{}
    $message = Get-Failure { Invoke-VLiteS8Campaign -Context (New-CampaignContext) -Seams $campaignSeams -Result $partial }
    Same $message "s8_campaign_stopped: $($case[1]): $($case[2])" "the stop at $($case[1])"
    $byRow = Get-CampaignRows $partial.campaign
    Same "$($partial.campaign.stop) | $($byRow['S8-02'].status) $($byRow['campaign-driver'].status): $($byRow['campaign-driver'].reason)" "$message | PASS NOT EXECUTED: stopped at $($case[1])" 'decided rows stand; a row with nothing read for it is NOT EXECUTED'
}
Same "$($byRow['S8-03'].status) $($byRow['S8-04'].status) $($byRow['S8-01'].status): $($byRow['S8-01'].reason)" 'PASS PASS NOT EXECUTED: stopped at S8-01' 'a stop at S8-01 keeps S8-03 and S8-04'
# S8-01 in the campaign: S8-03's serving attempt's own lines are not a post-fault claim; and a Fault seam's throw stops the
# campaign with its own message, its row keeping every repetition so far (the review of 73b32006; X1).
$pendingRows = @((New-Row '2026-12-05T23:00:00Z' $lineClaimedQuarantine $script:Fx.w0Rep1), (New-Row '2026-12-05T23:00:00Z' $lineClaimed $script:Fx.w0Rep2))
New-CampaignWorld $happy 25
$script:CW.s801Readable = $true; $script:CW.faultable = $true
$script:CW.s801Rows = $pendingRows
$byRow = Get-CampaignRows (Invoke-VLiteS8Campaign -Context (New-CampaignContext) -Seams $campaignSeams).campaign
Same-Row $byRow['S8-01'] 'PENDING' 'every repetition''s restarted writer refused writer_authority_claimed; the bootstrap stays Pending (33(b), 33(d))' 'the serving attempt''s own line is not S8-01''s'
Same "$(@($byRow['S8-01'].observations.repetitions | ForEach-Object { $_.status }) -join ',') $($byRow['S8-01'].observations.sweep.lineCount) $($byRow['campaign-driver'].status)" 'PENDING,PENDING,PENDING,PENDING 2 PASS' 'four repetitions, the sweep, then campaign-driver'
$judged = $byRow['S8-03'].observations.judged
Same "$($byRow['S8-03'].status) | $($judged.by) $($judged.from) $($judged.before) | $($byRow['S8-03'].observations.sweep.lineCount)" 'PASS | the final sweep 2026-12-05T10:59:55.0000000Z 2026-12-05T11:05:06.0000000Z | 3' 'S8-03 is judged through the sweep, from b up to S8-01''s first window less U: the serving attempt''s own lines are not another claim, S8-01''s two are its own, and the two before b are rows 1 and 2''s (N2, C2, D-N4)'
$sweepRead = @($byRow['S8-01'].evidence)[-1]
Same "$($byRow['S8-03-authority-missing'].status) $($byRow['S8-03-seed-claimed'].status) | $($byRow['S8-03-authority-missing'].evidence -join ',') | $($byRow['S8-03-seed-claimed'].evidence -join ',') | $($byRow['S8-03-seed-claimed'].observations.Contains('later'))" (
    "PASS PASS | console-1,console-2,$sweepRead | console-1,console-2,$sweepRead | False") 'rows 1 and 2 judge their lines before b in the serving reads'' witness read and the sweep too, which lower neither, and list both reads (D-N4)'
# G, through the campaign: before S8-01's first fault, w0 reads as go-1b's live NotRunning replica, then settles; its
# serving container, still listed ready beside the fault's new replica, is no post-fault writer. At commit F that first
# read was the baseline, and the container FAILed the row. A w0 that never settles leaves S8-01 INCOMPLETE, with no fault
# sent, and the campaign goes on.
New-CampaignWorld $happy 25
$script:CW.s801Readable = $true; $script:CW.faultable = $true; $script:CW.s801Rows = $pendingRows; $script:CW.unsettled = 1; $script:CW.servingAfter = 1
$byRow = Get-CampaignRows (Invoke-VLiteS8Campaign -Context (New-CampaignContext) -Seams $campaignSeams).campaign
$first = $byRow['S8-01'].observations.repetitions[0]
Same "$($byRow['S8-01'].status) $($script:CW.beforeReads) $(Format-Before $first) $($first.windowStart) $($byRow['campaign-driver'].status)" (
    "PENDING 2 $($script:Fx.w0Rep1)/Running=c1=True 2026-12-05T11:05:11.0000000Z PASS") 'G: w0 settles on its second read before the first fault, and S8-01 stays PENDING'
New-CampaignWorld $happy 25
$script:CW.s801Readable = $true; $script:CW.faultable = $true; $script:CW.s801Rows = $pendingRows; $script:CW.unsettled = 1000
$byRow = Get-CampaignRows (Invoke-VLiteS8Campaign -Context (New-CampaignContext) -Seams $campaignSeams).campaign
Same ("$($byRow['S8-01'].status): $($byRow['S8-01'].reason) | $($script:CW.beforeReads) $($script:CW.posts) $(@($byRow['S8-01'].observations.repetitions).Count) " +
    "[$($byRow['S8-01'].observations.sweep)] | $($byRow['S8-03'].status) $($byRow['campaign-driver'].status)") "INCOMPLETE: revision-restart: $notSettled | 61 0 1 [] | PASS PASS" 'G: w0 never settles before the first fault: S8-01 INCOMPLETE, no fault sent, and the campaign goes on'
# C2 and C5 (the review of 2fe27f76): the cut to the tick. Behind a human-paced gate, S8-01's first window opens at
# 11:10:00, so the sweep's cut is 11:09:55. Another attempt's E=2 receipt one tick before the cut is S8-03's alone (S8-03
# FAIL, S8-01 PENDING), and one exactly at the cut is S8-01's alone (S8-01 FAIL, S8-03 PASS).
foreach ($case in @(@('2026-12-05T11:09:54.9999999Z', 'FAIL', 'PENDING'), @('2026-12-05T11:09:55Z', 'PASS', 'FAIL'))) {
    New-CampaignWorld $happy 25
    $script:CW.s801Readable = $true; $script:CW.faultable = $true; $script:CW.gateSeconds = 300
    $script:CW.s801Rows = @($pendingRows) + @(New-Row $case[0] $lineReceipt2 $script:Fx.w0Rep1)
    $byRow = Get-CampaignRows (Invoke-VLiteS8Campaign -Context (New-CampaignContext) -Seams $campaignSeams).campaign
    Same "$($byRow['S8-03'].status) $($byRow['S8-01'].status) $($byRow['S8-01'].observations.repetitions[0].windowStart) $($byRow['S8-03'].observations.judged.before)" (
        "$($case[1]) $($case[2]) 2026-12-05T11:10:00.0000000Z 2026-12-05T11:09:55.0000000Z") "another attempt's receipt at $($case[0]): S8-03 $($case[1]), S8-01 $($case[2]) (C2)"
}
New-CampaignWorld $happy 25
$script:CW.s801Readable = $true
$partial = [ordered]@{}
$message = Get-Failure { Invoke-VLiteS8Campaign -Context (New-CampaignContext) -Seams $campaignSeams -Result $partial }
Same $message 's8_campaign_stopped: S8-01: s8_campaign_seam_refused: fault' 'a Fault seam''s throw stops the campaign with its own message (X1)'
$byRow = Get-CampaignRows $partial.campaign
Same "$($byRow['S8-01'].status): $($byRow['S8-01'].reason) | $(@($byRow['S8-01'].observations.repetitions | ForEach-Object { "$($_.fault) [$($_.reason)] [$($_.responses -join ',')] $(@($_.actions).Count)" }) -join ';') | $($byRow['campaign-driver'].status)" "INCOMPLETE: $message | revision-restart [] [] 1 | NOT EXECUTED" 'S8-01 ran: INCOMPLETE with the stop, keeping the repetition and its attempted action'
Same ($script:CW.gates -join ',') 'd9,xfer,work,stage,suffix,revision-restart' 'no fault after it'
$judged = $byRow['S8-03'].observations.judged
Same "$($byRow['S8-03'].status) | $($judged.by) $($judged.from) $($judged.through) | [$($byRow['S8-03'].observations.sweep)]" 'PASS | the serving reads 2026-12-05T10:59:55.0000000Z 2026-12-05T11:05:00.0000000Z | []' 'a stop before the sweep: S8-03 records the span its serving reads judged, from b (N2, D-N4)'
# X1 (coordinator, 2026-12-06; S3's F1): the campaign catches no seam's throw. A throwing Fault, ArmGet or ReadReplicas seam
# stops it with the seam's own message, and no seam is called after the throw.
function New-WatchedSeams($Seams, [string]$Throwing = '', [int]$Nth = 1, [switch]$Anywhere) {
    # The seams, each recording its name in $script:CW.seq, and its name, request and whether S8-01 had begun in
    # $script:CW.trace, before it runs. Throwing's Nth call once S8-01 began refuses, as S3's seams do (N5); with Anywhere,
    # its Nth call wherever the campaign is (B2).
    $seq = [Collections.Generic.List[string]]::new()
    $trace = [Collections.Generic.List[object]]::new()
    $script:CW.seq = $seq; $script:CW.trace = $trace
    $calls = @{ n = 0 }
    $watched = @{}
    foreach ($name in @($Seams.Keys)) {
        $seam = $Seams[$name]
        if ($seam -isnot [scriptblock]) { $watched[$name] = $seam; continue }
        $watched[$name] = & { param([string]$Name, [scriptblock]$Seam, $Seq, $Trace, $World, [bool]$Throws, [int]$Nth, $Calls, [bool]$Anywhere)
            return {
                $phased = ([string]$World.phase).Length -gt 0
                $Seq.Add($Name); $Trace.Add([ordered]@{ name = $Name; request = $args[0]; phased = $phased })
                if ($Throws -and ($phased -or $Anywhere)) { $Calls.n++; if ($Calls.n -eq $Nth) { throw "s8_campaign_seam_refused: $Name" } }
                & $Seam @args
            }.GetNewClosure()
        } $name $seam $seq $trace $script:CW ([string]::Equals($name, $Throwing, [StringComparison]::Ordinal)) $Nth $calls ([bool]$Anywhere)
    }
    return $watched
}
# C2's edge (coordinator, the review of 75c4e78b: ruling 3, with D-N1's bound): S8-01's first repetition starts strictly
# after S8-03's last serving read plus 2U, waiting on the injected clock after its gate, since a line that read returned can
# carry a time up to U past it and the first window opens at the start less U. The serving poll ends at 11:05:00, so the
# bound is 11:05:10. A gate that leaves the clock at or before it leaves a sleep of the whole seconds to go plus one:
# exactly at 2U, one second. A gate past it, by one tick or more, leaves none. Only the first repetition waits: after each
# later gate, the repetition's start is the first call.
foreach ($case in @(@(0, 0, 'Clock,Sleep:11,Clock', '2026-12-05T11:05:11.0000000Z'), @(2.5, 0, 'Clock,Sleep:8,Clock', '2026-12-05T11:05:10.5000000Z'),
        @(10, 0, 'Clock,Sleep:1,Clock', '2026-12-05T11:05:11.0000000Z'), @(10, 1, 'Clock,Clock', '2026-12-05T11:05:10.0000001Z'),
        @(300, 0, 'Clock,Clock', '2026-12-05T11:10:00.0000000Z'))) {
    New-CampaignWorld $happy 25
    $script:CW.s801Readable = $true; $script:CW.faultable = $true; $script:CW.s801Rows = $pendingRows; $script:CW.gateSeconds = $case[0]; $script:CW.gateTicks = $case[1]
    $byRow = Get-CampaignRows (Invoke-VLiteS8Campaign -Context (New-CampaignContext) -Seams (New-WatchedSeams $campaignSeams)).campaign
    $trace = @($script:CW.trace)
    $between = @(for ($g = 0; $g -lt $trace.Count; $g++) {
            if ($trace[$g].name -cne 'StepGate' -or [Array]::IndexOf([string[]]$script:VLiteS8CampaignFaults, [string]$trace[$g].request) -lt 0) { continue }
            "$($trace[$g].request)=" + (@(for ($i = $g + 1; $i -lt $trace.Count -and $trace[$i].name -cne 'ArmGet'; $i++) {
                        if ($trace[$i].name -ceq 'Sleep') { "Sleep:$($trace[$i].request)" } else { $trace[$i].name } }) -join ',')
        }) -join ';'
    Same "$between $($byRow['S8-01'].observations.repetitions[0].windowStart) $($byRow['S8-01'].status) $($byRow['S8-03'].status)" (
        "revision-restart=$($case[2]);replica-deletion=Clock;emptydir-loss=Clock;scale-zero-one=Clock $($case[3]) PENDING PASS") "a gate of $($case[0]) s and $($case[1]) ticks: the first repetition starts at $($case[3]), strictly after the last serving read plus 2U, and only it waits (C2's edge, D-N1)"
}
# The wait comes before the first repetition joins, so a throw there leaves S8-01 NOT EXECUTED, as one at its gate does
# (X1's detail), and no seam is called after it.
New-CampaignWorld $happy 25
$script:CW.s801Readable = $true; $script:CW.faultable = $true; $script:CW.s801Rows = $pendingRows
$partial = [ordered]@{}
$message = Get-Failure { Invoke-VLiteS8Campaign -Context (New-CampaignContext) -Seams (New-WatchedSeams $campaignSeams 'Sleep') -Result $partial }
$byRow = Get-CampaignRows $partial.campaign
Same ("$message | $($byRow['S8-01'].status): $($byRow['S8-01'].reason) [$(@($byRow['S8-01'].evidence) -join ',')] | $($byRow['S8-03'].status) $($byRow['S8-04'].status) $($byRow['campaign-driver'].status) | " +
    "$($script:CW.trace[$script:CW.trace.Count - 1].name)/$($script:CW.trace[$script:CW.trace.Count - 1].request) $($script:CW.trace[$script:CW.trace.Count - 2].name)") (
    's8_campaign_stopped: S8-01: s8_campaign_seam_refused: Sleep | NOT EXECUTED: stopped at S8-01 [] | PASS PASS NOT EXECUTED | Sleep/11 Clock') 'a throw at the wait''s sleep, before the first repetition joins: S8-01 NOT EXECUTED, and no seam is called after it'
foreach ($throwing in @('Fault', 'ArmGet', 'ReadReplicas')) {
    New-CampaignWorld $happy 25
    $script:CW.s801Readable = $true; $script:CW.faultable = $true
    $partial = [ordered]@{}
    $message = Get-Failure { Invoke-VLiteS8Campaign -Context (New-CampaignContext) -Seams (New-WatchedSeams $campaignSeams $throwing) -Result $partial }
    Same $message "s8_campaign_stopped: S8-01: s8_campaign_seam_refused: $throwing" "a throwing $throwing seam stops the campaign with its own message"
    $byRow = Get-CampaignRows $partial.campaign
    Same "$($script:CW.seq[$script:CW.seq.Count - 1]) $($byRow['S8-01'].status) $($byRow['campaign-driver'].status) $($script:CW.gates -join ',')" "$throwing INCOMPLETE NOT EXECUTED d9,xfer,work,stage,suffix,revision-restart" "no seam is called after the $throwing throw"
}
# N5 (the review of d511bed0): X1 at S8-01's later call sites too: gw's revisions (ArmGet's second call once S8-01 began),
# the window's replicas (ReadReplicas' second) and the sweep's console read (ReadConsole's fifth, after four windows). Each
# throw stops the campaign with the seam's own message, S8-01 INCOMPLETE, and no seam is called after it.
foreach ($case in @(@('ArmGet', 2, 'gw''s revisions', 'ArmGet/gw after ReadReplicas'), @('ReadReplicas', 2, 'the window''s replicas', 'ReadReplicas/w0 after Clock'),
        @('ReadConsole', 5, 'the sweep''s console read', 'ReadConsole/ after Sleep'))) {
    New-CampaignWorld $happy 25
    $script:CW.s801Readable = $true; $script:CW.faultable = $true; $script:CW.s801Rows = $pendingRows
    $partial = [ordered]@{}
    $message = Get-Failure { Invoke-VLiteS8Campaign -Context (New-CampaignContext) -Seams (New-WatchedSeams $campaignSeams $case[0] $case[1]) -Result $partial }
    $byRow = Get-CampaignRows $partial.campaign
    $stop = "s8_campaign_stopped: S8-01: s8_campaign_seam_refused: $($case[0])"
    Same "$message | $($byRow['S8-01'].status): $($byRow['S8-01'].reason) | $($byRow['campaign-driver'].status): $($byRow['campaign-driver'].reason)" "$stop | INCOMPLETE: $stop | NOT EXECUTED: stopped at S8-01" "a throw at $($case[2]) stops the campaign"
    $calls = $script:CW.trace
    Same "$($calls[$calls.Count - 1].name)/$($calls[$calls.Count - 1].request.role) after $($calls[$calls.Count - 2].name)" $case[3] "the throw was $($case[2]), and no seam was called after it"
}
# N1 (the review of d511bed0): a stop at S8-01 derives the row from its repetitions so far. A FAIL stands, the stop in its
# reason: here repetition 1 FAILs on another attempt's claim, then the sweep's console read throws.
New-CampaignWorld $happy 25
$script:CW.s801Readable = $true; $script:CW.faultable = $true
$script:CW.s801Rows = @($pendingRows) + @(New-Row '2026-12-05T23:00:00Z' $lineReceipt2 $script:Fx.w0Rep2)
$partial = [ordered]@{}
$message = Get-Failure { Invoke-VLiteS8Campaign -Context (New-CampaignContext) -Seams (New-WatchedSeams $campaignSeams 'ReadConsole' 2) -Result $partial }
$byRow = Get-CampaignRows $partial.campaign
Same "$($byRow['S8-01'].status): $($byRow['S8-01'].reason)" "FAIL: revision-restart: a w0 replica claimed after the fault; then $message" 'a FAIL in repetition 1 stands when the sweep then stops the campaign (N1)'
$calls = $script:CW.trace
Same ("$message | $(@($byRow['S8-01'].observations.repetitions | ForEach-Object { "$($_.fault)=$($_.status)" }) -join ',') $($calls[$calls.Count - 2].name) | " +
    "$($byRow['S8-03'].status) $($byRow['S8-03'].observations.judged.by) | $($byRow['campaign-driver'].status)") 's8_campaign_stopped: S8-01: s8_campaign_seam_refused: ReadConsole | revision-restart=FAIL Sleep | PASS the serving reads | NOT EXECUTED' 'the sweep''s read threw; S8-03 keeps the span its serving reads judged'
# N5: every S8-01 call site, through Invoke-VLiteS8CampaignS801 over the campaign world's seams. A dry run traces each call;
# then each site's seam refuses at that call, as S3's do: S8-01 stops with the seam's own message, and no seam is called
# after it. The world holds w0's lines back from the first window read, lists a replica once after the deactivate, and
# holds w0 unsettled for one read before the first fault (G), so the window's sleep, the drain's poll and the settling's
# re-read are reached too.
function New-S801Run {
    New-CampaignWorld $happy 25
    $script:CW.s801Readable = $true; $script:CW.faultable = $true; $script:CW.s801Rows = $pendingRows; $script:CW.s801Hold = 1; $script:CW.drain = 1; $script:CW.unsettled = 1
    $state = Assert-VLiteS8CampaignInputs (New-CampaignContext) $campaignSeams
    $state.servingAttempt = 'e' * 32
    # The serving reads ended as S8-01 begins, so its first repetition waits U on the clock after its gate (C2's edge).
    $state.servingThrough = '2026-12-05T11:00:00.0000000Z'
    return $state
}
$runState = New-S801Run
Same-Row (Invoke-VLiteS8CampaignS801 $runState (New-WatchedSeams $campaignSeams) ([Collections.Generic.List[object]]::new())) 'PENDING' $s801Pending 'the dry run'
$dryTrace = @($script:CW.trace)
function Find-Call([scriptblock]$Where, [int]$After = -1, [switch]$Last) {
    # The first traced call after After for which Where holds, or with Last the last one.
    $found = -1
    for ($i = $After + 1; $i -lt $dryTrace.Count; $i++) { if (& $Where $dryTrace[$i]) { $found = $i; if (-not $Last) { break } } }
    if ($found -lt 0) { throw 'the dry run never reached a call site' }
    return $found
}
$fault1 = Find-Call { param($c) $c.name -ceq 'Fault' }
$window1 = Find-Call { param($c) $c.name -ceq 'ReadReplicas' } $fault1
$gw1 = Find-Call { param($c) $c.name -ceq 'ArmGet' -and $c.request.role -ceq 'gw' }
$deactivate = Find-Call { param($c) $c.name -ceq 'Fault' -and ([string]$c.request.path).Contains('/deactivate?') }
$drain = Find-Call { param($c) $c.name -ceq 'ReadReplicas' } $deactivate
$waitSleep = Find-Call { param($c) $c.phased -and $c.name -ceq 'Sleep' }
$start1 = Find-Call { param($c) $c.name -ceq 'Clock' } $waitSleep
$before1 = Find-Call { param($c) $c.phased -and $c.name -ceq 'ReadReplicas' }
$sites = [ordered]@{
    'the second fault''s gate' = (Find-Call { param($c) $c.phased -and $c.name -ceq 'StepGate' })
    'the attribution wait''s clock' = (Find-Call { param($c) $c.phased -and $c.name -ceq 'Clock' })
    'the attribution wait''s sleep' = $waitSleep
    'repetition 1''s start' = $start1
    'w0''s revisions' = (Find-Call { param($c) $c.phased -and $c.name -ceq 'ArmGet' })
    'w0''s replicas before the fault' = $before1
    'the settling''s clock' = (Find-Call { param($c) $c.name -ceq 'Clock' } $before1)
    'the settling''s sleep' = (Find-Call { param($c) $c.name -ceq 'Sleep' } $before1)
    'w0''s replicas read again before the fault' = (Find-Call { param($c) $c.name -ceq 'ReadReplicas' } $before1)
    'the fault' = $fault1
    'the fault''s time' = (Find-Call { param($c) $c.name -ceq 'Clock' } $fault1)
    'the window''s replicas' = $window1
    'the window''s clock' = (Find-Call { param($c) $c.name -ceq 'Clock' } $window1)
    'the window''s console read' = (Find-Call { param($c) $c.phased -and $c.name -ceq 'ReadConsole' })
    'the window''s sleep' = (Find-Call { param($c) $c.name -ceq 'Sleep' } $window1)
    'w0''s replicas after the window' = ($gw1 - 1)
    'gw''s revisions' = $gw1
    'gw''s replicas' = (Find-Call { param($c) $c.name -ceq 'ReadReplicas' -and $c.request.role -ceq 'gw' })
    'the deactivate' = $deactivate
    'the drain''s deadline' = (Find-Call { param($c) $c.name -ceq 'Clock' } $deactivate)
    'the drain''s replicas' = $drain
    'the drain''s clock' = (Find-Call { param($c) $c.name -ceq 'Clock' } $drain)
    'the drain''s sleep' = (Find-Call { param($c) $c.name -ceq 'Sleep' } $deactivate)
    'the activate' = (Find-Call { param($c) $c.name -ceq 'Fault' } $deactivate)
    'the sweep''s sleep' = (Find-Call { param($c) $c.name -ceq 'Sleep' } -Last)
    'the sweep''s console read' = (Find-Call { param($c) $c.name -ceq 'ReadConsole' } -Last)
}
$after = $dryTrace[$sites['w0''s replicas after the window']]
Same "$($sites.Count) $($after.name)/$($after.request.role) $($dryTrace[$sites['the sweep''s console read'] - 1].name) $($dryTrace.Count - 1 - $sites['the sweep''s console read'])" '26 ReadReplicas/w0 Sleep 0' 'the dry run''s order: w0''s last read before gw''s; the sweep''s sleep, then its read, S8-01''s last call (C2)'
Same (@(foreach ($label in @('the settling''s clock', 'the settling''s sleep', 'w0''s replicas read again before the fault')) { "$($dryTrace[$sites[$label]].name)<$($sites[$label] -lt $fault1)" }) -join ',') 'Clock<True,Sleep<True,ReadReplicas<True' 'G: the dry run settles w0 before the first fault: the clock, the sleep and the read again'
foreach ($label in @($sites.Keys)) {
    $index = [int]$sites[$label]
    $name = [string]$dryTrace[$index].name
    $nth = @(for ($i = 0; $i -le $index; $i++) { if ($dryTrace[$i].phased -and [string]::Equals([string]$dryTrace[$i].name, $name, [StringComparison]::Ordinal)) { $i } }).Count
    $runState = New-S801Run
    $message = Get-Failure { Invoke-VLiteS8CampaignS801 $runState (New-WatchedSeams $campaignSeams $name $nth) ([Collections.Generic.List[object]]::new()) }
    Same "$message | $($script:CW.trace.Count) $($script:CW.trace[$script:CW.trace.Count - 1].name)" "s8_campaign_seam_refused: $name | $($index + 1) $name" "${label}: S8-01 stops with ${name}'s own message, and no seam is called after it"
}
# N2 (the review of d511bed0): S8-03's one claim holds through the campaign's last console read. The fault gate is
# human-paced, so a line logged after S8-03's last read and before the first window is read only by the final sweep,
# from phase 2's start, and S8-03 judges it from b (D-N4): another attempt's E=2 receipt there FAILs S8-03, and an
# unreadable witness line leaves it INCOMPLETE. S8-01 never judged it, and stays PENDING.
foreach ($case in @(@($lineReceipt2, 'FAIL', 'the final sweep: another attempt claimed, so w0 did not claim once', '[witness/writer_image_receipt@2026-12-05T11:07:00.0000000Z] []'),
        @($lineForeignReceipt, 'INCOMPLETE', 'the final sweep: an unreadable witness line or a quarantine at stage restored, which may hide another claim (AD-C7, AD-C8)', '[] [unreadable/@2026-12-05T11:07:00.0000000Z]'))) {
    New-CampaignWorld $happy 25
    $script:CW.s801Readable = $true; $script:CW.faultable = $true; $script:CW.gateSeconds = 300
    $script:CW.s801Rows = @($pendingRows) + @(New-Row '2026-12-05T11:07:00Z' $case[0] $script:Fx.w0Rep1)
    $byRow = Get-CampaignRows (Invoke-VLiteS8Campaign -Context (New-CampaignContext) -Seams $campaignSeams).campaign
    Same-Row $byRow['S8-03'] $case[1] $case[2] "a line at 11:07, after S8-03's last read and before the first window: S8-03 $($case[1]) (N2)"
    $judged = $byRow['S8-03'].observations.judged
    $swept = $byRow['S8-03'].observations.sweep
    Same ("$($byRow['S8-01'].status) $($byRow['S8-01'].observations.repetitions[0].windowStart) | $($judged.by) $($judged.from) $($judged.before) | " +
        "[$(@($swept.claims | ForEach-Object { "$($_.kind)/$($_.event)@$($_.time)" }) -join ',')] [$(@($swept.capped | ForEach-Object { "$($_.kind)/$($_.event)@$($_.time)" }) -join ',')] | $(@($byRow['S8-03'].evidence)[-1])") (
        "PENDING 2026-12-05T11:10:00.0000000Z | the final sweep 2026-12-05T10:59:55.0000000Z 2026-12-05T11:09:55.0000000Z | $($case[3]) | console-8") 'S8-01 never judged it; S8-03 records the sweep''s span from b up to the first window less U (C2, D-N4), its lines and its read'
}
# X1's detail (coordinator, 2026-12-06): a fault answered without a StatusCode still stops the campaign. S8-01 ran, so it is
# INCOMPLETE with the stop as its reason, its repetition and evidence kept; the rows after it are NOT EXECUTED.
New-CampaignWorld $happy 25
$script:CW.s801Readable = $true; $script:CW.faultable = $true; $script:CW.faultNoStatus = $true
$partial = [ordered]@{}
$message = Get-Failure { Invoke-VLiteS8Campaign -Context (New-CampaignContext) -Seams (Add-SeamEvidence $campaignSeams) -Result $partial }
Same $message 's8_campaign_stopped: S8-01: the revision-restart fault''s outcome is unknown, so no further fault is sent' 'a fault answered without a StatusCode stops the campaign'
$byRow = Get-CampaignRows $partial.campaign
$repetition = @($byRow['S8-01'].observations.repetitions)[0]
Same "$($byRow['S8-01'].status): $($byRow['S8-01'].reason) | $($repetition.status): $($repetition.reason) [$($null -eq $repetition.responses[0])] | $($byRow['campaign-driver'].status): $($byRow['campaign-driver'].reason)" "INCOMPLETE: $message | INCOMPLETE: the fault's outcome is unknown [True] | NOT EXECUTED: stopped at S8-01" 'S8-01 is INCOMPLETE with the stop; the rows after it are NOT EXECUTED'
Same "$(@($byRow['S8-01'].evidence) -join ',') | $((@($repetition.evidence) -join ',').Contains('fault-1'))" "$(@($repetition.evidence) -join ',') | True" 'its evidence is its repetition''s, the unanswered fault''s included'
# Each row lists the ArtifactRefs of the reads that decided it (section 3): S8-02 its lines' read and both apps'; S8-03 its
# steps' reads and the serving poll's; S8-04 the readiness samples' and the serving poll's; S8-01 every repetition's and
# the sweep's.
New-CampaignWorld $happy 25
$script:CW.s801Readable = $true; $script:CW.faultable = $true
$script:CW.s801Rows = @((New-Row '2026-12-05T23:00:00Z' $lineClaimedQuarantine $script:Fx.w0Rep1), (New-Row '2026-12-05T23:00:00Z' $lineClaimed $script:Fx.w0Rep2))
$byRow = Get-CampaignRows (Invoke-VLiteS8Campaign -Context (New-CampaignContext) -Seams (Add-SeamEvidence $campaignSeams)).campaign
Same (@($byRow['S8-02'].evidence) -join ',') 'console-1,arm-1,arm-2' 'S8-02: rows 1 and 2''s read, then w0''s and gw''s apps'
Same (@($byRow['S8-03'].evidence) -join ',') 'query-1,response-1,query-2,response-2,query-3,response-3,console-2,console-3,console-8' 'S8-03: its steps'' reads, the serving poll''s, then the final sweep''s (N2)'
$evidence804 = @($byRow['S8-04'].evidence)
Same "$($evidence804.Count) $($evidence804[0]) $($evidence804[1]) $($evidence804[31]) $($evidence804[32]) $($evidence804[33])" '34 arm-3 replicas-1 replicas-31 console-2 console-3' 'S8-04: the readiness samples'', then the serving poll''s'
$repetitions = @($byRow['S8-01'].observations.repetitions)
$expected801 = @(@(foreach ($repetition in $repetitions) { @($repetition.evidence) }) + @($byRow['S8-01'].observations.sweep.evidence))
Same (@($byRow['S8-01'].evidence) -join ',') ($expected801 -join ',') 'S8-01: every repetition''s, then the sweep''s'
Assert ($repetitions.Count -eq 4 -and @($repetitions | Where-Object { @(@($_.evidence) | Where-Object { ([string]$_).StartsWith('fault-', [StringComparison]::Ordinal) }).Count -eq 0 }).Count -eq 0 -and
    ([string]$expected801[0]).StartsWith('arm-', [StringComparison]::Ordinal)) 'each repetition lists its fault''s evidence'
# B3 (the review of 6559039a; N3): every reference a seam hands out (its evidence, a step output's query and response, a
# console read's) lands in some row's evidence: on the happy path, through a work run, an xfer and a stage that each take
# their next n, a refused xfer, five worlds where a work run ended but T did not land (C3, the review of 2fe27f76), and
# each stop below (B2), where the rows the stop leaves undecided keep what was read for them before it. campaign-driver's
# listing reads hand out ArmGet's references, its evidence (coordinator, the readings of 2fe27f76).
function Invoke-KeptCampaign([hashtable]$World, [scriptblock]$Setup = {}, [string]$Throwing = '', [int]$Nth = 1) {
    New-CampaignWorld $World 25
    $script:CW.s801Readable = $true; $script:CW.faultable = $true; $script:CW.s801Rows = $pendingRows
    & $Setup
    # Throwing's Nth call refuses wherever the campaign is; with no Throwing, or Nth 0, the seams only trace.
    $seams = New-WatchedSeams (Add-SeamEvidence $campaignSeams $script:CW.refs) $Throwing $Nth -Anywhere
    $partial = [ordered]@{}
    $message = Get-Failure { $null = Invoke-VLiteS8Campaign -Context (New-CampaignContext) -Seams $seams -Result $partial }
    $kept = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    foreach ($row in $partial.campaign.rows) { foreach ($ref in @($row.evidence)) { $null = $kept.Add([string]$ref) } }
    $handed = @($script:CW.refs)
    return [ordered]@{ message = $message; byRow = (Get-CampaignRows $partial.campaign); handed = $handed; lost = @($handed | Where-Object { -not $kept.Contains([string]$_) })
        campaign = $partial.campaign }
}
$retriedWork = @{ xfer = @($ok); work = @(@{ status = 'Failed'; line = $earlyLiteral }, $landedWork); stage = @($staged); suffix = @(@{ status = 'Failed'; line = $suffixRefused }) }
# C3 (the review of 2fe27f76): worlds where a work run ended, so readiness was sampled, but T did not land. S8-04 stays NOT
# EXECUTED and keeps those reads.
$blockedWork = @{ xfer = @($ok); work = @(@{ status = 'Failed'; line = (New-WorkLine 'blocked') }) }
$notLandedWorlds = [ordered]@{
    'T blocked' = $blockedWork
    'T unrecorded' = @{ xfer = @($ok); work = @(@{ status = 'Failed'; line = $unrecordedLine }) }
    'work refused with a product code' = @{ xfer = @($ok); work = @(@{ status = 'Failed'; line = (New-WorkLine 'refused') }) }
    'a retried work run that never ended' = @{ xfer = @($ok); work = @(@{ status = 'Failed'; line = $earlyLiteral }, @{ status = 'Stopped'; line = (New-WorkLine) }) }
    'T at epoch 3' = @{ xfer = @($ok); work = @(@{ status = 'Failed'; line = (New-WorkLine 'routed' { param($v) $v.transfer.epoch = 3 }) }) }
}
$handedAll = [Collections.Generic.List[string]]::new()
$b3Worlds = @(@('the happy path', $happy), @('a work run that takes its next n', $retriedWork),
    @('an xfer and a stage that take their next n', @{ xfer = @(@{ status = 'Failed'; error = 'admin_dir_busy' }, $ok); work = @($landedWork)
        stage = @(@{ status = 'Failed'; error = 'transfer_indeterminate' }, $staged); suffix = @(@{ status = 'Failed'; line = $suffixRefused }) }),
    @('a refused xfer', @{ xfer = @(@{ status = 'Failed'; error = 'lifecycle_target_mismatch' }) }))
foreach ($name in @($notLandedWorlds.Keys)) { $b3Worlds += ,@($name, $notLandedWorlds[$name]) }
foreach ($case in $b3Worlds) {
    $run = Invoke-KeptCampaign $case[1]
    Same "[$($run.message)] [$($run.lost -join ',')] $($run.handed.Count -gt 0)" '[] [] True' "$($case[0]): every reference handed out is in some row's evidence"
    foreach ($ref in $run.handed) { $handedAll.Add($ref) }
    if ($notLandedWorlds.Contains($case[0])) {
        $row804 = $run.byRow['S8-04']
        Same "$($row804.status): $($row804.reason) | $(@($row804.evidence)[0]) $(@($row804.evidence).Count -ge 32) $(@($row804.evidence | Where-Object { -not ([string]$_).StartsWith('replicas-', [StringComparison]::Ordinal) }).Count)" (
            'NOT EXECUTED: needs T landed | arm-3 True 1') "$($case[0]): S8-04 stays NOT EXECUTED and keeps the readiness reads, its revision's then its samples (C3)"
    }
}
Same ((@('arm-', 'replicas-', 'fault-', 'console-', 'step-console-', 'query-', 'response-') | ForEach-Object { $prefix = $_
            @($handedAll | Where-Object { ([string]$_).StartsWith($prefix, [StringComparison]::Ordinal) }).Count -gt 0 }) -join ',') 'True,True,True,True,True,True,True' 'each kind of reference was handed out'
# B1 (the review of 6559039a): S8-04 lists both work runs' readiness reads, in order, then the serving reads, and judges
# the landed run's samples. That run started after T's receipt and confirmation, so its window is not covered, and the row
# shows why (R-C6): work's end, the receipt and the first sample.
$run = Invoke-KeptCampaign $retriedWork
$evidence804 = @($run.byRow['S8-04'].evidence)
Same "$($evidence804.Count) $($evidence804[0]) $($evidence804[31]) $($evidence804[32]) $($evidence804[33]) $($evidence804[38]) $($evidence804[39]) $($evidence804[40])" '41 arm-3 replicas-31 arm-4 replicas-32 replicas-37 console-2 console-3' 'S8-04 lists both work runs'' readiness reads, then the serving reads'
$observed804 = $run.byRow['S8-04'].observations
Same "$($run.byRow['S8-04'].status): $($run.byRow['S8-04'].reason) | $($observed804.workEnded) $($observed804.receipt.time) $($observed804.samples[0].requestUtc)" ('INCOMPLETE: window not covered from 2026-12-05T11:02:15.0000000Z | ' +
    '2026-12-05T11:04:00.0000000Z 2026-12-05T11:02:10.0000000Z 2026-12-05T11:04:00.0000000Z') 'R-C6: the landed run''s samples began after the receipt, and the row shows it'
# B2 (the review of 6559039a): a read's evidence joins its holder as it arrives, before its rows are read, and a stop
# attaches each open holder to the undecided rows it serves, so no reference handed out before a stop is lost. Reading 4,
# refined (coordinator, the readings of 2fe27f76; X1's principle): such a row ran, so it is INCOMPLETE with the stop as its
# reason, and a row with nothing read for it is NOT EXECUTED, stopped at the stop's place.
function Format-Stopped($Run, [string]$Id) {
    $row = $Run.byRow[$Id]
    $reason = [string]$row.reason
    if ([string]::Equals($reason, [string]$Run.message, [StringComparison]::Ordinal)) { $reason = 'the stop' }
    return "$($row.status) ($reason) [$(@($row.evidence) -join ',')]"
}
$run = Invoke-KeptCampaign $happy { $script:CW.pre = @($preT[0]) } 'ReadConsole' 3
Same "$($run.message) | $(@('S8-03-authority-missing', 'S8-03-seed-claimed', 'S8-02') | ForEach-Object { Format-Stopped $run $_ }) | [$($run.lost -join ',')]" ('s8_campaign_stopped: S8-03-authority-missing: s8_campaign_seam_refused: ReadConsole | ' +
    'INCOMPLETE (the stop) [console-1,console-2] INCOMPLETE (the stop) [console-1,console-2] NOT EXECUTED (stopped at S8-03-authority-missing) [] | []') 'a stop in rows 1 and 2''s poll: both ran, INCOMPLETE with its reads so far; S8-02, with nothing read for it, NOT EXECUTED'
$run = Invoke-KeptCampaign $happy {} 'ArmGet' 2
Same "$($run.message) | $(Format-Stopped $run 'S8-02') | [$($run.lost -join ',')]" 's8_campaign_stopped: S8-02: s8_campaign_seam_refused: ArmGet | INCOMPLETE (the stop) [console-1,arm-1] | []' 'a stop at gw''s app read: S8-02 keeps rows 1 and 2''s read and w0''s app'
$run = Invoke-KeptCampaign @{ xfer = @(@{ status = 'Failed' }) } {} 'ReadConsole' 4
Same "$($run.message) | $(Format-Stopped $run 'S8-03') | $(Format-Stopped $run 'S8-04') | [$($run.lost -join ',')]" ('s8_campaign_stopped: transfer: s8_campaign_seam_refused: ReadConsole | ' +
    'INCOMPLETE (the stop) [step-console-2,step-console-3] | NOT EXECUTED (stopped at transfer) [] | []') 'a stop in a Failed xfer''s refusal reads: S8-03 keeps them; S8-04, with nothing read for it, NOT EXECUTED'
$run = Invoke-KeptCampaign $happy {} 'ReadReplicas' 5
Same "$($run.message) | $(Format-Stopped $run 'S8-04') | $(Format-Stopped $run 'S8-03') | [$($run.lost -join ',')]" ('s8_campaign_stopped: transfer: s8_campaign_seam_refused: ReadReplicas | ' +
    'INCOMPLETE (the stop) [arm-3,replicas-1,replicas-2,replicas-3,replicas-4] | NOT EXECUTED (stopped at transfer) [] | []') 'a stop in work''s readiness: S8-04 keeps its reads so far; S8-03, with nothing read for it, NOT EXECUTED'
$run = Invoke-KeptCampaign $happy {} 'ReadConsole' 3
Same "$($run.message) | $(Format-Stopped $run 'S8-03') | $($run.byRow['S8-04'].status) $(@($run.byRow['S8-04'].evidence).Count) $(@($run.byRow['S8-04'].evidence)[-1]) | [$($run.lost -join ',')]" ('s8_campaign_stopped: S8-03: s8_campaign_seam_refused: ReadConsole | ' +
    'INCOMPLETE (the stop) [query-1,response-1,query-2,response-2,query-3,response-3,console-2] | INCOMPLETE 33 console-2 | []') 'a stop in the serving poll: S8-03 and S8-04 keep its reads so far'
# Ruling 6 (the review of 2fe27f76; N1's principle): a stop keeps a FAIL its row's reads already decided, which no later
# read could undo. Row 1's wrong refusal code, then the poll's second read throws: row 1 FAIL, the stop added to its
# reason, its observations the judgment's; row 2 ran, INCOMPLETE. S8-03's claim at another epoch, then its second serving
# read throws: S8-03 FAIL. A FAIL a later line could undo does not stand: S8-03's claim without its receipt, which its
# receipt line may still follow, leaves the row INCOMPLETE.
$stop = 's8_campaign_stopped: S8-03-authority-missing: s8_campaign_seam_refused: ReadConsole'
$run = Invoke-KeptCampaign $happy { $script:CW.pre = @((New-Row '2026-12-05T09:10:00Z' $lineClaimed)) } 'ReadConsole' 2
Same "$($run.message) | $(@('S8-03-authority-missing', 'S8-03-seed-claimed', 'S8-02') | ForEach-Object { Format-Stopped $run $_ }) | [$($run.lost -join ',')]" ("$stop | " +
    "FAIL (a refusal before seed start - M other than writer_authority_missing 503; then $stop) [console-1] INCOMPLETE (the stop) [console-1] NOT EXECUTED (stopped at S8-03-authority-missing) [] | []") 'row 1''s wrong code stands when the poll''s second read throws; row 2 ran, INCOMPLETE'
Same (@($run.byRow['S8-03-authority-missing'].observations.refusals | ForEach-Object { "$($_.code)@$($_.time)" }) -join ',') 'writer_authority_claimed@2026-12-05T09:10:00.0000000Z' 'row 1''s observations are its judgment''s'
$stop = 's8_campaign_stopped: S8-03: s8_campaign_seam_refused: ReadConsole'
$run = Invoke-KeptCampaign $happy { $script:CW.post = @((New-Row '2026-12-05T11:02:10Z' $lineReceiptE3)) } 'ReadConsole' 3
Same "$($run.message) | $(Format-Stopped $run 'S8-03') | $($run.byRow['S8-04'].status) $([string]::Equals([string]$run.byRow['S8-04'].reason, $stop, [StringComparison]::Ordinal)) | [$($run.lost -join ',')]" ("$stop | " +
    "FAIL (a claim at another epoch; then $stop) [query-1,response-1,query-2,response-2,query-3,response-3,console-2] | INCOMPLETE True | []") 'S8-03''s claim at another epoch stands when its second serving read throws; S8-04 ran, INCOMPLETE'
Same (@($run.byRow['S8-03'].observations.claims | ForEach-Object { "$($_.event)@$($_.time)" }) -join ',') 'writer_image_receipt@2026-12-05T11:02:10.0000000Z' 'S8-03''s observations are its judgment''s'
$run = Invoke-KeptCampaign $happy { $script:CW.post = @((New-Row '2026-12-05T11:02:10Z' $lineClaimedQuarantine)) } 'ReadConsole' 3
Same "$(Format-Stopped $run 'S8-03') | [$($run.lost -join ',')]" 'INCOMPLETE (the stop) [query-1,response-1,query-2,response-2,query-3,response-3,console-2] | []' 'a claim without its receipt, which its receipt line may still follow, does not stand: S8-03 ran, INCOMPLETE'
# Ruling 1 (coordinator, the review of 75c4e78b): only a monotonic FAIL criterion stands on a stop. S8-04's are not
# monotonic: they are judged against S8-03's receipt, which a later serving line (a second claim, an unreadable witness
# line) withdraws. Here the serving poll's first reads already show another attempt's S3 event after w0's receipt, and no
# confirmation, so the poll goes on: run to its end, S8-04 FAILs on that event; stopped at the next read, it is INCOMPLETE.
$elsewhereRows = @((New-Row '2026-12-05T11:02:10Z' $lineReceipt), (New-Row '2026-12-05T11:02:30Z' $lineAdmission))
$run = Invoke-KeptCampaign $happy { $script:CW.post = $elsewhereRows }
Same "[$($run.message)] $($run.byRow['S8-04'].status): $($run.byRow['S8-04'].reason)" '[] FAIL: an S3 event at another epoch or attempt' 'run to its end, S8-04 FAILs on another attempt''s S3 event'
$stop = 's8_campaign_stopped: S8-03: s8_campaign_seam_refused: ReadConsole'
$run = Invoke-KeptCampaign $happy { $script:CW.post = $elsewhereRows } 'ReadConsole' 4
Same "$($run.message) | $($run.byRow['S8-04'].status) $([string]::Equals([string]$run.byRow['S8-04'].reason, $stop, [StringComparison]::Ordinal)) | $(Format-Stopped $run 'S8-03') | [$($run.lost -join ',')]" (
    "$stop | INCOMPLETE True | INCOMPLETE (the stop) [query-1,response-1,query-2,response-2,query-3,response-3,console-2,console-3] | []") 'S8-04''s FAIL criterion, met when the serving poll''s next read throws, does not stand: INCOMPLETE (ruling 1)'
# Ruling 2 (coordinator, the review of 75c4e78b): a rule broken in a readback that was read is monotonic. w0's readback breaks
# a rule, then gw's read throws: S8-02 FAILs, the stop added to its reason. A clean w0 leaves it INCOMPLETE (above).
$stop = 's8_campaign_stopped: S8-02: s8_campaign_seam_refused: ArmGet'
$run = Invoke-KeptCampaign $happy { $script:CW.appEdit = { param($Role, $App) if ($Role -ceq 'w0') { $App.identity.type = 'SystemAssigned' } } } 'ArmGet' 2
Same "$($run.message) | $(Format-Stopped $run 'S8-02') | $(@($run.byRow['S8-02'].observations.violations) -join '|') | [$($run.lost -join ',')]" (
    "$stop | FAIL (a private-volume, no-key or capacity rule is broken; then $stop) [console-1,arm-1] | the live w0 must use only its run identity | []") 'S8-02''s broken w0 rule stands when gw''s read throws (ruling 2)'
# E-N1 (coordinator, the review of 750c2554): a role the campaign read whose answer isn't one JSON object is unreadable, not
# unread: a 200 with [1] or x, on gw and on w0. S8-02 is INCOMPLETE, it lists that read, and the campaign goes on. Only a
# role never read, as gw when its read throws (above), is unread. S2's reading: another status and no answer are
# unreadable too, as row 14's reader takes them.
foreach ($case in @(@('gw', (New-Read '[1]'), '[1]'), @('gw', (New-Read 'x'), 'x'), @('w0', (New-Read '[1]'), '[1]'), @('w0', (New-Read 'x'), 'x'),
        @('gw', (New-Read '{"error":{"code":"ContainerAppNotFound"}}' 404), 'a 404'), @('w0', @{}, 'no answer'))) {
    $run = Invoke-KeptCampaign $happy { $script:CW.appAnswers = @{}; $script:CW.appAnswers[$case[0]] = $case[1] }
    $s802 = $run.byRow['S8-02']
    Same ("[$($run.message)] $($s802.status): $($s802.reason) | [$(@($s802.observations.unread) -join ',')] [$(@($s802.observations.unreadable) -join ',')] " +
        "[$(@($s802.observations.violations) -join '|')] | [$(@($s802.evidence) -join ',')] | $($run.byRow['S8-03'].status) | [$($run.lost -join ',')]") (
        "[] INCOMPLETE: an unreadable readback of $($case[0]) | [] [$($case[0])] [] | [console-1,arm-1,arm-2] | PASS | []") "the campaign reads $($case[0])'s app and gets $($case[2]): unreadable, not unread (E-N1)"
}
# C5 (the review of 2fe27f76): a stop inside a retried work run's second readiness keeps both runs' reads in S8-04.
$run = Invoke-KeptCampaign $retriedWork {} 'ReadReplicas' 33
Same "$($run.message) | $(Format-Stopped $run 'S8-04') | $(Format-Stopped $run 'S8-03') | [$($run.lost -join ',')]" ('s8_campaign_stopped: transfer: s8_campaign_seam_refused: ReadReplicas | ' +
    "INCOMPLETE (the stop) [arm-3,$((1..31 | ForEach-Object { "replicas-$_" }) -join ','),arm-4,replicas-32] | INCOMPLETE (the stop) [query-1,response-1] | []") 'a stop in a retried work run''s second readiness: S8-04 keeps both runs'' reads, in run order'
# The sweep's console read is S8-01's last call (C2): a stop there leaves S8-01 INCOMPLETE with its repetitions' reads, and
# S8-03 PASS as its serving reads judged it, with its own evidence, once.
$null = Invoke-KeptCampaign $happy
$lastConsole = @($script:CW.trace | Where-Object { $_.name -ceq 'ReadConsole' }).Count
$run = Invoke-KeptCampaign $happy {} 'ReadConsole' $lastConsole
$repetitionRefs = @(foreach ($repetition in @($run.byRow['S8-01'].observations.repetitions)) { @($repetition.evidence) })
Same ("$($run.message) | $($run.byRow['S8-01'].status) $(@($run.byRow['S8-01'].observations.repetitions).Count) $([string]::Equals((@($run.byRow['S8-01'].evidence) -join ','), ($repetitionRefs -join ','), [StringComparison]::Ordinal)) | " +
    "$($run.byRow['S8-03'].status) $($run.byRow['S8-03'].observations.judged.by) $($run.byRow['S8-03'].evidence -join ',') | $(Format-Stopped $run 'campaign-driver') | [$($run.lost -join ',')]") ('s8_campaign_stopped: S8-01: s8_campaign_seam_refused: ReadConsole | INCOMPLETE 4 True | ' +
    'PASS the serving reads query-1,response-1,query-2,response-2,query-3,response-3,console-2,console-3 | NOT EXECUTED (stopped at S8-01) [] | []') 'a stop at the sweep''s read: S8-01 keeps its repetitions'' reads, and S8-03 its PASS as its serving reads judged it'
# A sweep read the campaign refuses (a row of another app) stops it after the read handed out its reference: S8-01 keeps
# its repetitions' reads, then the sweep's, through the sweep's holder, which the catch attaches (B2).
$sweepRefused = New-Row '2026-12-05T11:30:00Z' $lineMissing $script:Fx.gwRep1 $script:Fx.gwRev $script:Fx.gwApp
$run = Invoke-KeptCampaign $happy { $script:CW.consoleRows = { param($Count, $Rows) if ($Count -eq $lastConsole) { return @(@($Rows) + @($sweepRefused)) }; return $Rows } }
$repetitionRefs = @(foreach ($repetition in @($run.byRow['S8-01'].observations.repetitions)) { @($repetition.evidence) })
Same "$($run.message) | $($run.byRow['S8-01'].status) $([string]::Equals((@($run.byRow['S8-01'].evidence) -join ','), ((@($repetitionRefs) + @("console-$lastConsole")) -join ','), [StringComparison]::Ordinal)) | [$($run.lost -join ',')]" (
    's8_campaign_stopped: S8-01: s8_campaign_refused: console row | INCOMPLETE True | []') 'a sweep read the campaign refuses: S8-01 keeps its repetitions'' reads, then the sweep''s'
$run = Invoke-KeptCampaign $happy { $script:CW.pre = @(New-Row '2026-12-05T09:10:00Z' $lineMissing $script:Fx.gwRep1 $script:Fx.gwRev $script:Fx.gwApp) }
Same "$($run.message) | $(Format-Stopped $run 'S8-03-authority-missing') | [$($run.lost -join ',')]" 's8_campaign_stopped: S8-03-authority-missing: s8_campaign_refused: console row | INCOMPLETE (the stop) [console-1] | []' 'a console read the campaign refuses keeps its reference'
$run = Invoke-KeptCampaign @{ xfer = @(@{ status = 'Failed'; error = 'admin_dir_busy' }) } { $script:CW.stepForeign = $true }
Same "$($run.message) | $(Format-Stopped $run 'S8-03') | [$($run.lost -join ',')]" 's8_campaign_stopped: transfer: s8_campaign_refused: step row | INCOMPLETE (the stop) [step-console-2] | []' 'a refusal read the campaign refuses keeps its reference'
# A stop in row 14's listing reads: campaign-driver ran, so it is INCOMPLETE with the listing read before the stop, and
# the rows before it stand.
$null = Invoke-KeptCampaign $happy
$armKinds = [string[]]@($script:CW.trace | Where-Object { $_.name -ceq 'ArmGet' } | ForEach-Object { [string]$_.request.kind })
$firstListing = [Array]::IndexOf($armKinds, 'executions')
$run = Invoke-KeptCampaign $happy {} 'ArmGet' ($firstListing + 2)
Same "$($run.message) | $(Format-Stopped $run 'campaign-driver') | $($run.byRow['S8-01'].status) | [$($run.lost -join ',')]" "s8_campaign_stopped: campaign-driver: s8_campaign_seam_refused: ArmGet | INCOMPLETE (the stop) [arm-$($firstListing + 1)] | PENDING | []" 'a stop in row 14''s listing reads: campaign-driver keeps the listing read before it'
# Ruling 6 for row 14: a listing read before the stop that shows an execution beside its job's one start, or on a job with
# none, stands, since no later listing can undo it.
$run = Invoke-KeptCampaign $happy { $script:CW.listing = { param($Id, $Default) if ($script:CW.listings.Count -eq 1) { return (New-Read '{"value":[{"name":"vha-s8-foreign-x1"}]}') }; return $Default } } 'ArmGet' ($firstListing + 2)
$stop = 's8_campaign_stopped: campaign-driver: s8_campaign_seam_refused: ArmGet'
Same "$($run.message) | $(Format-Stopped $run 'campaign-driver') | [$($run.lost -join ',')]" "$stop | FAIL (a drv job shows an execution beside its one start, or without one; then $stop) [arm-$($firstListing + 1)] | []" 'row 14''s foreign execution stands when its next listing throws'
# S7a (batch 73): rows 1 and 2 place w0's lines against phase 2's seed step's startTime and endTime; a seedWindow field is not
# read. A window over both pre-T lines leaves neither judged. Row 2 then polls its 15 minutes, so D9 begins at 11:15:00 and
# the world's post-T lines are logged 15 minutes later too (D-N4).
New-CampaignWorld $happy 25
$script:CW.post = Move-Rows $postT 900
$wide = New-CampaignContext
$wide.phase2 = Copy-Map $wide.phase2
$wide.phase2.seed = [ordered]@{ step = 'seed'; status = 'Succeeded'; startTime = '2026-12-05T09:05:00+00:00'; endTime = '2026-12-05T09:45:00+00:00' }
$wide.seedWindow = $seed
$wideRun = (Invoke-VLiteS8Campaign -Context $wide -Seams $campaignSeams).campaign
$byRow = Get-CampaignRows $wideRun
Same "$($byRow['S8-03-authority-missing'].status): $($byRow['S8-03-authority-missing'].reason) | $($byRow['S8-03-seed-claimed'].status): $($byRow['S8-03-seed-claimed'].reason)" 'INCOMPLETE: no writer_authority_missing 503 line before seed start - M | INCOMPLETE: no writer_authority_claimed 409 line after seed end + M' 'the seed window is phase 2''s seed step''s'
Same "$($wideRun.d9At) $($byRow['S8-03'].status)" '2026-12-05T11:15:00.0000000Z PASS' 'after the 15 minutes, D9 begins at 11:15:00, and S8-03 judges its own lines'
# D-N4 (coordinator, the review of 75c4e78b, with D-N1's rule at this boundary): D9 begins strictly after rows 1 and 2's
# last read (c) plus 2U, and b, d9At less U, divides w0's lines. A line before b is rows 1 and 2's in every read, and a
# later read only lowers them; a line from b up to S8-01's first window less U is S8-03's; a later one S8-01's. In the
# world, c is 10:59:49, d9At 11:00:00 and b 10:59:55.
function Format-Status($Run, [string]$Id) { return "$($Run.byRow[$Id].status): $($Run.byRow[$Id].reason)" }
function Format-Attribution($Run) {
    return "[$($Run.message)] $(Format-Status $Run 'S8-03-authority-missing') | $(Format-Status $Run 'S8-03-seed-claimed') | $(Format-Status $Run 'S8-03') | $($Run.byRow['S8-01'].status) | [$($Run.lost -join ',')]"
}
function Get-D9Trace {
    # The seams called between S8-02's last app read and d9's gate: the D9 wait's.
    $trace = @($script:CW.trace)
    $last = -1
    $gate = -1
    for ($i = 0; $i -lt $trace.Count; $i++) {
        if ($trace[$i].name -ceq 'ArmGet' -and $trace[$i].request.kind -ceq 'app') { $last = $i }
        if ($gate -lt 0 -and $trace[$i].name -ceq 'StepGate' -and $trace[$i].request -ceq 'd9') { $gate = $i }
    }
    return (@(for ($i = $last + 1; $i -lt $gate; $i++) { if ($trace[$i].name -ceq 'Sleep') { "Sleep:$($trace[$i].request)" } else { [string]$trace[$i].name } }) -join ',')
}
$atSweep = { param([string]$Time, [string]$Line)
    # The row joins the final sweep's read alone: S8-01 has begun, and the read is from phase 2's start.
    $script:LateRow = New-Row $Time $Line
    $script:CW.consoleRows = { param($Count, $Rows, $Request)
        if ($script:CW.phase -cne '' -and [long](ConvertTo-VLiteS8CampaignTime $Request.notBeforeUtc).UtcTicks -eq [long](ConvertTo-VLiteS8CampaignTime '2026-12-05T09:00:00Z').UtcTicks) {
            return @(@($Rows) + @($script:LateRow))
        }
        return $Rows
    }
}
$seedPass = "PASS: $passMissing | PASS: $passClaimed"
$pass803Row = "PASS: $pass803"
$lateClaim = 'FAIL: the serving reads: a claim before T | FAIL: the serving reads: a claim before T'
# Case 1: another attempt's receipt before b, which only the serving reads return, FAILs rows 1 and 2, not S8-03 or S8-01.
# The rows record it, and list their poll's read, the serving witness read that lowered them and the sweep's.
$run = Invoke-KeptCampaign $happy { $script:CW.post = @($postT) + @(New-Row '2026-12-05T10:00:00Z' $lineReceipt2) }
Same (Format-Attribution $run) "[] $lateClaim | $pass803Row | PENDING | []" 'case 1: a claim before b that only the serving reads return FAILs rows 1 and 2 alone (D-N4)'
$sweepRead = @($run.byRow['S8-01'].evidence)[-1]
Same "$(@($run.byRow['S8-03-seed-claimed'].observations.later.claims | ForEach-Object { "$($_.event)@$($_.time)" }) -join ',') | $(@($run.byRow['S8-03-seed-claimed'].evidence) -join ',')" (
    "writer_image_receipt@2026-12-05T10:00:00.0000000Z | console-1,console-2,$sweepRead") 'the rows record what lowered them, and list each read that judged their lines'
# Case 2: the same claim seen first in the final sweep FAILs rows 1 and 2, not S8-03 or S8-01.
$run = Invoke-KeptCampaign $happy { & $atSweep '2026-12-05T10:00:00Z' $lineReceipt2 }
Same (Format-Attribution $run) "[] $($lateClaim.Replace('the serving reads', 'the final sweep')) | $pass803Row | PENDING | []" 'case 2: a claim before b first read by the sweep FAILs rows 1 and 2 alone (D-N4)'
# Case 3: a pre-T E=3 receipt in the poll FAILs rows 1 and 2 only; S8-03 passes on its own receipt.
$run = Invoke-KeptCampaign $happy { $script:CW.pre = @($preT) + @(New-Row '2026-12-05T09:20:00Z' $lineReceiptE3) }
Same (Format-Attribution $run) "[] FAIL: a claim before T | FAIL: a claim before T | $pass803Row | PENDING | []" 'case 3: a pre-T E=3 receipt FAILs rows 1 and 2 alone, and keeps the poll''s reason (D-N4)'
# Case 4: an unreadable witness line before b caps rows 1 and 2 only, and S8-03 passes. In the poll it keeps row 2 polling
# its 15 minutes, so T and its lines come 15 minutes later.
$run = Invoke-KeptCampaign $happy { $script:CW.pre = @($preT) + @(New-Row '2026-12-05T09:20:00Z' $lineForeignReceipt); $script:CW.post = Move-Rows $postT 900 }
$capped = 'INCOMPLETE: an unreadable witness line before T'
Same (Format-Attribution $run) "[] $capped | $capped | $pass803Row | PENDING | []" 'case 4: an unreadable witness line before b in the poll caps rows 1 and 2 alone (D-N4)'
$run = Invoke-KeptCampaign $happy { $script:CW.post = @($postT) + @(New-Row '2026-12-05T10:00:00Z' $lineForeignReceipt) }
Same (Format-Attribution $run) "[] INCOMPLETE: the serving reads: an unreadable witness line before T | INCOMPLETE: the serving reads: an unreadable witness line before T | $pass803Row | PENDING | []" 'an unreadable witness line before b that only the serving reads return caps rows 1 and 2 alone'
$run = Invoke-KeptCampaign $happy { & $atSweep '2026-12-05T10:00:00Z' $lineBaseMissing }
Same (Format-Attribution $run) "[] PASS: $passMissing | FAIL: the final sweep: a refusal after seed end + M other than writer_authority_claimed 409 | $pass803Row | PENDING | []" 'a refusal in row 2''s span with another code, first read by the sweep, FAILs row 2 alone'
# Case 5: to the tick. Another attempt's receipt exactly at b is S8-03's; a tick before b is rows 1 and 2's; in the serving
# reads and in the sweep alike. S8-01 needs S8-03's receipt, so it is not executed when the serving reads FAIL S8-03.
foreach ($case in @(@('2026-12-05T10:59:55Z', $seedPass, 'FAIL: a second claim at E=2', 'NOT EXECUTED', $seedPass, 'FAIL: the final sweep: another attempt claimed, so w0 did not claim once'),
        @('2026-12-05T10:59:54.9999999Z', $lateClaim, $pass803Row, 'PENDING', $lateClaim.Replace('the serving reads', 'the final sweep'), $pass803Row))) {
    $run = Invoke-KeptCampaign $happy { $script:CW.post = @($postT) + @(New-Row $case[0] $lineReceipt2) }
    Same (Format-Attribution $run) "[] $($case[1]) | $($case[2]) | $($case[3]) | []" "case 5: another attempt's receipt at $($case[0]) in the serving reads (D-N4)"
    $run = Invoke-KeptCampaign $happy { & $atSweep $case[0] $lineReceipt2 }
    Same (Format-Attribution $run) "[] $($case[4]) | $($case[5]) | PENDING | []" "case 5: another attempt's receipt at $($case[0]), first read by the sweep (D-N4)"
}
# Case 6: the workspace's clock U ahead. A line rows 1 and 2's last read returned with a time of c + U stays theirs.
$run = Invoke-KeptCampaign $happy { $script:CW.pre = @($preT) + @(New-Row '2026-12-05T10:59:54Z' $lineReceipt2) }
Same (Format-Attribution $run) "[] FAIL: a claim before T | FAIL: a claim before T | $pass803Row | PENDING | []" 'case 6: a line at c + U in rows 1 and 2''s last read stays theirs (D-N4)'
# Case 7: the workspace's clock U behind. The serving attempt's receipt logged as D9 begins, at b, is S8-03's.
$run = Invoke-KeptCampaign $happy { $script:CW.post = @((New-Row '2026-12-05T10:59:55Z' $lineReceipt), $postT[1], $postT[2]) }
Same (Format-Attribution $run) "[] $seedPass | $pass803Row | PENDING | []" 'case 7: the receipt at b is S8-03''s (D-N4)'
# Case 8: the wait is on the injected clock, until strictly after c + 2U. S8-02's two app reads may take the clock there:
# exactly at c + 2U it still sleeps a second; a tick past it, D9 begins at once.
foreach ($case in @(@(0, 'Clock,Sleep:11,Clock', '2026-12-05T11:00:00.0000000Z', '2026-12-05T10:59:55.0000000Z'),
        @(50000000, 'Clock,Sleep:1,Clock', '2026-12-05T11:00:00.0000000Z', '2026-12-05T10:59:55.0000000Z'),
        @(50000001, 'Clock,Clock', '2026-12-05T10:59:59.0000002Z', '2026-12-05T10:59:54.0000002Z'))) {
    $run = Invoke-KeptCampaign $happy { $script:CW.appTicks = $case[0] }
    Same "$(Get-D9Trace) | $($run.campaign.d9At) $($run.byRow['S8-03-seed-claimed'].observations.judged.before) $($run.byRow['S8-03'].observations.judged.from) | [$($run.message)]" (
        "$($case[1]) | $($case[2]) $($case[3]) $($case[3]) | []") "case 8: S8-02's reads take $($case[0]) ticks each: the D9 wait (D-N4)"
}
# Case 9: rows 1 and 2 decided before the run: no poll in this run, so no wait and no b, and S8-03 judges from phase 2's
# start. The real table never leaves S8-03 open with both rows decided (row 1 needs nothing, and row 2 needs what S8-03
# needs), so a table with both waiting for K2b reaches it. A pre-T claim then FAILs S8-03; without one, S8-03 passes and its
# sweep judges from phase 2's start too, and the rows list no read.
$realScenarios = ${function:Get-VLiteS8Scenarios}
$upFrontRuns = @()
try {
    ${function:Get-VLiteS8Scenarios} = {
        $table = & $realScenarios
        foreach ($row in $table) {
            if ($row.id -ceq 'S8-03-authority-missing') { $row.requires = @('K2b') }
            elseif ($row.id -ceq 'S8-03-seed-claimed') { $row.requires = @('S5 slice E', 'K2b') }
        }
        return ,$table
    }
    foreach ($pre in @(,@(@($preT) + @(New-Row '2026-12-05T09:20:00Z' $lineReceiptE3))) + @(,@($preT))) {
        New-CampaignWorld $happy 25
        $script:CW.s801Readable = $true; $script:CW.faultable = $true; $script:CW.s801Rows = $pendingRows
        $script:CW.pre = $pre
        $upFront = New-CampaignContext
        $upFront.landed = @('S5 slice E')
        $upFrontSeams = New-WatchedSeams $campaignSeams '' 1 -Anywhere
        $partial = [ordered]@{}
        $upFrontStop = Get-Failure { $null = Invoke-VLiteS8Campaign -Context $upFront -Seams $upFrontSeams -Result $partial }
        $upFrontRuns += ,@($upFrontStop, (Get-CampaignRows $partial.campaign), $partial.campaign.d9At, (Get-D9Trace))
    }
} finally { ${function:Get-VLiteS8Scenarios} = $realScenarios }
$waiting = 'NOT EXECUTED: waits for K2b'
$upFrontRow = $upFrontRuns[0][1]
Same ("[$($upFrontRuns[0][0])] [$($upFrontRuns[0][2])] [$($upFrontRuns[0][3])] | $($upFrontRow['S8-03-authority-missing'].status): $($upFrontRow['S8-03-authority-missing'].reason) | " +
    "$($upFrontRow['S8-03'].status): $($upFrontRow['S8-03'].reason) $($upFrontRow['S8-03'].observations.judged.by) $($upFrontRow['S8-03'].observations.judged.from)") (
    "[] [] [] | $waiting | FAIL: a claim at another epoch the serving reads 2026-12-05T09:00:00.0000000Z") 'case 9: with rows 1 and 2 decided before the run, there is no wait and no b, and a pre-T claim FAILs S8-03 (D-N4)'
$upFrontRow = $upFrontRuns[1][1]
Same ("[$($upFrontRuns[1][0])] [$($upFrontRuns[1][2])] | $($upFrontRow['S8-03-seed-claimed'].status): $($upFrontRow['S8-03-seed-claimed'].reason) [$(@($upFrontRow['S8-03-seed-claimed'].evidence) -join ',')] | " +
    "$($upFrontRow['S8-03'].status) $($upFrontRow['S8-03'].observations.judged.by) $($upFrontRow['S8-03'].observations.judged.from) $($upFrontRow['S8-03'].observations.sweep.lineCount) | $($upFrontRow['S8-01'].status)") (
    "[] [] | $waiting [] | PASS the final sweep 2026-12-05T09:00:00.0000000Z 5 | PENDING") 'without a pre-T claim, S8-03''s sweep judges from phase 2''s start too, and the rows decided before the run list no read'
# Case 10: a stop in the serving reads after case 1's claim lowered rows 1 and 2: their FAIL stands.
$stop = 's8_campaign_stopped: S8-03: s8_campaign_seam_refused: ReadConsole'
$run = Invoke-KeptCampaign $happy { $script:CW.post = @($postT) + @(New-Row '2026-12-05T10:00:00Z' $lineReceipt2) } 'ReadConsole' 3
Same "$($run.message) | $(Format-Stopped $run 'S8-03-authority-missing') | $(Format-Stopped $run 'S8-03-seed-claimed') | $(Format-Stopped $run 'S8-03') | [$($run.lost -join ',')]" (
    "$stop | FAIL (the serving reads: a claim before T) [console-1,console-2] | FAIL (the serving reads: a claim before T) [console-1,console-2] | " +
    'INCOMPLETE (the stop) [query-1,response-1,query-2,response-2,query-3,response-3,console-2] | []') 'case 10: a stop after the serving reads lowered rows 1 and 2 keeps their FAIL (D-N4)'
# Case 11: row 2 INCOMPLETE with no claimed line stays INCOMPLETE when the sweep reads a late claimed line before b: no
# later read raises a row. Its 15 minutes put T's lines 15 minutes later.
$run = Invoke-KeptCampaign $happy { $script:CW.pre = @($preT[0]); $script:CW.post = Move-Rows $postT 900; & $atSweep '2026-12-05T10:00:00Z' $lineClaimed }
Same "$(Format-Attribution $run) | $($run.campaign.d9At) $($run.byRow['S8-03-seed-claimed'].observations.judged.before)" (
    "[] PASS: $passMissing | INCOMPLETE: no writer_authority_claimed 409 line after seed end + M | $pass803Row | PENDING | [] | 2026-12-05T11:15:00.0000000Z 2026-12-05T11:14:55.0000000Z") 'case 11: no later read raises row 2 (D-N4)'
# The serving poll ends only on S8-03's own lines. Its first pair of reads returns another attempt's receipt and baseline
# confirmation, both before b, but not T's lines, which its second pair returns: S8-03 waits for them, and passes.
$lineConfirmed2 = $lineAdmissionReason.Replace('0123abcd', ('1' * 8))
$run = Invoke-KeptCampaign $happy {
    $script:CW.post = @($postT) + @((New-Row '2026-12-05T10:00:00Z' $lineReceipt2), (New-Row '2026-12-05T10:00:30Z' $lineConfirmed2))
    $script:CW.consoleRows = { param($Count, $Rows) if ($Count -eq 2 -or $Count -eq 3) { return @(@($Rows) | Where-Object { -not ([string]$_.TimeGenerated).StartsWith('2026-12-05T11:02', [StringComparison]::Ordinal) }) }; return $Rows }
}
Same "$(Format-Attribution $run) | $(@($run.byRow['S8-03'].evidence | Where-Object { ([string]$_).StartsWith('console-', [StringComparison]::Ordinal) }) -join ',')" "[] $lateClaim | $pass803Row | PENDING | [] | console-2,console-3,console-4,console-5,$(@($run.byRow['S8-01'].evidence)[-1])" 'the serving poll''s stop condition reads only S8-03''s lines: two pairs of serving reads, then the sweep''s (D-N4)'
# S8-04, outside D-N4's split, judges every S3 line the serving reads return, as before: no other row reads them, so an S3
# event before b, which only a claim before T could print, FAILs it.
$run = Invoke-KeptCampaign $happy { $script:CW.post = @($postT) + @(New-Row '2026-12-05T10:00:30Z' $lineConfirmed2) }
Same "$(Format-Attribution $run) | $(Format-Status $run 'S8-04')" "[] $seedPass | $pass803Row | PENDING | [] | FAIL: an S3 event at another epoch or attempt" 'S8-04 judges an S3 event before b'
# Every query the campaign sends is one of its Plan's templates (the CI child's admission), filled in.
$cmdPlan = Copy-Map $campaignPlan
$cmdPlan.logWorkspaceCustomerId = '3c9f2a7e-5b1d-4e8a-9f06-2d7b4c1e8a53'
$templates = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
foreach ($url in @((Get-VLiteS8CampaignQueryUrls $cmdPlan).Values)) { $null = $templates.Add($url) }
function Get-SentTemplate([string]$Query, [string]$Execution) {
    $url = (Get-VLiteS8LogUrl $cmdPlan.logWorkspaceCustomerId $Query 'T').Replace('&timespan=T', "&timespan=$script:VLiteS8TimespanPlaceholder")
    if ($Execution.Length -gt 0) { $url = $url.Replace("$Execution-", "$script:VLiteS8ExecutionPlaceholder-") }
    return $url
}
$sentQueries = 0
foreach ($world in @($happy, @{ xfer = @(@{ status = 'Failed'; error = 'admin_dir_busy' }, $ok); work = @($landedWork); stage = @($refusedStage) })) {
    New-CampaignWorld $world 25
    $null = Invoke-VLiteS8Campaign -Context (New-CampaignContext) -Seams $campaignSeams
    foreach ($request in $script:CW.consoles) {
        $sentQueries++
        Assert $templates.Contains((Get-SentTemplate $request.query ([string]$request.execution))) "a console query the Plan does not list: $($request.query)"
    }
    foreach ($request in $script:CW.outputs) {
        $sentQueries++
        Assert $templates.Contains((Get-SentTemplate (Get-VLiteS8LogQuery $request.job $request.execution $request.markers) $request.execution)) "a step output the Plan does not list: $($request.job)"
    }
}
Assert ($sentQueries -ge 8) 'the campaigns sent their queries'
# T did not land: S8-03 carries the transfer's verdict, and the rows that need T wait.
New-CampaignWorld @{ xfer = @(@{ status = 'Failed'; error = 'lifecycle_target_mismatch' }) } 25
$byRow = Get-CampaignRows (Invoke-VLiteS8Campaign -Context (New-CampaignContext) -Seams $campaignSeams).campaign
Same ((@('S8-03', 'S8-04', 'S8-01', 'campaign-driver') | ForEach-Object { "$($byRow[$_].status): $($byRow[$_].reason)" }) -join ' | ') ('FAIL: xfer refused lifecycle_target_mismatch | ' +
    'NOT EXECUTED: needs T landed | NOT EXECUTED: needs S8-03''s receipt: w0 must have served before it is faulted | PASS: every drv start has its one execution and a terminal status') 'a refused xfer'
Same ($script:CW.gates -join ',') 'd9,xfer' 'nothing after a refused xfer'
Same (@($byRow['S8-03'].evidence) -join ',') 'step-console-2' 'S8-03 lists the refused xfer''s read, and no serving read without T'
# Row 14 (coordinator, the readings of 2fe27f76): each request job's executions listing, read through ArmGet's
# 'executions' kind by the job's name, once each, in plan order, and judged from its bytes. Its reads are the row's
# evidence. ListExecutions is gone.
$requestJobs14 = @(@($campaignPlan.resources) | Where-Object { $null -ne $_['requestStep'] })
$xferJob14 = [string]@($requestJobs14 | Where-Object { [string]$_['requestStep'] -ceq 'xfer' })[0]['id']
$refused14 = @{ xfer = @(@{ status = 'Failed'; error = 'lifecycle_target_mismatch' }) }
New-CampaignWorld $refused14 25
$byRow = Get-CampaignRows (Invoke-VLiteS8Campaign -Context (New-CampaignContext) -Seams (Add-SeamEvidence $campaignSeams $script:CW.refs)).campaign
Same "$($byRow['campaign-driver'].status) | $(@($script:CW.listings) -join ',')" ('PASS | ' + (@($requestJobs14 | ForEach-Object { [string]$_['id'] }) -join ',')) 'each request job''s listing, by its name, once, in plan order'
Same (@($byRow['campaign-driver'].evidence) -join ',') (@(@($script:CW.refs) | Select-Object -Last $requestJobs14.Count) -join ',') 'row 14''s evidence: its listing reads, in their order'
Assert ($requestJobs14.Count -ge 4 -and @(@($byRow['campaign-driver'].evidence) | Where-Object { -not ([string]$_).StartsWith('arm-', [StringComparison]::Ordinal) }).Count -eq 0) 'each an ArmGet answer''s'
foreach ($case in @(
        @({ param($Id, $Default) if ($Id -ceq $xferJob14) { return @{} }; return $Default }, 'INCOMPLETE', $unreadable14, 'no answer for the started xfer job''s listing'),
        @({ param($Id, $Default) if ($Id -ceq $xferJob14) { return (New-Read ('{"nextLink":"https://management.azure.com/next","value":[{"name":"' + @($script:CW.executions[$Id])[0] + '"}]}')) }; return $Default }, 'INCOMPLETE', $unreadable14, 'the started xfer job''s listing on two pages (a nextLink)'),
        @({ param($Id, $Default) if ($Id -ceq $xferJob14) { return (New-Read '{"value":[{"name":7}]}') }; return $Default }, 'INCOMPLETE', $unreadable14, 'a listing whose execution has no string name'),
        @({ param($Id, $Default) if ($Id -ceq $xferJob14) { return (New-Read '{"error":{"code":"ResourceNotFound"}}' 404) }; return $Default }, 'INCOMPLETE', $unlisted, 'a 404 for the started xfer job, which still exists'),
        @({ param($Id, $Default) if ($Id -ceq $xferJob14) { return (New-Read '{"value":[]}') }; return $Default }, 'FAIL', 'a drv job shows an execution beside its one start, or without one', 'the started xfer job listed with no execution'),
        @({ param($Id, $Default) if ($script:CW.executions.ContainsKey($Id)) { return $Default }; return (New-Read '' 404) }, 'PASS', $pass14, 'a 404 for each job never started: they are absent'))) {
    New-CampaignWorld $refused14 25
    $script:CW.listing = $case[0]
    $byRow = Get-CampaignRows (Invoke-VLiteS8Campaign -Context (New-CampaignContext) -Seams $campaignSeams).campaign
    Same-Row $byRow['campaign-driver'] $case[1] $case[2] $case[3]
}
# A spare request job the campaign never started shows an execution.
New-CampaignWorld $happy 25
$script:CW.executions["$($script:VLiteS8Root)/providers/Microsoft.App/jobs/vha-s8-$runId-drv-xfer-2"] = @("vha-s8-$runId-drv-xfer-2-zz9yx")
$byRow = Get-CampaignRows (Invoke-VLiteS8Campaign -Context (New-CampaignContext) -Seams $campaignSeams).campaign
Same-Row $byRow['campaign-driver'] 'FAIL' 'a drv job shows an execution beside its one start, or without one' 'an execution on a spare request job'
# Run E (59b862cb3f2b): phase 2's capacity-probe job, started once and Succeeded, still exists at row 14's judgement. Row 14
# takes phase 2's listing for it, by the plan's own ID.
New-CampaignWorld $happy 25
$script:CW.ledger.Add((New-LedgerRecord 'create-job-drv' 'Microsoft.App/jobs' (Get-VLiteS8RunIds $runId).job "vha-s8-$runId-drv-7pkgk9k" 'Succeeded'))
$byRow = Get-CampaignRows (Invoke-VLiteS8Campaign -Context (New-CampaignContext) -Seams $campaignSeams).campaign
Same-Row $byRow['campaign-driver'] 'PASS' $pass14 'run E: phase 2''s probe job, started once and still existing at the judgement'
Same (@($byRow['campaign-driver'].observations.executions | Where-Object { [string]$_.job -ceq (Get-VLiteS8RunIds $runId).job } | ForEach-Object { "$($_.execution)=$($_.status)" }) -join ',') "vha-s8-$runId-drv-7pkgk9k=Succeeded" 'its start is observed'
# Without slice E the transfer rows wait, and nothing past row 1's read is driven.
New-CampaignWorld $happy 25
$waiting = New-CampaignContext
$waiting.landed = @()
$byRow = Get-CampaignRows (Invoke-VLiteS8Campaign -Context $waiting -Seams $campaignSeams).campaign
Same ((@('S8-03-authority-missing', 'S8-03-seed-claimed', 'S8-02', 'S8-03', 'campaign-driver') | ForEach-Object { "$($byRow[$_].status)" }) -join ',') 'PASS,NOT EXECUTED,PASS,NOT EXECUTED,NOT EXECUTED' 'rows that wait for slice E'
Same "$($script:CW.gates.Count) $($script:CW.calls.Count)" '0 0' 'no step starts'

# 26. The inputs, each checked before the campaign's first call.
New-CampaignWorld $happy
$goodContext = New-CampaignContext
$state = Assert-VLiteS8CampaignInputs $goodContext $campaignSeams
Same "$($state.operationId) $($state.routeReceiptDigest) $($state.key) $($state.lineage) $($state.appResourceId) $($state.suffixState)" "$operation $routeDigest $bootstrapKey $($identity.lineage) $($script:Fx.ids.apps['w0']) not run" 'what the transfer derives from its inputs'
Same "$($state.seedWindow.startUtc) $($state.seedWindow.endUtc) $($state.notBeforeUtc)" '2026-12-05T09:30:00+00:00 2026-12-05T09:32:00+00:00 2026-12-05T09:00:00Z' 'the seed window is the seed step''s execution times (S7a, batch 73)'
Refuses { Assert-VLiteS8CampaignInputs $goodContext 'seams' } 'seams' 'seams that are not a map'
foreach ($name in @('ArmGet', 'Clock', 'CollectLive', 'D9Step', 'Fault', 'ReadConsole', 'ReadOutput', 'ReadReplicas', 'RequestStep', 'Sleep', 'StepGate')) {
    $seams = @{} + $campaignSeams; $seams.Remove($name)
    Refuses { Assert-VLiteS8CampaignInputs $goodContext $seams } $name "a campaign without $name"
}
foreach ($retention in @($null, @{ Publish = {} }, @{ Publish = 'x'; refs = @{}; artifacts = @{} }, @{ Publish = {}; refs = @{} })) {
    $seams = @{} + $campaignSeams; $seams.Retention = $retention
    Refuses { Assert-VLiteS8CampaignInputs $goodContext $seams } 'Retention' 'a retention without its publisher and tables'
}
Refuses { Assert-VLiteS8CampaignInputs 'context' $campaignSeams } 'context' 'a context that is not a map'
foreach ($case in @(
        @({ param($c) $c.plan = $null }, 'plan'),
        @({ param($c) $c.plan = Copy-Map $campaignPlan; $c.plan.runId = 'ABCDEF123456' }, 'plan'),
        @({ param($c) $c.plan = Copy-Map $campaignPlan; $c.plan.tenantId = $tenant.Substring(1) }, 'plan'),
        @({ param($c) $c.plan = Copy-Map $campaignPlan; $c.plan.image = $null }, 'plan'),
        @({ param($c) $c.plan = Copy-Map $campaignPlan; $c.plan.image = @{ reference = 7 } }, 'plan'),
        @({ param($c) $c.ledger = @() }, 'ledger'),
        @({ param($c) $c.identity = @{ installationId = 'x' } }, 'identity'),
        @({ param($c) $c.notBeforeUtc = '2026-12-05T09:00:00' }, 'time'),
        @({ param($c) $c.phase2 = Copy-Map $c.phase2; $c.phase2.seed = $null }, 'seed window'),
        @({ param($c) $c.phase2 = Copy-Map $c.phase2; $c.phase2.seed = @{ status = 'Succeeded'; startTime = '2026-12-05T09:32:00+00:00'; endTime = '2026-12-05T09:30:00+00:00' } }, 'seed window'),
        @({ param($c) $c.phase2 = Copy-Map $c.phase2; $c.phase2.seed = @{ status = 'Succeeded'; startTime = '2026-12-05T09:30:00+00:00' } }, 'time'),
        # B4 (the review of 6559039a): never a default, and never a caller's seedWindow.
        @({ param($c) $c.phase2 = Copy-Map $c.phase2; $c.phase2.seed = @{ status = 'Succeeded'; endTime = '2026-12-05T09:32:00+00:00' } }, 'time'),
        @({ param($c) $c.seedWindow = $seed; $c.phase2 = Copy-Map $c.phase2; $c.phase2.seed = $null }, 'seed window'),
        @({ param($c) $c.seedWindow = $seed; $c.phase2 = Copy-Map $c.phase2; $c.phase2.seed = 'seed' }, 'seed window'),
        @({ param($c) $c.seedWindow = $seed; $c.phase2 = Copy-Map $c.phase2; $c.phase2.seed = @{ status = 'Succeeded'; endTime = '2026-12-05T09:32:00+00:00' } }, 'time'),
        @({ param($c) $c.phase2 = Copy-Map $c.phase2; $c.phase2.seed = @{ status = 'Succeeded'; startTime = '2026-12-05T09:30:00'; endTime = '2026-12-05T09:32:00+00:00' } }, 'time'),
        @({ param($c) $c.bindingRef = $null }, 'bindingRef'),
        @({ param($c) $c.phase2 = $null }, 'phase2'),
        @({ param($c) $c.phase2 = Copy-Map $c.phase2; $c.phase2.foundation = @{ result = 'NOT-CANDIDATE'; packet = $foundationRef; binding = $stageBinding } }, 'phase2'),
        @({ param($c) $c.phase2 = Copy-Map $c.phase2; $c.phase2.foundation = @{ result = 'CANDIDATE'; binding = $stageBinding } }, 'phase2'),
        @({ param($c) $c.phase2 = Copy-Map $c.phase2; $c.phase2.foundation = @{ result = 'CANDIDATE'; packet = $foundationRef } }, 'phase2'),
        @({ param($c) $c.successor = $null }, 'successor'),
        @({ param($c) $c.successor = @{ fqdn = "vha-s8-$runId-gw.kindwave-1a2b3c4d.westus2.azurecontainerapps.io"; audience = 'api://vlite-s8-writer' } }, 'successor'),
        @({ param($c) $c.successor = @{ fqdn = "vha-s8-$runId-w0.kindwave-1a2b3c4d.westus2.azurecontainerapps.io"; audience = '' } }, 'successor'),
        @({ param($c) $c.phase2 = Copy-Map $c.phase2; $c.phase2.transferReport = $null }, 'transfer report'),
        @({ param($c) $c.phase2 = Copy-Map $c.phase2; $c.phase2.report = $null }, 'transfer report'),
        @({ param($c) $c.phase2 = Copy-Map $c.phase2; $ref = Copy-Map $c.phase2.transferReport; $ref.raw_sha256 = ('0' * 64); $c.phase2.transferReport = $ref }, 'transfer report'),
        @({ param($c) $c.phase2 = Copy-Map $c.phase2; $ref = Copy-Map $c.phase2.transferReport; $ref.byte_length = [long]1; $c.phase2.transferReport = $ref }, 'transfer report'),
        @({ param($c) $c.phase2 = Copy-Map $c.phase2; $ref = Copy-Map $c.phase2.transferReport; $ref.byte_length = [string]$reportBytes.Length; $c.phase2.transferReport = $ref }, 'transfer report'),
        @({ param($c) $c.phase2 = Copy-Map $c.phase2; $c.phase2.product = (New-SeedProduct ([Text.Encoding]::ASCII.GetBytes((New-SeedReceiptText '81985529216486896')))) }, 'seed receipt'),
        @({ param($c) $c.plan = Copy-Map $campaignPlan; $c.plan.environmentId = '/subscriptions/x' }, 'transfer request'))) {
    $context = New-CampaignContext
    & $case[0] $context
    Refuses { Assert-VLiteS8CampaignInputs $context $campaignSeams } $case[1] "inputs: $($case[1])"
}
# Run B (2ab6c08d5013) end to end (batch 78): its phase 2's real product half, transfer-report line and its retained
# reference, seed window, notBeforeUtc and successor, through the input check that refused it, to xfer's TransferRequest,
# byte for byte as Python's json.dumps(sort_keys, compact) writes the same values.
$runBReport = 'vlite.dd009-transfer-report/1 {"acknowledgement":{"expected_epoch":"1","expected_revision":"e30d844e3badc55724faa7fe9c2fce08","report_id":"bee2d011e15bcab6cf664bd62a715331fc731bf01733ef3df1ddaded91d1bf50"},"code":null,"profile":"disposable-v1","report":{"archive_status":null,"archived":{"chain_sha256":"5b22292ea829dd02107221425b17b2e9791dc2d494eb0844c9039cf644b5f0ae","epoch":1,"index_sha256":null,"manifest_sha256":"f148132de9d389f7a95ddeb8355c9e5206f98fbddc9e64b440780e4075c0dba3","sequence":0,"set_id":"20261209T064650Z-c7f934cd092945c5"},"archived_unix_ms":null,"epoch":1,"lineage":"48eb73fb59dc0eeb","loss":{"kind":"unknown"},"observation":null,"phase":"serving","report_id":"bee2d011e15bcab6cf664bd62a715331fc731bf01733ef3df1ddaded91d1bf50","revision":"e30d844e3badc55724faa7fe9c2fce08","scope_id":"s8-scope-2ab6c08d5013","writer_id_prefix":"bac4d19f"},"schema":"vlite.dd009-transfer-report/1","target":{"authority_prefix":"tenants/synthetic-1/","authority_store_id":"https://vhas82ab6c08d5013.blob.core.windows.net/s8-authority","installation_id":"0da8f3b6e6d69d5b","lifecycle_generation":"1","lineage":"48eb73fb59dc0eeb","scope_id":"s8-scope-2ab6c08d5013"},"tenant":{"reserved":false,"routed":false},"tenant_id":"7268a46c720aaab21bebdf6fc9e71a65"}'
$runBReportBytes = [Text.Encoding]::UTF8.GetBytes($runBReport)
$runBPlan = [ordered]@{ runId = '2ab6c08d5013'; tenantId = $runBTenant; environmentId = $script:VLiteS8EnvironmentId
    image = [ordered]@{ reference = 'vhas82ab6c08d5013acr.azurecr.io/vlite-s8@sha256:153fc25375b3f63e0da36132dd494557d8297a20d62cf7d92f3cdb614bb94a60' } }
$runBContext = [ordered]@{ plan = $runBPlan; ledger = [Collections.Generic.List[object]]::new(); identity = $runBIdentity; landed = @('S5 slice E', 'K2b')
    phase2 = [ordered]@{ seed = [ordered]@{ step = 'seed'; status = 'Succeeded'; startTime = '2026-12-09T06:46:04+00:00'; endTime = '2026-12-09T06:46:59+00:00' }
        product = $runBProduct
        report = @{ output = @{ status = 'Found'; lines = [ordered]@{ 'vlite.dd009-transfer-report/1' = $runBReport } } }
        transferReport = @{ name = 'objects/0322103bf8a31b970920c9fa601fedfd0d1c24b56e517b9da0b1c120592d8ef5'; raw_sha256 = '0322103bf8a31b970920c9fa601fedfd0d1c24b56e517b9da0b1c120592d8ef5'
            byte_length = [long]1257; media_type = 'text/plain'; retention_revision = '"0x8DF55C256EAAA2B"' }
        foundation = [ordered]@{ result = 'CANDIDATE'; codes = @(); packet = $foundationRef; digest = ('d' * 64); binding = $stageBinding }
        writerImageCapacity = $capacity }
    notBeforeUtc = '2026-12-09T06:33:37Z'; bindingRef = $bindingRef
    successor = @{ fqdn = 'vha-s8-2ab6c08d5013-w0.internal.purplewave-414fdeaf.westus2.azurecontainerapps.io'; audience = 'vlite-s8-writer' } }
Same "$($runBReportBytes.Length) $(Get-VLiteS8Sha256 $runBReportBytes)" '1257 0322103bf8a31b970920c9fa601fedfd0d1c24b56e517b9da0b1c120592d8ef5' 'run B''s transfer-report line is its retained reference''s bytes'
$script:RunBState = $null
Same (Get-Failure { $script:RunBState = Assert-VLiteS8CampaignInputs $runBContext $campaignSeams }) '' 'run B''s inputs pass the check that refused them'
$runBState = $script:RunBState
Same ("$($runBState.routeReceiptDigest) $($runBState.key) $($runBState.operationId) $($runBState.lineage) $($runBState.appResourceId) " +
    "$($runBState.seedWindow.startUtc) $($runBState.seedWindow.endUtc)") ('659c06e53a40a8a6917c32c102bd0efcbc5b49ecaa0ccc15670f5fd77740b7c3 vlite-s8-2ab6c08d5013-bootstrap ' +
    "8c99bb76333b2c3f323809e5baf8123f 48eb73fb59dc0eeb $script:VLiteS8Root/providers/Microsoft.App/containerApps/vha-s8-2ab6c08d5013-w0 " +
    '2026-12-09T06:46:04+00:00 2026-12-09T06:46:59+00:00') 'what run B''s transfer derives: its route receipt, key, operation, lineage, app and seed window'
$runBRequest = New-VLiteS8CampaignTransferRequest $runBState.report $runBPlan $runBState.routeReceiptDigest $runBState.key
Same "$($runBRequest.Length) $(Get-VLiteS8Sha256 $runBRequest)" '1071 40d8a1666b9a68a1cbeababb036c550cbfe233038e60b795ec7342f360feca69' 'run B''s TransferRequest, byte for byte'
New-CampaignWorld $happy
$bad = New-CampaignContext
$bad.bindingRef = $null
$partial = [ordered]@{}
Refuses { Invoke-VLiteS8Campaign -Context $bad -Seams $campaignSeams -Result $partial } 'bindingRef' 'the campaign with a malformed input'
Assert ($script:CW.consoles.Count -eq 0 -and $script:CW.calls.Count -eq 0 -and $script:CW.gates.Count -eq 0 -and -not $partial.Contains('campaign')) 'a refused input sends nothing and fills no result'

# 27. -Mode Plan's campaign commands (the CI child's admission form, 2026-12-05): New-VLiteS8ArmCommand and
# New-VLiteS8UrlCommand entries, phase run, step the row, no body; the fault paths exactly Get-VLiteS8FaultActions';
# reads of w0 and gw only; each query by its URL template, a fixed set for the plan, which run time fills in.
$cmdPlan = Copy-Map $campaignPlan
$cmdPlan.logWorkspaceCustomerId = '3c9f2a7e-5b1d-4e8a-9f06-2d7b4c1e8a53'
$queryUrls = Get-VLiteS8CampaignQueryUrls $cmdPlan
$requestJobs = @(@($cmdPlan.resources) | Where-Object { $null -ne $_['requestStep'] })
$expectedNames = @('w0-console', 'w0-witness', 'w0-admission') + @(foreach ($entry in $requestJobs) {
        if ([Array]::IndexOf([string[]]@('xfer', 'stage'), [string]$entry['requestStep']) -ge 0) { "$($entry['name'])-refusal" }
        if ([Array]::IndexOf([string[]]@('work', 'stage', 'suffix'), [string]$entry['requestStep']) -ge 0) { "$($entry['name'])-output" } })
Same (@($queryUrls.Keys) -join ',') ($expectedNames -join ',') 'every query the campaign sends, by name, in send order'
Same (@($queryUrls.Keys) | Where-Object { $_ -cmatch '-(?:xfer|stage)-[0-9]+-refusal\z' }).Count 6 'xfer''s and stage''s three jobs each'
Same (@($queryUrls.Keys) | Where-Object { $_ -cmatch '-(?:work|stage|suffix)-[0-9]+-output\z' }).Count 9 'work''s, stage''s and the suffix''s three jobs each'
$timespan = '2026-12-05T10:00:00Z/2026-12-05T10:05:00Z'
$encodedSpan = ConvertTo-VLiteS8PercentEncoded $timespan
foreach ($pair in @(@('w0-console', @($script:VLiteS8CampaignMarkers.refusal, $script:VLiteS8CampaignMarkers.witness)),
        @('w0-witness', @($script:VLiteS8CampaignMarkers.witness)), @('w0-admission', @($script:VLiteS8CampaignMarkers.admission)))) {
    Same $queryUrls[$pair[0]].Replace($script:VLiteS8TimespanPlaceholder, $encodedSpan) (Get-VLiteS8LogUrl $cmdPlan.logWorkspaceCustomerId (Get-VLiteS8CampaignConsoleQuery $script:Fx.w0App $pair[1]) $timespan) "$($pair[0]), filled in, is the URL the campaign sends"
    Assert ($queryUrls[$pair[0]].EndsWith('&timespan=<timespan>', [StringComparison]::Ordinal) -and -not $queryUrls[$pair[0]].Contains('<execution>')) "$($pair[0]) leaves only its timespan to run time"
}
$xferJob0 = "vha-s8-$runId-drv-xfer-0"
$stageJob2 = "vha-s8-$runId-drv-stage-2"
$execution = "$xferJob0-q7r8s"
Same $queryUrls["$xferJob0-refusal"].Replace('<execution>', $execution).Replace('<timespan>', $encodedSpan) (Get-VLiteS8LogUrl $cmdPlan.logWorkspaceCustomerId (Get-VLiteS8CampaignStepRefusalQuery $xferJob0 $execution) $timespan) 'an xfer refusal read, filled in, is the URL the campaign sends'
$execution = "$stageJob2-k1l2m"
Same $queryUrls["$stageJob2-output"].Replace('<execution>', $execution).Replace('<timespan>', $encodedSpan) (Get-VLiteS8LogUrl $cmdPlan.logWorkspaceCustomerId (Get-VLiteS8LogQuery $stageJob2 $execution @('vlite.dd009-c4-stage/1')) $timespan) 'a stage output read, filled in, is the URL Read-VLiteS8StepOutput sends'
$workOutput = $queryUrls["vha-s8-$runId-drv-work-1-output"]
Assert ($workOutput.Contains((ConvertTo-VLiteS8PercentEncoded "'vlite.dd009-drv-work/1 '")) -and $queryUrls["vha-s8-$runId-drv-suffix-0-output"].Contains((ConvertTo-VLiteS8PercentEncoded "'vlite.dd009-drv-work/1 '"))) 'work and the suffix read the drv-work line'
foreach ($name in @($queryUrls.Keys)) {
    $url = $queryUrls[$name]
    Assert ($url.StartsWith("$script:VLiteS8LogHost/v1/workspaces/$($cmdPlan.logWorkspaceCustomerId)/query?query=", [StringComparison]::Ordinal) -and
        ([regex]::Matches($url, '<timespan>')).Count -eq 1 -and ([regex]::Matches($url, '<execution>')).Count -eq [int]($name -cnotmatch '\Aw0-')) "$name is a query of the run's workspace, its run-time parts placeholders"
}
Same (@((Get-VLiteS8CampaignQueryUrls $cmdPlan).Values) -join '|') (@($queryUrls.Values) -join '|') 'a pure function of the plan'
$otherPlan = Copy-Map $cmdPlan
$otherPlan.logWorkspaceCustomerId = '0d1e2f3a-4b5c-4d6e-8f70-8192a3b4c5d6'
Assert (@(@((Get-VLiteS8CampaignQueryUrls $otherPlan).Values) | Where-Object { $_.Contains('3c9f2a7e') }).Count -eq 0) 'the workspace is the plan''s'
# The commands.
$commands = Get-VLiteS8CampaignCommands $cmdPlan
$rowIds = [string[]]@((Get-VLiteS8Scenarios) | ForEach-Object { $_.id })
foreach ($command in $commands) {
    Assert ($command -is [Collections.IDictionary] -and [string]::Equals([string]$command.phase, 'run', [StringComparison]::Ordinal) -and
        [Array]::IndexOf($rowIds, [string]$command.step) -ge 0 -and -not $command.Contains('body') -and
        ($command.Contains('path') -xor $command.Contains('url'))) "a campaign command in the admission's form: $($command.method) $($command.path)$($command.url)"
}
$byStep = [ordered]@{}
foreach ($command in $commands) { if (-not $byStep.Contains($command.step)) { $byStep[$command.step] = 0 }; $byStep[$command.step]++ }
Same (@($byStep.Keys) -join ',') 'S8-03-authority-missing,S8-02,S8-03,S8-04,S8-01,campaign-driver' 'its rows, in evaluation order'
$servingUrls = [string[]]@($queryUrls['w0-witness'], $queryUrls['w0-admission'])
$servingCommands = @($commands | Where-Object { $_.Contains('url') -and [Array]::IndexOf($servingUrls, [string]$_.url) -ge 0 })
Same (@($servingCommands | ForEach-Object { "$($_.step) $($_.purpose) $([Array]::IndexOf($servingUrls, [string]$_.url))" }) -join '|') 'S8-03 console 0|S8-04 console 1' 'rows 9 and 10''s reads: the witness lines for S8-03, the S3 lines for S8-04'
Assert (@($servingCommands | Where-Object { ([string]$_.when).Contains('every 30 seconds') -and ([string]$_.when).Contains('at most 20 minutes') }).Count -eq 2) 'each polled every 30 seconds after T, at most 20 minutes'
$appApi = $script:VLiteS8ArmApi['Microsoft.App/containerApps']
$expectedPosts = @(foreach ($fault in $script:VLiteS8CampaignFaults) { foreach ($action in @(Get-VLiteS8FaultActions $cmdPlan ([ordered]@{ fault = $fault; target = 'w0' }))) { "S8-01 $fault $($action.path)" } })
Same (@($commands | Where-Object { $_.method -ceq 'POST' } | ForEach-Object { "$($_.step) $($_.purpose) $($_.path)" }) -join '|') ($expectedPosts -join '|') 'the fault POSTs: exactly Get-VLiteS8FaultActions'' paths, <revision> and all'
Same (@($commands | Where-Object { $_.method -ceq 'POST' }).Count) 5 'three restarts, a deactivate and an activate'
$armGets = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
foreach ($command in @($commands | Where-Object { $_.method -ceq 'GET' -and $_.Contains('path') })) { $null = $armGets.Add([string]$command.path) }
$expectedGets = [Collections.Generic.List[string]]::new()
foreach ($role in 'w0', 'gw') {
    $expectedGets.Add((Get-VLiteS8ArmExactPath $script:Fx.ids.apps[$role]))
    $expectedGets.Add("$($script:Fx.ids.apps[$role])/revisions?api-version=$appApi")
    $expectedGets.Add("$($script:Fx.ids.apps[$role])/revisions/<revision>/replicas?api-version=$appApi")
}
foreach ($entry in $requestJobs) { $expectedGets.Add((Get-VLiteS8ArmJobPath $entry['id'] 'executions')) }
$sortedGets = [string[]]@($armGets); [Array]::Sort($sortedGets, [StringComparer]::Ordinal)
$sortedExpected = [string[]]$expectedGets.ToArray(); [Array]::Sort($sortedExpected, [StringComparer]::Ordinal)
Same ($sortedGets -join '|') ($sortedExpected -join '|') 'the ARM reads: w0''s and gw''s app, revisions and replicas, and each request job''s executions, no other'
$listedQueries = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
foreach ($command in @($commands | Where-Object { $_.Contains('url') -and $_.method -ceq 'GET' -and $_.purpose -cne 'readback' })) { $null = $listedQueries.Add([string]$command.url) }
$sortedQueries = [string[]]@($listedQueries); [Array]::Sort($sortedQueries, [StringComparer]::Ordinal)
$sortedTemplates = [string[]]@($queryUrls.Values); [Array]::Sort($sortedTemplates, [StringComparer]::Ordinal)
Same ($sortedQueries -join '|') ($sortedTemplates -join '|') 'every query template is listed, and no other query'
$publishes = @($commands | Where-Object { $_.Contains('url') -and -not $_.url.StartsWith($script:VLiteS8LogHost, [StringComparison]::Ordinal) })
Same (@($publishes | ForEach-Object { "$($_.method) $($_.purpose) $($_.object)" }) -join '|') ('PUT publish the transfer request|GET readback |PUT publish the successor route|GET readback |' +
    'PUT publish the reservation claim|GET readback ') 'the retention''s three publishes, the suffix-live stage''s reservation claim included, and their readbacks (N8)'
Assert (@($publishes | Where-Object { $_.method -ceq 'PUT' -and (ConvertTo-VLiteS8Canonical $_.headers) -cne '{"If-None-Match":"*"}' }).Count -eq 0) 'each publish is create-only'

Exit-VLiteS8AzGuard $azGuard
Write-Output "s8-campaign: $script:Checks checks passed; amendment A pins $script:AmendmentA"
