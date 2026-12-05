#Requires -Version 5.1
<#
DD-009 S8 successor route: the route a staged suffix run claims (CR-I8-2; decision 41's section 1.8 addendum,
amendment 1). The harness retains these exact bytes create-only, and the suffix step's request references them as
its successor_route value (dd009-d9-v1-values.md, section C), so the verb reads exactly the retained evidence.

Test-VLiteS8SuccessorWriter Writer AppResourceId   -> CR-I8-2's check 2 on the writer URL, as successor_route.rs checks it
ConvertTo-VLiteS8SuccessorRoute Tenant Writer Audience Lineage Epoch AppResourceId
                                                   -> the route's exact bytes: check 1's fixed fields and check 2, held
                                                      before any write, and the u64 lineage as its exact decimal

A route names the authority record's lineage, which seed-publish generates (decision 35(h) ruling 3), so this module
runs only after the seed step; no module before it names a lineage. Refusals throw a pinned message naming the field,
never a value. dd009-s8-successor-route.md describes it.
#>
if (-not (Test-Path Function:\ConvertTo-VLiteS8C4Canonical)) { . (Join-Path $PSScriptRoot 's8-c4-evidence.ps1') }

# CR-I8-2's bound on the route's bytes (successor_route.rs, MAX_ROUTE_BYTES); the suffix step's route-artifact type
# (s8-driver-steps.ps1) holds the same bound.
$script:VLiteS8SuccessorRouteMaxBytes = 16384

function Test-VLiteS8SuccessorWriter([string]$Writer, [string]$AppResourceId) {
    # CR-I8-2's check 2 (successor_route.rs): "https://" and a host of at most 253 characters, nothing else; at least three
    # labels of 1-63 lowercase letters, digits and hyphens, none starting or ending with a hyphen; the first label the
    # transfer target app's name, the last segment of its resource ID, compared ASCII-lowercase as Rust's
    # eq_ignore_ascii_case compares it: only A-Z fold, so a non-ASCII character never matches an ASCII label, whatever
    # the runtime's Unicode casing would make of it (.NET lowers U+212A to k; .NET Framework does not).
    if (-not $Writer.StartsWith('https://', [StringComparison]::Ordinal)) { return $false }
    $fqdn = $Writer.Substring(8)
    if ($fqdn.Length -gt 253) { return $false }
    $labels = $fqdn.Split([char]'.')
    if ($labels.Count -lt 3) { return $false }
    foreach ($label in $labels) { if ($label -cnotmatch '\A[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?\z') { return $false } }
    $segments = $AppResourceId.Split([char]'/')
    $app = $segments[$segments.Count - 1]
    $lower = [Text.StringBuilder]::new($app.Length)
    foreach ($character in $app.ToCharArray()) {
        $code = [int]$character
        if ($code -ge 65 -and $code -le 90) { $code += 32 }
        $null = $lower.Append([char]$code)
    }
    return [string]::Equals($labels[0], $lower.ToString(), [StringComparison]::Ordinal)
}

function ConvertTo-VLiteS8SuccessorRoute($Tenant, $Writer, $Audience, $Lineage, $Epoch, $AppResourceId) {
    # Check 1's fixed fields: a dedicated, writer-only route with no reader or authority mode and disposable-v1's binding
    # generation 0; the tenant, T's landed epoch and the authority record's lineage as given; check 2 on the writer. The
    # bytes are G's canonical profile with the u64 lineage spliced in as its exact decimal, so a lineage above 2^53-1 never
    # passes through a double (the addendum's 300-byte route vector). Every text input must already be a string: nothing
    # is converted, so a number is never read as hex.
    if ($Tenant -isnot [string] -or $Tenant -cnotmatch '\A[0-9a-f]{32}\z') { throw 'the successor route''s tenant is not 32 lowercase hex' }
    if ($Lineage -isnot [string] -or $Lineage -cnotmatch '\A[0-9a-f]{16}\z') { throw 'the successor route''s lineage is not 16 lowercase hex' }
    if (($Epoch -isnot [int] -and $Epoch -isnot [long]) -or $Epoch -lt 1 -or $Epoch -gt 9007199254740991) { throw 'the successor route''s epoch is not a positive safe integer' }
    if ($Audience -isnot [string] -or $Audience -cnotmatch '\A[\x20-\x7e]{1,2048}\z') { throw 'the successor route''s audience is not 1 to 2048 printable ASCII characters' }
    if ($Writer -isnot [string] -or $AppResourceId -isnot [string] -or -not (Test-VLiteS8SuccessorWriter $Writer $AppResourceId)) {
        throw 'the successor route''s writer fails CR-I8-2''s check 2'
    }
    $placeholder = 'vlite-s8-lineage-placeholder'
    $route = [ordered]@{ audience = $Audience; binding_generation = [long]0; epoch = [long]$Epoch; kind = 'dedicated'; lineage = $placeholder
        read_routing = 'writer_only'; tenant = $Tenant; writer = $Writer }
    $text = ConvertTo-VLiteS8C4Canonical $route
    $token = '"lineage":"' + $placeholder + '"'
    $at = $text.IndexOf($token, [StringComparison]::Ordinal)
    if ($at -lt 0 -or $text.IndexOf($token, $at + 1, [StringComparison]::Ordinal) -ge 0) { throw 'the successor route''s lineage could not be placed' }
    $decimal = [UInt64]::Parse($Lineage, [Globalization.NumberStyles]::AllowHexSpecifier, [Globalization.CultureInfo]::InvariantCulture)
    $text = $text.Substring(0, $at) + '"lineage":' + $decimal.ToString([Globalization.CultureInfo]::InvariantCulture) + $text.Substring($at + $token.Length)
    $bytes = [Text.Encoding]::ASCII.GetBytes($text)
    if ($bytes.Length -gt $script:VLiteS8SuccessorRouteMaxBytes) { throw "the successor route is over $script:VLiteS8SuccessorRouteMaxBytes bytes" }
    return ,$bytes
}
