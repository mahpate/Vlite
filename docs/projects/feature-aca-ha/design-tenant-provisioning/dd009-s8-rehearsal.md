# DD-009 S8 rehearsal plan

**Status: a plan; the rehearsal is not authorized yet.** This document makes no Azure call, dispatches no workflow and
changes no code. It says what must land before the harness's first live run, what to prepare, what to run in which
order, what to record, when to stop and what to keep. The coordinator ruled on its open questions on 2026-12-05
(section 8), and the plan below follows those rulings. Functions are cited by name, not by line, because B-HW's
official commits will move lines.

The rehearsal is the first live run of the S8 harness, before the campaign:
- phase 1 (`-Mode Image`): the run ACR, the image build (an `az acr run` of the BuildKit task since batch 72c) and the
  receipt;
- `-Mode Rehearsal`: phase 2 up to its planned stop (the checkpoint and C3's platform check, then the foundation packet
  if a producer-policy approval has landed), then the safety probes, the evidence export and cleanup;
- `-Mode Postflight`, which must print `S8_POSTFLIGHT_CLEAN`.

It starts no request step (`d9`, `xfer`, `work`, `stage` or `suffix`): those are the campaign's. A rehearsal is never S8
evidence ([`dd009-s8-readiness.md`](dd009-s8-readiness.md), section 2). Its use is to learn what the offline suites
can't: what ARM, Blob, Log Analytics and the Container Apps runtime really answer, on run-owned resources only.

**Where.** Only where the harness pins it: the subscription in `$script:VLiteS8Subscription`, the resource group
`vlite-ha-test-20261126` (`$script:VLiteS8Group`), the reused environment `vlite-ha-qual-env-20261128`
(`$script:VLiteS8EnvironmentId`), in `westus2` (`$script:VLiteS8Location`). Every token request names the pinned
subscription (`Get-VLiteS8ArmTokenArguments`, and the log channel's and evidence store's own), every planned `az`
command must carry it (`Assert-VLiteS8CommandScope`), and `Invoke-VLiteS8Transport` overwrites each request's
subscription and group with the pins. So the Azure CLI's default subscription is never used, which is the user's
standing rule. The rehearsal never writes an original, the reused environment, the resource group itself or its `ME_`
group.

**Who.** The CI child's session operates it, on this machine. The run actor is the user's Azure CLI login here, with
`principalType` `User`. Its object ID stays in the private evidence directory (section 7).

**When.** Only after the coordinator's go (section 1), and only within the go's 72 hours.

## 1. Preconditions

### The slices that land first

This plan's base is `fa2dd8b9` (`mahpate-ha-ci-wip-bhw`), the CI child's scratch line. Since the first version's
`b22f9379` it has gained:
- the official h-wiring commits (HW4 `a679cdc9`);
- C3 (`03e2e788`);
- HA batch 64, merged in `845d4a4d`;
- N5 (`5afd4622`);
- HA batches 66-67 (`4d401639`).

None of B-HW is on HA yet. At this base no command line reaches Azure for `Image` or `Run`: both refuse (see "The go"
below), and only the suites call `Invoke-VLiteS8ImagePhase`, `Invoke-VLiteS8PhaseTwo` and `Remove-VLiteS8Run`.

| Slice | What the rehearsal needs from it | At `fa2dd8b9` |
|---|---|---|
| B-HW, HW1 | `s8-inputs` version 7 (`logWorkspaceCustomerId`, the optional `producerPolicyApproval`), the transport's GET-only `ReadRaw`, and the Log Analytics preflight (`Test-VLiteS8LogPreflight`) inside phase 2. | In: official `6ee6681b`, on the scratch line, not on HA. |
| B-HW, HW2 | The evidence readiness probe (`Wait-VLiteS8EvidenceReady`), the preflight's evidence, the floor after drv's grants (`Wait-VLiteS8DrvGrants`), and the `seed` and `binding` steps. | In: official `022ffc59`, the same. |
| B-HW, HW3 | The checkpoint (`Invoke-VLiteS8Checkpoint`) and D4's stop. | In: official `d1a4d724`, with h-wiring's docs in `0028a223`; the same. |
| B-HW, HW4 | The request steps' jobs, pre-created before the checkpoint and never started (`Invoke-VLiteS8RequestJobs`). | In: official `a679cdc9`, which replaced the WIP snapshot with identical module code; the same. |
| C1, C2 | The request table frozen to the D9 addendum; W1a with drv's four secrets. | In. |
| C3 | The foundation (`s8-foundation.ps1`): the platform check and the foundation packet, with `s8-inputs` version 8, whose `image.phase1Inputs` carries phase 1's inputs into phase 2, the packet's source for `phase1_plan`. | In: `03e2e788`. Phase 2 reads version 8. C3 runs the platform check in a rehearsal too, after the checkpoint and before D4's stop; see the capacity pipeline's row. |
| N2, N3 and the spelling fix (C3) | C4's collection and evaluation (`Invoke-VLiteS8C4Collect`, `Test-VLiteS8C4`), which ruling 10 has the rehearsal observe. N2: the originals are bound to the phase-1 baseline, so the original app isn't judged against the run's image. N3: the stage's census of jobs that must be present comes from the retained ledger, so deleted just-in-time jobs aren't required. The spelling fix: ARM's other spellings of a listed ID are respelled before the scans check it. | Met by C3 (`03e2e788`), with a C4 suite case for each (ruling 15): `ConvertTo-VLiteS8C4Spelling` (`s8-c4-evidence.ps1`); the originals' `Expected.originalTemplates` from `Get-VLiteS8FoundationOriginalTemplates`, through `New-VLiteS8FoundationExpected` (`s8-foundation.ps1`); and the stage's census from the retained ledger (`s8-c4-evidence.ps1`). |
| N5 | The `control` step (section 5). | In: `5afd4622`. Its stop is `$script:VLiteS8ControlStop`. |
| N1 | The `source` stage copies C4's vectors and the D9 addendum's request vectors (`dd009-s8-c4-vectors`, `dd009-d9-v1-values-vectors.txt`). Phase 1 builds the `api` target with no build argument (`Invoke-VLiteS8ImageBuild`), so the build stage's default tests run (`VLITE_IMAGE_TESTS=1`); without the copies they can't compile (the pool's gap audit `347bd129`, N1). Batch 72c: phase 1 now builds with decision 20(b)'s amended arguments (`VLITE_IMAGE_TESTS=0`, section 3), so its build stage runs no tests; the copies still serve the docker job's `test` stage. | Met by batch 64 (`6c8ca85a`): `0adffc12`, with `03ac3d60` for the measurement image, merged into the CI line in `845d4a4d`. |
| The capacity pipeline | Phase 2 starts drv once as the capacity probe (`writer-image-probe`, on the writers' EmptyDir at `/data`), admits the capacity file through `s8-capacity.ps1`, and w0 carries `--writer-image-capacity-file` (readiness section 8, F2d rulings). Since C3 the planned stop needs it too: C3's platform check (`Get-VLiteS8FoundationPlatform`) reads the admitted file's platform in a rehearsal as well. | **Not wired at this base, and since C3 it blocks the planned stop.** `s8-capacity.ps1` is dot-sourced, but nothing in phase 2 calls it. The transport starts only a driver step's job, never drv. Nothing fills the result's `writerImageCapacity`; only the suite injects it, as C3's interim. So at this base a rehearsal's phase 2 stops right after the checkpoint with `$script:VLiteS8CapacityMissing`. That is an unplanned stop, before D4's planned one, so no safety probe runs. S2's `mahpate-ha-s2-capacity` (`6895ba6e`, over this base) ports the CI child's `600d8e6d` as `113451db`: phase 2's probe fills `writerImageCapacity`, which retires C3's interim. The rehearsal waits for it in the CI line. |
| R2 | R1's safety probes (`s8-safety-probes.ps1`, on `mahpate-ha-ci-wip-rehearsal-r1` at `bbcd424c`), rebased onto B-HW and wired to the transport, `-Mode Rehearsal` and `-Mode Plan`, plus the ruled command-line work listed below this table. | Not at this base; the CI child's. R2a, `-Mode Rehearsal` (`s8-rehearsal.ps1`), is in progress. R2b, the safety probes' wiring, is pool plan `c24550c4`. Cleanup and phase 1's postflight are S3's `s8-cleanup.ps1` (section 8). |
| The evidence exporter | It exports `s8-evidence` (its objects, and a manifest with its SHA-256) to the evidence directory. Cleanup requires that export (`evidenceExported`, `evidenceManifestSha256`) and then deletes the container and the account. It is a new file with its own suite, and R2 calls it before cleanup (ruling 4). | `Export-VLiteS8Evidence` (`d59fedab`), not at this base; the CI child is integrating it. |
| B-POLICY | For the foundation only: an approved W1a and its `producerPolicyApproval`. Without them the rehearsal stops at the checkpoint. | W1a's `drv` conformed (`eabbccf2`). Batch 73 integrates it: the harness loads `s8-producer-policy.ps1`, whose W1a path is the approval's one pin, and `Test-VLiteS8Inputs` requires the approved document to be the running producer's policy, right after its hash. go-1 ran without an approval (the coordinator's option 1, 2026-12-06); go-2 carries one, for Image and Rehearsal only (no Run until batch 74); go-3 carries one at batch 75's landed HA SHA, for Image, Rehearsal and Run. |
| The step pools | The coordinator's ruling: each post-checkpoint step's pool is its planned uses plus one spare, at most 10. A spare is pre-created, is never started unless a request is refused or lost, and stays in C4's census. This plan reads the pools from HW4's table (`$script:VLiteS8RequestSteps`) and never restates them. | HW4's table at this base: `d9` 2, `xfer` 3, `work` 3, `stage` 3 and `suffix` 3. |

**At the go candidate (batch 72).** The table records the base, `fa2dd8b9`. Batch 70 put B-HW, C3, N5, S2's capacity
pipeline (`6895ba6e`), R2a and R2b on HA, and batch 72 carries the rest of R2. At the candidate:
- the capacity pipeline is wired: phase 2's probe fills `writerImageCapacity` and C3's platform check reads it, so a
  rehearsal can reach D4's planned stop;
- N2 and N3 stand as above. The rehearsal's C4 adapter (`Invoke-VLiteS8RehearsalC4`) reads `Test-VLiteS8C4`'s
  findings, and the checkpoint stop is planned only for a `CANDIDATE` evaluation with no finding (pre-go lane 3, F1);
- R2 is wired: `-Mode Rehearsal`, the safety probes, `-Mode Plan`'s rehearsal list (R2c), and `-Mode Cleanup` and phase
  1's `-Mode Postflight` over S3's `s8-cleanup.ps1` ([`dd009-s8-rehearsal-mode.md`](dd009-s8-rehearsal-mode.md));
- the exporter is wired into the rehearsal and `-Mode Cleanup`, and cleanup checks the exporter's own result in full
  ([`dd009-s8-evidence-export.md`](dd009-s8-evidence-export.md)).

The rulings (section 8) also add command-line work that no mode has today. It is R2's, apart from the cleanup split
(section 8):
- `-Mode Rehearsal` and the go's commit (rulings 1 and 2, under "The go" below);
- `-AttestExclusiveResourceGroup` carried into the plan, so that each ledger record's `exclusiveResourceGroup` reads
  `true`; `Image` and `Rehearsal` refuse without it (ruling 6);
- command-line paths for phase 1's ledger, baseline and receipt, and for phase 2's ledger;
- one `-Mode Cleanup` that settles from whichever ledger exists, phase 1's or phase 2's, running
  `Resolve-VLiteS8Operation` for `Unknown` and `Dispatched` records; and a phase-1-only `Postflight` against the receipt
  and the baseline. Every stop has a command-line path to cleanup and postflight, and nothing is dot-sourced
  (ruling 5). S3's `s8-cleanup.ps1` holds the core (`Invoke-VLiteS8Cleanup`, `Test-VLiteS8EvidenceExportRequired`,
  `Test-VLiteS8ImagePostflight`; its interface is in `dd009-s8-cleanup.md`). The CI child wires `-Mode Cleanup` and
  phase 1's `-Mode Postflight` into `qualify-disposable-writer.ps1`, and R2a calls the core in process;
- phase 2's result, written create-only to the evidence directory, with its SHA-256 printed (ruling 7). Today
  `Invoke-VLiteS8PhaseTwo` keeps it in memory only;
- C4's GET-only collection, with or without an approval (ruling 10). Without one, R2a's `-Mode Rehearsal` runs it after
  D4's checkpoint stop, through `New-VLiteS8FoundationExpected`, `Invoke-VLiteS8C4Collect` and `Test-VLiteS8C4`, not
  inside `Invoke-VLiteS8PhaseTwo`. A refusal or a finding there makes the stop unplanned;
- a check of elapsed time against `limits.activeSeconds` at each phase-2 step boundary, through a new `-StepGate` hook.
  The active window opens at phase 1's baseline capture (`capturedAtUtc`) (ruling 12);
- the help capture (ruling 9): `Invoke-VLiteS8ImageHelp` (`s8-image-help.ps1`), which `Invoke-VLiteS8ImagePhase` calls
  after the receipt, against the receipt's digest. `-Mode Image` takes `-Receipt` and `-HelpOut` paths;
- a success line for phase 1, which prints nothing of its own today.

**The image.** Phase 1 builds the candidate commit, and the harness runs only from a clean checkout at that commit
(`Get-VLiteS8LocalState`). So the candidate commit is an HA commit that carries every slice above that the rehearsal
uses. It also carries the four product verbs the steps run: `authority seed-publish`, `control-state publish`,
`tenant-deployment campaign-binding` and `writer-image-probe`. All four are on HA today: the probe since C2a,
campaign-binding since `2e6cbfee`.

### The go

Today:
- `Image` returns `S8_REFUSED` at once, before any validation, and `Run` refuses after validating its inputs. Both carry
  `$script:VLiteS8LiveRefusal` ("live campaign not authorized: it waits for the coordinator go ..."), with or without
  `-AttestExclusiveResourceGroup`.
- Nothing lifts that refusal: no parameter, record, file or constant. The `approvals` record is checked by hash only;
  validation checks hashes, not whether an approval is true (readiness, section 1).
- `Run` without `producerPolicyApproval` refuses with `$script:VLiteS8NoPolicyStart`. The command line has no rehearsal
  switch: only `Invoke-VLiteS8PhaseTwo -AllowNoProducerPolicy` stops at the checkpoint instead.

That was before R2. Since batch 74, `Run` is S3's `Invoke-VLiteS8RunMode` in place of the live refusal, refusing before
any Azure call until the go for Run ([`dd009-s8-readiness.md`](dd009-s8-readiness.md), section 2).

So the rehearsal's go needs a code change, and R2 is where it lands. The coordinator ruled (rulings 1 and 2):
- **The go is a commit.** A coordinator-reviewed commit unlocks `-Mode Rehearsal` and `-Mode Image`. It names one
  candidate commit and expires 72 hours after its own commit time. `Run` keeps `$script:VLiteS8LiveRefusal` until the
  campaign's go. The suite's pins on the refusal's wording change in that same commit.
- **The modes.** Phase 1 stays `-Mode Image`. `-Mode Rehearsal` runs phase 2 to its planned stop, then the safety
  probes, the evidence export and cleanup. `-Mode Postflight` stays its own mode. `Rehearsal` passes
  `-AllowNoProducerPolicy` exactly when the inputs carry no `producerPolicyApproval`, and it never starts a request
  step, approval or not. `-Mode Run` keeps the campaign's refusals unchanged.
- **The planned stop** is exactly one of two. Without an approval, it is D4's `$script:VLiteS8NoPolicyCheckpoint` ("no
  producer policy approval: the foundation is not produced") after a complete checkpoint and a clean C4 collection.
  With one, it is right after a `CANDIDATE` foundation packet. Every other stop is unplanned, including a refusal by
  C3's platform check, a refusal or finding from C4's collection, and a `REFUSED` or `INCOMPLETE` packet.
- **Rejected.** A go record among the inputs would be checked by its hash only, not its truth. Dot-sourcing the harness
  to call the phase functions with a live transport would bypass the command line's checks; nothing is dot-sourced
  (ruling 5).

**Exclusive use.** `-AttestExclusiveResourceGroup` records that no other controller writes the resource group during
the run. It is an attestation, not a lock ([`dd009-s8-safety.md`](dd009-s8-safety.md), "Exact baseline guarantee and
residual"). The coordinator's go covers it: no other session writes `vlite-ha-test-20261126` from phase 1 to
postflight. R2 carries the switch into the plan, and `Image` and `Rehearsal` refuse without it (ruling 6). Today the
ledger's `exclusiveResourceGroup` field would read `false`, since the run copies it from a plan member that nothing
sets.

## 2. Inputs to prepare

Every input lives outside the checkout, in the run's private folder on Q: (section 7). The manifest's directory is the
input root, and each record in a manifest is `{path, sha256}` relative to it (`Resolve-VLiteS8EvidencePath`). The
command line refuses a manifest inside the checkout or under a link. Nothing in this section goes into Git.

| Input | What it holds | Who prepares it, and when |
|---|---|---|
| `s8-image-inputs` version 1 | Exactly `schema`, `version`, `createdAt`, `runId`, `candidateSha`, `harnessSha` and `infrastructure` (`Test-VLiteS8ImageInputs`). `createdAt` is at most one hour old and at most five minutes ahead. `runId` is 12 lowercase hex. `infrastructure` is the pins. | The operator, within the hour before phase 1. |
| Phase 1's output paths | The ledger, the baseline and the receipt. Each is outside the checkout and must not exist yet (`Assert-VLiteS8ExternalPath`). | The operator. |
| Tool mode's build | `-Mode Tool` builds `vlite-server` offline from a clean, detached worktree of `candidateSha`. It writes `vlite-server-build-<candidateSha>\` (the binary and `build.json`, `vlite.s8-tool-build/3`) beside the manifest, and prints `tools=`, which becomes `s8-inputs.tools` (`Assert-VLiteS8ToolBuild`). Phase 2 runs that binary locally for `gateway-keygen` before any Azure call. Postflight re-hashes the manifest's records, so it stays until then. | The operator, before phase 2, with the run's `runId`. |
| `s8-inputs` version 9 | Version 9 (batch 74), with `image.phase1Inputs` (version 8, C3's), which this base reads (`Test-VLiteS8Inputs`, members `$script:VLiteS8InputFields`), and the optional `ciEvidence`. `createdAt` is at most one hour old, so the document is finished right before phase 2. | The operator, after phase 1. |
| `runActor` | `{objectId, principalType}` of the identity that runs phase 2 (`Assert-VLiteS8RunActor`): the user's Azure CLI login on this machine, `principalType` `User` (ruling 14). Phase 2's ARM token must carry that `oid` (`$script:VLiteS8ActorProbe`), and the run's grant on `s8-evidence` names it. Nothing derives it. | The operator, from the login. Its object ID stays in the run's private folder, never in the repo. |
| `logWorkspaceCustomerId` | The original workspace's `properties.customerId`, as lowercase. The preflight's third read checks it. | The operator. Never in the repo. |
| `image` | `reference` (the receipt's digest), `platform` (`linux/amd64`), `receipt` (the receipt's record) and, from version 8, `phase1Inputs`. | From phase 1. |
| `identity` | `deploymentId`, `incarnationId`, `tenantId` (32 lowercase hex), `installationId` (16 lowercase hex), `scopeId` and `writerProfile` = `disposable-v1`. | The operator: the rehearsal's own values (section 5). |
| `documents` | `archive-target`, `backend-trust`, `control-target` and `gateway-config` (`Assert-VLiteS8Documents`). | The operator. |
| `bodies` | `w0`, `gw` and `drv` (`Assert-VLiteS8Body`): the pinned location and environment, and secret names only. Each is exactly `templates.ps1`'s body for its role (L3-N1, batch 72b): only its fields, and its values for this run, among them the four tags (`vliteHaDeployment` = `identity.deploymentId`, `vliteHaRole` `writer`, `gateway` or `worker`, `vliteHaProduction` `false`, `vliteHaStorage` `unqualified-disposable-local`, or `unqualified-azure-files` for drv), an app's `revisionSuffix` `g1-<12 lowercase hex>`, w0's root `/data/writer-images`, and w0's and gw's args word for word. gw has no `vlite-data` volume. Every field name and text value is printable ASCII (0x20-0x7E), and each name and exact value is one string, compared ordinally (the batch 72b review's fix, batch 73). | The operator. |
| `configurations` | `lifecycleFault` and `capacity` (hash-only), `budget` (the archive policy, `Assert-VLiteS8ArchivePolicy`) and `localImageHelp`, the image's own help output, which must hold `$script:VLiteS8HelpLine`. `localImageHelp` is captured from the built image by its digest (section 3, step 5; ruling 9). | The operator, after phase 1. |
| `limits` | `commitBudget` and `byteBudget` (the archive policy's), and `reserveBytes`, `maxReplicas`, `costUsd`, `activeSeconds` and `cleanupSeconds`, which must be positive. The rehearsal's caps are protocol section 9's: `costUsd` 50, `activeSeconds` 28800 (8 hours) and `cleanupSeconds` 7200 (2 hours) (ruling 12). | The operator, with the coordinator's caps. |
| `retention`, `approvals` | `retention`: `location` is the run's private folder (section 7), `durationDays` 30, `acl` owner-only with no inheritance, and `reviewer` mahpate (ruling 11). `approvals`: one record, checked by hash. | The operator. |
| `producerPolicyApproval` | Optional: exactly `path`, `sha256` and `commit`, an ancestor of `candidateSha`. Its presence decides the planned stop. Since batch 73 the document must also be the running producer's policy (B-POLICY). | B-POLICY. |
| `ciEvidence` | Optional (version 9, batch 74; the coordinator's ruling Q1): exactly `repository` (GitHub's `owner/name`), `runId` and `attempt` (JSON integers from 1 to 2^53-1) and `capture`, the go SHA's CI run's capture document in the run folder as a record, bound by its exact bytes' SHA-256 (S3's design note `dd009-s8-run-composition.md`, sections 2.3 and 3). Each name is matched ordinally. A rehearsal admits a manifest with or without it, and every plan derivation re-hashes the capture; `-Mode Run` requires it. | The operator, from the CI run's capture (`-Mode Capture`, the CI child's). |
| `slices`, `collector`, `flags`, `protocolVersion` | The campaign's records, as at the candidate commit (ruling 8): S1-S7's SHAs, artifacts, tests and failing-first records; the C4 collector by hash; and the flags, each of which must appear in the image's help. | The operator. |
| Phase 2's ledger path | Outside the checkout, and not existing yet: phase 2 never replaces a ledger. | The operator. |
| The evidence directory | The run's private folder (section 7). | The operator. |

**Approved inputs** (the coordinator, on the user's behalf, 2026-12-05):
- **`configurations.capacity`** is exactly this record: 408 ASCII bytes, no BOM and no newline, SHA-256
  `91b7fc83d5ad2aee9971c7afeb4b8d6fc2a49cdcb812276f01666942c94e3103`. It carries the qualify suite's 0.5 vCPU values
  under a profile ID that no fixture or product test uses. The campaign uses the same bytes. W1b
  (`s8-acceptor-policy.json`) is approved in batch 73 and lists this hash as its one `approved_records` entry (the
  coordinator's ruling of 2026-12-07). Only `Run`'s start check reads it; `Image` and `Rehearsal` are exempt.

  ```
  {"schema":"vlite.s8-capacity-record/1","measurement_profile_id":"vlite-s8-aca-0p5cpu.1","budget_bytes":1073741824,"overhead_bytes":4194304,"free_reserve_bytes":134217728,"largest_spool_bytes":83886080,"restore_envelope":{"max_database_bytes":67108864,"max_bundle_bytes":16777216,"max_replay_segment_bytes":8388608,"max_restored_bytes":100663296,"additional_peak_bytes":268435456,"additional_peak_inodes":64}}
  ```

  Checked offline at batch 72's line (`35377df5`), on both shells: `Read-VLiteS8CapacityRecord` admits it,
  `Get-VLiteS8ProductTestProfileIds` doesn't list its ID, and `Measure-VLiteS8CapacityBudget` over
  `Get-VLiteS8CapacityRows` binds S8-01 at 791,478,272 bytes, within the 1,073,741,824-byte budget; the two S8-03
  refusal rows need 457,179,136.
- **w0's body is 0.5 vCPU** (`templates.ps1`: `WriterCpu` 0.5, `WriterMemory` 1Gi), as the profile ID says.
  `Assert-VLiteS8CapacityVolume` checks the budget plus the free reserve (1,207,959,552 bytes) and the restore peak plus
  the free reserve (402,653,184 bytes) against the CPU's allotment, 2 GiB at 0.5 vCPU. At 0.25 vCPU the allotment is
  1 GiB, and phase 2 stops after drv's capacity probe with `s8_capacity_refused: budget volume fit`, before any writer.
- **W1a.** Landing batch 72 on HA is the coordinator's W1a approval (decision 35(g), D4). Under the coordinator's
  option 1 (2026-12-06), go-1 carried no `producerPolicyApproval`, so its planned stop was the checkpoint's ("no
  producer policy approval: the foundation is not produced"), and it exercised neither the foundation packet nor the
  checkpoint's retention of the policy, nor the regeneration check. Batch 73 integrates B-POLICY, and go-2 carries
  `producerPolicyApproval`: `path` is W1a's, `src/server/tenant_provisioning/d9_readers/s8-producer-policy.json`
  (`s8-producer-policy.ps1`'s one pin), `commit` is batch 73's landed HA SHA (an ancestor of the go commit, the
  candidate), and `sha256` is those bytes' SHA-256. `Test-VLiteS8Inputs` then requires that document to be the
  running producer's policy, regenerated from the candidate's checkout, right after its hash. With it, the rehearsal
  runs to the foundation's planned stop rather than the checkpoint's, so C3 and C4 run before the campaign; a rehearsal
  is still never evidence. go-2 names Image and Rehearsal only (the coordinator's ruling (b), 2026-12-07): Rehearsal
  with the approval to the CANDIDATE foundation stop, then cleanup and postflight, and no Run, whose composition is
  batch 74's. Batch 74 regenerated W1a with Run's composition (QDW's load list and Run's call site), and batch 75
  regenerated it again after M11 changed `s8-campaign.ps1` (only that blob moved). go-3 (the coordinator's ruling of
  2026-12-09) names Image, Rehearsal and Run. Its Rehearsal and its Run each carry `producerPolicyApproval`: `path` is
  W1a's, `commit` is batch 75's landed HA SHA, and `sha256` is those bytes' SHA-256. Run takes its own run ID
  (ruling 13), and so its own phase 1. It runs only after the coordinator's Q11 checkpoint on that
  Rehearsal, and sends no safety probes (Q11). go-4 (the coordinator's go of 2026-12-09, on batch 76's landed HA SHA)
  names Image, Rehearsal and Run, and carries go-3's pin unchanged: batch 76 changed only QDW's suite, and W1a pins
  QDW's module, not its suite. Its Rehearsal is run A (the coordinator's run-A equivalence ruling), and its Run, run B,
  did not qualify: the campaign refused at its own input check. Batch 78 regenerated W1a after the seed receipt fix
  changed `s8-campaign.ps1` (only that blob moved). go-5 (the coordinator's go of 2026-12-09, on batch 78's landed HA
  SHA) names Image, Rehearsal and Run. Its Run carries `producerPolicyApproval` with `commit` batch 78's landed HA SHA,
  `0a93895b`, and `sha256` those bytes' SHA-256. Its Rehearsal is run A, under the coordinator's RunA ruling: a
  Rehearsal stops at the foundation and never runs the campaign, and the product reads its compiled W1a only on the
  campaign path. Its Run is run C. Batch 80 regenerated W1a after the C4 live-window fix changed nine of the 34 scripts
  it pins, `qualify-disposable-writer.ps1`, `s8-arm-transport.ps1`, `s8-c4-evidence.ps1`, `s8-campaign.ps1`,
  `s8-d9-step.ps1`, `s8-evidence-store.ps1`, `s8-foundation.ps1`, `s8-run-composition.ps1` and `s8-run-mode.ps1` (only
  those blobs moved). go-6 (the coordinator's go of 2026-12-09, on batch 80's landed HA SHA)
  names Image, Rehearsal and Run. Its Run carries `producerPolicyApproval` with `commit` batch 80's landed HA SHA,
  `97ff2e14`, and `sha256` those bytes' SHA-256. Its Rehearsal is run A, under the coordinator's extended RunA ruling,
  final for batch 80 landed at `97ff2e14`. The reason differs from go-5's: batch 80 changes the collector a Rehearsal
  runs, so the extension rests on run D's own phase 2, which re-runs the changed collector before any campaign step
  (`s8-run-mode.ps1:434-436`), with the composition, and so the campaign, only after the foundation's planned stop
  (`:439`, `:452-461`) on the CANDIDATE foundation (`s8-run-composition.ps1:284`); and on the CI child's differential
  replay of run C at `97ff2e14`, which found its packets unchanged. Its Run is run D. Batch 81 regenerated W1a after the
  W7 fix changed three of the 34 scripts it pins, `s8-plan-commands.ps1`, `s8-run-composition.ps1` and `s8-run-mode.ps1`
  (only those blobs moved). go-7 (the coordinator's go of 2026-12-10, on batch 81's landed HA SHA)
  names Image, Rehearsal and Run. Its Run carries `producerPolicyApproval` with `commit` batch 81's landed HA SHA,
  `25367ee5`, and `sha256` those bytes' SHA-256. Its Rehearsal is run A, under the coordinator's extended RunA ruling,
  final for batch 81 landed at `25367ee5`. Batch 81 changes no code a Rehearsal or phase 2 runs: W7's read and publish
  are in Run's composition (`s8-run-composition.ps1:368`, `:395-397`), which Run calls only after phase 2's planned
  stop, on the CANDIDATE foundation (`s8-run-mode.ps1:453-462`), and W7's PUT and readback are admitted only under
  `-Campaign` (`s8-plan-commands.ps1:908`, `:921`). Its Run is run E. Batch 83 regenerated W1a after the per-role
  archive policy and the campaign-driver row changed two of the 34 scripts it pins, `s8-campaign.ps1` and
  `s8-secrets.ps1` (only those blobs moved). go-8 (the coordinator's go of 2026-12-10, on batch 83's landed HA SHA)
  names Image, Rehearsal and Run. Its Run carries `producerPolicyApproval` with `commit` batch 83's landed HA SHA,
  `c3314d01`, and `sha256` those bytes' SHA-256. Its Rehearsal is run A, under the coordinator's extended RunA ruling,
  final for batch 83 landed at `c3314d01`. Batch 83 changes what phase 2 sends only in `archive-policy-g1`'s value, for
  drv and w0, so go-7's conditions (i) and (ii) don't hold for it: the value goes out in drv's and w0's create PUTs and
  in probe 09's re-PUT, drv's seed step reads it, and every w0 start reads and checks it; the ruling rests instead on
  new grounds: the input format, the secret names and files and the body shapes are unchanged; no Rehearsal step judges
  the value's content (seed-publish and each w0 start parse the policy's target as the Target type, which already
  carries and checks the archive target's `client_id`, and compare its location only, and probe 09's re-PUT does not
  depend on the bytes); the policy target's identity is used only by w0's archive runtime, after a claim, which only a
  Run reaches; no product reader compares policy captures across roles; the Run's own phase 2 sends and uses the new
  values before the campaign, and a seed-step refusal there is an unplanned stop, after which Run runs no campaign and
  cleans up; and batch 83's campaign-driver change is judged only in a Run, after phase 2. Its Run is run F.

**The scenario capacity rows** (S2's; the coordinator accepted them on 2026-12-05; readiness section 8, "S per
scenario"). A rehearsal's inputs must stay within the constants the rows assume:
- **The constants** (`s8-scenarios.ps1`): the active window W = 28800 s (protocol section 9's 8 h cap), the shortest
  snapshot interval P_s = 3600 s (`interval_secs`), and the shortest checkpoint interval P_c = 300 s
  (`archive.interval_secs`).
- **The checks.** S2's `mahpate-ha-s2-capacity` (`6895ba6e`) adds them to `-Mode ValidateInputs`, before any Azure
  call. They are not at this base:
  - `limits.activeSeconds` is at most 28800;
  - `interval_secs` is at least 3600;
  - `archive.interval_secs` is at least 300. An absent interval counts as the product's default.

  The record must budget every w0 row, and generation re-checks it.
- **The rows** (S, snapshots, checkpoints, failed appends):
  - S8-01, -02, -03, -04 and -14 are (1, 9, 96, 0): one attempt per w0 volume, with snapshots = 1 + W/P_s and
    checkpoints = W/P_c. 31(c) reclaims each superseded spool.
  - The two S8-03 refusal rows are (0, 0, 0, 0): they refuse in `prepare_image` before any attempt.
- **J** = 250,413,056 B (N = 237, k = 16, 14 rotations). With the fixture record, S8-01 binds at 791,478,272 B, against
  C = 1 GiB.
- **Recompute rule.** If W, P_s or P_c changes, or a row plans failed or unknown snapshots or failed appends, the rows,
  J and the binding row are recomputed. The scenario suite pins all of them, so it fails until they are.

**The baseline.** Phase 1 captures it, from one inventory before its ACR create (`Save-VLiteS8Baseline`,
`vlite.s8-baseline/1`). Its `safety.originalApp` holds the original app's `template` and `configuration` as projection
hashes from the app's exact GET. Phase 2 and postflight accept only the baseline the receipt binds
(`Read-VLiteS8BaselineFile`), and cleanup checks the originals against it before any delete. No one edits it.

**The login.** The run actor is the user's Azure CLI login on this machine, and it runs both phases. Phase 2 checks the
token's `oid`; phase 1 checks no identity, so a different login there would show up only later.

## 3. The sequence

Steps 1 to 3 are offline, and step 5 makes one Azure call, the help capture. `-Mode Image` exists today but refuses
until the go, and `-Mode Postflight` works today. `-Mode Rehearsal` is R2's to add. `-Mode Cleanup` and the
phase-1-only postflight are the CI child's wiring of S3's core (section 1). Each step says what it prints and what it
retains.

1. **Check the checkout.** A clean worktree at the candidate commit (`git status`, `git rev-parse HEAD`). The harness
   refuses a dirty checkout, untracked files included, or a HEAD other than `candidateSha`.
2. **Build the tool.** `qualify-disposable-writer.ps1 -Mode Tool -Manifest <inputs>\s8-inputs.json`. Tool reads only
   `runId` and `candidateSha`, so a draft holding those two is enough. It prints `S8_TOOL_BUILT` and `tools=`, and
   retains `vlite-server-build-<candidateSha>\` beside the manifest.
3. **Plan phase 1.** `-Mode Plan -Manifest <inputs>\s8-image-inputs.json`. It prints `S8_PLAN`, the canonical image plan
   and `commands=`. Check that every `az` command names the pinned subscription, and that the only resource is the run
   ACR, `vhas8<runId>acr`.
4. **Phase 1.** First the environment preflight (below). Then `-Mode Image -Manifest <inputs>\s8-image-inputs.json
   -AttestExclusiveResourceGroup`, with its output paths (R2), each a file directly in `<inputs>`, the run's private
   folder (lane 1, F4). It refuses without the attestation, and until the go's commit unlocks it (rulings 1 and 6), then
   refuses a folder that isn't the run's private folder, or an output outside it, before any build or Azure call.
   `Invoke-VLiteS8ImagePhase`, in order:
   - it validates and plans, then takes one inventory and writes the baseline;
   - it creates the ACR (`Invoke-VLiteS8Create`): an exact-absence GET, then `Planned` and `Dispatched` in the ledger,
     a PUT with `If-None-Match: *`, the readback, and `Confirmed`;
   - it builds (`Invoke-VLiteS8ImageBuild`): an `az acr run` of the candidate's BuildKit task
     `deploy/azure-container-apps/ha/s8-image-build.yaml` over a detached worktree of `candidateSha`, with
     `--set tag=<candidateSha>` and `--no-logs`. The task builds `vlite-s8:<candidateSha>` from `Dockerfile`, target
     `api`, `linux/amd64`, with `DOCKER_BUILDKIT=1` and decision 20(b)'s two build arguments (`VLITE_IMAGE_TESTS=0`,
     then `VLITE_IMAGE_BINS=shipped`), then pushes it. The build refuses unless the worktree's task is the one
     `Get-VLiteS8ImageBuildTask` generates, byte for byte. The run must report `Succeeded` and exactly the pushed image
     (batch 72c, below);
   - it reads the digest (`az acr repository show`) and the binary's hash (`az acr run`, then `az acr task logs`, read
     again until the run's log is complete, which must hold exactly one `VLITE_S8_BINARY_SHA256=` line);
   - it writes the receipt (`vlite.s8-image-receipt/3`), canonical and create-new.

   It retains phase 1's ledger, the baseline and the receipt. It leaves the ACR, holding one image, in Azure; phase 2's
   cleanup deletes it. If the run stops before phase 2 imports the ACR, `-Mode Cleanup` settles from phase 1's ledger,
   and the phase-1-only postflight checks the group against the receipt and the baseline (ruling 5).
5. **Capture the help, then finish `s8-inputs`.**
   - Capture `configurations.localImageHelp` from the built image: `az acr run --subscription <pinned>` against the
     receipt's digest, never the tag, running `--help` on the image's entrypoint. Read its output with
     `az acr task logs`, again until the run's log is complete (batch 72c). No local Docker is used (ruling 9). The CI
     child's `Invoke-VLiteS8ImageHelp`
     (`s8-image-help.ps1`, not at this base) does it inside `Invoke-VLiteS8ImagePhase`, after the receipt, and
     `-Mode Image` writes it to its `-HelpOut` path beside the `-Receipt` path.
   - Fill `image` from phase 1: `reference` and `receipt` from the receipt, and, since version 8, `phase1Inputs`. Then
     write a fresh `createdAt`.
   - `-Mode ValidateInputs` prints `S8_INPUTS_VALID`.
   - `-Mode Plan` prints `S8_PLAN`, the plan, `commands=` and `scenarios=`. Check the commands
     (`Get-VLiteS8PhaseTwoCommands`, admitted by `Assert-VLiteS8CommandScope`): phase 2's, the request steps' (which
     the rehearsal never runs), then cleanup's and postflight's. The plan holds `runActor` and
     `logWorkspaceCustomerId`, so its output goes to the evidence directory only.
6. **Phase 2, to its planned stop.** The environment preflight again (below), then `-Mode Rehearsal -Manifest
   <inputs>\s8-inputs.json -AttestExclusiveResourceGroup`. It refuses without the attestation, and until the go's
   commit unlocks it (rulings 1, 2 and 6). At each step boundary R2's `-StepGate` hook checks the time since phase 1's
   baseline capture (`capturedAtUtc`) against `limits.activeSeconds` (ruling 12). `Invoke-VLiteS8PhaseTwo` prints
   nothing; it fills its result as it goes. In order, with each pending slice named at the step it adds:
   1. the inputs and the policy gate, the plan, the ledger path (it must not exist), and `gateway-keygen`, locally
      (`Invoke-VLiteS8GatewayKeygen`);
   2. the start check (`Start-VLiteS8PhaseTwo`): one inventory equals the baseline plus exactly the tagged run ACR;
   3. the run actor (`$script:VLiteS8ActorProbe`);
   4. before any write: the Log Analytics preflight (`Test-VLiteS8LogPreflight`), then the core quota
      (`Test-VLiteS8EnvironmentCapacity`);
   5. the run's resources (`Invoke-VLiteS8Provision`): the ACR, imported into phase 2's ledger
      (`Import-VLiteS8Registry`), three identities, the account, four containers and the grants of
      `$script:VLiteS8GrantMatrix`;
   6. the apps and drv (`Invoke-VLiteS8ProvisionApps`). With the capacity pipeline, drv comes first and runs its one
      probe execution before any writer, the capacity file is admitted, and then w0 and gw follow (readiness
      section 8, the F2d rulings);
   7. the evidence readiness probe, then the preflight's evidence, published create-only and read back;
   8. the floor: the seed starts no earlier than 600 s after drv's last grant;
   9. the `seed` step, then the `binding` step, then N5's `control` step. The binding's four marker lines are read
      through Log Analytics. Each step's job is created, started once, read to its end and deleted;
   10. the request jobs (`Invoke-VLiteS8RequestJobs`): one per planned (step, n) in HW4's table, never started;
   11. the checkpoint (`Invoke-VLiteS8Checkpoint`): the identities' fresh GETs, the seed objects, the ledger's bytes,
       and the policy document when there is an approval. Then C3's platform check (`Get-VLiteS8FoundationPlatform`),
       in a rehearsal too, over the admitted capacity file. Without the capacity pipeline it stops here with
       `$script:VLiteS8CapacityMissing`, an unplanned stop (section 1). Without an approval, D4's planned stop
       (`$script:VLiteS8NoPolicyCheckpoint`) follows;
   12. C4's GET-only collection (`Invoke-VLiteS8C4Collect`) and its evaluation (`Test-VLiteS8C4`), with or without an
       approval, so that rows (c) and (d) are observed (ruling 10). Without an approval, R2a runs them after D4's stop,
       over `New-VLiteS8FoundationExpected`, outside `Invoke-VLiteS8PhaseTwo`. With one, C3's foundation packet is made
       from them. A refusal or a finding here is an unplanned stop; otherwise the planned stop stands.

   It writes its result create-only to the evidence directory and prints the result's SHA-256 (ruling 7). It retains
   phase 2's ledger. Under `s8/objects/` in `s8-evidence` it retains the preflight's objects, the binding read's query
   and response, and the checkpoint's objects.
7. **The safety probes, after the planned stop only.** R2's, before cleanup (ruling 3). After an unplanned stop no
   probe runs, and the run goes straight to step 8. This placement supersedes R1's line in `dd009-s8-safety.md` that
   the rehearsal stops at the evidence readiness probe, before any driver step. Two coordinator rulings since then need
   driver executions: foundation ruling (i), which takes the rehearsal to the checkpoint, and the record of the
   capacity probe's filesystem.
   - Each ARM type is probed on one run-owned target (`Get-VLiteS8SafetyProbeTargets`), with the kinds `IfNoneMatch`
     and `IfMatch` (`Invoke-VLiteS8SafetyProbe`). Each probe keeps a record (`vlite.s8-safety-probe/4`), which names
     where its two readbacks differ, paths only (`changedPaths`, M10; `dd009-s8-safety.md`).
   - They run only under an eligibility issued at this stop after a clean C4 (`New-VLiteS8ProbeEligibility`), and
     each target passes the run's step gate first (`TargetGate`; `dd009-s8-safety.md`, "R2b live-safety fixes").
   - A probe whose PUT changed its target beyond its provider's stamps (`not honoured with effect`) writes its record
     first, then stops with `s8_probe_stop`. An unknown outcome (a 2xx whose operation is not known to have succeeded
     included) and a PUT exception also stop the probes after the record. Every such stop still goes on to step 8.
     A 2xx that changed nothing else is recorded `ignored`, and the probing goes on: live, no provider honoured either
     header (batch 73, the shape probe's M6; `dd009-s8-safety.md`, "Live shape probe fixes").
8. **Export, then clean up.** `Rehearsal` does both after its probes, or straight after an unplanned stop (rulings 2
   and 3). `-Mode Cleanup` does the same when `Rehearsal` can't finish, and after a phase-1-only stop. Both call S3's
   `Invoke-VLiteS8Cleanup` over the files, which settles from whichever ledger exists, phase 1's or phase 2's, and runs
   `Resolve-VLiteS8Operation` for `Unknown` and `Dispatched` records (ruling 5; `dd009-s8-cleanup.md`).
   - The export comes first, exactly when `Test-VLiteS8EvidenceExportRequired` holds over the run folder: once the run
     actor's grant on `s8-evidence` read back proved. The CI child's exporter (`Export-VLiteS8Evidence`) copies
     `s8-evidence` into `export-<k>` in the run folder, with a manifest and its SHA-256 (ruling 4), and cleanup checks
     that export as a whole. Otherwise nothing could have written the container, and cleanup keeps a create-only local
     export of the ledger, baseline and receipt instead. Either one stands for `evidenceExported` and
     `evidenceManifestSha256`. Cleanup deletes the container and the account.
   - `processesStopped` and `handlesClosed` are the caller's observations. R2a gives them only once every recorded
     execution has ended; otherwise cleanup refuses, and the operator settles the run with `-Mode Cleanup`.
     `pinsSettled` is derived: the plan has no reader (decision 32).
   - Then `Remove-VLiteS8Run`, over a fresh read of the ledger, with `operationsSettled` from the resolved ledger: every
     record `Confirmed` or `Absent`, none foreign, all bound to the plan. First the originals must still match the
     baseline (`Assert-VLiteS8BaselineUnchanged`). Then it deletes by rank (`Get-VLiteS8CleanupRank`): grants, jobs (a
     step job a stop left mid-step, N5's included), apps, identities, containers, the registry and the account. Each
     delete is by exact ID, after its dependents read absent.
9. **Postflight**, in its own mode. After phase 2's cleanup: `-Mode Postflight -Manifest <inputs>\s8-inputs.json
   -Ledger <phase-2 ledger> -Baseline <phase-1 baseline>`. It prints `S8_POSTFLIGHT_CLEAN`, `qualification=INCOMPLETE`,
   `azureCalls=<n>`, `reasons=[]` and `postflight={"managedGroups":1,"resources":7,"roleAssignments":0,"tagged":0}`. It
   re-hashes the manifest's records, so they stay in place until then. After a phase-1-only stop, the phase-1-only
   postflight checks the group against the receipt and the baseline (ruling 5).
10. **The safety table and the report.**
    - `ConvertTo-VLiteS8SafetyTableRows` turns the ledgers and the probe records into the safety table's rows. Each cell
      reads `rehearsal: <value>` or stays `unverified (offline)`. Cleanup's DELETEs fill the last two columns.
    - Send the coordinator section 4's record.

### The image build under BuildKit (batch 72c)

go-1's first Image (run `3f39fdd895da`, 2026-12-07) stopped when ACR run `cc1` failed at Dockerfile step 28 of 47 with
"the --mount option requires BuildKit". The Dockerfile has been BuildKit-only since `dbc52167`: its
`# syntax=docker/dockerfile:1` directive, its `RUN --mount=type=cache` mounts, and `ARG TARGETARCH`, whose `*)` branch
exits on the empty value the classic builder leaves. `az acr build` is a quick task and builds with the classic builder,
and none of its options changes that. So phase 1 builds the way `measure-gateway.ps1` builds `gateway-measure`
(`gateway-build.yaml`, whose live build `cc1` succeeded from `1fa98c5c` on 2026-11-21,
`deploy/azure-container-apps/ha/measure.md:375-380`): an `az acr run` of a task whose build step sets
`DOCKER_BUILDKIT=1`. That is how the ACR Tasks YAML reference's `build` section enables BuildKit ("Add environment
variable `DOCKER_BUILDKIT=1` in yaml file to enable `buildkit`").
- **The task is a file of the candidate.** It lives at `deploy/azure-container-apps/ha/s8-image-build.yaml`, and
  `.gitattributes` keeps it LF in every checkout. `Get-VLiteS8ImageBuildTask` generates the same bytes from the plan:
  - the build of `{{.Run.Registry}}/vlite-s8:{{.Values.tag}}` with `--platform linux/amd64 --target api --build-arg
    VLITE_IMAGE_TESTS=0 --build-arg VLITE_IMAGE_BINS=shipped --file Dockerfile .`, with `env: [DOCKER_BUILDKIT=1]` and
    `timeout: 14400`;
  - then the push of that image.
  
  The tag is the candidate's SHA, which a committed file can't name, so it passes as `--set tag=<candidateSha>`.
  `Assert-VLiteS8ImageBuildTask` refuses the build unless the worktree's file is the generated task, byte for byte.
- **Why a committed file, not a generated one like the help's.** In azure-cli 2.94.0
  (`src/azure-cli/azure/cli/command_modules/acr`), `acr_run` sends `FileTaskRunRequest(task_file_path=file)` whenever
  there's a source context, and the service reads that path inside the uploaded context (`run.py:73-88`). Only the
  context-free branch reads a local task file (`run.py:89-105`, through `get_yaml_template` at `_utils.py:248-281`).
  That branch is the one the help and binary-hash runs take, with `/dev/null`.
- **The context is packed as `acr build` packs it.** Both commands go through the same packing code:
  - `acr_run` calls `prepare_source_location` (`run.py:55-56`). For a local directory, that defaults the Dockerfile to
    `<context>/Dockerfile` (`_utils.py:467-472`) and calls `upload_source_code` (`_utils.py:485-487`).
  - `acr build` calls the same function (`build.py:72-75`).
  - `upload_source_code` (`_archive_utils.py:20-30`) calls `_pack_source_code` (`:63-119`), which loads
    `<context>/.dockerignore` (`:66`, `:157-190`) and applies it to every entry (`:72-101`). It also always drops VCS
    names (`:67`, `:74-76`) and `.venv` (`:70`, `:79-81`).
  - The one difference is how the Dockerfile is added again: `acr build` adds it as `<uuid>_Dockerfile`
    (`build.py:69-70`, `:76-78`), while `acr run` adds it under its own name (`_archive_utils.py:113-119` with
    `_utils.py:478-481`).
  
  The repository's `.dockerignore` excludes everything (`:1`) and admits `deploy/` and `deploy/**` again (`:18-19`), and
  no later line names anything under `deploy/`. az applies the file's later lines first (`_archive_utils.py:187-188`,
  `IgnoreRule` at `:122-154`), so the task is uploaded with the context.
- **What `--target api` builds under BuildKit** (accepted by the coordinator, 2026-12-07). BuildKit builds only the
  target's chain: `source`, `build`, `runtime`, `api`.
  - The `build` stage runs no tests (`VLITE_IMAGE_TESTS=0`) and release-builds only the five binaries the image copies
    (`VLITE_IMAGE_BINS=shipped`), with the same features (decision 20(b) as amended, below).
  - The separate nextest `test` stage isn't built. The classic builder would have built it, since it builds every stage
    before the target. CI's BuildKit builds of `--target api` skip it the same way.
- **Decision 20(b) as amended** (the coordinator, 2026-12-07). The coordinator's ACR trial (record
  `Q:\vlite-s8-runs\trial-acr-45bec5b3\trial.txt`) ran this task on a byte-exact LF worktree of `45bec5b3`:
  - the trial's `cc1`, with the Dockerfile's defaults, was OOM-killed after 41m54s: rustc compiling `vlite (lib test)`
    for the build stage's in-image `cargo test` got SIGKILL on ACR's default agent (`agentConfiguration.cpu = 2`).
    `az acr run` offers no larger agent short of a Premium registry's agent pool.
  - the trial's `cc4`, with `--build-arg VLITE_IMAGE_TESTS=0 --build-arg VLITE_IMAGE_BINS=shipped`, succeeded in
    13m22s. Its printed `outputImages` held exactly one entry, equal to `az acr repository show`'s digest, so the
    build's push check holds for `az acr run` as written.

  So the S8 image builds with exactly those two arguments, in that order. They are CI's docker-job settings
  (`.github/workflows/ci.yml:409-410`) and the release-publishing settings (`Dockerfile:50-53`). The suite runs
  natively and in the docker job's `test` target at the exact candidate SHA, and green CI on that SHA precedes every
  go. The plan carries them (`$script:VLiteS8ImageBuildArgs`), the generated task and the committed file pass them, the
  receipt records them as `buildArgs`, and phase 2 admits exactly that ordered pair. Each argument dropped, altered or
  reordered is a mutant the W7 lane kills.
- **A log is read until it is complete** (the coordinator's ruling 2, 2026-12-07). In the trial, `cc5`'s binary-hash
  run succeeded, but the immediate `az acr task logs` printed nothing with exit 0, which `Read-VLiteS8BinaryHash`
  refuses; a read seconds later held the marker. ACR ends a run's log with its whole line `Run ID: <run ID> was
  successful after <duration>` (the trial's `3s`, `5s` and `6s`; the trial's `cc1` failure ended `failed after
  41m54s`). So:
  - `Read-VLiteS8CompleteTaskLog` reads the log raw, at most 12 times, 15 seconds apart, until it holds that whole line,
    ordinal, anchored and naming the run. Only that complete log is parsed, by the binary hash's reader and by the
    help's. A logs command that fails still refuses at once. A log that never completes refuses with `az acr task logs
    did not return the run's complete log in 12 reads, 15 seconds apart; the run refuses`.
  - Batch 73 widened the bound from 6 reads 10 seconds apart (the coordinator's ruling after go-1b, 2026-12-08). go-1b's
    hash and help logs were complete on the first read, 22.8 to 24.9 seconds after their runs ended, but the 72c trial
    needed about 2m20s after its run's end, at or past the old window. Reading still stops at the first complete log;
    a log that never completes now refuses after about 4.5 minutes, where the cost of a refusal is a rebuilt image.
  - A binary-hash or help run that did not succeed refuses before its log is read, so it never waits out the bound.
  - Phase 1's command list prints each log read once, with that bounded read as its `when`, and
    `Assert-VLiteS8CommandScope` refuses an `acr task logs` command listed any other way.
- **The receipt keeps its schema** (`vlite.s8-image-receipt/3`). Its `buildRunId` is the `az acr run`'s run ID, and the
  run's printed `outputImages` must hold exactly the pushed image that `az acr repository show` reads back. Its
  `buildArgs` is now the ordered pair above. The v3 golden vector keeps its empty list as a format vector, which phase 2
  now refuses.

### The environment preflight (batch 73)

go-1's first Image (run `3f39fdd895da`, 2026-12-07) refused before any write with `ARM list failed: HTTP 409
ContainerAppEnvironmentNeedsReactivation`. The qual environment had gone inactive, and its `httpRouteConfigs` list, one
of the inventory's reads (`s8-arm-transport.ps1:158`, refused at `:237`), answered 409. That fail-closed refusal is
right, and the harness keeps it. Phase 1's baseline also refuses any route on the environment
(`qualify-disposable-writer.ps1:1614`, "baseline environment HTTP routes present"). So the operator checks the
environment before step 4, and again before step 6 (the coordinator's rulings, 2026-12-07):

1. **Read the list.** `az rest` GET of `<environmentId>/httpRouteConfigs?api-version=2026-07-01`, the harness's own
   path, whose URL names the pinned subscription. A 200 whose body is exactly an empty `value` array passes. Any route
   stops the run for the coordinator, and so does any other answer except the 409 below.
2. **On `409 ContainerAppEnvironmentNeedsReactivation`, reactivate with a throwaway app.** This is an operational step
   the coordinator approved, outside the ledger and never evidence. Every command and its raw output goes in
   `checks/reactivation*.txt` in the run folder, with its SHA-256 in the run's notes.
   - **Before anything is created**, save the inventory: every resource ID and type in the group, the role assignments
     at and below it, the `ME_` managed group, and the environment's GET.
   - **Create** `vha-react-<8 hex>`:
     - with `az containerapp create`, in the pinned subscription and group, on the environment's full resource ID;
     - from `mcr.microsoft.com/k8se/quickstart:latest`, a public pull with no registry credentials;
     - 0.25 vCPU, 0.5Gi, `--min-replicas 1 --max-replicas 1`;
     - with no ingress, identity or secret, and tagged `vliteMeasurement=reactivation-<runId>`.

     Nothing else: no `az containerapp up`, and no workspace or environment option beyond the ID.
   - **Judge the app by its ARM state, not az's exit code**, within a bound: `provisioningState` `Succeeded`, a non-null
     `latestReadyRevisionName`, and `runningStatus` `Running`. That proves the app's ARM state, not a started replica
     (go-1b met all three with no replica running), so record the revision's `runningState` and replicas from its GET.
   - **Confirm** that the list answers 200 with an empty `value` array, polling for at most 15 minutes.
   - **Remove** the app by its exact ID, and read its GET until 404.
   - **Take the inventory again.** It must equal the before-state ID for ID: the originals, nothing tagged, no role
     assignment at or below the group, one `ME_` group, and no new workspace or other resource. The list must still be
     exactly `{"value": []}`.
   - **Stop and report to the coordinator, running no phase,** if:
     - the create or the delete fails;
     - the app never meets that judge;
     - the list never answers an empty 200;
     - or anything else appears or changes.

     If the app's revision fails, the report carries its activity-log entry, the environment's system logs if any, and
     what the app pulled. The environment is VNet-integrated, so the report must tell an egress or pull failure apart
     from an environment fault.
3. **Before step 6, the same check again.** The environment can go inactive again while phase 1 builds, as go-1's did. A
   409 there runs the same procedure, recorded in `checks/reactivation-2.txt`, and a route stops the run.

go-1's first reactivation (`checks/reactivation.txt`) judged the create by az's exit code. Its app's revision ended
`Failed` (`ContainerAppOperationError`, 17:45:08Z), though the list then answered `{"value": []}`. The coordinator let it
stand as a recorded operational step with that gap, and ruled the judge above for every later one. A later probe app on
the same environment reached `Succeeded`, `Running` and healthy in 63 s, so the coordinator judged go-1's failure a race
with the environment's wake, not egress.

## 4. What to record

Each item is recorded whether or not it matches. "Flag" means a message to the coordinator before anything else is
changed.

| Item | Source | Expected | If not |
|---|---|---|---|
| (a) The filesystem under `/data` | The capacity probe's line (`vlite.writer-image-measurement/1`): `platform.filesystem` and `volume.measured`. | `ext4`, as S2 measured on 2026-12-04 on the reused environment at 0.5 vCPU: `/data` is `/dev/sda2`, ext4 (statfs `0xef53`), while `/` is overlay. `measured` reads `parent`, since the writer root doesn't exist yet on a fresh EmptyDir. | `overlay`: C3's platform check stops the run at the checkpoint (the coordinator's foundation ruling (i)). Flag. S2's opt-in `st_dev` mount-point check is the fallback. Another spelling, or `root`: record it and flag; the harness's own checks decide whether the run goes on. |
| (b) The volume's counts | The same line: `total_bytes`, `available_bytes`, `total_inodes` and `available_inodes`. | The node's disk, shared with the overlay's upper layer: S2 saw about 14.9 GB available. Microsoft documents 2 GiB in all at 0.5 vCPU (readiness section 8). | Record them; never pin them. If the admission refuses (`s8_capacity_refused: <rule>`), stop and flag. |
| (c) The original app | C4's GET-only collection, with or without an approval (ruling 10): the apps list's template for the original app, against its exact GET's, which the baseline projected; and the original's image, against the run's digest. | The templates are equal. The images differ, since the run's registry is new; with C3's N2 fix that is no finding. | The templates differ: with an approval, the foundation refuses `c4_template_drift` on the original. Record both projections' hashes and flag. `c4_image_drift` on the original means the candidate lacks N2's fix: flag. |
| (d) ARM's spelling of listed IDs | The same collection: the list responses' IDs. | Lists may spell `resourcegroups` and lower-case provider namespaces. The inventory's prefix checks ignore case (`Get-VLiteS8ArmInventory`). C3's spelling fix respells each listed ID before C4's per-ID scans check it. | Record the spellings seen as patterns, never as IDs. `s8_c4_refused: path-id` means the candidate lacks the spelling fix. Either way the stop is unplanned: flag. |
| (e) Log Analytics | The preflight's record; the binding read's `attempts`, `delaySeconds` and `maxDelaySeconds`. | The preflight passes. The binding's lines are `Found` within the read's 60 GETs, 15 s apart; the coordinator's earlier probe saw rows after 296 s. | The preflight refuses before any write (`$script:VLiteS8LogAccessRefusal`); a `Pending` read stops before the checkpoint (`$script:VLiteS8BindingPending`). Record the delays either way, and flag. |
| (f) The core quota | `Test-VLiteS8EnvironmentCapacity`: `quota`, `limit`, `currentValue` and `demand` (`Get-VLiteS8CapacityDemand`). | `limit - currentValue >= demand` for `ManagedEnvironmentConsumptionCores`. | Phase 2 does not start. Flag. Never raise the quota or shrink the demand inside the run. |
| (g) Duration and cost | Each ledger operation's `startedAtUtc` and `endedAtUtc`; the baseline's `capturedAtUtc`; the receipt's `builtAt`; the drv-grant and readiness waits; each phase's wall-clock start and end; the subscription's cost records once billing catches up. The harness keeps no execution start and end times, so record them from each execution's readback. | Within protocol section 9's caps (ruling 12): `limits.activeSeconds` 28800 (8 hours), `limits.cleanupSeconds` 7200 (2 hours) and `limits.costUsd` 50. R2's `-StepGate` checks the time since phase 1's `capturedAtUtc` against `activeSeconds` at each step boundary; the operator watches the cost. | A breach stops new work and keeps cleanup's allowance. Flag. |
| (h) The foundation | C3's packet: its `result` (`CANDIDATE`, `REFUSED` or `INCOMPLETE`), its finding codes, and the number of rows in the protected `bypass.json`. | `CANDIDATE`, with no finding. | `REFUSED` or `INCOMPLETE`: stop, and record the codes. The bypass rows' principals stay in `bypass.json`, outside the repo; only the count is reported. `Format-VLiteS8C4Summary` prints `bypass_nonempty`, not a count. |
| (i) The log channel's assumed facts | `s8-log-channel.ps1`'s ASSUMED constants, which readiness section 4 lists for the first rehearsal to confirm: the execution suffix's grammar, the replica names, the GET URL's bound, `take 0` listing the columns, ingestion within the read's bound, a whole line of at most 16384 printable ASCII characters, and 300 s of clock skew. | Each holds. | Record which doesn't, and flag. |
| (j) The safety table | The probe records and the ledgers, through `ConvertTo-VLiteS8SafetyTableRows`. | Each probe ends `honoured`, `ignored` or `inconclusive` (a role assignment's `answer`). The shape probe saw every provider ignore both headers, so expect `ignored`. | `not honoured with effect`: `s8_probe_stop`, then cleanup and postflight. Flag. |
| (k) The image | The receipt: `digest`, `binary_sha256`, `buildRunId` and `builtAt`. | The build reports `Succeeded`, and the hash run's complete log (batch 72c: read again until it holds the run's whole completion line; batch 73: at most 12 reads, 15 seconds apart) holds one `VLITE_S8_BINARY_SHA256=` line. | Phase 1 stops. `-Mode Cleanup` settles from phase 1's ledger, then the phase-1-only postflight runs (ruling 5). Flag. |
| (l) The writers | w0's and gw's revision and replica state, read only through the pinned subscription. | Running. | Record and flag. The harness doesn't stop on it. |
| (m) Postflight | `postflight=`. | `{"managedGroups":1,"resources":7,"roleAssignments":0,"tagged":0}`. | Nothing is deleted by hand outside the ledger. Flag. |

## 5. N5's rulings for the rehearsal

N5 is the `control` step. It is not `dd009-seed-publish.md`'s N5, which is authority recreation. The rulings:
- The step runs the product's `control-state publish` and publishes control-state generation 1. The order is seed,
  binding, control, then the request jobs (the coordinator's N5 ruling (a)): generation 1 must exist before the first
  transfer (`xfer`). The `binding` step doesn't read it. campaign-binding takes `scope.operations` from the control
  target's document (`operations_scope`), and its reads are the authority record, the WP-B1 chain's authorization
  object, `seed-intent.json` and `seed-receipt.json`.
- It publishes from an empty, private admin directory on its own job's EmptyDir, not from the image's `/admin`, which
  `binding` uses.
- It passes no `--directory-file`, which would otherwise supply the tenant routes.
- Per-run generated tenant and credential material is the campaign's, not the rehearsal's.

## 6. Stop rules

- **Any refusal stops the run.** No step is retried by hand, and nothing resumes: phase 2 refuses to resume app
  creation ("clean up and rerun"). A step's own retries are the harness's, never the operator's.
- **Every stop ends in cleanup and postflight, from the command line.** `Invoke-VLiteS8PhaseTwo` stops by throwing and
  cleans up nothing itself. So after any stop, section 3's steps 8 and 9 follow in order: export, clean up, then
  postflight. `Rehearsal` goes on to them itself; when it can't, `-Mode Cleanup` does, and nothing is dot-sourced
  (ruling 5). The safety probes (step 7) run only after a planned stop; after an unplanned one, none runs (ruling 3).
- **Phase 2's pinned stops.** The start check (`Assert-VLiteS8PhaseTwoStart`), the run actor ("the authenticated run
  actor is not the plan's runActor"), the preflight (`$script:VLiteS8LogAccessRefusal`), the quota (each refusal
  ends "phase 2 does not start"), a create that isn't `Confirmed`, a job create Failed three times,
  `$script:VLiteS8EvidenceNotReady`, `$script:VLiteS8PreflightEvidenceRefusal`, `$script:VLiteS8SeedStop`,
  `$script:VLiteS8BindingStop`, `$script:VLiteS8BindingPending`, N5's `$script:VLiteS8ControlStop`, the checkpoint's
  (`$script:VLiteS8RequestJobsMissing`, `$script:VLiteS8IncarnationRefusal`, `s8_evidence_refused: <rule>`), the
  capacity admission's (`s8_capacity_refused: <rule>`), C3's platform check (`$script:VLiteS8CapacityMissing`,
  `$script:VLiteS8PlatformRefusal`, `$script:VLiteS8OverlayRefusal`, `$script:VLiteS8PlatformBinaryRefusal`) and
  packet, C4's collection (`s8_c4_refused: <rule>`, or a finding), and the elapsed-time check (ruling 12). The ledger
  gets no stop record; the stop is the thrown message, so the runner keeps it in the evidence directory.
- **Stops that leave something by design.** An `Unknown` create is never retried. A driver job judged foreign is not
  deleted. A job whose readback differs from its admitted body is left for cleanup. Cleanup and a person settle each.
- **A stop before phase 2's first write** (the start check, the actor, the preflight or the quota) leaves only phase
  1's ACR. `-Mode Cleanup` deletes it under phase 1's plan, ledger and baseline, and the phase-1-only postflight checks
  the group against the receipt and the baseline (ruling 5).
- **When cleanup refuses** (`pending/Unknown/unresolved or foreign ledger; refusing cleanup`, or a foreign resource):
  stop. Never delete by tag or query, never delete the group, and never touch an original. The coordinator arranges a
  scoped disposition (protocol section 9).
- **An interrupted run.** Phase 2 is not restarted. `-Mode Cleanup` settles it from the ledger that exists (ruling 5):
  1. it re-reads the ledger (`Read-VLiteS8Ledger`). A torn last line refuses ("ledger ends with a torn record;
     reconcile it by hand"), and a person reconciles it;
  2. it settles each `Unknown` or `Dispatched` create with `Resolve-VLiteS8Operation`. One that reads absent settles
     only when no PUT left the process, or on the operator's `-AttestAbsent <op>` once ARM's activity log shows no
     create of it took effect: neither a bare 404 nor a failed or unanswered operation can exclude a delayed create
     (`dd009-s8-cleanup.md`);
  3. it cleans up with a fresh transport and a new ledger writer. An interrupted delete settles through its saved
     operation and an exact GET (`Confirm-VLiteS8Deletion`, `Resolve-VLiteS8Operation -ForDeleteReconciliation`).
     Its refusals stop for a person: "ARM delete operation Failed and the resource is absent: ambiguous; refusing",
     "delete acceptance not durably recorded; bare 404 cannot settle an unknown operation", and "interrupted
     failed-job deletion is still present; no delete replay or re-create; reconcile by hand";
  4. it reads every `Absent` record again, and one that reads present refuses (`<op> was settled Absent but reads
     present`), so a create that appeared after its settlement never passes as done.

  Postflight follows.
- **A cost or time breach** stops new work and keeps cleanup's allowance (ruling 12; protocol section 9).
- **A rerun** follows a clean postflight, always with a new run ID (ruling 13), new ledger files and a fresh
  `createdAt`. The seed's ID and the grants' names derive from the run ID (readiness, sections 1 and 8), so a reused
  one could collide with a deleted assignment's name, a soft delete or propagation lag.

## 7. Evidence handling

**Where.** The run's private folder: a directory on Q:, outside every checkout, one folder per run ID. Its ACL is
owner-only, with no inheritance (ruling 11; `retention.location` and `retention.acl`). It holds:
- the two input manifests and their records, and the Tool build;
- phase 1's ledger, baseline and receipt, and phase 2's ledger;
- each mode's printed output, and the thrown message of any stop;
- phase 2's result, written create-only, with its printed SHA-256 (ruling 7), the capacity probe's line and the
  capacity file;
- the export of `s8-evidence` (`s8/objects/<sha256>`, and its manifest with its SHA-256);
- the safety probe records;
- C4's GET-only collection, and, with an approval, the foundation packet and the protected `bypass.json`;
- the run actor's object ID, which stays here only (ruling 14);
- section 4's record.

**How long.** 30 days (`retention.durationDays`), with mahpate as `retention.reviewer` (ruling 11). This is the
readiness doc's retention record (section 1, "Retention and approvals"). Since a rehearsal is never S8 evidence, the
campaign reuses none of it.

**Never in Git.** These items stay in the evidence directory and never reach a commit, a PR or a message:
- `runActor.objectId`;
- the identities' principal and client IDs, which the ledger and the checkpoint's objects carry;
- C4's collected responses and the protected `bypass.json`, which name principals;
- `logWorkspaceCustomerId`, which the preflight's record and Plan's output carry;
- every token. The harness never prints one;
- the gateway seed, which lives in memory and in gw's PUT body only;
- secret values. The bodies carry secret names only.

Plan's output, phase 2's result and the ledger all hold some of these, so none is pasted into a doc. What may go into
Git, through the CI child's readiness doc, is free of them: the safety table's cells, the filesystem's spelling, the
counts, the durations and the outcome and finding codes. The workspace keeps its own log rows under its own retention,
which the rehearsal doesn't change.

## 8. The coordinator's rulings (2026-12-05)

The first version of this plan (`08937cd2`) listed 14 open questions, and `0381d432` added a 15th from the pool's gap
audit (`347bd129`). The coordinator ruled on each; the CI child builds them into R2, and the sections above follow them.

1. **The go.** A coordinator-reviewed commit unlocks `-Mode Rehearsal` and `-Mode Image`. It names one candidate commit
   and expires 72 hours after its commit time. `Run` keeps `$script:VLiteS8LiveRefusal` until the campaign's go, and
   the suite's wording pins change in that same commit (section 1, "The go").
2. **The modes.** Phase 1 stays `-Mode Image`. `-Mode Rehearsal` covers phase 2 to its planned stop, then the probes,
   the export and cleanup. `-Mode Postflight` stays its own mode.
3. **The probes.** They run after the planned stop and before cleanup. After an unplanned stop no probe runs: the run
   goes straight to the export, cleanup and postflight. This supersedes R1's line in `dd009-s8-safety.md`.
4. **The exporter.** The CI child owns it, as a new file with its own suite. It may go to the pool with an exclusive
   scope and a full-SHA base. R2 calls it before cleanup.
5. **Cleanup.** One `-Mode Cleanup` settles from whichever ledger exists, phase 1's or phase 2's, including
   `Resolve-VLiteS8Operation` for `Unknown` and `Dispatched` records. A phase-1-only `Postflight` checks the group
   against the receipt and the baseline. Every stop has a command-line path to cleanup and postflight, and nothing is
   dot-sourced.
6. **The attestation.** `-AttestExclusiveResourceGroup` is carried into the plan, so the ledger reads `true`. `Image`
   and `Rehearsal` refuse without it.
7. **Phase 2's result.** It is written create-only to the evidence directory, and its SHA-256 is printed.
8. **The campaign's records.** A rehearsal carries them, as at the candidate commit.
9. **`localImageHelp`.** It is captured with `az acr run --subscription <pinned>` against the receipt's digest, never
   the tag, running `--help` on the image's entrypoint, and read with `az acr task logs`. No local Docker is used.
10. **C4 without an approval.** The GET-only collection runs anyway, to observe the template comparison and the ID
    spellings (the coordinator's N2, N3 and the spelling fix).
11. **Retention.** `location`: a private directory on Q:, outside every checkout, one folder per run ID.
    `durationDays`: 30. `acl`: owner-only, with no inheritance. `reviewer`: mahpate.
12. **Caps.** Protocol section 9's: USD 50, 8 hours active and 2 hours for cleanup. R2 checks the elapsed time against
    `activeSeconds` before each new step. A breach stops new work and keeps cleanup's allowance. The operator watches
    the cost.
13. **A rerun.** A new run ID every time, to avoid collisions with deleted assignments' names, soft deletes and
    propagation lag.
14. **The operator and the run actor.** The CI child's session operates the rehearsal, on this machine. The run actor
    is the user's Azure CLI login here, with `principalType` `User`; its object ID stays in the private evidence
    directory only. Azure is used only in the pinned subscription and `vlite-ha-test-20261126`.
15. **N2, N3 and the spelling fix.** C3 carries them, with a C4 suite case for each. They land before the rehearsal,
    and the candidate carries them. Recording a refusal by C4's collection and pressing on is not allowed: no probe
    runs on a group C4 hasn't passed. N1 lands on HA with batch 64, and the CI child merges HA into its line. Both are
    met at this base: N2, N3 and the spelling fix by C3 (`03e2e788`), N1 by batch 64 (`845d4a4d`).

The CI child has split R2. Cleanup and phase 1's postflight came to S3 after P5, as new files (`s8-cleanup.ps1`, its
suite and `dd009-s8-cleanup.md`): `be3f48c2` over this base, merged over `db724a5e` as `9248f4ea` on
`mahpate-ha-s3-cleanup`. It carries the fix for the live-safety review's MEDIUM finding (pool plan `166cd8f9`, report
`b4852094`): an absent `Dispatched` or `Unknown` create settles only on `-AttestAbsent`, and every `Absent` record is
read again after the deletes. Their core is what the command line and R2a call: `Invoke-VLiteS8Cleanup`,
`Test-VLiteS8EvidenceExportRequired` and `Test-VLiteS8ImagePostflight`. The CI child keeps
`qualify-disposable-writer.ps1`, wires `-Mode Cleanup` itself, and keeps the exporter (ruling 4).
