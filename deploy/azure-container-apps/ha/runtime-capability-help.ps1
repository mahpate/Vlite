#Requires -Version 7.2
# Offline parser for `vlite-server --help` stdout (design-tenant-provisioning PRD section 15,
# "runtime_capability help prerequisite"). It returns the flags printed on the final
# `server flags: <flag> ...` line, or throws `runtime_help_output_malformed`.
# Capability text only: it does not run an image or a process, read files, call Azure, build an
# evidence envelope, or prove that the bytes came from a given image digest or linux/amd64 platform.
# The runtime_capability collector (registry identity, index/manifest platform selection and
# digest-bound execution) is unspecified; deploy.ps1 does not reference this file.

$script:VLiteHaHelpMaxBytes = 65536
$script:VLiteHaHelpFlagsPrefix = 'server flags: '

function ConvertFrom-VLiteHaServerHelpOutput {
    param([Parameter(Mandatory)][AllowEmptyCollection()][byte[]]$Stdout)
    $refuse = 'runtime_help_output_malformed'
    if ($Stdout.Length -eq 0 -or $Stdout.Length -gt $script:VLiteHaHelpMaxBytes) { throw "${refuse}: output is empty or larger than 64 KiB." }
    if ($Stdout.Length -ge 3 -and $Stdout[0] -eq 0xef -and $Stdout[1] -eq 0xbb -and $Stdout[2] -eq 0xbf) {
        throw "${refuse}: output starts with a byte-order mark."
    }
    try { $text = [Text.UTF8Encoding]::new($false, $true).GetString($Stdout) } catch { throw "${refuse}: output is not valid UTF-8." }
    # println! ends the output with exactly one LF; any other control character is refused.
    if ($text -cmatch '[\x00-\x09\x0b-\x1f\x7f]' -or -not $text.EndsWith("`n") -or $text.EndsWith("`n`n")) {
        throw "${refuse}: output must be LF-terminated text with no other control characters."
    }
    $lines = $text.Substring(0, $text.Length - 1).Split("`n")
    $flagLines = @($lines | Where-Object { $_.StartsWith('server flags:', [StringComparison]::Ordinal) })
    $last = $lines[-1]
    if ($flagLines.Count -ne 1 -or -not $last.StartsWith($script:VLiteHaHelpFlagsPrefix, [StringComparison]::Ordinal)) {
        throw "${refuse}: exactly one final 'server flags: ' line is required."
    }
    $flags = $last.Substring($script:VLiteHaHelpFlagsPrefix.Length).Split(' ')
    $seen = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    foreach ($flag in $flags) {
        if ($flag -cnotmatch '^--[a-z][a-z0-9]*(-[a-z0-9]+)*$' -or -not $seen.Add($flag)) {
            throw "${refuse}: flags must be unique single-space-separated long options."
        }
    }
    [string[]]$flags  # Enumerated; wrap the call in @() to keep a list.
}
