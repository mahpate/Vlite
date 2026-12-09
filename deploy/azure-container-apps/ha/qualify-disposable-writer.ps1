#Requires -Version 5.1
<#
DD-009 S8 disposable-writer campaign harness (coordinator decisions 20 and 21).
CLI: -Mode ValidateInputs|Plan|Run|Image|Rehearsal|Postflight|Cleanup|Tool|Capture -Manifest <external s8-inputs.json>,
plus -Ledger <external ledger.jsonl> -Baseline <external baseline.json> for Postflight, Rehearsal, Run and Cleanup, and
-Ledger, -Baseline, -Receipt and -ImageHelp, phase 1's four new files, for Image.
The mode is admitted by its exact name, ordinally, before any input is read (the batch-74 review's M1): any other
spelling, even one -Mode's [ValidateSet] takes, refuses with "mode not admitted" and exits 1.
Capture (batch 74; the coordinator's rulings Q2 and Q3) takes an s8-capture-inputs version 1 manifest in the run's
private folder: once the go SHA's CI run has finished, and under the go for Run at the candidate, it captures that run's
GitHub bytes there, create-only, for s8-inputs version 9's ciEvidence (Invoke-VLiteS8CaptureMode, over S3's
s8-github-replay.ps1). Its one network path is the command line's GitHub sender, whose token goes only to
api.github.com; it makes no Azure call.
Cleanup (rehearsal ruling 5) settles a stopped run from its files, phase 1's (given phase 1's s8-image-inputs manifest,
with -Receipt when phase 1 wrote one) or phase 2's, through s8-cleanup.ps1's core only (Invoke-VLiteS8CleanupCommand,
s8-rehearsal.ps1): -ProcessesStopped and -HandlesClosed are the operator's observations, -AttestAbsent <op>,... the
operator's word that an open create never took effect, and the manifest's directory is the run's private folder,
where it exports s8-evidence first whenever cleanup requires it. Postflight given phase 1's manifest is phase 1's.
ValidateInputs and Plan make no Azure call. Plan prints the plan and its exact command list
(slice E3, s8-plan-commands.ps1), then the scenario table (slice E4, s8-scenarios.ps1), then (R2c)
the rehearsal's own requests after phase 2's planned stop, then (batch 73) the campaign's own and (batch 74) the rest
of what Run's composition sends, both under the campaign's scope, the composition's only with the producer policy
approval Run requires; given
phase 1's s8-image-inputs manifest, it prints phase 1's plan and list.
Postflight only reads (one inventory and exact
GETs through s8-arm-transport.ps1). Tool makes no Azure call either: it builds vlite-server
from candidateSha (s8-build.ps1) into the manifest directory and prints the tools block.
Run (batch 74) is Run's own sequence, S3's Invoke-VLiteS8RunMode (s8-run-mode.ps1). Before any Azure call it checks, in
order, the attestation, its wiring, the run's private folder with a new ledger directly in it, the inputs with the
producer policy approval and ciEvidence, W1a's bytes, W1b's listing at the candidate, the go for Run there (with the
landed prerequisites it attests), the capture and the CI check; then it runs phase 2, the campaign's composition
(s8-run-composition.ps1), the export and cleanup, with no safety probes (Q11).
It prints its outcome, and exits 0 when it completed with no FAIL row, 2 with one or more, and 1 otherwise (the
coordinator's ruling Q9). Image (phase 1, Invoke-VLiteS8ImageMode) and Rehearsal (phase 2 to its planned
stop, then the probes, the export and cleanup: s8-rehearsal.ps1) run only with -AttestExclusiveResourceGroup, which
every ledger record then carries, and under the go commit for their mode at the candidate commit (s8-go.ps1; the
rehearsal plan's rulings 1, 2 and 6). Both refuse, before any Azure call, until every part of the rehearsal is wired
(Assert-VLiteS8RehearsalWired), so phase 1 never creates what no wired rehearsal or cleanup then settles.
Invoke-VLiteS8PhaseTwo is phase 2 up to the
scenario steps (slice E3): keygen, then Start-VLiteS8PhaseTwo as its first Azure step, then the
run-actor check, the LA preflight and the creates (section 8: drv's job first, then its one
capacity probe execution and w0's capacity file, and only then w0 and gw), then (h-wiring) the
evidence container's readiness, the seed, binding, control and report steps (N5; batch 73) and the checkpoint, then
(C3) the platform check and, with the producer policy approval, the foundation packet
(s8-foundation.ps1), where it stops. A caller's -StepGate runs before each of its steps (ruling 12).

Schema s8-inputs version 9 follows decision 20, with decision 25's documents and tools, the
harness's own tool build (D3 ruling 1), slice F's retired configuration records, decision 36
item 6's run actor, the h-wiring rulings' workspace and producer policy, the foundation
ruling's phase-1 manifest and batch 74's CI evidence:
- (batch 74, the coordinator's ruling Q1, version 9) ciEvidence is optional: exactly {repository,
  runId, attempt, capture}, each name matched ordinally. repository is GitHub's owner/name
  (two segments of A-Za-z0-9_.-, neither . nor ..), runId and attempt are JSON integers from 1
  to 2^53-1, and capture is exactly {path, sha256}: the go SHA's CI run's capture document in
  the run folder, bound by the SHA-256 of its exact bytes (its content is the replay's to judge,
  dd009-s8-run-composition.md). Every plan derivation checks it again, and planSha256 binds it.
  -Mode Run refuses without it ("s8_run_refused: ciEvidence is required for Run"). The top
  level's names are matched ordinally too.
- (foundation ruling (ii), version 8) image.phase1Inputs is phase 1's own s8-image-inputs
  manifest, a record ({path, sha256}). Its canonical bytes must hash to the receipt's
  phase1PlanSha256, phase 1's plan hash (New-VLiteS8ImagePlan); the checkpoint retains exactly
  those bytes as the campaign binding's phase1_plan, and the s8-inputs' own canonical bytes, which
  hash to planSha256, as its phase2_plan.
- (h-wiring D5, version 7) logWorkspaceCustomerId is the qual environment's Log Analytics workspace
  customer ID as a lowercase GUID: a run input, never in the repository. Phase 2's LA preflight
  requires the environment's diagnostic setting to name the original workspace, whose ARM
  properties.customerId must be this GUID, and reads step output from it.
- (h-wiring D4, decision 35(g), version 7) producerPolicyApproval is optional: exactly {path, sha256,
  commit}, the producer policy document at W1a's one path (s8-producer-policy.ps1), read from git at
  commit (a landed HA commit, an ancestor of candidateSha) and bound by its SHA-256. B-POLICY (batch 73):
  right after that hash, the document must be the running producer's policy, regenerated from this
  checkout (Assert-VLiteS8ProducerPolicy), so every mode refuses a stale approval before anything else
  runs. Invoke-VLiteS8PhaseTwo refuses before any Azure call without it, unless -AllowNoProducerPolicy
  (a rehearsal before the document lands), which stops at the checkpoint instead; -Mode Run always
  refuses without it.
- (e, i) The seven originals, the baseline ME_ group and the reused qual environment
  are constants below, and the manifest must repeat them exactly. The plan derives
  every run resource and grant from runId, and the run actor's grant also from runActor; a
  manifest cannot list or widen them.
- (decision 36 item 6, version 6) runActor is exactly {objectId, principalType}: the
  authenticated deployer's object ID as a lowercase GUID, and User or ServicePrincipal. It is
  the evidence container's only writer (Storage Blob Data Contributor on s8-evidence, decision
  35(h)), and phase 2 refuses before any write unless its ARM token's oid is that object ID. The
  same token's tid is the run's directory (C3): the campaign binding's directory_id, which every
  run identity's readback must name as its tenantId.
- (f, decisions 26 and 32) Grants use built-in roles only, with no conditions. Readers on
  seeded tenants are absent (decision 32), so the plan has no reader identity, app, grant, body
  or secret set, and no reader control container (F2e ruling 1); CR-HA-R1 adds back what it
  needs. There is no pins container and no reader input (decision 26).
- (b, d) The image is the digest in the run-owned ACR recorded by the phase-1 receipt
  (vlite.s8-image-receipt/3, s8-image.ps1) of the production Dockerfile target, built with exactly
  decision 20(b)'s amended build arguments (VLITE_IMAGE_TESTS=0, VLITE_IMAGE_BINS=shipped) from a
  byte-exact worktree of candidateSha. The plan imports that ACR with
  its phase-1 creation identity and binds the phase-1 baseline by the receipt's hashes: phase 2
  never takes its own baseline, and starts only from that one plus exactly the run ACR.
- (a, decision 23, ruling A) w0 is the disposable-v1 writer on the one seeded tenant:
  seed-publish creates the marked record and no legacy writer runs on one, so body admission
  refuses a legacy w0. The second writer w1 is deferred (decision 35(h)): the seeded bootstrap
  is the tenant's only transfer, so the plan has no w1 identity, app, grant, body or secret set,
  and w0 alone contends for the bootstrap claim. CR-HA-R3 adds w1 back.
- (h) The writer profile comes from the authority marker: identity carries the
  installationId/scopeId/writerProfile for `authority init --writer-profile`,
  and S5 maps profileMarker and managedTransfer. There is no profile file. The lineage is
  seed-publish's output (23(c)), so no input names it (decision 35(h) ruling 3).
- (g) Zero unarchived budgets are valid; both must equal the disposable_writer block
  of the archive policy recorded as configurations.budget.
- (section 8, decision 24(d)) configurations.capacity is the approved capacity record
  (vlite.s8-capacity-record/1, s8-capacity.ps1), bound by its sha256: no fixture or product test
  profile is admitted. Phase 2 generates w0's capacity file from it, the receipt's binary and
  platform and drv's probe line, and w0's args name that file.
- (section 8, the capacity rows ruling) the record must budget every live or refusal row that runs
  w0, with the scenario table's capacity terms, before any Azure call; and since those terms charge
  one writer attempt for limits.activeSeconds at most 28800, at the archive policy's interval_secs
  of at least 3600 and archive.interval_secs of at least 300, a run beyond either refuses.
- The help capture must contain the frozen S2 help line and every required flag.
- Bodies are redacted app and job bodies (secret names only). Admission keeps each in
  the qual environment, on the receipt digest and its own run identity, with no file
  share, public ingress or VLITE_HA_CONTROL (barriers are S7-only, decision 20b). Its
  secrets are exactly its role's templates.ps1 generation-1 set (s8-secrets.ps1), projected
  as files under /run/vlite, never read from env. W-AUTH: w0's startup token, backend-token-g1,
  is the one file outside /run/vlite, projected alone by the vlite-token Secret volume at
  /run/vlite-token, which w0's --token-file reads; gw and drv get none.
- (decision 25) documents.{gateway-config,backend-trust,control-target,archive-target} are
  the configuration records projected as secrets, and tools.vliteServer is the vlite-server
  that runs gateway-keygen: the harness's build of candidateSha (Tool mode), pinned by its
  SHA-256, with the build receipt as tools.vliteServerBuild.
- (D3 ruling 4, slice F) The hash-only configurations.writer, archiveAuthority and
  trustGateway records are retired, and a manifest that still has one refuses: the bodies,
  documents, identity and keygen supersede each, so nothing remains to bind. The writer's
  command line is bodies.w0, and every file it reads is a document, the archive policy
  or the in-run key bundle; the archive authority is documents.archive-target plus identity;
  the gateway trust is documents.gateway-config and backend-trust, with keys generated in-run.
Records map path/sha256, relative to the external manifest directory. Source mappings
are repository-relative Git paths, hashed from exact Git blobs. Input validation checks
artifacts, not the truth of an approval or a test report.

createdAt is offset-bearing, at most one hour old/five minutes ahead; expires is
derived from it, never from a later Plan call. Each artifact maps id/path/symbol/sha/
sha256; each test maps selector/artifactIds/expected/passed/ignored/record.

Transport requests are Inventory, GetExact(id), CreateExact(id) and DeleteExact(id), explicitly
subscription/RG-scoped; s8-arm-transport.ps1 maps them to ARM. Inventory returns complete/
resources/groups/assignments/routes/safety/sharedReferences. GETs return id/status/settled and,
for Present, operationId/planSha256/bodySha256/tags. "settled" must represent reconciled
provider operations, not just HTTP success. A driver step (item 5, s8-driver-steps.ps1) adds
StartJob, ListExecutions, GetExecution and WaitExecution on its own step job only; drv's own job
takes the same four for its one capacity probe (section 8), before any app exists, and phase 2
reads EnvironmentUsages of the reused environment once. Persistence callbacks (New-VLiteS8LedgerWriter)
append and fsync exact ledger records outside the checkout; failure blocks dispatch.
Read-VLiteS8Ledger rebuilds the latest record of each operation.
Creates (slice D2, Invoke-VLiteS8Provision): phase 2 imports the phase-1 ACR by its receipt
identity, then creates the identities, storage account, containers and grants in plan order.
Phase 1 (Invoke-VLiteS8ImagePhase) creates that ACR through the same path under its own plan.
Each body is derived from the plan alone (Get-VLiteS8DesiredBody); an identity's grant binds the
principal its identity's readback recorded, and the run actor's grant binds the plan's runActor.
Planned (after an exact-absence GET) and Dispatched are flushed before the PUT; a failed or
unconfirmed create is Unknown and is never replayed.
Apps and the driver job (slice D3, Invoke-VLiteS8ProvisionApps) follow once every D2 operation
is Confirmed: drv's job, then (section 8, F2d ruling 3) its probe and the capacity file, then w0 and
gw. Each body is the admitted redacted body plus the run tags and the run ACR pulled
with the role's own identity; the ledger hashes that, and the PUT alone adds the secret values
(s8-secrets.ps1) from this process's keygen material, so app creation never resumes in another
process. The plan has no reader app, and provisioning refuses rd: readers on seeded tenants are absent in this delivery (decision 32).
Nor has it a second writer, and provisioning refuses w1: decision 35(h) defers it (boundary CR-HA-R3).
Cleanup preconditions are trusted controller observations bound to planSha256
and the exported evidenceManifestSha256, never WriterFenceProof/ActuatorStopped.
#>
[CmdletBinding()]
param(
    [ValidateSet('ValidateInputs', 'Plan', 'Run', 'Image', 'Rehearsal', 'Postflight', 'Cleanup', 'Tool', 'Capture')][string]$Mode = 'ValidateInputs',
    [Alias('Manifest')][string]$InputManifest,
    [Alias('Ledger')][string]$LedgerFile,
    [Alias('Baseline')][string]$BaselineFile,
    [Alias('Receipt')][string]$ReceiptFile,
    [Alias('ImageHelp')][string]$ImageHelpFile,
    [string[]]$AttestAbsent,
    [switch]$ProcessesStopped,
    [switch]$HandlesClosed,
    [switch]$AttestExclusiveResourceGroup
)

# The batch-74 review's M1: [ValidateSet] admits -Mode by culture, which ignores a soft hyphen (U+00AD) or a zero-width
# joiner (U+200D), and in any case, so "Ru<U+00AD>n" passed it, went to Run's sequence and exited by another mode's rule.
# Each entry, the command line and Invoke-VLiteS8Qualification, first admits the mode ordinally against these nine names,
# which are the ValidateSet's (the suite pins them equal), and compares it ordinally after that.
$script:VLiteS8Modes = [string[]]@('ValidateInputs', 'Plan', 'Run', 'Image', 'Rehearsal', 'Postflight', 'Cleanup', 'Tool', 'Capture')
$script:VLiteS8ModeRefusal = 'mode not admitted'

. (Join-Path $PSScriptRoot 's8-disposable-writer-evidence.ps1')
. (Join-Path $PSScriptRoot 's8-arm-transport.ps1')
. (Join-Path $PSScriptRoot 's8-secrets.ps1')
. (Join-Path $PSScriptRoot 's8-driver-steps.ps1')
. (Join-Path $PSScriptRoot 's8-build.ps1')
. (Join-Path $PSScriptRoot 's8-image.ps1')
. (Join-Path $PSScriptRoot 's8-image-help.ps1')
. (Join-Path $PSScriptRoot 's8-capacity.ps1')
. (Join-Path $PSScriptRoot 's8-plan-commands.ps1')
. (Join-Path $PSScriptRoot 's8-scenarios.ps1')
$script:VLiteS8Subscription = '82506e98-9fdb-41f5-ab67-031005041a26'
$script:VLiteS8Group = 'vlite-ha-test-20261126'
$script:VLiteS8Root = "/subscriptions/$script:VLiteS8Subscription/resourceGroups/$script:VLiteS8Group"
$script:VLiteS8Repo = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\..\..'))
$script:VLiteS8Location = 'westus2'
# Decision 20(e): the coordinator's inventory baseline at 2026-12-02T09:14:46Z.
$script:VLiteS8Originals = @(foreach ($pair in @(
    @('Microsoft.App/containerApps', 'vlite-ha-test-20261126'),
    @('Microsoft.App/managedEnvironments', 'vlite-ha-qual-env-20261128'),
    @('Microsoft.App/managedEnvironments', 'vlite-ha-test-env-20261126'),
    @('Microsoft.Network/networkSecurityGroups', 'NRMS-b6nepfafdkujkvlitehaqualvnet1128'),
    @('Microsoft.Network/networkSecurityGroups', 'NRMS-zflor2ukn6vm4vlitehaqualvnet1128-aca-infra'),
    @('Microsoft.Network/virtualNetworks', 'vlitehaqualvnet1128'),
    @('Microsoft.OperationalInsights/workspaces', 'workspace-vlitehatest202611267IQS')
)) { @{ id = "$script:VLiteS8Root/providers/$($pair[0])/$($pair[1])"; type = $pair[0]; name = $pair[1] } })
$script:VLiteS8ManagedGroupId = "/subscriptions/$script:VLiteS8Subscription/resourceGroups/" +
    'ME_vlite-ha-qual-env-20261128_vlite-ha-test-20261126_westus2'
# Decision 20(i): reuse the qual environment, where the PRD records the driver-side
# secret-volume and exec probes; the test environment hosts the original app.
$script:VLiteS8EnvironmentId = "$script:VLiteS8Root/providers/Microsoft.App/managedEnvironments/vlite-ha-qual-env-20261128"
$script:VLiteS8WriterProfile = 'disposable-v1'
$script:VLiteS8ServerCommand = '/usr/local/bin/vlite-server'
# Frozen help text, dd009-s2-interface.md section 1 as C2d extended it (dd009-s2-image.md, "C2d, part 1": the
# capacity file flag); any change is an interface change.
$script:VLiteS8HelpLine = '[--writer-profile legacy|disposable-v1 | VLITE_WRITER_PROFILE] [--writer-image-root <dir>] [--writer-image-capacity-file <json>] (disposable-v1 only; it requires both: the capacity file is its measured capacity profile, vlite.writer-image-capacity/1, with no environment variable)'
$script:VLiteS8Flags = @('--serve-mode', '--gateway-trust-file', '--authority-target-file', '--archive-policy-file',
    '--reader-apply-file', '--writer-profile', '--writer-image-root', '--writer-image-capacity-file')
# Section 8: the path w0's --writer-image-capacity-file names, its projected capacity secret's file.
$script:VLiteS8CapacityFilePath = "$script:VLiteS8SecretMount/$($script:VLiteS8SecretFiles['writer-image-capacity-g1'])"
# Batch 72 lane 3, L3-N1 (coordinator ruling): at every object level a body holds only the fields templates.ps1
# generates for its role: New-VLiteHaAppTemplate's for w0 (its Writer) and gw (its Gateway), and
# New-VLiteHaWorkerJobTemplate's for drv. A path names an object ('' is the body, [] a list's items), and its list is
# the fields that object may hold; a path not listed is a value, pinned in Assert-VLiteS8BodyShape. S8 keeps three
# of the generator's fields out: a secret's value (a body names its secrets, and the harness injects the values at
# dispatch) and a volume's storageName and mountOptions (the legacy Azure Files writer's). The qualify suite binds
# these lists to templates.ps1's own body literals.
$script:VLiteS8BodyFields = @{
    app = [ordered]@{
        '' = @('name', 'location', 'tags', 'identity', 'properties')
        'tags' = @('vliteHaDeployment', 'vliteHaRole', 'vliteHaProduction', 'vliteHaStorage')
        'identity' = @('type', 'userAssignedIdentities')
        'properties' = @('managedEnvironmentId', 'workloadProfileName', 'configuration', 'template')
        'properties.configuration' = @('activeRevisionsMode', 'secrets', 'ingress')
        'properties.configuration.secrets[]' = @('name')
        'properties.configuration.ingress' = @('external', 'targetPort', 'transport', 'allowInsecure', 'additionalPortMappings',
            'stickySessions', 'traffic')
        'properties.configuration.ingress.stickySessions' = @('affinity')
        'properties.configuration.ingress.traffic[]' = @('latestRevision', 'weight')
        'properties.template' = @('revisionSuffix', 'terminationGracePeriodSeconds', 'scale', 'volumes', 'containers')
        'properties.template.scale' = @('minReplicas', 'maxReplicas', 'rules')
        'properties.template.scale.rules[]' = @('name', 'http')
        'properties.template.scale.rules[].http' = @('metadata')
        'properties.template.scale.rules[].http.metadata' = @('concurrentRequests')
        'properties.template.volumes[]' = @('name', 'storageType', 'secrets')
        'properties.template.volumes[].secrets[]' = @('secretRef', 'path')
        'properties.template.containers[]' = @('name', 'image', 'command', 'args', 'env', 'resources', 'volumeMounts', 'probes')
        'properties.template.containers[].env[]' = @('name', 'value')
        'properties.template.containers[].resources' = @('cpu', 'memory')
        'properties.template.containers[].volumeMounts[]' = @('volumeName', 'mountPath')
        'properties.template.containers[].probes[]' = @('type', 'httpGet', 'periodSeconds', 'timeoutSeconds', 'successThreshold',
            'failureThreshold')
        'properties.template.containers[].probes[].httpGet' = @('path', 'port')
    }
    job = [ordered]@{
        '' = @('name', 'location', 'tags', 'identity', 'properties')
        'tags' = @('vliteHaDeployment', 'vliteHaRole', 'vliteHaProduction', 'vliteHaStorage')
        'identity' = @('type', 'userAssignedIdentities')
        'properties' = @('environmentId', 'workloadProfileName', 'configuration', 'template')
        'properties.configuration' = @('triggerType', 'replicaTimeout', 'replicaRetryLimit', 'manualTriggerConfig', 'secrets')
        'properties.configuration.manualTriggerConfig' = @('parallelism', 'replicaCompletionCount')
        'properties.configuration.secrets[]' = @('name')
        'properties.template' = @('volumes', 'containers')
        'properties.template.volumes[]' = @('name', 'storageType', 'secrets')
        'properties.template.volumes[].secrets[]' = @('secretRef', 'path')
        'properties.template.containers[]' = @('name', 'image', 'command', 'args', 'env', 'resources', 'volumeMounts')
        'properties.template.containers[].resources' = @('cpu', 'memory')
        'properties.template.containers[].volumeMounts[]' = @('volumeName', 'mountPath')
    }
}
# L3-N1: the writer image root is the template's, /data/writer-images on the vlite-data EmptyDir (dd009-s2-interface.md
# section 5). Any other direct child of /data would carry its name into w0's and drv's command lines.
$script:VLiteS8WriterImageRoot = '/data/writer-images'
# L3-N1: an app's revision suffix, if it has one, is deploy.ps1's for templates.ps1: g<secret generation>-<12 lowercase
# hex digits>.
$script:VLiteS8RevisionSuffix = "\Ag$([int]$script:VLiteS8SecretGeneration)-[0-9a-f]{12}\z"
$script:VLiteS8ImageRepository = 'vlite-s8'
$script:VLiteS8DockerTarget = 'api'
# Decision 20(b) as amended by the coordinator (2026-12-07): ACR run cc1 of the BuildKit task was OOM-killed (rustc SIGKILL)
# compiling the build stage's in-image tests on the default 2-vCPU agent, so S8 builds with exactly these arguments, in this
# order: CI's docker-job settings (ci.yml's docker env) and the Dockerfile's release-publishing ones. The suite runs natively
# and in the docker job's test target at the exact candidate SHA, whose green CI precedes every go; only the five binaries
# the image copies are built, with the same features.
$script:VLiteS8ImageBuildArgs = @('VLITE_IMAGE_TESTS=0', 'VLITE_IMAGE_BINS=shipped')
$script:VLiteS8InputFields = @('schema', 'version', 'createdAt', 'runId', 'runActor', 'candidateSha', 'harnessSha', 'image', 'collector',
    'protocolVersion', 'flags', 'slices', 'configurations', 'identity', 'infrastructure', 'bodies', 'documents', 'tools',
    'limits', 'retention', 'approvals', 'logWorkspaceCustomerId')
$script:VLiteS8NoPolicyStart = 'no producer policy approval: the live run refuses at its start check (decision 35(g)); only a rehearsal (-AllowNoProducerPolicy) stops at the checkpoint instead'
# Batch 74 (s8-inputs version 9; the coordinator's ruling Q1): Run replays the go SHA's CI run from its capture.
$script:VLiteS8NoCiEvidence = 's8_run_refused: ciEvidence is required for Run'
$script:VLiteS8RequiredArtifacts = @{
    S1 = @('property', 'interleavings')
    S2 = @('preparedImage', 'privateRoot', 'bootstrapReceipt', 'cli', 'witnessLog')
    S3 = @('archiveAuthorization', 'dataAdmission', 'budgetAccounting')
    S4 = @('readerEnrollment', 'routing')
    S5 = @('lifecycleHold', 'operationReconciliation', 'regressions', 'profileMarker', 'managedTransfer')
    S6 = @('quarantine')
    S7 = @('twoProcess', 'template', 'integration', 'barrierMatrix')
}
$script:VLiteS8AppRoles = @('w0', 'gw')
$script:VLiteS8IdentityRoles = @('w0', 'gw', 'drv')
# Decision 35(h): s8-evidence holds the run's evidence packets; it is the fourth container, so the
# earlier three keep their places in every derived list.
$script:VLiteS8Containers = @('s8-data', 's8-authority', 's8-control', 's8-evidence')
$script:VLiteS8BuiltInRoles = @{
    'AcrPull' = '7f951dda-4ed3-4680-a7ca-43fe172d538d'
    'Storage Blob Data Contributor' = 'ba92f5b4-2d11-453d-a403-e96b0029c9fe'
    'Storage Blob Data Reader' = '2a2b9908-6ea1-4ae2-8e65-a410df84e7d1'
}
# Decision 20(f) least privilege: built-in role, scope ('registry' or a run container), assignee
# (an identity's role, or 'run' for the run actor).
# s8-authority is the coordination container. Decisions 23 and 25(b): the driver writes the
# control state and operations (s8-control), the authority (s8-authority) and, for seed-publish,
# the archive data (s8-data). It has no ARM right. F2e ruling 1 (decision 32): the absent
# reader's four grants, its control container and the driver's grant on that are dropped.
# Decision 35(h): so are the deferred second writer's four (AcrPull, its two Contributors and
# its Reader on s8-control). Decision 35(h) and decision 36 item 6: the run actor (assignee 'run',
# the authenticated deployer named by runActor) writes the evidence container, and drv reads it so
# packet B can read the packets; no other assignee has evidence access, and nobody has archive
# (s8-data) access beyond w0's and drv's grants.
$script:VLiteS8GrantMatrix = @(
    @('AcrPull', 'registry', 'w0'),
    @('AcrPull', 'registry', 'gw'), @('AcrPull', 'registry', 'drv'),
    @('Storage Blob Data Contributor', 's8-data', 'w0'),
    @('Storage Blob Data Contributor', 's8-authority', 'w0'),
    @('Storage Blob Data Contributor', 's8-authority', 'drv'),
    @('Storage Blob Data Reader', 's8-control', 'w0'),
    @('Storage Blob Data Reader', 's8-control', 'gw'), @('Storage Blob Data Contributor', 's8-control', 'drv'),
    @('Storage Blob Data Contributor', 's8-data', 'drv'),
    @('Storage Blob Data Reader', 's8-evidence', 'drv'),
    @('Storage Blob Data Contributor', 's8-evidence', 'run')
)

function Invoke-VLiteS8Git([string[]]$Arguments, [switch]$Bytes) {
    foreach ($argument in $Arguments) {
        if ($argument -match '["\r\n]') { throw 'unsafe git argument' }
    }
    $info = [Diagnostics.ProcessStartInfo]::new()
    $info.FileName = 'git'
    $info.WorkingDirectory = $script:VLiteS8Repo
    $info.Arguments = (($Arguments | ForEach-Object { '"' + $_ + '"' }) -join ' ')
    $info.UseShellExecute = $false
    $info.CreateNoWindow = $true
    $info.RedirectStandardOutput = $true
    $info.RedirectStandardError = $true
    # L1-F2: no inherited GIT_* variable routes this git to another repository or injects configuration (s8-go.ps1).
    Clear-VLiteS8GitEnvironment $info
    $process = [Diagnostics.Process]::new()
    $process.StartInfo = $info
    $buffer = [IO.MemoryStream]::new()
    try {
        $null = $process.Start()
        $errorRead = $process.StandardError.ReadToEndAsync()
        $process.StandardOutput.BaseStream.CopyTo($buffer)
        $process.WaitForExit()
        $errorText = $errorRead.GetAwaiter().GetResult()
        if ($process.ExitCode -ne 0) { throw "git $($Arguments[0]) failed: $errorText" }
        if ($Bytes) { return ,$buffer.ToArray() }
        return [Text.Encoding]::UTF8.GetString($buffer.ToArray()).TrimEnd("`r", "`n")
    } finally { $buffer.Dispose(); $process.Dispose() }
}

function Get-VLiteS8GitHash([string]$Sha, [string]$Path) {
    if ($Sha -cnotmatch '\A[0-9a-f]{40}\z' -or $Path -cnotmatch '\A[A-Za-z0-9_.-]+(?:/[A-Za-z0-9_.-]+)*\z' -or
        $Path -match '(^|/)\.\.?(/|$)') { throw 'malformed source SHA/path' }
    Get-VLiteS8Sha256 (Invoke-VLiteS8Git @('cat-file', 'blob', "${Sha}:$Path") -Bytes)
}

function Read-VLiteS8ProducerPolicy($Approval) {
    # h-wiring D4 (decision 35(g)): the producer policy document's exact bytes, read from git at the approval's
    # landed HA commit, as the harness reads other pinned blobs, at its one pinned path and with the pinned SHA-256.
    if ($Approval -isnot [Collections.IDictionary] -or $Approval.commit -isnot [string] -or $Approval.commit -cnotmatch '\A[0-9a-f]{40}\z' -or
        $Approval.sha256 -isnot [string] -or $Approval.sha256 -cnotmatch '\A[0-9a-f]{64}\z') {
        throw 'producerPolicyApproval must name a commit (40 lowercase hex) and a sha256 (64 lowercase hex)'
    }
    if ($Approval.path -cne $script:VLiteS8ProducerPolicyPath) { throw "producerPolicyApproval.path must be $script:VLiteS8ProducerPolicyPath" }
    try { $bytes = Invoke-VLiteS8Git @('cat-file', 'blob', "$($Approval.commit):$($Approval.path)") -Bytes } catch {
        throw 'producerPolicyApproval.path is not a document at producerPolicyApproval.commit'
    }
    if ((Get-VLiteS8Sha256 $bytes) -cne $Approval.sha256) { throw 'producerPolicyApproval.sha256 is not the SHA-256 of the document at producerPolicyApproval.commit' }
    return ,$bytes
}

function Get-VLiteS8LocalState {
    # L1-F2: the checkout whose HEAD and status these are is the harness's own: git's top level from its directory is
    # $script:VLiteS8Repo (Test-VLiteS8GitTopLevel, s8-go.ps1), not a checkout above it.
    $top = Invoke-VLiteS8Git @('rev-parse', '--show-toplevel')
    if (-not (Test-VLiteS8GitTopLevel $top $script:VLiteS8Repo)) { throw "git's checkout $top is not the harness checkout $script:VLiteS8Repo" }
    @{ head = (Invoke-VLiteS8Git @('rev-parse', '--verify', 'HEAD'))
        dirty = [bool](Invoke-VLiteS8Git @('status', '--porcelain', '--untracked-files=all')) }
}

# Pre-go lane 1, F1: each live sender and runner of Image, Rehearsal and Run checks the go itself, on its first request
# and before its token, so no seam or direct phase call can send without it. Nothing in the check is injectable: the
# real state of the executing checkout (clean, its HEAD the candidate), the go at that HEAD for the named mode
# (Test-VLiteS8Go, s8-go.ps1, with its own git), and the real UTC clock. Fixtures keep fake senders; a suite that builds
# a live sender shadows Assert-VLiteS8LiveGo, as it shadows az. Postflight and Cleanup need no go, since cleanup must
# work after one expires: their ARM sender only reads and deletes (New-VLiteS8ArmSender -ReadDelete). Run joins the live
# go (coordinator ruling, batch 73): one mechanism, the same go record (s8-go.ps1 admits Run).
$script:VLiteS8LiveGoModes = @('Image', 'Rehearsal', 'Run')

# T2-2 (coordinator ruling, batch 73): the live switch. Every default that reaches the Azure CLI or the network refuses
# unless the command line has set this switch; setting it is the command line's first statement, and nothing else sets
# it. Those defaults are: the ARM, log and evidence senders' token runners and HTTP handlers, the exporter's reader,
# phase 1's az runner and the run-actor probe. A sender given both of its seams is not a live default. So neither a
# suite nor a regression that drops one of its seams reaches a live default in process. A suite that starts the command
# line, as a child process or with &, is live there; its empty Azure CLI profile (s8-az-guard.test-helper.ps1) keeps
# that offline.
$script:VLiteS8Live = $false

function Assert-VLiteS8Live([string]$Default) {
    if (-not ($script:VLiteS8Live -is [bool] -and $script:VLiteS8Live)) { throw "s8_live_refused: $Default (only the command line runs a live default)" }
}

function Assert-VLiteS8LiveGo([string]$Mode, [string]$CandidateSha) {
    if ([Array]::IndexOf([string[]]$script:VLiteS8LiveGoModes, $Mode) -lt 0) { throw "s8_go_refused: live: no go mode $Mode" }
    if ($CandidateSha -cnotmatch '\A[0-9a-f]{40}\z') { throw 's8_go_refused: live: no candidate' }
    $state = Get-VLiteS8LocalState
    if ($state.dirty -isnot [bool] -or $state.dirty) { throw 's8_go_refused: live: the executing checkout is dirty or unverified' }
    if (-not [string]::Equals([string]$state.head, $CandidateSha, [StringComparison]::Ordinal)) {
        throw 's8_go_refused: live: the executing checkout''s HEAD is not the candidate'
    }
    $null = Test-VLiteS8Go -Repository $script:VLiteS8Repo -Head $state.head -Mode $Mode -Now ([DateTime]::UtcNow)
}

function New-VLiteS8LiveGoCheck([string]$Mode, [string]$CandidateSha) {
    # The check a live sender or runner makes before its first request, for its mode and candidate. Once passed it stays
    # passed for that sender; a refusal throws and is never kept as a pass. A mode, candidate or check that is not there
    # refuses at once, when the sender is built.
    if ([Array]::IndexOf([string[]]$script:VLiteS8LiveGoModes, $Mode) -lt 0) { throw "s8_go_refused: live: no go mode $Mode" }
    if ($CandidateSha -cnotmatch '\A[0-9a-f]{40}\z') { throw 's8_go_refused: live: no candidate' }
    $assert = ${function:Assert-VLiteS8LiveGo}
    if ($null -eq $assert) { throw 's8_go_refused: live: the go check is not loaded' }
    $state = @{ passed = $false }
    return {
        if (-not $state.passed) {
            & $assert $Mode $CandidateSha
            $state.passed = $true
        }
    }.GetNewClosure()
}

function Test-VLiteS8Count($Value) { ($Value -is [int] -or $Value -is [long]) -and $Value -ge 0 }

function Test-VLiteS8Int($Value, [long]$Minimum, [long]$Maximum) {
    ($Value -is [int] -or $Value -is [long]) -and $Value -ge $Minimum -and $Value -le $Maximum
}

function New-VLiteS8Guid([string]$Text) {
    # Same derivation as Get-VLiteHaDeterministicGuid (templates.ps1 needs PowerShell 7.2).
    $algorithm = [Security.Cryptography.SHA256]::Create()
    try { $hash = $algorithm.ComputeHash([Text.Encoding]::UTF8.GetBytes($Text)) } finally { $algorithm.Dispose() }
    ([guid]::new([byte[]]$hash[0..15])).ToString()
}

function Read-VLiteS8RecordBytes([string]$Root, $Record, [string]$Label) {
    if ($Record -isnot [Collections.IDictionary]) { throw "missing object: $Label" }
    foreach ($field in 'path', 'sha256') {
        if ($Record[$field] -isnot [string] -or [string]::IsNullOrWhiteSpace($Record[$field])) { throw "missing required input: $Label.$field" }
    }
    Assert-VLiteS8Hash $Record.sha256 "$Label.sha256"
    $bytes = [IO.File]::ReadAllBytes((Resolve-VLiteS8EvidencePath $Root $Record.path))
    if ((Get-VLiteS8Sha256 $bytes) -cne $Record.sha256) { throw "$Label hash mismatch" }
    return ,$bytes
}

function Test-VLiteS8InputKey($Inputs, [string]$Name) {
    # An s8-inputs member by its exact name (batch 74): neither case nor an ignorable character (U+00AD, U+200B, ...)
    # makes another name this one. QDW is in s8-ordinal's pending list, so the new code compares ordinally itself.
    if ($Inputs -isnot [Collections.IDictionary]) { return $false }
    foreach ($key in @($Inputs.Keys)) {
        if ([string]::Equals([string]$key, $Name, [StringComparison]::Ordinal)) { return $true }
    }
    return $false
}

function Assert-VLiteS8InputMembers($Object, [string[]]$Members, [string]$Label) {
    # Exactly these members, each by its exact name (batch 74).
    if ($Object -isnot [Collections.IDictionary]) { throw "missing object: $Label" }
    foreach ($member in $Members) {
        if (-not (Test-VLiteS8InputKey $Object $member)) { throw "missing required input: $Label.$member" }
    }
    foreach ($key in @($Object.Keys)) {
        if ([Array]::IndexOf($Members, [string]$key) -lt 0) { throw "unknown input field: $Label.$key" }
    }
}

function Assert-VLiteS8CiEvidence($Value, [string]$InputRoot, [switch]$Unpinned) {
    # Batch 74 (s8-inputs version 9; the coordinator's ruling Q1): the go SHA's CI run, which Run replays from its capture
    # (dd009-s8-run-composition.md sections 2.3 and 3). The repository and the run's numbers are what
    # Get-VLiteS8GitHubRoot admits (s8-github-capture.ps1); the capture is a record in the run folder, checked by its exact
    # bytes' SHA-256 alone, since its content is the replay's to judge. Unpinned: the run to capture, before its capture
    # exists (s8-capture-inputs version 1, -Mode Capture), so exactly {repository, runId, attempt}.
    $members = @('repository', 'runId', 'attempt', 'capture')
    if ($Unpinned) { $members = @('repository', 'runId', 'attempt') }
    Assert-VLiteS8InputMembers $Value $members 'ciEvidence'
    $repository = $Value['repository']
    if ($repository -isnot [string] -or -not ($repository -cmatch '\A[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+\z') -or
        $repository -cmatch '(?:\A|/)\.{1,2}(?:/|\z)') {
        throw 'ciEvidence.repository must be owner/name: two segments of A-Za-z0-9_.- characters, neither . nor ..'
    }
    # JSON integers only: a string, a fraction or a boolean is refused, never converted.
    foreach ($member in 'runId', 'attempt') {
        if (-not (Test-VLiteS8Int $Value[$member] 1 9007199254740991)) { throw "ciEvidence.$member must be a JSON integer from 1 to 2^53-1" }
    }
    if ($Unpinned) { return }
    Assert-VLiteS8InputMembers $Value['capture'] @('path', 'sha256') 'ciEvidence.capture'
    $null = Read-VLiteS8RecordBytes $InputRoot $Value['capture'] 'ciEvidence.capture'
}

function Read-VLiteS8RecordText([string]$Root, $Record, [string]$Label) {
    $bytes = Read-VLiteS8RecordBytes $Root $Record $Label
    try { $text = [Text.UTF8Encoding]::new($false, $true).GetString($bytes) } catch { throw "$Label is not UTF-8 text" }
    if ($text.Length -and $text[0] -eq [char]0xfeff) { $text = $text.Substring(1) }
    return $text
}

function Read-VLiteS8RecordJson([string]$Root, $Record, [string]$Label) {
    $imageReceipt = [string]::Equals($Label, 'image.receipt', [StringComparison]::Ordinal)
    if ($imageReceipt) {
        $bytes = Read-VLiteS8RecordBytes $Root $Record $Label
        try { $text = [Text.UTF8Encoding]::new($false, $true).GetString($bytes) } catch { throw "$Label is not UTF-8 text" }
    } else { $text = Read-VLiteS8RecordText $Root $Record $Label }
    # Batch 72b review F3: a fixed refusal, since the parser's error repeats the text it stopped at (a key or a value).
    try { $value = ConvertFrom-VLiteS8Json $text } catch { throw "$Label is not valid JSON" }
    if ($imageReceipt) {
        $canonical = [Text.Encoding]::UTF8.GetString((ConvertTo-VLiteS8ImageReceiptBytes $value))
        if (-not [string]::Equals($text, $canonical, [StringComparison]::Ordinal)) {
            throw 'image.receipt must be canonical v3 without BOM or trailing LF'
        }
    }
    return ,$value
}

function Get-VLiteS8RunIds([string]$RunId) {
    if ($RunId -cnotmatch '\A[0-9a-f]{12}\z') { throw 'runId must be 12 lowercase hex characters' }
    $providers = "$script:VLiteS8Root/providers"
    $ids = @{ identities = @{}; apps = @{}; containers = @{} }
    foreach ($role in $script:VLiteS8IdentityRoles) {
        $ids.identities[$role] = "$providers/Microsoft.ManagedIdentity/userAssignedIdentities/vha-s8-$RunId-id-$role"
    }
    foreach ($role in $script:VLiteS8AppRoles) { $ids.apps[$role] = "$providers/Microsoft.App/containerApps/vha-s8-$RunId-$role" }
    $ids.job = "$providers/Microsoft.App/jobs/vha-s8-$RunId-drv"
    $ids.account = "$providers/Microsoft.Storage/storageAccounts/vhas8$RunId"
    foreach ($container in $script:VLiteS8Containers) {
        $ids.containers[$container] = "$($ids.account)/blobServices/default/containers/$container"
    }
    $ids.registry = "$providers/Microsoft.ContainerRegistry/registries/vhas8${RunId}acr"
    $ids.loginServer = "vhas8${RunId}acr.azurecr.io"
    return $ids
}

function Get-VLiteS8PlanResources([string]$RunId) {
    # Plan order: the imported registry, identities, storage, then the apps and job (phase 2 creates drv's job first,
    # for its capacity probe, section 8), then one
    # job per driver step, which only its step creates (item 5), then one job per request step's
    # planned (step, n), which phase 2 creates before the checkpoint (decision 41). A step whose job
    # name can't fit the job grammar refuses here, so every plan refuses it.
    $ids = Get-VLiteS8RunIds $RunId
    $root = $script:VLiteS8Root
    $entries = [Collections.Generic.List[object]]::new()
    $entries.Add(@{ id = $ids.registry; type = 'Microsoft.ContainerRegistry/registries'; name = "vhas8${RunId}acr"; parentId = $root; role = '' })
    foreach ($role in $script:VLiteS8IdentityRoles) {
        $entries.Add(@{ id = $ids.identities[$role]; type = 'Microsoft.ManagedIdentity/userAssignedIdentities'
            name = "vha-s8-$RunId-id-$role"; parentId = $root; role = $role })
    }
    $entries.Add(@{ id = $ids.account; type = 'Microsoft.Storage/storageAccounts'; name = "vhas8$RunId"; parentId = $root; role = '' })
    foreach ($container in $script:VLiteS8Containers) {
        $entries.Add(@{ id = $ids.containers[$container]; type = 'Microsoft.Storage/storageAccounts/blobServices/containers'
            name = "vhas8$RunId/default/$container"; parentId = "$($ids.account)/blobServices/default"; role = '' })
    }
    foreach ($role in $script:VLiteS8AppRoles) {
        $entries.Add(@{ id = $ids.apps[$role]; type = 'Microsoft.App/containerApps'; name = "vha-s8-$RunId-$role"; parentId = $root; role = $role })
    }
    $entries.Add(@{ id = $ids.job; type = 'Microsoft.App/jobs'; name = "vha-s8-$RunId-drv"; parentId = $root; role = 'drv' })
    foreach ($step in (Get-VLiteS8DriverSteps $RunId)) {
        $entries.Add(@{ id = "$root/providers/Microsoft.App/jobs/$($step.job)"; type = 'Microsoft.App/jobs'; name = $step.job
            parentId = $root; role = 'drv'; step = $step.step })
    }
    foreach ($step in (Get-VLiteS8RequestSteps $RunId)) {
        for ($n = 0; $n -lt $step.pool; $n++) {
            $entries.Add(@{ id = "$root/providers/Microsoft.App/jobs/$($step.jobs[$n])"; type = 'Microsoft.App/jobs'; name = $step.jobs[$n]
                parentId = $root; role = 'drv'; requestStep = $step.step; n = $n })
        }
    }
    return ,$entries.ToArray()
}

function Assert-VLiteS8RunActor($RunActor) {
    # Decision 36 item 6 (s8-inputs version 6): the run actor is the authenticated deployer, not a run
    # identity, so the manifest names it exactly: its object ID as a lowercase GUID, and its type.
    if ($RunActor -isnot [Collections.IDictionary]) { throw 'runActor must be an object with exactly objectId and principalType' }
    foreach ($key in @($RunActor.Keys)) {
        if ($key -cnotin @('objectId', 'principalType')) { throw "unknown input field: runActor.$key" }
    }
    if ($RunActor['objectId'] -isnot [string] -or $RunActor['objectId'] -cnotmatch $script:VLiteS8GuidPattern) {
        throw 'runActor.objectId must be the run actor''s object ID as a lowercase GUID'
    }
    if ($RunActor['principalType'] -isnot [string] -or $RunActor['principalType'] -cnotin @('User', 'ServicePrincipal')) {
        throw 'runActor.principalType must be User or ServicePrincipal'
    }
}

function Get-VLiteS8PlanGrants([string]$RunId, $RunActor) {
    $ids = Get-VLiteS8RunIds $RunId
    Assert-VLiteS8RunActor $RunActor
    $grants = foreach ($row in $script:VLiteS8GrantMatrix) {
        $scope = if ($row[1] -ceq 'registry') { $ids.registry } else { $ids.containers[$row[1]] }
        $roleGuid = $script:VLiteS8BuiltInRoles[$row[0]]
        # Deterministic, so a retried run derives the same exact assignment IDs: an identity's grant
        # from the identity's resource ID, the run actor's from its object ID (decision 36 item 6).
        $assignee = if ($row[2] -ceq 'run') { $RunActor.objectId } else { $ids.identities[$row[2]] }
        $name = New-VLiteS8Guid "vlite-s8-grant|$RunId|$scope|$roleGuid|$assignee"
        $grant = @{ id = "$scope/providers/Microsoft.Authorization/roleAssignments/$name"; type = 'Microsoft.Authorization/roleAssignments'
            name = $name; parentId = $scope; scope = $scope; roleName = $row[0]
            roleDefinitionId = "/subscriptions/$script:VLiteS8Subscription/providers/Microsoft.Authorization/roleDefinitions/$roleGuid"
            assigneeRole = $row[2]; assigneeId = $assignee }
        if ($row[2] -ceq 'run') { $grant.assigneeId = $null; $grant.assigneeObjectId = $assignee }
        $grant
    }
    return ,@($grants)
}

function Assert-VLiteS8PlanShape($Resources, $Grants, $Originals) {
    $ids = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
    $scopes = @($Resources | Where-Object {
        $_.type -cin @('Microsoft.ContainerRegistry/registries', 'Microsoft.Storage/storageAccounts/blobServices/containers')
    } | ForEach-Object { $_.id })
    foreach ($entry in @($Resources) + @($Grants)) {
        if ($entry.id -isnot [string] -or -not $entry.id.StartsWith("$script:VLiteS8Root/providers/", [StringComparison]::Ordinal) -or
            -not $ids.Add($entry.id) -or $entry.id -cin @($Originals | ForEach-Object { $_.id })) {
            throw 'plan contains a duplicate, original or out-of-group resource ID'
        }
    }
    foreach ($grant in $Grants) {
        $roleGuid = $grant.roleDefinitionId.Substring($grant.roleDefinitionId.LastIndexOf('/') + 1)
        if ($grant.scope -cnotin $scopes -or $roleGuid -cnotin @($script:VLiteS8BuiltInRoles.Values) -or
            ($grant.roleName -ceq 'AcrPull') -ne ($grant.scope -clike '*/Microsoft.ContainerRegistry/registries/*')) {
            throw 'plan grant must be a built-in role at an exact run container or registry scope'
        }
    }
}

function Assert-VLiteS8Originals($Originals, [string]$ManagedGroupId) {
    if ($Originals -isnot [array] -or $Originals.Count -ne $script:VLiteS8Originals.Count) {
        throw 'baseline requires exactly the seven decision-20(e) originals'
    }
    $expected = [Collections.Generic.Dictionary[string, object]]::new([StringComparer]::Ordinal)
    foreach ($original in $script:VLiteS8Originals) { $expected[$original.id] = $original }
    $ids = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
    foreach ($item in $Originals) {
        if ($item -isnot [Collections.IDictionary] -or $item.id -isnot [string] -or -not $ids.Add($item.id) -or
            -not $expected.ContainsKey($item.id) -or $item.type -cne $expected[$item.id].type -or
            $item.name -cne $expected[$item.id].name) {
            throw 'baseline original ID/type/name mismatch or duplicate'
        }
    }
    if ($ManagedGroupId -cne $script:VLiteS8ManagedGroupId) { throw 'baseline managed ME_ group must be the decision-20(e) group' }
}

function Test-VLiteS8RunTags($Tags, [string]$RunId, [string]$Label) {
    if ($Tags -isnot [Collections.IDictionary] -or @($Tags.Keys).Count -ne 3 -or $Tags.vliteMeasurement -cne $RunId -or
        $Tags.vliteMeasurementOwner -cne 'ha-harness' -or $Tags.vliteMeasurementExpires -isnot [string] -or
        $Tags.vliteMeasurementExpires -cnotmatch '\A\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}Z\z') {
        throw "$Label must be exactly the three run measurement tags"
    }
}

function Test-VLiteS8ImageReceipt($Receipt, $Inputs) {
    $fields = @('schema', 'runId', 'candidateSha', 'registryId', 'loginServer', 'repository', 'tag', 'digest', 'platform',
        'dockerfile', 'target', 'buildArgs', 'buildRunId', 'builtAt', 'phase1PlanSha256', 'registryOperationId',
        'registryBodySha256', 'registryTags', 'baselineSha256', 'binary_sha256', 'binary_run_id')
    if ($Receipt -isnot [Collections.IDictionary]) { throw 'image receipt must be a JSON object' }
    Assert-VLiteS8ImageReceiptProfile $Receipt
    foreach ($key in @($Receipt.Keys)) { if (-not [Linq.Enumerable]::Contains([string[]]$fields, [string]$key, [StringComparer]::Ordinal)) { throw "unknown image receipt field: $key" } }
    foreach ($field in $fields) { if (-not $Receipt.Contains($field)) { throw "image receipt missing $field" } }
    if (-not [string]::Equals($Receipt.schema, $script:VLiteS8ImageReceiptSchema, [StringComparison]::Ordinal)) { throw 'unknown image receipt schema' }
    Assert-VLiteS8Hash $Receipt.binary_sha256 'image receipt binary_sha256'
    if ($Receipt.binary_run_id -isnot [string] -or $Receipt.binary_run_id -cnotmatch '\A[A-Za-z0-9]{1,32}\z' -or
        [string]::Equals($Receipt.binary_run_id, $Receipt.buildRunId, [StringComparison]::Ordinal)) {
        throw 'image receipt binary_run_id malformed or equals buildRunId'
    }
    if ($Receipt.runId -cne $Inputs.runId -or $Receipt.candidateSha -cne $Inputs.candidateSha -or
        $Receipt.tag -cne $Inputs.candidateSha) { throw 'image receipt is not for this run and candidate' }
    $ids = Get-VLiteS8RunIds $Inputs.runId
    if ($Receipt.registryId -cne $ids.registry -or $Receipt.loginServer -cne $ids.loginServer -or
        $Receipt.repository -cne $script:VLiteS8ImageRepository) { throw 'image receipt registry is not the run-owned ACR' }
    # Decision 20(b), as amended (2026-12-07): the production Dockerfile target with exactly the release-publishing build
    # arguments, in order, each compared ordinally.
    $buildArgs = $Receipt.buildArgs -is [array] -and $Receipt.buildArgs.Count -eq $script:VLiteS8ImageBuildArgs.Count
    for ($i = 0; $buildArgs -and $i -lt $script:VLiteS8ImageBuildArgs.Count; $i++) {
        $buildArgs = $Receipt.buildArgs[$i] -is [string] -and [string]::Equals($Receipt.buildArgs[$i], $script:VLiteS8ImageBuildArgs[$i], [StringComparison]::Ordinal)
    }
    if ($Receipt.dockerfile -cne 'Dockerfile' -or $Receipt.target -cne $script:VLiteS8DockerTarget -or
        -not $buildArgs -or $Receipt.platform -cne 'linux/amd64') {
        throw 'image receipt is not the production api build (decision 20b)'
    }
    if ($Receipt.digest -isnot [string] -or $Receipt.digest -cnotmatch '\Asha256:[0-9a-f]{64}\z' -or
        $Inputs.image.reference -cne "$($ids.loginServer)/$($script:VLiteS8ImageRepository)@$($Receipt.digest)") {
        throw 'image.reference must be the receipt digest in the run-owned ACR'
    }
    if ($Receipt.buildRunId -isnot [string] -or $Receipt.buildRunId -cnotmatch '\A[A-Za-z0-9]{1,32}\z') {
        throw 'image receipt buildRunId malformed'
    }
    try { $null = ConvertTo-VLiteS8InputTime $Receipt.builtAt } catch { throw 'image receipt builtAt needs an offset-bearing time' }
    Assert-VLiteS8Hash $Receipt.phase1PlanSha256 'image receipt phase1PlanSha256'
    Assert-VLiteS8Hash $Receipt.registryBodySha256 'image receipt registryBodySha256'
    Assert-VLiteS8Hash $Receipt.baselineSha256 'image receipt baselineSha256'
    if ($Receipt.registryOperationId -cne (Get-VLiteS8OperationId @{ type = 'Microsoft.ContainerRegistry/registries' })) {
        throw 'image receipt registryOperationId is not the phase-1 registry create'
    }
    Test-VLiteS8RunTags $Receipt.registryTags $Inputs.runId 'image receipt registryTags'
}

function Get-VLiteS8PhaseOnePlanBytes([string]$Root, $Record, [string]$PlanSha256) {
    # Foundation ruling (ii): phase 1's plan hash is its s8-image-inputs manifest's canonical bytes (New-VLiteS8ImagePlan),
    # so image.phase1Inputs must be that manifest. Its canonical bytes are what the checkpoint retains as phase1_plan.
    $text = Read-VLiteS8RecordText $Root $Record 'image.phase1Inputs'
    try { $value = ConvertFrom-VLiteS8Json $text } catch { throw 'image.phase1Inputs is not valid JSON' }
    # ConvertFrom-VLiteS8Json yields a top-level array's items, so only the text tells an object from an array of one.
    if (-not $text.TrimStart().StartsWith('{', [StringComparison]::Ordinal) -or $value -isnot [Collections.IDictionary]) {
        throw 'image.phase1Inputs must be a JSON object'
    }
    $bytes = [Text.Encoding]::UTF8.GetBytes((ConvertTo-VLiteS8Canonical $value))
    if ((Get-VLiteS8Sha256 $bytes) -cne $PlanSha256) {
        throw 'image.phase1Inputs is not phase 1''s manifest: its canonical bytes do not hash to the receipt''s phase1PlanSha256'
    }
    return ,$bytes
}

function Test-VLiteS8ArgPair($Arguments, [string]$Flag, [string]$Value) {
    for ($i = 0; $i + 1 -lt $Arguments.Count; $i++) {
        if ($Arguments[$i] -ceq $Flag -and $Arguments[$i + 1] -ceq $Value) { return $true }
    }
    return $false
}

function Assert-VLiteS8Body([string]$Role, $Body, [Collections.IDictionary]$Context) {
    $label = "bodies.$Role"
    $ids = $Context.ids
    if ($Body -isnot [Collections.IDictionary]) { throw "$label must be a JSON object" }
    # PSBase: a body field named keys would otherwise stand in for the body's own keys. L3-N1: the refusal names no field.
    # Batch 72b review F1: membership and every exact value below compare ordinally, as strings. PowerShell's -ceq, -cne,
    # -cin and -cnotin compare text by culture, which ignores characters such as U+00AD, U+200D, U+2060, U+FEFF and
    # U+0000, and -cne against a one-element list filters the list.
    $top = [string[]]@('name', 'location', 'tags', 'identity', 'properties')
    foreach ($key in @($Body.PSBase.Keys)) {
        if ([Array]::IndexOf($top, [string]$key) -lt 0) {
            throw "$label unsupported field: templates.ps1 generates only name, location, tags, identity and properties at a body's top level, and no other field is admitted (L3-N1)"
        }
    }
    $job = $Role -ceq 'drv'
    $resourceId = if ($job) { $ids.job } else { $ids.apps[$Role] }
    if ($Body.Contains('name') -and -not (Test-VLiteS8Text $Body.name $resourceId.Substring($resourceId.LastIndexOf('/') + 1))) {
        throw "$label name is not the planned resource"
    }
    if (-not (Test-VLiteS8Text $Body.location $script:VLiteS8Location)) { throw "$label location must be $script:VLiteS8Location" }
    if ($Body.Contains('tags')) {
        if ($Body.tags -isnot [Collections.IDictionary]) { throw "$label tags must be an object" }
        if (@($Body.tags.Keys | Where-Object { $_ -like 'vliteMeasurement*' }).Count) {
            throw "$label must not carry measurement tags; the harness adds them (G8)"
        }
    }
    $identity = $Body.identity
    if ($identity -isnot [Collections.IDictionary] -or -not (Test-VLiteS8Text $identity.type 'UserAssigned') -or
        $identity.userAssignedIdentities -isnot [Collections.IDictionary] -or
        @($identity.userAssignedIdentities.PSBase.Keys).Count -ne 1 -or
        -not (Test-VLiteS8Text ([string]@($identity.userAssignedIdentities.PSBase.Keys)[0]) $ids.identities[$Role])) { throw "$label must use only its run identity" }
    # Batch 72b review (coordinator ruling): every field name and text value of the body is printable ASCII, as
    # templates.ps1 generates it, so no invisible or other character can carry a literal past an exact check. It follows
    # the top-level checks above, and the refusal names no field and no value.
    if (-not (Test-VLiteS8PrintableAscii $Body)) {
        throw "$label must hold only printable ASCII (0x20-0x7E) in every field name and text value, as templates.ps1 generates it: an invisible or other character could carry a literal past the exact checks (batch 72b review)"
    }
    $properties = $Body.properties
    if ($properties -isnot [Collections.IDictionary] -or $properties.configuration -isnot [Collections.IDictionary] -or
        $properties.template -isnot [Collections.IDictionary]) { throw "$label needs properties.configuration and properties.template" }
    $environmentKeys = @(@('managedEnvironmentId', 'environmentId') | Where-Object { $properties.Contains($_) })
    if ($environmentKeys.Count -ne 1 -or -not (Test-VLiteS8Text $properties[$environmentKeys[0]] $script:VLiteS8EnvironmentId)) {
        throw "$label must target the reused qual environment (decision 20i)"
    }
    if ($properties.Contains('workloadProfileName') -and -not (Test-VLiteS8Text $properties.workloadProfileName 'Consumption')) {
        throw "$label must use the environment's Consumption workload profile"
    }
    $configuration = $properties.configuration
    $template = $properties.template
    if ($configuration.Contains('registries')) { throw "$label must not set registries; the harness binds the run ACR (decision 20d)" }
    $secretNames = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    # Direct assignment: an if-expression would unroll a one-element array.
    $secrets = @()
    if ($configuration.Contains('secrets')) { $secrets = $configuration.secrets }
    if ($secrets -isnot [array]) { throw "$label secrets must be an array" }
    foreach ($secret in $secrets) {
        if ($secret -isnot [Collections.IDictionary] -or @($secret.Keys).Count -ne 1 -or $secret.name -isnot [string] -or
            $secret.name -cnotmatch '\A[a-z0-9](?:[a-z0-9.-]*[a-z0-9])?\z' -or -not $secretNames.Add($secret.name)) {
            throw "$label secrets must be names only (values are injected at dispatch)"
        }
    }
    if ($job) {
        $manual = $configuration.manualTriggerConfig
        if (-not (Test-VLiteS8Text $configuration.triggerType 'Manual') -or $configuration.Contains('ingress') -or
            -not (Test-VLiteS8Int $configuration.replicaRetryLimit 0 0) -or $manual -isnot [Collections.IDictionary] -or
            -not (Test-VLiteS8Int $manual.parallelism 1 1) -or -not (Test-VLiteS8Int $manual.replicaCompletionCount 1 1)) {
            throw "$label must be one manual execution: parallelism 1, completions 1, retries 0, no ingress"
        }
    } else {
        $ingress = $configuration.ingress
        if ($null -ne $ingress -and ($ingress -isnot [Collections.IDictionary] -or $ingress.external -isnot [bool] -or
            $ingress.external -or $ingress.Contains('customDomains'))) {
            throw "$label ingress must be internal (no public endpoint for run apps)"
        }
        $limit = if ($Role -ceq 'gw') { [long]$Context.maxReplicas } else { 1 }
        if ($template.scale -isnot [Collections.IDictionary] -or -not (Test-VLiteS8Int $template.scale.maxReplicas 1 $limit)) {
            throw "$label maxReplicas must be 1..$limit"
        }
    }
    $containers = $template.containers
    if ($containers -isnot [array] -or $containers.Count -ne 1 -or $containers[0] -isnot [Collections.IDictionary] -or
        -not (Test-VLiteS8Text $containers[0].name 'vlite')) { throw "$label must have a single vlite container" }
    $container = $containers[0]
    if (-not (Test-VLiteS8Text $container.image $Context.imageReference)) { throw "$label image must be the phase-1 digest" }
    # The role checks below read args, so they see the whole command line only when command is the server alone.
    $command = $container.command
    if ($command -isnot [array] -or $command.Count -ne 1 -or -not (Test-VLiteS8Text $command[0] $script:VLiteS8ServerCommand)) {
        throw "$label command must be exactly [`"$script:VLiteS8ServerCommand`"]: no shell and no flags outside args"
    }
    $environment = @()
    if ($container.Contains('env')) { $environment = $container.env }
    if ($environment -isnot [array]) { throw "$label env must be an array" }
    # Pre-go review F2 (rulings R1 and R2): env is exactly what templates.ps1 generates for this role, so no credential
    # or other value reaches a body, the plan or evidence. An app carries the four projection-witness variables, in
    # templates.ps1's order, with this run's values: identity.deploymentId (in the product witness's grammar), the planned
    # app's name, its template role in lower case and the secret generation. The job carries none. No refusal echoes a value.
    $witness = [string[]]@('VLITE_HA_PROJECTION_DEPLOYMENT_ID', 'VLITE_HA_PROJECTION_APP_NAME', 'VLITE_HA_PROJECTION_ROLE',
        'VLITE_HA_PROJECTION_GENERATION')
    $expected = [string[]]@()
    $derived = [string[]]@()
    if (-not $job) {
        if ($Context.deploymentId -isnot [string] -or $Context.deploymentId -cnotmatch '\A[a-z0-9][a-z0-9-]{0,62}\z') {
            throw ("identity.deploymentId must match ^[a-z0-9][a-z0-9-]{0,62}`$, the product's projection-witness grammar " +
                "(secret_projection.rs): $label env carries it as VLITE_HA_PROJECTION_DEPLOYMENT_ID (pre-go review F2)")
        }
        $appName = $resourceId.Substring($resourceId.LastIndexOf([char]'/') + 1)
        $templateRole = 'writer'
        if ([string]::Equals($Role, 'gw', [StringComparison]::Ordinal)) { $templateRole = 'gateway' }
        $generation = [string][int]$script:VLiteS8SecretGeneration
        $expected = [string[]]@($Context.deploymentId, $appName, $templateRole, $generation)
        $derived = [string[]]@('identity.deploymentId', "the planned app name $appName", $templateRole, $generation)
    }
    $listed = [Collections.Generic.List[string]]::new()
    foreach ($variable in $environment) {
        if ($variable -isnot [Collections.IDictionary] -or $variable.name -isnot [string]) { throw "$label env entries need a name" }
        if ($variable.name -ceq 'VLITE_HA_CONTROL') { throw "$label sets VLITE_HA_CONTROL: barrier hooks are S7-only (decision 20b)" }
        if ($variable.Contains('secretRef')) { throw "$label must not read a secret from env (secrets are files under /run/vlite)" }
        # Decision 27(a): w0's own rule below refuses its memory bindings, with its own message.
        if ([string]::Equals($Role, 'w0', [StringComparison]::Ordinal) -and
            [string]::Equals($variable.name, 'VLITE_MEMORY_BINDINGS_FILE', [StringComparison]::Ordinal)) { continue }
        if ($job) {
            throw "$label env must be empty, as templates.ps1's job env is: no variable is admitted, so no credential reaches a body, the plan or evidence (pre-go review F2)"
        }
        $at = [Array]::IndexOf($witness, $variable.name)
        if ($at -lt 0) {
            throw "$label env may set only the four VLITE_HA_PROJECTION_* variables templates.ps1 generates for this role: no other variable is admitted, so no credential reaches a body, the plan or evidence (pre-go review F2)"
        }
        if (-not [string]::Equals((Get-VLiteS8SortedKeys $variable), 'name,value', [StringComparison]::Ordinal) -or $variable.value -isnot [string]) {
            throw "$label env entries must be exactly {name, value} with a string value, as templates.ps1 generates them: no valueFrom or other field (pre-go review F2)"
        }
        if (-not [string]::Equals($variable.value, $expected[$at], [StringComparison]::Ordinal)) {
            throw "$label env $($witness[$at]) must be $($derived[$at]), as templates.ps1 derives it for this role and run (pre-go review F2)"
        }
        $listed.Add($witness[$at])
    }
    if (-not $job -and -not [string]::Equals(($listed -join ','), ($witness -join ','), [StringComparison]::Ordinal)) {
        throw "$label env must set each of the four VLITE_HA_PROJECTION_* variables once, in templates.ps1's order: VLITE_HA_PROJECTION_DEPLOYMENT_ID, VLITE_HA_PROJECTION_APP_NAME, VLITE_HA_PROJECTION_ROLE, VLITE_HA_PROJECTION_GENERATION (pre-go review F2)"
    }
    $volumes = @()
    if ($template.Contains('volumes')) { $volumes = $template.volumes }
    if ($volumes -isnot [array]) { throw "$label volumes must be an array" }
    foreach ($volume in $volumes) {
        # The review of 4b4b8443, N1: the storage type is one string, compared ordinally. -cnotin compared a one-element
        # list as its text, so ["EmptyDir"] passed here, and the shape check and Get-VLiteS8DataVolume took it as EmptyDir.
        if ($volume -isnot [Collections.IDictionary] -or
            -not ((Test-VLiteS8Text $volume.storageType 'Secret') -or (Test-VLiteS8Text $volume.storageType 'EmptyDir'))) {
            throw "$label volume storage must be Secret or EmptyDir (no file shares)"
        }
        if ($volume.storageType -ceq 'Secret') {
            foreach ($projection in @($volume.secrets)) {
                if ($projection -isnot [Collections.IDictionary] -or -not $secretNames.Contains([string]$projection.secretRef)) {
                    throw "$label Secret volume references an undeclared secret"
                }
            }
        }
    }
    Assert-VLiteS8SecretProjection $Role $secretNames $volumes $container $label
    $arguments = @($container.args)
    $capacityFlags = @($arguments | Where-Object { [string]::Equals([string]$_, '--writer-image-capacity-file', [StringComparison]::Ordinal) }).Count
    switch ($Role) {
        # Ruling A: w0 is disposable-v1. Decision 23 retired the legacy seed writer of 20(a):
        # seed-publish creates the marked record, and no legacy writer runs on one. Section 8: its root
        # is a direct child of /data, whose volume drv's probe measures through the root's parent.
        { $_ -ceq 'w0' } {
            $root = Get-VLiteS8ArgumentValue ([string[]]$arguments) '--writer-image-root'
            $direct = $null -ne $root
            if ($direct) { try { Assert-VLiteS8ImageRoot $root } catch { $direct = $false } }
            if (-not (Test-VLiteS8ArgPair $arguments '--writer-profile' 'disposable-v1') -or
                -not (Test-VLiteS8ArgPair $arguments '--serve-mode' 'writer') -or -not $direct) {
                throw "$label must run --writer-profile disposable-v1 with --writer-image-root a direct child of /data (ruling A: no legacy writer runs on a marked record; section 8: drv's probe measures that root's parent, the /data volume)"
            }
            # Section 8: the writer starts only with the capacity file phase 2 generates, its own projected secret.
            if ($capacityFlags -ne 1 -or -not (Test-VLiteS8ArgPair $arguments '--writer-image-capacity-file' $script:VLiteS8CapacityFilePath)) {
                throw "$label must pass --writer-image-capacity-file $script:VLiteS8CapacityFilePath once: the measured capacity file phase 2 generates (section 8)"
            }
            $null = Get-VLiteS8DataVolume $Body $label
            # F2 ruling 4: the product refuses these at startup (writer_memory_bindings_unsupported); admission refuses first.
            if ($arguments -ccontains '--memory-bindings-file' -or
                @($environment | Where-Object { $_.name -ceq 'VLITE_MEMORY_BINDINGS_FILE' }).Count) {
                throw "$label must not configure memory bindings (--memory-bindings-file or VLITE_MEMORY_BINDINGS_FILE): a disposable-v1 writer serves none (decision 27(a))"
            }
        }
        'gw' {
            if ($arguments.Count -eq 0 -or $arguments[0] -cne 'gateway') { throw "$label must run the gateway subcommand" }
            if ($capacityFlags -ne 0) { throw "$label must not pass --writer-image-capacity-file: only w0 reads the capacity file (section 8)" }
        }
        # F2d ruling 1: drv's own template is the capacity probe on the writers' volume spec.
        { [string]::Equals($_, 'drv', [StringComparison]::Ordinal) } { Assert-VLiteS8ProbeBody $Body $arguments $Context $label }
    }
    Assert-VLiteS8BodyShape $Role $Body $Context $label
}

function Test-VLiteS8Text($Value, [string]$Expected) {
    return ($Value -is [string] -and [string]::Equals($Value, $Expected, [StringComparison]::Ordinal))
}

function Test-VLiteS8PrintableAscii($Value, [int]$Depth = 0) {
    # Batch 72b review: every field name and text value, at every level and in every list, is 0x20-0x7E. A code-point
    # range, so no culture's rules apply. Nesting deeper than any template body refuses.
    if ($Depth -gt 32) { return $false }
    if ($Value -is [string]) { return [regex]::IsMatch($Value, '\A[\x20-\x7E]*\z') }
    if ($Value -is [Collections.IDictionary]) {
        foreach ($key in @($Value.PSBase.Keys)) {
            if (-not (Test-VLiteS8PrintableAscii ([string]$key) ($Depth + 1)) -or
                -not (Test-VLiteS8PrintableAscii $Value[$key] ($Depth + 1))) { return $false }
        }
        return $true
    }
    if ($Value -is [array]) {
        foreach ($item in $Value) { if (-not (Test-VLiteS8PrintableAscii $item ($Depth + 1))) { return $false } }
    }
    return $true
}

function Assert-VLiteS8BodyFields($Value, [string]$Path, [string]$Where, [Collections.IDictionary]$Fields, [string]$Label) {
    # L3-N1: one object of a body holds only its path's fields, and each field that is an object, or a list of them, in
    # templates.ps1's shape is walked in turn. $Where is the place a refusal names: never a field's name or a value.
    $at = $Label
    if ($Where) { $at = "$Label $Where" }
    if ($Value -isnot [Collections.IDictionary]) { throw "$at must be an object, as templates.ps1 generates it (L3-N1)" }
    $allowed = [string[]]@($Fields[$Path])
    # PSBase: a field named keys would otherwise stand in for the object's own keys. Batch 72b review F1: ordinal
    # membership, since -cnotcontains compares by culture and so ignores characters such as U+00AD and U+200D.
    foreach ($key in @($Value.PSBase.Keys)) {
        $name = [string]$key
        if ([Array]::IndexOf($allowed, $name) -lt 0) {
            throw "$at has an unsupported field: templates.ps1 generates only $($allowed -join ', ') there for this role, and no other field is admitted, so no literal reaches the plan, its output or evidence (L3-N1)"
        }
        $child = $name
        if ($Path) { $child = "$Path.$name" }
        $place = $name
        if ($Where) { $place = "$Where.$name" }
        if ($Fields.Contains("$child[]")) {
            $items = $Value[$key]
            if ($items -isnot [array]) { throw "$Label $place must be a list, as templates.ps1 generates it (L3-N1)" }
            for ($i = 0; $i -lt $items.Count; $i++) { Assert-VLiteS8BodyFields $items[$i] "$child[]" "$place[$i]" $Fields $Label }
        } elseif ($Fields.Contains($child)) {
            Assert-VLiteS8BodyFields $Value[$key] $child $place $Fields $Label
        }
    }
}

function Test-VLiteS8TemplateProbe($Probe, [string]$Type, [string]$Path, [long]$Period, [long]$Failures, [long]$MostFailures) {
    # One of templates.ps1's app probes, field for field: an httpGet on port 8080 with its fixed timings.
    if ($Probe -isnot [Collections.IDictionary] -or
        (Get-VLiteS8SortedKeys $Probe) -cne 'failureThreshold,httpGet,periodSeconds,successThreshold,timeoutSeconds,type') { return $false }
    $get = $Probe.httpGet
    return ((Test-VLiteS8Text $Probe.type $Type) -and $get -is [Collections.IDictionary] -and (Get-VLiteS8SortedKeys $get) -ceq 'path,port' -and
        (Test-VLiteS8Text $get.path $Path) -and (Test-VLiteS8Int $get.port 8080 8080) -and (Test-VLiteS8Int $Probe.periodSeconds $Period $Period) -and
        (Test-VLiteS8Int $Probe.timeoutSeconds 3 3) -and (Test-VLiteS8Int $Probe.successThreshold 1 1) -and
        (Test-VLiteS8Int $Probe.failureThreshold $Failures $MostFailures))
}

function Assert-VLiteS8BodyShape([string]$Role, $Body, [Collections.IDictionary]$Context, [string]$Label) {
    # Batch 72 lane 3, L3-N1 (coordinator ruling): a body is the shape templates.ps1 generates for its role at every
    # object level, so no literal (a credential above all) reaches the plan, Plan's output, the ledger hash, the ARM PUT,
    # a step or request job, or evidence. Each value is the template's, the run's, or a number in the template's bounds.
    # A refusal names the field's place, never a field the template lacks or a value.
    $job = [string]::Equals($Role, 'drv', [StringComparison]::Ordinal)
    $kind = 'app'
    if ($job) { $kind = 'job' }
    $properties = $Body.properties
    $configuration = $properties.configuration
    $template = $properties.template
    $container = $template.containers[0]
    # An init container would run outside the vlite container's image, command, env and args checks, and a service
    # binding would add env the env check never sees. templates.ps1 generates neither.
    if ($template.Contains('initContainers')) {
        throw "$Label properties.template.initContainers is refused: templates.ps1 generates no init container, and one would run outside the vlite container's image, command, env and args checks (L3-N1)"
    }
    if ($template.Contains('serviceBinds')) {
        throw "$Label properties.template.serviceBinds is refused: templates.ps1 binds no service, and a binding would add env the env check never sees (L3-N1)"
    }
    # An app's probes, if it has them, are templates.ps1's three: Startup's failureThreshold is its startup budget over
    # the 10-second period, which templates.ps1 bounds to 10..100 s. The job has none.
    if (-not $job -and $container.Contains('probes')) {
        $probes = $container.probes
        if ($probes -isnot [array] -or $probes.Count -ne 3 -or
            -not (Test-VLiteS8TemplateProbe $probes[0] 'Startup' '/ready' 10 1 10) -or
            -not (Test-VLiteS8TemplateProbe $probes[1] 'Readiness' '/ready' 5 3 3) -or
            -not (Test-VLiteS8TemplateProbe $probes[2] 'Liveness' '/health' 30 3 3)) {
            throw "$Label properties.template.containers[0].probes must be exactly templates.ps1's: Startup and Readiness on httpGet /ready and Liveness on /health, port 8080, with its timings (periods 10, 5 and 30 s; timeout 3 s; success 1; failures 1-10, 3 and 3), and no httpHeaders or other field (L3-N1)"
        }
    }
    Assert-VLiteS8BodyFields $Body '' '' $script:VLiteS8BodyFields[$kind] $Label
    # Values: each is templates.ps1's derivation for this role and run.
    if ($Body.Contains('tags')) {
        $templateRole = 'writer'
        $storage = 'unqualified-disposable-local'
        if ($job) { $templateRole = 'worker'; $storage = 'unqualified-azure-files' }
        elseif ([string]::Equals($Role, 'gw', [StringComparison]::Ordinal)) { $templateRole = 'gateway' }
        $derived = @{ vliteHaDeployment = @($Context.deploymentId, 'identity.deploymentId'); vliteHaRole = @($templateRole, $templateRole)
            vliteHaProduction = @('false', 'false'); vliteHaStorage = @($storage, $storage) }
        foreach ($key in @($Body.tags.PSBase.Keys)) {
            $pair = $derived[[string]$key]
            if (-not (Test-VLiteS8Text $Body.tags[$key] ([string]$pair[0])) -or $pair[0] -isnot [string]) {
                throw "$Label tags.$key must be $($pair[1]), as templates.ps1 derives it for this role (L3-N1)"
            }
        }
    }
    $assigned = @($Body.identity.userAssignedIdentities.PSBase.Values)
    if ($assigned.Count -ne 1 -or $assigned[0] -isnot [Collections.IDictionary] -or @($assigned[0].PSBase.Keys).Count -ne 0) {
        throw "$Label identity.userAssignedIdentities must map its run identity to an empty object, as templates.ps1 does (L3-N1)"
    }
    if ($job) {
        if ($configuration.Contains('replicaTimeout') -and -not (Test-VLiteS8Int $configuration.replicaTimeout 300 14400)) {
            throw "$Label properties.configuration.replicaTimeout must be whole seconds from 300 to 14400, as templates.ps1 bounds it (L3-N1)"
        }
    } else {
        if ($configuration.Contains('activeRevisionsMode') -and -not (Test-VLiteS8Text $configuration.activeRevisionsMode 'Single')) {
            throw "$Label properties.configuration.activeRevisionsMode must be Single, as templates.ps1 generates it (L3-N1)"
        }
        if ($configuration.Contains('ingress')) {
            $ingress = $configuration.ingress
            $traffic = $ingress.traffic
            if (($ingress.Contains('targetPort') -and -not (Test-VLiteS8Int $ingress.targetPort 8080 8080)) -or
                ($ingress.Contains('transport') -and -not (Test-VLiteS8Text $ingress.transport 'http')) -or
                ($ingress.Contains('allowInsecure') -and ($ingress.allowInsecure -isnot [bool] -or $ingress.allowInsecure)) -or
                ($ingress.Contains('additionalPortMappings') -and ($ingress.additionalPortMappings -isnot [array] -or $ingress.additionalPortMappings.Count -ne 0)) -or
                ($ingress.Contains('stickySessions') -and -not (Test-VLiteS8Text $ingress.stickySessions.affinity 'none')) -or
                ($ingress.Contains('traffic') -and ($traffic.Count -ne 1 -or (Get-VLiteS8SortedKeys $traffic[0]) -cne 'latestRevision,weight' -or
                    $traffic[0].latestRevision -isnot [bool] -or -not $traffic[0].latestRevision -or -not (Test-VLiteS8Int $traffic[0].weight 100 100)))) {
                throw "$Label properties.configuration.ingress must hold templates.ps1's values: targetPort 8080, transport http, allowInsecure false, no additionalPortMappings, stickySessions affinity none, and all traffic to the latest revision (L3-N1)"
            }
        }
        if ($template.Contains('revisionSuffix') -and ($template.revisionSuffix -isnot [string] -or $template.revisionSuffix -cnotmatch $script:VLiteS8RevisionSuffix)) {
            throw "$Label properties.template.revisionSuffix must be deploy.ps1's g$([int]$script:VLiteS8SecretGeneration)-<12 lowercase hex digits>, so it carries no other text (L3-N1)"
        }
        if ($template.Contains('terminationGracePeriodSeconds') -and -not (Test-VLiteS8Int $template.terminationGracePeriodSeconds 1 3600)) {
            throw "$Label properties.template.terminationGracePeriodSeconds must be whole seconds from 1 to 3600, as templates.ps1 bounds it (L3-N1)"
        }
        $scale = $template.scale
        if ($scale.Contains('minReplicas') -and -not (Test-VLiteS8Int $scale.minReplicas 1 ([long]$scale.maxReplicas))) {
            throw "$Label properties.template.scale.minReplicas must be a whole number from 1 to its maxReplicas, as templates.ps1 generates it (L3-N1)"
        }
        if ($scale.Contains('rules')) {
            $rules = $scale.rules
            if ([string]::Equals($Role, 'w0', [StringComparison]::Ordinal)) {
                if ($rules.Count -ne 0) { throw "$Label properties.template.scale.rules must be empty, as templates.ps1's writer's are (L3-N1)" }
            } else {
                $metadata = $null
                if ($rules.Count -eq 1 -and $rules[0].http -is [Collections.IDictionary] -and $rules[0].http.metadata -is [Collections.IDictionary]) {
                    $metadata = $rules[0].http.metadata
                }
                if ($null -eq $metadata -or (Get-VLiteS8SortedKeys $rules[0]) -cne 'http,name' -or -not (Test-VLiteS8Text $rules[0].name 'gateway-http') -or
                    (Get-VLiteS8SortedKeys $rules[0].http) -cne 'metadata' -or (Get-VLiteS8SortedKeys $metadata) -cne 'concurrentRequests' -or
                    $metadata.concurrentRequests -isnot [string] -or $metadata.concurrentRequests -cnotmatch '\A[1-9][0-9]{0,9}\z' -or
                    [long]$metadata.concurrentRequests -gt 2147483647) {
                    throw "$Label properties.template.scale.rules must be templates.ps1's one gateway-http rule, its http.metadata.concurrentRequests a count from 1 to 2147483647 in decimal (L3-N1)"
                }
            }
        }
    }
    # The volumes are templates.ps1's for the role: the vlite-config Secret volume, for w0 the vlite-token Secret volume
    # (W-AUTH), and for w0 and drv the vlite-data EmptyDir, each once and mounted once at its path. Assert-VLiteS8Body
    # admitted only the strings Secret and EmptyDir as a storage type, so a volume that is not a Secret one here is the
    # EmptyDir, and Assert-VLiteS8SecretProjection admitted vlite-token for w0 alone.
    $named = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    foreach ($volume in @($template.volumes)) {
        $expected = @('vlite-data', 'name,storageType')
        if (Test-VLiteS8Text $volume.storageType 'Secret') {
            $expected = @('vlite-config', 'name,secrets,storageType')
            if ([string]::Equals($Role, 'w0', [StringComparison]::Ordinal) -and (Test-VLiteS8Text $volume.name $script:VLiteS8TokenVolume)) {
                $expected = @($script:VLiteS8TokenVolume, 'name,secrets,storageType')
            }
        }
        if (-not (Test-VLiteS8Text $volume.name $expected[0]) -or (Get-VLiteS8SortedKeys $volume) -cne $expected[1] -or -not $named.Add($expected[0]) -or
            ([string]::Equals($Role, 'gw', [StringComparison]::Ordinal) -and [string]::Equals($expected[0], 'vlite-data', [StringComparison]::Ordinal))) {
            throw "$Label properties.template.volumes must be templates.ps1's for this role: the vlite-config Secret volume (name, storageType and secrets), for w0 only the vlite-token Secret volume (the same fields), and, for w0 and drv only, the vlite-data EmptyDir (name and storageType), each once (L3-N1, W-AUTH)"
        }
    }
    $paths = @{ 'vlite-config' = $script:VLiteS8SecretMount; 'vlite-data' = '/data'; 'vlite-token' = $script:VLiteS8TokenMount }
    $mounted = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    foreach ($mount in @($container.volumeMounts)) {
        if ((Get-VLiteS8SortedKeys $mount) -cne 'mountPath,volumeName' -or $mount.volumeName -isnot [string] -or -not $named.Contains($mount.volumeName) -or
            -not (Test-VLiteS8Text $mount.mountPath $paths[$mount.volumeName]) -or -not $mounted.Add($mount.volumeName)) {
            throw "$Label properties.template.containers[0].volumeMounts must be templates.ps1's: vlite-config at $script:VLiteS8SecretMount and, with its volume, vlite-token at $script:VLiteS8TokenMount and vlite-data at /data, each once (L3-N1, W-AUTH)"
        }
    }
    if ($mounted.Count -ne $named.Count) {
        throw "$Label properties.template.containers[0].volumeMounts must be templates.ps1's: vlite-config at $script:VLiteS8SecretMount and, with its volume, vlite-token at $script:VLiteS8TokenMount and vlite-data at /data, each once (L3-N1, W-AUTH)"
    }
    if ($container.Contains('resources')) {
        $resources = $container.resources
        $cpu = $resources.cpu
        $valid = (Get-VLiteS8SortedKeys $resources) -ceq 'cpu,memory' -and ($cpu -is [int] -or $cpu -is [long] -or $cpu -is [double] -or $cpu -is [decimal])
        # Batch 72b review F3: within the pairs' range as a double first, so a NaN, infinite or huge count is never cast
        # to decimal, whose error repeats the value.
        if ($valid) { $valid = [double]$cpu -ge 0.25 -and [double]$cpu -le 2 }
        if ($valid) {
            # templates.ps1's Consumption pairs: 0.25 to 2 vCPUs in steps of 0.25, and twice that in Gi, written either way.
            $cores = [decimal]$cpu
            $quarters = $cores * 4
            $memory = $cores * 2
            $valid = $quarters -eq [decimal]::Truncate($quarters) -and $quarters -ge 1 -and $quarters -le 8 -and $resources.memory -is [string] -and
                ([string]::Equals($resources.memory, $memory.ToString('0.0#', [Globalization.CultureInfo]::InvariantCulture) + 'Gi', [StringComparison]::Ordinal) -or
                [string]::Equals($resources.memory, $memory.ToString('0.##', [Globalization.CultureInfo]::InvariantCulture) + 'Gi', [StringComparison]::Ordinal))
        }
        if (-not $valid) {
            throw "$Label properties.template.containers[0].resources must be one of templates.ps1's Consumption pairs: cpu 0.25 to 2 in steps of 0.25, and memory twice that in Gi (L3-N1)"
        }
    }
    # The command line: w0's and gw's are templates.ps1's, word for word (drv's is the capacity probe, F2d ruling 1).
    if (-not $job) {
        $expectedArgs = @('gateway', '--config', "$script:VLiteS8SecretMount/gateway.json")
        $line = 'gateway command line, gateway --config /run/vlite/gateway.json'
        if ([string]::Equals($Role, 'w0', [StringComparison]::Ordinal)) {
            $expectedArgs = @('--writer-profile', $script:VLiteS8WriterProfile, '--writer-image-root', $script:VLiteS8WriterImageRoot,
                '--writer-image-capacity-file', $script:VLiteS8CapacityFilePath, '--serve-mode', 'writer', '--bind', '0.0.0.0:8080', '--allow-remote',
                '--gateway-trust-file', "$script:VLiteS8SecretMount/trust.json", '--token-file', $script:VLiteS8TokenFilePath, '--durability', 'full',
                '--authority-target-file', "$script:VLiteS8SecretMount/archive-target.json", '--archive-policy-file', "$script:VLiteS8SecretMount/archive-policy.json")
            $line = "disposable-v1 writer command line, with --writer-image-root $script:VLiteS8WriterImageRoot and --token-file $script:VLiteS8TokenFilePath"
        }
        if (-not [string]::Equals((ConvertTo-VLiteS8Canonical @($container.args)), (ConvertTo-VLiteS8Canonical $expectedArgs), [StringComparison]::Ordinal)) {
            throw "$Label args must be exactly templates.ps1's $($line): no other flag or value is admitted, so no literal reaches the plan, its output or evidence (L3-N1)"
        }
    }
}

function Get-VLiteS8DataVolume($Body, [string]$Label) {
    # Section 8: the writers' volume spec, which drv's probe measures: one EmptyDir named vlite-data, the one mount at
    # /data or under it.
    $template = $Body.properties.template
    $container = @($template.containers)[0]
    $volumes = @(@($template.volumes) | Where-Object { $_ -is [Collections.IDictionary] -and [string]::Equals([string]$_.name, 'vlite-data', [StringComparison]::Ordinal) })
    $mounts = @(@($container.volumeMounts) | Where-Object { $_ -is [Collections.IDictionary] -and [string]::Equals([string]$_.volumeName, 'vlite-data', [StringComparison]::Ordinal) })
    $under = @(@($container.volumeMounts) | Where-Object { $_ -is [Collections.IDictionary] -and $_.mountPath -is [string] -and
        ([string]::Equals($_.mountPath, '/data', [StringComparison]::Ordinal) -or $_.mountPath.StartsWith('/data/', [StringComparison]::Ordinal)) })
    if ($volumes.Count -ne 1 -or -not [string]::Equals([string]$volumes[0].storageType, 'EmptyDir', [StringComparison]::Ordinal) -or
        $mounts.Count -ne 1 -or -not [string]::Equals([string]$mounts[0].mountPath, '/data', [StringComparison]::Ordinal) -or $under.Count -ne 1) {
        throw "$Label must mount one vlite-data EmptyDir at /data and nothing else at or under it: the writers' volume spec, which drv's probe measures (section 8)"
    }
    return @{ volume = $volumes[0]; mount = $mounts[0] }
}

function Assert-VLiteS8ProbeBody($Body, $Arguments, [Collections.IDictionary]$Context, [string]$Label) {
    # F2d ruling 1 (section 8): drv's admitted body is the probe's command line, started with no template override,
    # so it measures exactly the writers' volume: w0's root, w0's vlite-data volume and mount, and w0's resources,
    # since ACA sizes a replica's ephemeral storage by its vCPUs.
    $writer = $null
    if ($Context.admitted -is [Collections.IDictionary] -and $Context.admitted.Contains('w0')) { $writer = $Context.admitted['w0'] }
    if ($writer -isnot [Collections.IDictionary]) { throw "$Label is admitted against bodies.w0, which is admitted first" }
    $writerContainer = @($writer.properties.template.containers)[0]
    $probe = @('writer-image-probe', '--writer-image-root', [string](Get-VLiteS8ArgumentValue ([string[]]@($writerContainer.args)) '--writer-image-root'))
    if (-not [string]::Equals((ConvertTo-VLiteS8Canonical @($Arguments)), (ConvertTo-VLiteS8Canonical $probe), [StringComparison]::Ordinal)) {
        throw "$Label args must be exactly the capacity probe, writer-image-probe --writer-image-root with w0's root (F2d ruling 1)"
    }
    $data = Get-VLiteS8DataVolume $Body $Label
    $writerData = Get-VLiteS8DataVolume $writer 'bodies.w0'
    if (-not [string]::Equals((ConvertTo-VLiteS8Canonical $data.volume), (ConvertTo-VLiteS8Canonical $writerData.volume), [StringComparison]::Ordinal) -or
        -not [string]::Equals((ConvertTo-VLiteS8Canonical $data.mount), (ConvertTo-VLiteS8Canonical $writerData.mount), [StringComparison]::Ordinal)) {
        throw "$Label vlite-data volume and mount must equal w0's (F2d ruling 1)"
    }
    if (-not [string]::Equals((ConvertTo-VLiteS8Canonical @($Body.properties.template.containers)[0].resources),
            (ConvertTo-VLiteS8Canonical $writerContainer.resources), [StringComparison]::Ordinal)) {
        throw "$Label resources must equal w0's: ACA sizes a replica's ephemeral storage by its vCPUs (F2d ruling 1)"
    }
}

function Test-VLiteS8Inputs {
    # CapacityRows gives the writer rows the capacity record must budget (section 8, Get-VLiteS8CapacityRows).
    param($Inputs, [string]$InputRoot, [Collections.IDictionary]$LocalState, [scriptblock]$CapacityRows = { Get-VLiteS8CapacityRows })
    $reasons = [Collections.Generic.List[string]]::new()
    $sourceHashes = @{}
    $ancestors = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    function Check-Ancestor([string]$Sha) {
        if ($ancestors.Add($Sha)) { $null = Invoke-VLiteS8Git @('merge-base', '--is-ancestor', $Sha, $Inputs.candidateSha) }
    }
    function Source-Hash([string]$Sha, [string]$Path) {
        $key = "${Sha}:$Path"
        if (-not $sourceHashes.ContainsKey($key)) { $sourceHashes[$key] = Get-VLiteS8GitHash $Sha $Path }
        return $sourceHashes[$key]
    }
    function Require($Value, [string]$Label) {
        if ($null -eq $Value -or ($Value -is [string] -and [string]::IsNullOrWhiteSpace($Value))) {
            throw "missing required input: $Label"
        }
    }
    function Check-Fields($Object, [string[]]$Fields, [string]$Label) {
        if ($Object -isnot [Collections.IDictionary]) { throw "missing object: $Label" }
        foreach ($field in $Fields) { Require $Object[$field] "$Label.$field" }
    }
    function Check-Exact($Object, [string[]]$Fields, [string]$Label) {
        Check-Fields $Object $Fields $Label
        foreach ($key in @($Object.Keys)) { if ($key -cnotin $Fields) { throw "unknown input field: $Label.$key" } }
    }
    function Check-Sha($Value, [string]$Label) {
        if ($Value -isnot [string] -or $Value -cnotmatch '\A[0-9a-f]{40}\z') { throw "$Label must be a full lowercase Git SHA" }
    }
    function Check-Placeholders($Value, [string]$Label) {
        if ($Value -is [Collections.IDictionary]) {
            foreach ($key in $Value.Keys) { Check-Placeholders $Value[$key] "$Label.$key" }
        } elseif ($Value -is [array]) {
            foreach ($item in $Value) { Check-Placeholders $item $Label }
        } elseif ($Value -is [string] -and
            ($Value -match '(?i)(<[^>]*>|\$\{|\{\{|UNVERIFIED|PLACEHOLDER|\bTODO\b|\bTBD\b|\bREPLACE[_ -]?ME\b)' -or
                [string]::IsNullOrWhiteSpace($Value))) { throw "unresolved placeholder/empty input: $Label" }
    }
    function Check-Record($Record, [string]$Label) { $null = Read-VLiteS8RecordBytes $InputRoot $Record $Label }
    function Check-Source($Artifact, [string]$Sha, [string]$Label) {
        Check-Fields $Artifact @('path', 'symbol', 'sha', 'sha256') $Label
        Check-Sha $Artifact.sha "$Label.sha"
        Assert-VLiteS8Hash $Artifact.sha256 "$Label.sha256"
        if ($Artifact.sha -cne $Sha) { throw "$Label source SHA mismatch" }
        if ((Source-Hash $Inputs.candidateSha $Artifact.path) -cne $Artifact.sha256 -or
            (Source-Hash $Artifact.sha $Artifact.path) -cne $Artifact.sha256) { throw "$Label source hash mismatch" }
    }
    try {
        $fields = @($script:VLiteS8InputFields)
        if ($Inputs -is [Collections.IDictionary] -and @($Inputs.Keys) -ccontains 'producerPolicyApproval') { $fields += 'producerPolicyApproval' }
        # Batch 74 (version 9): the optional ciEvidence joins them, by its exact name.
        if (Test-VLiteS8InputKey $Inputs 'ciEvidence') { $fields += 'ciEvidence' }
        Check-Exact $Inputs $fields 's8-inputs'
        # Batch 74: and every top-level name is one of them exactly (Array.IndexOf is ordinal), so a field's twin with an
        # ignorable character, which -cnotin takes for the field, is an unknown field.
        foreach ($key in @($Inputs.Keys)) {
            if ([Array]::IndexOf([string[]]$fields, [string]$key) -lt 0) { throw "unknown input field: s8-inputs.$key" }
        }
        if ($Inputs.schema -cne 's8-inputs' -or ($Inputs.version -isnot [int] -and $Inputs.version -isnot [long]) -or $Inputs.version -ne 9) {
            throw 'unknown s8-inputs schema/version (version 9 required)'
        }
        Check-Placeholders $Inputs 's8-inputs'
        $created = ConvertTo-VLiteS8InputTime $Inputs.createdAt
        $now = [DateTimeOffset]::UtcNow
        if (($now - $created).TotalSeconds -gt 3600 -or ($created - $now).TotalSeconds -gt 300) {
            throw 's8-inputs createdAt stale/future (one hour age, five minute skew)'
        }
        Check-Sha $Inputs.candidateSha 'candidateSha'
        Check-Sha $Inputs.harnessSha 'harnessSha'
        if ($Inputs.runId -cnotmatch '\A[0-9a-f]{12}\z') { throw 'runId must be 12 lowercase hex characters' }
        Assert-VLiteS8RunActor $Inputs.runActor
        if ($null -eq $LocalState) { $LocalState = Get-VLiteS8LocalState }
        if ($LocalState.dirty -isnot [bool] -or $LocalState.dirty) { throw 'dirty/unverified campaign checkout' }
        if ($LocalState.head -cne $Inputs.candidateSha) { throw 'candidateSha does not match local HEAD' }
        Check-Ancestor $Inputs.harnessSha
        # h-wiring D5: the workspace the LA preflight checks and step output is read from, by its customer ID.
        if ($Inputs.logWorkspaceCustomerId -isnot [string] -or $Inputs.logWorkspaceCustomerId -cnotmatch $script:VLiteS8GuidPattern) {
            throw 'logWorkspaceCustomerId must be the Log Analytics workspace customer ID as a lowercase GUID'
        }
        # h-wiring D4 (decision 35(g)): the producer policy approval, when present, binds the landed document's bytes.
        if ($fields -ccontains 'producerPolicyApproval') {
            Check-Exact $Inputs.producerPolicyApproval @('path', 'sha256', 'commit') 'producerPolicyApproval'
            Check-Sha $Inputs.producerPolicyApproval.commit 'producerPolicyApproval.commit'
            try { Check-Ancestor $Inputs.producerPolicyApproval.commit } catch {
                throw 'producerPolicyApproval.commit must be a landed HA commit, an ancestor of candidateSha'
            }
            # B-POLICY (batch 73): right after its hash, the approved document must be the running producer's policy,
            # regenerated from this clean checkout, so ValidateInputs, Plan, Run and phase 2 all refuse a stale approval
            # before anything else runs; the refusal names what differs, the producer's scripts first.
            Assert-VLiteS8ProducerPolicy (Read-VLiteS8ProducerPolicy $Inputs.producerPolicyApproval)
        }
        # Batch 74 (version 9): the go SHA's CI run and its capture, when present; Run requires it (Invoke-VLiteS8Qualification).
        if (Test-VLiteS8InputKey $Inputs 'ciEvidence') { Assert-VLiteS8CiEvidence $Inputs['ciEvidence'] $InputRoot }
        # Decisions 20(b) and (d): the phase-1 receipt digest of the production build. Foundation ruling (ii): phase 1's
        # own manifest, bound by the receipt's phase1PlanSha256.
        Check-Exact $Inputs.image @('reference', 'platform', 'receipt', 'phase1Inputs') 'image'
        if (-not (Test-VLiteS8ImageReference $Inputs.image.reference) -or
            $Inputs.image.platform -cne 'linux/amd64') { throw 'image must be repository@sha256 digest for linux/amd64' }
        $receiptValue = Read-VLiteS8RecordJson $InputRoot $Inputs.image.receipt 'image.receipt'
        Test-VLiteS8ImageReceipt $receiptValue $Inputs
        $null = Get-VLiteS8PhaseOnePlanBytes $InputRoot $Inputs.image.phase1Inputs $receiptValue.phase1PlanSha256
        Check-Exact $Inputs.collector @('name', 'version', 'path', 'sha256') 'collector'
        Check-Record $Inputs.collector 'collector'
        # Decision 26 (amends 20f): no reader input. A disposable-v1 reader is strict enrollment v2,
        # generated in-run from a VerifiedEnrollment; legacy configs and v1 targets are refused.
        if ($Inputs.configurations -is [Collections.IDictionary] -and @($Inputs.configurations.Keys) -ccontains 'reader') {
            throw ('configurations.reader is retired (decision 26): a disposable-v1 reader is strict enrollment v2, ' +
                'generated in-run from a VerifiedEnrollment (K1/K2); a legacy config refuses reader_enrollment_required')
        }
        # D3 ruling 4 (slice F): hash-only records that the bodies, documents and identity supersede.
        $retired = [ordered]@{
            writer = 'bodies.w0 carries the writer''s command line, and the documents, configurations.budget and the in-run key bundle every file it reads'
            archiveAuthority = 'documents.archive-target and identity carry the authority store and prefix'
            trustGateway = 'documents.gateway-config and backend-trust carry the trust, with its keys generated in-run'
        }
        if ($Inputs.configurations -is [Collections.IDictionary]) {
            foreach ($name in @($Inputs.configurations.Keys)) {
                if ($name -cin @($retired.Keys)) { throw "configurations.$name is retired (D3 ruling 4): $($retired[$name])" }
            }
        }
        Check-Exact $Inputs.configurations @('lifecycleFault', 'capacity', 'budget', 'localImageHelp') 'configurations'
        foreach ($name in @($Inputs.configurations.Keys)) { Check-Record $Inputs.configurations[$name] "configurations.$name" }
        # Section 8 (decision 24(d)): the approved capacity record, bound by its approved sha256; s8-capacity.ps1
        # admits no fixture or product test profile.
        try {
            $capacityRecord = Read-VLiteS8CapacityRecord (Read-VLiteS8RecordBytes $InputRoot $Inputs.configurations.capacity 'configurations.capacity') `
                $Inputs.configurations.capacity.sha256
        } catch {
            throw "configurations.capacity must be the approved capacity record (vlite.s8-capacity-record/1, section 8): $($_.Exception.Message)"
        }
        # The capacity rows ruling (2026-12-05): before any Azure call, the record must budget every live or refusal row
        # that runs w0 (decision 31(b) with J, Measure-VLiteS8CapacityBudget); a row without its terms refuses with the
        # pinned blocker. Generation checks the budget again, beside the probe's volume fit.
        $writerRows = & $CapacityRows
        try { $capacityBudget = Measure-VLiteS8CapacityBudget $capacityRecord @($writerRows | Where-Object { $null -ne $_ }) }
        catch { throw "configurations.capacity must budget every w0 row of the scenario table (section 8): $($_.Exception.Message)" }
        if ($null -eq $capacityBudget.BindingRow) { throw $script:VLiteS8CapacityNoWriterRow }
        # G2: the S2 flags and their frozen help line, from the image's own help output.
        $help = Read-VLiteS8RecordText $InputRoot $Inputs.configurations.localImageHelp 'configurations.localImageHelp'
        if (-not $help.Contains($script:VLiteS8HelpLine)) {
            throw 'image help lacks the frozen S2 help line (dd009-s2-interface.md section 1)'
        }
        if ($Inputs.flags -isnot [array]) { throw 'flags must be an array' }
        foreach ($flag in $script:VLiteS8Flags) {
            if ($flag -cnotin $Inputs.flags) { throw "missing runtime flag: $flag" }
        }
        foreach ($flag in $Inputs.flags) {
            if ($flag -isnot [string] -or $flag -cnotmatch '\A--[a-z][a-z0-9-]*\z' -or
                -not [regex]::IsMatch($help, '(?<![A-Za-z0-9-])' + [regex]::Escape($flag) + '(?![A-Za-z0-9-])')) {
                throw "runtime flag absent from image help: $flag"
            }
        }
        # Decision 20(h): the identity that `authority init --writer-profile` records. S7a finding 1 (HA batch 45):
        # seed-publish, authority init and the writer start refuse an installation ID that isn't 16 lowercase hex
        # (backup_policy::valid_installation). The seed and binding driver steps pass tenantId as their tenant, which
        # both verbs require as 32 lowercase hex (tenant_provisioning::is_hex). Decision 35(h) ruling 3: seed-publish
        # generates the lineage (23(c)), so no input names it, and nothing before the seed step reads one.
        if ($Inputs.identity -is [Collections.IDictionary] -and @($Inputs.identity.Keys) -ccontains 'lineage') {
            throw "identity.lineage is retired (decision 35(h) ruling 3): seed-publish generates the lineage, and the run identity takes it from the binding step's scope.lineage"
        }
        Check-Exact $Inputs.identity @('deploymentId', 'tenantId', 'incarnationId', 'installationId', 'scopeId', 'writerProfile') 'identity'
        if ($Inputs.identity.installationId -isnot [string] -or $Inputs.identity.installationId -cnotmatch '\A[0-9a-f]{16}\z') {
            throw 'identity.installationId must be 16 lowercase hex (backup_policy::valid_installation, S7a finding 1)'
        }
        if ($Inputs.identity.scopeId -isnot [string] -or $Inputs.identity.scopeId -cnotmatch '\A[A-Za-z0-9._-]{1,128}\z') {
            throw 'identity.scopeId must be 1-128 characters of A-Za-z0-9._- (authority init)'
        }
        if ($Inputs.identity.tenantId -isnot [string] -or $Inputs.identity.tenantId -cnotmatch '\A[0-9a-f]{32}\z') {
            throw 'identity.tenantId must be 32 lowercase hex (seed-publish --tenant-id, campaign-binding --tenant)'
        }
        if ($Inputs.identity.writerProfile -cne $script:VLiteS8WriterProfile) {
            throw 'identity.writerProfile must be disposable-v1, the authority marker profile (decision 20h)'
        }
        Check-Fields $Inputs.slices @('S1', 'S2', 'S3', 'S4', 'S5', 'S6', 'S7') 'slices'
        foreach ($slice in 'S1', 'S2', 'S3', 'S4', 'S5', 'S6', 'S7') {
            $row = $Inputs.slices[$slice]
            Check-Fields $row @('sha', 'artifacts', 'tests', 'failingFirst') $slice
            Check-Sha $row.sha "$slice.sha"
            Check-Ancestor $row.sha
            if ($row.artifacts -isnot [array] -or $row.artifacts.Count -eq 0) { throw "$slice artifact mappings missing" }
            $ids = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
            foreach ($artifact in $row.artifacts) {
                Require $artifact.id "$slice.artifact.id"
                if (-not $ids.Add($artifact.id)) { throw "$slice duplicate artifact ID" }
                Check-Source $artifact $row.sha "$slice.$($artifact.id)"
            }
            foreach ($id in $script:VLiteS8RequiredArtifacts[$slice]) {
                if (-not $ids.Contains($id)) { throw "$slice missing logical artifact mapping: $id" }
            }
            if ($row.tests -isnot [array] -or $row.tests.Count -eq 0) { throw "$slice exact tests missing" }
            $covered = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
            foreach ($test in $row.tests) {
                Check-Fields $test @('selector', 'artifactIds', 'expected', 'passed', 'ignored', 'record') "$slice.tests"
                if (($test.expected -isnot [int] -and $test.expected -isnot [long]) -or $test.expected -le 0 -or
                    ($test.passed -isnot [int] -and $test.passed -isnot [long]) -or $test.passed -ne $test.expected -or
                    ($test.ignored -isnot [int] -and $test.ignored -isnot [long]) -or $test.ignored -ne 0) {
                    throw "$slice test count mismatch/not passed"
                }
                if ($test.artifactIds -isnot [array]) { throw "$slice test artifactIds must be an array" }
                foreach ($id in $test.artifactIds) {
                    if (-not $ids.Contains($id)) { throw "$slice test refers to unknown artifact ID: $id" }
                    $null = $covered.Add($id)
                }
                Check-Record $test.record "$slice.tests.$($test.selector)"
            }
            foreach ($id in $ids) {
                if (-not $covered.Contains($id)) { throw "$slice missing mapped tests for artifact: $id" }
            }
            Check-Record $row.failingFirst "$slice.failingFirst"
        }
        # Decisions 20(e) and (i): the frozen baseline and the reused qual environment.
        Check-Exact $Inputs.infrastructure @('subscriptionId', 'resourceGroup', 'originals', 'managedGroupId', 'environmentId') 'infrastructure'
        if ($Inputs.infrastructure.subscriptionId -cne $script:VLiteS8Subscription -or
            $Inputs.infrastructure.resourceGroup -cne $script:VLiteS8Group) { throw 'infrastructure subscription/RG mismatch' }
        Assert-VLiteS8Originals $Inputs.infrastructure.originals $Inputs.infrastructure.managedGroupId
        if ($Inputs.infrastructure.environmentId -cne $script:VLiteS8EnvironmentId) {
            throw 'environmentId must be the reused qual environment (decision 20i)'
        }
        # G1 and decision 20(g): zero budgets are valid; both equal the rendered archive policy.
        Check-Exact $Inputs.limits @('commitBudget', 'byteBudget', 'reserveBytes', 'maxReplicas', 'costUsd',
            'activeSeconds', 'cleanupSeconds') 'limits'
        foreach ($name in 'commitBudget', 'byteBudget') {
            if (-not (Test-VLiteS8Count $Inputs.limits[$name])) {
                throw "explicit nonnegative integer budget required: $name (zero is valid, decision 20g)"
            }
        }
        foreach ($name in 'reserveBytes', 'maxReplicas', 'costUsd', 'activeSeconds', 'cleanupSeconds') {
            $value = $Inputs.limits[$name]
            if (($value -isnot [int] -and $value -isnot [long] -and $value -isnot [decimal] -and $value -isnot [double]) -or
                [double]::IsNaN([double]$value) -or [double]::IsInfinity([double]$value) -or $value -le 0 -or
                ($name -ceq 'maxReplicas' -and $value -isnot [int] -and $value -isnot [long])) {
                throw "explicit positive limit required: $name"
            }
        }
        $policy = Read-VLiteS8RecordJson $InputRoot $Inputs.configurations.budget 'configurations.budget'
        if ($policy -isnot [Collections.IDictionary] -or $policy.disposable_writer -isnot [Collections.IDictionary]) {
            throw 'configurations.budget must be the disposable-v1 archive policy (disposable_writer block)'
        }
        foreach ($pair in @(@('commitBudget', 'max_unarchived_commits'), @('byteBudget', 'max_unarchived_bytes'))) {
            $value = $policy.disposable_writer[$pair[1]]
            if (-not (Test-VLiteS8Count $value) -or [decimal]$value -ne [decimal]$Inputs.limits[$pair[0]]) {
                throw "limits.$($pair[0]) must equal archive policy disposable_writer.$($pair[1])"
            }
        }
        if (-not (Test-VLiteS8Int $policy.drill_every 0 0) -or $policy.retention_enabled -isnot [bool] -or $policy.retention_enabled) {
            throw 'archive policy needs drill_every 0 and retention_enabled false for disposable-v1 (decision 12b)'
        }
        # The capacity rows ruling (2026-12-05): the scenario table's capacity terms charge one w0 attempt for at most
        # the active window, at the shortest snapshot and checkpoint intervals the run admits (s8-scenarios.ps1). A run
        # beyond them could take more snapshots or checkpoints than the rows declare, so it refuses here. An absent
        # interval is the product's default (s8-secrets.ps1).
        if ([double]$Inputs.limits.activeSeconds -gt $script:VLiteS8CapacityActiveSeconds) {
            throw "limits.activeSeconds must be at most $script:VLiteS8CapacityActiveSeconds, the window the scenario table's capacity terms charge one writer attempt for (section 8)"
        }
        $snapshotInterval = $script:VLiteS8PolicySnapshotDefault
        if ($policy.Contains('interval_secs')) { $snapshotInterval = $policy.interval_secs }
        $checkpointInterval = $script:VLiteS8PolicyCheckpointDefault
        if ($policy.archive -is [Collections.IDictionary] -and $policy.archive.Contains('interval_secs')) { $checkpointInterval = $policy.archive.interval_secs }
        if (-not (Test-VLiteS8Int $snapshotInterval $script:VLiteS8CapacitySnapshotSeconds $script:VLiteS8PolicySnapshotMaximum) -or
            -not (Test-VLiteS8Int $checkpointInterval $script:VLiteS8CapacityCheckpointSeconds $script:VLiteS8PolicyCheckpointMaximum)) {
            throw ("archive policy needs interval_secs of at least $script:VLiteS8CapacitySnapshotSeconds and archive.interval_secs of at least " +
                "$script:VLiteS8CapacityCheckpointSeconds, the intervals the scenario table's capacity terms are counted at (section 8)")
        }
        # Decision 32 and F2e ruling 1: the reader is absent, so its body is a retired input.
        if ($Inputs.bodies -is [Collections.IDictionary] -and @($Inputs.bodies.Keys) -ccontains 'rd') {
            throw 'bodies.rd is retired (decision 32, F2f): readers on seeded tenants are absent, so the plan has no reader app'
        }
        # Decision 35(h): the second writer is deferred with the blocked second-transfer rows, so
        # its body is a deferred input until CR-HA-R3 adds w1 back.
        if ($Inputs.bodies -is [Collections.IDictionary] -and @($Inputs.bodies.Keys) -ccontains 'w1') {
            throw 'bodies.w1 is deferred (decision 35(h)): the seeded bootstrap is the tenant''s only transfer, so the plan has no second writer until CR-HA-R3'
        }
        Check-Exact $Inputs.bodies @('w0', 'gw', 'drv') 'bodies'
        $admitted = @{}
        # F2d ruling 1: drv is admitted against w0's admitted body.
        $context = @{ ids = (Get-VLiteS8RunIds $Inputs.runId); imageReference = $Inputs.image.reference
            maxReplicas = $Inputs.limits.maxReplicas; admitted = $admitted; deploymentId = $Inputs.identity.deploymentId }
        foreach ($role in 'w0', 'gw', 'drv') {
            $admitted[$role] = Read-VLiteS8RecordJson $InputRoot $Inputs.bodies[$role] "bodies.$role"
            Assert-VLiteS8Body $role $admitted[$role] $context
        }
        # Decision 25 (D3 rulings 2 and 3): the projected documents and the keygen tool.
        Check-Exact $Inputs.documents $script:VLiteS8DocumentNames 'documents'
        $documents = Read-VLiteS8Documents $InputRoot $Inputs
        foreach ($name in @($documents.Keys)) { Check-Placeholders $documents[$name].json "documents.$name" }
        Assert-VLiteS8Documents $documents $Inputs.runId
        if (-not (Test-VLiteS8Int $documents['gateway-config'].json.max_replicas 1 1000) -or
            [long]$documents['gateway-config'].json.max_replicas -ne [long]$admitted.gw.properties.template.scale.maxReplicas) {
            throw 'documents.gateway-config max_replicas must equal the bodies.gw scale maximum (templates.ps1)'
        }
        Check-Exact $Inputs.tools @('vliteServer', 'vliteServerBuild', 'vliteServerCandidateSha') 'tools'
        Check-Exact $Inputs.tools.vliteServer @('path', 'sha256') 'tools.vliteServer'
        Check-Record $Inputs.tools.vliteServer 'tools.vliteServer'
        if ($Inputs.tools.vliteServerCandidateSha -cne $Inputs.candidateSha) {
            throw 'tools.vliteServer must be built from candidateSha (tools.vliteServerCandidateSha)'
        }
        # D3 ruling 1: the harness's own build of candidateSha, recorded beside the binary.
        Check-Exact $Inputs.tools.vliteServerBuild @('path', 'sha256') 'tools.vliteServerBuild'
        Assert-VLiteS8ToolBuild (Read-VLiteS8RecordJson $InputRoot $Inputs.tools.vliteServerBuild 'tools.vliteServerBuild') $Inputs `
            (Read-VLiteS8RecordBytes $InputRoot $Inputs.tools.vliteServer 'tools.vliteServer')
        $null = New-VLiteS8Plan $Inputs $InputRoot
        Check-Fields $Inputs.retention @('location', 'durationDays', 'acl', 'reviewer') 'retention'
        Check-Record $Inputs.approvals 'approvals'
    } catch { $reasons.Add($_.Exception.Message) }
    return @{ Valid = ($reasons.Count -eq 0); Reasons = @($reasons.ToArray()) }
}

function New-VLiteS8Plan($Inputs, [string]$InputRoot) {
    if ($Inputs.infrastructure.subscriptionId -cne $script:VLiteS8Subscription -or
        $Inputs.infrastructure.resourceGroup -cne $script:VLiteS8Group) { throw 'plan subscription/RG mismatch' }
    Assert-VLiteS8Originals $Inputs.infrastructure.originals $Inputs.infrastructure.managedGroupId
    if ($Inputs.infrastructure.environmentId -cne $script:VLiteS8EnvironmentId) {
        throw 'plan environment must be the reused qual environment (decision 20i)'
    }
    $ids = Get-VLiteS8RunIds $Inputs.runId
    $receipt = Read-VLiteS8RecordJson $InputRoot $Inputs.image.receipt 'image.receipt'
    Test-VLiteS8ImageReceipt $receipt $Inputs
    $resources = Get-VLiteS8PlanResources $Inputs.runId
    $grants = Get-VLiteS8PlanGrants $Inputs.runId $Inputs.runActor
    Assert-VLiteS8PlanShape $resources $grants $Inputs.infrastructure.originals
    # Phase 1 created the registry under its own plan; phase 2 owns it only by that exact identity.
    $imports = @{}
    $imports[$ids.registry] = @{ planSha256 = $receipt.phase1PlanSha256; operationId = $receipt.registryOperationId
        bodySha256 = $receipt.registryBodySha256; tagsExpected = $receipt.registryTags }
    $bodies = @{}
    foreach ($role in $script:VLiteS8IdentityRoles) {
        $bodies[$role] = Read-VLiteS8RecordJson $InputRoot $Inputs.bodies[$role] "bodies.$role"
    }
    # Decision 25: the projected documents and the pinned keygen tool (re-hashed at use).
    $documents = Read-VLiteS8Documents $InputRoot $Inputs
    $null = Read-VLiteS8RecordBytes $InputRoot $Inputs.tools.vliteServer 'tools.vliteServer'
    # Batch 74 (s8-inputs version 9): ciEvidence, when present, checked again with its capture's bytes, so every plan
    # derivation (Plan, the rehearsal's, Postflight's and Cleanup's) refuses a capture that changed. planSha256 hashes
    # the canonical inputs, so it binds ciEvidence and the capture's hash.
    if (Test-VLiteS8InputKey $Inputs 'ciEvidence') { Assert-VLiteS8CiEvidence $Inputs['ciEvidence'] $InputRoot }
    $tools = @{ vliteServer = @{ path = (Resolve-VLiteS8EvidencePath $InputRoot $Inputs.tools.vliteServer.path)
        sha256 = $Inputs.tools.vliteServer.sha256 } }
    $planHash = Get-VLiteS8Sha256 ([Text.Encoding]::UTF8.GetBytes((ConvertTo-VLiteS8Canonical $Inputs)))
    # Item 5: the admitted driver steps and the consumption cores the run can hold (condition 6).
    # The catalog is harness code, bound by harnessSha like the grant matrix, so the hash is unchanged.
    # Decision 41: so is the request-step table, whose jobs take the run's tenant.
    $steps = Get-VLiteS8DriverSteps $Inputs.runId
    return @{ runId = $Inputs.runId; planSha256 = $planHash; subscriptionId = $script:VLiteS8Subscription
        resourceGroup = $script:VLiteS8Group; location = $script:VLiteS8Location; originals = $Inputs.infrastructure.originals
        managedGroupId = $Inputs.infrastructure.managedGroupId; environmentId = $Inputs.infrastructure.environmentId
        resources = $resources; grants = $grants; imports = $imports; bodies = $bodies; documents = $documents; tools = $tools
        # Decision 36 item 6: the run actor its grant binds and phase 2 checks the token against.
        runActor = @{ objectId = $Inputs.runActor.objectId; principalType = $Inputs.runActor.principalType }
        limits = $Inputs.limits; driverSteps = $steps; capacity = (Get-VLiteS8CapacityDemand $bodies $steps)
        requestSteps = (Get-VLiteS8RequestSteps $Inputs.runId); tenantId = $Inputs.identity.tenantId
        # h-wiring D5: the workspace the LA preflight checks and the step output is read from.
        logWorkspaceCustomerId = $Inputs.logWorkspaceCustomerId
        # h-wiring D4: the producer policy approval, when the inputs carry one; the checkpoint retains its document.
        producerPolicyApproval = $(if (@($Inputs.Keys) -ccontains 'producerPolicyApproval') { $Inputs.producerPolicyApproval } else { $null })
        image = @{ reference = $Inputs.image.reference; digest = $receipt.digest; loginServer = $ids.loginServer; registryId = $ids.registry
            # C3: the receipt's binary, the campaign binding's binary_sha256 (foundation conflict (a)).
            binarySha256 = $receipt.binary_sha256 }
        # Phase 2 never takes its own baseline: it admits phase 1's by the receipt's hashes.
        baseline = @{ planSha256 = $receipt.phase1PlanSha256; sha256 = $receipt.baselineSha256 }
        expires = (ConvertTo-VLiteS8InputTime $Inputs.createdAt).ToUniversalTime().AddDays(1).ToString('yyyy-MM-ddTHH:mm:ssZ') }
}

function ConvertTo-VLiteS8InputTime($Value) {
    $time = [DateTimeOffset]::MinValue
    if ($Value -isnot [string] -or
        $Value -cnotmatch 'T\d{2}:\d{2}:\d{2}(?:\.\d+)?(?:Z|[+-]\d{2}:\d{2})\z' -or
        -not [DateTimeOffset]::TryParse($Value, [Globalization.CultureInfo]::InvariantCulture,
            [Globalization.DateTimeStyles]::None, [ref]$time)) { throw 'createdAt requires an offset-bearing time' }
    return $time
}

function ConvertTo-VLiteS8JsonString([string]$Text) {
    # One spelling on both editions: Windows PowerShell 5.1 ConvertTo-Json escapes < > ' &
    # (\u003c ...) and PowerShell 7 does not, which would change every plan and ledger hash.
    $escaped = $Text.Replace('\', '\\').Replace('"', '\"')
    if ($escaped -match '[\x00-\x1f\x7f-\x9f\u2028\u2029]') {
        $escaped = [regex]::Replace($escaped, '[\x00-\x1f\x7f-\x9f\u2028\u2029]',
            [Text.RegularExpressions.MatchEvaluator]{ param($match) '\u{0:x4}' -f [int][char]$match.Value })
    }
    return '"' + $escaped + '"'
}

function ConvertTo-VLiteS8Canonical($Value) {
    # Windows PowerShell 5.1 ConvertTo-Json writes nothing for $null; PowerShell 7 writes null.
    if ($null -eq $Value) { return 'null' }
    if ($Value -is [Collections.IDictionary]) {
        $keys = [string[]]@($Value.Keys)
        [Array]::Sort($keys, [StringComparer]::Ordinal)
        $pairs = @(foreach ($key in $keys) {
            (ConvertTo-VLiteS8JsonString $key) + ':' + (ConvertTo-VLiteS8Canonical $Value[$key])
        })
        return '{' + ($pairs -join ',') + '}'
    }
    if ($Value -is [array]) { return '[' + (@(foreach ($item in $Value) { ConvertTo-VLiteS8Canonical $item }) -join ',') + ']' }
    if ($Value -is [string] -or $Value -is [char]) { return (ConvertTo-VLiteS8JsonString ([string]$Value)) }
    return (ConvertTo-Json -InputObject $Value -Compress -Depth 50)
}

function Invoke-VLiteS8Transport([string]$Mode, [scriptblock]$Transport, [Collections.IDictionary]$Request, $Plan, $Intent, $Injection) {
    if ($Mode -cne 'Transport') { throw "offline $Mode prohibits Azure transport" }
    if ($null -eq $Transport) { throw 'no Azure transport implemented' }
    $executionActions = @('StartJob', 'ListExecutions', 'GetExecution', 'WaitExecution')
    if ($Request.action -cnotin (@('Inventory', 'GetExact', 'CreateExact', 'DeleteExact', 'PrincipalAssignments', 'EnvironmentUsages', 'ReadRaw') +
        $executionActions)) {
        throw 'unsupported/broad transport operation'
    }
    $Request.subscriptionId = $script:VLiteS8Subscription
    $Request.resourceGroup = $script:VLiteS8Group
    if ($Request.action -ceq 'PrincipalAssignments') { $null = Get-VLiteS8PrincipalAssignmentsPath $Request.principalId }
    # h-wiring: one GET of an admitted read (the LA preflight, the C4 matrix, an identity), answered as its exact bytes.
    if ($Request.action -ceq 'ReadRaw') { Assert-VLiteS8ArmReadPath $Request.path }
    if ($Request.action -cnotin @('Inventory', 'PrincipalAssignments', 'EnvironmentUsages', 'ReadRaw') -and
        ($Request.id -isnot [string] -or -not $Request.id.StartsWith("$script:VLiteS8Root/providers/", [StringComparison]::Ordinal))) {
        throw 'exact resource ID required; group/broad operations refused'
    }
    if ($Request.action -ceq 'EnvironmentUsages' -and $Request.environmentId -cne $script:VLiteS8EnvironmentId) {
        throw 'usages are read only for the reused qual environment'
    }
    if ($Request.action -cin $executionActions) {
        # Item 5: only a driver step job is started, and only its own executions are read. Decision 41: so is a request
        # step's pre-created job, and it starts only once its request is published and ledgered. Section 8: so is drv's
        # own job, for its one capacity probe, and it starts only before any app exists (F2d ruling 3).
        if ($null -eq $Plan) { throw 'a job execution request needs the plan' }
        $entry = Get-VLiteS8OwnedEntry $Plan $Request.id
        $probeJob = [string]::Equals($entry.id, (Get-VLiteS8RunIds $Plan.runId).job, [StringComparison]::Ordinal)
        if ($entry.type -cne 'Microsoft.App/jobs' -or ($null -eq $entry.step -and $null -eq $entry.requestStep -and -not $probeJob)) {
            throw 'only a driver step job, a request step''s job or drv''s own job for its capacity probe is started or read by execution'
        }
        if ($Request.action -cin @('GetExecution', 'WaitExecution') -and
            ($Request.name -isnot [string] -or $Request.name -cnotmatch $script:VLiteS8ArmExecutionPattern)) {
            throw 'an execution request names one execution'
        }
        if ($Request.action -ceq 'StartJob' -and ($null -eq $Intent -or $Intent.resourceId -cne $Request.id -or
            $Intent.planSha256 -cne $Plan.planSha256 -or $Intent.runId -cne $Plan.runId -or $Intent.result -cne 'Confirmed' -or
            $Intent.cleanupState -cne 'NotStarted' -or $Intent.executionStatus -cne 'Dispatched' -or $null -ne $Intent.executionName -or
            $Intent.jobCreate.outcome -cne 'Succeeded' -or $Intent.jobCreate.matched -ne $true -or
            $Intent.jobCreate.provisioningState -cne 'Succeeded' -or
            $Request.ledger -isnot [Collections.Generic.List[object]] -or
            @($Request.ledger | Where-Object { $_.resourceId -ceq $Request.id } | Select-Object -Last 1)[0] -ne $Intent)) {
            throw 'a start needs its confirmed step job with a flushed Dispatched start and no execution yet'
        }
        if ($Request.action -ceq 'StartJob' -and $null -ne $entry.requestStep -and (-not $Intent.Contains('request') -or
            $Intent.request -isnot [Collections.IDictionary] -or $Intent.request.name -cne (Get-VLiteS8RequestName $entry.requestStep $entry.n))) {
            throw 'a request step''s job starts only once its request is published at its fixed locator and ledgered (W6)'
        }
        if ([string]::Equals($Request.action, 'StartJob', [StringComparison]::Ordinal) -and $probeJob -and @($Request.ledger | Where-Object {
                [string]::Equals([string]$_.resourceType, 'Microsoft.App/containerApps', [StringComparison]::Ordinal) }).Count -ne 0) {
            throw 'drv''s own job starts its capacity probe only before any writer or gateway exists (section 8, F2d ruling 3)'
        }
    }
    if ($Request.action -ceq 'CreateExact') {
        if ($null -eq $Plan -or $null -eq $Intent) { throw 'ledger-owned create authorization required' }
        $entry = Get-VLiteS8OwnedEntry $Plan $Request.id
        if ($Plan.imports -is [Collections.IDictionary] -and $Plan.imports.Contains($Request.id)) {
            throw 'the registry is imported from phase 1; phase 2 never creates it'
        }
        $app = $entry.type -cin @('Microsoft.App/containerApps', 'Microsoft.App/jobs')
        if ($app -and $null -eq $Injection) {
            throw 'app and job creation needs the per-run secret injection (slice D3); refused without it'
        }
        if ($Intent.resourceId -cne $Request.id -or $Intent.planSha256 -cne $Plan.planSha256 -or
            $Intent.runId -cne $Plan.runId -or $Intent.baseline -isnot [bool] -or $Intent.baseline -or
            $Intent.result -cne 'Dispatched' -or $Intent.cleanupState -cne 'NotStarted') {
            throw 'create is not a dispatched ledger-owned exact ID'
        }
        # The PUT body is derived here from the plan, never taken from the caller. An app's hash
        # covers its redacted body and harness bindings; its secret values are sent, never hashed.
        if ($app) {
            if ($Injection.ledger -isnot [Collections.Generic.List[object]] -or -not $Injection.ledger.Contains($Intent)) {
                throw 'the injection ledger must hold this dispatched intent'
            }
            $bodies = Get-VLiteS8AppBodies $Plan $entry $Injection.ledger $Injection.material $Intent.stepValues
            $body = $bodies.hashed
            $sent = $bodies.full
        } else {
            $body = Get-VLiteS8DesiredBody $Plan $entry $Intent.principalId
            $sent = $body
        }
        $bodySha256 = Get-VLiteS8BodySha256 $body
        if ($bodySha256 -cne $Intent.desiredBodySha256) { throw 'create body differs from the ledger desired body' }
        $Request.body = ConvertTo-VLiteS8Canonical (Add-VLiteS8BodyMarkers $entry.type $sent $Intent.operationId $Plan.planSha256 $bodySha256)
    }
    if ($Request.action -ceq 'DeleteExact') {
        if ($null -eq $Plan -or $null -eq $Intent) { throw 'ledger-owned delete authorization required' }
        $null = Get-VLiteS8OwnedEntry $Plan $Request.id
        if ($Intent.resourceId -cne $Request.id -or $Intent.planSha256 -cne $Plan.planSha256 -or
            $Intent.runId -cne $Plan.runId -or $Intent.baseline -isnot [bool] -or $Intent.baseline -or
            $Intent.result -cne 'Confirmed' -or $Intent.cleanupState -cne 'Dispatched') {
            throw 'delete is not a dispatched ledger-owned exact ID'
        }
    }
    & $Transport $Request
}

function Assert-VLiteS8Inventory($Plan, $Inventory) {
    # The decision-20(e) inventory rules, for a live inventory and for a stored baseline alike.
    Assert-VLiteS8Originals $Plan.originals $Plan.managedGroupId
    if ($Inventory -isnot [Collections.IDictionary] -or $Inventory.complete -isnot [bool] -or -not $Inventory.complete) {
        throw 'incomplete/truncated baseline inventory'
    }
    foreach ($field in 'resources', 'groups', 'assignments', 'routes', 'sharedReferences') {
        if ($inventory[$field] -isnot [array]) { throw "baseline inventory $field must be a complete array" }
    }
    Assert-VLiteS8Originals $inventory.resources $Plan.managedGroupId
    foreach ($original in $Plan.originals) {
        if (@($inventory.resources | Where-Object {
            $_.id -ceq $original.id -and $_.type -ceq $original.type -and $_.name -ceq $original.name
        }).Count -ne 1) { throw 'baseline original exact ID/type/name mismatch' }
    }
    $seen = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
    foreach ($item in @($inventory.resources) + @($inventory.groups)) {
        if ($item -isnot [Collections.IDictionary] -or $item.id -isnot [string] -or -not $seen.Add($item.id)) {
            throw 'baseline inventory duplicate/malformed ID'
        }
        if ($item.tags -isnot [Collections.IDictionary]) { throw 'baseline inventory missing tags projection' }
        foreach ($key in $item.tags.Keys) {
            if ($key -ieq 'vliteMeasurement') { throw 'baseline measurement tag present' }
        }
    }
    $managed = @($inventory.groups | Where-Object { $_.name -clike 'ME_*' })
    if ($managed.Count -ne 1 -or $managed[0].id -cne $Plan.managedGroupId -or
        $managed[0].id -cne "/subscriptions/$script:VLiteS8Subscription/resourceGroups/$($managed[0].name)") {
        throw 'baseline managed group mismatch'
    }
    if (@($inventory.groups | Where-Object { $_.id -ceq $script:VLiteS8Root }).Count -ne 1) {
        throw 'baseline target group absent from inventory'
    }
    $grantIds = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
    foreach ($grant in $inventory.assignments) {
        if ($grant -isnot [Collections.IDictionary] -or $grant.id -isnot [string] -or
            $grant.scope -isnot [string] -or -not $grantIds.Add($grant.id) -or
            $grant.id -cnotmatch ('\A' + [regex]::Escape($grant.scope.TrimEnd('/')) +
                '/providers/Microsoft.Authorization/roleAssignments/[0-9a-f]{8}-(?:[0-9a-f]{4}-){3}[0-9a-f]{12}\z')) {
            throw 'malformed/duplicate grant inventory ID/scope'
        }
        if ($grant.scope -ine $script:VLiteS8Root -and
            -not $grant.scope.StartsWith("$script:VLiteS8Root/", [StringComparison]::OrdinalIgnoreCase)) {
            # Decision 20(e): the inventory lists grants at or under the group; inherited
            # management-group and subscription grants are out of scope.
            throw 'inventory grant outside the group (decision 20e lists only grants at or under it)'
        }
        throw 'baseline RG/descendant grant present'
    }
    if ($inventory.routes.Count -ne 0) { throw 'baseline environment HTTP routes present' }
    if ($inventory.sharedReferences.Count -ne 0) { throw 'baseline shared references remain' }
    if ($inventory.safety -isnot [Collections.IDictionary] -or $inventory.safety.Count -eq 0) {
        throw 'baseline safety/config projection missing'
    }
}

function Read-VLiteS8Baseline($Plan, [scriptblock]$Transport) {
    Assert-VLiteS8Originals $Plan.originals $Plan.managedGroupId
    $inventory = Invoke-VLiteS8Transport Transport $Transport @{ action = 'Inventory'; environmentId = $Plan.environmentId }
    Assert-VLiteS8Inventory $Plan $inventory
    # Detach the snapshot from a stateful fake or caller-owned mutable collections.
    return (ConvertFrom-VLiteS8Json ($inventory | ConvertTo-Json -Depth 50))
}

function Get-VLiteS8OwnedEntry($Plan, [string]$Id) {
    $entries = @(@($Plan.resources) + @($Plan.grants) | Where-Object { $_.id -ceq $Id })
    if ($entries.Count -ne 1 -or $Id -cnotlike "$script:VLiteS8Root/providers/*" -or
        $Id -cin @($Plan.originals | ForEach-Object { $_.id })) { throw 'ID is not exact plan-owned (or is original)' }
    return $entries[0]
}

function Assert-VLiteS8ExternalPath([string]$Path, [string]$Label, [switch]$MustExist) {
    if ([string]::IsNullOrWhiteSpace($Path)) { throw "missing required input: $Label" }
    $full = [IO.Path]::GetFullPath($Path)
    $repo = $script:VLiteS8Repo.TrimEnd('\', '/')
    if ($full -ieq $repo -or $full.StartsWith($repo + [IO.Path]::DirectorySeparatorChar, [StringComparison]::OrdinalIgnoreCase)) {
        throw "$Label must be outside the checkout"
    }
    $parent = [IO.Path]::GetDirectoryName($full)
    if ([string]::IsNullOrEmpty($parent) -or -not (Test-Path -LiteralPath $parent -PathType Container)) {
        throw "$Label directory missing"
    }
    $null = Assert-VLiteS8NoLink $parent
    if (Test-Path -LiteralPath $full) {
        if (-not (Test-Path -LiteralPath $full -PathType Leaf)) { throw "$Label is not a file" }
        $null = Assert-VLiteS8NoLink $full
    } elseif ($MustExist) { throw "missing $Label file" }
    return $full
}

# G10 ledger: every transition is one canonical JSON record per line, appended and flushed to disk
# before the caller acts on it. The latest record of each operation is its state.
$script:VLiteS8GuidPattern = '\A[0-9a-f]{8}-(?:[0-9a-f]{4}-){3}[0-9a-f]{12}\z'
$script:VLiteS8LedgerFields = @('runId', 'planSha256', 'sequence', 'operationId', 'resourceId', 'resourceType',
    'parentId', 'exactName', 'baseline', 'tagsExpected', 'principalId', 'clientId', 'roleDefinitionId', 'scope',
    'conditionSha256', 'requestMethod', 'apiVersion', 'requestId', 'startedAtUtc', 'endedAtUtc',
    'expectedAbsentObservationHash', 'desiredBodySha256', 'result', 'etag', 'responseStatus', 'evidencePaths',
    'cleanupState', 'cleanupReceiptHash', 'createdAt', 'ownershipProof', 'operationUrl', 'deleteOperationUrl',
    'deleteAccepted', 'exclusiveResourceGroup', 'operationKind', 'deleteOperationKind', 'stepValues', 'executionName',
    'executionStatus')
# Fields an operation keeps from its first record to its last.
$script:VLiteS8LedgerIdentity = @('sequence', 'resourceId', 'resourceType', 'parentId', 'exactName', 'tagsExpected',
    'roleDefinitionId', 'scope', 'conditionSha256', 'requestMethod', 'startedAtUtc', 'expectedAbsentObservationHash',
    'desiredBodySha256', 'stepValues')
# Fields an operation records once (an identity's principal and client at its confirmation, the API
# version at dispatch, the incarnation's createdAt, the run's attestation, a step job's one
# execution, a request step's request) and never changes afterwards: later grants bind to the recorded principal.
$script:VLiteS8LedgerSetOnce = @('principalId', 'clientId', 'apiVersion', 'createdAt', 'exclusiveResourceGroup', 'executionName', 'request')
# Decision 41 (W6): a request step's job records its request, by its fixed name, raw SHA-256 and ETag, before its start.
$script:VLiteS8LedgerRequestPattern = '\Arequests/v1/[a-z0-9]+(?:-[a-z0-9]+)*/[0-9]\.json\z'

function Assert-VLiteS8LedgerRecord($Record, [string]$Label) {
    if ($Record -isnot [Collections.IDictionary]) { throw "$Label is not a ledger record object" }
    foreach ($key in @($Record.Keys)) { if ($key -cnotin ($script:VLiteS8LedgerFields + @('jobCreate', 'request'))) { throw "$Label has unknown field $key" } }
    foreach ($field in $script:VLiteS8LedgerFields) { if (-not $Record.Contains($field)) { throw "$Label is missing $field" } }
    if ($Record.runId -isnot [string] -or $Record.runId -cnotmatch '\A[0-9a-f]{12}\z') { throw "$Label runId malformed" }
    Assert-VLiteS8Hash $Record.planSha256 "$Label planSha256"
    Assert-VLiteS8Hash $Record.desiredBodySha256 "$Label desiredBodySha256"
    Assert-VLiteS8Hash $Record.expectedAbsentObservationHash "$Label expectedAbsentObservationHash"
    if (($Record.sequence -isnot [int] -and $Record.sequence -isnot [long]) -or $Record.sequence -lt 1) {
        throw "$Label sequence must be a positive integer"
    }
    if ($Record.operationId -isnot [string] -or $Record.operationId -cnotmatch '\A[A-Za-z0-9._-]{1,64}\z') {
        throw "$Label operationId malformed"
    }
    if ($Record.resourceId -isnot [string] -or $Record.resourceType -isnot [string]) { throw "$Label resource identity malformed" }
    if ($Record.baseline -isnot [bool] -or $Record.baseline) { throw "$Label must not be a baseline record" }
    if ($Record.tagsExpected -isnot [Collections.IDictionary] -or $Record.evidencePaths -isnot [array]) {
        throw "$Label tagsExpected/evidencePaths malformed"
    }
    if ($Record.result -cnotin @('Planned', 'Dispatched', 'Confirmed', 'Unknown', 'Absent')) { throw "$Label result unknown" }
    if ($Record.cleanupState -cnotin @('NotStarted', 'Dispatched', 'Confirmed', 'Unknown')) { throw "$Label cleanupState unknown" }
    if ($null -ne $Record.cleanupReceiptHash) { Assert-VLiteS8Hash $Record.cleanupReceiptHash "$Label cleanupReceiptHash" }
    if ($Record.exclusiveResourceGroup -isnot [bool] -or $Record.deleteAccepted -isnot [bool]) { throw "$Label safety attestations malformed" }
    if ($null -ne $Record.ownershipProof -and $Record.ownershipProof -cnotin @('systemData', 'markers-only', 'foreign')) {
        throw "$Label ownership proof malformed"
    }
    if ($null -ne $Record.createdAt) { $null = ConvertTo-VLiteS8OwnershipTime $Record.createdAt }
    foreach ($field in @('operationUrl', 'deleteOperationUrl')) {
        if ($null -ne $Record[$field]) { $null = Get-VLiteS8ArmOperationPath $Record[$field] }
    }
    # Owner review S1: each journaled operation URL carries the header it came from, and only then.
    foreach ($pair in @(@('operationUrl', 'operationKind'), @('deleteOperationUrl', 'deleteOperationKind'))) {
        $kind = $Record[$pair[1]]
        if (($null -eq $Record[$pair[0]]) -ne ($null -eq $kind) -or
            ($null -ne $kind -and ($kind -isnot [string] -or $kind -cnotin @('AzureAsyncOperation', 'Location')))) {
            throw "$Label $($pair[1]) malformed"
        }
    }
    # Item 5: a driver step job's run-time values (never secret: ARM returns its arguments) and its
    # one execution: Dispatched before the start, then the execution's name and status. Decision 41:
    # a request step's job has no values; its request, recorded before its start, carries them.
    if ($null -ne $Record.stepValues) {
        if ($Record.resourceType -cne 'Microsoft.App/jobs' -or $Record.stepValues -isnot [Collections.IDictionary]) {
            throw "$Label stepValues belong only to a driver step job"
        }
        foreach ($key in @($Record.stepValues.PSBase.Keys)) {
            if ($key -cnotmatch '\A[a-z][a-z0-9]*\z' -or $Record.stepValues[$key] -isnot [string]) { throw "$Label stepValues malformed" }
        }
    } elseif (($null -ne $Record.executionName -or $null -ne $Record.executionStatus) -and -not $Record.Contains('request') -and
        -not ([string]::Equals($Record.resourceType, 'Microsoft.App/jobs', [StringComparison]::Ordinal) -and
            [string]::Equals($Record.resourceId, (Get-VLiteS8RunIds $Record.runId).job, [StringComparison]::Ordinal))) {
        # Section 8: drv's own job records its one capacity probe execution, as a step job records its own.
        throw "$Label records an execution without a driver step, a request step's request or drv's own capacity probe"
    }
    if ($Record.Contains('request')) {
        $request = $Record.request
        if ($Record.resourceType -cne 'Microsoft.App/jobs' -or $null -ne $Record.stepValues -or $request -isnot [Collections.IDictionary] -or
            (Get-VLiteS8SortedKeys $request) -cne 'etag,name,rawSha256' -or $request.name -isnot [string] -or
            $request.name -cnotmatch $script:VLiteS8LedgerRequestPattern -or $request.rawSha256 -isnot [string] -or
            $request.rawSha256 -cnotmatch '\A[0-9a-f]{64}\z' -or $request.etag -isnot [string] -or $request.etag -cnotmatch '\A"[\x21-\x7e]{1,126}"\z') {
            throw "$Label request malformed"
        }
    }
    $status = $Record.executionStatus
    if ($null -ne $status -and ($status -isnot [string] -or $status -cnotin (@('Dispatched') + $script:VLiteS8ArmExecutionStatuses))) {
        throw "$Label executionStatus unknown"
    }
    if ($null -ne $Record.executionName -and ($Record.executionName -isnot [string] -or
        $Record.executionName -cnotmatch $script:VLiteS8ArmExecutionPattern)) { throw "$Label executionName malformed" }
    if ($null -ne $status -and ($status -ceq 'Dispatched') -eq ($null -ne $Record.executionName)) {
        throw "$Label executionStatus must be Dispatched until the execution is named, and its status after"
    }
    if ($null -ne $Record.executionName -and $null -eq $status) { throw "$Label names an execution without its status" }
    if ($Record.Contains('jobCreate')) {
        $evidence = $Record.jobCreate
        if ($Record.resourceType -cne 'Microsoft.App/jobs' -or $evidence -isnot [Collections.IDictionary] -or
            (Get-VLiteS8SortedKeys $evidence) -cne 'matched,operationBody,operationSha256,outcome,provisioningState,readbackBody,readbackSha256' -or
            $evidence.matched -isnot [bool] -or ($null -ne $evidence.outcome -and $evidence.outcome -cnotin @('Succeeded', 'Failed'))) {
            throw "$Label job create evidence malformed"
        }
        foreach ($kind in 'operation', 'readback') {
            $body = $evidence["${kind}Body"]; $hash = $evidence["${kind}Sha256"]
            if ($null -ne $body) {
                if ($body -isnot [string] -or $hash -cne (Get-VLiteS8Sha256 ([Text.Encoding]::UTF8.GetBytes($body)))) {
                    throw "$Label job create evidence hash mismatch"
                }
                if ($kind -ceq 'readback' -or $body -cmatch '\A\s*[\{\[]') {
                    Assert-VLiteS8JobEvidenceSafe (ConvertFrom-VLiteS8Json $body)
                }
            } elseif ($null -ne $hash) { throw "$Label job create evidence body missing" }
        }
    }
}

function Assert-VLiteS8JobEvidenceSafe($Value) {
    if ($Value -is [Collections.IDictionary]) {
        foreach ($key in @($Value.Keys)) {
            if ($key -ieq 'secrets') {
                foreach ($secret in @($Value[$key])) {
                    if ($secret -is [Collections.IDictionary] -and @($secret.Keys | Where-Object { $_ -ieq 'value' }).Count) {
                        throw 'job create evidence carries a secret value'
                    }
                }
            }
            Assert-VLiteS8JobEvidenceSafe $Value[$key]
        }
    } elseif ($Value -is [array]) { foreach ($item in $Value) { Assert-VLiteS8JobEvidenceSafe $item } }
}

function Assert-VLiteS8JobRetry($Entry, $Previous, [string]$OperationId) {
    $base = Get-VLiteS8OperationId $Entry
    $retry = if ($Previous.operationId -ceq $base) { 1 } elseif ($Previous.operationId -ceq "$base-retry1") { 2 } else { 0 }
    if ($Entry.type -cne 'Microsoft.App/jobs' -or $retry -eq 0 -or $OperationId -cne "$base-retry$retry" -or
        $Previous.result -cne 'Absent' -or $Previous.cleanupState -cne 'Confirmed' -or
        $null -eq $Previous.cleanupReceiptHash -or $Previous.jobCreate.outcome -cne 'Failed' -or
        $null -eq $Previous.jobCreate.operationBody -or $null -eq $Previous.jobCreate.readbackBody) {
        throw 'job retry requires a retained known Failed attempt and confirmed exact deletion'
    }
}

function New-VLiteS8LedgerWriter([string]$Path) {
    $full = Assert-VLiteS8ExternalPath $Path 'ledger'
    return {
        param($Entry)
        Assert-VLiteS8LedgerRecord $Entry 'ledger write'
        $bytes = [Text.UTF8Encoding]::new($false).GetBytes((ConvertTo-VLiteS8Canonical $Entry) + "`n")
        $stream = [IO.FileStream]::new($full, [IO.FileMode]::Append, [IO.FileAccess]::Write, [IO.FileShare]::Read)
        try { $stream.Write($bytes, 0, $bytes.Length); $stream.Flush($true) } finally { $stream.Dispose() }
    }.GetNewClosure()
}

function Read-VLiteS8Ledger([string]$Path, $Plan) {
    $full = Assert-VLiteS8ExternalPath $Path 'ledger' -MustExist
    $bytes = [IO.File]::ReadAllBytes($full)
    if ($bytes.Length -gt 16MB) { throw 'ledger exceeds 16 MiB' }
    try { $text = [Text.UTF8Encoding]::new($false, $true).GetString($bytes) } catch { throw 'ledger is not UTF-8' }
    # A crash can tear only the last append, whose action never followed; a person reconciles it.
    if ($text.Length -gt 0 -and -not $text.EndsWith("`n")) { throw 'ledger ends with a torn record; reconcile it by hand' }
    $first = [Collections.Generic.Dictionary[string, object]]::new([StringComparer]::Ordinal)
    $latest = [Collections.Generic.Dictionary[string, object]]::new([StringComparer]::Ordinal)
    $order = [Collections.Generic.List[string]]::new()
    $owners = [Collections.Generic.Dictionary[string, string]]::new([StringComparer]::OrdinalIgnoreCase)
    $lines = $text.Split([char]10)
    for ($index = 0; $index -lt $lines.Count - 1; $index++) {
        $label = "ledger line $($index + 1)"
        if (-not $lines[$index].StartsWith('{')) { throw "$label is not a JSON object" }
        try { $record = ConvertFrom-VLiteS8Json $lines[$index] } catch { throw "$label is not valid JSON: $($_.Exception.Message)" }
        Assert-VLiteS8LedgerRecord $record $label
        if ($record.runId -cne $Plan.runId -or $record.planSha256 -cne $Plan.planSha256) { throw "$label is bound to another plan" }
        $entry = Get-VLiteS8OwnedEntry $Plan $record.resourceId
        if (($null -ne $entry.step) -ne ($null -ne $record.stepValues)) { throw "$label records run-time values only for a driver step job" }
        # Decision 41 (W6): a request step's job records its request at its own locator (Assert-VLiteS8LedgerRecord refuses a
        # start recorded without one).
        if ($record.Contains('request') -and ($null -eq $entry.requestStep -or $record.request.name -cne (Get-VLiteS8RequestName $entry.requestStep $entry.n))) {
            throw "$label records a request only for its request step's job, at its fixed locator"
        }
        $operation = $record.operationId
        if (-not $first.ContainsKey($operation)) {
            if ($record.result -cne 'Planned' -or $record.cleanupState -cne 'NotStarted' -or
                $record.sequence -ne $order.Count + 1) {
                throw "$label does not open a new operation (Planned, next sequence, one operation per resource)"
            }
            if ($owners.ContainsKey($record.resourceId)) {
                try { Assert-VLiteS8JobRetry $entry $latest[$owners[$record.resourceId]] $operation }
                catch { throw "$label does not open a new operation: $($_.Exception.Message)" }
            }
            $first[$operation] = $record
            $owners[$record.resourceId] = $operation
            $order.Add($operation)
        } else {
            if ($owners[$record.resourceId] -cne $operation) { throw "$label changes a superseded job attempt" }
            foreach ($field in $script:VLiteS8LedgerIdentity) {
                if ((ConvertTo-VLiteS8Canonical $record[$field]) -cne (ConvertTo-VLiteS8Canonical $first[$operation][$field])) {
                    throw "$label changes the operation's $field"
                }
            }
            foreach ($field in $script:VLiteS8LedgerSetOnce) {
                $recorded = $latest[$operation][$field]
                if ($null -ne $recorded -and (ConvertTo-VLiteS8Canonical $record[$field]) -cne (ConvertTo-VLiteS8Canonical $recorded)) {
                    throw "$label changes the operation's $field"
                }
                if ($latest[$operation].Contains('jobCreate')) {
                    foreach ($field in 'outcome', 'operationBody', 'operationSha256', 'readbackBody', 'readbackSha256', 'provisioningState') {
                        $saved = $latest[$operation].jobCreate[$field]
                        if ($null -ne $saved -and $record.jobCreate[$field] -cne $saved) { throw "$label changes job create evidence $field" }
                    }
                    if ($latest[$operation].jobCreate.matched -and -not $record.jobCreate.matched) { throw "$label clears job readback match" }
                }
            }
            # A step job's start, once flushed, is never cleared: its job runs exactly once.
            if ($null -ne $latest[$operation].executionStatus -and $null -eq $record.executionStatus) {
                throw "$label clears the operation's executionStatus"
            }
        }
        $latest[$operation] = $record
    }
    $ledger = [Collections.Generic.List[object]]::new()
    foreach ($operation in $order) { $ledger.Add($latest[$operation]) }
    return ,$ledger
}

function Save-VLiteS8Baseline([string]$Path, $Plan, $Baseline) {
    Assert-VLiteS8Inventory $Plan $Baseline
    $full = Assert-VLiteS8ExternalPath $Path 'baseline'
    $document = [ordered]@{ schema = 'vlite.s8-baseline/1'; runId = $Plan.runId; planSha256 = $Plan.planSha256
        capturedAtUtc = [DateTimeOffset]::UtcNow.ToString('o'); inventory = $Baseline }
    $bytes = [Text.UTF8Encoding]::new($false).GetBytes((ConvertTo-VLiteS8Canonical $document) + "`n")
    # A run captures its baseline once, before any create, and never replaces it.
    $stream = [IO.FileStream]::new($full, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write, [IO.FileShare]::None)
    try { $stream.Write($bytes, 0, $bytes.Length); $stream.Flush($true) } finally { $stream.Dispose() }
    return (Get-VLiteS8Sha256 $bytes)
}

function Read-VLiteS8BaselineFile([string]$Path, $Plan) {
    $full = Assert-VLiteS8ExternalPath $Path 'baseline' -MustExist
    # One read: the bytes hashed are the bytes parsed.
    $bytes = [IO.File]::ReadAllBytes($full)
    $text = [Text.UTF8Encoding]::new($false, $true).GetString($bytes)
    if ($text.Length -and $text[0] -eq [char]0xfeff) { $text = $text.Substring(1) }
    $document = ConvertFrom-VLiteS8Json $text
    if ($document -isnot [Collections.IDictionary]) { throw 'baseline file must be a JSON object' }
    $keys = [string[]]@($document.Keys)
    [Array]::Sort($keys, [StringComparer]::Ordinal)
    if (($keys -join ',') -cne 'capturedAtUtc,inventory,planSha256,runId,schema') {
        throw 'baseline file must hold exactly schema, runId, planSha256, capturedAtUtc and inventory'
    }
    if ($document.schema -cne 'vlite.s8-baseline/1') { throw 'unknown baseline file schema' }
    if ($document.runId -cne $Plan.runId) { throw 'baseline file is bound to another plan' }
    if ($Plan.baseline -is [Collections.IDictionary]) {
        # Phase 2: only the phase-1 baseline the image receipt binds, byte for byte.
        if ($document.planSha256 -cne $Plan.baseline.planSha256 -or (Get-VLiteS8Sha256 $bytes) -cne $Plan.baseline.sha256) {
            throw 'baseline file is not the phase-1 baseline the image receipt binds'
        }
    } elseif ($document.planSha256 -cne $Plan.planSha256) { throw 'baseline file is bound to another plan' }
    Assert-VLiteS8Inventory $Plan $document.inventory
    return $document.inventory
}

function Assert-VLiteS8PhaseTwoStart($Plan, $Baseline, [scriptblock]$Transport) {
    # Phase 2 starts only from the phase-1 baseline plus exactly the run ACR; Import-VLiteS8Registry
    # then checks the ACR's identity markers.
    $now = Invoke-VLiteS8Transport Transport $Transport @{ action = 'Inventory'; environmentId = $Plan.environmentId }
    if ($now -isnot [Collections.IDictionary] -or $now.complete -isnot [bool] -or -not $now.complete) {
        throw 'incomplete/truncated inventory at the phase-2 start'
    }
    $registry = @(@($now.resources) | Where-Object { $_.id -ceq $Plan.image.registryId })
    if ($registry.Count -ne 1 -or $registry[0].type -cne 'Microsoft.ContainerRegistry/registries' -or
        $registry[0].tags -isnot [Collections.IDictionary] -or $registry[0].tags.vliteMeasurement -cne $Plan.runId) {
        throw 'phase 2 needs the run ACR from phase 1'
    }
    $others = @(@($now.resources) | Where-Object { $_.id -cne $Plan.image.registryId })
    $sorted = { param($Items) ConvertTo-VLiteS8Canonical @(@($Items) | Sort-Object -Property @{ Expression = { [string]$_.id } }) }
    if ((& $sorted $others) -cne (& $sorted $Baseline.resources) -or (& $sorted $now.groups) -cne (& $sorted $Baseline.groups) -or
        @($now.assignments).Count -ne 0 -or @($now.routes).Count -ne 0 -or @($now.sharedReferences).Count -ne 0 -or
        (ConvertTo-VLiteS8Canonical $now.safety) -cne (ConvertTo-VLiteS8Canonical $Baseline.safety)) {
        throw 'the group differs from the phase-1 baseline plus the run ACR; phase 2 does not start'
    }
}

function Start-VLiteS8PhaseTwo($Plan, [string]$BaselinePath, [scriptblock]$Transport) {
    $baseline = Read-VLiteS8BaselineFile $BaselinePath $Plan
    Assert-VLiteS8PhaseTwoStart $Plan $baseline $Transport
    return $baseline
}

# Slice E3: the apps and the driver job, in creation order (the reader is absent, decision 32, and
# the second writer deferred, decision 35(h)). Section 8 (F2d ruling 3): drv's job comes first, since its one
# capacity probe measures the writers' volume before w0, which starts only with the capacity file it yields.
$script:VLiteS8AppOrder = @('drv', 'w0', 'gw')

function ConvertFrom-VLiteS8JwtClaims([string]$Token) {
    # Decision 36 item 6: whom an ARM token was issued to is in its payload's claims. Only the payload is decoded
    # (base64url, then strict UTF-8 JSON), and the signature is not checked: ARM checks the token, and this only names
    # its subject and directory. No message carries any part of the token.
    $parts = $Token.Split('.')
    if ($parts.Count -ne 3 -or $parts[0] -cnotmatch '\A[A-Za-z0-9_-]+\z' -or $parts[1] -cnotmatch '\A[A-Za-z0-9_-]+\z' -or
        $parts[2] -cnotmatch '\A[A-Za-z0-9_-]*\z') { throw 'the run actor''s token is not a JWT' }
    $claims = $null
    try {
        $text = $parts[1].Replace('-', '+').Replace('_', '/')
        if ($text.Length % 4 -eq 1) { throw 'length' }
        $text = $text.PadRight($text.Length + (4 - $text.Length % 4) % 4, '=')
        $json = [Text.UTF8Encoding]::new($false, $true).GetString([Convert]::FromBase64String($text))
        if ($json -cmatch '\A\s*\{') { $claims = @(ConvertFrom-VLiteS8Json $json) }
    } catch { $claims = $null }
    if ($null -eq $claims -or $claims.Count -ne 1 -or $claims[0] -isnot [Collections.IDictionary]) {
        throw 'the run actor''s token payload is not a base64url JSON object'
    }
    return $claims[0]
}

function ConvertFrom-VLiteS8JwtActor([string]$Token) {
    # The token's oid is the run actor's object ID, and its tid the directory it was issued in (C3: the campaign
    # binding's directory_id). Claim names are case-sensitive (RFC 7519).
    $claims = ConvertFrom-VLiteS8JwtClaims $Token
    $oid = @(foreach ($key in @($claims.Keys)) { if ($key -ceq 'oid') { $claims[$key] } })
    if ($oid.Count -ne 1 -or $oid[0] -isnot [string] -or $oid[0].Length -eq 0) { throw 'the run actor''s token has no oid claim' }
    $tid = @(foreach ($key in @($claims.Keys)) { if ($key -ceq 'tid') { $claims[$key] } })
    if ($tid.Count -ne 1 -or $tid[0] -isnot [string] -or $tid[0] -cnotmatch $script:VLiteS8GuidPattern) {
        throw 'the run actor''s token has no tid claim naming its directory as a lowercase GUID'
    }
    return [ordered]@{ objectId = $oid[0]; directoryId = $tid[0] }
}

# The live run-actor probe: the object ID and directory the S8 subscription's ARM token names, from the live sender's
# own token command (Get-VLiteS8ArmTokenArguments). The token stays in this scriptblock: it is never printed, logged or
# kept. Pre-go lane 1, F1: as the live senders do, it checks the go for its mode and candidate before it asks for the
# token, so phase 2 refuses here unless its caller binds them (the rehearsal does). The suites inject a probe instead.
# T2-2 (coordinator, batch 73): once its mode and candidate are admitted, it runs only under the command line's live
# switch (Assert-VLiteS8Live), before its go.
$script:VLiteS8ActorProbe = {
    param([string]$GoMode, [string]$CandidateSha)
    $check = New-VLiteS8LiveGoCheck $GoMode $CandidateSha
    Assert-VLiteS8Live 'the run-actor probe'
    & $check
    $output = & az @(Get-VLiteS8ArmTokenArguments) 2>$null
    if ($LASTEXITCODE -ne 0 -or [string]::IsNullOrWhiteSpace(($output -join ''))) { throw 'no ARM token for the S8 subscription' }
    return (ConvertFrom-VLiteS8JwtActor -Token (($output -join '').Trim()))
}

# h-wiring: the live senders phase 2 reads the workspace (s8-log-channel.ps1) and writes the evidence container
# (s8-evidence-store.ps1) with, each built for a go mode and candidate whose go it checks before its first request
# (pre-go lane 1, F1). The suites inject theirs and replace this default, so no offline case builds one.
$script:VLiteS8PhaseTwoSenders = {
    param([string]$GoMode, [string]$CandidateSha)
    @{ Log = (New-VLiteS8LogSender -GoMode $GoMode -CandidateSha $CandidateSha)
        Evidence = (New-VLiteS8EvidenceSender -GoMode $GoMode -CandidateSha $CandidateSha) }
}

function New-VLiteS8RawReader([scriptblock]$Transport) {
    # ArmGet(path) -> @{ status; bytes; headers }: one GET-only ReadRaw through the harness's transport gate. The closure
    # carries the function it calls, since it may run where this file's functions are out of scope.
    $invoke = ${function:Invoke-VLiteS8Transport}
    return { param([string]$Path) & $invoke 'Transport' $Transport @{ action = 'ReadRaw'; path = $Path } }.GetNewClosure()
}

function ConvertTo-VLiteS8PreflightRecord($Preflight) {
    # h-wiring D1: the buffered preflight's record for the phase-2 result at once: the three reads' requests, statuses,
    # SHA-256s and deciding fields, and the query's text and response SHA-256s. The bytes stay out of it until the
    # evidence store holds them; there is no retention_revision before that.
    $access = $Preflight.queryAccess
    return @{ reads = @(foreach ($read in $Preflight.reads) {
            @{ method = $read.method; request = $read.request; status = $read.status; responseSha256 = $read.responseSha256
                decidingFields = $read.decidingFields }
        })
        queryAccess = @{ status = $access.status; attempts = $access.attempts; querySha256 = (Get-VLiteS8Sha256 $access.query)
            responseSha256 = $access.responseSha256 } }
}

# h-wiring steps 4 to 6 (coordinator rulings on D1 to D3, 2026-12-04): their pinned stops, the evidence container and
# the drv grants' floor. Phase 2 stops on each; the run's normal cleanup then removes it, so it reruns cleanly.
$script:VLiteS8EvidenceNotReady = 'the run actor''s grant on the evidence container did not take effect within 40 GETs 15 s apart (h-wiring D2); phase 2 stops, and cleanup removes the run'
$script:VLiteS8PreflightEvidenceRefusal = 'the LA preflight''s evidence does not read back as the SHA-256 the phase-2 result recorded (h-wiring D1); phase 2 stops'
$script:VLiteS8DrvGrantSeconds = 600
$script:VLiteS8SeedStop = 'the seed step''s execution did not end Succeeded: drv archive grants not yet effective, or another seed-publish failure, since its output is never read (h-wiring D2 and D3); phase 2 stops, and cleanup removes the run so it reruns cleanly'
$script:VLiteS8BindingStop = 'the binding step''s execution did not end Succeeded (campaign-binding is the seed''s check, h-wiring D3); phase 2 stops before the checkpoint'
$script:VLiteS8BindingPending = 'the binding step''s four marker lines were not in the workspace within the read''s bound; phase 2 stops before the checkpoint'
# N5 (coordinator rulings (a) to (c), 2026-12-05): control-state publish exits nonzero unless its conditional create of
# generation 1 succeeded (control_state::Objects::create), and its one JSON line carries no marker, so, as for the seed,
# its Succeeded execution is the result and its output is never read.
$script:VLiteS8ControlStop = 'the control step''s execution did not end Succeeded: control-state publish did not create generation 1 of the run''s control state, and its output is never read (N5); phase 2 stops before the checkpoint'
# Batch 73 (S5's amendment A, 2026-12-05): transfer-report's first stdout line, "<marker> <JCS>" in d9-accept's grammar,
# is the source of xfer's transfer request. The verb exits 0 exactly when the line's code is null, and a refusal (exit 1)
# is never read. The line is read through the marker channel and checked against the run before it is kept, by
# ConvertFrom-VLiteS8TransferReport in s8-checkpoint.ps1: the check reads the binding scope's lineage, so it belongs to
# a module that runs after the seed step (decision 35(h) ruling 3).
$script:VLiteS8ReportMarker = 'vlite.dd009-transfer-report/1'
$script:VLiteS8ReportStop = 'the report step''s execution did not end Succeeded: transfer-report refused or failed, and its output is never read (S5 amendment A); phase 2 stops before the checkpoint'
$script:VLiteS8ReportPending = 'the report step''s marker line was not in the workspace within the read''s bound; phase 2 stops before the checkpoint'
# campaign-binding's four marker lines, in order (item 0 amendments 2 and 3).
$script:VLiteS8BindingMarkers = @('vlite.dd009-product-binding/1', 'vlite.dd009-seed-authorization/1', 'vlite.dd009-seed-intent/1', 'vlite.dd009-seed-receipt/1')
# The driver steps phase 2 runs before the checkpoint, in order (decision 35(h) ruling 3; N5 ruling (a): the control
# step after the binding, before the request steps' jobs; batch 73: the report step after the control step).
$script:VLiteS8PhaseTwoSteps = @('seed', 'binding', 'control', 'report')
# Rehearsal ruling 12: the steps before which phase 2 runs a caller's -StepGate, in order. Each starts new Azure work:
# the start check, the preflight, the quota read, the creates, drv's job, its capacity probe's start, w0 and gw, the
# evidence readiness, the seed (before drv's grants' floor, and again at its start, after that wait), the binding,
# control and report steps, the request jobs, the checkpoint and, with the approval, the foundation packet (pre-go lane
# 1, F6).
$script:VLiteS8PhaseTwoGates = @('start', 'preflight', 'capacity', 'provision', 'apps', 'probe', 'w0', 'gw', 'evidence', 'seed', 'seed-start',
    'binding', 'control', 'report', 'requestJobs', 'checkpoint', 'foundation')

function Invoke-VLiteS8StepGate([scriptblock]$Gate, [string]$Step) {
    # A gate's throw stops phase 2 before the step; its output is ignored.
    if ([Array]::IndexOf([string[]]$script:VLiteS8PhaseTwoGates, $Step) -lt 0) { throw "unknown phase-2 gate: $Step" }
    if ($null -ne $Gate) { $null = & $Gate $Step }
}
# Decision 41 ruling 1: drv's fourth projected file, evidence-target.json, names the evidence container under this prefix,
# which every evidence object and request is kept under. cloud_backup.rs requires a target's prefix to be non-empty and
# end in /; the harness chooses it. The container is the run's own (the account is vhas8<runId>), so a request of another
# run is never at a step's locator.
$script:VLiteS8EvidencePrefix = 's8/'

function Get-VLiteS8EvidenceTarget($Plan) {
    # The run's evidence container, s8-evidence in the archive's account (P4), under the evidence prefix.
    $account = (Get-VLiteS8RunIds $Plan.runId).account
    return @{ account = $account.Substring($account.LastIndexOf('/') + 1); container = 's8-evidence'; prefix = $script:VLiteS8EvidencePrefix }
}

function Publish-VLiteS8BufferedEvidence($Items, $Retention, $Target, [scriptblock]$Send, [string]$Refusal) {
    # h-wiring D1, for every object phase 2 held in memory until the evidence container was ready: each item's bytes
    # published create-only, read back as packet B reads it and compared with the SHA-256 the phase-2 result recorded
    # when it was buffered. The references are returned only when every one matches, so nothing is ever kept under a
    # provisional revision; any mismatch refuses with the caller's pinned message.
    $refs = [Collections.Generic.List[object]]::new()
    foreach ($item in $Items) {
        if ($item.bytes -isnot [byte[]] -or $item.sha256 -isnot [string] -or (Get-VLiteS8Sha256 $item.bytes) -cne $item.sha256) {
            throw $Refusal
        }
        # The publisher's own readback and packet B's read both compare the bytes; either mismatch is the pinned refusal.
        try {
            $ref = New-VLiteS8C4Artifact $item.bytes $item.media $Retention
            $read = Read-VLiteS8EvidenceObject $Target $ref $Send
        } catch { if ($_.Exception.Message -ceq 's8_evidence_refused: readback') { throw $Refusal }; throw }
        if ($ref.raw_sha256 -cne $item.sha256 -or (Get-VLiteS8Sha256 $read) -cne $item.sha256 -or -not (Test-VLiteS8EvidenceSameBytes $read $item.bytes)) {
            throw $Refusal
        }
        $refs.Add($ref)
    }
    return ,$refs.ToArray()
}

function Publish-VLiteS8PreflightEvidence($Preflight, $Record, $Retention, $Target, [scriptblock]$Send) {
    # h-wiring D1: the preflight ran before the evidence container existed, so its exact bytes waited in memory: each ARM
    # read's response, the query's text and its deciding response. Once the container is ready they are its first
    # objects (Publish-VLiteS8BufferedEvidence), compared with the SHA-256 the phase-2 result recorded at the preflight.
    $items = [Collections.Generic.List[object]]::new()
    $reads = @($Preflight.reads)
    for ($i = 0; $i -lt $reads.Count; $i++) {
        $items.Add(@{ bytes = $reads[$i].response; media = 'application/json'; sha256 = $Record.reads[$i].responseSha256 })
    }
    $items.Add(@{ bytes = $Preflight.queryAccess.query; media = 'text/plain'; sha256 = $Record.queryAccess.querySha256 })
    $items.Add(@{ bytes = $Preflight.queryAccess.response; media = 'application/json'; sha256 = $Record.queryAccess.responseSha256 })
    $refs = Publish-VLiteS8BufferedEvidence $items $Retention $Target $Send $script:VLiteS8PreflightEvidenceRefusal
    return @{ reads = @($refs | Select-Object -First $reads.Count); query = $refs[$reads.Count]; response = $refs[$reads.Count + 1] }
}

# Section 8 (F2d rulings 1 and 3): drv's own job runs its template once, the capacity probe, before any writer exists,
# and phase 2 generates w0's capacity file from its one line. Phase 2 stops on each of these; the run's normal cleanup
# then removes what it created.
$script:VLiteS8ProbeStop = 'drv''s capacity probe did not end Succeeded within drv''s replicaTimeout plus 300 s (section 8, F2d ruling 3); its output is not read, and phase 2 stops before any writer exists'
$script:VLiteS8ProbePending = 'drv''s capacity probe line was not in the workspace within the read''s bound (section 8); phase 2 stops before any writer exists'
$script:VLiteS8CapacityRowsUndeclared = 'a live or refusal row that runs w0 declares no capacity terms (S, planned snapshots and checkpoints and failed appends, section 8), so no capacity budget exists and none is assumed; no writer is created'
$script:VLiteS8CapacityNoWriterRow = 'no live or refusal row that runs w0 is budgeted, so the capacity record bounds no writer (section 8); phase 2 stops before any writer exists'
$script:VLiteS8CapacityEvidenceRefusal = 'the capacity evidence does not read back as the SHA-256 phase 2 generated it with (section 8); phase 2 stops'

function Get-VLiteS8CapacityRows([scriptblock]$Rows = { Get-VLiteS8Scenarios }) {
    # Section 8 (item 5 rulings, decision 31(b); the capacity rows ruling, 2026-12-05): every live or refusal row whose
    # apps include w0 declares its capacity terms in its capacity field (s8-scenarios.ps1: S as retainedSpools, and the
    # planned snapshots, checkpoints and failed appends J is charged for), and the budget refuses a row without them.
    # Returns those rows as Measure-VLiteS8CapacityBudget takes them: id, apps and the four terms. A writer row that
    # declares none refuses with the pinned blocker: no number is assumed for it.
    $budgeted = [Collections.Generic.List[object]]::new()
    # Get-VLiteS8Scenarios returns its table as one array, and a caller's seam may emit its rows one by one.
    $table = & $Rows
    foreach ($row in @($table)) {
        if ($row -isnot [Collections.IDictionary] -or [Array]::IndexOf([string[]]@('live', 'refusal'), [string]$row['disposition']) -lt 0 -or
            [Array]::IndexOf([string[]]@($row['uses']), 'w0') -lt 0) { continue }
        $capacity = $null
        if ($row.Contains('capacity')) { $capacity = $row['capacity'] }
        if ($capacity -isnot [Collections.IDictionary]) { throw $script:VLiteS8CapacityRowsUndeclared }
        $terms = [ordered]@{ id = $row['id']; apps = @($row['uses']) }
        foreach ($term in $script:VLiteS8CapacityRowTerms) {
            if (-not $capacity.Contains($term)) { throw $script:VLiteS8CapacityRowsUndeclared }
            $terms[$term] = $capacity[$term]
        }
        $budgeted.Add($terms)
    }
    return ,$budgeted.ToArray()
}

function Invoke-VLiteS8WriterImageProbe($Plan, [Collections.Generic.List[object]]$Ledger, [scriptblock]$Transport, [scriptblock]$Persist,
    $Channel, [scriptblock]$Clock, [Collections.IDictionary]$Record) {
    # Section 8 (F2d ruling 3): drv's own job, created first through the ledgered create path, runs its admitted template
    # once with no override: the capacity probe (F2d ruling 1). Its Dispatched start is flushed before the one POST, and
    # an Unknown start is never replayed. The execution and the job are checked as a step job's (item 5 condition 4), and
    # its end is awaited within drv's replicaTimeout plus 300 s. It must end Succeeded, and only then is its one stdout
    # line read through the log channel, from just before its start (Read-VLiteS8StepLine). The job stays for the run's
    # cleanup (rank 1), and nothing starts it again. Record is filled as the probe goes; returns the line.
    $entry = Get-VLiteS8OwnedEntry $Plan (Get-VLiteS8RunIds $Plan.runId).job
    $label = "drv's capacity probe job $($entry.name)"
    $records = @($Ledger | Where-Object { [string]::Equals([string]$_.resourceId, $entry.id, [StringComparison]::Ordinal) })
    if ($records.Count -eq 0) { throw "$label was never created: the probe runs drv's own job, created first (F2d ruling 3)" }
    $intent = $records[-1]
    $hashed = Get-VLiteS8AppHashedBody $Plan $entry
    if (-not [string]::Equals($intent.result, 'Confirmed', [StringComparison]::Ordinal) -or
        -not [string]::Equals($intent.cleanupState, 'NotStarted', [StringComparison]::Ordinal) -or
        -not [string]::Equals($intent.desiredBodySha256, (Get-VLiteS8BodySha256 $hashed), [StringComparison]::Ordinal) -or
        -not [string]::Equals($intent.jobCreate.outcome, 'Succeeded', [StringComparison]::Ordinal) -or $intent.jobCreate.matched -ne $true -or
        $null -ne $intent.executionStatus) {
        throw "$label is not its confirmed, matched and unstarted create; its probe runs once (F2d ruling 3)"
    }
    if (@($Ledger | Where-Object { [string]::Equals([string]$_.resourceType, 'Microsoft.App/containerApps', [StringComparison]::Ordinal) }).Count) {
        throw 'drv''s own job starts its capacity probe only before any writer or gateway exists (section 8, F2d ruling 3)'
    }
    $timeout = $hashed.properties.configuration.replicaTimeout
    if (-not (Test-VLiteS8Int $timeout 1 6900)) { throw "$label needs drv's replicaTimeout within 1..6900 seconds, so its end is awaited" }
    $expected = Get-VLiteS8JobProjection $hashed
    $expectedExecution = Get-VLiteS8ExecutionProjection $hashed.properties.template
    $notBefore = & $Clock
    if ($notBefore -isnot [DateTime] -or $notBefore.Kind -ne [DateTimeKind]::Utc) { throw 'the phase-2 clock gives no UTC time' }
    $Record.job = $entry.id
    $Record.operationId = $intent.operationId
    # Started once: the Dispatched start is flushed first, so no process starts it again.
    Update-VLiteS8LedgerOperation $intent @{ executionStatus = 'Dispatched' } $Persist
    try { $start = Invoke-VLiteS8Transport Transport $Transport @{ action = 'StartJob'; id = $entry.id; ledger = $Ledger } $Plan $intent }
    catch { throw "$label's start is Unknown ($($_.Exception.Message)); it is never replayed, and phase 2 stops before any writer exists" }
    $executions = @($start.executions)
    if ($executions.Count -ne 1 -or ($null -ne $start.name -and -not [string]::Equals($start.name, $executions[0].name, [StringComparison]::Ordinal))) {
        throw "$label shows $($executions.Count) executions after its one start; phase 2 stops before any writer exists"
    }
    $execution = $executions[0].name
    Update-VLiteS8LedgerOperation $intent @{ executionName = $execution; executionStatus = $executions[0].status } $Persist
    $Record.execution = $execution
    # Condition 4: the execution runs the admitted container, and the job still mounts what was admitted.
    $observed = Invoke-VLiteS8Transport Transport $Transport @{ action = 'GetExecution'; id = $entry.id; name = $execution } $Plan
    Assert-VLiteS8StepExecution $expectedExecution $observed $label 'after its start'
    Assert-VLiteS8StepJob $Plan $intent $expected (Invoke-VLiteS8Transport Transport $Transport @{ action = 'GetExact'; id = $entry.id; document = $true }) 'after its start'
    try {
        $final = Invoke-VLiteS8Transport Transport $Transport @{ action = 'WaitExecution'; id = $entry.id; name = $execution
            deadlineSeconds = ([int]$timeout + 300) } $Plan
    } catch {
        if ([string]::Equals($_.Exception.Message, 'the execution did not end before the deadline', [StringComparison]::Ordinal)) { throw $script:VLiteS8ProbeStop }
        throw
    }
    Assert-VLiteS8StepExecution $expectedExecution $final $label 'at its end'
    Assert-VLiteS8StepJob $Plan $intent $expected (Invoke-VLiteS8Transport Transport $Transport @{ action = 'GetExact'; id = $entry.id; document = $true }) 'after its execution'
    $listed = @(Invoke-VLiteS8Transport Transport $Transport @{ action = 'ListExecutions'; id = $entry.id } $Plan)
    if ($listed.Count -ne 1 -or -not [string]::Equals($listed[0].name, $execution, [StringComparison]::Ordinal)) {
        throw "$label shows another execution beside $execution; phase 2 stops before any writer exists"
    }
    Update-VLiteS8LedgerOperation $intent @{ executionStatus = $final.status } $Persist
    $Record.status = $final.status
    if (-not [string]::Equals($final.status, 'Succeeded', [StringComparison]::Ordinal)) { throw $script:VLiteS8ProbeStop }
    $read = Read-VLiteS8StepLine $Channel $entry.name $execution $notBefore
    $Record.read = [ordered]@{ status = $read.status; attempts = $read.attempts; querySha256 = (Get-VLiteS8Sha256 $read.query)
        responseSha256 = $read.responseSha256; delaySeconds = $read.delaySeconds }
    if (-not [string]::Equals($read.status, 'Found', [StringComparison]::Ordinal)) { throw $script:VLiteS8ProbePending }
    $Record.line = $read.line
    return $read.line
}

function New-VLiteS8WriterImageCapacity($Inputs, [string]$InputRoot, $Plan, [string]$Line, [scriptblock]$Rows) {
    # Section 8, before w0 exists: the probe's line read against phase 1's binary and platform (Q1), the approved record's
    # fit on the writers' volume at w0's vCPUs, its budget over the writer rows, then w0's capacity file. The probe's
    # volume numbers are used here once and never compared with a later observation, since they vary across nodes and
    # co-tenants: the file binds only the measurement's SHA-256 and its platform. An overlay filesystem is not refused
    # here (the checkpoint refuses it). Returns $Result.writerImageCapacity; the publish sets its ArtifactRefs.
    $recordBytes = Read-VLiteS8RecordBytes $InputRoot $Inputs.configurations.capacity 'configurations.capacity'
    $record = Read-VLiteS8CapacityRecord $recordBytes $Inputs.configurations.capacity.sha256
    $receipt = Read-VLiteS8RecordJson $InputRoot $Inputs.image.receipt 'image.receipt'
    Test-VLiteS8ImageReceipt $receipt $Inputs
    $platform = Get-VLiteS8CapacityPlatform $receipt.platform
    $measurement = Read-VLiteS8Measurement $Line $receipt.binary_sha256 $platform
    $cpu = ([decimal]@($Plan.bodies.w0.properties.template.containers)[0].resources.cpu).ToString([Globalization.CultureInfo]::InvariantCulture)
    Assert-VLiteS8CapacityVolume $record $measurement $cpu
    # Get-VLiteS8CapacityRows returns its rows as one array; a caller's seam may emit them one by one.
    $writerRows = & $Rows
    $budget = Measure-VLiteS8CapacityBudget $record @($writerRows | Where-Object { $null -ne $_ })
    if ($null -eq $budget.BindingRow) { throw $script:VLiteS8CapacityNoWriterRow }
    $file = ConvertTo-VLiteS8CapacityFile $record $measurement $platform
    $measurementBytes = [Text.UTF8Encoding]::new($false, $true).GetBytes($Line)
    if (-not [string]::Equals((Get-VLiteS8Sha256 $measurementBytes), $measurement.measurement_sha256, [StringComparison]::Ordinal)) {
        throw 's8_capacity_refused: measurement bytes'
    }
    $fields = [ordered]@{}
    foreach ($field in (Get-VLiteS8CapacityConstants).PlatformFields) { $fields[$field] = [string](Get-VLiteS8CapacityField $measurement.platform $field) }
    return [ordered]@{ platform = $fields; fileBytes = [byte[]]$file.Bytes; measurementBytes = [byte[]]$measurementBytes
        recordBytes = [byte[]]$recordBytes; file = $null; measurement = $null; approved_record = $null }
}

function Publish-VLiteS8CapacityEvidence([Collections.IDictionary]$Capacity, [string]$ApprovedSha256, [string]$InjectedSha256, $Retention,
    $Target, [scriptblock]$Send) {
    # Section 8, the capacity record: the approved record's, the probe line's and the capacity file's exact bytes, held
    # since generation, published beside the preflight's objects (Publish-VLiteS8BufferedEvidence) as the D9 candidate's
    # capacity references. Each must be what phase 2 used: the record by its approved SHA-256, the file by the SHA-256 of
    # the text w0's PUT carried, and the line by the measurement_sha256 that file binds (G's check).
    $measurementSha256 = $null
    try {
        $text = [Text.UTF8Encoding]::new($false, $true).GetString([byte[]]$Capacity.fileBytes)
        $measurementSha256 = [string](ConvertFrom-VLiteS8CapacityJson $text).measurement_sha256
    } catch { throw $script:VLiteS8CapacityEvidenceRefusal }
    $items = @(
        @{ bytes = $Capacity.recordBytes; media = 'application/json'; sha256 = $ApprovedSha256 },
        @{ bytes = $Capacity.measurementBytes; media = 'application/json'; sha256 = $measurementSha256 },
        @{ bytes = $Capacity.fileBytes; media = 'application/json'; sha256 = $InjectedSha256 })
    $refs = Publish-VLiteS8BufferedEvidence $items $Retention $Target $Send $script:VLiteS8CapacityEvidenceRefusal
    $Capacity.approved_record = $refs[0]
    $Capacity.measurement = $refs[1]
    $Capacity.file = $refs[2]
}

function Wait-VLiteS8DrvGrants($Plan, $Ledger, [scriptblock]$Clock, [scriptblock]$Sleep) {
    # h-wiring D2(b): drv's grants take effect some minutes after their creates, and the seed step is their first use,
    # so it starts no earlier than 600 s after the last drv grant's confirmation (its ledger endedAtUtc), by the
    # phase-2 clock and sleep. Returns that confirmation, the floor, the start and each wait, for the phase-2 result.
    $last = $null
    foreach ($grant in @($Plan.grants | Where-Object { $_.assigneeRole -ceq 'drv' })) {
        $confirmed = @($Ledger | Where-Object { $_.resourceId -ceq $grant.id -and $_.result -ceq 'Confirmed' })
        $at = [DateTimeOffset]::MinValue
        if ($confirmed.Count -ne 1 -or $confirmed[0].endedAtUtc -isnot [string] -or
            -not [DateTimeOffset]::TryParse($confirmed[0].endedAtUtc, [Globalization.CultureInfo]::InvariantCulture,
                [Globalization.DateTimeStyles]::None, [ref]$at)) { throw 'the seed step waits for each drv grant''s ledgered confirmation' }
        if ($null -eq $last -or $at.UtcDateTime -gt $last) { $last = $at.UtcDateTime }
    }
    if ($null -eq $last) { throw 'the seed step waits for each drv grant''s ledgered confirmation' }
    $notBefore = $last.AddSeconds($script:VLiteS8DrvGrantSeconds)
    $waits = [Collections.Generic.List[int]]::new()
    while ($true) {
        $now = & $Clock
        if ($now -isnot [DateTime] -or $now.Kind -ne [DateTimeKind]::Utc) { throw 'the phase-2 clock gives no UTC time' }
        $remaining = ($notBefore - $now).TotalSeconds
        if ($remaining -le 0) { break }
        # A sleep of the time left passes the floor; a clock that does not move refuses instead of waiting on.
        if ($waits.Count -ge 3) { throw "the phase-2 clock did not pass the drv grants' $($script:VLiteS8DrvGrantSeconds) s floor" }
        $seconds = [int][Math]::Ceiling($remaining)
        $waits.Add($seconds)
        $null = & $Sleep $seconds
    }
    $format = "yyyy-MM-dd'T'HH':'mm':'ss.fffffff'Z'"
    $culture = [Globalization.CultureInfo]::InvariantCulture
    return @{ lastGrantConfirmedAtUtc = $last.ToString($format, $culture); notBeforeUtc = $notBefore.ToString($format, $culture)
        startedAtUtc = $now.ToString($format, $culture); waits = $waits.ToArray() }
}

function New-VLiteS8BindingReader($Channel, [string]$JobName, [DateTime]$NotBeforeUtc, $Retention) {
    # The binding step's ReadOutput: after its execution Succeeded, its four marker lines through the log channel, in
    # order, with the query and its deciding response retained. An execution that did not succeed has nothing to read.
    # The closure carries the function it calls, since it may run where this file's functions are out of scope.
    $read = ${function:Read-VLiteS8StepOutput}
    $markers = $script:VLiteS8BindingMarkers
    return {
        param($Result)
        if ($Result.status -cne 'Succeeded') { return $null }
        & $read $Channel $JobName $Result.execution $markers $NotBeforeUtc $Retention
    }.GetNewClosure()
}

function New-VLiteS8ReportReader($Channel, [string]$JobName, [DateTime]$NotBeforeUtc, $Retention) {
    # The report step's ReadOutput (batch 73): after its execution Succeeded, its one marker line through the log channel,
    # with the query and its deciding response retained. An execution that did not succeed has nothing to read.
    # The closure carries the function it calls, since it may run where this file's functions are out of scope.
    $read = ${function:Read-VLiteS8StepOutput}
    $markers = @($script:VLiteS8ReportMarker)
    return {
        param($Result)
        if ($Result.status -cne 'Succeeded') { return $null }
        & $read $Channel $JobName $Result.execution $markers $NotBeforeUtc $Retention
    }.GetNewClosure()
}

function Invoke-VLiteS8PhaseTwo {
    # Phase 2 up to the checkpoint, offline-testable: the transport, the keygen runner, the run-actor probe, the log and
    # evidence senders and the clock are injected, and the CLI refuses Run until the coordinator's go. It validates
    # the inputs, refuses a live run without the producer policy approval (h-wiring D4), and makes the keygen material
    # before any Azure call. Its first Azure step is Start-VLiteS8PhaseTwo (the bound phase-1 baseline plus exactly
    # the run ACR); then the authenticated principal must be the plan's runActor (decision 36 item 6: its grant names
    # it, by the exact object ID); then the LA preflight (h-wiring: before any write, with its bytes buffered, D1);
    # then the environment's core quota (item 5 condition 6: room for the run and its step jobs, read before any
    # write), then the registry import and the slice-D2 creates, then (section 8, F2d ruling 3) drv's job, its one
    # capacity probe, w0's capacity file generated from the probe's line, then w0 and gw. Then (h-wiring steps 4 to
    # 6) the evidence container's readiness for the run actor (D2), the preflight's buffered evidence published there
    # (D1) and then the capacity evidence (section 8: the approved record, the probe's line and the file), drv's
    # grants' 600 s floor (D2), the seed step, which must end Succeeded and whose output is never read
    # (D3), and the binding step, whose four marker lines are read through the log channel and parsed as C4's
    # product half. Then (N5) the control step publishes generation 1 of the run's control state; it must end
    # Succeeded, and its output is never read. Then (batch 73) the report step's transfer-report line is read through
    # the log channel, checked as the run's bootstrap report and retained as transferReport. Then (decision 41) every
    # request step's job, one per planned (step, n), is created. Then (step 7)
    # the checkpoint retains the foundation's inputs (D4, D6) and both plans' bytes (C3, foundation ruling (ii)). Then
    # the platform (ruling (i)): the admitted capacity file's, never an overlay, which a rehearsal checks too before it
    # stops with D4's message. A run with the approval then takes the foundation packet over ReadRaw (s8-foundation.ps1)
    # and stops after it: with its result when it is not CANDIDATE, and before B-POLICY's campaign when it is. Result
    # is filled as phase 2 goes, so a caller that catches a stop still holds what it recorded. CapacityRows gives the
    # writer rows the capacity budget is measured over (Get-VLiteS8CapacityRows), in its validation and again at
    # generation. Rehearsal ruling 12: a caller's StepGate runs before each step that starts new Azure work, named in
    # $script:VLiteS8PhaseTwoGates, and a throw there stops phase 2 before the step. Ruling 6:
    # -AttestExclusiveResourceGroup is carried into the plan, so every ledger record carries it. Batch 80 (ruling 1):
    # -RetentionCache, Run's one refs cache, is the retention's, so the composition reuses what this phase retained.
    # Get-VLiteS8PhaseTwoCommands lists exactly these.
    param($Inputs, [string]$InputRoot, [Collections.IDictionary]$LocalState, [scriptblock]$Transport,
        [string]$LedgerPath, [string]$BaselinePath, [string]$PrivateRoot = [IO.Path]::GetTempPath(),
        [scriptblock]$KeygenRunner = $script:VLiteS8KeygenRunner, [scriptblock]$ActorProbe = $script:VLiteS8ActorProbe,
        [scriptblock]$Senders = $script:VLiteS8PhaseTwoSenders, [scriptblock]$Clock = { [DateTime]::UtcNow },
        [scriptblock]$Sleep = { param($Seconds) Start-Sleep -Seconds $Seconds }, [switch]$AllowNoProducerPolicy,
        [scriptblock]$StepGate = $null, [switch]$AttestExclusiveResourceGroup, [scriptblock]$CapacityRows = { Get-VLiteS8CapacityRows },
        [Collections.IDictionary]$Result = @{}, $RetentionCache = $null)
    $validation = Test-VLiteS8Inputs $Inputs $InputRoot $LocalState -CapacityRows $CapacityRows
    if (-not $validation.Valid) { throw ($validation.Reasons -join '; ') }
    # h-wiring D4: without the approval only a rehearsal runs, and it stops at the checkpoint.
    $approval = $null
    if (@($Inputs.Keys) -ccontains 'producerPolicyApproval') { $approval = Read-VLiteS8ProducerPolicy $Inputs.producerPolicyApproval }
    elseif (-not $AllowNoProducerPolicy) { throw $script:VLiteS8NoPolicyStart }
    $plan = New-VLiteS8Plan $Inputs $InputRoot
    if ($AttestExclusiveResourceGroup) { $plan.exclusiveResourceGroup = $true }
    $Result.plan = $plan
    # Foundation ruling (ii): the campaign binding's phase1_plan and phase2_plan are the two plans' canonical bytes,
    # read before any Azure call and retained at the checkpoint.
    $phaseOneBytes = Get-VLiteS8PhaseOnePlanBytes $InputRoot $Inputs.image.phase1Inputs $plan.baseline.planSha256
    $phaseTwoBytes = [Text.Encoding]::UTF8.GetBytes((ConvertTo-VLiteS8Canonical $Inputs))
    if ((Get-VLiteS8Sha256 $phaseTwoBytes) -cne $plan.planSha256) { throw 'the s8-inputs are not the bytes the plan was made from' }
    $ledgerFile = Assert-VLiteS8ExternalPath $LedgerPath 'ledger'
    if (Test-Path -LiteralPath $ledgerFile) { throw 'the ledger file already exists; phase 2 never replaces one' }
    $baselineFile = Assert-VLiteS8ExternalPath $BaselinePath 'baseline' -MustExist
    $forbidden = @($script:VLiteS8Repo, $InputRoot, [IO.Path]::GetDirectoryName($ledgerFile), [IO.Path]::GetDirectoryName($baselineFile))
    $material = Invoke-VLiteS8GatewayKeygen -Plan $plan -ForbiddenRoots $forbidden -PrivateRoot $PrivateRoot -Runner $KeygenRunner
    Invoke-VLiteS8StepGate $StepGate 'start'
    $baseline = Start-VLiteS8PhaseTwo $plan $baselineFile $Transport
    $Result.baseline = $baseline
    $actor = @(& $ActorProbe)
    if ($actor.Count -ne 1 -or $actor[0] -isnot [Collections.IDictionary] -or (Get-VLiteS8SortedKeys $actor[0]) -cne 'directoryId,objectId' -or
        $actor[0].objectId -isnot [string] -or $actor[0].objectId -cne $plan.runActor.objectId) {
        throw 'the authenticated run actor is not the plan''s runActor'
    }
    # C3: the token's tid is the run's directory, the campaign binding's directory_id.
    if ($actor[0].directoryId -isnot [string] -or $actor[0].directoryId -cnotmatch $script:VLiteS8GuidPattern) {
        throw 'the authenticated run actor''s token names no directory (its tid is not a lowercase GUID)'
    }
    $Result.runActor = [ordered]@{ objectId = $actor[0].objectId; directoryId = $actor[0].directoryId }
    $built = @(& $Senders)
    if ($built.Count -ne 1 -or $built[0] -isnot [Collections.IDictionary] -or $built[0].Log -isnot [scriptblock] -or
        $built[0].Evidence -isnot [scriptblock]) { throw 'phase 2 needs its log and evidence senders' }
    $built = $built[0]
    # h-wiring step 2: the LA preflight reads the environment, its diagnostic setting and the workspace, then queries
    # the workspace. Its refusal is the log channel's pinned message; nothing is ever granted on the workspace.
    Invoke-VLiteS8StepGate $StepGate 'preflight'
    $channel = New-VLiteS8LogChannel $plan.logWorkspaceCustomerId $built.Log $Clock $Sleep
    $preflight = Test-VLiteS8LogPreflight $channel $null (New-VLiteS8RawReader $Transport) -Buffer
    $Result.preflight = ConvertTo-VLiteS8PreflightRecord $preflight
    Invoke-VLiteS8StepGate $StepGate 'capacity'
    $capacity = Test-VLiteS8EnvironmentCapacity $plan $Transport
    $Result.capacity = $capacity
    $ledger = [Collections.Generic.List[object]]::new()
    $Result.ledger = $ledger
    $persist = New-VLiteS8LedgerWriter $ledgerFile
    Invoke-VLiteS8StepGate $StepGate 'provision'
    Invoke-VLiteS8Provision $plan $ledger $Transport $persist
    # Section 8 (F2d ruling 3): drv's job alone first, then its one capacity probe, then w0's capacity file from the
    # probe's line, all before any writer exists; then w0, then gw (drv's Confirmed job is skipped). Each of drv's job,
    # its probe's start, w0 and gw has its own gate (pre-go lane 1, F6).
    Invoke-VLiteS8StepGate $StepGate 'apps'
    $null = Invoke-VLiteS8ProvisionApps $plan $ledger @('drv') $material $Transport $persist
    $Result.writerImageProbe = [ordered]@{}
    Invoke-VLiteS8StepGate $StepGate 'probe'
    $line = Invoke-VLiteS8WriterImageProbe $plan $ledger $Transport $persist $channel $Clock $Result.writerImageProbe
    $Result.writerImageCapacity = New-VLiteS8WriterImageCapacity $Inputs $InputRoot $plan $line $CapacityRows
    $material['writerImageCapacity'] = [Text.UTF8Encoding]::new($false, $true).GetString($Result.writerImageCapacity.fileBytes)
    foreach ($role in @($script:VLiteS8AppOrder | Where-Object { $_ -cne 'drv' })) {
        Invoke-VLiteS8StepGate $StepGate $role
        $null = Invoke-VLiteS8ProvisionApps $plan $ledger @($role) $material $Transport $persist
    }
    $secrets = Get-VLiteS8SecretEvidence $plan $material @($script:VLiteS8AppOrder)
    $Result.secrets = $secrets
    # h-wiring step 4 (D2): the run actor's writes to the evidence container wait for its grant to take effect.
    $target = Get-VLiteS8EvidenceTarget $plan
    Invoke-VLiteS8StepGate $StepGate 'evidence'
    try { $Result.evidenceReady = Wait-VLiteS8EvidenceReady $target $built.Evidence $Sleep }
    catch { if ($_.Exception.Message -ceq 's8_evidence_refused: not-ready') { throw $script:VLiteS8EvidenceNotReady }; throw }
    # Batch 80 (ruling 1): the retention takes Run's one refs cache when given, so the composition's live packets reuse
    # the refs this phase's foundation collection retained.
    $retention = New-VLiteS8C4Retention (New-VLiteS8EvidencePublisher $target $built.Evidence $Sleep) $RetentionCache
    $Result.preflightEvidence = Publish-VLiteS8PreflightEvidence $preflight $Result.preflight $retention $target $built.Evidence
    # Section 8: the capacity record's three objects, beside the preflight's; the file is the text w0's PUT carried.
    Publish-VLiteS8CapacityEvidence $Result.writerImageCapacity $Inputs.configurations.capacity.sha256 `
        (Get-VLiteS8Sha256 ([Text.Encoding]::UTF8.GetBytes([string]$material['writerImageCapacity']))) $retention $target $built.Evidence
    # Step 5 (D2, D3): the seed, from the run identity and its derived seed ID, no earlier than drv's grants' floor. The
    # wait sends nothing; the seed's start is gated again after it, since it can last 600 s (pre-go lane 1, F6).
    Invoke-VLiteS8StepGate $StepGate 'seed'
    $Result.drvGrants = Wait-VLiteS8DrvGrants $plan $ledger $Clock $Sleep
    $seedValues = [ordered]@{ installation = $Inputs.identity.installationId; scope = $Inputs.identity.scopeId
        seed = (Get-VLiteS8SeedId $plan.runId); tenant = $Inputs.identity.tenantId }
    Invoke-VLiteS8StepGate $StepGate 'seed-start'
    $Result.seed = Invoke-VLiteS8DriverStep $plan $ledger 'seed' $seedValues $material $Transport $persist
    if ($Result.seed.status -cne 'Succeeded') { throw $script:VLiteS8SeedStop }
    # Step 6: the binding over the control object the gateway reads; its lines are read from just before its start.
    $bindingValues = [ordered]@{ object = $plan.documents['gateway-config'].json.control_state.object; tenant = $Inputs.identity.tenantId }
    Invoke-VLiteS8StepGate $StepGate 'binding'
    $reader = New-VLiteS8BindingReader $channel (Get-VLiteS8StepJobName $plan.runId 'binding') (& $Clock) $retention
    $Result.binding = Invoke-VLiteS8DriverStep $plan $ledger 'binding' $bindingValues $material $Transport $persist -ReadOutput $reader
    if ($Result.binding.status -cne 'Succeeded') { throw $script:VLiteS8BindingStop }
    if ($Result.binding.output.status -cne 'Found') { throw $script:VLiteS8BindingPending }
    $Result.product = ConvertFrom-VLiteS8C4ProductLines ([string[]]@($Result.binding.output.lines.Values))
    # N5 (rulings (a) to (c)): control-state publish over the same control object, from drv's empty EmptyDir as its admin
    # directory and with no --directory-file, before any request step's job exists.
    Invoke-VLiteS8StepGate $StepGate 'control'
    $Result.control = Invoke-VLiteS8DriverStep $plan $ledger 'control' ([ordered]@{ object = $bindingValues.object }) $material $Transport $persist
    if ($Result.control.status -cne 'Succeeded') { throw $script:VLiteS8ControlStop }
    # Batch 73 (S5's amendment A): transfer-report over the same control object, after the control step's generation 1
    # and before any request step's job. It reads the target's authority record and that control state and writes
    # neither, so its report stays exact through d9-accept, the only step before xfer, which writes neither either. Its
    # one marker line is read from just before its start, checked as this run's bootstrap report, then retained
    # create-only as transferReport, xfer's transfer-request source.
    Invoke-VLiteS8StepGate $StepGate 'report'
    $reportReader = New-VLiteS8ReportReader $channel (Get-VLiteS8StepJobName $plan.runId 'report') (& $Clock) $retention
    $Result.report = Invoke-VLiteS8DriverStep $plan $ledger 'report' $bindingValues $material $Transport $persist -ReadOutput $reportReader
    if ($Result.report.status -cne 'Succeeded') { throw $script:VLiteS8ReportStop }
    if ($Result.report.output.status -cne 'Found') { throw $script:VLiteS8ReportPending }
    $reportLine = [string]$Result.report.output.lines[$script:VLiteS8ReportMarker]
    $null = ConvertFrom-VLiteS8TransferReport $reportLine $Result.product $plan $Inputs.identity
    $Result.transferReport = New-VLiteS8C4Artifact ([Text.UTF8Encoding]::new($false, $true).GetBytes($reportLine)) 'text/plain' $retention
    # Decision 41 (W6): the jobs of every drv step after the checkpoint, one per planned (step, n), each created now
    # through the ledgered create path, since the foundation fixes the admitted job set at the checkpoint.
    Invoke-VLiteS8StepGate $StepGate 'requestJobs'
    $Result.requestJobs = Invoke-VLiteS8RequestJobs $plan $ledger $material $Transport $persist
    # Step 7, the checkpoint (s8-checkpoint.ps1): the foundation's inputs, each retained create-only (D4, D6), with both
    # plans' bytes (foundation ruling (ii)).
    Invoke-VLiteS8StepGate $StepGate 'checkpoint'
    $Result.checkpoint = Invoke-VLiteS8Checkpoint $plan $ledger $ledgerFile $Result.product (New-VLiteS8RawReader $Transport) $retention `
        $phaseOneBytes $phaseTwoBytes $approval
    # Foundation ruling (i), in a rehearsal too: the platform is the admitted capacity file's, never an overlay.
    $Result.platform = Get-VLiteS8FoundationPlatform $Result.writerImageCapacity $plan.image.binarySha256
    if ($null -eq $approval) { throw $script:VLiteS8NoPolicyCheckpoint }
    # C3: the foundation packet (s8-foundation.ps1). B-POLICY's campaign goes on from a CANDIDATE one.
    Invoke-VLiteS8StepGate $StepGate 'foundation'
    $Result.foundation = Invoke-VLiteS8Foundation $plan $Inputs $Result $ledgerFile (New-VLiteS8RawReader $Transport) $retention
    Assert-VLiteS8FoundationCandidate $Result.foundation
    throw $script:VLiteS8AfterFoundation
}

function Add-VLiteS8LedgerIntent($Plan, [Collections.Generic.List[object]]$Ledger, [string]$ResourceId,
    [string]$OperationId, [string]$DesiredBodySha256, [scriptblock]$Transport,
    [scriptblock]$Flush = { param($entry) throw 'durable ledger flush callback required before dispatch' }, $PrincipalId, $StepValues) {
    $entry = Get-VLiteS8OwnedEntry $Plan $ResourceId
    Assert-VLiteS8Hash $DesiredBodySha256 'desired body projection'
    if (($null -ne $entry.step) -ne ($null -ne $StepValues)) { throw 'run-time values are recorded exactly for a driver step job' }
    if ([string]::IsNullOrWhiteSpace($OperationId) -or
        @($Ledger | Where-Object { $_.operationId -ceq $OperationId }).Count) {
        throw 'duplicate/missing ledger operation or resource ID'
    }
    $previous = @($Ledger | Where-Object { $_.resourceId -ieq $ResourceId } | Select-Object -Last 1)
    if ($previous.Count) {
        try { Assert-VLiteS8JobRetry $entry $previous[0] $OperationId }
        catch { throw "duplicate/missing ledger operation or resource ID: $($_.Exception.Message)" }
    }
    $isGrant = $ResourceId -cin @($Plan.grants | ForEach-Object { $_.id })
    if ($isGrant -and ($PrincipalId -isnot [string] -or $PrincipalId -cnotmatch $script:VLiteS8GuidPattern)) {
        throw 'grant intent needs the assignee principal bound from its confirmed identity or the plan''s runActor'
    }
    if (-not $isGrant -and $null -ne $PrincipalId) { throw 'only a grant intent binds a principal' }
    if ($entry.parentId -cne $script:VLiteS8Root -or $isGrant) {
        $parentId = if ($isGrant) { $entry.scope } else { $entry.parentId -replace '/blobServices/default$', '' }
        if (@($Ledger | Where-Object { $_.resourceId -ceq $parentId -and $_.result -ceq 'Confirmed' }).Count -ne 1) {
            throw 'child/grant parent ownership not ledger-confirmed'
        }
    }
    $absent = Invoke-VLiteS8Transport Transport $Transport @{ action = 'GetExact'; id = $ResourceId }
    if ($absent.id -cne $ResourceId -or $absent.status -cne 'Absent' -or $absent.settled -isnot [bool] -or -not $absent.settled) {
        throw 'exact absence preflight unconfirmed; name collision or unknown create'
    }
    $intent = @{ runId = $Plan.runId; planSha256 = $Plan.planSha256; sequence = $Ledger.Count + 1
        operationId = $OperationId; resourceId = $ResourceId; resourceType = $entry.type
        parentId = $entry.parentId; exactName = $entry.name; baseline = $false
        tagsExpected = @{}
        principalId = $(if ($isGrant) { $PrincipalId } else { $entry.principalId }); clientId = $entry.clientId; roleDefinitionId = $entry.roleDefinitionId
        scope = $entry.scope; conditionSha256 = $entry.conditionSha256
        requestMethod = 'PUT'; apiVersion = $null; requestId = $null
        startedAtUtc = [DateTimeOffset]::UtcNow.ToString('o'); endedAtUtc = $null
        expectedAbsentObservationHash = (Get-VLiteS8Sha256 ([Text.Encoding]::UTF8.GetBytes((ConvertTo-VLiteS8Canonical $absent))))
        desiredBodySha256 = $DesiredBodySha256; result = 'Planned'; etag = $null
        responseStatus = $null; evidencePaths = @(); cleanupState = 'NotStarted'; cleanupReceiptHash = $null
        createdAt = $null; ownershipProof = $null; operationUrl = $null; deleteOperationUrl = $null
        deleteAccepted = $false; exclusiveResourceGroup = ($Plan.exclusiveResourceGroup -eq $true)
        operationKind = $null; deleteOperationKind = $null
        stepValues = $StepValues; executionName = $null; executionStatus = $null }
    if ($entry.type -ceq 'Microsoft.App/jobs') {
        $intent.jobCreate = @{ outcome = $null; provisioningState = $null; operationBody = $null; operationSha256 = $null
            readbackBody = $null; readbackSha256 = $null; matched = $false }
    }
    if (-not $isGrant -and $entry.type -cne 'Microsoft.Storage/storageAccounts/blobServices/containers') {
        $intent.tagsExpected = @{ vliteMeasurement = $Plan.runId; vliteMeasurementOwner = 'ha-harness'; vliteMeasurementExpires = $Plan.expires }
    }
    $null = & $Flush $intent
    $Ledger.Add($intent)
    # Invoke-VLiteS8Create flushes Dispatched before its request; reconciliation and cleanup
    # append their own transitions.
    return $intent
}

function Resolve-VLiteS8Operation($Plan, $Intent, [scriptblock]$Transport,
    [scriptblock]$Persist = { param($entry) throw 'durable ledger persist callback required' }, $ExpectedProjection, [switch]$Settle,
    [switch]$ForDeleteReconciliation, [ref]$ObservedReadback) {
    # ExpectedProjection (item 5): the readback must be the admitted body, not only carry its
    # markers. Settle waits out a create still in progress before it judges.
    $null = Get-VLiteS8OwnedEntry $Plan $Intent.resourceId
    if ($Intent.runId -cne $Plan.runId -or $Intent.planSha256 -cne $Plan.planSha256 -or $Intent.baseline -ne $false) {
        throw 'foreign ledger identity'
    }
    if ($Intent.ownershipProof -ceq 'foreign') { throw 'foreign/conflicting operation is never adopted or deleted' }
    $request = @{ action = 'GetExact'; id = $Intent.resourceId; operationUrl = $Intent.operationUrl; operationKind = $Intent.operationKind }
    if ($null -ne $ExpectedProjection -or $null -ne $ObservedReadback) { $request.document = $true }
    if ($Intent.resourceType -ceq 'Microsoft.App/jobs' -and $Intent.Contains('jobCreate')) {
        $request.document = $true; $request.jobCreate = $true
        $request.onTerminal = New-VLiteS8JobTerminalCallback $Plan $Intent $Persist
    }
    if ($Settle) { $request.settle = $true }
    $readback = Invoke-VLiteS8Transport Transport $Transport $request
    if ($PSBoundParameters.ContainsKey('ObservedReadback')) { $ObservedReadback.Value = $readback }
    if ($readback.id -cne $Intent.resourceId) { throw 'foreign readback identity' }
    if ($Intent.cleanupState -cin @('Dispatched', 'Unknown') -and -not $ForDeleteReconciliation) {
        throw 'Unknown/pending delete requires settled operation reconciliation'
    }
    $next = ConvertFrom-VLiteS8Json ($Intent | ConvertTo-Json -Depth 50)
    if ($Intent.resourceType -ceq 'Microsoft.App/jobs' -and $Intent.Contains('jobCreate') -and
        $Intent.jobCreate.outcome -ceq 'Failed' -and $null -eq $Intent.jobCreate.readbackBody -and $readback.status -ceq 'Present') {
        Assert-VLiteS8JobEvidenceSafe $readback.document
        $next.jobCreate.readbackBody = $readback.rawBody
        $next.jobCreate.readbackSha256 = Get-VLiteS8Sha256 ([Text.Encoding]::UTF8.GetBytes($readback.rawBody))
        $next.jobCreate.provisioningState = $readback.provisioningState
        Update-VLiteS8LedgerOperation $Intent @{ jobCreate = $next.jobCreate } $Persist
    }
    # The phase-1 registry carries its creating plan's hash (Import-VLiteS8Registry).
    $creationPlan = $Plan.planSha256
    if ($Plan.imports -is [Collections.IDictionary] -and $Plan.imports.Contains($Intent.resourceId)) {
        $creationPlan = $Plan.imports[$Intent.resourceId].planSha256
    }
    if ($readback.status -ceq 'Present') {
        if ($readback.settled -isnot [bool] -or -not $readback.settled -or $readback.operationId -cne $Intent.operationId -or
            $readback.planSha256 -cne $creationPlan -or $readback.bodySha256 -cne $Intent.desiredBodySha256) {
            throw 'foreign/conflicting readback identity or body'
        }
        if ($Intent.resourceId -cin @($Plan.resources | ForEach-Object { $_.id })) {
            foreach ($key in $Intent.tagsExpected.Keys) {
                if ($readback.tags[$key] -cne $Intent.tagsExpected[$key]) { throw 'foreign resource ownership tags' }
            }
        }
        if ($null -ne $ExpectedProjection) { Assert-VLiteS8JobProjection $ExpectedProjection $readback.document 'after its create' }
        if ($Intent.resourceType -ceq 'Microsoft.ManagedIdentity/userAssignedIdentities') {
            # Principal binding: grants use the principal this readback records, and it never changes.
            foreach ($field in 'principalId', 'clientId') {
                if ([string]$readback[$field] -cnotmatch $script:VLiteS8GuidPattern) { throw "identity readback lacks its $field" }
                if ($null -ne $Intent[$field] -and $Intent[$field] -cne $readback[$field]) { throw "identity $field changed since its ledger record" }
                $next[$field] = [string]$readback[$field]
            }
        } elseif ($Intent.resourceType -ceq 'Microsoft.Authorization/roleAssignments' -and
            ($readback.principalId -cne $Intent.principalId -or [string]$readback.roleDefinitionId -ine $Intent.roleDefinitionId -or
                [string]$readback.scope -ine $Intent.scope)) {
            throw 'foreign/conflicting role assignment principal, role or scope'
        }
        if ($null -ne $readback.systemData) {
            $data = $readback.systemData
            $createdAt = ConvertTo-VLiteS8OwnershipTime $data.createdAt
            if ($null -ne $Intent.createdAt) {
                if ($createdAt -cne $Intent.createdAt) { throw 'foreign replacement: systemData.createdAt changed' }
            } elseif ($createdAt -cne (ConvertTo-VLiteS8OwnershipTime $data.lastModifiedAt) -or
                $data.createdBy -isnot [string] -or $data.createdBy -cne $data.lastModifiedBy -or
                $data.createdByType -isnot [string] -or $data.createdByType -cne $data.lastModifiedByType) {
                throw 'foreign update: systemData does not prove a genuine create'
            }
            $next.createdAt = $createdAt; $next.ownershipProof = 'systemData'
        } elseif ($null -ne $Intent.createdAt) {
            throw 'foreign/unprovable incarnation: systemData.createdAt missing'
        } else { $next.ownershipProof = 'markers-only' }
        $next.etag = $readback.etag
        # Owner review S2: the create's operation settled before this readback, so no later
        # readback polls it again (an expired operation URL would otherwise block cleanup).
        $next.operationUrl = $null; $next.operationKind = $null
        $next.result = 'Confirmed'
    } elseif ($readback.status -ceq 'Absent' -and $readback.settled -is [bool] -and $readback.settled -and
        $Intent.result -ceq 'Absent') {
        return $Intent
    } else {
        # A GET 404 cannot exclude a delayed create. Do not retry create or clean up.
        $next.result = 'Unknown'
    }
    if ($null -eq $next.endedAtUtc) { $next.endedAtUtc = [DateTimeOffset]::UtcNow.ToString('o') }
    $null = & $Persist $next
    foreach ($key in @($next.Keys)) { $Intent[$key] = $next[$key] }
    return $Intent
}

function ConvertTo-VLiteS8OwnershipTime($Value) {
    # ARM documents systemData times as UTC. ACR writes them with Z or an offset, read as before. Microsoft.App writes no
    # offset (the live shape probe, M3, coordinator ruling 2026-12-08), so that form reads as UTC, parsed exactly: the
    # ISO 8601 round trip with 0 to 7 fractional digits, in the invariant culture, and no other format. The format list
    # is typed: untyped, it would bind the one-format overload, joined into one format, and refuse every such time.
    $time = [DateTimeOffset]::MinValue
    if ($Value -isnot [string]) { throw 'invalid systemData ownership timestamp' }
    if ($Value -cmatch '(?:Z|[+-][0-9]{2}:[0-9]{2})\z') {
        $parsed = [DateTimeOffset]::TryParse($Value, [Globalization.CultureInfo]::InvariantCulture,
            [Globalization.DateTimeStyles]::None, [ref]$time)
    } else {
        [string[]]$formats = @("yyyy'-'MM'-'dd'T'HH':'mm':'ss") + @(1..7 | ForEach-Object { "yyyy'-'MM'-'dd'T'HH':'mm':'ss'.'" + ('f' * $_) })
        $parsed = [DateTimeOffset]::TryParseExact($Value, $formats, [Globalization.CultureInfo]::InvariantCulture,
            [Globalization.DateTimeStyles]::AssumeUniversal, [ref]$time)
    }
    if (-not $parsed) { throw 'invalid systemData ownership timestamp' }
    return $time.ToUniversalTime().ToString('o')
}

function New-VLiteS8AcceptedCallback($Intent, [scriptblock]$Persist, [switch]$Delete) {
    return {
        param($Url, $Kind)
        $next = ConvertFrom-VLiteS8Json ($Intent | ConvertTo-Json -Depth 50)
        if ($Delete) { $next.deleteOperationUrl = $Url; $next.deleteOperationKind = $Kind; $next.deleteAccepted = $true }
        else { $next.operationUrl = $Url; $next.operationKind = $Kind }
        $null = & $Persist $next
        foreach ($key in @($next.Keys)) { $Intent[$key] = $next[$key] }
    }.GetNewClosure()
}

function New-VLiteS8JobTerminalCallback($Plan, $Intent, [scriptblock]$Persist, $Injection) {
    return {
        param($Outcome, $Body)
        if ($Outcome -cnotin @('Succeeded', 'Failed')) { throw 'job create has no known terminal outcome' }
        if ($Body) {
            if ($Body -cmatch '\A\s*[\{\[]') { Assert-VLiteS8JobEvidenceSafe (ConvertFrom-VLiteS8Json $Body) }
            if ($null -ne $Injection) {
                $clientId = @($Injection.ledger | Where-Object { $_.resourceId -ceq (Get-VLiteS8RunIds $Plan.runId).identities.drv })[0].clientId
                $values = Get-VLiteS8SecretValues $Plan 'drv' $Injection.material $clientId
                foreach ($value in $values.Values) {
                    if ($Body.Contains($value) -or $Body.Contains((ConvertTo-VLiteS8JsonString $value).Trim('"'))) {
                        throw 'job create evidence carries a secret value'
                    }
                }
            }
        }
        $evidence = ConvertFrom-VLiteS8Json (ConvertTo-VLiteS8Canonical $Intent.jobCreate)
        $evidence.outcome = $Outcome; $evidence.operationBody = $Body
        $evidence.operationSha256 = Get-VLiteS8Sha256 ([Text.Encoding]::UTF8.GetBytes([string]$Body))
        Update-VLiteS8LedgerOperation $Intent @{ jobCreate = $evidence; operationUrl = $null; operationKind = $null } $Persist
    }.GetNewClosure()
}

# Slice D2: one fixed operation ID per planned create, unique within the run.
function Get-VLiteS8OperationId($Entry) {
    switch -CaseSensitive ($Entry.type) {
        'Microsoft.ContainerRegistry/registries' { return 'create-registry' }
        'Microsoft.ManagedIdentity/userAssignedIdentities' { return "create-id-$($Entry.role)" }
        'Microsoft.Storage/storageAccounts' { return 'create-account' }
        'Microsoft.Storage/storageAccounts/blobServices/containers' { return 'create-' + $Entry.name.Substring($Entry.name.LastIndexOf('/') + 1) }
        'Microsoft.Authorization/roleAssignments' { return "grant-$($Entry.name)" }
        'Microsoft.App/containerApps' { return "create-app-$($Entry.role)" }
        'Microsoft.App/jobs' {
            if ($null -ne $Entry.step) { return "create-job-drv-$($Entry.step)" }
            if ($null -ne $Entry.requestStep) { return "create-job-drv-$($Entry.requestStep)-$($Entry.n)" }
            return 'create-job-drv'
        }
    }
    throw "no create operation for $($Entry.type)"
}

function Get-VLiteS8DesiredBody($Plan, $Entry, $PrincipalId) {
    # The exact ARM body of a slice-D2 create, without its readback markers. The ledger records
    # its hash, and the create gate derives it again before the PUT.
    $isGrant = $Entry.type -ceq 'Microsoft.Authorization/roleAssignments'
    if ($isGrant -and ($PrincipalId -isnot [string] -or $PrincipalId -cnotmatch $script:VLiteS8GuidPattern)) {
        throw 'grant body needs the assignee principal bound from its confirmed identity or the plan''s runActor'
    }
    # Decision 36 item 6: the run actor's grant binds the plan's runActor and nobody else.
    if ($isGrant -and $Entry.assigneeRole -ceq 'run' -and $PrincipalId -cne $Plan.runActor.objectId) {
        throw 'the run actor''s grant binds the plan''s runActor alone'
    }
    if (-not $isGrant -and $null -ne $PrincipalId) { throw 'only a grant body binds a principal' }
    $tags = [ordered]@{ vliteMeasurement = $Plan.runId; vliteMeasurementOwner = 'ha-harness'; vliteMeasurementExpires = $Plan.expires }
    switch -CaseSensitive ($Entry.type) {
        'Microsoft.ContainerRegistry/registries' {
            # Phase 1 only (phase 2 imports it): the measured registry (measure-gateway.ps1:359-360),
            # Basic with no admin user; every pull uses a role's own AcrPull identity.
            if ($Plan.phase -cne 'image') { throw 'the registry is imported from phase 1; phase 2 never creates it' }
            return [ordered]@{ location = $Plan.location; sku = [ordered]@{ name = 'Basic' }; tags = $tags
                properties = [ordered]@{ adminUserEnabled = $false } }
        }
        'Microsoft.ManagedIdentity/userAssignedIdentities' { return [ordered]@{ location = $Plan.location; tags = $tags } }
        'Microsoft.Storage/storageAccounts' {
            # The measured account (measure-gateway.ps1:382-385), zone-redundant (protocol section 4).
            # Decision 35(c)5 and 35(h): the creating PUT also turns off local users, SFTP and the
            # hierarchical namespace (storage API 2023-05-01).
            return [ordered]@{ location = $Plan.location; kind = 'StorageV2'; sku = [ordered]@{ name = 'Standard_ZRS' }; tags = $tags
                properties = [ordered]@{ supportsHttpsTrafficOnly = $true; minimumTlsVersion = 'TLS1_2'
                    allowBlobPublicAccess = $false; allowSharedKeyAccess = $false
                    isLocalUserEnabled = $false; isSftpEnabled = $false; isHnsEnabled = $false } }
        }
        'Microsoft.Storage/storageAccounts/blobServices/containers' { return [ordered]@{ properties = [ordered]@{ publicAccess = 'None' } } }
        'Microsoft.Authorization/roleAssignments' {
            # principalType skips the directory lookup that a just-created identity may not pass yet;
            # the run actor's is the type its runActor names (decision 36 item 6).
            $principalType = if ($Entry.assigneeRole -ceq 'run') { $Plan.runActor.principalType } else { 'ServicePrincipal' }
            return [ordered]@{ properties = [ordered]@{ roleDefinitionId = $Entry.roleDefinitionId; principalId = $PrincipalId
                principalType = $principalType } }
        }
    }
    throw "no slice-D2 body for $($Entry.type): apps and the job are slice D3"
}

function Get-VLiteS8AppHashedBody($Plan, $Entry, $StepValues) {
    # The redacted body the ledger hashes: the admitted body (secret names only) plus the harness
    # bindings, the run tags and the run ACR pulled with the role's own identity. A driver step
    # job's is drv's, with its own name and the step's command line with its admitted values; a
    # request step's job's is drv's with its own name and its step's fixed args (decision 41).
    if ($Entry.type -cnotin @('Microsoft.App/containerApps', 'Microsoft.App/jobs')) { throw 'not an app or the driver job' }
    $role = $Entry.role
    if ($role -ceq 'rd') { throw 'the reader app is absent by decision 32: readers on seeded tenants stay refused and uncreated (boundary CR-HA-R1)' }
    if ($role -ceq 'w1') { throw 'the second writer w1 is deferred by decision 35(h): the seeded bootstrap is the tenant''s only transfer, so w1 stays refused and uncreated (boundary CR-HA-R3)' }
    $hashed = ConvertFrom-VLiteS8Json (ConvertTo-VLiteS8Canonical $Plan.bodies[$role])
    $tags = @{}
    if ($hashed.Contains('tags')) { $tags = $hashed.tags }
    $tags.vliteMeasurement = $Plan.runId
    $tags.vliteMeasurementOwner = 'ha-harness'
    $tags.vliteMeasurementExpires = $Plan.expires
    $hashed.tags = $tags
    $hashed.properties.configuration.registries = @(@{ server = $Plan.image.loginServer; identity = (Get-VLiteS8RunIds $Plan.runId).identities[$role] })
    if ($null -ne $Entry.step) { Set-VLiteS8StepBody $Plan $Entry $hashed $StepValues }
    elseif ($null -ne $StepValues) { throw 'only a driver step job takes run-time values; a request step''s job takes none (decision 41)' }
    elseif ($null -ne $Entry.requestStep) { Set-VLiteS8RequestStepBody $Plan $Entry $hashed }
    return $hashed
}

function Get-VLiteS8AppBodies($Plan, $Entry, $Ledger, $Material, $StepValues) {
    # Slice D3: "hashed" is Get-VLiteS8AppHashedBody; "full" adds the secret values.
    $hashed = Get-VLiteS8AppHashedBody $Plan $Entry $StepValues
    $role = $Entry.role
    $identityId = (Get-VLiteS8RunIds $Plan.runId).identities[$role]
    $identity = @(@($Ledger) | Where-Object {
        $_.resourceId -ceq $identityId -and $_.result -ceq 'Confirmed' -and $_.cleanupState -ceq 'NotStarted'
    })
    if ($identity.Count -ne 1 -or [string]$identity[0].clientId -cnotmatch $script:VLiteS8GuidPattern) {
        throw "$role identity not ledger-confirmed with its client ID"
    }
    $full = ConvertFrom-VLiteS8Json (ConvertTo-VLiteS8Canonical $hashed)
    $values = Get-VLiteS8SecretValues $Plan $role $Material $identity[0].clientId
    foreach ($secret in @($full.properties.configuration.secrets)) { $secret.value = $values[$secret.name] }
    return @{ hashed = $hashed; full = $full }
}

function Get-VLiteS8BodySha256($Body) {
    return (Get-VLiteS8Sha256 ([Text.Encoding]::UTF8.GetBytes((ConvertTo-VLiteS8Canonical $Body))))
}

function Add-VLiteS8BodyMarkers([string]$Type, $Body, [string]$OperationId, [string]$PlanSha256, [string]$BodySha256) {
    # The readback markers Get-VLiteS8ArmMarkers reads: the grant description, container metadata,
    # or three tags beside the run tags.
    $marked = ConvertFrom-VLiteS8Json (ConvertTo-VLiteS8Canonical $Body)
    if ($Type -ceq 'Microsoft.Authorization/roleAssignments') {
        $marked.properties.description = "vlite-s8 operation=$OperationId plan=$PlanSha256 body=$BodySha256"
    } elseif ($Type -ceq 'Microsoft.Storage/storageAccounts/blobServices/containers') {
        $marked.properties.metadata = @{ vliteMeasurementOperation = $OperationId; vliteMeasurementPlan = $PlanSha256
            vliteMeasurementBody = $BodySha256 }
    } else {
        $marked.tags.vliteMeasurementOperation = $OperationId
        $marked.tags.vliteMeasurementPlan = $PlanSha256
        $marked.tags.vliteMeasurementBody = $BodySha256
    }
    return $marked
}

function Import-VLiteS8Registry($Plan, [Collections.Generic.List[object]]$Ledger, [scriptblock]$Transport,
    [scriptblock]$Persist = { param($entry) throw 'durable ledger persist callback required' }) {
    # Phase 2 owns the phase-1 ACR only by its receipt identity: markers, tags and a Succeeded state.
    $id = $Plan.image.registryId
    $entry = Get-VLiteS8OwnedEntry $Plan $id
    $import = $Plan.imports[$id]
    if ($import -isnot [Collections.IDictionary] -or
        @($Ledger | Where-Object { $_.resourceId -ieq $id -or $_.operationId -ceq $import.operationId }).Count) {
        throw 'registry import missing from the plan or already ledgered'
    }
    $readback = Invoke-VLiteS8Transport Transport $Transport @{ action = 'GetExact'; id = $id }
    if ($readback.id -cne $id -or $readback.status -cne 'Present' -or $readback.settled -isnot [bool] -or -not $readback.settled -or
        $readback.provisioningState -cne 'Succeeded' -or $readback.operationId -cne $import.operationId -or
        $readback.planSha256 -cne $import.planSha256 -or $readback.bodySha256 -cne $import.bodySha256) {
        throw 'the registry is not the phase-1 receipt registry (state or identity markers differ)'
    }
    foreach ($key in @($import.tagsExpected.Keys)) {
        if ($readback.tags[$key] -cne $import.tagsExpected[$key]) { throw 'the registry tags are not the phase-1 receipt tags' }
    }
    $record = @{ runId = $Plan.runId; planSha256 = $Plan.planSha256; sequence = $Ledger.Count + 1
        operationId = $import.operationId; resourceId = $id; resourceType = $entry.type; parentId = $entry.parentId
        exactName = $entry.name; baseline = $false; tagsExpected = $import.tagsExpected
        principalId = $null; clientId = $null; roleDefinitionId = $null; scope = $null; conditionSha256 = $null
        requestMethod = 'IMPORT'; apiVersion = $null; requestId = $null
        startedAtUtc = [DateTimeOffset]::UtcNow.ToString('o'); endedAtUtc = $null
        # For an import, the hash of the present observation that admitted it.
        expectedAbsentObservationHash = (Get-VLiteS8Sha256 ([Text.Encoding]::UTF8.GetBytes((ConvertTo-VLiteS8Canonical $readback))))
        desiredBodySha256 = $import.bodySha256; result = 'Planned'; etag = $null; responseStatus = $null
        evidencePaths = @(); cleanupState = 'NotStarted'; cleanupReceiptHash = $null
        createdAt = $null; ownershipProof = $null; operationUrl = $null; deleteOperationUrl = $null
        deleteAccepted = $false; exclusiveResourceGroup = ($Plan.exclusiveResourceGroup -eq $true)
        operationKind = $null; deleteOperationKind = $null
        stepValues = $null; executionName = $null; executionStatus = $null }
    $null = & $Persist $record
    $Ledger.Add($record)
    $null = Resolve-VLiteS8Operation $Plan $record $Transport $Persist
    if ($record.result -cne 'Confirmed') { throw 'registry import not confirmed' }
    return $record
}

function Invoke-VLiteS8Create($Plan, [Collections.Generic.List[object]]$Ledger, $Entry, [scriptblock]$Transport,
    [scriptblock]$Persist = { param($entry) throw 'durable ledger persist callback required' }, $Injection, $StepValues,
    $ExpectedProjection) {
    # A driver step job (item 5) passes its admitted run-time values, and the projection its
    # readback must equal.
    $principal = $null
    if ($Entry.type -ceq 'Microsoft.Authorization/roleAssignments' -and $Entry.assigneeRole -ceq 'run') {
        # Decision 36 item 6: the run actor is no run identity; its grant binds the plan's runActor,
        # whom phase 2 checked against the token before any write.
        $principal = $Plan.runActor.objectId
    } elseif ($Entry.type -ceq 'Microsoft.Authorization/roleAssignments') {
        $identity = @($Ledger | Where-Object {
            $_.resourceId -ceq $Entry.assigneeId -and $_.result -ceq 'Confirmed' -and $_.cleanupState -ceq 'NotStarted'
        })
        if ($identity.Count -ne 1 -or [string]$identity[0].principalId -cnotmatch $script:VLiteS8GuidPattern) {
            throw 'grant assignee identity not ledger-confirmed with its principal'
        }
        $principal = $identity[0].principalId
    }
    if ($Entry.type -cin @('Microsoft.App/containerApps', 'Microsoft.App/jobs')) {
        if ($null -eq $Injection) { throw 'app and job creation needs the per-run secret injection (slice D3)' }
        $body = (Get-VLiteS8AppBodies $Plan $Entry $Injection.ledger $Injection.material $StepValues).hashed
    } else {
        $body = Get-VLiteS8DesiredBody $Plan $Entry $principal
    }
    if (@($Ledger | Where-Object { $_.resourceId -ceq $Entry.id }).Count) { throw 'create never resumes or replays an existing operation' }
    $job = $Entry.type -ceq 'Microsoft.App/jobs'
    if ($job -and $null -eq $ExpectedProjection) { $ExpectedProjection = Get-VLiteS8JobProjection $body }
    for ($attempt = 0; $attempt -le 2; $attempt++) {
        $operation = Get-VLiteS8OperationId $Entry
        if ($attempt -gt 0) { $operation += "-retry$attempt" }
        $intent = Add-VLiteS8LedgerIntent $Plan $Ledger $Entry.id $operation (Get-VLiteS8BodySha256 $body) `
            $Transport $Persist -PrincipalId $principal -StepValues $StepValues
        $dispatched = ConvertFrom-VLiteS8Json ($intent | ConvertTo-Json -Depth 50)
        $dispatched.result = 'Dispatched'
        $dispatched.apiVersion = $script:VLiteS8ArmApi[$Entry.type]
        # Flushed before the request: a crash after it leaves Dispatched, which is never replayed.
        $null = & $Persist $dispatched
        foreach ($key in @($dispatched.Keys)) { $intent[$key] = $dispatched[$key] }
        $terminal = if ($job) { New-VLiteS8JobTerminalCallback $Plan $intent $Persist $Injection } else { $null }
        try {
            $created = Invoke-VLiteS8Transport Transport $Transport @{ action = 'CreateExact'; id = $Entry.id
                onAccepted = (New-VLiteS8AcceptedCallback $intent $Persist); onTerminal = $terminal } $Plan $intent $Injection
            if ($job) {
                Assert-VLiteS8JobEvidenceSafe $created.document
                $evidence = ConvertFrom-VLiteS8Json (ConvertTo-VLiteS8Canonical $intent.jobCreate)
                $evidence.readbackBody = $created.rawBody
                $evidence.readbackSha256 = Get-VLiteS8Sha256 ([Text.Encoding]::UTF8.GetBytes($created.rawBody))
                $evidence.provisioningState = $created.provisioningState
                Update-VLiteS8LedgerOperation $intent @{ jobCreate = $evidence } $Persist
            }
            $observed = $null
            if ($job) { $null = Resolve-VLiteS8Operation $Plan $intent $Transport $Persist -ObservedReadback ([ref]$observed) }
            else { $null = Resolve-VLiteS8Operation $Plan $intent $Transport $Persist }
        } catch {
            if ($intent.result -cne 'Unknown') {
                $unknown = ConvertFrom-VLiteS8Json ($intent | ConvertTo-Json -Depth 50)
                $unknown.result = 'Unknown'
                if ($_.Exception.Message -match 'HTTP (409|412)|foreign|systemData') { $unknown.ownershipProof = 'foreign' }
                $unknown.endedAtUtc = [DateTimeOffset]::UtcNow.ToString('o')
                $null = & $Persist $unknown
                foreach ($key in @($unknown.Keys)) { $intent[$key] = $unknown[$key] }
            }
            throw "create of $($Entry.id) is Unknown; no retry: $($_.Exception.Message)"
        }
        if ($intent.result -cne 'Confirmed') { throw "create of $($Entry.id) is $($intent.result); no retry" }
        if ($job) {
            if ($intent.jobCreate.outcome -ceq 'Failed') {
                if ($attempt -eq 2) { throw 'job create Failed after three attempts; the run stops and normal cleanup deletes it by exact ID' }
                if ([string]::IsNullOrEmpty([string]$intent.etag)) { throw 'job retry requires the failed job ETag; no re-create' }
                Remove-VLiteS8LedgeredResource $Plan $intent $Transport $Persist
                continue
            }
            if ($intent.jobCreate.outcome -cne 'Succeeded' -or $created.provisioningState -cne 'Succeeded' -or $observed.provisioningState -cne 'Succeeded') {
                throw 'job create did not provision Succeeded; the run stops and cleanup deletes it by exact ID'
            }
            Assert-VLiteS8JobProjection $ExpectedProjection $created.document 'after its create'
            Assert-VLiteS8JobProjection $ExpectedProjection $observed.document 'after its create'
            $evidence = ConvertFrom-VLiteS8Json (ConvertTo-VLiteS8Canonical $intent.jobCreate)
            $evidence.matched = $true
            Update-VLiteS8LedgerOperation $intent @{ jobCreate = $evidence } $Persist
        }
        if (-not [string]::IsNullOrEmpty([string]$created.provisioningState) -and $created.provisioningState -cne 'Succeeded') {
            throw "$($Entry.id) provisioned $($created.provisioningState); the run stops and cleanup deletes it by exact ID"
        }
        return $intent
    }
}

function Invoke-VLiteS8Provision($Plan, [Collections.Generic.List[object]]$Ledger, [scriptblock]$Transport,
    [scriptblock]$Persist = { param($entry) throw 'durable ledger persist callback required' }) {
    # Slice D2: the registry import, then the identities, storage account, containers and grants
    # in plan order. Confirmed operations are skipped; anything else stops the run unreplayed.
    foreach ($intent in $Ledger) {
        if ($intent.resourceType -ceq 'Microsoft.App/jobs' -and $intent.result -ceq 'Absent' -and $intent.cleanupState -ceq 'Confirmed') { continue }
        if ($intent.result -cne 'Confirmed' -or $intent.cleanupState -cne 'NotStarted') {
            throw "provisioning never replays: $($intent.operationId) is $($intent.result)/$($intent.cleanupState); reconcile it first"
        }
    }
    if (@($Ledger | Where-Object { $_.resourceId -ceq $Plan.image.registryId }).Count -eq 0) {
        $null = Import-VLiteS8Registry $Plan $Ledger $Transport $Persist
    }
    $entries = @(@($Plan.resources | Where-Object {
        $_.type -cnotin @('Microsoft.ContainerRegistry/registries', 'Microsoft.App/containerApps', 'Microsoft.App/jobs')
    }) + @($Plan.grants))
    foreach ($entry in $entries) {
        if (@($Ledger | Where-Object { $_.resourceId -ceq $entry.id }).Count -eq 0) {
            $null = Invoke-VLiteS8Create $Plan $Ledger $entry $Transport $Persist
        }
    }
}

function Invoke-VLiteS8ProvisionApps($Plan, [Collections.Generic.List[object]]$Ledger, [string[]]$Roles, $Material,
    [scriptblock]$Transport, [scriptblock]$Persist = { param($entry) throw 'durable ledger persist callback required' }) {
    # Slice D3: the apps and the driver job, in the caller's order, once every slice-D2 resource
    # and grant is Confirmed. The keygen material lives only in this process, so app creation
    # never resumes in another one: clean up and rerun instead. Confirmed ones are skipped, so phase 2
    # creates drv's job alone first, then the rest once its probe yielded w0's capacity file (section 8).
    # Returns the injection evidence.
    if ($null -eq $Material -or $Material.runId -cne $Plan.runId -or $Material.used -isnot [Collections.Generic.List[string]]) {
        throw "app provisioning needs this run's in-memory keygen material"
    }
    $seen = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    foreach ($role in $Roles) {
        if ($role -ceq 'rd') { throw 'the reader app is absent by decision 32: readers on seeded tenants stay refused and uncreated (boundary CR-HA-R1)' }
        if ($role -ceq 'w1') { throw 'the second writer w1 is deferred by decision 35(h): the seeded bootstrap is the tenant''s only transfer, so w1 stays refused and uncreated (boundary CR-HA-R3)' }
        if ($role -cnotin @('w0', 'gw', 'drv') -or -not $seen.Add($role)) { throw 'app roles are w0, gw and drv, each at most once' }
    }
    foreach ($intent in $Ledger) {
        if ($intent.resourceType -ceq 'Microsoft.App/jobs' -and $intent.result -ceq 'Absent' -and $intent.cleanupState -ceq 'Confirmed') { continue }
        if ($intent.result -cne 'Confirmed' -or $intent.cleanupState -cne 'NotStarted') {
            throw "provisioning never replays: $($intent.operationId) is $($intent.result)/$($intent.cleanupState); reconcile it first"
        }
        if ($intent.resourceType -cin @('Microsoft.App/containerApps', 'Microsoft.App/jobs') -and
            -not $Material.used.Contains($intent.resourceId)) {
            throw "$($intent.resourceId) was created with another process's keygen material; app creation never resumes (clean up and rerun)"
        }
    }
    foreach ($entry in @(@($Plan.resources | Where-Object { $_.type -cnotin @('Microsoft.App/containerApps', 'Microsoft.App/jobs') }) +
        @($Plan.grants))) {
        if (@($Ledger | Where-Object { $_.resourceId -ceq $entry.id }).Count -ne 1) {
            throw 'apps wait for every slice-D2 resource and grant to be Confirmed'
        }
    }
    $ids = Get-VLiteS8RunIds $Plan.runId
    foreach ($role in $Roles) {
        $id = if ($role -ceq 'drv') { $ids.job } else { $ids.apps[$role] }
        $existing = @($Ledger | Where-Object { $_.resourceId -ceq $id } | Select-Object -Last 1)
        if ($existing.Count) {
            if ($existing[0].result -cne 'Confirmed' -or $existing[0].cleanupState -cne 'NotStarted') {
                throw 'app creation never resumes a deleted or interrupted job attempt; clean up and rerun'
            }
            continue
        }
        # Section 8 (F2d ruling 3): w0 is created only with the capacity file drv's probe yielded.
        if ([string]::Equals($role, 'w0', [StringComparison]::Ordinal)) { $null = Get-VLiteS8CapacityFileValue $Material }
        $Material.used.Add($id)
        $null = Invoke-VLiteS8Create $Plan $Ledger (Get-VLiteS8OwnedEntry $Plan $id) $Transport $Persist -Injection @{
            material = $Material; ledger = $Ledger }
    }
    return (Get-VLiteS8SecretEvidence $Plan $Material @($Roles))
}

function Get-VLiteS8CleanupRank([string]$ResourceId) {
    if ($ResourceId -match '/roleAssignments/') { return 0 }
    if ($ResourceId -match '/Microsoft.App/jobs/') { return 1 }
    if ($ResourceId -match '/Microsoft.App/containerApps/') { return 2 }
    if ($ResourceId -match '/userAssignedIdentities/') { return 3 }
    if ($ResourceId -match '/blobServices/default/containers/') { return 4 }
    if ($ResourceId -match '/registries/') { return 5 }
    return 6
}

function Get-VLiteS8CleanupDependents($Plan, [string]$ResourceId, [string]$ResourceType) {
    # What must be absent before this resource is deleted, in check order: its children and
    # grants, every grant unless it is one, and the apps and job when it is an identity, the
    # registry or the account. A grant under it appears twice and is read twice.
    $dependents = @(@($Plan.resources) + @($Plan.grants) | Where-Object {
        $_.id.StartsWith($ResourceId + '/', [StringComparison]::Ordinal)
    })
    if ($ResourceType -cne 'Microsoft.Authorization/roleAssignments') { $dependents += @($Plan.grants) }
    if ($ResourceType -cin @('Microsoft.ManagedIdentity/userAssignedIdentities',
        'Microsoft.ContainerRegistry/registries', 'Microsoft.Storage/storageAccounts')) {
        $dependents += @($Plan.resources | Where-Object { $_.type -cin @('Microsoft.App/jobs', 'Microsoft.App/containerApps') })
    }
    return ,$dependents
}

function Remove-VLiteS8Run($Plan, [Collections.Generic.List[object]]$Ledger, $Baseline, [scriptblock]$Transport,
    $Preconditions, [scriptblock]$Persist = { param($entry) throw 'durable ledger persist callback required' }) {
    if ($Preconditions -isnot [Collections.IDictionary] -or $Preconditions.planSha256 -cne $Plan.planSha256) {
        throw 'cleanup preconditions (export/process/handle/pin/operation evidence) required'
    }
    foreach ($field in 'evidenceExported', 'processesStopped', 'handlesClosed', 'pinsSettled', 'operationsSettled') {
        if ($Preconditions[$field] -isnot [bool] -or -not $Preconditions[$field]) { throw "cleanup precondition missing: $field" }
    }
    Assert-VLiteS8Hash $Preconditions.evidenceManifestSha256 'cleanup exported evidence manifest'
    foreach ($intent in $Ledger) {
        $null = Get-VLiteS8OwnedEntry $Plan $intent.resourceId
        if ($intent.result -cnotin @('Confirmed', 'Absent') -or $intent.runId -cne $Plan.runId -or
            $intent.planSha256 -cne $Plan.planSha256 -or $intent.baseline -ne $false -or $intent.ownershipProof -ceq 'foreign') {
            throw 'pending/Unknown/unresolved or foreign ledger; refusing cleanup'
        }
    }
    # Verify the original snapshot before any delete; foreign additions are untouched.
    $current = Invoke-VLiteS8Transport Transport $Transport @{ action = 'Inventory'; environmentId = $Plan.environmentId }
    if ($current.complete -isnot [bool] -or -not $current.complete) { throw 'incomplete cleanup inventory' }
    foreach ($field in 'resources', 'groups', 'assignments', 'routes', 'sharedReferences') {
        if ($current[$field] -isnot [array]) { throw "incomplete cleanup inventory: $field" }
    }
    Assert-VLiteS8BaselineUnchanged $Baseline $current
    foreach ($original in $Baseline.resources) {
        if (@($current.resources | Where-Object { $_.id -ceq $original.id -and $_.type -ceq $original.type -and $_.name -ceq $original.name }).Count -ne 1) {
            throw 'baseline original drift; refusing cleanup'
        }
        $shown = @($current.resources | Where-Object { $_.id -ceq $original.id })[0]
        if ($shown.tags -isnot [Collections.IDictionary] -or @($shown.tags.Keys | Where-Object { $_ -ieq 'vliteMeasurement' }).Count) {
            throw 'baseline original tag drift; refusing cleanup'
        }
    }
    if ((ConvertTo-VLiteS8Canonical $current.safety) -cne (ConvertTo-VLiteS8Canonical $Baseline.safety)) {
        throw 'baseline safety projection drift; refusing cleanup'
    }
    $managed = @($current.groups | Where-Object { $_.name -clike 'ME_*' })
    if ($managed.Count -ne 1 -or $managed[0].id -cne $Plan.managedGroupId -or
        $managed[0].name -cne @($Baseline.groups | Where-Object { $_.id -ceq $Plan.managedGroupId })[0].name) {
        throw 'managed group drift; refusing cleanup'
    }
    if ($current.routes.Count -ne 0 -or $current.sharedReferences.Count -ne 0) { throw 'cleanup routes/pins/shared references unsettled' }
    $groupIds = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
    foreach ($group in $current.groups) {
        if ($group.id -isnot [string] -or -not $groupIds.Add($group.id) -or $group.tags -isnot [Collections.IDictionary] -or
            @($group.tags.Keys | Where-Object { $_ -ieq 'vliteMeasurement' }).Count) {
            throw 'cleanup group inventory duplicate/malformed/tagged'
        }
    }
    if (-not $groupIds.Contains($script:VLiteS8Root)) { throw 'cleanup target group missing' }
    $ownedIds = @($Ledger | ForEach-Object { $_.resourceId })
    foreach ($resource in $current.resources) {
        if ($resource.id -cnotin @($Baseline.resources | ForEach-Object { $_.id }) -and $resource.id -cnotin $ownedIds) {
            throw 'foreign cleanup resource left untouched'
        }
    }
    $grantIds = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
    foreach ($grant in $current.assignments) {
        if ($grant.id -isnot [string] -or -not $grantIds.Add($grant.id) -or
            ($grant.id -cnotin @($Baseline.assignments | ForEach-Object { $_.id }) -and $grant.id -cnotin $ownedIds)) {
            throw 'foreign/malformed cleanup grant left untouched'
        }
    }
    # Grant, job, app, identity, container, registry, storage: dependents before parents. Within a
    # rank the ledger sequence decides, so the order is total on both editions (Sort-Object alone
    # is not stable, and pwsh and Windows PowerShell order equal keys differently).
    $ordered = @($Ledger | Sort-Object @{ Expression = { Get-VLiteS8CleanupRank $_.resourceId } }, @{ Expression = { [long]$_.sequence } })
    foreach ($intent in $ordered) {
        if ($intent.result -ceq 'Absent') { continue }
        # A parent cannot disappear while an unledgered/delayed child or grant
        # can still exist; an absent ledger entry is not an absence observation.
        $dependents = Get-VLiteS8CleanupDependents $Plan $intent.resourceId $intent.resourceType
        foreach ($dependent in $dependents) {
            $state = Invoke-VLiteS8Transport Transport $Transport @{ action = 'GetExact'; id = $dependent.id }
            if ($state.id -cne $dependent.id -or $state.status -cne 'Absent' -or $state.settled -isnot [bool] -or -not $state.settled) {
                throw 'cleanup dependent not confirmed absent; parent retained'
            }
        }
        Remove-VLiteS8LedgeredResource $Plan $intent $Transport $Persist
    }
}

function Remove-VLiteS8LedgeredResource($Plan, $Intent, [scriptblock]$Transport,
    [scriptblock]$Persist = { param($entry) throw 'durable ledger persist callback required' }) {
    # One exact-ID delete of a ledgered resource, shared by cleanup and a driver step job's own
    # delete (item 5). A delete an earlier run left Dispatched or Unknown is reconciled first (F4).
    # Otherwise its readback must resolve Confirmed, Dispatched is flushed before the conditional
    # DELETE (If-Match with the readback's ETag, F2), its acceptance is journaled before any poll
    # (F6), and the absence check records Absent/Confirmed with the receipt's hash. A failure
    # leaves cleanupState Unknown, and a 409 or 412 also marks the record foreign.
    # Remove-VLiteS8Run checks the dependents first; a driver step job has none.
    if ($Intent.cleanupState -cin @('Dispatched', 'Unknown')) {
        # Owner review S3: a saved delete operation that ended in a terminal failure does not
        # refuse here; the exact GET decides. Present and owned (Resolve below) re-dispatches the
        # conditional DELETE; absent after a failure is ambiguous and refuses.
        $observed = Invoke-VLiteS8Transport Transport $Transport @{ action = 'GetExact'; id = $Intent.resourceId
            operationUrl = $Intent.deleteOperationUrl; operationKind = $Intent.deleteOperationKind; reconcile = $true }
        if ($observed.id -cne $Intent.resourceId) { throw 'foreign cleanup reconciliation identity' }
        $failed = $observed.operationOutcome -ceq 'Failed'
        if ($observed.status -ceq 'Absent') {
            if ($failed) { throw 'ARM delete operation Failed and the resource is absent: ambiguous; refusing' }
            if ($Intent.deleteAccepted -ne $true -or $observed.settled -ne $true) {
                throw 'delete acceptance not durably recorded; bare 404 cannot settle an unknown operation'
            }
            Confirm-VLiteS8Deletion $Intent $observed $Persist
            return
        }
        # Validate the same incarnation before allowing a replay; do not adopt replacements.
        $null = Resolve-VLiteS8Operation $Plan $Intent $Transport $Persist -ForDeleteReconciliation
        if ($Intent.resourceType -ceq 'Microsoft.App/jobs' -and $Intent.jobCreate.outcome -ceq 'Failed') {
            throw 'interrupted failed-job deletion is still present; no delete replay or re-create; reconcile by hand'
        }
    } else { $null = Resolve-VLiteS8Operation $Plan $Intent $Transport $Persist }
    if ($Intent.result -cne 'Confirmed') { throw 'unresolved cleanup identity' }
    $next = ConvertFrom-VLiteS8Json ($Intent | ConvertTo-Json -Depth 50)
    $next.cleanupState = 'Dispatched'
    $next.deleteAccepted = $false; $next.deleteOperationUrl = $null; $next.deleteOperationKind = $null
    $null = & $Persist $next
    foreach ($key in @($next.Keys)) { $Intent[$key] = $next[$key] }
    try {
        $deleted = Invoke-VLiteS8Transport Transport $Transport @{ action = 'DeleteExact'; id = $Intent.resourceId
            etag = $Intent.etag; onAccepted = (New-VLiteS8AcceptedCallback $Intent $Persist -Delete) } $Plan $Intent
        if ($deleted.id -cne $Intent.resourceId -or $deleted.status -cne 'Absent' -or
            $deleted.settled -isnot [bool] -or -not $deleted.settled) {
            throw 'failed/pending or foreign cleanup receipt'
        }
        $check = Invoke-VLiteS8Transport Transport $Transport @{ action = 'GetExact'; id = $Intent.resourceId }
        if ($check.id -cne $Intent.resourceId -or $check.status -cne 'Absent' -or
            $check.settled -isnot [bool] -or -not $check.settled) {
            throw 'cleanup absence not confirmed'
        }
        Confirm-VLiteS8Deletion $Intent $check $Persist
    } catch {
        $Intent.cleanupState = 'Unknown'
        if ($_.Exception.Message -match 'HTTP (409|412)') { $Intent.ownershipProof = 'foreign' }
        $null = & $Persist $Intent
        throw
    }
}

function Confirm-VLiteS8Deletion($Intent, $Check, [scriptblock]$Persist) {
    $next = ConvertFrom-VLiteS8Json ($Intent | ConvertTo-Json -Depth 50)
    $next.result = 'Absent'; $next.cleanupState = 'Confirmed'
    $next.cleanupReceiptHash = Get-VLiteS8Sha256 ([Text.Encoding]::UTF8.GetBytes((ConvertTo-VLiteS8Canonical $Check)))
    $null = & $Persist $next
    foreach ($key in @($next.Keys)) { $Intent[$key] = $next[$key] }
}

function Assert-VLiteS8BaselineUnchanged($Baseline, $Current) {
    foreach ($field in @('resources', 'groups')) {
        foreach ($original in $Baseline[$field]) {
            $shown = @($Current[$field] | Where-Object { $_.id -ceq $original.id })
            if ($shown.Count -ne 1 -or (ConvertTo-VLiteS8Canonical $shown[0]) -cne (ConvertTo-VLiteS8Canonical $original)) {
                throw 'baseline original/group projection changed (including ordinary tags); refusing drift'
            }
        }
    }
    if ((ConvertTo-VLiteS8Canonical $Current.safety) -cne (ConvertTo-VLiteS8Canonical $Baseline.safety)) {
        throw 'baseline safety/config projection changed'
    }
}

function Test-VLiteS8Postflight($Plan, $Baseline, [Collections.Generic.List[object]]$Ledger, [scriptblock]$Transport) {
    foreach ($intent in $Ledger) {
        $null = Get-VLiteS8OwnedEntry $Plan $intent.resourceId
        if ($intent.result -cne 'Absent' -or $intent.cleanupState -cne 'Confirmed' -or
            $intent.runId -cne $Plan.runId -or $intent.planSha256 -cne $Plan.planSha256) {
            throw 'cleanup ledger not confirmed absent/bound to plan'
        }
        $check = Invoke-VLiteS8Transport Transport $Transport @{ action = 'GetExact'; id = $intent.resourceId }
        if ($check.id -cne $intent.resourceId -or $check.status -cne 'Absent' -or $check.settled -ne $true) {
            throw 'cleanup postflight resource not absent'
        }
    }
    # Every planned resource and grant, ledgered or not, even with an empty ledger.
    foreach ($entry in @($Plan.resources) + @($Plan.grants)) {
        $check = Invoke-VLiteS8Transport Transport $Transport @{ action = 'GetExact'; id = $entry.id }
        if ($check.id -cne $entry.id -or $check.status -cne 'Absent' -or $check.settled -isnot [bool] -or -not $check.settled) {
            throw 'planned/unledgered resource or assignment not absent'
        }
    }
    # The run identities' principals, wherever they are assigned. Not the plan's runActor (decision
    # 36 item 6): the authenticated deployer holds pre-existing, inherited assignments the run never
    # made. Its run grant was read exact-absent above with every planned grant, and the baseline's
    # zero role assignments at or under the group covers anything else under the group.
    $principals = @($Ledger | Where-Object { $null -ne $_.principalId -and $_.principalId -cne $Plan.runActor.objectId } |
        ForEach-Object { $_.principalId } | Select-Object -Unique)
    $surviving = [Collections.Generic.List[string]]::new()
    foreach ($principal in $principals) {
        $null = Get-VLiteS8PrincipalAssignmentsPath $principal
        $assignments = Invoke-VLiteS8Transport Transport $Transport @{ action = 'PrincipalAssignments'; principalId = $principal }
        foreach ($assignment in @($assignments)) {
            if ($assignment.properties.principalId -cne $principal -or $assignment.id -isnot [string]) {
                throw 'malformed run-principal assignment discovery'
            }
            $surviving.Add($assignment.id)
        }
    }
    if ($surviving.Count) { throw "surviving run-principal role assignments (never automatically deleted outside RG): $($surviving -join ', ')" }
    $after = Read-VLiteS8Baseline $Plan $Transport
    Assert-VLiteS8BaselineUnchanged $Baseline $after
    if ((ConvertTo-VLiteS8Canonical $after.safety) -cne (ConvertTo-VLiteS8Canonical $Baseline.safety)) {
        throw 'original safety/config projection changed'
    }
    # Decision 20(e): 7 resources / 0 tagged / 1 ME_ group / 0 role assignments at or under the group.
    $tagged = @(@($after.resources) + @($after.groups) | Where-Object {
        @($_.tags.Keys | Where-Object { $_ -ieq 'vliteMeasurement' }).Count -gt 0 }).Count
    return [ordered]@{ resources = @($after.resources).Count; tagged = $tagged
        managedGroups = @($after.groups | Where-Object { $_.name -clike 'ME_*' }).Count
        roleAssignments = @($after.assignments).Count }
}

function New-VLiteS8ReadOnlyTransport([scriptblock]$Transport, [hashtable]$Counter) {
    return {
        param([Collections.IDictionary]$Request)
        if ($Request.action -cnotin @('Inventory', 'GetExact', 'PrincipalAssignments')) { throw 'postflight is read-only (Inventory, GetExact and PrincipalAssignments only)' }
        $Counter.calls++
        & $Transport $Request
    }.GetNewClosure()
}

function New-VLiteS8LiveTransport([string]$RunId, $RunActor, [string]$GoMode, [string]$CandidateSha, [switch]$ReadDelete) {
    # The live ARM transport over the run's exact IDs, with an Azure CLI token for the S8 subscription. The CLI builds it
    # for Rehearsal and Run, whose senders check the go (-GoMode with the candidate), and for Postflight and Cleanup,
    # which need no go: their sender only reads and deletes (-ReadDelete; pre-go lane 1, F1). Only Run's transport names
    # the run's own w0 and gw as its fault apps (-RunFaultIds, batch 73), so no other takes a revision action.
    $resources = Get-VLiteS8PlanResources $RunId
    $grants = Get-VLiteS8PlanGrants $RunId $RunActor
    $owned = @(foreach ($entry in @($resources) + @($grants)) { $entry.id })
    $sender = New-VLiteS8ArmSender -GoMode $GoMode -CandidateSha $CandidateSha -ReadDelete:$ReadDelete
    $faults = [string[]]@()
    if ([string]::Equals($GoMode, 'Run', [StringComparison]::Ordinal) -and -not $ReadDelete) {
        $ids = Get-VLiteS8RunIds $RunId
        $faults = [string[]]@($ids.apps['w0'], $ids.apps['gw'])
    }
    return (New-VLiteS8ArmTransport -Send $sender -OwnedIds $owned -RunTokens @($RunId) -RunFaultIds $faults)
}

function New-VLiteS8ImageLiveTransport($Plan, [string]$GoMode, [switch]$ReadDelete) {
    # Phase 1's live ARM transport: its plan owns exactly the run ACR and names no run actor. Image builds it for the go
    # at the plan's candidate; Postflight and Cleanup only read and delete.
    $owned = [string[]]@(foreach ($entry in @($Plan.resources)) { $entry.id })
    $sender = New-VLiteS8ArmSender -GoMode $GoMode -CandidateSha ([string]$Plan.image.candidateSha) -ReadDelete:$ReadDelete
    return (New-VLiteS8ArmTransport -Send $sender -OwnedIds $owned -RunTokens @($Plan.runId))
}

# Rehearsal ruling 1: Image runs only under the go commit for Image at the candidate commit (s8-go.ps1).
$script:VLiteS8ImageGo = { param([string]$Head, $Now) Test-VLiteS8Go -Repository $script:VLiteS8Repo -Head $Head -Mode 'Image' -Now $Now }
# Pre-go lane 1, F4 (ruling 11): phase 1 writes only into the run's private folder.
$script:VLiteS8ImageFolderRefusal = 's8_image_refused: the manifest''s directory is not the run''s private folder (owner-only, outside every checkout and named by the run ID, ruling 11)'
$script:VLiteS8ImageOutputRefusal = 's8_image_refused: the {0} is not a file directly in the run''s private folder (ruling 11)'

function Invoke-VLiteS8ImageMode {
    # -Mode Image (rehearsal rulings 1 and 6): phase 1 with -AttestExclusiveResourceGroup, then the rehearsal's wiring, the
    # inputs' validation and the go, all before any Azure call. azureCalls counts the ARM transport's requests; the image
    # build's az commands run through phase 1's runner. PhaseOptions passes Repository, BuildRoot, Runner and Remove to
    # phase 1, and RehearsalSeams stands in for the rehearsal's parts, for the suites. InputRoot is the manifest's
    # directory, which must be the run's private folder, holding every path phase 1 writes (pre-go lane 1, F4).
    param($Inputs, [string]$InputRoot, [Collections.IDictionary]$LocalState, [scriptblock]$Transport, [string]$LedgerPath,
        [string]$BaselinePath, [string]$ReceiptPath, [string]$HelpPath, [switch]$AttestExclusiveResourceGroup,
        [scriptblock]$Go = $script:VLiteS8ImageGo, [scriptblock]$Clock = { [DateTime]::UtcNow }, [Collections.IDictionary]$PhaseOptions = @{},
        [Collections.IDictionary]$RehearsalSeams = @{})
    $counter = @{ calls = 0 }
    $result = @{ status = 'S8_REFUSED'; qualification = 'INCOMPLETE'; azureCalls = 0; reasons = @()
        exclusiveResourceGroup = [bool]$AttestExclusiveResourceGroup }
    try {
        if (-not $AttestExclusiveResourceGroup) { throw 'exclusive resource group write-use attestation required' }
        # Phase 1 runs only when the rehearsal after it can: the rehearsal's own seam and wiring checks, so phase 1 never
        # creates the run ACR that only a wired rehearsal or cleanup would then settle.
        $null = Get-VLiteS8RehearsalSeams $RehearsalSeams
        Assert-VLiteS8RehearsalWired $RehearsalSeams $script:VLiteS8RehearsalNeeds
        $validation = Test-VLiteS8ImageInputs $Inputs $LocalState
        if (-not $validation.Valid) { throw ($validation.Reasons -join '; ') }
        $result.go = & $Go ([string]$Inputs.candidateSha) (& $Clock)
        # Pre-go lane 1, F4: the run's private folder, admitted as the rehearsal admits its own (Assert-VLiteS8RunFolder,
        # s8-rehearsal.ps1), and each path phase 1 writes a file directly in it: still before any build, file or Azure call.
        $folder = Assert-VLiteS8RunFolder $InputRoot ([string]$Inputs.runId) $script:VLiteS8ImageFolderRefusal
        $LedgerPath = Assert-VLiteS8RunFile $folder $LedgerPath ($script:VLiteS8ImageOutputRefusal -f 'ledger')
        $BaselinePath = Assert-VLiteS8RunFile $folder $BaselinePath ($script:VLiteS8ImageOutputRefusal -f 'baseline')
        $ReceiptPath = Assert-VLiteS8RunFile $folder $ReceiptPath ($script:VLiteS8ImageOutputRefusal -f 'receipt')
        $HelpPath = Assert-VLiteS8RunFile $folder $HelpPath ($script:VLiteS8ImageOutputRefusal -f 'help')
        $inner = $Transport
        $counted = { param([Collections.IDictionary]$Request) $counter.calls++; & $inner $Request }.GetNewClosure()
        $phase = Invoke-VLiteS8ImagePhase -Inputs $Inputs -LocalState $LocalState -Transport $counted -LedgerPath $LedgerPath `
            -BaselinePath $BaselinePath -ReceiptPath $ReceiptPath -HelpPath $HelpPath -AttestExclusiveResourceGroup @PhaseOptions
        $result.image = [ordered]@{ receipt = $phase.receipt; receiptSha256 = $phase.receiptSha256; baselineSha256 = $phase.baselineSha256
            helpSha256 = $phase.helpSha256; helpRunId = $phase.helpRunId; reference = $phase.reference }
        $result.status = 'S8_IMAGE_BUILT'
    } catch { $result.reasons = @($_.Exception.Message) }
    $result.azureCalls = $counter.calls
    return $result
}

function Invoke-VLiteS8PostflightMode($Inputs, [string]$InputRoot, [scriptblock]$Transport, [string]$LedgerPath,
    [string]$BaselinePath) {
    # Read-only. It runs after the input window, so it re-derives the plan without the
    # freshness and checkout checks, and binds the ledger and baseline to that plan.
    $counter = @{ calls = 0 }
    $result = @{ status = 'S8_REFUSED'; qualification = 'INCOMPLETE'; azureCalls = 0; reasons = @() }
    try {
        $plan = New-VLiteS8Plan $Inputs $InputRoot
        $ledger = Read-VLiteS8Ledger $LedgerPath $plan
        $baseline = Read-VLiteS8BaselineFile $BaselinePath $plan
        $result.postflight = Test-VLiteS8Postflight $plan $baseline $ledger (New-VLiteS8ReadOnlyTransport $Transport $counter)
        $result.status = 'S8_POSTFLIGHT_CLEAN'
    } catch { $result.reasons = @($_.Exception.Message) }
    $result.azureCalls = $counter.calls
    return $result
}

function Invoke-VLiteS8ToolMode($Inputs, [string]$InputRoot, [scriptblock]$Runner, [string]$BuildRoot, [scriptblock]$ConfigProbe) {
    # Offline (no Azure call). It needs only runId and candidateSha: the manifest is completed
    # with the tools block it prints (D3 ruling 1).
    $result = @{ status = 'S8_REFUSED'; qualification = 'INCOMPLETE'; azureCalls = 0; reasons = @() }
    try {
        if ($Inputs -isnot [Collections.IDictionary]) { throw 's8-inputs must be a JSON object' }
        $parameters = @{ RunId = [string]$Inputs.runId; CandidateSha = [string]$Inputs.candidateSha; OutputRoot = $InputRoot; Runner = $Runner }
        if ($BuildRoot) { $parameters.BuildRoot = $BuildRoot }
        if ($ConfigProbe) { $parameters.ConfigProbe = $ConfigProbe }
        $result.tools = Invoke-VLiteS8ToolBuild @parameters
        $result.status = 'S8_TOOL_BUILT'
    } catch { $result.reasons = @($_.Exception.Message) }
    return $result
}

function Invoke-VLiteS8ImagePlanMode($Inputs, [Collections.IDictionary]$LocalState) {
    # Phase 1's plan and exact command list, offline (no Azure call). Image refuses until the go.
    $result = @{ status = 'S8_REFUSED'; qualification = 'INCOMPLETE'; azureCalls = 0; reasons = @() }
    try {
        $validation = Test-VLiteS8ImageInputs $Inputs $LocalState
        if (-not $validation.Valid) { throw ($validation.Reasons -join '; ') }
        $plan = New-VLiteS8ImagePlan $Inputs
        $commands = Get-VLiteS8ImageCommands $plan
        Assert-VLiteS8CommandScope $plan $commands
        $result.plan = $plan
        $result.commands = $commands
        $result.status = 'S8_PLAN'
    } catch { $result.reasons = @($_.Exception.Message) }
    return $result
}

# Batch 74 (the coordinator's rulings Q2 and Q3; dd009-s8-run-composition.md section 2.3): -Mode Capture, before Run.
$script:VLiteS8CaptureInputFields = @('schema', 'version', 'runId', 'candidateSha', 'ciEvidence')
# Q3: only a go-approved commit's CI run is captured: the go for Run at the candidate.
$script:VLiteS8CaptureGo = { param([string]$Head, $Now) Test-VLiteS8Go -Repository $script:VLiteS8Repo -Head $Head -Mode 'Run' -Now $Now }
# W1b at the candidate, from git and never the working tree, as Run's W1b listing reads it (Assert-VLiteS8CapacityListed,
# s8-capacity.ps1): the producers take their jobs and cases from it, and the capture's core its repository.
$script:VLiteS8CapturePolicy = {
    param([string]$CandidateSha)
    $constants = Get-VLiteS8CapacityConstants
    $absent = 's8_capture_refused: W1b is not a document at candidateSha'
    # A commit, as the listing requires: a tree's name would resolve the path too.
    if ($null -eq (Read-VLiteS8CapacityGit $script:VLiteS8Repo @('cat-file', '-e', "$CandidateSha^{commit}"))) { throw $absent }
    $bytes = Read-VLiteS8CapacityGit $script:VLiteS8Repo @('cat-file', 'blob', "${CandidateSha}:$($constants.ACCEPTOR_POLICY_PATH)")
    if ($null -eq $bytes) { throw $absent }
    if ($bytes.Length -gt $constants.ACCEPTOR_POLICY_MAX_BYTES) { throw "s8_capture_refused: W1b exceeds $($constants.ACCEPTOR_POLICY_MAX_BYTES) bytes" }
    return ,$bytes
}
$script:VLiteS8CaptureFolderRefusal = 's8_capture_refused: the manifest''s directory is not the run''s private folder (owner-only, outside every checkout and named by the run ID, ruling 11)'

function Test-VLiteS8CaptureInputs($Inputs, [Collections.IDictionary]$LocalState) {
    # s8-capture-inputs version 1 (Q2): exactly {schema, version, runId, candidateSha, ciEvidence}, each by its exact name
    # (QDW is in s8-ordinal's pending list, so this compares ordinally itself), ciEvidence the run to capture, without a
    # capture yet. As every mode that reads this checkout, it must be clean at candidateSha: the go is read at it, and
    # W2 resolves the workflow file in it.
    if ($Inputs -isnot [Collections.IDictionary]) { throw 's8-capture-inputs must be a JSON object' }
    Assert-VLiteS8InputMembers $Inputs $script:VLiteS8CaptureInputFields 's8-capture-inputs'
    if ($Inputs['schema'] -isnot [string] -or -not [string]::Equals($Inputs['schema'], 's8-capture-inputs', [StringComparison]::Ordinal) -or
        -not (Test-VLiteS8Int $Inputs['version'] 1 1)) { throw 'unknown s8-capture-inputs schema/version (version 1 required)' }
    if ($Inputs['runId'] -isnot [string] -or $Inputs['runId'] -cnotmatch '\A[0-9a-f]{12}\z') { throw 'runId must be 12 lowercase hex characters' }
    if ($Inputs['candidateSha'] -isnot [string] -or $Inputs['candidateSha'] -cnotmatch '\A[0-9a-f]{40}\z') {
        throw 'candidateSha must be a full lowercase Git SHA'
    }
    Assert-VLiteS8CiEvidence $Inputs['ciEvidence'] -Unpinned
    if ($null -eq $LocalState) { $LocalState = Get-VLiteS8LocalState }
    if ($LocalState.dirty -isnot [bool] -or $LocalState.dirty) { throw 'dirty/unverified campaign checkout' }
    if (-not [string]::Equals([string]$LocalState.head, [string]$Inputs['candidateSha'], [StringComparison]::Ordinal)) {
        throw 'candidateSha does not match local HEAD'
    }
}

function Invoke-VLiteS8CaptureMode {
    # -Mode Capture (batch 74; the coordinator's rulings Q2 and Q3): once the go SHA's CI run has finished, its GitHub bytes,
    # captured into the run's private folder for s8-inputs version 9's ciEvidence. Before any GitHub request: the manifest
    # and the clean checkout at its candidate, the run folder (ruling 11), the go for Run at the candidate (Q3) and W1b
    # there. Then S3's core (Invoke-VLiteS8GitHubCaptureRun, s8-github-replay.ps1) runs W3 and W2 over a recorder of the
    # sender with dry publishers, and writes create-only: a producer's refusal writes nothing. The command line's sender is
    # the live GitHub sender, whose token goes only to api.github.com (s8-github-capture.ps1). Capture makes no Azure call.
    param($Inputs, [string]$InputRoot, [Collections.IDictionary]$LocalState, [scriptblock]$Send,
        [scriptblock]$Go = $script:VLiteS8CaptureGo, [scriptblock]$Clock = { [DateTime]::UtcNow },
        [scriptblock]$Policy = $script:VLiteS8CapturePolicy, [scriptblock]$Resolver)
    $result = @{ status = 'S8_REFUSED'; qualification = 'INCOMPLETE'; azureCalls = 0; reasons = @() }
    try {
        Test-VLiteS8CaptureInputs $Inputs $LocalState
        $folder = Assert-VLiteS8RunFolder $InputRoot ([string]$Inputs['runId']) $script:VLiteS8CaptureFolderRefusal
        $candidate = [string]$Inputs['candidateSha']
        $result.go = & $Go $candidate (& $Clock)
        $core = @{ Inputs = $Inputs; InputRoot = $folder; Policy = [byte[]](& $Policy $candidate); Send = $Send; Clock = $Clock }
        if ($null -ne $Resolver) { $core.Resolver = $Resolver }
        $result.capture = Invoke-VLiteS8GitHubCaptureRun @core
        $result.status = 'S8_CAPTURED'
    } catch { $result.reasons = @($_.Exception.Message) }
    return $result
}

function Invoke-VLiteS8Qualification([string]$Mode, $Inputs, [string]$InputRoot,
    [Collections.IDictionary]$LocalState, [scriptblock]$Transport = { throw 'offline Azure transport forbidden' },
    [string]$LedgerPath, [string]$BaselinePath, [scriptblock]$BuildRunner = $script:VLiteS8BuildRunner, [string]$BuildRoot,
    [scriptblock]$ConfigProbe = $script:VLiteS8CargoConfigProbe, [switch]$AttestExclusiveResourceGroup, [string]$ReceiptPath,
    [string]$HelpPath, [Collections.IDictionary]$ImageOptions = @{}, [Collections.IDictionary]$RehearsalSeams = @{},
    [string[]]$AttestAbsent, [switch]$ProcessesStopped, [switch]$HandlesClosed, [scriptblock]$CleanupExporter = $script:VLiteS8CleanupExporter,
    [scriptblock]$GitHubSend = { throw 'offline GitHub sender forbidden' }, [Collections.IDictionary]$CaptureOptions = @{},
    [Collections.IDictionary]$RunSeams = @{}) {
    if ([Array]::IndexOf([string[]]$script:VLiteS8Modes, $Mode) -lt 0) {
        return @{ status = 'S8_REFUSED'; qualification = 'INCOMPLETE'; azureCalls = 0; reasons = @($script:VLiteS8ModeRefusal) }
    }
    if ([string]::Equals($Mode, 'Postflight', [StringComparison]::Ordinal)) {
        # Phase 1's postflight after a phase-1-only stop (s8-cleanup.ps1), by the manifest's schema; phase 2's otherwise.
        if ($Inputs -is [Collections.IDictionary] -and $Inputs.schema -ceq 's8-image-inputs') {
            return (Invoke-VLiteS8ImagePostflightMode -Inputs $Inputs -InputRoot $InputRoot -Transport $Transport -LedgerPath $LedgerPath `
                -BaselinePath $BaselinePath -ReceiptPath $ReceiptPath)
        }
        return (Invoke-VLiteS8PostflightMode $Inputs $InputRoot $Transport $LedgerPath $BaselinePath)
    }
    if ([string]::Equals($Mode, 'Cleanup', [StringComparison]::Ordinal)) {
        # Ruling 5, either phase (s8-rehearsal.ps1, over S3's s8-cleanup.ps1).
        return (Invoke-VLiteS8CleanupCommand -Inputs $Inputs -InputRoot $InputRoot -Transport $Transport -LedgerPath $LedgerPath `
            -BaselinePath $BaselinePath -ReceiptPath $ReceiptPath -AttestAbsent $AttestAbsent -ProcessesStopped:$ProcessesStopped `
            -HandlesClosed:$HandlesClosed -Exporter $CleanupExporter)
    }
    if ([string]::Equals($Mode, 'Tool', [StringComparison]::Ordinal)) { return (Invoke-VLiteS8ToolMode $Inputs $InputRoot $BuildRunner $BuildRoot $ConfigProbe) }
    if ([string]::Equals($Mode, 'Capture', [StringComparison]::Ordinal)) {
        # Batch 74 (Q2): no Azure call; its one network path is the GitHub sender, which only the command line builds live.
        return (Invoke-VLiteS8CaptureMode -Inputs $Inputs -InputRoot $InputRoot -LocalState $LocalState -Send $GitHubSend @CaptureOptions)
    }
    if ([string]::Equals($Mode, 'Image', [StringComparison]::Ordinal)) {
        return (Invoke-VLiteS8ImageMode -Inputs $Inputs -InputRoot $InputRoot -LocalState $LocalState -Transport $Transport -LedgerPath $LedgerPath `
            -BaselinePath $BaselinePath -ReceiptPath $ReceiptPath -HelpPath $HelpPath -AttestExclusiveResourceGroup:$AttestExclusiveResourceGroup `
            -RehearsalSeams $RehearsalSeams @ImageOptions)
    }
    if ([string]::Equals($Mode, 'Rehearsal', [StringComparison]::Ordinal)) {
        # s8-rehearsal.ps1: a refusal before phase 2 starts has made no Azure call; after that it returns its outcome.
        try {
            return (Invoke-VLiteS8Rehearsal -Inputs $Inputs -InputRoot $InputRoot -LocalState $LocalState -Transport $Transport `
                -LedgerPath $LedgerPath -BaselinePath $BaselinePath -AttestExclusiveResourceGroup:$AttestExclusiveResourceGroup -Seams $RehearsalSeams)
        } catch {
            return @{ status = 'S8_REFUSED'; qualification = 'INCOMPLETE'; azureCalls = 0; reasons = @($_.Exception.Message)
                exclusiveResourceGroup = [bool]$AttestExclusiveResourceGroup }
        }
    }
    if ([string]::Equals($Mode, 'Run', [StringComparison]::Ordinal)) {
        # Batch 74 (S3's s8-run-mode.ps1; dd009-s8-run-composition.md sections 4.2, 4.3 and 9.1): Run's own sequence. It
        # refuses before any Azure call at its first failing check, from the attestation and its wiring, through the run's
        # folder, the inputs, the producer policy, W1b's listing and the go for Run at the candidate, to the capture and
        # the CI check. It never throws: it returns its outcome, which the command line prints and maps to its exit code
        # (the coordinator's ruling Q9).
        return (Invoke-VLiteS8RunMode -Inputs $Inputs -InputRoot $InputRoot -LocalState $LocalState -Transport $Transport `
            -LedgerPath $LedgerPath -BaselinePath $BaselinePath -AttestExclusiveResourceGroup:$AttestExclusiveResourceGroup -Seams $RunSeams)
    }
    if ([string]::Equals($Mode, 'Plan', [StringComparison]::Ordinal) -and $Inputs -is [Collections.IDictionary] -and $Inputs.schema -ceq 's8-image-inputs') {
        return (Invoke-VLiteS8ImagePlanMode $Inputs $LocalState)
    }
    $validation = Test-VLiteS8Inputs $Inputs $InputRoot $LocalState
    $reasons = @($validation.Reasons)
    if ([Array]::IndexOf([string[]]@('ValidateInputs', 'Plan'), $Mode) -lt 0) { $reasons += 'unknown mode' }
    $result = @{ status = 'S8_REFUSED'; qualification = 'INCOMPLETE'; azureCalls = 0; reasons = $reasons }
    if ($reasons.Count -eq 0) {
        if ([string]::Equals($Mode, 'Plan', [StringComparison]::Ordinal)) {
            try {
                $plan = New-VLiteS8Plan $Inputs $InputRoot
                $commands = Get-VLiteS8PhaseTwoCommands $plan
                Assert-VLiteS8CommandScope $plan $commands
                # R2c: what -Mode Rehearsal sends after phase 2's planned stop, under the rehearsal's scope.
                $rehearsal = Get-VLiteS8RehearsalCommands $plan
                Assert-VLiteS8CommandScope $plan $rehearsal -Rehearsal
                # Batch 73: what -Mode Run's campaign sends after phase 2 through its own seams, under the campaign's scope.
                $campaign = Get-VLiteS8CampaignCommands $plan
                Assert-VLiteS8CommandScope $plan $campaign -Campaign
                # Batch 74: what -Mode Run's composition sends after phase 2 that no list above holds (S3's
                # Get-VLiteS8RunCompositionCommands: its producers' and its own publishes and readbacks, the D9 step's live
                # collections and marker reads, and the suffix's live collections), under the campaign's scope. Its live
                # collections read the foundation's C4 scans, which that scope admits only with the producer policy
                # approval, and without it Run refuses before its composition (R3): so only a plan with it lists one.
                $withComposition = $null -ne $plan.producerPolicyApproval
                if ($withComposition) {
                    $composition = Get-VLiteS8RunCompositionCommands $plan
                    Assert-VLiteS8CommandScope $plan $composition -Campaign
                }
                $scenarios = Get-VLiteS8ScenarioTable $plan
                $result.plan = $plan
                $result.commands = $commands
                $result.scenarios = $scenarios
                $result.rehearsal = $rehearsal
                $result.campaign = $campaign
                if ($withComposition) { $result.composition = $composition }
                $result.status = 'S8_PLAN'
            } catch { $result.reasons = @($_.Exception.Message) }
        } else { $result.status = 'S8_INPUTS_VALID' }
    }
    return $result
}

function Format-VLiteS8Result($Result) {
    $Result.status
    'qualification=INCOMPLETE'
    "azureCalls=$([int]$Result.azureCalls)"
    'reasons=' + (ConvertTo-Json -InputObject @($Result.reasons) -Compress)
    if ($Result.Contains('exclusiveResourceGroup')) { 'exclusiveResourceGroup=' + ([string]$Result.exclusiveResourceGroup).ToLowerInvariant() }
    if ($Result.status -ceq 'S8_PLAN') {
        ConvertTo-VLiteS8Canonical $Result.plan
        'commands=' + (ConvertTo-VLiteS8Canonical @($Result.commands))
        if ($Result.Contains('scenarios')) { 'scenarios=' + (ConvertTo-VLiteS8Canonical @($Result.scenarios)) }
        if ($Result.Contains('rehearsal')) { 'rehearsal=' + (ConvertTo-VLiteS8Canonical @($Result.rehearsal)) }
        if ($Result.Contains('campaign')) { 'campaign=' + (ConvertTo-VLiteS8Canonical @($Result.campaign)) }
        if ($Result.Contains('composition')) { 'composition=' + (ConvertTo-VLiteS8Canonical @($Result.composition)) }
    }
    if ($Result.status -ceq 'S8_POSTFLIGHT_CLEAN') { 'postflight=' + (ConvertTo-VLiteS8Canonical $Result.postflight) }
    # -Mode Cleanup: what it did, or as far as it got before its refusal (the plan's phase, run and hash).
    if ($Result.status -ceq 'S8_CLEANUP_DONE' -or ($Result.status -ceq 'S8_REFUSED' -and $Result['cleanup'] -is [Collections.IDictionary] -and
            $Result['cleanup'].Count -gt 0)) { 'cleanup=' + (ConvertTo-VLiteS8Canonical $Result['cleanup']) }
    if ($Result.status -ceq 'S8_TOOL_BUILT') { 'tools=' + (ConvertTo-VLiteS8Canonical $Result.tools) }
    if ($Result.status -ceq 'S8_IMAGE_BUILT') {
        'go=' + (ConvertTo-VLiteS8Canonical $Result.go)
        'image=' + (ConvertTo-VLiteS8Canonical $Result.image)
    }
    # Batch 74: the go that admitted the capture, and the record for s8-inputs version 9's ciEvidence.capture.
    if ($Result.status -ceq 'S8_CAPTURED') {
        'go=' + (ConvertTo-VLiteS8Canonical $Result.go)
        'capture=' + (ConvertTo-VLiteS8Canonical $Result.capture)
    }
    if ($Result.status -ceq 'S8_REHEARSAL_STOPPED') {
        foreach ($name in 'stop', 'probes', 'cleanup', 'phase2Result', 'rehearsal') { "$name=$([string]$Result[$name])" }
    }
    # Batch 74: Run's outcome (S3's Invoke-VLiteS8RunMode): how it stopped, how far the campaign and cleanup got, the rows
    # each status reached, in the campaign's status order, and the SHA-256s of the three files it persisted.
    if ([string]::Equals([string]$Result.status, 'S8_RUN_DONE', [StringComparison]::Ordinal) -or
        [string]::Equals([string]$Result.status, 'S8_RUN_STOPPED', [StringComparison]::Ordinal)) {
        foreach ($name in 'stop', 'campaign', 'cleanup') { "$name=$([string]$Result[$name])" }
        $rows = 'null'
        if ($Result['rows'] -is [Collections.IDictionary]) {
            $rows = ConvertTo-VLiteS8Canonical @(foreach ($key in @($Result['rows'].Keys)) { [ordered]@{ count = $Result['rows'][$key]; status = [string]$key } })
        }
        "rows=$rows"
        foreach ($name in 'phase2Result', 'campaignRecord', 'run') { "$name=$([string]$Result[$name])" }
    }
}

function Get-VLiteS8ExitCode([string]$Mode, $Result) {
    # The command line's exit code. Run's is S3's mapping of its outcome (Get-VLiteS8RunModeExitCode; the coordinator's
    # ruling Q9): 0 when it completed with no FAIL row, 2 when it completed with one or more, and 1 otherwise. So is any
    # outcome whose status is Run's (S8_RUN_), whatever the mode's spelling (the batch-74 review's M1). Every other mode
    # exits 1 when it refused, as does a rehearsal unless it stopped as planned with its probes and cleanup done and both
    # its files persisted; 0 otherwise.
    if ([string]::Equals($Mode, 'Run', [StringComparison]::Ordinal) -or ([string]$Result.status).StartsWith('S8_RUN_', [StringComparison]::Ordinal)) {
        return [int](Get-VLiteS8RunModeExitCode $Result)
    }
    if ([string]::Equals([string]$Result.status, 'S8_REFUSED', [StringComparison]::Ordinal)) { return 1 }
    if ([string]::Equals([string]$Result.status, 'S8_REHEARSAL_STOPPED', [StringComparison]::Ordinal) -and -not (Test-VLiteS8RehearsalSucceeded $Result)) {
        return 1
    }
    return 0
}

# h-wiring: phase 2 calls the log channel (which loads the C4 collector), the evidence store and, after the seed step,
# the checkpoint and (C3) the foundation. Each of them loads this file itself only when it is loaded alone.
. (Join-Path $PSScriptRoot 's8-log-channel.ps1')
. (Join-Path $PSScriptRoot 's8-evidence-store.ps1')
. (Join-Path $PSScriptRoot 's8-checkpoint.ps1')
. (Join-Path $PSScriptRoot 's8-foundation.ps1')
# R2: -Mode Rehearsal (s8-rehearsal.ps1, which loads the go, the private evidence directory and the exporter).
. (Join-Path $PSScriptRoot 's8-rehearsal.ps1')
# Batch 73: -Mode Run's campaign (S2's s8-campaign.ps1, which loads the successor route) and its live seams (S3's
# s8-campaign-seams.ps1). -Mode Plan lists the campaign's own requests under their scope (Assert-VLiteS8CommandScope
# -Campaign).
. (Join-Path $PSScriptRoot 's8-campaign.ps1')
. (Join-Path $PSScriptRoot 's8-campaign-seams.ps1')
# Batch 74: -Mode Run's composition (S3's s8-run-composition.ps1, which loads the D9 step and through it the D9
# candidate, W3's and W2's producers and the GitHub capture), the GitHub replay that Run's producers read and -Mode
# Capture's core (S3's s8-github-replay.ps1), and Run's sequence (S3's s8-run-mode.ps1). Each loads only if another load
# has not already: the composition loads the replay itself.
if (-not (Test-Path Function:\Invoke-VLiteS8RunComposition)) { . (Join-Path $PSScriptRoot 's8-run-composition.ps1') }
if (-not (Test-Path Function:\Invoke-VLiteS8GitHubCaptureRun)) { . (Join-Path $PSScriptRoot 's8-github-replay.ps1') }
if (-not (Test-Path Function:\Invoke-VLiteS8RunMode)) { . (Join-Path $PSScriptRoot 's8-run-mode.ps1') }
# B-POLICY (batch 73): the producer policy (s8-producer-policy.ps1): its one path, W1a's in the product's tree, and the
# run-time check that an approved document is the running producer's policy (Assert-VLiteS8ProducerPolicy).
. (Join-Path $PSScriptRoot 's8-producer-policy.ps1')

if ($MyInvocation.InvocationName -ne '.') {
    $script:VLiteS8Live = $true
    $ErrorActionPreference = 'Stop'
    try {
        # The batch-74 review's M1: the mode first, by its exact name, before any input is read.
        if ([Array]::IndexOf([string[]]$script:VLiteS8Modes, $Mode) -lt 0) { throw $script:VLiteS8ModeRefusal }
        if ([string]::IsNullOrWhiteSpace($InputManifest)) { throw 'missing required input: Manifest' }
        $path = Assert-VLiteS8NoLink $InputManifest
        $root = $script:VLiteS8Repo.TrimEnd('\') + '\'
        if ($path.StartsWith($root, [StringComparison]::OrdinalIgnoreCase)) { throw 'manifest must be outside checkout' }
        $inputs = Read-VLiteS8Json $path
        # Each live transport is built offline; its first request takes the Azure CLI token. Inputs a mode can't plan
        # leave it unbuilt: the mode's own checks refuse them first, in its order, and a request would get this reason.
        # Pre-go lane 1, F1: Image's, Rehearsal's and Run's senders check their go before their first request; Postflight's
        # and Cleanup's only read and delete. Run's transport is built like Rehearsal's, for the Run go, with the run's
        # own w0 and gw as its fault apps (batch 73); Run's own sequence (batch 74) checks its go before any request.
        $transport = { throw 'offline Azure transport forbidden' }
        try {
            # Phase 1's own transport for phase 1's files (its plan owns exactly the run ACR), as Image built it.
            $phaseOne = $inputs -is [Collections.IDictionary] -and $inputs.schema -ceq 's8-image-inputs'
            $readDelete = [Array]::IndexOf([string[]]@('Postflight', 'Cleanup'), $Mode) -ge 0
            if ($readDelete -and $phaseOne) { $transport = New-VLiteS8ImageLiveTransport (New-VLiteS8ImagePlan $inputs) -ReadDelete }
            elseif ($readDelete) { $transport = New-VLiteS8LiveTransport $inputs.runId $inputs.runActor -ReadDelete }
            elseif ([Array]::IndexOf([string[]]@('Rehearsal', 'Run'), $Mode) -ge 0) {
                $transport = New-VLiteS8LiveTransport $inputs.runId $inputs.runActor -GoMode $Mode -CandidateSha ([string]$inputs.candidateSha)
            }
            if ([string]::Equals($Mode, 'Image', [StringComparison]::Ordinal)) { $transport = New-VLiteS8ImageLiveTransport (New-VLiteS8ImagePlan $inputs) -GoMode 'Image' }
        } catch {
            $unbuilt = "live transport not built: $($_.Exception.Message)"
            $transport = { throw $unbuilt }.GetNewClosure()
        }
        # Batch 74: Capture's one network path, built only here (the live switch above); every other mode has none.
        $gitHubSend = { throw 'offline GitHub sender forbidden' }
        if ([string]::Equals($Mode, 'Capture', [StringComparison]::Ordinal)) { $gitHubSend = New-VLiteS8GitHubSender }
        $result = Invoke-VLiteS8Qualification $Mode $inputs ([IO.Path]::GetDirectoryName($path)) $null $transport `
            -LedgerPath $LedgerFile -BaselinePath $BaselineFile -AttestExclusiveResourceGroup:$AttestExclusiveResourceGroup `
            -ReceiptPath $ReceiptFile -HelpPath $ImageHelpFile -AttestAbsent $AttestAbsent -ProcessesStopped:$ProcessesStopped `
            -HandlesClosed:$HandlesClosed -GitHubSend $gitHubSend
    } catch {
        $result = @{ status = 'S8_REFUSED'; qualification = 'INCOMPLETE'; azureCalls = 0; reasons = @($_.Exception.Message) }
    }
    Format-VLiteS8Result $result
    exit (Get-VLiteS8ExitCode $Mode $result)
}
