# DD-009 S8 rehearsal plan

**Status: a plan; the rehearsal is not authorized.** This document makes no Azure call, dispatches no workflow and
changes no code. It says what must land before the harness's first live run, what to prepare, what to run in which
order, what to record, when to stop and what to keep. Section 8 lists what the coordinator decides. Functions are cited
by name, not by line, because B-HW's official commits will move lines.

The rehearsal is the first live run of the S8 harness, before the campaign:
- phase 1 (`-Mode Image`): the run ACR, the `az acr build` and the receipt;
- phase 2 up to its stop: the checkpoint and C3's platform check, then the foundation packet if a producer-policy
  approval has landed;
- the safety probes;
- cleanup, then `-Mode Postflight`, which must print `S8_POSTFLIGHT_CLEAN`.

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

**When.** Only after the coordinator's go (section 1).

## 1. Preconditions

### The slices that land first

This plan's base is `b22f9379` (`mahpate-ha-ci-wip-bhw`): HA batch 62's head plus B-HW and C1-C2, on the CI child's
scratch line. None of B-HW is on HA yet. At this base no command line reaches Azure for `Image` or `Run`: both refuse
(see "The go" below), and only the suites call `Invoke-VLiteS8ImagePhase`, `Invoke-VLiteS8PhaseTwo` and
`Remove-VLiteS8Run`.

| Slice | What the rehearsal needs from it | At `b22f9379` |
|---|---|---|
| B-HW, HW1 | `s8-inputs` version 7 (`logWorkspaceCustomerId`, the optional `producerPolicyApproval`), the transport's GET-only `ReadRaw`, and the Log Analytics preflight (`Test-VLiteS8LogPreflight`) inside phase 2. | On the scratch line, not on HA. |
| B-HW, HW2 | The evidence readiness probe (`Wait-VLiteS8EvidenceReady`), the preflight's evidence, the floor after drv's grants (`Wait-VLiteS8DrvGrants`), and the `seed` and `binding` steps. | The same. |
| B-HW, HW3 | The checkpoint (`Invoke-VLiteS8Checkpoint`) and D4's stop. | The same. |
| B-HW, HW4 | The request steps' jobs, pre-created before the checkpoint and never started (`Invoke-VLiteS8RequestJobs`). | A WIP snapshot; the h-wiring HW4 commit replaces it. |
| C1, C2 | The request table frozen to the D9 addendum; W1a with drv's four secrets. | In. |
| C3 | The foundation (`s8-foundation.ps1`): the platform check and the foundation packet. Today phase 2 has no source for the packet's `binary_sha256`, `platform` and `phase1_plan`, so it stops with `$script:VLiteS8FoundationConflict`. | Not pushed. |
| `s8-inputs` version 8 | `image.phase1Inputs`: phase 1's inputs, carried into phase 2. | Not at this base, which reads version 7. |
| N5 | The `control` step (section 5). | Not at this base. |
| The capacity pipeline | Phase 2 starts drv once as the capacity probe (`writer-image-probe`, on the writers' EmptyDir at `/data`), admits the capacity file through `s8-capacity.ps1`, and w0 carries `--writer-image-capacity-file` (readiness section 8, F2d rulings). | Design only. `s8-capacity.ps1` is called only by its suite, and `Invoke-VLiteS8Transport` refuses to start drv. |
| R2 | R1's safety probes (`s8-safety-probes.ps1`, on `mahpate-ha-ci-wip-rehearsal-r1` at `bbcd424c`), rebased onto B-HW and wired to the transport, `-Mode Rehearsal` and `-Mode Plan`. | Not written; the CI child's. |
| B-POLICY | For the foundation only: an approved W1a and its `producerPolicyApproval`. Without them the rehearsal stops at the checkpoint. | W1a's `drv` conformed (`eabbccf2`); no approval. |
| The step pools | The coordinator's ruling: each post-checkpoint step's pool is its planned uses plus one spare, at most 10. A spare is pre-created, is never started unless a request is refused or lost, and stays in C4's census. This plan reads the pools from HW4's table (`$script:VLiteS8RequestSteps`) and never restates them. | Applied to HW4's table after C3. |

The rehearsal also needs what no command line has today. R2 is the natural place for most of it; section 8 asks who
builds each:
- a way to run phase 1 with its ledger, baseline and receipt paths, and phase 2 with its ledger path;
- a cleanup entry point, after phase 2 and after a phase-1-only stop;
- an export of the `s8-evidence` container before cleanup;
- phase 2's result written outside the checkout, since `Invoke-VLiteS8PhaseTwo` keeps it in memory only;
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

So the rehearsal's go needs a code change, and R2 is where it lands. A proposal, for the coordinator to decide
(question 1):
- **A rehearsal mode.** R2's `-Mode Rehearsal` runs phase 2 to its planned stop, then the safety probes, the evidence
  export and cleanup. It passes `-AllowNoProducerPolicy` exactly when the inputs carry no `producerPolicyApproval`. It
  never starts a request step, approval or not. `-Mode Run` keeps the campaign's refusals unchanged.
- **The stop it ends at.** Without an approval, the checkpoint, with D4's `$script:VLiteS8NoPolicyCheckpoint` ("no
  producer policy approval: the foundation is not produced"). With one, right after the foundation packet, which C3
  makes `CANDIDATE`. A `REFUSED` or `INCOMPLETE` packet is a stop like any other.
- **The go as a commit.** A coordinator-reviewed commit lifts the refusal for `Image` and `Rehearsal` only, for one
  named candidate commit, with an expiry. `Run` keeps `$script:VLiteS8LiveRefusal` until the campaign's go. The suite's
  pins on the refusal's wording change in the same commit.
- **Alternatives.** A go record among the inputs is weaker: validation checks its hash, not its truth. Dot-sourcing the
  harness and calling the phase functions with a live transport is the only path at this base, and it bypasses the
  command line's go and attestation checks. Neither is proposed.

**Exclusive use.** `-AttestExclusiveResourceGroup` records that no other controller writes the resource group during
the run. It is an attestation, not a lock ([`dd009-s8-safety.md`](dd009-s8-safety.md), "Exact baseline guarantee and
residual"). The coordinator's go covers it: no other session writes `vlite-ha-test-20261126` from phase 1 to
postflight. The ledger's `exclusiveResourceGroup` field would read `false` today, since the run copies it from a plan
member that nothing sets (question 6).

## 2. Inputs to prepare

Every input lives outside the checkout, in one private directory. The manifest's directory is the input root, and each
record in a manifest is `{path, sha256}` relative to it (`Resolve-VLiteS8EvidencePath`). The command line refuses a
manifest inside the checkout or under a link. Nothing in this section goes into Git.

| Input | What it holds | Who prepares it, and when |
|---|---|---|
| `s8-image-inputs` version 1 | Exactly `schema`, `version`, `createdAt`, `runId`, `candidateSha`, `harnessSha` and `infrastructure` (`Test-VLiteS8ImageInputs`). `createdAt` is at most one hour old and at most five minutes ahead. `runId` is 12 lowercase hex. `infrastructure` is the pins. | The operator, within the hour before phase 1. |
| Phase 1's output paths | The ledger, the baseline and the receipt. Each is outside the checkout and must not exist yet (`Assert-VLiteS8ExternalPath`). | The operator. |
| Tool mode's build | `-Mode Tool` builds `vlite-server` offline from a clean, detached worktree of `candidateSha`. It writes `vlite-server-build-<candidateSha>\` (the binary and `build.json`, `vlite.s8-tool-build/3`) beside the manifest, and prints `tools=`, which becomes `s8-inputs.tools` (`Assert-VLiteS8ToolBuild`). Phase 2 runs that binary locally for `gateway-keygen` before any Azure call. Postflight re-hashes the manifest's records, so it stays until then. | The operator, before phase 2, with the run's `runId`. |
| `s8-inputs` version 8 | Version 8, with `image.phase1Inputs`. This base reads version 7 (`Test-VLiteS8Inputs`, members `$script:VLiteS8InputFields`). `createdAt` is at most one hour old, so the document is finished right before phase 2. | The operator, after phase 1. |
| `runActor` | `{objectId, principalType}` of the identity that runs phase 2 (`Assert-VLiteS8RunActor`). Phase 2's ARM token must carry that `oid` (`$script:VLiteS8ActorProbe`), and the run's grant on `s8-evidence` names it. Nothing derives it. | The deployer. Never in the repo. |
| `logWorkspaceCustomerId` | The original workspace's `properties.customerId`, as lowercase. The preflight's third read checks it. | The operator. Never in the repo. |
| `image` | `reference` (the receipt's digest), `platform` (`linux/amd64`), `receipt` (the receipt's record) and, from version 8, `phase1Inputs`. | From phase 1. |
| `identity` | `deploymentId`, `incarnationId`, `tenantId` (32 lowercase hex), `installationId` (16 lowercase hex), `scopeId` and `writerProfile` = `disposable-v1`. | The operator: the rehearsal's own values (section 5). |
| `documents` | `archive-target`, `backend-trust`, `control-target` and `gateway-config` (`Assert-VLiteS8Documents`). | The operator. |
| `bodies` | `w0`, `gw` and `drv` (`Assert-VLiteS8Body`): the pinned location and environment, and secret names only. | The operator. |
| `configurations` | `lifecycleFault` and `capacity` (hash-only), `budget` (the archive policy, `Assert-VLiteS8ArchivePolicy`) and `localImageHelp`, the image's own help output, which must hold `$script:VLiteS8HelpLine`. | The operator; capturing `localImageHelp` is question 9. |
| `limits` | `commitBudget` and `byteBudget` (the archive policy's), and `reserveBytes`, `maxReplicas`, `costUsd`, `activeSeconds` and `cleanupSeconds`, which must be positive. Nothing enforces the last three. | The coordinator's caps (question 12). |
| `retention`, `approvals` | `retention`: `location`, `durationDays`, `acl` and `reviewer`. `approvals`: one record, checked by hash. | The coordinator (question 11). |
| `producerPolicyApproval` | Optional: exactly `path`, `sha256` and `commit`, an ancestor of `candidateSha`. Its presence decides the stop. | B-POLICY. |
| `slices`, `collector`, `flags`, `protocolVersion` | The campaign's records: S1-S7's SHAs, artifacts, tests and failing-first records; the C4 collector by hash; and the flags, each of which must appear in the image's help. | The operator (question 8). |
| Phase 2's ledger path | Outside the checkout, and not existing yet: phase 2 never replaces a ledger. | The operator. |
| The evidence directory | Outside the checkout (section 7). | The operator. |

**The baseline.** Phase 1 captures it, from one inventory before its ACR create (`Save-VLiteS8Baseline`,
`vlite.s8-baseline/1`). Its `safety.originalApp` holds the original app's `template` and `configuration` as projection
hashes from the app's exact GET. Phase 2 and postflight accept only the baseline the receipt binds
(`Read-VLiteS8BaselineFile`), and cleanup checks the originals against it before any delete. No one edits it.

**The login.** Log in as the run actor for both phases. Phase 2 checks the token's `oid`; phase 1 checks no identity,
so a different login there shows up only later.

## 3. The sequence

Steps 1, 2, 3 and 5 are offline. Step 4's `-Mode Image` exists, but refuses until the go and takes no output paths.
Step 9's `-Mode Postflight` works today. Steps 6 to 8 are R2's to add (section 1). Each step says what it prints and
what it retains.

1. **Check the checkout.** A clean worktree at the candidate commit (`git status`, `git rev-parse HEAD`). The harness
   refuses a dirty checkout, untracked files included, or a HEAD other than `candidateSha`.
2. **Build the tool.** `qualify-disposable-writer.ps1 -Mode Tool -Manifest <inputs>\s8-inputs.json`. Tool reads only
   `runId` and `candidateSha`, so a draft holding those two is enough. It prints `S8_TOOL_BUILT` and `tools=`, and
   retains `vlite-server-build-<candidateSha>\` beside the manifest.
3. **Plan phase 1.** `-Mode Plan -Manifest <inputs>\s8-image-inputs.json`. It prints `S8_PLAN`, the canonical image plan
   and `commands=`. Check that every `az` command names the pinned subscription, and that the only resource is the run
   ACR, `vhas8<runId>acr`.
4. **Phase 1.** `-Mode Image -Manifest <inputs>\s8-image-inputs.json -AttestExclusiveResourceGroup`, with R2's output
   paths. `Invoke-VLiteS8ImagePhase`, in order:
   - it validates and plans, then takes one inventory and writes the baseline;
   - it creates the ACR (`Invoke-VLiteS8Create`): an exact-absence GET, then `Planned` and `Dispatched` in the ledger,
     a PUT with `If-None-Match: *`, the readback, and `Confirmed`;
   - it builds (`Invoke-VLiteS8ImageBuild`): `az acr build` of a detached worktree of `candidateSha`, as
     `vlite-s8:<candidateSha>`, `Dockerfile` target `api`, `linux/amd64`, with `--no-logs`. It must report `Succeeded`;
   - it reads the digest (`az acr repository show`) and the binary's hash (`az acr run`, then `az acr task logs`, which
     must hold exactly one `VLITE_S8_BINARY_SHA256=` line);
   - it writes the receipt (`vlite.s8-image-receipt/3`), canonical and create-new.

   It retains phase 1's ledger, the baseline and the receipt. It leaves the ACR, holding one image, in Azure; phase 2's
   cleanup deletes it.
5. **Finish `s8-inputs`, then check it.** Fill `image` from phase 1: `reference` and `receipt` from the receipt, and,
   in version 8, `phase1Inputs`. Then fill `configurations.localImageHelp` and a fresh `createdAt`.
   - `-Mode ValidateInputs` prints `S8_INPUTS_VALID`.
   - `-Mode Plan` prints `S8_PLAN`, the plan, `commands=` and `scenarios=`. Check the commands
     (`Get-VLiteS8PhaseTwoCommands`, admitted by `Assert-VLiteS8CommandScope`): phase 2's, the request steps' (which
     the rehearsal never runs), then cleanup's and postflight's. The plan holds `runActor` and
     `logWorkspaceCustomerId`, so its output goes to the evidence directory only.
6. **Phase 2, to its planned stop.** The proposed `-Mode Rehearsal -Manifest <inputs>\s8-inputs.json
   -AttestExclusiveResourceGroup`. `Invoke-VLiteS8PhaseTwo` prints nothing; it fills its result as it goes. In order,
   with each pending slice named at the step it adds:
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
   9. the `seed` step, then N5's `control` step, then the `binding` step. The binding's four marker lines are read
      through Log Analytics. Each step's job is created, started once, read to its end and deleted;
   10. the request jobs (`Invoke-VLiteS8RequestJobs`): one per planned (step, n) in HW4's table, never started;
   11. the checkpoint (`Invoke-VLiteS8Checkpoint`): the identities' fresh GETs, the seed objects, the ledger's bytes,
       and the policy document when there is an approval. C3's platform check runs here;
   12. with an approval and C3: the foundation packet. Then the stop.

   It retains phase 2's ledger. Under `s8/objects/` in `s8-evidence` it retains the preflight's objects, the binding
   read's query and response, and the checkpoint's objects.
7. **The safety probes.** R2's, after the planned stop and before cleanup (question 3). This placement supersedes R1's
   line that the rehearsal stops at the evidence readiness probe, before any driver step. Two coordinator rulings since
   then need driver executions: foundation ruling (i), which takes the rehearsal to the checkpoint, and the record of
   the capacity probe's filesystem.
   - Each ARM type is probed on one run-owned target (`Get-VLiteS8SafetyProbeTargets`), with the kinds `IfNoneMatch`
     and `IfMatch` (`Invoke-VLiteS8SafetyProbe`). Each probe keeps a record (`vlite.s8-safety-probe/1`).
   - A probe whose PUT changed its target (`not honoured with effect`) writes its record first, then stops with
     `s8_probe_stop`. That stop still goes on to step 8.
8. **Export, then clean up.**
   - Export `s8-evidence` to the evidence directory, with a manifest and its SHA-256. Cleanup refuses without
     `evidenceExported` and `evidenceManifestSha256`, and it deletes the container and the account. No exporter exists
     at this base (question 4).
   - Then `Remove-VLiteS8Run`, over a fresh read of the ledger (question 5). Its other preconditions are
     `processesStopped`, `handlesClosed`, `pinsSettled` and `operationsSettled`, bound to the plan, and every ledger
     record `Confirmed` or `Absent`, none foreign. First the originals must still match the baseline
     (`Assert-VLiteS8BaselineUnchanged`). Then it deletes by rank (`Get-VLiteS8CleanupRank`): grants, jobs, apps,
     identities, containers, the registry and the account. Each delete is by exact ID, after its dependents read
     absent.
9. **Postflight.** `-Mode Postflight -Manifest <inputs>\s8-inputs.json -Ledger <phase-2 ledger> -Baseline <phase-1
   baseline>`. It prints `S8_POSTFLIGHT_CLEAN`, `qualification=INCOMPLETE`, `azureCalls=<n>`, `reasons=[]` and
   `postflight={"managedGroups":1,"resources":7,"roleAssignments":0,"tagged":0}`. It re-hashes the manifest's records,
   so they stay in place until then.
10. **The safety table and the report.**
    - `ConvertTo-VLiteS8SafetyTableRows` turns the ledgers and the probe records into the safety table's rows. Each cell
      reads `rehearsal: <value>` or stays `unverified (offline)`. Cleanup's DELETEs fill the last two columns.
    - Send the coordinator section 4's record.

## 4. What to record

Each item is recorded whether or not it matches. "Flag" means a message to the coordinator before anything else is
changed.

| Item | Source | Expected | If not |
|---|---|---|---|
| (a) The filesystem under `/data` | The capacity probe's line (`vlite.writer-image-measurement/1`): `platform.filesystem` and `volume.measured`. | `ext4`, as S2 measured on 2026-12-04 on the reused environment at 0.5 vCPU: `/data` is `/dev/sda2`, ext4 (statfs `0xef53`), while `/` is overlay. `measured` reads `parent`, since the writer root doesn't exist yet on a fresh EmptyDir. | `overlay`: C3's platform check stops the run at the checkpoint (the coordinator's foundation ruling (i)). Flag. S2's opt-in `st_dev` mount-point check is the fallback. Another spelling, or `root`: record it and flag; the harness's own checks decide whether the run goes on. |
| (b) The volume's counts | The same line: `total_bytes`, `available_bytes`, `total_inodes` and `available_inodes`. | The node's disk, shared with the overlay's upper layer: S2 saw about 14.9 GB available. Microsoft documents 2 GiB in all at 0.5 vCPU (readiness section 8). | Record them; never pin them. If the admission refuses (`s8_capacity_refused: <rule>`), stop and flag. |
| (c) The original app's template | C3's foundation: the apps list's template for the original app, against its exact GET's, which the baseline projected. | Equal. | They differ: the foundation refuses `c4_template_drift` on the original. Record both projections' hashes and flag. Without an approval no foundation runs, and this row reads "not observed" (question 10). |
| (d) ARM's spelling of listed IDs | C4's collection: the list responses' IDs. | Lists may spell `resourcegroups` and lower-case provider namespaces. The collector accepts each and respells it to the canonical form. | Record the spellings seen as patterns, never as IDs. If the collection refuses one, the run stops: flag. |
| (e) Log Analytics | The preflight's record; the binding read's `attempts`, `delaySeconds` and `maxDelaySeconds`. | The preflight passes. The binding's lines are `Found` within the read's 60 GETs, 15 s apart; the coordinator's earlier probe saw rows after 296 s. | The preflight refuses before any write (`$script:VLiteS8LogAccessRefusal`); a `Pending` read stops before the checkpoint (`$script:VLiteS8BindingPending`). Record the delays either way, and flag. |
| (f) The core quota | `Test-VLiteS8EnvironmentCapacity`: `quota`, `limit`, `currentValue` and `demand` (`Get-VLiteS8CapacityDemand`). | `limit - currentValue >= demand` for `ManagedEnvironmentConsumptionCores`. | Phase 2 does not start. Flag. Never raise the quota or shrink the demand inside the run. |
| (g) Duration and cost | Each ledger operation's `startedAtUtc` and `endedAtUtc`; the baseline's `capturedAtUtc`; the receipt's `builtAt`; the drv-grant and readiness waits; each phase's wall-clock start and end; the subscription's cost records once billing catches up. The harness keeps no execution start and end times, so record them from each execution's readback. | Within `limits.activeSeconds`, `limits.cleanupSeconds` and `limits.costUsd`, which nothing enforces. Protocol section 9's unapproved planning caps are USD 50, 8 hours active and 2 hours for cleanup. | Stop new work, keep cleanup's allowance, and flag. |
| (h) The foundation | C3's packet: its `result` (`CANDIDATE`, `REFUSED` or `INCOMPLETE`), its finding codes, and the number of rows in the protected `bypass.json`. | `CANDIDATE`, with no finding. | `REFUSED` or `INCOMPLETE`: stop, and record the codes. The bypass rows' principals stay in `bypass.json`, outside the repo; only the count is reported. `Format-VLiteS8C4Summary` prints `bypass_nonempty`, not a count. |
| (i) The log channel's assumed facts | `s8-log-channel.ps1`'s ASSUMED constants, which readiness section 4 lists for the first rehearsal to confirm: the execution suffix's grammar, the replica names, the GET URL's bound, `take 0` listing the columns, ingestion within the read's bound, a whole line of at most 16384 printable ASCII characters, and 300 s of clock skew. | Each holds. | Record which doesn't, and flag. |
| (j) The safety table | The probe records and the ledgers, through `ConvertTo-VLiteS8SafetyTableRows`. | Each probe ends `honoured`, `not honoured` or `inconclusive`. | `not honoured with effect`: `s8_probe_stop`, then cleanup and postflight. Flag. |
| (k) The image | The receipt: `digest`, `binary_sha256`, `buildRunId` and `builtAt`. | The build reports `Succeeded`, and its logs hold one `VLITE_S8_BINARY_SHA256=` line. | Phase 1 stops; clean up the ACR (question 5), and flag. |
| (l) The writers | w0's and gw's revision and replica state, read only through the pinned subscription. | Running. | Record and flag. The harness doesn't stop on it. |
| (m) Postflight | `postflight=`. | `{"managedGroups":1,"resources":7,"roleAssignments":0,"tagged":0}`. | Nothing is deleted by hand outside the ledger. Flag. |

## 5. N5's rulings for the rehearsal

N5 is the `control` step. It is not `dd009-seed-publish.md`'s N5, which is authority recreation. The `binding` step's
campaign-binding reads the control state the driver publishes (`s8-driver-steps.ps1`), and N5's step is what publishes
it. The rulings:
- The step runs the product's `control-state publish` and publishes control-state generation 1. It must run before
  `binding`, which reads what it publishes.
- It publishes from an empty, private admin directory on its own job's EmptyDir, not from the image's `/admin`, which
  `binding` uses.
- It passes no `--directory-file`, which would otherwise supply the tenant routes.
- Per-run generated tenant and credential material is the campaign's, not the rehearsal's.

## 6. Stop rules

- **Any refusal stops the run.** No step is retried by hand, and nothing resumes: phase 2 refuses to resume app
  creation ("clean up and rerun"). A step's own retries are the harness's, never the operator's.
- **Every stop ends in cleanup and postflight.** Phase 2 has no automatic cleanup: it stops by throwing, and the run's
  resources stay for cleanup. So after any stop, run section 3's steps 8 and 9 in order: export, clean up, then
  postflight. This plan runs the safety probes (step 7) only after a planned stop (question 3).
- **Phase 2's pinned stops.** The start check (`Assert-VLiteS8PhaseTwoStart`), the run actor ("the authenticated run
  actor is not the plan's runActor"), the preflight (`$script:VLiteS8LogAccessRefusal`), the quota (each refusal
  ends "phase 2 does not start"), a create that isn't `Confirmed`, a job create Failed three times,
  `$script:VLiteS8EvidenceNotReady`, `$script:VLiteS8PreflightEvidenceRefusal`, `$script:VLiteS8SeedStop`,
  `$script:VLiteS8BindingStop`, `$script:VLiteS8BindingPending`, the checkpoint's (`$script:VLiteS8RequestJobsMissing`,
  `$script:VLiteS8IncarnationRefusal`, `s8_evidence_refused: <rule>`), the capacity admission's
  (`s8_capacity_refused: <rule>`), and C3's platform check and packet. The ledger gets no stop record; the stop is the
  thrown message, so the runner keeps it in the evidence directory.
- **Stops that leave something by design.** An `Unknown` create is never retried. A driver job judged foreign is not
  deleted. A job whose readback differs from its admitted body is left for cleanup. Cleanup and a person settle each.
- **A stop before phase 2's first write** (the start check, the actor, the preflight or the quota) leaves only phase
  1's ACR. It is deleted under phase 1's plan, ledger and baseline, which only the suite does today (question 5).
- **When cleanup refuses** (`pending/Unknown/unresolved or foreign ledger; refusing cleanup`, or a foreign resource):
  stop. Never delete by tag or query, never delete the group, and never touch an original. The coordinator arranges a
  scoped disposition (protocol section 9).
- **An interrupted run.** Phase 2 is not restarted. Instead:
  1. re-read the ledger (`Read-VLiteS8Ledger`). A torn last line refuses ("ledger ends with a torn record; reconcile it
     by hand"), and a person reconciles it;
  2. settle each `Unknown` or `Dispatched` create with `Resolve-VLiteS8Operation`, which no command line runs today;
  3. run cleanup with a fresh transport and a new ledger writer. An interrupted delete settles through its saved
     operation and an exact GET (`Confirm-VLiteS8Deletion`, `Resolve-VLiteS8Operation -ForDeleteReconciliation`).
     Its refusals stop for a person: "ARM delete operation Failed and the resource is absent: ambiguous; refusing",
     "delete acceptance not durably recorded; bare 404 cannot settle an unknown operation", and "interrupted
     failed-job deletion is still present; no delete replay or re-create; reconcile by hand";
  4. then postflight.
- **A cost or time breach** stops new work and keeps cleanup's allowance (protocol section 9).
- **A rerun** follows a clean postflight, with new ledger files and a fresh `createdAt`. The design lets it keep its
  run ID: the seed's ID and the grants' names derive from it (readiness, sections 1 and 8). Question 13 asks whether it
  should.

## 7. Evidence handling

**Where.** One private directory outside any checkout, under `retention.location`, with `retention.acl`. It holds:
- the two input manifests and their records, and the Tool build;
- phase 1's ledger, baseline and receipt, and phase 2's ledger;
- each mode's printed output, and the thrown message of any stop;
- phase 2's result (R2 writes it; question 7), the capacity probe's line and the capacity file;
- the export of `s8-evidence` (`s8/objects/<sha256>`, and its manifest with its SHA-256);
- the safety probe records;
- with an approval, the foundation packet and the protected `bypass.json`;
- section 4's record.

**How long.** `retention.durationDays`, with `retention.reviewer` as the reviewer: the readiness doc's retention record
(section 1, "Retention and approvals"). The coordinator sets the values for the rehearsal (question 11). Since a
rehearsal is never S8 evidence, the campaign reuses none of it.

**Never in Git.** These items stay in the evidence directory and never reach a commit, a PR or a message:
- `runActor.objectId`;
- the identities' principal and client IDs, which the ledger and the checkpoint's objects carry;
- the bypass rows' principals;
- `logWorkspaceCustomerId`, which the preflight's record and Plan's output carry;
- every token. The harness never prints one;
- the gateway seed, which lives in memory and in gw's PUT body only;
- secret values. The bodies carry secret names only.

Plan's output, phase 2's result and the ledger all hold some of these, so none is pasted into a doc. What may go into
Git, through the CI child's readiness doc, is free of them: the safety table's cells, the filesystem's spelling, the
counts, the durations and the outcome and finding codes. The workspace keeps its own log rows under its own retention,
which the rehearsal doesn't change.

## 8. Open questions for the coordinator

Each is listed, not decided.

1. **The go.** How is it given for a rehearsal? Section 1 proposes a rehearsal mode that a coordinator-reviewed commit
   unlocks for one candidate commit, with an expiry, while `Run` keeps refusing.
2. **The rehearsal mode's scope.** Does `-Mode Rehearsal` cover phase 2, the probes, the export and cleanup, with
   phase 1 left as `-Mode Image`? Or does it also run phase 1?
3. **The safety probes' placement.** The recommendation is after phase 2's planned stop (the checkpoint, or right after
   the `CANDIDATE` foundation) and before cleanup:
   - after the stop, a probe that is `not honoured with effect` can't change any evidence the run has retained;
   - before cleanup, cleanup's DELETEs still fill the table's last two columns.

   This supersedes R1's line in `dd009-s8-safety.md` that the rehearsal stops at the evidence readiness probe. Do the
   probes also run after an unplanned stop? This plan says no.
4. **The evidence export.** Cleanup requires `evidenceExported` and `evidenceManifestSha256`, and deletes `s8-evidence`.
   Who builds the exporter, and does R2 call it?
5. **Cleanup's entry points.** Only the suites call `Remove-VLiteS8Run` today. Which command cleans up after phase 2,
   and which after a phase-1-only stop? Postflight needs a phase-2 manifest with `image.receipt`, so a phase-1-only stop
   can't run it.
6. **The attestation in the ledger.** Should R2 carry `-AttestExclusiveResourceGroup` into the plan, so that each
   ledger record's `exclusiveResourceGroup` reads `true`?
7. **Phase 2's result.** Should R2 write it to the evidence directory, since nothing persists it today?
8. **The rehearsal's manifest.** Must a rehearsal carry the campaign's `slices`, `collector`, `approvals` and
   `configurations.lifecycleFault` records? The proposal is yes: as at the candidate commit, so that input validation
   is rehearsed too.
9. **`configurations.localImageHelp`.** How is it captured from the built image, and through the pinned subscription
   only?
10. **(c) and (d) without an approval.** Should a rehearsal without an approval still run C4's GET-only collection, so
    that the template comparison and the ID spellings are observed?
11. **Retention.** The rehearsal's `location`, `durationDays`, `acl` and `reviewer`.
12. **Caps.** The rehearsal's `costUsd`, `activeSeconds` and `cleanupSeconds`. Are they protocol section 9's planning
    caps, or others?
13. **A rerun's run ID.** Does a rerun keep its run ID, as the design allows, or take a new one?
14. **Who runs it.** Who is the operator, and which identity is the run actor?
