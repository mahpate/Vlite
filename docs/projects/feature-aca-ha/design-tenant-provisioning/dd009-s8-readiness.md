# DD-009 S8 live-campaign readiness (offline)

- **Status: not ready for a live run.** This is the offline readiness report that coordinator decision 19 asked for, made under the user's delegation ("Don't stop untill HA is delivered, take your best judement in my absens for any approval"). No Azure call was made (not even a read), no CI was dispatched, and no code changed.
- **Inspected tree.** HA `mahpate-vlite-ha-continue` at `6aabf3fa8ffbf2a6ad9e71207af133241a9bb5ac`. Line numbers refer to that commit unless marked otherwise.
- **Protocol.** The S8 protocol is the pool report `94d8a25a:reports/dc400879937541a8a88bfce144083391/196991b7946a4608a816ec21d926151a.md`, written at base `6e03488d`. It exists only on `copilot/peer/devboxpool/dd-009-s8-live-qualification-protocol-de-196991b7946a4608a816ec21d926151a-a1`, not on HA. `P§n` cites its sections. D-S8-1 and D-S8-2 are at design PRD 2705-2715.
- **What exists today.** The landed harness (`0fd17bf3`, `b7bd0b76`) is an offline core: ValidateInputs and Plan, an exact-ID ledger, cleanup and postflight, all exercised against fake transports.
  - `-Mode Run` always refuses (`qualify-disposable-writer.ps1:686`).
  - There is no Azure transport (`:683`) and no create dispatcher (`:500`).
  - The server code the campaign would exercise is not on HA: S2, S3 slices (c) and (d), the S7 hook wiring and two-process test, the S6 wiring, CR-S5-1 and CR-S5-S2b.
- **How to read section 1.** It lists the sequence the campaign will run once those land. Steps the harness already enforces cite their code. Every Azure command is the proposed mapping onto existing CLI calls, mostly the ones `measure-gateway.ps1` already uses; none of them is executed by the harness today.

## 1. The live sequence

### Boundary, names and tags

- **Scope.**
  - Subscription `82506e98-9fdb-41f5-ab67-031005041a26` and resource group `vlite-ha-test-20261126` are hard-coded (`qualify-disposable-writer.ps1:41-43`).
  - The plan refuses any other pair (`:273-276`). Every transport request is pinned to that pair and needs an exact resource ID (`:377-386`).
- **Az calls.** Every `az` call carries `--subscription 82506e98-9fdb-41f5-ab67-031005041a26`, which is how `measure-gateway.ps1:345-348` builds its steps. The CLI default subscription is never used. Below, `<SUB>` stands for that value.
- **Shorthand.**
  - `ROOT` is `/subscriptions/82506e98-9fdb-41f5-ab67-031005041a26/resourceGroups/vlite-ha-test-20261126`.
  - `R` is the `runId` from `s8-inputs.json`: exactly 12 lowercase hex characters (`:172`).
  - The region is `westus2`, the region of the reused environment (design PRD 2996).
- **Tags.**
  - Every taggable temporary carries `vliteMeasurement=R`, `vliteMeasurementOwner=ha-harness` and `vliteMeasurementExpires=<createdAt + 1 day, yyyy-MM-ddTHH:mm:ssZ>` (`:352`, `:494-497`). The taggable temporaries are the apps, the job, the identities, the storage account and the registry.
  - Role assignments and blob containers have no tags. The ledger binds them by exact ID and parent.

### The planned temporaries

`New-VLiteS8Plan` accepts only these IDs (`:287-301`). Any other ID refuses the plan (`:303-320`).

| Ref | Resource | Exact ID | Tagged | Cleanup rank |
|---|---|---|---|---|
| app ×4 | Container apps for w0, w1, rd, gw | `ROOT/providers/Microsoft.App/containerApps/vha-s8-R-w0` (also `-w1`, `-rd`, `-gw`) | yes | 2 |
| job | Driver job | `ROOT/providers/Microsoft.App/jobs/vha-s8-R-drv` | yes | 1 |
| uami ×5 | User-assigned identities | `ROOT/providers/Microsoft.ManagedIdentity/userAssignedIdentities/vha-s8-R-id-w0` (also `-id-w1`, `-id-rd`, `-id-gw`, `-id-drv`) | yes | 3 |
| sa | Storage account | `ROOT/providers/Microsoft.Storage/storageAccounts/vhas8R` | yes | 6 (last) |
| ct ×5 | Blob containers | `ROOT/providers/Microsoft.Storage/storageAccounts/vhas8R/blobServices/default/containers/s8-data` (also `s8-authority`, `s8-pins`, `s8-control`, `s8-reader-control`) | no | 4 |
| acr | Registry, only with `infrastructure.registryApproval` | `ROOT/providers/Microsoft.ContainerRegistry/registries/vhas8Racr` | yes | 5 |
| ra | Role assignments | `<a ct or acr ID>/providers/Microsoft.Authorization/roleAssignments/<GUID fixed in s8-inputs>` | no | 0 (first) |

- **Grant rules** (`:321-338`).
  - A grant's scope must be one planned container or the planned registry.
  - Its principal must be a GUID.
  - Its role definition must be `/subscriptions/<SUB>/providers/Microsoft.Authorization/roleDefinitions/<GUID>`.
  - Each grant needs a `conditionSha256`.
- **Limits.**
  - At most 12 top-level resources are created, or 11 without the registry.
  - Nothing else is created: no environment, Log Analytics workspace, VNet, NSG, file share or environment storage binding.
  - A plan entry that names an original refuses (`:312`).
- **Cleanup ranks.** The ranks follow the order in `Remove-VLiteS8Run` (`:600-608`).

### Ledger rule for every create (steps 2-6)

1. The ID must be plan-owned and not an original (`Get-VLiteS8OwnedEntry`, `:457-462`). A container or grant also needs its parent already `Confirmed` in the ledger (`:471-479`).
2. GetExact must report `Absent` and settled (`:480-483`). Proposed command: `az resource show --ids <ID> --subscription <SUB>`. For a grant, use `az rest --method get --uri "https://management.azure.com<assignment ID>?api-version=2022-04-01"`.
3. The intent is flushed to a durable ledger outside the checkout before dispatch (`:498`); without a flush callback the call throws (`:466`). The intent carries `result=Planned`, the expected tags and the desired body's SHA-256.
4. The create is dispatched once and never retried, because `az containerapp create` is not create-only (design PRD 3049).
5. `Resolve-VLiteS8Operation` (`:505-536`) checks the readback's operation ID, plan hash, body hash and tags (`:519-523`).
   - If they match, the entry becomes `Confirmed`.
   - Anything else becomes `Unknown`. An `Unknown` entry is never cleaned up, because a GET 404 cannot exclude a delayed create.

### Steps

**Step 0. Offline admission (zero Azure calls).**
- Commands (present today):
  - `git rev-parse --verify HEAD` and `git status --porcelain --untracked-files=all`, run by `Get-VLiteS8LocalState` (`:79-82`). The checkout must be clean and at `candidateSha`.
  - `pwsh -NoProfile -File deploy/azure-container-apps/ha/qualify-disposable-writer.ps1 -Mode ValidateInputs -Manifest <outside the checkout>/s8-inputs.json`. The result is `S8_INPUTS_VALID`, or else exit 1 with `S8_REFUSED`, `qualification=INCOMPLETE`, `azureCalls=0` and the reasons (`:682-720`).
  - The same command with `-Mode Plan` prints `S8_PLAN` and the canonical plan with its `planSha256`.
  - Offline, with no Azure call: run image I and capture `vlite-server --help` for `configurations.localImageHelp`.
- Creates: nothing.
- Evidence:
  - `input/`: the frozen `s8-inputs.json`, approvals and the originals allowlist;
  - the Plan output;
  - `provenance/`: image provenance, the collector hash and the help text.
- Cleanup: none.

**Step 1. Read-only baseline** (`Read-VLiteS8Baseline`, `:399-455`).
- Proposed commands (the Inventory transport is NOT PRESENT):
  - `az account show --subscription <SUB>` for context only; no token is retained.
  - `az resource list --resource-group vlite-ha-test-20261126 --subscription <SUB>`.
  - `az containerapp env show --ids <each original managedEnvironments ID> --query properties.infrastructureResourceGroup --subscription <SUB>`, then `az group show --name <that group> --subscription <SUB>`. This scopes the `ME_` check to this group's environments (gap G9).
  - `az role assignment list --all --subscription <SUB>`. Keep scopes at or under `ROOT`, and list inherited scopes separately (G9).
  - `az rest --method get --uri "https://management.azure.com<environment ID>/httpRouteConfigs?api-version=2026-07-01"`, the existing collector's call (`route-inventory-collection.ps1:133`).
- What must hold. Otherwise the result is `S8_REFUSED` and nothing is created.
  - **Seven originals**, matched exactly by ID, type and name (`Assert-VLiteS8Originals`, `:84-107`):
    - by type: one `Microsoft.App/containerApps`, two `Microsoft.App/managedEnvironments`, two `Microsoft.Network/networkSecurityGroups`, one `Microsoft.Network/virtualNetworks` and one `Microsoft.OperationalInsights/workspaces`;
    - the repository records only two of the names: VNet `vlitehaqualvnet1128`, and environment `vlite-ha-qual-env-20261128`, which is the one `environmentId` the plan may reuse (design PRD 2996; `:250-253`);
    - the other five names, and the baseline `ME_` group's name, must come from the reviewed allowlist in `s8-inputs.json` (G13).
  - No resource or group carries a `vliteMeasurement` tag (`:417-421`).
  - Exactly one `ME_` group exists, and it equals `infrastructure.managedGroupId` (`:424-428`).
  - No role assignment is scoped at or under `ROOT` (`:442`). Above `ROOT`, only subscription or root scopes are accepted (`:445`).
  - There are no environment HTTP routes and no shared references, and the safety projection is not empty (`:448-452`).
- Creates: nothing.
- Evidence: `baseline/`, holding the complete inventories, request IDs, API versions, and the detached snapshot that cleanup compares against.
- Cleanup: none.

**Step 2. Image.**
- Option A, which the protocol prefers (P§4): an already approved `repository@sha256:<64 hex>` image for `linux/amd64`, with provenance. Nothing is created.
- Option B, only with `registryApproval`. Proposed commands, following `measure-gateway.ps1:357-374`:
  - `az acr check-name --name vhas8Racr --subscription <SUB>`
  - `az acr create --name vhas8Racr --resource-group vlite-ha-test-20261126 --sku Basic --admin-enabled false --tags <the three tags> --subscription <SUB>`
  - `az acr run --registry vhas8Racr --timeout 7200 --no-logs --file <S8 task file, NOT PRESENT> --set revision=<C> <checkout> --subscription <SUB>`
  - `az acr repository show --name vhas8Racr --image <repository>:<C> --subscription <SUB>`, which returns the digest `sha256:<64 hex>`. The digest is checked as at `measure-gateway.ps1:1099-1100`.
- The image must be built with `--features server,ha-fault-barriers` (D-S8-1). No Dockerfile target or ACR task does that today, and Option B conflicts with offline admission (G7).
- Creates: `acr` (Option B only).
- Evidence: the digest, the ACR run ID and the build-context SHA-256 (`image.buildContextSha256`).
- Cleanup: rank 5, `az resource delete --ids ROOT/providers/Microsoft.ContainerRegistry/registries/vhas8Racr --subscription <SUB>`.

**Step 3. Identities.**
- Command, for each role `w0`, `w1`, `rd`, `gw`, `drv`: `az identity create --name vha-s8-R-id-<role> --resource-group vlite-ha-test-20261126 --location westus2 --tags <the three tags> --subscription <SUB>`. This follows the pattern of `measure-gateway.ps1:375-377`.
- Creates: `uami` ×5.
- Evidence: each principal ID and client ID, recorded in the ledger.
- Cleanup: rank 3.

**Step 4. Storage.**
- Commands:
  - `az storage account check-name --name vhas8R --subscription <SUB>`
  - `az storage account create --name vhas8R --resource-group vlite-ha-test-20261126 --location westus2 --sku Standard_ZRS --kind StorageV2 --allow-shared-key-access false --allow-blob-public-access false --min-tls-version TLS1_2 --https-only true --tags <the three tags> --subscription <SUB>`. This is `measure-gateway.ps1:382-385` with zone-redundant storage from P§4.
  - For each of `s8-data`, `s8-authority`, `s8-pins`, `s8-control` and `s8-reader-control`: `az storage container-rm create --storage-account vhas8R --resource-group vlite-ha-test-20261126 --name <container> --subscription <SUB>`. This is an ARM call that needs no account key (`measure-gateway.ps1:386-388`).
- Creates: `sa`, and `ct` ×5.
- Cleanup: the containers at rank 4, the account at rank 6.

**Step 5. Grants.**
- Command: `az role assignment create --name <GUID> --assignee-object-id <principal> --assignee-principal-type ServicePrincipal --role <roleDefinitionId> --scope <container or registry ID> [--condition <expr> --condition-version 2.0] --subscription <SUB>`. This is `measure-gateway.ps1:378-381` plus the fixed name and the condition.
- Proposed rights (P§4):

  | Identity | Role | Scope |
  |---|---|---|
  | w0, w1 | Storage Blob Data Contributor | `s8-data`, `s8-authority` |
  | rd | Storage Blob Data Reader | `s8-data`, `s8-authority`, `s8-reader-control` |
  | rd | An existing approved conditioned pin-write role (none is approved, and the plan cannot create role definitions) | `s8-pins` only |
  | gw | Storage Blob Data Reader | `s8-control` |
  | drv | Only what its reviewed procedure needs | the control and fixture scopes |
  | each app identity | AcrPull | `vhas8Racr`, with Option B only |

- Creates: one `ra` per grant.
- Cleanup: rank 0, `az role assignment delete --ids <assignment ID> --subscription <SUB>`.

**Step 6. Apps and the driver job.**
- Render the bodies with the landed templates:
  - `New-VLiteHaWriterTemplate` (`templates.ps1:678`), once for w0 and once for w1, with:
    - `WriterProfile='disposable-v1'` and `WriterImageRoot='/data/writer-images'`;
    - `AuthorityTarget` and `ArchiveTarget` naming `vhas8R` and its containers, with managed-identity auth;
    - `WriterMaxUnarchivedCommits` and `WriterMaxUnarchivedBytes` from the inputs.
  - `New-VLiteHaReaderTemplate` (`:689`) and `New-VLiteHaGatewayTemplate` (`:667`).
  - The job manifest has no renderer (NOT PRESENT).
- What the writer template renders:
  - Arguments: `--writer-profile disposable-v1 --writer-image-root /data/writer-images --serve-mode writer --bind 0.0.0.0:8080 --allow-remote --gateway-trust-file /run/vlite/trust.json --durability full --authority-target-file /run/vlite/archive-target.json --archive-policy-file /run/vlite/archive-policy.json` (`:511-517`).
  - Volumes: the Secret projection at `/run/vlite`, and the `vlite-data` EmptyDir at `/data` (`:582-587`).
  - Scaling and ingress: one replica minimum and maximum, internal ingress.
  - Environment: the original `vlite-ha-qual-env-20261128`, reused unchanged.
- Commands:
  - `az containerapp create --name vha-s8-R-<w0|w1|rd|gw> --resource-group vlite-ha-test-20261126 --yaml <rendered body plus the three measurement tags> --subscription <SUB>`
  - `az containerapp job create --name vha-s8-R-drv --resource-group vlite-ha-test-20261126 --yaml <driver manifest> --subscription <SUB>`
- Creates: `app` ×4 and `job`.
- Evidence, for S8-01 and S8-02:
  - app, revision, replica and container identity;
  - the allowlisted projections of template, mounts and environment-variable names;
  - image digest equality.
- Cleanup: the job at rank 1, the apps at rank 2.

**Step 7. Scenarios S8-01 to S8-14** (P§5).
- `-Mode Run` refuses today with `scenario driver not implemented (needs S2-S7 barrier interface)` (`:686`, `:715`).
- Barrier control:
  - The commands are the S7 hook core's `go`, `wait-attempt`, `arm`, `continue`, `wait-arrival`, `release`, `disarm`, `archive-trigger`, `prepare-transfer`, `park` and `unpark`, on its eleven barrier names (`dd009-s7-hook-core.md`).
  - How the driver reaches them on ACA is open (G5).
- Driver job:
  - `az containerapp job start --name vha-s8-R-drv ...` once per staged operation. A start with an ambiguous outcome is never replayed.
  - `az containerapp job execution show`.
  - Logs through `az containerapp job logs show` and the Log Analytics query pattern (`measure-gateway.ps1:349-356`).
- Creates: nothing outside the plan. The only new objects are blobs inside the run containers.
- Evidence:
  - `trials/<case>/<n>/`: the barrier journal; authority records before and after; content and acknowledgement journals; attempt witnesses; disk, memory and time samples; loss reports.
  - Budget samples for `Test-VLiteS8Budget`.
  - The seven gate envelopes, each with `observation.s8Binding` and `rawEvidence`, for `Test-VLiteS8Evidence` (`s8-disposable-writer-evidence.ps1:130-246`).
  - `raw-manifest.sha256`, `manifest.sha256` and `summary.json`.
  - The best result the validator can return is `qualification='INCOMPLETE'` (`:245`).

**Step 8. Export and cleanup preconditions** (`Remove-VLiteS8Run`, `:540-598`).
- The controller must supply trusted observations bound to `planSha256`: `evidenceExported`, `processesStopped`, `handlesClosed`, `pinsSettled`, `operationsSettled` and `evidenceManifestSha256` (`:540-546`).
- Every ledger entry must be `Confirmed` or `Absent`. None may be `Dispatched` or `Unknown` (`:547-554`).
- A fresh inventory must match the baseline:
  - the originals, by ID, type and name, with no measurement tag;
  - the safety projection;
  - the one `ME_` group;
  - no routes and no shared references.
- Any foreign resource or grant stops the cleanup and is left untouched.

**Step 9. Exact-ID cleanup** (`:599-655`).
- Order: role assignments, then the job, apps, identities, containers, registry, and finally the storage account.
- For each entry:
  1. Every dependent must be confirmed `Absent` by GetExact.
  2. The readback must resolve to `Confirmed`.
  3. Persist `cleanupState=Dispatched`.
  4. DeleteExact.
  5. GetExact must report `Absent`.
  6. Persist `result=Absent`, `cleanupState=Confirmed` and the receipt hash.
  - Any failure persists `Unknown` and stops the cleanup.
- Proposed commands:
  - `az role assignment delete --ids <assignment ID> --subscription <SUB>`;
  - `az resource delete --ids <exact ID> --subscription <SUB>` for the job, apps, identities, containers, registry and account;
  - GetExact as in the ledger rule.
- Never: delete by tag or query, delete the group, or touch an original or the `ME_` group.

**Step 10. Postflight** (`Test-VLiteS8Postflight`, `:657-680`), run from an independent read-only session.
- Every ledger entry is `Absent` with `cleanupState=Confirmed`, and GetExact reports every planned resource and grant `Absent`.
- `Read-VLiteS8Baseline` runs again, and the safety projection must be byte-equal to the baseline. It checks:
  - `az resource list --resource-group vlite-ha-test-20261126 --subscription <SUB>` returns exactly the frozen originals: **7 resources**;
  - no resource or group is tagged `vliteMeasurement`: **0 tagged**;
  - the environments' infrastructure groups are exactly the frozen baseline group: **1 `ME_` group**;
  - `az role assignment list --all --subscription <SUB>`, with scopes compared case-insensitively, shows none at or under `ROOT`: **0 role assignments**;
  - no environment HTTP routes and no shared references.
- Expected end state: `7 resources / 0 tagged / 1 ME_ group / 0 role assignments`.

## 2. What each step needs that is not on HA

| Step | Not on HA `6aabf3fa` | Interface it relies on | Suggested owner |
|---|---|---|---|
| 0 (S1) | `s8-inputs` mappings for the S1 artifacts `property` and `interleavings`, with tests and failing-first records (`:194-239`). | The design PRD's frozen identity and ordering contract. | Coordinator (input mapping only). |
| 0 (S2) | Everything. `git grep` at `6aabf3fa` finds none of the following in `src/` or `tests/`: `--writer-profile`, `--writer-image-root`, `VLITE_WRITER_PROFILE`, `PreparedImage`, the attempt root and witnesses, `writer_image_*`. | `dd009-s2-interface.md` sections 1 and 4-10. | S2 session `0abc5f6b` (decision 15). |
| 0 (S3) | Slice (c), the engine meter: `src/lib.rs:946-972` holds only the `CommitRefusal` type, and nothing installs a meter. Slice (d), the runtime's cut and `SnapshotReceipt`: `cut_snapshot` and `confirm_snapshot` (`writer_fence.rs:240-268`) are called only from tests, so a real disposable writer would never open its latch. Slices (f) and (g). CR-S3-1 startup wiring. | `dd009-s3-admission.md` (a)-(g), D-S8-2. | S3 child `c53ed173` for (c)-(g); S2 session for CR-S3-1. |
| 0 (S4) | The strict reader is landed (`reader_apply/strict.rs:37`, `reader_apply/follower.rs:45`), but the template's `reader.json` cannot carry `enrollment_target` (G11). CR-S4-1 and CR-S4-2 are paused. | `EnrollmentTarget`, schema `vlite.reader-enrollment/1` (`strict.rs:64`). | S4 owner with the template owner. |
| 0 (S5) | Steps 7-10. CR-S5-1 (`NoManagedTargets` is still in production). CR-S5-S2b, `authority init --writer-profile disposable-v1`, has no reference anywhere at `6aabf3fa`. CR-S5-L1 to L5. | `dd009-s5-prefix.md`; design PRD decisions 4, 6 and 13. | S5 child `228c76b3`; the paused CRs need reassignment. |
| 0 (S6) | Every handoff (H-S2 to H-S8, H-Integrator). The module has no production caller. | `dd009-s6-quarantine.md`, "Change requests". | Integrator. |
| 0 (S7) | The five wiring snippets: `src/` contains no `start_ha_control`, `park_ha_shutdown` or `poll_ha_archive`, and no non-test `announce_attempt` call site. The two-process test `tests/ha_disposable_writer_azurite.rs`. An image built with `ha-fault-barriers`. The template part is landed (171 refusals, section 4). | `dd009-s7-hook-core.md`, D-S8-1. | S2 session for the wiring (decision 15); S7 pool owner for the two-process test. |
| 0 (test hook) | A reviewed seam for `testHook {isolated: true, productionMutation: false, mintsStoppedProof: false}` (`:244`). The hook core is the candidate. | The hook core's "Transfer safety boundary". | Coordinator review. |
| 1 | The Inventory transport (`:3`, `:683`) and its scope rules (G9). | The harness transport contract (`:25-31`). | S8 harness owner. |
| 2 | A build target or ACR task with `ha-fault-barriers`, and a digest path compatible with offline admission (G7). | D-S8-1; the `image.*` inputs (`:177-182`). | Build owner, plus a coordinator decision. |
| 3-6 | A create dispatcher, plus durable flush and persist callbacks (`:500`); the measurement-tag merge (G8); the driver job manifest. `deploy.ps1` stays production-only: it still refuses disposable input at `Required HA input: ShareName` (`dd009-s7-template.md`). | The ledger schema (`:484-497`). | S8 harness owner. |
| 7 | The scenario driver and collector (`s8-disposable-writer-driver.ps1`, P§8); the control path into ACA (G5); attempt witnesses on ACA (G6); fresh install (G4). | The S7 control protocol; S2 section 7. | S8 driver owner, after S2 and S7. |
| 8-10 | Implemented, but only against fakes. Needs the real transport and a CLI entry: there is no `-Mode Postflight` (`:36`). | `Remove-VLiteS8Run`, `Test-VLiteS8Postflight`. | S8 harness owner. |

## 3. Gaps and contradictions with the frozen interfaces

**G1. A zero budget is refused (contradiction).**
- The other components accept zero:
  - D-S8-2 approves an explicit zero budget (design PRD 2715);
  - S3 (a) accepts `(0,0)`;
  - the S7 template renders zero.
- The harness rejects it twice:
  - `Test-VLiteS8Inputs` requires every `limits` value to be positive (`qualify-disposable-writer.ps1:258-266`).
  - `Test-VLiteS8Budget` refuses `Bc` or `Bb` of zero or less (`s8-disposable-writer-evidence.ps1:263`). It also demands at least one sample where both reservations are positive (`:270`), which a zero budget never produces.
- The names differ across layers: `limits.commitBudget` and `byteBudget` in the harness, `WriterMaxUnarchivedCommits` and `Bytes` in the template, and `disposable_writer.max_unarchived_commits` and `bytes` in the policy. Nothing checks that the limits equal the rendered `archive-policy.json`.
- Owner: S8 harness owner. Allow zero for the two budget limits, and add a zero-budget trial rule: every write refused with `writer_unarchived_budget_exceeded`, and `U = R = 0` throughout. Bind `limits` to the policy bytes recorded in `configurations.budget`.

**G2. The S2 flags are not required.**
- `Test-VLiteS8Inputs` checks only the five pre-S2 flags (`:185-187`).
- S2 section 1 adds `--writer-profile` and `--writer-image-root` and freezes their help text, which S7 matches exactly.
- Effect: an image without S2 passes the flag gate.
- Owner: S8 harness owner. Require both flags and the exact help line.

**G3. Profile identity.**
- The harness requires an S2 artifact named `profileDescriptor` (`:197`) and binds `identity.profileSha256` to a `configurations.profile` file (`:193`).
- The interfaces put the profile elsewhere:
  - S2 section 2 (`profile.json`) is OPEN and outside S2 (decision 16c, design PRD 2751-2754);
  - per the coordinator, the profile will be written by `authority init --writer-profile disposable-v1` (CR-S5-S2b, not on HA).
- Effect: S2 cannot supply `profileDescriptor`, so ValidateInputs cannot pass as written.
- Owner: the S5 and S2 owners for CR-S5-S2b. The S8 harness owner then re-points `profileDescriptor` and `identity.profileSha256` at the profile in the authority record, or at the CR-S5-1 record if that is chosen.

**G4. Fresh install.**
- S2 sections 3 and 11 provide no fresh-install path: a disposable writer with no base refuses with `writer_image_base_missing`.
- The template refuses `InitializeTenant` (`templates.ps1:242`).
- The protocol's S8-03 needs one approved first install.
- Effect: S8-03 cannot pass, and every other case needs a base published some other way.
- Owner: a coordinator decision, then S2 and S5. The recorded owner leaning is to publish the verified seed as an E=1 HA set, then `prepare_transfer` it to E=2.

**G5. Barrier control on ACA.**
- How the hook core works:
  - it listens on `127.0.0.1:0` and announces `CONTROL_READY <port>` only on stdout;
  - it needs a `VLITE_HA_CONTROL` capability file that is regular, single-link, owned by the effective UID and exactly mode 0600;
  - it exits if `go` doesn't arrive within 30 seconds;
  - on non-Unix platforms it fails closed.
- Why the plan can't reach it:
  - the plan's driver is a separate ACA job (`vha-s8-R-drv`) in another replica, so it can neither reach the writer's loopback nor read the writer's stdout;
  - the writer template sets no `VLITE_HA_CONTROL` (`templates.ps1:474-620`), so the hooks stay disabled.
- Effect: no barrier, archive trigger or transfer can be driven live, so S8-04 to S8-10 and S8-13 cannot run.
- Owner: the S7 hook-core owner with the S8 driver owner, plus a coordinator decision on the relay. One option is an in-replica supervisor: it is the parent process of `vlite-server` in the same container, creates the capability file, reads `CONTROL_READY`, and relays an authenticated channel to the driver.

**G6. Attempt witnesses on ACA.**
- Per S2 section 7 and decision 16b, `receipt.json`, `quarantine.json` and `image.json` are read through an offline typed reader, with no network route. On ACA they sit in the replica's EmptyDir under `/data/writer-images/<fp>/e-<E>/a-<nonce>/`.
- Every envelope's `s8Binding` must carry `replicaId`, `attemptId`, `E` and `head` (`s8-disposable-writer-evidence.ps1:219-221`).
- Available read paths:
  - ACA exec is the only proven live path, and it was shown once, on a disposable BusyBox app (design PRD 3119);
  - the S7 stderr journal carries the announced site (tenant, nonce, E) but not the receipt.
- Owner: a coordinator decision (an exec-based collector, or journal-only identity plus an offline copy after the run), then the S8 collector owner.

**G7. Image path.**
- ValidateInputs needs `image.reference` as a `linux/amd64` digest with a provenance record before any Azure call (`:177-182`; P§3). But a digest built in the run registry can't be in those inputs:
  - the only registry the plan can own is `vhas8Racr` (`:299-301`);
  - its create needs a fresh absence observation (`:480-483`);
  - so the registry can't exist, or hold an image, before the inputs are validated.
- An existing registry outside the group would need an AcrPull grant outside the plan. Grants may target only run containers or the run registry (`:325-330`).
- No Dockerfile target or ACR task builds `ha-fault-barriers`:
  - the `build` target's feature list (`Dockerfile:63`) omits it;
  - `gateway-build.yaml` builds only `gateway-measure`;
  - D-S8-1 says the feature never ships in a release or published image.
- Owner: a coordinator decision, plus the build owner for a test-only Dockerfile target. One possible design is a two-phase campaign:
  1. An approved preparation step creates `vhas8Racr` and builds the test image from C.
  2. The inputs are then frozen with that digest, and the ledger records the registry as a preexisting run-owned resource. This needs a harness change.

**G8. The rendered apps lack the measurement tags.**
- The ledger expects the three `vliteMeasurement*` tags on the apps, job, identities, account and registry (`:494-497`). `Resolve-VLiteS8Operation` refuses a readback without them (`:519-523`).
- `New-VLiteHaAppTemplate` emits only `vliteHaDeployment`, `vliteHaRole`, `vliteHaProduction` and `vliteHaStorage` (`templates.ps1:603-608`).
- Effect: every app would resolve as foreign.
- Owner: S8 harness owner. Merge the three tags into the rendered body before hashing `desiredBodySha256`. No template change is needed.

**G9. Inventory scope is undefined.**
- `Read-VLiteS8Baseline` refuses any assignment scope above the group other than the subscription or `/` (`:444-446`), and refuses a second `ME_*` group (`:424-428`).
- Both are likely to trip in this tenant:
  - inherited management-group assignments are probable;
  - a subscription-wide `az group list` would also return unrelated `ME_` groups.
- The transport contract (`:25-27`) doesn't say which assignments or groups an Inventory returns.
- Owner: S8 harness owner.
  - Assignments: those at or under `ROOT`, plus a separate inherited list in which management-group scopes are allowed.
  - Groups: `vlite-ha-test-20261126` plus each original environment's `infrastructureResourceGroup`.

**G10. Live transport, creates and CLI.**
- "No live transport exists" (`:3`), and the default transport throws (`:683`).
- There is no create dispatcher (`:500`). The intent always records `requestMethod='PUT'` (`:490`).
- The modes are ValidateInputs, Plan and Run only (`:36`), while P§8 also proposes `Postflight`.
- Owner: S8 harness owner.

**G11. The strict reader and reader pins can't be rendered.**
- S4 strict enrollment needs `enrollment_target`: `EnrollmentTarget` (`reader_apply/strict.rs:37`, schema at `:64`), read through `follower.rs:45`.
- `New-VLiteHaReaderApplyConfig` can't express it. It emits only `target_file`, `follower_dir`, `capacity_bytes` (capped at 1 GiB, `templates.ps1:175`), `staleness_bound_ms`, `poll_interval_ms` and `isolated_pins` (`:189-196`).
- Pin writes need an approved conditioned role. `New-VLiteHaReaderStorageGrants` (`:733`) proposes a role definition, which the plan, limited to the resource group, cannot create.
- Effect: S8-09 cannot run from the templates.
- Owner: the S4 owner (CR-S4-1) and the template owner, plus a coordinator decision on an existing approved pin role.

**G12. Capacity input.**
- S2 section 11 leaves the name of the measured-capacity input OPEN.
- The harness requires `limits.reserveBytes` and `configurations.capacity` (`:190`, `:258`), but neither the template nor S2 consumes them, and S6 capacity admission is unwired.
- Effect: S8-11 has no enforcement to measure.
- Owner: the S2 owner for the name, and the integrator for the S6 capacity wiring.

**G13. The seven originals and the `ME_` group are not recorded.**
- The repository records only VNet `vlitehaqualvnet1128` and environment `vlite-ha-qual-env-20261128` (design PRD 2996).
- `ME_vlite-meas-t26-env_vlite-ha-test-20261126_westus2` (`measure-gateway.test.ps1:543`) is a fixture for a group the gateway run would own, not the baseline group.
- Owner: the coordinator. One reviewed read-only inventory under the delegation would freeze the allowlist. It needs Azure reads, so it was out of scope here.

**Consistent, no gap:**
- the mounts: the `/data` EmptyDir, the root `/data/writer-images` beneath it, and secrets at `/run/vlite`;
- the writer arguments against S2 section 1: no positional path, no `--create-if-missing`, `--durability full`, no `--grpc-bind`;
- the drill and retention rules (decision 12b) in both the policy and the template;
- the policy's `disposable_writer.max_unarchived_*` fields;
- the receipt and quarantine file names in S2 section 4 and the S6 H-S2 handoff;
- the subscription and resource-group pinning.

## 4. Offline suites at HA `6aabf3fa`

- **Commands.** These mirror `ci.yml:564-574`: `& <shell> -NoProfile -NonInteractive -ExecutionPolicy Bypass -File <suite>`, run from the root of a fresh detached worktree at `6aabf3fa`.
- **Shells.**
  - pwsh 7.6.10 ran every suite.
  - Windows PowerShell 5.1.26100.9711 ran only the two S8 suites, as the `ha-powershell` job does (`ci.yml:567-569`). `disposable-writer-template.test.ps1` and `test.ps1` require 7.2.
- **Isolation.** All suites use fake or recording transports, and none contacts Azure.

| Suite | Script under test | Shell | Exit | Exact count | Seconds |
|---|---|---|---|---|---:|
| `qualify-disposable-writer.test.ps1` | `qualify-disposable-writer.ps1` | pwsh | 0 | 155 checks passed | 14.4 |
| `qualify-disposable-writer.test.ps1` | `qualify-disposable-writer.ps1` | powershell.exe 5.1 | 0 | 155 checks passed | 15.4 |
| `s8-disposable-writer-evidence.test.ps1` | `s8-disposable-writer-evidence.ps1` | pwsh | 0 | 42 checks passed | 4.6 |
| `s8-disposable-writer-evidence.test.ps1` | `s8-disposable-writer-evidence.ps1` | powershell.exe 5.1 | 0 | 42 checks passed | 15.7 |
| `disposable-writer-template.test.ps1` | `templates.ps1`, disposable branch, via `deploy.ps1` | pwsh | 0 | 171 refusals; zero Azure dispatches | 23.1 |
| `test.ps1` | `templates.ps1` and `deploy.ps1` (legacy branch, recording mock) | pwsh | 0 | no printed count; 205,441 `Assert` and 242 `Assert-Throws` calls | 36.5 |
| `measure-gateway.test.ps1` | `measure-gateway.ps1`, including the ACR build path | pwsh | 0 | no printed count; 13,334 `Assert` and 53 `Assert-Throws` calls | 44.5 |

- **How the two suites without a printed count were counted.** Each was run a second time, unmodified, under `Set-PSBreakpoint -Command Assert, Assert-Throws -Action { <count> }`.
  - The counts are calls to each suite's own helpers; no production script defines either name.
  - `Assert` calls include those made inside other helpers.
  - Both counted runs printed their normal pass line.
- **Earlier records.** The counts match the coordinator's decision-5 record (155 + 42 checks) and the follow-up in `dd009-s7-template.md` (171 refusals).

## 5. Tool-build inputs outside the command (ruling (b))

- **Ruling.** Coordinator ruling (b) on the E1 residual (2026-12-02): the harness's own `vlite-server` build (`s8-build.ps1`, run by `-Mode Tool`) fails closed on cargo configuration and environment that the pinned command doesn't set. A second coordinator ruling (2026-12-02) extends it to the C toolchain. This section describes the code in the two commits that add them (`3e41592e` and the C toolchain commit). Sections 1-4 stay the decision-19 snapshot until slice F.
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
- **Transfers.** `transfer` names the tenant transfer a row runs at or after: none, the bootstrap transfer (E=1 to E=2, S8-03) or the second.
- **Writers** (ruling A). w0 and w1 are both disposable-v1 writers on the one seeded tenant. Decision 23 retired 20(a)'s legacy seed writer: seed-publish creates the marked record, and no legacy writer runs on one, so body admission refuses a legacy w0. The driver keeps the writer not in use at 0 replicas, with the same deactivate and activate actions as scale 0↔1, so exactly one writer contends for each claim after a transfer. w0 claims at the bootstrap transfer, and w1 is activated for the second. S8-06A and the live S8-08 run with both processes alive.
- **Rulings, checked from each row's fields** (`Assert-VLiteS8Scenarios`), not row by row:
  - a second transfer of the tenant waits for S5 slice E (`dd009-s5-prefix.md` 23.5(d));
  - every driver execution waits for S5 slice E (D3 rulings 3 and 4), and every transfer runs on the driver;
  - the reader app waits for K1b and K2b (decision 26 addendum 2);
  - a platform fault targets w0, w1 or gw, never the driver job (F6), and only an app its row uses.
- **Platform faults** (decision 20(b)).
  - ARM's replica operations are get and list only; there is no replica delete. The EmptyDir volume lives with its replica.
  - So replica deletion and EmptyDir loss are both revision restarts. Scale 0↔1 is deactivate, then activate, of the same revision.
  - Each action is a POST to `<app>/revisions/<revision>/{restart|deactivate|activate}?api-version=2024-03-01` on this run's w0, w1 or gw. The run reads the active revision first.
  - `Get-VLiteS8FaultActions` refuses an unknown fault, or a target other than w0, w1 or gw, on its own; the live driver will call it directly.
  - `Assert-VLiteS8FaultActionScope` refuses anything else: the driver job, the reader, an original, another run or group, another action, method or API version, a lowercase method, a case variant, a concrete revision name, or anything before the ID or after the API version.
- **Status today.** Run refuses until the go, so every live and refusal row is `refused`. Each waits for `go` plus its own prerequisites.

| Row | Disposition | Apps | Waits for, beyond the go | Codes, coverage or faults |
|---|---|---|---|---|
| campaign-driver | live | drv | S5 slice E | Executions only. D3 creates the job; it is never faulted (F6). |
| campaign-create-primitive | not-passed | | | `create_primitive_unproven` |
| campaign-od-006 | not-passed | | | `qualification_missing`, `quota_unproven`, `budget_unapproved` |
| S8-01 | live, bootstrap transfer | w0, w1, gw, drv | S5 slice E | All four faults on w0 |
| S8-02 | live | w0, w1, gw | | ARM projections; capacity file (24(d)) |
| S8-02-isolation | incomplete | | | Needs an in-container read; no exec (E4 ruling 5) |
| S8-03 | live, bootstrap transfer | w0, drv | S5 slice E | The seeded install (23(c)) |
| S8-03-authority-missing | refusal | w0 | | `writer_authority_missing`, first |
| S8-03-seed-claimed | refusal | w0, drv | S5 slice E | `writer_authority_claimed`, second |
| S8-03-fresh-install | offline | | | `writer_image_base_missing`; S2 fresh-install test; not live-qualified (no second tenant) |
| S8-03-interruptions | offline | | | S5 decision-23 crash table |
| S8-04 | live, bootstrap transfer | w0, drv | S5 slice E | The latch until the first E=2 head |
| S8-04-faults | offline | | | S7 B04, B05, A01; gap on S7's backlog: no Applied or Unresolved fault cases |
| S8-05 | live, second transfer | w0, w1, drv | S5 slice E | Revision restart of w0 |
| S8-05-interruptions | offline | | | S7 B11, C01 |
| S8-06A | live, second transfer | w0, w1, drv | S5 slice E | |
| S8-06B | offline | | | S7 B01, B03 |
| S8-07 | offline | | | S7 B06, B08, B09, B10 |
| S8-08 | live, second transfer | w0, w1, gw, drv | S5 slice E | |
| S8-08-residual | offline | | | S7 B02, B07 |
| S8-09 | live, second transfer | rd, w0, w1, drv | S5 slice E, K1b, K2b | |
| S8-09-set-readers | refusal, bootstrap transfer | drv | S5 slice E, K2b | `archive_target_unbound`, after S8-03's bootstrap transfer |
| S8-10 | offline | | | S7; gap on S7's backlog: no response-suppression scenario |
| S8-11 | live, second transfer | w0, w1, drv | S5 slice E | |
| S8-11-disk-full | offline | | | S7 F01, F02 |
| S8-12 | live, second transfer | w0, w1, drv | S5 slice E | |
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
    - S8-03 (ruling A): `prepare_image` reads the authority, maps a refused read through `describe` (code first), then checks the profile, the claim (`writer_authority_claimed`) and the base (`image::base_missing`), in that order. `AuthorityError::Missing` is `writer_authority_missing`, and `base_missing` is `writer_image_base_missing`. Its only exits before the read are a retried preparation, a missing policy or budget, memory bindings and an invalid root: w0's own state and configuration, which body admission checks.
    - S8-09-set-readers (ruling B, re-derived on HA `700a5a96` in E4c). The `work` verb without `--authority-target-file` is `Command::Work`, which runs `work`. Since S5's transfer verbs, `work` only hands `work_with` no transfer authority, and `work_with` holds the order:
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
- **Findings and rulings.** The coordinator ruled on each E4 finding (2026-12-02), and E4b implements the rulings.
  1. **A true fresh install isn't live-qualified** (E4 ruling 1).
     - w0 and w1 share one authority target, so the run has one tenant, and that tenant is the seeded one.
     - `authority init --writer-profile disposable-v1` there would create the record with the inputs' lineage, and seed-publish would then refuse it (`authority_identity_mismatch`).
     - The row stays offline, covered by S2's fresh-install case (`writer_authority/disposable/tests.rs`), and is recorded as not live-qualified. No second tenant is provisioned for it.
  2. **On the seeded path, w0 refuses `writer_authority_missing`, then `writer_authority_claimed`** (E4 ruling 2 and ruling A).
     - E4's rows used w0 as a disposable writer, but body admission still required decision 20(a)'s legacy seed writer. As admitted, w0 could never serve: its archive policy has the `disposable_writer` block, and a legacy start refuses it (`invalid_arguments: archive_policy_invalid`, `archive_admission.rs` `bind`) before reading the authority. Ruling A makes w0 a second disposable-v1 writer, with w1's body rule and the same secrets.
     - Before seed-publish no record exists, so w0 refuses `writer_authority_missing`. That row needs no driver, so it can run right after the go.
     - After seed-publish the seed-publisher holds the claim. The claimed check comes before the base check (`writer_authority/disposable.rs`, `prepare_image`), so w0 refuses `writer_authority_claimed`, not `writer_image_base_missing`. The coordinator asked S2 to confirm that claim-before-base is intended, and the drift guard flags any change.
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

     The other rows are mine, and the coordinator accepted them as following decision 20(b)'s split (barriers and fault injection to S7, platform faults live): S8-01, S8-02, S8-04, S8-07, S8-11, S8-13, S8-14, and S8-09's second transfer.

## 7. Retired configuration records (slice F, D3 ruling 4)

- **Ruling.** Retire each hash-only `configurations` record that a document fully supersedes, so each fact has one source. Bind a record to its document only if it carries information the documents don't.
- **Before.** s8-inputs version 4 required `configurations.writer`, `archiveAuthority` and `trustGateway`. Validation checked only that each file's SHA-256 matched: nothing read them, and nothing tied them to what the apps run.
- **Decision.** All three are retired and none is bound, because each is superseded in full:

| Record | Superseded by | Why nothing is left to bind |
|---|---|---|
| `writer` | `bodies.w0` and `bodies.w1`; `documents.archive-target`, `backend-trust` and `control-target`; `configurations.budget` | The bodies hold each writer's exact command line, which body admission checks per role. Every file a writer reads under `/run/vlite` is one of those documents, the archive policy (`configurations.budget`) or the public key bundle generated in-run. The disposable profile itself comes from the authority marker, not a file (decision 20(h)). |
| `archiveAuthority` | `documents.archive-target`; `identity` | The target names the run account, the data and coordination containers, the prefix and managed identity. `identity` holds the installation, scope, lineage and writer profile that seed-publish records. |
| `trustGateway` | `documents.gateway-config` and `documents.backend-trust`; gateway-keygen | The two documents hold the gateway's and the writers' trust settings. The signing key and public bundle are generated in-run (D3 ruling 2), so no input file can hold them. |

- **Effect.** s8-inputs is now version 5, and a version-4 manifest refuses as an unknown version. A manifest that still has one of the three refuses with its reason, `configurations.<name> is retired (D3 ruling 4)`, as `configurations.reader` does under decision 26.
- **Kept.** `lifecycleFault` and `capacity` stay hash-only, because no document covers them. The writer-image capacity file of decision 24(d) is to replace `capacity`; its generator is part of the driver design. `budget` and `localImageHelp` are read and checked.
- **Evidence** (pwsh 7.6 and Windows PowerShell 5.1, with CI's `CARGO_PROFILE_DEV_DEBUG` and `CARGO_PROFILE_TEST_DEBUG` set):
  - green: `qualify-disposable-writer.test.ps1`, 2148 checks on both shells;
  - red first: the new test against E4 `83a1dcf6`, made soft so every failure counts, fails 284 of 2046 checks, with 9 blocks throwing, on both shells. Every fixture is version 5, which E4 refuses, before any retired-record case runs;
  - mutants: 11 against the harness, all killed except the control (F00). One mutant leaves each record unretired, one still requires version 4, one accepts version 4 or 5, one matches the retired names in any case, one never checks the retired map, one reopens `configurations` to any name, one stops requiring `capacity`, and one still requires `writer`;
  - a fresh worktree of this commit: every HA PowerShell suite passes on pwsh, and the four suites CI runs on 5.1 pass there too (19 runs).

## Not done

- No Azure call (not even a read), no CI dispatch, and no code or PRD change.
- No live inventory was taken. These remain unverified until the step-1 read-only baseline runs:
  - the exact names of five of the seven originals;
  - the baseline `ME_` group;
  - current quota, permissions and prices.
