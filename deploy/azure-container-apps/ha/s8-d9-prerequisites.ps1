#Requires -Version 5.1
<#
DD-009 S8 D9 prerequisites: decision 41's W3 producer. From the candidate commit's successful CI run, it produces
the three prerequisites a D9 candidate carries (qualification.rs, `prerequisites: [Prerequisite; 3]`) in G's order:
s2-c, s3-b2, then cr-s4-1. Each is the W2 producer's record for its kind (s8-s7-provenance.ps1): a W2 result for the
kind's W1b job and required cases at the candidate commit, retained by the run actor, whose reference alone is the
evidence (P4 ruling 1). dd009-s8-d9-prerequisites.md describes it.

Get-VLiteS8D9PrerequisiteExpectations Policy -> W1b's three capabilities in G's order, each with its compiled
                                                protocol (dd009-d9-v1.md section 1.6), as W2 expectations
Assert-VLiteS8D9Residuals Policy            -> each W1b entry names its kind's accepted residuals, as S3's
                                                verify_prerequisite reads them (prerequisite.rs names())
Invoke-VLiteS8D9Prerequisites ...           -> the three prerequisites from one run attempt, and each kind's W2

W1b is checked for all three kinds before GitHub is reached, its residual names included. It may be a draft: the
rehearsal runs under the draft W1b, and G refuses it there ("policy status"). The kinds are then produced in G's
order from the same run attempt, and each checks everything before it retains anything. A later kind's refusal leaves
the earlier kinds' objects retained: they are content-addressed and create-only, nothing references them, and a retry
re-publishes the same sources under the same names. Refusals throw `s8_prerequisites_refused: <rule>`; a kind's own
refusal is carried as `s8_prerequisites_refused: <kind>: <its message>`.
#>
if (-not (Test-Path Function:\Invoke-VLiteS8S7Provenance)) { . (Join-Path $PSScriptRoot 's8-s7-provenance.ps1') }

# G's kinds in G's order (qualification.rs PrerequisiteKind, and P1's "capability kinds or order"), each with the
# protocol its owner compiles (dd009-d9-v1.md section 1.6): S2's S2C_PROTOCOL, S3's B2 constant and the K3 owner's.
$script:VLiteS8D9Prerequisites = [ordered]@{ 's2-c' = 'vlite.s2-c/1'; 's3-b2' = 'vlite.s3-b2/1'; 'cr-s4-1' = 'vlite.cr-s4-1/1' }
# The accepted residuals each kind's W1b entry must name: the names S3's verify_prerequisite compiles
# (prerequisite.rs compiled()), S2's five, RS7-B06-spool and D6, and S5's five.
$script:VLiteS8D9Residuals = [ordered]@{
    's2-c' = @('Fresh capacity', 'Seed preflight', 'F11', 'F3', 'RS7-F01-partial')
    's3-b2' = @('RS7-B06-spool', 'D6')
    'cr-s4-1' = @('ReaderEnrollment', "K3's production adapters", 'K4/K5/K6', 'K2-M9', 'Production reader evidence')
}

function Stop-VLiteS8D9Prerequisites([string]$Rule) {
    throw "s8_prerequisites_refused: $Rule"
}

function Test-VLiteS8D9Names([string]$Text, [string]$Name) {
    # prerequisite.rs names(): the text starts with the name, which ends there or before a character no name goes on
    # with (an ASCII letter or digit, '-', '_' or '/'). So D6 names "D6: ..." but not "D60: ...".
    if (-not $Text.StartsWith($Name, [StringComparison]::Ordinal)) { return $false }
    return -not [regex]::IsMatch($Text.Substring($Name.Length), '\A[A-Za-z0-9_/-]')
}

function Get-VLiteS8D9PrerequisiteExpectations([byte[]]$Policy) {
    $expectations = [ordered]@{}
    foreach ($kind in @($script:VLiteS8D9Prerequisites.Keys)) {
        # The W2 producer's reading: C(policy), the kind listed once, its protocol, job and real cases in order.
        try { $expectation = Get-VLiteS8S7Expectation $Policy $kind }
        catch { Stop-VLiteS8D9Prerequisites "${kind}: $($_.Exception.Message)" }
        if (-not [string]::Equals([string]$expectation.protocol, $script:VLiteS8D9Prerequisites[$kind], [StringComparison]::Ordinal)) {
            Stop-VLiteS8D9Prerequisites "${kind}: the compiled protocol"
        }
        $expectations[$kind] = $expectation
    }
    # Each kind is listed once, so W1b's capabilities must be exactly these, in this order, as P1 requires.
    $document = ConvertFrom-VLiteS8Json ([Text.UTF8Encoding]::new($false, $true).GetString($Policy))
    $capabilities = Get-VLiteS8S7Member $document 'capabilities' 'policy capabilities'
    if ($capabilities.Count -ne $script:VLiteS8D9Prerequisites.Count) { Stop-VLiteS8D9Prerequisites 'policy capabilities' }
    $index = 0
    foreach ($kind in @($script:VLiteS8D9Prerequisites.Keys)) {
        if (-not [string]::Equals((Get-VLiteS8S7Member $capabilities[$index] 'kind' 'policy capabilities'), $kind, [StringComparison]::Ordinal)) {
            Stop-VLiteS8D9Prerequisites 'policy capability order'
        }
        $index++
    }
    return $expectations
}

function Assert-VLiteS8D9Residuals([byte[]]$Policy) {
    # Each W1b entry names its kind's accepted residuals as S3's verify_prerequisite reads them, so a W1b that has
    # drifted refuses here, at production time, not at D9 after the campaign has run (S3's review, ruled by the
    # coordinator 2026-12-04). It runs after Get-VLiteS8D9PrerequisiteExpectations, which checks the kinds' order.
    $document = ConvertFrom-VLiteS8Json ([Text.UTF8Encoding]::new($false, $true).GetString($Policy))
    $capabilities = Get-VLiteS8S7Member $document 'capabilities' 'policy capabilities'
    $index = 0
    foreach ($kind in @($script:VLiteS8D9Prerequisites.Keys)) {
        $residuals = $null
        try { $residuals = Get-VLiteS8S7Member $capabilities[$index] 'residuals' 'policy residuals' } catch { $residuals = $null }
        if ($residuals -isnot [array]) { Stop-VLiteS8D9Prerequisites "${kind}: policy residuals" }
        foreach ($name in $script:VLiteS8D9Residuals[$kind]) {
            $named = $false
            foreach ($text in $residuals) { if ($text -is [string] -and (Test-VLiteS8D9Names $text $name)) { $named = $true } }
            if (-not $named) { Stop-VLiteS8D9Prerequisites "${kind}: policy residual '$name' is not named" }
        }
        $index++
    }
}

function Assert-VLiteS8D9Prerequisite($Output, [string]$Kind, [string]$HeadSha) {
    # G's rules for one record (qualification.rs, its prerequisites loop, and P4): the kind in its place, the
    # candidate commit, the kind's compiled protocol, and evidence that is W2's reference alone (P4 ruling 1).
    $record = $null
    $evidence = $null
    if ($Output -is [Collections.IDictionary]) { $record = $Output['prerequisite'] }
    if ($record -is [Collections.IDictionary]) { $evidence = $record['evidence'] }
    $wrong = $true
    try {
        $wrong = ($record -isnot [Collections.IDictionary] -or $record.get_Count() -ne 4 -or
            -not [string]::Equals([string]$record['kind'], $Kind, [StringComparison]::Ordinal) -or
            -not [string]::Equals([string]$record['implementation_commit'], $HeadSha, [StringComparison]::Ordinal) -or
            -not [string]::Equals([string]$record['protocol'], $script:VLiteS8D9Prerequisites[$Kind], [StringComparison]::Ordinal) -or
            $evidence -isnot [Collections.IDictionary] -or $evidence.get_Count() -ne 1 -or $null -eq $evidence['artifact'] -or
            -not [string]::Equals((ConvertTo-VLiteS8C4Canonical $evidence['artifact']), (ConvertTo-VLiteS8C4Canonical $Output['result_ref']), [StringComparison]::Ordinal))
    } catch { $wrong = $true }
    if ($wrong) { Stop-VLiteS8D9Prerequisites "${Kind}: the prerequisite record" }
    return $record
}

function Invoke-VLiteS8D9Prerequisites {
    param([byte[]]$Policy, [string]$HeadSha, $RunId, $Attempt, $Sender, [scriptblock]$Publish, [scriptblock]$PublishLog,
        [scriptblock]$Resolver, [scriptblock]$Clock)
    $null = Get-VLiteS8D9PrerequisiteExpectations $Policy
    Assert-VLiteS8D9Residuals $Policy
    $records = [Collections.Generic.List[object]]::new()
    $results = [ordered]@{}
    foreach ($kind in @($script:VLiteS8D9Prerequisites.Keys)) {
        # One policy, candidate commit and run attempt for every kind: each W2 is its own job's in that attempt.
        try {
            $output = Invoke-VLiteS8S7Provenance -Policy $Policy -Kind $kind -HeadSha $HeadSha -RunId $RunId -Attempt $Attempt `
                -Sender $Sender -Publish $Publish -PublishLog $PublishLog -Resolver $Resolver -Clock $Clock
        } catch { Stop-VLiteS8D9Prerequisites "${kind}: $($_.Exception.Message)" }
        $records.Add((Assert-VLiteS8D9Prerequisite $output $kind $HeadSha))
        $results[$kind] = $output
    }
    return [ordered]@{ prerequisites = $records.ToArray(); results = $results }
}
