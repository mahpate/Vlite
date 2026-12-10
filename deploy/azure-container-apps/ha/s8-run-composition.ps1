#Requires -Version 5.1
<#
DD-009 S8 -Mode Run's composition (batch 74; dd009-s8-run-composition.md section 4.2, steps C1 to C6, with the
coordinator's rulings Q1 to Q13). After phase 2's planned stop at a CANDIDATE foundation, it composes S2's campaign
(Invoke-VLiteS8Campaign, s8-campaign.ps1): its Context from phase 2's result, and its eleven seams and Retention over
Run's transport and senders. QDW's Run calls it once and writes its record as campaign.json.

Invoke-VLiteS8RunComposition ...        -> the campaign's result: Record, filled as the composition and campaign go
Assert-VLiteS8RunCompositionWired       -> every function the composition and the replay call, each with the parameters
                                           they pass it by name; else `s8_run_refused: not wired: <names>`
Get-VLiteS8RunCompositionCommands Plan  -> the requests the composition adds to the campaign's, for Plan and the scope

The steps, each recorded in Record.composition as it is reached:
- C0, before anything is sent, exactly these checks: no sender, gate, clock or sleep is defaulted (a missing sender
  would be a live one); W1b's and W1a's bytes are given; -Landed and -NotBeforeUtc pass the campaign's own checks
  (New-VLiteS8CampaignRows and ConvertTo-VLiteS8CampaignTime, whose refusals pass through as theirs); phase 2's result
  holds its plan, ledger, checkpoint, capacity references and product half, and a CANDIDATE foundation whose binding
  New-VLiteS8FoundationExpected rebuilds exactly; the inputs' installation and scope are the binding's; the capture, the
  inputs' candidate and the binding name one commit; the active window, drv's replicaTimeout (1 to 6900 s) and the
  window's UTC start are in form; the ledger file exists; and the run's own phase-1 receipt (batch 81, run D's finding:
  the inputs' image.receipt record, its path under -InputRoot, Run's run folder, and its SHA-256) is the receipt Image
  wrote for this binding (Read-VLiteS8RunCompositionImageReceipt): canonical v3, exactly the bytes
  ConvertTo-VLiteS8ImageReceiptBytes writes (no BOM, no trailing LF), its schema the product's and its run, candidate,
  image digest and binary the binding's, each compared ordinally, for linux/amd64; else `image receipt`, `image receipt:
  not canonical` or `image receipt: <member>`. The active window is -ActiveSeconds, the one Run floored at
  R7 for its gate (batch 74 B2): an integer from 1 to 28800 s, any other value refused and never rounded here. The
  inputs' limits.activeSeconds is not read again. Then the six campaign seams are built
  (New-VLiteS8CampaignSeams, which refuses any transport but Run's). The campaign's own input check
  (Assert-VLiteS8CampaignInputs: phase 2's seed window, transfer report and seed receipt, and CR-I8-2's route) runs at
  C6, before its first call.
- C1, gate `producers`: W3's three prerequisites and W2's S7Evidence over a fresh replay of the verified capture
  (s8-github-replay.ps1), retained through the run's evidence publishers, the raw log through the -Log one.
- C2: W1b's bytes, the archive target and the campaign binding, retained. The archive target is drv's projected
  archive-target-g1 (Get-VLiteS8TargetValue with drv's client ID), whose SHA-256 must be the binding's
  archive_target_digest (Q6): w0's projection, or the bytes with a trailing LF, refuse. Then W7 (batch 81, DD-009
  decision 41): C0's receipt, its exact bytes, published create-only at its fixed name receipts/v1/image.json (W1b's
  locators.image_receipt) through the fixed-name publisher, where G's runtime() reads it at D9; an answer that is no
  ETag refuses `image receipt etag`. Record.composition.imageReceipt keeps its name, raw SHA-256 and ETag, as a request
  step's record does. A Rehearsal never runs the composition, so never publishes W7.
- C3: the foundation read back from s8-evidence, two exact GETs (Q12): the packet, whose tagged digest must be phase
  2's, then its ledger. A refusal there is `foundation readback: <what refused>`, the store's own message kept (it drops
  its sender's unread, so no token or URL reaches it). WP-B1 (the checkpoint's seed authorization and the approval's
  typed digest, section 2.6), C4 (the packet, its digests and W1a's approval) and the capacity references, then the D9
  candidate. Its window (Q7):
  valid from now - 300 s, expiring at the window's end + drv's replicaTimeout + 300 s, and never longer than
  (28800 + 6900 + 600) s.
- C4, gate `successor`: w0's FQDN from its app (ArmGet, retained; no answer, 408, 429 or 5xx is read again 15 s later,
  three GETs in all), and the audience from documents['backend-trust'] (Q5). The campaign checks the route (CR-I8-2).
- C5: the request step, its output reader, the live C4 collector in its two shapes, and the D9 step, whose request step
  takes gate `d9-attempt` before each attempt (Q8); and the Context. D9 records an attempt as `started` before its
  request step runs, so a stop at that gate leaves the attempt `started` with no n or job: nothing was published.
- C6, gate `campaign`: the campaign, with Record as its Result.

A refusal before the campaign is `s8_run_composition_refused: <rule>`; a gate's stop, the producers', the replay's, the
candidate's and the campaign's refusals and stops pass through as theirs. Record.composition.stop keeps the message.
#>
if (-not (Test-Path Function:\Invoke-VLiteS8PhaseTwo)) { . (Join-Path $PSScriptRoot 'qualify-disposable-writer.ps1') }
if (-not (Test-Path Function:\New-VLiteS8CampaignSeams)) { . (Join-Path $PSScriptRoot 's8-campaign-seams.ps1') }
if (-not (Test-Path Function:\Invoke-VLiteS8D9Step)) { . (Join-Path $PSScriptRoot 's8-d9-step.ps1') }
if (-not (Test-Path Function:\Invoke-VLiteS8GitHubReplayProducers)) { . (Join-Path $PSScriptRoot 's8-github-replay.ps1') }

# The gates the composition takes itself, by name (the CI child's suite pins Run's whole gate sequence with them).
$script:VLiteS8RunCompositionGates = @('producers', 'successor', 'campaign', 'd9-attempt')
# Section 2.6: WP-B1's approval, the product's APPROVAL constant (d9_readers/wp_b1_tests.rs), its exact ASCII bytes.
$script:VLiteS8RunCompositionApproval = '{"schema":"vlite.seed-no-readers-approval/1","mode":"absent"}'
# C0: the longest active window, in whole seconds (8 h). Run's R7 refuses a longer floor first, before any Azure call.
$script:VLiteS8RunCompositionActiveMax = [long]28800
# Q7: the candidate's window, in milliseconds: its skew each side, and its longest span, (28800 + 6900 + 600) s.
$script:VLiteS8RunCompositionSkewMs = [long]300000
$script:VLiteS8RunCompositionMaxSpanMs = [long]36300000
# Q5: w0's app read, up to three GETs 15 s apart.
$script:VLiteS8RunCompositionSuccessorReads = 3
$script:VLiteS8RunCompositionSuccessorSeconds = 15
$script:VLiteS8RunCompositionArtifact = @('name', 'raw_sha256', 'byte_length', 'media_type', 'retention_revision')
# Batch 81 (run D's finding: G's runtime() refused "D9 image receipt (W7) is not retained"): W7's fixed name, W1b's
# locators.image_receipt, where G reads it (trusted_invocation_live_s2.rs), and the receipt schema the product reads
# (d9_readers/runtime.rs IMAGE_RECEIPT_SCHEMA). The suite pins both to the committed sources.
$script:VLiteS8RunCompositionImageReceiptName = 'receipts/v1/image.json'
$script:VLiteS8RunCompositionImageReceiptSchema = 'vlite.s8-image-receipt/3'
# Every function the composition and the replay call that another module defines, with the parameters they pass it by
# name (none for a positional call). The suite derives this table from both modules' syntax trees and pins it.
$script:VLiteS8RunCompositionNeeds = [ordered]@{
    'Assert-VLiteS8EvidenceFileAdmitted' = @('Folder', 'Path')
    'Assert-VLiteS8ExternalPath' = @('MustExist')
    'ConvertFrom-VLiteS8C4Packet' = @()
    'ConvertFrom-VLiteS8CampaignSeamDocument' = @()
    'ConvertFrom-VLiteS8Json' = @()
    'ConvertTo-VLiteS8C4Canonical' = @()
    'ConvertTo-VLiteS8CampaignTime' = @()
    'ConvertTo-VLiteS8Canonical' = @()
    'ConvertTo-VLiteS8ImageReceiptBytes' = @()
    'Get-VLiteS8ArmExactPath' = @()
    'Get-VLiteS8C4CanonicalBytes' = @()
    'Get-VLiteS8C4Tagged' = @()
    'Get-VLiteS8D9QueryUrls' = @()
    'Get-VLiteS8EvidenceTarget' = @()
    'Get-VLiteS8EvidenceUrl' = @()
    'Get-VLiteS8FoundationScanList' = @()
    'Get-VLiteS8LatestByResource' = @()
    'Get-VLiteS8PublishCommands' = @()
    'Get-VLiteS8RunIds' = @()
    'Get-VLiteS8S7Expectation' = @()
    'Get-VLiteS8Sha256' = @()
    'Get-VLiteS8TargetValue' = @()
    'Invoke-VLiteS8Campaign' = @('Context', 'Seams', 'Result')
    'Invoke-VLiteS8D9Prerequisites' = @('Policy', 'HeadSha', 'RunId', 'Attempt', 'Sender', 'Publish', 'PublishLog', 'Resolver', 'Clock')
    'Invoke-VLiteS8D9Step' = @('Plan', 'Ledger', 'Candidate', 'Binding', 'Retention', 'CollectLive', 'Publish', 'Transport', 'Persist',
        'Channel', 'RequestStep', 'Result')
    'Invoke-VLiteS8RequestStep' = @('Plan', 'Ledger', 'Step', 'Values', 'Binding', 'Publish', 'Transport', 'Persist', 'ReadOutput')
    'Invoke-VLiteS8S7Provenance' = @('Policy', 'Kind', 'HeadSha', 'RunId', 'Attempt', 'Sender', 'Publish', 'PublishLog', 'Resolver', 'Clock')
    'New-VLiteS8ArmCommand' = @()
    'New-VLiteS8C4Artifact' = @()
    'New-VLiteS8C4Live' = @()
    'New-VLiteS8C4Retention' = @()
    'New-VLiteS8C4SeedPreflightStage' = @()
    'New-VLiteS8CampaignRows' = @()
    'New-VLiteS8CampaignSeams' = @('Transport', 'LogChannel', 'Plan', 'Retention')
    'New-VLiteS8D9Candidate' = @('Binding', 'ArchiveTarget', 'Capacity', 'S7', 'Prerequisites', 'WpB1', 'C4', 'AcceptorPolicy',
        'AcceptorPolicyBytes', 'ProducerPolicyBytes', 'ValidFrom', 'Expires', 'Clock')
    'New-VLiteS8EvidenceFixedPublisher' = @()
    'New-VLiteS8EvidencePublisher' = @('Log')
    'New-VLiteS8FoundationExpected' = @()
    'New-VLiteS8FoundationSend' = @()
    'New-VLiteS8LedgerWriter' = @()
    'New-VLiteS8LogChannel' = @()
    'New-VLiteS8RawReader' = @()
    'New-VLiteS8UrlCommand' = @()
    'Read-VLiteS8EvidenceObject' = @()
    'Read-VLiteS8Ledger' = @()
    'Read-VLiteS8RecordBytes' = @()
    'Read-VLiteS8StepOutput' = @()
    'Write-VLiteS8EvidenceFile' = @('Directory', 'Name', 'Bytes')
}

function Stop-VLiteS8RunComposition([string]$Rule) {
    throw "s8_run_composition_refused: $Rule"
}

function Assert-VLiteS8RunCompositionWired {
    # R1 (Run's wiring check): each function above is loaded, with each parameter passed to it by name.
    $missing = [Collections.Generic.List[string]]::new()
    foreach ($name in @($script:VLiteS8RunCompositionNeeds.Keys)) {
        if (-not (Test-Path -LiteralPath "Function:\$name")) { $missing.Add([string]$name); continue }
        $parameters = (Get-Command -Name $name -CommandType Function).Parameters
        foreach ($parameter in @($script:VLiteS8RunCompositionNeeds[$name])) {
            if (-not $parameters.ContainsKey($parameter)) { $missing.Add("$name -$parameter") }
        }
    }
    if ($missing.Count -gt 0) { throw ('s8_run_refused: not wired: ' + ($missing -join ', ')) }
}

function Get-VLiteS8RunCompositionMember($Map, [string]$Name) {
    # One member under its exact name. The shared JSON reader's maps match names without case.
    if ($Map -isnot [Collections.IDictionary]) { return $null }
    foreach ($key in @($Map.get_Keys())) {
        if ($key -is [string] -and [string]::Equals($key, $Name, [StringComparison]::Ordinal)) { return $Map[$key] }
    }
    return $null
}

function Copy-VLiteS8RunCompositionRef($Ref, [string]$Rule) {
    # An ArtifactRef's five members, in a new map: nothing the composition hands on aliases phase 2's result.
    $copy = [ordered]@{}
    if ($Ref -isnot [Collections.IDictionary] -or $Ref.get_Count() -ne $script:VLiteS8RunCompositionArtifact.Count) { Stop-VLiteS8RunComposition $Rule }
    foreach ($name in $script:VLiteS8RunCompositionArtifact) {
        $value = Get-VLiteS8RunCompositionMember $Ref $name
        if ($null -eq $value) { Stop-VLiteS8RunComposition $Rule }
        $copy[$name] = $value
    }
    return $copy
}

function Get-VLiteS8RunCompositionNow([scriptblock]$Clock) {
    $now = $null
    try { $now = & $Clock } catch { $now = $null }
    if ($now -isnot [DateTime] -or [int]$now.Kind -ne [int][DateTimeKind]::Utc) { Stop-VLiteS8RunComposition 'clock' }
    return $now
}

function Get-VLiteS8RunCompositionArchiveTarget($Plan, $Binding) {
    # Q6: drv's projected archive-target-g1, exactly as its secret carries it (s8-secrets.ps1), whose SHA-256 the binding's
    # archive_target_digest must name.
    $bytes = $null
    try {
        $document = $Plan['documents']['archive-target'].json
        $bytes = [Text.UTF8Encoding]::new($false, $true).GetBytes((Get-VLiteS8TargetValue $document ([string]$Binding.principals.drv.client_id)))
    } catch { $bytes = $null }
    if ($null -eq $bytes -or -not [string]::Equals((Get-VLiteS8Sha256 $bytes), [string]$Binding.archive_target_digest.value, [StringComparison]::Ordinal)) {
        Stop-VLiteS8RunComposition 'archive target'
    }
    return ,$bytes
}

function Read-VLiteS8RunCompositionImageReceipt([string]$InputRoot, $Inputs, $Binding) {
    # Batch 81 (run D's finding; DD-009 decision 41, dd009-d9-v1.md's W7): the run's own phase-1 receipt, the record Image
    # wrote and R7 checked (the inputs' image.receipt, under the run folder, by its SHA-256). Its exact bytes must be
    # canonical v3, as ConvertTo-VLiteS8ImageReceiptBytes writes them (no BOM, no trailing LF), and the receipt of this
    # binding's image: the product's schema, the binding's run, candidate, image digest and binary, each compared
    # ordinally, for linux/amd64. Returns those bytes, which C2 publishes as W7.
    $bytes = $null
    try {
        if ([string]::IsNullOrWhiteSpace($InputRoot)) { throw 'no run folder' }
        $record = Get-VLiteS8RunCompositionMember (Get-VLiteS8RunCompositionMember $Inputs 'image') 'receipt'
        $bytes = Read-VLiteS8RecordBytes $InputRoot $record 'image.receipt'
    } catch { Stop-VLiteS8RunComposition 'image receipt' }
    $receipt = $null; $canonical = $null
    try {
        $receipt = ConvertFrom-VLiteS8Json ([Text.UTF8Encoding]::new($false, $true).GetString($bytes))
        $canonical = ConvertTo-VLiteS8ImageReceiptBytes $receipt
    } catch { Stop-VLiteS8RunComposition 'image receipt: not canonical' }
    if (-not [string]::Equals((Get-VLiteS8Sha256 $canonical), (Get-VLiteS8Sha256 $bytes), [StringComparison]::Ordinal)) {
        Stop-VLiteS8RunComposition 'image receipt: not canonical'
    }
    foreach ($pair in @(@('schema', $script:VLiteS8RunCompositionImageReceiptSchema), @('runId', (Get-VLiteS8RunCompositionMember $Binding 'run_id')),
            @('candidateSha', (Get-VLiteS8RunCompositionMember $Binding 'candidate_commit')), @('digest', (Get-VLiteS8RunCompositionMember $Binding 'image_digest')),
            @('binary_sha256', (Get-VLiteS8RunCompositionMember $Binding 'binary_sha256')), @('platform', 'linux/amd64'))) {
        # The member as the reader holds it, under its exact name: neither another case nor a one-element array (which a
        # function's return would unroll into its string) is taken for it.
        $value = $null
        if ($receipt -is [Collections.IDictionary]) {
            foreach ($key in @($receipt.get_Keys())) {
                if ($key -is [string] -and [string]::Equals($key, [string]$pair[0], [StringComparison]::Ordinal)) { $value = $receipt[$key] }
            }
        }
        if ($value -isnot [string] -or -not [string]::Equals($value, $pair[1], [StringComparison]::Ordinal)) {
            Stop-VLiteS8RunComposition "image receipt: $($pair[0])"
        }
    }
    return ,$bytes
}

function Get-VLiteS8RunCompositionWindow([long]$NowMs, [DateTime]$WindowStartUtc, [long]$ActiveSeconds, [long]$ReplicaTimeout) {
    # Q7: valid from now - 300 s; expiring at the window's end + drv's replicaTimeout + 300 s; at most 36300 s long.
    $end = [long][DateTimeOffset]::new($WindowStartUtc).ToUnixTimeMilliseconds() + [long]$ActiveSeconds * 1000
    $from = [long]$NowMs - $script:VLiteS8RunCompositionSkewMs
    $expires = $end + [long]$ReplicaTimeout * 1000 + $script:VLiteS8RunCompositionSkewMs
    if ([long]$from -lt 0 -or [long]$expires -le [long]$NowMs -or [long]([long]$expires - [long]$from) -gt [long]$script:VLiteS8RunCompositionMaxSpanMs) {
        Stop-VLiteS8RunComposition 'validity window'
    }
    return [ordered]@{ from = $from; expires = $expires }
}

function Get-VLiteS8RunCompositionWpB1($SeedAuthorization) {
    # Section 2.6: the checkpoint's seed authorization, with the approval's typed digest over its exact bytes.
    return [ordered]@{ artifact = (Copy-VLiteS8RunCompositionRef $SeedAuthorization 'wp_b1')
        semantic_digest = [ordered]@{ protocol = 'vlite.wp-b1-approval/1'
            value = (Get-VLiteS8Sha256 ([Text.Encoding]::ASCII.GetBytes($script:VLiteS8RunCompositionApproval))) } }
}

function Read-VLiteS8RunCompositionFoundation($Target, $Foundation, $Binding, [scriptblock]$Send) {
    # Q12: the packet and its ledger, read back as packet B reads an ArtifactRef (Read-VLiteS8EvidenceObject: its exact
    # name, length, SHA-256, ETag and media type). The packet's tagged digest must be the one phase 2 recorded, under this
    # binding, and CANDIDATE. Returns New-VLiteS8C4Live's Foundation and the two references. A refusal is `foundation
    # readback: <what refused>`, fail-closed, keeping the store's or the packet's own message. The store drops its sender's
    # refusal (token, URL gate, go) unread (Invoke-VLiteS8EvidenceRequest), so neither a token nor a URL reaches it.
    $packetRef = Copy-VLiteS8RunCompositionRef $Foundation['packet'] 'foundation readback: phase 2''s packet reference'
    $bytes = $null; $packet = $null; $ledgerRef = $null; $ledger = $null
    try {
        $bytes = Read-VLiteS8EvidenceObject $Target $packetRef $Send
        $digest = Get-VLiteS8C4Tagged 'vlite.s8-c4-foundation/1' $bytes
        if (-not [string]::Equals((ConvertTo-VLiteS8C4Canonical $digest), (ConvertTo-VLiteS8C4Canonical $Foundation['digest']), [StringComparison]::Ordinal)) {
            throw 'the packet''s digest is not phase 2''s'
        }
        $packet = ConvertFrom-VLiteS8C4Packet $bytes $Binding
        if (-not [string]::Equals([string]$packet.schema, 'vlite.s8-c4-foundation/1', [StringComparison]::Ordinal) -or
            -not [string]::Equals([string]$packet.result, 'CANDIDATE', [StringComparison]::Ordinal)) { throw 'the packet is not a CANDIDATE foundation' }
        $ledgerRef = Copy-VLiteS8RunCompositionRef $packet.ledger 'foundation readback: the packet''s ledger reference'
        $ledger = Read-VLiteS8EvidenceObject $Target $ledgerRef $Send
    } catch {
        $inner = [string]$_.Exception.Message
        if ($inner.StartsWith('s8_run_composition_refused: ', [StringComparison]::Ordinal)) { throw }
        Stop-VLiteS8RunComposition "foundation readback: $inner"
    }
    $artifacts = @{}
    $artifacts[[string]$ledgerRef['raw_sha256']] = [byte[]]$ledger
    return [ordered]@{ live = @{ Bytes = [byte[]]$bytes; Artifacts = $artifacts }; packet = $packetRef; ledger = $ledgerRef
        digest = (Get-VLiteS8C4Tagged 'vlite.s8-c4-foundation/1' $bytes) }
}

function Read-VLiteS8RunCompositionSuccessor([scriptblock]$ArmGet, [scriptblock]$Sleep, $Plan, [Collections.Generic.List[object]]$Reads) {
    # Q5: w0's ingress FQDN from its app, read through the campaign's ArmGet (retained), and the audience from
    # backend-trust. No answer, a 408, a 429 or a 5xx is read again 15 s later, three GETs in all; any other status, or
    # a 200 without the FQDN, refuses.
    $read = $null
    for ($try = 1; [int]$try -le [int]$script:VLiteS8RunCompositionSuccessorReads; $try++) {
        if ($try -gt 1) { $null = & $Sleep $script:VLiteS8RunCompositionSuccessorSeconds }
        $read = & $ArmGet @{ kind = 'app'; role = 'w0' }
        if ($read -isnot [Collections.IDictionary]) { Stop-VLiteS8RunComposition 'successor' }
        $status = $null
        if ($read.Contains('status')) { $status = $read['status'] }
        $Reads.Add([ordered]@{ status = $status; evidence = @($read['evidence']) })
        if ($null -ne $status -and $status -isnot [int]) { Stop-VLiteS8RunComposition 'successor' }
        if ($null -eq $status -or [int]$status -eq 408 -or [int]$status -eq 429 -or ([int]$status -ge 500 -and [int]$status -le 599)) { continue }
        if ([int]$status -ne 200) { Stop-VLiteS8RunComposition 'successor' }
        $document = ConvertFrom-VLiteS8CampaignSeamDocument ([byte[]]$read['bytes'])
        $ingress = Get-VLiteS8RunCompositionMember (Get-VLiteS8RunCompositionMember (Get-VLiteS8RunCompositionMember $document 'properties') 'configuration') 'ingress'
        $fqdn = Get-VLiteS8RunCompositionMember $ingress 'fqdn'
        $audience = $null
        try { $audience = $Plan['documents']['backend-trust'].json.audience } catch { $audience = $null }
        if ($fqdn -isnot [string] -or $fqdn -cnotmatch '\A[\x21-\x7e]{1,253}\z' -or $audience -isnot [string] -or $audience -cnotmatch '\A[\x21-\x7e]{1,4096}\z') {
            Stop-VLiteS8RunComposition 'successor'
        }
        return [ordered]@{ fqdn = $fqdn; audience = $audience }
    }
    Stop-VLiteS8RunComposition 'successor unanswered'
}

function Invoke-VLiteS8RunComposition {
    # The header's C0 to C6. Record is the campaign's Result: Record.composition is this composition's record, and
    # Record.campaign the campaign's, each filled as it goes, so a refusal or a stop keeps what was reached. RetentionCache
    # is Run's one refs cache (batch 80, ruling 1), which phase 2's retention filled; without it the retention has its own.
    # InputRoot is Run's run folder, where the inputs' records are, phase 1's receipt.json among them (batch 81).
    param($Inputs, $Phase2, [string]$LedgerPath, [scriptblock]$Transport, [scriptblock]$LogSend, [scriptblock]$EvidenceSend,
        [scriptblock]$EvidenceLogSend, $Capture, [byte[]]$AcceptorPolicy, [byte[]]$ProducerPolicy, [string[]]$Landed, $NotBeforeUtc,
        $WindowStartUtc, $ActiveSeconds, [scriptblock]$Gate, [scriptblock]$Clock, [scriptblock]$Sleep, [Collections.IDictionary]$Record,
        [scriptblock]$Resolver, $RetentionCache = $null, [string]$InputRoot = '')
    if ($null -eq $Record) { Stop-VLiteS8RunComposition 'record' }
    $composition = [ordered]@{ reached = [Collections.Generic.List[string]]::new(); replay = $null; producers = $null; retained = $null
        imageReceipt = $null; foundation = $null; candidate = $null; successor = $null; d9 = $null; stop = $null }
    $Record['composition'] = $composition
    try {
        # C0: every input, before anything is sent.
        $composition.reached.Add('C0')
        if ($null -eq $Transport -or $null -eq $LogSend -or $null -eq $EvidenceSend -or $null -eq $EvidenceLogSend -or $null -eq $Gate -or
            $null -eq $Clock -or $null -eq $Sleep) { Stop-VLiteS8RunComposition 'seams' }
        if ($null -eq $AcceptorPolicy -or $AcceptorPolicy.Length -eq 0 -or $null -eq $ProducerPolicy -or $ProducerPolicy.Length -eq 0) {
            Stop-VLiteS8RunComposition 'policy'
        }
        # The two inputs the campaign takes as they are, by its own checks (S2's cross-review F2), before anything is sent:
        # no landed list or an unknown name in it, and a time without an offset or not in UTC, refuse here, not after C1
        # to C4. (A scalar binds as a one-element list; Run's R5 refuses one before it gets here.)
        $null = New-VLiteS8CampaignRows $Landed
        $null = ConvertTo-VLiteS8CampaignTime $NotBeforeUtc
        if ($Phase2 -isnot [Collections.IDictionary] -or $Inputs -isnot [Collections.IDictionary]) { Stop-VLiteS8RunComposition 'phase2' }
        $plan = $Phase2['plan']; $foundation = $Phase2['foundation']; $checkpoint = $Phase2['checkpoint']; $capacity = $Phase2['writerImageCapacity']
        $ledger = $Phase2['ledger']
        if ($plan -isnot [Collections.IDictionary] -or $ledger -isnot [Collections.Generic.List[object]] -or $foundation -isnot [Collections.IDictionary] -or
            -not [string]::Equals([string]$foundation['result'], 'CANDIDATE', [StringComparison]::Ordinal) -or $foundation['binding'] -isnot [Collections.IDictionary] -or
            $checkpoint -isnot [Collections.IDictionary] -or $capacity -isnot [Collections.IDictionary] -or $Phase2['product'] -isnot [Collections.IDictionary]) {
            Stop-VLiteS8RunComposition 'phase2'
        }
        $binding = $foundation['binding']
        $expected = $null
        try { $expected = New-VLiteS8FoundationExpected $plan $Inputs $Phase2 } catch { Stop-VLiteS8RunComposition 'binding' }
        if (-not [string]::Equals((ConvertTo-VLiteS8C4Canonical $expected.binding), (ConvertTo-VLiteS8C4Canonical $binding), [StringComparison]::Ordinal)) {
            Stop-VLiteS8RunComposition 'binding'
        }
        $identity = [ordered]@{ installationId = $Inputs.identity.installationId; scopeId = $Inputs.identity.scopeId; lineage = $binding.scope.lineage }
        if (-not [string]::Equals([string]$identity.installationId, [string]$binding.scope.installation_id, [StringComparison]::Ordinal) -or
            -not [string]::Equals([string]$identity.scopeId, [string]$binding.scope.scope_id, [StringComparison]::Ordinal)) {
            Stop-VLiteS8RunComposition 'identity'
        }
        $candidateSha = $Inputs['candidateSha']
        if ($Capture -isnot [Collections.IDictionary] -or $candidateSha -isnot [string] -or $Capture['headSha'] -isnot [string] -or
            -not [string]::Equals($Capture['headSha'], $candidateSha, [StringComparison]::Ordinal) -or
            -not [string]::Equals($candidateSha, [string]$binding.candidate_commit, [StringComparison]::Ordinal)) { Stop-VLiteS8RunComposition 'capture' }
        # The active window is Run's own floor (the review of 20c4020c, Medium), so the gate, this window and the campaign
        # seams' (Get-VLiteS8CampaignSeamWindow, the same floor of the same limits) agree. Only an integer is taken: a
        # [long] cast here would round half to even, past the gate's floor.
        $timeout = $null
        try { $timeout = $plan['bodies']['drv'].properties.configuration.replicaTimeout } catch { $timeout = $null }
        if (($ActiveSeconds -isnot [int] -and $ActiveSeconds -isnot [long]) -or [long]$ActiveSeconds -lt 1 -or
            [long]$ActiveSeconds -gt [long]$script:VLiteS8RunCompositionActiveMax -or
            ($timeout -isnot [int] -and $timeout -isnot [long]) -or [long]$timeout -lt 1 -or [long]$timeout -gt 6900 -or
            $WindowStartUtc -isnot [DateTime] -or [int]$WindowStartUtc.Kind -ne [int][DateTimeKind]::Utc) { Stop-VLiteS8RunComposition 'window' }
        $ledgerFile = $null
        try { $ledgerFile = Assert-VLiteS8ExternalPath $LedgerPath 'ledger' -MustExist } catch { Stop-VLiteS8RunComposition 'ledger' }
        $imageReceipt = Read-VLiteS8RunCompositionImageReceipt $InputRoot $Inputs $binding
        $target = Get-VLiteS8EvidenceTarget $plan
        $retention = New-VLiteS8C4Retention (New-VLiteS8EvidencePublisher $target $EvidenceSend $Sleep) $RetentionCache
        $publishLog = New-VLiteS8EvidencePublisher $target $EvidenceLogSend $Sleep -Log
        $fixed = New-VLiteS8EvidenceFixedPublisher $target $plan['requestSteps'] $EvidenceSend $Sleep
        $channel = New-VLiteS8LogChannel $plan['logWorkspaceCustomerId'] $LogSend $Clock $Sleep
        $persist = New-VLiteS8LedgerWriter $ledgerFile
        $seams = New-VLiteS8CampaignSeams -Transport $Transport -LogChannel $channel -Plan $plan -Retention $retention

        # C1: the producers over a fresh replay of the capture, retained.
        $null = & $Gate 'producers'
        $composition.reached.Add('C1')
        $replay = New-VLiteS8GitHubReplaySender $Capture
        try { $produced = Invoke-VLiteS8GitHubReplayProducers $Capture $replay $AcceptorPolicy $retention.Publish $publishLog $Resolver }
        finally {
            $composition.replay = [ordered]@{ exchanges = [int]$replay.Total; served = [int]$replay.Served.Count; refusals = [string[]]$replay.Refusals.ToArray() }
        }
        $composition.producers = [ordered]@{ prerequisites = $produced.prerequisites; s7 = $produced.s7 }

        # C2: W1b, the archive target and the binding, retained.
        $composition.reached.Add('C2')
        $targetBytes = Get-VLiteS8RunCompositionArchiveTarget $plan $binding
        $retained = [ordered]@{ acceptorPolicy = (New-VLiteS8C4Artifact $AcceptorPolicy 'application/json' $retention)
            archiveTarget = (New-VLiteS8C4Artifact $targetBytes 'application/json' $retention)
            binding = (New-VLiteS8C4Artifact (Get-VLiteS8C4CanonicalBytes $binding) 'application/json' $retention) }
        $composition.retained = $retained
        # W7 (batch 81): C0's receipt, create-only at its fixed name, before any D9 request; recorded as a request is.
        $etag = & $fixed $script:VLiteS8RunCompositionImageReceiptName $imageReceipt 'application/json'
        if ($etag -isnot [string] -or $etag -cnotmatch '\A"[\x21-\x7e]{1,126}"\z') { Stop-VLiteS8RunComposition 'image receipt etag' }
        $composition.imageReceipt = [ordered]@{ name = $script:VLiteS8RunCompositionImageReceiptName; rawSha256 = (Get-VLiteS8Sha256 $imageReceipt); etag = $etag }

        # C3: the foundation read back, then WP-B1, C4, the capacity and the window, then the candidate.
        $composition.reached.Add('C3')
        $read = Read-VLiteS8RunCompositionFoundation $target $foundation $binding $EvidenceSend
        $composition.foundation = [ordered]@{ packet = $read.packet; ledger = $read.ledger }
        $refs = [ordered]@{}
        foreach ($name in @('file', 'measurement', 'approved_record')) { $refs[$name] = Copy-VLiteS8RunCompositionRef $capacity[$name] 'capacity' }
        $c4 = [ordered]@{ foundation = $read.packet; foundation_digest = $read.digest
            binding_digest = (Get-VLiteS8C4Tagged 'vlite.s8-c4-binding/1' (Get-VLiteS8C4CanonicalBytes $binding))
            producer_policy_approval = (Copy-VLiteS8RunCompositionRef $checkpoint['policyApproval'] 'c4') }
        $nowMs = [long][DateTimeOffset]::new((Get-VLiteS8RunCompositionNow $Clock)).ToUnixTimeMilliseconds()
        $window = Get-VLiteS8RunCompositionWindow $nowMs $WindowStartUtc ([long]$ActiveSeconds) ([long]$timeout)
        $candidate = New-VLiteS8D9Candidate -Binding $binding -ArchiveTarget $retained.archiveTarget -Capacity $refs -S7 $produced.s7 `
            -Prerequisites $produced.prerequisites -WpB1 (Get-VLiteS8RunCompositionWpB1 $checkpoint['seedAuthorization']) -C4 $c4 `
            -AcceptorPolicy $retained.acceptorPolicy -AcceptorPolicyBytes $AcceptorPolicy -ProducerPolicyBytes $ProducerPolicy `
            -ValidFrom $window.from -Expires $window.expires -Clock ({ $nowMs }.GetNewClosure())
        $composition.candidate = [ordered]@{ digest = $candidate.digest; acceptanceKey = $candidate.acceptance_key; idempotencyKey = $candidate.idempotency_key
            validFromUnixMs = $window.from; expiresUnixMs = $window.expires }

        # C4: the successor.
        $null = & $Gate 'successor'
        $composition.reached.Add('C4')
        $reads = [Collections.Generic.List[object]]::new()
        $composition.successor = [ordered]@{ fqdn = $null; audience = $null; reads = $reads }
        $successor = Read-VLiteS8RunCompositionSuccessor $seams.ArmGet $seams.Sleep $plan $reads
        $composition.successor.fqdn = $successor.fqdn
        $composition.successor.audience = $successor.audience

        # C5: the caller-wired seams and the Context. Each closure carries what it calls.
        $composition.reached.Add('C5')
        $requestStep = ${function:Invoke-VLiteS8RequestStep}
        $readOutput = ${function:Read-VLiteS8StepOutput}
        $d9Step = ${function:Invoke-VLiteS8D9Step}
        $live = ${function:New-VLiteS8C4Live}
        $seedStage = ${function:New-VLiteS8C4SeedPreflightStage}
        $readLedger = ${function:Read-VLiteS8Ledger}
        $latest = ${function:Get-VLiteS8LatestByResource}
        $state = @{ Send = (New-VLiteS8FoundationSend (New-VLiteS8RawReader $Transport)); Publish = $retention.Publish; Cache = $retention.Cache }
        $foundationLive = $read.live
        $product = $Phase2['product']
        # One collector for both shapes: the ledger file read fresh, then a fresh live packet over this stage.
        $collect = {
            param($Stage)
            $ledgerBytes = [IO.File]::ReadAllBytes($ledgerFile)
            $records = & $latest (& $readLedger $ledgerFile $plan)
            return (& $live $state $expected $records $ledgerBytes $foundationLive $Stage)
        }.GetNewClosure()
        $d9Collect = {
            $packet = & $collect (& $seedStage $product $retention)
            return ,([byte[]]$packet.Bytes)
        }.GetNewClosure()
        $gatedStep = {
            param($Plan, $Ledger, [string]$Step, $Values, $Binding, [scriptblock]$Publish, [scriptblock]$Transport, [scriptblock]$Persist,
                [scriptblock]$ReadOutput)
            $null = & $Gate 'd9-attempt'
            return (& $requestStep -Plan $Plan -Ledger $Ledger -Step $Step -Values $Values -Binding $Binding -Publish $Publish -Transport $Transport `
                -Persist $Persist -ReadOutput $ReadOutput)
        }.GetNewClosure()
        $d9Result = [ordered]@{ candidate = $null; expected_candidate_digest = $null; idempotency_key = $null; attempts = $null; acceptance = $null }
        $composition.d9 = $d9Result
        $seams['RequestStep'] = {
            param([string]$Step, $Values)
            return (& $requestStep -Plan $plan -Ledger $ledger -Step $Step -Values $Values -Binding $binding -Publish $fixed -Transport $Transport -Persist $persist)
        }.GetNewClosure()
        $seams['ReadOutput'] = {
            param($Request)
            if ($Request -isnot [Collections.IDictionary]) { throw 's8_run_composition_refused: output request' }
            return (& $readOutput $channel $Request['job'] $Request['execution'] $Request['markers'] $Request['notBeforeUtc'] $retention)
        }.GetNewClosure()
        $seams['CollectLive'] = { param($Stage) return (& $collect $Stage) }.GetNewClosure()
        $seams['D9Step'] = {
            return (& $d9Step -Plan $plan -Ledger $ledger -Candidate $candidate -Binding $binding -Retention $retention -CollectLive $d9Collect `
                -Publish $fixed -Transport $Transport -Persist $persist -Channel $channel -RequestStep $gatedStep -Result $d9Result)
        }.GetNewClosure()
        $seams['StepGate'] = $Gate
        $seams['Retention'] = $retention
        $context = [ordered]@{ plan = $plan; ledger = $ledger; identity = $identity; notBeforeUtc = $NotBeforeUtc; bindingRef = $retained.binding
            phase2 = $Phase2; successor = [ordered]@{ fqdn = $successor.fqdn; audience = $successor.audience }; landed = $Landed }

        # C6: the campaign.
        $null = & $Gate 'campaign'
        $composition.reached.Add('C6')
        return (Invoke-VLiteS8Campaign -Context $context -Seams $seams -Result $Record)
    } catch {
        if ($null -eq $composition.stop) { $composition.stop = [string]$_.Exception.Message }
        throw
    }
}

function Get-VLiteS8RunCompositionCommands($Plan) {
    # Section 5.3's "no" rows, as the plan's other lists state them: the producers' publishes, the composition's three,
    # W7's at its fixed name (batch 81) and its two readbacks and successor read, then D9's (its candidate, and per attempt
    # its stage's republishes, its live collection, packet and request step's output reads), then the suffix's live
    # collection. The C4 scans are listed once per caller, with when.
    $ids = Get-VLiteS8RunIds $Plan.runId
    $commands = [Collections.Generic.List[object]]::new()
    foreach ($kind in @('s2-c', 's3-b2', 'cr-s4-1', 's7')) {
        foreach ($object in @('run', 'job', 'log', 'result')) {
            foreach ($command in (Get-VLiteS8PublishCommands $Plan 'producers' "${kind}: the W2 $object")) { $commands.Add($command) }
        }
    }
    foreach ($object in @('the acceptor policy', 'the archive target', 'the campaign binding')) {
        foreach ($command in (Get-VLiteS8PublishCommands $Plan 'composition' $object)) { $commands.Add($command) }
    }
    # Batch 81: W7 through the fixed-name publisher, as a request is published: its create-only PUT, then its readback.
    $receiptUrl = Get-VLiteS8EvidenceUrl $Plan $script:VLiteS8RunCompositionImageReceiptName
    $receipt = New-VLiteS8UrlCommand 'run' 'composition' 'PUT' $receiptUrl 'publish'
    $receipt.headers = @{ 'If-None-Match' = '*' }
    $receipt.object = 'W7, the image receipt'
    $receipt.when = 'no answer, 408, 429, 5xx or 409 BlobAlreadyExists: the readback decides, and an absent blob gets another create-only PUT 2 seconds later, three PUTs in all; another receipt at the name refuses'
    $commands.Add($receipt)
    $commands.Add((New-VLiteS8UrlCommand 'run' 'composition' 'GET' $receiptUrl 'readback'))
    foreach ($object in @('the foundation packet', 'the foundation''s ledger')) {
        $read = New-VLiteS8UrlCommand 'run' 'composition' 'GET' (Get-VLiteS8EvidenceUrl $Plan "objects/$script:VLiteS8ObjectPlaceholder") 'readback'
        $read.object = $object
        $commands.Add($read)
    }
    $successor = New-VLiteS8ArmCommand 'run' 'composition' 'GET' (Get-VLiteS8ArmExactPath $ids.apps['w0']) 'successor'
    $successor.when = 'no answer, 408, 429 or 5xx: again 15 seconds later, three GETs in all'
    $commands.Add($successor)
    foreach ($command in (Get-VLiteS8PublishCommands $Plan 'd9' 'the D9 candidate')) { $commands.Add($command) }
    foreach ($caller in @(@('d9', 'per d9 attempt, before its request step'), @('suffix-live', 'once, before the suffix''s request step'))) {
        if ([string]::Equals($caller[0], 'd9', [StringComparison]::Ordinal)) {
            foreach ($object in @('the seed intent', 'the seed receipt')) {
                foreach ($command in (Get-VLiteS8PublishCommands $Plan 'd9' $object)) { $command.when = $caller[1]; $commands.Add($command) }
            }
        }
        foreach ($command in (Get-VLiteS8FoundationScanList $Plan)) {
            $copy = [ordered]@{}
            foreach ($key in @($command.Keys)) { $copy[$key] = $command[$key] }
            $copy.step = $caller[0]
            $copy.when = $caller[1]
            $commands.Add($copy)
        }
        foreach ($object in @('the live ledger', 'the live packet')) {
            foreach ($command in (Get-VLiteS8PublishCommands $Plan $caller[0] $object)) { $command.when = $caller[1]; $commands.Add($command) }
        }
    }
    foreach ($url in [string[]](Get-VLiteS8D9QueryUrls $Plan)) {
        $output = New-VLiteS8UrlCommand 'run' 'd9' 'GET' $url 'output'
        $output.when = 'after each d9 attempt''s execution ends: Read-VLiteS8StepOutput''s bound, the marker its final status calls for'
        $commands.Add($output)
    }
    return ,$commands.ToArray()
}
