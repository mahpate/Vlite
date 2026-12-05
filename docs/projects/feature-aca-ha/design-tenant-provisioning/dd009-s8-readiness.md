# DD-009 S8 live-campaign readiness (offline)

- **Status: not ready for a live run.** Coordinator decision 21 assigned the offline-testable S8 harness to the HA CI green session, under the user's delegation ("Don't stop untill HA is delivered, take your best judement in my absens for any approval"). Its slices land on `mahpate-ha-ci-green`: F2 and its follow-ups F2b to F2f and F2h, then the safety hardening with its owner review (below), F2g, the per-command driver jobs, rebased onto it, the C4 collector's owner review and conformance to decision 36, and the second writer's drop (decision 35(h)). `-Mode Run` and `-Mode Image` refuse until the coordinator's go, which waits for the product work in section 2.
- **No live action.** No slice made an Azure call (not even a read), dispatched CI or changed a PRD. The suites run every Azure-facing path against a fake ARM and fake runners.
- **What this describes.** The harness in `deploy/azure-container-apps/ha/`, cited by function name:
  - `qualify-disposable-writer.ps1`: inputs, plan, ledger, creates, cleanup, postflight and the CLI;
  - `s8-arm-transport.ps1` (ARM), `s8-secrets.ps1` (secrets and keygen), `s8-build.ps1` (the tool build), `s8-image.ps1` (phase 1), `s8-plan-commands.ps1` (the printed command lists), `s8-driver-steps.ps1` (the driver step jobs), `s8-scenarios.ps1` (the scenario table), `s8-disposable-writer-evidence.ps1` (evidence, budget and witness checks) and `s8-c4-evidence.ps1` (the C4 collector);
  - three modules the h-wiring slice wires into phase 2: `s8-log-channel.ps1` (the run actor's Log Analytics preflight, and a driver step's output lines), `s8-evidence-store.ps1` (the evidence container's readiness probe, and the create-only evidence publisher and reader) and `s8-checkpoint.ps1` (phase 2's checkpoint, after the seed step);
  - one module the run doesn't call yet: `s8-capacity.ps1` (the capacity file, section 8).
- **Safety.** [`dd009-s8-safety.md`](dd009-s8-safety.md) records the harness's safety hardening (pool 1a7ee5eb's findings F1-F6 and its secret-error fix) and the S8 owner's review of it (S1-S5). Creates send `If-None-Match: *` and deletes `If-Match`. Ownership rests on `systemData` as well as the markers. Postflight looks for each run identity's grants anywhere in the subscription (not the run actor's, section 1). Phase two's start, cleanup and postflight compare the full baseline projection. Accepted ARM operations are journaled with their kind and polled, and cleanup reconciles an interrupted delete. Live modes also require `-AttestExclusiveResourceGroup`. A driver step job's create and delete follow the same rules (section 8). Section 1 summarizes these steps; that document has the exact rules.
- **C4 evidence.** [`dd009-s8-c4-evidence.md`](dd009-s8-c4-evidence.md) is the wire contract of the GET-only C4 collector, version 1: decision 35's predicate, as decision 36 and its amendment 1 shape the packets, with worked vectors that lane B's verifier is written against. Phase 2 parses the binding step's lines with its product-half parser and retains the foundation's inputs through its retention (the h-wiring slice), but builds no packet: it stops at the checkpoint, before the foundation (section 1, Phase 2, step 12), and production C4 stays NOT PASSED.
- **History.** Decision 19 asked for this report at HA `6aabf3fa` (commit `69ad042a`), and decision 20 ruled on its gaps G1-G13. Sections 1-4 held that snapshot until slice F2 rewrote them against the implemented harness; the snapshot stays in Git history at `69ad042a`. Section 3 records how each gap was resolved.
- **Protocol.** `dd009-s8-protocol.md` is the imported pool report, amended by decision 20 and then by decisions 21-27 with rulings A and B. Where they conflict, the later amendment governs.

## 1. The harness and the live sequence

### Modes

`qualify-disposable-writer.ps1 -Mode <mode> -Manifest <file>` reads a manifest outside the checkout. Postflight also takes `-Ledger` and `-Baseline`, both outside the checkout. Every mode prints its status, `qualification=INCOMPLETE`, `azureCalls=<count>` and `reasons=[...]`; a refusal exits 1.

| Mode | Manifest | Azure calls | Prints |
|---|---|---|---|
| `ValidateInputs` | `s8-inputs` version 7 | none | `S8_INPUTS_VALID`, or `S8_REFUSED` with every reason |
| `Plan` | `s8-image-inputs` version 1 | none | `S8_PLAN`: phase 1's plan and `commands=`, its exact command list |
| `Plan` | `s8-inputs` version 7 | none | `S8_PLAN`: phase 2's plan, `commands=` and `scenarios=` (section 6) |
| `Tool` | any, with `runId` and `candidateSha` | none | `S8_TOOL_BUILT` and `tools=`: the harness's own `vlite-server` build of `candidateSha` (section 5) |
| `Image` | any | none | always `S8_REFUSED` until the go |
| `Run` | `s8-inputs` version 7 | none | `S8_REFUSED` until the go, after the same validation; without `producerPolicyApproval` it also names that refusal (h-wiring D4) |
| `Postflight` | `s8-inputs` version 7 | reads only | `S8_POSTFLIGHT_CLEAN` and `postflight=` with the four counts |

- Phase 1 (`Invoke-VLiteS8ImagePhase`) and phase 2 up to its checkpoint (`Invoke-VLiteS8PhaseTwo`) are implemented. Until the go, only the suites call them, with a fake ARM, fake runners and fake log and evidence senders.
- `Image` and `Run` also require `-AttestExclusiveResourceGroup`: exclusive write use of the group for the whole run (`dd009-s8-safety.md`). With or without it, both refuse until the go.
- Postflight runs after the input window, so it re-derives the plan without the freshness and checkout checks. Its transport admits only Inventory and GetExact (`New-VLiteS8ReadOnlyTransport`).
- The printed command lists are exact: each ARM request the transport sends, each Log Analytics query and evidence-container request, and each local command with its arguments. Values that exist only at run time are placeholders: `<repository>`, `<worktree>`, `<keygen-dir>`, an identity grant's principal, the secret values, a step's `<execution>`, the binding read's `<timespan>` and an evidence object's `<raw-sha256>`. The run actor's grant prints its principal and type, which `runActor` fixes at plan time. `Assert-VLiteS8CommandScope` refuses a list that reaches beyond the group, the run, its Log Analytics workspace and its evidence container.

### Boundary, names and tags

- **Scope.** Subscription `82506e98-9fdb-41f5-ab67-031005041a26` and resource group `vlite-ha-test-20261126` are constants. Each manifest repeats them, and every request the transport sends is under that subscription. The token request names the subscription, so the CLI default is never used. Below, `ROOT` is `/subscriptions/82506e98-9fdb-41f5-ab67-031005041a26/resourceGroups/vlite-ha-test-20261126`.
- **Baseline** (decisions 20(e) and 20(i)). The seven originals by exact ID, type and name, the one managed group `ME_vlite-ha-qual-env-20261128_vlite-ha-test-20261126_westus2` and the reused environment `vlite-ha-qual-env-20261128` are constants too. Each manifest repeats them, and any difference refuses.
- **Run names.** `R` is the manifest's `runId`, 12 lowercase hex characters. Every run resource and grant is derived from it (`Get-VLiteS8RunIds`), and the run actor's grant also from `runActor` (Inputs, below), so a manifest can neither list nor widen them. The region is `westus2`.
- **Tags.** Every taggable temporary (the registry, identities, account, apps and job) carries `vliteMeasurement=R`, `vliteMeasurementOwner=ha-harness` and `vliteMeasurementExpires` (the manifest's `createdAt` plus one day). The harness adds them, and an app or job body that carries one refuses (G8).
- **Readback markers.** Each create also records its ledger operation, plan hash and body hash on the resource: as three more tags (`vliteMeasurementOperation`, `vliteMeasurementPlan` and `vliteMeasurementBody`), as metadata on a blob container, or as the description `vlite-s8 operation=<op> plan=<sha256> body=<sha256>` on a role assignment. A readback with other markers is foreign (`Resolve-VLiteS8Operation`).

### The planned temporaries

`New-VLiteS8Plan` derives these from `R`, in creation order (`Get-VLiteS8PlanResources`). `Assert-VLiteS8PlanShape` refuses a duplicate, an original or an ID outside `ROOT`. Cleanup deletes lower ranks first (`Get-VLiteS8CleanupRank`).

| Resource | Exact ID under `ROOT/providers/` | Tagged | Cleanup rank |
|---|---|---|---|
| Registry (phase 1) | `Microsoft.ContainerRegistry/registries/vhas8Racr` | yes | 5 |
| Identity of w0 | `Microsoft.ManagedIdentity/userAssignedIdentities/vha-s8-R-id-w0` | yes | 3 |
| Identity of gw | `Microsoft.ManagedIdentity/userAssignedIdentities/vha-s8-R-id-gw` | yes | 3 |
| Identity of drv | `Microsoft.ManagedIdentity/userAssignedIdentities/vha-s8-R-id-drv` | yes | 3 |
| Storage account | `Microsoft.Storage/storageAccounts/vhas8R` | yes | 6 |
| Data container | `Microsoft.Storage/storageAccounts/vhas8R/blobServices/default/containers/s8-data` | no | 4 |
| Coordination container | `Microsoft.Storage/storageAccounts/vhas8R/blobServices/default/containers/s8-authority` | no | 4 |
| Control container | `Microsoft.Storage/storageAccounts/vhas8R/blobServices/default/containers/s8-control` | no | 4 |
| Evidence container | `Microsoft.Storage/storageAccounts/vhas8R/blobServices/default/containers/s8-evidence` | no | 4 |
| Writer app w0 | `Microsoft.App/containerApps/vha-s8-R-w0` | yes | 2 |
| Gateway app gw | `Microsoft.App/containerApps/vha-s8-R-gw` | yes | 2 |
| Driver job drv | `Microsoft.App/jobs/vha-s8-R-drv` | yes | 1 |
| Seed step job | `Microsoft.App/jobs/vha-s8-R-drv-seed` | yes | 1 |
| Binding step job | `Microsoft.App/jobs/vha-s8-R-drv-binding` | yes | 1 |

- **Counts.** 14 resources, plus 12 role assignments at rank 0, each `<registry or container ID>/providers/Microsoft.Authorization/roleAssignments/<GUID>`. The GUID is derived from `R`, the scope, the role and the assignee (an identity's resource ID, or the run actor's object ID), so a retried run derives the same exact IDs.
- **Driver step jobs** (item 5, F2g; section 8). One more job per driver command line, `Microsoft.App/jobs/vha-s8-R-drv-<step>`, after the driver job in plan order, tagged, at rank 1. Each is plan-owned, so cleanup and postflight cover it, but only as a backstop: its step creates it just in time and deletes it by exact ID once its execution ends. Decision 35(h) ruling 3 (coordinator, 2026-12-04) binds the two steps the product has today, `seed` and `binding` (section 8, "The catalog"), so the plan has their two jobs. A step name is lowercase letters and digits in hyphen-separated words, at most 8 characters with `R`'s 12, because the job name must fit the Container Apps grammar (2-32 characters, starting with a letter and ending alphanumeric). A step that can't fit refuses the plan in every mode, phase 1's too, and no name is ever truncated or hashed.
- **Nothing else.** No environment, workspace, network, file share or environment storage binding is created, and the reused environment is never written.
- **No reader** (decision 32; F2e ruling 1). Readers on seeded tenants are absent, so the plan has no reader identity, app, grant, body or secret set, and no reader control container. CR-HA-R1 adds back what it needs (section 2).
- **No second writer** (decision 35(h); coordinator ruling 2026-12-03). The seeded bootstrap is the tenant's only transfer, so the plan has no w1 identity, app, grant, body or secret set, and w0 is its one writer. w1 is deferred with the BLOCKED second-transfer rows, and CR-HA-R3 adds it back (section 2).
- **Evidence container** (decision 35(h)). `s8-evidence` holds the run's evidence packets. It is the fourth container, plan-owned like the others, so cleanup and postflight cover it; its two grants are below.
- **Phases.** Phase 1's plan owns only the registry. Phase 2 imports it by its receipt and creates the rest.
- **Bodies.** The registry is Basic with no admin user. The account is StorageV2 `Standard_ZRS`, HTTPS only, TLS 1.2, with shared-key and public blob access disabled, and local users, SFTP and the hierarchical namespace off (`isLocalUserEnabled`, `isSftpEnabled` and `isHnsEnabled` false in its creating PUT, decisions 35(c)5 and 35(h)). The containers have no public access. The apps and the job are the admitted bodies described under Inputs.
- The suite `s8-scenarios.test.ps1` checks that this table and the next equal the plan.

### Grants

Built-in roles only, with no conditions, each at the exact registry or container scope (decisions 20(f) and 25(b)). `Assert-VLiteS8PlanShape` refuses any other role or scope.

| Assignee | AcrPull on the registry | Storage Blob Data Contributor | Storage Blob Data Reader |
|---|---|---|---|
| w0 | yes | `s8-data`, `s8-authority` | `s8-control` |
| gw | yes | | `s8-control` |
| drv | yes | `s8-data`, `s8-authority`, `s8-control` | `s8-evidence` |
| run actor | | `s8-evidence` | |

- **The driver** gets only container-scope data roles, for the containers the decision-23 verbs and seed-publish write (25(b)), and it reads the evidence container so packet B can read the packets (decision 36 item 6). It has no ARM right.
- **The run actor** (decision 36 item 6) is the authenticated deployer, not a run identity: the principal phase 2 runs as. The manifest names it in `runActor` (Inputs, below), and its grant's exact ID derives from that object ID. It is the evidence container's only writer. At Run, phase 2 checks that its ARM token is that principal's before any write (Phase 2, step 3). No other assignee has evidence access, and nobody has archive (`s8-data`) access beyond w0's and drv's grants.
- **The reader's grants are dropped** (F2e ruling 1): AcrPull, Contributor on `s8-authority` (decision 26 Q9: the product keeps reader pins there), and Reader on `s8-data` and `s8-reader-control`. So are that container and the driver's Contributor on it, which nothing in S8 reaches (section 6, finding 11).
- **w1's grants are dropped** (decision 35(h)): AcrPull, Contributor on `s8-data` and `s8-authority`, and Reader on `s8-control`.

### Inputs (`s8-inputs` version 7)

`Test-VLiteS8Inputs` checks every field before any Azure call and returns every reason it finds. Each record maps a `path` and its `sha256`, relative to the manifest's directory.

- **Run actor** (version 6, decision 36 item 6). `runActor` is exactly `{ objectId, principalType }`: the authenticated deployer's object ID as a lowercase GUID, and `User` or `ServicePrincipal`. A missing or malformed `runActor`, an extra field, or a version-5 manifest refuses. The run actor's grant derives its ID from that object ID and its body's `principalType` from that type, and phase 2 checks the token against it (Phase 2, step 3).
- **Log workspace** (version 7, h-wiring D5, coordinator ruling 2026-12-04). `logWorkspaceCustomerId` is required: the original Log Analytics workspace's customer ID as a lowercase canonical GUID. It is a run input, so the repository never names the real one, and the fixtures use a synthetic GUID. A version-6 manifest refuses, by the version rule. Phase 2's LA preflight requires the workspace that the qual environment's diagnostic setting names to carry this customer ID (Phase 2, step 3), and every query goes to it.
- **Producer policy approval** (version 7, h-wiring D4, coordinator ruling 2026-12-04; decision 35(g)). `producerPolicyApproval` is optional, and exactly `{ path, sha256, commit }`. `path` is the pinned `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-s8-producer-policy.json` (schema `vlite.s8-producer-policy/1`, canonical JCS, LF, no BOM), which the owner drafts. `commit` is the HA commit it landed at: 40 lowercase hex, an ancestor of `candidateSha`, as the slice SHAs are. The document's bytes are read from Git at that commit, and must hash to `sha256`.
  - Without it, `-Mode Run` refuses, and so does `Invoke-VLiteS8PhaseTwo`, at its start check, before keygen and any Azure call: `no producer policy approval: the live run refuses at its start check (decision 35(g)); only a rehearsal (-AllowNoProducerPolicy) stops at the checkpoint instead`. Only a rehearsal before the document lands may run without it, with the explicit `-AllowNoProducerPolicy`, which defaults to refusal; the rehearsal mode itself is a later owner slice. A rehearsal stops at the checkpoint (Phase 2, step 12).
  - The validator checks the pin, the path, the commit's ancestry and the bytes' hash, not the document's content.
- **Freshness and checkout.** `createdAt` is at most one hour old and five minutes ahead. The checkout is clean and at `candidateSha`, and `harnessSha` and each slice SHA are its ancestors.
- **Slices S1-S7.** Each slice gives a SHA, artifact mappings, exact tests and a failing-first record.
  - Each artifact is hashed from its exact Git blob, at both the slice SHA and `candidateSha`.
  - The mappings must cover the required logical artifacts:
    - S1: `property`, `interleavings`;
    - S2: `preparedImage`, `privateRoot`, `bootstrapReceipt`, `cli`, `witnessLog`;
    - S3: `archiveAuthorization`, `dataAdmission`, `budgetAccounting`;
    - S4: `readerEnrollment`, `routing`;
    - S5: `lifecycleHold`, `operationReconciliation`, `regressions`, `profileMarker`, `managedTransfer`;
    - S6: `quarantine`;
    - S7: `twoProcess`, `template`, `integration`, `barrierMatrix`.
  - Each test needs expected = passed, with 0 ignored. Every artifact needs at least one test.
- **Image.** `image.reference` is a `repository@sha256:<64 hex>` digest for `linux/amd64`, equal to the phase-1 receipt's (`Test-VLiteS8ImageReceipt`).
- **Help and flags** (G2). `configurations.localImageHelp`, the image's own help output, contains the frozen S2 help line. Every flag in `flags` appears in it, and the list includes `--writer-profile` and `--writer-image-root`.
- **Identity** (20(h)). `installationId`, `scopeId`, `tenantId` and `writerProfile: disposable-v1`, as seed-publish records them.
  - `installationId` is 16 lowercase hex: S7a finding 1 (HA batch 45) makes seed-publish, `authority init` and the writer start refuse any other (`backup_policy::valid_installation`).
  - `tenantId` is 32 lowercase hex, because the seed and binding driver steps pass it as their tenant (`seed-publish --tenant-id`, `campaign-binding --tenant`; `tenant_provisioning::is_hex`).
  - The qualify suite drift-guards both rules against the product's source.
  - No `lineage` (decision 35(h) ruling 3). seed-publish generates the lineage (23(c)), so no input can know it, and an input that names one refuses as retired. The run identity takes its lineage from the binding step's product half (`scope.lineage`), after the seed step. The qualify suite checks that nothing before the seed step reads a lineage: no module the run executes before it names one outside its comments, except the retired-input refusal, and the evidence module names it only in its post-seed readers (authority show, the writer-image witness events and their run identity).
- **Limits** (G1, 20(g)).
  - `commitBudget` and `byteBudget` are nonnegative (zero is valid). Each equals the archive policy's `disposable_writer` block (`configurations.budget`), which must also set `drill_every: 0` and `retention_enabled: false` (12b).
  - `reserveBytes`, `maxReplicas`, `costUsd`, `activeSeconds` and `cleanupSeconds` must be positive. Nothing enforces the last three yet: that is the driver's.
- **Configurations.** Exactly `lifecycleFault`, `capacity`, `budget` and `localImageHelp`. `configurations.reader` (decision 26) and `writer`, `archiveAuthority` and `trustGateway` (section 7) are retired, and each refuses with its reason.
- **Bodies** (`Assert-VLiteS8Body`). One redacted body per role (w0, gw, drv), carrying secret names only. A `bodies.rd` refuses as retired (decision 32, F2f), and a `bodies.w1` as deferred (decision 35(h)).
  - Each body is in the reused environment and `westus2`, uses only its own run identity and pulls only the phase-1 digest. It sets no registry (the harness binds the run ACR) and carries no measurement tag.
  - No file share (volumes are Secret or EmptyDir), no public ingress, no `VLITE_HA_CONTROL` (barriers are S7-only, 20(b)) and no secret read from an environment variable.
  - Its secrets are exactly its role's generation-1 set from `templates.ps1`, projected as files under `/run/vlite` (`s8-secrets.ps1`). drv's set is decision 25 ruling 1's two targets plus `archive-policy-g1` (decision 35(h) ruling 3), because its seed step's seed-publish requires `--archive-policy-file`; the value is w0's exact bytes.
  - Its container's `command` is exactly `["/usr/local/bin/vlite-server"]`: no shell and no flag outside `args`, so the role checks below see the server's whole command line (F2d).
  - w0 runs `--writer-profile disposable-v1 --serve-mode writer`, with `--writer-image-root` under `/data` (ruling A). It configures no memory bindings, by flag or environment variable (`--memory-bindings-file`, `VLITE_MEMORY_BINDINGS_FILE`; decision 27(a), F2 ruling 4), and the product's startup refusal stays the backstop. gw runs `gateway`.
    - The driver job is one manual execution: parallelism 1, completions 1, retries 0 and no ingress. The writer has at most one replica. gw has at most `limits.maxReplicas`, which must equal `documents.gateway-config`'s `max_replicas`.
- **Documents** (decision 25). `archive-target`, `backend-trust`, `control-target` and `gateway-config`, projected as secrets. The targets must name the run account and its containers.
  - The control object that `gateway-config` and `backend-trust` name follows `control_state::valid_object_name` without a slash: 1-128 of `[a-z0-9._-]`, not `.` or `..`, and none of the coordination protocols' own objects. The binding step passes it as `campaign-binding --object` (decision 35(h) ruling 3).
  - The archive policy, `configurations.budget`, is projected to w0 and drv, and is schema-checked (`Assert-VLiteS8ArchivePolicy`; decision 35(h) ruling 3). It holds only `backup_policy.rs` Policy's fields, whose structs each deny unknown fields, so it carries no credential field. Its target must be exactly `documents.archive-target`'s account, auth, container, coordination container and prefix, which seed-publish and the writer require (`check_writer_target`), and it must set `enabled` and `archive.enabled` to true (`read_writer_policy`). The qualify suite drift-guards the fields and both checks.
- **Tools** (D3 ruling 1). `tools.vliteServer` is the harness's own build of `candidateSha` (Tool mode), pinned by SHA-256. Its build receipt, `tools.vliteServerBuild`, is checked again against the binary (section 5).
- **Retention and approvals.** The evidence location, duration, ACL and reviewer, and the approvals record by hash.
- Validation checks artifacts and hashes, not whether an approval or a test report is true.

### Phase 1: the image

Phase 1 (`Invoke-VLiteS8ImagePhase`, `s8-image.ps1`) runs from its own manifest, `s8-image-inputs` version 1 (`runId`, `candidateSha`, `harnessSha`, `createdAt` and `infrastructure`), before the deployment manifest exists. Its plan owns only the run ACR.

1. **Token.** `az account get-access-token --subscription <S8 subscription> --resource https://management.azure.com/`.
2. **Baseline.** One Inventory (below), saved to the external baseline file (`vlite.s8-baseline/1`). It is written once and never replaced, and phase 2 never takes its own.
3. **The ACR.** Created through the ledgered create path (below): Basic, with no admin user.
4. **The build.**
   - `git worktree add --detach <worktree> <candidateSha>`, with HEAD verified and the tree clean.
   - `az acr build --registry vhas8Racr --image vlite-s8:<candidateSha> --file Dockerfile --target api --platform linux/amd64 --timeout 14400 --no-logs --output json <worktree>`. It uses the production target with default build arguments, so the image's build stage runs its tests (decision 20(b)).
   - `az acr repository show` reads the digest. The run must have pushed exactly that image, and nothing else.
   - The worktree is then removed.
5. **Receipt** `vlite.s8-image-receipt/2`. It records:
   - the run ID, candidate, registry ID, login server, repository, tag, digest and platform;
   - the Dockerfile and target, `buildArgs: []`, the build's run ID and time;
   - the phase-1 plan hash, the registry's operation ID, body hash and tags, and the baseline file's SHA-256.

### Phase 2: the deployment

Phase 2 (`Invoke-VLiteS8PhaseTwo`) is implemented up to its checkpoint, where it stops (the h-wiring slice: report 879c99a7 section 7's steps 6-8 as decisions 35 and 36 adopted them, with the coordinator's rulings on D1-D6, 2026-12-04):

1. **Validate** every input (above) and derive the plan. The plan imports the registry from the receipt. Without `producerPolicyApproval`, phase 2 refuses here, before keygen and any Azure call, unless `-AllowNoProducerPolicy` (Inputs, above); with it, the document's bytes are read from Git at the approval's commit and must hash to its pin.
2. **Keygen** (D3 ruling 2).
   - `<tools.vliteServer> gateway-keygen --kid <gateway-config active_kid> --generation 1 --signing-key-out <keygen-dir>/signing-key --public-bundle-out <keygen-dir>/public-keys.json`.
   - It runs in a fresh private directory outside the repository, input and evidence trees, ACL'd to the current user. Both files are read into memory, then deleted with the directory. Any failure refuses, with no retry.
   - The seed lives only in memory and in the gw PUT body.
3. **Start check** (`Assert-VLiteS8PhaseTwoStart`). A complete Inventory must equal the phase-1 baseline plus exactly the run ACR, tagged with this run. There must be no role assignment, route or shared reference.
   - **Run actor** (decision 36 item 6). Then the principal phase 2 runs as must be the manifest's `runActor`. The live probe runs the sender's own token command (`az account get-access-token --subscription <S8 subscription> --resource https://management.azure.com/`) and decodes only the token payload's `oid` claim, locally. The token is never printed, logged or kept. That value must equal `runActor.objectId` exactly (ordinal, so a case variant refuses), or phase 2 refuses with `the authenticated run actor is not the plan's runActor`, before the capacity read and any write.
   - **LA preflight** (h-wiring; coordinator ruling 1 and D5). Then `Test-VLiteS8LogPreflight` (`s8-log-channel.ps1`, section 2), with the injected log sender and an ARM reader bound to the transport's GET-only `ReadRaw`: three exact GETs, of the qual environment, its diagnostic settings and the original workspace, whose `properties.customerId` must equal `logWorkspaceCustomerId` (both as lowercase canonical GUIDs), then one pinned query of that workspace. It runs before the capacity read and any write. A refusal is the log channel's pinned message, and nothing is ever granted on the workspace.
   - **Its evidence, buffered** (D1). The evidence container doesn't exist yet, so the preflight keeps the three reads' exact bodies, the query text and the deciding response in memory. The phase-2 result records them at once by their requests, statuses, SHA-256s and deciding fields, with no retention revision until step 9 publishes them.
4. **Capacity** (item 5 condition 6, `Test-VLiteS8EnvironmentCapacity`). One read of the reused environment's usages (ManagedEnvironmentUsages_List). Its `ManagedEnvironmentConsumptionCores` quota must have room for the plan's demand: each app at its maximum replicas times its `resources.cpu`, the driver job's one replica, and the largest step concurrency (one step job) at drv's cpu. That is `limit − currentValue ≥ demand`, with equality admitted, in decimal arithmetic. A missing, duplicate or malformed quota, another unit than `Count`, or a shortfall refuses before any write, and phase 2 doesn't start. A body without a positive cpu refuses the plan.
   - The coordinator asked for the environment's app and job limit. ACA's quotas page (dated 2026-10-09) lists no count of apps or jobs per environment. For consumption workloads, its one per-environment quota is Managed Environment Consumption Cores: "the sum of cores requested by each active replica across all apps in the environment". So that is what this checks. The page doesn't say whether a job execution's replica counts, so the demand counts it, which is conservative.
   - The ruling says "before go". No Azure read happens before the coordinator's go, so the check is phase 2's first step after the start inventory, before its first write. The evidence is the quota's name, limit and current value, and the demand.
   - The demand assumes no two revisions of an app run at once: the driver activates and deactivates revisions (ruling A) and never changes an app's template. A driver step that does would add that app's overlap.
5. **Import** (`Import-VLiteS8Registry`). The ACR must read back `Succeeded`, with the receipt's operation, plan and body markers and its tags. It is ledgered as `IMPORT`.
6. **Creates** (`Invoke-VLiteS8Provision`), in plan order: the three identities, the account, the four containers, then the 12 grants. An identity's grant binds the principal that its identity's readback recorded; the run actor's binds `runActor.objectId`, with `runActor.principalType` as its `principalType`.
7. **The capacity probe** (designed in section 8 and ruled on there, F2d rulings 1-3; not implemented). Once S2's slice C2 lands, the driver job is created first, and one execution of its own template runs the probe on the writers' volume spec. Like all of phase 2, it waits only for Run's go. The collector reads the probe's manifest, and the capacity file is generated before any writer exists. The order in step 8 then becomes drv, w0, gw (F2d ruling 3).
8. **Apps and the job** (`Invoke-VLiteS8ProvisionApps`), in the order w0, gw, drv, once every create above is `Confirmed`.
   - Each body is the admitted body plus the run tags and the run ACR, pulled with the role's own identity. The ledger hashes that body, and only the PUT adds the secret values.
   - The keygen material exists only in this process, so app creation never resumes in another one. A failed run is cleaned up and run again.
   - The plan has no reader app, and provisioning refuses rd (decision 32, section 2). Nor has it a second writer, and provisioning refuses w1 (decision 35(h), section 2).
9. **The evidence container** (D2 and D1). The run actor's writes there wait for its grant to take effect: `Wait-VLiteS8EvidenceReady` (`s8-evidence-store.ps1`) GETs the reserved absent name, `objects/` and 64 zeros, under the run actor's Entra token for Azure Storage.
   - A 404 `BlobNotFound` is ready. A 403, a GET with no answer (no exchange, or a body that didn't arrive whole or by its deadline, ruling 5), a 408, a 429 or a 5xx GETs again 15 seconds later, or after a 408's, 429's or 5xx's `Retry-After` when that is longer (at most 600 seconds), all within the same 40 GETs. A 200 is a foreign object in the run's container and refuses at once, and any other answer refuses.
   - After the 40th, phase 2 stops with `the run actor's grant on the evidence container did not take effect within 40 GETs 15 s apart (h-wiring D2); phase 2 stops, and cleanup removes the run`. The result records each GET's answer and each wait.
   - Then the C4 retention (`New-VLiteS8C4Retention`) over the create-only publisher (`New-VLiteS8EvidencePublisher`), and step 3's five buffered objects, first, in order (`Publish-VLiteS8PreflightEvidence`): each published under its raw SHA-256, read back by the publisher, then read again as packet B reads it (`Read-VLiteS8EvidenceObject`). Each must read back byte for byte and hash to the SHA-256 the result recorded at step 3. Anything else stops with `the LA preflight's evidence does not read back as the SHA-256 the phase-2 result recorded (h-wiring D1); phase 2 stops`, and the result keeps no reference to it: there is never a provisional revision.
10. **The seed** (decision 35(h) ruling 3; D2 and D3). drv's archive grants must have taken effect: the seed's first request waits until 600 seconds after the last drv grant's ledgered confirmation, through the injected clock and sleep (`Wait-VLiteS8DrvGrants`), and the result records that confirmation, the floor, each wait and the start. Then the seed step job (section 8) runs `authority seed-publish` with the run identity's installation, scope and tenant and the derived seed ID, nothing else. Its execution must end `Succeeded`, after the step deleted its job. Otherwise phase 2 stops with `the seed step's execution did not end Succeeded: drv archive grants not yet effective, or another seed-publish failure, since its output is never read (h-wiring D2 and D3); phase 2 stops, and cleanup removes the run so it reruns cleanly`. Its output is never read: seed-publish prints its receipt as unmarked pretty JSON, which the marker-line channel can't carry, and nothing reads its `<seed-id>.seed-publish-receipt.json` (a source guard in the qualify suite). The binding is the seed's check.
11. **The binding** (decision 35(h) ruling 3). The binding step job runs `tenant-deployment campaign-binding` over the gateway's control object. Its execution must end `Succeeded`, or phase 2 stops with `the binding step's execution did not end Succeeded (campaign-binding is the seed's check, h-wiring D3); phase 2 stops before the checkpoint`. After the step deleted its job, `Read-VLiteS8StepOutput` reads its four marker lines (`vlite.dd009-product-binding/1`, `vlite.dd009-seed-authorization/1`, `vlite.dd009-seed-intent/1` and `vlite.dd009-seed-receipt/1`, in that order) from that execution's replicas in the run's workspace, from 300 seconds before the time taken just before the job's create, and retains the query text and the deciding response create-only. Lines that never appear stop with `the binding step's four marker lines were not in the workspace within the read's bound; phase 2 stops before the checkpoint`. `ConvertFrom-VLiteS8C4ProductLines` parses them as C4's product half.
12. **The checkpoint** (`s8-checkpoint.ps1`; D4 and D6). It retains, each create-only, what the foundation packet is taken over:
    - each identity's incarnation (D6): one fresh exact GET of w0's, gw's and drv's identity through `ReadRaw` (Microsoft.ManagedIdentity 2023-01-31, the request C4 makes), never its create's readback. Its ID must be the identity's, and its `properties.principalId` and `properties.clientId` the ones its create ledgered; its exact bytes are retained (`application/json`). A read that fails or names other IDs stops phase 2 with `an identity's fresh readback does not name the principal and client IDs its create ledgered (h-wiring D6); phase 2 stops before the foundation`;
    - the seed authorization, intent and receipt, exactly as campaign-binding printed them (`application/json`);
    - the ledger's exact bytes through the checkpoint (`application/x-ndjson`), read as packet B reads them (`Measure-VLiteS8C4Ledger`), with their line count. Packet B keys its latest line per resource, and a job create's retry (ruling 2) is a later operation on the same job, so the checkpoint compares the latest record of each resource's last operation;
    - with the approval, the producer policy document's bytes as step 1 read them (`application/json`).
    - Then phase 2 stops. A rehearsal stops with D4's `no producer policy approval: the foundation is not produced`. A run with the approval stops with `the foundation packet is not produced: its Expected needs binary_sha256, platform and phase1_plan, which phase 2 has no source for (the h-wiring conflict, reported to the coordinator); phase 2 stops at the checkpoint` (section 2). Either way the run's normal cleanup removes it.

The result is filled as phase 2 goes, so a caller that catches a stop still holds what it recorded. A phase 2 that reaches the checkpoint ledgers 26 operations: the import, 23 creates, and the seed and binding step jobs, which their steps create and delete. `-Mode Plan` prints, after the start inventory, the preflight's three GETs, the query API's token and its one query, then the usages read; for each create the absence GET, the PUT with its `If-None-Match` (named by its operation and body hash, with the injected secret names), the operation polls when the PUT is accepted, the GETs until it settles and the readback; then the storage token, the readiness GET and the five publishes, each with its readback and packet B's read; the seed's and the binding's step commands (section 8); the binding's query and its two publishes; and the checkpoint's three identity GETs and its publishes. A publish is printed with its `If-None-Match: *` and `objects/<raw-sha256>`, and each bounded wait with when it ends.

### Inventory (decision 20(e))

`Get-VLiteS8ArmInventory` reads six lists, following each `nextLink` to its end (at most 50 pages, 16 MiB per response):
- the group's resources;
- the subscription's resource groups, from which it keeps the target group and every `ME_` group;
- the role assignments at or under the group. Inherited management-group and subscription grants are dropped as out of scope;
- the reused environment's HTTP route configs, storages and Dapr components. A storage or component that names a run resource is a shared reference.

Then it reads both original environments, the original app, both NSGs, the VNET and the workspace (F5; the VNET's subnets by the fields S4 lists). With the reused environment's storages and Dapr components, they form the safety projection that phase two's start, cleanup and postflight compare, along with every original's and group's tags.

`Assert-VLiteS8Inventory` requires:
- exactly the seven originals;
- no `vliteMeasurement` tag on any resource or group;
- exactly the one `ME_` group;
- no role assignment at or under `ROOT`;
- no routes and no shared references.

### Ledger

Every create, import and delete is ledgered in an external `ledger.jsonl` (`New-VLiteS8LedgerWriter`). Each transition is one canonical JSON record, appended and flushed to disk before the harness acts on it. The latest record of each operation is its state (`Read-VLiteS8Ledger`).

- **Fields.** The report's ledger fields (its section 4), plus the safety fields `createdAt`, `ownershipProof`, `operationUrl` and `operationKind`, `deleteOperationUrl` and `deleteOperationKind`, `deleteAccepted` and `exclusiveResourceGroup` (`dd009-s8-safety.md`); `etag` now holds the last ownership readback's ETag. `result` is `Planned`, `Dispatched`, `Confirmed`, `Unknown` or `Absent`, and `cleanupState` is `NotStarted`, `Dispatched`, `Confirmed` or `Unknown`.
- **A create** (`Add-VLiteS8LedgerIntent`, `Invoke-VLiteS8Create`):
  1. The ID must be plan-owned. A container's account and a grant's scope must already be `Confirmed`, and so must an identity grant's identity, with its principal. The run actor's grant binds `runActor` instead.
  2. An exact GET must report it absent and settled. The hash of that observation is recorded.
  3. `Planned` is flushed, with the expected tags and the desired body's SHA-256, and then `Dispatched`, with the API version.
  4. One PUT with `If-None-Match: *`. If ARM accepts it with an operation header, the URL and its kind are journaled before they are polled to a terminal state; a 202 without one refuses. Then GETs until it is present and settled (every 10 seconds, for at most 30 minutes).
  5. The readback must carry the operation, plan and body markers and the tags. A grant must also show the same principal, role and scope. Then the record is `Confirmed`, and an identity's principal and client IDs are recorded, once. On that first confirmation `systemData` must show a genuine create (`createdAt` equal to `lastModifiedAt`, by the same creator), and its `createdAt` and the ETag are recorded (`ownershipProof=systemData`, or `markers-only` when the provider returns no `systemData`).
  - Anything else is `Unknown`. An `Unknown` create is never retried or replayed, and cleanup refuses it, because a GET 404 cannot exclude a delayed create. Provisioning refuses to continue past any operation that isn't `Confirmed`. A 409 or 412, or `systemData` that shows an update, also marks the record foreign, and a foreign record is never adopted or deleted.
- **Job-create retry** (coordinator ruling 2, 2026-12-04). For drv and each per-command step job only, the operation's known terminal `Failed` permits at most two same-name re-creates, never an update. Each failed attempt retains the operation's terminal body and the exact GET body with their SHA-256 in `jobCreate`. Its ownership-confirmed, ETag-conditional DELETE is ledgered and polled like cleanup; an exact settled 404 must follow, then the next attempt's own absence GET, `Planned` and `Dispatched`. The operation IDs are the base ID, `-retry1` and `-retry2`. A third failure stops with `job create Failed after three attempts; the run stops and normal cleanup deletes it by exact ID`. A `Succeeded` job must also provision `Succeeded` and match the admitted PUT's job projection; a mismatch is never started and stays owned for cleanup. Container app creates are unchanged. `Unknown`, canceled operations, malformed responses, deadlines and HTTP errors never authorize this retry. Both printed job-create lists include the two conditional DELETE/404/PUT/poll branches.
- **Job-create crashes.** No new process replays any create or re-create, even after a completely flushed deleted attempt. The ledger reader admits a new same-resource operation only after its immediate, retained Failed predecessor is `Absent/Confirmed`, with the deterministic next ID; superseded attempts cannot change. Existing reconciliation may poll a saved accepted create and confirm ownership for cleanup, retaining its Failed bodies, but never creates or starts it. An interrupted failed-job DELETE is read/polled only: accepted deletion plus exact absence confirms it without replay; still-present or ambiguous state stops for manual reconciliation. The safety document lists every flush boundary.
- **Fixed fields.** An operation's sequence, resource, body hash and absence hash never change after its first record. Its principal, client and API version are set once.
- **Driver step jobs** (item 5). Three more fields are null on every other record. `stepValues` holds the step's admitted run-time values, fixed from its first record; they are command-line arguments, which ARM returns in every readback, so never secret. `executionStatus` is `Dispatched`, flushed before the one start, then the execution's last read status. `executionName` is set once, with the first status. The reader refuses a step value on another record, an execution without a step, a status cleared once set, `Dispatched` with a name, a status without one, and a renamed execution.
- **Torn records.** A crash can tear only the last append, whose action never ran. The reader refuses a torn ledger, and a person reconciles it.

### Scenario steps

`-Mode Plan` prints the scenario table (section 6) after phase 2's command list, which covers the creates, cleanup and postflight. The scenario driver isn't implemented, and Run refuses before it (section 2). Its offline-tested parts:
- the fault actions and their scope (`Get-VLiteS8FaultActions`, `Assert-VLiteS8FaultActionScope`);
- the witness-log parser (`ConvertFrom-VLiteS8WitnessLog`, decision 25(c)) and the `authority show` check (`Test-VLiteS8AuthorityShow`);
- the evidence validator (`Test-VLiteS8Evidence`) and the budget-trial check (`Test-VLiteS8Budget`).

### Cleanup and postflight

`Remove-VLiteS8Run` deletes only what the ledger owns, by exact ID.

- **Preconditions.** Trusted controller observations bound to `planSha256`: the evidence exported (with its manifest's SHA-256), the processes stopped, handles closed, pins settled and operations settled. They are never a `WriterFenceProof` or `ActuatorStopped`. Every ledger record must be `Confirmed` or `Absent`, and none may be foreign. A delete that an earlier run left `Dispatched` or `Unknown` is reconciled when its turn comes: its saved operation settles first, and the exact GET decides (F4 and S3 in `dd009-s8-safety.md`).
- **Inventory check.** A fresh Inventory must still show:
  - the originals and both groups, unchanged in every projected field, ordinary tags included, and with no run tag;
  - the same safety projection and the one `ME_` group;
  - no routes or shared references, and nothing foreign.
  - A foreign resource or grant stops cleanup and is left untouched.
- **Order.** By rank, then ledger sequence: grants, the job, apps, identities, containers, the registry, and the account last. Before each delete, every dependent must read absent: its children and grants, every grant, and, for an identity, the registry or the account, the apps and the job.
- **Each delete.**
  1. The readback must resolve to `Confirmed`, with the `systemData.createdAt` its ledger recorded.
  2. Persist `cleanupState=Dispatched`.
  3. One DELETE, with `If-Match` set to the readback's ETag when it has one. Its acceptance is journaled as the accepted-delete receipt, with the operation URL and kind when ARM returns one, and that operation is polled; a 201 or 202 without one refuses. Then GETs until it is absent, then an absence check.
  4. Persist `Absent`, with the hash of the absence receipt.
  - Any failure persists `Unknown` and stops; a 409 or 412 also marks the record foreign.
- **Never:** delete by tag or query, delete the group, or touch an original, the reused environment or the `ME_` group.

`-Mode Postflight` (`Test-VLiteS8Postflight`) only reads:
- every ledgered resource is `Absent` with cleanup `Confirmed`, and an exact GET confirms it;
- every planned resource and grant reads absent, ledgered or not;
- a fresh Inventory passes the baseline rules, and its safety projection equals the baseline's byte for byte;
- no run identity's principal in the ledger's history holds a role assignment that the subscription's principal-scoped list returns (F3). A survivor fails postflight by its ID and is never deleted automatically. The run actor is left out of this scan (decision 36 item 6): it holds pre-existing, inherited assignments the run never made. Its run grant is read exact-absent with every planned grant (above), and the baseline's zero role assignments at or under the group cover the rest;
- it prints the four counts. The expected end state is `7 resources / 0 tagged / 1 ME_ group / 0 role assignments` (20(e)).

## 2. What the live run still waits for

`-Mode Run` and `-Mode Image` refuse until the coordinator's go. The coordinator gives it only when the product side is ready for the campaign: S2d, S3 B1 and the hooks, the S5 decision-23 core, S6 slices C-E, K1b and K2b. Beyond the go:

| Prerequisite | What waits for it | How the harness holds it |
|---|---|---|
| S5 slice E (23(e)) | Every driver execution, so every transfer and every row that uses the driver | Those rows require it, and `Assert-VLiteS8Scenarios` refuses a driver row that doesn't |
| K2b (decision 26 addendum 2) | S8-09-set-readers | That row requires it |
| A producer of the reader's `generate_dd009` document (absent by decision 32; boundary CR-HA-R1) | The reader app and S8-09, absent in this delivery | No row uses rd (`Assert-VLiteS8Scenarios`), and S8-09 is NOT PASSED. The plan has no reader identity, app, grant, body, secret set or control container (F2f), and `Get-VLiteS8AppHashedBody`, `Invoke-VLiteS8ProvisionApps` and `Get-VLiteS8SecretValues` refuse rd |
| S6 slice C, wired by S2's slice C2 (24(d)) | Every disposable writer start, so w0's | Not yet encoded: `configurations.capacity` stays hash-only. Section 8 designs the generator |
| The capacity secret in `templates.ps1` | The writer's secret set, which is exactly `templates.ps1`'s generation-1 set (D3 ruling 1) | Section 8 |
| S2's capacity probe (slice C2, F2 ruling Q2) and an approved capacity record | The capacity file: the probe gives the platform and the volume, the record the budget and envelope (24(d)) | Section 8 |
| S6 C1″ (`1cd33b88`, in batch 27): `MAX_LEDGER_BYTES` is 1 MiB | The capacity file's headroom H (decision 31(b)) | Section 8 |
| Each writer scenario's S and planned snapshots and checkpoints (decision 31(b), with F2d ruling 4's journal term J), and decision 31(c) (S3) | The capacity file's budget check | Declared with the driver steps; re-derived when 31(c) lands (section 8) |
| The S8 driver steps (23(f): the CI child), after S5 slice E | Every live and refusal row | Run refuses before any scenario step |
| The qual environment's diagnostic setting `vlite-ha-qual-env-20261128`, an original resource that is read-only to the run (coordinator ruling 1, 2026-12-04) | Phase 2, every driver step's output and every app witness | `Test-VLiteS8LogPreflight` (`s8-log-channel.ps1`) reads the qual environment with Microsoft.App 2024-03-01 and its diagnostic settings with Microsoft.Insights 2021-05-01-preview, both through the injected GET-only ARM reader. The environment must send its logs to `azure-monitor`, with a null `logAnalyticsConfiguration`. It must have exactly one setting, which targets the original workspace's ARM ID (compared case-insensitively) with `ContainerAppConsoleLogs` enabled. Neither resource is written. Every refusal is the pinned preflight message. Phase 2 runs it after the run-actor check, before the capacity read and any write, with its reads through the transport's GET-only `ReadRaw` (section 1, Phase 2, step 3) |
| The run actor's read access to the original workspace `workspace-vlitehatest202611267IQS`, whose customer ID is the run's input (no grant is ever created for it) | Phase 2, every driver step's output and every app witness | `Test-VLiteS8LogQueryAccess` (`s8-log-channel.ps1`) reads `ContainerAppConsoleLogs \| take 0` with GETs. It checks for `TimeGenerated:datetime`, `JobName:string`, `ContainerGroupName:string`, `Log:string` and `_ResourceId:string`, each exactly once. `Test-VLiteS8LogPreflight` runs it after its three ARM reads, the third of the original workspace, whose `properties.customerId` must equal `logWorkspaceCustomerId` as lowercase canonical GUIDs (h-wiring D5). A failure stops the run before phase 2's first write with the pinned message, never a grant (section 1, Phase 2, step 3) |
| The producer policy document `dd009-s8-producer-policy.json` (`vlite.s8-producer-policy/1`), which the owner drafts, and its approval in the inputs (h-wiring D4, decision 35(g)) | The live run, and the foundation's `PolicyApproval` | `-Mode Run`, and `Invoke-VLiteS8PhaseTwo` without `-AllowNoProducerPolicy`, refuse at the start check without `producerPolicyApproval`, or when the document's bytes at its commit don't hash to its pin (section 1, Inputs). With it, the checkpoint retains those bytes create-only |
| The foundation's three image facts: the writer image's `binary_sha256` and `platform` (with its filesystem), and `phase1_plan`, the retained bytes of phase 1's plan (decision 36; the h-wiring conflict, reported to the coordinator 2026-12-04) | The foundation packet (`New-VLiteS8C4Foundation`), and so every C4 packet | `Assert-VLiteS8C4Expected` and the binding schema require them. `binary_sha256` and the filesystem are the writer-image probe's observation (`vlite.writer-image-measurement/1`), which no catalog step runs; phase 2 holds only the receipt's `phase1PlanSha256`, and the receipt's platform is `linux/amd64`, not C4's `x86_64` with a filesystem. Phase 2 retains every other foundation input at its checkpoint, then stops there with the pinned conflict message instead of inventing them (section 1, Phase 2, step 12). Separately, `Test-VLiteS8C4` flags `c4_image_drift` for every scanned app or job whose image is not the run's, originals included, and the original app `vlite-ha-test-20261126` is in the group, so a live foundation would evaluate as refused; the worked vectors list no original app |
| S7's scenario rows (decision 29) | The offline rows that cite them | Section 6 names each row's S7 cases |

- **The reader app: absent by decision 32** (coordinator, 2026-12-02). Readers on seeded tenants are absent in this delivery. rd stays refused and uncreated, S8-09 is NOT PASSED, S8-09-set-readers stays the `archive_target_unbound` refusal row, and there is no reader-bytes CLI or driver step. The boundary is CR-HA-R1.
  - What F2 found still holds. rd's `reader.json` would be the exact `generate_dd009` output for a `VerifiedEnrollment`, derived from the run's own authenticated `claim.json` and `first-head.json`, and no product entry point produces it: `generate` and `generate_dd009` (`tenant_provisioning/reader_inputs.rs`) are `pub(super)`, and nothing outside their tests calls them. `set_readers` refuses the seeded tenant first, at `archive_target_unbound` (ruling B).
  - A binding alone wouldn't help. The pool design report b641e9d6 (`6ad17c23`, `reports/b641e9d6dbc04a0f8cbbc73591d934b7/`) shows that a production reader also stops at `reader_enrollment_unproven`, `pin_scope_unproven`, `reader_secret_source_unproven` and `create_primitive_unproven`, and that the binary itself stops at `projection_freshness_unproven`. All five are NOT PASSED gates, and S8-09 records them.
  - So the one transfer S8 runs, the bootstrap, takes the no-reader path. Its closure's only source is decision 32(b)'s authentic seeded-ABSENT proof, valid only while all six of C1-C6 hold: WP-B3's evidence module (`dd009-no-readers-evidence.md`, `1ea5d332`), WP-B1's seed ABSENT approval record (S5 and S2) and WP-B4's production adapter (S5, with E7). For seeded tenants, 32(b) replaced the earlier premise, K3's `NoReadersRequired` from empty reader inventories (32(a)), and a desired count of zero was never evidence. Without that proof the closure fails closed and stays `Pending`, never success by omission.
  - K1b was a prerequisite of the reader alone, so no row waits for it now. K2b stays S8-09-set-readers'.
  - **Its footprint is dropped** (F2e ruling 1, coordinator, 2026-12-03): the rd identity, its four grants (including the Contributor on `s8-authority` that no process used), the `bodies.rd` input and its body rule, and rd's secret set with its `reader.json` projection. The reader control container `s8-reader-control` and the driver's Contributor on it went too, because nothing in S8 reaches them (section 6, finding 11). That takes the plan from 5 identities, 4 containers and 19 grants to 4, 3 and 14. The phase-1 baseline and postflight's end state stay 7/0/1/0. CR-HA-R1 adds back what it needs.
  - **An entry requirement for CR-HA-R1** (F2e ruling 2, coordinator, 2026-12-03). Any CR-HA-R1 binder must either go through `bind()` or extend the bind drift guard (section 6, ruling B) to cover itself, with a test. Otherwise a binder outside `bind()` could bind a seeded tenant's archive target without tripping the guard, and S8-09-set-readers' premise would go stale silently. The premise itself is unchanged, and the live row still fails closed on its exact code.
- **Second transfers: blocked by decision 33(d)** (amending 23(f), 2026-12-03). On Container Apps the seeded bootstrap lands and serves, but its suffix stays `Pending` with custody held (33(b)), and the held slot refuses the tenant's next transfer. So the bootstrap is the only transfer S8 runs. S8-05, S8-06A, S8-08, S8-11 and S8-12 are BLOCKED / NOT EXECUTED, and slice E alone doesn't unblock them (section 6, finding 12).
- **The second writer: deferred by decision 35(h)** (coordinator ruling, 2026-12-03). The seeded bootstrap is the tenant's only transfer, so no row that isn't BLOCKED can activate w1. Kept idle, w1 would hold a writer-capable archive credential that the S8 C4 evidence would have to list and justify (decision 34(d)).
  - So its footprint is dropped, the way F2f dropped the reader's: the w1 identity and app, its AcrPull, its Contributors on `s8-data` and `s8-authority` and its Reader on `s8-control`, `bodies.w1` and its body rule, its secret set, and S8-01's and S8-02's observations of it at 0 replicas. That takes the plan from 4 identities, 3 apps and 14 grants to 3, 2 and 10. The phase-1 baseline and postflight's end state stay 7/0/1/0.
  - w1 is deferred with the BLOCKED second-transfer rows, S8-05, S8-06A, S8-08, S8-11 and S8-12, and CR-HA-R3 adds it back. Decision 35(c)1 records w1 as absent.
  - A `bodies.w1` refuses as deferred, and `Get-VLiteS8AppHashedBody`, `Invoke-VLiteS8ProvisionApps`, `Get-VLiteS8SecretValues` and `Assert-VLiteS8Scenarios` refuse w1, each with its own pinned decision-35(h) message.
  - The S8 owner confirmed that the later live refusal of a second transfer doesn't need w1: a transfer request names its target app only as a resource-ID string, and the product makes no ARM call.
- **The safety rules' live behaviour.** `dd009-s8-safety.md` lists, for each ARM type the harness creates, what only a live call can show: whether the provider accepts and honours the conditional headers, whether it returns `systemData` with `createdAt` equal to `lastModifiedAt` on a genuine create, and which operation header each create and DELETE returns. All of it is unverified offline. The coordinator's planned rehearsal of phase 1 and phase 2's creates fills that table on run-owned resources only; a rehearsal is never S8 evidence.
- **The capacity flag.** Since batch 35, S2's C2d part 1 (`8d8ca300`, on S6 slice C1's parser, on HA since batch 26) makes every disposable-v1 writer start require `--writer-image-capacity-file`. Without it the start refuses `invalid_arguments` before anything else, and `prepare_image` loads the file, checks its platform and opens the volume's capacity ledger before it reads the authority (section 6, S8-03's drift guard). So w0's body must carry the file section 8's generator writes, or no S8-03 refusal row reaches the read; the driver wiring (F2d) adds it.
- **Covered offline.** An offline row counts as covered only once its S7 or S6 case has landed and passes at `candidateSha`, as the inputs' slice mappings evidence. S7a (batch 23) landed only the harness infrastructure, and S7's scenario rows land one by one (decision 29).

## 3. Gaps G1-G13: how each was resolved

| Gap | Ruling | How the harness implements it | Still open |
|---|---|---|---|
| G1 zero budget | 20(g) | `Test-VLiteS8Inputs` accepts nonnegative budgets equal to the archive policy's. `Test-VLiteS8Budget` accepts an explicit zero: every write refused with `writer_unarchived_budget_exceeded`, and no unarchived or reserved frame | |
| G2 S2 flags | | Inputs require the frozen help line and all seven flags | |
| G3 profile identity | 20(h), 23(c) | `identity.writerProfile` is `disposable-v1`. S5 maps `profileMarker` and `managedTransfer`. There is no profile file | |
| G4 fresh install | 20(a), amended by 23(c) | S8-03 is the seeded install: seed-publish, then the bootstrap transfer. The fresh install is an offline refusal row | Not live-qualified (E4 ruling 1) |
| G5 barrier control | 20(b) | Production image only. Bodies with `VLITE_HA_CONTROL` refuse. Platform faults are revision actions | Barrier cases are S7's |
| G6 attempt witnesses | 20(c), 25(c) | `ConvertFrom-VLiteS8WitnessEvent` admits exactly 25(c)'s fields | Live collection is the driver's |
| G7 image path | 20(d) | Phase 1 and its receipt; the phase-1 baseline is bound into phase 2 | Image refuses until the go |
| G8 run tags | | The harness adds the run tags to each body before hashing it | |
| G9 inventory scope | 20(e) | Assignments at or under the group, with inherited ones dropped; the target group and the `ME_` groups | |
| G10 transport, creates, CLI | 21 | `s8-arm-transport.ps1`, the ledgered creates, the apps and job, the driver step jobs and the environment's core quota (item 5, F2g), Tool, Image and Postflight modes, and the exact command lists | Run refuses until the go |
| G11 reader | 20(f), amended by 26 (Q7, Q9) and 32 | No reader input and no pins container. Since F2f the plan has no reader at all: no identity, app, grant, body, secret set or control container | CR-HA-R1 (section 2) |
| G12 capacity input | 24(d) | `configurations.capacity` stays hash-only | The generator (section 8) |
| G13 originals | 20(e) | Constants that each manifest repeats | |

Findings after decision 20 are in sections 5-8: the tool-build inputs (5), the scenario table's findings and rulings (6), the retired records (7) and the capacity file (8).

## 4. Offline suites

The HA PowerShell suites run as the `ha-powershell` CI job runs them: every `*.test.ps1` suite and `test.ps1` on pwsh, and the eight S8 suites on Windows PowerShell 5.1 as well. Each runs as `& <shell> -NoProfile -NonInteractive -ExecutionPolicy Bypass -File <suite>`, and none contacts Azure. The counts are at this commit, with pwsh 7.6 and Windows PowerShell 5.1, and with CI's `CARGO_PROFILE_DEV_DEBUG` and `CARGO_PROFILE_TEST_DEBUG` set.

| Suite | Under test | pwsh | Windows PowerShell 5.1 |
|---|---|---|---|
| `qualify-disposable-writer.test.ps1` | `qualify-disposable-writer.ps1`, with `s8-build.ps1`, `s8-image.ps1`, `s8-secrets.ps1`, `s8-plan-commands.ps1`, `s8-driver-steps.ps1` and `s8-checkpoint.ps1` | 2906 checks | 2906 checks |
| `s8-scenarios.test.ps1` | `s8-scenarios.ps1`, and sections 1 and 6 of this report | 597 checks | 597 checks |
| `s8-arm-transport.test.ps1` | `s8-arm-transport.ps1` | 652 checks | 652 checks |
| `s8-c4-evidence.test.ps1` | `s8-c4-evidence.ps1`, and its worked vectors (`dd009-s8-c4-evidence.md`) | 534 checks | 534 checks |
| `s8-capacity.test.ps1` | `s8-capacity.ps1`, the capacity-file core (section 8; not yet wired), and its product drift guards (`dd009-s8-capacity.md`) | 631 checks | 631 checks |
| `s8-disposable-writer-evidence.test.ps1` | `s8-disposable-writer-evidence.ps1` | 171 checks | 171 checks |
| `s8-evidence-store.test.ps1` | `s8-evidence-store.ps1`, the evidence container's readiness probe and the create-only evidence publisher and reader, against a fake Blob service | 384 checks | 384 checks |
| `s8-log-channel.test.ps1` | `s8-log-channel.ps1`: a driver step's output lines, the app witness rows and the Log Analytics preflight, against fake query and ARM APIs | 547 checks | 547 checks |
| `disposable-writer-template.test.ps1` | `templates.ps1`, disposable branch, through `deploy.ps1` | 171 refusals | not run (needs 7.2) |
| `test.ps1` | `templates.ps1` and `deploy.ps1`, legacy branch, with a recording mock | passes; prints no count | not run (needs 7.2) |
| `measure-gateway`, `measure`, `qualification-protocol`, `route-inventory-collection`, `runtime-capability-help`, `secret-materialization`, `secret-observation`, `secret-projection-collection`, `secret-projection` | their scripts | each passes; none prints a count | not run by CI |

- The longest suite is `qualify-disposable-writer.test.ps1`: locally about 4.5 minutes on pwsh and 7 on Windows PowerShell 5.1.
- **No suite depends on the directory it starts in** (F2b, HA-COORD 2026-12-02). Each takes the checkout from its own location (`$PSScriptRoot`), never from the caller's directory. CI starts every suite in the checkout, which hides such a dependence, so `qualify-disposable-writer.test.ps1` runs its body from a fresh foreign git repository, as both PowerShell's location and the process's current directory.
- **Evidence for F2**, under the same conditions:
  - green: `s8-scenarios.test.ps1` passes 559 checks on both shells. Two are new: section 1's resource and grant tables must equal the plan;
  - red first: the final suite, with its assertions made non-fatal, run against E4c `710f133f`. On both shells it evaluated 559 checks, and exactly those two failed, because sections 1-4 there were still the decision-19 snapshot;
  - mutants: 19, run one at a time in a scratch worktree, with each file restored byte for byte and re-hashed after its run. All are killed except the two comment-only controls, F00 and H00:
    - 12 edits to the two tables: a dropped resource row, two ranks, the tagged column, an `s8-pins` container, two names, a dropped and an extra grant, a missing AcrPull, a dropped grants row and a Reader grant shown as Contributor;
    - 5 edits to the plan in `qualify-disposable-writer.ps1`: two ranks swapped, two grants' roles changed, an `s8-pins` container added and the job dropped;
  - a fresh worktree of the F2 commit: every HA PowerShell suite passes on pwsh, and the four suites CI runs on 5.1 pass there too (19 runs).
- **Evidence for F2b** (HA-COORD 2026-12-02), under the same conditions:
  - cause: `qualify-disposable-writer.test.ps1` took its commit and its checkout from `git rev-parse` in the caller's directory. Started from another repository, its checkout cases built their paths there and passed the outside-checkout check. The phase-1 case then reached the build that the failed-build case before it still forced. CI starts in the checkout, so it passed;
  - fix: both come from `git -C $PSScriptRoot`, and the suite asserts they are the harness's own HEAD and checkout. The failed-build case clears its forced result, and the refusal cases after it assert that none is left. The body runs from a fresh foreign repository, so every CI run exercises this;
  - green: 2155 checks on both shells, three of them new, started both in the checkout and in another checkout of the repository;
  - red first: the final suite, with its assertions made non-fatal and its three old behaviours restored, as at F2 `8acf2d21` (both caller-directory calls and the inherited result). On both shells it evaluated 2048 checks: 319 failed and 32 threw, the first failure being that the suite's commit, the foreign repository's, is not its checkout's HEAD;
  - mutants: 5, each run on pwsh in its own scratch worktree. All are killed except the comment-only control Q00: the commit from the caller's directory, the checkout from the caller's directory, the inherited forced result, and a relative output root, which resolves in the foreign repository and refuses as missing instead of as inside the checkout;
  - two fresh worktrees of this commit: every HA PowerShell suite passes started in the checkout, and again started in another git repository (19 runs each).
- **Evidence for F2d** (F2 ruling 4, 2026-12-02), under the same conditions:
  - change: body admission refuses a memory-bindings file on w0 and w1, by flag or environment variable (decision 27(a)). It also pins every body's `command` to the server binary, because the role checks read only `args`: before, a flag or a shell in `command` passed them;
  - green: 2171 checks on both shells, 16 of them new;
  - red first: the final suite, with its assertions made non-fatal, run against F2c `e97b20a3`. On both shells it evaluated 2171 checks, and exactly the 16 new ones failed, with nothing thrown;
  - mutants: 10, each run on pwsh in its own scratch worktree. All are killed except the comment-only control M00: the flag check dropped, the environment check dropped, the check for w0 only and for w1 only, the command check dropped, an absent command admitted, only its first element checked, a one-string command admitted, and the command pinned for the writers only;
  - a fresh worktree of this commit: every HA PowerShell suite passes on pwsh, and the four suites CI runs on 5.1 pass there too (19 runs).
- **Evidence for F2f** (F2e rulings 1 and 2, 2026-12-03), under the same conditions:
  - change: the plan drops the absent reader's footprint (section 1, finding 11): rd's identity, app, four grants, body rule and secret set, the reader control container and the driver's Contributor on it. A `bodies.rd` refuses as retired. Section 1's grants mirror in `s8-scenarios.test.ps1` now reads every row of the table, not only the rows for the plan's identities, so a row for a dropped identity fails it;
  - green: `qualify-disposable-writer.test.ps1` passes 2030 checks and `s8-arm-transport.test.ps1` 255, on both shells, and `s8-scenarios.test.ps1` still passes 568;
  - the base: F2f sits on a merge of HA `1da1a8dc` (batch 29), which brings S7's authority-show ETag, so `s8-disposable-writer-evidence.test.ps1` has 5 more checks (173), and S2's C2 split, which section 8 now follows: C2a's probe and C2b's journal bounds;
  - the counts, compared call site by call site with an instrumented copy of each suite run against F2e `070f35c8`:
    - `qualify-disposable-writer.test.ps1` has 141 fewer. 143 come from loops over fewer entries: one check per ARM call (53), five per create (7 fewer creates), eight per grant (5 fewer grants), and 15 in per-resource checks over one fewer identity and container and five fewer grants;
    - two went with the reader's grants (its reads and its writes). Five are replaced one for one: the grant count, the driver's writes, the faulted create's two checks (rd's identity is now gw's) and rd's app-body refusal, now against a fabricated entry. Four are new: the secret-set pin, no resource and no grant for the reader, and its app ID refusing as not plan-owned;
    - `s8-arm-transport.test.ps1` has 8 fewer: one check per plan entry (35 to 27). Its slow-create case only moved from rd's app to gw's;
  - red first: the final suites, with their assertions made non-fatal, run against F2e `070f35c8`, the same way on both shells:
    - `qualify-disposable-writer.test.ps1` refuses the new manifest at once, because F2e still requires `bodies.rd`. On pwsh it evaluated 1316 checks: 471 failed and 146 threw. On Windows PowerShell 5.1 the counts were 1315, 470 and 147: one check that fails on pwsh throws there;
    - among the new checks, the grant count, the driver's writes, the secret-set pin, the retired reader body (refused there for another reason), the faulted create and the fabricated reader entry fail. Three pass there vacuously, with no plan to read: no resource and no grant for the reader, and its app ID refusing as not plan-owned. On a real plan they work: the exact checks before them (the plan's resource set and the grant count) fail first on each mutant below that brings the reader back, and with the assertions made non-fatal, so that every failure shows, the three fail too. The resource check fails under P02, P03 and P04, the grant check under P04 and P05, and the app ID's refusal under P02;
    - `s8-scenarios.test.ps1` (568) and `s8-arm-transport.test.ps1` (263) pass on F2e. The mirror's change only tightens it, and mutant D03 below is its red; the transport case only moved to another app;
  - mutants: 18, each run on pwsh. All are killed except the two controls, P00 (a comment) and D00 (prose):
    - 12 edits to the harness, run against `qualify-disposable-writer.test.ps1` in four scratch worktrees in parallel, one at a time in each, with each file restored byte for byte and re-hashed after its run: rd's identity, app or AcrPull grant back in the plan, the reader control container back with and without the driver's grant, `bodies.rd` required again, the retired check dropped, rd's secret set or its `reader.json` projection back, and each explicit rd refusal dropped (the app body, the secret values and the provisioning). Without its explicit refusal, each of those three still refuses rd, but with another message, so the pinned decision-32 message kills it;
    - 4 edits to section 1's tables, which the mirror catches: rd's identity row, the reader control container's row, rd's grants row and the driver's Contributor on the container, each kept;
    - the tightening's red: D03, rd's grants row kept, survives F2e's mirror, which read only the rows for the plan's identities;
  - a fresh worktree of this commit: every HA PowerShell suite passes on pwsh, and the four suites CI runs on 5.1 pass there too (19 runs).
- **Evidence for the safety hardening and its owner review** (S1-S5, coordinator rulings of 2026-12-03), under the same conditions:
  - `dd009-s8-safety.md` has the record: the pool's red, green and mutants (M1-M15), the owner's review of them, and the owner commit's red (11 checks failing on both shells), green and 34 mutants (all killed but the control);
  - this branch merges the safety commits with F2h, which touch different files: `qualify-disposable-writer.test.ps1` passes 2053 checks and `s8-arm-transport.test.ps1` 385 on both shells, and `s8-scenarios.test.ps1` still passes 583;
  - a fresh worktree of that commit (`4c0cb95e`): every HA PowerShell suite passes on pwsh, and the four suites CI runs on 5.1 pass there too (19 runs).
- **Evidence for F2g** (item 5 rulings, 2026-12-03), under the same conditions:
  - change: the per-command driver step jobs (section 8, "Driver step jobs"). `s8-driver-steps.ps1` holds the catalog, empty until the driver slice binds its command lines, the name and value grammars, the runner and the capacity check. The plan owns one job per catalog step, after the driver job. The ARM transport gains the job start, the execution reads and the usages read, and its one POST starts a job. Phase 2 checks the consumption-core quota before the ledger and any write (section 1, phase 2's step 4). The fake ARM now keeps an app's or job's `identity` in its readbacks, as ARM does, so a step job's readback is compared with its admitted identity too;
  - at its own base, HA `d38a57d3` (commit `4bb3fa2c`): green, `qualify-disposable-writer.test.ps1` passed 2236 checks and `s8-arm-transport.test.ps1` 328, on both shells, and `s8-scenarios.test.ps1` 568. The step cases run against test catalogs, because the production one is empty, which the suite also asserts;
  - red first there: the final suites, with their assertions made non-fatal, run against HA `d38a57d3`, the same on both shells:
    - `qualify-disposable-writer.test.ps1` evaluated 2208 checks: 138 failed and 15 threw, each on a missing step or capacity function, a command list that refuses a step's requests, or a plan without step jobs or a capacity check;
    - `s8-arm-transport.test.ps1` evaluated 319 checks: 60 failed and 13 threw, each on a job, execution or usages request that the base doesn't support, or on its refusal of every POST;
  - mutants there: 35, each run on pwsh. All are killed except the two comment-only controls, P00 and T00:
    - 24 edits to the runner, the plan, the ledger and the command scope, run against `qualify-disposable-writer.test.ps1` in four scratch worktrees in parallel, one at a time in each, with each file restored byte for byte and re-hashed after its run;
    - for the five the ruling names: a name that is too long admitted (P01); a foreign readback admitted, with the projection unchecked (P02) or the verdict swallowed (P03); a template drift after the start ignored (P04); the delete skipped (P05); and the capacity check skipped (P06), refusing equality (P07), without the step job's share (P08) and for any quota (P24);
    - the others: the Dispatched start not flushed (P09), five execution and job checks after the start and at the end dropped (P10, P11, P15, P16 and P17), the value grammar dropped (P12), the transport's start gate dropped (P13), another process's keygen material admitted (P14), the job's readback before the start unchecked (P18), the output read before the delete (P19), a start with a body admitted by the command scope (P20), a ledger record that clears a step's execution status admitted (P21), a wait that ignores the replica timeout (P22), and a step that runs any verb (P23);
    - 9 edits to the transport, run one at a time in a fifth scratch worktree against `s8-arm-transport.test.ps1`: any POST admitted, a job's ownership unchecked, a running or `Degraded` execution ending the wait, the deadline's bounds dropped, an execution name unchecked, usages for any environment, a start that sends a template, and an execution's identity unchecked;
  - two cases came from review, not from a mutant: an unknown create that resolves as ours but is provisioned `Failed` refuses before its start, and a `Degraded` execution doesn't end the wait;
  - the rebase onto the safety result, HA `82bc8c28` (batch 36, which holds ci-green `4c0cb95e` on the pool's `9d39abab`). The coordinator's ruling: a step job's create and delete use F1, F2 and F6 exactly as the main path does, with F4's reconciler. The red, green and mutants ran on the rebase onto `4c0cb95e` merged with batch 35 `8c422bb1`; batch 36 changed none of the harness files or the S8 documents:
    - change: a step job creates through `Invoke-VLiteS8Create` and deletes through `Remove-VLiteS8LedgeredResource`, the safety delete path that cleanup shares. A step's command list prints `If-None-Match` on its PUT, `If-Match` on its DELETE and the operation polls after each, as the main path's lists do (17 commands);
    - a gap closed: no check covered the planned headers of the step list or of the main path's PUT and DELETE. Both are pinned now;
    - red first: the final suites, with their assertions made non-fatal, the same on both shells. Against the base without F2g (`7dc495a4`), `qualify-disposable-writer.test.ps1` evaluated 2253 checks: 159 failed and 16 threw, and `s8-arm-transport.test.ps1` evaluated 449: 60 failed and 13 threw. Against the rebased code before its command list gained the headers and polls (pwsh), 3 failed: the list's shape and its two headers;
    - green on both shells: `qualify-disposable-writer.test.ps1` passes 2282 checks, `s8-arm-transport.test.ps1` 458 and `s8-scenarios.test.ps1` 584;
    - mutants: 48, each run on pwsh: the 35 above again and 13 new (S00-S12). All are killed except the three comment-only controls, P00, T00 and S00. The new ones drop the step list's PUT or DELETE header (S01, S02) or its create or delete polls (S03, S04), drop the main list's PUT or DELETE header (S05, S06), bypass the delete's reconciler (S07), drop its `If-Match` (S08), leave its acceptance unjournaled (S09), let a 409 or 412 not mark it foreign (S10), send the transport's create without `If-None-Match` (S11), and leave the incarnation unchecked before a delete (S12);
  - a fresh worktree of this commit: every HA PowerShell suite passes on pwsh, and the four suites CI runs on 5.1 pass there too (19 runs).
- **Evidence for the C4 collector's conformance** (decision 36 and its amendment 1, 2026-12-03), under the same conditions. [`dd009-s8-c4-evidence.md`](dd009-s8-c4-evidence.md), "Executed evidence", has the full record:
  - change: the collector conforms to the wire contract in that document. The ARM transport encodes its queries the same way on both shells and decodes every ARM body as strict UTF-8;
  - green: `s8-c4-evidence.test.ps1` passes 459 checks and `s8-arm-transport.test.ps1` 472, on both shells. With S5's item-0 sources absent, the C4 suite passes 448: its drift guard then checks the pinned `20952d5d` line instead;
  - red first, the same on both shells: against v0, the final C4 suite evaluated 91 checks, with 52 failing and 116 throwing; against the base transport, exactly its 2 new safety blocks fail;
  - mutants: 45 in the C4 suite's harness, all killed on both shells, with the control C00 surviving. In the repository runner, 9 more for the encoder and the decoder, each with the outcome predicted for its shell;
  - a fresh worktree of this commit: every HA PowerShell suite passes on pwsh, and the five suites CI runs on 5.1 pass there too (21 runs).
- **Evidence for the C4 ledger correction** (lane B round 2's finding, 2026-12-03), under the same conditions. [`dd009-s8-c4-evidence.md`](dd009-s8-c4-evidence.md), "Worked vectors" and "Executed evidence", has the full record:
  - change: the worked vectors' ledger artifact was a 16-byte placeholder under `ledger_records` 13. The fixture now retains its ledger records' exact JSONL, and the live ledger byte-extends the foundation's. The collector counts the ledger's lines, as packet B does, rather than its latest records, and refuses records that are not the bytes' latest lines (`ledger`);
  - green: `s8-c4-evidence.test.ps1` passes 475 checks on both shells, and 464 with S5's item-0 sources absent;
  - red first: against `a58df27f`, 17 of its 475 checks fail on both shells, and none throws;
  - mutants: 11 new (D21-D31), all killed on both shells, with C25 rechecked and the control C00 surviving;
  - a fresh worktree of this commit: every HA PowerShell suite passes on pwsh, and the five suites CI runs on 5.1 pass there too (21 runs).
- **Evidence for amendment 3's lines and stages** (item 0 amendment 3 and the P3 ruling, 2026-12-03), under the same conditions. [`dd009-s8-c4-evidence.md`](dd009-s8-c4-evidence.md), "Producer inputs (amendment 3)" and "Executed evidence", has the full record:
  - change: the collector reads `campaign-binding`'s four lines and `transfer-stage`'s stage line. Each object is checked against its pinned name, tenant, hash, length and canonical form. Both stages are built by republishing the objects' exact bytes create-only as evidence, so no `retention_revision` is ever a product ETag. A refused line or stage publishes nothing (`product-half`, `stage-line`, `stage`);
  - green: `s8-c4-evidence.test.ps1` passes 523 checks on both shells, and 512 with S5's item-0 sources absent. With amendment 3's `campaign_binding.rs` present, as on HA from batch 41, it passes 529: the drift guard then compares the four pinned lines with S5's goldens byte for byte;
  - red first: against `7a1fced6`, 48 of its 439 checks fail and 16 throw, the same on both shells;
  - mutants: 19 new (D32-D50) and 2 retargeted (D07, D15), all killed on both shells, with the control C00 surviving;
  - a fresh worktree of the pushed head, which also merges HA batch 41 and the w1 drop: every HA PowerShell suite passes on pwsh, and the five suites CI runs on 5.1 pass there too (21 runs).
- **Evidence for the w1 drop** (decision 35(h), coordinator ruling 2026-12-03), under the same conditions:
  - change: the plan drops the deferred second writer's footprint, the way F2f dropped the reader's (section 2): w1's identity and app, its AcrPull, its Contributors on `s8-data` and `s8-authority` and its Reader on `s8-control`, its body rule and its secret set, and S8-01's and S8-02's observations of it at 0 replicas. A `bodies.w1` refuses as deferred, and so do the app body, the provisioning, the secret values and the scenario table, each with a pinned decision-35(h) message. The five blocked rows' notes record w1 as deferred with them, and a platform fault targets w0 or gw. The C4 collector keeps its `c4_w1_present` refusal, and its worked vectors are unchanged byte for byte: its suite's fixture now takes the plan's grants as they are, with no w1 filter;
  - green, on both shells: `qualify-disposable-writer.test.ps1` passes 2152 checks, `s8-scenarios.test.ps1` 596, `s8-arm-transport.test.ps1` 466, `s8-c4-evidence.test.ps1` 459 and `s8-disposable-writer-evidence.test.ps1` 173;
  - the counts, compared call site by call site with an instrumented copy of each suite run against the base, `a58df27f`:
    - `qualify-disposable-writer.test.ps1` has 130 fewer. 133 come from loops over fewer entries: one check per ARM call (44), and 89 per-create, per-grant, per-app and per-secret checks over w1's identity, app, four grants and five secrets. Eight went with four w1 body cases that repeated w0's. Ten are replaced one for one: the grant count, the faulted create's two checks (its PUTs are now w0's and gw's), the app PUT count, the last ledger entries, the secret-set pin, and the four capacity checks, at 2.5 cores instead of 3. Eleven are new: the `bodies.w1` case (two checks), no resource and no grant for w1, its app ID refusing as not plan-owned, the fabricated w1 app entry, the secret values' refusal, the w1 secret-set check and the reader's, now on its own, and the two provisioning refusals;
    - `s8-scenarios.test.ps1` has 12 more: the five blocked rows' deferred records, four decision-35(h) assertions (no row uses or faults w1, S8-01's and S8-02's apps, the fault targets, and no other row naming w1), w1 as a refused fault target and as a refused scope, and five mutation cases, less the four fault-action checks on w1;
    - `s8-arm-transport.test.ps1` has 6 fewer: one check per plan entry (27 to 21). Its w1 cases only moved: to gw's app, the slow create to the job, and the settling readback to w0's app;
  - red first: the final suites, with their assertions made non-fatal, run against the base `a58df27f`:
    - `qualify-disposable-writer.test.ps1` refuses the new manifest at once, because the base still requires `bodies.w1`. On pwsh it evaluated 1417 checks: 527 failed and 217 threw. On Windows PowerShell 5.1 the counts were 1416, 526 and 218: one check that fails on pwsh throws there;
    - `s8-scenarios.test.ps1` evaluated 596 checks on both shells, and 39 failed, with nothing thrown: the pinned table, the five deferred records, the four new assertions, six fault-target refusals and 17 scope refusals with the base's message or none (w1's), the table's own scope refusal, and the five new mutation cases;
    - `s8-c4-evidence.test.ps1` evaluated 459 checks on both shells, and 50 failed, with nothing thrown. The base plan's four w1 grants enter the fixture with no principal, so the baseline is Pending, not a candidate, the cases built on it fail with it, and three worked vectors differ (foundation, live and objects);
    - `s8-arm-transport.test.ps1` (472) and `s8-disposable-writer-evidence.test.ps1` (173) pass there on both shells: their cases only moved to other apps or names;
  - mutants: 31, each run on pwsh in five scratch worktrees in parallel, one at a time in each, with each file restored byte for byte and re-hashed after its run. All are killed except the three controls, P00 and S00 (comments) and D00 (prose):
    - 13 edits to the harness, against `qualify-disposable-writer.test.ps1`: w1's identity or app back (W01, W02), each of its four grants back (W03-W06), `bodies.w1` required again (W07), each pinned refusal dropped (the body W08, the app body W09, the provisioning W10 and the secret values W11), its secret set back (W12), and the app order with w1 (W13). Without its refusal, each of those four still refuses w1, but with another message, so the pinned message kills it;
    - 7 edits to `s8-scenarios.ps1`, against its suite: S8-01 or S8-02 using w1 again, which the refusal stops (S01, S02) and, with the refusal dropped too, the pinned table catches (S04, S05); the refusal dropped (S03); w1 a fault target again (S06); and S8-05's deferred record dropped (S07);
    - 4 edits to the tables, which the mirrors catch: w1's identity row (D01) and app row (D02) in section 1's resources, its grants row (D03), and w1 among S8-01's apps in section 6 (D04);
    - the four grant edits again (C03-C06), against `s8-c4-evidence.test.ps1`: each makes the baseline refuse, with the collector's `c4_w1_present` among the findings;
  - a fresh worktree of this commit: every HA PowerShell suite passes on pwsh, and the five suites CI runs on 5.1 pass there too (21 runs).
- **Evidence for the capacity core's owner review** (2026-12-03), under the same conditions. [`dd009-s8-capacity.md`](dd009-s8-capacity.md), "Owner review", has the full record:
  - change: the core (pool `f369bda3`, `b7149183`, replayed as `85e5462c`) derives the journal term's k from its pinned constants instead of writing 16 (section 8). It refuses every test profile the product's own sources use, on every path: the module reads them from its checkout, so a lane's new test profile refuses with no edit to the harness (the fixed list of `714440b0` failed on the HA batch 43 merge, on lane S's `s-fixture.1`). A scenario row that uses the deferred w1 refuses (decision 35(h)). CI runs the suite on Windows PowerShell 5.1 too;
  - green: `s8-capacity.test.ps1` passes 631 checks on both shells, and also on HA batch 45's tree, whose three new test profiles the module refuses unchanged;
  - red first, the same on both shells: the review's first suite fails 24 of its 647 checks against `85e5462c`, and the final suite 5 of its 631 against the fixed list;
  - mutants: 20 (KR00-KR19), each run on both shells. All are killed except the comment-only control KR00: k fixed at 15 or 16, either bound ignored, k = 0 or a zero line admitted, a case-sensitive or prefix comparison, the refusal skipped under `AllowFixture`, w1 rows budgeted or skipped, and the read narrowed (one tree, no recursion, one literal form, any file type), failing open, caching across checkouts, losing `measured-profile` or skipping its missing-tree refusal. Two product test edits (KA01, KA02) leave the suite green, as designed;
  - a fresh worktree of this commit: every HA PowerShell suite passes on pwsh, and the eight suites CI runs on 5.1 pass there too (27 runs).
- **Evidence for the evidence store** (decision 35(h); decision 36 items 6 and amendment 2), under the same conditions:
  - change: `s8-evidence-store.ps1`, new and not yet wired, is the C4 retention's create-only publisher, `New-VLiteS8EvidencePublisher`, and its reader, `Read-VLiteS8EvidenceObject` ([`dd009-s8-c4-evidence.md`](dd009-s8-c4-evidence.md), Retention). Its live sender sends only GET and PUT, only to `https://<account>.blob.core.windows.net/`, with the run actor's Entra token for Azure Storage on the S8 subscription: no Shared Key, SAS or account key. It pins `x-ms-version` 2023-11-03;
  - green: `s8-evidence-store.test.ps1` passes 325 checks on both shells, against a fake Blob service and fake token and HTTP seams;
  - mutants: 50 (E01-E50), all killed on both shells, with the control E00 surviving; the owner re-ran six of them on both shells (E00, E01, E03, E05, E15, E28) with the same outcome;
  - not exercised: the live HttpClient and Azure CLI paths. The service's status codes follow its documentation and were not observed live;
- **Evidence for the Log Analytics output channel** (decision 36 amendment 1 item 7; the coordinator's ruling 1, 2026-12-03, and its table ruling 1, 2026-12-04), under the same conditions:
  - change: `s8-log-channel.ps1`, not yet wired.
    - `Read-VLiteS8StepOutput` reads the resource-specific `ContainerAppConsoleLogs` table with the query API's GET form only. Its first filter is `_ResourceId =~ '<qual environment ARM ID>'`, followed by:
      - an exact `JobName`;
      - `ContainerGroupName startswith_cs '<execution>-'`;
      - a `Log startswith_cs '<marker> '` for each marker.
    - It polls at most 60 times, 15 seconds apart. It refuses a duplicated, malformed or foreign row, and returns `Pending`, with no partial lines, when the bound is spent.
    - It retains create-only the query text, the deciding response, and each marker's measured `ingestion_time() - TimeGenerated` delay in seconds with their maximum.
    - `ConvertFrom-VLiteS8WitnessConsoleRows` reads the same environment and table through the app columns. It checks the app, its revision and the full replica name exactly, and hands each line to the evidence module's own event and run-identity checks;
  - preflight: `Test-VLiteS8LogPreflight` takes an injected GET-only ARM reader.
    - It requires:
      - the destination `azure-monitor`, with a null `logAnalyticsConfiguration`;
      - exactly one diagnostic setting, which targets the original workspace (its ARM ID compared case-insensitively) with `ContainerAppConsoleLogs` enabled.
    - It then runs `Test-VLiteS8LogQueryAccess`: `ContainerAppConsoleLogs | take 0`, at most three GETs after a transient failure, and the five required columns by exact name and type.
    - Each ARM read returns its exact request, HTTP status, the response bytes' SHA-256 and its deciding fields. The schema query retains its text and its deciding response.
    - Every failure is the pinned refusal `s8_log_refused: the run actor cannot query the environment's Log Analytics workspace; phase 2 does not start (no grant is ever created for it)`. The preflight creates no resource and no grant;
  - probe facts, observed by the coordinator on 2026-12-04:
    - The qual environment's one diagnostic setting targets the original workspace `workspace-vlitehatest202611267IQS`.
    - The one-off job `vliteha-logprobe-98745657`, since deleted, produced exactly two rows in the resource-specific table: `JobName` was the job, `ContainerGroupName` was `<execution>-<pod>`, `_ResourceId` was the environment's ARM ID in lowercase, and `Log` held the exact echoed line, with no prefix. Its app and revision fields were empty, and its stream was stdout.
    - The rows were visible 296 seconds after the start (TimeGenerated 08:52:48Z, ingestion 08:56:38Z). The legacy `_CL` query returned none;
  - assumptions still pinned, each a named constant or rule in the module, which the first rehearsal must confirm:
    - an execution suffix of 1-16 characters of `[a-z0-9]`;
    - app replicas named `<app>--<revision suffix>-<hash>-<pod>`;
    - a GET URL of up to 2048 characters;
    - `take 0` listing the table's columns;
    - ingestion within the 60 polls;
    - a line of up to 16384 printable ASCII characters arriving whole;
    - clock skew of at most 300 seconds. A negative measured delay within that skew is retained as it is, and a more negative one refuses;
  - the body read, fixed by coordinator ruling 5 (2026-12-04; evidence below): the log sender, like `New-VLiteS8ArmSender` and the store's sender, reads its response body through `Read-VLiteS8BoundedBody`, within a deadline as well as its byte cap, because HttpClient's timeout ends once the headers arrive. A body past its deadline is no response: the read polls on within its 60 GETs and ends `Pending` there, measuring no delay, and the query access retries it as a transient failure within its three GETs. The preflight's two ARM reads are single GETs, so one past its deadline refuses with the pinned refusal before phase 2.
- **Evidence for H1** (decisions 35(h), 35(c)5 and 36 item 6, coordinator rulings 2026-12-03), under the same conditions:
  - change: the plan adds the evidence container `s8-evidence`, its fourth, with drv's Storage Blob Data Reader and the run actor's Storage Blob Data Contributor on it: 12 resources and 12 grants, and the ten earlier grants keep their exact IDs (section 1). `s8-inputs` version 6 names the run actor in `runActor`, exactly its object ID and its type. The run actor's grant derives its ID from that object ID and binds it with that type, and `-Mode Plan` prints both. At Run, phase 2 refuses before the quota read and any write unless the ARM token's `oid` is `runActor.objectId` exactly. Postflight's principal-wide scan leaves out the run actor alone. The account's creating PUT also turns off local users, SFTP and the hierarchical namespace. Nothing is granted on the original Log Analytics workspace. The C4 worked vectors are unchanged byte for byte: the suite's fixture drops the plan's two evidence grants for its own three, and a new check evaluates the baseline with the plan's real grants;
  - green, on both shells: `qualify-disposable-writer.test.ps1` passes 2321 checks, `s8-scenarios.test.ps1` 597, `s8-arm-transport.test.ps1` 469, `s8-c4-evidence.test.ps1` 534 and `s8-disposable-writer-evidence.test.ps1` 173;
  - the counts, against the base `ebde7d0c`:
    - `qualify-disposable-writer.test.ps1` has 169 more, compared call site by call site with an instrumented copy of each version. 58 come from loops over more entries: one check per ARM call (22), and the per-create (15), per-grant (18) and per-container (3) checks over the evidence container and its two grants. 73 come from case tables: 12 new manifest cases, version 5 and 11 for `runActor`, with two checks each; four refused run actors (another principal, the object ID in uppercase, none and two), with five checks each: the pinned refusal, one probe call after keygen, no `Dispatched` record and no PUT, no write and no quota read, and no ledger or keygen files; the probe not asked in each of the five start-check refusals; 20 decoder refusals; and four refusals of the live probe. 38 are new single checks: ten on the plan (its 12 resources, the container's shape, rank and body, its `runActor`, the matrix in order, the two evidence grants exactly, none for w0 or gw, none for the run actor elsewhere, and two `runActor` refusals when the plan or its grants are derived directly), seven on cleanup and postflight over the container and its grants, six on postflight's exclusion (the run actor's inherited assignment passes and is not scanned, each run identity's principal still is, and a surviving w0 assignment refuses by its ID), three on the run grant's body and its guard, three on its create without a run identity, one that the offline modes never call the probe, two that the right actor passes on to the quota read, and six on the decoder and the live probe. Three are replaced one for one: the grant count, the storage pin, and the capacity refusal, now with the probe;
    - `s8-scenarios.test.ps1` has 1 more: every planned grant's assignee has a row in section 1's grants table;
    - `s8-arm-transport.test.ps1` has 3 more: one check per plan entry (21 to 24);
    - `s8-c4-evidence.test.ps1` has 5 more: the real-grants check;
  - red first: the final suites, with their assertions made non-fatal, run against the base:
    - `qualify-disposable-writer.test.ps1` refuses the new manifest at once, because the base knows no `runActor`. On pwsh it evaluated 2174 checks: 365 failed and 17 threw. On Windows PowerShell 5.1 the counts were 2174, 366 and 17: the base reports only the first unknown field, and 5.1's fixed hashtable order puts `runActor` before the unknown-field case's own;
    - `s8-scenarios.test.ps1` evaluated 597 checks on both shells, and 1 failed, with nothing thrown: the grants mirror, which has no run actor's row to read;
    - `s8-c4-evidence.test.ps1` evaluated 162 checks on both shells: 51 failed and 137 threw, because the base plan has no evidence container for the fixture to name;
    - `s8-arm-transport.test.ps1` passes there on both shells, with 466 checks: its fixture only carries the new `runActor`. `s8-disposable-writer-evidence.test.ps1` is unchanged;
  - mutants: 45, each run on pwsh in scratch worktrees in parallel, one at a time in each, with each file restored byte for byte and re-hashed after its run. All are killed except the three controls, H00 and C00 (comments) and D00 (prose):
    - 32 edits to the harness, against `qualify-disposable-writer.test.ps1`. The plan: drv's evidence Reader dropped (H01), a w0 evidence Reader added (H02), drv's evidence Reader given to w0 (H31), the run actor's Contributor made a Reader (H32), the container and its two grants dropped (H16), the run grant keeping an `assigneeId` (H17), and the plan without `runActor` (H24). The inputs: version 5 accepted (H15), an uppercase object ID (H18), a `Group` (H19), an extra field (H20), and the early `runActor` check dropped, so a malformed one refuses only after the image (H25). The run grant: its body typed `ServicePrincipal` (H03), its create binding an identity's principal (H04), the same without the body's guard (H05), the guard dropped (H06), and its planned PUT with `principalFrom` (H23) or typed `ServicePrincipal` (H30). The actor check: skipped (H07), case-insensitive (H08), before the start check (H09), after the quota read (H10), or taking two answers (H29). The decoder and the probe: another token command (H21), the header read for the payload (H22), the claim's name case-insensitive (H26), a payload that is not an object (H27), and az's exit code ignored (H28). Postflight scanning the run actor (H11), and each storage flag dropped (H12-H14);
    - 6 edits against `s8-scenarios.test.ps1`, which its mirror catches: the run actor's grants row dropped (D01) or made a Reader (D04), drv's evidence cell emptied (D02), a w0 evidence Reader in the table (D05), the evidence container's resources row dropped (D03), and drv's evidence Reader dropped from the harness (D06);
    - 4 edits against `s8-c4-evidence.test.ps1`: the fixture's evidence-grant filter dropped (C01), which changes three worked vectors (foundation, live and objects) and packet B's ledger rule; the old container append back (C02); and drv's evidence Reader dropped or a w0 evidence Reader added in the harness (C03, C04), which the real-grants check catches;
    - on Windows PowerShell 5.1, the six scenarios edits, the four C4 edits and seven decoder, probe and actor-check edits (H08, H21, H22 and H26-H29) are killed too, and the three controls survive;
  - a fresh worktree of this commit: every HA PowerShell suite passes on pwsh, and the five suites CI runs on 5.1 pass there too (21 runs).
- **Evidence for the seed and binding driver steps** (decision 35(h) ruling 3, coordinator ruling 2026-12-04), under the same conditions:
  - change: the production catalog binds the two drv steps the product has today (section 8, "Driver step jobs").
    - The seed step runs `authority seed-publish` of the ABSENT seed, approved for no readers, on drv's own archive target and policy. It stages in `/data` and pins 8 dimensions.
    - The binding step runs S5's read-only `tenant-deployment campaign-binding` over the control object, with the image's `/admin`.
    - Their values are the run identity's `installationId`, `scopeId` and `tenantId`, the seed ID derived from the run ID, and the control object. Each follows the product's own check.
    - The plan owns their two jobs: 14 resources (section 1).
    - Only seed-publish may pass `--dimensions`, and only 8. An argument that names a path must be one of drv's projected files, `/data` or `/admin`.
    - drv projects `archive-policy-g1`, w0's exact bytes, and the policy is schema-checked: only `backup_policy.rs`'s fields, on `documents.archive-target`'s own target, enabled and archiving (section 1, Documents). The control object follows `control_state::valid_object_name` without a slash.
    - `identity.lineage` is retired: seed-publish generates the lineage. No module the run executes before the seed step names one outside its comments.
    - Each transfer's steps wait for item 8;
  - green, on both shells: `qualify-disposable-writer.test.ps1` passes 2505 checks and `s8-arm-transport.test.ps1` 471. The other six S8 suites keep their counts: `s8-scenarios.test.ps1` 597, `s8-c4-evidence.test.ps1` 534, `s8-capacity.test.ps1` 631, `s8-disposable-writer-evidence.test.ps1` 178, `s8-evidence-store.test.ps1` 325 and `s8-log-channel.test.ps1` 349;
  - the counts, compared call site by call site with an instrumented copy of each version, against the base `625e57d7`. There the two suites counted 2340 and 469. Before this commit, this section's table still showed H1's 2321 and 173, which missed `6ee9548d`'s identity checks (19 and 5);
    - `qualify-disposable-writer.test.ps1` has 165 more:
      - 61 come from case tables. 30 new manifest cases have two checks each: 23 policy-schema refusals, 6 control-object refusals, and the two retired-lineage refusals that replace the old lineage grammar's one. The new valid policy variant adds one;
      - 12 come from loops over more entries: one check per ARM call (10, the two step jobs), and drv's third secret in the per-secret and ledger-file checks;
      - 50 check the catalog: the catalog exactly; the binding job's name and the seed's dimensions; the seed ID's goldens and six refused run IDs; the seed step's admission; 12 refused values and 13 refused objects; 14 refused catalog entries (six on `--dimensions`, eight on paths); and the directories;
      - 29 are drift guards:
        - seed-publish's flags, required flags and checks;
        - its empty manifest and `MAX_DIMENSIONS`;
        - campaign-binding's flags and its required arm;
        - each step's flags against the product's (2), and one value per flag (14);
        - `valid_object_name`;
        - the Dockerfile's `/data` and `/admin`;
        - the four policy structs and the policy's admission;
      - 12 guard the lineage: one per pre-seed module (11), plus the evidence module's readers;
      - 2 check drv's secrets: the closed sets, and its policy's bytes;
      - 3 are replaced one for one:
        - drv's values;
        - the resource count (12 to 14);
        - the capacity check, now 2.5 cores and one step job with the catalog, and 2 and none without;
      - 1 is dropped: the empty production catalog's;
    - `s8-arm-transport.test.ps1` has 2 more, from its unchanged suite: one check per plan entry (24 to 26);
  - red first: the final suite, with its assertions made non-fatal, run against the base on pwsh:
    - as committed, it evaluated 2373 checks: 345 failed and 20 threw. The base still requires `identity.lineage`, so most cases refuse for that before their own reason;
    - with the fixture's lineage restored, it evaluated 2459 checks: 104 failed and 9 threw. The failures, each on its own new behavior:
      - the policy schema (46, two per case);
      - the retired lineage (3), and its token guard (1);
      - the control object (10). The base already refused the 129-character name;
      - the plan's 14 resources (2);
      - the secret sets, drv's values, its policy's bytes and the injection evidence (4);
      - the catalog (2) and the seed ID (6);
      - the object grammar (13);
      - the drift guards on the seed's empty manifest and the directories (2);
      - the capacity check (1);
      - the dimension and path refusals (6 and 8).

      The nine throws are the base's missing seed-ID function and catalog steps, which also skip the 12 seed-value cases;
  - mutants: 47, each run on both shells against `qualify-disposable-writer.test.ps1`, one at a time in each scratch worktree, with each file restored byte for byte after its run. On pwsh the owner ran eight, and three scratch worktrees in parallel the other 39; on Windows PowerShell 5.1 a pool worker ran all 47 in three (pool plan `f2348b64`). All are killed on both shells except the comment-only control H00. H16 is killed as the catalog loads, before any check runs, by the path rule's refusal of `/run/vlite/archive-policy.json`; the owner re-ran it on 5.1 with the same refusal:
    - 16 edits to `s8-driver-steps.ps1`: `--dimensions` unchecked (H01), admitted for another verb (H02) or with another count (H03); the path rule dropped (H04), widened to any name under `/run/vlite` (H05), or given w0's files (H06); the seed ID's domain tag (H07), its second 32 characters (H08) or an unchecked run ID (H09); each value grammar (H12-H15); a step job's cores counted without a catalog (H31); the seed step without `--tenant-id` and `--approve-no-readers` (H32); and the binding step's admin directory moved to `/data` (H33);
    - 15 edits to `s8-secrets.ps1`: the control object in uppercase (H10), one of the protocols' own objects (H11), or checked at run time with a wider grammar (H28); drv without `archive-policy-g1` (H16), with a fourth secret (H17), or with other policy bytes than w0's (H18); and the policy schema: an unknown field (H19), the archive or disposable-writer block unchecked (H20, H21), the target's keys unchecked (H22), its values unchecked (H23) or compared case-insensitively (H24), `enabled` or `archive.enabled` unchecked (H25, H26), and the policy unchecked (H27);
    - 2 edits to the harness: the retired lineage refused for another reason (H29), and a pre-seed read of `identity.lineage`, which the token guard catches (H30);
    - 13 edits to the product's source and the Dockerfile, which the drift guards catch: seed-publish's allowed flags (R01) and required `--staging-dir` (R02), `ABSENT_V1` (R03), campaign-binding's allowed flags (R04) and required `--admin-dir` (R05), `MAX_DIMENSIONS` (R06), the seed's empty manifest (R07), `valid_object_name`'s protocol objects (R08), the Dockerfile's `/admin` (R09), a policy field (R10), the archive target's no-secret statement (R11), and the policy's target prefix and enabled checks (R12, R13);
  - a fresh worktree of the pushed head, which carries this commit: every HA PowerShell suite passes on pwsh, and the eight suites CI runs on 5.1 pass there too (27 runs).
- **Evidence for the Log Analytics table** (coordinator ruling 1, 2026-12-04), under the same conditions:
  - change:
    - One pinned definition names `ContainerAppConsoleLogs`, its five required columns with their types, and its app-witness columns.
    - Both query builders put the qual environment's case-insensitive `_ResourceId` filter first.
    - The preflight reads the environment and its one diagnostic setting before the schema query.
    - The app reader checks the app, its revision and the full replica name.
    - A source drift guard covers the output channel and the witness reader, comments included: no legacy table or suffixed column appears in either.
    - The evidence module's old reader, `ConvertFrom-VLiteS8WitnessRows`, read `ContainerAppConsoleLogs_CL`. It is retired with its seven checks, and `ConvertFrom-VLiteS8WitnessConsoleRows` replaces it.
    - The workspace's customer ID stays the run's input; the repository names only the workspace;
  - green, on both shells:
    - `s8-log-channel.test.ps1` passes 494 checks, against resource-specific query and injected ARM fakes. That is 145 more: the table, the environment filter, the preflight's ARM reads, the delays and the witness reader;
    - `s8-disposable-writer-evidence.test.ps1` passes 171, with the old reader's seven checks gone;
    - the other S8 suites keep their counts. The C4 suite's worked vectors are unchanged byte for byte;
  - red first, the same on both shells: the channel suite passed 349 checks before the change. With only the new resource-specific fake added, the unchanged channel failed with `resource-specific fake: expected Found in 1, got Pending in 60`;
  - mutants: 58 behavioral changes (L01-L34, P01-P13 and T01-T11), from the suite's own `-Mutants` mode, each in a temporary copy outside the checkout. All are killed on both shells, and the comment-only control L00 survives. The pool ran them, and the owner re-ran all 58 and the control on both shells at this commit's tree, with the same outcome. Among them:
    - the environment filter dropped (T01), or compared case-sensitively (T02);
    - the legacy table restored (T03), or a suffixed column (T04);
    - the destination check dropped (T05);
    - two diagnostic settings admitted (T06);
    - the workspace IDs compared case-sensitively (T07);
    - the category check dropped (T08);
    - the measured delays lost (T09);
    - the witness revision check dropped (T10);
    - the source drift guard skipped (T11);
  - not exercised: live Azure, the network and token acquisition. The ARM reader's binding to the transport, and the preflight's wiring before phase 2's first write, are the h-wiring slice's;
  - a fresh worktree of the pushed head, which carries this commit: every HA PowerShell suite passes on pwsh, and the eight suites CI runs on 5.1 pass there too (27 runs).
- **Evidence for the job-create retry** (coordinator ruling 2, 2026-12-04), under the same conditions. [`dd009-s8-safety.md`](dd009-s8-safety.md), "Job-create retry", has the full record:
  - change: this replays pool plan `b1a86d98` (`a7c01d8e`).
    - A job create's known terminal `Failed` permits at most two same-name re-creates (section 1, "Job-create retry"), for drv and every step job. Container apps keep their no-retry behavior.
    - Each attempt retains the operation's terminal body and the failed GET body, with their SHA-256. It deletes conditionally and confirms the exact 404 before the next attempt.
    - No resumed process replays a create, a delete or a re-create.
    - A start needs the latest attempt to be confirmed, provisioned `Succeeded` and matched by its readback;
  - green at the pool's base, whose harness is `625e57d7`'s, on both shells: `qualify-disposable-writer.test.ps1` went from 2340 checks to 2498, and `s8-arm-transport.test.ps1` from 469 to 484. Every other suite kept its count. The pool's note that section 4's table showed 173 for the evidence suite, which then had 178, is fixed above;
  - merged here, after the seed and binding steps and the log table: `qualify-disposable-writer.test.ps1` passes 2665 checks on both shells: the steps' 165, the retry's 158, and 2 more where they meet: the retry's check that no secret value is retained runs once per drv secret in each of its two runs, and the steps add drv's third secret, `archive-policy-g1`. `s8-arm-transport.test.ps1` passes 486: the steps' 2 and the retry's 15;
  - red first, on both shells, before any module changed: the new drv retry case fails with `Job retry: wrong attempt count`, because the base creates the job only once;
  - mutants: 12, each killed on both shells, and the comment-only control survives. `dd009-s8-safety.md` lists each with its killing check;
  - a fresh worktree of the pushed head, which carries this commit: every HA PowerShell suite passes on pwsh, and the eight suites CI runs on 5.1 pass there too (27 runs).
- **Evidence for the bounded body read** (coordinator ruling 5, 2026-12-04), under the same conditions:
  - change: one helper in `s8-arm-transport.ps1`, `Read-VLiteS8BoundedBody`, is the body read of every live sender: the ARM transport's, the evidence store's and the log channel's.
    - HttpClient's timeout ends once the headers arrive (`ResponseHeadersRead`), so a server that sent its headers and then stalled could hold a read for good. The helper waits on each read's task for what is left of a deadline (`Task.Wait`, the same on both shells), and keeps each sender's byte cap: a declared length over it refuses before any read, and so does the first read past it.
    - At the deadline it disposes the response, which ends the stream, and throws the pinned `response body not read before its deadline`, which carries no body byte.
    - Each sender's deadline is a named constant equal to its default timeout, 60 seconds (`VLiteS8ArmBodySeconds`, `VLiteS8EvidenceBodySeconds` and `VLiteS8LogBodySeconds`): a body gets as long after its headers as the headers had, so an exchange ends within twice the timeout. The ARM and log senders take a handler seam, and the store keeps its exchange seam, each defaulting to the live client.
    - An ARM write past its deadline is Unknown and never replayed, as a lost response is, with no change to that path: a create is recorded `Unknown` without foreign proof and only its exact readback resolves it, a delete leaves its cleanup `Unknown`, and a job start reads nothing after it. In each of the transport's five polls (a settling readback, a wait for a state, an operation, a start's execution list and an execution's wait), a GET past its deadline is one poll with no answer, within the poll's own bound. Any other read past its deadline fails, and any other failure still ends a poll at once.
    - Where the job-create retry meets it, a poll with no answer decides nothing: the operation poll retains no terminal body for it, and the job's `Present state` readback reads again. A delete's wait never takes it for `Absent`, and the exact check before a re-create is a single GET, so past its deadline it fails and leaves the cleanup `Unknown`.
    - The store refuses `deadline`, an unknown outcome to the publisher, as an unreadable body is: a PUT is resolved by its readback within three PUTs, and a GET is unknown as before.
    - The log read counts a late GET as one with no response: it polls on within its 60 GETs and ends `Pending` there, its `response` null when no response came at all. A late GET measures no delay, and the delays measured before it stay. The preflight's two ARM reads are single GETs, so one past its deadline refuses with the pinned refusal before phase 2, and its query access retries a late body as a transient failure within its three GETs;
  - green, on both shells: `s8-arm-transport.test.ps1` passes 571 checks, `s8-evidence-store.test.ps1` 339 and `s8-log-channel.test.ps1` 517. On pwsh, `qualify-disposable-writer.test.ps1` keeps its 2665 and `s8-disposable-writer-evidence.test.ps1` its 171. The new cases run against `s8-body-fake.test-helper.ps1`: C# fakes compiled by `Add-Type` on both shells, whose response hands over its headers and then stalls its body, or the stream's opening, until it is disposed. A stall ends at a 4-second outer bound, so a read that ignores its deadline fails its case in seconds instead of hanging the suite, and a fake sender stops before any request unless the sender took its handler seam. The cases' deadlines are 250 milliseconds, and a body that must arrive whole is read with a long one, so no machine load fails it. The C4 worked vectors are unchanged byte for byte;
  - the counts, against `929d6fea`:
    - `s8-arm-transport.test.ps1` has 85 more, in 11 new safety blocks. 61 are in 8: the helper's deadline, disposal and caps, the live sender through its handler, the writes, the five polls, a poll's bound, and the reads outside a poll. 24 are in 3 where the job-create retry meets it: a job create's operation poll (14), its `Present state` readback (5), and a delete's wait and exact check (5);
    - `s8-evidence-store.test.ps1` has 14 more, in its 3 new cases;
    - `s8-log-channel.test.ps1` has 23 more, in 7 new cases: 18 in 5 for the sender, the read and the query access, and 5 in 2 where the log table meets it, the measured delays (2) and the whole preflight (3);
  - red first, the same on both shells:
    - the final suites and fake, run against the base `a51310e7`'s three modules. `s8-arm-transport.test.ps1` fails exactly 9 safety blocks: its 8 new ones and the C4 pin on the sender's decode. `s8-evidence-store.test.ps1` fails 2 of its 3 new cases: a stalled body refuses `receive` only when the fake's outer bound ends it, after 4 seconds, and a stalled PUT's body is never disposed. `s8-log-channel.test.ps1` fails all 5 of its new cases. The ARM write, poll and read blocks fail there first because the pinned error does not exist yet: the base's write path already took the bounded-ambiguity path, and the poll mutants below (BD09, BD10 and BD13-BD15) show each poll's own red;
    - rebased, against `929d6fea`'s transport, `s8-arm-transport.test.ps1` fails exactly 12 safety blocks: the C4 pin and all 11 new ones. The three job-path blocks fail there first for the same reason, and BD16-BD18 below show their own red. Against `929d6fea`'s log module, `s8-log-channel.test.ps1` fails 6 of its 7 new cases. Four stop at the fake sender's seam guard, before any request. The read's two fail on the deadline error, which the base's read does not catch. The whole preflight's case passes there, because the base already refused any failed ARM read and retried its query access after any failure that was not its own refusal. P15 below shows its red;
  - a test-isolation incident, recorded for the coordinator: the first red run's live ARM and log senders, which had no handler seam, sent a few GETs with the fixture tokens `fixture-arm-token` and `fixture-log-token` to management.azure.com and api.loganalytics.io. Every one got 401, and nothing was written. The suites now refuse before any request unless the sender took its seam, and the red reruns, against `a51310e7`'s and then `929d6fea`'s modules, sent nothing;
  - mutants: 26 new and 3 retargeted, all killed on both shells, and the comment-only controls survive. On this tree, the external runner's 18 and its control BD00, and the log channel's whole table of 64 and its control L00, ran on both shells, each in a scratch copy. The store's files are as in `43921b0f`, where its whole table of 52 and its control E00 ran on both shells:
    - 18 edits against `s8-arm-transport.test.ps1`, in the external runner (BD01-BD18):
      - the helper's wait without its deadline, a plain blocking read (BD01);
      - the response left undisposed at the deadline (BD02);
      - the ARM sender's old unbounded loop back (BD03);
      - the deadline read as an empty body (BD04);
      - a write's deadline turned into a definite failure, an HTTP 409 (BD05);
      - the streamed or the declared cap dropped (BD06, BD07);
      - the deadline restarted at each read (BD08);
      - the no-answer case dropped from each poll: the wait for a state (BD09), the operation (BD10), the settling readback (BD13), the start's execution list (BD14) and the execution's wait (BD15);
      - every failure taken for no answer (BD11), which the existing refusal of a foreign job's execution catches;
      - an operation poll ended by a GET with no answer (BD12);
      - a job create's poll with no answer kept as its terminal `Failed`, with an empty body (BD16);
      - a delete's wait taking a GET with no answer for `Absent` (BD17);
      - the harness's exact check after a delete taking the delete's receipt when its own GET had no answer (BD18);
    - 2 new edits in the store's table: its old unbounded loop back, which only the stalled cases catch (E51), and the deadline read as an empty body (E52). E26, E32 and E33 now drop the shared read's streamed and declared caps and the store's length check, which its existing cases catch;
    - 6 new edits in the log channel's table, which now runs L01-L38, P01-P15 and T01-T11:
      - the sender's old unbounded loop back (L35);
      - a body past its deadline ending the read (L36) or failing it (L37);
      - an empty response retained when none came (L38);
      - the sender refusing at its deadline, which the query access would not retry (P14);
      - the whole preflight skipping an ARM read past its deadline instead of refusing (P15);
  - residual: the wall clock when every body stalls. A poll counts its GETs and its waits, not the time a GET takes, so each stalled body adds its 60 seconds to the poll's schedule:
    - the log read's 60 GETs take up to 60 × (15 s + 60 s) = 75 minutes, against about 15 minutes of waits;
    - an ARM poll at the transport's defaults (a 10-second interval and an 1800-second deadline) makes up to 181 GETs, so it takes up to 181 × (10 s + 60 s), about 3.5 hours, against its 30 minutes. An execution's wait scales the same way with its own deadline, the step's timeout plus 300 seconds;
    - headers that each take their full 60-second timeout add as much again, as they could before this change;
    - out of scope, and still unbounded once their headers arrive: `secret-observation.ps1` (`ReadAsStringAsync`) and `secret-projection-collection.ps1` (its own `Stream.Read` loop). Neither is an S8 sender;
  - a fresh worktree of the pushed head, which carries this commit: every HA PowerShell suite passes on pwsh, and the eight suites CI runs on 5.1 pass there too (27 runs).
- **Evidence for the h-wiring slice** (the h-wiring brief: report 879c99a7 section 7's steps 6-8, as decisions 35 and 36 adopted them, with the coordinator's rulings on D1-D6 and ruling 5, 2026-12-04), under the same conditions:
  - change, in three commits (section 1, Phase 2, steps 1, 3 and 9-12):
    - HW1: `s8-inputs` version 7, with `logWorkspaceCustomerId` and the optional `producerPolicyApproval`, and D4's start gate (section 1, Inputs). The transport's one GET-only action, `ReadRaw`, returns a read's exact octets through the same sender, so its byte cap and body deadline hold; it admits only the LA preflight's three reads, the C4 request matrix with its continuations and the identities' exact GETs (`Assert-VLiteS8ArmReadPath`). `Test-VLiteS8LogPreflight` reads a third path, the original workspace, whose customer ID must be the input's (D5), and its `-Buffer` mode keeps the bytes for D1. Phase 2 runs the preflight after the run-actor check, before the capacity read and any write;
    - HW2: the evidence container's readiness probe (D2, `Wait-VLiteS8EvidenceReady`), the preflight's buffered objects published and read back against the SHA-256s the result recorded (D1), drv's grants' 600-second floor (D2), the seed step, whose output is never read (D3), and the binding step, whose four lines are read through the log channel and parsed as C4's product half;
    - HW3: the checkpoint (`s8-checkpoint.ps1`): the identities' incarnations from fresh exact GETs (D6), the seed's three objects, the ledger through the checkpoint and, with the approval, the policy document, each retained create-only; then the stop, before the foundation packet;
  - green, on both shells: `qualify-disposable-writer.test.ps1` passes 2906 checks, `s8-arm-transport.test.ps1` 652, `s8-log-channel.test.ps1` 547 and `s8-evidence-store.test.ps1` 384. Every other suite keeps its count, and the C4 worked vectors are unchanged byte for byte;
  - the counts, against `1ba54845`:
    - `qualify-disposable-writer.test.ps1` has 241 more: HW1's 107 (version 7's fixtures and refusals, D4's gate, the preflight's place and its record, the planned preflight and its scope), HW2's 90 (the readiness probe's polls and stop, D1's publishes and refusals, the floor, the seed's values and its unread output, the binding's read, the planned commands and 13 scope refusals) and HW3's 44 (the incarnations and D6's five refusals, the checkpoint's objects and order, D4's two stops and the policy document, the planned checkpoint, and the lineage pin);
    - `s8-arm-transport.test.ps1` has 81 more, HW1's: `ReadRaw`'s admission, octets, GET-only sender and deadline;
    - `s8-log-channel.test.ps1` has 30 more, HW1's: the workspace read, the customer IDs compared as lowercase canonical GUIDs, and the buffered preflight;
    - `s8-evidence-store.test.ps1` has 45 more, HW2's: the readiness probe;
  - red first, each commit's new tests against the previous commit's modules, with their assertions made non-fatal, on pwsh:
    - HW1: `s8-arm-transport.test.ps1` failed 68 checks, then stopped at `unsupported transport request`, since the base has no `ReadRaw`; `s8-log-channel.test.ps1` failed 22, then stopped where the base has no buffered preflight; `qualify-disposable-writer.test.ps1` failed 249, since the base refuses every version-7 fixture, then stopped where the base has no D4 reader;
    - HW2: `s8-evidence-store.test.ps1` failed none before its readiness section, then stopped where HW1 has no probe; `qualify-disposable-writer.test.ps1` failed 3 (the ledger without the step jobs, and no readiness or preflight evidence record), then stopped reading a blob HW1 never published;
    - HW3, with an empty placeholder for the new module so the new pin's parse runs: `qualify-disposable-writer.test.ps1` failed 4 (the pin, E3's missing D4 stop, 22 evidence requests rather than 36, and no fresh identity GETs), then stopped at the missing checkpoint record;
  - mutants: 64, each run on both shells, one at a time in a scratch worktree, with each file restored byte for byte and re-hashed after its run. All are killed on both shells except the six comment-only controls, HT00, HL00, HQ00, HS00, HQ10 and HC00, which pass with their suites' full counts:
    - HW1's 13: in the transport, `ReadRaw` sent as a DELETE, its api-version unpinned, a skip token admitted, its path admission dropped and a late body retried; in the log channel, the customer-ID comparison dropped, and raw rather than canonical GUIDs compared; in the harness, the preflight moved after the creates, version 6 admitted, D4's start gate dropped from phase 2 and from the input validation, the customer-ID refusal dropped and the query's scope check dropped;
    - HW2's 28: in the store, any 404 ready, a 200 not refused, a 403 not polled, 41 polls, 14 seconds apart, `Retry-After` ignored, a late body not retried, a 6000-second cap, the sender's refusals retried, a 403's `Retry-After` honoured and no stop after 40 polls; in the harness, a 599-second floor, the floor taken from the earliest grant, the floor skipped, the readiness probe skipped, its not-ready stop unmapped, D1's second read skipped, its refusal unmapped and its hash unchecked, the seed's output read, its receipt file named, its stop dropped, the binding's two stops dropped, and in the command list the publish header unchecked, the binding's query unlisted, any HTTPS URL admitted and the floor's end unprinted;
    - HW3's 17: D6's principal, client and ID checks dropped, an unparseable read refused without its pinned message, and a read faked; D4's checkpoint stop dropped, the policy bytes not retained and the approval dropped; a wrong media type; the ledger's bytes changed and its line count faked; the lineage read in the checkpoint and in phase 2; the plan without the approval; the checkpoint's commands unlisted (two); and the ledger measured per operation;
  - the conflict, reported to the coordinator: step 7 names `New-VLiteS8C4Foundation`, whose Expected needs `binary_sha256`, `platform` with its filesystem, and `phase1_plan`, which phase 2 has no source for (section 2). So phase 2 retains every other foundation input and stops at the checkpoint with the pinned message, never inventing them. `Test-VLiteS8C4` would also refuse a live foundation for `c4_image_drift` on the original app (section 2);
  - judgment calls: `ReadRaw` admits paths by shape; the validator checks the approval's pin, path, commit and hash, not the document's content; the evidence prefix is empty, so objects are at the container's root; only a 404 `BlobNotFound` is ready, and a `Retry-After` counts for a 408, 429 or 5xx, at most 600 seconds, never for a 403; the sender's own refusals (its URL, header, method, body, token and size rules) refuse at once; the floor counts all five drv grants, AcrPull included, and a clock that doesn't pass it after three sleeps refuses; the binding's read starts 300 seconds before the time taken just before its job's create; D1's check is a further GET of each object, and the publisher's own readback refusal is D1's refusal too; the marker-line channel can't tell the seed's 403 from another failure without reading its output, so one pinned stop names drv's grants for any seed that doesn't end `Succeeded`, as the D2 ruling allows; "the run retains the binding" is read as the binding read's retained query and response, since the campaign binding itself needs the image facts; D6 compares an identity's ID case-insensitively, as C4's binding does, and its principal and client IDs ordinally; the checkpoint's policy bytes are those the start check read; the checkpoint measures the ledger by its latest record per resource, as packet B keys it (`Measure-VLiteS8C4Ledger`), since `Read-VLiteS8Ledger` keeps each operation's and a job create's retry (ruling 2) is a later operation on the same job; the result records the checkpoint only once it is complete; the phase-2 command list refuses a catalog without the seed step;
  - not exercised: live Azure, the network and token acquisition. D9, the live packets and the transfers are out of the slice's scope, and so is the producer policy document itself, which the owner drafts;
  - a fresh worktree of the h-wiring head, which carries this commit: every HA PowerShell suite passes on pwsh, and the eight suites CI runs on 5.1 pass there too (27 runs).

## 5. Tool-build inputs outside the command (ruling (b))

- **Ruling.** Coordinator ruling (b) on the E1 residual (2026-12-02): the harness's own `vlite-server` build (`s8-build.ps1`, run by `-Mode Tool`) fails closed on cargo configuration and environment that the pinned command doesn't set. A second coordinator ruling (2026-12-02) extends it to the C toolchain. This section describes the code in the two commits that add them (`3e41592e` and the C toolchain commit).
- **Config discovery.** `Get-VLiteS8CargoConfigPaths` lists cargo's own set, in cargo's order:
  - `.cargo\config` and `.cargo\config.toml` in the build's working directory (the candidate worktree) and in every ancestor up to the root;
  - then `config` and `config.toml` in the effective `CARGO_HOME`.
  - A file reached both ways is read once. On Windows, paths compare case-insensitively.
- **Effective `CARGO_HOME`.** `Get-VLiteS8CargoHome` applies cargo's rule (the `home` crate):
  - a non-empty `CARGO_HOME` (any case on Windows), resolved against the worktree when relative;
  - otherwise `%USERPROFILE%\.cargo` (`$HOME/.cargo` elsewhere);
  - with neither, the build refuses.
- **Files inside the candidate worktree** belong to `candidateSha`. They are recorded and never refused, even one that sets `[build]`. A file the scanner can't classify is recorded with `roots: null`. None exist on HA today.
- **Files outside it.** Every root table, root dotted key and inline-table root must be one of:
  - `source`, `registries`, `registry`, `net`, `http`, `credential-alias`, `term`, `alias`;
  - `cargo-new`, `install`, `doc`, `future-incompat-report`, `cache`.
  - Any other root refuses the build before any toolchain command runs: `build`, `target`, `profile`, `env`, `patch`, `paths`, `unstable`, `host`, `include`, `gc` and so on.
  - `source` is allowed because this machine's `CARGO_HOME\config.toml` is Intune-managed. It is exactly `[source]` (crates-io replaced by a package-feed proxy) plus `[registries]`. `--locked` with `Cargo.lock`'s checksums pins crate content wherever it is fetched from. A fixture of that shape is admitted.
- **Scanner.** `Get-VLiteS8CargoConfigRoots` is a line scanner, not a TOML parser, and it fails closed. It accepts a UTF-8 BOM and CRLF line ends. It refuses:
  - bytes that are not strict UTF-8, or a bare CR;
  - `"""` or `'''` anywhere;
  - a string that doesn't close on its own line;
  - a line that is neither a table header nor a key/value;
  - a quoted root key;
  - an unbalanced bracket or brace.
  - Values never leave the scanner.
- **Environment.** For `rustc -V`, `cargo -V` and the build, `Test-VLiteS8BuildClearedName` selects the variables to delete:
  - every `CARGO_*` except `CARGO_HOME` and the `CARGO_NET_*`, `CARGO_HTTP_*`, `CARGO_REGISTRIES_*`, `CARGO_REGISTRY_*` and `CARGO_TERM_*` families. So `CARGO_INCREMENTAL`, `CARGO_PROFILE_*`, `CARGO_BUILD_*`, `CARGO_TARGET_*` and `CARGO_ENCODED_RUSTFLAGS` are now cleared;
  - `RUSTFLAGS`, `RUSTDOCFLAGS`, `RUSTC_WRAPPER` and `RUSTC_WORKSPACE_WRAPPER`, as in E1;
  - `RUSTC`, because cargo runs it instead of the `rustc` that `rustc -V` reports; `RUSTC_BOOTSTRAP`, because it enables unstable features on a stable toolchain; and `RUSTDOC`. The coordinator kept the first two, which the ruling (b) commit added, and asked for `RUSTDOC`;
  - the C toolchain's variables, below.
  - Each variable is deleted, never emptied. PowerShell 7 passes `$null` to `SetEnvironmentVariable` as `""`, so the runner deletes with `[NullString]::Value` and restores an absent variable as absent (fix A, `537f445a`).
- **C toolchain** (coordinator ruling, 2026-12-02). `ring` 0.17.14 (a direct dependency, and through rustls) is the only crate in this build that compiles C: its build script uses `cc` 1.9.0. (`iana-time-zone-haiku` builds only for Haiku.)
  - Deleted like `CARGO_*`, with the names recorded in `environmentCleared`:
    - the ruling's bases `CC`, `CXX`, `AR`, `RANLIB`, `CFLAGS`, `CXXFLAGS`, `CPPFLAGS`, `ASMFLAGS` and `ARFLAGS`, plus `RANLIBFLAGS`, `CXXSTDLIB` and `NVCC`, which `cc` 1.9.0 also reads with target prefixes;
    - each base plain, as `HOST_<base>` and `TARGET_<base>`, and as `<base>_<target>`, with the target as written or with its `-` and `.` as `_` (`cc`'s `target_envs`). The `<base>_` form also covers `cc`'s own switches, such as `CC_FORCE_DISABLE` and `CC_ENABLE_DEBUG_OUTPUT`. Only these forms may hold lower case, `-` and `.`; on Windows, names are upper-cased like the others;
    - `CRATE_CC_NO_DEFAULTS`, from the ruling;
    - additions the coordinator confirmed: `CROSS_COMPILE`, the prefix `cc` discovers its tools by (it runs `<prefix>gcc`, `<prefix>ar` and so on), so it is tool discovery, not just options; `CL` and `_CL_` (options added to every cl.exe run); `LINK` and `_LINK_` (options added to every link.exe run, including rustc's final link); and `CCC_OVERRIDE_OPTIONS` (clang's command-line override).
  - Kept, as the ruling accepts: compiler and linker discovery, which is `PATH`, the Visual Studio variables, `INCLUDE`, `LIB`, `LIBPATH` and `EXTERNAL_INCLUDE`. On a Linux driver, gcc's and clang's search variables (`CPATH`, `C_INCLUDE_PATH`, `COMPILER_PATH`, `GCC_EXEC_PREFIX`) are the same kind. All of them are the same trust class as `rustc` from `PATH`: identified, not pinned.
  - Recorded: `binaryToolchain`, the compilers and linker the binary itself carries. It is read from the bytes alone, with nothing run and nothing built again:
    - a PE from MSVC's link.exe has a Rich header, which lists `product`, `build` and `count` for each tool build that produced linked objects. The record keeps all of them plus the linker version. The C runtime's objects appear with Microsoft's builds, and ring's C appears as product 260 (cl.exe's C compiler) with the local build;
    - an ELF records its `.comment` strings, where gcc and clang identify themselves;
    - anything else records `none`. Only PE32+ and ELF64 are read, and a malformed header refuses the build.
    - On this machine's E1 build of `7914665f`, the record names linker 14.51 and product 260 build 36263 for 12 objects (the linker's own build), next to the C runtime's entries.
  - Admission re-derives `binaryToolchain` from the pinned binary's bytes and requires it to be equal, so a receipt can't claim another toolchain.
  - Residual: the record holds a build number, not which cl.exe or cc ran (`cc` prints the compiler's path only in its debug output, which is deleted). Discovery stays trusted. The deployed image comes only from the phase-1 ACR build; this binary is the driver-side tool that runs `gateway-keygen`.
- **Receipt** `vlite.s8-tool-build/3` (version 2 added `cargoHome` and `cargoConfig`; version 3 adds `binaryToolchain`):
  - `cargoHome`, the effective path;
  - `cargoConfig`: for each file read, in cargo's order, its `path`, `bytes`, `sha256`, `roots` (sorted names, never values) and `inCandidate`;
  - `binaryToolchain`, above.
  - `environmentCleared` still lists names only.
  - Admission (`Assert-VLiteS8ToolBuild`) re-checks all of it. Each path must be one of this build's config paths, in order and at most once, and `inCandidate` must match the path. Outside the candidate, every root must be classified and allowed.
- **Evidence.** Pwsh 7.6.10 and Windows PowerShell 5.1.26100.9711, with CI's `CARGO_PROFILE_DEV_DEBUG` and `CARGO_PROFILE_TEST_DEBUG` set. For ruling (b), `3e41592e`:
  - green: `qualify-disposable-writer.test.ps1` passes 1943 checks on both shells;
  - red first: the final suite, with its assertions made non-fatal, run against E2 `443b1707`. Both shells evaluated 1897 checks and failed 157. Pwsh threw 40 times and 5.1 41 times; the extra one is .NET Framework refusing a path ("not of a legal form") that .NET accepts;
  - mutants: 74 mutants of `s8-build.ps1` and its admission. Each is applied to a scratch copy and run against `qualify-disposable-writer.test.ps1` on pwsh. 73 are killed; the survivor is K00, the comment-only control. K02 (dropping `alias` from the allowlist) first survived because its definition was wrong: its replacement equalled the original text. With the definition fixed it is killed, and the mutant runner now rejects a mutant whose replacement equals its original;
  - a fresh worktree of `f65460cb` (ruling (b) merged with HA `d386fc1b`): every HA PowerShell suite passes on pwsh, and the three suites CI runs on 5.1 pass there too (17 runs).
- **Evidence for the C toolchain commit**, under the same conditions:
  - green: `qualify-disposable-writer.test.ps1` passes 2133 checks on both shells;
  - red first: the final suite, with its assertions made non-fatal, run against E3 `7dec9428`. Both shells evaluated 2025 checks: 119 failed and 16 threw. Most failures cascade from E3's admission refusing the version-3 receipt; the cc, `RUSTDOC` and `binaryToolchain` assertions fail directly;
  - mutants: 54 mutants, at least one for each added name, base and form, the readers, the receipt and admission. Each runs against `qualify-disposable-writer.test.ps1` on pwsh. All are killed except two:
    - C00, the comment-only control;
    - C31, which drops the check that the Rich header has a `DanS` start. It is equivalent: with no `DanS` the start is -1, and the Rich offset is always a multiple of 4, so the entry-alignment check that follows refuses with the same message. The explicit check stays for clarity.

    C38, which drops the PE reader's bounds check, first survived, because the suite's only short PE failed the signature check anyway. A PE with a valid signature and magic, cut off before the linker version, now kills it;
  - a fresh worktree of this commit: every HA PowerShell suite passes on pwsh, and the three suites CI runs on 5.1 pass there too (17 runs).

## 6. The scenario table (slice E4)

- **What it is.** `s8-scenarios.ps1` says how the campaign qualifies each case of the protocol matrix (S8-01 to S8-14) under the coordinator's rulings. `-Mode Plan` prints it after phase 2's command list as `scenarios=`, with each row's status in this harness version. Phase 1's Plan prints none. If the table breaks an invariant, Plan refuses and prints nothing. `s8-scenarios.test.ps1` tests the table, and CI runs it on pwsh and Windows PowerShell 5.1; `qualify-disposable-writer.test.ps1` tests the Plan wiring.
- **Dispositions.**
  - `live`: S8 runs it after the go, once each prerequisite in `requires` has landed.
  - `refusal`: live too, and it passes only on one exact fail-closed refusal, its one code in `codes`. Each code is derived from the product's source order, which the suite drift-guards (E4 rulings 2 and 4, rulings A and B). A case's refusal rows are listed in the order the run observes them. E4's `recordCode`, a code the run would only record, is gone (E4b).
  - `offline`: no live S8 step. `coveredBy` names the suite and its scenarios, or the gap where it has none.
  - `incomplete`: S8 can't evidence it inside the approved boundary, so the run reports it INCOMPLETE.
  - `not-passed`: a product gate the campaign reports NOT PASSED. No S8 result claims it.
  - `blocked`: decision 33(d) blocks it in this delivery, so it is NOT EXECUTED. It uses no app and names no prerequisite, fault, code or covering suite. Its note keeps its design.
- **Transfers.** `transfer` names the tenant transfer a row runs at or after: none, the bootstrap transfer (E=1 to E=2, S8-03) or the second, which decision 33(d) blocks.
- **Writers** (ruling A). w0 is the one writer, disposable-v1 on the one seeded tenant. Decision 23 retired 20(a)'s legacy seed writer: seed-publish creates the marked record, and no legacy writer runs on one, so body admission refuses a legacy w0. w0 alone contends for the bootstrap transfer's claim. The second writer w1, which a second transfer would start, is deferred with the blocked second-transfer rows (decision 35(h)); CR-HA-R3 adds it back. Each of those rows' notes records it.
- **Rulings, checked from each row's fields** (`Assert-VLiteS8Scenarios`), not row by row:
  - every second transfer of the tenant is blocked, and only a second transfer is (decision 33(d), amending 23(f)). On Container Apps the seeded bootstrap stays `Pending` with custody held (33(b)), so the held slot refuses the next transfer, and slice E alone doesn't unblock it. A second transfer that isn't blocked refuses, whatever its other fields say;
  - every driver execution waits for S5 slice E (D3 rulings 3 and 4), and every transfer that runs is on the driver;
  - no row uses the reader app: readers on seeded tenants are absent in this delivery (decision 32; boundary CR-HA-R1). The bootstrap transfer runs the no-reader path. Its closure's only source is decision 32(b)'s authentic seeded-ABSENT proof, valid only while C1-C6 hold (section 2); without it the closure stays `Pending`;
  - no row uses the second writer w1: the seeded bootstrap is the tenant's only transfer (decision 35(h); boundary CR-HA-R3). A row that uses it refuses with that decision, whatever its disposition;
  - a platform fault targets w0 or gw, never the driver job (F6), and only an app its row uses.
- **Platform faults** (decision 20(b)).
  - ARM's replica operations are get and list only; there is no replica delete. The EmptyDir volume lives with its replica.
  - So replica deletion and EmptyDir loss are both revision restarts. Scale 0↔1 is deactivate, then activate, of the same revision.
  - Each action is a POST to `<app>/revisions/<revision>/{restart|deactivate|activate}?api-version=2024-03-01` on this run's w0 or gw. The run reads the active revision first.
  - `Get-VLiteS8FaultActions` refuses an unknown fault, or a target other than w0 or gw, on its own; the live driver will call it directly.
  - `Assert-VLiteS8FaultActionScope` refuses anything else: the driver job, the reader, the deferred w1, an original, another run or group, another action, method or API version, a lowercase method, a case variant, a concrete revision name, or anything before the ID or after the API version.
- **Status today.** Run refuses until the go, so every live and refusal row is `refused`. Each waits for `go` plus its own prerequisites. A blocked row prints as `blocked` and waits for nothing the run supplies.

| Row | Disposition | Apps | Waits for, beyond the go | Codes, coverage or faults |
|---|---|---|---|---|
| campaign-driver | live | drv | S5 slice E | Executions only. D3 creates the job; it is never faulted (F6). |
| campaign-create-primitive | not-passed | | | `create_primitive_unproven` |
| campaign-od-006 | not-passed | | | `qualification_missing`, `quota_unproven`, `budget_unapproved` |
| S8-01 | live, bootstrap transfer | w0, gw, drv | S5 slice E | All four faults on w0; each repetition records the exact identities and Pending (33(d)) |
| S8-02 | live | w0, gw | | ARM projections; capacity file (24(d)) |
| S8-02-isolation | incomplete | | | Needs an in-container read; no exec (E4 ruling 5) |
| S8-03 | live, bootstrap transfer | w0, drv | S5 slice E | The seeded install (23(c)) |
| S8-03-authority-missing | refusal | w0 | | `writer_authority_missing`, first |
| S8-03-seed-claimed | refusal | w0, drv | S5 slice E | `writer_authority_claimed`, second |
| S8-03-fresh-install | offline | | | `writer_image_base_missing`: not on the seeded success path, fresh-install only (E=1, Recovering, unclaimed and no base: after `authority init --writer-profile disposable-v1`, the provisioning authority step, or a seed-publish stopped between its create and its claim, which a rerun completes); S2 fresh-install test; not live-qualified (no second tenant) |
| S8-03-interruptions | offline | | | S5 decision-23 crash table |
| S8-04 | live, bootstrap transfer | w0, drv | S5 slice E | The latch until the first E=2 head |
| S8-04-faults | offline | | | S7 B04, B05, A01; gap on S7's backlog: no Applied or Unresolved fault cases |
| S8-05 | blocked, second transfer | | | Decision 33(d): NOT EXECUTED while bootstrap custody is held; S8-01 observes the restart refusal |
| S8-05-interruptions | offline | | | S7 B11, C01 |
| S8-06A | blocked, second transfer | | | Decision 33(d): NOT EXECUTED while bootstrap custody is held |
| S8-06B | offline | | | S7 B01, B03 |
| S8-07 | offline | | | S7 B06, B08, B09, B10 |
| S8-08 | blocked, second transfer | | | Decision 33(d): NOT EXECUTED while bootstrap custody is held |
| S8-08-residual | offline | | | S7 B02, B07 |
| S8-09 | not-passed | | | `reader_enrollment_unproven`, `pin_scope_unproven`, `reader_secret_source_unproven`, `create_primitive_unproven`, `projection_freshness_unproven`: readers on seeded tenants are absent (decision 32; boundary CR-HA-R1) |
| S8-09-set-readers | refusal, bootstrap transfer | drv | S5 slice E, K2b | `archive_target_unbound`, after S8-03's bootstrap transfer |
| S8-10 | offline | | | S7; gap on S7's backlog: no response-suppression scenario |
| S8-11 | blocked, second transfer | | | Decision 33(d): NOT EXECUTED while bootstrap custody is held |
| S8-11-disk-full | offline | | | S7 F01, F02 |
| S8-12 | blocked, second transfer | | | Decision 33(d): NOT EXECUTED while bootstrap custody is held |
| S8-13 | offline | | | S7 A01, A02 |
| S8-14 | live, bootstrap transfer | w0, drv | S5 slice E | Collection refused; no archive object deleted |
| S8-14-classification | offline | | | S6 T3, T4, T5, T8, T10; gap: no live path yet |
| S8-14-races | offline | | | S5 transfer and hold races |

- **Drift guards.** The suite requires:
  - the table's cases to equal the protocol matrix's rows;
  - its S7 and S6 scenario names to equal S7's matrix and S6's failing-first table;
  - every code it names to be a whole word in `src`;
  - the table above to mirror each row's disposition, transfer, apps, prerequisites and codes (each code in backticks in the last cell);
  - the product's source order, from which each refusal row is derived (E4b). Each anchor must sit on exactly one line of its function, so a reorder, a rename or a duplicate fails the guard. Since E4c, each guarded function's early exits (each `return` or `?`) up to the guarded call are also pinned line for line, so a new gate anywhere before it fails the guard too:
    - S8-03 (ruling A): `prepare_image` reads the authority, maps a refused read through `describe` (code first), then checks the profile, the claim (`writer_authority_claimed`) and the base (`image::base_missing`), in that order. `AuthorityError::Missing` is `writer_authority_missing`, and `base_missing` is `writer_image_base_missing`. Its only exits before the read are a retried preparation, a missing policy or budget, memory bindings, and since S2's C2d part 1 (`8d8ca300`) a missing capacity file (`NEEDS_CAPACITY`), one that doesn't load, an invalid root, the file's platform check and the volume's capacity-ledger open: w0's own state and configuration, which body admission checks and section 8's generator satisfies. Batch 35's integration commit `aef45bd5` re-derived the exit pin for C2d part 1 and added a source-order check (`NEEDS_CAPACITY`, the load, `validate_root`, `check_platform`, `Volume::open`, then the read), because the exit list alone can't tell the three closures' `})?;` endings apart. The S8 owner confirmed it against `disposable.rs` at `aef45bd5`.
    - S8-09-set-readers (ruling B, re-derived on HA `700a5a96` in E4c, and again in batch 34 `58f63004`). The `work` verb without `--authority-target-file` is `Command::Work`, which runs `work`. Since S5's transfer verbs, `work` hands `work_with` no transfer authority, and since E5-W (`575561aa`) also the production suffix runner, `transfer::Unqualified`, which refuses `qualification_missing` (ruling D9). Only `work_transfer` uses a runner, and only with an authority, so the runner never reaches a reader change. The guard pins both arguments. `work_with` holds the order:
      - a malformed ID's refusal, before any store request;
      - the release sweep, which reads the published control state;
      - for a named operation, the load, then the decision-23(a) routing, which takes only a `Transfer` away (`work_transfer` with an authority, `transfer::cli_only` without one) and refuses an authority for any other kind;
      - `worker::work`, with no other exit before it.

      `worker::work`'s `select` loads a named operation of any kind, but picks only creates without one. `worker::work` runs a reader change through `readers::run`, with no exit in between. `startable` reads the published control state, and its only codes are `profile_unsupported`, `operation_not_provisionable` and `actuator_fence_unproven`. `run` calls `archive_target::for_reader` on the line after `startable`, before `reader_inputs::dispatch` and `aca::preflight`. `for_reader` reads the tenant's binding first, `binding()` refuses an unbound tenant first, `unbound()` is `archive_target_unbound`, and only a create's own target is ever bound (`bind` and `expected`).
- **Evidence** (pwsh 7.6 and Windows PowerShell 5.1, with CI's `CARGO_PROFILE_DEV_DEBUG` and `CARGO_PROFILE_TEST_DEBUG` set):
  - green: `s8-scenarios.test.ps1` passes 565 checks and `qualify-disposable-writer.test.ps1` 2138, on both shells;
  - red first: the final suites, with their assertions made non-fatal, run against C `af9381e5`, the same on both shells:
    - `s8-scenarios.test.ps1` evaluated 55 checks: 52 failed and 5 threw, each throw a missing E4 function. The 3 that pass compare two empty lists;
    - `qualify-disposable-writer.test.ps1` evaluated 2137 checks: 4 failed (the printed lines, Plan's S8-01 actions and both Plan refusals) and 1 threw (the missing table function);
  - mutants: 114, each run on pwsh. 110 mutate `s8-scenarios.ps1` and run against `s8-scenarios.test.ps1`; 4 mutate the Plan wiring in `qualify-disposable-writer.ps1` and run against `qualify-disposable-writer.test.ps1`.
    - All are killed except the two comment-only controls, E00 and E110.
    - They cover the table's data, every check in `Assert-VLiteS8Scenarios` including each type check, the fault actions and their scope, and the printed table's shape.
    - The scratch checkout holds this change, so the mirror guard reads this section;
  - the mirror guard: five edits to the table above each fail it (an app, a transfer, the recorded code, a prerequisite, a dropped row);
  - a fresh worktree of this commit: every HA PowerShell suite passes on pwsh, and the four suites CI runs on 5.1 pass there too (19 runs).
- **Evidence for E4b** (the rulings below), under the same conditions:
  - green: `s8-scenarios.test.ps1` passes 551 checks and `qualify-disposable-writer.test.ps1` 2152, on both shells. The table suite has 14 fewer checks than E4's: each printed row has one field fewer (30 checks), and the order, premise and drift-guard checks are new;
  - red first: the final suites, with their assertions made non-fatal, run against F1 `7b7024ce`, the same on both shells:
    - `s8-scenarios.test.ps1` evaluated 580 checks and 34 failed: the pinned table, each printed row's field list (30), the retired `recordCode` field, the fresh install's not-live-qualified gap and the set_readers row. The order and drift-guard checks pass on F1, because E4's order was already right and E4b changes no product source; the repository mutants below are their red;
    - `qualify-disposable-writer.test.ps1` evaluated 2050 checks: 192 failed and 9 threw, because F1 refuses the disposable w0 fixture as the legacy seed writer;
  - mutants: 42, each run on pwsh. All are killed except the three comment-only controls (B00, B15 and R00):
    - 15 of `s8-scenarios.ps1`, against its suite: the set_readers code, transfer, premise and `--operation`; S8-03's codes swapped, its rows reordered and its refusals on other apps; the not-live-qualified gap; and the refusal, offline and live rules that replaced `recordCode`;
    - 5 of `qualify-disposable-writer.ps1`, against its suite: w0 unchecked, w0 legacy again, w0 checked for the profile only, and the refusal without its ruling;
    - 22 repository mutants, run one at a time in a scratch worktree, each file restored byte for byte and re-hashed after its run: 18 product-source edits, at least one per drift guard (each reorder, a gate inserted between `startable` and `for_reader`, another code, another first read, another kind), and 3 edits to the table above (a dropped code, another code, a dropped transfer), which the mirror catches;
  - a fresh worktree of the E4b commit: every HA PowerShell suite passes on pwsh, and the four suites CI runs on 5.1 pass there too (19 runs).
- **Evidence for E4c** (ruling B's guard re-derived on HA `700a5a96`), under the same conditions:
  - cause: HA's batch 26 failed `s8-scenarios.test.ps1` on both shells with "tenant-deployment work no longer sweeps before it selects". S5's transfer verbs had moved the sweep and `worker::work` out of `work` into `work_with`. E4b's branch didn't have them, so its guard passed there;
  - E4c first merges HA `700a5a96` (no conflicts), then re-derives the chain from HA's code (the drift-guard bullet above). A named reader change still reaches `readers::run` after the sweep, and the transfer routing never takes it, so the row and its code are unchanged;
  - the other E4b guards, re-checked against HA: `worker.rs`, `worker/readers.rs` and `archive_target.rs` are unchanged; `From<AuthorityError> for ApiError`, `describe` and `base_missing` are byte-identical; `prepare_image` changed only after the base check;
  - red first: E4b's suite, with its assertions made non-fatal, on the merged tree evaluated 551 checks, and only the `work` guard failed, the same on both shells;
  - green: `s8-scenarios.test.ps1` passes 557 checks on both shells. The `work` guard became five (the verb's arm, the wrapper's delegation, `work_with`'s order, its exits and its malformed-ID refusal), plus `prepare_image`'s and `worker::work`'s exit pins;
  - mutants: 11 repository mutants, run one at a time in a scratch worktree, each file restored byte for byte and re-hashed after its run. All are killed except the comment-only control G00: the wrapper bypassing `work_with` or handing it an authority, the verb calling `work_with`, a new gate before the sweep or after the load, the routing taking every kind but a create, the sweep renamed, the malformed-ID check widened, and a new gate in `prepare_image` before the read and in `worker::work` before `readers::run`;
  - a fresh worktree of the E4c commit: every HA PowerShell suite passes on pwsh, and the four suites CI runs on 5.1 pass there too (19 runs).
- **Evidence for F2e** (decision 32, finding 10), under the same conditions:
  - green: `s8-scenarios.test.ps1` passes 568 checks and `qualify-disposable-writer.test.ps1` 2171, on both shells. The table suite has 9 checks more than F2d's: two more decision-32 assertions (S8-09's gates and note, and the prerequisites), three more mutation cases, and the four new codes' whole-word checks in `src`;
  - red first: the final suites, with their assertions made non-fatal, run against F2d `c2070da3`, the same on both shells:
    - `s8-scenarios.test.ps1` evaluated 564 checks and 10 failed: the pinned table, the NOT PASSED records, the three decision-32 assertions, three mutation cases that F2d refuses with decision 26's message, and two that it admits (the reseed with its old prerequisites, and a row waiting for K1b). The four code checks aren't generated there, because F2d's table doesn't name the new codes;
    - `qualify-disposable-writer.test.ps1` evaluated 2171 checks and 4 failed: the rd refusals' messages;
  - mutants: 15, each run on pwsh. All are killed except the comment-only control N00:
    - 9 edits to `s8-scenarios.ps1`, run one at a time in a scratch worktree, each file restored byte for byte and re-hashed after its run: the rule dropped, the rule for live rows only, decision 26's K1b/K2b condition back, K1b a prerequisite again, S8-09 live again, a gate dropped, two gates swapped, and the note without the boundary or without the no-reader path;
    - 2 edits to the table above, which the mirror catches: S8-09 live again and a gate dropped;
    - 3 edits that restore F2d's rd refusal messages, each run in its own scratch worktree against `qualify-disposable-writer.test.ps1`: the app body and the provisioning in `qualify-disposable-writer.ps1`, and the secret values in `s8-secrets.ps1`;
    - a first run, on a draft that checked rd after the prerequisites, left decision 26's condition alive as an equivalent mutant: with K1b gone from the prerequisites, their check refused first. The rule now runs before the prerequisites, and the case with the old prerequisites kills it;
  - a fresh worktree of this commit: every HA PowerShell suite passes on pwsh, and the four suites CI runs on 5.1 pass there too (19 runs).
- **Evidence for F2h** (decisions 33(d) and 32(b), finding 12), under the same conditions:
  - change: the five second-transfer rows are `blocked`, a new disposition. `Assert-VLiteS8Scenarios` refuses a second transfer that isn't blocked, and a blocked row that isn't a second transfer. S8-01's, S8-03's and S8-09's notes follow 33(d) and 32(b), and section 2's closure bullet names 32(b)'s source (the coordinator's request of 2026-12-03). The drift-guard bullet above records batch 34's re-derivation of S8-09-set-readers for E5-W's runner argument, which F2h confirms against `58f63004`;
  - green: `s8-scenarios.test.ps1` passes 583 checks on both shells, 15 more than F2f's: the decision-33(d) and 32(b) assertions and the new mutation cases, less the old second-transfer checks they replace;
  - red first: the final suite, with its assertions made non-fatal, run against batch 34 `58f63004`, the same on both shells. It evaluated 583 checks and 23 failed, with nothing thrown: the pinned table, the blocked set, the five blocked rows' notes, S8-01's note, S8-03's two and S8-09's, S8-01 as the only faulted row, and 11 mutation cases that the base admits or refuses with another message. The mirror passes there, because the base's table and its rows agree; the D mutants below are its red;
  - mutants: 21, each run on pwsh in three scratch worktrees in parallel, one at a time in each, with each file restored byte for byte and re-hashed after its run. All are killed except the two controls, H00 (a comment) and D00 (prose):
    - 15 edits to `s8-scenarios.ps1`: the 33(d) rule dropped or for live rows only; the blocked-only-second rule dropped; the driver exemption widened to every row that isn't live or dropped; the blocked case dropped or admitting a suite; `blocked` not a disposition; S8-11 live again; S8-05 blocked as a bootstrap transfer; S8-04 blocked as a sixth row; and S8-01's note inferring disposal, S8-09's naming the old closure, S8-03's without held custody and S8-06A's unblocked by slice E;
    - 4 edits to the table above, which the mirror catches: S8-08 shown live, S8-12's row dropped, S8-11 with an app and S8-06A as a bootstrap transfer;
  - a fresh worktree of this commit: every HA PowerShell suite passes on pwsh, and the four suites CI runs on 5.1 pass there too (19 runs).
- **Findings and rulings.** The coordinator ruled on each E4 finding (2026-12-02), and E4b implements the rulings.
  1. **A true fresh install isn't live-qualified** (E4 ruling 1).
     - The run's one authority target is w0's, so the run has one tenant, and that tenant is the seeded one.
     - `authority init --writer-profile disposable-v1` there would create the record with a lineage the operator chose (an input until decision 35(h) ruling 3 retired it), and seed-publish would then refuse it (`authority_identity_mismatch`).
     - The row stays offline, covered by S2's fresh-install case (`writer_authority/disposable/tests.rs`), and is recorded as not live-qualified. No second tenant is provisioned for it.
  2. **On the seeded path, w0 refuses `writer_authority_missing`, then `writer_authority_claimed`** (E4 ruling 2 and ruling A).
     - E4's rows used w0 as a disposable writer, but body admission still required decision 20(a)'s legacy seed writer. As admitted, w0 could never serve: its archive policy has the `disposable_writer` block, and a legacy start refuses it (`invalid_arguments: archive_policy_invalid`, `archive_admission.rs` `bind`) before reading the authority. Ruling A makes w0 a second disposable-v1 writer, with w1's body rule and the same secrets.
     - Before seed-publish no record exists, so w0 refuses `writer_authority_missing`. That row needs no driver, so it can run right after the go.
     - After seed-publish the seed-publisher holds the claim. The claimed check comes before the base check (`writer_authority/disposable.rs`, `prepare_image`), so w0 refuses `writer_authority_claimed`, not `writer_image_base_missing`. S2 confirmed that claim-before-base is intended (2026-12-04, no code change). A claimed record isn't startable whatever its base, and its remedy is an explicit failover, whose transfer sets the base (`authority.rs`). Checking the base first would tell a seeded w0 "no base" and invite a pointless seed-publish rerun. Both orders refuse on the same single authority read (one get, no put). S2 pins the order twice: the lib test `refusals_of_the_observation_register_nothing_and_write_nothing` and the S8-03 guard.
  3. **S8-10 has no S7 scenario** (E4 ruling 3). 23.5(d) assigns it to S7, but S7's matrix has no response-suppression case: `dd009-s7-harness.md` section 2 defers its Applied and Unresolved fault cases. S8-10 and S8-04-faults record the gap, and the coordinator added both to S7's row backlog.
  4. **set_readers' first gate is `archive_target_unbound`** (ruling B; E4 ruling 4 asked for the exact code, derived from the code order, instead of a likely one).
     - `readers::run` calls, in order: `startable`, `archive_target::for_reader`, `reader_inputs::dispatch`, the scope check, `aca::preflight`, then the pin scope.
     - S8's tenant is seeded, and 23(c) rules out `tenant-deployment create`, so no create bound an archive target to it. `for_reader`'s `binding()` refuses `archive_target_unbound` before dispatch and preflight.
     - That holds with a published control state. Without one, `tenant-deployment work` refuses `control_state_missing` in its release sweep, before it selects the operation. The decision-23 transfer needs one too (`bind_target` step 1), so the row runs after S8-03's bootstrap transfer.
     - The row names its operation (`work --operation`), because plain `work` selects only creates.
     - If slice E ever binds an archive target to a seeded tenant, the row is re-derived.
     - Preflight (`qualification_missing` first) is unreachable live, so campaign-od-006 stays NOT PASSED.
  5. **Observed product behaviour**, recorded at the coordinator's request. With no control state published, `tenant-deployment readers --request-file` persists the intent, then reports `control_state_missing` from `view()`, and a retry with the same idempotency key is a duplicate. It is not on the live path; the coordinator routed the fix decision to S5.
  6. **S8-02's in-container obligations are INCOMPLETE** (E4 ruling 5). The marker test and the open-descriptor observation need an in-container read, and no exec is approved. If it matters later, the proposal would be a non-interactive, read-only observation through the server's own endpoints or logs.
  7. **S8-14 has no live classification** (E4 ruling 6: a recorded gap). S6 has no production adapter or live path (`dd009-s6-wiring.md`), so its dry-run classification stays with S6's tests. The live part is w0's refused collection and an unchanged archive.
  8. **OD-006** is the tenant-provisioning PRD's: profile, quota and budget sources and qualification. The feature PRD's OD-006 (gateway replicas) is unrelated.
  9. **Judgment calls.** The coordinator ruled on:
     - S8-03, S8-05, S8-06, S8-08, S8-10 and S8-12;
     - the reader rows, set_readers and the driver;
     - the NOT PASSED gates.

     The other rows are mine, and the coordinator accepted them as following decision 20(b)'s split (barriers and fault injection to S7, platform faults live): S8-01, S8-02, S8-04, S8-07, S8-11, S8-13, S8-14, and S8-09's second transfer (since superseded by decision 32, item 10).
  10. **Readers on seeded tenants are absent in this delivery** (decision 32, coordinator, 2026-12-02, after the pool design report b641e9d6; section 2).
      - S8-09 is NOT PASSED, with the five gates in the order the decision lists them: `reader_enrollment_unproven`, `pin_scope_unproven`, `reader_secret_source_unproven`, `create_primitive_unproven` and the binary's `projection_freshness_unproven`. The boundary is CR-HA-R1.
      - No row uses rd, and `Assert-VLiteS8Scenarios` refuses one that does. K1b was the reader's prerequisite alone, so it is no longer one of the table's prerequisites, and a row that waits for it refuses as unknown.
      - S8-09-set-readers is unchanged: the `archive_target_unbound` refusal row, after the bootstrap transfer.
      - The bootstrap transfer runs the no-reader path. Its closure's only source is decision 32(b)'s seeded-ABSENT proof, valid only while C1-C6 hold (section 2, finding 12); without it the closure stays `Pending`, never success by omission.
  11. **Nothing in S8 reaches the reader control container** (F2e ruling 1's condition, coordinator, 2026-12-03). F2f checked it before dropping `s8-reader-control` and the driver's Contributor on it. The sources are HA `8d2c7cd5`'s, unchanged on this branch.
      - **Live `set_readers` refuses at `for_reader`, before `reader_inputs::dispatch`.**
        - `readers::run` (`tenant_provisioning/worker/readers.rs:269`) calls `startable` (:280), then `archive_target::for_reader` (:281), then `reader_inputs::dispatch` (:282) and `aca::preflight` (:301).
        - `for_reader` (`archive_target.rs:787`) reads the tenant's binding first (:789).
        - `binding` (:569) refuses a tenant with no record first: :570, with `unbound` at :241-243, `archive_target_unbound`.
        - Even a bound create with no projection refuses, with `archive_target_projection_unbound` (:594-597).
      - **A reader control target exists only in that record.**
        - `bind` (`archive_target.rs:366`) writes the record when a create is accepted.
        - Only `dispatch` and `resolve` (`reader_inputs.rs:52`, :60 and :335) read its `control_projection` (:416).
        - S8's tenant is seeded and never created (23(c)), so no record exists, and nothing in S8 can address the container.
      - **Nothing else reads or writes a projection.**
        - The publisher has no production constructor (`projection.rs:34-35`).
        - A backend or gateway reads one only when its trust file names `control_projection` (`gateway_trust.rs:62-66`).
        - S8's documents admit only `control_state`. `s8-secrets.ps1:103` requires it for the gateway, and :106 refuses `control_projection` in the backend trust.
        - The control target names `s8-control`, and the archive target names `s8-data` and `s8-authority` (:113-114).
      - **K3's no-reader closure never reads one.** On a transfer's path it reads the reader inventory (`reader_apply/closure.rs:594`, `kind`) and `{prefix}reader-pins/` in the coordination container, `s8-authority` (:612-614, `raw_pins`).
      - **In the harness at `070f35c8`, `s8-reader-control` appeared only in the plan**: in the container list (`qualify-disposable-writer.ps1:143`) and in its two grants (:164). No body, secret, document or scenario row named it.
      - So no S8 row, S8-09-set-readers included, reads or writes the container. F2f dropped it with the driver's grant: 4 identities, 3 containers and 14 grants, down from 5, 4 and 19.
  12. **Second transfers are blocked, and the no-reader closure's source is 32(b)'s proof** (decision 33(d), amending 23(f), and decision 32(b); the coordinator's request of 2026-12-03, F2h).
      - On Container Apps a landed transfer serves, but its suffix stays `Pending` with custody held while an old registered volume is inaccessible (33(b)). The seeded bootstrap is such a transfer, so the held slot refuses the tenant's next one.
      - So S8-05, S8-06A, S8-08, S8-11 and S8-12, the rows that ran a second transfer, are `blocked`: NOT EXECUTED, with no app, prerequisite, fault, code or covering suite. Each note keeps its design for a later delivery. `Assert-VLiteS8Scenarios` refuses a second transfer that isn't blocked, and a blocked row that isn't a second transfer, so slice E's landing can't make one live.
      - S8-05's revision restart of w0 went with it. S8-01 still injects that fault, and the restarted writer refuses `writer_authority_claimed` (explicit failover is required, 33(b)).
      - S8-01's fault repetitions record the exact app, revision, replica and container identities and Pending; nothing is inferred as disposal (33(a)). Its note no longer says a transfer follows.
      - No row expects the bootstrap's suffix to complete. S8-03's and S8-09's notes name 32(b)'s closure source (section 2) instead of slice E's closure from empty inventories, which was the old premise.
      - **w1 is deferred** (decision 35(h); the coordinator's ruling of 2026-12-03 on this finding's question whether to keep it). Its activation was the second transfer, so no row that isn't BLOCKED can activate it, and kept idle it would hold a writer-capable archive credential that the S8 C4 evidence would have to list and justify (decision 34(d)). Its footprint is dropped as F2f dropped the reader's (section 2), and with it S8-01's and S8-02's observations of its app and revision at 0 replicas. It is deferred with the five BLOCKED rows, whose notes each record it, and CR-HA-R3 adds it back. The later live refusal row for a second transfer doesn't need w1: the S8 owner confirmed that a transfer request names its target app only as a resource-ID string, and the product makes no ARM call.

## 7. Retired configuration records (slice F, D3 ruling 4)

- **Ruling.** Retire each hash-only `configurations` record that a document fully supersedes, so each fact has one source. Bind a record to its document only if it carries information the documents don't.
- **Before.** s8-inputs version 4 required `configurations.writer`, `archiveAuthority` and `trustGateway`. Validation checked only that each file's SHA-256 matched: nothing read them, and nothing tied them to what the apps run.
- **Decision.** All three are retired and none is bound, because each is superseded in full:

| Record | Superseded by | Why nothing is left to bind |
|---|---|---|
| `writer` | `bodies.w0`; `documents.archive-target`, `backend-trust` and `control-target`; `configurations.budget` | The body holds the writer's exact command line, which body admission checks for its role. Every file the writer reads under `/run/vlite` is one of those documents, the archive policy (`configurations.budget`) or the public key bundle generated in-run. The disposable profile itself comes from the authority marker, not a file (decision 20(h)). |
| `archiveAuthority` | `documents.archive-target`; `identity` | The target names the run account, the data and coordination containers, the prefix and managed identity. `identity` holds the installation, scope, lineage and writer profile that seed-publish records. |
| `trustGateway` | `documents.gateway-config` and `documents.backend-trust`; gateway-keygen | The two documents hold the gateway's and the writers' trust settings. The signing key and public bundle are generated in-run (D3 ruling 2), so no input file can hold them. |

- **Effect.** s8-inputs is now version 5, and a version-4 manifest refuses as an unknown version. A manifest that still has one of the three refuses with its reason, `configurations.<name> is retired (D3 ruling 4)`, as `configurations.reader` does under decision 26.
- **Kept.** `lifecycleFault` and `capacity` stay hash-only, because no document covers them. The approved capacity record of section 8, from which the decision-24(d) capacity file is generated, is to replace `capacity`. `budget` and `localImageHelp` are read and checked.
- **Evidence** (pwsh 7.6 and Windows PowerShell 5.1, with CI's `CARGO_PROFILE_DEV_DEBUG` and `CARGO_PROFILE_TEST_DEBUG` set):
  - green: `qualify-disposable-writer.test.ps1`, 2148 checks on both shells;
  - red first: the new test against E4 `83a1dcf6`, made soft so every failure counts, fails 284 of 2046 checks, with 9 blocks throwing, on both shells. Every fixture is version 5, which E4 refuses, before any retired-record case runs;
  - mutants: 11 against the harness, all killed except the control (F00). One mutant leaves each record unretired, one still requires version 4, one accepts version 4 or 5, one matches the retired names in any case, one never checks the retired map, one reopens `configurations` to any name, one stops requiring `capacity`, and one still requires `writer`;
  - a fresh worktree of this commit: every HA PowerShell suite passes on pwsh, and the four suites CI runs on 5.1 pass there too (19 runs).

## 8. The writer-image capacity file (decision 24(d), design only)

- **Why.** Once S2's slice C2 wires S6 slice C into startup, every disposable-v1 writer start requires `--writer-image-capacity-file <json>` (schema `vlite.writer-image-capacity/1`, the shape in `dd009-s6-wiring.md` section 4.3), and startup refuses any drift from it. The coordinator asked for its generator to be designed into the driver now and implemented later (2026-12-02). Nothing in this section is implemented: `configurations.capacity` stays hash-only until then.
- **Rulings** (coordinator, 2026-12-02, on F2's open questions):
  - Q1, accepted: the generator refuses a measurement whose binary, OS or architecture differs from phase 1's, so a new candidate needs a new measurement.
  - Q2: the measurement comes from a read-only product probe that S2 builds in slice C2, run by phase 2 on the writers' volume spec (below). It replaces F2's option of a CR to S6 slice C, and its owner is S2.
- **F2d rulings** (coordinator, 2026-12-03; all five confirmed):
  1. The probe template: drv's admitted body is the probe's command line, started with no template override. Admission pins drv's `args` to the probe, and its `vlite-data` volume, mount and `resources` to the writers'. Later driver executions that need `/run/vlite` run as per-command step jobs (item 5, below).
  2. The gate: the probe waits only for Run's go.
  3. The create order: drv, w0, gw. The ruling named w1 too, before decision 35(h) deferred it.
  4. The volume fit: C + free_reserve ≤ min(the probe's available bytes, the per-replica ephemeral allotment for the writers' vCPUs). C must also meet 31(b) with the journal term: C ≥ U₀ + E + (S+1)·L + H + J. J is in the generator's check.
  5. C is an approved ceiling that must satisfy that bound, not the bound itself.
- **Item 5 rulings** (coordinator, 2026-12-03, on F2f's proposal):
  - Per-command jobs `vha-s8-R-drv-<step>` are approved, as new ARM writes in `vlite-ha-test-20261126` within the approved test scope, on seven conditions (below). Updating drv before each start is rejected.
  - The probe verb is confirmed: `vlite-server writer-image-probe --writer-image-root <dir>` (C2a `27fb9ac4`).
  - The writers' root as a direct child of `/data` is accepted as design. S2 owns the code.
  - J's form below is accepted as a conservative instance of J = n·ℓ + r·σ: n lines of at most ℓ bytes and r rotations, each writing a summary of at most σ bytes.
- **Job creation amendment** (coordinator ruling 2, 2026-12-04). The probe's drv job and every step job use section 1's bounded Failed-only create retry. `StartJob` requires the latest same-ID ledger attempt itself to be `Confirmed`, provisioned `Succeeded` and readback-matched, with its flushed one-start record. Earlier failed attempts cannot authorize a start. This does not retry executions or change the capacity-file design.
- **The parser it must satisfy.** S6 slice C1 parses the file in `src/server/writer_authority/image/capacity.rs`. C1′ `bd1b126f` has been on HA since batch 26, and C1″ `1cd33b88` (its review fixes, in batch 27) keeps the same fields and rules. The generator must produce exactly what that parser admits:
  - strict JSON, with no unknown or missing field, at most 16 KiB;
  - `schema` `vlite.writer-image-capacity/1` and `writer_profile` `disposable-v1`;
  - a `measurement_profile_id` of 1-128 characters from `A-Za-z0-9._-`;
  - `measurement_sha256` and `platform.binary_sha256` of 64 lowercase hex;
  - a `restore_envelope` of six fields: `max_database_bytes`, `max_bundle_bytes`, `max_replay_segment_bytes`, `max_restored_bytes`, `additional_peak_bytes` and `additional_peak_inodes`;
  - every number a u64, `budget_bytes` and `restore_envelope.additional_peak_inodes` above zero, and `max_restored_bytes` at least `max_database_bytes`.
  - The file's own SHA-256 becomes the S6 capacity-profile digest.
  - If C2 changes any of this, the generator follows C2's code, not this list.
- **What startup compares** (`check_platform`). Any difference refuses with "capacity platform drift":
  - `platform.os` with Rust's `std::env::consts::OS`, so `linux`;
  - `platform.architecture` with `std::env::consts::ARCH`, so `x86_64` for `linux/amd64`, not `amd64`;
  - `platform.filesystem` with the image root's statfs name, in the product's spelling: `ext4`, `xfs`, `tmpfs`, `overlay` or `btrfs`, and otherwise `0x` and the magic number in hex;
  - `platform.binary_sha256` with the SHA-256 of its own executable.

| Field | Source | When |
|---|---|---|
| `schema`, `writer_profile` | Constants | |
| `platform.binary_sha256` | An ACR run on the run ACR against the phase-1 digest, which hashes `/usr/local/bin/vlite-server` inside the image. The probe's value must equal it (Q1) | Phase 1, after the build; recorded in the image receipt |
| `platform.os`, `platform.architecture` | The receipt's platform, `linux/amd64`, mapped by a fixed table to `linux` and `x86_64`. Any other platform refuses, and so does a probe value that differs (Q1) | Phase 1 |
| `platform.filesystem` | The probe's observed value, on the writers' `/data` volume spec: an `EmptyDir` in the reused environment | Phase 2, before the writers |
| `measurement_sha256` | The SHA-256 of the probe's manifest bytes | Phase 2, before the writers |
| `measurement_profile_id` | The capacity record's approved ID | Input |
| `budget_bytes` (C) | The capacity record: an approved ceiling, never computed or adjusted (F2d ruling 5). The generator refuses it unless decision 31(b)'s bound, with J, holds for every scenario and it fits the probed volume (below) | Input, checked in phase 2 |
| `overhead_bytes` (H) | The capacity record's headroom. The generator refuses it below 2 × `MAX_LEDGER_BYTES`, 2 MiB | Input |
| `free_reserve_bytes`, `restore_envelope` | Copied from the capacity record, never computed or defaulted. The generator refuses an `additional_peak_bytes` below the permit's envelope (below) | Input |

- **The binary hash**, a new phase-1 step after `az acr repository show`:
  1. `az acr run --registry vhas8Racr --subscription <S8 subscription> --platform linux/amd64 --timeout 600 --no-logs --output json --file <task> /dev/null`.
     - `<task>` is a one-step ACR task that the harness writes in a private temporary directory: a `cmd` step on `vhas8Racr.azurecr.io/vlite-s8@<digest>`, with `entryPoint: sh`.
     - Its one argument prints one marker line: `VLITE_S8_BINARY_SHA256=` followed by the `sha256sum` of `/usr/local/bin/vlite-server`. The script assembles the marker at run time, so the literal marker never appears in the task text.
  2. `az acr task logs --registry vhas8Racr --run-id <run ID> --subscription <S8 subscription>`.
  - The `api` target is based on `debian:bookworm-slim`, so `sh` and `sha256sum` are present. The step runs the production image unchanged (20(b)) and creates no resource.
  - The run must have succeeded, and its log must hold exactly one marker line with 64 lowercase hex characters. Anything else refuses.
  - The image receipt (then version 3) records the run ID, the hash and the task file's SHA-256. `-Mode Plan` prints both commands, and `Assert-VLiteS8CommandScope` admits them for the run ACR only.
- **The capacity probe** (Q2), a new phase-2 step:
  - **What it is.** S2 builds it in slice C2, as the pool slice C2a frozen in `dd009-s2-c2-split.md`: `vlite-server writer-image-probe --writer-image-root <dir>`, a top-level verb (S2's agent decision 1, confirmed by the coordinator's item 5 rulings; C2a `27fb9ac4`). It prints one compact JSON line, schema `vlite.writer-image-measurement/1`. Its `platform` has exactly the capacity file's four keys, so the generator copies them, and its `volume` has `measured` (`root` or `parent`) and statvfs's total and available bytes and inodes. It writes nothing and reads no authority or environment. An error goes to stderr as one `{"error":…}` line, with exit 1. The generator follows C2a's code for the exact command and fields.
    - It runs before any writer exists, so its measurement never includes a ledger. The ledger and its temporary copy are budgeted by H alone (the coordinator's F2b ruling: the measurement excludes the ledger).
  - **Where.** Phase 2 runs it as one run-owned execution of the driver job, an approved resource (25(b)), with the run's image and the writers' volume spec: the `vlite-data` `EmptyDir` at `/data` and the writers' `--writer-image-root`. There is no exec. On a fresh `EmptyDir` that root doesn't exist yet. C2a then measures its parent (`"measured": "parent"`) and never creates the root, and it refuses `writer_image_root_unverified` if the parent is missing too.   So the root must be a direct child of `/data`, the mount point, as the fixture's `/data/writer-images` is. The coordinator accepted this as design (item 5 rulings), and S2 owns the code. Body admission admits any root under `/data` today. With the probe step, it tightens to a direct child, so a deeper root refuses offline instead of at the probe.
    - **When.** After the creates and before any writer exists, so the driver job is created first (section 1, phase 2's step 7; F2d ruling 3). It waits only for Run's go (F2d ruling 2): it uses no decision-23 verb, so it doesn't also wait for S5 slice E.
  - **It runs the job's own template.** An execution override can't express a volume: the Jobs Start API's template has only containers and init containers, and ACA documents that an override replaces the job's entire template. An override would drop `/data`, and the probe would measure the container's own filesystem. So the drv body's command line is the probe, and the start request sends no template. Body admission will then require drv's `args` to be exactly the probe's, its `vlite-data` volume and mount to equal the writers', and its `resources` to equal the writers', because ACA sizes a replica's ephemeral storage by its vCPUs (F2d ruling 1).
    - The same limit applies to every later driver execution that reads `/run/vlite`, the secret volume: an override would drop it. Those executions run as step jobs (below).
  - **Readout.** The collector reads the manifest from the execution's console log, as it reads the witnesses (20(c): `az containerapp job logs show` or the environment's Log Analytics). The log must hold exactly one line, the manifest, which must parse strictly to the schema with no unknown or missing field. Anything else refuses, and so does an execution that doesn't succeed within the job's `replicaTimeout`. The evidence keeps the line's exact bytes, and `measurement_sha256` is their SHA-256.
- **The probe's checks.**
  - Q1: the probe's `binary_sha256`, `os` and `architecture` must equal phase 1's, that is the image receipt's binary hash and the platform table's values. Any difference refuses. The `filesystem` is copied as observed.
  - The writers' own startup check stays the live verification, because each writer replica has its own `EmptyDir`, possibly on another node. A writer that serves has passed it. A drift refuses that start, and the run records INCOMPLETE and never edits the file.
  - The volume checks are below, with the admission inequalities.
- **Driver step jobs** (item 5; implemented offline in F2g, `s8-driver-steps.ps1`). Once drv's template is the probe, a driver command that reads `/run/vlite` can't run from it: an override replaces the whole template and can't express a volume. So each driver command line runs in its own job, `vha-s8-R-drv-<step>`: drv's admitted body, with `args` set to that step's command line. A start sends no template, so the execution runs exactly what was admitted. The seven conditions, and how the harness meets each:
  1. **Names** (`Get-VLiteS8StepJobName`). A step name is lowercase letters and digits in hyphen-separated words, and its job name must fit the Container Apps job grammar: 2-32 characters, lowercase letters, digits and hyphens, starting with a letter and ending alphanumeric. With `R`'s 12 characters, a step has at most 8. A step that can't fit refuses the plan, so ValidateInputs, `-Mode Plan` and both phases refuse it. A name is never truncated or hashed.
  2. **Lifecycle** (`Invoke-VLiteS8DriverStep`).
     - Each step job is in the plan, tagged with the run, at cleanup rank 1. Its step creates it just in time, through the ledgered create path (operation `create-job-drv-<step>`), from its admitted, hashed body. It is never updated.
     - It runs once. Its retry limit is drv's, 0. The ledger flushes `executionStatus: Dispatched` before the one start, and a step whose job is already in the ledger refuses to run, in this process or another.
     - The execution's name comes from the job's execution list, because a 202 start has no body. Its GETs continue until a terminal status (`Succeeded`, `Failed` or `Stopped`), for at most drv's `replicaTimeout` plus 300 seconds. A `Failed` execution is a result, not a stop: a refusal row expects one.
     - Then the job is deleted by exact ID at once, through cleanup's own delete path, and the step's output is read only after that. Rank-1 cleanup and the postflight absence check are backstops.
     - A step runs only once every slice-D2 resource and grant is `Confirmed`, and only in the process whose keygen material created every ledgered app and job. A step job that didn't end `Absent` stops every later step.
  3. **Unknown creates.** An unknown outcome is resolved only by an exact-name readback, compared with the admitted body: its markers, its tags and the body's projection. A mismatch stops the run as foreign, and the job stays `Unknown`, so cleanup refuses it and nothing deletes it. A readback that resolves as ours must also show `Succeeded` before the start.
  4. **Execution checks.** After the start, the execution's GET must show the admitted container: its name, image, command, args, env, cpu and memory. The execution's template has no volume mounts, so the job's own readback must equal the admitted body, the secret mount at `/run/vlite` included, right after the start and again after the execution. The execution is compared again at its end, and the job must show exactly that one execution, after the start and at the end. Any difference stops the run before the output is read, and the job stays `Confirmed` for the backstop cleanup.
     - Residual: a change reverted between two readbacks is undetectable.
  5. **Run-time values** (`$script:VLiteS8StepValueGrammars`). A value known only at run time, such as an earlier step's operation ID (32 lowercase hex, the product's `operation_id`), is a whole argument `<name>`, and the catalog names its grammar. Each value is admitted at its step, before any request, and recorded in the ledger's `stepValues`. A refused value is never echoed. Values are command-line arguments, which ARM returns in every readback, so they are never secret.
  6. **Capacity.** Section 1, phase 2's step 4: the consumption-core quota, with one step job at drv's cpu as the largest step concurrency, because a step deletes its job before it returns.
  7. **Tests.** Recording-mock tests against the fake ARM, with mutants (section 4, F2g).
  - **The safety rules** (`dd009-s8-safety.md`; the coordinator's ruling for F2g's rebase, 2026-12-03). A step job's create and delete are the main path's, so they carry its rules. The PUT sends `If-None-Match: *`, and the first confirmation needs `systemData` to prove a genuine create (F1). The DELETE follows a readback that must still show the recorded `createdAt`, and sends `If-Match` with that readback's ETag (F2). An accepted request's operation URL is journaled with its kind before its first poll, then polled to its end (F6, S1). A 409 or 412 marks the record foreign, and a foreign job is never started, adopted or deleted. A delete that a crash interrupted is reconciled by the next cleanup from the ledger file (F4, S3). The suite checks each on a step job, with mutants (section 4). If a Job's readback carries no ETag, as F2g's reading of the Jobs API says, its DELETE goes without `If-Match`; `dd009-s8-safety.md` records that residual.
  - **The catalog** (`$script:VLiteS8DriverSteps`; decision 35(h) ruling 3, coordinator, 2026-12-04). It binds the two drv steps the product has today; each transfer's `transfer-stage`, live C4 and `work` steps wait for item 8. A step may run only an offline verb (`authority`, `tenant-deployment` or `control-state`), never a server, the gateway, `gateway-keygen` or failover.
    - `seed`: `authority seed-publish --target-file /run/vlite/archive-target.json --installation-id <installation> --scope-id <scope> --archive-policy-file /run/vlite/archive-policy.json --staging-dir /data --seed-id <seed> --dimensions 8 --tenant-id <tenant> --approve-no-readers absent-v1`. This is the ABSENT seed (WP-B1, decision 32(b)), approved for no readers. It passes no shared key, because the account allows none. The seed ID is derived (`Get-VLiteS8SeedId`): the first 32 hex characters of SHA-256(`vlite.dd009-s8-seed-id/1|R`), so a retried run names the same seed. Phase 2 runs it after drv's grants' 600-second floor, and never reads its output (section 1, Phase 2, step 10).
    - `binding`: `tenant-deployment campaign-binding --tenant <tenant> --authority-target-file /run/vlite/archive-target.json --target-file /run/vlite/control-target.json --object <object> --admin-dir /admin`. This is S5's read-only, unaudited verb (2e6cbfee, HA batch 46). Phase 2 runs it after the seed, reads its four marker lines through the log channel and parses them as C4's product half (section 1, Phase 2, step 11).
    - **Values.** `installation` is 16 lowercase hex (`valid_installation`), `scope` follows `identity.scopeId`'s rule, `seed` and `tenant` are 32 lowercase hex (`is_hex`), and `object` follows `valid_object_name` without a slash. Each is admitted at its step from the run identity, the seed ID or the control object.
    - **Admission.** Only the seed passes `--dimensions`, and only 8, because it publishes the empty manifest and writes no vectors; a vector-writing row would take its dimension from an input. A step names no path except drv's projected files under `/run/vlite` and two directories: `/data` (drv's EmptyDir, the seed's staging) and `/admin` (the image's runtime stage; campaign-binding's admin directory).
    - **Drift guards** (qualify suite), against the product's source:
      - the allowed flags (`writer_authority.rs`, `tenant_provisioning/admin.rs`) and the required ones (`seed_publication.rs` `command`, admin.rs);
      - `ABSENT_V1`, `MAX_DIMENSIONS` and the empty, unencrypted seed (`SeedConfig::new`);
      - `valid_object_name`;
      - the Dockerfile's `/data` and `/admin` for uid 10001.
  - `Get-VLiteS8DriverStepCommands` lists one step's 17 commands: its 15 requests, with the main path's conditional headers on its PUT and its DELETE, and after each of them the operation polls an accepted request adds. `Assert-VLiteS8CommandScope` admits them, with a start only for the run's own step jobs. `-Mode Plan` prints the seed's and the binding's in phase 2's list (section 1, Phase 2); the driver slice adds the scenario steps'.
  - **Rejected: an update before each start.** The Jobs API's PUT and PATCH take no `If-Match` header, and a Job carries no `etag` (API 2026-07-01), so the update can't be ETag-conditioned. drv would also become mutable, with a new ledger operation for each update.
- **The capacity record.** The numbers the probe can't measure come from an approved input record that replaces the hash-only `configurations.capacity` (G12): `measurement_profile_id`, the budget C, the headroom H, the free reserve, the six-field restore envelope and the largest snapshot spool L. It is pinned by hash and listed in `approvals`. No fixture or test value is admitted (24(d): no defaults and no fixture profiles). So every test profile the product's own sources use refuses: each `measurement_profile_id` literal in a Rust source under `src` or `tests`, such as `test-profile.1` or `s2-fixture.1`, and `measured-profile`, an S6 `writer_profile` fixture in the image-quarantine tests. The module reads them from its checkout, so a new test profile refuses without an edit (`dd009-s8-capacity.md`).
- **The budget** (decision 31(b), binding; coordinator, 2026-12-02, with F2d ruling 4's journal term, 2026-12-03). The file must budget the retained snapshot spools and the work journal: C ≥ U₀ + E + (S+1)·L + H + J, in checked u64 arithmetic, with equality admitted and an overflow refused.
  - U₀, the restored image at start, is `max_restored_bytes`, because `restore_peak` refuses any larger restore.
  - E, the restore envelope, is what the permit reserves: `additional_peak_bytes`. The generator refuses it below 2(D+S_seg)+B+M, where D is `max_database_bytes`, S_seg `max_replay_segment_bytes`, B `max_bundle_bytes` and M `RESTORE_SPACE_MARGIN` (64 MiB, `cloud_backup.rs`). Otherwise a restore within those maxima would refuse at its own permit.
  - L, the largest snapshot spool (about the database's size), is the capacity record's value.
  - H is `overhead_bytes`, at least 2 × `MAX_LEDGER_BYTES`, which is 2 MiB (C1″ review finding F10): the ledger plus one temporary copy, because `write_ledger` writes `ledger.json.<nonce>.tmp`, then renames it over `ledger.json`.
  - C1″ measures U live, as a block walk of the whole image root that includes the ledger, the spools and leftover temporary files. So H is headroom, not fixed usage. This supersedes F2b's first design, which added the bound to a ledger-free fixed usage and so counted that usage twice.
  - S is the number of snapshot spools the scenario's writer volume retains (next bullet).
  - J is the attempt's work journal (decision 31(c); S3's reclamation design in `dd009-s3-admission.md`; C2b's journal in `dd009-s2-c2-split.md`). It is append-only and never reclaimed (24(j)): C2b never replaces, truncates or deletes any of its files, so it grows with the attempt.
    - Each snapshot adds at most 5 entries (reserve, settle, register, settle the uploads, reclaim) and each checkpoint 2, one per port call. S3 estimates about 300 B per entry, or about 1.3 MB a day at the policy's shortest intervals.
    - Each writer row declares its planned snapshots and checkpoints beside S, and the generator refuses a row without them.
    - C2b freezes the bounds, and the generator takes them from its pinned constants (below), never from values written here, so a later tightening carries through (item 5 rulings). An entry is one line of at most `MAX_LINE_BYTES`. A segment rotates once it holds `ENTRIES_PER_SEGMENT` lines, before a line would take it past `SEGMENT_MAX_BYTES`, and after a failed append, and each rotation first writes a summary of at most `SUMMARY_MAX_BYTES`.
    - So a segment holds at least k = min(`ENTRIES_PER_SEGMENT`, ⌊`SEGMENT_MAX_BYTES` / `MAX_LINE_BYTES`⌋) lines. For N = 5·snapshots + 2·checkpoints, the generator charges J = n·ℓ + r·σ, with ℓ = `MAX_LINE_BYTES`, σ = `SUMMARY_MAX_BYTES`, n = N lines and r = max(0, ⌈N/k⌉ − 1) rotations. A planned failed append adds one line and one rotation.
    - That charge is conservative, because each line and each summary counts at its maximum. A row with 10 snapshots and 60 checkpoints (N = 170) is charged 170·ℓ + (⌈170/k⌉ − 1)·σ, which is about 171 MiB at C2b's frozen values, against about 51 KB at S3's estimate. A tighter charge needs a per-item summary bound from C2b, which is a question for S2 when the generator is built.
- **S per scenario** (31(b)).
  - Every live or refusal row whose apps include w0 declares S and its planned snapshots and checkpoints (for J), and the generator refuses a row without them. It checks the bound for each row, so the row with the largest S and J sets the one file w0 gets.
  - Until decision 31(c) lands (S3), S counts every snapshot the writer takes in the scenario. After it, S is 1 plus the scenario's failed or unknown snapshots, because superseded confirmed spools are then reclaimed.
  - The rows gain S and those counts with the driver steps (section 2), and are re-derived when 31(c) lands.
- **The admission inequalities** (24(d), C1″'s `admit`), in checked arithmetic with equality allowed: U+R+P+H ≤ C, R+P+free_reserve ≤ the available bytes, and the reserved inodes plus the peak's ≤ the available inodes.
  - The budget bound above is the first at its worst case.
  - The other two depend on the live volume, so the writer checks them at every reservation. In phase 2, the generator checks them at the restore's permit (R = 0, P = E) against the probe's available bytes and inodes.
  - Available means statvfs's `f_bavail` and `f_favail`, as C1″ samples them (`capacity.rs`, `fstatvfs`). C2a's design reports exactly those, not `f_bfree` (its named mutant PM3).
  - The budget must also fit the probed volume (F2d ruling 4): C + free_reserve ≤ min(the probe's available bytes, the per-replica ephemeral storage for the writers' vCPUs).
    - ACA documents that storage per vCPU (0.25: 1 GiB; 0.5: 2 GiB; 1: 4 GiB; more: 8 GiB), and its API exposes it as `resources.ephemeralStorage`.
    - Container-scoped writes count against the same allotment.
    - statvfs on an `EmptyDir` may report the backing filesystem rather than the allotment, and what happens beyond the allotment is unverified (in Kubernetes it is an eviction, not a failed write).
  - What this means for sizing: with U₀ ≥ D (the parser's rule), L ≈ D and no segments or bundle, the bound is C ≥ (S+4)·D + M + H + J.
    - At 0.5 vCPU (2 GiB), that leaves (S+4)·D ≤ 1982 MiB − free_reserve − J.
    - So the campaign's database is at most about 396 MiB at S = 1 and 141 MiB at S = 10, less (free_reserve + J)/(S+4).
    - J's conservative charge counts: that row's charge, divided by S+4, comes off D, about 12 MiB at S = 10 with C2b's frozen values.
    - Larger campaigns need fewer retained spools (31(c)) or writers with more vCPUs.
- **Drift guards.** The harness pins `MAX_LEDGER_BYTES`, `RESTORE_SPACE_MARGIN` and C2b's journal constants (`ENTRIES_PER_SEGMENT`, `SEGMENT_MAX_BYTES`, `MAX_LINE_BYTES` and `SUMMARY_MAX_BYTES`), and checks them against their source constants once C2b lands, the way E4b guards the product's source order, so a changed bound fails the suite before any run.
- **Where it runs.** In phase 2, after the probe and before the writers, from the image receipt, the probe's manifest, the capacity record and the scenario table's S. ValidateInputs still refuses a bad capacity record before any Azure call. `-Mode Plan` prints the probe's start request, but not the file, which depends on the probe. The file's SHA-256 and bytes, which are not secret, go into the evidence.
- **How the writers get it.**
  - It is projected like the archive policy, as the secret `templates.ps1` names for it (proposed: `writer-image-capacity-g1`, at `/run/vlite/writer-image-capacity.json`).
  - Body admission requires `--writer-image-capacity-file` with that path in w0's arguments, and refuses it for gw and drv.
  - The writers' secret allowlist gains the name only when `templates.ps1`'s generation-1 set does (D3 ruling 1).
- **Evidence.** The probe execution's name and status, the manifest's bytes and SHA-256, the capacity record's SHA-256 and approval, the file's SHA-256 and bytes, the ACR run's ID and marker line, and each writer start's outcome: serving, or the drift refusal.
- **Tests when it is implemented**, red first, then mutants:
  - the generated bytes equal a golden file, and each of C1's rules refuses offline;
  - zero, two, malformed, upper-case or short marker lines refuse, and so does a failed run;
  - the platform table maps only `linux/amd64`;
  - a capacity record refuses when it is unapproved, carries a fixture value, or has a missing or extra field;
  - a probe manifest refuses with another schema, a missing or extra field, no line or a second one, or another binary, OS or architecture than phase 1's (Q1). So does a failed or timed-out execution;
  - the probe's start request carries no template. A drv body refuses with other `args`, another data volume or mount, or other `resources` than the writers'. Phase 2 creates drv first, and no writer before the file exists;
  - a writer body whose `--writer-image-root` is `/data` or deeper than a direct child of it refuses, so the probe never meets a root without a parent;
  - J's charge, with each line and summary at its maximum and k derived from the pinned constants: N = 5 per snapshot plus 2 per checkpoint, and no rotation at N = 0 or k, one at k + 1, and one more per planned failed append;
  - each term of 31(b)'s bound, J included: equality admitted, one byte more refused, and an overflowing sum refused. An `additional_peak_bytes` one byte below the permit's envelope refuses, and so does an `overhead_bytes` one byte below 2 MiB. A writer row without S or without its snapshot and checkpoint counts refuses, and the row with the largest S and J binds. The pinned `MAX_LEDGER_BYTES`, `RESTORE_SPACE_MARGIN` and journal bounds must equal their source constants;
  - the volume checks: equality admitted and one byte more refused, against the probe's available bytes and inodes and against each size in the allotment table, so C + free_reserve is bound by the smaller of the two;
  - a writer body without the flag, with another path or without the secret refuses, and so does a gw or drv body with it;
  - a drift guard checks that the field list and rules equal C2's parser, the way E4b guards the product's source order.

## Not done

- No slice made an Azure call (not even a read), dispatched CI or changed a PRD.
- No live inventory was taken. The originals and the `ME_` group are decision 20(e)'s, from the coordinator's read-only baseline at 2026-12-02T09:14:46Z, and phase 1 reads them again before its first create. Current quota, permissions and prices are unverified.
- The scenario driver, the capacity probe step and the capacity-file generator are not implemented (sections 2 and 8). The driver step jobs are implemented and tested offline (F2g, section 8), and their catalog binds the seed and binding steps (decision 35(h) ruling 3). The h-wiring slice runs both in phase 2, up to the checkpoint, which stops before the foundation packet: its Expected lacks three image facts that phase 2 has no source for (section 2). D9, the live packet and each transfer's steps are not wired; the transfers wait for item 8. The reader is absent by decision 32, and F2f dropped its footprint from the plan (section 2).
- Decision 33(d) blocks the second-transfer rows (S8-05, S8-06A, S8-08, S8-11 and S8-12), so the bootstrap is the only transfer S8 runs, and its suffix stays `Pending` (section 6, finding 12). The second writer w1, which a second transfer would start, is deferred with them by decision 35(h), and its footprint is dropped from the plan; CR-HA-R3 adds it back (section 2).
