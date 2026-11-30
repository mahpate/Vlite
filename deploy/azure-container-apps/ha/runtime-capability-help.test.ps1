#Requires -Version 7.2
# Offline tests for the runtime_capability help-output parser (runtime-capability-help.ps1).
# All output is synthetic; nothing runs an image, a process or Azure, and nothing is marked qualified.
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'runtime-capability-help.ps1')
. (Join-Path $PSScriptRoot 'qualification-protocol.ps1')

function Assert($Condition, [string]$Message) {
    if (-not $Condition) { throw $Message }
}

function Assert-Refused([scriptblock]$Action, [string]$Code) {
    try { & $Action } catch {
        Assert ($_.Exception.Message.StartsWith("${Code}:", [StringComparison]::Ordinal)) "expected $Code, got: $($_.Exception.Message)"
        return
    }
    throw "expected refusal $Code"
}

function Bytes([string]$Text) { [Text.UTF8Encoding]::new($false).GetBytes($Text) }

$repo = Resolve-Path (Join-Path $PSScriptRoot '..\..\..')
$rust = Get-Content -Raw -LiteralPath (Join-Path $repo 'src\bin\vlite-server.rs')
$block = [regex]::Match($rust, '(?s)const SERVER_FLAGS: &\[&str\] = &\[(.*?)\];')
Assert $block.Success 'SERVER_FLAGS must exist in src/bin/vlite-server.rs'
$serverFlags = @([regex]::Matches($block.Groups[1].Value, '"(--[a-z0-9-]+)"') | ForEach-Object { $_.Groups[1].Value })
Assert ($serverFlags.Count -gt 0) 'SERVER_FLAGS must list flags'

# Drift: every flag the gate requires is listed by the binary's --help; otherwise the gate can never be met.
foreach ($flag in $script:VLiteHaRequiredServerFlags) {
    Assert ($serverFlags -ccontains $flag) "gate requires $flag but vlite-server --help does not list it"
}

# Output shape matches main(): usage text, a note line, then the final flags line and one newline.
$help = "Usage: vlite-server <db> [options]`nvlite-server --help (only as the sole argument): print this text`n" +
    "server flags: $($serverFlags -join ' ')`n"
$parsed = @(ConvertFrom-VLiteHaServerHelpOutput -Stdout (Bytes $help))
Assert (($parsed -join ' ') -ceq ($serverFlags -join ' ')) 'parser must return the listed flags in printed order'

# Parsed flags compose with the existing criterion; this meets one criterion only, never a qualification.
$image = 'example.azurecr.io/vlite@sha256:' + ('a' * 64)
$observation = @{ imageReference = $image; platform = @{ os = 'linux'; architecture = 'amd64' }; serverFlags = $parsed }
Assert (@(Test-VLiteHaQualificationCriteria -Gate 'runtime_capability' -Observation $observation -ImageDigest $image).Count -eq 0) 'parsed flags must satisfy the flag criterion'
$observation.serverFlags = @($parsed | Where-Object { $_ -cne '--reader-apply-file' })
Assert (@(Test-VLiteHaQualificationCriteria -Gate 'runtime_capability' -Observation $observation -ImageDigest $image) -ccontains 'runtime_capability_missing') 'a missing required flag must still block'

# Refusals: anything other than exactly one well-formed final flags line.
$code = 'runtime_help_output_malformed'
$cases = [ordered]@{
    'empty output' = [byte[]]@()
    'oversized output' = (Bytes (('x' * 70000) + "`nserver flags: --a`n"))
    'invalid UTF-8' = [byte[]](@(0xff) + (Bytes "`nserver flags: --a`n"))
    'byte-order mark' = [byte[]](@(0xef, 0xbb, 0xbf) + (Bytes "server flags: --a`n"))
    'CRLF line ending' = (Bytes "usage`r`nserver flags: --a`r`n")
    'no trailing newline' = (Bytes "usage`nserver flags: --a")
    'extra trailing line' = (Bytes "usage`nserver flags: --a`n`n")
    'flags line not last' = (Bytes "server flags: --a`nusage`n")
    'two flags lines' = (Bytes "server flags: --b`nserver flags: --a`n")
    'no flags' = (Bytes "usage`nserver flags: `n")
    'missing separator space' = (Bytes "usage`nserver flags:--a`n")
    'double space' = (Bytes "usage`nserver flags: --a  --b`n")
    'trailing space' = (Bytes "usage`nserver flags: --a `n")
    'tab separator' = (Bytes "usage`nserver flags: --a`t--b`n")
    'short option' = (Bytes "usage`nserver flags: -a`n")
    'uppercase flag' = (Bytes "usage`nserver flags: --Serve-mode`n")
    'flag with value' = (Bytes "usage`nserver flags: --serve-mode=writer`n")
    'bare dashes' = (Bytes "usage`nserver flags: --`n")
    'trailing hyphen' = (Bytes "usage`nserver flags: --serve-`n")
    'duplicate flag' = (Bytes "usage`nserver flags: --a --a`n")
    'NUL byte' = (Bytes "usage`0`nserver flags: --a`n")
}
foreach ($name in $cases.Keys) {
    $bytes = $cases[$name]
    Assert-Refused { ConvertFrom-VLiteHaServerHelpOutput -Stdout $bytes } $code
}
# The flags line alone is accepted: the parser does not judge the usage text.
Assert ((@(ConvertFrom-VLiteHaServerHelpOutput -Stdout (Bytes "server flags: --a --b-c2`n")) -join ',') -ceq '--a,--b-c2') 'single flags line must parse'

# Static boundaries: a pure parser, no execution or network, unwired from deploy.ps1, no qualification claim.
$source = Get-Content -Raw -LiteralPath (Join-Path $PSScriptRoot 'runtime-capability-help.ps1')
$sourceCode = ($source -split "`n" | Where-Object { $_ -notmatch '^\s*#' }) -join "`n"
Assert (-not ($sourceCode -match '(?i)Start-Process|Invoke-Expression|Invoke-RestMethod|Invoke-WebRequest|HttpClient|\bdocker\b|\baz\b|\bexec\b|Get-Content|ReadAllBytes|\s&\s')) 'parser must not execute, read files or call a network'
Assert (-not ($sourceCode -match '(?i)collectedAt|vlite\.ha-qualification-evidence|imageDigest|platform')) 'parser must not build evidence envelopes or claim image or platform binding'
$deploy = Get-Content -Raw -LiteralPath (Join-Path $PSScriptRoot 'deploy.ps1')
Assert (-not $deploy.Contains('runtime-capability-help')) 'deploy.ps1 must not reference the help parser'
Assert ($deploy -match 'HA deployment is blocked: no approved verifier is wired for the digest-bound linux/amd64') 'deployment refusal must remain'

Write-Output 'runtime-capability-help tests passed'
