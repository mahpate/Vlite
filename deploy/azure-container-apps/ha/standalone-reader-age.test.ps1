#Requires -Version 7.2
# Offline tests of the standalone fixture's reader round (standalone-fixture\assert.ps1 -Phase reader, TEST-ONLY):
# the actual script runs against a simulated loopback gateway. This file's Invoke-WebRequest and Start-Sleep
# shadow the cmdlets for the script, so no request leaves the process, every token is synthetic and no time passes.
# Encrypted maintenance qualifies a reader-backed read only with exactly one confirmation age
# (x-vlite-applied-age-ms) within 10,000 ms. Ages 0 and 10000 qualify. A missing, duplicated, over-bound or
# malformed age on a 200 read or on an expected 404 read fails the round at that read, without a retry.
# The control: a lagging reader epoch, which the reader can still outgrow, is retried.
$ErrorActionPreference = 'Stop'

function Assert($Condition, [string]$Message) { if (-not $Condition) { throw $Message } }

# The script resolves variables and commands through this scope, and it has its own $seed, $tokens and a
# $Token parameter in Call, so everything the mocks read lives in this one uniquely named table.
$ageSimulation = @{
    Gateway = 'http://127.0.0.1:18080'; Token = 'synthetic-tenant-token'; Lineage = '00000000000046b4'
    Reads = [Collections.Generic.List[string]]::new(); Replies = @{}
    Case = $null; Requests = [Collections.Generic.List[string]]::new(); Sleeps = [Collections.Generic.List[string]]::new(); Attempts = 0; Next = 0
}
# Round 1 reads, in order: the seed vectors, the churn survivors and three deleted churn ids (404).
$docs = @{ 1 = '[1.0,0.0]'; 2 = '[0.0,1.0]'; 3 = '[0.75,0.75]' }
foreach ($id in 1..3) {
    $ageSimulation.Reads.Add("docs/vectors/$id")
    $ageSimulation.Replies["docs/vectors/$id"] = @(200, "{`"id`":`"$id`",`"vector`":$($docs[$id])}")
}
foreach ($id in 1..20) {
    # The final (fourth) churn pass vector.
    $vector = @(0..255 | ForEach-Object { [double](($id * 31 + $_ * 7 + 4 * 13) % 97) / 97.0 })
    $ageSimulation.Reads.Add("churn/vectors/$id")
    $ageSimulation.Replies["churn/vectors/$id"] = @(200, ([ordered]@{ id = "$id"; vector = $vector } | ConvertTo-Json -Compress))
}
foreach ($id in 21, 150, 300) {
    $ageSimulation.Reads.Add("churn/vectors/$id")
    $ageSimulation.Replies["churn/vectors/$id"] = @(404, '{"error":"vector not found"}')
}
$readCount = $ageSimulation.Reads.Count

# One reader response per request, in the shape Invoke-WebRequest returns: a case-insensitive header
# dictionary whose values are string arrays, so a repeated header carries every value.
function Invoke-WebRequest {
    param([string]$Method, [string]$Uri, [hashtable]$Headers, $Body, [string]$ContentType, [switch]$SkipHttpErrorCheck, [int]$TimeoutSec)
    $sim = $ageSimulation
    $index = $sim.Requests.Count
    $sim.Requests.Add("$Method $Uri")
    # Every attempt reads in the script's order from the first read, and may stop early at a failed read.
    $prefix = "$($sim.Gateway)/v1/collections/"
    $path = if ($Uri.StartsWith($prefix, [StringComparison]::Ordinal)) { $Uri.Substring($prefix.Length) } else { '' }
    if ($path -ceq $sim.Reads[0]) { $sim.Attempts++; $sim.Next = 0 }
    if ($sim.Attempts -gt $sim.Case.Retries + 1) { throw 'simulated gateway: a read beyond the allowed attempts' }
    if ($Method -cne 'GET' -or $sim.Next -ge $sim.Reads.Count -or $path -cne $sim.Reads[$sim.Next] -or $null -ne $Body -or
        $null -eq $Headers -or $Headers['Authorization'] -cne "Bearer $($sim.Token)") {
        throw "simulated gateway: unexpected request $Method $Uri"
    }
    $sim.Next++
    $status, $content = $sim.Replies[$path]
    if ($status -ge 400 -and -not $SkipHttpErrorCheck) { throw "Response status code does not indicate success: $status." }
    $age = $sim.Case.Age
    if ($path -ceq $sim.Case.At) { $age = $sim.Case.AtAge }
    $epoch = if ($sim.Case.LagFirst -and $index -eq 0) { '1' } else { '2' }
    $reply = [Collections.Generic.Dictionary[string, Collections.Generic.IEnumerable[string]]]::new([StringComparer]::OrdinalIgnoreCase)
    $reply['x-vlite-applied-sequence'] = [string[]]@('41')
    $reply['x-vlite-epoch'] = [string[]]@($epoch)
    $reply['x-vlite-lineage'] = [string[]]@($sim.Lineage)
    $reply['x-vlite-binding-generation'] = [string[]]@('3')
    if ($age.Count -gt 0) { $reply['x-vlite-applied-age-ms'] = [string[]]$age }
    [pscustomobject]@{ StatusCode = $status; Content = $content; Headers = $reply }
}
function Start-Sleep {
    param([int]$Seconds, [int]$Milliseconds)
    $ageSimulation.Sleeps.Add("$Seconds s $Milliseconds ms")
    if ($ageSimulation.Sleeps.Count -gt $ageSimulation.Case.Retries) { throw 'simulated clock: an unexpected retry' }
}

$assertScript = Join-Path $PSScriptRoot 'standalone-fixture' 'assert.ps1'
$root = Join-Path ([IO.Path]::GetTempPath()) "vlite-reader-age-$([Guid]::NewGuid().ToString('N'))"
New-Item -ItemType Directory -Path $root | Out-Null
try {
    $tokensFile = Join-Path $root 'tokens.txt'
    [IO.File]::WriteAllText($tokensFile, 'VLITE_FIXTURE_TOKENS ' + ([ordered]@{
                tenant = 'synthetic-tenant'; lineage = $ageSimulation.Lineage; credential = 'synthetic-credential'
                token = $ageSimulation.Token; revoked_credential = 'synthetic-revoked'; revoked_token = 'synthetic-revoked-token'
            } | ConvertTo-Json -Compress) + "`n")

    # Age is every read's header values (none: no header); At names one read that carries AtAge instead.
    function Invoke-ReaderRound([hashtable]$Overrides) {
        $settings = @{ Age = @('0'); At = $null; AtAge = @(); LagFirst = $false; MinEpoch = 1; Retries = 0 }
        foreach ($key in $Overrides.Keys) { $settings[$key] = $Overrides[$key] }
        $ageSimulation.Case = $settings
        $ageSimulation.Requests.Clear(); $ageSimulation.Sleeps.Clear(); $ageSimulation.Attempts = 0; $ageSimulation.Next = 0
        $stateDir = Join-Path $root ([Guid]::NewGuid().ToString('N'))
        $result = @{ Output = $null; Failure = $null; Saved = $null }
        try {
            $result.Output = @(& $assertScript -GatewayUrl $ageSimulation.Gateway -TokensFile $tokensFile -Phase reader -StateDir $stateDir `
                    -MinReaderEpoch $settings.MinEpoch -LocalQualification)
        } catch { $result.Failure = $_.Exception.Message }
        $saved = Join-Path $stateDir 'reader-1.json'
        if (Test-Path -LiteralPath $saved) { $result.Saved = [IO.File]::ReadAllText($saved) | ConvertFrom-Json -AsHashtable }
        $result.Requests = $ageSimulation.Requests.Count
        $result.Sleeps = $ageSimulation.Sleeps.Count
        $result
    }

    $passing = @(
        @{ Label = 'age 0 ms on every read'; Age = @('0') }
        @{ Label = 'age 10000 ms on every read'; Age = @('10000') }
        @{ Label = 'control: a lagging epoch is retried, then qualifies'; Age = @('0'); LagFirst = $true; MinEpoch = 2; Retries = 1 }
    )
    foreach ($case in $passing) {
        $retries = if ($case.ContainsKey('Retries')) { $case.Retries } else { 0 }
        $r = Invoke-ReaderRound $case
        $label = $case.Label
        Assert ($null -eq $r.Failure) "$label`: the round failed: $($r.Failure)"
        Assert ($r.Output.Count -eq 1 -and $r.Output[0] -ceq "assert reader/1 passed: $readCount reader-backed reads, epochs 2") "$label`: wrong result line"
        # The lagging epoch fails each retried attempt at its first read.
        Assert ($r.Requests -eq $readCount + $retries -and $r.Sleeps -eq $retries) "$label`: $($r.Requests) reads and $($r.Sleeps) retries"
        $saved = $r.Saved
        Assert ($null -ne $saved -and $saved.checks.Count -eq 1 -and $saved.checks[0].name -ceq 'reader answers every data read' -and
            $saved.checks[0].ok -eq $true -and $saved.reader_served_responses -eq $r.Requests) "$label`: wrong saved checks"
        $evidence = $saved.reader_evidence
        Assert ($evidence.attempts -eq $retries + 1 -and $evidence.reads.Count -eq $readCount) "$label`: wrong saved reader evidence"
        for ($i = 0; $i -lt $readCount; $i++) {
            $read = $evidence.reads[$i]
            $path = $ageSimulation.Reads[$i]
            Assert ($read.path -ceq $path -and $read.status -eq $ageSimulation.Replies[$path][0] -and
                $read.reader.applied_age_ms -ceq $case.Age[0] -and $read.reader.lineage -ceq $ageSimulation.Lineage) "$label`: wrong evidence for $path"
        }
    }

    $targets = @('docs/vectors/2', 'churn/vectors/150')
    Assert ($ageSimulation.Replies[$targets[0]][0] -eq 200 -and $ageSimulation.Replies[$targets[1]][0] -eq 404) 'The targets must be a 200 read and an expected 404 read.'
    $ages = @(
        @{ Label = 'missing'; Age = @() }
        @{ Label = 'duplicated, same value'; Age = @('5', '5') }
        @{ Label = 'duplicated, different values'; Age = @('0', '10000') }
        @{ Label = 'duplicated in one header value'; Age = @('5, 5') }
        @{ Label = 'over the bound by 1 ms'; Age = @('10001') }
        @{ Label = 'largest five-digit value'; Age = @('99999') }
        @{ Label = 'over Int32 range'; Age = @('99999999999') }
        @{ Label = 'empty'; Age = @('') }
        @{ Label = 'negative'; Age = @('-1') }
        @{ Label = 'explicit plus sign'; Age = @('+5') }
        @{ Label = 'fractional'; Age = @('5.0') }
        @{ Label = 'exponent'; Age = @('1e3') }
        @{ Label = 'hexadecimal'; Age = @('0x10') }
        @{ Label = 'non-ASCII digit'; Age = @([string][char]0x0665) }
    )
    $refusals = 0
    foreach ($target in $targets) {
        $position = $ageSimulation.Reads.IndexOf($target)
        foreach ($bad in $ages) {
            $label = "$($bad.Label) age on $target ($($ageSimulation.Replies[$target][0]))"
            # Every other read carries the largest qualifying age.
            $r = Invoke-ReaderRound @{ Age = @('10000'); At = $target; AtAge = $bad.Age }
            Assert ($null -eq $r.Output -and $null -ne $r.Failure -and
                $r.Failure.StartsWith("assert reader/1 failed: reader confirmation age ($target ", [StringComparison]::Ordinal)) "$label`: expected an immediate age refusal, got: $($r.Failure)"
            Assert ($r.Sleeps -eq 0 -and $r.Requests -eq $position + 1) "$label`: $($r.Requests) reads and $($r.Sleeps) retries, wanted $($position + 1) reads and none"
            $saved = $r.Saved
            Assert ($null -ne $saved -and $saved.checks.Count -eq 1 -and $saved.checks[0].name -ceq 'reader confirmation age' -and
                $saved.checks[0].ok -eq $false -and $null -eq $saved.reader_evidence -and $saved.reader_served_responses -eq $position + 1) "$label`: wrong saved state"
            $refusals++
        }
    }
} finally {
    Remove-Item -LiteralPath $root -Recurse -Force
}

"PASS: standalone reader age ($($passing.Count) qualifying rounds, $refusals immediate refusals)."
