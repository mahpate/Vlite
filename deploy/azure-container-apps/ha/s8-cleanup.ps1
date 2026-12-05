#Requires -Version 5.1
<#
DD-009 S8 cleanup and phase 1's postflight (the coordinator's rehearsal rulings 5, 12 and 13; dd009-s8-cleanup.md).

Invoke-VLiteS8Cleanup settles a stopped run from its files alone, whichever phase it reached; nothing comes from a
live session's memory. Its plan is the one the run's files are bound to: phase 1's (New-VLiteS8ImagePlan) over phase
1's ledger, or phase 2's (New-VLiteS8Plan) over phase 2's, both with phase 1's baseline, built without the freshness
and checkout checks, which hold only inside the input window. In order:
1. what the caller checked, each refused when absent: -ProcessesStopped and -HandlesClosed. pinsSettled is derived:
   a pin is a reader's write, and the plan has no reader (decision 32);
2. the ledger and baseline, bound to the plan, and phase 1's receipt when there is one, bound to the plan, the
   baseline and the registry's ledger record;
3. the export, which stands for evidenceExported and evidenceManifestSha256, before any Azure call.
   Test-VLiteS8EvidenceExportRequired decides which, over the same evidence folder, so the caller exports exactly when
   cleanup requires it:
   - once the run actor's grant on phase 2's evidence container read back proved, -Export: the exporter's own result
     (Export-VLiteS8Evidence), optionally with the folder it wrote into, for an export in the run's evidence folder,
     checked with its directory as a whole against its manifest and the run's evidence target, never taken on the
     exporter's word;
   - otherwise nothing could have written that container: the grant is the run actor's only write path, and phase 1
     creates no storage. A create-only local export stands for it: the ledger, baseline and receipt as cleanup
     first read them, with their hashes (vlite.s8-local-export/1, one directory per phase). Once written, it
     decides every rerun, which is why the predicate reads the evidence folder too;
4. each create the run left Planned, Dispatched or Unknown, settled by one exact GET after its saved operation is
   waited out. Present and owned resolves Confirmed (Resolve-VLiteS8Operation). Absent settles Absent only when no
   PUT was sent (Planned) or the caller attests with -AttestAbsent that the create never took effect: neither a bare
   404 nor a failed or unanswered operation excludes a delayed create. Foreign refuses;
5. Remove-VLiteS8Run, with operationsSettled from the resolved ledger: the inventory check, which also refuses any
   route or shared reference, then each delete by rank, reconciling an interrupted delete first (F4). A job a stop
   left behind mid-step is a ledgered job like any other;
6. every Absent record read again by exact GET, refused if present: Remove-VLiteS8Run skips Absent records, so a
   create settled Absent that materialized later would otherwise pass a rerun as done.
A refusal throws s8_cleanup_refused: <code> (<detail>), or QDW's own message unchanged. Test-VLiteS8ImagePostflight is
phase 1's postflight, read-only, against the baseline and the receipt when phase 1 wrote one; phase 2's is
-Mode Postflight. Invoke-VLiteS8CleanupMode and Invoke-VLiteS8ImagePostflightMode wrap both over the inputs, with an
injected -Transport or -Send, an ARM sender the transport is built over from the plan's exact IDs
(New-VLiteS8PlanTransport): phase 1's plan names no run actor, so New-VLiteS8LiveTransport cannot build it.
#>
if (-not (Test-Path Function:\Invoke-VLiteS8PhaseTwo)) { . (Join-Path $PSScriptRoot 'qualify-disposable-writer.ps1') }

# Protocol section 9 (ruling 12): cleanup's allowance, unless phase 2's limits.cleanupSeconds sets it.
$script:VLiteS8CleanupSeconds = 7200
$script:VLiteS8ExportSchema = 'vlite.s8-evidence-export/1'
$script:VLiteS8LocalExportSchema = 'vlite.s8-local-export/1'
# The local export's one rename, and how many times it is tried and how far apart (Move-VLiteS8LocalExport).
$script:VLiteS8CleanupRename = { param([string]$From, [string]$To) [IO.Directory]::Move($From, $To) }
$script:VLiteS8CleanupRenameTries = 50
$script:VLiteS8CleanupRenamePauseMs = 100

function Stop-VLiteS8Cleanup([string]$Code, [string]$Detail) { throw "s8_cleanup_refused: $Code ($Detail)" }

function Get-VLiteS8CleanupPhase($Plan) {
    # 'image' for phase 1's plan, which New-VLiteS8ImagePlan marks so, and 'run' for phase 2's, which carries no phase
    # and names its run actor and limits.
    if ($Plan -isnot [Collections.IDictionary]) { Stop-VLiteS8Cleanup 'plan' 'not a plan' }
    # Array.IndexOf compares strings ordinally.
    $keys = [string[]]@($Plan.Keys)
    $marked = [Array]::IndexOf($keys, 'phase') -ge 0
    $actor = [Array]::IndexOf($keys, 'runActor') -ge 0
    if ($marked -and [string]::Equals([string]$Plan['phase'], 'image', [StringComparison]::Ordinal) -and -not $actor) { return 'image' }
    if (-not $marked -and $actor -and [Array]::IndexOf($keys, 'limits') -ge 0) { return 'run' }
    Stop-VLiteS8Cleanup 'plan' 'neither phase 1''s plan (New-VLiteS8ImagePlan) nor phase 2''s (New-VLiteS8Plan)'
}

function Get-VLiteS8CleanupPlan($Inputs, [string]$InputRoot) {
    # The wrappers' plan, by the inputs' schema.
    if ($Inputs -isnot [Collections.IDictionary]) { Stop-VLiteS8Cleanup 'inputs' 'not a JSON object' }
    $schema = [string]$Inputs['schema']
    if ([string]::Equals($schema, 's8-image-inputs', [StringComparison]::Ordinal)) {
        $fields = [string[]]@($script:VLiteS8ImageInputFields)
        [Array]::Sort($fields, [StringComparer]::Ordinal)
        if (-not [string]::Equals((Get-VLiteS8SortedKeys $Inputs), ($fields -join ','), [StringComparison]::Ordinal) -or
            ($Inputs['version'] -isnot [int] -and $Inputs['version'] -isnot [long]) -or $Inputs['version'] -ne 1) {
            Stop-VLiteS8Cleanup 'inputs' 's8-image-inputs version 1 with exactly its fields'
        }
        return (New-VLiteS8ImagePlan $Inputs)
    }
    if ([string]::Equals($schema, 's8-inputs', [StringComparison]::Ordinal)) { return (New-VLiteS8Plan $Inputs $InputRoot) }
    Stop-VLiteS8Cleanup 'inputs' 'neither s8-image-inputs nor s8-inputs'
}

function New-VLiteS8PlanTransport($Plan, [scriptblock]$Send) {
    # The ARM transport over a plan's exact IDs, for cleanup and postflight from the command line. Phase 1's plan names
    # no run actor, so the IDs are the plan's own resources and grants, never derived from runActor.
    $owned = [string[]]@(foreach ($entry in @($Plan.resources) + @($Plan.grants)) { $entry.id })
    return (New-VLiteS8ArmTransport -Send $Send -OwnedIds $owned -RunTokens @($Plan.runId))
}

function New-VLiteS8CountingTransport([scriptblock]$Transport, [hashtable]$Counter) {
    return {
        param([Collections.IDictionary]$Request)
        $Counter.calls++
        & $Transport $Request
    }.GetNewClosure()
}

function Assert-VLiteS8CleanupDirectory([string]$Path) {
    # The run's private evidence folder (ruling 11): an existing directory outside the checkout, with no link on its path.
    if ([string]::IsNullOrWhiteSpace($Path)) { Stop-VLiteS8Cleanup 'evidence-directory' 'missing' }
    $full = [IO.Path]::GetFullPath($Path)
    $lower = $full.TrimEnd('\', '/').ToLowerInvariant()
    $repo = $script:VLiteS8Repo.TrimEnd('\', '/').ToLowerInvariant()
    if ([string]::Equals($lower, $repo, [StringComparison]::Ordinal) -or
        $lower.StartsWith($repo + [IO.Path]::DirectorySeparatorChar, [StringComparison]::Ordinal)) {
        Stop-VLiteS8Cleanup 'evidence-directory' 'inside the checkout'
    }
    if (-not [IO.Directory]::Exists($full)) { Stop-VLiteS8Cleanup 'evidence-directory' 'not an existing directory' }
    try { $null = Assert-VLiteS8NoLink $full } catch { Stop-VLiteS8Cleanup 'evidence-directory' 'a link on its path' }
    return $full
}

function Get-VLiteS8FileSha256([string]$Path) {
    $stream = [IO.File]::OpenRead($Path)
    $algorithm = [Security.Cryptography.SHA256]::Create()
    try { return ([BitConverter]::ToString($algorithm.ComputeHash($stream))).Replace('-', '').ToLowerInvariant() }
    finally { $algorithm.Dispose(); $stream.Dispose() }
}

function Get-VLiteS8CleanupTree([string]$Root) {
    # Every file under Root, by its '/'-separated relative path in ordinal order; any link refuses.
    $files = [Collections.Generic.List[string]]::new()
    foreach ($item in @(Get-ChildItem -LiteralPath $Root -Recurse -Force)) {
        if (($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) { throw 'link' }
        if ($item -is [IO.FileInfo]) { $files.Add($item.FullName.Substring($Root.Length + 1).Replace('\', '/')) }
    }
    $names = $files.ToArray()
    [Array]::Sort($names, [StringComparer]::Ordinal)
    return ,$names
}

function Read-VLiteS8CleanupJson([string]$Path, [string]$Code, [string]$What) {
    # A manifest written as canonical JSON: its bytes, and the object they are the canonical form of.
    $bytes = [IO.File]::ReadAllBytes($Path)
    $value = $null
    try {
        $text = [Text.UTF8Encoding]::new($false, $true).GetString($bytes)
        if ($text.StartsWith('{', [StringComparison]::Ordinal)) { $value = ConvertFrom-VLiteS8Json $text }
    } catch { $value = $null }
    if ($value -isnot [Collections.IDictionary] -or -not [string]::Equals((ConvertTo-VLiteS8Canonical $value), $text, [StringComparison]::Ordinal)) {
        Stop-VLiteS8Cleanup $Code "not the canonical bytes of $What"
    }
    return @{ bytes = $bytes; value = $value }
}

function Get-VLiteS8ExportClass([string]$Name) {
    # The exporter's classes (s8-evidence-export.ps1), by a blob's container-relative name.
    if ($Name -cmatch '\As8/objects/[0-9a-f]{64}\z') { return 'content' }
    if ($Name -cmatch '\As8/requests/v1/[a-z0-9]+(?:-[a-z0-9]+)*/[0-9]\.json\z') { return 'request' }
    if ($Name -cmatch '\As8/(?:receipts|control)/v1/.+\z') { return 'fixed' }
    return 'other'
}

function Test-VLiteS8ExportManifest($Plan, [string]$Root) {
    # The exporter's s8-evidence-export directory, checked as a whole: its manifest is the exporter's canonical bytes for
    # exactly the run's evidence target; each listed blob is there with its length and SHA-256, in ordinal order, once; a
    # content object's name is its hash; the counts add up; and nothing else is there. Returns the manifest's SHA-256 and
    # its counts.
    try { $tree = Get-VLiteS8CleanupTree $Root } catch { Stop-VLiteS8Cleanup 'export-manifest' 'a link in the export' }
    $read = Read-VLiteS8CleanupJson ([IO.Path]::Combine($Root, 'manifest.json')) 'export-manifest' 'the exporter''s manifest'
    $manifest = $read.value
    if (-not [string]::Equals((Get-VLiteS8SortedKeys $manifest), 'account,blobs,container,counts,prefix,schema', [StringComparison]::Ordinal) -or
        -not [string]::Equals([string]$manifest['schema'], $script:VLiteS8ExportSchema, [StringComparison]::Ordinal)) {
        Stop-VLiteS8Cleanup 'export-manifest' "not $script:VLiteS8ExportSchema"
    }
    $target = Get-VLiteS8EvidenceTarget $Plan
    foreach ($field in 'account', 'container', 'prefix') {
        if ($manifest[$field] -isnot [string] -or -not [string]::Equals($manifest[$field], $target[$field], [StringComparison]::Ordinal)) {
            Stop-VLiteS8Cleanup 'export-manifest' "another evidence target's $field"
        }
    }
    if ($manifest['blobs'] -isnot [array]) { Stop-VLiteS8Cleanup 'export-manifest' 'blobs is not a list' }
    $listed = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    $null = $listed.Add('manifest.json')
    $classes = [ordered]@{ content = [long]0; fixed = [long]0; request = [long]0; other = [long]0 }
    $total = [long]0
    $previous = $null
    foreach ($blob in @($manifest['blobs'])) {
        if ($blob -isnot [Collections.IDictionary] -or -not [string]::Equals((Get-VLiteS8SortedKeys $blob),
            'byte_length,class,content_type,etag,name,sha256', [StringComparison]::Ordinal) -or $blob['name'] -isnot [string]) {
            Stop-VLiteS8Cleanup 'export-manifest' 'a blob entry is not the exporter''s'
        }
        $name = $blob['name']
        $path = [IO.Path]::Combine($Root, 'blobs')
        foreach ($segment in $name.Split([char]'/')) {
            if ($segment -cnotmatch '\A[A-Za-z0-9._-]{1,255}\z' -or $segment.EndsWith('.', [StringComparison]::Ordinal) -or
                $segment -cmatch '\A(?i:CON|PRN|AUX|NUL|COM[1-9]|LPT[1-9])(?:\.|\z)') {
                Stop-VLiteS8Cleanup 'export-manifest' "blob name $name"
            }
            $path = [IO.Path]::Combine($path, $segment)
        }
        if ($null -ne $previous -and [string]::CompareOrdinal($previous, $name) -ge 0) {
            Stop-VLiteS8Cleanup 'export-manifest' 'blob names are not in ordinal order, each once'
        }
        $previous = $name
        $class = Get-VLiteS8ExportClass $name
        $length = $blob['byte_length']
        $sha256 = $blob['sha256']
        if (-not [string]::Equals([string]$blob['class'], $class, [StringComparison]::Ordinal)) { Stop-VLiteS8Cleanup 'export-manifest' "blob $name is not class $($blob['class'])" }
        if (($length -isnot [int] -and $length -isnot [long]) -or $length -lt 0 -or $sha256 -isnot [string] -or $sha256 -cnotmatch '\A[0-9a-f]{64}\z') {
            Stop-VLiteS8Cleanup 'export-manifest' "blob $name length or SHA-256"
        }
        if ([string]::Equals($class, 'content', [StringComparison]::Ordinal) -and -not [string]::Equals($sha256, $name.Substring(11), [StringComparison]::Ordinal)) {
            Stop-VLiteS8Cleanup 'export-manifest' "content object $name is not its own hash"
        }
        if (-not [IO.File]::Exists($path)) { Stop-VLiteS8Cleanup 'export-manifest' "blob $name is missing" }
        if ([IO.FileInfo]::new($path).Length -ne [long]$length -or
            -not [string]::Equals((Get-VLiteS8FileSha256 $path), $sha256, [StringComparison]::Ordinal)) {
            Stop-VLiteS8Cleanup 'export-manifest' "blob $name is not its listed bytes"
        }
        $null = $listed.Add("blobs/$name")
        $classes[$class]++
        $total += [long]$length
    }
    $counts = [ordered]@{ blobs = @($manifest['blobs']).Count; bytes = $total; classes = $classes }
    if (-not [string]::Equals((ConvertTo-VLiteS8Canonical $manifest['counts']), (ConvertTo-VLiteS8Canonical $counts), [StringComparison]::Ordinal)) {
        Stop-VLiteS8Cleanup 'export-manifest' 'its counts do not match its blobs'
    }
    foreach ($file in $tree) {
        if (-not $listed.Contains($file)) { Stop-VLiteS8Cleanup 'export-manifest' "an unlisted file $file" }
    }
    return [ordered]@{ manifestSha256 = (Get-VLiteS8Sha256 $read.bytes); counts = $manifest['counts'] }
}

function Test-VLiteS8ExportResult($Plan, $Export, [string]$Directory) {
    # -Export: the exporter's own result (Export-VLiteS8Evidence returns manifestPath, manifestSha256 and its counts),
    # for an export in the run's evidence folder (ruling 11) with no link on its path. It may also name the folder the
    # caller had the exporter write into (folder: its path, or its path under the evidence folder), which must be the
    # export's. Its directory is checked as a whole, and the result must be what that directory shows: its manifest's
    # hash and counts. Returns the export.
    $keys = $null
    if ($Export -is [Collections.IDictionary]) { $keys = Get-VLiteS8SortedKeys $Export }
    $exact = [string]::Equals($keys, 'blobs,bytes,classes,manifestPath,manifestSha256', [StringComparison]::Ordinal)
    $withFolder = [string]::Equals($keys, 'blobs,bytes,classes,folder,manifestPath,manifestSha256', [StringComparison]::Ordinal)
    if (-not ($exact -or $withFolder) -or
        $Export['manifestPath'] -isnot [string] -or [string]::IsNullOrWhiteSpace($Export['manifestPath'])) {
        Stop-VLiteS8Cleanup 'export-result' 'not the exporter''s result: exactly manifestPath, manifestSha256, blobs, bytes and classes, and optionally folder'
    }
    $manifestPath = [IO.Path]::GetFullPath($Export['manifestPath'])
    $root = [IO.Path]::GetDirectoryName($manifestPath)
    if (-not [string]::Equals([IO.Path]::GetFileName($manifestPath), 'manifest.json', [StringComparison]::Ordinal) -or
        -not [string]::Equals([IO.Path]::GetFileName($root), 's8-evidence-export', [StringComparison]::Ordinal)) {
        Stop-VLiteS8Cleanup 'export-result' 'its manifestPath is not an export''s s8-evidence-export\manifest.json'
    }
    $parent = [IO.Path]::GetDirectoryName($root).TrimEnd('\', '/').ToLowerInvariant()
    $folder = $Directory.TrimEnd('\', '/').ToLowerInvariant()
    if (-not [string]::Equals($parent, $folder, [StringComparison]::Ordinal) -and
        -not $parent.StartsWith($folder + [IO.Path]::DirectorySeparatorChar, [StringComparison]::Ordinal)) {
        Stop-VLiteS8Cleanup 'export-result' 'its export is outside the run''s evidence folder'
    }
    if ($withFolder) {
        # A relative folder is under the evidence folder; Combine keeps a rooted one as it is.
        $given = $Export['folder']
        $wrote = $null
        if ($given -is [string] -and -not [string]::IsNullOrWhiteSpace($given)) {
            try { $wrote = [IO.Path]::GetFullPath([IO.Path]::Combine($Directory, $given)).TrimEnd('\', '/').ToLowerInvariant() } catch { $wrote = $null }
        }
        if (-not [string]::Equals($wrote, $parent, [StringComparison]::Ordinal)) { Stop-VLiteS8Cleanup 'export-result' 'its folder is not the one its export is in' }
    }
    if (-not [IO.File]::Exists($manifestPath)) { Stop-VLiteS8Cleanup 'export-manifest' 'no manifest.json: a partial export is never export evidence' }
    try { $null = Assert-VLiteS8NoLink $root } catch { Stop-VLiteS8Cleanup 'export-result' 'a link on its path' }
    $checked = Test-VLiteS8ExportManifest $Plan $root
    if (-not [string]::Equals([string]$Export['manifestSha256'], $checked.manifestSha256, [StringComparison]::Ordinal)) {
        Stop-VLiteS8Cleanup 'export-result' 'its manifestSha256 is not its manifest''s'
    }
    $counts = [ordered]@{ blobs = $Export['blobs']; bytes = $Export['bytes']; classes = $Export['classes'] }
    if (-not [string]::Equals((ConvertTo-VLiteS8Canonical $counts), (ConvertTo-VLiteS8Canonical $checked.counts), [StringComparison]::Ordinal)) {
        Stop-VLiteS8Cleanup 'export-result' 'its counts are not its manifest''s'
    }
    return [ordered]@{ kind = 'exporter'; manifestPath = $manifestPath; manifestSha256 = $checked.manifestSha256 }
}

function Get-VLiteS8LocalExportFiles([byte[]]$Ledger, [byte[]]$Baseline, [byte[]]$Receipt) {
    $files = [Collections.Generic.List[object]]::new()
    $files.Add(@{ name = 'ledger.jsonl'; bytes = $Ledger })
    $files.Add(@{ name = 'baseline.json'; bytes = $Baseline })
    if ($null -ne $Receipt) { $files.Add(@{ name = 'receipt.json'; bytes = $Receipt }) }
    return ,$files.ToArray()
}

function ConvertTo-VLiteS8LocalExportManifest([string]$Phase, $Plan, $Files) {
    $entries = [Collections.Generic.List[object]]::new()
    foreach ($file in $Files) {
        $entries.Add([ordered]@{ name = $file.name; byte_length = [long]$file.bytes.Length; sha256 = (Get-VLiteS8Sha256 $file.bytes) })
    }
    $manifest = [ordered]@{ schema = $script:VLiteS8LocalExportSchema; phase = $Phase; runId = $Plan.runId
        planSha256 = $Plan.planSha256; files = $entries.ToArray() }
    return ,([Text.UTF8Encoding]::new($false).GetBytes((ConvertTo-VLiteS8Canonical $manifest)))
}

function Get-VLiteS8LocalExportName([string]$Phase) {
    # One local export per phase, so a cleanup first tried under the other phase's files never blocks this one.
    return "s8-local-export-$Phase"
}

function Move-VLiteS8LocalExport([string]$From, [string]$To, [scriptblock]$Rename = $script:VLiteS8CleanupRename,
    [int]$Tries = $script:VLiteS8CleanupRenameTries, [int]$PauseMilliseconds = $script:VLiteS8CleanupRenamePauseMs) {
    # One rename makes the export whole. On Windows a scanner can hold a file just written for a moment, and a directory
    # holding an open file cannot be renamed, so a rename refused for access or I/O is tried again, Tries times in all.
    # Anything else, or the last refusal, stops cleanup; a rename either happened whole or not at all.
    for ($try = 1; ; $try++) {
        try { $null = & $Rename $From $To; return }
        catch {
            $cause = $_.Exception
            if ($cause -is [Management.Automation.MethodInvocationException] -and $null -ne $cause.InnerException) { $cause = $cause.InnerException }
            if (($cause -isnot [UnauthorizedAccessException] -and $cause -isnot [IO.IOException]) -or $try -ge [decimal]$Tries) { throw }
            Start-Sleep -Milliseconds $PauseMilliseconds
        }
    }
}

function Write-VLiteS8LocalExport([string]$Directory, [string]$Phase, $Plan, $Files) {
    $name = Get-VLiteS8LocalExportName $Phase
    $final = [IO.Path]::Combine($Directory, $name)
    $partial = [IO.Path]::Combine($Directory, $name + '.partial-' + [guid]::NewGuid().ToString('N'))
    $null = [IO.Directory]::CreateDirectory($partial)
    foreach ($file in $Files) { Write-VLiteS8NewFile ([IO.Path]::Combine($partial, $file.name)) $file.bytes }
    $manifest = ConvertTo-VLiteS8LocalExportManifest $Phase $Plan $Files
    Write-VLiteS8NewFile ([IO.Path]::Combine($partial, 'manifest.json')) $manifest
    # One rename makes it whole: a crash before it leaves only a .partial- directory, which nothing reads.
    Move-VLiteS8LocalExport $partial $final
    return (Get-VLiteS8Sha256 $manifest)
}

function Test-VLiteS8LocalExport([string]$Directory, [string]$Phase, $Plan, $Files) {
    # An earlier cleanup's local export, never replaced: exactly its manifest and files, the manifest canonical for this
    # phase, run and plan, each file its listed bytes, the baseline and receipt the ones given now, and the ledger a
    # prefix of the ledger now, which cleanup only appends to. Returns the manifest's SHA-256.
    $root = [IO.Path]::Combine($Directory, (Get-VLiteS8LocalExportName $Phase))
    try { $tree = Get-VLiteS8CleanupTree $root } catch { Stop-VLiteS8Cleanup 'local-export' 'a link in the export' }
    $names = [string[]]@(@($Files | ForEach-Object { $_.name }) + @('manifest.json'))
    [Array]::Sort($names, [StringComparer]::Ordinal)
    if (-not [string]::Equals(($tree -join ','), ($names -join ','), [StringComparison]::Ordinal)) {
        Stop-VLiteS8Cleanup 'local-export' "not exactly $($names -join ', ')"
    }
    $read = Read-VLiteS8CleanupJson ([IO.Path]::Combine($root, 'manifest.json')) 'local-export' 'a local export manifest'
    $manifest = $read.value
    if (-not [string]::Equals((Get-VLiteS8SortedKeys $manifest), 'files,phase,planSha256,runId,schema', [StringComparison]::Ordinal) -or
        -not [string]::Equals([string]$manifest['schema'], $script:VLiteS8LocalExportSchema, [StringComparison]::Ordinal) -or
        -not [string]::Equals([string]$manifest['phase'], $Phase, [StringComparison]::Ordinal) -or
        -not [string]::Equals([string]$manifest['runId'], $Plan.runId, [StringComparison]::Ordinal) -or
        -not [string]::Equals([string]$manifest['planSha256'], $Plan.planSha256, [StringComparison]::Ordinal) -or
        $manifest['files'] -isnot [array] -or @($manifest['files']).Count -ne @($Files).Count) {
        Stop-VLiteS8Cleanup 'local-export' 'another phase, run or plan'
    }
    $entries = @($manifest['files'])
    for ($i = 0; $i -lt $entries.Count; $i++) {
        $entry = $entries[$i]
        $file = @($Files)[$i]
        if ($entry -isnot [Collections.IDictionary] -or
            -not [string]::Equals((Get-VLiteS8SortedKeys $entry), 'byte_length,name,sha256', [StringComparison]::Ordinal) -or
            -not [string]::Equals([string]$entry['name'], $file.name, [StringComparison]::Ordinal)) {
            Stop-VLiteS8Cleanup 'local-export' 'its files are not the ledger, baseline and receipt'
        }
        $bytes = [IO.File]::ReadAllBytes([IO.Path]::Combine($root, $file.name))
        if ($bytes.Length -ne [long]$entry['byte_length'] -or
            -not [string]::Equals((Get-VLiteS8Sha256 $bytes), [string]$entry['sha256'], [StringComparison]::Ordinal)) {
            Stop-VLiteS8Cleanup 'local-export' "$($file.name) is not its listed bytes"
        }
        if ([string]::Equals($file.name, 'ledger.jsonl', [StringComparison]::Ordinal)) {
            $head = $null
            if ($bytes.Length -le $file.bytes.Length) {
                $head = [byte[]]::new($bytes.Length)
                [Array]::Copy($file.bytes, $head, $bytes.Length)
            }
            if (-not (Test-VLiteS8EvidenceSameBytes $bytes $head)) { Stop-VLiteS8Cleanup 'local-export' 'its ledger is not a prefix of the ledger' }
        } elseif (-not (Test-VLiteS8EvidenceSameBytes $bytes $file.bytes)) {
            Stop-VLiteS8Cleanup 'local-export' "its $($file.name) is not the one given now"
        }
    }
    return (Get-VLiteS8Sha256 $read.bytes)
}

function Get-VLiteS8LocalExport([string]$Phase, $Plan, [string]$Directory, $Files) {
    # The local export: an earlier cleanup's, checked and kept, or a new one.
    $root = [IO.Path]::Combine($Directory, (Get-VLiteS8LocalExportName $Phase))
    if (Test-Path -LiteralPath $root) { $sha256 = Test-VLiteS8LocalExport $Directory $Phase $Plan $Files }
    else { $sha256 = Write-VLiteS8LocalExport $Directory $Phase $Plan $Files }
    return [ordered]@{ kind = 'local'; manifestPath = [IO.Path]::Combine($root, 'manifest.json'); manifestSha256 = $sha256 }
}

function Test-VLiteS8EvidenceExportRequired {
    # Whether cleanup takes the exporter's export (-Export) rather than its local export, so the caller exports exactly
    # when cleanup requires it. True once the run actor's grant on phase 2's evidence container read back proved: that
    # grant is the container's only write grant (the grant matrix), and phase 2's first evidence write follows its
    # provisioning, where the grant reads back Confirmed and records how its ownership was proved. A ledger whose record
    # of that grant has no such proof (no record, or one never read back present) shows the container never held any
    # evidence, and phase 1 creates no storage. A local export already in the evidence folder decides it for good:
    # cleanup writes one only when this is false, before it resolves anything, so the proof a later resolution records
    # never changes the answer. -Ledger is the ledger's path, read as cleanup reads it, or its records.
    param($Plan, $Ledger, [string]$EvidenceDirectory)
    $phase = Get-VLiteS8CleanupPhase $Plan
    $folder = Assert-VLiteS8CleanupDirectory $EvidenceDirectory
    if ([string]::Equals($phase, 'image', [StringComparison]::Ordinal)) { return $false }
    if (Test-Path -LiteralPath ([IO.Path]::Combine($folder, (Get-VLiteS8LocalExportName $phase)))) { return $false }
    $grants = @($Plan.grants | Where-Object { [string]::Equals([string]$_.assigneeRole, 'run', [StringComparison]::Ordinal) })
    if ($grants.Count -ne 1) { Stop-VLiteS8Cleanup 'plan' 'phase 2''s plan has no single run actor grant' }
    if ($Ledger -is [string]) { $Ledger = Read-VLiteS8Ledger $Ledger $Plan }
    foreach ($intent in @($Ledger)) {
        $proof = [string]$intent.ownershipProof
        if ([string]::Equals([string]$intent.resourceId, $grants[0].id, [StringComparison]::Ordinal) -and
            ([string]::Equals($proof, 'systemData', [StringComparison]::Ordinal) -or [string]::Equals($proof, 'markers-only', [StringComparison]::Ordinal))) {
            return $true
        }
    }
    return $false
}

function Read-VLiteS8CleanupReceipt([string]$Path, $Plan, [byte[]]$Baseline, $Ledger) {
    # Phase 1's receipt, when it wrote one: the canonical bytes phase 1 writes, binding this plan, this baseline and the
    # registry create in this ledger.
    $full = Assert-VLiteS8ExternalPath $Path 'image receipt' -MustExist
    $read = Read-VLiteS8CleanupJson $full 'receipt' 'an image receipt'
    $receipt = $read.value
    $checks = @(@('schema', $script:VLiteS8ImageReceiptSchema), @('runId', $Plan.runId), @('candidateSha', $Plan.image.candidateSha),
        @('registryId', $Plan.image.registryId), @('phase1PlanSha256', $Plan.planSha256), @('baselineSha256', (Get-VLiteS8Sha256 $Baseline)))
    foreach ($check in $checks) {
        if ($receipt[$check[0]] -isnot [string] -or -not [string]::Equals($receipt[$check[0]], $check[1], [StringComparison]::Ordinal)) {
            Stop-VLiteS8Cleanup 'receipt' "its $($check[0]) is not this run's"
        }
    }
    $registry = @($Ledger | Where-Object { [string]::Equals([string]$_.resourceId, $Plan.image.registryId, [StringComparison]::Ordinal) })
    if ($registry.Count -ne 1 -or
        -not [string]::Equals([string]$receipt['registryOperationId'], [string]$registry[0].operationId, [StringComparison]::Ordinal) -or
        -not [string]::Equals([string]$receipt['registryBodySha256'], [string]$registry[0].desiredBodySha256, [StringComparison]::Ordinal) -or
        -not [string]::Equals((ConvertTo-VLiteS8Canonical $receipt['registryTags']), (ConvertTo-VLiteS8Canonical $registry[0].tagsExpected), [StringComparison]::Ordinal)) {
        Stop-VLiteS8Cleanup 'receipt' 'it binds another registry create'
    }
    return ,$read.bytes
}

function New-VLiteS8WaitedReadTransport([scriptblock]$Transport, [string]$Id) {
    # Cleanup's GET already waited out this create's saved operation, whatever its outcome, so Resolve-VLiteS8Operation's
    # readback of the same resource reads the resource alone, as the transport does for an operation it saw succeed (S2).
    # A failed create whose resource is present (a Container App left Failed) is then judged by its readback and
    # deleted, instead of refusing on the operation polled again.
    return {
        param([Collections.IDictionary]$Request)
        if ([string]::Equals([string]$Request.action, 'GetExact', [StringComparison]::Ordinal) -and
            [string]::Equals([string]$Request.id, $Id, [StringComparison]::Ordinal)) {
            $Request.operationUrl = $null
            $Request.operationKind = $null
        }
        & $Transport $Request
    }.GetNewClosure()
}

function Assert-VLiteS8CleanupAttestations($Ledger, [string[]]$AttestAbsent) {
    # -AttestAbsent names creates the operator found never took effect: each the operation ID of a Dispatched or Unknown
    # create in this ledger, checked before any Azure call.
    $open = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    foreach ($intent in $Ledger) {
        $result = [string]$intent.result
        if (([string]::Equals($result, 'Dispatched', [StringComparison]::Ordinal) -or [string]::Equals($result, 'Unknown', [StringComparison]::Ordinal)) -and
            [string]::Equals([string]$intent.cleanupState, 'NotStarted', [StringComparison]::Ordinal)) {
            $null = $open.Add([string]$intent.operationId)
        }
    }
    $named = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    if ($null -eq $AttestAbsent) { return ,$named }
    foreach ($operation in $AttestAbsent) {
        if ([string]::IsNullOrEmpty($operation) -or -not $open.Contains($operation) -or -not $named.Add($operation)) {
            Stop-VLiteS8Cleanup 'attestation' "-AttestAbsent $operation names no Dispatched or Unknown create of this ledger, once"
        }
    }
    return ,$named
}

function Resolve-VLiteS8CleanupLedger($Plan, [Collections.Generic.List[object]]$Ledger, [scriptblock]$Transport, [scriptblock]$Persist,
    [Collections.Generic.HashSet[string]]$Attested) {
    # Ruling 5: each create the run left Planned, Dispatched or Unknown, settled before Remove-VLiteS8Run, which takes
    # only Confirmed and Absent records. One exact GET decides, after the create's saved operation is waited out, with a
    # terminal failure reported rather than refused. That outcome proves nothing about the create: with reconcile, the
    # transport reports a failed operation and any 4xx poll but 408 and 429 as Failed, an operation the provider no
    # longer knows (404) or a forbidden poll (403) included. A delete the run left Dispatched or Unknown is
    # Remove-VLiteS8Run's to reconcile (F4).
    $summary = [ordered]@{ confirmed = 0; settledAbsent = 0; attestedAbsent = @() }
    foreach ($intent in @($Ledger)) {
        $result = [string]$intent.result
        if ([string]::Equals([string]$intent.ownershipProof, 'foreign', [StringComparison]::Ordinal)) {
            Stop-VLiteS8Cleanup 'foreign' "$($intent.operationId): a foreign or conflicting operation is never adopted or deleted; reconcile it by hand"
        }
        if ([string]::Equals($result, 'Confirmed', [StringComparison]::Ordinal) -or [string]::Equals($result, 'Absent', [StringComparison]::Ordinal)) { continue }
        if (-not [string]::Equals([string]$intent.cleanupState, 'NotStarted', [StringComparison]::Ordinal)) {
            Stop-VLiteS8Cleanup 'unresolved' "$($intent.operationId) is $result with its delete $($intent.cleanupState); reconcile it by hand"
        }
        $observed = Invoke-VLiteS8Transport Transport $Transport @{ action = 'GetExact'; id = $intent.resourceId
            operationUrl = $intent.operationUrl; operationKind = $intent.operationKind; reconcile = $true; settle = $true }
        if (-not [string]::Equals([string]$observed.id, $intent.resourceId, [StringComparison]::Ordinal)) {
            Stop-VLiteS8Cleanup 'foreign' "$($intent.operationId): another resource's readback"
        }
        if ([string]::Equals([string]$observed.status, 'Absent', [StringComparison]::Ordinal) -and $observed.settled -eq $true) {
            # Absent settles only when no PUT left the process (Planned: Dispatched is flushed before it) or when the
            # operator attests the create never took effect. Neither a bare 404 nor a failed or unanswered operation
            # excludes a delayed create.
            $never = [string]::Equals($result, 'Planned', [StringComparison]::Ordinal)
            $vouched = $null -ne $Attested -and $Attested.Contains([string]$intent.operationId)
            if (-not ($never -or $vouched)) {
                Stop-VLiteS8Cleanup 'unresolved' "$($intent.operationId) is $result and reads absent, but nothing shows its create never took effect: a bare 404 cannot exclude a delayed create. Once ARM's activity log shows no create of it took effect, rerun with -AttestAbsent $($intent.operationId)"
            }
            $changes = @{ result = 'Absent'; cleanupState = 'Confirmed'
                cleanupReceiptHash = (Get-VLiteS8Sha256 ([Text.Encoding]::UTF8.GetBytes((ConvertTo-VLiteS8Canonical $observed)))) }
            if ($null -eq $intent.endedAtUtc) { $changes.endedAtUtc = [DateTimeOffset]::UtcNow.ToString('o') }
            Update-VLiteS8LedgerOperation $intent $changes $Persist
            if ($never) { $summary.settledAbsent++ } else { $summary.attestedAbsent = @($summary.attestedAbsent) + @([string]$intent.operationId) }
            continue
        }
        $null = Resolve-VLiteS8Operation $Plan $intent (New-VLiteS8WaitedReadTransport $Transport $intent.resourceId) $Persist -Settle
        if (-not [string]::Equals([string]$intent.result, 'Confirmed', [StringComparison]::Ordinal)) {
            Stop-VLiteS8Cleanup 'unresolved' "$($intent.operationId) reads $($intent.result)"
        }
        $summary.confirmed++
    }
    return $summary
}

function Test-VLiteS8CleanupSettled($Ledger) {
    # operationsSettled: every create resolved, Confirmed or Absent, and none foreign. An interrupted delete keeps its
    # record Confirmed until Remove-VLiteS8Run reconciles it.
    foreach ($intent in $Ledger) {
        $result = [string]$intent.result
        if ((-not [string]::Equals($result, 'Confirmed', [StringComparison]::Ordinal) -and -not [string]::Equals($result, 'Absent', [StringComparison]::Ordinal)) -or
            [string]::Equals([string]$intent.ownershipProof, 'foreign', [StringComparison]::Ordinal)) { return $false }
    }
    return $true
}

function Assert-VLiteS8CleanupAbsences($Ledger, [scriptblock]$Transport) {
    # After Remove-VLiteS8Run: every Absent record reads absent now, whether a confirmed delete or a create settled
    # Absent made it so. Remove-VLiteS8Run skips an Absent record and its inventory admits a ledgered ID, so a create
    # settled Absent that materialized later would otherwise pass a rerun as done over a billed resource. One exact GET
    # each, which waits out a create or delete in progress and polls no saved operation.
    foreach ($intent in @($Ledger)) {
        if (-not [string]::Equals([string]$intent.result, 'Absent', [StringComparison]::Ordinal)) { continue }
        $observed = Invoke-VLiteS8Transport Transport $Transport @{ action = 'GetExact'; id = $intent.resourceId; settle = $true }
        if (-not [string]::Equals([string]$observed.id, [string]$intent.resourceId, [StringComparison]::Ordinal)) {
            Stop-VLiteS8Cleanup 'foreign' "$($intent.operationId): another resource's readback"
        }
        if (-not [string]::Equals([string]$observed.status, 'Absent', [StringComparison]::Ordinal)) {
            Stop-VLiteS8Cleanup 'unresolved' "$($intent.operationId) was settled Absent but reads present"
        }
    }
}

function Test-VLiteS8CleanupPinsSettled($Plan) {
    # pinsSettled, derived: a pin is a reader's write (the product keeps reader pins in s8-authority), and nothing in the
    # run can hold one when its plan has no reader identity, app or grant (decision 32). A reference to the run in a
    # retained shared store is Remove-VLiteS8Run's to refuse: its inventory requires no route or shared reference.
    foreach ($entry in @($Plan.resources)) { if ([string]::Equals([string]$entry.role, 'rd', [StringComparison]::Ordinal)) { return $false } }
    foreach ($grant in @($Plan.grants)) { if ([string]::Equals([string]$grant.assigneeRole, 'rd', [StringComparison]::Ordinal)) { return $false } }
    return $true
}

function New-VLiteS8RemovalRecorder([scriptblock]$Persist, [Collections.Generic.List[string]]$Removed) {
    # Remove-VLiteS8Run's ledger writer, recording each resource whose delete it confirms, in the order confirmed: it
    # sets cleanupState Confirmed only there (Confirm-VLiteS8Deletion, after the absence check), so a delete an earlier
    # cleanup left in flight counts once it is reconciled.
    return {
        param($Entry)
        $null = & $Persist $Entry
        if ([string]::Equals([string]$Entry.cleanupState, 'Confirmed', [StringComparison]::Ordinal)) { $Removed.Add([string]$Entry.resourceId) }
    }.GetNewClosure()
}

function Get-VLiteS8CleanupAllowance($Plan) {
    # Phase 2's limits.cleanupSeconds, in any form New-VLiteS8Plan admits (a positive finite int, long, decimal or
    # double); protocol section 9's 2 h otherwise.
    $value = $null
    if ($Plan -is [Collections.IDictionary] -and $Plan['limits'] -is [Collections.IDictionary]) { $value = $Plan['limits']['cleanupSeconds'] }
    if (($value -is [int] -or $value -is [long] -or $value -is [decimal] -or $value -is [double]) -and
        -not [double]::IsNaN([double]$value) -and -not [double]::IsInfinity([double]$value) -and $value -gt 0) { return $value }
    return [long]$script:VLiteS8CleanupSeconds
}

function Invoke-VLiteS8Cleanup {
    # Ruling 5: cleanup of a stopped run, phase 1's or phase 2's, from its files (module header). Returns what it did and
    # throws its refusal. A cleanup past its allowance is recorded, never cut short: stopping one would leave billed
    # resources. A rerun of a cleanup that stopped continues it; a rerun of the campaign takes a new run ID (ruling 13).
    param($Plan, [string]$LedgerPath, [string]$BaselinePath, [scriptblock]$Transport, $Export, [string]$EvidenceDirectory,
        [string]$ReceiptPath, [string[]]$AttestAbsent, [switch]$ProcessesStopped, [switch]$HandlesClosed,
        [scriptblock]$Clock = { [DateTimeOffset]::UtcNow })
    $started = & $Clock
    $phase = Get-VLiteS8CleanupPhase $Plan
    $missing = @(foreach ($pair in @(@('processesStopped', $ProcessesStopped.IsPresent), @('handlesClosed', $HandlesClosed.IsPresent))) {
        if (-not $pair[1]) { $pair[0] }
    })
    if ($missing.Count) { Stop-VLiteS8Cleanup 'attestation' "$($missing -join ', '): each is given only once it is checked" }
    $pins = Test-VLiteS8CleanupPinsSettled $Plan
    if (-not $pins) { Stop-VLiteS8Cleanup 'pins' 'the plan has a reader, whose pins cleanup cannot settle; decision 32 plans none' }
    if ($null -eq $Transport) { Stop-VLiteS8Cleanup 'transport' 'no Azure transport' }
    $directory = Assert-VLiteS8CleanupDirectory $EvidenceDirectory
    $ledgerFile = Assert-VLiteS8ExternalPath $LedgerPath 'ledger' -MustExist
    # The bytes the local export keeps; processesStopped and handlesClosed mean nothing else writes the file, and cleanup
    # only appends to it, so they stay a prefix of the ledger.
    $ledgerBytes = [IO.File]::ReadAllBytes($ledgerFile)
    $ledger = Read-VLiteS8Ledger $ledgerFile $Plan
    $attested = Assert-VLiteS8CleanupAttestations $ledger $AttestAbsent
    $baselineFile = Assert-VLiteS8ExternalPath $BaselinePath 'baseline' -MustExist
    $baselineBytes = [IO.File]::ReadAllBytes($baselineFile)
    $baseline = Read-VLiteS8BaselineFile $baselineFile $Plan
    $receiptBytes = $null
    if (-not [string]::IsNullOrEmpty($ReceiptPath)) {
        if (-not [string]::Equals($phase, 'image', [StringComparison]::Ordinal)) { Stop-VLiteS8Cleanup 'receipt' 'phase 2 reads its receipt from its inputs' }
        $receiptBytes = Read-VLiteS8CleanupReceipt $ReceiptPath $Plan $baselineBytes $ledger
    }
    if (Test-VLiteS8EvidenceExportRequired -Plan $Plan -Ledger $ledger -EvidenceDirectory $directory) {
        if ($null -eq $Export) {
            Stop-VLiteS8Cleanup 'export-missing' 'the run actor''s evidence grant read back, so s8-evidence may hold evidence: export it into the evidence folder first (Export-VLiteS8Evidence) and pass its result as -Export'
        }
        $exported = Test-VLiteS8ExportResult $Plan $Export $directory
    } elseif ($null -ne $Export) {
        Stop-VLiteS8Cleanup 'export-unexpected' 'nothing could have written s8-evidence, so the local export stands for it: -Export is passed only when Test-VLiteS8EvidenceExportRequired holds'
    } else {
        $exported = Get-VLiteS8LocalExport $phase $Plan $directory (Get-VLiteS8LocalExportFiles $ledgerBytes $baselineBytes $receiptBytes)
    }
    $persist = New-VLiteS8LedgerWriter $ledgerFile
    $removed = [Collections.Generic.List[string]]::new()
    $recorder = New-VLiteS8RemovalRecorder $persist $removed
    $resolved = Resolve-VLiteS8CleanupLedger $Plan $ledger $Transport $persist $attested
    $preconditions = [ordered]@{ planSha256 = $Plan.planSha256; evidenceExported = $true; evidenceManifestSha256 = $exported.manifestSha256
        processesStopped = $ProcessesStopped.IsPresent; handlesClosed = $HandlesClosed.IsPresent; pinsSettled = $pins
        operationsSettled = (Test-VLiteS8CleanupSettled $ledger) }
    Remove-VLiteS8Run $Plan $ledger $baseline $Transport $preconditions $recorder
    Assert-VLiteS8CleanupAbsences $ledger $Transport
    $ended = & $Clock
    # Whole seconds are reported; the allowance is compared with the exact time.
    $elapsed = ($ended - $started).TotalSeconds
    $allowance = Get-VLiteS8CleanupAllowance $Plan
    return [ordered]@{ phase = $phase; runId = $Plan.runId; planSha256 = $Plan.planSha256; export = $exported
        preconditions = $preconditions; resolved = $resolved; records = $ledger.Count; removed = $removed.ToArray()
        allowanceSeconds = $allowance; elapsedSeconds = [long][Math]::Floor($elapsed); withinAllowance = ([double]$elapsed -le [double]$allowance) }
}

function Test-VLiteS8ImagePostflight {
    # Phase 1's postflight after a phase-1-only stop (ruling 5): read-only, as -Mode Postflight, over phase 1's plan, its
    # ledger and baseline, and the receipt when phase 1 wrote one. Returns Test-VLiteS8Postflight's counts and throws its
    # refusal; -Counter counts the reads its read-only transport passes. Phase 1's plan names no run actor, and its ledger
    # holds only the registry, which binds no principal, so Test-VLiteS8Postflight reads no principal's assignments; the
    # baseline's zero role assignments at or under the group still hold.
    param($Plan, [string]$LedgerPath, [string]$BaselinePath, [string]$ReceiptPath, [scriptblock]$Transport,
        [hashtable]$Counter = @{ calls = 0 })
    if (-not [string]::Equals((Get-VLiteS8CleanupPhase $Plan), 'image', [StringComparison]::Ordinal)) {
        Stop-VLiteS8Cleanup 'plan' 'phase 1''s postflight takes phase 1''s plan; phase 2''s is -Mode Postflight'
    }
    if ($null -eq $Transport) { Stop-VLiteS8Cleanup 'transport' 'no Azure transport for phase 1''s postflight' }
    $ledger = Read-VLiteS8Ledger $LedgerPath $Plan
    $baselineFile = Assert-VLiteS8ExternalPath $BaselinePath 'baseline' -MustExist
    $baselineBytes = [IO.File]::ReadAllBytes($baselineFile)
    $baseline = Read-VLiteS8BaselineFile $baselineFile $Plan
    if (-not [string]::IsNullOrEmpty($ReceiptPath)) { $null = Read-VLiteS8CleanupReceipt $ReceiptPath $Plan $baselineBytes $ledger }
    return (Test-VLiteS8Postflight $Plan $baseline $ledger (New-VLiteS8ReadOnlyTransport $Transport $Counter))
}

function Resolve-VLiteS8CleanupTransport($Plan, [scriptblock]$Transport, [scriptblock]$Send) {
    # Exactly one of them: an injected transport, or an ARM sender the transport is built over from the plan's exact IDs.
    if ($null -ne $Transport -and $null -ne $Send) { Stop-VLiteS8Cleanup 'transport' 'both -Transport and -Send' }
    if ($null -ne $Send) { return (New-VLiteS8PlanTransport $Plan $Send) }
    if ($null -eq $Transport) { Stop-VLiteS8Cleanup 'transport' 'neither -Transport nor -Send' }
    return $Transport
}

function Invoke-VLiteS8CleanupMode {
    # Invoke-VLiteS8Cleanup over the inputs: status S8_CLEANUP_DONE with its result, or S8_REFUSED with the refusal and
    # the plan's phase, run and hash when it got that far, and the ARM calls made.
    param($Inputs, [string]$InputRoot, [scriptblock]$Transport, [scriptblock]$Send, [string]$LedgerPath, [string]$BaselinePath,
        [string]$EvidenceDirectory, [string]$ReceiptPath, $Export, [string[]]$AttestAbsent, [switch]$ProcessesStopped,
        [switch]$HandlesClosed, [scriptblock]$Clock = { [DateTimeOffset]::UtcNow })
    $counter = @{ calls = 0 }
    $result = @{ status = 'S8_REFUSED'; qualification = 'INCOMPLETE'; azureCalls = 0; reasons = @(); cleanup = [ordered]@{} }
    try {
        $plan = Get-VLiteS8CleanupPlan $Inputs $InputRoot
        $result.cleanup = [ordered]@{ phase = (Get-VLiteS8CleanupPhase $plan); runId = $plan.runId; planSha256 = $plan.planSha256 }
        $base = Resolve-VLiteS8CleanupTransport $plan $Transport $Send
        $result.cleanup = Invoke-VLiteS8Cleanup -Plan $plan -LedgerPath $LedgerPath -BaselinePath $BaselinePath -Transport (New-VLiteS8CountingTransport $base $counter) `
            -Export $Export -EvidenceDirectory $EvidenceDirectory -ReceiptPath $ReceiptPath -AttestAbsent $AttestAbsent `
            -ProcessesStopped:$ProcessesStopped -HandlesClosed:$HandlesClosed -Clock $Clock
        $result.status = 'S8_CLEANUP_DONE'
    } catch { $result.reasons = @($_.Exception.Message) }
    $result.azureCalls = $counter.calls
    return $result
}

function Invoke-VLiteS8ImagePostflightMode($Inputs, [string]$InputRoot, [scriptblock]$Transport, [string]$LedgerPath,
    [string]$BaselinePath, [string]$ReceiptPath, [scriptblock]$Send) {
    # Test-VLiteS8ImagePostflight over phase 1's inputs, shaped as -Mode Postflight's result.
    $counter = @{ calls = 0 }
    $result = @{ status = 'S8_REFUSED'; qualification = 'INCOMPLETE'; azureCalls = 0; reasons = @() }
    try {
        $plan = Get-VLiteS8CleanupPlan $Inputs $InputRoot
        $result.postflight = Test-VLiteS8ImagePostflight -Plan $plan -LedgerPath $LedgerPath -BaselinePath $BaselinePath -ReceiptPath $ReceiptPath `
            -Transport (Resolve-VLiteS8CleanupTransport $plan $Transport $Send) -Counter $counter
        $result.status = 'S8_POSTFLIGHT_CLEAN'
    } catch { $result.reasons = @($_.Exception.Message) }
    $result.azureCalls = $counter.calls
    return $result
}
