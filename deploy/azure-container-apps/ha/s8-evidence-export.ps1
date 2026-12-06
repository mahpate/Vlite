#Requires -Version 5.1
if (-not (Test-Path Function:\Assert-VLiteS8EvidenceTarget)) { . (Join-Path $PSScriptRoot 's8-evidence-store.ps1') }
if (-not (Test-Path Function:\ConvertTo-VLiteS8C4Canonical)) { . (Join-Path $PSScriptRoot 's8-c4-evidence.ps1') }

function Invoke-VLiteS8EvidenceExportGet($State, [string]$Method, [string]$Url, [byte[]]$Body, $Headers) {
    if (-not [string]::Equals($Method, 'GET', [StringComparison]::Ordinal)) { throw 's8_evidence_export_refused: method' }
    $valid = $false
    if ($State.List) {
        if ([string]::Equals($Url, $State.Base, [StringComparison]::Ordinal)) { $valid = $true }
        elseif ($Url.StartsWith($State.Base + '&marker=', [StringComparison]::Ordinal)) {
            $marker = $Url.Substring($State.Base.Length + 8)
            if ($marker.Length -gt 0 -and $marker.Length -le 32768 -and $marker -cmatch '\A(?:[A-Za-z0-9._~-]|%[0-9A-F]{2})+\z') {
                $valid = [string]::Equals([Uri]::EscapeDataString([Uri]::UnescapeDataString($marker)), $marker, [StringComparison]::Ordinal)
            }
        }
    } elseif ($Url.StartsWith($State.Base, [StringComparison]::Ordinal)) {
        $name = $Url.Substring($State.Base.Length)
        $valid = $name -cmatch '\A(?:[A-Za-z0-9._-]{1,255}/)*[A-Za-z0-9._-]{1,255}\z'
        foreach ($segment in $name.Split('/')) {
            if ($segment.EndsWith('.', [StringComparison]::Ordinal)) { $valid = $false }
        }
    }
    $uri = $null
    if (-not $valid -or -not [Uri]::TryCreate($Url, [UriKind]::Absolute, [ref]$uri) -or
        -not [string]::Equals($uri.AbsoluteUri, $Url, [StringComparison]::Ordinal)) { throw 's8_evidence_export_refused: url' }
    if ($null -ne $Body) { throw 's8_evidence_export_refused: body' }
    if ($Headers -isnot [Collections.IDictionary] -or $Headers.get_Count() -ne 1) { throw 's8_evidence_export_refused: header' }
    $key = @($Headers.get_Keys())[0]
    if ($key -isnot [string] -or -not [string]::Equals($key, 'x-ms-version', [StringComparison]::Ordinal) -or
        $Headers[$key] -isnot [string] -or -not [string]::Equals($Headers[$key], $State.Version, [StringComparison]::Ordinal)) {
        throw 's8_evidence_export_refused: header'
    }
    # The store sender admits lowercase publisher names only. Keep its exact GET machinery for those;
    # the list transport also serves safe uppercase container names without changing their identity.
    if (-not $State.List -and (Test-VLiteS8EvidenceUrl $Url)) {
        try { return (Invoke-VLiteS8EvidenceSend $State $Method $Url $Body $Headers) }
        catch {
            if ($_.Exception.Message -cmatch '\As8_evidence_refused: (method|url|body|header|token|send|receive|deadline|response-size)\z') {
                throw "s8_evidence_export_refused: $($Matches[1])"
            }
            throw 's8_evidence_export_refused: send'
        }
    }
    try { $now = & $State.Clock } catch { throw 's8_evidence_export_refused: token' }
    if ($null -eq $State.Token -or ($now - $State.TokenAt).TotalMinutes -gt 4) {
        $State.Token = $null
        try { $token = (@(& $State.TokenRunner $State.TokenArguments) -join '').Trim() }
        catch { throw 's8_evidence_export_refused: token' }
        if ($token.Length -lt 16 -or $token.Length -gt 16384 -or $token -cnotmatch '\A[A-Za-z0-9._~+/-]+=*\z') {
            throw 's8_evidence_export_refused: token'
        }
        $State.Token = $token
        $State.TokenAt = $now
    }
    if ([string]::Equals($PSVersionTable.PSEdition, 'Desktop', [StringComparison]::Ordinal)) { Add-Type -AssemblyName System.Net.Http }
    $request = [Net.Http.HttpRequestMessage]::new([Net.Http.HttpMethod]::Get, $uri)
    $handler = $null; $client = $null; $response = $null
    try {
        $request.Headers.Authorization = [Net.Http.Headers.AuthenticationHeaderValue]::new('Bearer', $State.Token)
        if (-not $request.Headers.TryAddWithoutValidation('x-ms-version', $State.Version)) { throw 's8_evidence_export_refused: header' }
        try {
            if ($null -ne $State.Exchange) { $response = & $State.Exchange $request $State.Timeout }
            else {
                $handler = [Net.Http.HttpClientHandler]::new()
                $handler.AllowAutoRedirect = $false
                $client = [Net.Http.HttpClient]::new($handler)
                $client.Timeout = [TimeSpan]::FromSeconds($State.Timeout)
                $client.MaxResponseContentBufferSize = $State.MaxBytes
                $response = $client.SendAsync($request, [Net.Http.HttpCompletionOption]::ResponseContentRead).GetAwaiter().GetResult()
            }
        } catch { throw 's8_evidence_export_refused: send' }
        if ($response -isnot [Net.Http.HttpResponseMessage]) { throw 's8_evidence_export_refused: send' }
        try { $bytes = Read-VLiteS8EvidenceResponseBody $response $State.MaxBytes $State.BodyDeadline }
        catch {
            if ($_.Exception.Message -cmatch '\As8_evidence_refused: (response-size|deadline|receive)\z') {
                throw "s8_evidence_export_refused: $($Matches[1])"
            }
            throw 's8_evidence_export_refused: receive'
        }
        return @{ StatusCode = [int]$response.StatusCode; Headers = (ConvertFrom-VLiteS8EvidenceResponseHeaders $response); Body = $bytes }
    } finally {
        if ($response -is [IDisposable]) { $response.Dispose() }
        if ($null -ne $client) { $client.Dispose() }
        if ($null -ne $handler) { $handler.Dispose() }
        $request.Dispose()
    }
}

function New-VLiteS8EvidenceExportGetState($Target, [int]$TimeoutSeconds, [scriptblock]$TokenRunner,
    [scriptblock]$Exchange, [scriptblock]$Clock, [int]$BodyDeadlineMilliseconds, [switch]$List, [switch]$Log) {
    try { Assert-VLiteS8EvidenceTarget $Target } catch { throw 's8_evidence_export_refused: target' }
    # T2-2 (coordinator, batch 73): a reader missing its token runner (the Azure CLI) or its exchange (an HttpClient) is a
    # live default, built only under the command line's live switch (Assert-VLiteS8Live, qualify-disposable-writer.ps1).
    if ($null -eq $TokenRunner -or $null -eq $Exchange) { Assert-VLiteS8Live 'the evidence export''s reader' }
    if ($null -eq $TokenRunner) {
        $TokenRunner = {
            param([string[]]$Arguments)
            $output = & az @Arguments 2>$null
            if ($LASTEXITCODE -ne 0) { return '' }
            return ($output -join '')
        }
    }
    if ($null -eq $Clock) { $Clock = { [DateTime]::UtcNow } }
    $limits = Get-VLiteS8EvidenceLimits -Log:$Log
    $base = "https://$($Target['account']).blob.core.windows.net/$($Target['container'])/"
    $cap = $limits.MaxBytes
    if ($List) {
        $base = $base.TrimEnd('/') + '?restype=container&comp=list&maxresults=1000'
        $cap = 4MB
    }
    return @{ Base = $base; List = [bool]$List; Timeout = $TimeoutSeconds; MaxBytes = $cap
        BodyDeadline = $BodyDeadlineMilliseconds; Version = $script:VLiteS8EvidenceVersion
        MediaTypes = $limits.MediaTypes; TokenArguments = (Get-VLiteS8EvidenceTokenArguments)
        TokenRunner = $TokenRunner; Exchange = $Exchange; Clock = $Clock; Token = $null; TokenAt = [DateTime]::MinValue
        Invoke = ${function:Invoke-VLiteS8EvidenceExportGet} }
}

function New-VLiteS8EvidenceListSender {
    param($Target, [ValidateRange(5, 300)][int]$TimeoutSeconds = 60, [scriptblock]$TokenRunner,
        [scriptblock]$Exchange, [scriptblock]$Clock, [ValidateRange(1, 300000)][int]$BodyDeadlineMilliseconds = 60000)
    $state = New-VLiteS8EvidenceExportGetState $Target $TimeoutSeconds $TokenRunner $Exchange $Clock $BodyDeadlineMilliseconds -List
    return {
        param([string]$Method, [string]$Url, [byte[]]$Body, $Headers)
        try { & $state.Invoke $state $Method $Url $Body $Headers }
        catch {
            if ($_.Exception.Message -cmatch '\As8_evidence_export_refused: (method|url|body|header|token|send|receive|deadline|response-size)\z') {
                throw $_.Exception.Message
            }
            throw 's8_evidence_export_refused: send'
        }
    }.GetNewClosure()
}

function Read-VLiteS8EvidenceExportPage([byte[]]$Bytes) {
    if ($null -eq $Bytes -or $Bytes.Length -gt 4MB) { throw 's8_evidence_export_refused: response-size' }
    $stream = [IO.MemoryStream]::new($Bytes, $false)
    $reader = $null
    try {
        $settings = [Xml.XmlReaderSettings]::new()
        $settings.DtdProcessing = [Xml.DtdProcessing]::Prohibit
        $settings.XmlResolver = $null
        $settings.MaxCharactersInDocument = 4MB
        $reader = [Xml.XmlReader]::Create($stream, $settings)
        $document = [Xml.XmlDocument]::new()
        $document.XmlResolver = $null
        try { $document.Load($reader) } catch { throw 's8_evidence_export_refused: xml' }
        if ($document.SelectNodes('//BlobPrefix').Count -gt 0) { throw 's8_evidence_export_refused: blob-prefix' }
        if ($document.SelectNodes('/EnumerationResults/Blobs').Count -ne 1 -or
            $document.SelectNodes('/EnumerationResults/NextMarker').Count -ne 1) { throw 's8_evidence_export_refused: xml' }
        $items = [Collections.Generic.List[object]]::new()
        foreach ($blob in $document.SelectNodes('/EnumerationResults/Blobs/*')) {
            if (-not [string]::Equals($blob.get_Name(), 'Blob', [StringComparison]::Ordinal)) { throw 's8_evidence_export_refused: xml' }
            $values = @{}
            foreach ($field in @('Name', 'Properties/Content-Length', 'Properties/Content-Type', 'Properties/Etag', 'Properties/BlobType')) {
                $nodes = $blob.SelectNodes($field)
                if ($nodes.Count -ne 1 -or $nodes[0].SelectNodes('*').Count -gt 0) { throw 's8_evidence_export_refused: xml' }
                $values[$field] = $nodes[0].InnerText
            }
            if (-not [string]::Equals($values['Properties/BlobType'], 'BlockBlob', [StringComparison]::Ordinal)) {
                throw 's8_evidence_export_refused: blob-type'
            }
            $length = [long]0
            if ($values['Properties/Content-Length'] -cnotmatch '\A[0-9]+\z' -or
                -not [long]::TryParse($values['Properties/Content-Length'], [ref]$length)) { throw 's8_evidence_export_refused: length' }
            $etag = '"' + $values['Properties/Etag'] + '"'
            if ($etag -cnotmatch $script:VLiteS8EvidenceEtagPattern -or $values['Properties/Etag'].Contains('"')) {
                throw 's8_evidence_export_refused: etag'
            }
            $type = $values['Properties/Content-Type']
            if ($type.Length -eq 0 -or $type -cmatch '[^\x20-\x7e]') { throw 's8_evidence_export_refused: content-type' }
            $items.Add(@{ name = $values['Name']; byte_length = $length; content_type = $type; etag = $etag })
        }
        return @{ blobs = $items.ToArray(); marker = $document.SelectSingleNode('/EnumerationResults/NextMarker').InnerText }
    } finally {
        if ($null -ne $reader) { $reader.Dispose() }
        $stream.Dispose()
    }
}

function Get-VLiteS8EvidenceExportListing($Target, [scriptblock]$ListSend) {
    $base = "https://$($Target['account']).blob.core.windows.net/$($Target['container'])?restype=container&comp=list&maxresults=1000"
    $items = [Collections.Generic.Dictionary[string, object]]::new([StringComparer]::Ordinal)
    $markers = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    $marker = ''
    for ($page = 1; $page -le 100; $page++) {
        $url = $base
        if ($marker.Length -gt 0) { $url += '&marker=' + [Uri]::EscapeDataString($marker) }
        try { $answers = @(& $ListSend 'GET' $url $null @{ 'x-ms-version' = $script:VLiteS8EvidenceVersion }) }
        catch {
            if ($_.Exception.Message -cmatch '\As8_evidence_export_refused: (method|url|body|header|token|send|receive|deadline|response-size)\z') { throw $_.Exception.Message }
            throw 's8_evidence_export_refused: send'
        }
        if ($answers.Count -ne 1 -or $answers[0] -isnot [Collections.IDictionary] -or
            $answers[0]['StatusCode'] -isnot [int] -or $answers[0]['Body'] -isnot [byte[]] -or
            $answers[0]['Headers'] -isnot [Collections.IDictionary]) { throw 's8_evidence_export_refused: receive' }
        $response = $answers[0]
        if ($response.StatusCode -lt 100 -or $response.StatusCode -gt 599) { throw 's8_evidence_export_refused: receive' }
        if ($response.Body.Length -gt 4MB) { throw 's8_evidence_export_refused: response-size' }
        if ($response.StatusCode -ne 200) { throw "s8_evidence_export_refused: http $($response.StatusCode)" }
        $result = Read-VLiteS8EvidenceExportPage $response.Body
        foreach ($blob in $result.blobs) {
            if ($items.ContainsKey($blob.name)) { throw 's8_evidence_export_refused: listing changed' }
            $items.Add($blob.name, $blob)
            if ($items.Count -gt 10000) { throw 's8_evidence_export_refused: blobs' }
        }
        $marker = $result.marker
        if ($marker.Length -eq 0) { return ,$items }
        if ($marker.Length -gt 8192 -or -not $markers.Add($marker)) { throw 's8_evidence_export_refused: pages' }
    }
    throw 's8_evidence_export_refused: pages'
}

function Get-VLiteS8EvidenceExportClass([string]$Name) {
    if ($Name -cmatch '\As8/objects/[0-9a-f]{64}\z') { return 'content' }
    if ($Name -cmatch '\As8/requests/v1/[a-z0-9]+(?:-[a-z0-9]+)*/[0-9]\.json\z') { return 'request' }
    if ($Name -cmatch '\As8/(?:receipts|control)/v1/.+\z') { return 'fixed' }
    return 'other'
}

function Assert-VLiteS8EvidenceExportNames($Listing, [string]$BlobRoot) {
    $paths = [Collections.Generic.Dictionary[string, string]]::new([StringComparer]::OrdinalIgnoreCase)
    $files = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
    foreach ($name in $Listing.Keys) {
        $path = $BlobRoot
        $segments = $name.Split('/')
        foreach ($segment in $segments) {
            if ($segment -cnotmatch '\A[A-Za-z0-9._-]{1,255}\z' -or $segment.EndsWith('.', [StringComparison]::Ordinal) -or
                $segment -cmatch '\A(?i:CON|PRN|AUX|NUL|COM[1-9]|LPT[1-9])(?:\.|\z)') { throw 's8_evidence_export_refused: name' }
            $path = [IO.Path]::Combine($path, $segment)
            if ($paths.ContainsKey($path) -and -not [string]::Equals($paths[$path], $path, [StringComparison]::Ordinal)) {
                throw 's8_evidence_export_refused: name'
            }
            $paths[$path] = $path
        }
        if ($path.Length -gt 240 -or -not $files.Add($path)) { throw 's8_evidence_export_refused: name' }
        $Listing[$name].path = $path
    }
    foreach ($file in $files) {
        $parent = [IO.Path]::GetDirectoryName($file)
        while (-not [string]::Equals($parent, $BlobRoot, [StringComparison]::Ordinal)) {
            if ($files.Contains($parent)) { throw 's8_evidence_export_refused: name' }
            $parent = [IO.Path]::GetDirectoryName($parent)
        }
    }
}

function Write-VLiteS8EvidenceExportFile([string]$Path, [byte[]]$Bytes) {
    try {
        $parent = [IO.Path]::GetDirectoryName($Path)
        $null = [IO.Directory]::CreateDirectory($parent)
        $null = Assert-VLiteS8NoLink $parent
        $stream = [IO.FileStream]::new($Path, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write, [IO.FileShare]::None)
        try { $stream.Write($Bytes, 0, $Bytes.Length); $stream.Flush($true) } finally { $stream.Dispose() }
        $readback = [IO.File]::ReadAllBytes($Path)
        if (-not (Test-VLiteS8EvidenceSameBytes $readback $Bytes)) { throw 'write' }
    } catch { throw 's8_evidence_export_refused: write' }
}

# Pre-go lane 2: the whole export is capped too, fail-closed, before any download or write. 10,000 blobs of up to 64 MiB
# would be 625 GiB; a rehearsal's evidence is a few MiB. A capped export leaves cleanup refused at export-missing, with no
# override, so the message says what the operator does.
$script:VLiteS8EvidenceExportMaxTotalBytes = [long]1GB
$script:VLiteS8EvidenceExportTotalRefusal = 's8_evidence_export_refused: total (s8-evidence lists over the 1 GiB export cap; nothing was downloaded, so cleanup cannot start and the run stays up and billed: review the listing for objects the run did not write, then rerun -Mode Cleanup once a reviewed change admits the export)'
# T2-2 (coordinator, batch 73): the one refusal from outside this module that the export passes on unchanged, its reader's
# live switch (Assert-VLiteS8Live, qualify-disposable-writer.ps1), so a suite sees why a default export refused.
$script:VLiteS8EvidenceExportLiveRefusal = 's8_live_refused: the evidence export''s reader (only the command line runs a live default)'

function Export-VLiteS8Evidence {
    param($Target, [string]$OutputRoot, [scriptblock]$Send, [scriptblock]$LogSend, [scriptblock]$ListSend)
    try {
    try { Assert-VLiteS8EvidenceTarget $Target } catch { throw 's8_evidence_export_refused: target' }
    $targetCopy = @{ account = $Target['account']; container = $Target['container']; prefix = $Target['prefix'] }
    try {
        if ([string]::IsNullOrWhiteSpace($OutputRoot) -or -not [IO.Directory]::Exists($OutputRoot)) { throw 'root' }
        $root = Assert-VLiteS8NoLink $OutputRoot
        $directory = [IO.Path]::Combine($root, 's8-evidence-export')
        if (Test-Path -LiteralPath $directory) { throw 'exists' }
        $null = New-Item -Path $directory -ItemType Directory -ErrorAction Stop
    } catch { throw 's8_evidence_export_refused: output' }
    $blobRoot = [IO.Path]::Combine($directory, 'blobs')
    if ($null -eq $ListSend) { $ListSend = New-VLiteS8EvidenceListSender -Target $targetCopy }
    $first = Get-VLiteS8EvidenceExportListing $targetCopy $ListSend
    Assert-VLiteS8EvidenceExportNames $first $blobRoot
    # Every listed size is checked before any download or write, as every name is, and so is their total.
    $listedTotal = [long]0
    foreach ($listed in $first.Values) {
        $limits = Get-VLiteS8EvidenceLimits -Log:([string]::Equals($listed.content_type, 'text/plain', [StringComparison]::Ordinal))
        if ([long]$listed.byte_length -gt [long]$limits.MaxBytes) { throw 's8_evidence_export_refused: size' }
        $listedTotal += [long]$listed.byte_length
    }
    if ([long]$listedTotal -gt [long]$script:VLiteS8EvidenceExportMaxTotalBytes) { throw $script:VLiteS8EvidenceExportTotalRefusal }
    $names = [string[]]@($first.Keys)
    [Array]::Sort($names, [StringComparer]::Ordinal)
    $states = @{}
    foreach ($log in @($false, $true)) {
        $sender = $Send
        if ($log) { $sender = $LogSend }
        if ($null -eq $sender) {
            $transport = New-VLiteS8EvidenceExportGetState $targetCopy 60 $null $null $null 60000 -Log:$log
            $sender = {
                param([string]$Method, [string]$Url, [byte[]]$Body, $Headers)
                & $transport.Invoke $transport $Method $Url $Body $Headers
            }.GetNewClosure()
        }
        $states[$log] = New-VLiteS8EvidenceState $targetCopy $sender $null -Log:$log
    }
    $classes = [ordered]@{ content = 0; fixed = 0; request = 0; other = 0 }
    $entries = [Collections.Generic.List[object]]::new()
    $total = [long]0
    foreach ($name in $names) {
        $listed = $first[$name]
        $log = [string]::Equals($listed.content_type, 'text/plain', [StringComparison]::Ordinal)
        $limits = Get-VLiteS8EvidenceLimits -Log:$log
        # Container-relative names are exact: Target.prefix is manifest metadata, never a GET prefix.
        $url = "https://$($targetCopy.account).blob.core.windows.net/$($targetCopy.container)/$name"
        try { $blob = Get-VLiteS8EvidenceBlob $states[$log] $url }
        catch { throw 's8_evidence_export_refused: download' }
        if (-not [string]::Equals($blob.state, 'present', [StringComparison]::Ordinal)) { throw 's8_evidence_export_refused: download' }
        if ($blob.bytes.Length -gt $limits.MaxBytes) { throw 's8_evidence_export_refused: size' }
        if ($blob.bytes.Length -ne $listed.byte_length) { throw 's8_evidence_export_refused: length' }
        if ($blob.etag -isnot [string] -or $blob.etag -cnotmatch $script:VLiteS8EvidenceEtagPattern -or
            -not [string]::Equals($blob.etag, $listed.etag, [StringComparison]::Ordinal)) { throw 's8_evidence_export_refused: etag' }
        if (-not [string]::Equals($blob.contentType, $listed.content_type, [StringComparison]::Ordinal)) {
            throw 's8_evidence_export_refused: content-type'
        }
        $hash = Get-VLiteS8Sha256 $blob.bytes
        $class = Get-VLiteS8EvidenceExportClass $name
        if ([string]::Equals($class, 'content', [StringComparison]::Ordinal) -and
            -not [string]::Equals($hash, $name.Substring(11), [StringComparison]::Ordinal)) { throw 's8_evidence_export_refused: hash' }
        Write-VLiteS8EvidenceExportFile $listed.path $blob.bytes
        $classes[$class]++
        $total += $blob.bytes.Length
        $entries.Add([ordered]@{ name = $name; class = $class; byte_length = [long]$blob.bytes.Length
            content_type = $blob.contentType; etag = $blob.etag; sha256 = $hash })
    }
    $second = Get-VLiteS8EvidenceExportListing $targetCopy $ListSend
    if ($first.Count -ne $second.Count) { throw 's8_evidence_export_refused: listing changed' }
    foreach ($name in $names) {
        if (-not $second.ContainsKey($name) -or [long]$first[$name].byte_length -ne [long]$second[$name].byte_length -or
            -not [string]::Equals($first[$name].etag, $second[$name].etag, [StringComparison]::Ordinal)) {
            throw 's8_evidence_export_refused: listing changed'
        }
    }
    $manifest = [ordered]@{ schema = 'vlite.s8-evidence-export/1'; account = $targetCopy.account
        container = $targetCopy.container; prefix = $targetCopy.prefix; blobs = $entries.ToArray()
        counts = [ordered]@{ blobs = $entries.Count; bytes = $total; classes = $classes } }
    try { $bytes = [Text.UTF8Encoding]::new($false, $true).GetBytes((ConvertTo-VLiteS8C4Canonical $manifest)) }
    catch { throw 's8_evidence_export_refused: manifest' }
    $manifestPath = [IO.Path]::Combine($directory, 'manifest.json')
    Write-VLiteS8EvidenceExportFile $manifestPath $bytes
    try { $manifestSha256 = Get-VLiteS8Sha256 ([IO.File]::ReadAllBytes($manifestPath)) }
    catch { throw 's8_evidence_export_refused: manifest' }
    return [ordered]@{ manifestPath = $manifestPath; manifestSha256 = $manifestSha256
        blobs = $entries.Count; bytes = $total; classes = $classes }
    } catch {
        if ([string]::Equals($_.Exception.Message, $script:VLiteS8EvidenceExportTotalRefusal, [StringComparison]::Ordinal) -or
            [string]::Equals($_.Exception.Message, $script:VLiteS8EvidenceExportLiveRefusal, [StringComparison]::Ordinal) -or
            $_.Exception.Message -cmatch '\As8_evidence_export_refused: (target|output|method|url|body|header|token|send|receive|deadline|response-size|xml|blob-prefix|blob-type|length|etag|content-type|listing changed|pages|blobs|name|write|size|download|hash|manifest|http [1-5][0-9]{2})\z') {
            throw $_.Exception.Message
        }
        throw 's8_evidence_export_refused: export'
    }
}
