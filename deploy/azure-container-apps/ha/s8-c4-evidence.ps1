#Requires -Version 5.1
# qualify-disposable-writer.ps1 loads this module (through s8-log-channel.ps1), so it is imported only when this loads alone.
if (-not (Test-Path Function:\Invoke-VLiteS8PhaseTwo)) { . (Join-Path $PSScriptRoot 'qualify-disposable-writer.ps1') }

function ConvertTo-VLiteS8C4Canonical($Value) {
    Assert-VLiteS8C4Profile $Value
    return (ConvertTo-VLiteS8Canonical $Value)
}

function Assert-VLiteS8C4Profile($Value, [int]$Depth = 0) {
    if ($Depth -gt 48 -or $null -eq $Value) { throw 's8_c4_refused: canonical-profile' }
    if ($Value -is [Collections.IDictionary]) {
        foreach ($key in $Value.Keys) {
            if ($key -isnot [string] -or $key -cmatch '[^\x20-\x7e]') { throw 's8_c4_refused: canonical-profile' }
            Assert-VLiteS8C4Profile $Value[$key] ($Depth + 1)
        }
    } elseif ($Value -is [array]) {
        foreach ($item in $Value) { Assert-VLiteS8C4Profile $item ($Depth + 1) }
    } elseif ($Value -is [string]) {
        if ($Value -cmatch '[^\x20-\x7e]') { throw 's8_c4_refused: canonical-profile' }
    } elseif ($Value -is [int] -or $Value -is [long]) {
        if ($Value -lt 0 -or $Value -gt [long]9007199254740991) { throw 's8_c4_refused: canonical-profile' }
    } elseif ($Value -isnot [bool]) { throw 's8_c4_refused: canonical-profile' }
}

function Get-VLiteS8C4Digest([string]$Domain, [byte[]]$Bytes) {
    if ([string]::IsNullOrEmpty($Domain) -or $Domain -cmatch '[^\x20-\x7e]') { throw 's8_c4_refused: digest-domain' }
    $stream = [IO.MemoryStream]::new()
    try {
        foreach ($part in @([Text.Encoding]::UTF8.GetBytes($Domain), $Bytes)) {
            $length = [BitConverter]::GetBytes([long]$part.Length)
            if ([BitConverter]::IsLittleEndian) { [Array]::Reverse($length) }
            $stream.Write($length, 0, 8)
            $stream.Write($part, 0, $part.Length)
        }
        return (Get-VLiteS8Sha256 $stream.ToArray())
    } finally { $stream.Dispose() }
}

# Decision 36 and its amendment 1: the closed shapes shared with item 0's types
# (src/server/failover_suffix/qualification.rs, S5 amendment 2 at 20952d5d).
$script:VLiteS8C4Shapes = @{
    artifact = @('name', 'raw_sha256', 'byte_length', 'media_type', 'retention_revision')
    principal = @('directory_id', 'object_id')
    'workload-principal' = @('principal', 'client_id', 'resource_id', 'incarnation')
    tss = @('resolver_id', 'endpoint', 'account', 'container', 'prefix')
    scope = @('installation_id', 'scope_id', 'tenant_id', 'lineage', 'authority', 'operations')
    'archive-digest' = @('protocol', 'value')
    tagged = @('algorithm', 'domain', 'value')
    platform = @('os', 'architecture', 'filesystem')
    principals = @('drv', 'gw', 'run', 'w0')
    binding = @('domain', 'resource_group_id', 'directory_id', 'subscription_id', 'run_id', 'scope', 'archive', 'archive_target_digest',
        'candidate_commit', 'harness_commit', 'tool_sha256', 'image_digest', 'binary_sha256', 'platform', 'phase1_plan', 'phase2_plan', 'principals')
    page = @('ordinal', 'request', 'response', 'status_code', 'continuation')
}

function Get-VLiteS8C4CanonicalBytes($Value) {
    return ,([Text.Encoding]::UTF8.GetBytes((ConvertTo-VLiteS8C4Canonical $Value)))
}

function Get-VLiteS8C4Tagged([string]$Domain, [byte[]]$Bytes) {
    # A labelled digest (decision 36(b)), never substituted for a raw SHA-256.
    return @{ algorithm = 'sha256'; domain = $Domain; value = (Get-VLiteS8C4Digest $Domain $Bytes) }
}

function ConvertTo-VLiteS8C4StrictBytes([string]$Text) {
    # A lone surrogate is refused, never re-encoded as U+FFFD: nothing altered is retained.
    try { return ,([Text.UTF8Encoding]::new($false, $true).GetBytes($Text)) } catch { throw 's8_c4_refused: scan-body' }
}

function New-VLiteS8C4RefsCache {
    # Batch 80 (coordinator ruling 1, 2026-12-09): the run-wide retention refs cache. Run makes one and hands it to every
    # retention it builds (phase 2's, the foundation's collection among them, and the composition's), and each C4
    # collection takes its retention's. It is a retention's own lookup, run-wide: it maps an artifact's raw SHA-256 to the
    # first retention's exact ArtifactRef, so identical bytes are published once per run, not once per collection (run C's
    # live packets republished 267 of their 282 artifacts). Keys compare ordinally.
    return [Collections.Generic.Dictionary[string, object]]::new([StringComparer]::Ordinal)
}

function New-VLiteS8C4Retention([scriptblock]$Publish, $Cache = $null) {
    # One injected create-only publisher (If-None-Match: *) writes every artifact; the ETag it returns is
    # the retention_revision, and identical bytes reuse their first reference (amendment 1(e)). Cache is the run's refs
    # cache (New-VLiteS8C4RefsCache), or a new one for this retention alone.
    if ($null -eq $Publish) { throw 's8_c4_refused: retention' }
    if ($null -eq $Cache) { $Cache = New-VLiteS8C4RefsCache }
    if ($Cache -isnot [Collections.Generic.Dictionary[string, object]]) { throw 's8_c4_refused: retention' }
    return @{ Publish = $Publish; artifacts = @{}; refs = @{}; Cache = $Cache }
}

function Copy-VLiteS8C4Ref($Ref) {
    $copy = @{}
    foreach ($key in $Ref.Keys) { $copy[$key] = $Ref[$key] }
    return $copy
}

function New-VLiteS8C4Artifact([byte[]]$Bytes, [string]$MediaType, $Retention) {
    if ($MediaType -cnotin @('application/json', 'application/x-ndjson', 'text/plain')) { throw 's8_c4_refused: artifact-type' }
    if ($null -eq $Bytes -or $Retention -isnot [Collections.IDictionary] -or $Retention.Publish -isnot [scriptblock]) { throw 's8_c4_refused: retention' }
    $hash = Get-VLiteS8Sha256 $Bytes
    if ($Retention.refs.ContainsKey($hash)) {
        if ($Retention.refs[$hash].media_type -cne $MediaType) { throw 's8_c4_refused: artifact-type' }
        return (Copy-VLiteS8C4Ref $Retention.refs[$hash])
    }
    # The run's refs cache (batch 80, ruling 1, as the coordinator clarified it on 2026-12-09): the lookup above, run-wide,
    # keyed by the raw SHA-256 alone. A hit of the same media type is the first retention's exact reference, and a hit of
    # another type refuses artifact-type; neither calls the store. A miss publishes as before, and only a publish that
    # returned its revision is cached, never a failed or uncertain one.
    $cache = $Retention['Cache']
    if ($null -ne $cache -and $cache.ContainsKey($hash)) {
        if (-not [string]::Equals([string]$cache[$hash]['media_type'], $MediaType, [StringComparison]::Ordinal)) { throw 's8_c4_refused: artifact-type' }
        $Retention.artifacts[$hash] = [byte[]]$Bytes.Clone()
        $Retention.refs[$hash] = Copy-VLiteS8C4Ref $cache[$hash]
        return (Copy-VLiteS8C4Ref $Retention.refs[$hash])
    }
    $name = "objects/$hash"
    $revision = & $Retention.Publish $name ([byte[]]$Bytes.Clone()) $MediaType
    if ($revision -isnot [string] -or $revision -cnotmatch '\A[\x21-\x7e]{1,128}\z') { throw 's8_c4_refused: retention' }
    $Retention.artifacts[$hash] = [byte[]]$Bytes.Clone()
    $Retention.refs[$hash] = @{ name = $name; raw_sha256 = $hash; byte_length = [long]$Bytes.Length; media_type = $MediaType; retention_revision = $revision }
    if ($null -ne $cache) { $cache[$hash] = Copy-VLiteS8C4Ref $Retention.refs[$hash] }
    return (Copy-VLiteS8C4Ref $Retention.refs[$hash])
}

function New-VLiteS8C4State([scriptblock]$Send) {
    if ($null -eq $Send) { $Send = New-VLiteS8ArmSender }
    return @{ Send = {
        param([string]$Method, [string]$Path, [string]$Body, $Headers = @{})
        if ($Method -cne 'GET') { throw 's8_c4_refused: non-GET' }
        return (& $Send $Method $Path $Body $Headers)
    }.GetNewClosure() }
}

function Get-VLiteS8C4Path([string]$Kind, [string]$Id) {
    $rg = $script:VLiteS8Root
    $api = '2024-03-01'
    $suffix = ''
    switch -CaseSensitive ($Kind) {
        'rg-assignments' { $suffix = '/providers/Microsoft.Authorization/roleAssignments'; $api = '2022-04-01' }
        'eligibility' { $suffix = '/providers/Microsoft.Authorization/roleEligibilityScheduleInstances'; $api = '2020-10-01' }
        'resources' { $suffix = '/resources'; $api = '2021-04-01' }
        'apps' { $suffix = '/providers/Microsoft.App/containerApps' }
        'jobs' { $suffix = '/providers/Microsoft.App/jobs' }
        'container-assignments' { $suffix = '/providers/Microsoft.Authorization/roleAssignments'; $api = '2022-04-01' }
        'role-definition' { $api = '2022-04-01' }
        'local-users' { $suffix = '/localUsers'; $api = '2023-05-01' }
        'containers' { $suffix = '/blobServices/default/containers'; $api = '2023-05-01' }
        'identity' { $api = '2023-01-31' }
        'federation' { $suffix = '/federatedIdentityCredentials'; $api = '2023-01-31' }
        'revisions' { $suffix = '/revisions' }
        'executions' { $suffix = '/executions' }
        default { throw 's8_c4_refused: path-kind' }
    }
    if ($Kind -cin @('rg-assignments', 'eligibility', 'resources', 'apps', 'jobs')) {
        if ($Id -cne $rg) { throw 's8_c4_refused: path-id' }
    } elseif ($Kind -ceq 'role-definition') {
        if ($Id -cmatch $script:VLiteS8GuidPattern) {
            $Id = "/subscriptions/$script:VLiteS8Subscription/providers/Microsoft.Authorization/roleDefinitions/$Id"
        }
        if ($Id -cnotmatch ('\A/subscriptions/' + [regex]::Escape($script:VLiteS8Subscription) +
            '/providers/Microsoft\.Authorization/roleDefinitions/[0-9a-f]{8}-(?:[0-9a-f]{4}-){3}[0-9a-f]{12}\z')) { throw 's8_c4_refused: path-id' }
    } else {
        try { $type = Get-VLiteS8ArmType $Id } catch { throw 's8_c4_refused: path-id' }
        $wanted = switch -CaseSensitive ($Kind) {
            'container-assignments' { 'Microsoft.Storage/storageAccounts/blobServices/containers' }
            'local-users' { 'Microsoft.Storage/storageAccounts' }
            'containers' { 'Microsoft.Storage/storageAccounts' }
            'identity' { 'Microsoft.ManagedIdentity/userAssignedIdentities' }
            'federation' { 'Microsoft.ManagedIdentity/userAssignedIdentities' }
            'revisions' { 'Microsoft.App/containerApps' }
            'executions' { 'Microsoft.App/jobs' }
        }
        if ($type -cne $wanted) { throw 's8_c4_refused: path-id' }
    }
    $path = "$Id$suffix`?api-version=$api"
    if ($Kind -cin @('container-assignments', 'eligibility')) { $path += '&%24filter=' + (ConvertTo-VLiteS8PercentEncoded 'atScope()') }
    return $path
}

function Assert-VLiteS8C4Continuation([string]$Path, [string]$Initial, $Seen) {
    if ($Path.Split('?')[0] -cne $Initial.Split('?')[0] -or $Path -match '[\s#\\]' -or -not $Seen.Add($Path)) {
        throw 's8_c4_refused: continuation'
    }
    $query = @{}
    foreach ($pair in $Path.Split('?')[1].Split('&')) {
        $parts = $pair.Split([char]'=', 2)
        $key = [Uri]::UnescapeDataString($parts[0])
        if ($parts.Count -ne 2 -or $query.ContainsKey($key) -or $key -cnotin @('api-version', '$filter', '$skiptoken')) {
            throw 's8_c4_refused: continuation'
        }
        $query[$key] = [Uri]::UnescapeDataString($parts[1])
    }
    $original = @{}
    foreach ($pair in $Initial.Split('?')[1].Split('&')) {
        $parts = $pair.Split([char]'=', 2); $original[[Uri]::UnescapeDataString($parts[0])] = [Uri]::UnescapeDataString($parts[1])
    }
    foreach ($key in @('api-version', '$filter')) {
        if ($query.ContainsKey($key) -ne $original.ContainsKey($key) -or $query[$key] -cne $original[$key]) { throw 's8_c4_refused: continuation' }
    }
}

function ConvertTo-VLiteS8C4Spelling([string]$Id) {
    # ARM may spell a listed ID's group or provider segments in another case than the group's own (Azure's
    # "resourcegroups", a namespace in lower case). The collector derives read paths and types only from the group's
    # spelling (Get-VLiteS8ArmType, the request matrix), so an identity, app or job ID inside the group is respelled to
    # it, keeping its name; the scans retain the bytes exactly as ARM sent them. Any other ID is returned unchanged, so
    # it refuses as before (the batch-62 audit).
    foreach ($type in @('Microsoft.ManagedIdentity/userAssignedIdentities', 'Microsoft.App/containerApps', 'Microsoft.App/jobs')) {
        $prefix = "$script:VLiteS8Root/providers/$type/"
        if ($Id.Length -gt $prefix.Length -and $Id.StartsWith($prefix, [StringComparison]::OrdinalIgnoreCase) -and
            $Id.IndexOf('/', $prefix.Length, [StringComparison]::Ordinal) -lt 0) { return $prefix + $Id.Substring($prefix.Length) }
    }
    return $Id
}

function Read-VLiteS8C4Scan($Context, [string]$Kind, [string]$Path, [switch]$List) {
    $scan = @{ kind = $Kind; request_sha256 = ''; pages = @(); status = 'incomplete' }
    $capture = @{ Pages = [Collections.Generic.List[object]]::new(); First = ''; Seen = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal) }
    $source = $Context.State
    $context = $Context
    $initial = $Path
    $isList = [bool]$List
    $maxBytes = $script:VLiteS8ArmMaxBytes
    $armHost = $script:VLiteS8ArmHost
    $recording = New-VLiteS8C4State {
        param($Method, $Path, $Body, $Headers)
        Assert-VLiteS8C4Continuation $Path $initial $capture.Seen
        $requestRef = New-VLiteS8C4Artifact (Get-VLiteS8C4CanonicalBytes @{ method = $Method; path = $Path }) 'application/json' $context
        if ($capture.First -ceq '') { $capture.First = $requestRef.raw_sha256 }
        $response = Invoke-VLiteS8Arm $source $Method $Path $Body $Headers
        if ($response.Body -isnot [string]) { throw 's8_c4_refused: scan-body' }
        $bytes = ConvertTo-VLiteS8C4StrictBytes $response.Body
        if ($bytes.Length -gt $maxBytes) { throw 's8_c4_refused: response-limit' }
        # Amendment 1(d): a list page's own nextLink, without scheme and host, names the next request.
        $continuation = @{ kind = 'terminal' }
        if ($isList) {
            $document = $null
            try { $document = ConvertFrom-VLiteS8Json $response.Body } catch { $document = $null }
            if ($document -is [Collections.IDictionary] -and $document.Contains('nextLink') -and $null -ne $document.nextLink) {
                $link = [string]$document.nextLink
                if (-not $link.StartsWith("$armHost/", [StringComparison]::Ordinal)) { throw 's8_c4_refused: continuation' }
                $next = Get-VLiteS8C4CanonicalBytes @{ method = 'GET'; path = $link.Substring($armHost.Length) }
                $continuation = @{ kind = 'next'; request_sha256 = (Get-VLiteS8Sha256 $next) }
            }
        }
        $capture.Pages.Add(@{ ordinal = [long]$capture.Pages.Count; request = $requestRef
            response = (New-VLiteS8C4Artifact $bytes 'application/json' $context); status_code = [long]$response.StatusCode; continuation = $continuation })
        return $response
    }.GetNewClosure()
    $items = @()
    try {
        if ($List) { $items = Get-VLiteS8ArmList $recording $Path } else {
            $response = Invoke-VLiteS8Arm $recording 'GET' $Path $null
            if ($response.StatusCode -ne 200) { throw 's8_c4_refused: scan-http' }
            $items = @((Read-VLiteS8ArmDocument $response $Kind))
        }
        $seen = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
        foreach ($item in $items) {
            if ($item.id -isnot [string] -or -not $seen.Add($item.id)) { throw 's8_c4_refused: scan-shape' }
            if (-not $List -and $item.id -ine $Path.Split('?')[0]) { throw 's8_c4_refused: scan-shape' }
            if ($Kind -cin @('apps', 'jobs')) {
                try { $type = Get-VLiteS8ArmType (ConvertTo-VLiteS8C4Spelling $item.id) } catch { throw 's8_c4_refused: scan-shape' }
                $wanted = 'Microsoft.App/containerApps'
                if ($Kind -ceq 'jobs') { $wanted = 'Microsoft.App/jobs' }
                if ($type -cne $wanted) { throw 's8_c4_refused: scan-shape' }
            }
            if ($Kind -ceq 'resources' -and $item.id -imatch '/providers/Microsoft\.ManagedIdentity/userAssignedIdentities/[^/]+$') {
                try { $null = Get-VLiteS8ArmType (ConvertTo-VLiteS8C4Spelling $item.id) } catch { throw 's8_c4_refused: scan-shape' }
            }
            if ($Kind -notmatch '^(resources|local-users|federation:)' -and $item.properties -isnot [Collections.IDictionary]) {
                throw 's8_c4_refused: scan-shape'
            }
            if ($Kind -match '^(apps$|jobs$|revisions:|executions:)') {
                $projection = Get-VLiteS8C4Projection $item.properties.template -Execution:($Kind -clike 'executions:*')
                $null = ConvertTo-VLiteS8C4Canonical $projection
            }
            if ($Kind -match '^(rg-assignments|container-assignments:|principal-assignments:|eligibility)') {
                foreach ($field in @('scope', 'principalId', 'roleDefinitionId')) {
                    if ($item.properties[$field] -isnot [string]) { throw 's8_c4_refused: scan-shape' }
                }
                if ($item.properties.principalId -cnotmatch $script:VLiteS8GuidPattern -or $item.properties.scope -notmatch '^/' -or
                    ($item.properties.Contains('condition') -and $null -ne $item.properties.condition -and $item.properties.condition -isnot [string])) {
                    throw 's8_c4_refused: scan-shape'
                }
            }
            if ($Kind -clike 'identity:*' -and ($item.properties.principalId -cnotmatch $script:VLiteS8GuidPattern -or
                $item.properties.clientId -cnotmatch $script:VLiteS8GuidPattern -or $item.properties.tenantId -cnotmatch $script:VLiteS8GuidPattern)) {
                throw 's8_c4_refused: scan-shape'
            }
        }
        $scan.status = 'complete'
    } catch {
        # A failed scan is retained as unavailable, never as an empty successful list.
        $scan.error = $_.Exception.Message
        $items = @()
    }
    $scan.request_sha256 = $capture.First
    if ($scan.request_sha256 -ceq '') {
        $scan.request_sha256 = (New-VLiteS8C4Artifact (Get-VLiteS8C4CanonicalBytes @{ method = 'GET'; path = $Path }) 'application/json' $Context).raw_sha256
    }
    $scan.pages = $capture.Pages.ToArray()
    if ($scan.status -ceq 'complete' -and -not (Test-VLiteS8C4PageChain $scan)) {
        $scan.status = 'incomplete'; $scan.error = 's8_c4_refused: page-chain'; $items = @()
    }
    $Context.scans.Add($scan)
    $Context.data[$Kind] = $items
    return ,$items
}

function Test-VLiteS8C4PageChain($Scan) {
    # Decision 36(c) and amendment 1(d): contiguous ordinals from 0, page 0 is the scan's request, each
    # next names the following page's request; a complete scan is all 200 and ends terminal.
    $pages = @($Scan.pages)
    if ($pages.Count -gt 50 -or ($Scan.status -ceq 'complete' -and $pages.Count -eq 0)) { return $false }
    for ($i = 0; $i -lt $pages.Count; $i++) {
        $page = $pages[$i]
        if ($page.ordinal -ne $i -or ($i -eq 0 -and $page.request.raw_sha256 -cne $Scan.request_sha256)) { return $false }
        if ($i -lt $pages.Count - 1 -and ($page.continuation.kind -cne 'next' -or $page.continuation.request_sha256 -cne $pages[$i + 1].request.raw_sha256)) { return $false }
        if ($Scan.status -ceq 'complete' -and ($page.status_code -ne 200 -or ($i -eq $pages.Count - 1 -and $page.continuation.kind -cne 'terminal'))) { return $false }
    }
    return $true
}

function Invoke-VLiteS8C4Collect($State, $Expected) {
    Assert-VLiteS8C4Expected $Expected
    if ($State -isnot [Collections.IDictionary] -or $State.Publish -isnot [scriptblock]) { throw 's8_c4_refused: retention' }
    # The collection shares its retention's refs cache, the run's (batch 80, ruling 1); a state without one keeps its own refs.
    $cache = $State['Cache']
    if ($null -ne $cache -and $cache -isnot [Collections.Generic.Dictionary[string, object]]) { throw 's8_c4_refused: retention' }
    $context = @{ State = (New-VLiteS8C4State $State.Send); Publish = $State.Publish; artifacts = @{}; refs = @{}; Cache = $cache
        scans = [Collections.Generic.List[object]]::new(); data = @{}; observed_from = [DateTime]::UtcNow.ToString("yyyy-MM-ddTHH:mm:ssZ") }
    # Its ARM reads and evidence publishes reuse one client per sender until the collection ends, on a throw too (batch
    # 80, ruling 2; Open-VLiteS8ConnectionScope, s8-arm-transport.ps1).
    Open-VLiteS8ConnectionScope
    try { Read-VLiteS8C4Scans $context $Expected }
    finally { Close-VLiteS8ConnectionScope }
    $context.observed_to = [DateTime]::UtcNow.ToString("yyyy-MM-ddTHH:mm:ssZ")
    return $context
}

function Read-VLiteS8C4Scans($Context, $Expected) {
    # The collection's scans, in decision 36's order, each retained into Context.
    $null = Read-VLiteS8C4Scan $context 'resources' (Get-VLiteS8C4Path 'resources' $Expected.resourceGroupId) -List
    $null = Read-VLiteS8C4Scan $context 'account' (Get-VLiteS8ArmExactPath $Expected.accountId)
    $null = Read-VLiteS8C4Scan $context 'containers' (Get-VLiteS8C4Path 'containers' $Expected.accountId) -List
    foreach ($id in (Get-VLiteS8C4SortedStrings $Expected.containerIds)) {
        $null = Read-VLiteS8C4Scan $context "container:$($id.ToLowerInvariant())" (Get-VLiteS8ArmExactPath $id)
        $null = Read-VLiteS8C4Scan $context "container-assignments:$($id.ToLowerInvariant())" (Get-VLiteS8C4Path 'container-assignments' $id) -List
    }
    $null = Read-VLiteS8C4Scan $context 'rg-assignments' (Get-VLiteS8C4Path 'rg-assignments' $Expected.resourceGroupId) -List
    $null = Read-VLiteS8C4Scan $context 'eligibility' (Get-VLiteS8C4Path 'eligibility' $Expected.resourceGroupId) -List
    $null = Read-VLiteS8C4Scan $context 'local-users' (Get-VLiteS8C4Path 'local-users' $Expected.accountId) -List
    $identityIds = @($Expected.identities.Values) + @($context.data.resources | Where-Object { $_.id -imatch '/providers/Microsoft\.ManagedIdentity/userAssignedIdentities/[^/]+$' } |
        ForEach-Object { ConvertTo-VLiteS8C4Spelling $_.id })
    foreach ($id in (Get-VLiteS8C4SortedStrings $identityIds -Unique)) {
        $key = $id.ToLowerInvariant()
        $null = Read-VLiteS8C4Scan $context "identity:$key" (Get-VLiteS8C4Path 'identity' $id)
        $null = Read-VLiteS8C4Scan $context "federation:$key" (Get-VLiteS8C4Path 'federation' $id) -List
    }
    # Amendment 1(b): principal-filtered scans for w0, gw, drv and run use the bound object IDs, never a live read.
    $binding = $Expected.binding
    $objectIds = @($binding.principals.run.object_id) + @(foreach ($role in @('w0', 'gw', 'drv')) { $binding.principals[$role].principal.object_id })
    foreach ($objectId in (Get-VLiteS8C4SortedStrings $objectIds)) {
        $null = Read-VLiteS8C4Scan $context "principal-assignments:$($objectId.ToLowerInvariant())" (Get-VLiteS8PrincipalAssignmentsPath $objectId) -List
    }
    foreach ($kind in @('apps', 'jobs')) {
        $workloads = Read-VLiteS8C4Scan $context $kind (Get-VLiteS8C4Path $kind $Expected.resourceGroupId) -List
        $child = 'revisions'
        if ($kind -ceq 'jobs') { $child = 'executions' }
        foreach ($id in (Get-VLiteS8C4SortedStrings @($workloads | ForEach-Object { ConvertTo-VLiteS8C4Spelling $_.id }))) {
            $null = Read-VLiteS8C4Scan $context "$($child):$($id.ToLowerInvariant())" (Get-VLiteS8C4Path $child $id) -List
        }
    }
    $roleIds = @()
    foreach ($key in $context.data.Keys) {
        if ($key -match '^(rg-assignments|container-assignments:|principal-assignments:|eligibility)') {
            $roleIds += @($context.data[$key] | ForEach-Object { $_.properties.roleDefinitionId })
        }
    }
    $roleGuids = @{}
    foreach ($id in $roleIds) {
        $context.data["role-definition:$($id.ToLowerInvariant())"] = @()
        if ($id -imatch '/providers/Microsoft\.Authorization/roleDefinitions/([0-9a-f]{8}-(?:[0-9a-f]{4}-){3}[0-9a-f]{12})$') {
            $guid = $Matches[1].ToLowerInvariant()
            $roleGuids[$guid] = @($roleGuids[$guid] | Where-Object { $null -ne $_ }) + @($id)
        }
    }
    foreach ($guid in (Get-VLiteS8C4SortedStrings @($roleGuids.Keys))) {
        $path = Get-VLiteS8C4Path 'role-definition' $guid
        $canonicalId = $path.Split('?')[0].ToLowerInvariant()
        $definitions = Read-VLiteS8C4Scan $context "role-definition:$canonicalId" $path
        foreach ($id in $roleGuids[$guid]) { $context.data["role-definition:$($id.ToLowerInvariant())"] = $definitions }
    }
}

function Get-VLiteS8C4SortedStrings($Values, [switch]$Unique) {
    $strings = [string[]]@($Values)
    [Array]::Sort($strings, [StringComparer]::Ordinal)
    if (-not $Unique) { return ,$strings }
    $seen = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
    return ,@($strings | Where-Object { $seen.Add($_) })
}

function Test-VLiteS8C4Complete($Observations, [string]$Kind) {
    return (@($Observations.scans | Where-Object { $_.kind -ceq $Kind -and $_.status -ceq 'complete' }).Count -eq 1)
}

function Get-VLiteS8C4Capability($RoleDefinition) {
    $unknown = @{ capability = 'Unknown'; write = $false }
    if ($RoleDefinition -isnot [Collections.IDictionary] -or $RoleDefinition.properties -isnot [Collections.IDictionary] -or
        $RoleDefinition.properties.permissions -isnot [array] -or $RoleDefinition.properties.permissions.Count -eq 0) { return $unknown }
    $read = $false; $obtain = $false; $write = $false
    $blob = 'Microsoft.Storage/storageAccounts/blobServices/containers/blobs/'
    $actions = @('Microsoft.Storage/storageAccounts/write', 'Microsoft.Storage/storageAccounts/listKeys/action',
        'Microsoft.Storage/storageAccounts/listAccountSas/action', 'Microsoft.Storage/storageAccounts/listServiceSas/action',
        'Microsoft.Storage/storageAccounts/blobServices/generateUserDelegationKey/action', 'Microsoft.Authorization/roleAssignments/write')
    foreach ($block in $RoleDefinition.properties.permissions) {
        if ($block -isnot [Collections.IDictionary]) { return $unknown }
        foreach ($field in @('actions', 'notActions', 'dataActions', 'notDataActions')) {
            if ($block[$field] -isnot [array]) { return $unknown }
            foreach ($pattern in $block[$field]) {
                if ($pattern -isnot [string] -or $pattern -cnotmatch '\A[A-Za-z0-9.*/]+\z') { return $unknown }
            }
        }
        if (Test-VLiteS8C4Permission ($blob + 'read') $block.dataActions $block.notDataActions) { $read = $true }
        if (Test-VLiteS8C4Permission ($blob + 'write') $block.dataActions $block.notDataActions) { $write = $true }
        foreach ($action in $actions) {
            if (Test-VLiteS8C4Permission $action $block.actions $block.notActions) { $obtain = $true }
        }
    }
    $capability = 'None'
    if ($obtain) { $capability = 'CanObtainRead' }
    if ($read) { $capability = 'DirectRead' }
    return @{ capability = $capability; write = $write }
}

function Test-VLiteS8C4Permission([string]$Operation, $Allows, $Excludes) {
    $allowed = $false
    foreach ($pattern in $Allows) {
        if ($Operation -imatch ('\A' + [regex]::Escape($pattern).Replace('\*', '.*') + '\z')) { $allowed = $true }
    }
    foreach ($pattern in $Excludes) {
        if ($Operation -imatch ('\A' + [regex]::Escape($pattern).Replace('\*', '.*') + '\z')) { return $false }
    }
    return $allowed
}

function Get-VLiteS8C4Projection($Template, [switch]$Execution) {
    if ($Template -isnot [Collections.IDictionary] -or $Template.containers -isnot [array]) { throw 's8_c4_refused: template' }
    $projection = @{}
    foreach ($field in @('initContainers', 'containers')) {
        if ($Execution -and -not $Template.Contains($field)) { continue }
        $projection[$field] = @(foreach ($container in @($Template[$field])) {
            if ($null -eq $container) { continue }
            if ($container.name -isnot [string] -or (-not $Execution -and $container.image -isnot [string])) { throw 's8_c4_refused: template' }
            $entry = @{ name = $container.name }
            foreach ($property in @('image', 'command', 'args')) {
                if ($Execution -and -not $container.Contains($property)) { continue }
                if ($property -ceq 'image') { $entry[$property] = $container[$property] } else { $entry[$property] = @($container[$property] | Where-Object { $null -ne $_ }) }
            }
            if (-not $Execution -or $container.Contains('env')) {
                # The live shape probe (M5, coordinator ruling 2026-12-08): a job PUT with "env": [] reads back with no env
                # key. Nulls are dropped first, so a missing env projects as [], the admitted env: []'s projection.
                $entry.env = Get-VLiteS8C4SortedStrings @($container.env | Where-Object { $null -ne $_ } | ForEach-Object { $_.name })
                if (@($entry.env | Select-Object -Unique).Count -ne $entry.env.Count) { throw 's8_c4_refused: template' }
            }
            if (-not $Execution -or $container.Contains('volumeMounts')) {
                $mounts = @{}
                foreach ($mount in $container.volumeMounts) {
                    $key = "$($mount.volumeName)`t$($mount.mountPath)"
                    if ($mounts.ContainsKey($key)) { throw 's8_c4_refused: template' }
                    $mounts[$key] = @{ name = $mount.volumeName; path = $mount.mountPath }
                }
                $entry.volumeMounts = @(foreach ($key in (Get-VLiteS8C4SortedStrings @($mounts.Keys))) { $mounts[$key] })
            }
            $entry
        })
    }
    if (-not $Execution -or $Template.Contains('volumes')) {
        $volumes = @{}
        foreach ($volume in $Template.volumes) {
            $key = "$($volume.name)`t$($volume.storageType)"
            if ($volumes.ContainsKey($key)) { throw 's8_c4_refused: template' }
            $volumes[$key] = @{ name = $volume.name; storageType = $volume.storageType }
        }
        $projection.volumes = @(foreach ($key in (Get-VLiteS8C4SortedStrings @($volumes.Keys))) { $volumes[$key] })
    }
    return $projection
}

function Test-VLiteS8C4Projection($Actual, $Admitted) {
    foreach ($key in $Actual.Keys) {
        if ($Actual[$key] -is [array] -and $key -cin @('containers', 'initContainers')) {
            if ($Actual[$key].Count -ne $Admitted[$key].Count) { return $false }
            for ($i = 0; $i -lt $Actual[$key].Count; $i++) {
                if (-not (Test-VLiteS8C4Projection $Actual[$key][$i] $Admitted[$key][$i])) { return $false }
            }
        } elseif ((ConvertTo-VLiteS8C4Canonical $Actual[$key]) -cne (ConvertTo-VLiteS8C4Canonical $Admitted[$key])) { return $false }
    }
    return $true
}

function Test-VLiteS8C4Below([string]$Scope, [string]$Root) {
    return ($Scope -ieq $Root -or $Scope.StartsWith("$Root/", [StringComparison]::OrdinalIgnoreCase))
}

function Add-VLiteS8C4Finding($Findings, [string]$Code, [string]$Disposition, [string]$Subject) {
    $Findings.Add(@{ code = $Code; disposition = $Disposition; subject = $Subject })
}

function Test-VLiteS8C4($Observations, $Expected, $LedgerRecords) {
    $findings = [Collections.Generic.List[object]]::new()
    $data = $Observations.data
    $rg = $Expected.resourceGroupId
    $binding = $Expected.binding
    $archive = (Get-VLiteS8C4ArchiveIds $binding).container
    $principals = @{ run = $binding.principals.run.object_id }
    foreach ($role in @('w0', 'gw', 'drv')) {
        $bound = $binding.principals[$role]
        $principals[$role] = $bound.principal.object_id
        # Amendment 1(e): a complete identity read that differs from the bound incarnation refuses.
        $identity = @($data["identity:$($bound.resource_id)"])
        if ((Test-VLiteS8C4Complete $Observations "identity:$($bound.resource_id)") -and $identity.Count -eq 1 -and (
            $identity[0].properties.principalId -cne $bound.principal.object_id -or $identity[0].properties.clientId -cne $bound.client_id -or
            $identity[0].properties.tenantId -cne $bound.principal.directory_id)) {
            Add-VLiteS8C4Finding $findings 'c4_binding_mismatch' 'refuse' $bound.resource_id
        }
    }
    $latest = @{}
    foreach ($record in $LedgerRecords) { $latest[$record.resourceId] = $record }
    $confirmed = @{}
    foreach ($grant in $Expected.grants) {
        $record = $latest[$grant.id]
        if ($null -eq $record -or $record.result -cne 'Confirmed') {
            Add-VLiteS8C4Finding $findings 'c4_ledger_unsettled' 'pending' $grant.id
        } else {
            $confirmed[$grant.id] = $grant
            if (($null -ne $principals[$grant.assigneeRole] -and $record.principalId -ine $principals[$grant.assigneeRole]) -or $record.roleDefinitionId -ine $grant.roleDefinitionId -or
                $record.scope -ine $grant.scope -or -not [string]::IsNullOrEmpty($record.conditionSha256)) {
                Add-VLiteS8C4Finding $findings 'c4_grant_mismatch' 'refuse' $grant.id
            }
        }
    }
    $assignments = @{}
    foreach ($key in (Get-VLiteS8C4SortedStrings @($data.Keys))) {
        if ($key -match '^(rg-assignments|container-assignments:|principal-assignments:)') {
            foreach ($assignment in $data[$key]) {
                if ($assignments.ContainsKey($assignment.id) -and
                    (ConvertTo-VLiteS8Canonical $assignments[$assignment.id]) -cne (ConvertTo-VLiteS8Canonical $assignment)) {
                    Add-VLiteS8C4Finding $findings 'c4_grant_mismatch' 'refuse' $assignment.id
                }
                $assignments[$assignment.id] = $assignment
            }
        }
    }
    foreach ($assignment in $assignments.Values) {
        $p = $assignment.properties
        if (Test-VLiteS8C4Below $p.scope $rg) {
            if (-not $latest.ContainsKey($assignment.id) -or $assignment.id -inotIn @($Expected.grants | ForEach-Object { $_.id })) {
                Add-VLiteS8C4Finding $findings 'c4_unledgered_assignment' 'refuse' $assignment.id
            }
            $grant = $confirmed[$assignment.id]
            if ($null -ne $grant -and ($p.scope -ine $grant.scope -or $p.roleDefinitionId -ine $grant.roleDefinitionId -or
                ($null -ne $principals[$grant.assigneeRole] -and $p.principalId -ine $principals[$grant.assigneeRole]) -or -not [string]::IsNullOrEmpty($p.condition))) {
                Add-VLiteS8C4Finding $findings 'c4_grant_mismatch' 'refuse' $assignment.id
            }
        }
        if ($p.principalId -ieq $principals.gw -and ((Test-VLiteS8C4Below $p.scope $archive) -or
            (Test-VLiteS8C4Below $archive $p.scope) -or $p.scope -ceq '/' -or
            $p.scope -imatch '^/providers/Microsoft\.Management/managementGroups/[^/]+$')) {
            Add-VLiteS8C4Finding $findings 'c4_gw_archive_grant' 'refuse' $assignment.id
        }
        $definition = @($data["role-definition:$($p.roleDefinitionId.ToLowerInvariant())"])
        $cap = Get-VLiteS8C4Capability $(if ($definition.Count -eq 1) { $definition[0] } else { $null })
        if ($cap.capability -ceq 'Unknown' -and (Test-VLiteS8C4Below $p.scope $rg)) {
            Add-VLiteS8C4Finding $findings 'c4_role_unknown' 'pending' $p.roleDefinitionId
        }
        if ($p.principalId -iin @($principals.w0, $principals.gw, $principals.drv) -and
            (Test-VLiteS8C4Below $p.scope $Expected.evidenceContainerId) -and $cap.write) {
            Add-VLiteS8C4Finding $findings 'c4_evidence_writer' 'refuse' $assignment.id
        }
    }
    foreach ($grant in $confirmed.Values) {
        if (-not $assignments.ContainsKey($grant.id) -and (Test-VLiteS8C4Complete $Observations 'rg-assignments')) {
            Add-VLiteS8C4Finding $findings 'c4_grant_mismatch' 'refuse' $grant.id
        }
    }
    foreach ($eligible in $data.eligibility) {
        if (Test-VLiteS8C4Below $eligible.properties.scope $rg) { Add-VLiteS8C4Finding $findings 'c4_unledgered_eligibility' 'refuse' $eligible.id }
    }
    foreach ($role in @('w0', 'gw', 'drv')) {
        $id = $Expected.identities[$role].ToLowerInvariant()
        $assignmentKind = "principal-assignments:$($principals[$role])"
        $actual = @($data[$assignmentKind])
        $wanted = @($Expected.grants | Where-Object { $_.assigneeRole -ceq $role } | ForEach-Object { $_.id })
        foreach ($assignment in $actual) {
            $grant = $confirmed[$assignment.id]
            if ($assignment.id -inotIn $wanted -or ($null -ne $grant -and (
                $assignment.properties.principalId -ine $principals[$role] -or $assignment.properties.scope -ine $grant.scope -or
                $assignment.properties.roleDefinitionId -ine $grant.roleDefinitionId -or -not [string]::IsNullOrEmpty($assignment.properties.condition)))) {
                Add-VLiteS8C4Finding $findings 'c4_protocol_identity_extra_grant' 'refuse' $assignment.id
            }
        }
        foreach ($grantId in $wanted) {
            if ($grantId -inotIn @($actual | ForEach-Object { $_.id }) -and (Test-VLiteS8C4Complete $Observations $assignmentKind)) {
                Add-VLiteS8C4Finding $findings 'c4_grant_mismatch' 'refuse' $grantId
            }
        }
        if (@($data["federation:$id"]).Count -gt 0) { Add-VLiteS8C4Finding $findings 'c4_protocol_identity_federated' 'refuse' $id }
    }
    $admitted = @($Expected.apps.Values) + @($Expected.jobs)
    # The batch-62 audit (N3): the census is the stage's. An admitted workload the retained ledger records as deleted
    # (its latest line Absent, as a just-in-time step job after its run) must be gone, and every other admitted
    # workload present. The scans still read the whole group, so a deleted job that survives is seen.
    $present = @($admitted | Where-Object { $null -eq $latest[$_] -or $latest[$_].result -cne 'Absent' })
    foreach ($resource in $data.resources) {
        if ($resource.id -imatch '/providers/Microsoft\.App/(?:containerApps|jobs)/[^/]+$' -and
            $resource.id -inotIn $present -and $resource.id -inotIn $Expected.originals) {
            Add-VLiteS8C4Finding $findings 'c4_unadmitted_workload' 'refuse' $resource.id
        }
    }
    foreach ($workload in @($data.apps) + @($data.jobs)) {
        $id = $workload.id
        if ($id -inotIn $present -and $id -inotIn $Expected.originals) { Add-VLiteS8C4Finding $findings 'c4_unadmitted_workload' 'refuse' $id }
        $role = ''
        if ($id -ieq $Expected.apps.w0) { $role = 'w0' }
        if ($id -ieq $Expected.apps.gw) { $role = 'gw' }
        if ($id -iin $Expected.jobs) { $role = 'drv' }
        $attachments = @()
        if ($workload.identity.userAssignedIdentities -is [Collections.IDictionary]) { $attachments = @($workload.identity.userAssignedIdentities.Keys) }
        $bad = $false
        if ($role -cne '') {
            $bad = $workload.identity.type -cne 'UserAssigned' -or $attachments.Count -ne 1 -or $attachments[0] -ine $Expected.identities[$role]
        } else {
            foreach ($attachment in $attachments) { if ($attachment -iin @($Expected.identities.Values)) { $bad = $true } }
        }
        if ($bad) { Add-VLiteS8C4Finding $findings 'c4_identity_attachment' 'refuse' $id }
    }
    foreach ($id in $present) {
        $kind = 'apps'
        if ($id -iin $Expected.jobs) { $kind = 'jobs' }
        if ($id -inotIn @(@($data.apps) + @($data.jobs) | ForEach-Object { $_.id }) -and (Test-VLiteS8C4Complete $Observations $kind)) {
            Add-VLiteS8C4Finding $findings 'c4_template_drift' 'refuse' $id
        }
    }
    foreach ($key in $data.Keys) {
        if ($key -notmatch '^(resources|identity:|apps$|jobs$|revisions:|executions:)') { continue }
        foreach ($item in $data[$key]) {
            if ($item.id -imatch '(?:-w1|-id-w1)$' -or $item.name -imatch '(?:-w1|-id-w1)$') {
                Add-VLiteS8C4Finding $findings 'c4_w1_present' 'refuse' $item.id
            }
            $template = $item.properties.template
            if ($null -eq $template) {
                if ($key -match '^(apps$|jobs$|revisions:|executions:)') { Add-VLiteS8C4Finding $findings 'c4_scan_incomplete' 'pending' $key }
                continue
            }
            $parent = $item.id
            if ($key -match '^(revisions|executions):(.+)$') { $parent = $Matches[2] }
            # The batch-62 audit (N2): an original workload and its revisions are the phase-1 baseline's, not the run's,
            # so the run image does not bind them; the reader check covers them like every item.
            $original = $parent -iin $Expected.originals
            foreach ($container in @($template.initContainers) + @($template.containers)) {
                if ($null -eq $container) { continue }
                $tokens = @($container.command) + @($container.args)
                for ($i = 0; $i -lt $tokens.Count; $i++) {
                    if (($tokens[$i] -is [string] -and $tokens[$i].Contains('--reader-apply-file')) -or
                        $tokens[$i] -cmatch '(?:^|[\s"''])--serve-mode(?:=|\s+)["'']?reader(?:$|[\s"''])' -or
                        $tokens[$i] -ceq '--serve-mode=reader' -or
                        ($tokens[$i] -ceq '--serve-mode' -and $i + 1 -lt $tokens.Count -and $tokens[$i + 1] -ceq 'reader')) {
                        Add-VLiteS8C4Finding $findings 'c4_reader_configuration' 'refuse' $item.id
                    }
                }
                $ids = Get-VLiteS8RunIds $Expected.runId
                $image = "$($ids.loginServer)/$script:VLiteS8ImageRepository@$($Expected.imageDigest)"
                if (-not $original -and $container.Contains('image') -and $container.image -cne $image) { Add-VLiteS8C4Finding $findings 'c4_image_drift' 'refuse' $item.id }
            }
            if ($parent -iin $admitted) {
                try {
                    $projection = Get-VLiteS8C4Projection $template -Execution:($key -clike 'executions:*')
                    if (-not (Test-VLiteS8C4Projection $projection $Expected.templates[$parent])) { Add-VLiteS8C4Finding $findings 'c4_template_drift' 'refuse' $item.id }
                } catch { Add-VLiteS8C4Finding $findings 'c4_template_drift' 'refuse' $item.id }
            } elseif ($original -and $key -match '^(apps|jobs)$') {
                # Its template is the one the phase-1 baseline recorded (its safety projection, Get-VLiteS8ArmProjection).
                $recorded = @(foreach ($id in @($Expected.originalTemplates.Keys)) { if ($id -ieq $item.id) { $Expected.originalTemplates[$id] } })
                if ($recorded.Count -ne 1 -or (Get-VLiteS8ArmProjection $template) -cne $recorded[0]) { Add-VLiteS8C4Finding $findings 'c4_template_drift' 'refuse' $item.id }
            }
        }
    }
    if ('w1' -cin @($Expected.identities.Keys) + @($Expected.apps.Keys) + @($Expected.grants | ForEach-Object { $_.assigneeRole })) {
        Add-VLiteS8C4Finding $findings 'c4_w1_present' 'refuse' $rg
    }
    $account = @($data.account)
    if ($account.Count -eq 1) {
        $p = $account[0].properties
        if ($p.allowSharedKeyAccess -isnot [bool] -or $p.allowSharedKeyAccess -ne $false -or
            $p.allowBlobPublicAccess -isnot [bool] -or $p.allowBlobPublicAccess -ne $false) {
            Add-VLiteS8C4Finding $findings 'c4_storage_posture' 'refuse' $Expected.accountId
        }
        foreach ($flag in @('isLocalUserEnabled', 'isSftpEnabled', 'isHnsEnabled')) {
            if ($p.Contains($flag) -and ($p[$flag] -isnot [bool] -or $p[$flag] -ne $false)) { Add-VLiteS8C4Finding $findings 'c4_storage_posture' 'refuse' $Expected.accountId }
        }
    }
    if (@($data['local-users']).Count -gt 0) { Add-VLiteS8C4Finding $findings 'c4_storage_posture' 'refuse' $Expected.accountId }
    $actualContainers = Get-VLiteS8C4SortedStrings @($data.containers | ForEach-Object { $_.id.ToLowerInvariant() })
    $expectedContainers = Get-VLiteS8C4SortedStrings @($Expected.containerIds | ForEach-Object { $_.ToLowerInvariant() })
    if (($actualContainers -join '|') -cne ($expectedContainers -join '|') -and (Test-VLiteS8C4Complete $Observations 'containers')) {
        Add-VLiteS8C4Finding $findings 'c4_storage_posture' 'refuse' $Expected.accountId
    }
    foreach ($container in $data.containers) {
        if ($container.properties.publicAccess -cne 'None') { Add-VLiteS8C4Finding $findings 'c4_storage_posture' 'refuse' $container.id }
    }
    foreach ($id in $Expected.containerIds) {
        foreach ($container in $data["container:$($id.ToLowerInvariant())"]) {
            if ($container.properties.publicAccess -cne 'None') { Add-VLiteS8C4Finding $findings 'c4_storage_posture' 'refuse' $id }
        }
    }
    $bypass = @{}
    foreach ($entry in @($assignments.Values) + @($data.eligibility)) {
        $p = $entry.properties
        if (Test-VLiteS8C4Below $p.scope $rg) { continue }
        $above = (Test-VLiteS8C4Below $rg $p.scope) -or $p.scope -imatch '^/providers/Microsoft\.Management/managementGroups/[^/]+$' -or $p.scope -ceq '/'
        if (-not $above) { continue }
        $role = @($data["role-definition:$($p.roleDefinitionId.ToLowerInvariant())"])
        $cap = Get-VLiteS8C4Capability $(if ($role.Count -eq 1) { $role[0] } else { $null })
        $conditional = -not [string]::IsNullOrEmpty($p.condition)
        $conditionHash = ''
        if ($conditional) { $conditionHash = Get-VLiteS8Sha256 ([Text.Encoding]::UTF8.GetBytes($p.condition)) }
        $key = "$($p.principalId.ToLowerInvariant())|$($p.roleDefinitionId.ToLowerInvariant())|$($p.scope.ToLowerInvariant())|$conditionHash|$($entry.id.ToLowerInvariant())"
        $bypass[$key] = @{ principalId = $p.principalId.ToLowerInvariant(); principalType = [string]$p.principalType
            roleDefinitionId = $p.roleDefinitionId.ToLowerInvariant(); scope = $p.scope.ToLowerInvariant()
            conditional = $conditional; conditionSha256 = $conditionHash; capability = $cap.capability; write = $cap.write }
    }
    foreach ($scan in $Observations.scans) {
        # Amendment 1(c): every incomplete scan, a role definition's included, is Pending.
        if ($scan.status -cne 'complete') { Add-VLiteS8C4Finding $findings 'c4_scan_incomplete' 'pending' $scan.kind }
    }
    # Findings order bytewise by code, then subject: the parser's key. Disposition follows from the code.
    $deduplicated = @{}
    foreach ($finding in $findings) { $deduplicated["$($finding.code)|$($finding.subject)"] = $finding }
    $ordered = @(foreach ($key in (Get-VLiteS8C4SortedStrings @($deduplicated.Keys))) { $deduplicated[$key] })
    $result = 'CANDIDATE'
    if (@($ordered | Where-Object { $_.disposition -ceq 'pending' }).Count -gt 0) { $result = 'INCOMPLETE' }
    if (@($ordered | Where-Object { $_.disposition -ceq 'refuse' }).Count -gt 0) { $result = 'REFUSED' }
    return @{ result = $result; findings = $ordered; bypass = @(foreach ($key in (Get-VLiteS8C4SortedStrings @($bypass.Keys))) { $bypass[$key] }) }
}

function Assert-VLiteS8C4Expected($Expected) {
    if ($Expected.resourceGroupId -cne $script:VLiteS8Root -or $Expected.subscriptionId -cne $script:VLiteS8Subscription -or
        $Expected.runId -cnotmatch '\A[0-9a-f]{12}\z' -or $Expected.imageDigest -cnotmatch '\Asha256:[0-9a-f]{64}\z' -or
        $Expected.binarySha256 -cnotmatch '\A[0-9a-f]{64}\z' -or $Expected.candidateCommit -cnotmatch '\A[0-9a-f]{40}\z' -or
        $Expected.harnessCommit -cnotmatch '\A[0-9a-f]{40}\z' -or $Expected.directoryId -cnotmatch $script:VLiteS8GuidPattern -or
        $Expected.runActorObjectId -cnotmatch $script:VLiteS8GuidPattern) { throw 's8_c4_refused: expected' }
    if ($Expected.identities -isnot [Collections.IDictionary] -or $Expected.apps -isnot [Collections.IDictionary] -or
        $Expected.templates -isnot [Collections.IDictionary] -or $Expected.containerIds -isnot [array] -or
        $Expected.jobs -isnot [array] -or $Expected.grants -isnot [array] -or $Expected.originals -isnot [array]) { throw 's8_c4_refused: expected' }
    foreach ($role in @('w0', 'gw', 'drv')) { if (-not $Expected.identities.Contains($role)) { throw 's8_c4_refused: expected' } }
    foreach ($role in @('w0', 'gw')) { if (-not $Expected.apps.Contains($role)) { throw 's8_c4_refused: expected' } }
    foreach ($id in @($Expected.apps.Values) + @($Expected.jobs)) {
        if (-not $Expected.templates.Contains($id)) { throw 's8_c4_refused: expected' }
        $null = ConvertTo-VLiteS8C4Canonical $Expected.templates[$id]
    }
    foreach ($id in @($Expected.accountId) + @($Expected.containerIds) + @($Expected.identities.Values) + @($Expected.apps.Values) + @($Expected.jobs)) {
        try { $null = Get-VLiteS8ArmType $id } catch { throw 's8_c4_refused: expected' }
    }
    if ($Expected.evidenceContainerId -cnotin $Expected.containerIds -or $Expected.toolSha256 -cnotmatch '\A[0-9a-f]{64}\z') { throw 's8_c4_refused: expected' }
    # The batch-62 audit (N2): the template projection the phase-1 baseline recorded for each original workload, and
    # for nothing else.
    if ($Expected.originalTemplates -isnot [Collections.IDictionary]) { throw 's8_c4_refused: expected' }
    $originalWorkloads = @($Expected.originals | Where-Object { $_ -imatch '/providers/Microsoft\.App/(?:containerApps|jobs)/[^/]+$' })
    if (@($Expected.originalTemplates.Keys).Count -ne $originalWorkloads.Count) { throw 's8_c4_refused: expected' }
    foreach ($id in $originalWorkloads) {
        $recorded = @(foreach ($key in @($Expected.originalTemplates.Keys)) { if ($key -ieq $id) { $Expected.originalTemplates[$key] } })
        if ($recorded.Count -ne 1 -or $recorded[0] -isnot [string] -or $recorded[0] -cnotmatch '\A[0-9a-f]{64}\z') { throw 's8_c4_refused: expected' }
    }
    try { Assert-VLiteS8C4Schema $Expected.binding 'binding' } catch { throw 's8_c4_refused: binding' }
    Assert-VLiteS8C4BindingMatches $Expected.binding $Expected
}

function Get-VLiteS8C4ArchiveIds($Binding) {
    # Amendment 1(a): the account and the archive container derive from the binding, ASCII-lowercased.
    $account = "$($Binding.resource_group_id)/providers/Microsoft.Storage/storageAccounts/$($Binding.archive.account)".ToLowerInvariant()
    return @{ account = $account; container = "$account/blobServices/default/containers/$($Binding.archive.container)".ToLowerInvariant() }
}

function Assert-VLiteS8C4BindingMatches($Binding, $Expected) {
    # The binding is the run's one trusted input; anything the run also expects must agree with it.
    $archive = Get-VLiteS8C4ArchiveIds $Binding
    $objectIds = @($Binding.principals.run.object_id) + @(foreach ($role in @('w0', 'gw', 'drv')) { $Binding.principals[$role].principal.object_id })
    if ($Binding.resource_group_id -cne $Expected.resourceGroupId.ToLowerInvariant() -or $Binding.subscription_id -cne $Expected.subscriptionId -or
        $Binding.directory_id -cne $Expected.directoryId -or $Binding.run_id -cne $Expected.runId -or $Binding.image_digest -cne $Expected.imageDigest -or
        $Binding.binary_sha256 -cne $Expected.binarySha256 -or $Binding.candidate_commit -cne $Expected.candidateCommit -or
        $Binding.harness_commit -cne $Expected.harnessCommit -or $Binding.tool_sha256 -cne $Expected.toolSha256 -or
        $Binding.principals.run.object_id -cne $Expected.runActorObjectId -or $archive.account -cne $Expected.accountId.ToLowerInvariant() -or
        $archive.container -cnotin @($Expected.containerIds | ForEach-Object { $_.ToLowerInvariant() }) -or
        $archive.container -ceq $Expected.evidenceContainerId.ToLowerInvariant() -or
        @($objectIds | Select-Object -Unique).Count -ne 4) { throw 's8_c4_refused: c4_binding_mismatch' }
    foreach ($role in @('w0', 'gw', 'drv')) {
        if ($Binding.principals[$role].resource_id -cne $Expected.identities[$role].ToLowerInvariant()) { throw 's8_c4_refused: c4_binding_mismatch' }
    }
    foreach ($pair in @(@('platform', 'platform'), @('phase1_plan', 'phase1Plan'), @('phase2_plan', 'phase2Plan'))) {
        if ((ConvertTo-VLiteS8C4Canonical $Binding[$pair[0]]) -cne (ConvertTo-VLiteS8C4Canonical $Expected[$pair[1]])) { throw 's8_c4_refused: c4_binding_mismatch' }
    }
}

function ConvertFrom-VLiteS8C4MarkerLine($Line, [string]$Marker) {
    # One "<marker> <JCS>" line (item 0 amendments 2 and 3): printable ASCII, at most 16 KiB (MAX_LINE), and
    # canonical JSON whose schema is the marker. A missing line is refused here; callers map the refusal.
    if ($Line -isnot [string] -or $Line.Length -gt 16384 -or $Line -cmatch '[^\x20-\x7e]' -or
        -not $Line.StartsWith("$Marker ", [StringComparison]::Ordinal)) { throw 'line' }
    $json = $Line.Substring($Marker.Length + 1)
    $value = ConvertFrom-VLiteS8Json $json
    if ($value -isnot [Collections.IDictionary] -or (ConvertTo-VLiteS8C4Canonical $value) -cne $json -or $value.schema -cne $Marker) { throw 'json' }
    return $value
}

function ConvertFrom-VLiteS8C4ProductObject($Object, [string]$TenantId, [string[]]$Extra = @()) {
    # A ProductObject (amendment 3): a product object's exact bytes in standard padded base64, their SHA-256 and
    # length, and its product name and ETag. Only the bytes are kept as evidence; the ETag is never a retention_revision.
    Assert-VLiteS8C4Fields $Object (@('schema', 'tenant_id', 'name', 'etag', 'raw_sha256', 'byte_length', 'bytes_base64') + $Extra)
    Assert-VLiteS8C4Strings $Object @('tenant_id', 'name', 'etag', 'raw_sha256', 'bytes_base64')
    $bytes = [Convert]::FromBase64String($Object.bytes_base64)
    if ([Convert]::ToBase64String($bytes) -cne $Object.bytes_base64 -or (Get-VLiteS8Sha256 $bytes) -cne $Object.raw_sha256 -or
        ($Object.byte_length -isnot [int] -and $Object.byte_length -isnot [long]) -or $bytes.Length -ne $Object.byte_length -or
        $Object.tenant_id -cne $TenantId -or $Object.name.Length -eq 0 -or $Object.etag.Length -eq 0) { throw 'object' }
    return @{ bytes = $bytes; name = $Object.name; etag = $Object.etag }
}

function ConvertFrom-VLiteS8C4ProductLines([string[]]$Lines) {
    # S5's read-only campaign-binding verb (item 0 amendments 2 and 3): only its first four stdout lines, each
    # "<marker> <JCS>". The pretty report after them is never read.
    try {
        $product = ConvertFrom-VLiteS8C4MarkerLine $Lines[0] 'vlite.dd009-product-binding/1'
        Assert-VLiteS8C4Fields $product @('schema', 'scope', 'archive', 'archive_target_digest')
        Assert-VLiteS8C4Schema $product.scope 'scope'
        Assert-VLiteS8C4Schema $product.archive 'tss'
        Assert-VLiteS8C4Schema $product.archive_target_digest 'archive-digest'
        $result = @{ scope = $product.scope; archive = $product.archive; archive_target_digest = $product.archive_target_digest }
        # WP-B1 keeps each seed object at {prefix}seed-origins/v1/{tenant}/{leaf} in the authority target's
        # coordination store, which is this scope's authority.
        $origins = "$($product.scope.authority.prefix)seed-origins/v1/$($product.scope.tenant_id)/"
        foreach ($entry in @(@(1, 'vlite.dd009-seed-authorization/1', 'seed_authorization', 'no-readers-authorization.json'),
            @(2, 'vlite.dd009-seed-intent/1', 'seed_intent', 'seed-intent.json'), @(3, 'vlite.dd009-seed-receipt/1', 'seed_receipt', 'seed-receipt.json'))) {
            $object = ConvertFrom-VLiteS8C4ProductObject (ConvertFrom-VLiteS8C4MarkerLine $Lines[$entry[0]] $entry[1]) $product.scope.tenant_id
            if ($object.name -cne "$origins$($entry[3])") { throw 'seed-name' }
            $result[$entry[2]] = $object
        }
        return $result
    } catch { throw 's8_c4_refused: product-half' }
}

function Test-VLiteS8C4StageIds($Value) {
    # The live packet's grammar for a suffix stage (amendment 3): operation and attempt IDs of 1-128
    # [A-Za-z0-9._-], and a positive safe-integer fence.
    return ($Value.operation_id -is [string] -and $Value.operation_id -cmatch '\A[A-Za-z0-9._-]{1,128}\z' -and
        $Value.attempt_id -is [string] -and $Value.attempt_id -cmatch '\A[A-Za-z0-9._-]{1,128}\z' -and
        ($Value.fence -is [int] -or $Value.fence -is [long]) -and $Value.fence -ge 1 -and $Value.fence -le [long]9007199254740991)
}

function ConvertFrom-VLiteS8C4StageLine([string[]]$Lines, $Binding, [string]$OperationId) {
    # transfer-stage's one line (amendment 3 P3): the attempt and fence the next work run for this operation
    # claims, and the reservation claim object in the operations store's failover journal ({prefix}failover/).
    # One stage serves one run; a lost ack needs a fresh stage.
    try {
        $value = ConvertFrom-VLiteS8C4MarkerLine $Lines[0] 'vlite.dd009-c4-stage/1'
        $reservation = ConvertFrom-VLiteS8C4ProductObject $value $Binding.scope.tenant_id @('operation_id', 'attempt_id', 'fence')
        $journal = "$($Binding.scope.operations.prefix)failover/"
        if (-not (Test-VLiteS8C4StageIds $value) -or $value.operation_id -cne $OperationId -or
            -not $reservation.name.StartsWith($journal, [StringComparison]::Ordinal) -or $reservation.name.Length -le $journal.Length) { throw 'stage' }
        return @{ operation_id = $value.operation_id; attempt_id = $value.attempt_id; fence = [long]$value.fence; reservation = $reservation }
    } catch { throw 's8_c4_refused: stage-line' }
}

function New-VLiteS8C4SeedPreflightStage($Product, $Retention) {
    # Decision 36(e) as amendment 3 P3 rules: campaign-binding's seed intent and receipt, their exact bytes
    # republished create-only, so each reference's retention_revision is the evidence ETag.
    if ($Product -isnot [Collections.IDictionary] -or $Product.seed_intent.bytes -isnot [byte[]] -or $Product.seed_receipt.bytes -isnot [byte[]]) {
        throw 's8_c4_refused: stage'
    }
    $stage = @{ kind = 'seed-preflight' }
    foreach ($field in @('seed_intent', 'seed_receipt')) { $stage[$field] = New-VLiteS8C4Artifact $Product[$field].bytes 'application/json' $Retention }
    Assert-VLiteS8C4Schema $stage 'stage'
    return $stage
}

function New-VLiteS8C4SuffixLiveStage($Stage, $Retention) {
    # The suffix-live stage from a parsed transfer-stage line: its operation, attempt and fence, and the
    # reservation claim's exact bytes republished create-only. Checked before anything is published.
    if ($Stage -isnot [Collections.IDictionary] -or $Stage.reservation.bytes -isnot [byte[]] -or -not (Test-VLiteS8C4StageIds $Stage)) {
        throw 's8_c4_refused: stage'
    }
    $reservation = New-VLiteS8C4Artifact $Stage.reservation.bytes 'application/json' $Retention
    $result = @{ kind = 'suffix-live'; operation_id = $Stage.operation_id; attempt_id = $Stage.attempt_id; fence = $Stage.fence; reservation = $reservation }
    Assert-VLiteS8C4Schema $result 'stage'
    return $result
}

function New-VLiteS8C4CampaignBinding($Expected, $Product, $Incarnations) {
    # Item 0's CampaignBinding, built once and shared byte for byte with D9 (amendment 1(e)): the verb's
    # product half, each identity's retained creation readback, and the run inputs.
    if ($Product -isnot [Collections.IDictionary] -or -not $Product.Contains('scope')) { throw 's8_c4_refused: product-half' }
    if ($Incarnations -isnot [Collections.IDictionary]) { throw 's8_c4_refused: incarnation' }
    $principals = @{ run = @{ directory_id = $Expected.directoryId; object_id = $Expected.runActorObjectId } }
    foreach ($role in @('drv', 'gw', 'w0')) {
        $incarnation = $Incarnations[$role]
        try {
            Assert-VLiteS8C4Schema $incarnation.ref 'artifact'
            $bytes = [byte[]]$incarnation.bytes
            if ((Get-VLiteS8Sha256 $bytes) -cne $incarnation.ref.raw_sha256 -or $bytes.Length -ne $incarnation.ref.byte_length -or
                $incarnation.ref.media_type -cne 'application/json') { throw 'incarnation' }
            $document = ConvertFrom-VLiteS8Json ([Text.UTF8Encoding]::new($false, $true).GetString($bytes))
        } catch { throw 's8_c4_refused: incarnation' }
        $p = $document.properties
        if ($document -isnot [Collections.IDictionary] -or $document.id -isnot [string] -or $document.id -ine $Expected.identities[$role] -or
            $p -isnot [Collections.IDictionary] -or $p.tenantId -cne $Expected.directoryId -or
            $p.principalId -cnotmatch $script:VLiteS8GuidPattern -or $p.clientId -cnotmatch $script:VLiteS8GuidPattern) { throw 's8_c4_refused: incarnation' }
        $principals[$role] = @{ principal = @{ directory_id = $Expected.directoryId; object_id = $p.principalId }; client_id = $p.clientId
            resource_id = $Expected.identities[$role].ToLowerInvariant(); incarnation = (Copy-VLiteS8C4Ref $incarnation.ref) }
    }
    $binding = @{ domain = 's8-campaign'; resource_group_id = $Expected.resourceGroupId.ToLowerInvariant(); directory_id = $Expected.directoryId
        subscription_id = $Expected.subscriptionId; run_id = $Expected.runId; scope = $Product.scope; archive = $Product.archive
        archive_target_digest = $Product.archive_target_digest; candidate_commit = $Expected.candidateCommit; harness_commit = $Expected.harnessCommit
        tool_sha256 = $Expected.toolSha256; image_digest = $Expected.imageDigest; binary_sha256 = $Expected.binarySha256; platform = $Expected.platform
        phase1_plan = $Expected.phase1Plan; phase2_plan = $Expected.phase2Plan; principals = $principals }
    try { Assert-VLiteS8C4Schema $binding 'binding' } catch { throw 's8_c4_refused: binding' }
    Assert-VLiteS8C4BindingMatches $binding $Expected
    return (ConvertFrom-VLiteS8Json (ConvertTo-VLiteS8C4Canonical $binding))
}

function New-VLiteS8C4PacketResult($Packet, $Observations, $Evaluation, $Expected) {
    $bytes = Get-VLiteS8C4CanonicalBytes $Packet
    $null = ConvertFrom-VLiteS8C4Packet $bytes $Expected.binding
    # The packet is retained create-only like every artifact it references, and labelled by its schema's domain.
    $ref = New-VLiteS8C4Artifact $bytes 'application/json' $Observations
    return @{ Bytes = $bytes; Sha256 = $ref.raw_sha256; Digest = (Get-VLiteS8C4Tagged $Packet.schema $bytes); Ref = $ref; Binding = $Expected.binding
        Artifacts = $Observations.artifacts; Bypass = $Evaluation.bypass
        RunResourceIds = @($Expected.accountId) + @($Expected.containerIds) + @($Expected.identities.Values) + @($Expected.apps.Values) +
            @($Expected.jobs) + @($Expected.grants | ForEach-Object { $_.id }) }
}

function New-VLiteS8C4Foundation($State, $Expected, $LedgerRecords, [byte[]]$LedgerBytes, $PolicyApproval, $SeedAuthorization) {
    # Decision 36(d): taken after seed genesis; seed_authorization holds WP-B1's exact retained bytes.
    try { Assert-VLiteS8C4Schema $PolicyApproval 'artifact'; Assert-VLiteS8C4Schema $SeedAuthorization 'artifact' } catch { throw 's8_c4_refused: foundation-input' }
    $ledgerLines = Measure-VLiteS8C4Ledger $LedgerBytes $LedgerRecords
    $observations = Invoke-VLiteS8C4Collect $State $Expected
    $evaluation = Test-VLiteS8C4 $observations $Expected $LedgerRecords
    $packet = New-VLiteS8C4PacketCommon $observations $evaluation $ledgerLines $LedgerBytes
    $packet.schema = 'vlite.s8-c4-foundation/1'
    $packet.binding = $Expected.binding
    $packet.binding_digest = Get-VLiteS8C4Tagged 'vlite.s8-c4-binding/1' (Get-VLiteS8C4CanonicalBytes $Expected.binding)
    $packet.seed_authorization = $SeedAuthorization
    $packet.producer_policy_approval = $PolicyApproval
    $packet.evidence_container_id = $Expected.evidenceContainerId.ToLowerInvariant()
    return (New-VLiteS8C4PacketResult $packet $observations $evaluation $Expected)
}

# Packet B reads a ledger artifact with a 16 MiB cap, the bound Read-VLiteS8Ledger also enforces.
$script:VLiteS8C4LedgerLimit = 16MB

function Measure-VLiteS8C4Ledger([byte[]]$Bytes, $LedgerRecords) {
    # The ledger artifact is the run ledger's exact JSONL, read as packet B reads it: strict UTF-8, empty or
    # LF-terminated, each line a JSON object. ledger_records counts those lines, never the latest records, since a
    # run appends a line per state change. LedgerRecords must be exactly the latest line per resource in first-seen
    # order, which Read-VLiteS8Ledger returns for these bytes, so a packet is evaluated over the ledger it retains.
    try {
        if ($null -eq $Bytes -or $Bytes.Length -gt $script:VLiteS8C4LedgerLimit) { throw 'size' }
        $jsonl = [Text.UTF8Encoding]::new($false, $true).GetString($Bytes)
        if ($jsonl.Length -gt 0 -and -not $jsonl.EndsWith("`n")) { throw 'torn' }
        $lines = $jsonl.Split([char]10)
        $latest = [Collections.Generic.Dictionary[string, object]]::new([StringComparer]::Ordinal)
        $order = [Collections.Generic.List[string]]::new()
        for ($i = 0; $i -lt $lines.Count - 1; $i++) {
            # The parser reads a one-element array as its element, so the line itself must open an object.
            if (-not $lines[$i].StartsWith('{', [StringComparison]::Ordinal)) { throw 'line' }
            $record = ConvertFrom-VLiteS8Json $lines[$i]
            if ($record -isnot [Collections.IDictionary] -or $record.resourceId -isnot [string]) { throw 'line' }
            if (-not $latest.ContainsKey($record.resourceId)) { $order.Add($record.resourceId) }
            $latest[$record.resourceId] = $record
        }
        $records = @($LedgerRecords)
        if ($records.Count -ne $order.Count) { throw 'records' }
        for ($i = 0; $i -lt $order.Count; $i++) {
            if ((ConvertTo-VLiteS8Canonical $records[$i]) -cne (ConvertTo-VLiteS8Canonical $latest[$order[$i]])) { throw 'records' }
        }
        return [long]($lines.Count - 1)
    } catch { throw 's8_c4_refused: ledger' }
}

function New-VLiteS8C4PacketCommon($Observations, $Evaluation, [long]$LedgerLines, [byte[]]$LedgerBytes) {
    $scans = @{}
    foreach ($scan in $Observations.scans) {
        $scans[$scan.kind] = @{ kind = $scan.kind; request_sha256 = $scan.request_sha256; pages = $scan.pages; status = $scan.status }
    }
    return @{ predicate = 'no-legitimate-unretained-reader/1'
        ledger = (New-VLiteS8C4Artifact $LedgerBytes 'application/x-ndjson' $Observations)
        ledger_records = $LedgerLines
        scans = @(foreach ($key in (Get-VLiteS8C4SortedStrings @($scans.Keys))) { $scans[$key] })
        bypass = @{ digest = (Get-VLiteS8C4Tagged 'vlite.s8-c4-bypass/1' (Get-VLiteS8C4CanonicalBytes @($Evaluation.bypass)))
            nonempty = (@($Evaluation.bypass).Count -gt 0) }
        observed_from = $Observations.observed_from; observed_to = $Observations.observed_to
        result = $Evaluation.result; findings = $Evaluation.findings }
}

function New-VLiteS8C4Live($State, $Expected, $LedgerRecords, [byte[]]$LedgerBytes, $Foundation, $Stage) {
    # The stage is an argument, so the caller read it before this scan starts (decision 36(e)).
    $foundationPacket = ConvertFrom-VLiteS8C4Packet $Foundation.Bytes
    if ($foundationPacket.schema -cne 'vlite.s8-c4-foundation/1') { throw 's8_c4_refused: foundation' }
    Assert-VLiteS8C4Schema $Stage 'stage'
    Assert-VLiteS8C4Expected $Expected
    $ledgerLines = Measure-VLiteS8C4Ledger $LedgerBytes $LedgerRecords
    $bindingDigest = Get-VLiteS8C4Tagged 'vlite.s8-c4-binding/1' (Get-VLiteS8C4CanonicalBytes $Expected.binding)
    if ((ConvertTo-VLiteS8C4Canonical $foundationPacket.binding_digest) -cne (ConvertTo-VLiteS8C4Canonical $bindingDigest)) { throw 's8_c4_refused: c4_binding_mismatch' }
    # Packet B's prefix rule: the live ledger starts with the foundation's exact bytes, which are exactly
    # foundation.ledger_records lines.
    $original = $Foundation.Artifacts[$foundationPacket.ledger.raw_sha256]
    $foundationLines = 0
    if ($original -is [byte[]]) {
        for ($at = [Array]::IndexOf($original, [byte]10); $at -ge 0; $at = [Array]::IndexOf($original, [byte]10, $at + 1)) { $foundationLines++ }
    }
    if ($original -isnot [byte[]] -or (Get-VLiteS8Sha256 $original) -cne $foundationPacket.ledger.raw_sha256 -or $LedgerBytes.Length -lt $original.Length -or
        $foundationLines -ne $foundationPacket.ledger_records) {
        throw 's8_c4_refused: c4_ledger_rewritten'
    }
    for ($i = 0; $i -lt $original.Length; $i++) {
        if ($LedgerBytes[$i] -ne $original[$i]) { throw 's8_c4_refused: c4_ledger_rewritten' }
    }
    $observations = Invoke-VLiteS8C4Collect $State $Expected
    if ([string]::CompareOrdinal($observations.observed_from, $foundationPacket.observed_to) -lt 0) { throw 's8_c4_refused: foundation-time' }
    $evaluation = Test-VLiteS8C4 $observations $Expected $LedgerRecords
    $packet = New-VLiteS8C4PacketCommon $observations $evaluation $ledgerLines $LedgerBytes
    $packet.schema = 'vlite.s8-c4-live/1'
    $packet.foundation = New-VLiteS8C4Artifact $Foundation.Bytes 'application/json' $observations
    $packet.foundation_digest = Get-VLiteS8C4Tagged 'vlite.s8-c4-foundation/1' $Foundation.Bytes
    $packet.binding_digest = $bindingDigest
    $random = New-Object byte[] 16
    $rng = [Security.Cryptography.RandomNumberGenerator]::Create()
    try { $rng.GetBytes($random) } finally { $rng.Dispose() }
    $packet.invocation_id = ([BitConverter]::ToString($random)).Replace('-', '').ToLowerInvariant()
    $packet.stage = $Stage
    return (New-VLiteS8C4PacketResult $packet $observations $evaluation $Expected)
}

# Batch 80 (coordinator ruling 3, 2026-12-09): B consumes a live packet only while its clock, in whole seconds
# (now_ms / 1000), is at most 300 s past the packet's observed_from (no_reader_sources.rs:948-958). In run C (go-5's Run,
# 9cfe500109da) a request step took 46-49 s to reach that check, so a consumer dispatches a live packet only while its own
# clock, in whole seconds, is at most this far past observed_from: B's 300 s less D = 120 s. It is the one constant every
# live-packet consumer reads: D9's attempts (s8-d9-step.ps1) and the suffix's request (s8-campaign.ps1).
$script:VLiteS8C4LiveFreshSeconds = 180
# A stale packet is retained and recorded, then collected again before any request is published or job started, at most
# this many more times; then the consumer stops, and a stale packet is never dispatched.
$script:VLiteS8C4LiveRecollections = 2

function Get-VLiteS8C4LiveCheck([byte[]]$Bytes, $Now) {
    # One collection's check, immediately before its request step. The live packet the request will name is read from its
    # exact bytes: strict UTF-8, one JSON object whose observed_from and observed_to are B's time form, from no later than
    # to, and to no later than the clock. Its age is the clock's whole UTC seconds less observed_from's, as B measures it:
    # fresh at most 180, else stale. Now is a UTC DateTime or a DateTimeOffset. Returns observed_from, observed_to,
    # checked_at (the clock), age_seconds and verdict; a packet without that window, or any other clock, refuses
    # `live-window`.
    $check = $null
    try {
        if ($Now -is [DateTimeOffset]) { $clock = $Now.ToUniversalTime() }
        elseif ($Now -is [DateTime] -and [int]$Now.Kind -eq [int][DateTimeKind]::Utc) { $clock = [DateTimeOffset]::new($Now) }
        else { throw 'clock' }
        $text = [Text.UTF8Encoding]::new($false, $true).GetString($Bytes)
        if (-not $text.StartsWith('{', [StringComparison]::Ordinal)) { throw 'object' }
        $packet = ConvertFrom-VLiteS8Json $text
        if ($packet -isnot [Collections.IDictionary]) { throw 'object' }
        $seconds = @{}
        foreach ($field in @('observed_from', 'observed_to')) {
            # The member under its exact name: the shared JSON reader's maps match names without case. Its time is read
            # field by field, never through DateTime.ParseExact, which reads a trailing Z as a zone and returns local time.
            $named = $false
            foreach ($key in @($packet.Keys)) { if ($key -is [string] -and [string]::Equals($key, $field, [StringComparison]::Ordinal)) { $named = $true } }
            if (-not $named -or $packet[$field] -isnot [string]) { throw 'time' }
            $parts = [regex]::Match($packet[$field], '\A([0-9]{4})-([0-9]{2})-([0-9]{2})T([0-9]{2}):([0-9]{2}):([0-9]{2})Z\z')
            if (-not $parts.Success) { throw 'time' }
            $utc = [DateTime]::new([int]$parts.Groups[1].Value, [int]$parts.Groups[2].Value, [int]$parts.Groups[3].Value, [int]$parts.Groups[4].Value,
                [int]$parts.Groups[5].Value, [int]$parts.Groups[6].Value, [DateTimeKind]::Utc)
            $seconds[$field] = [DateTimeOffset]::new($utc).ToUnixTimeSeconds()
        }
        if ([long]$seconds['observed_from'] -gt [long]$seconds['observed_to']) { throw 'order' }
        # One clock stamps a packet and checks it, so a packet observed after the check is no packet of this run's.
        $clockSeconds = [long]$clock.ToUnixTimeSeconds()
        if ([long]$seconds['observed_to'] -gt $clockSeconds) { throw 'order' }
        $age = $clockSeconds - [long]$seconds['observed_from']
        $verdict = 'stale'
        if ($age -le [long]$script:VLiteS8C4LiveFreshSeconds) { $verdict = 'fresh' }
        $check = [ordered]@{ observed_from = [string]$packet['observed_from']; observed_to = [string]$packet['observed_to']
            checked_at = $clock.UtcDateTime.ToString('yyyy-MM-ddTHH:mm:ss.fffffffZ', [Globalization.CultureInfo]::InvariantCulture)
            age_seconds = $age; verdict = $verdict }
    } catch { $check = $null }
    if ($null -eq $check) { throw 's8_c4_refused: live-window' }
    return $check
}

function Get-VLiteS8C4LiveStaleReason {
    # Why a consumer stops when none of its collections was fresh, naming the product's 300 s window.
    return ("$([int]$script:VLiteS8C4LiveRecollections + 1) live C4 packets collected, none within $($script:VLiteS8C4LiveFreshSeconds) s " +
        "of its observed_from at its request step; B consumes a live packet only within the product's 300 s window " +
        "(no_reader_sources.rs), so none was dispatched")
}

function Assert-VLiteS8C4Fields($Value, [string[]]$Fields) {
    if ($Value -isnot [Collections.IDictionary] -or $Value.Count -ne $Fields.Count) { throw 's8_c4_refused: packet-schema' }
    foreach ($key in $Fields) { if ($key -cnotin @($Value.Keys)) { throw 's8_c4_refused: packet-schema' } }
}

function Assert-VLiteS8C4Strings($Value, [string[]]$Fields) {
    foreach ($field in $Fields) {
        if ($Value[$field] -isnot [string]) { throw 's8_c4_refused: packet-schema' }
    }
}

function Assert-VLiteS8C4Schema($Value, [string]$Type, [string]$Domain = '') {
    $hash = '\A[0-9a-f]{64}\z'
    $guid = $script:VLiteS8GuidPattern
    if ($script:VLiteS8C4Shapes.Contains($Type)) { Assert-VLiteS8C4Fields $Value $script:VLiteS8C4Shapes[$Type] }
    switch -CaseSensitive ($Type) {
        'artifact' {
            Assert-VLiteS8C4Strings $Value @('name', 'raw_sha256', 'media_type', 'retention_revision')
            if ($Value.raw_sha256 -cnotmatch $hash -or $Value.name -cne "objects/$($Value.raw_sha256)" -or
                ($Value.byte_length -isnot [int] -and $Value.byte_length -isnot [long]) -or $Value.byte_length -lt 0 -or
                $Value.media_type -cnotin @('application/json', 'application/x-ndjson', 'text/plain') -or
                $Value.retention_revision -cnotmatch '\A[\x21-\x7e]{1,128}\z') { throw 's8_c4_refused: packet-schema' }
        }
        'principal' {
            Assert-VLiteS8C4Strings $Value @('directory_id', 'object_id')
            if ($Value.directory_id -cnotmatch $guid -or $Value.object_id -cnotmatch $guid) { throw 's8_c4_refused: packet-schema' }
        }
        'workload-principal' {
            Assert-VLiteS8C4Strings $Value @('client_id', 'resource_id')
            Assert-VLiteS8C4Schema $Value.principal 'principal'
            Assert-VLiteS8C4Schema $Value.incarnation 'artifact'
            if ($Value.client_id -cnotmatch $guid -or $Value.incarnation.media_type -cne 'application/json' -or
                $Value.resource_id -cnotmatch '\A/subscriptions/[a-z0-9./_-]+/providers/microsoft\.managedidentity/userassignedidentities/[a-z0-9_-]+\z') { throw 's8_c4_refused: packet-schema' }
        }
        'tss' {
            # Amendment 1(a): the closed resolver literal and the account's canonical Blob endpoint.
            Assert-VLiteS8C4Strings $Value $script:VLiteS8C4Shapes.tss
            if ($Value.resolver_id -cne 'vlite.trusted-store/1' -or $Value.account -cnotmatch '\A[a-z0-9]{3,24}\z' -or
                $Value.endpoint -cne "https://$($Value.account).blob.core.windows.net" -or
                $Value.container -cnotmatch '\A[a-z0-9](?:[a-z0-9]|-(?=[a-z0-9])){2,62}\z') { throw 's8_c4_refused: packet-schema' }
        }
        'scope' {
            Assert-VLiteS8C4Strings $Value @('installation_id', 'scope_id', 'tenant_id', 'lineage')
            if ($Value.installation_id.Length -eq 0 -or $Value.scope_id.Length -eq 0 -or $Value.tenant_id -cnotmatch '\A[0-9a-f]{32}\z' -or
                $Value.lineage -cnotmatch '\A[0-9a-f]{16}\z') { throw 's8_c4_refused: packet-schema' }
            Assert-VLiteS8C4Schema $Value.authority 'tss'
            Assert-VLiteS8C4Schema $Value.operations 'tss'
        }
        'archive-digest' {
            Assert-VLiteS8C4Strings $Value @('protocol', 'value')
            if ($Value.protocol -cne 'vlite.archive-target-sha256/1' -or $Value.value -cnotmatch $hash) { throw 's8_c4_refused: packet-schema' }
        }
        'tagged' {
            Assert-VLiteS8C4Strings $Value @('algorithm', 'domain', 'value')
            if ($Value.algorithm -cne 'sha256' -or $Value.domain -cne $Domain -or $Value.value -cnotmatch $hash) { throw 's8_c4_refused: packet-schema' }
        }
        'platform' {
            Assert-VLiteS8C4Strings $Value @('os', 'architecture', 'filesystem')
            if ($Value.os -cne 'linux' -or $Value.architecture -cne 'x86_64' -or $Value.filesystem -cnotmatch '\A[a-z0-9][a-z0-9._-]{0,63}\z') { throw 's8_c4_refused: packet-schema' }
        }
        'principals' {
            Assert-VLiteS8C4Schema $Value.run 'principal'
            foreach ($role in @('drv', 'gw', 'w0')) { Assert-VLiteS8C4Schema $Value[$role] 'workload-principal' }
        }
        'binding' {
            Assert-VLiteS8C4Strings $Value @('domain', 'resource_group_id', 'directory_id', 'subscription_id', 'run_id', 'candidate_commit', 'harness_commit',
                'tool_sha256', 'image_digest', 'binary_sha256')
            if ($Value.domain -cne 's8-campaign' -or $Value.resource_group_id -cne $script:VLiteS8Root.ToLowerInvariant() -or
                $Value.subscription_id -cne $script:VLiteS8Subscription -or $Value.directory_id -cnotmatch $guid -or
                $Value.run_id -cnotmatch '\A[0-9a-f]{12}\z' -or $Value.binary_sha256 -cnotmatch $hash -or $Value.tool_sha256 -cnotmatch $hash -or
                $Value.image_digest -cnotmatch '\Asha256:[0-9a-f]{64}\z' -or $Value.candidate_commit -cnotmatch '\A[0-9a-f]{40}\z' -or
                $Value.harness_commit -cnotmatch '\A[0-9a-f]{40}\z') { throw 's8_c4_refused: packet-schema' }
            Assert-VLiteS8C4Schema $Value.scope 'scope'
            Assert-VLiteS8C4Schema $Value.archive 'tss'
            Assert-VLiteS8C4Schema $Value.archive_target_digest 'archive-digest'
            Assert-VLiteS8C4Schema $Value.platform 'platform'
            Assert-VLiteS8C4Schema $Value.phase1_plan 'artifact'
            Assert-VLiteS8C4Schema $Value.phase2_plan 'artifact'
            Assert-VLiteS8C4Schema $Value.principals 'principals'
            foreach ($principal in @($Value.principals.run, $Value.principals.drv.principal, $Value.principals.gw.principal, $Value.principals.w0.principal)) {
                if ($principal.directory_id -cne $Value.directory_id) { throw 's8_c4_refused: packet-schema' }
            }
            foreach ($role in @('drv', 'gw', 'w0')) {
                if (-not $Value.principals[$role].resource_id.StartsWith("$($Value.resource_group_id)/", [StringComparison]::Ordinal)) { throw 's8_c4_refused: packet-schema' }
            }
        }
        'page' {
            Assert-VLiteS8C4Schema $Value.request 'artifact'
            Assert-VLiteS8C4Schema $Value.response 'artifact'
            if (($Value.ordinal -isnot [int] -and $Value.ordinal -isnot [long]) -or $Value.ordinal -lt 0 -or
                ($Value.status_code -isnot [int] -and $Value.status_code -isnot [long]) -or $Value.status_code -lt 100 -or $Value.status_code -gt 599 -or
                $Value.request.media_type -cne 'application/json' -or $Value.response.media_type -cne 'application/json' -or
                $Value.continuation -isnot [Collections.IDictionary]) { throw 's8_c4_refused: packet-schema' }
            if ($Value.continuation.kind -ceq 'terminal') { Assert-VLiteS8C4Fields $Value.continuation @('kind') }
            elseif ($Value.continuation.kind -ceq 'next') {
                Assert-VLiteS8C4Fields $Value.continuation @('kind', 'request_sha256')
                if ($Value.continuation.request_sha256 -isnot [string] -or $Value.continuation.request_sha256 -cnotmatch $hash) { throw 's8_c4_refused: packet-schema' }
            } else { throw 's8_c4_refused: packet-schema' }
        }
        'stage' {
            try {
                Assert-VLiteS8C4Strings $Value @('kind')
                if ($Value.kind -ceq 'seed-preflight') {
                    Assert-VLiteS8C4Fields $Value @('kind', 'seed_intent', 'seed_receipt')
                    Assert-VLiteS8C4Schema $Value.seed_intent 'artifact'; Assert-VLiteS8C4Schema $Value.seed_receipt 'artifact'
                } elseif ($Value.kind -ceq 'suffix-live') {
                    Assert-VLiteS8C4Fields $Value @('kind', 'operation_id', 'attempt_id', 'fence', 'reservation')
                    if (-not (Test-VLiteS8C4StageIds $Value)) { throw 's8_c4_refused: stage' }
                    Assert-VLiteS8C4Schema $Value.reservation 'artifact'
                } else { throw 's8_c4_refused: stage' }
            } catch { throw 's8_c4_refused: stage' }
        }
        default { throw 's8_c4_refused: packet-schema' }
    }
}

function Assert-VLiteS8C4Matrix($Scans, $Binding) {
    # Amendment 1(b)-(c): the static matrix derived from the binding, each kind exactly once; otherwise only
    # the keyed dynamic families, keyed inside the RG except a role definition's.
    $rg = $Binding.resource_group_id.ToLowerInvariant()
    $archive = (Get-VLiteS8C4ArchiveIds $Binding).container
    $static = @('resources', 'account', 'containers', 'rg-assignments', 'eligibility', 'local-users', 'apps', 'jobs',
        "container:$archive", "container-assignments:$archive", "principal-assignments:$($Binding.principals.run.object_id.ToLowerInvariant())")
    foreach ($role in @('w0', 'gw', 'drv')) {
        $id = $Binding.principals[$role].resource_id.ToLowerInvariant()
        $static += @("identity:$id", "federation:$id", "principal-assignments:$($Binding.principals[$role].principal.object_id.ToLowerInvariant())")
    }
    $kinds = @($Scans | ForEach-Object { $_.kind })
    foreach ($kind in $static) {
        if (@($kinds | Where-Object { $_ -ceq $kind }).Count -ne 1) { throw 's8_c4_refused: packet-schema' }
    }
    $escaped = [regex]::Escape($rg)
    $guid = '[0-9a-f]{8}-(?:[0-9a-f]{4}-){3}[0-9a-f]{12}'
    $families = @("\Arole-definition:(?:/subscriptions/$guid)?/providers/microsoft\.authorization/roledefinitions/$guid\z",
        "\A(?:container|container-assignments):$escaped/providers/microsoft\.storage/storageaccounts/[a-z0-9]{3,24}/blobservices/default/containers/[a-z0-9-]{3,63}\z",
        "\A(?:identity|federation):$escaped/providers/microsoft\.managedidentity/userassignedidentities/[a-z0-9_-]+\z",
        "\Arevisions:$escaped/providers/microsoft\.app/containerapps/[a-z0-9-]+\z",
        "\Aexecutions:$escaped/providers/microsoft\.app/jobs/[a-z0-9-]+\z")
    foreach ($kind in $kinds) {
        if ($kind -cin $static) { continue }
        if (@($families | Where-Object { $kind -cmatch $_ }).Count -ne 1) { throw 's8_c4_refused: packet-schema' }
    }
}

function ConvertFrom-VLiteS8C4Packet([byte[]]$Bytes, $Binding = $null) {
    # A live packet names no binding of its own, so it is read against the trusted one.
    try {
        if ($Bytes.Length -gt 1MB) { throw 'size' }
        $text = [Text.UTF8Encoding]::new($false, $true).GetString($Bytes)
        $packet = ConvertFrom-VLiteS8Json $text
        if ((ConvertTo-VLiteS8C4Canonical $packet) -cne $text) { throw 'canonical' }
        Assert-VLiteS8C4Strings $packet @('schema', 'predicate', 'observed_from', 'observed_to', 'result')
        $common = @('schema', 'predicate', 'binding_digest', 'ledger', 'ledger_records', 'scans', 'bypass', 'observed_from', 'observed_to', 'result', 'findings')
        if ($packet.schema -ceq 'vlite.s8-c4-foundation/1') {
            Assert-VLiteS8C4Fields $packet ($common + @('binding', 'seed_authorization', 'producer_policy_approval', 'evidence_container_id'))
            Assert-VLiteS8C4Schema $packet.binding 'binding'
            if ($null -ne $Binding -and (ConvertTo-VLiteS8C4Canonical $packet.binding) -cne (ConvertTo-VLiteS8C4Canonical $Binding)) { throw 'binding' }
            $Binding = $packet.binding
            Assert-VLiteS8C4Schema $packet.seed_authorization 'artifact'
            Assert-VLiteS8C4Schema $packet.producer_policy_approval 'artifact'
            $archive = Get-VLiteS8C4ArchiveIds $Binding
            if ($packet.evidence_container_id -isnot [string] -or $packet.evidence_container_id -ceq $archive.container -or
                $packet.evidence_container_id -cnotmatch ('\A' + [regex]::Escape("$($archive.account)/blobservices/default/containers/") + '[a-z0-9-]{3,63}\z')) { throw 'evidence' }
        } elseif ($packet.schema -ceq 'vlite.s8-c4-live/1') {
            Assert-VLiteS8C4Fields $packet ($common + @('foundation', 'foundation_digest', 'invocation_id', 'stage'))
            if ($null -eq $Binding) { throw 'binding' }
            Assert-VLiteS8C4Schema $Binding 'binding'
            Assert-VLiteS8C4Strings $packet @('invocation_id')
            Assert-VLiteS8C4Schema $packet.foundation 'artifact'
            Assert-VLiteS8C4Schema $packet.foundation_digest 'tagged' 'vlite.s8-c4-foundation/1'
            Assert-VLiteS8C4Schema $packet.stage 'stage'
            if ($packet.invocation_id -cnotmatch '\A[0-9a-f]{32}\z') { throw 'invocation' }
        } else { throw 'schema' }
        Assert-VLiteS8C4Schema $packet.binding_digest 'tagged' 'vlite.s8-c4-binding/1'
        if ($packet.binding_digest.value -cne (Get-VLiteS8C4Digest 'vlite.s8-c4-binding/1' (Get-VLiteS8C4CanonicalBytes $Binding))) { throw 'binding-digest' }
        if ($packet.predicate -cne 'no-legitimate-unretained-reader/1' -or
            ($packet.ledger_records -isnot [int] -and $packet.ledger_records -isnot [long]) -or
            $packet.result -cnotin @('CANDIDATE', 'REFUSED', 'INCOMPLETE') -or $packet.scans -isnot [array] -or $packet.findings -isnot [array]) { throw 'common' }
        Assert-VLiteS8C4Schema $packet.ledger 'artifact'
        Assert-VLiteS8C4Fields $packet.bypass @('digest', 'nonempty')
        Assert-VLiteS8C4Schema $packet.bypass.digest 'tagged' 'vlite.s8-c4-bypass/1'
        if ($packet.bypass.nonempty -isnot [bool]) { throw 'bypass' }
        foreach ($field in @('observed_from', 'observed_to')) {
            $time = [DateTime]::MinValue
            if (-not [DateTime]::TryParseExact($packet[$field], "yyyy-MM-ddTHH:mm:ssZ", [Globalization.CultureInfo]::InvariantCulture,
                [Globalization.DateTimeStyles]::None, [ref]$time)) { throw 'time' }
        }
        if ([string]::CompareOrdinal($packet.observed_from, $packet.observed_to) -gt 0) { throw 'time' }
        $previous = ''
        foreach ($scan in $packet.scans) {
            Assert-VLiteS8C4Fields $scan @('kind', 'request_sha256', 'pages', 'status')
            Assert-VLiteS8C4Strings $scan @('kind', 'request_sha256', 'status')
            if ([string]::CompareOrdinal($scan.kind, $previous) -le 0 -or $scan.request_sha256 -cnotmatch '\A[0-9a-f]{64}\z' -or
                $scan.status -cnotin @('complete', 'incomplete') -or $scan.pages -isnot [array]) { throw 'scan' }
            $previous = $scan.kind
            foreach ($page in $scan.pages) { Assert-VLiteS8C4Schema $page 'page' }
            if (-not (Test-VLiteS8C4PageChain $scan)) { throw 'chain' }
        }
        Assert-VLiteS8C4Matrix $packet.scans $Binding
        $kinds = @($packet.scans | ForEach-Object { $_.kind })
        $pending = @('c4_ledger_unsettled', 'c4_scan_incomplete', 'c4_role_unknown')
        $refuse = @('c4_unledgered_assignment', 'c4_unledgered_eligibility', 'c4_grant_mismatch', 'c4_reader_configuration', 'c4_w1_present',
            'c4_protocol_identity_extra_grant', 'c4_protocol_identity_federated', 'c4_identity_attachment', 'c4_gw_archive_grant',
            'c4_template_drift', 'c4_image_drift', 'c4_unadmitted_workload', 'c4_storage_posture', 'c4_evidence_writer', 'c4_binding_mismatch')
        $previous = ''; $derived = 'CANDIDATE'
        foreach ($finding in $packet.findings) {
            Assert-VLiteS8C4Fields $finding @('code', 'disposition', 'subject')
            Assert-VLiteS8C4Strings $finding @('code', 'disposition', 'subject')
            $key = "$($finding.code)|$($finding.subject)"
            if ([string]::CompareOrdinal($key, $previous) -le 0 -or
                ($finding.code -cnotin $pending -and $finding.code -cnotin $refuse) -or
                ($finding.code -cin $pending -and $finding.disposition -cne 'pending') -or
                ($finding.code -cin $refuse -and $finding.disposition -cne 'refuse') -or
                ($finding.subject -cnotmatch '\A/[A-Za-z0-9./_-]+\z' -and $finding.subject -cnotmatch $script:VLiteS8GuidPattern -and $finding.subject -cnotin $kinds)) { throw 'finding' }
            $previous = $key
            if ($finding.disposition -ceq 'refuse') { $derived = 'REFUSED' } elseif ($derived -ceq 'CANDIDATE') { $derived = 'INCOMPLETE' }
        }
        foreach ($scan in $packet.scans) {
            # Amendment 1(c): every incomplete scan, static or dynamic, is Pending in the packet's own findings.
            if ($scan.status -ceq 'incomplete' -and @($packet.findings | Where-Object { $_.code -ceq 'c4_scan_incomplete' -and $_.subject -ceq $scan.kind }).Count -ne 1) { throw 'pending' }
        }
        if ($derived -cne $packet.result) { throw 'result' }
        return $packet
    } catch { throw 's8_c4_refused: packet-schema' }
}

function Save-VLiteS8C4Evidence($Evidence, [string]$Directory) {
    $full = [IO.Path]::GetFullPath($Directory)
    $checkout = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\..\..')).TrimEnd('\', '/')
    if (Test-VLiteS8C4Below ($full.Replace('\', '/')) ($checkout.Replace('\', '/'))) { throw 's8_c4_refused: external-directory' }
    $ancestor = $full
    while (-not [IO.Directory]::Exists($ancestor)) {
        $ancestor = [IO.Path]::GetDirectoryName($ancestor)
        if ([string]::IsNullOrEmpty($ancestor)) { throw 's8_c4_refused: external-directory' }
    }
    try { $null = Assert-VLiteS8NoLink $ancestor } catch { throw 's8_c4_refused: external-directory' }
    $null = [IO.Directory]::CreateDirectory($full)
    $objects = Join-Path $full 'objects'
    $null = [IO.Directory]::CreateDirectory($objects)
    try { $null = Assert-VLiteS8NoLink $objects } catch { throw 's8_c4_refused: external-directory' }
    $files = @{ 'packet.json' = $Evidence.Bytes; 'bypass.json' = [Text.Encoding]::UTF8.GetBytes((ConvertTo-VLiteS8C4Canonical @($Evidence.Bypass))) }
    foreach ($key in $Evidence.Artifacts.Keys) {
        if ($key -cnotmatch '\A[0-9a-f]{64}\z' -or (Get-VLiteS8Sha256 $Evidence.Artifacts[$key]) -cne $key) { throw 's8_c4_refused: artifact-hash' }
        $files[(Join-Path 'objects' $key)] = $Evidence.Artifacts[$key]
    }
    foreach ($name in (Get-VLiteS8C4SortedStrings @($files.Keys))) {
        $path = Join-Path $full $name
        $stream = [IO.FileStream]::new($path, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write, [IO.FileShare]::None)
        try { $stream.Write($files[$name], 0, $files[$name].Length); $stream.Flush($true) } finally { $stream.Dispose() }
        if ((Get-VLiteS8Sha256 ([IO.File]::ReadAllBytes($path))) -cne (Get-VLiteS8Sha256 $files[$name])) { throw 's8_c4_refused: artifact-readback' }
    }
}

function Format-VLiteS8C4Summary($Evidence) {
    $packet = ConvertFrom-VLiteS8C4Packet $Evidence.Bytes $Evidence.Binding
    $lines = @("C4 $($packet.result)", "raw_sha256=$($Evidence.Sha256)", "digest=$($Evidence.Digest.value)",
        "binding_digest=$($packet.binding_digest.value)", "bypass_digest=$($packet.bypass.digest.value)", "bypass_nonempty=$($packet.bypass.nonempty.ToString().ToLowerInvariant())")
    foreach ($finding in $packet.findings) {
        $line = $finding.code
        foreach ($id in $Evidence.RunResourceIds) {
            if (Test-VLiteS8C4Below $finding.subject $id) { $line += " $($finding.subject)"; break }
        }
        $lines += $line
    }
    return ($lines -join "`n")
}
