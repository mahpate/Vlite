#Requires -Version 5.1
<#
DD-009 S8 phase 2's foundation (C3: the coordinator's rulings (i) and (ii) on foundation conflict (a), 2026-12-04).

After the checkpoint (s8-checkpoint.ps1) has retained the foundation's inputs, phase 2 checks the platform and, with
the producer policy approval, takes the foundation packet (New-VLiteS8C4Foundation, s8-c4-evidence.ps1) over them.
The three image facts the h-wiring conflict lacked each have a source:
- binary_sha256 is the phase-1 receipt's (vlite.s8-image-receipt/3), which the plan carries as image.binarySha256. The
  admitted capacity file's platform.binary_sha256 must equal it.
- platform is the admitted capacity file's (G's mode (a)): linux and x86_64, with the filesystem the capacity probe
  measured at the writer image root, in packet B's grammar. An overlay filesystem is refused (ruling (i)): it means
  /data is not the EmptyDir volume, so the writer's drift check at its start could not hold. Every run checks this at
  the checkpoint, a rehearsal too, so a rehearsal on ACA tells whether its EmptyDir reports overlay.
- phase1_plan and phase2_plan are the two plans' exact canonical bytes (ruling (ii)). image.phase1Inputs is phase 1's
  manifest, which hashes to the receipt's phase1PlanSha256; the s8-inputs hash to the plan's planSha256. The checkpoint
  retains both.
directory_id is the run actor's ARM token tid. The binding builder requires every identity's readback to name it as
its tenantId (the coordinator's ruling, 2026-12-04).

The packet's reads go through the transport's GET-only ReadRaw, whose admission is exactly the C4 request matrix and its
$skiptoken continuations. Its objects are published create-only in the run's evidence container, so bytes the checkpoint
already retained (the ledger, an identity's readback) are read back and reused, never replaced. A packet that is not
CANDIDATE stops phase 2 with its result and its finding codes. A CANDIDATE packet stops it too, after it is retained:
the campaign after the foundation is B-POLICY's wiring (decision 41).

This module runs after the seed step, and reads no lineage (decision 35(h) ruling 3; qualify-disposable-writer.test.ps1
pins its reader list as empty).
#>

# qualify-disposable-writer.ps1 loads this module, so it is imported only when this loads alone.
if (-not (Test-Path Function:\Invoke-VLiteS8PhaseTwo)) { . (Join-Path $PSScriptRoot 'qualify-disposable-writer.ps1') }

$script:VLiteS8CapacityMissing = 'the writer image''s capacity file was not admitted in this run, so the foundation''s platform has no source (foundation ruling (ii)); phase 2 stops at the checkpoint'
$script:VLiteS8PlatformRefusal = 'the admitted capacity file''s platform is not linux and x86_64 with a filesystem in packet B''s grammar; phase 2 stops at the checkpoint'
$script:VLiteS8OverlayRefusal = 'the capacity probe measured an overlay filesystem at the writer image root, so /data is not the EmptyDir volume (foundation ruling (i)); phase 2 stops at the checkpoint'
$script:VLiteS8PlatformBinaryRefusal = 'the admitted capacity file''s platform.binary_sha256 is not the image receipt''s binary_sha256; phase 2 stops at the checkpoint'
$script:VLiteS8LedgerMoved = 'the ledger changed after the checkpoint retained it; the foundation is not produced'
$script:VLiteS8FoundationNotCandidate = 'the foundation packet is {0} ({1}); phase 2 stops before any request step'
$script:VLiteS8AfterFoundation = 'the foundation packet is CANDIDATE and retained; the campaign after it is B-POLICY''s wiring (decision 41), so phase 2 stops here'
# Packet B's filesystem grammar (s8-c4-evidence.ps1, the platform shape).
$script:VLiteS8FilesystemPattern = '\A[a-z0-9][a-z0-9._-]{0,63}\z'

function Get-VLiteS8FoundationPlatform($Capacity, [string]$BinarySha256) {
    # The binding's platform (G's mode (a)): the admitted capacity file's, as the capacity probe measured it at the
    # writer image root, for the receipt's binary. Returns its os, architecture and filesystem.
    if ($Capacity -isnot [Collections.IDictionary] -or -not $Capacity.Contains('platform')) { throw $script:VLiteS8CapacityMissing }
    $platform = $Capacity['platform']
    # Exactly the four fields: anything that is not a map has no keys here, so it refuses too.
    if (-not [string]::Equals((Get-VLiteS8SortedKeys $platform), 'architecture,binary_sha256,filesystem,os', [StringComparison]::Ordinal)) { throw $script:VLiteS8PlatformRefusal }
    foreach ($field in @('os', 'architecture', 'filesystem', 'binary_sha256')) { if ($platform[$field] -isnot [string]) { throw $script:VLiteS8PlatformRefusal } }
    if (-not [string]::Equals($platform['os'], 'linux', [StringComparison]::Ordinal)) { throw $script:VLiteS8PlatformRefusal }
    if (-not [string]::Equals($platform['architecture'], 'x86_64', [StringComparison]::Ordinal)) { throw $script:VLiteS8PlatformRefusal }
    if ($platform['filesystem'] -cnotmatch $script:VLiteS8FilesystemPattern) { throw $script:VLiteS8PlatformRefusal }
    if ([string]::Equals($platform['filesystem'], 'overlay', [StringComparison]::Ordinal)) { throw $script:VLiteS8OverlayRefusal }
    if (-not [string]::Equals($platform['binary_sha256'], $BinarySha256, [StringComparison]::Ordinal)) { throw $script:VLiteS8PlatformBinaryRefusal }
    return [ordered]@{ os = $platform['os']; architecture = $platform['architecture']; filesystem = $platform['filesystem'] }
}

function New-VLiteS8FoundationSend([scriptblock]$ArmGet) {
    # C4's Send over the transport's GET-only ReadRaw: the exact bytes, strictly decoded, so the collector retains the
    # octets ARM sent. Only a GET without a body reaches it.
    return {
        param([string]$Method, [string]$Path, [string]$Body, $Headers = $null)
        if (-not [string]::Equals($Method, 'GET', [StringComparison]::Ordinal) -or -not [string]::IsNullOrEmpty($Body)) { throw 's8_c4_refused: non-GET' }
        $read = & $ArmGet $Path
        if ($read -isnot [Collections.IDictionary] -or $read['status'] -isnot [int] -or $read['bytes'] -isnot [byte[]]) { throw 'malformed ARM response' }
        $text = $null
        try { $text = [Text.UTF8Encoding]::new($false, $true).GetString([byte[]]$read['bytes']) } catch { throw 'ARM response is not valid UTF-8' }
        return @{ StatusCode = [int]$read['status']; Body = $text; Headers = $read['headers'] }
    }.GetNewClosure()
}

function Get-VLiteS8FoundationOriginalTemplates($Baseline) {
    # The batch-62 audit (N2): the original app is held to the template projection the phase-1 baseline recorded,
    # which phase 2 admitted at its start, never to the run image. Keyed by its ID, which C4 compares ignoring case.
    $templates = [Collections.Specialized.OrderedDictionary]::new([StringComparer]::OrdinalIgnoreCase)
    $originalApp = $Baseline.safety.originalApp
    $templates[[string]$originalApp.id] = $originalApp.template
    return $templates
}

function New-VLiteS8FoundationExpected($Plan, $Inputs, $Result) {
    # Assert-VLiteS8C4Expected's inputs, each from the plan, the inputs, or what phase 2 observed and retained, then
    # the campaign binding built from them (built once, shared with D9 byte for byte).
    $ids = Get-VLiteS8RunIds $Plan.runId
    $workloads = Get-VLiteS8C4ExpectedWorkloads $Plan
    $identities = [Collections.Specialized.OrderedDictionary]::new([StringComparer]::OrdinalIgnoreCase)
    foreach ($role in $script:VLiteS8IdentityRoles) { $identities[$role] = $ids.identities[$role] }
    $expected = @{ runId = $Plan.runId; subscriptionId = $script:VLiteS8Subscription; resourceGroupId = $script:VLiteS8Root
        directoryId = $Result.runActor.directoryId; runActorObjectId = $Plan.runActor.objectId
        accountId = $ids.account; evidenceContainerId = $ids.containers['s8-evidence']
        containerIds = @(foreach ($name in $script:VLiteS8Containers) { $ids.containers[$name] })
        identities = $identities; apps = $workloads.apps; jobs = @($workloads.jobs); templates = $workloads.templates
        grants = @($Plan.grants); originals = @(foreach ($original in @($Plan.originals)) { $original.id })
        originalTemplates = (Get-VLiteS8FoundationOriginalTemplates $Result.baseline)
        imageDigest = $Plan.image.digest; binarySha256 = $Plan.image.binarySha256
        candidateCommit = $Inputs.candidateSha; harnessCommit = $Inputs.harnessSha; toolSha256 = $Plan.tools.vliteServer.sha256
        platform = $Result.platform; phase1Plan = $Result.checkpoint.phase1Plan; phase2Plan = $Result.checkpoint.phase2Plan }
    $expected.binding = New-VLiteS8C4CampaignBinding $expected $Result.product $Result.checkpoint.incarnations
    return $expected
}

function Invoke-VLiteS8Foundation($Plan, $Inputs, $Result, [string]$LedgerPath, [scriptblock]$ArmGet, $Retention) {
    # Decision 36(d): the foundation packet over the ledger the checkpoint retained, byte for byte, with its policy
    # approval and the seed's authorization. Returns its result, its finding codes, its reference and digest, and the
    # binding it is taken under.
    $bytes = [IO.File]::ReadAllBytes($LedgerPath)
    if (-not [string]::Equals((Get-VLiteS8Sha256 $bytes), [string]$Result.checkpoint.ledger.raw_sha256, [StringComparison]::Ordinal)) { throw $script:VLiteS8LedgerMoved }
    $expected = New-VLiteS8FoundationExpected $Plan $Inputs $Result
    $records = Get-VLiteS8LatestByResource (Read-VLiteS8Ledger $LedgerPath $Plan)
    # The collection shares the retention's refs cache, the run's (batch 80, ruling 1), so the live packets reuse its refs.
    $state = @{ Send = (New-VLiteS8FoundationSend $ArmGet); Publish = $Retention.Publish; Cache = $Retention.Cache }
    $packet = New-VLiteS8C4Foundation $state $expected $records $bytes $Result.checkpoint.policyApproval $Result.checkpoint.seedAuthorization
    $parsed = ConvertFrom-VLiteS8C4Packet $packet.Bytes $expected.binding
    $codes = [Collections.Generic.List[string]]::new()
    foreach ($finding in @($parsed.findings)) { if (-not $codes.Contains([string]$finding.code)) { $codes.Add([string]$finding.code) } }
    return [ordered]@{ result = $parsed.result; codes = @($codes.ToArray()); packet = $packet.Ref; digest = $packet.Digest; binding = $expected.binding }
}

function Assert-VLiteS8FoundationCandidate($Foundation) {
    # Only a CANDIDATE foundation lets a campaign go on; any other result stops phase 2, naming its finding codes.
    if (-not [string]::Equals([string]$Foundation.result, 'CANDIDATE', [StringComparison]::Ordinal)) {
        $codes = 'no findings'
        if (@($Foundation.codes).Count -gt 0) { $codes = @($Foundation.codes) -join ', ' }
        throw ($script:VLiteS8FoundationNotCandidate -f $Foundation.result, $codes)
    }
}
