param([Parameter(Mandatory)][string]$Out)
# Batch 72's external mutants: QDW's live go, its callers, gates, cleanup wiring and Run's W1b listing call, killed in
# qualify-disposable-writer.test.ps1 (prefixes through a cut line), and the ARM sender's gate, killed in
# s8-arm-transport.test.ps1. One entry per mutant: id, file, suite, cut ('' = the whole suite), why, edits.
$ErrorActionPreference = 'Stop'
$nl = "`r`n"
$qdw = 'deploy/azure-container-apps/ha/qualify-disposable-writer.ps1'
$qs = 'deploy/azure-container-apps/ha/qualify-disposable-writer.test.ps1'
$arm = 'deploy/azure-container-apps/ha/s8-arm-transport.ps1'
$armSuite = 'deploy/azure-container-apps/ha/s8-arm-transport.test.ps1'
$build = 'deploy/azure-container-apps/ha/s8-build.ps1'
$image = 'deploy/azure-container-apps/ha/s8-image.ps1'
$rehearsal = 'deploy/azure-container-apps/ha/s8-rehearsal.ps1'
$cut = @{
    W = '    Assert ($script:Calls.Count -eq 0) ''The W1b listing cases touched transport'''
    C0 = '    $bad = Copy-Doc $manifest; $bad.Remove(''candidateSha'')'
    C1 = '    $e2Manifest = Copy-FreshManifest $manifest'
    C2 = '    $e2FailLines = @(Format-VLiteS8Result $e2FailSettled)'
    C3 = '    $e3LedgerLines = @(foreach ($line in [IO.File]::ReadAllLines($e3LedgerTwo)) { ConvertFrom-VLiteS8Json $line })'
    C4 = '    $e3Post = Invoke-VLiteS8Qualification Postflight $e3Manifest $scratch $local $e3Transport -LedgerPath $e3LedgerTwo -BaselinePath $e3Paths.BaselinePath'
    Full = ''
}
$list = [Collections.Generic.List[object]]::new()
function M([string]$Id, [string]$File, [string]$Suite, [string]$Cut, [string]$Why, [object[]]$Edits) {
    $edits = @(for ($i = 0; $i -lt $Edits.Count; $i += 2) { [ordered]@{ find = [string]$Edits[$i]; replace = [string]$Edits[$i + 1] } })
    $list.Add([ordered]@{ id = $Id; file = $File; suite = $Suite; cut = $Cut; why = $Why; edits = $edits })
}

# Controls: comment-only, at the deepest prefix and for the ARM suite.
M 'Q00' $qdw $qs $cut.C4 'Comment-only control (QDW, prefix C4)' @()
M 'A00' $arm $armSuite $cut.Full 'Comment-only control (ARM sender)' @()

# Pre-go lane 1, F1: Assert-VLiteS8LiveGo, the check every live sender and runner makes.
M 'LG01' $qdw $qs $cut.C1 'The dirty-checkout refusal removed' @(
    '    if ($state.dirty -isnot [bool] -or $state.dirty) { throw', '    if ($false) { throw')
M 'LG02' $qdw $qs $cut.C1 'An unverified state (dirty not a boolean) admitted' @(
    'if ($state.dirty -isnot [bool] -or $state.dirty)', 'if ($state.dirty)')
M 'LG03' $qdw $qs $cut.C1 'The HEAD-is-the-candidate check removed' @(
    '    if (-not [string]::Equals([string]$state.head, $CandidateSha, [StringComparison]::Ordinal)) {', '    if ($false) {')
M 'LG04' $qdw $qs $cut.C1 'The go read at local time instead of UTC' @(
    '-Head $state.head -Mode $Mode -Now ([DateTime]::UtcNow)', '-Head $state.head -Mode $Mode -Now ([DateTime]::Now)')
M 'LG05' $qdw $qs $cut.C1 'The go read from another repository than the executing checkout' @(
    'Test-VLiteS8Go -Repository $script:VLiteS8Repo -Head $state.head', 'Test-VLiteS8Go -Repository $PSScriptRoot -Head $state.head')
M 'LG06' $qdw $qs $cut.C1 'The go read for a fixed mode, not the named one' @(
    '-Head $state.head -Mode $Mode -Now', '-Head $state.head -Mode ''Image'' -Now')
M 'LG07' $qdw $qs $cut.C1 'A refused check kept as passed' @(
    '        if (-not $state.passed) {', '        if (-not $state.passed) { $state.passed = $true')
M 'LG08' $qdw $qs $cut.C1 'A passed check made again on every request' @(
    '            $state.passed = $true', '            $state.passed = $false')
M 'LG09' $qdw $qs $cut.C1 'Postflight admitted as a go mode' @(
    '$script:VLiteS8LiveGoModes = @(''Image'', ''Rehearsal'')', '$script:VLiteS8LiveGoModes = @(''Image'', ''Rehearsal'', ''Postflight'')')
M 'LG10' $qdw $qs $cut.C1 'The live go''s mode compared in any case' @(
    ('function Assert-VLiteS8LiveGo([string]$Mode, [string]$CandidateSha) {' + $nl + '    if ([Array]::IndexOf([string[]]$script:VLiteS8LiveGoModes, $Mode) -lt 0)'),
    ('function Assert-VLiteS8LiveGo([string]$Mode, [string]$CandidateSha) {' + $nl + '    if ($script:VLiteS8LiveGoModes -notcontains $Mode)'))
M 'LG11' $qdw $qs $cut.C1 'The kept check never asks the go' @(
    '            & $assert $Mode $CandidateSha', '            $null = $assert')
M 'LG12' $qdw $qs $cut.C1 'The default evidence sender built for a fixed mode' @(
    'Evidence = (New-VLiteS8EvidenceSender -GoMode $GoMode -CandidateSha $CandidateSha) }', 'Evidence = (New-VLiteS8EvidenceSender -GoMode ''Rehearsal'' -CandidateSha $CandidateSha) }')
M 'LG13' $qdw $qs $cut.Full 'The live run-actor probe asks az without its go' @(
    '    & (New-VLiteS8LiveGoCheck $GoMode $CandidateSha)', '    $null = $GoMode')
M 'LG14' $qdw $qs $cut.C1 'A sender or runner built for a mode that has no go' @(
    ('    # refuses at once, when the sender is built.' + $nl + '    if ([Array]::IndexOf([string[]]$script:VLiteS8LiveGoModes, $Mode) -lt 0) { throw "s8_go_refused: live: no go mode $Mode" }' + $nl),
    ('    # refuses at once, when the sender is built.' + $nl))

# Pre-go lane 1, F1: phase 1's runners.
M 'B01' $build $qs $cut.C1 'The plain runner runs az' @(
    '    if (Test-VLiteS8AzFile $File) { throw ''s8_go_refused: live: az runs only through phase 1''''s go-checked runner (New-VLiteS8ImageRunner)'' }' + $nl, '')
M 'B02' $build $qs $cut.C1 'az recognized only in its exact case' @(
    '[IO.Path]::GetFileNameWithoutExtension([string]$File), ''az'', [StringComparison]::OrdinalIgnoreCase)', '[IO.Path]::GetFileNameWithoutExtension([string]$File), ''az'', [StringComparison]::Ordinal)')
M 'I01' $build $qs $cut.C1 'The image runner runs az without its go' @(
    '        if (& $isAz $File) { & $check }', '        $null = $isAz')
M 'I02' $image $qs $cut.C1 'Phase 1 without a runner takes the plain runner' @(
    '    if ($null -eq $Runner) { $Runner = New-VLiteS8ImageRunner ([string]$plan.image.candidateSha) }', '    if ($null -eq $Runner) { $Runner = $script:VLiteS8BuildRunner }')

# Pre-go lane 1, F6: the new gates.
M 'GT01' $qdw $qs $cut.C3 'No gate before the quota read' @('    Invoke-VLiteS8StepGate $StepGate ''capacity''', '    $null = ''capacity''')
M 'GT02' $qdw $qs $cut.C3 'No gate before drv''s probe start' @('    Invoke-VLiteS8StepGate $StepGate ''probe''', '    $null = ''probe''')
M 'GT03' $qdw $qs $cut.C3 'No gate before w0''s and gw''s creates' @('        Invoke-VLiteS8StepGate $StepGate $role', '        $null = $role')
M 'GT04' $qdw $qs $cut.C3 'No gate at the seed''s start' @('    Invoke-VLiteS8StepGate $StepGate ''seed-start''', '    $null = ''seed-start''')
M 'GT05' $qdw $qs $cut.C3 'The seed-start gate before drv''s grants'' wait' @(
    ('    Invoke-VLiteS8StepGate $StepGate ''seed''' + $nl), ('    Invoke-VLiteS8StepGate $StepGate ''seed''' + $nl + '    Invoke-VLiteS8StepGate $StepGate ''seed-start''' + $nl),
    ('    Invoke-VLiteS8StepGate $StepGate ''seed-start''' + $nl + '    $Result.seed = '), '    $Result.seed = ')

# Pre-go lane 2, M1 and M3: -Mode Cleanup through S3's core only.
M 'CW01' $rehearsal $qs $cut.C0 'Any cleanup refusal, not only export-missing, leads to the export' @(
    '            if (-not ([string]$_.Exception.Message).StartsWith($script:VLiteS8CleanupExportMissing, [StringComparison]::Ordinal)) { throw }', '            if ($false) { throw }')
M 'CW02' $rehearsal $qs $cut.C0 'processesStopped passed as observed without the operator' @('ProcessesStopped = $ProcessesStopped.IsPresent', 'ProcessesStopped = $true')
M 'CW03' $rehearsal $qs $cut.C0 'handlesClosed passed as observed without the operator' @('HandlesClosed = $HandlesClosed.IsPresent', 'HandlesClosed = $true')
M 'CW04' $rehearsal $qs $cut.C2 'The operator''s -AttestAbsent dropped' @('AttestAbsent = $AttestAbsent; ', 'AttestAbsent = @(); ')
M 'CW05' $rehearsal $qs $cut.C2 'Cleanup''s requests not counted' @('Transport = (New-VLiteS8CountingTransport $Transport $counter)', 'Transport = $Transport')
M 'CW06' $rehearsal $qs $cut.C4 'No fallback to the newest complete export when the exporter fails' @(
    '                $export = Get-VLiteS8RehearsalLatestExport $InputRoot', '                $export = $null')
M 'CW07' $qdw $qs $cut.C4 'The caller''s exporter not passed to cleanup' @('-HandlesClosed:$HandlesClosed -Exporter $CleanupExporter)', '-HandlesClosed:$HandlesClosed)')

# Run's W1b listing call (coordinator ruling, 2026-12-05).
M 'LW01' $qdw $qs $cut.W 'Run never checks the W1b listing' @(
    '    if ($Mode -ceq ''Run'' -and @($validation.Reasons).Count -eq 0) {', '    if ($false) {')
M 'LW02' $qdw $qs $cut.W 'Every mode checks the W1b listing' @(
    '    if ($Mode -ceq ''Run'' -and @($validation.Reasons).Count -eq 0) {', '    if (@($validation.Reasons).Count -eq 0) {')
M 'LW03' $qdw $qs $cut.W 'The listing read in the input folder, not the checkout' @(
    ($nl + '                -Repository $script:VLiteS8Repo' + $nl), ($nl + '                -Repository $InputRoot' + $nl))
M 'LW04' $qdw $qs $cut.W 'The listing''s refusal dropped' @(
    ('                -Repository $script:VLiteS8Repo' + $nl + '        } catch { $reasons += $_.Exception.Message }'),
    ('                -Repository $script:VLiteS8Repo' + $nl + '        } catch { }'))

# Pre-go lane 1, F1: the ARM sender's gate (s8-arm-transport.test.ps1's F1 cases).
M 'A01' $arm $armSuite $cut.Full 'The sender sends without its gate' @('        & $limits.Gate $Method', '        $null = $Method')
M 'A02' $arm $armSuite $cut.Full 'A read-and-delete sender sends any method' @(
    '            if (-not ([string]::Equals($Method, ''GET'', [StringComparison]::Ordinal) -or [string]::Equals($Method, ''DELETE'', [StringComparison]::Ordinal))) {', '            if ($false) {')
M 'A03' $arm $armSuite $cut.Full 'A sender built with both uses, or neither' @(
    '    if ([string]::IsNullOrEmpty($GoMode) -eq (-not $ReadDelete)) { throw', '    if ($false) { throw')
M 'A04' $arm $armSuite $cut.Full 'A go-mode sender''s gate never checks the go' @(
    '        $gate = { param([string]$Method) & $check }.GetNewClosure()', '        $gate = { param([string]$Method) }.GetNewClosure()')
M 'A05' $arm $armSuite $cut.Full 'A read-and-delete sender admits GET in any case' @(
    '[string]::Equals($Method, ''GET'', [StringComparison]::Ordinal) -or', '[string]::Equals($Method, ''GET'', [StringComparison]::OrdinalIgnoreCase) -or')

[IO.File]::WriteAllText($Out, (ConvertTo-Json -InputObject @($list) -Depth 6), [Text.UTF8Encoding]::new($false))
Write-Output "wrote $($list.Count) mutants to $Out"
