#Requires -Version 5.1
<#
DD-009 S8 S7 provenance: decision 41's W2 producer. From one finished CI job named by W1b, it builds and retains
the vlite.s8-s7-result/1 record (W2) that D9's verify_s7 accepts (P3, src/server/tenant_provisioning/d9_readers/
s7.rs), with the S7Evidence or prerequisite that points at it. dd009-s8-s7-provenance.md describes it.

Get-VLiteS8S7Expectation Policy Kind        -> W1b's repository, workflow path, job and required cases for one kind
Get-VLiteS8S7RequiredCasesSha256 Required   -> P3's required_cases_sha256: the SHA-256 of C([{case, target}])
Read-VLiteS8S7Log Log Targets               -> the required sections' cases and tested executables (P3b's grammar)
New-VLiteS8S7GitResolver Root               -> the workflow blob resolver: <commit>:<path> must name a blob
Invoke-VLiteS8S7Provenance ...              -> capture, check, retain; returns W2, its reference and the record

The kind is 's7' or a W1b capability kind. Every capability reads W1b's s7.workflow_path, since its own entry
names none (P4 ruling 2), and a prerequisite's evidence carries no semantic_digest (P4 ruling 1).

Every check runs before anything is retained:
- the job is the attempt's only job of W1b's name, and its run, job and log are captured as raw bytes (T2,
  s8-github-capture.ps1);
- the raw run and job pass P3's identity checks: the IDs, the head commit, a success conclusion, the workflow
  path, the repository and the job name. The run's event is push or workflow_dispatch (P3c): only those run
  the workflow file at the head commit, which W2 attests as workflow.commit;
- the log passes P3b's grammar for every required target: one section, every case in it ok and seen once, one
  result line with those counts and one tested-executable line. Every required case is among them;
- the workflow file is a blob at the head commit, and the W2 those facts make fits P3's 1 MiB bound.
Then the run, job and W2 are retained as application/json and the log as text/plain, each create-only through
a publisher that returns the object's ETag (s8-evidence-store.ps1: the log's publisher takes -Log).
Refusals throw `s8_s7_refused: <rule>`; a publisher's own refusal is carried in the rule.
#>
if (-not (Test-Path Function:\Find-VLiteS8GitHubJob)) { . (Join-Path $PSScriptRoot 's8-github-capture.ps1') }
if (-not (Test-Path Function:\ConvertTo-VLiteS8C4Canonical)) { . (Join-Path $PSScriptRoot 's8-c4-evidence.ps1') }

$script:VLiteS8S7Schema = 'vlite.s8-s7-result/1'
$script:VLiteS8S7PolicySchema = 'vlite.s8-acceptor-policy/1'
$script:VLiteS8S7PolicyMaxBytes = 65536
$script:VLiteS8S7PlaceholderCase = 'synthetic_placeholder'
# P3's bounds: W2 and the raw run and job at 1 MiB each, the raw log at 64 MiB.
$script:VLiteS8S7MaxJson = 1048576
$script:VLiteS8S7MaxLog = 67108864
$script:VLiteS8S7MaxSafe = [long]9007199254740991
$script:VLiteS8S7Events = @('push', 'workflow_dispatch')
$script:VLiteS8S7JsonType = 'application/json'
$script:VLiteS8S7LogType = 'text/plain'
# A runner line: GitHub's timestamp, an optional fraction, 'Z' and one space (P3's runner_line). ASCII digits only.
$script:VLiteS8S7Line = [regex]::new('\A[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}(?:\.[0-9]+)?Z (.*)\z',
    [Text.RegularExpressions.RegexOptions]::Singleline)

function Stop-VLiteS8S7([string]$Rule) {
    throw "s8_s7_refused: $Rule"
}

function Test-VLiteS8S7Text($Value) {
    # P3's text(): 1-4096 bytes of printable ASCII.
    return ($Value -is [string] -and $Value.Length -ge 1 -and $Value.Length -le 4096 -and $Value -cnotmatch '[^\x20-\x7e]')
}

function Test-VLiteS8S7Hex($Value, [int]$Length) {
    return ($Value -is [string] -and $Value -cmatch "\A[0-9a-f]{$Length}\z")
}

function Get-VLiteS8S7Member($Map, [string]$Name, [string]$Rule) {
    # PowerShell's hashtables match names case-insensitively, and serde_json does not: a member counts only under
    # its exact name. ConvertFrom-VLiteS8Json already refuses two names that differ only in case.
    if ($Map -isnot [Collections.IDictionary]) { Stop-VLiteS8S7 $Rule }
    foreach ($key in @($Map.Keys)) {
        if ([string]::Equals([string]$key, $Name, [StringComparison]::Ordinal)) { return ,$Map[$key] }
    }
    Stop-VLiteS8S7 $Rule
}

function Compare-VLiteS8S7Pair([string[]]$Left, [string[]]$Right) {
    # (target, case) in byte order, as Rust orders the tuples; for printable ASCII that is ordinal order.
    $order = [string]::CompareOrdinal($Left[0], $Right[0])
    if ($order -eq 0) { $order = [string]::CompareOrdinal($Left[1], $Right[1]) }
    return [Math]::Sign($order)
}

function ConvertTo-VLiteS8S7Id($Value, [string]$Rule, [switch]$Json) {
    # A JSON integer, never a string, float or boolean (T2's reading), nonzero and within the canonical profile.
    try { $number = ConvertTo-VLiteS8GitHubNumber $Value $Rule -Json:$Json } catch { Stop-VLiteS8S7 $Rule }
    if ($number -eq 0 -or $number -gt [uint64]$script:VLiteS8S7MaxSafe) { Stop-VLiteS8S7 $Rule }
    return [long]$number
}

function Get-VLiteS8S7Expectation([byte[]]$Policy, [string]$Kind) {
    # W1b's exact bytes, C(policy) in the restricted profile, so the expectation is the compiled policy's.
    if ($null -eq $Policy -or $Policy.Length -eq 0 -or $Policy.Length -gt $script:VLiteS8S7PolicyMaxBytes) { Stop-VLiteS8S7 'policy size' }
    if ($Policy.Length -ge 3 -and $Policy[0] -eq 0xEF -and $Policy[1] -eq 0xBB -and $Policy[2] -eq 0xBF) { Stop-VLiteS8S7 'policy BOM' }
    try {
        $text = [Text.UTF8Encoding]::new($false, $true).GetString($Policy)
        $document = ConvertFrom-VLiteS8Json $text
    } catch { Stop-VLiteS8S7 'policy JSON' }
    if ($document -isnot [Collections.IDictionary]) { Stop-VLiteS8S7 'policy JSON' }
    try { $canonical = ConvertTo-VLiteS8C4Canonical $document } catch { Stop-VLiteS8S7 'policy canonical' }
    if (-not [string]::Equals($canonical, $text, [StringComparison]::Ordinal)) { Stop-VLiteS8S7 'policy canonical' }
    if (-not [string]::Equals((Get-VLiteS8S7Member $document 'schema' 'policy schema'), $script:VLiteS8S7PolicySchema,
        [StringComparison]::Ordinal)) { Stop-VLiteS8S7 'policy schema' }
    $repository = Get-VLiteS8S7Member $document 'repository' 'policy repository'
    if (-not (Test-VLiteS8S7Text $repository)) { Stop-VLiteS8S7 'policy repository' }
    $s7 = Get-VLiteS8S7Member $document 's7' 'policy s7'
    $path = Get-VLiteS8S7Member $s7 'workflow_path' 'policy workflow path'
    if ($path -isnot [string] -or $path -cnotmatch '\A\.github/workflows/[A-Za-z0-9_.-]+\.ya?ml\z') { Stop-VLiteS8S7 'policy workflow path' }
    if (-not (Test-VLiteS8S7Text $Kind)) { Stop-VLiteS8S7 'policy kind' }
    $protocol = $null
    if ([string]::Equals($Kind, 's7', [StringComparison]::Ordinal)) { $entry = $s7 }
    else {
        $capabilities = Get-VLiteS8S7Member $document 'capabilities' 'policy capabilities'
        if ($capabilities -isnot [array]) { Stop-VLiteS8S7 'policy capabilities' }
        $found = @(foreach ($capability in $capabilities) {
            if ([string]::Equals((Get-VLiteS8S7Member $capability 'kind' 'policy capabilities'), $Kind, [StringComparison]::Ordinal)) { ,$capability }
        })
        if ($found.Count -ne 1) { Stop-VLiteS8S7 'policy kind' }
        $entry = $found[0]
        $protocol = Get-VLiteS8S7Member $entry 'protocol' 'policy protocol'
        if (-not (Test-VLiteS8S7Text $protocol)) { Stop-VLiteS8S7 'policy protocol' }
    }
    $job = Get-VLiteS8S7Member $entry 'job_name' 'policy job'
    if (-not (Test-VLiteS8S7Text $job)) { Stop-VLiteS8S7 'policy job' }
    $cases = Get-VLiteS8S7Member $entry 'required_cases' 'policy cases'
    if ($cases -isnot [array] -or $cases.Count -eq 0) { Stop-VLiteS8S7 'policy cases' }
    $required = [Collections.Generic.List[string[]]]::new()
    $targets = [Collections.Generic.SortedSet[string]]::new([StringComparer]::Ordinal)
    foreach ($item in $cases) {
        if ($item -isnot [Collections.IDictionary] -or $item.get_Count() -ne 2) { Stop-VLiteS8S7 'policy cases' }
        $target = Get-VLiteS8S7Member $item 'target' 'policy cases'
        $case = Get-VLiteS8S7Member $item 'case' 'policy cases'
        if (-not (Test-VLiteS8S7Text $target) -or -not (Test-VLiteS8S7Text $case)) { Stop-VLiteS8S7 'policy cases' }
        # A draft's placeholder names no real test: nothing can be produced for it.
        if ([string]::Equals($case, $script:VLiteS8S7PlaceholderCase, [StringComparison]::Ordinal)) { Stop-VLiteS8S7 'policy placeholder case' }
        $pair = [string[]]@($target, $case)
        if ($required.Count -gt 0 -and (Compare-VLiteS8S7Pair $required[$required.Count - 1] $pair) -ge 0) { Stop-VLiteS8S7 'policy cases order' }
        $required.Add($pair)
        $null = $targets.Add($target)
    }
    return [ordered]@{ kind = $Kind; protocol = $protocol; repository = $repository; workflow_path = $path; job_name = $job
        required = $required.ToArray(); targets = [string[]]@($targets) }
}

function Get-VLiteS8S7RequiredCasesSha256($Required) {
    # P3's required_cases_sha256: nonempty, printable and strictly sorted, then SHA-256 of C([{case, target}]).
    $pairs = @($Required)
    if ($pairs.Count -eq 0) { Stop-VLiteS8S7 'required cases' }
    $records = [Collections.Generic.List[object]]::new()
    for ($index = 0; $index -lt $pairs.Count; $index++) {
        $pair = $pairs[$index]
        if ($pair -isnot [array] -or $pair.Count -ne 2 -or -not (Test-VLiteS8S7Text $pair[0]) -or -not (Test-VLiteS8S7Text $pair[1])) { Stop-VLiteS8S7 'required cases' }
        if ($index -gt 0 -and (Compare-VLiteS8S7Pair $pairs[$index - 1] $pair) -ge 0) { Stop-VLiteS8S7 'required cases' }
        $records.Add([ordered]@{ case = [string]$pair[1]; target = [string]$pair[0] })
    }
    return (Get-VLiteS8Sha256 ([Text.Encoding]::ASCII.GetBytes((ConvertTo-VLiteS8C4Canonical ([object[]]$records.ToArray())))))
}

function Read-VLiteS8S7Result([string]$Line) {
    # P3's result_line: "test result: ok. " then three counts, each digits and its exact suffix.
    $prefix = 'test result: ok. '
    if (-not $Line.StartsWith($prefix, [StringComparison]::Ordinal)) { Stop-VLiteS8S7 'log result is not ok' }
    $rest = $Line.Substring($prefix.Length)
    $numbers = [uint64[]]::new(3)
    $suffixes = @(' passed; ', ' failed; ', ' ignored; ')
    for ($index = 0; $index -lt 3; $index++) {
        $at = $rest.IndexOf($suffixes[$index], [StringComparison]::Ordinal)
        if ($at -lt 0) { Stop-VLiteS8S7 'log result is malformed' }
        $digits = $rest.Substring(0, $at)
        $value = [uint64]0
        # NumberStyles.None takes ASCII digits only: no sign, space or separator, and nothing empty.
        if (-not [uint64]::TryParse($digits, [Globalization.NumberStyles]::None, [Globalization.CultureInfo]::InvariantCulture, [ref]$value)) {
            Stop-VLiteS8S7 'log result count'
        }
        $numbers[$index] = $value
        $rest = $rest.Substring($at + $suffixes[$index].Length)
    }
    return ,$numbers
}

function Read-VLiteS8S7Log([byte[]]$Log, [string[]]$Targets) {
    # P3b's verify_log, read the producer's way: the cases and executables come from the log, so a section that
    # would not verify refuses here, and so does any case that is not ok (W2 carries no failed or ignored case).
    if ($null -eq $Log -or $Log.LongLength -gt $script:VLiteS8S7MaxLog) { Stop-VLiteS8S7 'log size' }
    try { $text = [Text.UTF8Encoding]::new($false, $true).GetString($Log) } catch { Stop-VLiteS8S7 'log is not UTF-8' }
    $required = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    foreach ($target in @($Targets)) {
        if (-not (Test-VLiteS8S7Text $target) -or -not $required.Add($target)) { Stop-VLiteS8S7 'log targets' }
    }
    if ($required.Count -eq 0) { Stop-VLiteS8S7 'log targets' }
    $seen = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    $cases = [Collections.Generic.Dictionary[string, string[]]]::new([StringComparer]::Ordinal)
    $executables = [Collections.Generic.Dictionary[string, string]]::new([StringComparer]::Ordinal)
    $current = $null
    $observed = $null
    $summary = $null
    $executable = $null
    foreach ($raw in $text.Split([char]10)) {
        $line = $raw
        if ($line.EndsWith([string][char]13, [StringComparison]::Ordinal)) { $line = $line.Substring(0, $line.Length - 1) }
        $match = $script:VLiteS8S7Line.Match($line)
        if (-not $match.Success) { continue }
        $line = $match.Groups[1].Value
        if ($line.StartsWith('##[group]', [StringComparison]::Ordinal)) {
            if ($null -ne $current) { Stop-VLiteS8S7 'log section is not closed before another group' }
            $group = $line.Substring(9)
            if ($group.StartsWith('lib (', [StringComparison]::Ordinal) -and $group.EndsWith(' named tests)', [StringComparison]::Ordinal)) { $target = 'lib' }
            elseif (-not [string]::Equals($group, 'lib', [StringComparison]::Ordinal)) { $target = $group }
            else { continue }
            if ($required.Contains($target)) {
                if (-not $seen.Add($target)) { Stop-VLiteS8S7 'log has a duplicate section' }
                $current = $target
                $observed = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
                $summary = $null
                $executable = $null
            }
        } elseif ([string]::Equals($line, '##[endgroup]', [StringComparison]::Ordinal)) {
            if ($null -ne $current) {
                if ($null -eq $executable) { Stop-VLiteS8S7 'log section tested executable is missing' }
                if ($null -eq $summary -or $summary[0] -ne [uint64]$observed.Count -or $summary[1] -ne 0 -or $summary[2] -ne 0) {
                    Stop-VLiteS8S7 'log section result is missing or differs from its cases'
                }
                $cases[$current] = [string[]]@($observed)
                $executables[$current] = $executable
                $current = $null
            }
        } elseif ($null -ne $current) {
            if ($line.StartsWith('tested-executable ', [StringComparison]::Ordinal)) {
                $rest = $line.Substring(18)
                $at = $rest.IndexOf(' sha256=', [StringComparison]::Ordinal)
                if ($at -lt 0) { Stop-VLiteS8S7 'log section tested executable is malformed' }
                $named = $rest.Substring(0, $at)
                $sha256 = $rest.Substring($at + 8)
                if (-not (Test-VLiteS8S7Hex $sha256 64)) { Stop-VLiteS8S7 'log section tested executable hash is malformed' }
                if (-not [string]::Equals($named, $current, [StringComparison]::Ordinal)) { Stop-VLiteS8S7 'log section tested executable target differs' }
                if ($null -ne $executable) { Stop-VLiteS8S7 'log section has a duplicate tested executable' }
                $executable = $sha256
                continue
            }
            # P3's case_line: "test ", the name up to the last " ... ", then exactly ok, FAILED or ignored.
            $name = $null
            if ($line.StartsWith('test ', [StringComparison]::Ordinal)) {
                $body = $line.Substring(5)
                $at = $body.LastIndexOf(' ... ', [StringComparison]::Ordinal)
                if ($at -ge 0) {
                    $candidate = $body.Substring(0, $at)
                    $outcome = $body.Substring($at + 5)
                    if ((Test-VLiteS8S7Text $candidate) -and ([Array]::IndexOf([string[]]@('ok', 'FAILED', 'ignored'), [string]$outcome) -ge 0)) {
                        if (-not [string]::Equals($outcome, 'ok', [StringComparison]::Ordinal)) { Stop-VLiteS8S7 "log case is $outcome" }
                        $name = $candidate
                    }
                }
            }
            if ($null -ne $name) {
                if (-not $observed.Add($name)) { Stop-VLiteS8S7 'log case is repeated' }
            } elseif ($line.StartsWith('test result:', [StringComparison]::Ordinal)) {
                $parsed = Read-VLiteS8S7Result $line
                if ($null -ne $summary) { Stop-VLiteS8S7 'log section has a duplicate result' }
                $summary = $parsed
            }
        }
    }
    if ($null -ne $current -or $seen.Count -ne $required.Count) { Stop-VLiteS8S7 'log section is missing or unterminated' }
    $sorted = [string[]]@($seen)
    [Array]::Sort($sorted, [StringComparer]::Ordinal)
    $resultCases = [Collections.Generic.List[object]]::new()
    $resultExecutables = [Collections.Generic.List[object]]::new()
    foreach ($target in $sorted) {
        $names = [string[]]@($cases[$target])
        [Array]::Sort($names, [StringComparer]::Ordinal)
        foreach ($name in $names) { $resultCases.Add([ordered]@{ case = $name; outcome = 'ok'; target = $target }) }
        $resultExecutables.Add([ordered]@{ sha256 = $executables[$target]; target = $target })
    }
    return @{ cases = $resultCases.ToArray(); executables = $resultExecutables.ToArray() }
}

function Read-VLiteS8S7Raw([byte[]]$Bytes, [string]$Rule) {
    # The retained bytes parsed for their identity only; they are retained unchanged.
    if ($null -eq $Bytes -or $Bytes.Length -eq 0 -or $Bytes.LongLength -gt $script:VLiteS8S7MaxJson) { Stop-VLiteS8S7 "$Rule size" }
    try {
        # serde_json refuses a BOM, so the verifier would; ConvertFrom-VLiteS8Json refuses it on both shells.
        $text = [Text.UTF8Encoding]::new($false, $true).GetString($Bytes)
        $json = ConvertFrom-VLiteS8Json $text
    } catch { Stop-VLiteS8S7 "$Rule JSON" }
    if ($json -isnot [Collections.IDictionary]) { Stop-VLiteS8S7 "$Rule JSON" }
    return $json
}

function Assert-VLiteS8S7String($Map, [string]$Name, [string]$Expected, [string]$Rule) {
    $value = Get-VLiteS8S7Member $Map $Name $Rule
    if ($value -isnot [string] -or -not [string]::Equals($value, $Expected, [StringComparison]::Ordinal)) { Stop-VLiteS8S7 $Rule }
}

function Assert-VLiteS8S7Run([byte[]]$Bytes, $Expectation, [string]$HeadSha, [long]$RunId, [long]$Attempt) {
    # P3's raw run checks, and P3c's event.
    $run = Read-VLiteS8S7Raw $Bytes 'raw run'
    if ((ConvertTo-VLiteS8S7Id (Get-VLiteS8S7Member $run 'id' 'raw run id') 'raw run id' -Json) -ne ([decimal]$RunId)) { Stop-VLiteS8S7 'raw run id' }
    if ((ConvertTo-VLiteS8S7Id (Get-VLiteS8S7Member $run 'run_attempt' 'raw run attempt') 'raw run attempt' -Json) -ne ([decimal]$Attempt)) { Stop-VLiteS8S7 'raw run attempt' }
    Assert-VLiteS8S7String $run 'head_sha' $HeadSha 'raw run head_sha'
    Assert-VLiteS8S7String $run 'conclusion' 'success' 'raw run conclusion'
    Assert-VLiteS8S7String $run 'path' $Expectation.workflow_path 'raw run path'
    Assert-VLiteS8S7String (Get-VLiteS8S7Member $run 'repository' 'raw run repository') 'full_name' $Expectation.repository 'raw run repository'
    $event = Get-VLiteS8S7Member $run 'event' 'raw run event'
    if ($event -isnot [string] -or ([Array]::IndexOf([string[]]$script:VLiteS8S7Events, [string]$event) -lt 0)) { Stop-VLiteS8S7 'raw run event' }
}

function Assert-VLiteS8S7Job([byte[]]$Bytes, $Expectation, [string]$HeadSha, [long]$RunId, [long]$Attempt, [long]$JobId) {
    # P3's raw job checks.
    $job = Read-VLiteS8S7Raw $Bytes 'raw job'
    if ((ConvertTo-VLiteS8S7Id (Get-VLiteS8S7Member $job 'id' 'raw job id') 'raw job id' -Json) -ne ([decimal]$JobId)) { Stop-VLiteS8S7 'raw job id' }
    if ((ConvertTo-VLiteS8S7Id (Get-VLiteS8S7Member $job 'run_id' 'raw job run_id') 'raw job run_id' -Json) -ne ([decimal]$RunId)) { Stop-VLiteS8S7 'raw job run_id' }
    if ((ConvertTo-VLiteS8S7Id (Get-VLiteS8S7Member $job 'run_attempt' 'raw job attempt') 'raw job attempt' -Json) -ne ([decimal]$Attempt)) { Stop-VLiteS8S7 'raw job attempt' }
    Assert-VLiteS8S7String $job 'head_sha' $HeadSha 'raw job head_sha'
    Assert-VLiteS8S7String $job 'name' $Expectation.job_name 'raw job name'
    Assert-VLiteS8S7String $job 'conclusion' 'success' 'raw job conclusion'
}

function New-VLiteS8S7GitResolver([string]$Root = $script:VLiteS8Repo) {
    # The workflow file's blob at the head commit, from this checkout's object store. The path must name a blob.
    # L1-F2: no inherited GIT_* variable (in any case) reaches either git, so none can lend it another repository or
    # object store. A closure sees no script function (s8-go.ps1's Clear-VLiteS8GitEnvironment), so the scrub is
    # inline: each one is cleared for the two reads and restored after them.
    return {
        param([string]$Commit, [string]$Path)
        # Windows PowerShell 5.1 turns a native command's stderr into an error under a caller's 'Stop'.
        $ErrorActionPreference = 'Continue'
        $object = "${Commit}:$Path"
        $saved = [Collections.Generic.Dictionary[string, string]]::new([StringComparer]::Ordinal)
        foreach ($entry in @([Environment]::GetEnvironmentVariables().GetEnumerator())) {
            $name = [string]$entry.Key
            if ($name.ToUpperInvariant().StartsWith('GIT_', [StringComparison]::Ordinal)) { $saved[$name] = [string]$entry.Value }
        }
        try {
            foreach ($name in @($saved.Keys)) { [Environment]::SetEnvironmentVariable($name, [NullString]::Value) }
            $type = @(& git -C $Root cat-file -t $object 2>$null)
            if ($LASTEXITCODE -ne 0 -or $type.Count -ne 1 -or -not [string]::Equals([string]$type[0], 'blob', [StringComparison]::Ordinal)) { throw 'not a blob' }
            $oid = @(& git -C $Root rev-parse --verify --quiet $object 2>$null)
            if ($LASTEXITCODE -ne 0) { throw 'not resolved' }
            $oid
        } finally {
            foreach ($name in @($saved.Keys)) { [Environment]::SetEnvironmentVariable($name, $saved[$name]) }
        }
    }.GetNewClosure()
}

function Get-VLiteS8S7WorkflowBlob([string]$HeadSha, [string]$Path, [scriptblock]$Resolver) {
    try { $output = @(& $Resolver $HeadSha $Path) } catch { Stop-VLiteS8S7 'workflow blob' }
    if ($output.Count -ne 1 -or -not (Test-VLiteS8S7Hex $output[0] 40)) { Stop-VLiteS8S7 'workflow blob' }
    return [string]$output[0]
}

function Assert-VLiteS8S7Profile($Value, [int]$Depth = 0) {
    # P3's restricted(): printable-ASCII strings of at most 4096 bytes, integers up to 2^53-1, arrays and objects.
    if ($Depth -gt 8) { Stop-VLiteS8S7 'result profile' }
    if ($Value -is [Collections.IDictionary]) {
        foreach ($key in @($Value.Keys)) {
            if (-not (Test-VLiteS8S7Text $key)) { Stop-VLiteS8S7 'result profile' }
            Assert-VLiteS8S7Profile $Value[$key] ($Depth + 1)
        }
    } elseif ($Value -is [array]) {
        foreach ($item in $Value) { Assert-VLiteS8S7Profile $item ($Depth + 1) }
    } elseif ($Value -is [string]) {
        if ($Value.Length -gt 4096 -or $Value -cmatch '[^\x20-\x7e]') { Stop-VLiteS8S7 'result profile' }
    } elseif ($Value -is [long] -or $Value -is [int]) {
        if ($Value -lt 0 -or $Value -gt ([decimal]$script:VLiteS8S7MaxSafe)) { Stop-VLiteS8S7 'result profile' }
    } else { Stop-VLiteS8S7 'result profile' }
}

function New-VLiteS8S7Ref([byte[]]$Bytes, [string]$MediaType, $Revision) {
    # G's ArtifactRef: objects/<raw SHA-256>, a nonzero length, the media type and the retained ETag exactly.
    if ($Revision -isnot [string] -or $Revision -cnotmatch '\A[\x21-\x7e]{1,128}\z') { Stop-VLiteS8S7 'retention revision' }
    if ($null -eq $Bytes -or $Bytes.Length -eq 0) { Stop-VLiteS8S7 'artifact is empty' }
    $sha256 = Get-VLiteS8Sha256 $Bytes
    return [ordered]@{ byte_length = [long]$Bytes.LongLength; media_type = $MediaType; name = "objects/$sha256"
        raw_sha256 = $sha256; retention_revision = $Revision }
}

function Publish-VLiteS8S7Object([scriptblock]$Publish, [byte[]]$Bytes, [string]$MediaType, [string]$Rule) {
    $name = 'objects/' + (Get-VLiteS8Sha256 $Bytes)
    try { $answer = @(& $Publish $name ([byte[]]$Bytes.Clone()) $MediaType) }
    catch {
        # The store's refusals are a fixed vocabulary; anything else is reported without its message.
        $message = [string]$_.Exception.Message
        if ($message -cmatch '\As8_evidence_refused: [a-z0-9 -]{1,40}\z') { Stop-VLiteS8S7 "$Rule publish ($message)" }
        Stop-VLiteS8S7 "$Rule publish"
    }
    if ($answer.Count -ne 1) { Stop-VLiteS8S7 "$Rule publish" }
    return (New-VLiteS8S7Ref $Bytes $MediaType $answer[0])
}

function ConvertTo-VLiteS8S7Result($Facts, $Sources) {
    $record = [ordered]@{
        captured_unix_ms = $Facts.captured
        cases = $Facts.cases
        counts = [ordered]@{ expected = [long]$Facts.cases.Count; failed = [long]0; ignored = [long]0; passed = [long]$Facts.cases.Count }
        head_sha = $Facts.head_sha
        job = [ordered]@{ conclusion = 'success'; id = $Facts.job_id; name = $Facts.job_name }
        repository = $Facts.repository
        run = [ordered]@{ attempt = $Facts.attempt; conclusion = 'success'; id = $Facts.run_id }
        schema = $script:VLiteS8S7Schema
        sources = [ordered]@{ job = $Sources.job; log = $Sources.log; run = $Sources.run }
        tested_executables = $Facts.executables
        workflow = [ordered]@{ blob_oid = $Facts.blob_oid; commit = $Facts.head_sha; path = $Facts.workflow_path }
    }
    Assert-VLiteS8S7Profile $record
    try { $bytes = [Text.Encoding]::ASCII.GetBytes((ConvertTo-VLiteS8C4Canonical $record)) } catch { Stop-VLiteS8S7 'result profile' }
    if ($bytes.LongLength -gt $script:VLiteS8S7MaxJson) { Stop-VLiteS8S7 'result exceeds its bound' }
    return ,$bytes
}

function Invoke-VLiteS8S7Provenance {
    param([byte[]]$Policy, [string]$Kind, [string]$HeadSha, $RunId, $Attempt, $Sender, [scriptblock]$Publish,
        [scriptblock]$PublishLog, [scriptblock]$Resolver, [scriptblock]$Clock)
    $expectation = Get-VLiteS8S7Expectation $Policy $Kind
    if (-not (Test-VLiteS8S7Hex $HeadSha 40)) { Stop-VLiteS8S7 'head commit' }
    $run = ConvertTo-VLiteS8S7Id $RunId 'run id'
    $attempt = ConvertTo-VLiteS8S7Id $Attempt 'attempt'
    if ($null -eq $Sender -or $null -eq $Publish -or $null -eq $PublishLog) { Stop-VLiteS8S7 'sender and publishers are required' }
    if ($null -eq $Resolver) { $Resolver = New-VLiteS8S7GitResolver }
    if ($null -eq $Clock) { $Clock = { [DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds() } }
    $jobId = ConvertTo-VLiteS8S7Id (Find-VLiteS8GitHubJob -Repository $expectation.repository -RunId $run -Attempt $attempt -JobName $expectation.job_name -Sender $Sender) 'job id'
    $sources = Get-VLiteS8GitHubSources -Repository $expectation.repository -RunId $run -Attempt $attempt -JobId $jobId -Sender $Sender
    Assert-VLiteS8S7Run $sources.run $expectation $HeadSha $run $attempt
    Assert-VLiteS8S7Job $sources.job $expectation $HeadSha $run $attempt $jobId
    $log = Read-VLiteS8S7Log $sources.log $expectation.targets
    $ran = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    foreach ($case in $log.cases) { $null = $ran.Add($case.target + [char]10 + $case.case) }
    foreach ($pair in $expectation.required) {
        if (-not $ran.Contains($pair[0] + [char]10 + $pair[1])) { Stop-VLiteS8S7 'a required case did not run' }
    }
    $blob = Get-VLiteS8S7WorkflowBlob $HeadSha $expectation.workflow_path $Resolver
    try { $now = @(& $Clock) } catch { Stop-VLiteS8S7 'capture time' }
    if ($now.Count -ne 1 -or ($now[0] -isnot [long] -and $now[0] -isnot [int]) -or $now[0] -le 0 -or $now[0] -gt ([decimal]$script:VLiteS8S7MaxSafe)) { Stop-VLiteS8S7 'capture time' }
    $digest = Get-VLiteS8S7RequiredCasesSha256 $expectation.required
    $facts = @{ captured = [long]$now[0]; cases = $log.cases; executables = $log.executables; head_sha = $HeadSha; job_id = $jobId
        job_name = $expectation.job_name; repository = $expectation.repository; attempt = $attempt; run_id = $run; blob_oid = $blob
        workflow_path = $expectation.workflow_path }
    # W2's bound before anything is retained: each source reference at its longest revision.
    $longest = '~' * 128
    $null = ConvertTo-VLiteS8S7Result $facts @{ run = (New-VLiteS8S7Ref $sources.run $script:VLiteS8S7JsonType $longest)
        job = (New-VLiteS8S7Ref $sources.job $script:VLiteS8S7JsonType $longest); log = (New-VLiteS8S7Ref $sources.log $script:VLiteS8S7LogType $longest) }
    $refs = [ordered]@{}
    $refs.run = Publish-VLiteS8S7Object $Publish $sources.run $script:VLiteS8S7JsonType 'run'
    $refs.job = Publish-VLiteS8S7Object $Publish $sources.job $script:VLiteS8S7JsonType 'job'
    $refs.log = Publish-VLiteS8S7Object $PublishLog $sources.log $script:VLiteS8S7LogType 'log'
    $bytes = ConvertTo-VLiteS8S7Result $facts $refs
    $resultRef = Publish-VLiteS8S7Object $Publish $bytes $script:VLiteS8S7JsonType 'result'
    $counts = [ordered]@{ expected = [long]$log.cases.Count; passed = [long]$log.cases.Count; failed = [long]0; ignored = [long]0 }
    $output = [ordered]@{ kind = $Kind; result = $bytes; result_ref = $resultRef; sources = $refs }
    if ([string]::Equals($Kind, 's7', [StringComparison]::Ordinal)) {
        $output.s7_evidence = [ordered]@{ repository = $expectation.repository; implementation_commit = $HeadSha; workflow_commit = $HeadSha
            ci_run_id = $run; run_attempt = $attempt; job_id = $jobId; job_name = $expectation.job_name; conclusion = 'success'
            counts = $counts; required_cases_sha256 = $digest; retained_result = $resultRef }
    } else {
        # A prerequisite's evidence is W2's reference alone: a W2 result has no typed semantic digest (P4 ruling 1).
        $output.prerequisite = [ordered]@{ kind = $Kind; implementation_commit = $HeadSha; protocol = $expectation.protocol
            evidence = [ordered]@{ artifact = $resultRef } }
    }
    return $output
}
