#Requires -Version 5.1
param([switch]$Mutants, [switch]$RedFirst, [string]$ModulePath = '')
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 's8-az-guard.test-helper.ps1')
$azGuard = Enter-VLiteS8AzGuard
if ($ModulePath.Length -eq 0) { $ModulePath = Join-Path $PSScriptRoot 's8-rehearsal.ps1' }
$utf8 = [Text.UTF8Encoding]::new($false, $true)
$script:Checks = 0

function Assert-R($Value, [string]$Label) {
    $script:Checks++
    if (-not $Value) { throw "assertion: $Label" }
}
function Same-R($Actual, $Expected, [string]$Label) {
    Assert-R ([string]::Equals([string]$Actual, [string]$Expected, [StringComparison]::Ordinal)) "$Label (got '$Actual', expected '$Expected')"
}
function Refuses-R([scriptblock]$Action, [string]$Message, [string]$Label) {
    $got = ''
    try { $null = & $Action } catch { $got = $_.Exception.Message }
    Same-R $got $Message $Label
}

# Each anchor must occur once. Mutants run on disk copies, in fresh processes of the current shell.
$mutations = [ordered]@{
    R00 = @('# -Mode Rehearsal''s work, offline-testable: every live part is a seam.',
        '# -Mode Rehearsal''s work, comment-only control: every live part is a seam.')
    R01 = @('$admitted = [long]$elapsed -lt [long]$ActiveSeconds', '$admitted = [long]$elapsed -le [long]$ActiveSeconds')
    R02 = @('if (-not $admitted) { throw $stop }', '')
    R03 = @('if (-not $Approval -and [string]::Equals($Message, $script:VLiteS8NoPolicyCheckpoint',
        'if ([string]::Equals($Message, $script:VLiteS8NoPolicyCheckpoint')
    R04 = @('if ($Approval -and [string]::Equals($Message, $script:VLiteS8AfterFoundation',
        'if ([string]::Equals($Message, $script:VLiteS8AfterFoundation')
    R05 = @('if ([string]::Equals([string]$c4[''result''], ''CANDIDATE'', [StringComparison]::Ordinal) -and $c4Codes.Count -eq 0) { $stop.planned = $true }',
        'if ($true) { $stop.planned = $true }')
    R06 = @('$runProbes = $stop.planned', '$runProbes = $true')
    R07 = @('if (-not $AttestExclusiveResourceGroup) { throw $script:VLiteS8RehearsalAttestRefusal }', '')
    R08 = @('if (-not [string]::Equals([IO.Path]::GetFileName($full), $RunId, [StringComparison]::Ordinal)) { throw $Refusal }', '')
    R09 = @('try { $full = Assert-VLiteS8EvidenceFolderAdmitted -Path $InputRoot } catch { throw $Refusal }', '$full = [IO.Path]::GetFullPath($InputRoot)')
    R10 = @('if ([IO.File]::Exists($path) -or [IO.Directory]::Exists($path)) { throw $script:VLiteS8RehearsalRerunRefusal }', '')
    R11 = @('(Test-Path -LiteralPath $LedgerPath)', '$false')
    R12 = @('if (-not $validation[''Valid'']) { throw (@($validation[''Reasons'']) -join ''; '') }', '')
    R13 = @('$go = & $seam[''Go''] ([string]$Inputs[''candidateSha'']) (& $seam[''Clock''])', '$go = $null')
    R14 = @('-not [string]::Equals((Get-VLiteS8Sha256 $bytes), [string]$Plan[''baseline''][''sha256''], [StringComparison]::Ordinal)', '$false')
    R15 = @('AllowNoProducerPolicy = (-not $approval)', 'AllowNoProducerPolicy = $true')
    R16 = @('StepGate = $gate;', 'StepGate = { param($Step) };')
    R17 = @('$Record.phase2ResultSha256 = Write-VLiteS8RehearsalJson $folder $script:VLiteS8RehearsalResultName $result',
        '$Record.phase2ResultSha256 = $null')
    R18 = @('& $gate ''c4''', '$null = 0')
    R19 = @('& $gate ''probes''', '$null = 0')
    R20 = @('if (& $seam[''ExportRequired''] $result[''plan''] $ledger $folder) {', 'if ($true) {')
    R21 = @('$ended = Test-VLiteS8RehearsalExecutionsEnded $ledger', '$ended = $true')
    R22 = @('[Array]::IndexOf([string[]]$script:VLiteS8ArmExecutionEnded, [string]$status) -lt 0', '$false')
    R23 = @('-not [IO.File]::Exists($LedgerPath)', '$false')
    R24 = @('if (-not ([IO.Directory]::Exists($path) -or [IO.File]::Exists($path))) {', 'if ($true) {')
    R25 = @('$export[''manifestSha256''] -cnotmatch ''\A[0-9a-f]{64}\z''', '$false')
    R26 = @('return [long][Math]::Floor([double]$Value)', 'return [long][Math]::Ceiling([double]$Value)')
    R27 = @('$message = $script:VLiteS8RehearsalNoReturn', '$message = $script:VLiteS8NoPolicyCheckpoint')
    R28 = @('$Transport $export $folder $ended $ended', '$Transport $null $folder $ended $ended')
    R29 = @('$name = ''safety-probe-'' +', '$name = ''probe-'' +')
    R30 = @('[Array]::IndexOf([string[]]$script:VLiteS8RehearsalSeamNames, [string]$key) -lt 0 -or ', '')
    R31 = @('if ($Value -is [Collections.IList]) {', 'if ($false) {')
    R32 = @('if ($Value -is [DateTime] -or $Value -is [DateTimeOffset]) {', 'if ($Value -is [DateTimeOffset]) {')
    R33 = @('if ([long]$Budget[0] -lt 0 -or [int]$Depth -gt 64) {', 'if ([long]$Budget[0] -lt 0 -or [int]$Depth -gt 65) {')
    R34 = @('$map = [Collections.Specialized.OrderedDictionary]::new([StringComparer]::Ordinal)', '$map = [ordered]@{}')
    R35 = @('$counter.calls++; ', '')
    R36 = @('if ($Value -is [byte[]]) {', 'if ($false) {')
    R37 = @('if ($null -ne $Seams -and $Seams.Contains($seam)) { continue }', 'if ($false) { continue }')
    R38 = @('if (-not $parameters.ContainsKey($parameter)) {', 'if ($false) {')
    R39 = @('Assert-VLiteS8RehearsalWired $Seams $script:VLiteS8RehearsalNeeds', '$null = 0')
    R40 = @('$Transport $export $folder $ended $ended', '$Transport $export $folder $true $true')
    R41 = @('$ledger $folder) {', '$ledger $null) {')
    # Pre-go lane 3's F1: planned only for CANDIDATE with no finding, compared ordinally, and both named in the reason.
    R42 = @('[string]::Equals([string]$c4[''result''], ''CANDIDATE'', [StringComparison]::Ordinal) -and $c4Codes', '$c4Codes')
    R43 = @(' -and $c4Codes.Count -eq 0) { $stop.planned = $true }', ') { $stop.planned = $true }')
    R44 = @('''CANDIDATE'', [StringComparison]::Ordinal) -and', '''CANDIDATE'', [StringComparison]::OrdinalIgnoreCase) -and')
    R45 = @('-f [string]$c4[''result''], $listed)', '-f '''', $listed)')
    R46 = @('$listed = ''no finding''', '$listed = ''''')
    # Pre-go lane 1's F5: an unpersisted result makes the stop unplanned, and the command line's success needs both hashes.
    R47 = @('if ($persisted -and [string]::Equals($stop.kind, ''checkpoint''', 'if ([string]::Equals($stop.kind, ''checkpoint''')
    R48 = @('} elseif ($persisted -and [string]::Equals($stop.kind, ''foundation''', '} elseif ([string]::Equals($stop.kind, ''foundation''')
    R49 = @('$outcome.reasons += @($_.Exception.Message, $script:VLiteS8RehearsalResultStop)', '$outcome.reasons += @($_.Exception.Message)')
    R50 = @('if ($Result[$name] -isnot [string] -or $Result[$name] -cnotmatch ''\A[0-9a-f]{64}\z'') { return $false }',
        'if ($Result[$name] -isnot [string]) { return $false }')
    R51 = @('foreach ($name in ''phase2Result'', ''rehearsal'') {', 'foreach ($name in ''phase2Result'') {')
    R52 = @('-not [string]::Equals($Result[$name], $expected[$name], [StringComparison]::Ordinal)',
        '-not [string]::Equals($Result[$name], $expected[$name], [StringComparison]::OrdinalIgnoreCase)')
    # Pre-go lane 1's F1: the senders and phase 2's run-actor probe are bound to Rehearsal and the candidate.
    R53 = @('$built = @(& $seam[''Senders''] ''Rehearsal'' $candidate)', '$built = @(& $seam[''Senders''])')
    R54 = @('Senders = $senders; ActorProbe = $actorProbe; Clock', 'Senders = $senders; Clock')
    R55 = @('$actorProbe = { & $liveProbe ''Rehearsal'' $candidate }.GetNewClosure()', '$actorProbe = { & $liveProbe ''Image'' $candidate }.GetNewClosure()')
    # R2b finding 4 and lane 1's F6, wired: the eligibility for the stop's own verdict and message, handed to the probes and
    # withdrawn after, and the window's gate before each target.
    R56 = @('if ([string]::Equals($stop.kind, ''checkpoint'', [StringComparison]::Ordinal)) { $verdict = $c4 }', 'if ($false) { $verdict = $c4 }')
    R57 = @('-StopMessage $message -C4 $verdict', '-StopMessage $script:VLiteS8AfterFoundation -C4 $verdict')
    R58 = @('{ param($Target) & $gate (''probe-target-'' + [string]$Target[''index'']) }', '{ param($Target) }')
    R59 = @('} finally { Revoke-VLiteS8ProbeEligibility $eligibility }', '} finally { }')
    R60 = @('-Persist $Persist -TargetGate $TargetGate)', '-Persist $Persist -TargetGate { param($Target) })')
    R61 = @('-Ledger $Ledger -Eligibility $Eligibility', '-Ledger $Ledger -Eligibility $null')
    R62 = @('$targetGate $eligibility', '$targetGate $null')
    R63 = @('$Record.probes.eligibility = [string]$eligibility[''stop'']', '$null = 0')
    # Coordinator N3: the probes' functions must take what the rehearsal passes them, and the eligibility is always checked.
    R64 = @('Rehearsal = @(''New-VLiteS8ProbeEligibility'', ''Revoke-VLiteS8ProbeEligibility'') }', 'Rehearsal = @() }')
    R65 = @('''Invoke-VLiteS8SafetyProbes'' = @(''Plan'', ''Ledger'', ''Seams'', ''Eligibility'')', '''Invoke-VLiteS8SafetyProbes'' = @(''Plan'', ''Ledger'', ''Seams'')')
    R66 = @('''New-VLiteS8SafetyProbeSeams'' = @(''Transport'', ''Persist'', ''TargetGate'')', '''New-VLiteS8SafetyProbeSeams'' = @(''Transport'', ''Persist'')')
    R67 = @('$wanted = $script:VLiteS8RehearsalParameters[[string]$name]', '$wanted = $null')
    # Pre-go lane 1, F4: the folder is admitted as its creation admits it (not only its ACL), and the ledger is in it.
    R68 = @('try { $full = Assert-VLiteS8EvidenceFolderAdmitted -Path $InputRoot } catch { throw $Refusal }',
        'if (-not (Test-VLiteS8EvidenceDirectory -Path $InputRoot)) { throw $Refusal }; $full = [IO.Path]::GetFullPath($InputRoot).TrimEnd([char[]]@(''\'', ''/''))')
    R69 = @('$LedgerPath = Assert-VLiteS8RunFile $folder $LedgerPath $script:VLiteS8RehearsalLedgerFolderRefusal', '$null = 0')
    # Lane 3 (batch 73): the C4 adapter's shape checks.
    R70 = @('if ($evaluation -isnot [Collections.IDictionary] -or $evaluation[''result''] -isnot [string] -or', 'if ($evaluation[''result''] -isnot [string] -or')
    R71 = @('[Array]::IndexOf([string[]]$script:VLiteS8RehearsalC4Results, [string]$evaluation[''result'']) -lt 0 -or', '$false -or')
    R72 = @('[Array]::IndexOf([string[]]$script:VLiteS8RehearsalC4Results, [string]$evaluation[''result'']) -lt 0 -or',
        '$script:VLiteS8RehearsalC4Results -notcontains [string]$evaluation[''result''] -or')
    R73 = @('$evaluation[''findings''] -isnot [Collections.IList]) {', '$false) {')
    R74 = @('if ($finding -isnot [Collections.IDictionary] -or $finding[''code''] -isnot [string]', 'if ($finding[''code''] -isnot [string]')
    R75 = @(' -or [string]::IsNullOrEmpty($finding[''code''])) {', ') {')
    R76 = @('if (-not $codes.Contains([string]$finding[''code''])) { $codes.Add([string]$finding[''code'']) }', '$codes.Add([string]$finding[''code''])')
}

$temp = [IO.Path]::GetTempPath().TrimEnd([char[]]@('\', '/'))
$scratch = Join-Path $temp ('vlite-s8-rehearsal-' + [Guid]::NewGuid().ToString('N'))
$null = [IO.Directory]::CreateDirectory($scratch)
try {
    if ($Mutants -or $RedFirst) {
        $source = [IO.File]::ReadAllText($ModulePath)
        $shell = (Get-Process -Id $PID).Path
        $names = @()
        if ($RedFirst) { $names += 'red-first' }
        if ($Mutants) { $names += @($mutations.Keys) }
        foreach ($name in $names) {
            if ([string]::Equals($name, 'red-first', [StringComparison]::Ordinal)) {
                $changed = $source + @'

function Invoke-VLiteS8Rehearsal {
    param($Inputs, [string]$InputRoot, $LocalState, $Transport, [string]$LedgerPath, [string]$BaselinePath,
        [switch]$AttestExclusiveResourceGroup, $Seams, $Record)
    return [ordered]@{ status = 'S8_REHEARSAL_STOPPED'; stop = 'planned'; probes = 'done'; cleanup = 'done'; reasons = @() }
}
'@
            } else {
                $pair = $mutations[$name]
                $at = $source.IndexOf($pair[0], [StringComparison]::Ordinal)
                if ($at -lt 0 -or $source.IndexOf($pair[0], $at + 1, [StringComparison]::Ordinal) -ge 0) {
                    throw "Mutant anchor must occur exactly once: $name"
                }
                $changed = $source.Replace($pair[0], $pair[1])
            }
            $copy = Join-Path $PSScriptRoot ("zz-mutant-$name-" + [Guid]::NewGuid().ToString('N') + '.ps1')
            [IO.File]::WriteAllText($copy, $changed, $utf8)
            try {
                $tokens = $null
                $parseErrors = $null
                $null = [Management.Automation.Language.Parser]::ParseFile($copy, [ref]$tokens, [ref]$parseErrors)
                if ($parseErrors.Count -gt 0) { throw "Mutant did not parse: $name" }
                $ErrorActionPreference = 'Continue'
                $output = @(& $shell -NoProfile -NonInteractive -ExecutionPolicy Bypass -File $PSCommandPath -ModulePath $copy 2>&1 |
                    ForEach-Object { [string]$_ })
                $code = $LASTEXITCODE
                $ErrorActionPreference = 'Stop'
            } finally { [IO.File]::Delete($copy) }
            $text = $output -join "`n"
            if ([string]::Equals($name, 'R00', [StringComparison]::Ordinal)) {
                if ($code -ne 0 -or -not ($text -cmatch 's8-rehearsal: [0-9]+ checks passed')) { throw "R00 control failed: $text" }
                Write-Output "R00 SURVIVED ($($output[-1]))"
            } else {
                if ($code -eq 0 -or -not $text.Contains('assertion:')) { throw "$name was not killed by a suite assertion: $text" }
                Write-Output "$name KILLED"
            }
        }
        if ($RedFirst) { Write-Output 's8-rehearsal red-first: the always-planned stub failed the suite' }
        Exit-VLiteS8AzGuard $azGuard
        if ($Mutants) { Write-Output "s8-rehearsal mutants: $($mutations.Count - 1) killed, R00 survived" }
        return
    }

    . $ModulePath
    $privateRoot = New-VLiteS8EvidenceRoot -Parent $scratch -Name 'runs'
    $script:RunCounter = 0
    $checkpoint = $script:VLiteS8NoPolicyCheckpoint
    $afterFoundation = $script:VLiteS8AfterFoundation
    $windowStart = [DateTime]::new(2026, 12, 5, 10, 0, 0, [DateTimeKind]::Utc)
    # Phase 2's ledger is a file in the run folder (section 7; pre-go lane 1, F4).
    $ledgerName = 'phase2-ledger.ndjson'

    function New-Run([string]$Captured = '2026-12-05T10:00:00.0000000+00:00') {
        # A fresh run folder named by a fresh run ID, its baseline, a ledger path in it that doesn't exist yet, and the inputs.
        $script:RunCounter++
        $runId = '0123456789' + $script:RunCounter.ToString('x2', [Globalization.CultureInfo]::InvariantCulture)
        $folder = New-VLiteS8EvidenceDirectory -Root $privateRoot -RunId $runId
        $baselinePath = Join-Path $scratch "baseline-$runId.json"
        $bytes = $utf8.GetBytes('{"capturedAtUtc":"' + $Captured + '","inventory":{},"planSha256":"' + ('b' * 64) +
            '","runId":"' + $runId + '","schema":"vlite.s8-baseline/1"}' + "`n")
        [IO.File]::WriteAllBytes($baselinePath, $bytes)
        $plan = @{ runId = $runId; planSha256 = ('b' * 64); baseline = @{ sha256 = (Get-VLiteS8Sha256 $bytes) } }
        $inputs = [ordered]@{ runId = $runId; candidateSha = ('c' * 40); limits = [ordered]@{ activeSeconds = 28800; cleanupSeconds = 7200 } }
        return @{ RunId = $runId; Folder = $folder; Baseline = $baselinePath; Ledger = (Join-Path $folder $ledgerName)
            Plan = $plan; Inputs = $inputs }
    }

    function New-State($Run, [hashtable]$Options) {
        $state = @{ Log = [Collections.Generic.List[string]]::new(); Now = $windowStart.AddSeconds(3600); Plan = $Run.Plan
            Validation = @{ Valid = $true; Reasons = @() }; GoThrow = $null; Senders = @{ Log = { 'log' }; Evidence = { 'evidence' } }
            PhaseSteps = @('start', 'provision', 'seed', 'binding', 'control', 'checkpoint'); WriteLedger = $true; ReachReady = $true
            ArmCalls = 2; AdvanceAfter = 0; Return = $false; StopMessage = $checkpoint; ExtraResult = @{}
            C4Result = [ordered]@{ scans = 5; result = 'CANDIDATE'; codes = [string[]]@() }; C4Throw = $null
            ProbeRecords = @([ordered]@{ type = 'Microsoft.App/jobs'; kind = 'IfNoneMatch'; outcome = 'honoured' },
                [ordered]@{ type = 'Microsoft.App/jobs'; kind = 'IfMatch'; outcome = 'honoured' })
            ProbeThrow = $null; Ledger = @([ordered]@{ executionStatus = 'Succeeded' }, [ordered]@{ executionStatus = $null })
            ExportRequired = $true; ExportResult = $null; CleanupThrow = $null; CleanupAdvance = 60; SenderArgs = $null
            PhaseArgs = $null; C4Args = $null; ProbeArgs = $null; ExportRequiredArgs = $null; ExporterArgs = $null; CleanupArgs = $null
            Foundation = [ordered]@{ result = 'CANDIDATE'; codes = [string[]]@() }; ProbeAdvance = 0 }
        foreach ($key in $Options.Keys) { $state[$key] = $Options[$key] }
        return $state
    }

    function New-Seams($State) {
        $s = $State
        # Phase 2 keeps its CANDIDATE foundation in its result before it throws the foundation's stop.
        $foundationStop = $afterFoundation
        return @{
            Validate = { param($Inputs, $InputRoot, $LocalState) $s.Log.Add('validate'); $s.Validation }.GetNewClosure()
            Plan = { param($Inputs, $InputRoot) $s.Log.Add('plan'); $s.Plan }.GetNewClosure()
            Go = {
                param([string]$Head, $Now)
                $s.Log.Add('go')
                if ($null -ne $s.GoThrow) { throw $s.GoThrow }
                return [ordered]@{ go = $Head; at = $Now.ToString('o') }
            }.GetNewClosure()
            Clock = { $s.Now }.GetNewClosure()
            Sleep = { param($Seconds) $s.Log.Add("sleep $Seconds") }.GetNewClosure()
            Senders = { param([string]$GoMode, [string]$CandidateSha) $s.Log.Add('senders'); $s.SenderArgs = "$GoMode $CandidateSha"; $s.Senders }.GetNewClosure()
            PhaseTwo = {
                param([hashtable]$Arguments)
                $s.Log.Add('phase2')
                $s.PhaseArgs = $Arguments
                $Arguments.Result.plan = $s.Plan
                foreach ($key in $s.ExtraResult.Keys) { $Arguments.Result[$key] = $s.ExtraResult[$key] }
                if ($s.WriteLedger) { [IO.File]::WriteAllText($Arguments.LedgerPath, "{}`n") }
                for ($i = 0; $i -lt $s.ArmCalls; $i++) { $null = & $Arguments.Transport @{ action = 'GetExact' } }
                foreach ($step in $s.PhaseSteps) { & $Arguments.StepGate $step }
                if ($s.ReachReady) { $Arguments.Result.evidenceReady = @{ polls = 1 } }
                $s.Now = $s.Now.AddSeconds($s.AdvanceAfter)
                if ($s.Return) { return }
                if ([string]::Equals([string]$s.StopMessage, $foundationStop, [StringComparison]::Ordinal) -and $null -ne $s.Foundation) {
                    $Arguments.Result.foundation = $s.Foundation
                }
                throw $s.StopMessage
            }.GetNewClosure()
            C4 = {
                param($Inputs, $Result, [string]$LedgerPath, $Transport, $EvidenceSend, $Sleep)
                $s.Log.Add('c4')
                $s.C4Args = @{ Result = $Result; LedgerPath = $LedgerPath; EvidenceSend = $EvidenceSend; Sleep = $Sleep }
                if ($null -ne $s.C4Throw) { throw $s.C4Throw }
                return $s.C4Result
            }.GetNewClosure()
            Probes = {
                param($Plan, $Ledger, $Transport, $Persist, $TargetGate, $Eligibility)
                $s.Log.Add('probes')
                $s.ProbeArgs = @{ Plan = $Plan; Ledger = $Ledger; TargetGate = $TargetGate; Eligibility = $Eligibility
                    Live = ($null -ne (Get-VLiteS8ProbeEligibilityState $Eligibility)) }
                $null = & $Transport @{ action = 'GetExact' }
                # As the runner does: the gate before each target, here one record per target.
                $index = 0
                foreach ($record in $s.ProbeRecords) {
                    $index++
                    & $TargetGate ([ordered]@{ index = $index; type = [string]$record['type']; id = "/fixture/target-$index" })
                    $null = & $Persist $record
                    $s.Now = $s.Now.AddSeconds($s.ProbeAdvance)
                }
                if ($null -ne $s.ProbeThrow) { throw $s.ProbeThrow }
            }.GetNewClosure()
            ReadLedger = { param([string]$Path, $Plan) $s.Log.Add('ledger'); return ,@($s.Ledger) }.GetNewClosure()
            ExportRequired = {
                param($Plan, $Ledger, [string]$EvidenceDirectory)
                $s.Log.Add('required')
                $s.ExportRequiredArgs = @{ EvidenceDirectory = $EvidenceDirectory }
                $s.ExportRequired
            }.GetNewClosure()
            Exporter = {
                param($Target, [string]$OutputRoot)
                $s.Log.Add('export')
                $s.ExporterArgs = @{ Target = $Target; OutputRoot = $OutputRoot }
                if ($null -ne $s.ExportResult) { return $s.ExportResult }
                $directory = Join-Path $OutputRoot 's8-evidence-export'
                $null = [IO.Directory]::CreateDirectory($directory)
                $manifest = Join-Path $directory 'manifest.json'
                [IO.File]::WriteAllText($manifest, '{"schema":"vlite.s8-evidence-export/1"}')
                return [ordered]@{ manifestPath = $manifest; manifestSha256 = (Get-VLiteS8Sha256 ([IO.File]::ReadAllBytes($manifest)))
                    blobs = 2; bytes = 10 }
            }.GetNewClosure()
            Cleanup = {
                param($Plan, [string]$LedgerPath, [string]$BaselinePath, $Transport, $Export, [string]$EvidenceDirectory,
                    [bool]$ProcessesStopped, [bool]$HandlesClosed)
                $s.Log.Add('cleanup')
                $s.CleanupArgs = @{ Plan = $Plan; LedgerPath = $LedgerPath; BaselinePath = $BaselinePath; Export = $Export
                    EvidenceDirectory = $EvidenceDirectory; ProcessesStopped = $ProcessesStopped; HandlesClosed = $HandlesClosed }
                $s.Now = $s.Now.AddSeconds($s.CleanupAdvance)
                if ($null -ne $s.CleanupThrow) { throw $s.CleanupThrow }
                return [ordered]@{ removed = @('job', 'app'); elapsedSeconds = 3 }
            }.GetNewClosure()
        }
    }

    function Invoke-Case([hashtable]$Options = @{}, [scriptblock]$Prepare = $null, [switch]$NoAttest, [string[]]$Drop = @(),
        [scriptblock]$Transport = { param($Request) $null }) {
        $run = New-Run
        $state = New-State $run $Options
        if ($null -ne $Prepare) { & $Prepare $run $state }
        $record = [ordered]@{}
        $outcome = $null
        $failure = ''
        $seams = New-Seams $state
        foreach ($name in $Drop) { $seams.Remove($name) }
        try {
            $outcome = Invoke-VLiteS8Rehearsal -Inputs $run.Inputs -InputRoot $run.Folder -LocalState @{} -Transport $Transport `
                -LedgerPath $run.Ledger -BaselinePath $run.Baseline -AttestExclusiveResourceGroup:(-not $NoAttest) -Seams $seams -Record $record
        } catch { $failure = $_.Exception.Message }
        return @{ Run = $run; State = $state; Outcome = $outcome; Record = $record; Failure = $failure }
    }

    function Read-Json([string]$Path) { return (ConvertFrom-VLiteS8Json ([IO.File]::ReadAllText($Path))) }
    function Get-Names([string]$Folder) {
        $names = @([IO.Directory]::GetFileSystemEntries($Folder) | ForEach-Object { [IO.Path]::GetFileName($_) })
        [Array]::Sort([string[]]$names, [StringComparer]::Ordinal)
        return ($names -join ',')
    }

    # Start with a refusal, so an always-planned stub fails for the intended reason.
    $case = Invoke-Case -NoAttest
    Same-R $case.Failure $script:VLiteS8RehearsalAttestRefusal 'the attestation is required first'
    Same-R ($case.State.Log -join ',') '' 'nothing runs before the attestation'
    Same-R (Get-Names $case.Run.Folder) '' 'a refusal writes nothing'

    # Refusals before phase 2: none reaches phase 2 or writes into the run folder.
    $refusals = @(
        @('ordinary folder', $script:VLiteS8RehearsalFolderRefusal, { param($run, $state) $run.Folder = $scratch }),
        @('ordinary folder named by the run', $script:VLiteS8RehearsalFolderRefusal, {
                param($run, $state)
                $run.Folder = [IO.Directory]::CreateDirectory((Join-Path $scratch $run.RunId)).FullName
            }),
        @('misnamed folder', $script:VLiteS8RehearsalFolderRefusal, { param($run, $state) $run.Inputs.runId = 'ffffffffffff' }),
        # Pre-go lane 1, F4: admission checks the folder as its creation does, so a private folder that a checkout now
        # holds, or one spelled other than its full path, refuses too.
        @('private folder in a checkout', $script:VLiteS8RehearsalFolderRefusal, {
                param($run, $state) $null = [IO.Directory]::CreateDirectory((Join-Path $run.Folder '.git'))
            }),
        @('private folder with a trailing separator', $script:VLiteS8RehearsalFolderRefusal, { param($run, $state) $run.Folder = $run.Folder + '\' }),
        @('rerun with a result', $script:VLiteS8RehearsalRerunRefusal, { param($run, $state) [IO.File]::WriteAllText((Join-Path $run.Folder 'phase2-result.json'), '{}') }),
        @('rerun with a record', $script:VLiteS8RehearsalRerunRefusal, { param($run, $state) [IO.File]::WriteAllText((Join-Path $run.Folder 'rehearsal.json'), '{}') }),
        @('existing ledger', $script:VLiteS8RehearsalLedgerRefusal, { param($run, $state) [IO.File]::WriteAllText($run.Ledger, "{}`n") }),
        @('empty ledger path', $script:VLiteS8RehearsalLedgerRefusal, { param($run, $state) $run.Ledger = '' }),
        # Pre-go lane 1, F4: the ledger is a file directly in the run folder.
        @('ledger outside the run folder', $script:VLiteS8RehearsalLedgerFolderRefusal, {
                param($run, $state) $run.Ledger = Join-Path $scratch "ledger-$($run.RunId).ndjson"
            }),
        @('ledger in a folder inside the run folder', $script:VLiteS8RehearsalLedgerFolderRefusal, {
                param($run, $state) $run.Ledger = Join-Path (Join-Path $run.Folder 'sub') $ledgerName
            }),
        @('invalid inputs', 'reason one; reason two', { param($run, $state) $state.Validation = @{ Valid = $false; Reasons = @('reason one', 'reason two') } }),
        @('malformed validation', 's8_rehearsal_refused: validation', { param($run, $state) $state.Validation = 'yes' }),
        @('go refusal', 's8_go_refused: expired', { param($run, $state) $state.GoThrow = 's8_go_refused: expired' }),
        @('baseline mismatch', 'baseline file is not the phase-1 baseline the image receipt binds', { param($run, $state) $state.Plan = @{ runId = $run.RunId; baseline = @{ sha256 = ('0' * 64) } } }),
        @('zero active seconds', 's8_rehearsal_refused: limits.activeSeconds', { param($run, $state) $run.Inputs.limits.activeSeconds = 0 }),
        @('text active seconds', 's8_rehearsal_refused: limits.activeSeconds', { param($run, $state) $run.Inputs.limits.activeSeconds = '28800' }),
        @('missing cleanup seconds', 's8_rehearsal_refused: limits.cleanupSeconds', { param($run, $state) $run.Inputs.limits.Remove('cleanupSeconds') }),
        @('malformed senders', 'phase 2 needs its log and evidence senders', { param($run, $state) $state.Senders = @{ Log = { } } })
    )
    foreach ($item in $refusals) {
        $case = Invoke-Case -Prepare $item[2]
        Same-R $case.Failure $item[1] "refusal: $($item[0])"
        Assert-R (-not $case.State.Log.Contains('phase2')) "refusal before phase 2: $($item[0])"
        if (-not [string]::Equals($item[0], 'ordinary folder', [StringComparison]::Ordinal) -and $item[0] -cnotmatch '\Arerun') {
            # Only what the case itself put there.
            $left = ''
            if ($item[0] -ceq 'existing ledger') { $left = $ledgerName }
            elseif ($item[0] -ceq 'private folder in a checkout') { $left = '.git' }
            Same-R (Get-Names $case.Run.Folder) $left "nothing written: $($item[0])"
        }
    }
    $case = Invoke-Case -Prepare { param($run, $state) $run.Inputs = 'not a map' }
    Same-R $case.Failure $script:VLiteS8RehearsalFolderRefusal 'inputs must be a map'
    $bad = New-Run '2026-12-05 10:00:00'
    $badState = New-State $bad @{}
    $failure = ''
    try { $null = Invoke-VLiteS8Rehearsal -Inputs $bad.Inputs -InputRoot $bad.Folder -LocalState @{} -Transport { } -LedgerPath $bad.Ledger `
            -BaselinePath $bad.Baseline -AttestExclusiveResourceGroup -Seams (New-Seams $badState) } catch { $failure = $_.Exception.Message }
    Same-R $failure 's8_rehearsal_refused: the baseline''s capturedAtUtc is not a round-trip time' 'capturedAtUtc is a round-trip time'
    Refuses-R { Get-VLiteS8RehearsalSeams @{ Bogus = { } } } 's8_rehearsal_refused: seam Bogus' 'unknown seam'
    Refuses-R { Get-VLiteS8RehearsalSeams @{ Clock = 'now' } } 's8_rehearsal_refused: seam Clock' 'a seam must be a script block'
    Same-R (@((Get-VLiteS8RehearsalSeams @{}).Keys) -join ',') 'Validate,Plan,Go,Clock,Sleep,Senders,PhaseTwo,C4,Probes,ReadLedger,ExportRequired,Exporter,Cleanup' 'the seams'
    # T2-2 (coordinator, batch 73): the rehearsal's own live defaults refuse in process, where only the command line sets
    # the live switch, before any request: phase 2's senders, and the exporter through the export's reader.
    $t2Seams = Get-VLiteS8RehearsalSeams @{}
    Refuses-R { & $t2Seams['Senders'] 'Rehearsal' ('c' * 40) } 's8_live_refused: the log sender (only the command line runs a live default)' 'the default senders refuse in process'
    $t2Out = Join-Path $scratch 't2-export'
    $null = [IO.Directory]::CreateDirectory($t2Out)
    Refuses-R { & $t2Seams['Exporter'] @{ account = 'vhas8123456abcdef'; container = 's8-evidence'; prefix = 's8/' } $t2Out } `
        's8_live_refused: the evidence export''s reader (only the command line runs a live default)' 'the default exporter refuses in process'

    # Before phase 2, each live function a default seam calls must exist, and phase 2 must take the gate and attestation.
    $needs = [ordered]@{ Cleanup = @('Invoke-VLiteS8NoSuchCleanup'); Probes = @('Invoke-VLiteS8NoSuchProbe', 'Test-VLiteS8Inputs') }
    Refuses-R { Assert-VLiteS8RehearsalWired @{} $needs } 's8_rehearsal_refused: not wired: Invoke-VLiteS8NoSuchCleanup, Invoke-VLiteS8NoSuchProbe' 'a missing live function refuses'
    Refuses-R { Assert-VLiteS8RehearsalWired @{ Cleanup = { }; Probes = { } } $needs } '' 'a replaced seam needs nothing'
    Refuses-R { Assert-VLiteS8RehearsalWired @{} ([ordered]@{ PhaseTwo = @('Invoke-VLiteS8PhaseTwo') }) } '' 'phase 2 takes the gate and the attestation'
    $savedParameters = $script:VLiteS8RehearsalParameters['Invoke-VLiteS8PhaseTwo']
    $script:VLiteS8RehearsalParameters['Invoke-VLiteS8PhaseTwo'] = @('StepGate', 'NoSuchParameter')
    try {
        Refuses-R { Assert-VLiteS8RehearsalWired @{} ([ordered]@{ PhaseTwo = @('Invoke-VLiteS8PhaseTwo') }) } `
            's8_rehearsal_refused: not wired: Invoke-VLiteS8PhaseTwo -NoSuchParameter' 'a phase 2 without a needed parameter refuses'
    } finally { $script:VLiteS8RehearsalParameters['Invoke-VLiteS8PhaseTwo'] = $savedParameters }
    # The probes' functions with the parameters the rehearsal passes them (R2b): this module's own pass. A runner without
    # the eligibility, or a seams builder without the gate, refuses unless the Probes seam is replaced; an eligibility
    # issuer without the C4 verdict refuses even with every seam replaced, since the rehearsal issues it itself.
    $allSeams = @{}
    foreach ($name in $script:VLiteS8RehearsalSeamNames) { $allSeams[$name] = { } }
    Refuses-R { Assert-VLiteS8RehearsalWired @{} $script:VLiteS8RehearsalNeeds } '' 'this module is wired'
    & {
        function Invoke-VLiteS8SafetyProbes($Plan, $Ledger, $Seams) { }
        function New-VLiteS8SafetyProbeSeams([scriptblock]$Transport, [scriptblock]$Persist) { }
        Refuses-R { Assert-VLiteS8RehearsalWired @{} $script:VLiteS8RehearsalNeeds } `
            's8_rehearsal_refused: not wired: Invoke-VLiteS8SafetyProbes -Eligibility, New-VLiteS8SafetyProbeSeams -TargetGate' 'probes built before R2b refuse'
        Refuses-R { Assert-VLiteS8RehearsalWired @{ Probes = { } } $script:VLiteS8RehearsalNeeds } '' 'a replaced Probes seam needs neither'
    }
    & {
        function New-VLiteS8ProbeEligibility($Plan, [string]$StopMessage) { }
        Refuses-R { Assert-VLiteS8RehearsalWired $allSeams $script:VLiteS8RehearsalNeeds } `
            's8_rehearsal_refused: not wired: New-VLiteS8ProbeEligibility -C4' 'the eligibility is the rehearsal''s own call, checked whatever is replaced'
    }
    $savedNeeds = $script:VLiteS8RehearsalNeeds
    $script:VLiteS8RehearsalNeeds = [ordered]@{ Cleanup = @('Invoke-VLiteS8NoSuchCleanup') }
    try { $case = Invoke-Case -Drop @('Cleanup') } finally { $script:VLiteS8RehearsalNeeds = $savedNeeds }
    Same-R $case.Failure 's8_rehearsal_refused: not wired: Invoke-VLiteS8NoSuchCleanup' 'an unwired rehearsal refuses'
    Assert-R (-not $case.State.Log.Contains('phase2')) 'an unwired rehearsal never reaches phase 2'

    # The planned stop without an approval: D4's checkpoint stop, then a clean GET-only C4 collection (ruling 10).
    $case = Invoke-Case
    $o = $case.Outcome
    Same-R $case.Failure '' 'the planned rehearsal returns'
    Same-R "$($o.status) $($o.stop) $($o.probes) $($o.cleanup)" 'S8_REHEARSAL_STOPPED planned done done' 'planned, probed and cleaned up'
    Same-R "$($o.azureCalls) $($o.qualification)" '3 INCOMPLETE' 'azureCalls counts the ARM transport''s requests'
    Same-R (@($o.reasons) -join '|') $checkpoint 'the only reason is the stop'
    Same-R ($case.State.Log -join ',') 'validate,go,plan,senders,phase2,c4,ledger,probes,ledger,required,export,cleanup' 'the order'
    $p = $case.State.PhaseArgs
    Assert-R ($p.AllowNoProducerPolicy -eq $true -and $p.AttestExclusiveResourceGroup -eq $true -and $p.StepGate -is [scriptblock]) 'phase 2 arguments'
    Assert-R ([object]::ReferenceEquals((& $p.Senders), $case.State.Senders)) 'phase 2 gets the senders built once'
    Same-R "$($p.LedgerPath)|$($p.BaselinePath)" "$($case.Run.Ledger)|$($case.Run.Baseline)" 'phase 2 paths'
    Same-R (@($case.Record.steps | ForEach-Object { "$($_.step):$($_.elapsedSeconds):$($_.admitted)" }) -join ',') `
        ('start:3600:True,provision:3600:True,seed:3600:True,binding:3600:True,control:3600:True,checkpoint:3600:True,c4:3600:True,' +
        'probes:3600:True,probe-target-1:3600:True,probe-target-2:3600:True') 'each step and each probe target checked the window'
    Same-R $case.Record.windowStartUtc '2026-12-05T10:00:00Z' 'the window opens at the baseline capture'
    Assert-R ([object]::ReferenceEquals($case.State.C4Args.EvidenceSend, $case.State.Senders.Evidence)) 'C4 publishes through the evidence sender'
    Same-R $case.State.C4Args.LedgerPath $case.Run.Ledger 'C4 reads the retained ledger'
    Same-R (Get-Names $case.Run.Folder) "export-1,$ledgerName,phase2-result.json,rehearsal.json,safety-probe-01.json,safety-probe-02.json" 'the run folder'
    $resultBytes = [IO.File]::ReadAllBytes((Join-Path $case.Run.Folder 'phase2-result.json'))
    Same-R $o.phase2Result (Get-VLiteS8Sha256 $resultBytes) 'the printed hash is the result file''s'
    Same-R $utf8.GetString($resultBytes) (ConvertTo-VLiteS8Canonical @{ plan = $case.Run.Plan; evidenceReady = @{ polls = 1 } }) 'the result is canonical'
    Same-R $o.rehearsal (Get-VLiteS8Sha256 ([IO.File]::ReadAllBytes((Join-Path $case.Run.Folder 'rehearsal.json')))) 'the record hash'
    $written = Read-Json (Join-Path $case.Run.Folder 'rehearsal.json')
    Same-R "$($written.schema) $($written.runId) $($written.stop.kind) $($written.stop.planned) $($written.approval)" `
        "vlite.s8-rehearsal/1 $($case.Run.RunId) checkpoint True False" 'the record''s stop'
    Same-R "$($written.c4.scans) $($written.c4.result) $(@($written.c4.codes).Count) $(@($written.probes.records).Count) $($written.probes.stopped)" '5 CANDIDATE 0 2 False' 'the record''s C4 and probes'
    Same-R "$($written.export.folder) $($written.export.blobs) $($written.observations.processesStopped) $(@($written.cleanup.removed) -join '+')" `
        'export-1 2 True job+app' 'the record''s export and cleanup'
    Same-R (@($written.probes.records | ForEach-Object { "$($_.name):$($_.kind):$($_.outcome)" }) -join ',') `
        'safety-probe-01.json:IfNoneMatch:honoured,safety-probe-02.json:IfMatch:honoured' 'the probe records'
    $probe = Read-Json (Join-Path $case.Run.Folder 'safety-probe-02.json')
    Same-R $probe.kind 'IfMatch' 'a probe record as written'
    # R2b finding 4: the eligibility, issued at the planned stop for its exact message and C4's clean verdict, reaches the
    # probes live and unclaimed, bound to this run and plan, with the window's gate for each target; once the rehearsal
    # returns, it is withdrawn.
    $e = $case.State.ProbeArgs.Eligibility
    Same-R "$($e.schema) $($e.stop) $($e.runId) $($e.planSha256)" "vlite.s8-probe-eligibility/1 checkpoint $($case.Run.RunId) $('b' * 64)" 'the checkpoint stop''s eligibility'
    Assert-R ($case.State.ProbeArgs.Live -and $null -eq (Get-VLiteS8ProbeEligibilityState $e)) 'the eligibility is live for the probes and withdrawn after'
    Assert-R ($case.State.ProbeArgs.TargetGate -is [scriptblock]) 'the probes get a target gate'
    Same-R $written.probes.eligibility 'checkpoint' 'the record names the eligibility''s stop'
    $c = $case.State.CleanupArgs
    Same-R "$($c.LedgerPath)|$($c.BaselinePath)|$($c.EvidenceDirectory)" "$($case.Run.Ledger)|$($case.Run.Baseline)|$($case.Run.Folder)" 'cleanup paths'
    Same-R $case.State.ExportRequiredArgs.EvidenceDirectory $case.Run.Folder 'the export decision reads the run folder too'
    Assert-R ($c.ProcessesStopped -and $c.HandlesClosed) 'cleanup gets the observations'
    Same-R $c.Export.manifestPath (Join-Path $case.Run.Folder 'export-1\s8-evidence-export\manifest.json') 'cleanup gets the exporter''s own result'
    Same-R $c.Export.folder 'export-1' 'the export folder'
    Same-R "$($case.State.ExporterArgs.Target.account) $($case.State.ExporterArgs.Target.container)" `
        "$((Get-VLiteS8EvidenceTarget $case.Run.Plan).account) s8-evidence" 'the export target is the run''s'
    Assert-R ([object]::ReferenceEquals($c.Plan, $case.Run.Plan)) 'cleanup gets phase 2''s plan'
    Same-R "$($case.Record.cleanupElapsedSeconds) $($case.Record.cleanupOverrun)" '60 False' 'cleanup''s time'

    # Pre-go lane 1, F1: the senders are built for Rehearsal at the candidate, and phase 2's run-actor probe is bound to
    # the same, so each checks the go itself before its first request or token, whatever the Go seam answered.
    Same-R $case.State.SenderArgs ('Rehearsal ' + ('c' * 40)) 'the senders are built for Rehearsal at the candidate'
    Assert-R ($p.ActorProbe -is [scriptblock]) 'phase 2 gets the bound run-actor probe'
    $f1Log = [Collections.Generic.List[string]]::new()
    # T2-2 (coordinator, batch 73): in process the bound probe refuses at the live switch, before its go and its token; a
    # stand-in for the switch then shows it asks the go next.
    & {
        function Assert-VLiteS8LiveGo([string]$Mode, [string]$CandidateSha) { $f1Log.Add("go $Mode $CandidateSha"); throw 's8_go_refused: fixture' }
        function az { $f1Log.Add('az'); throw 'fixture: az ran' }
        Refuses-R { & $p.ActorProbe } 's8_live_refused: the run-actor probe (only the command line runs a live default)' 'the bound probe refuses at the live switch in process'
    }
    Same-R ($f1Log -join ',') '' 'in process, the bound probe asks no go and no token'
    & {
        function Assert-VLiteS8Live([string]$Default) { $f1Log.Add("live $Default") }
        function Assert-VLiteS8LiveGo([string]$Mode, [string]$CandidateSha) { $f1Log.Add("go $Mode $CandidateSha"); throw 's8_go_refused: fixture' }
        function az { $f1Log.Add('az'); throw 'fixture: az ran' }
        Refuses-R { & $p.ActorProbe } 's8_go_refused: fixture' 'the bound probe checks the go before its token'
    }
    Same-R ($f1Log -join ',') ('live the run-actor probe,go Rehearsal ' + ('c' * 40)) 'the bound probe asks the live switch, then the go for Rehearsal at the candidate, and no token'
    # The coordinator's case: every seam a stand-in (the Go seam admits) and phase 2 sending through a live ARM sender. The
    # sender's own check asks the real go, which refuses before its token or any request: candidate c...c is never this
    # checkout's HEAD, and a dirty checkout refuses first. The stop is unplanned, and phase 2 left no ledger to clean.
    # T2-2: the sender has both seams (its handler and token runner record any use), so it is no live default.
    $f1Requests = [Collections.Generic.List[string]]::new()
    $f1Send = New-VLiteS8ArmSender -GoMode Rehearsal -CandidateSha ('c' * 40) -Handler ({ $f1Requests.Add('handler'); throw 'fixture: a request was sent' }.GetNewClosure()) `
        -TokenRunner ({ param([string[]]$Arguments) $f1Requests.Add('token'); throw 'fixture: the token was asked for' }.GetNewClosure())
    $case = Invoke-Case @{ WriteLedger = $false; ArmCalls = 1 } -Transport ({ param($Request) & $f1Send 'GET' '/subscriptions/fixture/resources?api-version=2021-04-01' $null @{} }.GetNewClosure())
    Same-R $case.Failure '' 'a rehearsal whose live sender refuses its go returns'
    Same-R "$($case.Outcome.stop) $($case.Outcome.probes) $($case.Outcome.cleanup) $($f1Requests.Count)" 'unplanned not run phase-1-only 0' 'the live sender sent nothing, and nothing followed'
    Assert-R ([string]$case.Record.stop.message -cmatch '\As8_go_refused: live: the executing checkout(?: is dirty or unverified|''s HEAD is not the candidate)\z') `
        "the stop is the real go's refusal (got '$($case.Record.stop.message)')"
    Same-R ($case.State.Log -join ',') 'validate,go,plan,senders,phase2' 'the Go seam admitted, and phase 2 started'

    # The planned stop with an approval: the CANDIDATE foundation packet's stop, without a second collection.
    $approved = { param($run, $state) $run.Inputs['producerPolicyApproval'] = @{ path = 'p'; sha256 = ('d' * 64); commit = ('e' * 40) } }
    $case = Invoke-Case @{ StopMessage = $afterFoundation } $approved
    Same-R "$($case.Outcome.stop) $($case.Outcome.probes)" 'planned done' 'the foundation stop is planned'
    Assert-R (-not $case.State.Log.Contains('c4')) 'no second collection after the foundation'
    Assert-R ($case.State.PhaseArgs.AllowNoProducerPolicy -eq $false) 'an approval is never bypassed'
    $e = $case.State.ProbeArgs.Eligibility
    Same-R "$($e.stop) $($e.runId) $($case.Record.probes.eligibility)" "foundation $($case.Run.RunId) foundation" 'the foundation stop''s eligibility'
    Assert-R ($case.State.ProbeArgs.Live -and $null -eq (Get-VLiteS8ProbeEligibilityState $e)) 'the foundation''s eligibility is live for the probes and withdrawn after'

    # Every other stop is unplanned: no probes, and the export and cleanup still follow.
    foreach ($item in @(@('checkpoint with an approval', $checkpoint, $approved), @('foundation without one', $afterFoundation, $null),
        @('a refusal', 's8_evidence_refused: not-ready', $null))) {
        $case = Invoke-Case @{ StopMessage = $item[1] } $item[2]
        Same-R "$($case.Outcome.stop) $($case.Outcome.probes) $($case.Outcome.cleanup) $($case.Outcome.azureCalls)" 'unplanned not run done 2' "unplanned: $($item[0])"
        Assert-R (-not ($case.State.Log.Contains('c4') -or $case.State.Log.Contains('probes'))) "no collection or probe: $($item[0])"
        Same-R $case.Outcome.reasons[0] $item[1] "the stop is the reason: $($item[0])"
    }
    $case = Invoke-Case @{ Return = $true }
    Same-R "$($case.Outcome.stop) $($case.Record.stop.message)" "unplanned $script:VLiteS8RehearsalNoReturn" 'phase 2 returning is unplanned'

    # C4's findings and refusals make the stop unplanned (ruling 10): planned only for CANDIDATE with no finding at all.
    # The adapter's own cases, with the real collector and evaluator, are qualify-disposable-writer.test.ps1's (E3).
    $case = Invoke-Case @{ C4Result = [ordered]@{ scans = 4; result = 'REFUSED'; codes = [string[]]@('c4_image_drift', 'c4_template_drift') } }
    Same-R "$($case.Outcome.stop) $($case.Outcome.probes)" 'unplanned not run' 'a C4 finding is unplanned'
    Same-R $case.Outcome.reasons[1] ($script:VLiteS8RehearsalC4Stop -f 'REFUSED', 'c4_image_drift, c4_template_drift') 'the result and the finding codes are the reason'
    $written = Read-Json (Join-Path $case.Run.Folder 'rehearsal.json')
    Same-R "$($written.c4.result) $(@($written.c4.codes) -join '+')" 'REFUSED c4_image_drift+c4_template_drift' 'the record keeps the result and the codes'
    foreach ($item in @(
        @('INCOMPLETE', [string[]]@('c4_scan_incomplete'), 'c4_scan_incomplete', 'an INCOMPLETE collection'),
        @('INCOMPLETE', [string[]]@(), 'no finding', 'INCOMPLETE without a finding'),
        @('REFUSED', [string[]]@(), 'no finding', 'REFUSED without a finding'),
        @('CANDIDATE', [string[]]@('c4_bypass_noted'), 'c4_bypass_noted', 'CANDIDATE with a finding'),
        @('', [string[]]@(), 'no finding', 'no result'))) {
        $result = [ordered]@{ scans = 3; codes = $item[1] }
        if ($item[0].Length -gt 0) { $result.result = $item[0] }
        $case = Invoke-Case @{ C4Result = $result }
        Same-R "$($case.Outcome.stop) $($case.Outcome.probes) $($case.Outcome.cleanup)" 'unplanned not run done' "unplanned: $($item[3])"
        Same-R $case.Outcome.reasons[1] ($script:VLiteS8RehearsalC4Stop -f $item[0], $item[2]) "the reason: $($item[3])"
        Assert-R (-not $case.State.Log.Contains('probes')) "no probe: $($item[3])"
    }
    $case = Invoke-Case @{ C4Result = [ordered]@{ scans = 3; result = 'candidate'; codes = [string[]]@() } }
    Same-R $case.Outcome.stop 'unplanned' 'the result compares ordinally'
    $case = Invoke-Case @{ C4Throw = 's8_c4_refused: path-id' }
    Same-R "$($case.Outcome.stop) $($case.Record.c4.refused) $($case.Outcome.cleanup)" 'unplanned s8_c4_refused: path-id done' 'a C4 refusal is unplanned'

    # A probe stop is recorded and still goes on to the export and cleanup.
    $case = Invoke-Case @{ ProbeRecords = @([ordered]@{ type = 'Microsoft.App/containerApps'; kind = 'IfMatch'; outcome = 'not honoured with effect' })
        ProbeThrow = 's8_probe_stop: changed' }
    Same-R "$($case.Outcome.stop) $($case.Outcome.probes) $($case.Outcome.cleanup)" 'planned stopped done' 'a probe stop'
    Same-R "$($case.Record.probes.message) $(@($case.Record.probes.records).Count)" 's8_probe_stop: changed 1' 'the probe stop is recorded'
    Assert-R ([IO.File]::Exists((Join-Path $case.Run.Folder 'safety-probe-01.json'))) 'the stopping probe''s record is written'
    Assert-R ($null -eq (Get-VLiteS8ProbeEligibilityState $case.State.ProbeArgs.Eligibility)) 'the eligibility is withdrawn after a probe stop'

    # R2b finding 4: a planned stop whose verdict the eligibility refuses stops the probes before they start; the export
    # and cleanup follow.
    foreach ($item in @(
            @('a foundation that is not CANDIDATE', @{ StopMessage = $afterFoundation; Foundation = [ordered]@{ result = 'REFUSED'; codes = [string[]]@('c4_image_drift') } }, $approved),
            @('a clean C4 that scanned nothing', @{ C4Result = [ordered]@{ scans = 0; result = 'CANDIDATE'; codes = [string[]]@() } }, $null))) {
        $case = Invoke-Case $item[1] $item[2]
        Same-R "$($case.Outcome.stop) $($case.Outcome.probes) $($case.Record.probes.message) $($case.Outcome.cleanup)" `
            'planned stopped s8_probe_refused: eligibility done' "no eligibility: $($item[0])"
        Assert-R (-not $case.State.Log.Contains('probes')) "no probe without an eligibility: $($item[0])"
    }
    # An unplanned stop issues no eligibility at all; the planned one issues exactly one, for its own stop message.
    $issued = [Collections.Generic.List[string]]::new()
    & {
        function New-VLiteS8ProbeEligibility($Plan, [string]$StopMessage, $C4) { $issued.Add($StopMessage); throw 'fixture: issued' }
        foreach ($options in @(@{ StopMessage = 's8_evidence_refused: not-ready' }, @{ StopMessage = $afterFoundation },
                @{ C4Result = [ordered]@{ scans = 4; result = 'REFUSED'; codes = [string[]]@('c4_image_drift') } }, @{ C4Throw = 's8_c4_refused: path-id' },
                @{ ExtraResult = @{ unserializable = { 'a script block' } } }, @{ Now = $windowStart.AddSeconds(28800) }, @{ Return = $true })) {
            $null = Invoke-Case $options
        }
        Same-R $issued.Count 0 'an unplanned stop issues no eligibility'
        $case = Invoke-Case
        Same-R "$(@($issued) -join '|') $($case.Outcome.probes) $($case.Record.probes.message)" "$checkpoint stopped fixture: issued" 'the planned stop issues one, for its own message'
    }
    # Lane 1, F6: the window's gate before each probe target. A spent window stops the probes at the next target, with the
    # records already written kept, and the export and cleanup follow.
    $case = Invoke-Case @{ ProbeAdvance = 28800 }
    Same-R "$($case.Outcome.stop) $($case.Outcome.probes) $($case.Record.probes.message) $($case.Outcome.cleanup)" `
        "planned stopped $script:VLiteS8RehearsalTimeStop done" 'a spent window stops the probes at the next target'
    Same-R (@($case.Record.steps | Select-Object -Skip 7 | ForEach-Object { "$($_.step):$($_.elapsedSeconds):$($_.admitted)" }) -join ',') `
        'probes:3600:True,probe-target-1:3600:True,probe-target-2:32400:False' 'each target checked the window'
    Same-R "$(@($case.Record.probes.records).Count) $([IO.File]::Exists((Join-Path $case.Run.Folder 'safety-probe-02.json')))" '1 False' 'the first target''s record stands, and nothing follows the gate'
    Assert-R ($null -eq (Get-VLiteS8ProbeEligibilityState $case.State.ProbeArgs.Eligibility)) 'the eligibility is withdrawn after a gate stop'
    # The default Probes seam hands S3's runner the eligibility and, through its seams, the gate it was given.
    $wired = @{}
    $wiredGate = { param($Target) }
    $defaultProbes = (Get-VLiteS8RehearsalSeams @{})['Probes']
    & {
        function New-VLiteS8SafetyProbeSeams([scriptblock]$Transport, [scriptblock]$Persist, [scriptblock]$TargetGate) {
            $wired.Seams = @($Transport, $Persist, $TargetGate)
            return @{ fixture = 'seams' }
        }
        function Invoke-VLiteS8SafetyProbes($Plan, $Ledger, $Seams, $Eligibility) { $wired.Runner = @($Plan, $Ledger, $Seams, $Eligibility) }
        $null = & $defaultProbes 'plan' 'ledger' { 'transport' } { 'persist' } $wiredGate 'eligibility'
    }
    Assert-R ([object]::ReferenceEquals($wired.Seams[2], $wiredGate) -and $wired.Runner[2].fixture -ceq 'seams' -and
        "$($wired.Runner[0]) $($wired.Runner[1]) $($wired.Runner[3])" -ceq 'plan ledger eligibility') 'the default probes seam passes the gate and the eligibility on'
    # The default Probes seam through S3's real runner and seams (coordinator N3), only target selection stood in: the runner
    # takes the rehearsal's eligibility, gates the first target with the rehearsal's gate, and refuses that target, which no
    # probe admits, before any request. The eligibility is spent, and none outlives a rehearsal.
    $case = & {
        function Get-VLiteS8SafetyProbeTargets($Plan, $Ledger) { return ,@([ordered]@{ type = 'Microsoft.App/jobs'; id = '/fixture/not-a-target' }) }
        Invoke-Case -Drop @('Probes')
    }
    Same-R "$($case.Outcome.stop) $($case.Outcome.probes) $($case.Record.probes.message) $($case.Record.probes.eligibility) $($case.Outcome.cleanup) $($case.Outcome.azureCalls)" `
        'planned stopped s8_probe_refused: target checkpoint done 2' 'the default seam reaches the real runner, which takes the eligibility and sends nothing'
    Same-R (@($case.Record.steps | Select-Object -Skip 7 | ForEach-Object { "$($_.step):$($_.admitted)" }) -join ',') 'probes:True,probe-target-1:True' 'the real runner gates the target with the rehearsal''s gate'
    Same-R $script:VLiteS8ProbeEligibilities.Count 0 'no eligibility outlives a rehearsal'

    # Ruling 12: the window is checked before each step, phase 2's and the rehearsal's, never before cleanup.
    $case = Invoke-Case @{ Now = $windowStart.AddSeconds(28800 - 1) }
    Same-R "$($case.Outcome.stop) $(@($case.Record.steps | Where-Object { -not $_.admitted }).Count)" 'planned 0' 'one second short of the window passes'
    $case = Invoke-Case @{ Now = $windowStart.AddSeconds(28800) }
    Same-R "$($case.Outcome.stop) $($case.Outcome.reasons[0]) $($case.Outcome.cleanup)" "unplanned $script:VLiteS8RehearsalTimeStop done" 'a spent window stops phase 2, and cleanup follows'
    Same-R (@($case.Record.steps | ForEach-Object { "$($_.step):$($_.admitted)" }) -join ',') 'start:False' 'no step starts after the window'
    $case = Invoke-Case @{ AdvanceAfter = 28800 }
    Same-R "$($case.Outcome.stop) $($case.Record.c4.refused)" "unplanned $script:VLiteS8RehearsalTimeStop" 'the window is checked before the collection'
    Assert-R (-not $case.State.Log.Contains('c4')) 'no collection once the window is spent'
    $case = Invoke-Case @{ StopMessage = $afterFoundation; AdvanceAfter = 28800 } $approved
    Same-R "$($case.Outcome.stop) $($case.Outcome.probes) $($case.Record.probes.message)" "planned stopped $script:VLiteS8RehearsalTimeStop" 'the window is checked before the probes'
    Assert-R (-not $case.State.Log.Contains('probes')) 'no probe once the window is spent'
    $case = Invoke-Case @{ Now = $windowStart.AddSeconds(100) } { param($run, $state) $run.Inputs.limits.activeSeconds = [decimal]100.9 }
    Same-R "$($case.Outcome.stop) $($case.Record.activeSeconds)" "unplanned 100" 'a fractional limit rounds down'
    $case = Invoke-Case @{ CleanupAdvance = 7201 }
    Same-R "$($case.Outcome.cleanup) $($case.Record.cleanupOverrun)" 'done True' 'cleanup''s overrun is recorded, never enforced'
    $case = Invoke-Case @{ CleanupAdvance = 7200 }
    Same-R $case.Record.cleanupOverrun 'False' 'exactly the allowance is no overrun'

    # The export, cleanup's observations and the phase-1-only stop.
    $case = Invoke-Case @{ ExportRequired = $false }
    Assert-R (-not $case.State.Log.Contains('export')) 'no export before the run actor''s grant'
    Assert-R ($null -eq $case.State.CleanupArgs.Export -and -not $case.Record.export.required) 'cleanup gets no export'
    foreach ($status in @('Running', 'Dispatched', 'Degraded', 'succeeded', 5)) {
        $case = Invoke-Case @{ Ledger = @([ordered]@{ executionStatus = 'Succeeded' }, [ordered]@{ executionStatus = $status }) }
        Assert-R (-not $case.State.CleanupArgs.ProcessesStopped -and -not $case.State.CleanupArgs.HandlesClosed) "an execution $status has not ended"
    }
    foreach ($status in @('Succeeded', 'Failed', 'Stopped')) {
        Assert-R (Test-VLiteS8RehearsalExecutionsEnded @([ordered]@{ executionStatus = $status })) "$status has ended"
    }
    Assert-R (-not (Test-VLiteS8RehearsalExecutionsEnded @('not a map'))) 'a malformed record is not an observation'
    $case = Invoke-Case @{ WriteLedger = $false; StopMessage = 'the authenticated run actor is not the plan''s runActor' }
    Same-R "$($case.Outcome.cleanup) $($case.Record.cleanup.status)" 'phase-1-only phase-1-only' 'no phase-2 ledger leaves phase 1''s ACR'
    Assert-R (-not ($case.State.Log.Contains('export') -or $case.State.Log.Contains('cleanup'))) 'nothing is cleaned up in-process'
    Same-R (Get-Names $case.Run.Folder) 'phase2-result.json,rehearsal.json' 'the result and the record are still written'
    $case = Invoke-Case @{ CleanupThrow = 'pending/Unknown/unresolved or foreign ledger; refusing cleanup' }
    Same-R "$($case.Outcome.cleanup) $($case.Record.cleanupError)" 'refused pending/Unknown/unresolved or foreign ledger; refusing cleanup' 'a cleanup refusal'
    Assert-R ([IO.File]::Exists((Join-Path $case.Run.Folder 'rehearsal.json'))) 'the record survives a cleanup refusal'
    $case = Invoke-Case @{ ExportResult = [ordered]@{ manifestPath = 'x'; manifestSha256 = ('A' * 64) } }
    Same-R "$($case.Outcome.cleanup) $($case.Record.cleanupError)" 'refused s8_rehearsal_refused: the export returned no manifest' 'a malformed export refuses'
    Assert-R (-not $case.State.Log.Contains('cleanup')) 'no cleanup without the export'
    $case = Invoke-Case @{} { param($run, $state) $null = [IO.Directory]::CreateDirectory((Join-Path $run.Folder 'export-1')) }
    Same-R "$($case.State.CleanupArgs.Export.folder) $([IO.Path]::GetFileName($case.State.ExporterArgs.OutputRoot))" 'export-2 export-2' 'the next free export folder'
    $latest = Get-VLiteS8RehearsalLatestExport $case.Run.Folder
    Same-R "$($latest.folder) $($latest.manifestSha256)" "export-2 $($case.State.CleanupArgs.Export.manifestSha256)" 'the newest complete export'
    # In the exporter's result shape, which cleanup admits only exactly: its counts are the manifest's, checked there.
    Same-R (Get-VLiteS8SortedKeys $latest) 'blobs,bytes,classes,folder,manifestPath,manifestSha256' 'the newest export is in the exporter''s result shape'
    Assert-R ($null -eq (Get-VLiteS8RehearsalLatestExport $scratch)) 'no export, no result'
    # S3's cross-check (dd009-s8-cleanup.md): the real exporter over a fake s8-evidence, through the rehearsal's export
    # step, writes what cleanup's export check admits (Test-VLiteS8ExportResult, inside Invoke-VLiteS8Cleanup), and so
    # is the newest complete export that -Mode Cleanup falls back to. One blob of each class, and a log.
    $run = New-Run
    $target = Get-VLiteS8EvidenceTarget $run.Plan
    $base = "https://$($target.account).blob.core.windows.net/$($target.container)/"
    $content = $utf8.GetBytes('{"evidence":1}')
    $fake = [ordered]@{}
    foreach ($item in @(@(('s8/objects/' + (Get-VLiteS8Sha256 $content)), $content, 'application/octet-stream'),
            @('s8/requests/v1/d9/0.json', $utf8.GetBytes('{"n":0}'), 'application/json'),
            @('s8/receipts/v1/receipt.json', $utf8.GetBytes('{"r":1}'), 'application/json'),
            @('s8/logs/drv.txt', $utf8.GetBytes("line`n"), 'text/plain'))) {
        $fake[[string]$item[0]] = @{ Bytes = [byte[]]$item[1]; Type = [string]$item[2]
            Etag = '0x8D' + $fake.Count.ToString([Globalization.CultureInfo]::InvariantCulture) }
    }
    $page = '<EnumerationResults><Blobs>' + (@(foreach ($name in @($fake.Keys)) {
        '<Blob><Name>' + $name + '</Name><Properties><Content-Length>' +
            $fake[$name].Bytes.Length.ToString([Globalization.CultureInfo]::InvariantCulture) + '</Content-Length><Content-Type>' +
            $fake[$name].Type + '</Content-Type><Etag>' + $fake[$name].Etag + '</Etag><BlobType>BlockBlob</BlobType></Properties></Blob>'
    }) -join '') + '</Blobs><NextMarker></NextMarker></EnumerationResults>'
    $list = { param([string]$Method, [string]$Url, [byte[]]$Body, $Headers) @{ StatusCode = 200; Body = $utf8.GetBytes($page); Headers = @{} } }.GetNewClosure()
    $get = {
        param([string]$Method, [string]$Url, [byte[]]$Body, $Headers)
        $blob = $fake[$Url.Substring($base.Length)]
        @{ StatusCode = 200; Body = $blob.Bytes; Headers = @{ ETag = '"' + $blob.Etag + '"'; 'Content-Type' = $blob.Type
            'Content-Length' = $blob.Bytes.Length.ToString([Globalization.CultureInfo]::InvariantCulture) } }
    }.GetNewClosure()
    $exporter = {
        param($Target, [string]$OutputRoot)
        Export-VLiteS8Evidence -Target $Target -OutputRoot $OutputRoot -Send $get -LogSend $get -ListSend $list
    }.GetNewClosure()
    $export = Invoke-VLiteS8RehearsalExport $run.Folder $run.Plan $exporter
    $admitted = Test-VLiteS8ExportResult $run.Plan $export $run.Folder
    Same-R "$($admitted.kind) $($admitted.manifestSha256) $($export.folder) $($export.blobs)" "exporter $($export.manifestSha256) export-1 4" 'cleanup admits the real exporter''s export'
    $latest = Get-VLiteS8RehearsalLatestExport $run.Folder
    $admitted = Test-VLiteS8ExportResult $run.Plan $latest $run.Folder
    Same-R "$($admitted.manifestSha256) $($latest.folder) $($latest.blobs) $($latest.bytes)" "$($export.manifestSha256) export-1 4 $($export.bytes)" 'cleanup admits the newest complete export'
    $case = Invoke-Case @{ ExtraResult = @{ unserializable = { 'a script block' } } }
    Same-R $case.Record.phase2ResultError 's8_rehearsal_refused: unserializable System.Management.Automation.ScriptBlock' 'an unwritable result is recorded'
    Assert-R (-not $case.Outcome.Contains('phase2Result')) 'and has no hash'
    Same-R $case.Outcome.cleanup 'done' 'and cleanup still follows'
    # Pre-go lane 1, F5: an unpersisted result makes either planned stop unplanned. No C4 collection or probe follows,
    # though the export and cleanup still do, and the reasons say why.
    Same-R "$($case.Outcome.stop) $($case.Outcome.probes) $($case.State.Log.Contains('c4')) $($case.State.Log.Contains('probes')) $($case.State.Log.Contains('export'))" `
        'unplanned not run False False True' 'an unpersisted result makes the checkpoint stop unplanned, with no C4 or probe'
    Assert-R (@($case.Outcome.reasons) -ccontains $script:VLiteS8RehearsalResultStop) 'the reasons say the result is not persisted'
    $case = Invoke-Case @{ StopMessage = $afterFoundation; ExtraResult = @{ unserializable = { 'a script block' } } } $approved
    Same-R "$($case.Outcome.stop) $($case.Outcome.probes) $($case.State.Log.Contains('probes')) $($case.Outcome.cleanup)" 'unplanned not run False done' 'an unpersisted result makes the foundation stop unplanned'
    # The command line's exit code: success needs the planned stop, the probes and cleanup done, and both hashes persisted.
    $good = [ordered]@{ status = 'S8_REHEARSAL_STOPPED'; stop = 'planned'; probes = 'done'; cleanup = 'done'; phase2Result = ('a' * 64); rehearsal = ('b' * 64) }
    Assert-R (Test-VLiteS8RehearsalSucceeded $good) 'a planned, probed, cleaned and persisted rehearsal succeeds'
    foreach ($change in @(@('phase2Result', $null), @('rehearsal', $null), @('phase2Result', ('A' * 64)), @('rehearsal', ('b' * 63)),
            @('stop', 'unplanned'), @('stop', 'Planned'), @('probes', 'stopped'), @('cleanup', 'refused'), @('status', 'S8_REFUSED'))) {
        $bad = [ordered]@{}
        foreach ($key in @($good.Keys)) { $bad[$key] = $good[$key] }
        if ($null -eq $change[1]) { $bad.Remove($change[0]) } else { $bad[$change[0]] = $change[1] }
        Assert-R (-not (Test-VLiteS8RehearsalSucceeded $bad)) "a rehearsal with $($change[0]) '$($change[1])' does not succeed"
    }
    Assert-R (-not (Test-VLiteS8RehearsalSucceeded 'S8_REHEARSAL_STOPPED')) 'a result that is not a map does not succeed'

    # The plain form: lists become arrays, objects maps, times round-trip text, map keys stay exact; anything else
    # refuses at once.
    function Plain-R($Value, [long]$Budget) {
        try { return (ConvertTo-VLiteS8Canonical (ConvertTo-VLiteS8RehearsalPlain $Value 0 ([long[]]@($Budget)))) }
        catch { return $_.Exception.Message }
    }
    $ordinal = [Collections.Generic.Dictionary[string, object]]::new([StringComparer]::Ordinal)
    $ordinal['a'] = [Collections.Generic.List[object]]@(1, 'x', $null, [long]9007199254740993)
    $ordinal['A'] = [pscustomobject]@{ when = [DateTime]::new(2026, 12, 5, 10, 0, 0, [DateTimeKind]::Utc); kind = [DateTimeKind]::Utc
        at = [DateTimeOffset]::new(2026, 12, 5, 10, 0, 0, [TimeSpan]::Zero); ok = $true; c = [char]'q'; d = [decimal]1.5 }
    Same-R (Plain-R $ordinal 100) ('{"A":{"at":"2026-12-05T10:00:00.0000000+00:00","c":"q","d":1.5,"kind":"Utc","ok":true,' +
        '"when":"2026-12-05T10:00:00.0000000Z"},"a":[1,"x",null,9007199254740993]}') 'the plain form'
    Same-R (Plain-R @{ x = @(1, { 'code' }) } 100) 's8_rehearsal_refused: unserializable System.Management.Automation.ScriptBlock' 'a script block refuses at once'
    Same-R (Plain-R @{ 1 = 'x' } 100) 's8_rehearsal_refused: unserializable: a map key is not text' 'map keys are text'
    Same-R (Plain-R @{ b = [byte[]](1, 2, 3) } 100) ('{"b":{"base64":"AQID","length":3,' +
        '"sha256":"039058c6f2c0cb492c533b0a4d14ef77cc0f78abccced5287d84a1a2011cfb81"}}') 'raw bytes'
    Same-R (Plain-R @(1, 2, 3) 3) 's8_rehearsal_refused: unserializable: too large or too deep' 'the value budget'
    Same-R (Plain-R @(1, 2, 3) 4) '[1,2,3]' 'within the value budget'
    $deep = 'leaf'
    for ($i = 0; $i -lt 64; $i++) { $deep = @{ x = $deep } }
    Assert-R ((Plain-R $deep 1000).EndsWith('"leaf"' + ('}' * 64), [StringComparison]::Ordinal)) '64 deep is admitted'
    Same-R (Plain-R @{ x = $deep } 1000) 's8_rehearsal_refused: unserializable: too large or too deep' 'the depth bound'

    # Lane 3 (batch 72's verification; added in batch 73): the C4 adapter refuses any evaluation of another shape.
    # Test-VLiteS8C4 returns exactly one map: its result is CANDIDATE, REFUSED or INCOMPLETE in that case, and its findings
    # are a list of maps, each with a non-empty text code. The adapter keeps each code once, in order. Everything it calls
    # before the evaluation stands in here, since only the evaluation's shape is under test.
    $c4Ledger = Join-Path $scratch 'c4-shape-ledger.jsonl'
    [IO.File]::WriteAllText($c4Ledger, 'ledger')
    $c4Result = @{ plan = @{}; checkpoint = @{ ledger = @{ raw_sha256 = (Get-VLiteS8Sha256 ([IO.File]::ReadAllBytes($c4Ledger))) } } }
    $c4Run = {
        param([scriptblock]$Evaluation)
        & {
            function New-VLiteS8FoundationExpected { @{} }
            function Read-VLiteS8Ledger { @() }
            function Get-VLiteS8LatestByResource { @{} }
            function Get-VLiteS8EvidenceTarget { @{} }
            function New-VLiteS8EvidencePublisher { @{} }
            function New-VLiteS8C4Retention { @{ Publish = { } } }
            function New-VLiteS8RawReader { { } }
            function New-VLiteS8FoundationSend { { } }
            function Invoke-VLiteS8C4Collect { @{ scans = @(1, 2) } }
            function Test-VLiteS8C4 { & $Evaluation }
            Invoke-VLiteS8RehearsalC4 @{} $c4Result $c4Ledger { } { } { }
        }
    }
    foreach ($case in @(
        @('no evaluation', { $null }),
        @('a text evaluation', { 'CANDIDATE' }),
        @('two evaluations', { @{ result = 'CANDIDATE'; findings = @() }; @{ result = 'CANDIDATE'; findings = @() } }),
        @('a result that is not text', { @{ result = 1; findings = @() } }),
        @('a result in another case', { @{ result = 'candidate'; findings = @() } }),
        @('another result', { @{ result = 'CLEAN'; findings = @() } }),
        @('no findings', { @{ result = 'CANDIDATE'; findings = $null } }),
        @('a single finding map', { @{ result = 'REFUSED'; findings = @{ code = 'c4_x' } } }),
        @('findings as text', { @{ result = 'REFUSED'; findings = 'c4_x' } }),
        @('a nested list', { @{ result = 'REFUSED'; findings = @(, @(@{ code = 'c4_x' })) } }),
        @('a finding as text', { @{ result = 'REFUSED'; findings = @('c4_x') } }),
        @('a finding that answers its code but is not a map', {
                $finding = [Collections.Specialized.NameValueCollection]::new()
                $finding['code'] = 'c4_x'
                @{ result = 'REFUSED'; findings = @(, $finding) } }),
        @('a finding without a code', { @{ result = 'REFUSED'; findings = @(@{ detail = 'c4_x' }) } }),
        @('an empty code', { @{ result = 'REFUSED'; findings = @(@{ code = '' }) } }),
        @('a code that is not text', { @{ result = 'REFUSED'; findings = @(@{ code = 5 }) } }))) {
        Refuses-R { & $c4Run $case[1] } 's8_rehearsal_refused: C4''s evaluation has another shape' "the C4 adapter refuses $($case[0])"
    }
    $c4Kept = & $c4Run { @{ result = 'REFUSED'; findings = @(@{ code = 'c4_b' }, [ordered]@{ code = 'c4_a' }, @{ code = 'c4_b' }) } }
    Assert-R ($c4Kept.scans -eq 2 -and $c4Kept.result -ceq 'REFUSED' -and (@($c4Kept.codes) -join ',') -ceq 'c4_b,c4_a') 'the C4 adapter keeps each code once, in order'
    $c4Clean = & $c4Run { @{ result = 'CANDIDATE'; findings = [Collections.Generic.List[object]]::new() } }
    Assert-R ($c4Clean.result -ceq 'CANDIDATE' -and @($c4Clean.codes).Count -eq 0) 'the C4 adapter takes a clean evaluation whose findings are any list'
    $c4Pending = & $c4Run { @{ result = 'INCOMPLETE'; findings = @(@{ code = 'c4_scan_incomplete' }) } }
    Assert-R ($c4Pending.result -ceq 'INCOMPLETE' -and (@($c4Pending.codes) -join ',') -ceq 'c4_scan_incomplete') 'the C4 adapter takes an incomplete evaluation'

    # The stop classes, directly.
    Same-R (Get-VLiteS8RehearsalStopKind $checkpoint $false) 'checkpoint' 'D4''s stop without an approval'
    Same-R (Get-VLiteS8RehearsalStopKind $afterFoundation $true) 'foundation' 'the foundation''s stop with one'
    Same-R (Get-VLiteS8RehearsalStopKind $checkpoint $true) 'unplanned' 'D4''s stop with an approval'
    Same-R (Get-VLiteS8RehearsalStopKind $afterFoundation $false) 'unplanned' 'the foundation''s stop without one'
    Same-R (Get-VLiteS8RehearsalStopKind ($checkpoint + ' ') $false) 'unplanned' 'the message is exact'
    Refuses-R { New-VLiteS8RehearsalGate ([DateTime]::new(2026, 1, 1)) 10 { } ([Collections.Generic.List[object]]::new()) } 's8_rehearsal_refused: window' 'the window opens at a UTC time'
    $steps = [Collections.Generic.List[object]]::new()
    $gate = New-VLiteS8RehearsalGate $windowStart 10 { [DateTime]::new(2026, 12, 5, 10, 0, 1) } $steps
    Refuses-R { & $gate 'x' } 's8_rehearsal_refused: clock' 'the clock is UTC'
    Exit-VLiteS8AzGuard $azGuard
    Write-Output "s8-rehearsal: $script:Checks checks passed"
} catch {
    [Console]::Error.WriteLine("s8-rehearsal suite failed: $($_.Exception.Message)")
    if (-not $_.Exception.Message.StartsWith('assertion:', [StringComparison]::Ordinal)) { [Console]::Error.WriteLine($_.ScriptStackTrace) }
    exit 1
} finally {
    if ([IO.Directory]::Exists($scratch)) { [IO.Directory]::Delete($scratch, $true) }
}
