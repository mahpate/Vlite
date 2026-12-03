# DD-009 S8 C4 evidence collector and evaluator - pool brief

One task, kind=code. Base: this brief's commit, which is HA batch-35 candidate `8c422bb1b4e569ef62444ea41c85e1215d1b3774` plus three files under `pool-briefs/`. Do not modify anything under `pool-briefs/`.

## Why

Decision 35 (`pool-briefs/dd009-decision-35.md`; it supersedes the design report wherever the two differ) defines C4 for the S8 campaign: no *legitimate* (product-issued or deployment-configured) reader-capable credential or configuration without retained materialization.
- The S8 harness must produce a C4 **foundation** packet at its checkpoint, and a C4 **live** packet before each drv-step producer invocation.
- The product's packet B verifier (a later Rust lane) consumes these packets. It never calls ARM itself.
- The S8 owner wires collection into the campaign, changes the plan (drop w1, an evidence container, drv-step jobs) and publishes the packets. Another lane is editing the plan, transport and scenario files now.

This task builds only the collector, the evaluator and the packet builder, in NEW files, against a synthetic fixture. Your doc becomes the wire contract that the Rust lane implements, so its schemas must be exact.

Read first:
- `pool-briefs/dd009-decision-35.md`, all of it.
- `pool-briefs/dd009-c4-design-report.md`:
  - section 2: capability classes and mechanisms;
  - section 3: GET-only collection and its fail-closed rules;
  - section 4.1: canonicalization and the framed digest;
  - section 4.2: packet shapes, simplified below.
  - Where decision 35 differs, follow decision 35: the predicate is renamed, there is no `SignedC4`, and bypass principals are enumerated rather than refused.
- `deploy/azure-container-apps/ha/s8-arm-transport.ps1`: `Invoke-VLiteS8Arm`, `Get-VLiteS8ArmList`, `Read-VLiteS8ArmDocument`, `Get-VLiteS8ArmErrorCode`, `Get-VLiteS8ArmExactPath`, `Get-VLiteS8PrincipalAssignmentsPath`, `New-VLiteS8ArmSender`, `$script:VLiteS8ArmApi`, and the page and byte limits.
- `deploy/azure-container-apps/ha/qualify-disposable-writer.ps1`: `$script:VLiteS8Subscription`, `$script:VLiteS8Root`, `Get-VLiteS8RunIds`, `Get-VLiteS8PlanGrants`, `$script:VLiteS8BuiltInRoles`, `Read-VLiteS8Ledger` (the record fields and results), and `ConvertTo-VLiteS8Canonical`. The tests dot-source it; its main block does not run when dot-sourced.
- `deploy/azure-container-apps/ha/s8-arm-transport.test.ps1`: see how `$guardState` drives `Invoke-VLiteS8Arm` with a plain `@{ Send = ... }`.

## Transport rules (from the S8 owner; follow exactly)

1. **Reuse by calling. Never copy or edit.**
   - `New-VLiteS8ArmSender` is the only live Send. Wrap it so that any method other than GET throws `s8_c4_refused: non-GET` before anything is sent.
   - Send every request through `Invoke-VLiteS8Arm`, every list through `Get-VLiteS8ArmList`, and every document through `Read-VLiteS8ArmDocument`.
   - Use `Get-VLiteS8ArmExactPath` for the account and container GETs, and `Get-VLiteS8PrincipalAssignmentsPath` for each principal's assignments.
   - State is a plain `@{ Send = <GET-only scriptblock> }`. Never use the `New-VLiteS8ArmTransport` closure: it carries the write actions.
2. **New path builders**, each with an exact validator and a pinned API version, in the style of `Get-VLiteS8PrincipalAssignmentsPath`:
   - container-scope assignments: `{container ID}/providers/Microsoft.Authorization/roleAssignments?api-version=2022-04-01&$filter=atScope()`, encoded as the existing builder encodes it;
   - RG-scope assignments, unfiltered: `{RG}/providers/Microsoft.Authorization/roleAssignments?api-version=2022-04-01`. This returns assignments at, above and below the RG;
   - role definitions, by GUID only: `/subscriptions/{sub}/providers/Microsoft.Authorization/roleDefinitions/{guid}?api-version=2022-04-01`;
   - RG-scope eligibility: `{RG}/providers/Microsoft.Authorization/roleEligibilityScheduleInstances?api-version=2020-10-01&$filter=atScope()`;
   - the account's `localUsers` list (API `2023-05-01`) and its `blobServices/default/containers` list;
   - each identity's exact GET plus its `federatedIdentityCredentials` list (API `2023-01-31`);
   - RG `containerApps` and `jobs` lists, each app's `revisions` list, and each job's `executions` list (API `2024-03-01`);
   - the RG `resources` list (API `2021-04-01`).
3. **Do not edit any existing file.** Your tests use their own recording Send with synthetic principals and documents. They may dot-source `s8-arm-fake.test-helper.ps1`, but they must not change it.

## What to build

### File 1: `deploy/azure-container-apps/ha/s8-c4-evidence.ps1`

General rules:
- The file starts with `#Requires -Version 5.1`, defines functions only, and dot-sources `qualify-disposable-writer.ps1`. Dot-sourcing it has no other side effect.
- It must behave identically on pwsh 7 and Windows PowerShell 5.1. Use no PS7-only syntax: no ternary, no `??`, no `&&`, no `-AsHashtable`.
- Every function name carries the `VLiteS8C4` prefix.
- Every refusal throws a fixed message, `s8_c4_refused: <rule>`.
- No new module or dependency, and no network except through the injected Send.

**A. Canonical form and digests.**
- `ConvertTo-VLiteS8C4Canonical` validates the restricted profile, then delegates to `ConvertTo-VLiteS8Canonical`, so the bytes match the ledger's canonical form. The profile:
  - object keys and every string are printable ASCII (0x20-0x7E);
  - integers are `[int]` or `[long]` in `[0, 9007199254740991]`;
  - booleans are allowed;
  - `$null` is allowed only where a schema below says nullable;
  - there are no floats, decimals or doubles;
  - arrays keep the order the schema prescribes.
- `Get-VLiteS8C4Digest -Domain <ascii> -Bytes <byte[]>` returns lowercase hex of `SHA256(frame(UTF8(domain)) || frame(bytes))`, where `frame(b)` is the 8-byte big-endian length of `b` followed by `b`. Pin it in a test against a vector you compute independently with .NET and write down.
- Raw ARM response bytes are never re-canonicalized. They are retained exactly, and named `objects/<raw sha256>`.

**B. Inputs.** These are explicit hashtables, built by the S8 owner's wiring and by your synthetic tests.
- `$Expected` holds:
  - `runId`, `subscriptionId`, `resourceGroupId` (the exact `$script:VLiteS8Root`), `directoryId`;
  - `accountId`, `archiveContainerId` (`s8-data`), `evidenceContainerId`, `containerIds` (every expected container);
  - `identities = @{ w0; gw; drv }`, as UAMI resource IDs;
  - `apps = @{ w0; gw }`;
  - `jobs` (the admitted drv-step job IDs; each must attach drv's identity);
  - `grants`, in the plan grant shape `Get-VLiteS8PlanGrants` returns: `id`, `scope`, `roleDefinitionId`, `assigneeRole`;
  - `imageDigest` (`sha256:<64 hex>`), `binarySha256`, `candidateCommit`, `harnessCommit`;
  - `templates = @{ <app or job ID> = <admitted projection> }`;
  - `runActorObjectId`;
  - `originals`, the baseline resource IDs (`$script:VLiteS8Originals`).
- `$LedgerRecords` is the array `Read-VLiteS8Ledger` returns. `$LedgerBytes` is the exact file bytes.
- `$PolicyApproval` is an ArtifactRef to the committed policy document; the owner supplies it.
- `$Stage`, for live packets only.

**C. Collection.** `Invoke-VLiteS8C4Collect $State $Expected`:
- It runs every scan in section 2, in a fixed order. The application, revision, execution, identity and role-definition scans are expanded from what earlier scans returned. Role definitions are fetched once per distinct GUID, sorted.
- It returns the observations, plus every request and response kept as exact bytes in an in-memory artifact map, keyed by raw SHA-256.
- Fail closed:
  - any non-200 response, malformed body, or list over its limit makes that scan `incomplete` (Pending), never empty;
  - a 403 is not empty;
  - a required 404 is not empty.
  - Exception: a role definition that cannot be resolved is recorded as `Unknown` capability and flagged.

**D. Capability classification.** `Get-VLiteS8C4Capability $RoleDefinition` follows the S8 owner's rules.
- **DirectRead:** any dataAction matching `Microsoft.Storage/storageAccounts/blobServices/containers/blobs/read`, after case-insensitive ARM wildcard matching (`*`, `Microsoft.Storage/*` and so on), minus notDataActions within the same permission block. Union across blocks.
- **CanObtainRead:** any action matching `*`, `Microsoft.Storage/storageAccounts/write`, `.../listKeys/action`, `.../listAccountSas/action`, `.../listServiceSas/action`, `.../blobServices/generateUserDelegationKey/action`, or `Microsoft.Authorization/roleAssignments/write`, minus notActions in the same block.
- **Unknown:** the definition is unresolvable or malformed.
- **None:** otherwise.
- **Write:** a separate flag for any dataAction matching `.../blobs/write`.
- An ABAC condition never lowers the class; it is recorded as `conditional: true` with the condition's SHA-256. Deny assignments are not read and never clear anything; record that as a residual.

**E. Evaluation.** `Test-VLiteS8C4 $Observations $Expected $LedgerRecords` returns `@{ result; findings; bypass }`.
- `result` is `REFUSED` if any finding has disposition `refuse`; otherwise `INCOMPLETE` if any has `pending`; otherwise `CANDIDATE`.
- Each finding is `@{ code; disposition; subject }`:
  - `code` comes from the closed list in the doc;
  - `subject` is an ARM ID, a principal GUID or a scan kind, never a display name.

Implement exactly these rules. Numbers refer to decision 35(c).
1. **Ledger.**
   - Every expected grant has a ledger record whose latest result is `Confirmed`. A grant that is `Planned`, `Dispatched` or `Unknown` is pending (`c4_ledger_unsettled`).
   - The RG-or-below assignments that are read back equal the confirmed grants exactly, by ID, principal (the identity's `principalId` from its GET), `roleDefinitionId` and scope, with no condition.
   - Any assignment at RG scope or below that is not in the ledger refuses (`c4_unledgered_assignment`), as does any eligibility instance at RG scope or below (`c4_unledgered_eligibility`).
2. **Nothing reader-capable issued.**
   - Any app, job, revision or execution whose args or command contain `--reader-apply-file`, or `--serve-mode` with the value `reader` (as separate tokens or `=reader`), refuses (`c4_reader_configuration`).
   - Any identity, app or job whose name ends `-w1` or `-id-w1`, or any expected role named `w1`, refuses (`c4_w1_present`).
3. **Identity binding.**
   - Each protocol UAMI's principal-scoped assignment list, subscription-wide via `Get-VLiteS8PrincipalAssignmentsPath`, must equal its ledger grants exactly; any extra refuses (`c4_protocol_identity_extra_grant`).
   - Any federated identity credential on a protocol UAMI refuses (`c4_protocol_identity_federated`).
   - Attachments must be exact:
     - w0's UAMI only on app w0;
     - gw's only on app gw;
     - drv's only on the admitted jobs;
     - no admitted workload carries any other user-assigned or system-assigned identity.
     - A violation refuses (`c4_identity_attachment`).
   - gw must hold no grant of any kind on the archive container (`c4_gw_archive_grant`).
4. **Templates and binaries.**
   - Every revision of each admitted app, and every execution of each admitted job, must equal its admitted projection, `c4_template_drift` otherwise. The projection is the init and main containers in order, each as name, image, command, args, sorted env names, and the sorted (name, path) pairs of its volume mounts, plus the template's sorted (name, storageType) volumes. A job execution's template is compared on the fields the execution exposes.
   - Every image must equal `<loginServer>/<repository>@<imageDigest>` (`c4_image_drift`).
   - Any app or job in the RG that is neither admitted nor an original refuses (`c4_unadmitted_workload`).
5. **Storage posture.** The account GET must show `allowSharedKeyAccess` explicitly `false` (null or absent refuses) and `allowBlobPublicAccess` `false`. `isLocalUserEnabled`, `isSftpEnabled` and `isHnsEnabled` must each be `false` or absent; document which ones the `2023-05-01` GET omits by default.
   - The `localUsers` list must be empty.
   - Every expected container must have `publicAccess` `None`, and the container set must equal the expected set exactly.
   - A violation refuses (`c4_storage_posture`).
6. **Evidence container write set.** Among the protocol participants, only the run actor may hold a Write-capable assignment at the evidence container or below. A w0, gw or drv write grant there refuses (`c4_evidence_writer`).
7. **Bypass set.** Every assignment and eligibility instance whose scope is strictly above the RG, including the run actor's own, is enumerated as `{ principalId, principalType, roleDefinitionId, scope, conditional, conditionSha256, capability, write }`, sorted by `(principalId, roleDefinitionId, scope)`.
   - It never refuses on its own.
   - It is returned as `bypass` for retention outside the repository only.
   - The packet carries only its digest (domain `vlite.s8-c4-bypass/1`) and a `nonempty` flag.
8. **Unresolved scans.** Any scan the rules above need that is incomplete makes the result pending (`c4_scan_incomplete`, with the scan kind as subject).

**F. Packets.**
`New-VLiteS8C4Foundation` and `New-VLiteS8C4Live` return `@{ Bytes; Sha256; Digest; Artifacts }`. The bytes are the canonical packet.

Shapes (every field is required, and unknown fields are refused by the parser you also provide, `ConvertFrom-VLiteS8C4Packet`):

```text
ArtifactRef = { name:"objects/"+raw_sha256, raw_sha256, byte_length, media_type:"application/json"|"application/x-ndjson"|"text/plain" }
WorkloadPrincipal = { principal:{directory_id, object_id}, client_id, resource_id }
Binding = { domain:"s8-campaign", resource_group_id (lowercase canonical), subscription_id, directory_id, run_id,
            account_id, archive_container_id, evidence_container_id, image_digest, binary_sha256,
            candidate_commit, harness_commit,
            principals:{ drv:WorkloadPrincipal, gw:WorkloadPrincipal, run:{directory_id, object_id}, w0:WorkloadPrincipal } }
Scan = { kind, request_sha256, pages:[ArtifactRef], status:"complete"|"incomplete" }
Finding = { code, disposition:"refuse"|"pending", subject }
Foundation = { schema:"vlite.s8-c4-foundation/1", predicate:"no-legitimate-unretained-reader/1",
  binding, binding_digest, producer_policy_approval:ArtifactRef, ledger:ArtifactRef, ledger_records:SafeUInt,
  scans:[Scan], bypass:{ digest, nonempty }, observed_from, observed_to,
  result:"CANDIDATE"|"REFUSED"|"INCOMPLETE", findings:[Finding] }
Live = { schema:"vlite.s8-c4-live/1", predicate, foundation:ArtifactRef, foundation_digest, binding_digest,
  invocation_id (32 lowercase hex from a CSPRNG), stage, ledger:ArtifactRef, ledger_records,
  scans, bypass, observed_from, observed_to, result, findings }
Stage = { kind:"seed-preflight", seed_intent:ArtifactRef, seed_receipt:ArtifactRef }
      | { kind:"suffix-live", operation_id, attempt_id, fence:SafeUInt, reservation:ArtifactRef }
```

- `binding_digest` is `H("vlite.s8-c4-binding/1", C(binding))`.
- `Digest` is `H("vlite.s8-c4-foundation/1", C(packet))` or `H("vlite.s8-c4-live/1", C(packet))`.
- Times are UTC `yyyy-MM-ddTHH:mm:ssZ`.
- `scans`, `findings` and `pages` are sorted by `(kind)` or `(code, subject)`, and pages by ordinal.
- A live packet:
  - refuses to build if its binding differs from the foundation's (`c4_binding_mismatch`), or if a suffix-live stage lacks a positive fence;
  - repeats every scan;
  - may only append to the foundation's ledger records, never change them (`c4_ledger_rewritten`).

**G. Output split.** `Save-VLiteS8C4Evidence -Directory <outside the checkout>` writes the packet, every artifact and the bypass set there.
- `Format-VLiteS8C4Summary` returns the repository-facing text: result, finding codes and subjects that are ARM IDs of run resources, the digests, and the bypass `nonempty` flag.
- The summary never contains a bypass principal ID, principal type, role name or count. A test asserts this using a fixture with several bypass principals.

### File 2: `deploy/azure-container-apps/ha/s8-c4-evidence.test.ps1`

The test runs on both shells in the same style as the other suites (an `Assert` helper, a count of checks, and a nonzero exit on failure). It builds a synthetic post-35(h) world:
- w0, gw and drv identities, apps w0 and gw, and two drv-step jobs;
- four containers: `s8-data`, `s8-authority`, `s8-control` and `s8-evidence`, with the plan grants re-derived for that world:
  - w1's grants are gone;
  - w0 and drv hold Storage Blob Data Reader on `s8-evidence`, and gw holds nothing there;
  - the run actor holds Storage Blob Data Contributor on `s8-evidence`, as a ledgered RG-or-below grant with `assigneeRole` `run`. Its principal is `runActorObjectId`; w0, gw and drv resolve to the `principalId` from their identity GETs;
  - the principal-scoped equality in rule 3 applies to w0, gw and drv only;
- several inherited subscription- and management-group-scope bypass principals, including one with Storage Blob Data Reader, one Owner, one with a conditional assignment, and one whose role definition 404s;
- revisions and executions, paged lists with a `nextLink`, and a confirmed ledger.

The baseline fixture must evaluate to `CANDIDATE`, despite the bypass readers.

Then one test per rule, each expecting its exact code and disposition:
- the pages of a paged list are consumed;
- a 403 or a truncated list makes the result `INCOMPLETE`;
- the canonical-form refusals, and the digest vector;
- foundation and live round trips through `ConvertFrom-VLiteS8C4Packet`, with an unknown-field refusal, a binding mismatch, two fresh invocation IDs that differ, and a suffix-live stage without a fence;
- the non-GET wrapper throws before sending;
- the summary leaks no bypass data.

### File 3: `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-s8-c4-evidence.md`

The contract and the evidence:
- the predicate and decision 35's trust boundary, in one paragraph;
- the scans (path grammar, API and purpose);
- the classification rules;
- the closed finding-code list with dispositions;
- the exact packet schemas and digest domains;
- what packet B must verify, and what it re-checks itself (custody, routes, WP-B1, the B3 reload, single use of `invocation_id`), and that the product never calls ARM;
- the residuals: bypass readers, denies not consulted, execution-history retention, out-of-band copies, other RGs, later mutation;
- the red, green and mutant evidence below.

Production C4 stays NOT PASSED. Write plainly and in short sections; the docs checks bound length.

## Red, green and mutants

- **Red first.** Before the implementation exists, commit the tests and record their failure. Then show green.
- Then apply each mutant to a scratch copy outside the checkout and run the suite. Each must be killed, and the doc records each one's killing check. Mutants:
  - C01: the non-GET guard is removed.
  - C02: an unledgered RG assignment is accepted.
  - C03: inherited DirectRead is treated as refusing. This over-refusal must make the baseline fail.
  - C04: only the current revision is checked.
  - C05: an execution override is ignored.
  - C06: a second attachment of w0's UAMI is ignored.
  - C07: a null `allowSharedKeyAccess` is treated as false.
  - C08: `localUsers` is skipped.
  - C09: the container `publicAccess` check is dropped.
  - C10: the `nextLink` page is dropped.
  - C11: a 403 is treated as an empty list.
  - C12: w1 is accepted.
  - C13: an image digest mismatch is accepted.
  - C14: a condition lowers the class.
  - C15: an unresolvable role is classed None.
  - C16: notDataActions are applied across blocks.
  - C17: the digest is computed without framing.
  - C18: the keys are not sorted.
  - C19: a double is accepted in canonical form.
  - C20: a bypass principal ID appears in the summary.
  - C21: the live packet's binding check is removed.
  - C22: a protocol identity's extra subscription-scope grant is ignored.
  - C23: a federated credential is ignored.
  - C24: a drv write grant on `s8-evidence` is accepted.
  - C25: the ledger-rewrite check is removed.
  - C00 is the control (no change) and must survive.

## Validation (run all; record exact counts in the doc)

- `pwsh -NoProfile -File deploy/azure-container-apps/ha/s8-c4-evidence.test.ps1`
- `powershell.exe -NoProfile -ExecutionPolicy Bypass -File deploy\azure-container-apps\ha\s8-c4-evidence.test.ps1`
- Unchanged, on both shells: `s8-arm-transport.test.ps1`, `s8-scenarios.test.ps1`, `qualify-disposable-writer.test.ps1`.
- `python tests/release_docs.py`, `python tests/agent_docs.py`, `python tests/content_budget.py`, `git diff --check`.

## Write scope and limits

- You may write only the three new files above.
- Forbidden:
  - editing any existing file, including `pool-briefs/`;
  - any Azure, ARM, Graph or network call, and any `az` invocation;
  - reading or printing tokens;
  - new dependencies;
  - PS7-only syntax.
- Keep scratch copies and temp files outside the checkout, and remove them afterwards.
- If something in this brief contradicts the code, follow the code's facts, do the closest safe thing, and say so in the doc's "Deviations" section.
