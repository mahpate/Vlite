#Requires -Version 5.1
param(
    [switch]$Mutants,
    [string[]]$MutantIds = @(),
    [switch]$RedFirst,
    [string]$ScratchParent = ''
)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 's8-az-guard.test-helper.ps1')
$azGuard = Enter-VLiteS8AzGuard
$script:Checks = 0
$script:Failures = [Collections.Generic.List[string]]::new()
$script:CaseSerial = 0
$script:Token = 'offline.s8-export-token_0123456789'
if ([string]::IsNullOrEmpty($ScratchParent)) { $ScratchParent = [IO.Path]::GetTempPath() }
# No trailing separator: Run-Copy quotes this path, and a closing \" would escape the quote.
$ScratchParent = $ScratchParent.TrimEnd('\', '/')
$script:Scratch = Join-Path $ScratchParent ('vlite-s8ex-' + [guid]::NewGuid().ToString('N').Substring(0, 8))
$null = [IO.Directory]::CreateDirectory($script:Scratch)

function Assert($Value, [string]$Message) {
    $script:Checks++
    if (-not $Value) { throw "ASSERT $Message" }
}
function Case([string]$Name, [scriptblock]$Action) {
    try { & $Action } catch {
        $kind = 'ERROR'
        if ($_.Exception.Message.StartsWith('ASSERT ', [StringComparison]::Ordinal)) { $kind = 'FAIL' }
        $script:Failures.Add("$kind $Name : $($_.Exception.Message)")
    }
}
function Bytes([string]$Text) { return ,([Text.UTF8Encoding]::new($false).GetBytes($Text)) }
function Hash([byte[]]$Value) {
    $sha = [Security.Cryptography.SHA256]::Create()
    try { return [BitConverter]::ToString($sha.ComputeHash($Value)).Replace('-', '').ToLowerInvariant() }
    finally { $sha.Dispose() }
}
function SameBytes([byte[]]$Left, [byte[]]$Right) {
    return ($Left.Length -eq $Right.Length -and [Linq.Enumerable]::SequenceEqual($Left, $Right))
}
function Keys($Map) {
    $names = [string[]]@($Map.get_Keys())
    [Array]::Sort($names, [StringComparer]::Ordinal)
    return ($names -join ',')
}
function Canonical($Value) {
    # Independent ASCII-only fixture encoder, never the production canonicalizer.
    if ($Value -is [Collections.IDictionary]) {
        $names = [string[]]@($Value.get_Keys())
        [Array]::Sort($names, [StringComparer]::Ordinal)
        return '{' + (@(foreach ($name in $names) { (Canonical $name) + ':' + (Canonical $Value[$name]) }) -join ',') + '}'
    }
    if ($Value -is [array]) { return '[' + (@(foreach ($item in $Value) { Canonical $item }) -join ',') + ']' }
    if ($Value -is [string]) { return '"' + $Value.Replace('\', '\\').Replace('"', '\"') + '"' }
    if ($Value -is [int] -or $Value -is [long]) { return $Value.ToString([Globalization.CultureInfo]::InvariantCulture) }
    throw 'fixture canonical input outside the independent profile'
}
function Refuses([scriptblock]$Action, [string]$Label, [string]$Rule = '', [string]$Namespace = 's8_evidence_export_refused') {
    $caught = @{ message = '' }
    $streams = @(& {
        $VerbosePreference = 'Continue'; $DebugPreference = 'Continue'
        $WarningPreference = 'Continue'; $InformationPreference = 'Continue'
        try { $null = & $Action } catch { $caught.message = $_.Exception.Message }
    } *>&1)
    Assert ($caught.message.StartsWith("${Namespace}: ", [StringComparison]::Ordinal)) "$Label must refuse in the public namespace (got '$($caught.message)')"
    if ($Rule.Length -gt 0) { Assert ($caught.message -ceq "${Namespace}: $Rule") "$Label exact rule" }
    Assert (-not $caught.message.Contains($script:Token) -and -not $caught.message.Contains('Bearer')) "$Label message must not disclose authorization"
    Assert ($streams.Count -eq 0) "$Label must be silent on all six streams"
    Assert (-not $caught.message.Contains('<EnumerationResults') -and -not $caught.message.Contains('fixture-secret-body')) "$Label must not echo response bodies"
}
function New-Blob([string]$Name, [byte[]]$Body = [byte[]]::new(0), [string]$Type = 'application/json', [string]$Etag = '0x123') {
    return @{ Name = $Name; Bytes = $Body; Length = [long]$Body.Length; Type = $Type; Etag = $Etag; BlobType = 'BlockBlob' }
}
function XmlEscape([string]$Value) { return [Security.SecurityElement]::Escape($Value) }
function Page([object[]]$Blobs = @(), [string]$Marker = '', [string]$Extra = '') {
    $parts = [Text.StringBuilder]::new()
    $null = $parts.Append('<EnumerationResults><Blobs>')
    foreach ($blob in $Blobs) {
        $null = $parts.Append('<Blob><Name>' + (XmlEscape $blob.Name) + '</Name><Properties><Content-Length>' +
            $blob.Length.ToString([Globalization.CultureInfo]::InvariantCulture) + '</Content-Length><Content-Type>' +
            (XmlEscape $blob.Type) + '</Content-Type><Etag>' + (XmlEscape $blob.Etag) + '</Etag><BlobType>' +
            (XmlEscape $blob.BlobType) + '</BlobType></Properties></Blob>')
    }
    $null = $parts.Append($Extra + '</Blobs><NextMarker>' + (XmlEscape $Marker) + '</NextMarker></EnumerationResults>')
    return ,(Bytes $parts.ToString())
}
$script:Target = @{ account = 'vhas80123456789ab'; container = 's8-evidence'; prefix = 's8/' }
$script:Base = 'https://vhas80123456789ab.blob.core.windows.net/s8-evidence'
$script:ListUrl = $script:Base + '?restype=container&comp=list&maxresults=1000'

function New-Service([object[]]$Blobs = @(), [object[]]$Pages = @(), [object[]]$Again = @()) {
    $script:CaseSerial++
    $directory = Join-Path $script:Scratch ([string]$script:CaseSerial)
    $null = [IO.Directory]::CreateDirectory($directory)
    if ($Pages.Count -eq 0) { $Pages = ,(Page $Blobs) }
    if ($Again.Count -eq 0) { $Again = $Pages }
    $service = @{ Root = $directory; Blobs = [Collections.Hashtable]::new([StringComparer]::Ordinal)
        Pages = $Pages; Again = $Again; Pass = 0; Index = 0
        Lists = [Collections.Generic.List[object]]::new(); Gets = [Collections.Generic.List[object]]::new()
        ListStatus = 200; GetStatus = 200; Fault = @{}; DuringGet = $null }
    foreach ($blob in $Blobs) { $service.Blobs[$script:Base + '/' + $blob.Name] = $blob }
    $listUrl = $script:ListUrl
    $service.ListSend = {
        param([string]$Method, [string]$Url, [byte[]]$Body, $Headers)
        $service.Lists.Add(@{ Method = $Method; Url = $Url; BodyAbsent = ($null -eq $Body); Headers = $Headers })
        if ($Url -ceq $listUrl) { $service.Pass++; $service.Index = 0 }
        $pages = $service.Pages
        if ($service.Pass -gt 1) { $pages = $service.Again }
        if ($service.Index -ge $pages.Count) { throw 'fixture unexpected list page' }
        $bytes = $pages[$service.Index]
        $service.Index++
        return @{ StatusCode = $service.ListStatus; Body = $bytes; Headers = @{} }
    }.GetNewClosure()
    foreach ($log in @($false, $true)) {
        $isLog = $log
        $send = {
            param([string]$Method, [string]$Url, [byte[]]$Body, $Headers)
            $service.Gets.Add(@{ Method = $Method; Url = $Url; Log = $isLog; BodyAbsent = ($null -eq $Body); Headers = $Headers })
            if ($null -ne $service.DuringGet) { & $service.DuringGet $service }
            if (-not $service.Blobs.ContainsKey($Url)) { throw 'fixture incorrect exact blob URL' }
            $blob = $service.Blobs[$Url]
            $bytes = $blob.Bytes; $type = $blob.Type; $etag = '"' + $blob.Etag + '"'
            if ($service.Fault.ContainsKey('Bytes')) { $bytes = $service.Fault.Bytes }
            if ($service.Fault.ContainsKey('Type')) { $type = $service.Fault.Type }
            if ($service.Fault.ContainsKey('Etag')) { $etag = $service.Fault.Etag }
            return @{ StatusCode = $service.GetStatus; Body = $bytes
                Headers = @{ ETag = $etag; 'Content-Type' = $type; 'Content-Length' = [string]$bytes.Length; 'x-ms-error-code' = 'BlobNotFound' } }
        }.GetNewClosure()
        if ($log) { $service.LogSend = $send } else { $service.Send = $send }
    }
    return $service
}
function Export($Service, $Target = $script:Target) {
    return (Export-VLiteS8Evidence -Target $Target -OutputRoot $Service.Root -Send $Service.Send -LogSend $Service.LogSend -ListSend $Service.ListSend)
}
function NoFiles($Service, [string]$Label) {
    Assert (@(Get-ChildItem -LiteralPath $Service.Root -Recurse -File).Count -eq 0) "$Label prevalidation writes no blob or manifest"
    Assert ($Service.Gets.Count -eq 0) "$Label prevalidation downloads nothing"
}
function ExpectedManifest([object[]]$Blobs, [string[]]$Classes) {
    $map = [Collections.Hashtable]::new([StringComparer]::Ordinal)
    $counts = [ordered]@{ blobs = $Blobs.Count; bytes = [long]0; classes = [ordered]@{ content = 0; fixed = 0; request = 0; other = 0 } }
    for ($i = 0; $i -lt $Blobs.Count; $i++) {
        $blob = $Blobs[$i]; $class = $Classes[$i]
        $map[$blob.Name] = [ordered]@{ name = $blob.Name; class = $class; byte_length = $blob.Length
            content_type = $blob.Type; etag = '"' + $blob.Etag + '"'; sha256 = (Hash $blob.Bytes) }
        $counts.bytes += $blob.Length
        $counts.classes[$class]++
    }
    $names = [string[]]@($map.Keys)
    [Array]::Sort($names, [StringComparer]::Ordinal)
    return [ordered]@{ schema = 'vlite.s8-evidence-export/1'; account = $script:Target.account; container = $script:Target.container
        prefix = $script:Target.prefix; blobs = @(foreach ($name in $names) { $map[$name] }); counts = $counts }
}
function CheckExport($Service, $Result, $Expected) {
    Assert ($Result -is [Collections.IDictionary] -and (Keys $Result) -ceq 'blobs,bytes,classes,manifestPath,manifestSha256') 'happy: exact public result members'
    Assert ($Result.blobs -eq $Expected.counts.blobs -and $Result.bytes -eq $Expected.counts.bytes) 'happy: complete counts'
    Assert ((Canonical $Result.classes) -ceq (Canonical $Expected.counts.classes)) 'happy: class counts'
    $path = Join-Path $Service.Root 's8-evidence-export\manifest.json'
    Assert ($Result.manifestPath -ceq $path -and [IO.File]::Exists($path)) 'happy: manifest path inside the dedicated directory'
    $bytes = [IO.File]::ReadAllBytes($path)
    Assert (SameBytes $bytes (Bytes (Canonical $Expected))) 'happy: independent canonical manifest bytes, quoted ETags and ordinal blob order'
    Assert ($Result.manifestSha256 -ceq (Hash $bytes)) 'happy: digest is SHA-256 of readback bytes'
    foreach ($blob in $Expected.blobs) {
        $file = Join-Path $Service.Root ('s8-evidence-export\blobs\' + $blob.name.Replace('/', '\'))
        Assert ([IO.File]::Exists($file)) "happy: file for $($blob.name)"
        Assert (SameBytes ([IO.File]::ReadAllBytes($file)) $Service.Blobs[$script:Base + '/' + $blob.name].Bytes) "happy: byte equality for $($blob.name)"
    }
    Assert (@(Get-ChildItem -LiteralPath $Service.Root -Recurse -File).Count -eq $Expected.blobs.Count + 1) 'happy: no unrequested files'
    foreach ($request in $Service.Lists) {
        Assert ($request.Method -ceq 'GET' -and $request.BodyAbsent -and (Keys $request.Headers) -ceq 'x-ms-version' -and
            $request.Headers['x-ms-version'] -ceq '2023-11-03' -and -not $request.Url.Contains('prefix=')) 'happy: full-container list request contract'
    }
    foreach ($request in $Service.Gets) {
        Assert ($request.Method -ceq 'GET' -and $request.BodyAbsent -and (Keys $request.Headers) -ceq 'x-ms-version' -and
            $request.Headers['x-ms-version'] -ceq '2023-11-03') 'happy: exact GET headers and no write request'
    }
}
function Run-Copy([string]$Directory) {
    $shell = (Get-Process -Id $PID).Path
    $process = [Diagnostics.Process]::new()
    $process.StartInfo.FileName = $shell
    $process.StartInfo.Arguments = '-NoProfile -NonInteractive -ExecutionPolicy Bypass -File "' +
        (Join-Path $Directory 's8-evidence-export.test.ps1') + '" -ScratchParent "' + $ScratchParent + '"'
    $process.StartInfo.UseShellExecute = $false
    $process.StartInfo.RedirectStandardOutput = $true
    $process.StartInfo.RedirectStandardError = $true
    $null = $process.Start()
    $stdout = $process.StandardOutput.ReadToEndAsync(); $stderr = $process.StandardError.ReadToEndAsync()
    $process.WaitForExit()
    $result = @{ ExitCode = $process.ExitCode; Output = $stdout.Result + $stderr.Result }
    $process.Dispose()
    return $result
}
function Copy-Suite([string]$Name) {
    $directory = Join-Path $script:Scratch $Name
    $null = [IO.Directory]::CreateDirectory($directory)
    Copy-Item -Path (Join-Path $PSScriptRoot '*.ps1') -Destination $directory
    return $directory
}
function Check-Fixtures {
    Assert ((Hash (Bytes '{"phase":1}')) -ceq '71b4817726a191f6fe6266dc8ec0801834deda1eb2c99127397355918573b8cb') 'fixture independent SHA-256 vector'
    $map = [Collections.Hashtable]::new([StringComparer]::Ordinal)
    $map['z'] = 2; $map['A'] = @('a', 'b'); $map['a'] = 1
    Assert ((Canonical $map) -ceq '{"A":["a","b"],"a":1,"z":2}') 'fixture ordinal canonical encoding'
    $blob = New-Blob 'outside/file.json' (Bytes '{}')
    $xml = Page @($blob) 'a+/=&% ?'
    Assert ($xml -is [byte[]] -and [Text.Encoding]::UTF8.GetString($xml).Contains('<NextMarker>a+/=&amp;% ?</NextMarker>')) 'fixture byte-array XML and escaped marker'
    $service = New-Service @($blob) @($xml, (Page))
    $answer = & $service.ListSend 'GET' $script:ListUrl $null @{ 'x-ms-version' = '2023-11-03' }
    Assert ($answer.Body -is [byte[]] -and (SameBytes $answer.Body $xml)) 'fixture pagination first response'
    $answer = & $service.ListSend 'GET' ($script:ListUrl + '&marker=a%2B%2F%3D%26%25%20%3F') $null @{}
    Assert (SameBytes $answer.Body (Page)) 'fixture pagination terminal response'
    $answer = & $service.ListSend 'GET' $script:ListUrl $null @{}
    Assert (SameBytes $answer.Body $xml) 'fixture second-pass reset'
    $url = $script:Base + '/' + $blob.Name
    $ordinary = & $service.Send 'GET' $url $null @{}
    $logged = & $service.LogSend 'GET' $url $null @{}
    Assert ((SameBytes $ordinary.Body $blob.Bytes) -and (SameBytes $logged.Body $blob.Bytes) -and
        $ordinary.Headers.ETag -ceq '"0x123"') 'fixture download body and quoted ETag'
    Assert (-not $service.Gets[0].Log -and $service.Gets[1].Log) 'fixture distinguishes ordinary and log senders'
}

try {
    Check-Fixtures
    if ($RedFirst) {
        $directory = Copy-Suite 'red'
        $stub = @'
#Requires -Version 5.1
function Export-VLiteS8Evidence {
    param($Target, $OutputRoot, $Send, $LogSend, $ListSend)
    return [ordered]@{ manifestPath = ''; manifestSha256 = ('0' * 64); blobs = 0; bytes = 0
        classes = [ordered]@{ content = 0; fixed = 0; request = 0; other = 0 } }
}
function New-VLiteS8EvidenceListSender {
    param($Target, $TimeoutSeconds, $TokenRunner, $Exchange, $Clock, $BodyDeadlineMilliseconds)
    return { param($Method, $Url, $Body, $Headers) @{ StatusCode = 200; Headers = @{}; Body = [byte[]]::new(0) } }
}
'@
        [IO.File]::WriteAllText((Join-Path $directory 's8-evidence-export.ps1'), $stub, [Text.UTF8Encoding]::new($false))
        $red = Run-Copy $directory
        Assert ($red.ExitCode -ne 0 -and $red.Output.Contains('FAIL happy : ASSERT happy: complete counts')) 'red-first must fail behaviorally against the explicit API stub'
        Assert ($red.Output -cnotmatch 'ParserError|Unexpected token|Missing closing') 'red-first cannot be a parser failure'
        Exit-VLiteS8AzGuard $azGuard
        Write-Output "s8-evidence-export red-first: $script:Checks checks passed; stub failed happy-path counts"
        return
    }
    $module = Join-Path $PSScriptRoot 's8-evidence-export.ps1'
    if (-not [IO.File]::Exists($module)) { throw 'Incoming s8-evidence-export.ps1 is required for normal and mutant validation; use -RedFirst independently.' }
    . $module
    . (Join-Path $PSScriptRoot 's8-body-fake.test-helper.ps1')
    if ($PSVersionTable.PSEdition -ceq 'Desktop') { Add-Type -AssemblyName System.Net.Http }

    $phase = Bytes '{"phase":1}'
    $phaseHash = '71b4817726a191f6fe6266dc8ec0801834deda1eb2c99127397355918573b8cb'
    $happy = @(
        (New-Blob 'z-outside.json' (Bytes '{}')),
        (New-Blob "s8/objects/$phaseHash" $phase),
        (New-Blob 's8/requests/v1/d9/0.json' (Bytes '{"n":0}')),
        (New-Blob 's8/receipts/v1/image.json' (Bytes '{}')),
        (New-Blob 's8/control/v1/campaign-ended.json' (Bytes '{}')),
        (New-Blob 'A-outside.json' (Bytes '{}')),
        (New-Blob 's8/raw/log.txt' (Bytes "line`n") 'text/plain'),
        (New-Blob 's8/raw/rows.ndjson' (Bytes "{}`n") 'application/x-ndjson')
    )
    $happyClasses = @('other', 'content', 'request', 'fixed', 'fixed', 'other', 'other', 'other')
    Case 'happy' {
        $marker = 'a+/=&% ?'
        $pages = @((Page $happy[0..3] $marker), (Page $happy[4..7]))
        $service = New-Service $happy $pages @((Page $happy[4..7] $marker), (Page $happy[0..3]))
        $expected = ExpectedManifest $happy $happyClasses
        $result = Export $service
        CheckExport $service $result $expected
        Assert ((($service.Lists | ForEach-Object { $_.Url }) -join "`n") -ceq
            (@($script:ListUrl, ($script:ListUrl + '&marker=a%2B%2F%3D%26%25%20%3F')) * 2 -join "`n")) 'happy: exact escaped marker URLs on both passes'
        # Python hashlib over independently encoded, sorted compact JSON; the same script reproduces the earlier
        # nine-blob fixture's da3e65ae... with the case-colliding a-outside.json added back.
        Assert ($result.manifestSha256 -ceq 'e192e1c332f1209f98ee58bb4047159ecdc1ea406f8160f4fe9df408138a9e20') 'happy: independently precomputed golden SHA-256'
        Assert (@($service.Gets | Where-Object { $_.Log }).Count -eq 1) 'happy: text/plain uses the dedicated LogSend'
        $original = [IO.File]::ReadAllBytes($result.manifestPath)
        Refuses { Export $service } 'existing export directory'
        Assert (SameBytes $original ([IO.File]::ReadAllBytes($result.manifestPath))) 'create-only: prior manifest unchanged'
    }
    Case 'empty' {
        $service = New-Service
        $result = Export $service
        CheckExport $service $result (ExpectedManifest @() @())
        Assert ($service.Lists.Count -eq 2 -and $service.Gets.Count -eq 0) 'empty: two terminal lists and no downloads'
    }
    Case 'classification' {
        $names = @('s8/requests/v1/xfer/9.json', 's8/requests/v1/xfer/10.json', 's8/requests/v1/xfer/0.JSON',
            ('s8/objects/' + $phaseHash.ToUpperInvariant()), ('s8/objects/' + $phaseHash + '.json'),
            's8/receipts/v1/arbitrary.json', 's8/control/v1/revoked/arbitrary.json', 's8/receipts/v2/image.json', 'foreign/s8/control/v1/x')
        $classes = @('request', 'other', 'other', 'other', 'other', 'fixed', 'fixed', 'other', 'other')
        $blobs = @(foreach ($name in $names) { New-Blob $name (Bytes '{}') })
        $service = New-Service $blobs
        CheckExport $service (Export $service) (ExpectedManifest $blobs $classes)
    }
    Case 'ordinal under Turkish culture' {
        $old = [Threading.Thread]::CurrentThread.CurrentCulture
        try {
            [Threading.Thread]::CurrentThread.CurrentCulture = [Globalization.CultureInfo]::GetCultureInfo('tr-TR')
            $blobs = @(foreach ($name in @('z', 'iy', '_', 'Ix', 'a', 'B', '-')) { New-Blob $name })
            $service = New-Service $blobs
            $expected = ExpectedManifest $blobs (@('other') * $blobs.Count)
            Assert ((($expected.blobs | ForEach-Object { $_.name }) -join ',') -ceq '-,B,Ix,_,a,iy,z') 'fixture ordinal vector'
            CheckExport $service (Export $service) $expected
        } finally { [Threading.Thread]::CurrentThread.CurrentCulture = $old }
    }
    Case 'target extra key' {
        $service = New-Service
        Refuses { Export $service @{ account = $script:Target.account; container = 's8-evidence'; prefix = 's8/'; endpoint = 'evil' } } 'extra target key' 'target'
        Assert ($service.Lists.Count -eq 0) 'target prevalidation precedes listing'
        NoFiles $service 'target'
    }
    Case 'output root' {
        $service = New-Service
        $path = Join-Path $service.Root 'missing'
        Refuses { Export-VLiteS8Evidence -Target $script:Target -OutputRoot $path -Send $service.Send -LogSend $service.LogSend -ListSend $service.ListSend } 'missing root'
        $path = Join-Path $service.Root 'file'
        [IO.File]::WriteAllBytes($path, (Bytes 'sentinel'))
        Refuses { Export-VLiteS8Evidence -Target $script:Target -OutputRoot $path -Send $service.Send -LogSend $service.LogSend -ListSend $service.ListSend } 'file root'
        Assert ([IO.File]::ReadAllText($path) -ceq 'sentinel' -and $service.Lists.Count -eq 0) 'invalid roots leave existing files untouched'
        $null = [IO.Directory]::CreateDirectory((Join-Path $service.Root 's8-evidence-export'))
        Refuses { Export $service } 'existing empty export directory'
    }
    foreach ($name in @('s8/../x', 's8//x', 's8\evil', 's8/a:b', '/s8/x', 's8/./x', '.', '..', 's8/a b', 's8/%2e%2e/x', ('a' * 256), '')) {
        Case "unsafe name $name" {
            $blobs = @((New-Blob 'valid-first.json' (Bytes '{}')), (New-Blob $name))
            $service = New-Service $blobs @((Page $blobs[0] 'later'), (Page $blobs[1]))
            Refuses { Export $service } 'unsafe name' 'name'
            NoFiles $service 'all pages and all names'
        }
    }
    foreach ($pair in @(@('A-outside.json', 'a-outside.json'), @('s8/raw/Log.txt', 's8/RAW/log.txt'), @('s8/a', 's8/a/b'),
        @('s8/A', 's8/a/b'), @('s8/a/b', 's8/a'))) {
        Case "local path collision $($pair -join ' ')" {
            $blobs = @(foreach ($name in $pair) { New-Blob $name (Bytes '{}') })
            $service = New-Service $blobs @((Page $blobs[0] 'later'), (Page $blobs[1]))
            Refuses { Export $service } 'case-insensitive or file/directory local path collision' 'name'
            NoFiles $service 'local path collision'
        }
    }
    Case 'local path collision is ordinal under Turkish culture' {
        $old = [Threading.Thread]::CurrentThread.CurrentCulture
        try {
            [Threading.Thread]::CurrentThread.CurrentCulture = [Globalization.CultureInfo]::GetCultureInfo('tr-TR')
            # tr-TR lowercases I to a dotless i, so only an ordinal case-insensitive comparison sees this pair collide.
            $blobs = @((New-Blob 'Ix.json' (Bytes '{}')), (New-Blob 'ix.json' (Bytes '{}')))
            $service = New-Service $blobs
            Refuses { Export $service } 'I and i under tr-TR' 'name'
            NoFiles $service 'Turkish collision'
        } finally { [Threading.Thread]::CurrentThread.CurrentCulture = $old }
    }
    foreach ($name in @('s8/CON', 's8/con.json', 'COM1.txt', 'com9.tar.gz', 's8/lpt9', 'LPT1', 'NUL.x', 'aux', 's8/x.', 'prn.')) {
        Case "Windows-unsafe name $name" {
            $blobs = @((New-Blob 'valid-first.json' (Bytes '{}')), (New-Blob $name))
            $service = New-Service $blobs @((Page $blobs[0] 'later'), (Page $blobs[1]))
            Refuses { Export $service } 'device name or trailing dot' 'name'
            NoFiles $service 'Windows-unsafe name'
        }
    }
    Case 'device-name lookalikes are exported' {
        # Windows reserves COM1-COM9 and LPT1-LPT9, not COM0 or LPT0.
        $blobs = @(foreach ($name in @('s8/CONSOLE.json', 'COM0', 'COM10', 'LPT0', 's8/nul-x', 'auxiliary.txt', 's8/x.y')) { New-Blob $name (Bytes '{}') })
        $service = New-Service $blobs
        CheckExport $service (Export $service) (ExpectedManifest $blobs (@('other') * $blobs.Count))
    }
    foreach ($length in @(240, 241)) {
        Case "path length $length" {
            $service = New-Service
            $base = Join-Path $service.Root 's8-evidence-export\blobs'
            $name = 'a' * ($length - $base.Length - 1)
            $blob = New-Blob $name
            $service = New-Service $blob
            # Use the actual case directory (case numbers may have different widths).
            $base = Join-Path $service.Root 's8-evidence-export\blobs'
            $blob.Name = 'a' * ($length - $base.Length - 1)
            $service.Blobs.Clear(); $service.Blobs[$script:Base + '/' + $blob.Name] = $blob
            $service.Pages = ,(Page $blob); $service.Again = $service.Pages
            if ($length -eq 240) {
                CheckExport $service (Export $service) (ExpectedManifest @($blob) @('other'))
            } else {
                Refuses { Export $service } 'path length 241' 'name'
                NoFiles $service 'path length'
            }
        }
    }
    foreach ($xml in @(
        '<!DOCTYPE EnumerationResults [<!ENTITY x "fixture-secret-body">]><EnumerationResults><Blobs/><NextMarker>&x;</NextMarker></EnumerationResults>',
        '<EnumerationResults><Blobs><BlobPrefix><Name>s8/</Name></BlobPrefix></Blobs><NextMarker/></EnumerationResults>',
        '<EnumerationResults><Blobs>',
        '<Other><Blobs/><NextMarker/></Other>'
    )) {
        Case 'XML refusal' {
            $service = New-Service @() (,(Bytes $xml))
            Refuses { Export $service } 'unsafe or malformed XML'
            NoFiles $service 'XML'
        }
    }
    foreach ($kind in @('PageBlob', 'AppendBlob', 'blockblob', '')) {
        Case "blob type $kind" {
            $blob = New-Blob 's8/x'; $blob.BlobType = $kind
            $service = New-Service $blob
            Refuses { Export $service } 'non BlockBlob'
            NoFiles $service 'BlobType'
        }
    }
    Case 'list response cap' {
        $prefix = '<EnumerationResults><Blobs/><NextMarker/></EnumerationResults>'
        foreach ($length in @(4MB, (4MB + 1))) {
            $text = $prefix + (' ' * ($length - $prefix.Length))
            $service = New-Service @() (,(Bytes $text))
            if ($length -eq 4MB) { CheckExport $service (Export $service) (ExpectedManifest @() @()) }
            else { Refuses { Export $service } '4 MiB plus one list body'; NoFiles $service 'list cap' }
        }
    }
    foreach ($pageCount in @(100, 101)) {
        Case "page boundary $pageCount" {
            $pages = @(for ($i = 1; $i -le $pageCount; $i++) {
                $marker = ''; if ($i -lt $pageCount) { $marker = "p$i" }
                Page @() $marker
            })
            $service = New-Service @() $pages
            if ($pageCount -eq 100) {
                CheckExport $service (Export $service) (ExpectedManifest @() @())
                Assert ($service.Lists.Count -eq 200) '100 pages are valid on each pass'
            } else {
                Refuses { Export $service } '101 pages'
                Assert ($service.Lists.Count -le 101) 'page refusal is bounded'
                NoFiles $service 'page cap'
            }
        }
    }
    foreach ($blobCount in @(10000, 10001)) {
        Case "blob boundary $blobCount" {
            $blobs = @(for ($i = 0; $i -lt $blobCount; $i++) { New-Blob ('x/' + $i.ToString('D5')) })
            $pages = @(for ($i = 0; $i -lt $blobCount; $i += 1000) {
                $last = [Math]::Min($i + 999, $blobCount - 1); $marker = ''
                if ($last -lt $blobCount - 1) { $marker = "m$last" }
                Page $blobs[$i..$last] $marker
            })
            $service = New-Service $blobs $pages
            if ($blobCount -eq 10000) {
                $result = Export $service
                CheckExport $service $result (ExpectedManifest $blobs (@('other') * $blobCount))
                Assert ($service.Gets.Count -eq 10000 -and $service.Lists.Count -eq 20) '10000 blobs fully exported and relisted'
            } else {
                Refuses { Export $service } '10001 blobs'
                NoFiles $service 'blob cap'
            }
        }
    }
    foreach ($field in @('Etag', 'Length', 'Name', 'removed', 'added')) {
        Case "relisting changed $field" {
            $blob = New-Blob 's8/raw/file.json' (Bytes '{}')
            $changed = New-Blob $blob.Name $blob.Bytes
            $again = @($changed)
            if ($field -ceq 'Etag') { $changed.Etag = '0x456' }
            if ($field -ceq 'Length') { $changed.Length++ }
            if ($field -ceq 'Name') { $changed.Name = 's8/raw/other.json' }
            if ($field -ceq 'removed') { $again = @() }
            if ($field -ceq 'added') { $again += New-Blob 'foreign/new.json' }
            $service = New-Service $blob (,(Page $blob)) (,(Page $again))
            Refuses { Export $service } 'relisting changed' 'listing changed'
            Assert (-not [IO.File]::Exists((Join-Path $service.Root 's8-evidence-export\manifest.json'))) 'changed listing never seals a manifest'
        }
    }
    foreach ($fault in @(@{ Etag = '"different"' }, @{ Etag = '0x123' }, @{ Etag = 'W/"0x123"' }, @{ Type = 'text/plain' },
        @{ Type = 'Application/json' }, @{ Bytes = (Bytes '{}x') }, @{ Bytes = [byte[]]::new(0) })) {
        Case 'download mismatch' {
            $service = New-Service (New-Blob 's8/raw/file.json' (Bytes '{}'))
            $service.Fault = $fault
            Refuses { Export $service } 'download metadata mismatch'
            Assert (-not [IO.File]::Exists((Join-Path $service.Root 's8-evidence-export\manifest.json'))) 'mismatch never seals a manifest'
        }
    }
    Case 'content hash mismatch' {
        $service = New-Service (New-Blob "s8/objects/$phaseHash" (Bytes '{"phase":3}'))
        Refuses { Export $service } 'content hash mismatch'
    }
    foreach ($status in @(404, 403, 500)) {
        foreach ($surface in @('list', 'download')) {
            Case "$surface HTTP $status" {
                $service = New-Service (New-Blob 's8/x' (Bytes 'fixture-secret-body'))
                if ($surface -ceq 'list') { $service.ListStatus = $status } else { $service.GetStatus = $status }
                Refuses { Export $service } "$surface HTTP $status"
            }
        }
    }
    foreach ($spec in @(@(16MB, 'application/json', $true), @((16MB + 1), 'application/json', $false),
        @((16MB + 1), 'application/x-ndjson', $false), @((16MB + 1), 'text/plain', $true),
        @(64MB, 'text/plain', $true), @((64MB + 1), 'text/plain', $false))) {
        Case "download size $($spec[0]) $($spec[1])" {
            $blob = New-Blob 's8/raw/large' ([byte[]]::new($spec[0])) $spec[1]
            $service = New-Service $blob
            if ($spec[2]) {
                CheckExport $service (Export $service) (ExpectedManifest @($blob) @('other'))
                Assert ($service.Gets[0].Log -eq ($spec[1] -ceq 'text/plain')) 'size: correct ordinary versus log sender'
            } else {
                Refuses { Export $service } 'oversized listed download'
                NoFiles $service 'download cap prevalidation'
            }
        }
    }
    Case 'download actual body over cap' {
        foreach ($spec in @(@('application/json', 16MB), @('text/plain', 64MB))) {
            $service = New-Service (New-Blob 's8/raw/large' (Bytes '{}') $spec[0])
            $service.Fault.Bytes = [byte[]]::new($spec[1] + 1)
            Refuses { Export $service } 'actual body over cap despite small declared listing'
        }
    }
    Case 'all sizes prevalidated before downloads or writes' {
        foreach ($spec in @(@('application/json', 16MB), @('text/plain', 64MB))) {
            # The valid blob sorts first, so a per-download check alone would write it before refusing.
            $first = New-Blob 'a-valid-first.json' (Bytes '{}')
            $last = New-Blob 's8/raw/oversized' ([byte[]]::new(0)) $spec[0]
            $last.Length = [long]$spec[1] + 1
            $service = New-Service @($first, $last) @((Page @($first) 'later'), (Page @($last)))
            Refuses { Export $service } 'oversized entry on later page'
            NoFiles $service 'all size metadata'
        }
    }
    Case 'the whole export is capped at 1 GiB, before any download or write' {
        # Pre-go lane 2: sixteen 64 MiB logs are exactly the cap, so the cap admits them and the first download runs (and
        # refuses: its fixture bytes are shorter than listed). One byte more refuses the whole export first.
        $rule = 'total (s8-evidence lists over the 1 GiB export cap; nothing was downloaded, so cleanup cannot start and the run stays up and billed: review the listing for objects the run did not write, then rerun -Mode Cleanup once a reviewed change admits the export)'
        foreach ($extra in 0, 1) {
            $blobs = @(for ($i = 0; $i -lt 16; $i++) {
                $log = New-Blob ('s8/logs/' + $i.ToString('D2', [Globalization.CultureInfo]::InvariantCulture) + '.log') ([byte[]]::new(0)) 'text/plain'
                $log.Length = [long]64MB
                $log
            })
            $tail = New-Blob 's8/raw/tail.json' ([byte[]]::new(0))
            $tail.Length = [long]$extra
            $service = New-Service (@($blobs) + @($tail))
            if ($extra -eq 0) {
                Refuses { Export $service } 'exactly the cap' 'length'
                Assert ($service.Gets.Count -eq 1) 'the cap admitted exactly 1 GiB, so the first download ran'
            } else {
                Refuses { Export $service } 'one byte over the cap' $rule
                NoFiles $service 'the total cap'
            }
        }
    }    Case 'create-only blob race' {
        $service = New-Service (New-Blob 's8/raw/file.json' (Bytes '{}'))
        $service.DuringGet = {
            param($Service)
            $path = Join-Path $Service.Root 's8-evidence-export\blobs\s8\raw\file.json'
            $null = [IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($path))
            [IO.File]::WriteAllText($path, 'sentinel')
        }
        Refuses { Export $service } 'existing blob destination'
        Assert ([IO.File]::ReadAllText((Join-Path $service.Root 's8-evidence-export\blobs\s8\raw\file.json')) -ceq 'sentinel') 'create-only file write cannot overwrite'
    }

    function HttpReply([int]$Status, [byte[]]$Body = [byte[]]::new(0), $Headers = @{}) {
        $response = [Net.Http.HttpResponseMessage]::new([Enum]::ToObject([Net.HttpStatusCode], $Status))
        $response.Content = [Net.Http.ByteArrayContent]::new($Body)
        foreach ($key in $Headers.Keys) {
            $collection = $response.Headers
            if ($key.StartsWith('Content-', [StringComparison]::Ordinal)) { $collection = $response.Content.Headers }
            $null = $collection.TryAddWithoutValidation($key, [string]$Headers[$key])
        }
        return $response
    }
    # Responders are closures (GetNewClosure): they capture what exists when they are made, never a variable the
    # exchange sets while it runs, so the reply and byte helpers are bound here, before any responder is made.
    $httpReply = ${function:HttpReply}
    $toBytes = ${function:Bytes}
    function New-Live([scriptblock]$Responder, [string]$Token = $script:Token, [int]$Deadline = 2000) {
        $live = @{ Tokens = [Collections.Generic.List[object]]::new(); Requests = [Collections.Generic.List[object]]::new()
            Now = [DateTime]::new(2026, 12, 1, 0, 0, 0, [DateTimeKind]::Utc); Responder = $Responder; Token = $Token }
        $runner = { param([string[]]$Arguments) $live.Tokens.Add($Arguments); $live.Token }.GetNewClosure()
        $clock = { $live.Now }.GetNewClosure()
        $exchange = {
            param($Request, $Timeout)
            $auth = $Request.Headers.Authorization
            $headers = [ordered]@{}
            foreach ($header in $Request.Headers) {
                if ($header.Key -cne 'Authorization') { $headers[$header.Key] = @($header.Value) -join ',' }
            }
            $live.Requests.Add(@{ Method = $Request.Method.Method; Url = $Request.RequestUri.AbsoluteUri; Headers = $headers
                NoContent = ($null -eq $Request.Content); Timeout = $Timeout
                BearerValid = ($null -ne $auth -and $auth.Scheme -ceq 'Bearer' -and $auth.Parameter -ceq $live.Token) })
            & $live.Responder $Request $Timeout
        }.GetNewClosure()
        $live.Send = New-VLiteS8EvidenceListSender -Target $script:Target -TimeoutSeconds 45 -TokenRunner $runner -Exchange $exchange -Clock $clock -BodyDeadlineMilliseconds $Deadline
        return $live
    }
    $headers = @{ 'x-ms-version' = '2023-11-03' }
    Case 'live refusals precede token' {
        $live = New-Live { throw 'fixture unexpected exchange' }
        foreach ($method in @('PUT', 'DELETE', 'POST', 'HEAD', 'get', '')) {
            Refuses { & $live.Send $method $script:ListUrl $null $headers } "method $method"
        }
        foreach ($url in @(
            ($script:ListUrl + '&prefix=s8%2F'), ($script:ListUrl + '&sig=abc'), ($script:ListUrl + '&sv=2023-11-03'),
            ($script:ListUrl + '&extra=1'), ($script:ListUrl + '&marker=a&marker=b'), ($script:ListUrl + '&marker=a+b'),
            ($script:ListUrl + '&marker=%ZZ'), ($script:ListUrl + '#fragment'), ($script:ListUrl.Replace('https:', 'http:')),
            ($script:ListUrl.Replace('vhas80123456789ab', 'otheraccount')), ($script:ListUrl.Replace('s8-evidence?', 'other-container?')),
            ($script:ListUrl.Replace('maxresults=1000', 'maxresults=999')), ($script:ListUrl.Replace('comp=list', 'comp=List')),
            ($script:ListUrl.Replace('.net/', '.net:443/')), 'https://management.azure.com/?restype=container&comp=list&maxresults=1000'
        )) { Refuses { & $live.Send 'GET' $url $null $headers } 'invalid list URL' }
        foreach ($bad in @(@{}, @{ 'x-ms-version' = '2021-08-06' }, @{ 'X-MS-VERSION' = '2023-11-03' },
            @{ 'x-ms-version' = '2023-11-03'; Authorization = 'SharedKey secret' },
            @{ 'x-ms-version' = '2023-11-03'; 'If-Match' = '*' }, @{ 'x-ms-version' = "2023-11-03`r`nx: y" })) {
            Refuses { & $live.Send 'GET' $script:ListUrl $null $bad } 'invalid list headers'
        }
        foreach ($body in @((Bytes 'x'), [byte[]]::new(0))) {
            Refuses { & $live.Send 'GET' $script:ListUrl $body $headers } 'non-null list body'
        }
        Assert ($live.Tokens.Count -eq 0 -and $live.Requests.Count -eq 0) 'live: invalid input never acquires a token or sends'
    }
    foreach ($bad in @('', 'short', ('a' * 16385), 'wrong token with spaces', "valid.token_0123456789`r`nx-ms-secret: x", 'invalid:token_0123456789')) {
        Case 'live token forms' {
            $live = New-Live { throw 'fixture unexpected exchange' } $bad
            Refuses { & $live.Send 'GET' $script:ListUrl $null $headers } 'bad bearer token'
            Assert ($live.Tokens.Count -eq 1 -and $live.Requests.Count -eq 0) 'bad token never reaches exchange'
        }
    }
    Case 'live exact request and response' {
        $xml = Page
        $responder = { & $httpReply 200 $xml @{ ETag = '"container"'; 'Content-Type' = 'application/xml' } }.GetNewClosure()
        $live = New-Live $responder
        $caught = @{ answer = $null }
        $streams = @(& {
            $VerbosePreference = 'Continue'; $DebugPreference = 'Continue'; $WarningPreference = 'Continue'; $InformationPreference = 'Continue'
            $caught.answer = & $live.Send 'GET' $script:ListUrl $null $headers
        } *>&1)
        $answer = $caught.answer; $request = $live.Requests[0]
        Assert ($streams.Count -eq 0) 'live success is silent on all streams'
        Assert (-not (ConvertTo-Json -InputObject $answer -Depth 8 -Compress).Contains($script:Token)) 'live response never discloses the token'
        Assert ($answer.StatusCode -is [int] -and $answer.StatusCode -eq 200 -and $answer.Body -is [byte[]] -and
            (SameBytes $answer.Body $xml) -and $answer.Headers['etag'] -ceq '"container"' -and $answer.Headers['CONTENT-TYPE'] -ceq 'application/xml') 'live: evidence-store response shape and case-insensitive headers'
        Assert ($request.Method -ceq 'GET' -and $request.Url -ceq $script:ListUrl -and $request.NoContent -and
            $request.Timeout -eq 45 -and $request.BearerValid -and (Keys $request.Headers) -ceq 'x-ms-version' -and
            $request.Headers['x-ms-version'] -ceq '2023-11-03') 'live: exactly version plus bearer, pinned URL, no content'
        Assert (($live.Tokens[0] -join ' ') -ceq ('account get-access-token --subscription 82506e98-9fdb-41f5-ab67-031005041a26 ' +
            '--resource https://storage.azure.com/ --query accessToken --output tsv --only-show-errors')) 'live: exact pinned subscription arguments independent of module constants'
        $null = & $live.Send 'GET' ($script:ListUrl + '&marker=a%2B%2F%3D%26%25%20%3F') $null $headers
        Assert ($live.Requests[1].Url -ceq ($script:ListUrl + '&marker=a%2B%2F%3D%26%25%20%3F')) 'live: escaped marker preserved'
        $live.Now = $live.Now.AddSeconds(239)
        $null = & $live.Send 'GET' $script:ListUrl $null $headers
        Assert ($live.Tokens.Count -eq 1) 'live: token reused inside four minutes'
        $live.Now = $live.Now.AddSeconds(2)
        $null = & $live.Send 'GET' $script:ListUrl $null $headers
        Assert ($live.Tokens.Count -eq 2) 'live: token refreshed after four minutes'
    }
    foreach ($status in @(301, 302, 307, 308)) {
        Case "live redirect $status" {
            $responder = { & $httpReply $status ([byte[]]::new(0)) @{ Location = 'https://attacker.invalid/secret' } }.GetNewClosure()
            $live = New-Live $responder
            $outcome = @{ answer = $null; message = '' }
            $streams = @(& {
                $VerbosePreference = 'Continue'; $DebugPreference = 'Continue'
                $WarningPreference = 'Continue'; $InformationPreference = 'Continue'
                try { $outcome.answer = & $live.Send 'GET' $script:ListUrl $null $headers } catch { $outcome.message = $_.Exception.Message }
            } *>&1)
            Assert ($streams.Count -eq 0 -and -not $outcome.message.Contains($script:Token) -and
                -not (ConvertTo-Json -InputObject $outcome.answer -Depth 8 -Compress).Contains($script:Token)) 'redirect discloses no token on any stream or in its response'
            Assert (($null -ne $outcome.answer -and $outcome.answer.StatusCode -eq $status) -or
                $outcome.message.StartsWith('s8_evidence_export_refused: ', [StringComparison]::Ordinal)) 'redirect returned or safely refused'
            Assert ($live.Requests.Count -eq 1 -and $live.Requests[0].Url -ceq $script:ListUrl) 'redirect never follows Location'
            # An injected exchange cannot exercise HttpClientHandler; pin that branch separately.
            $text = [IO.File]::ReadAllText($module)
            Assert ($text -cmatch 'AllowAutoRedirect\s*=\s*\$false') 'live real handler explicitly disables automatic redirects'
        }
    }
    Case 'live exchange secret exception' {
        $live = New-Live { param($Request) throw ('failure ' + $Request.Headers.Authorization.ToString() + ' fixture-secret-body') }
        Refuses { & $live.Send 'GET' $script:ListUrl $null $headers } 'exchange failure containing token'
    }
    Case 'token acquisition secret exception' {
        $token = $script:Token
        $runner = { throw ('CLI failed with ' + $token) }.GetNewClosure()
        $network = @{ calls = 0 }
        $exchange = { $network.calls++; throw 'fixture unexpected exchange' }.GetNewClosure()
        $sender = New-VLiteS8EvidenceListSender -Target $script:Target -TokenRunner $runner -Exchange $exchange
        Refuses { & $sender 'GET' $script:ListUrl $null $headers } 'token acquisition exception'
        Assert ($network.calls -eq 0) 'token acquisition failure precedes any HTTP exchange'
    }
    Case 'T2-2 a reader missing a seam refuses in process, and the export passes that on' {
        # T2-2 (coordinator, batch 73): the reader's own token runner (the Azure CLI) and exchange (an HttpClient) are live
        # defaults. In process, where only the command line sets the live switch (VLiteS8Live, qualify-disposable-writer.ps1),
        # a reader missing either seam refuses once its target is admitted, before anything runs. The export passes that
        # refusal on unchanged: with no readers it refuses before any request, and with only a list it lists once and
        # downloads nothing. Neither writes a file.
        $runner = { param([string[]]$Arguments) throw 'fixture: the token was asked for' }
        $exchange = { param($Request, $Timeout) throw 'fixture: the network was reached' }
        $rule = 'the evidence export''s reader (only the command line runs a live default)'
        foreach ($seams in @(@{}, @{ TokenRunner = $runner }, @{ Exchange = $exchange })) {
            Refuses { New-VLiteS8EvidenceListSender -Target $script:Target @seams } 'T2-2 a list reader missing a seam' $rule 's8_live_refused'
        }
        Assert ((New-VLiteS8EvidenceListSender -Target $script:Target -TokenRunner $runner -Exchange $exchange) -is [scriptblock]) 'T2-2 a list reader with both seams was refused'
        $service = New-Service (New-Blob 's8/x' (Bytes '{}'))
        Refuses { Export-VLiteS8Evidence -Target $script:Target -OutputRoot $service.Root } 'T2-2 the export with no readers' $rule 's8_live_refused'
        NoFiles $service 'T2-2 the export with no readers'
        Assert ($service.Lists.Count -eq 0) 'T2-2 the export with no readers listed'
        $service = New-Service (New-Blob 's8/x' (Bytes '{}'))
        Refuses { Export-VLiteS8Evidence -Target $script:Target -OutputRoot $service.Root -ListSend $service.ListSend } 'T2-2 the export with only a list' $rule 's8_live_refused'
        NoFiles $service 'T2-2 the export with only a list'
        Assert ($service.Lists.Count -eq 1) 'T2-2 the export with only a list did not list exactly once before its download reader refused'
    }
    Case 'export sanitizes live list refusal responses' {
        $token = $script:Token
        foreach ($status in @(403, 500)) {
            $responder = {
                & $httpReply $status (& $toBytes ('fixture-secret-body ' + $token)) @{
                    'WWW-Authenticate' = ('Bearer ' + $token); 'x-ms-error-code' = $token
                }
            }.GetNewClosure()
            $live = New-Live $responder
            $service = New-Service
            $service.ListSend = $live.Send
            Refuses { Export $service } "export live-list HTTP $status"
            NoFiles $service 'live list HTTP failure'
            Assert ($live.Requests.Count -eq 1 -and $live.Requests[0].BearerValid) 'denied list sent authorization only to the pinned destination'
        }
    }
    Case 'export sanitizes custom transport exceptions' {
        $token = $script:Token
        foreach ($surface in @('list', 'download')) {
            $service = New-Service (New-Blob 's8/x' (Bytes '{}'))
            $failing = { throw ('transport failed: Bearer ' + $token + ' fixture-secret-body') }.GetNewClosure()
            if ($surface -ceq 'list') { $service.ListSend = $failing } else { $service.Send = $failing }
            Refuses { Export $service } "secret-bearing $surface exception"
        }
    }
    Case 'live malformed response and declared length mismatch' {
        $live = New-Live { 'HTTP/1.1 200 OK' }
        Refuses { & $live.Send 'GET' $script:ListUrl $null $headers } 'malformed HTTP exchange'
        $response = HttpReply 200 (Bytes 'short') @{ 'Content-Length' = '6' }
        $live = New-Live ({ $response }.GetNewClosure())
        Refuses { & $live.Send 'GET' $script:ListUrl $null $headers } 'body shorter than declared length'
    }
    Case 'live caps declared and streamed' {
        foreach ($declared in @($false, $true)) {
            foreach ($length in @(4MB, (4MB + 1))) {
                $body = [byte[]]::new($length)
                if ($declared) {
                    $response = HttpReply 200 $body
                } else {
                    $response = New-VLiteS8FakeResponse 200 @{} (New-VLiteS8FakeBody $body)
                }
                $live = New-Live ({ $response }.GetNewClosure())
                if ($length -eq 4MB) {
                    $answer = & $live.Send 'GET' $script:ListUrl $null $headers
                    Assert ($answer.Body.Length -eq 4MB) 'live cap: exactly 4 MiB accepted'
                } else {
                    Refuses { & $live.Send 'GET' $script:ListUrl $null $headers } 'live cap: 4 MiB plus one'
                }
            }
        }
        $response = New-VLiteS8FakeResponse 200 @{ 'Content-Length' = [string](4MB + 1) } (New-VLiteS8FakeBody)
        $live = New-Live ({ $response }.GetNewClosure())
        Refuses { & $live.Send 'GET' $script:ListUrl $null $headers } 'declared oversized body before any read'
        Assert ($response.Content.Body.Reads -eq 0) 'live declared cap refuses before reading'
    }
    foreach ($opening in @($false, $true)) {
        Case "live body deadline opening=$opening" {
            $body = New-VLiteS8FakeBody (Bytes '<EnumerationResults>') -Stall
            $response = New-VLiteS8FakeResponse 200 @{} $body -StallOpen:$opening
            $live = New-Live ({ $response }.GetNewClosure()) $script:Token 250
            $timer = [Diagnostics.Stopwatch]::StartNew()
            Refuses { & $live.Send 'GET' $script:ListUrl $null $headers } 'body deadline' 'deadline'
            Assert ($timer.ElapsedMilliseconds -lt $script:VLiteS8FakeBodyOuterMilliseconds -and $response.Content.Disposed -and
                $body.Disposed -and -not $body.OuterBoundReached -and -not $response.Content.OuterBoundReached) 'deadline bounded and response disposed, not fixture outer timeout'
        }
    }
    Case 'live slow body within deadline' {
        $xml = Page
        $response = New-VLiteS8FakeResponse 200 @{} (New-VLiteS8FakeBody $xml -Chunk 16 -DelayMilliseconds 10)
        $live = New-Live ({ $response }.GetNewClosure())
        $answer = & $live.Send 'GET' $script:ListUrl $null $headers
        Assert (SameBytes $answer.Body $xml) 'slow body received byte-equal within deadline'
    }
    if ($script:Failures.Count -gt 0) {
        foreach ($failure in $script:Failures) { Write-Output $failure }
        throw "s8-evidence-export: $($script:Failures.Count) failing cases; $script:Checks checks executed"
    }
    Exit-VLiteS8AzGuard $azGuard
    Write-Output "s8-evidence-export: $script:Checks checks passed"

    if ($Mutants) {
        function Parse-Source([string]$Text) {
            $tokens = $null; $errors = $null
            $ast = [Management.Automation.Language.Parser]::ParseInput($Text, [ref]$tokens, [ref]$errors)
            if ($errors.Count -gt 0) { throw "Mutation infrastructure parse failure: $errors" }
            return $ast
        }
        function Function-Node($Ast, [string]$Name) {
            $found = @($Ast.FindAll({ param($node)
                $node -is [Management.Automation.Language.FunctionDefinitionAst] -and $node.Name -ceq $Name
            }.GetNewClosure(), $true))
            if ($found.Count -ne 1) { throw "Mutation infrastructure: public function $Name must occur once" }
            return $found[0]
        }
        $changes = @(
            @{ Id = 'EX01'; Kind = 'result'; Expression = '$result.blobs = 0'; Title = 'drop exported blob count' },
            @{ Id = 'EX02'; Kind = 'result'; Expression = '$result.bytes = 0'; Title = 'drop exported byte count' },
            @{ Id = 'EX03'; Kind = 'result'; Expression = '$result.classes.other = 0'; Title = 'omit foreign evidence class count' },
            @{ Id = 'EX04'; Kind = 'result'; Expression = '$result.manifestSha256 = (''0'' * 64)'; Title = 'return unrelated manifest digest' },
            @{ Id = 'EX05'; Kind = 'literal'; Value = [long]100; Replacement = '101'; Title = 'allow 101 list pages' },
            @{ Id = 'EX06'; Kind = 'literal'; Value = [long]10000; Replacement = '10001'; Title = 'allow 10001 blobs' },
            @{ Id = 'EX07'; Kind = 'literal'; Value = [long]4MB; Replacement = '4194305'; Title = 'allow oversized list body' },
            @{ Id = 'EX08'; Kind = 'literal'; Value = [long]240; Replacement = '241'; Title = 'allow overlong destination path' },
            @{ Id = 'EX09'; Kind = 'result'; Expression = '$result.classes.fixed = $result.classes.fixed + $result.classes.request; $result.classes.request = 0'; Title = 'misclassify request evidence as fixed' },
            @{ Id = 'EX10'; Kind = 'result'; Expression = '[IO.File]::AppendAllText($result.manifestPath, "`n")'; Title = 'append noncanonical manifest newline' },
            @{ Id = 'EX11'; Kind = 'text'; Title = 'case-sensitive local path collision'; Pairs = @(
                @('$paths = [Collections.Generic.Dictionary[string, string]]::new([StringComparer]::OrdinalIgnoreCase)', '$paths = [Collections.Generic.Dictionary[string, string]]::new([StringComparer]::Ordinal)'),
                @('$files = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)', '$files = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)')) },
            @{ Id = 'EX12'; Kind = 'text'; Title = 'culture-sensitive local path collision'; Pairs = @(
                @('$paths = [Collections.Generic.Dictionary[string, string]]::new([StringComparer]::OrdinalIgnoreCase)', '$paths = [Collections.Generic.Dictionary[string, string]]::new([StringComparer]::CurrentCultureIgnoreCase)'),
                @('$files = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)', '$files = [Collections.Generic.HashSet[string]]::new([StringComparer]::CurrentCultureIgnoreCase)')) },
            @{ Id = 'EX13'; Kind = 'text'; Title = 'check each listed size only at its download'; Pairs = @(
                ,@('if ([long]$listed.byte_length -gt [long]$limits.MaxBytes) { throw ''s8_evidence_export_refused: size'' }', '$null = $limits')) },
            @{ Id = 'EX14'; Kind = 'text'; Title = 'drop the file/directory prefix collision'; Pairs = @(
                ,@('if ($files.Contains($parent)) { throw ''s8_evidence_export_refused: name'' }', '$null = $files.Contains($parent)')) },
            @{ Id = 'EX15'; Kind = 'literal'; Value = [long]1GB; Replacement = '1073741825'; Title = 'allow 1 GiB and one byte' },
            @{ Id = 'EX16'; Kind = 'text'; Title = 'drop the total cap'; Pairs = @(
                ,@('if ([long]$listedTotal -gt [long]$script:VLiteS8EvidenceExportMaxTotalBytes) { throw $script:VLiteS8EvidenceExportTotalRefusal }', '$null = $listedTotal')) }
        )
        $MutantIds = @($MutantIds | ForEach-Object { $_ -split ',' } | Where-Object { $_ })
        $allowed = @('EX00') + @($changes | ForEach-Object { $_.Id })
        foreach ($id in $MutantIds) { if ($id -cnotin $allowed) { throw "Unknown mutant ID: $id" } }
        $source = [IO.File]::ReadAllText($module)
        $ast = Parse-Source $source
        foreach ($change in @(@{ Id = 'EX00'; Kind = 'comment'; Title = 'genuinely comment-only control' }) + $changes) {
            if ($MutantIds.Count -gt 0 -and $change.Id -cnotin $MutantIds) { continue }
            $directory = Copy-Suite $change.Id
            $mutated = $source
            if ($change.Kind -ceq 'comment') {
                $mutated += "`r`n# Mutation control: this comment changes no executable code.`r`n"
            } elseif ($change.Kind -ceq 'result') {
                $node = Function-Node $ast 'Export-VLiteS8Evidence'
                $original = $node.Extent.Text
                $renamed = $original.Replace('function Export-VLiteS8Evidence', 'function Invoke-VLiteS8ExportMutantOriginal')
                if ($renamed -ceq $original) { throw 'Mutation infrastructure: public function declaration rename failed' }
                $wrapper = @'
function Export-VLiteS8Evidence {
    param($Target, $OutputRoot, $Send, $LogSend, $ListSend)
    $result = Invoke-VLiteS8ExportMutantOriginal @PSBoundParameters
    MUTATION_EXPRESSION
    return $result
}
'@
                $wrapper = $wrapper.Replace('MUTATION_EXPRESSION', $change.Expression)
                $mutated = $source.Substring(0, $node.Extent.StartOffset) + $renamed + "`r`n" + $wrapper + $source.Substring($node.Extent.EndOffset)
            } elseif ($change.Kind -ceq 'text') {
                foreach ($pair in $change.Pairs) {
                    $at = $mutated.IndexOf($pair[0], [StringComparison]::Ordinal)
                    if ($at -lt 0 -or $mutated.IndexOf($pair[0], $at + 1, [StringComparison]::Ordinal) -ge 0) {
                        throw "Mutation infrastructure: $($change.Id) target must occur exactly once (not a kill)"
                    }
                    $mutated = $mutated.Substring(0, $at) + $pair[1] + $mutated.Substring($at + $pair[0].Length)
                }
            } elseif ($change.Kind -ceq 'literal') {
                $value = $change.Value
                $nodes = @($ast.FindAll({ param($node)
                    $node -is [Management.Automation.Language.ConstantExpressionAst] -and
                    ($node.Value -is [int] -or $node.Value -is [long]) -and [long]$node.Value -eq $value
                }.GetNewClosure(), $true))
                if ($nodes.Count -eq 0) { throw "Mutation infrastructure: $($change.Id) numeric limit target missing (not a kill)" }
                # Replace parsed literals only, in reverse offset order; never comments or quoted strings.
                for ($i = $nodes.Count - 1; $i -ge 0; $i--) {
                    $node = $nodes[$i]
                    $mutated = $mutated.Substring(0, $node.Extent.StartOffset) + $change.Replacement + $mutated.Substring($node.Extent.EndOffset)
                }
            }
            $null = Parse-Source $mutated
            [IO.File]::WriteAllText((Join-Path $directory 's8-evidence-export.ps1'), $mutated, [Text.UTF8Encoding]::new($false))
            $outcome = Run-Copy $directory
            if ($change.Id -ceq 'EX00') {
                Assert ($outcome.ExitCode -eq 0) "EX00 comment control must survive: $($outcome.Output)"
                Write-Output 'EX00 SURVIVED'
            } else {
                Assert ($outcome.ExitCode -ne 0 -and $outcome.Output.Contains('FAIL ') -and
                    $outcome.Output.Contains('ASSERT ') -and $outcome.Output -cnotmatch 'ParserError|Unexpected token|Missing closing|ERROR ') "$($change.Id) must be behaviorally killed, not an infrastructure failure: $($outcome.Output)"
                Write-Output "$($change.Id) KILLED ($($change.Title))"
            }
        }
    }
} finally {
    # This unique, resolved checkout-local scratch directory alone belongs to this invocation.
    if ([IO.Directory]::Exists($script:Scratch)) { Remove-Item -LiteralPath $script:Scratch -Recurse -Force }
}
