#Requires -Version 5.1
<#
DD-009 S8 secret injection (coordinator decisions 21 D3 and 25, with the 2026-12-02 D3 rulings).

Each app and the driver job get native ACA secrets, projected as files under /run/vlite and named
as templates.ps1 names them at generation 1. The set per role is closed: any other name refuses,
and no role gets an admin credential (README "Private material").
- W-AUTH (coordinator ruling, amending decision 25's closed sets): vlite-server starts only with exactly
  one admin token source, and --gateway-trust-file refuses --insecure-local, so w0, like templates.ps1's
  writer, also gets backend-token-g1: an inert startup token that --token-file reads from its own Secret
  volume, vlite-token, at /run/vlite-token/backend.token, outside the /ready witness's closed /run/vlite set.
  Under --gateway-trust-file a bearer token grants nothing. Its value is 32 bytes from a CSPRNG as 64
  lowercase hexadecimal characters, drawn once per run into this process's material, and like the seed it
  never reaches the ledger, evidence, output or a command line. gw and drv get no token.
- gw-seed-g1 and verify-g1 come from one run of the real `vlite-server gateway-keygen`
  (gateway_mode.rs:1319-1367). The tool is pinned by path and SHA-256 and declared built from
  candidateSha. Keygen runs in a fresh private directory outside the evidence and repository
  trees, ACL'd to the current user (0700 elsewhere). Both files are read into memory, then the
  files and the directory are deleted. A keygen or deletion failure refuses the run, and nothing
  is retried.
- The seed exists only in this process's memory and in the gw PUT body. It never reaches the
  ledger, evidence, output or a command line, and nothing derived from it is recorded.
- verify-g1 is the public bundle. Every app gets the same bytes, and evidence records its
  SHA-256 with the names, count, generator, kid and generation.
- The configuration documents come from hashed input records: documents.*, plus
  configurations.budget as the archive policy. The two targets name the run account and
  containers, and the harness adds each app's own identity client_id at injection.
- Decision 35(h) ruling 3 (coordinator, 2026-12-04): drv also projects archive-policy-g1, because
  its seed step's `authority seed-publish` requires --archive-policy-file. drv's and w0's
  archive-policy-g1 are each the one configurations.budget record, with that role's own client_id
  injected into its target at injection, exactly as the targets get it. Apart from target.client_id,
  the two values are byte-identical. The policy is schema-checked (Assert-VLiteS8ArchivePolicy):
  backup_policy.rs Policy's fields only, so no credential field, on documents.archive-target's own
  target, enabled and archiving, as seed-publish admits it.
- Decision 41 ruling 1: drv also projects evidence-target-g1 (/run/vlite/evidence-target.json), the
  run's evidence container under the evidence prefix, which every drv step after the checkpoint
  reads its request from (--evidence-target-file). The harness derives it, never from an input, in
  the other targets' non-secret shape (Assert-VLiteS8Target): the run account, s8-evidence, managed
  identity and the prefix, with drv's client_id added at injection. drv's grant on s8-evidence is a
  reader's, so no new grant.
- dd009-s8-readiness.md section 8: w0 also projects writer-image-capacity-g1
  (/run/vlite/writer-image-capacity.json), the measured capacity file its --writer-image-capacity-file
  names, as templates.ps1's disposable-v1 writer does. Its value exists only once phase 2 has run drv's
  probe and generated the file (s8-capacity.ps1), so it is not a document: phase 2 puts the file's exact
  text into this process's material before w0's create, and a value read without it refuses. It is not
  secret (the evidence keeps its bytes), but every file the writer reads comes through the one Secret
  volume.
#>

$script:VLiteS8SecretGeneration = 1
# Decision 25 ruling 1: exactly templates.ps1's generation-1 set per role (sorted ordinally).
# F2e ruling 1: the absent reader's set, and its reader.json projection, are dropped (decision 32).
# Decision 35(h): so is the deferred second writer's; CR-HA-R3 adds w1 back.
# Decision 35(h) ruling 3: drv's set is ruling 1's two targets plus archive-policy-g1, which its seed
# step's seed-publish requires (--archive-policy-file); its value is the one configurations.budget, with drv's own
# client_id injected into its target, as w0's is with w0's.
# Decision 41 ruling 1: drv's set grows by one to four, evidence-target-g1, which every drv step after the
# checkpoint reads (--evidence-target-file) to read its request: the run's evidence container, by managed identity.
# Section 8 (readiness): w0's set grows by one to six, writer-image-capacity-g1, its measured capacity file, as
# templates.ps1's generation-1 disposable writer projects it (D3 ruling 1 keeps the two sets equal).
# W-AUTH: w0's set grows by one to seven, backend-token-g1, its inert startup token, as templates.ps1's writer has it.
$script:VLiteS8SecretNames = @{
    w0 = @('archive-policy-g1', 'archive-target-g1', 'backend-token-g1', 'backend-trust-g1', 'control-target-g1', 'verify-g1',
        'writer-image-capacity-g1')
    gw = @('control-target-g1', 'gateway-config-g1', 'gw-seed-g1', 'verify-g1')
    drv = @('archive-policy-g1', 'archive-target-g1', 'control-target-g1', 'evidence-target-g1')
}
# templates.ps1 projection file names: backend.token under /run/vlite-token, every other file under /run/vlite.
$script:VLiteS8SecretFiles = @{ 'archive-policy-g1' = 'archive-policy.json'; 'archive-target-g1' = 'archive-target.json'
    'backend-token-g1' = 'backend.token'
    'backend-trust-g1' = 'trust.json'; 'control-target-g1' = 'control-target.json'; 'evidence-target-g1' = 'evidence-target.json'
    'gateway-config-g1' = 'gateway.json'; 'gw-seed-g1' = 'signing-key'; 'verify-g1' = 'public-keys.json'
    'writer-image-capacity-g1' = 'writer-image-capacity.json' }
# Section 8: w0's capacity value exists only after drv's probe; without it nothing reads w0's values.
$script:VLiteS8CapacityFileMissing = 'w0''s writer-image capacity file does not exist yet: phase 2 generates it from drv''s probe, and no writer is created before it (dd009-s8-readiness.md section 8, F2d ruling 3)'
$script:VLiteS8SecretMount = '/run/vlite'
# W-AUTH: the startup token's own Secret volume, its mount and the file w0's --token-file names.
$script:VLiteS8TokenSecret = 'backend-token-g1'
$script:VLiteS8TokenVolume = 'vlite-token'
$script:VLiteS8TokenMount = '/run/vlite-token'
$script:VLiteS8TokenFilePath = "$script:VLiteS8TokenMount/backend.token"
$script:VLiteS8TokenMissing = 'w0''s startup token is not this run''s: 64 lowercase hexadecimal characters drawn once per run into its in-memory material (W-AUTH)'
$script:VLiteS8DocumentNames = @('archive-target', 'backend-trust', 'control-target', 'gateway-config')
$script:VLiteS8SecretHarness = 'vlite-s8-secrets/1'
# control_state::valid_object_name without a slash (1-128 of [a-z0-9._-], not . or .., and none of the
# coordination protocols' own objects): the control object, which the binding step passes as --object.
$script:VLiteS8ObjectGrammar = '\A(?!(?:\.|\.\.|owner\.json|catalog\.json|authority\.json|auto-failover\.json|lifecycle-guard\.json)\z)[a-z0-9._-]{1,128}\z'
# backup_policy.rs Policy, ArchivePolicy and DisposableWriterPolicy, each with deny_unknown_fields
# (sorted ordinally; the qualify suite drift-guards them).
$script:VLiteS8PolicyFields = @{
    Policy = @('archive', 'disposable_writer', 'drill_every', 'enabled', 'interval_secs', 'keep_days', 'keep_sets', 'orphan_grace_hours',
        'retention_enabled', 'target')
    ArchivePolicy = @('enabled', 'interval_secs')
    DisposableWriterPolicy = @('max_unarchived_bytes', 'max_unarchived_commits')
}
# backup_policy.rs's interval for an absent field (default_interval, default_archive_interval) and the largest it admits
# (Policy::validate), each drift-guarded by the qualify suite. The capacity rows ruling reads an absent interval as its
# default (dd009-s8-readiness.md section 8).
$script:VLiteS8PolicySnapshotDefault = 3600
$script:VLiteS8PolicyCheckpointDefault = 300
$script:VLiteS8PolicySnapshotMaximum = 604800
$script:VLiteS8PolicyCheckpointMaximum = 86400

function Get-VLiteS8SortedKeys($Value) {
    # PSBase: a parsed object with a "keys" member would otherwise shadow the Keys property.
    $keys = [string[]]@($Value.PSBase.Keys)
    [Array]::Sort($keys, [StringComparer]::Ordinal)
    return ($keys -join ',')
}

function Test-VLiteS8BlobPrefix($Prefix) {
    # cloud_backup.rs target rules: 1-200 of a-z 0-9 . _ - /, ending in /, not starting with /,
    # with no // and no . or .. segment.
    if ($Prefix -isnot [string] -or $Prefix -cnotmatch '\A[a-z0-9._/-]{1,200}\z' -or -not $Prefix.EndsWith('/') -or
        $Prefix.StartsWith('/') -or $Prefix.Contains('//')) { return $false }
    foreach ($segment in $Prefix.Substring(0, $Prefix.Length - 1).Split('/')) {
        if ($segment -ceq '.' -or $segment -ceq '..') { return $false }
    }
    return $true
}

function Assert-VLiteS8ControlState($State, [string]$Label) {
    if ($State -isnot [Collections.IDictionary] -or (Get-VLiteS8SortedKeys $State) -cne 'object,target_file' -or
        $State.target_file -cne "$script:VLiteS8SecretMount/control-target.json" -or
        $State.object -isnot [string] -or $State.object -cnotmatch $script:VLiteS8ObjectGrammar) {
        throw "$Label control_state must be the projected control target and one object name"
    }
}

function Assert-VLiteS8Target($Target, [string]$Label, [string]$Account, [string]$Container, [string]$Coordination) {
    $keys = 'account,auth,container,prefix'
    if ($Coordination) { $keys = 'account,auth,container,coordination_container,prefix' }
    if ($Target -isnot [Collections.IDictionary] -or (Get-VLiteS8SortedKeys $Target) -cne $keys) {
        throw "$Label must hold exactly $keys (the harness adds client_id)"
    }
    if ($Target.account -cne $Account -or $Target.container -cne $Container -or $Target.auth -cne 'managed_identity' -or
        ($Coordination -and $Target.coordination_container -cne $Coordination)) {
        throw "$Label must name the run account $Account, its run containers and managed identity"
    }
    if (-not (Test-VLiteS8BlobPrefix $Target.prefix)) { throw "$Label prefix is not a valid blob prefix (cloud_backup.rs)" }
}

function Read-VLiteS8Documents([string]$Root, $Inputs) {
    # name -> @{ text = exact record text (the projected value); json = parsed }.
    $documents = @{}
    $sources = [ordered]@{}
    foreach ($name in $script:VLiteS8DocumentNames) { $sources[$name] = @($Inputs.documents[$name], "documents.$name") }
    $sources['archive-policy'] = @($Inputs.configurations.budget, 'configurations.budget')
    foreach ($name in @($sources.Keys)) {
        $text = Read-VLiteS8RecordText $Root $sources[$name][0] $sources[$name][1]
        try { $json = ConvertFrom-VLiteS8Json $text } catch { throw "$($sources[$name][1]) is not valid JSON" }
        $documents[$name] = @{ text = $text; json = $json }
    }
    return $documents
}

function Assert-VLiteS8Documents($Documents, [string]$RunId) {
    $gateway = $Documents['gateway-config'].json
    if ($gateway -isnot [Collections.IDictionary]) { throw 'documents.gateway-config must be a JSON object' }
    if ($gateway.active_kid -isnot [string] -or $gateway.active_kid -cnotmatch '\A[a-z0-9_-]{1,64}\z') {
        throw 'documents.gateway-config active_kid must be 1-64 of a-z 0-9 _ - (the keygen kid)'
    }
    if ($gateway.signing_key_file -cne "$script:VLiteS8SecretMount/signing-key" -or
        $gateway.public_key_bundle_file -cne "$script:VLiteS8SecretMount/public-keys.json") {
        throw 'documents.gateway-config must read the projected signing key and public bundle'
    }
    Assert-VLiteS8ControlState $gateway.control_state 'documents.gateway-config'
    $trust = $Documents['backend-trust'].json
    if ($trust -isnot [Collections.IDictionary] -or $trust.public_key_bundle_file -cne "$script:VLiteS8SecretMount/public-keys.json" -or
        $trust.Contains('control_projection')) {
        throw 'documents.backend-trust must read the projected public bundle and the control state, not a projection'
    }
    Assert-VLiteS8ControlState $trust.control_state 'documents.backend-trust'
    if ($trust.control_state.object -cne $gateway.control_state.object) {
        throw 'documents.backend-trust and documents.gateway-config must name the same control object'
    }
    Assert-VLiteS8Target $Documents['control-target'].json 'documents.control-target' "vhas8$RunId" 's8-control' ''
    Assert-VLiteS8Target $Documents['archive-target'].json 'documents.archive-target' "vhas8$RunId" 's8-data' 's8-authority'
    Assert-VLiteS8ArchivePolicy $Documents['archive-policy'].json $Documents['archive-target'].json
}

function Assert-VLiteS8ArchivePolicy($Policy, $ArchiveTarget) {
    # Decision 35(h) ruling 3: w0 and drv project this policy, so it is schema-checked. It holds only
    # backup_policy.rs Policy's fields, each struct denying unknown fields, so it carries no credential
    # field: its target is cloud_backup.rs Target, which holds no secret, and must be exactly
    # documents.archive-target's (check_writer_target compares account, container,
    # coordination_container, prefix and endpoint). seed-publish and the writer also need it enabled
    # with its archive enabled (read_writer_policy).
    $label = 'configurations.budget'
    if ($Policy -isnot [Collections.IDictionary]) { throw "$label must be a JSON object" }
    foreach ($key in @($Policy.Keys)) {
        if ([string]$key -cnotin $script:VLiteS8PolicyFields.Policy) { throw "$label has a field backup_policy.rs Policy does not: $key" }
    }
    foreach ($pair in @(@('archive', 'ArchivePolicy'), @('disposable_writer', 'DisposableWriterPolicy'))) {
        if (-not $Policy.Contains($pair[0])) { continue }
        if ($Policy[$pair[0]] -isnot [Collections.IDictionary]) { throw "$label $($pair[0]) must be an object" }
        foreach ($key in @($Policy[$pair[0]].Keys)) {
            if ([string]$key -cnotin $script:VLiteS8PolicyFields[$pair[1]]) {
                throw "$label $($pair[0]) has a field backup_policy.rs $($pair[1]) does not: $key"
            }
        }
    }
    $target = $Policy['target']
    if ($target -isnot [Collections.IDictionary] -or (Get-VLiteS8SortedKeys $target) -cne 'account,auth,container,coordination_container,prefix' -or
        @(foreach ($key in 'account', 'auth', 'container', 'coordination_container', 'prefix') {
            if ($target[$key] -isnot [string] -or $target[$key] -cne $ArchiveTarget[$key]) { $key }
        }).Count) {
        throw ("$label target must be exactly documents.archive-target's account, auth, container, coordination_container and prefix " +
            '(backup_policy::check_writer_target)')
    }
    if ($Policy['enabled'] -isnot [bool] -or -not $Policy['enabled'] -or $Policy['archive'] -isnot [Collections.IDictionary] -or
        $Policy['archive']['enabled'] -isnot [bool] -or -not $Policy['archive']['enabled']) {
        throw "$label must set enabled and archive.enabled to true (backup_policy::read_writer_policy)"
    }
}

function Assert-VLiteS8SecretProjection([string]$Role, $SecretNames, $Volumes, $Container, [string]$Label) {
    $names = [string[]]@($SecretNames)
    [Array]::Sort($names, [StringComparer]::Ordinal)
    $allowed = [string[]]@($script:VLiteS8SecretNames[$Role])
    if (($names -join ',') -cne ($allowed -join ',')) {
        throw "$Label secrets must be exactly the $Role set ($($allowed -join ', ')): any other name refuses, and only w0 gets a token, its inert startup token (W-AUTH)"
    }
    # W-AUTH: w0's startup token has its own Secret volume, which projects it alone at /run/vlite-token. Every other
    # secret is in the one config volume at /run/vlite, which the /ready witness reads as a closed set.
    $token = [Array]::IndexOf($allowed, $script:VLiteS8TokenSecret) -ge 0
    $secretVolumes = @(@($Volumes) | Where-Object { $_.storageType -ceq 'Secret' })
    $tokenVolumes = @($secretVolumes | Where-Object { [string]::Equals([string]$_.name, $script:VLiteS8TokenVolume, [StringComparison]::Ordinal) })
    $configVolumes = @($secretVolumes | Where-Object { -not [string]::Equals([string]$_.name, $script:VLiteS8TokenVolume, [StringComparison]::Ordinal) })
    if ($token -and ($configVolumes.Count -ne 1 -or $tokenVolumes.Count -ne 1)) {
        throw "$Label needs exactly two Secret volumes: one for its secrets at $script:VLiteS8SecretMount, and $script:VLiteS8TokenVolume for its startup token alone (W-AUTH)"
    }
    if (-not $token -and ($configVolumes.Count -ne 1 -or $tokenVolumes.Count -ne 0)) { throw "$Label needs exactly one Secret volume" }
    $projected = @{}
    foreach ($projection in @($configVolumes[0].secrets)) {
        if ($projection -is [Collections.IDictionary] -and $projection.secretRef -is [string] -and
            [string]::Equals($projection.secretRef, $script:VLiteS8TokenSecret, [StringComparison]::Ordinal)) {
            throw "$Label projects its startup token only by $script:VLiteS8TokenVolume at $script:VLiteS8TokenMount, never under $script:VLiteS8SecretMount, whose /ready witness refuses an unplanned file (W-AUTH)"
        }
        # Batch 72b review F2: the file name is one string, compared ordinally (-cne compares by culture, and against a
        # one-element list filters it).
        $file = $null
        if ($projection -is [Collections.IDictionary]) { $file = $script:VLiteS8SecretFiles[[string]$projection.secretRef] }
        if ($projection -isnot [Collections.IDictionary] -or (Get-VLiteS8SortedKeys $projection) -cne 'path,secretRef' -or
            $projection.secretRef -isnot [string] -or $file -isnot [string] -or $projection.path -isnot [string] -or
            -not [string]::Equals($projection.path, $file, [StringComparison]::Ordinal) -or
            $projected.ContainsKey($projection.secretRef)) {
            throw "$Label projects each secret once, to its templates.ps1 file name"
        }
        $projected[$projection.secretRef] = $true
    }
    if ($projected.Count -ne $allowed.Count - [int]$token) { throw "$Label must project every one of its secrets" }
    $mounts = @(@($Container.volumeMounts) | Where-Object { $_ -is [Collections.IDictionary] -and $_.volumeName -ceq $configVolumes[0].name })
    if ($mounts.Count -ne 1 -or $mounts[0].mountPath -cne $script:VLiteS8SecretMount) {
        throw "$Label must mount its secrets at $script:VLiteS8SecretMount"
    }
    if ($token) {
        $projection = @($tokenVolumes[0].secrets)
        if ($projection.Count -ne 1 -or $projection[0] -isnot [Collections.IDictionary] -or (Get-VLiteS8SortedKeys $projection[0]) -cne 'path,secretRef' -or
            $projection[0].secretRef -isnot [string] -or $projection[0].path -isnot [string] -or
            -not [string]::Equals($projection[0].secretRef, $script:VLiteS8TokenSecret, [StringComparison]::Ordinal) -or
            -not [string]::Equals($projection[0].path, $script:VLiteS8SecretFiles[$script:VLiteS8TokenSecret], [StringComparison]::Ordinal)) {
            throw "$Label's $script:VLiteS8TokenVolume volume must project only its startup token, $script:VLiteS8TokenSecret, as backend.token (W-AUTH)"
        }
        $tokenMounts = @(@($Container.volumeMounts) | Where-Object {
            $_ -is [Collections.IDictionary] -and [string]::Equals([string]$_.volumeName, $script:VLiteS8TokenVolume, [StringComparison]::Ordinal) })
        if ($tokenMounts.Count -ne 1 -or $tokenMounts[0].mountPath -isnot [string] -or
            -not [string]::Equals($tokenMounts[0].mountPath, $script:VLiteS8TokenMount, [StringComparison]::Ordinal)) {
            throw "$Label must mount $script:VLiteS8TokenVolume once at $script:VLiteS8TokenMount, outside $script:VLiteS8SecretMount (W-AUTH)"
        }
    }
}

function Test-VLiteS8PathWithin([string]$Path, [string]$Root) {
    $comparison = [StringComparison]::Ordinal
    if ([Environment]::OSVersion.Platform -eq [PlatformID]::Win32NT) { $comparison = [StringComparison]::OrdinalIgnoreCase }
    $full = [IO.Path]::GetFullPath($Path).TrimEnd('\', '/')
    $base = [IO.Path]::GetFullPath($Root).TrimEnd('\', '/')
    return ($full.Equals($base, $comparison) -or $full.StartsWith("$base\", $comparison) -or $full.StartsWith("$base/", $comparison))
}

function New-VLiteS8PrivateDirectory([string]$Path) {
    # As deploy.ps1 Set-VLitePrivateDirectory, but created together with its ACL and on both
    # editions: a protected ACL granting only the current user on Windows, 0700 elsewhere.
    if ([IO.Directory]::Exists($Path) -or [IO.File]::Exists($Path)) { throw 'the private directory already exists' }
    $parent = [IO.Directory]::GetParent($Path)
    if ($null -eq $parent -or -not $parent.Exists -or ($parent.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw 'the private directory needs an existing parent that is not a link or junction'
    }
    if ([Environment]::OSVersion.Platform -eq [PlatformID]::Win32NT) {
        $user = [Security.Principal.WindowsIdentity]::GetCurrent().User
        $acl = [Security.AccessControl.DirectorySecurity]::new()
        $acl.SetAccessRuleProtection($true, $false)
        $acl.AddAccessRule([Security.AccessControl.FileSystemAccessRule]::new($user,
            [Security.AccessControl.FileSystemRights]::FullControl,
            [Security.AccessControl.InheritanceFlags]'ContainerInherit, ObjectInherit',
            [Security.AccessControl.PropagationFlags]::None, [Security.AccessControl.AccessControlType]::Allow))
        $extensions = 'System.IO.FileSystemAclExtensions' -as [type]
        if ($null -ne $extensions) { $extensions::Create([IO.DirectoryInfo]::new($Path), $acl) }
        else { $null = [IO.Directory]::CreateDirectory($Path, $acl) }
    } else {
        $mode = [Enum]::Parse(('System.IO.UnixFileMode' -as [type]), 'UserRead, UserWrite, UserExecute')
        $null = [IO.Directory]::CreateDirectory($Path, $mode)
    }
}

$script:VLiteS8KeygenRunner = {
    param([string]$Tool, [string[]]$Arguments)
    $ErrorActionPreference = 'Continue'
    $output = @(& $Tool @Arguments 2>&1)
    $code = $LASTEXITCODE
    @{ ExitCode = $code
        Stdout = (@($output | Where-Object { $_ -isnot [Management.Automation.ErrorRecord] } | ForEach-Object { [string]$_ }) -join "`n")
        Stderr = (@($output | Where-Object { $_ -is [Management.Automation.ErrorRecord] } | ForEach-Object { [string]$_ }) -join "`n") }
}

function Test-VLiteS8Key32([string]$Text) {
    # 43 unpadded base64url characters hold 32 bytes; the last one carries two zero bits.
    if ($Text -cnotmatch '\A[A-Za-z0-9_-]{42}[AEIMQUYcgkosw048]\z') { return $false }
    return ([Convert]::FromBase64String($Text.Replace('-', '+').Replace('_', '/') + '=').Length -eq 32)
}

function New-VLiteS8BackendToken {
    # W-AUTH: w0's inert startup token, 32 bytes from the platform CSPRNG as 64 lowercase hexadecimal characters, with no
    # newline (Windows PowerShell 5.1 has no Convert.ToHexString).
    $bytes = [byte[]]::new(32)
    $generator = [Security.Cryptography.RandomNumberGenerator]::Create()
    try { $generator.GetBytes($bytes) } finally { $generator.Dispose() }
    return (-join @(foreach ($byte in $bytes) { $byte.ToString('x2', [Globalization.CultureInfo]::InvariantCulture) }))
}

function Invoke-VLiteS8GatewayKeygen {
    param(
        [Parameter(Mandatory)]$Plan,
        [Parameter(Mandatory)][string[]]$ForbiddenRoots,
        [string]$PrivateRoot = [IO.Path]::GetTempPath(),
        [scriptblock]$Runner = $script:VLiteS8KeygenRunner,
        [scriptblock]$Remove = { param($Path) [IO.Directory]::Delete($Path, $true) }
    )
    $tool = $Plan.tools.vliteServer
    $kid = $Plan.documents['gateway-config'].json.active_kid
    $generation = $script:VLiteS8SecretGeneration
    if ((Get-VLiteS8Sha256 ([IO.File]::ReadAllBytes($tool.path))) -cne $tool.sha256) {
        throw 'the keygen vlite-server differs from its pinned record (path and SHA-256)'
    }
    $directory = Join-Path ([IO.Path]::GetFullPath($PrivateRoot)) ('vlite-s8-keygen-' + [guid]::NewGuid().ToString('N'))
    foreach ($root in $ForbiddenRoots) {
        if ([string]::IsNullOrWhiteSpace($root) -or (Test-VLiteS8PathWithin $directory $root)) {
            throw 'the keygen private directory must be outside the evidence and repository trees'
        }
    }
    New-VLiteS8PrivateDirectory $directory
    $keyPath = Join-Path $directory 'signing-key'
    $bundlePath = Join-Path $directory 'public-keys.json'
    $strict = [Text.UTF8Encoding]::new($false, $true)
    try {
        $result = & $Runner $tool.path @('gateway-keygen', '--kid', $kid, '--generation', [string]$generation,
            '--signing-key-out', $keyPath, '--public-bundle-out', $bundlePath)
        if ($result -isnot [Collections.IDictionary] -or $result.ExitCode -isnot [int]) { throw 'gateway-keygen returned an invalid result' }
        if ($result.ExitCode -ne 0) {
            $failure = [InvalidOperationException]::new("gateway-keygen failed (exit $($result.ExitCode)): key generation refused")
            $failure.Data['ExitCode'] = $result.ExitCode
            throw [Management.Automation.ErrorRecord]::new($failure, 'VLiteS8.GatewayKeygenFailed',
                [Management.Automation.ErrorCategory]::InvalidResult, $null)
        }
        try { $report = ConvertFrom-VLiteS8Json ([string]$result.Stdout) } catch { throw 'gateway-keygen printed no JSON report' }
        if ($report -isnot [Collections.IDictionary] -or
            (Get-VLiteS8SortedKeys $report) -cne 'generation,kid,public_bundle_file,signing_key_file' -or
            $report.kid -cne $kid -or -not (Test-VLiteS8Int $report.generation $generation $generation) -or
            $report.signing_key_file -cne $keyPath -or $report.public_bundle_file -cne $bundlePath) {
            throw 'gateway-keygen report does not match its request'
        }
        try {
            $seed = $strict.GetString([IO.File]::ReadAllBytes($keyPath))
            $bundleBytes = [IO.File]::ReadAllBytes($bundlePath)
            $bundle = $strict.GetString($bundleBytes)
        } catch { throw 'gateway-keygen outputs are missing or not UTF-8' }
    } finally {
        $removeError = ''
        try { & $Remove $directory } catch { $removeError = $_.Exception.Message }
        if ([IO.Directory]::Exists($directory)) { throw "the keygen private directory was not removed; the run refuses: $removeError" }
    }
    if ($seed -cnotmatch '\A[A-Za-z0-9_-]{43}\n\z' -or -not (Test-VLiteS8Key32 $seed.Substring(0, 43))) {
        throw 'gateway-keygen signing key is not 43 base64url characters and a newline (32 bytes)'
    }
    try { $document = ConvertFrom-VLiteS8Json $bundle } catch { throw 'gateway-keygen public bundle is not JSON' }
    if ($document -isnot [Collections.IDictionary] -or (Get-VLiteS8SortedKeys $document) -cne 'delivery_generation,keys,schema_version' -or
        -not (Test-VLiteS8Int $document['schema_version'] 1 1) -or
        -not (Test-VLiteS8Int $document['delivery_generation'] $generation $generation) -or
        $document['keys'] -isnot [array] -or $document['keys'].Count -ne 1 -or $document['keys'][0] -isnot [Collections.IDictionary] -or
        (Get-VLiteS8SortedKeys $document['keys'][0]) -cne 'kid,public_key' -or $document['keys'][0]['kid'] -cne $kid -or
        -not (Test-VLiteS8Key32 ([string]$document['keys'][0]['public_key']))) {
        throw 'gateway-keygen public bundle is not schema 1 with exactly this kid and generation'
    }
    # W-AUTH: w0's startup token is drawn here, once per run, and lives only in this material.
    return [ordered]@{ runId = $Plan.runId; kid = $kid; generation = $generation; seed = $seed; bundle = $bundle
        bundleSha256 = (Get-VLiteS8Sha256 $bundleBytes); toolSha256 = $tool.sha256; backendToken = (New-VLiteS8BackendToken)
        used = [Collections.Generic.List[string]]::new() }
}

function Get-VLiteS8SecretValues($Plan, [string]$Role, $Material, [string]$ClientId) {
    if ($Role -ceq 'rd') { throw 'the reader app is absent by decision 32: no reader secrets are projected (boundary CR-HA-R1)' }
    if ($Role -ceq 'w1') { throw 'the second writer w1 is deferred by decision 35(h): no w1 secrets are projected (boundary CR-HA-R3)' }
    if (-not $script:VLiteS8SecretNames.ContainsKey($Role)) { throw "no secret set for $Role" }
    if ($null -eq $Material -or $Material.runId -cne $Plan.runId) { throw "secret values need this run's in-memory keygen material" }
    if ($ClientId -cnotmatch $script:VLiteS8GuidPattern) { throw "$Role targets need its identity's client ID" }
    $values = [ordered]@{}
    foreach ($name in $script:VLiteS8SecretNames[$Role]) {
        $values[$name] = switch -CaseSensitive ($name) {
            'gw-seed-g1' { $Material.seed }
            'verify-g1' { $Material.bundle }
            'gateway-config-g1' { $Plan.documents['gateway-config'].text }
            'backend-trust-g1' { $Plan.documents['backend-trust'].text }
            'archive-policy-g1' { Get-VLiteS8PolicyValue $Plan.documents['archive-policy'].json $ClientId }
            'control-target-g1' { Get-VLiteS8TargetValue $Plan.documents['control-target'].json $ClientId }
            'archive-target-g1' { Get-VLiteS8TargetValue $Plan.documents['archive-target'].json $ClientId }
            'evidence-target-g1' { Get-VLiteS8TargetValue (Get-VLiteS8EvidenceTargetDocument $Plan) $ClientId }
            'writer-image-capacity-g1' { Get-VLiteS8CapacityFileValue $Material }
            'backend-token-g1' { Get-VLiteS8BackendTokenValue $Material }
            default { throw "no value source for secret $name" }
        }
    }
    return $values
}

function Get-VLiteS8BackendTokenValue($Material) {
    # W-AUTH: w0's startup token, which Invoke-VLiteS8GatewayKeygen draws once per run into this process's material.
    # Nothing else supplies it.
    $token = $null
    if ($Material -is [Collections.IDictionary] -and $Material.Contains('backendToken')) { $token = $Material['backendToken'] }
    if ($token -isnot [string] -or $token -cnotmatch '\A[0-9a-f]{64}\z') { throw $script:VLiteS8TokenMissing }
    return $token
}

function Get-VLiteS8CapacityFileValue($Material) {
    # Section 8: the generated capacity file's exact text, trailing newline included, which phase 2 puts into this
    # process's material once drv's probe measured the volume. Nothing else supplies it.
    $text = $null
    if ($Material -is [Collections.IDictionary] -and $Material.Contains('writerImageCapacity')) { $text = $Material['writerImageCapacity'] }
    if ($text -isnot [string] -or $text.Length -eq 0) { throw $script:VLiteS8CapacityFileMissing }
    return $text
}

function Get-VLiteS8EvidenceTargetDocument($Plan) {
    # Decision 41 ruling 1: drv's fourth file has the other targets' non-secret shape, {account, auth, container,
    # prefix}: the run account's evidence container under the evidence prefix, by managed identity, with no key, SAS
    # or endpoint. The injection adds drv's client_id.
    $target = Get-VLiteS8EvidenceTarget $Plan
    $document = [ordered]@{ account = $target.account; auth = 'managed_identity'; container = $target.container; prefix = $target.prefix }
    Assert-VLiteS8Target $document 'the evidence target' "vhas8$($Plan.runId)" 's8-evidence' ''
    return $document
}

function Get-VLiteS8TargetValue($Target, [string]$ClientId) {
    $copy = ConvertFrom-VLiteS8Json (ConvertTo-VLiteS8Canonical $Target)
    $copy.client_id = $ClientId
    return (ConvertTo-VLiteS8Canonical $copy)
}

function Get-VLiteS8PolicyValue($Policy, [string]$ClientId) {
    # Decision 35(h) ruling 3: the one configurations.budget record, with the role's own client_id injected into its
    # target exactly as Get-VLiteS8TargetValue gives the targets theirs. The writer's archive runtime connects with this
    # target, not the authority target (backup_policy.rs publish), and the identity endpoint refuses a token request that
    # names no client_id from an app with only a user-assigned identity (run E: HTTP 400, writer_archive_initial_base_failed).
    $copy = ConvertFrom-VLiteS8Json (ConvertTo-VLiteS8Canonical $Policy)
    $copy.target.client_id = $ClientId
    return (ConvertTo-VLiteS8Canonical $copy)
}

function Get-VLiteS8SecretEvidence($Plan, $Material, [string[]]$Roles) {
    # Decision 25 ruling 2: names, count, generator, kid, generation and the public bundle's
    # SHA-256. Nothing derived from the seed, or from w0's startup token (W-AUTH).
    $apps = [ordered]@{}
    foreach ($role in $Roles) {
        $apps[$role] = [ordered]@{ count = @($script:VLiteS8SecretNames[$role]).Count; names = @($script:VLiteS8SecretNames[$role]) }
    }
    return [ordered]@{ schema = 'vlite.s8-secret-injection/1'; runId = $Plan.runId
        generator = [ordered]@{ harness = $script:VLiteS8SecretHarness; tool = 'vlite-server gateway-keygen'; toolSha256 = $Material.toolSha256 }
        kid = $Material.kid; generation = $Material.generation; verifyBundleSha256 = $Material.bundleSha256; apps = $apps }
}
