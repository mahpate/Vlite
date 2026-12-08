# DD-009 S8 live campaign protocol (imported report, amended by decisions 20-27)

## Amendment: coordinator decision 20 (2026-12-02)

The coordinator issued decision 20 under the user's delegation, ruling on the gaps G1-G13 in `dd009-s8-readiness.md`. Where the imported report below conflicts with decision 20, decision 20 governs. The report text itself is unchanged.

- **(a) S8-03 is a seeded install** (report section 5, row S8-03; gap G4). A legacy writer publishes the E=1 HA base, `prepare_transfer` (failover) moves the authority to E=2, then the disposable-v1 writer restores and claims. A true fresh install stays a refusal row (`writer_image_base_missing`) and a PRD boundary (16c).
- **(b) Production build only** (section 2's isolated P-test entry point, section 5's barrier rules; gaps G5 and G7). D-S8-1 keeps barrier builds out of every deployed image, run-owned registries included. Barrier-precise interleavings belong to S7, the two-process Azurite harness. S8 covers platform faults: revision restart, replica deletion, EmptyDir loss, scale 0↔1, transfer to E+1 while the old writer runs, real misconfiguration refusals, and exact cleanup. No relay and no in-replica supervisor. (Amended by the coordinator, 2026-12-07, batch 72c: the S8 image builds the production Dockerfile's `api` target, `linux/amd64`, with exactly two build arguments, in this order: `VLITE_IMAGE_TESTS=0`, then `VLITE_IMAGE_BINS=shipped`. They are CI's docker-job settings (`.github/workflows/ci.yml:409-410`) and the release-publishing settings (`Dockerfile:50-53`). The reason is the ACR trial's `cc1`, whose in-image tests were OOM-killed on the default agent. The suite runs natively and in the docker job's `test` target at the exact candidate SHA, and green CI on that SHA is a precondition of every go; the shipped binaries are the five the image copies, with the same features. See [`dd009-s8-rehearsal.md`](dd009-s8-rehearsal.md), *The image build under BuildKit*.)
- **(c) Witnesses come from structured logs** (section 5 row S8-01, section 6; gap G6). S2 emits `writer_image_receipt` (info) and `writer_image_quarantined` (warn), carrying the AttemptView fields with only the 8-character `writer_id` prefix and no keys. The collector reads them with `az containerapp logs show` or the environment's Log Analytics. No network route.
- **(d) Two-phase image** (section 3 image preconditions, section 4 registry row; gap G7). Phase 1 creates a run-tagged ACR, runs `az acr build` of the production Dockerfile target at the HA head, and records the digest. Phase 2 validates all inputs, digest included, then deploys. Cleanup deletes the ACR by exact ID. (Batch 72c: the build is an `az acr run` of the candidate's BuildKit task, `s8-image-build.yaml`, because the Dockerfile is BuildKit-only; see [`dd009-s8-rehearsal.md`](dd009-s8-rehearsal.md), *The image build under BuildKit*.)
- **(e) Inventory definition** (section 4 baseline and postflight; gaps G9 and G13). RG resources equal exactly the seven IDs below; resources tagged `vliteMeasurement` = 0; subscription `ME_` groups = exactly the one below; `az role assignment list --resource-group` = 0. Inherited management-group grants are out of scope. The baseline was taken at 2026-12-02T09:14:46Z. All seven IDs are under `/subscriptions/82506e98-9fdb-41f5-ab67-031005041a26/resourceGroups/vlite-ha-test-20261126/providers/`:
  - `Microsoft.App/containerApps/vlite-ha-test-20261126`
  - `Microsoft.App/managedEnvironments/vlite-ha-qual-env-20261128`
  - `Microsoft.App/managedEnvironments/vlite-ha-test-env-20261126`
  - `Microsoft.Network/networkSecurityGroups/NRMS-b6nepfafdkujkvlitehaqualvnet1128`
  - `Microsoft.Network/networkSecurityGroups/NRMS-zflor2ukn6vm4vlitehaqualvnet1128-aca-infra`
  - `Microsoft.Network/virtualNetworks/vlitehaqualvnet1128`
  - `Microsoft.OperationalInsights/workspaces/workspace-vlitehatest202611267IQS`
  - `ME_` group: `ME_vlite-ha-qual-env-20261128_vlite-ha-test-20261126_westus2`, managed by the qual environment.
- **(f) Legacy reader, built-in roles** (section 4 least privilege, section 5 row S8-09; gap G11). No strict-reader enrollment until CR-S4-1 lands; any reader uses the legacy profile. Pin writes use the built-in Storage Blob Data Contributor at run-owned container scope. No custom roles.
- **(g) Zero budgets are valid** (section 7; gap G1). D-S8-2 approves an explicit zero, so the harness must accept it.
- **(h) Profile from the authority marker** (section 3, "New-profile descriptor" row; gap G3). The profile comes from the authority marker (CR-S5-1). Setup runs `vlite-server authority init --writer-profile disposable-v1` (CR-S5-S2b), and evidence reads `writer_profile` from `authority show`. No `profile.json`.
- **(i) Reuse an existing managed environment** (section 4 topology). Reuse whichever environment past pilots proved reachable from the driver. Create no environment, so no new `ME_` group appears. Run-owned resources are container apps, the ACR and a storage account (plus role assignments on them), all run-tagged and deleted by exact ID.
- **Superseded (2026-12-02; decision 22 addendum in the design PRD; S7/S8 gap audit G12).** The following imported instructions are superseded and kept only as history:
  - the precise live pauses, interruptions and interleavings in section 5's matrix rows S8-03 to S8-10;
  - section 5's barrier-hook preamble;
  - the barrier instructions in `dd009-s8-readiness.md`: the `ha-fault-barriers` image build, step 7's barrier control, and G5's in-replica supervisor or relay option.
  Precise live pauses belong to S7 (decisions 20(b) and 23(f)). No barrier feature, relay or supervisor goes into a deployed image. The live rows keep only the platform faults in (b). (f)'s legacy-reader exception is superseded by Q7: after CR-S4-1, readers on `disposable-v1` tenants are strict or absent, and the reader backstop refuses a legacy-configured reader on a marked authority.

How the harness implements these rulings, and what is still missing, is recorded in `dd009-s8-readiness.md`.

## Amendment: coordinator decisions 21-27 and rulings A and B (2026-12-02)

The coordinator issued these after decision 20, under the user's delegation. They amend the imported report and, where stated, decision 20's amendment above; where they conflict with either, they govern. The report text itself is unchanged. `dd009-s8-readiness.md` records how the harness implements them and what is still missing.

- **Section 8's "Proposed command interface; NOT PRESENT or executed today" is superseded** (decision 21).
  - Decision 21 assigned the offline-testable harness to the HA CI green session, and the live run needs a separate coordinator go.
  - The interface exists: `deploy/azure-container-apps/ha/qualify-disposable-writer.ps1 -Mode ValidateInputs|Plan|Tool|Image|Run|Postflight -Manifest <external manifest>`, plus `-Ledger` and `-Baseline` for Postflight.
  - ValidateInputs, Plan and Tool make no Azure call, and Postflight only reads. Image and Run refuse until the go.
  - The proposed `CARGO_TARGET_DIR`, `TMP` and `AZURE_CONFIG_DIR` lines are not part of it. Tool builds into its own run-owned target directory, and every token request names the S8 subscription.
- **Section 3, preconditions.**
  - The inputs are `s8-inputs` version 8 (version 6 adds `runActor`, decision 36 item 6; version 7 adds `logWorkspaceCustomerId` and the optional `producerPolicyApproval`, the h-wiring rulings on D4 and D5; version 8 adds `image.phase1Inputs`, the coordinator's foundation ruling (ii)). The S1-S7 slice mappings, the frozen S2 help line and flags, and the hash-pinned records are checked before any Azure call.
  - The writers' capacity input is `--writer-image-capacity-file` (decision 24(d), schema `vlite.writer-image-capacity/1`). Its budgets come from an approved measurement manifest, never fixture numbers, and startup refuses drift in its platform fields.
  - A disposable-v1 writer refuses a memory-bindings file, and so does a strict reader (decision 27 and its addendum 1). S8's tenant is not a memory tenant.
- **Section 4, the resource plan** (decisions 20(d), 25(b) and 26 Q9).
  - 16 run resources (the ACR, five identities, one account, four containers, four apps and the driver job) and 19 built-in role assignments. The ACR is created in phase 1 and imported into phase 2 by its receipt.
  - There is no `s8-pins` container. The reader's one write grant is Storage Blob Data Contributor on the coordination container `s8-authority`, where the product keeps reader pins. Decision 26 Q9 records that it could also write other coordination objects, which fails closed.
  - The driver gets container-scope data roles and no ARM right.
- **Section 4, secrets** (decision 25(a)). Secret values are per run, generated in memory at PUT time, and never persisted, logged, hashed or put on a command line; evidence holds only the names, count and generator. The one exception is `gateway-keygen`'s output, which sits briefly in a private directory and is deleted once read.
- **Section 4, the ledger.** As the report proposes, without `Quarantined`. An `Unknown` create is never replayed, and cleanup refuses it.
- **Section 5, S8-03** (decision 23(c), amending 20(a)).
  - No legacy writer publishes the base. `authority seed-publish` (one-shot and non-serving) creates the marked record from the seed's lineage and publishes the E=1 head.
  - A bootstrap transfer (`tenant-deployment transfer`, then `work`) moves it to E=2, and a disposable-v1 writer restores and claims.
  - A true fresh install stays an offline refusal row (`writer_image_base_missing`), not live-qualified (E4 ruling 1).
- **Section 5, the writers** (ruling A). w0 and w1 are both disposable-v1 writers on the one seeded tenant, because no legacy writer runs on a marked record. The driver keeps the writer not in use at 0 replicas (deactivate, then activate), so exactly one writer contends for each claim after a transfer.
- **Section 5, transfers** (decision 23(f)). Until S5 slice E, a tenant's slot stays held after a transfer with a head.
  - So the cases that need a second transfer (S8-05, S8-06 case A, the live S8-08 and S8-12) run live only after slice E. Every driver execution waits for slice E too (D3 rulings 3 and 4).
  - S8-06 case B, the S8-08 residual and S8-10 run in S7 (decisions 22 and 29).
- **Section 5, platform faults** (20(b), as slice E4 applies it). ARM has no replica delete, and the EmptyDir volume lives with its replica. So replica deletion and EmptyDir loss are revision restarts, and scale 0↔1 is deactivate, then activate, of the same revision. A fault targets w0, w1 or gw of this run, never the driver job.
- **Section 5, readers** (decision 26, amending 20(f)).
  - A reader on a disposable-v1 tenant is strict enrollment v2, or absent. No legacy reader runs.
  - The reader app is the harness's, with a run-owned exact ID, and runs the exact `generate_dd009` output, hashed in the ledger. It waits for K1b and K2b, and for a product entry point that produces that output (open; `dd009-s8-readiness.md` section 2).
  - `set_readers` is driven live only to its first gate, `archive_target_unbound` (ruling B), and claims no live K2 actuator qualification. `create_primitive_unproven` and OD-006 stay NOT PASSED.
- **Section 5, S8-02** (E4 ruling 5). The in-container obligations (the markers and the open descriptors) are INCOMPLETE, because no exec, relay or supervisor is approved.
- **Section 5, S8-14** (decision 24(h), E4 ruling 6). The live part is w0's refused collection and an unchanged archive. The classification stays with S6's tests.
- **Section 6, witnesses** (decision 25(c)). `writer_image_receipt` and `writer_image_quarantined` carry exactly `AttemptRecord` minus its target, plus the fields 25(c) lists, and unknown fields are refused. `authority show` prints `writer_profile` (25(d)).
- **What S8 still cannot claim.** Every gate stays NOT PASSED, and section 9 is unchanged. The scenario table (`dd009-s8-readiness.md` section 6) says how each matrix case is qualified live, refused, covered offline or left INCOMPLETE.

## Imported report

Imported byte-for-byte from commit `94d8a25a`, file `reports/dc400879937541a8a88bfce144083391/196991b7946a4608a816ec21d926151a.md` (blob `6e3f391f1958534ede1318fb0dfac8891dc61246`). Its citations refer to its pinned base `6e03488d`. Everything from the next heading to the end of this file is that blob.
# DD-009 S8: disposable-writer live campaign protocol

**Status: INCOMPLETE for live qualification. Report delivered; S8 was NOT RUN.**

This is a conditional execution specification, not an implementation, authorization expansion, deployment recipe that bypasses refusals, or qualification result. The inspected base is `6e03488db7146c32147315335d3baa65b828682c`. S1-S7 completion SHAs, final new-profile CLI/configuration names, image digest, live inventory, permissions, capacity, budget, clock evidence and authorized test entry point are **UNVERIFIED**. Required live checks cannot run in this report-only assignment, which prohibits Azure/network writes and source changes. No Azure call was made.

## 1. Evidence notation and inspection findings

Every `T:line`, `H:line`, etc. below denotes the exact file and line at the pinned base, except the two explicitly historical reports. These are file:line citations, not assertions that historical tests were rerun.

| Citation prefix | Exact file / revision |
|---|---|
| T | `docs\projects\feature-aca-ha\design-tenant-provisioning\design-tenant-provisioning.prd.md` @ `6e03488db7146c32147315335d3baa65b828682c` |
| H | `docs\projects\feature-aca-ha\feature-aca-ha.prd.md` @ same base |
| M | `deploy\azure-container-apps\ha\measure.ps1` @ same base |
| MD | `deploy\azure-container-apps\ha\measure.md` @ same base |
| MG | `deploy\azure-container-apps\ha\measure-gateway.ps1` @ same base |
| Q | `deploy\azure-container-apps\ha\qualification-protocol.ps1` @ same base |
| QT | `deploy\azure-container-apps\ha\qualification-protocol.test.ps1` @ same base |
| TP | `deploy\azure-container-apps\ha\templates.ps1` @ same base |
| D | `deploy\azure-container-apps\ha\deploy.ps1` @ same base |
| STUDY | `reports\9b7a926dcd0940698a4abc2ce6b2dfc4\6c1ca71c55524682acc051a1ca74d101.md` @ `0fe50f3feab2835109c2ea5126ce3705637d50ea` |
| GAP | `reports\3212b168add9432eacc9a147a856856d\2e79557581804c6ca0172ab8b12409e1.md` @ `4a22231543d36ca03908085428d6d5b70377652a` |

### Findings that govern execution

1. DD-009 is a design selection for **new opt-in tenants**, not delivered qualification. Its recorded S1-S7 plan is test-first; S8 uses the existing test RG and restores its seven originals. No production gate changes follow a clean S8. [T:2489-2519; H:631-639]
2. The current generic writer template is unsuitable for this campaign unchanged: its validation requires `ShareName`/`WriterStorageName`, its writer arguments use a configured database path, and it mounts `storageType=AzureFile`. The reader instead gets `EmptyDir`. This is not a switch that can safely be inferred from current config. [TP:214-271,431-449,507-518]
3. `measure.ps1` accepts only MEAS-007/002/006/004/005; `TargetResourceGroup` is rejected for non-gateway measurements. Do not invent `-Measurements S8` or run the old group-creation path. Existing-group support is in the gateway harness, not a delivered disposable-writer harness. [M:77-95,646-650,681-705; MG:330-367]
4. `Assert-VLiteHaQualification` unconditionally throws. The evidence evaluator has seven named criteria, three static blockers, and cannot grant qualification. In particular, its recovery criterion requires old revisions at zero replicas, deliberately incompatible with S8's **paused-old-writer** experiment. Preserve both facts; do not make a paused run look like a stopped-writer proof. [D:392-399; Q:3-25,119-135,189-228]
5. Journal rollback protection and generation-bound evidence do not fence external effects. R1 cannot detect restoration of journal and high-water object together or deletion of that object; F3 retains a check-to-write window and cannot revoke in-flight requests. S8 must not substitute image isolation for those missing proofs. [T:2439-2463,2466-2487]
6. Historical inventories describe seven original resource types: one Container App, two managed environments, two NSGs, one VNet and one Log Analytics workspace. Historical cleanup also found only the baseline `ME_` group, no measurement tags and no RG-scoped/descendant role assignments. **Their exact IDs and current condition are not observed here.** Count or type agreement alone is insufficient. [T:2150; MD:698-700]

## 2. Scope, property and non-negotiable refusal

### Property being exercised

Use the S1-frozen definition of P: `Ttransfer` is the successful `prepare_transfer` CAS on one fixed authority incarnation, advancing `E` to `E+1` and freezing the then-selected head as `base`. After that point, a compliant E writer cannot advance the authoritative head; its writes, flushes, ANN/recovery/backup side effects cannot alter the successor's private image; the successor starts solely from the exact verified selected base. An old publication that **wins before** transfer legitimately contributes to base. Orphan existence or a Published record is not head authority. [STUDY:23-37; GAP:221-230]

In scope: approved-protocol **crash, pause, delay and partition**, including response loss, CAS conflict, archive outage and process interruption at recorded barriers. Distinguish database authority epoch E, operation fence, journal mutation generation, lifecycle/reservation generation, policy A, secret generation and random startup-attempt identity. None can stand in for another. [T:2495-2503; STUDY:74-80,184-205]

Out of scope: raw/retained credential use, arbitrary authority overwrite/delete/recreation, hostile or privileged host access, deployment/mount/secret/image changes by an old actor, stale ARM mutations and malicious independently privileged deleters. Do not execute such negative attacks against Azure in S8. The approved setup/teardown controller creates/deletes only its temporaries; it is not the stale writer under test. Widening P to cover unrestricted retained authority is a **design rejection**, not another test to add quietly. [T:2496,2507,2519; STUDY:39-52,212,220]

### Refusal rule

Before **any Azure call, including reads**, run the offline admission in section 3. Missing, stale, malformed, incompatible, ambiguous, substituted or unverified required input yields:

```text
S8_REFUSED
qualification=INCOMPLETE
azureCalls=0
reasons=[explicit artifact IDs / mismatches]
```

No automatic downgrade to legacy, empty initialization, newest Published set, tag-only ownership, default budget, inferred stopped actor, Boolean qualification attestation, `AllowDirty`, or manual reconstruction of a stack around `Assert-VLiteHaQualification`. A reviewed **isolated P-test entry point** is required because the old writer deliberately remains alive. It must not mint `WriterFenceProof`/`ActuatorStopped`, open production mutation paths or claim production lifecycle completion. If S1-S7 do not deliver such a permitted seam, S8 remains blocked until one is reviewed and authorized. This preserves the study's test-only experiment boundary and existing deployment refusal. [D:392-399; T:2519; STUDY:175-179,205,250; GAP:228,650-652]

## 3. Preconditions: exact artifact contract at a pinned candidate

**Proposed/UNVERIFIED contract:** before implementation owners finish S7, deliver a nonsecret `s8-inputs.json` **outside the checkout at execution time**, with no unresolved placeholders. It is an input manifest, not an approval token. Pin the integrated source SHA C, harness SHA, collector SHA-256, full image reference I (`repository@sha256:<64 lowercase hex>`), linux/amd64 platform, image provenance/build-context identity, each S1-S7 commit, exact test names, expected result counts, failing-first evidence hashes, protocol/profile versions, configuration hashes and test-hook interface. A branch name, PR title or successful compile is not slice acceptance.

All rows below are mandatory. Artifact filenames not established by the sources are **proposed logical artifact IDs**, not claims that those files or flags exist today. The manifest must bind each logical ID to the actual landed `path`, symbol/test selector, SHA and SHA-256; absence of that exact mapping refuses. Do not guess S2/S3 option names.

| Slice | Required artifacts and frozen behavior | Verification at C, before Azure |
|---|---|---|
| S1 | Reviewed P/fault-model document; deterministic authority interleavings: old CAS before transfer, after transfer, delayed orphan; exact E-vs-fence-vs-A definitions; explicit retained-credential exclusion. | Verify commit ancestry into C, document hash, exact passing test selectors and failing-first record. Reject a model that assumes a real stopped writer for the paused-P case or claims unrestricted credential fencing. [T:2496,2507-2509; GAP:221] |
| S2 | `PreparedImage` implementation; exclusive private root/attempt allocator; exact observed-authority/ETag/base binding; strict installed-profile descriptor and positive bootstrap receipt; path confinement; size/free-space refusal; same-E contenders; transfer/hold race; unknown claim. | Inspect landed constructor/open call chain and deny legacy path/symlink/alias/attempt reuse. Run mapped tests for each refusal and actual two-process file isolation. Profile descriptor/install receipt schemas and real CLI mapping must be pinned. [T:2499-2500,2510; STUDY:74-113; GAP:222] |
| S3 | Separate archive authorization and data-admission latch; fresh epoch-local backup state; first confirmed new-E head; explicit no-default unarchived-work budget; accounting/reservation/comparator contract. | Run first-head failure/hash/CAS/Unknown tests and budget tests at equality, over-limit, concurrency, cancellation, unknown commits, replenishment and unknown archive position. Freeze section 7's accounting contract or a stricter reviewed equivalent before live work. [T:2497,2511; STUDY:117-134; GAP:223] |
| S4 | Strict new-profile HA reader enrollment; no missing-authority fallback; exact-head-only selection; frozen-base aging; explicit reseed/new epoch; route epoch/lineage/binding checks; no ambiguous-write retry. | Run orphan/new-baseline/reader-restart/stale route/response race tests. Verify reader data target and isolated pin permissions plan. Production routing remains writer-only; reader exercise uses the approved private test seam. [T:2501,2512; STUDY:138-150; GAP:224] |
| S5 | Lifecycle hold/reservation integration; authority ETag barrier; claim rereads; prior-winner reconciliation; Unknown dispatch pending/readback-only. R1/F3 regression dossier retained. | Run transfer/hold races, old-CAS-after-barrier, before-barrier winner, stale A/1 after A/3, and journal rollback tests at C. Verify all real ARM and stopped-actuator refusals still refuse. Do not copy test proofs into a cloud command. [T:2384-2410,2439-2487,2513; GAP:225] |
| S6 | Quarantine-only mode; scheduled destructive collection disabled; exact epoch/set/attempt provenance; head/base/pin/unresolved protections; stable tombstones and nonreused identifiers. | Run age-only/unreadable/protected/late-upload cases. Render config and prove destructive cleanup cannot become enabled by omission, failure or budget pressure. Quarantine evidence is not permission to delete archived sets. [T:2502,2514; STUDY:154-167; GAP:226] |
| S7 | Integrated two-process drill retaining the old open handle; actual successor contents/identity; disk-full, interrupted replay, kill-after-claim, first-head failure, reader restart, stale route; new-template no-AzureFile/no-key assertions. | At C run mapped real-process/CLI/archive/reader/gateway/phase-two tests, formatter, strict clippy and full server-lib suite, preserving counts and ignored tests. Require per-slice failing-first evidence and PRD record; an ignored/not-run test is not a pass. [T:2508,2515; STUDY:236,240; GAP:227] |

### Flags, config and runtime evidence checklist

The existing required capability names are exactly `--serve-mode`, `--gateway-trust-file`, `--authority-target-file`, `--archive-policy-file`, `--reader-apply-file`; image/platform and these flags are checked by the current runtime evidence criterion. Their presence does **not** prove DD-009. [Q:9-12,39-49]

Before Azure, execute the pinned image **locally**, offline after authorized image acquisition, to retain `vlite-server --help` and the help/config schema for the S2 new-profile entry. Match the precise new-profile/profile-file/private-root/budget options to S2/S3's manifest and source. If image acquisition itself requires an Azure call, obtain/verify it in a separately authorized preparation step, not by weakening this offline gate. Do not build an untracked test image and report I as the release image.

Required exact config values (no new defaults):

| Config artifact | Required binding |
|---|---|
| New-profile descriptor | Schema/protocol version; explicit opt-in disposable-local mode; fresh installation ID, tenant/scope, lineage, logical authority/account/container/prefix fingerprint; descriptor digest. Readers, writers and quarantine observer all expect the same digest. The study's `working-image-profile.json` is a proposal, not a verified current filename. [STUDY:99] |
| Writer process plan | Immutable image I; native Linux private data root and attempt policy; **actual** S2/S3 CLI argv; writer mode; authority target and archive-policy files; trust file; declared DB size; capacity profile; commit/byte budgets and reservation rule; archive cadence; no data SMB mount, share key, shared-key auth or old path. Current archive target/policy projections are `archive-target.json` and `archive-policy.json`; existing writer args use the authority flag against the former. [TP:431-444,476-485; T:2497-2499] |
| Archive/authority target | Managed-identity client/resource IDs; exact account, distinct data/coordination containers, prefix, scope/incarnation; fixed authority object identity; no URI credential. Target and projections must match the accepted store binding, not a mutable operator substitute. [D:299-339] |
| Trust/gateway plan | Audience, public verification keys, control target; explicit S_ctl/poll, envelope/skew/lifetime, readiness/drain/stop budgets, binding generation and route A/E. Gateway signing material goes only to gateway, never writer/reader/driver. No inferred clock proof. [TP:278-315,420-456; T:2730-2733; H:558-566] |
| Reader plan | Strict expected new-profile HA identity; authority/archive target; private two-slot roots; explicit capacity/staleness/poll values; new-epoch reseed path and exact pin scope. Existing reader capacity is <=1 GiB; that is **not** an inherited disposable-writer capacity limit. [H:579-582; STUDY:140; GAP:245] |
| Lifecycle/fault plan | Exact authority and operation IDs; all distinct generations; reservation/hold state; approved barrier names/actions and timeouts; no real stopped-actuator attestation; explicit synthetic-only activation/transfer authority; destructive cleanup disabled. [STUDY:184-205; T:2502,2513-2519] |
| Infrastructure plan | Subscription/RG below; seven-original allowlist; baseline managed-group allowlist; exact new resources/grants; scopes/roles/conditions; image pull plan; maximum replicas; quota, cost and wall-clock caps. No wildcard permissions or implicit grantee approval. [T:16,2150; MG:508-523] |

Verify C and inputs with read-only local commands, failing on any nonzero exit:

```powershell
git rev-parse --verify HEAD
git status --porcelain --untracked-files=all
git merge-base --is-ancestor <S1-full-sha> <C-full-sha>
# Repeat merge-base for S2 ... S7, plus the approved harness commit.
git cat-file -e "<C-full-sha>:<actual-landed-artifact-path>"
git diff --exit-code <C-full-sha> -- <each-allowlisted-source-and-harness-path>
Get-FileHash -Algorithm SHA256 <each-input-and-evidence-file>
cargo fmt --check
cargo clippy --locked --features server --lib -- -D warnings
cargo test --locked --features server --lib
# Also run the exact S7 process/integration and new harness test selectors from the manifest.
```

Set `CARGO_TARGET_DIR`, fixture roots, caches and runtime directories to a private task-specific external directory. Record platform and tool versions. Execute integration binaries/selectors actually present at C; do not substitute a similarly named test. Require a clean campaign checkout and byte-identical frozen inputs. The generic measurement harness records source/dirty state and rejects dirt unless allowed; S8 deliberately has no AllowDirty escape. [M:619-643]

## 4. Resource plan and ledger

### Authorized boundary and original-resource baseline

Every future Azure command must explicitly name subscription
`82506e98-9fdb-41f5-ab67-031005041a26` and, where applicable, resource group
`vlite-ha-test-20261126`; fully scoped IDs/URIs must resolve inside that boundary.
Never use the CLI's default subscription. S8's existing-RG restriction is recorded in T:2517; explicit subscription scoping is required in T:16. This report does not authorize creation of a new RG.

After offline admission, the **first cloud phase is read-only**:

1. Confirm account/subscription/tenant context without retaining tokens. Enumerate complete RG resources, relevant groups including `ME_` managed groups, tags and RG/descendant role assignments. Reject malformed, duplicate, truncated or unpaged results. Record API versions and request IDs.
2. Compare the exact sorted ID/type/name set with a separately retained **seven-original allowlist** and baseline managed-group ID, reviewed by the campaign owner before launch. The exact seven names and exact baseline `ME_` name are **UNVERIFIED here**; the harness must refuse a missing allowlist, not learn "the originals" from any arbitrary seven present resources. Expected type counts are only a cross-check. [T:2150; MD:698-700]
3. Require exactly those seven originals, **no resource or group carrying a `vliteMeasurement` tag of any value**, only the one known baseline `ME_` group in the campaign's managed-group inventory, and **zero role assignments whose scope equals or is below the RG**. Inventory ancestor grants separately; zero child assignments does not mean no inherited effective permission. Block concurrent campaigns or uncertain earlier deletions. The existing helper captures arbitrary baselines; S8 adds the exact-seven/no-tags/zero-assignments requirement. [MG:508-523,584-632; MD:698-700]
4. Read the approved baseline environment's routes and immutable configuration; require no environment HTTP route-config entries. Do not update baseline environments, singleton app, VNet/NSGs, workspace, shares or storage bindings. Route collection is environment HTTP routing, not VLite's Blob tenant directory. [D:356-389; Q:51-58]

**Proposed minimal topology:** reuse one specifically approved original ACA Consumption environment **unchanged**. Its exact ID/location/logging properties are frozen in the run manifest and read-verified; historical evidence mentions `vlite-ha-qual-env-20261128`, but present readiness/capacity is UNVERIFIED. [T:2780] If unchanged reuse cannot support the experiment, refuse; do not silently create an environment or managed group.

Use a 12-character lowercase hexadecimal run ID R. Before each creation, require confirmed absence of the exact ID plus service-specific name availability where relevant. Names below are literal derivations, not matching patterns for later deletion:

| Temporary | Exact name derivation | Maximum / purpose |
|---|---|---|
| Apps | `vha-s8-R-w0`, `vha-s8-R-w1`, `vha-s8-R-rd`, `vha-s8-R-gw` with R substituted | Four apps; each writer and reader max 1 replica, gateway fixed 2 for the test. Old/new apps allow intentional writer overlap without reconfiguring an original. |
| Driver job | `vha-s8-R-drv` | One manual job, parallelism/completions 1, retries 0; staged operations only. No automatic replay after ambiguous job start. |
| UAMIs | `vha-s8-R-id-w0`, `...-w1`, `...-rd`, `...-gw`, `...-drv` | Five distinct run-only identities, each assigned only to its designated app/job. |
| Blob account | `vhas8R` | One run-only StorageV2 `Standard_ZRS` account, HTTPS only, TLS >=1.2, shared-key and public Blob access disabled. |
| Blob child containers | `s8-data`, `s8-authority`, `s8-pins`, `s8-control`, `s8-reader-control` under that account | Exact ARM IDs and each data-plane namespace/prefix also entered in ledger. Use only combinations supported by the landed target schema; otherwise revise/review the frozen plan before launch. |
| Registry, only if separately approved and needed | `vhas8Racr` | Optional run-only Basic ACR, admin disabled. Prefer an already approved digest publication if accessible without modifying originals. |

The table is a **proposed plan, UNVERIFIED against live quota/name availability**. It creates at most 12 top-level RG resources including optional ACR, no workspace/environment/share/environment-storage binding, and no new service type beyond the approved ACA/Blob/image transport mechanisms. Existing-mechanism temporary instances and their exact grantees still require approval; generic test authorization is not proof of permitted effective grants. The old harness instead creates its own environment/workspace and uses storage-account-scoped grants; do not copy it unchanged. [MG:368-416; T:2148-2150,2519]

Tag **every taggable temporary**:

```text
vliteMeasurement=R
vliteMeasurementOwner=ha-harness
vliteMeasurementExpires=<UTC creation + 1 day>
```

These are the existing measurement tag names. For untaggable role assignments/Blob objects, bind exact IDs, parent ownership and plan digest in the ledger; expiry is not a delete authorization. [MG:288-290; MD:774-776]

### Least privilege, not a resource-fence claim

No serving/driver identity gets subscription/RG Contributor/Owner, ARM app mutation, role-assignment creation, `listKeys`, storage account key, Files role, shared-key file, signing seed outside gateway, or access to original apps/storage. A separately authorized setup controller holds only the rights required for the exact planned temporaries and grants; never project its credentials into test apps. This is a proposed campaign permission boundary, not a claim that Azure implements epoch-aware conditional-write authorization.

| Principal | Proposed necessary scope; verify actual effective rights before data activation |
|---|---|
| w0 / w1 | Blob Data Contributor at **only** run data/authority containers needed by the landed protocol; read-only control projection. Prefer narrower approved custom role if already available. No pins/control-directory writes. Broad Blob Contributor delete/write capability is a disclosed P limitation, not permission to exercise raw requests. |
| reader | Blob Data Reader at run data/authority and isolated reader-control projection; pin mutation only in its exact run-owned reader-pins namespace using the approved conditioned role. Negative writes/deletes of head/data/control and sibling pins must be denied. |
| gateway | Blob Data Reader only for the run control target; no archive/authority write and no reader pin access. |
| driver | Only the exact run control/authority/init and synthetic fixture publication scopes its reviewed test procedure requires; no serving role assumes this identity. No original control-plane store and no retained master credential. |
| image consumers | `AcrPull` only on the optional exact run registry, if needed. No AcrPush; publication is setup-controller work. |

Inventory direct and inherited assignments, role definitions/actions/dataActions, conditions, group memberships and identity attachment. Fail closed if effective access cannot be established or required denials cannot be exercised safely. The existing reader grant renderer produces conditioned container-scoped data and pin assignments, explicitly refuses shared keys and calls its effective-access status unqualified. It also proposes a custom role definition: **do not create a subscription-level role definition under this RG-only plan**. Require a separately approved existing definition with the exact semantics, or block the reader scenario/campaign. No fallback to reader Blob Contributor on the whole account. [TP:643-744]

The seven-criterion verifier presently rejects reader write grants as `reader_pin_scope_unproven`; its only recognized role names are Blob Reader/Contributor. An S8 pin-denial observation does not remove that blocker or make AcrPull look like a Blob role. Keep full grants evidence and a truthful blocked parent evaluation. [Q:12-19,61-98]

### Exact ledger and unknown creation

**Proposed durable append-only ledger**, flushed before every request:

```text
runId, planSha256, sequence, operationId, resourceId, resourceType,
parentId, exactName, baseline=false, tagsExpected,
principalId/clientId (when applicable), roleDefinitionId, scope, conditionSha256,
requestMethod, apiVersion, requestId, startedAtUtc, endedAtUtc,
expectedAbsentObservationHash, desiredBodySha256 (nonsecret projection only),
result={Planned,Dispatched,Confirmed,Unknown,Absent,Quarantined},
etag/asyncOperationLocator-without-credentials, responseStatus,
evidencePaths, cleanupState, cleanupReceiptHash
```

Secret request bodies and secret-derived per-value hashes are not retained. Keep private secret material separately for the minimum execution lifetime. A timeout after create is **Unknown**, not absent: GET the exact intended resource, validate identity/tags/body projection, reconcile the original operation and refuse conflicting content. Never retry PUT/create blindly: PRD probes show `az containerapp create` can update an existing app. [T:2833-2835] Even absent-name preflight has a race; unique names and the controlled setup principal are campaign assumptions, not a qualified server-side create-only primitive.

### Cleanup and exact postflight

Destructive archive retention stays disabled throughout. S6 classification remains quarantine-only. **Separate campaign teardown** may delete only entire run-owned temporaries, after evidence export, stopping the exact test processes, resolving all in-flight/Unknown operations, closing handles and settling pins. Never run "delete orphan by age", delete by tag/query, remove an original resource, delete an RG, restore original settings by overwriting them, or perform cleanup while a delayed setup operation can still materialize.

Delete confirmed run grants by exact assignment IDs first; stop/delete the driver job and four apps, then their identities, optional registry, and run storage account after all protected evidence has been exported. Verify dependents are absent before parents and ledger-confirm each result. A pending delete is not absence. Read-only polling may continue under a bounded cleanup deadline; preserve the failed original summary if cleanup times out. A later hash-bound cleanup addendum may confirm restoration without rewriting it. This follows the exact-owned-resource/baseline preservation convention rather than the old group-delete path. [MG:584-632; MD:555-560]

An independent read-only session must then prove:

```text
sorted(RG resource IDs/types/names) == frozen original seven
original resource safety/config projections == preflight
all run resource / assignment IDs == confirmed absent
RG-or-descendant role assignment count == 0
measurement-tagged resources/groups == empty
managed ME_ groups == exactly frozen baseline ME_ group
run directory/route/pin references in retained shared stores == none
```

No new environment is planned, so any additional `ME_` group is unexpected; never delete it merely because of its name. Foreign resources/drift are left untouched and result in `cleanupStatus=Incomplete`, not "restored except...". Existing helpers detect missing baseline/foreign additions and do not claim restoration on deletion failure. [MG:596-632] Seven-original restoration must be true both before and after the campaign; historical restoration is not present preflight.

## 5. Campaign execution and scenario matrix

Everything in sections 5-9 is **proposed/UNVERIFIED** until implemented and exercised. Numbered barriers below are a required observable hook contract, not claims about existing endpoints. The S7 artifact manifest must map each barrier to exact code and authenticated test-control argv/message. Hooks target only this run and require exact attempt/E/request identity; no production request can invoke them.

### Common setup and observation rules

* Pin one fresh synthetic tenant/incarnation per destructive case; never reuse an authority name. Build deterministic records with unique operation IDs, payload hashes, ordered commit markers and an independent external acknowledgement journal. Include a baseline sentinel B, an old unarchived sentinel U and a late orphan sentinel O. Avoid unrelated tenants and real user data.
* Freeze `HEAD0={authority incarnation, ETag, E, writerId, setId, baseline hash, index hash, verified sequence, lineage}`. At every barrier retain before/after authority bytes (nonsecret), referenced immutable object hashes, process/attempt state, data-admission state and exact content queries.
* `before-head-CAS`, `after-final-authority-check-before-ack`, `after-restore-before-claim`, `after-claim-before-first-head`, `after-first-head-before-ready`, `after-upload-before-response` and `before-new-write-admission` must have acknowledged arrival/release events. A sleep alone is not deterministic injection.
* Test process pauses must outlive the transfer but not be mistaken for a restart. Preconfigure approved startup/liveness budgets for bounded faults in the temporary app; do not mutate a baseline deployment or change shared networking during the test. If ACA kills/replaces the old replica, the **pause case is INCOMPLETE**, even if a separate crash case passed. Record the watchdog and release only the exact paused PID/attempt.
* Partition/delay only the selected run process's approved fault-transport path to its own authority/archive target; do not alter machine-wide networking, NSGs, production firewall, credentials or RBAC mid-run. Exercise real Azure successful requests with controlled response suppression; distinguish that from an emulator or entirely fake store.
* Every scenario ends with exact authority/content/admission/route observations and its own result. A missing event, unobserved barrier, dropped raw artifact or unexpected replica churn is INCOMPLETE, not an inferred pass.

### Matrix

| ID / obligation | Ordered actions | Required observations and exact pass/fail |
|---|---|---|
| S8-01 Image/app/revision/replica/head/attempt identity | Before writes, inspect image manifest/provenance and in-image capabilities. Create only ledger resources. Collect exact app/revision/replica/container observations and process witness; bind them to descriptor, tenant/scope/lineage, authority, E/writer ID, head/base and fresh nonce. Repeat at each fault and after recovery. | Image and config hashes equal frozen inputs; runtime OS/arch and actual command match; exact test replicas accounted for, no unexpected revisions. `attemptId` changes on process restart and same-E contenders, never just on app rename. Capture replica/container/process-start identity together, since a replica name alone does not distinguish a container restart. Missing identity/provenance => INCOMPLETE; substituted image/head/attempt => FAIL. Existing before/after-only inventories are not continuous proof. [T:2517; GAP:228,238] |
| S8-02 Private volume/no key | Render new-profile template offline. Before activation collect allowlisted live template/identity/volume/env-name observations, in-container mount namespace/filesystem/backing provenance, open DB+sidecar descriptors and process UID. Place a marker in old attempt; write a different same-relative-name marker in successor's private root. Exercise supported attempts to select old/shared/alias paths. | No writer AzureFile/NFS/shared data mount, share binding/key, shared-key auth or unexpected projection. Only attempt-private DB/ANN/backup/staging paths are opened. Actual object/content evidence plus mount provenance proves separation within the approved profile; dev/inode equality across namespaces alone proves nothing. Old marker cannot change successor marker. Unknown backing/private-isolation evidence => INCOMPLETE; shared reachability/old-path open => FAIL. Absence of logged keys is not proof of no key. [T:2499; STUDY:80-93] |
| S8-03 First installation refusal | Hold route absent. Interrupt before descriptor/seed receipt, after seed but before claim, after claim before initial head. Try missing/malformed/mismatched receipt, missing profile, existing-authority missing-base and unsupported profile version. Attempt normal reads/writes through intended data path at each state. Then complete one exact approved first install. | No partial state serves an empty tenant; no route, no data-readiness, no successful tenant write before confirmed initial baseline/head. Restart does not regenerate an existing incarnation or reinterpret missing base as a new tenant. Create-only init replay does not overwrite identity. Successful path retains exact seed/receipt/head lineage/sequence/content. Any silent empty fallback/authority reset => FAIL. [T:2500; STUDY:99,113] |
| S8-04 First-head admission latch | At E+1 restore and claim, then separately fail snapshot capture/upload, return hash mismatch, conflict head CAS, and suppress head response. Observe archive authorization separately from data admission. Finish only by exact same-claim validated publication or quarantine. | Archiver may run while `/ready` and all tenant writes remain refused. No old backup-state counter suppresses the new-E baseline; no old index continuation or legacy dual publication. Ready/routing only after exact new-E head confirmed. Failed or unresolved head never becomes serving. A CAS conflict against a successor is terminal, not permission to retry using its ETag. [T:2511; STUDY:117-132] |
| S8-05 Restart selected-base contents | Archive B; save exact head/contents/sequence. Pause archive and commit U with independently recorded acknowledgement. Crash only the writer. Explicitly transfer to a fresh epoch/attempt, restore the frozen base with route withheld, query before opening admission, then publish the new baseline. Repeat interruption during replay and kill-after-claim. | Restored canonical records, vectors/metadata, lineage and sequence exactly equal selected base; U absent unless actually archived before transfer. No local attempt/receipt fast resume or automatic same-E reclaim. Fresh epoch/attempt/open-file identity and new baseline required after crash. Replay interruption cannot expose partial contents. [T:2497,2510-2511; STUDY:89-91,119-121] |
| S8-06 Transfer ordering/selected base | Keep w0 alive. Case A: allow its staged head CAS to finish before transfer; then prepare transfer. Case B: pause it before CAS, perform transfer on the same captured authority, start w1 from base, then release old CAS. Also transfer/hold between restore and claim. | A: base includes exactly the winning old publication. B: old CAS conflicts/fences, base excludes its orphan; successor restored contents equal frozen base. Transfer/hold defeats stale prepared claim with no implicit rebase. Read authority before/after and compare exact referenced content, not HTTP completion order. [STUDY:23-29,111,203; GAP:221-225] |
| S8-07 Paused writer/open handles/orphan | Run B above with old DB/ANN handles retained. After successor first head, resume old mutations/flush/recovery/sidecar work and release delayed upload O. Observe a Published orphan if the protocol can legitimately create one. Exercise reader enrollment while the orphan is newer/larger. | Neither successor private image nor authority-selected references gain U/O or old side effects. Old upload may exist but remains unreachable from head/base/reader selection. Head can advance only via authorized successor work, never old identity. Withhold successor writes during the comparison to distinguish contamination. Quarantine inventory names old attempt/set; no scheduled deletion. [T:2502,2514-2515; STUDY:25-36,154-167] |
| S8-08 Acknowledgement residual | Pause w0 after its final authority check and before ack send; transfer and switch test route after successor readiness; release the old ack. Separately partition authority before a new verification and allow the recheck loop to observe E+1. Capture cached and fresh gateway cases. | Record every success, rejection, `write_outcome_unknown` and response epoch. New checks after observing successor refuse acknowledgement; measure transfer-to-observation/refusal with uncertainty. A prechecked ack arriving late is disclosed residual, not "zero zombie window". Unexpected behavior against the S1/S7 frozen contract => FAIL; absent bound evidence => INCOMPLETE for the bound, never inferred from finite silence. No gateway replay of an ambiguous write. [H:393-400; STUDY:43-44,146-150] |
| S8-09 Reader new-epoch reseed | Enroll reader strictly at E; test authority missing on initial enrollment without deleting a serving authority (fresh never-activated fixture only). During transfer hold new head absent and observe frozen-base age/E. Publish E+1 baseline; let old reader fail closed; explicitly replace/restart through strict enrollment. Include missing hash/segment, larger Published orphan, stale route and reader restart. | Missing authority never legacy fallback. Base stays old E with aging confirmation, never "fresh from base". E+1 reader verifies exact new baseline/head and content/sequence, uses private slots and unique pin identity; old-E reader cannot satisfy successor route. Keep real directory writer-only; exercise private test reader selection separately. No production fleet freshness lease or complete inventory proof inferred. [T:2501,2504-2506; STUDY:138-150] |
| S8-10 Unknown outcomes | For claim, head advance, transfer and setup/job dispatch, suppress a real applied response; separately suppress an unapplied/failed request. Retain the exact pre-request intent and expected ETag. Read back only the same object/intended bytes. Include temporary read failure and successor supersession. | Exact matching current identity/bytes can confirm the original applied operation; known not-applied follows only the landed bounded same-intent rule. Inconclusive readback stays pending/non-serving/quarantined. No fresh-successor ETag retry, new authority, duplicate job start, terminal seal or write admission based on timeout. Applied-but-superseded is history, not current serving authority. [STUDY:91,130-132,203-205; GAP:225] |
| S8-11 Disk/headroom/restore/readiness | Run tiny functional fixture, then preregistered size/ANN/write-tail/compaction profiles per intended vCPU tier, including maximum planned baseline plus scratch. Sample disk allocation, free blocks/inodes, RSS and readiness throughout seed/download/replay/open/claim/snapshot/compaction/reseed. Repeat cold restore and interrupted restore; impose only an isolated supported quota for disk-full. | No ENOSPC/OOM/readiness-before-verification, no hidden shared storage. All work fits measured capacity minus frozen reserve; restore/ready intervals meet campaign thresholds with raw samples and uncertainty. Disk-full refuses safely without old-directory deletion. Oversize enrollment is refused **before download** using the newly measured writer capacity. Unknown peak or unsupported isolated disk-full injection => INCOMPLETE for that obligation, not a pass from logical file bytes. [T:2499,2517; H:414,524; GAP:245] |
| S8-12 Disclosed loss | Independently journal acknowledged synthetic operation IDs/commit positions. Archive a known prefix, block further archival, acknowledge a nonempty suffix, crash/transfer, and compare recovered canonical contents with exact selected archive. Capture the real loss report and its acknowledgement. Repeat with unavailable trustworthy final-position observation. | Lost acknowledged suffix is disclosed; actual lost count/bytes/position never exceeds a stated known bound, and unknown loss stays explicitly Unknown. Successful fsync or configured archive interval is not zero loss or an RPO. No old local file consulted to choose base. No route activation before exact loss acknowledgement required by the approved test flow. [T:2497; STUDY:43-45,119-121] |
| S8-13 Admission budget | Execute section 7's serial/equality/byte/concurrent/in-flight/Unknown/replenishment trials under a stopped archive, then restore exact verified publication. Include lost client ack and batch with cost > budget. | Enforce exact S3 accounting and admission threshold; no new write at limit, no unbounded overshoot, no budget replenishment from upload/orphan alone, unknown archive closes admission. Explicit results in commits and bytes; missing in-flight accounting => FAIL, not "approximately bounded". [T:2497,2511; GAP:223,228] |
| S8-14 Quarantine and lifecycle regressions | Observe scheduled collection disabled. Dry-run classify protected current head/base, reader pin, unresolved operation, missing provenance, unreadable authority and age-only candidates. Hold/reservation races must leave stale work refused. | Zero destructive collection requests for every candidate. Exact provenance and reasons retained; age never establishes safety. Missing actuator proof and stale generation remain refusals. Do not simulate journal/high-water restore by overwriting live authority; R1/F3 restore cases stay offline unless separately authorized. [T:2439-2487,2502,2513-2514] |

**Repetition proposal, UNVERIFIED:** run every deterministic functional/fault case three times using fresh incarnations, both before/after orderings where specified; run at least ten cold restores per selected size/tier for a preliminary distribution. Never report p99 from ten samples. A case that cannot be injected reproducibly is missing evidence, not probabilistic success. These counts are proposed campaign controls, not PRD-mandated qualification thresholds.

## 6. Measurements, time and raw evidence

### Measurement outputs

S8 contributes primarily to MEAS-003 (archive failure/loss), MEAS-006 (fencing checks/zombie observation), MEAS-007 (local capacity) and reader MEAS-001/002 during reseed. It does not replace full gateway MEAS-004/005. Those measurement meanings are defined in H:408-414; the parent gate dependencies remain H:523-529.

Retain per profile/trial, not just averages:

* Database logical bytes, filesystem allocated blocks, total/quota/free bytes and inodes, DB/ANN/backup staging/replay/snapshot/compaction allocations, per-attempt attribution, RSS/cgroup memory/OOM events; actual probe interval, missed samples and all high-water uncertainty. Count all bytes competing for the replica's quota, not only the DB.
* Restore download bytes/time; verification/replay/open/claim/new-baseline/head-confirmation/first-ready/first-routable intervals. Report Blob retries/429/5xx, poll delay, and startup probe effects separately.
* Every verified archive head and sequence, admission/committed/reserved/acknowledged counters, commit and byte debt, rejected requests and reasons, unknown results, largest batch, concurrency and measured overshoot.
* Authority-check latency distribution, transfer time, old-writer observation/refusal/ack events; reader verified positions/epoch/confirmation ages, reseed bytes/time, route generation/E and cached/fresh response outcomes.
* Acknowledged, archived and recovered operation sets and actual loss, distinct from unacknowledged/maybe-applied writes; quarantine/debt and exact cleanup outcomes.

Capacity selection is an output, not a number borrowed from ACA docs. **Proposed rule:** for each intended tier, select the largest tested declared-size/workload profile whose measured worst total allocation plus preregistered reserve fits the independently observed quota through all restore/first-head/maintenance operations; record tested margin and sampling limitations. Require explicit `reserve_bytes`, permitted operations, ANN settings, concurrency, baseline/tail sizes and safety factor in the campaign input. Test one enrollment exactly at the resulting limit and one above it; above-limit refusal must happen before any Blob download. If configuration/probe semantics cannot establish the peak, publish no qualified ceiling. The PRD explicitly treats documented ephemeral capacity as an input, not measurement. [T:2499; GAP:245]

### Time sources and causality

**Proposed controls:** capture offset-bearing UTC at controller/driver/backend event boundaries and a monotonic timer with process-start identity for elapsed local durations. Retain synchronization source/configuration, offset/uncertainty bounds, before/after calibrations and raw round trips. HTTP Date/service timestamps alone are not a subsecond trusted clock. Never subtract monotonic timestamps from different processes or compare two replica clocks without a qualified error bound.

Use exact authority ETag/CAS/reference order and acknowledged barriers for causality; client response-arrival order cannot establish which write linearized first. Report cross-host durations as intervals widened by clock/network/collection uncertainty. If trustworthy clock evidence is absent, exact content/CAS ordering can still be observed, but numerical delay/staleness bounds are **INCOMPLETE**. Do not issue a positive Complete fleet lease from poll duration or configured freshness bounds; that decision remains refused. [T:2504-2506; STUDY:29; GAP:238,252]

### Retained artifacts and hash manifest

**Proposed external evidence layout**, immutable after closing each attempt:

```text
S8-R\
  input\                 frozen manifest, approvals, original-seven allowlist, profiles
  provenance\            source/harness/collector IDs, image manifest, help, build/test records
  baseline\              complete inventories, value-free projections, grants, managed groups
  trials\<case>\<n>\      barrier journal, intent/readback, authority/head/index/object metadata
                          per-replica/process witnesses, synthetic content/ack journals
                          requests/results, disk/memory/time samples, loss reports
  envelopes\             seven existing criterion envelopes plus S8 companion observations
  cleanup\               exact-ID ledger, receipts, pending operations, independent postflight
  summary.json
  raw-manifest.sha256
  manifest.sha256
```

Retain allowlisted raw results, not just transformed charts: nonsecret authority/control directory, manifest/index hashes and referenced synthetic content, status codes, ETags, request IDs, exact resource/replica identities, redacted error categories, sanitized command arrays, probe outputs and failed runs. Record skipped/dropped samples and transport limitations. Original logs must be schema-filtered **before durable storage** if they could contain credentials; "raw" means raw safe observation, not an indiscriminate debug dump.

Do not retain tokens, account/share/workspace keys, signing seeds, secret values or bodies, signed URLs, exec authentication tokens, private keys, authorization headers, low-entropy secret hashes, registry credentials or CLI credential caches. Secret projection evidence may use only the reviewed value-free aggregate witness under the approved access policy; it is still a sensitive fingerprint. Name-only secret presence is not runtime-content proof. [T:2733-2745,2882-2897]

Hash every evidence file's exact bytes with SHA-256; manifest entries are `{relativePath, byteLength, sha256}`, ordinal sorted, with no symlink/reparse point, duplicate/case-alias, absolute or parent-traversal path. First close `raw-manifest.sha256` over the frozen raw inputs/observations, excluding envelopes, summary and final manifest. Envelopes reference that raw manifest's digest. Then close `manifest.sha256` over all finalized files including the raw manifest, envelopes and summary, excluding itself and the external closure receipt. This order avoids a transitive hash cycle. Retain the final manifest's digest separately with the signed/approved campaign closure receipt. Addendums reference original summary/manifest digests rather than editing failed evidence. Independently rehash before acceptance. Evidence retention location, duration, ACLs and named independent accepting reviewer must be frozen before launch; they are **UNVERIFIED inputs**, not silently invented policy.

### `vlite.ha-qualification-evidence/1` binding

The existing envelope fields are:

```json
{
  "schema": "vlite.ha-qualification-evidence/1",
  "gate": "runtime_capability",
  "deploymentId": "<exact frozen run deployment ID>",
  "imageDigest": "<full repository@sha256:digest>",
  "collectedAt": "<UTC timestamp with Z or explicit offset>",
  "collector": {
    "name": "<reviewed collector>",
    "version": "<immutable version>",
    "sha256": "<64 lowercase hex>"
  },
  "observation": {}
}
```

The current reader checks readable non-reparse file, strict UTF-8/JSON/schema, exact gate/deployment/image, collector identity/digest, offset-bearing time, age (default <=1 hour), future skew (<=5 minutes); it returns the artifact's computed SHA-256. It does not itself authenticate that collector binary or validate a transitive raw-artifact manifest. [Q:152-187,189-201]

Use the seven existing exact filenames/gate values: `runtime_capability`, `route_inventory`, `effective_grants`, `quota_storage`, `writer_only_routing`, `recovery_authority`, `secret_materialization`, each `.json`. Add inside each observation a proposed `s8Binding` with campaign source/harness/profile/plan digest, run/tenant/incarnation IDs and raw-manifest digest, and bind its raw evidence paths/hashes. A new S8 companion validator must check that binding and scenario semantics; **the existing evaluator ignores extra observation details** and cannot be advertised as an S8 verifier. [Q:22-25,31-150]

Do not add an unrecognized `gate=disposable_writer` to the current evaluator or remove static blockers. The paused-old run cannot honestly populate recovery's zero-old-replica criterion; record its failure/NotApplicable-to-P explanation in the companion report and keep parent `Blocked`. Even a separate cleanly stopped trial would leave `actuator_fence_unproven`, `quota_unproven` and `runtime_projection_collection_unproven` unless separately resolved by reviewed work. [Q:15-25,119-135,208-226]

Long campaigns must collect fresh final envelopes and evaluate them within the frozen age window; older scenario events retain their actual times and hashes. Repackaging old observations with a new collection time is prohibited. Do not extend the age bound silently to make a run pass. The best existing evaluator result is `EvidenceCompleteAwaitingGateOwner`, never self-qualification. [Q:171-184,219-228]

## 7. Exact unarchived-budget trials, including in-flight overshoot

The PRD selects a maximum-unarchived budget with no default and unknown-archive refusal, but does not freeze equality, byte accounting or concurrent-reservation mechanics. Those details are **UNVERIFIED until S3**; this protocol recommends the following conservative hard-cap contract, to be approved/frozen before execution rather than retrofitted to a result. [T:2497; GAP:223]

Let `Uc/Ub` be committed work not yet reachable from the confirmed verified authority head, and `Rc/Rb` outstanding admitted worst-case reservations. Count committed work even if its client acknowledgement was lost. Define commit units and byte costs precisely in S3, including transaction batching, updates/deletes and protocol overhead; do not assume sequence subtraction equals commit count or logical payload bytes equal accounting bytes.

For enabled limits `Bc/Bb`, admit a batch of bounded cost `dc/db` only if archive position is known and:

```text
Uc + Rc + dc <= Bc
Ub + Rb + db <= Bb
```

Reservations must be atomic across concurrent admission and survive until commit/known abort settlement. On commit move exact cost from R to U; on known abort release it. Unresolved maybe-commits remain charged conservatively. Confirmed authoritative archival alone releases U. A batch that cannot bound bytes before admission must be refused or reserve a proven upper bound. New admission when either limit is reached is refused, including while earlier admitted requests are still in flight.

If landed S3 instead deliberately permits a bounded overshoot, it must document a separately approved exact bound from maximum batch sizes and maximum outstanding admissions (for example sum of already admitted worst-case costs), expose reservations and refuse **new** admissions at the limit. Record this as a weaker loss-budget contract, not hard-cap success. This protocol's hard-cap acceptance fails unless explicitly revised/reviewed **before** launch; unbounded overshoot never passes.

| Trial | Procedure and expected result |
|---|---|
| Commit equality | Exploratory synthetic `Bc=8`, ample Bb, archive fixed. Admit exactly eight unit-cost commits; ninth is refused before mutation. Verify every refusal leaves DB/head/debt unchanged. These are test values, not the eventual operational budget. |
| Byte equality | Choose exact S3-accounted batches summing to Bb, with ample Bc. At Bb, any positive-byte batch is refused; a batch larger than the total budget is refused from zero. Include nonuniform payload/ANN/index effects under S3's defined accounting. |
| Crossing | From B-minus-one, submit cost two and require refusal under hard cap; cost one may succeed to equality. Include a mixed batch where only one dimension would overflow. |
| Concurrent reservation | Hold K admissions after reserving but before commit; release simultaneous independent requests. Choose bounded K and costs so remaining capacity admits only a known subset. Assert every sampled and reconstructed `U+R <= B`, not merely final U. Include all-enabled-dimensions checks. |
| In-flight at the boundary | Fill `U+R` to B with some requests uncommitted; a new request must refuse immediately. Release old reservations and reconcile exact commits/aborts. No double-counting, premature release, post-Unknown reopening or extra admissions hidden by delayed acks. |
| Archive outage/Unknown | Keep old confirmed archive prefix then make latest archive position unavailable through the approved fault seam. New admissions refuse, not "assume last observed debt is safe". Already admitted uncertain requests remain conservatively charged under the frozen rule. |
| Replenishment | Upload an unreferenced set, then a confirmed selected head. The upload alone frees nothing; only confirmed committed archive advancement releases the exact covered work. Then admit precisely the newly available amount. |
| Lost ack and crash | Lose a committed request's client response; debt remains charged. Crash/transfer and disclose actual loss by independent journal and confirmed head. Restoring base must not retrospectively declare unknown acks absent or zero-loss. |

Select operational B only after observed loss, peak scratch, archival throughput/lag, expected burst/concurrency and tolerable declared loss are reviewed. Tie that decision to profile/source/image and tested batch/concurrency caps; no default or extrapolated universal bound. Pair budget admission with enrollment capacity and transient storage reserve: a bounded unarchived payload does not independently bound ANN/compaction/staging allocation.

## 8. Required harness work, ownership and test-first plan

These are **future exclusive write scopes** for a coordinator to assign, not permission for this report worker to change them. All effort below is **UNVERIFIED**.

| Owner/work packet | Exact proposed scope / functions | Acceptance and effort |
|---|---|---|
| S8 harness owner | New `deploy\azure-container-apps\ha\qualify-disposable-writer.ps1`, `qualify-disposable-writer.test.ps1`; functions `Test-VLiteS8Inputs`, `New-VLiteS8Plan`, `Read-VLiteS8Baseline`, `Add-VLiteS8LedgerIntent`, `Resolve-VLiteS8Operation`, `Invoke-VLiteS8Scenario`, `Remove-VLiteS8Run`, `Test-VLiteS8Postflight`. | Fail-closed offline Plan/ValidateInputs; exact-ID dispatch/reconciliation; strict original-seven baseline; no prod gate bypass; result/evidence status separate from cleanup. **2-4 engineer-days**. |
| S8 driver/collector owner, serialized with harness owner | New `deploy\azure-container-apps\ha\s8-disposable-writer-driver.ps1`, `s8-disposable-writer-evidence.ps1`, matching `.test.ps1` files. Functions `Get-VLiteS8ReplicaWitness`, `Invoke-VLiteS8Barrier`, `Test-VLiteS8History`, `Test-VLiteS8Budget`, `Test-VLiteS8Evidence`; shared exact schema agreed with harness. | Real S7 hooks, per-process/mount/content proof, safe raw-artifact export, monotonic/UTC records, companion manifest/envelope validation. **2-4 days**, overlapped only after interface freeze. |
| Existing deployment-template owner, not S8 worker | `deploy\azure-container-apps\ha\templates.ps1`, `test.ps1`, and S2/S3's landed Rust/CLI files under their existing owners. Existing `Test-VLiteHaParameters`, `New-VLiteHaAppTemplate`, `New-VLiteHaWriterTemplate`, `New-VLiteHaWriterArchivePolicy` need explicit profile branching and no-share requirements for the new mode, with legacy behavior preserved. [TP:214-328,363-394,431-449,507-518,588-597] | This is **S2/S3/S7 prerequisite work**, not additional S8 estimate or an S8 workaround. New-profile source/hook names must come from landed slices. |
| Evidence protocol owner | Existing `qualification-protocol.ps1` and `qualification-protocol.test.ps1` **only if** changing the shared envelope contract is separately approved. Prefer S8 companion validator without editing these. | Keep current seven-gate behavior/static blockers unchanged. No "pass S8" Boolean injected into deployment. **0-1 day** integration/review; no gate-relaxation work authorized. |
| Documentation owner (same serialized harness owner preferred) | `deploy\azure-container-apps\ha\measure.md` and the two cited PRD files, only in future implementation assignment. | Document exact runnable interface, cold-start loss, measured profile/budget, raw evidence, failures and limitations; do not mark parent gates complete. **0.5-1 day**, included in integration allowance below. |

Reuse concepts rather than unmodified gateway execution: `Read-VLiteMeasGatewayIdSet`, `Read-VLiteMeasGatewayBaseline`, `Read-VLiteMeasGatewayRunGrants`, `Remove-VLiteMeasGatewayRunResources` provide strict arrays/ID ownership/baseline preservation, but currently accept a general baseline and delete a gateway-specific resource set. The gateway planner provisions an environment/workspace and account-level data grants that this S8 plan deliberately does not allow. [MG:330-465,479-632] No concurrent owner edits to `measure.ps1`, `measure-gateway.ps1` or shared templates; prefer the new S8 entry file to broad refactoring.

### Proposed command interface; NOT PRESENT or executed today

```powershell
$env:CARGO_TARGET_DIR = '<private-external-root>\cargo-target'
$env:TMP = '<private-external-root>\tmp'
$env:TEMP = $env:TMP
$env:AZURE_CONFIG_DIR = '<private-external-root>\azure'
pwsh -NoProfile -File .\deploy\azure-container-apps\ha\qualify-disposable-writer.test.ps1
pwsh -NoProfile -File .\deploy\azure-container-apps\ha\qualify-disposable-writer.ps1 `
  -Mode ValidateInputs -Manifest '<external>\s8-inputs.json'
pwsh -NoProfile -File .\deploy\azure-container-apps\ha\qualify-disposable-writer.ps1 `
  -Mode Plan -Manifest '<external>\s8-inputs.json'
# Only after frozen inputs, independent review and valid scoped authorization:
pwsh -NoProfile -File .\deploy\azure-container-apps\ha\qualify-disposable-writer.ps1 `
  -Mode Run -Manifest '<external>\s8-inputs.json'
pwsh -NoProfile -File .\deploy\azure-container-apps\ha\qualify-disposable-writer.ps1 `
  -Mode Postflight -Manifest '<external>\s8-inputs.json'
```

`ValidateInputs` and `Plan` must perform **zero Azure/network calls and no resource writes**. `Run` starts with section 4's read-only baseline; no interactive consent is inferred from running Plan. A new private CLI config directory requires an already authorized authentication method; never copy another session's credential cache or embed a token in the manifest. Do not replace real unavailable credentials with stubs for a reported live result.

Test-first sequence:

1. Add failing fixture tests for missing S1-S7, dirty/mismatched C, substituted image/config/collector/profile, missing new flags, unresolved placeholders, incompatible identity and missing approved P-test seam. Assert zero cloud calls before all pass.
2. Add stateful cloud-transport fixtures for seven vs six/eight/foreign originals, wrong `ME_` group, any measurement tag, nonzero descendant grants, duplicate/truncated IDs, name collision/racing create, unknown create/job start, inherited excess rights, and failed/slow/foreign cleanup. Confirm **no broad delete** ever appears.
3. Add evidence mutations: swapped replica/attempt/E/head, counterfeit mount witness, stale/future envelope, wrong collector hash, missing raw file, path traversal/link, changed manifest, missing time uncertainty, lost barrier, fake orphan selection, unnoticed data-admission success and budget in-flight overshoot. Each must fail.
4. Drive real two-process S7 cases through the collector/validator without Azure; distinctly label this process/fixture evidence. Add safe response-suppression tests for both applied and unapplied outcomes; mutation-remove a key assertion to show the test is discriminating.
5. Run the new suites plus existing `qualification-protocol.test.ps1`, `measure-gateway.test.ps1`, template `test.ps1`, and the landed S7 Rust/integration selectors. Run fmt/strict clippy/full server-lib and record exact counts at C. No package/dependency addition assumed.
6. Only then execute the live functional pilot and complete matrix. Any harness fix requires a new pinned C/image/harness identity and a new trial dossier; never repair evidence in place.

Total future harness/integration allowance: **UNVERIFIED 5-9 engineer-days**, including shared interface review/documentation; do not sum overlapping owner rows as independent critical-path work. Live execution/analysis allowance: **UNVERIFIED 3-5 engineer-days** under stable prerequisites (the study's narrow S8 allowance is also 3-5 days [STUDY:237-238]); **5-10 elapsed working days** is a prudent combined campaign/review planning allowance if harness work overlaps. S1-S7 engineering, permissions/registry approvals and platform waits are excluded and can block indefinitely.

## 9. Stop conditions, cost, duration and acceptance limits

### Stop immediately; preserve evidence

Stop new traffic/faults and freeze run state on wrong subscription/RG/resource, unexpected original-resource drift, foreign work, excess privilege, key/value exposure, missing private-backing evidence, mixed image/profile, stale owner authoritative publication, cross-image content change, premature readiness/empty fallback, authority reset, unbounded budget overshoot, unsafe deletion, unaccounted replica restart, inaccessible time/provenance evidence, unresolved operation or cost/deadline breach. Do not recover by broad cleanup, manual authority rewrite, stale-route rollback, lowering thresholds, adding Files/key access, broadening roles or accepting a different gate.

Recover only through reviewed same-intent readback/quarantine. Stop only exact processes started by the campaign. If an unknown delayed setup mutation cannot be excluded/reconciled, retain the affected temporary and request scoped operator disposition through the coordinator; final state remains **INCOMPLETE**, not cleaned. This does not authorize indefinite uncontrolled spend: stop executable workload safely, maintain the ledger and escalate within the frozen cost/deadline policy.

### Cost and time estimates: UNVERIFIED, not current Azure prices

For planning only, 0.5-vCPU/1-GiB old writer, successor, reader, two gateway replicas and one active driver total about **3 vCPU and 6 GiB while all run**; use actual approved tier sizes for capacity profiles. An eight-hour functional session at that maximum represents about **24 vCPU-hours and 48 GiB-hours**, plus storage, requests/logging, build/image transport and egress. Tier/profile campaigns increase this; a temporary ACR may incur a minimum/day charge. No current price/quota/API billing query was made.

Before Run, attach current region/SKU price inputs and compute:

```text
estimatedCost =
  sum(activeReplicaSeconds * actualCPU * CPUrate
      + activeReplicaSeconds * actualGiB * MemoryRate)
  + idle/minimumReplicaCharges + requestCharges
  + BlobCapacityAndOperations + LogIngestionAndRetention
  + registry/build/imageTransfer + networkEgress
```

**Proposed conservative operator caps:** USD 50 for a first functional session, USD 150 for a multi-session capacity/fault campaign, eight hours of active work per session, two hours reserved for cleanup, no unattended overnight active replicas. These are unapproved planning guardrails, not cost promises or defaults. Require explicit frozen caps and a conservative spend counter because billing ingestion can lag; stop before exhausting cleanup allowance. If current rates project a cap breach, reduce the approved matrix/session scope and label missing cases incomplete rather than raising it automatically.

Provisioning/name/RBAC propagation, image builds and platform cleanup are external waits. Historical existing-group cleanup took about 24 minutes for an environment and 48 minutes for a whole pilot, and another pilot completed collection with `measurementStatus=Incomplete` despite process exit 0. This plan avoids creating an environment, but does not promise faster deletion or trust process exit as qualification. [MD:584-600,635-663] Timing/financial estimates remain UNVERIFIED until the exact profile runs.

### Meaning of success

An S8 companion result may say **`ObservedPWithinApprovedCampaign`** only when every required matrix case has complete bound evidence, no failed obligation, approved numeric/profile/budget conclusions (or explicitly no qualification claim for unmeasured variants), and independently verified exact restoration. Report execution, evidence completeness and cleanup as separate fields; any failed case makes the campaign failed, any required missing case makes it incomplete. Cleanup success cannot erase a failed safety trial.

S8 success does **not** prove:

* GATE-005's five fencing obligations, especially tool/server-enforced infrastructure exclusion and a zero zombie acknowledgement window; TEST-007/008/014/015 and manual-drill review remain broader work. [H:258,393-400,527; T:2519]
* ARM mutation fencing, `ActuatorStopped`, complete/fresh platform fleet leases, settled prior delayed actuations, effective-permission hardening against retained credentials or rollback of the whole operation store. [T:2466-2487,2496,2504-2506,2519]
* Durability of acknowledged unarchived writes, synchronous replication, an archive interval as an RPO, universal disk capacity, production RTO/SLO, regional disaster recovery or encrypted reader support. [T:2497-2499,2519; STUDY:39-50]
* GATE-001..007 closure, migration approval, automatic failover, release/publishing or production deployment/activation. GATE-002 needs measured sizing, GATE-003 gateway/production approval, GATE-004 verified reader history, GATE-006 separately authorized migration and GATE-007 measured SLO/chaos/runbook review. Narrow S8 evidence is an input, not a substitute. [H:523-535; T:2519; GAP:242-250]

## 10. Checks actually executed versus unrun validation

### Executed in this report task

* Read-only Git inspection: resolved checkout HEAD above and clean initial worktree; inspected required PRDs/harness files with line anchors. Fetched both full historical commit SHAs successfully before their subsequent `git show` reads. Initial short-ref fetch attempts failed (`couldn't find remote ref`); local objects were resolvable, then full-SHA fetches succeeded. Read STUDY and GAP sections 5, 6 and 12.4. No branch switch, commit, push or source edit.
* **Static checks, not behavioral validation:** PowerShell AST parse passed for `measure.ps1`, `qualification-protocol.ps1`, `templates.ps1`, `deploy.ps1` and `measure-gateway.ps1`.
* **Executed fixture-only checks:** `qualification-protocol.test.ps1` printed `qualification-protocol tests passed`; `measure-gateway.test.ps1` printed `Gateway measurement orchestration offline tests passed.` Both exited successfully with temporary data/CLI configuration isolated under a unique task-specific external temporary directory, removed afterward. No live collector or Azure backend was used. The existing evidence test explicitly uses synthetic observations and cannot mark anything qualified. [QT:1-3,12-64]
* Static search under `src` and the HA harness found no matches for `PreparedImage`, `working-image-profile`, `disposable.local`, `unarchived.*budget` or `unarchived_budget`; this is limited identifier-search evidence, not a proof of absence under every possible name. The current positive AzureFile template evidence is cited above. [TP:507-518]

### Required but NOT executed: qualification remains INCOMPLETE

No current Cargo build/fmt/clippy/full Rust suite, S1-S7 failing-first verification, new S8 harness test, two-process/Azurite run, local digest image execution, live image build/pull, ACA deployment/probe, resource/role/private-volume inventory, fault injection, capacity/budget/loss campaign, clock calibration, live cleanup/postflight or independent gate acceptance ran.

Reasons: the required new-profile artifacts/harness and final interface are not verified at this base, live execution is forbidden by this report assignment, and no source changes may be made to supply them. Existing fixture passes establish only existing evaluator/orchestration behavior, **not** DD-009 correctness or S8 readiness. No dependency/tool absence was inferred and no dependency restore was attempted. Exact original-resource IDs, baseline managed-group ID, current grant/quota/pricing state, profile thresholds and accepting reviewer remain **UNVERIFIED** until the future preflight resolves them.

The report is the only intentional repository-file change. Temporary fixture data was cleaned up. Delivery of this protocol is complete as a report; live qualification is not.
