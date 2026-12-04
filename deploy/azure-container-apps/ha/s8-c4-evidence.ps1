#Requires -Version 5.1
. (Join-Path $PSScriptRoot 'qualify-disposable-writer.ps1')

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

function New-VLiteS8C4Artifact([byte[]]$Bytes, [string]$MediaType, $Artifacts) {
    if ($MediaType -cnotin @('application/json', 'application/x-ndjson', 'text/plain')) { throw 's8_c4_refused: artifact-type' }
    $hash = Get-VLiteS8Sha256 $Bytes
    $Artifacts[$hash] = $Bytes.Clone()
    return @{ name = "objects/$hash"; raw_sha256 = $hash; byte_length = [long]$Bytes.Length; media_type = $MediaType }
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
    if ($Kind -cin @('container-assignments', 'eligibility')) { $path += '&%24filter=' + [Uri]::EscapeDataString('atScope()') }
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

function Read-VLiteS8C4Scan($Context, [string]$Kind, [string]$Path, [switch]$List) {
    $scan = @{ kind = $Kind; request_sha256 = ''; pages = @(); status = 'incomplete' }
    $capture = @{ Pages = [Collections.Generic.List[object]]::new(); First = ''; Seen = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal) }
    $source = $Context.State
    $artifacts = $Context.artifacts
    $initial = $Path
    $maxBytes = $script:VLiteS8ArmMaxBytes
    $recording = New-VLiteS8C4State {
        param($Method, $Path, $Body, $Headers)
        Assert-VLiteS8C4Continuation $Path $initial $capture.Seen
        $request = [Text.Encoding]::UTF8.GetBytes((ConvertTo-VLiteS8C4Canonical @{ method = $Method; path = $Path }))
        $requestRef = New-VLiteS8C4Artifact $request 'application/json' $artifacts
        if ($capture.First -ceq '') { $capture.First = $requestRef.raw_sha256 }
        $response = Invoke-VLiteS8Arm $source $Method $Path $Body $Headers
        if ($response.Body -is [string]) {
            $bytes = [Text.Encoding]::UTF8.GetBytes($response.Body)
            if ($bytes.Length -gt $maxBytes) { throw 's8_c4_refused: response-limit' }
            $capture.Pages.Add((New-VLiteS8C4Artifact $bytes 'application/json' $artifacts))
        }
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
                try { $type = Get-VLiteS8ArmType $item.id } catch { throw 's8_c4_refused: scan-shape' }
                $wanted = 'Microsoft.App/containerApps'
                if ($Kind -ceq 'jobs') { $wanted = 'Microsoft.App/jobs' }
                if ($type -cne $wanted) { throw 's8_c4_refused: scan-shape' }
            }
            if ($Kind -ceq 'resources' -and $item.id -imatch '/providers/Microsoft\.ManagedIdentity/userAssignedIdentities/[^/]+$') {
                try { $null = Get-VLiteS8ArmType $item.id } catch { throw 's8_c4_refused: scan-shape' }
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
        $scan.request_sha256 = (New-VLiteS8C4Artifact ([Text.Encoding]::UTF8.GetBytes((ConvertTo-VLiteS8C4Canonical @{ method = 'GET'; path = $Path }))) 'application/json' $artifacts).raw_sha256
    }
    $scan.pages = $capture.Pages.ToArray()
    $Context.scans.Add($scan)
    $Context.data[$Kind] = $items
    return ,$items
}

function Invoke-VLiteS8C4Collect($State, $Expected) {
    Assert-VLiteS8C4Expected $Expected
    $context = @{ State = (New-VLiteS8C4State $State.Send); artifacts = @{}; scans = [Collections.Generic.List[object]]::new()
        data = @{}; observed_from = [DateTime]::UtcNow.ToString("yyyy-MM-ddTHH:mm:ssZ") }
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
    $identityIds = @($Expected.identities.Values) + @($context.data.resources | Where-Object { $_.id -imatch '/providers/Microsoft\.ManagedIdentity/userAssignedIdentities/[^/]+$' } | ForEach-Object { $_.id })
    foreach ($id in (Get-VLiteS8C4SortedStrings $identityIds -Unique)) {
        $key = $id.ToLowerInvariant()
        $context.data["principal-assignments:$key"] = @()
        $identity = Read-VLiteS8C4Scan $context "identity:$key" (Get-VLiteS8C4Path 'identity' $id)
        $null = Read-VLiteS8C4Scan $context "federation:$key" (Get-VLiteS8C4Path 'federation' $id) -List
        if ($id -iin @($Expected.identities.Values) -and $identity.Count -eq 1) {
            try { $path = Get-VLiteS8PrincipalAssignmentsPath $identity[0].properties.principalId } catch { $context.scans.Add(@{ kind = "principal-assignments:$key"; request_sha256 = ('0' * 64); pages = @(); status = 'incomplete' }); continue }
            $null = Read-VLiteS8C4Scan $context "principal-assignments:$key" $path -List
        }
    }
    foreach ($kind in @('apps', 'jobs')) {
        $workloads = Read-VLiteS8C4Scan $context $kind (Get-VLiteS8C4Path $kind $Expected.resourceGroupId) -List
        $child = 'revisions'
        if ($kind -ceq 'jobs') { $child = 'executions' }
        foreach ($id in (Get-VLiteS8C4SortedStrings @($workloads | ForEach-Object { $_.id }))) {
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
    $context.observed_to = [DateTime]::UtcNow.ToString("yyyy-MM-ddTHH:mm:ssZ")
    return $context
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
                $entry.env = Get-VLiteS8C4SortedStrings @($container.env | ForEach-Object { $_.name })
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
    $principals = @{ run = $Expected.runActorObjectId }
    foreach ($role in @('w0', 'gw', 'drv')) {
        $identity = @($data["identity:$($Expected.identities[$role].ToLowerInvariant())"])
        if ($identity.Count -eq 1) { $principals[$role] = $identity[0].properties.principalId }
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
        if ($p.principalId -ieq $principals.gw -and ((Test-VLiteS8C4Below $p.scope $Expected.archiveContainerId) -or
            (Test-VLiteS8C4Below $Expected.archiveContainerId $p.scope) -or $p.scope -ceq '/' -or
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
        $actual = @($data["principal-assignments:$id"])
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
            if ($grantId -inotIn @($actual | ForEach-Object { $_.id }) -and (Test-VLiteS8C4Complete $Observations "principal-assignments:$id")) {
                Add-VLiteS8C4Finding $findings 'c4_grant_mismatch' 'refuse' $grantId
            }
        }
        if (@($data["federation:$id"]).Count -gt 0) { Add-VLiteS8C4Finding $findings 'c4_protocol_identity_federated' 'refuse' $id }
    }
    $admitted = @($Expected.apps.Values) + @($Expected.jobs)
    foreach ($resource in $data.resources) {
        if ($resource.id -imatch '/providers/Microsoft\.App/(?:containerApps|jobs)/[^/]+$' -and
            $resource.id -inotIn $admitted -and $resource.id -inotIn $Expected.originals) {
            Add-VLiteS8C4Finding $findings 'c4_unadmitted_workload' 'refuse' $resource.id
        }
    }
    foreach ($workload in @($data.apps) + @($data.jobs)) {
        $id = $workload.id
        if ($id -inotIn $admitted -and $id -inotIn $Expected.originals) { Add-VLiteS8C4Finding $findings 'c4_unadmitted_workload' 'refuse' $id }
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
    foreach ($id in $admitted) {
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
                if ($container.Contains('image') -and $container.image -cne $image) { Add-VLiteS8C4Finding $findings 'c4_image_drift' 'refuse' $item.id }
            }
            $parent = $item.id
            if ($key -match '^(revisions|executions):(.+)$') { $parent = $Matches[2] }
            if ($parent -iin $admitted) {
                try {
                    $projection = Get-VLiteS8C4Projection $template -Execution:($key -clike 'executions:*')
                    if (-not (Test-VLiteS8C4Projection $projection $Expected.templates[$parent])) { Add-VLiteS8C4Finding $findings 'c4_template_drift' 'refuse' $item.id }
                } catch { Add-VLiteS8C4Finding $findings 'c4_template_drift' 'refuse' $item.id }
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
        if ($scan.status -ceq 'complete') { continue }
        if ($scan.kind -clike 'role-definition:*') {
            $roleId = $scan.kind.Substring('role-definition:'.Length)
            $needed = @($assignments.Values | Where-Object { $_.properties.roleDefinitionId -ieq $roleId -and (Test-VLiteS8C4Below $_.properties.scope $rg) })
            if ($needed.Count -eq 0) { continue }
        }
        Add-VLiteS8C4Finding $findings 'c4_scan_incomplete' 'pending' $scan.kind
    }
    $deduplicated = @{}
    foreach ($finding in $findings) { $deduplicated["$($finding.code)|$($finding.subject)|$($finding.disposition)"] = $finding }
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
    if ($Expected.archiveContainerId -cnotin $Expected.containerIds -or $Expected.evidenceContainerId -cnotin $Expected.containerIds) { throw 's8_c4_refused: expected' }
}

function New-VLiteS8C4Binding($Expected, $Observations) {
    $principals = @{ run = @{ directory_id = $Expected.directoryId; object_id = $Expected.runActorObjectId } }
    foreach ($role in @('drv', 'gw', 'w0')) {
        $id = $Expected.identities[$role]
        $identity = @($Observations.data["identity:$($id.ToLowerInvariant())"])
        if ($identity.Count -ne 1 -or $identity[0].properties.tenantId -cne $Expected.directoryId -or
            $identity[0].properties.principalId -cnotmatch $script:VLiteS8GuidPattern -or
            $identity[0].properties.clientId -cnotmatch $script:VLiteS8GuidPattern) { throw 's8_c4_refused: binding-identity' }
        $principals[$role] = @{ principal = @{ directory_id = $Expected.directoryId; object_id = $identity[0].properties.principalId }
            client_id = $identity[0].properties.clientId; resource_id = $id.ToLowerInvariant() }
    }
    return @{ domain = 's8-campaign'; resource_group_id = $Expected.resourceGroupId.ToLowerInvariant()
        subscription_id = $Expected.subscriptionId; directory_id = $Expected.directoryId; run_id = $Expected.runId
        account_id = $Expected.accountId.ToLowerInvariant(); archive_container_id = $Expected.archiveContainerId.ToLowerInvariant()
        evidence_container_id = $Expected.evidenceContainerId.ToLowerInvariant(); image_digest = $Expected.imageDigest
        binary_sha256 = $Expected.binarySha256; candidate_commit = $Expected.candidateCommit; harness_commit = $Expected.harnessCommit
        principals = $principals }
}

function New-VLiteS8C4PacketResult($Packet, $Observations, $Evaluation, $Expected) {
    $bytes = [Text.Encoding]::UTF8.GetBytes((ConvertTo-VLiteS8C4Canonical $Packet))
    $null = ConvertFrom-VLiteS8C4Packet $bytes
    return @{ Bytes = $bytes; Sha256 = (Get-VLiteS8Sha256 $bytes); Digest = (Get-VLiteS8C4Digest $Packet.schema $bytes)
        Artifacts = $Observations.artifacts; Bypass = $Evaluation.bypass
        RunResourceIds = @($Expected.accountId) + @($Expected.containerIds) + @($Expected.identities.Values) + @($Expected.apps.Values) +
            @($Expected.jobs) + @($Expected.grants | ForEach-Object { $_.id }) }
}

function New-VLiteS8C4Foundation($State, $Expected, $LedgerRecords, [byte[]]$LedgerBytes, $PolicyApproval) {
    $observations = Invoke-VLiteS8C4Collect $State $Expected
    $evaluation = Test-VLiteS8C4 $observations $Expected $LedgerRecords
    $binding = New-VLiteS8C4Binding $Expected $observations
    $packet = New-VLiteS8C4PacketCommon $observations $evaluation $LedgerRecords $LedgerBytes
    $packet.schema = 'vlite.s8-c4-foundation/1'
    $packet.binding = $binding
    $packet.binding_digest = Get-VLiteS8C4Digest 'vlite.s8-c4-binding/1' ([Text.Encoding]::UTF8.GetBytes((ConvertTo-VLiteS8C4Canonical $binding)))
    $packet.producer_policy_approval = $PolicyApproval
    return (New-VLiteS8C4PacketResult $packet $observations $evaluation $Expected)
}

function New-VLiteS8C4PacketCommon($Observations, $Evaluation, $LedgerRecords, [byte[]]$LedgerBytes) {
    $scans = @{}
    foreach ($scan in $Observations.scans) {
        $scans[$scan.kind] = @{ kind = $scan.kind; request_sha256 = $scan.request_sha256; pages = $scan.pages; status = $scan.status }
    }
    return @{ predicate = 'no-legitimate-unretained-reader/1'
        ledger = (New-VLiteS8C4Artifact $LedgerBytes 'application/x-ndjson' $Observations.artifacts)
        ledger_records = [long]@($LedgerRecords).Count
        scans = @(foreach ($key in (Get-VLiteS8C4SortedStrings @($scans.Keys))) { $scans[$key] })
        bypass = @{ digest = (Get-VLiteS8C4Digest 'vlite.s8-c4-bypass/1' ([Text.Encoding]::UTF8.GetBytes((ConvertTo-VLiteS8C4Canonical @($Evaluation.bypass)))))
            nonempty = (@($Evaluation.bypass).Count -gt 0) }
        observed_from = $Observations.observed_from; observed_to = $Observations.observed_to
        result = $Evaluation.result; findings = $Evaluation.findings }
}

function New-VLiteS8C4Live($State, $Expected, $LedgerRecords, [byte[]]$LedgerBytes, $Foundation, $Stage) {
    $foundationPacket = ConvertFrom-VLiteS8C4Packet $Foundation.Bytes
    if ($foundationPacket.schema -cne 'vlite.s8-c4-foundation/1') { throw 's8_c4_refused: foundation' }
    Assert-VLiteS8C4Schema $Stage 'stage'
    $original = $Foundation.Artifacts[$foundationPacket.ledger.raw_sha256]
    if ($original -isnot [byte[]] -or (Get-VLiteS8Sha256 $original) -cne $foundationPacket.ledger.raw_sha256 -or $LedgerBytes.Length -lt $original.Length) {
        throw 's8_c4_refused: c4_ledger_rewritten'
    }
    for ($i = 0; $i -lt $original.Length; $i++) {
        if ($LedgerBytes[$i] -ne $original[$i]) { throw 's8_c4_refused: c4_ledger_rewritten' }
    }
    if (@($LedgerRecords).Count -lt $foundationPacket.ledger_records) { throw 's8_c4_refused: c4_ledger_rewritten' }
    $observations = Invoke-VLiteS8C4Collect $State $Expected
    $binding = New-VLiteS8C4Binding $Expected $observations
    $bindingDigest = Get-VLiteS8C4Digest 'vlite.s8-c4-binding/1' ([Text.Encoding]::UTF8.GetBytes((ConvertTo-VLiteS8C4Canonical $binding)))
    if ($bindingDigest -cne $foundationPacket.binding_digest) { throw 's8_c4_refused: c4_binding_mismatch' }
    $evaluation = Test-VLiteS8C4 $observations $Expected $LedgerRecords
    $packet = New-VLiteS8C4PacketCommon $observations $evaluation $LedgerRecords $LedgerBytes
    $packet.schema = 'vlite.s8-c4-live/1'
    $packet.foundation = New-VLiteS8C4Artifact $Foundation.Bytes 'application/json' $observations.artifacts
    $packet.foundation_digest = Get-VLiteS8C4Digest 'vlite.s8-c4-foundation/1' $Foundation.Bytes
    $packet.binding_digest = $bindingDigest
    $random = New-Object byte[] 16
    $rng = [Security.Cryptography.RandomNumberGenerator]::Create()
    try { $rng.GetBytes($random) } finally { $rng.Dispose() }
    $packet.invocation_id = ([BitConverter]::ToString($random)).Replace('-', '').ToLowerInvariant()
    $packet.stage = $Stage
    return (New-VLiteS8C4PacketResult $packet $observations $evaluation $Expected)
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

function Assert-VLiteS8C4Schema($Value, [string]$Type) {
    $hash = '\A[0-9a-f]{64}\z'
    switch -CaseSensitive ($Type) {
        'artifact' {
            Assert-VLiteS8C4Fields $Value @('name', 'raw_sha256', 'byte_length', 'media_type')
            Assert-VLiteS8C4Strings $Value @('name', 'raw_sha256', 'media_type')
            if ($Value.raw_sha256 -cnotmatch $hash -or $Value.name -cne "objects/$($Value.raw_sha256)" -or
                ($Value.byte_length -isnot [int] -and $Value.byte_length -isnot [long]) -or $Value.byte_length -lt 0 -or
                $Value.media_type -cnotin @('application/json', 'application/x-ndjson', 'text/plain')) { throw 's8_c4_refused: packet-schema' }
        }
        'principal' {
            Assert-VLiteS8C4Fields $Value @('directory_id', 'object_id')
            Assert-VLiteS8C4Strings $Value @('directory_id', 'object_id')
            if ($Value.directory_id -cnotmatch $script:VLiteS8GuidPattern -or $Value.object_id -cnotmatch $script:VLiteS8GuidPattern) { throw 's8_c4_refused: packet-schema' }
        }
        'workload-principal' {
            Assert-VLiteS8C4Fields $Value @('principal', 'client_id', 'resource_id')
            Assert-VLiteS8C4Strings $Value @('client_id', 'resource_id')
            Assert-VLiteS8C4Schema $Value.principal 'principal'
            if ($Value.client_id -cnotmatch $script:VLiteS8GuidPattern -or $Value.resource_id -cnotmatch '^/subscriptions/[a-z0-9./_-]+$') { throw 's8_c4_refused: packet-schema' }
        }
        'binding' {
            Assert-VLiteS8C4Fields $Value @('domain', 'resource_group_id', 'subscription_id', 'directory_id', 'run_id', 'account_id',
                'archive_container_id', 'evidence_container_id', 'image_digest', 'binary_sha256', 'candidate_commit', 'harness_commit', 'principals')
            Assert-VLiteS8C4Strings $Value @($Value.Keys | Where-Object { $_ -cne 'principals' })
            if ($Value.domain -cne 's8-campaign' -or $Value.resource_group_id -cne $script:VLiteS8Root.ToLowerInvariant() -or
                $Value.subscription_id -cne $script:VLiteS8Subscription -or $Value.directory_id -cnotmatch $script:VLiteS8GuidPattern -or
                $Value.run_id -cnotmatch '\A[0-9a-f]{12}\z' -or $Value.binary_sha256 -cnotmatch $hash -or
                $Value.image_digest -cnotmatch '\Asha256:[0-9a-f]{64}\z' -or $Value.candidate_commit -cnotmatch '\A[0-9a-f]{40}\z' -or
                $Value.harness_commit -cnotmatch '\A[0-9a-f]{40}\z') { throw 's8_c4_refused: packet-schema' }
            foreach ($field in @('account_id', 'archive_container_id', 'evidence_container_id')) {
                if ($Value[$field] -cnotmatch '^/subscriptions/[a-z0-9./_-]+$' -or -not (Test-VLiteS8C4Below $Value[$field] $Value.resource_group_id)) { throw 's8_c4_refused: packet-schema' }
            }
            Assert-VLiteS8C4Fields $Value.principals @('drv', 'gw', 'run', 'w0')
            Assert-VLiteS8C4Schema $Value.principals.run 'principal'
            foreach ($role in @('drv', 'gw', 'w0')) { Assert-VLiteS8C4Schema $Value.principals[$role] 'workload-principal' }
        }
        'stage' {
            try {
                Assert-VLiteS8C4Strings $Value @('kind')
                if ($Value.kind -ceq 'seed-preflight') {
                    Assert-VLiteS8C4Fields $Value @('kind', 'seed_intent', 'seed_receipt')
                    Assert-VLiteS8C4Schema $Value.seed_intent 'artifact'; Assert-VLiteS8C4Schema $Value.seed_receipt 'artifact'
                } elseif ($Value.kind -ceq 'suffix-live') {
                    Assert-VLiteS8C4Fields $Value @('kind', 'operation_id', 'attempt_id', 'fence', 'reservation')
                    Assert-VLiteS8C4Strings $Value @('operation_id', 'attempt_id')
                    if (($Value.fence -isnot [int] -and $Value.fence -isnot [long]) -or $Value.fence -le 0 -or $Value.fence -gt [long]9007199254740991 -or
                        $Value.operation_id -cnotmatch '\A[A-Za-z0-9._-]{1,128}\z' -or $Value.attempt_id -cnotmatch '\A[A-Za-z0-9._-]{1,128}\z') { throw 's8_c4_refused: stage' }
                    Assert-VLiteS8C4Schema $Value.reservation 'artifact'
                } else { throw 's8_c4_refused: stage' }
            } catch { throw 's8_c4_refused: stage' }
        }
        default { throw 's8_c4_refused: packet-schema' }
    }
}

function ConvertFrom-VLiteS8C4Packet([byte[]]$Bytes) {
    try {
        if ($Bytes.Length -gt 1MB) { throw 's8_c4_refused: packet-schema' }
        $text = [Text.UTF8Encoding]::new($false, $true).GetString($Bytes)
        $packet = ConvertFrom-VLiteS8Json $text
        if ((ConvertTo-VLiteS8C4Canonical $packet) -cne $text) { throw 's8_c4_refused: packet-schema' }
        Assert-VLiteS8C4Strings $packet @('schema', 'predicate', 'binding_digest', 'observed_from', 'observed_to', 'result')
        $common = @('schema', 'predicate', 'binding_digest', 'ledger', 'ledger_records', 'scans', 'bypass', 'observed_from', 'observed_to', 'result', 'findings')
        if ($packet.schema -ceq 'vlite.s8-c4-foundation/1') {
            Assert-VLiteS8C4Fields $packet ($common + @('binding', 'producer_policy_approval'))
            Assert-VLiteS8C4Schema $packet.binding 'binding'
            Assert-VLiteS8C4Schema $packet.producer_policy_approval 'artifact'
            if ($packet.binding_digest -cne (Get-VLiteS8C4Digest 'vlite.s8-c4-binding/1' ([Text.Encoding]::UTF8.GetBytes((ConvertTo-VLiteS8C4Canonical $packet.binding))))) { throw 's8_c4_refused: packet-schema' }
        } elseif ($packet.schema -ceq 'vlite.s8-c4-live/1') {
            Assert-VLiteS8C4Fields $packet ($common + @('foundation', 'foundation_digest', 'invocation_id', 'stage'))
            Assert-VLiteS8C4Strings $packet @('foundation_digest', 'invocation_id')
            Assert-VLiteS8C4Schema $packet.foundation 'artifact'; Assert-VLiteS8C4Schema $packet.stage 'stage'
            if ($packet.foundation_digest -cnotmatch '\A[0-9a-f]{64}\z' -or $packet.invocation_id -cnotmatch '\A[0-9a-f]{32}\z') { throw 's8_c4_refused: packet-schema' }
        } else { throw 's8_c4_refused: packet-schema' }
        if ($packet.predicate -cne 'no-legitimate-unretained-reader/1' -or $packet.binding_digest -cnotmatch '\A[0-9a-f]{64}\z' -or
            ($packet.ledger_records -isnot [int] -and $packet.ledger_records -isnot [long]) -or
            $packet.result -cnotin @('CANDIDATE', 'REFUSED', 'INCOMPLETE') -or $packet.scans -isnot [array] -or $packet.findings -isnot [array]) { throw 's8_c4_refused: packet-schema' }
        Assert-VLiteS8C4Schema $packet.ledger 'artifact'
        Assert-VLiteS8C4Fields $packet.bypass @('digest', 'nonempty')
        Assert-VLiteS8C4Strings $packet.bypass @('digest')
        if ($packet.bypass.digest -cnotmatch '\A[0-9a-f]{64}\z' -or $packet.bypass.nonempty -isnot [bool]) { throw 's8_c4_refused: packet-schema' }
        foreach ($field in @('observed_from', 'observed_to')) {
            $time = [DateTime]::MinValue
            if (-not [DateTime]::TryParseExact($packet[$field], "yyyy-MM-ddTHH:mm:ssZ", [Globalization.CultureInfo]::InvariantCulture,
                [Globalization.DateTimeStyles]::None, [ref]$time)) { throw 's8_c4_refused: packet-schema' }
        }
        if ([string]::CompareOrdinal($packet.observed_from, $packet.observed_to) -gt 0) { throw 's8_c4_refused: packet-schema' }
        $previous = ''
        foreach ($scan in $packet.scans) {
            Assert-VLiteS8C4Fields $scan @('kind', 'request_sha256', 'pages', 'status')
            Assert-VLiteS8C4Strings $scan @('kind', 'request_sha256', 'status')
            if ($scan.kind -cnotmatch '\A(?:resources|account|containers|rg-assignments|eligibility|local-users|apps|jobs|(?:container|container-assignments|identity|federation|principal-assignments|revisions|executions|role-definition):/subscriptions/[a-z0-9./_-]+)\z' -or
                [string]::CompareOrdinal($scan.kind, $previous) -le 0 -or $scan.request_sha256 -cnotmatch '\A[0-9a-f]{64}\z' -or
                $scan.status -cnotin @('complete', 'incomplete') -or $scan.pages -isnot [array] -or $scan.pages.Count -gt 50) { throw 's8_c4_refused: packet-schema' }
            $previous = $scan.kind
            foreach ($page in $scan.pages) { Assert-VLiteS8C4Schema $page 'artifact' }
        }
        $pending = @('c4_ledger_unsettled', 'c4_scan_incomplete', 'c4_role_unknown')
        $refuse = @('c4_unledgered_assignment', 'c4_unledgered_eligibility', 'c4_grant_mismatch', 'c4_reader_configuration', 'c4_w1_present',
            'c4_protocol_identity_extra_grant', 'c4_protocol_identity_federated', 'c4_identity_attachment', 'c4_gw_archive_grant',
            'c4_template_drift', 'c4_image_drift', 'c4_unadmitted_workload', 'c4_storage_posture', 'c4_evidence_writer')
        $previous = ''; $derived = 'CANDIDATE'
        foreach ($finding in $packet.findings) {
            Assert-VLiteS8C4Fields $finding @('code', 'disposition', 'subject')
            Assert-VLiteS8C4Strings $finding @('code', 'disposition', 'subject')
            $key = "$($finding.code)|$($finding.subject)"
            if ([string]::CompareOrdinal($key, $previous) -le 0 -or
                ($finding.code -cnotin $pending -and $finding.code -cnotin $refuse) -or
                ($finding.code -cin $pending -and $finding.disposition -cne 'pending') -or
                ($finding.code -cin $refuse -and $finding.disposition -cne 'refuse') -or $finding.subject -isnot [string] -or
                ($finding.subject -cnotmatch '\A/[A-Za-z0-9./_-]+\z' -and $finding.subject -cnotmatch $script:VLiteS8GuidPattern -and
                    $finding.subject -cnotmatch '\A(?:resources|account|containers|rg-assignments|eligibility|local-users|apps|jobs|(?:container|container-assignments|identity|federation|principal-assignments|revisions|executions|role-definition):/subscriptions/[a-z0-9./_-]+)\z')) {
                throw 's8_c4_refused: packet-schema'
            }
            $previous = $key
            if ($finding.disposition -ceq 'refuse') { $derived = 'REFUSED' } elseif ($derived -ceq 'CANDIDATE') { $derived = 'INCOMPLETE' }
        }
        if ($derived -cne $packet.result) { throw 's8_c4_refused: packet-schema' }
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
    $packet = ConvertFrom-VLiteS8C4Packet $Evidence.Bytes
    $lines = @("C4 $($packet.result)", "raw_sha256=$($Evidence.Sha256)", "digest=$($Evidence.Digest)",
        "binding_digest=$($packet.binding_digest)", "bypass_digest=$($packet.bypass.digest)", "bypass_nonempty=$($packet.bypass.nonempty.ToString().ToLowerInvariant())")
    foreach ($finding in $packet.findings) {
        $line = $finding.code
        foreach ($id in $Evidence.RunResourceIds) {
            if (Test-VLiteS8C4Below $finding.subject $id) { $line += " $($finding.subject)"; break }
        }
        $lines += $line
    }
    return ($lines -join "`n")
}
