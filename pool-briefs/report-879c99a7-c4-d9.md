<!-- Scratch copy for pool brief dd009-d9-ports-design.md. Source: commit 0194c335b59d121c65dd2f74e4205c1bfd82d250, reports/879c99a72a8344ca92d0c1997174c889/915b18e2a2624108a82b6514ef7fabf2.md, unchanged below. Adopted by PRD decision 35. -->

# DD-009 merge report: S8 campaign C4 and the D9 acceptance producer

**Disposition: static design delivered; validation INCOMPLETE; campaign C4 NOT PASSED; production C4 NOT PASSED.**

**Inference I1:** the requested literal absence of reader-capable archive credentials is contradicted by the planned grants: both `w0` and `drv` have unconditional Storage Blob Data Contributor on `s8-data`. Removing `w1` does not remove either capability. A truthful producer/verifier must report that counterexample, not qualify an empty `rd` inventory. No Azure call, token request, container exec, CI dispatch, source change, commit, push or branch change was made for this merge.

## 1. Authority, evidence and reconciled findings

### 1.1 Evidence conventions

**BASE** means inspected source at **`9d39abab177c668cfc5ed6317424011f51487f57`**, which is this checkout's HEAD. All `alias:line` references below are base file:line citations except explicitly historical `E7`. **REQ** means the assignment's coordinator ruling or cited PRD requirement. **EXT** means a published external contract, not an observation of this subscription. **PROP** marks a proposed design, not an implemented interface. All normative statements in sections 3-8 are PROP unless otherwise identified. Derived conclusions are explicitly labeled **Inference**.

| Alias | Repository path |
|---|---|
| P | `docs/projects/feature-aca-ha/design-tenant-provisioning/design-tenant-provisioning.prd.md` |
| N | `src/server/reader_apply/no_readers.rs` |
| Q | `deploy/azure-container-apps/ha/qualify-disposable-writer.ps1` |
| A | `deploy/azure-container-apps/ha/s8-arm-transport.ps1` |
| R | `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-s8-readiness.md` |
| S | `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-s8-safety.md` |
| X | `deploy/azure-container-apps/ha/s8-secrets.ps1` |
| T | `src/server/tenant_provisioning/transfer.rs` |
| AD | `src/server/tenant_provisioning/admin.rs` |
| CAP | `src/server/writer_authority/image/capacity.rs` |
| PROBE | `src/server/writer_authority/image/probe.rs` |
| E7 | **At `81399d4017b82fd449e52a049238f849accc84a9` only:** `reports/d63743b70af54e6fb28b90532fc22137/ed5b4164893249a5ac585eac5cddc88c.md` |

The immutable prerequisite reports were read as evidence, not instructions:

| Report | Verified result commit supplied by coordinator | Report path |
|---|---|---|
| Collection/capabilities (C) | `44ce5ee520342b1976e3634019550afc6cc85634` | [`d40a672d30574f8cbf093757b2f609dc.md`](d40a672d30574f8cbf093757b2f609dc.md) |
| C4/B verifier (B) | `bfae01b4edeb4a5871b8802296d2348355fad507` | [`20843e253bf34a018dd3ddfc7b7cfa3b.md`](20843e253bf34a018dd3ddfc7b7cfa3b.md) |
| D9/drv producer (D) | `1a9ac8457fa3a97ccb62e9f00be9339f4a3d9149` | [`626ac0e426b54ad5976d6d43cd9fe8ae.md`](626ac0e426b54ad5976d6d43cd9fe8ae.md) |

These paths are under `reports/879c99a72a8344ca92d0c1997174c889/`. Their historical check claims are distinguished from checks executed by this merge worker in section 9.

### 1.2 Requirements and base facts

**REQ/BASE:** decision 32(b) requires C1 authentic, versioned seed ABSENT approval bound to tenant/lineage/target; C2 an empty whole archive-binding root and no same-tenant Create intent; C3 unrouted reservation genesis followed only by E4 writer-only routes; C4 no reader-capable credential **without retained materialization**; C5 custody and source rechecks on **every producer call**; C6 every K3 protection, including tagged v2 authority, unchanged v1 goldens, immutable hashed manifest, exact drain/E4 receipt, archive holds and no fabricated enrollment. Unproven evidence refuses or stays Pending (`P:3414-3440`).

**REQ:** the supplied 34(d) ruling narrows this work to the exact S8 RG and asks for proof of **no reader-capable credential at archive scope**, from the exact grant ledger plus principal-scoped inventory including subscription/MG inheritance. WP-B4 verifies it; WP-B3 is never C4. The supplied 34(c) ruling requires a typed, versioned, create-only authenticated-admin D9 record and every-invocation live rechecks. `w1` is being dropped. The inspected PRD has decisions 32(b) and 33; the sub-reports found no decision-34 text at this base. The supplied ruling is therefore treated as later authority, not quoted as committed source.

**BASE:** WP-B3's production `Sources` methods default to Unsupported (`N:294-318`). Its reload brackets scans with custody; scans raw pins, materializations, the whole binding root and every raw operation; rejects same-tenant Create; verifies complete writer-only route history (`N:321-376,436-538`). It expressly excludes C1/C4/K1/drain from its success (`N:436-439`). Immutable create/readback is separate (`N:615-650`). Production suffix execution still uses `Unqualified`, returning `qualification_missing` before claim/effects (`T:705-746`). `Run` and `Image` remain refused (`Q:1816-1838`; `S:3-5`).

**BASE:** the plan still contains `w1`, 13 resources and 14 assignments (`Q:140-162,238-313`; `R:43-85`). Ordinary RG inventory deliberately removes inherited subscription/MG assignments and retains only a reduced assignment projection (`A:13-29,219-245`). Separate subscription principal discovery exists (`A:78-82`), and postflight queries principals retained in ledger history without deleting foreign-scope grants (`Q:1722-1735`). None is a C4 verifier.

**BASE:** the product read-only probe already exists and measures its running executable/platform and real root or immediate parent (`PROBE:1-66`); the S8 probe collector/generator/producer is not thereby implemented. Capacity parsing hashes exact bytes and checks the executing binary/OS/architecture/filesystem (`CAP:93-156`). Readiness's older statements about pending probe wiring are not evidence that the product probe is absent (`R:140-150`).

**REQ/BASE:** decision 33 forbids ARM GET/LIST, Activity Logs, logs, replica absence, desired-zero, epochs or time as old-volume closure. Inaccessible registered rounds stay Unknown; suffix Pending; custody held; seeded bootstrap permits no further transfer (`P:3467-3496`). Readiness's desired-zero/empty-inventory language (`R:236`) cannot override C1-C6 or decision 33.

**Historical design:** E7 section 3.2 requires authentic transitive K3 sources, raw pins, manifests, holds, serving/route/drain and fenced journal/index; unavailable C1/C4 stays unavailable (`E7:75-91`). Packet B owns trusted context, every-operation authentication, complete route history, fresh custody, B3 reload/persist and independently accepted exact-domain C4 (`E7:158-174`). D9 must resolve accepted typed S2 C/S3 B2/CR-S4-1/capacity/S7/branch evidence, not booleans or configured digests (`E7:223-254`). E7 describes proposed integration, not implementation at this base.

### 1.3 Reconciliation of the three designs

**Inference I13 / PROP:** the incompatibilities and dependency cycles identified below are synthesis inferences from the three drafts; their resolutions are proposed contract choices, not discovered base behavior.

| Issue | Merged position |
|---|---|
| Literal no-credential claim versus PRD materialization qualification | **Inference I2:** these are not interchangeable predicates. The initial proposed profile is the stricter literal absence rule; `w0`/`drv` therefore block it. A writer/driver retained-materialization exception would require an explicitly accepted different predicate/version and a real admission/custody proof. It is not granted here; B3 currently requires empty materializations (`N:472-481`). |
| Identity/resource counts | **Inference I3:** subtracting only `w1` app/UAMI and four grants yields 11 resources/10 grants, three workload UAMIs and the additional audited run principal. Extra immutable drv-step jobs/protected evidence storage can change resource/grant counts and must be explicitly replanned; 11/10 is not a final implemented plan. |
| Canonical JSON | B proposes restricted JCS; D proposes a custom canonical profile with u64 numbers. This merge chooses **one restricted RFC 8785/JCS profile** for new records, safe integers only, as specified below. Do not mix the two proposals or rewrite legacy hashes. This is a deliberate design choice, not a base encoding claim. |
| C4 digest stability | A challenge/operation-bound packet changes every call; it cannot simultaneously be D9's immutable C4 identity. Separate a retained **foundation** packet from per-invocation live attestations, bind both, and never require new live digests to equal the foundation digest. |
| Pre-bootstrap custody cycle | B's draft binds Transfer/attempt/fence in every packet; D9 must exist before bootstrap reservation. Use a closed stage union: seed-preflight has no manufactured Transfer; suffix-live requires actual reservation/owner/fence. Full C1-C6 closure remains a later live obligation. |
| Hash type mismatch | B's `evidenceSha256` is a domain-separated semantic digest; D's `ObjectRef.sha256` is raw-byte SHA-256. Retain both with algorithm/domain labels. They are never substituted for each other. |
| Acceptance trust cycle | C4 producer/policy approval must preexist D9 and come from a separate trusted authority. It is not the D9 object whose construction depends on C4. D9 cannot approve its own C4 producer. |
| Full raw responses versus secret safety | Retain exact raw bytes only for approved nonsecret schemas. ACA/workload metadata uses explicitly identified safe projections and trusted provenance, not a falsely labeled full response. Unexpected credential-bearing data invalidates collection; no secret retrieval or persistence to make replay easier. |

## 2. Reader-capable credential and exact subjects

**PROP definition:** at the resolved archive account/container and byte-exact tenant prefix, a reader-capable credential is an available authorization means that can read/list protected archive blobs directly, or an available authority path that can obtain such access, without first passing an accepted retained-materialization admission. Analyze capability and holder/delegation lifetime, not app names, current process mode, replica count or observed use.

Bind separately: Entra directory tenant, Vlite installation/scope/tenant/lineage/incarnation, trusted archive-target semantic digest, account ARM ID/Blob endpoint/container/prefix, authority/operation roots, run/build and identity incarnations. A container grant normally covers every prefix within it. Preserve case-sensitive blob prefixes and object references; do not confuse Vlite tenant ID with Entra tenant ID.

Distinguish `DirectRead`, `CanObtainRead`, `UnknownPotentialRead`, and `NoPathWithinCollectedModel`. The last is a bounded analytical result, not universal absence of externally held bearer credentials or historical copies. Unknown blocks positive C4.

| Mechanism | Required treatment |
|---|---|
| RBAC data access | Expand all applicable role permission blocks, Actions/NotActions/DataActions/NotDataActions and wildcards. Blob `.../containers/blobs/read` covers read/list; Blob Data Contributor is reader-capable, not write-only. Container metadata `.../containers/read` alone is not blob-content read. Union assignments; one role's exclusions do not globally deny another grant. Resolve custom definitions and current bytes, not names/GUIDs alone. [EXT1, EXT2] |
| Scope inheritance | Include container/blob-service/account/RG/subscription/MG/root applicability. A grant's assignment ID being outside the RG does not prevent inheritance into this archive. Prefix/segment boundaries matter. |
| ABAC | Retain exact condition/version and attributes. An assignment condition limits only that assignment. Any satisfiable archive-read path counts. Mutable blob tags, runtime/request attributes, unsupported syntax/version or missing attribute evidence are unknown/potential, not false. Initial strict profile refuses relevant nonempty conditions rather than implementing a speculative evaluator. [EXT3] |
| Shared Key | Explicit `allowSharedKeyAccess=false` blocks Shared-Key Blob authorization, including account/service SAS; null/omitted/true does not. It does not revoke keys, prove no copies, block OAuth data roles or block user-delegation SAS. `defaultToOAuthAuthentication` is not a substitute. [EXT4] |
| SAS | Read-permitting service/account SAS is bearer access when Shared Key is permitted. User-delegation SAS remains relevant with Shared Key disabled. Scope/permissions/time and delegating rights matter. ARM cannot enumerate all SAS possession/issuance; lack of observed SAS is not absence. Never issue, retrieve, log or embed a SAS. [EXT4, EXT5] |
| Key/SAS issuance authority | Evaluate `listKeys/action`, `listAccountSas/action`, `listServiceSas/action`, and `generateUserDelegationKey/action` from role definitions without invoking them. Container-only Data Contributor does not automatically authorize account-level delegation-key issuance. Delegation-key authority alone is not unrestricted data read; evaluate its combination with effective data rights. With Shared Key disabled, listKeys-only is latent acquisition authority; listKeys plus account write/re-enable is a usable acquisition path unless independently prevented. [EXT1, EXT4, EXT6] |
| Owner | Normally no direct blob DataActions, but management `*`, role assignment, keys and account/workload mutation enable acquisition at applicable scope. Classify `CanObtainRead`, subject to real restrictions. [EXT7] |
| Contributor | Normally no direct blob DataActions or RBAC assignment write; applicable key retrieval/account write/workload mutation can still obtain read. Shared Key false alone does not remove the ability to re-enable it. [EXT7] |
| User Access Administrator | Not direct blob read; normally can assign a readable data role. Scope and delegated assignment conditions matter. Unconditional applicable UAA is an acquisition path, not innocuous metadata Reader. [EXT7] |
| Storage Account Contributor | No direct blob DataActions; storage-account management includes keys/configuration and normally enables acquisition. Distinguish from a Blob Data Contributor's direct read. [EXT1] |
| ACA secrets | Names/references do not establish values or their historical custody. A configuration containing a MI client ID is not a stored MI bearer token. Use authenticated admission/injection provenance; inspect no secret values, mounted files, logs for credentials, Key Vault values or `listSecrets`. Unknown provenance remains unknown. `X:26-31,259-284`; [EXT8]. |
| Managed identities | A client/resource ID is not a secret, but an attached workload can obtain tokens carrying the identity's rights. Bind directory/object/client/resource IDs and incarnation; include attachments, old revisions/executions, federation and actors able to assign/use/change workloads. UAMI listing alone does not enumerate every holder, especially outside this RG. |
| Denies | Preserve operations, scopes, principals/exclusions, child inheritance and all exposed semantics. A deny is not a grant. Do not erase an allow using an unsupported deny, a deny that excludes the subject, or one covering only a different operation. Strict v1 does not rely on removable/unknown denies to prove historical safety. [EXT9] |
| Other paths | Group/PIM/delegated authority, public blobs, HNS/ACL, local-user/SFTP and alternate endpoints must be covered or explicitly unsupported. Networking restrictions are not credential absence. An identity with app-write plus identity-assign rights can have a combined path not evident from either alone. |

### 2.1 Planned identities

**BASE:** `Q:140-162` is the authoritative planned matrix; exact identity readback and set-once principal/client IDs are required (`Q:1227-1235`).

| Subject | Planned rights/configuration | Capability assessment |
|---|---|---|
| `w0` | AcrPull; Blob Data Contributor on `s8-data` and `s8-authority`; Data Reader on `s8-control`; own UAMI and archive/control target projections. | **Inference I4:** planned `DirectRead` at archive. Legitimate writer restore does not remove this capability. |
| `drv` | AcrPull; Blob Data Contributor on all three containers, including archive; seed publisher and archive/control target projections. | **Inference I5:** planned `DirectRead`. Manual one-shot execution is not an exemption. The source comment "no ARM right" means no broad deployment right; the data role itself contains some management Actions. |
| `gw` | AcrPull; Data Reader only on `s8-control`; gateway config/signing material, no planned archive grant/target. | **Inference I6:** no direct archive grant in the plan, but inherited/group/acquisition paths remain unproven. Gateway signing material alone is not a Storage credential. |
| `w1` | Still present at base with w0-like archive/authority/control grants and app/UAMI/secrets. | **Inference I7:** planned `DirectRead` at base. Remove from future admission/plan, but retain any historical principal/grant/token-custody evidence. |
| Run principal | Actual authenticated harness/deployment actor, separate from drv; base token arguments pin subscription, not a known actor (`A:103-106`). | **Unknown.** Must inventory actual directory/object identity and delegated actor chain. Applicable Owner/Contributor/UAA/storage-account/workload control is an acquisition witness. |
| Additional evidence subjects | Original resources, other applicable users/groups/SPs, historical identities, external delegation and any separate collector/acceptor. | Not new permitted workload roles. Their relevant rights can defeat the claim. An extra collector must be authenticated and assessed, not silently exempted or mislabeled as run. |

**PROP recommendation:** do not exempt `w0`/`drv`. Mapping seed operations to an upload-only role or separating publisher/verifier lifetimes may reduce privilege, but writer restore needs must be preserved. Neither is a drop-in fix, and neither supplies missing materialization/history proof.

## 3. Exec-free, read-only collection protocol

### 3.1 Transport and scope boundary

**PROP:** use a separately guarded **GET-only** collector, not a relaxation of the existing exact-RG write transport. Its trusted expected RG is:

```text
/subscriptions/82506e98-9fdb-41f5-ab67-031005041a26/resourcegroups/vlite-ha-test-20261126
```

This is the lowercase canonical ARM spelling of the base RG (`Q:100-102`). Parse ARM IDs before canonicalization; retain original spelling in source artifacts. Ancestor reads are evidence dependencies about this RG, never qualification of those broader scopes or authority to write/delete there.

Only HTTPS `management.azure.com:443`, approved endpoint grammars/API/filter combinations and authenticated expected tenant are allowed. Validate before adding authorization; disable redirects; reject userinfo/fragments/extra ports/path traversal/ambiguous encoding/query duplicates. No POST/PUT/PATCH/DELETE, exec, job start, listSecrets/listKeys/SAS issuance, Blob/DFS/Key Vault/Graph data request is part of this collector. `getEntities` MG discovery is POST and is explicitly excluded. The protocol is a design for future authorized collection; **no request below was executed**.

### 3.2 ARM request matrix

Definitions: `SUB` is the fixed subscription; `RG` the exact group; `SA=RG/providers/Microsoft.Storage/storageAccounts/vhas8{runId}`; `BS=SA/blobServices/default`; `C=BS/containers/s8-data`; `M` an authenticated ancestor `/providers/Microsoft.Management/managementGroups/{id}`; `U` an exact run UAMI. Encode each full filter once. Apply every list's bounded paging contract.

| GET request | API version | Required purpose |
|---|---|---|
| `SUB` and `RG/resources` | `2021-04-01` | Verify subscription/directory context and RG resource superset; generic listing is not child-resource completeness. |
| `SA` | `2023-05-01` | Account ID/incarnation/endpoints, Shared Key/public-access controls, HNS/local-user/SFTP/auth/network properties. |
| `BS/containers`, exact `C` and authority/control containers | `2023-05-01` | Exact child set, publicAccess, metadata/incarnation and supported authorization profile. |
| `{scope}/providers/Microsoft.Authorization/roleAssignments` | `2022-04-01` | Scope-centric full assignment records at relevant child/resource scopes, RG, subscription, every ancestor MG and applicable root. Preserve inherited records; do not use cleanup's projection/filter. |
| `SUB/.../roleAssignments?$filter=principalId eq '{objectId}'` and equivalent at validated MG scopes | `2022-04-01` | Principal-scoped discovery for current and every historical subject. Base construction is `A:78-82`; retain foreign-scope findings, never delete them. |
| `SUB/.../roleAssignments?$filter=assignedTo('{objectId}')` and supported validated ancestor equivalents | `2022-04-01` | Complementary group-aware discovery for supported user/SP subjects. Not a substitute for scope-centric enumeration, directory/history closure or eligibility. [EXT10] |
| `SUB/.../roleAssignments?$filter=atScope()`; same under `M` and relevant resource scopes | `2022-04-01` | Explicit inherited/current-scope cross-check; independent child/ancestor collection avoids depending on a scope shortcut. |
| Exact validated returned `{roleDefinitionId}` | `2022-04-01` | Full built-in/custom permission blocks and assignable scopes. Approve root/subscription/MG forms explicitly; no arbitrary URL. |
| `{scope}/providers/Microsoft.Authorization/denyAssignments`, with supported `atScope()` cross-check | `2022-04-01` | Full deny applicability, principals/exclusions and child behavior at relevant child and ancestor scopes. |
| `{scope}/providers/Microsoft.Authorization/roleAssignmentScheduleInstances` and `/roleEligibilityScheduleInstances` | `2020-10-01` | Current/scheduled/eligible PIM authority, applicable subjects/windows and activation paths. Never activate. |
| `RG/providers/Microsoft.App/containerApps` and `/jobs`; exact app/job GET | `2024-03-01` | Inventory all workloads; own identities, image/commands/volumes and approved secret-reference metadata projections. |
| App `/revisions`; job `/executions`; supported exact returned revision/execution GETs | `2024-03-01` | Retained earlier workload identities/configuration and run provenance; current template alone is insufficient. No logs/exec to infer credential absence or disposal. |
| Exact `U`; `U/federatedIdentityCredentials` | `2023-01-31` | Resource/client/principal/directory binding and federation metadata; not proof of no external attachment. |
| `/providers/Microsoft.Management/managementGroups`; exact `M?$expand=path`; `M/subscriptions/{subId}` | `2020-05-01` | Verify trusted expected subscription parent and full ancestry through tenant-root MG. Visible MG list alone is not exhaustive. |
| `/providers/Microsoft.Authorization/roleAssignments?$filter=atScope()` and corresponding root deny reads | `2022-04-01` | Applicable root authorization coverage, only under an explicit predefined reader. Inaccessible root coverage remains unknown. |

The actual URL appends `?api-version=...` and, where applicable, `&%24filter=<encoded-filter>`. The ellipsis in IAM rows denotes the literal `/providers/Microsoft.Authorization` segment, not a wildcard endpoint.

**EXT/source limits:** IAM, Storage, MG and PIM contracts are linked in section 10; API families also match base pins (`A:33-47`). C's section 4.2 explicitly leaves some ancillary ACA revision/MI federation paths unexercised and not independently schema-validated. This merge does not upgrade those paths to validated provider behavior. Endpoint/schema/permission fixture confirmation is a precondition to implementation; unsupported paths cause incomplete coverage, not empty results.

### 3.3 Collection algorithm and fail-closed rules

1. Authenticate trusted run/build/phase plans/baseline/image receipt and actual run actor. Resolve the real archive/authority/operation domain and seed authorization. Load the complete original JSONL, not just latest records. Include historical removed/recreated principals and any separate collector/delegated actor.
2. Verify subscription-to-MG ancestry and directory identity. Enumerate relevant scope-wide assignments/denies/PIM and all direct/group-aware principal queries. Resolve full role bytes and a pinned provider-operation catalogue for wildcard interpretation. Cross-check both directions: ledger grants must match exact readback; live applicable rights must have provenance or be reported as unexpected.
3. Inspect the account's exact properties: `allowSharedKeyAccess` must be explicitly false for this strict profile; account `allowBlobPublicAccess` false and containers no public access. Verify endpoint/account incarnation; refuse enabled or unknown unsupported HNS/ACL/local-user/SFTP/alternate authorization paths. Retain network/auth settings without claiming they prove credential absence.
4. Inspect all relevant workload/identity metadata and admitted injection history, including old revisions/executions/federation. Require safe parser/projection contracts; no credential values or requests for them. Unknown secret custody or capability-bearing external attachments remain blockers.
5. Traverse every list to a documented terminal marker. Require 200/object/array `value`, valid item types, contiguous page records and unchanged logical query. Follow empty nonterminal pages. Validate host/path/API/filter/subject on each continuation, allow only endpoint-approved continuation keys and reject loops, duplicate keys, conflicting IDs or changed queries before sending credentials.
6. Bound pages/response size (base foundation: 50 pages, 16 MiB response, `A:51-52,158-184`) and total bytes/items/requests/depth/time. Exceeding any bound is INCOMPLETE, not truncation. Use only bounded retries for safe GET 429/transient 5xx/timeouts; exhaustion remains unavailable.
7. Replay ledger transitions with before-effect durable intent, complete condition bytes/absence, confirmed parent/principal/scope/role/body/incarnation and exact readback. The base append+flush/set-once protection is useful (`Q:953-1057`), but not external IAM history. Planned/Dispatched/Unknown effects, torn/truncated logs, unconfirmed grants, duplicate operations, unexplained assignment or identity replacement block qualification.
8. Compute direct/acquisition/unknown paths conservatively, including combinations across roles/resources. Do not test access by impersonating identities, reading archive data, acquiring keys or minting SAS.
9. Bracket relevant reads with custody/source versions and reread mutable dependencies on each verifier invocation. Any drift abandons the result. Retain challenge, observation interval, nonsecret artifacts, coverage matrix, witnesses and gaps; the collector returns evidence, not accepted C4.

**Mandatory failure handling:** 401/403, required source/identity/definition/parent 404, malformed/partial body, unknown API/filter, inaccessible ancestry, missing condition version, unsupported action/ABAC/deny semantics, unbounded historical gap, unknown clock or secret-injection provenance all refuse or remain Pending/Unavailable. A cleanup recognized-404 rule is not an IAM-empty rule. Equal pre/post lists are not continuous history.

**Inference I8:** `principalId eq` cannot establish group membership absence (`A:78-82`; [EXT10]). ARM `assignedTo` can add membership-linked evidence, but an empty response does not resolve hidden/history/PIM-for-groups/delegated access. In this ARM-only mode, conservatively treating every applicable read/escalation-capable group grant as potential is safe but may reject harmless groups. A complete directory closure needs separately authorized accepted directory evidence; Graph is outside this collector and was not called. Missing closure remains unknown. The same applies to Lighthouse/tenant-level administrators or issuers not exhaustively visible to ARM.

## 4. Proposed C4 evidence contract

### 4.1 Common types and canonicalization

Use the following closed type notation as the merged schema contract. Every shown field is required; objects reject unknown and duplicate keys recursively. No implicit defaults or nulls except explicitly nullable source condition fields. Arrays have prescribed order. Strings/identifiers are bounded; hashes are lowercase 64-hex; commits full lowercase 40-hex; GUIDs canonical lowercase; run ID 12-hex. JSON integers are lexical unsigned decimal integers in `[0, 9007199254740991]`; reject fractions, exponents, negative zero and unsafe integers. Larger quantities require a separately reviewed version, not lossy conversion.

`C(x)` is RFC 8785/JCS UTF-8, no BOM/newline/whitespace; reject invalid Unicode/duplicate keys before decoding to ordinary maps. New semantic text is printable ASCII under this initial profile; raw nonsecret source bytes remain exact and may contain Unicode. Canonical wire bytes must equal `C(parsed)`. ARM semantic IDs use parsed lowercase canonical spelling; blob prefixes, ETags, condition text and opaque references are never lowercased or Unicode-normalized.

```text
frame(b) = u64_big_endian(byte_length(b)) || b
H(domain,b) = hex(SHA256(frame(UTF8(domain)) || frame(b)))

ArtifactRef = {
  name: "objects/" + raw_sha256,
  raw_sha256: SHA256(exact retained bytes), byte_length: SafeUInt,
  media_type: ApprovedMediaType, retention_revision: ExactRevision
}
Principal = { directory_id: UUID, object_id: UUID }
WorkloadPrincipal = {
  principal: Principal, client_id: UUID, resource_id: ExactArmId,
  incarnation: ArtifactRef
}
Scope = {
  installation_id, scope_id, tenant_id: Hex32, lineage: Hex16, incarnation_id,
  authority: TrustedStoreScope, operations: TrustedStoreScope
}
CampaignBinding = {
  domain: "s8-campaign", resource_group_id: ExactPinnedRg,
  directory_id: UUID, subscription_id: ExactPinnedSubscription, run_id: Hex12,
  scope: Scope, archive: TrustedStoreScope, archive_target_digest: SemanticDigest,
  candidate_commit: Commit, harness_commit: Commit, tool_sha256: Hash,
  image_digest: "sha256:" + Hash, binary_sha256: Hash, platform: Platform,
  phase1_plan: ArtifactRef, phase2_plan: ArtifactRef,
  principals: { drv: WorkloadPrincipal, gw: WorkloadPrincipal,
                run: Principal, w0: WorkloadPrincipal }
}
```

`TrustedStoreScope` binds resolver ID, canonical endpoint/account ARM ID/container and byte-exact prefix, without SAS/query/credentials. `SemanticDigest` includes its existing protocol/algorithm identifier and value: archive-target binding is not redefined as its file hash. `Platform` binds OS, architecture and supported measured filesystem; OCI `linux/amd64` maps explicitly to product `linux/x86_64`, not by unchecked string equality. Artifact roots/revisions are resolved through a trusted retained store, never arbitrary caller URLs/files.

**PROP merge choice:** new artifact names use **raw** SHA-256 for clarity and interchange with D9. B's draft domain-separated artifact digest, if retained as an auxiliary value, has a distinct tagged type; it must not be interpreted as `raw_sha256`. Legacy ledger/WP-B1/B3/K3 bytes and original digest algorithms remain unchanged.

### 4.2 Foundation and live packets

```text
LedgerEvidence = {
  original_jsonl: ArtifactRef, baseline: ArtifactRef, image_receipt: ArtifactRef,
  checkpoint: ArtifactRef, transition_count: SafeUInt,
  historical_principals: [Principal], normalized_grants: [Grant],
  authenticated_history: ArtifactRef, continuity_controls: ArtifactRef
}
Grant = {
  assignment_id, principal: Principal, scope, role_definition_id,
  condition: StringOrNull, condition_version: StringOrNull,
  operation_id, exact_readback: ArtifactRef
}
Scan = {
  kind: ApprovedScanKind, scope, subject, api_version,
  started_at, finished_at, status: "complete"|"incomplete"|"unsupported",
  terminal: Bool, pages: [Page], normalized_facts: ArtifactRef
}
Page = {
  ordinal: SafeUInt, safe_request: ArtifactRef, response: ArtifactRef,
  representation: "exact-nonsecret-response"|"approved-safe-projection",
  projection_protocol, status_code: SafeUInt, observed_at,
  continuation: {kind:"terminal"} | {kind:"next", request_sha256:Hash}
}
C4Foundation = {
  schema: "vlite.s8-c4-foundation/1",
  predicate: "strict-no-archive-reader-capability/1",
  binding: CampaignBinding, seed_authorization: ArtifactRef,
  producer_policy_approval: ArtifactRef, collector_identity: ArtifactRef,
  ledger: LedgerEvidence, scope_chain: [ExactArmId], scans: [Scan],
  expected_scan_matrix: ArtifactRef, evaluator_policy: ArtifactRef,
  provider_operation_catalogue: ArtifactRef,
  credential_history: ArtifactRef, protected_retention: ArtifactRef,
  collected_at, expires_at,
  result: "CANDIDATE"|"REFUSED"|"INCOMPLETE", findings: [TypedFinding]
}
LiveStage =
  { kind:"seed-preflight", seed_intent:ArtifactRef, seed_receipt:ArtifactRef }
  | { kind:"suffix-live", operation_id, attempt_id, fence:SafeUInt,
      reservation:ArtifactRef, custody_before:ArtifactRef,
      custody_after:ArtifactRef, route_history:ArtifactRef }
C4Live = {
  schema: "vlite.s8-c4-live/1",
  foundation: ArtifactRef, foundation_digest: TaggedDigest,
  binding_digest: TaggedDigest, challenge: Hex64, invocation_id,
  stage: LiveStage, producer_policy_approval: ArtifactRef,
  exact_current_ledger: ArtifactRef, ledger_relation: ArtifactRef,
  scans: [Scan], continuity_controls:ArtifactRef,
  started_at, finished_at, expires_at,
  result:"CANDIDATE"|"REFUSED"|"INCOMPLETE", findings:[TypedFinding]
}
SignedC4<T> = {
  payload:T, evidence_digest:TaggedDigest,
  authenticity:{algorithm:"Ed25519",key_id,issuer,signed_at,expires_at,signature}
}
```

`ApprovedScanKind` covers identity, ancestry, assignments, role definitions/catalogue, denies, eligibility, group/delegation closure, account/container/workload state and safe credential metadata. The policy defines closed versioned schemas for referenced matrix/history/checkpoint/projection/continuity/retention artifacts. Unknown sub-schema or missing accepted producer policy is unsupported. This report does not pretend those missing producer contracts already exist.

Mandatory semantic checks:

- Exactly the three allowed workload roles and actual run principal; sorted unique historical/evidence subjects are separate and do not become allowed workload roles. Validate object/client/resource incarnations independently of names. A replacement or unexpected archive-capable subject refuses. In this initial profile role object IDs are distinct; an intentionally shared actor requires a reviewed binding rule, not silent collapsing.
- Scope chain runs archive container -> blob service -> account -> RG -> subscription -> every authenticated MG ancestor through tenant root, plus applicable root authorization coverage. No gaps/cycles or padding. Subject/scope scan matrix is reconstructed by B, not chosen by the submitted matrix.
- Sort grant sets by parsed canonical assignment ID and scans by `(kind,scope,subject)`; retain ledger/page/route chronology rather than sorting it away. Require every planned grant, every original transition and every current relevant assignment, full conditions/roles and historical assignees. Normalized facts are deterministic projections, not independent authority.
- Page ordinals are contiguous, continuation digests link exact safe requests, and every scan reaches documented terminal semantics. A safe projection explicitly identifies its approved projection protocol; B can replay that projection, **not omitted raw fields**. Collection trust must cover the projection's completeness for that schema. If that cannot be accepted, the source is unsupported.
- Require authenticated protected retention and issuer provenance, not merely content-addressed names. Missing bytes/revisions, changed ACLs/retention or a self-built shortened history cannot pass.
- `CANDIDATE` requires no findings, no unknown capability, complete authentic history/coverage and zero reachable read paths. It is never a serialized accepted capability. Negative or incomplete packets retain typed nonsecret findings.
- Suggested verifier-owned limits: 1 MiB envelope, 16 MiB individual raw response/ledger, 50 pages/scan, 4096 scan tuples, depth 32, 256 MiB total unique retained bytes. Limits need implementation qualification; exceeding them is INCOMPLETE. The submitter cannot raise them.

### 4.3 Digests, signatures, freshness and the history limit

For each foundation/live payload use a different digest domain:

```text
binding_digest    = H("vlite.s8-c4-binding/1", C(CampaignBinding))
foundation_digest = H("vlite.s8-c4-foundation/1", C(C4Foundation))
live_digest       = H("vlite.s8-c4-live/1", C(C4Live))
```

The payload has no self-digest/signature field. Its enclosing `evidence_digest` records algorithm/domain/value; the entire payload, including references, times, findings and challenge, is included. Sign the decoded 32 bytes of:

```text
H("vlite.s8-c4-attestation/1",
  C({evidence_digest,algorithm,key_id,issuer,signed_at,expires_at}))
```

using ordinary Ed25519 (application-prehashed message, not Ed25519ph); signature is canonical unpadded base64url of exactly 64 bytes. Trust keys come from independent accepted producer/policy/build/domain/validity/revocation configuration, never the packet. The retained envelope also has a raw-byte SHA-256 via ArtifactRef. Signing is a proposed trust mechanism requiring implementation review, not a claim that base has a signer/library.

**Inference I9:** a signature authenticates the collector's attestation, not Azure's historical completeness; hashes alone authenticate neither. The producer's TLS collection, code/build, protected checkpointing and history/exclusion controls must be independently accepted.

B generates a fresh unpredictable 32-byte challenge per invocation; binds its use to that invocation/stage/operation/fence; rejects replay. Suggested operational bounds are 300 seconds maximum age/duration and 30 seconds trusted clock skew, capped by policy/key/campaign expiry and the oldest mutable observation. These are proposed bounds, not PRD thresholds. Unknown clocks, missing source rereads, expired policy or reused challenge block.

The 300-second bound applies to each call's **live** mutable observations/attestation, not to the age of retained foundation/genesis/CI bytes. The foundation has a separately policy-bounded campaign validity interval; verify its historical signature at collection and its continuing producer/policy/key acceptance, revocation and expiry at use. It supplies retained provenance only: every mutable premise must still be freshly checked by the live packet. An expired or revoked foundation cannot be renewed by changing only the live timestamp.

**Inference I10:** fresh matching snapshots still cannot exclude grant-add/read/revoke between observations or historical offline SAS/key copying. Positive C4 needs an accepted inception-to-use custody/prevention/history source covering all relevant mutation/issuance authorities, or a stronger accepted platform source. Exclusive RG attestation (`S:54-68`), activity logs, five-minute age or two GETs are not that source. This remains unresolved, so an otherwise well-formed packet cannot currently earn positive acceptance.

## 5. Packet B verification on every producer call (C5)

**PROP:** only trusted WP-B4 composition constructs a private, non-deserializable, invocation-scoped `VerifiedCampaignC4`; no fixture/public constructor, enable flag, digest-only approval or serialized `verified:true`.

1. Derive expected domain from trusted seed/deployment/operation context, not request prefixes. Refuse another domain/RG/run/Entra tenant/Vlite tenant/lineage/archive/build/identity before privileged lookups. A read about an ancestor or historical foreign assignment does not qualify that other domain.
2. Verify accepted independent producer/policy/build/key approvals and protected retention. Authenticate actual run/collector identity and coverage permissions for assignment/definition/deny/PIM/ancestry/account/workload readers. A successful ARM request or RG Contributor does not establish directory/root visibility.
3. Load bounded canonical foundation/envelope/artifacts; check both raw and tagged semantic digests, signature, original plan/ledger, genesis/history and binding. Derive the required matrix independently. Reparse complete nonsecret source bytes or the explicitly accepted projection protocol; do not trust normalized facts, `complete`, or `CANDIDATE`.
4. Issue a new challenge; collect/reverify current exact ledger and complete mutable inputs through accepted live readers. Check inheritance/groups/eligibility/delegation, actual role contents/conditions/denies, account/workload/identity configuration, credential custody and continuity. Unsupported authorization semantics or a positive direct/acquisition witness blocks.
5. In seed-preflight, verify authentic WP-B1 genesis and absence of conflicting Create/binder evidence without inventing a reservation/owner. This is **not full K3 closure**. In suffix-live, verify the actual operation/reservation/slot/owner/high-water/fence/target/cancellation before and after the proof.
6. For the actual suffix producer call, independently verify WP-B1, authenticate every raw operation, and run B3 reload/persist with complete E4 genesis/history and exact immutable readback. Require C1-C6 and all K3 protections, genuine empty-roster provenance, holds and drain. Do not replace these with C4.
7. Immediately before a protected effect, verify resource fencing and accepted source/exclusion version guards. Drift abandons this invocation; no "latest wins" repair of expected domain. Unknown/Unsupported preserves custody and Pending; malformed/foreign/positive capability evidence refuses.

| Can reverify with authentic permitted sources | Cannot infer from those observations alone |
|---|---|
| Current assignments/role bytes/conditions/denies/ancestry/account properties/identity attachments; retained artifacts and issuer trust | Atomic global IAM snapshot, invisible/delegated/group rights, historical absence or future exclusion |
| Safe credential/federation metadata and accepted materialization/operation inventories | No copied keys, cached tokens, offline/user-delegation SAS, hidden secrets or already-read archive copies |
| Actual seed authorization, slot/target/owner/fence/cancellation, complete route history and B3 manifests | Authentic C4 from B3; enrollment from ABSENT; current-route or desired-zero as genesis/history |
| Declared image/body, measurement provenance and writer's own trusted runtime checks | In-container memory/file/process absence, no hostile side process, actual EmptyDir destruction |
| Fresh challenge/clock/versions and accepted continuity records | That freshness or an exclusive-use statement is a lock, or that revocation instantly invalidates all outstanding credentials |

Unavailable sources cannot become empty success. No failed check grants claim/advancement, manufactures enrollment, reads K2b on ABSENT, releases holds/custody, deletes archive/old-volume data, refunds Unknown work or authorizes another transfer. Foreign grant discovery never broadens cleanup.

## 6. Typed, versioned, create-only D9 acceptance

### 6.1 Proposed schema

Use the common canonicalization/types above. `EvidenceRef` includes ArtifactRef plus the artifact's original typed semantic digest when applicable. Thus the required capacity measurement/file/record and WP-B1/C4 digests are explicit and unambiguous.

```text
D9Candidate = {
  schema:"vlite.dd009-d9-candidate/1",
  binding:CampaignBinding,
  writer_profile:"disposable-v1", authority_branch:"seeded-absent",
  archive_target:ArtifactRef, archive_target_digest:SemanticDigest,
  capacity:{
    file:ArtifactRef, measurement:ArtifactRef, approved_record:ArtifactRef
  },
  s7:{
    repository:"mahpate/Vlite", implementation_commit:Commit,
    workflow_commit:Commit, ci_run_id:SafeUInt, run_attempt:SafeUInt,
    job_id:SafeUInt, job_name, conclusion:"success",
    counts:{expected:SafeUInt,passed:SafeUInt,failed:SafeUInt,ignored:SafeUInt},
    required_cases_sha256:Hash, retained_result:ArtifactRef
  },
  prerequisites:[
    {kind:"s2-c",implementation_commit:Commit,protocol,evidence:EvidenceRef},
    {kind:"s3-b2",implementation_commit:Commit,protocol,evidence:EvidenceRef},
    {kind:"cr-s4-1",implementation_commit:Commit,protocol,evidence:EvidenceRef}
  ],
  wp_b1:EvidenceRef,
  c4:{foundation:ArtifactRef,foundation_digest:TaggedDigest,
      binding_digest:TaggedDigest,producer_policy_approval:ArtifactRef},
  acceptor_policy:ArtifactRef, valid_from_unix_ms:SafeUInt,
  expires_unix_ms:SafeUInt
}
D9Acceptance = {
  schema:"vlite.dd009-d9-acceptance/1",
  candidate:D9Candidate, candidate_digest:TaggedDigest,
  acceptor:{principal:Principal,authentication_kind,
            authorization_policy:ArtifactRef},
  accepted_at_unix_ms:SafeUInt, verifier_protocol:"vlite.dd009-d9-verifier/1",
  publication_verification:ArtifactRef
}
```

`publication_verification` is the create-only retained verification receipt for this publication, including that call's C4 live digest/challenge, checked dependency versions and results. It must not depend on the acceptance's future hash/name/revision. Later invocations produce separate live receipts referring to the acceptance; they do not mutate it.

`CampaignBinding` explicitly carries exact RG/domain/scope/tenant/target/build/platform/principals, not only a digest of an unspecified context. The candidate's duplicate target binding must equal the trusted resolver's existing semantic target digest and its retained target bytes. No archive-target binder is created by qualification.

Compute `candidate_digest = H("vlite.dd009-d9-candidate/1",C(candidate))`; retain raw SHA-256 of exact canonical acceptance bytes separately. Derive one acceptance key under the trusted operation root by length-framing and hashing `(key-domain/version, campaign-domain, exact-RG, run, installation, scope, tenant, lineage, incarnation, authority-root, operation-root)`. **Exclude candidate/evidence/build hashes from the key** so contradictory candidates collide instead of creating parallel grants. This domain-separated key derivation is not a new archive-target digest algorithm.

S7 must have expected > 0, expected = passed, failed = ignored = 0, complete required-case membership, exact run/job/attempt/commit/workflow provenance, and a retained object proving the required process/isolation protocols on the deployed artifact. Matching source or a passing log phrase alone is insufficient. Capacity file hash is over exact bytes; its internal measurement digest must match the retained measurement bytes. Use the actual product parser, approved record/envelope/arithmetic and runtime platform checks (`CAP:93-156`), not hash presence alone.

### 6.2 Authenticated admin verb and transaction

**PROP API:** `POST /v1/admin/tenant-deployment-qualifications/dd009-d9/accept` with a closed request `{schema, idempotency_key, expected_candidate_digest, candidate}`. This is a product-admin request, not part of the GET-only ARM collector and not an existing endpoint/CLI flag.

Authenticate configured product admin and authorize the immutable principal for this exact verb/RG/run/scope/tenant. Refuse open/development admin, anonymous, read-only/scoped data credentials and request-selected acceptor identity. Existing managed-deployment auth already rejects open mode (`AD:1279-1295`), but this endpoint/policy is new. ARM Owner or drv Blob Contributor is not product admin authority.

The drv step needs a new, short-lived, file-projected credential scoped to this verb and campaign tuple, or a separate authorized acceptor must call the verb. Record whoever actually authenticated; do not label a human as acceptor if only drv authenticated. Do not grant drv broad admin/ARM rights to close this gap. Protect acceptance/evidence retention from drv's existing broad container Contributor rights; content-addressing alone is not immutability. A separately protected container/namespace/publisher is preferable but requires explicit plan/grant review.

Ordered behavior:

1. Authenticate/authorize, validate canonical bounded request, derive expected key from trusted matched context, compare candidate digest and reject all non-`s8-campaign` domains/foreign RGs.
2. Verify every dependency and current live-checkable field, accepted producer/policy, S7 provenance, exact artifact/runtime/capacity, authentic WP-B1 and fresh seed-stage C4. Missing S2/S3/K3/S7/C4 stays `qualification_missing`.
3. If an acceptance exists, require exact candidate and acceptor identity plus trusted publisher/retention provenance. Perform fresh checks even on retries; return original bytes/time, never restamp. A different candidate/acceptor conflicts.
4. If absent, persist the publication-verification receipt first, construct server-owned acceptance bytes, and issue atomic `Cond::Create` / `If-None-Match: *`. Exact-read and verify resulting bytes/publisher/revision before success. Never read-then-unconditional-PUT, update, replace or merge.
5. Conflict/ambiguous create requires exact readback of that one key. Adopt only the same authentic candidate/acceptor after live verification; different bytes conflict. Missing/unreadable/uncertain readback is explicit Unknown/503, never fabricated success or a write at another name.
6. Recheck mutable authorization/campaign/source guards before publication/return. If drift follows a write, retain the historical immutable object but return explicit failure; only subsequent valid live verification can make it usable.

Proposed outcomes: 201 confirmed new object; 200 exact verified retry; 400 malformed/canonical/digest failure; 401/403 auth/policy failure; 409 domain/binding/dependency/change/conflict refusal; 503 unavailable verification or unknown persistence. Detailed nonsecret audit codes are required; an existing external `qualification_missing` response may wrap them, never hide unknown as qualified success. D9 private proof/runner types are non-deserializable and invocation-scoped, not this wire object.

### 6.3 Every-invocation rules and revocation

Apply fresh checks at acceptance publication/retry, readiness used to act, each work/resume/takeover, and every B producer call. Re-resolve scope/tenant/target, current campaign/policy/acceptor authorization/revocation/expiry, deployed image/binary/platform and writer capacity, retained dependency versions/hashes/provenance, WP-B1 and fresh B C4. Once reservation exists, also check actual custody/route/fence/C1-C6. Immutable-content caching may only optimize behind current trusted version/provenance checks; no cached `qualified=true`.

An authenticated append-only campaign-ended/revocation source is a proposed additional dependency, not an existing mechanism. If unavailable, future authority remains unavailable. Revocation/expiry stops new acting effects but cannot undo landed T, release held custody or delete protection. Changed evidence requires a new run/key, not replacement of old acceptance.

## 7. S8 drv-step ordering and cycle-free production

**PROP:** a new explicit harness protocol is required. Preserve current Run/Image refusal until separate authorization. The following is the intended future sequence, not an execution transcript.

1. **Offline plan/preflight:** remove `w1` consistently from apps/UAMIs/grants/body/secret allowlists/provisioning/scenarios/commands/cleanup. Keep historical audit subjects. Admit only `w0/gw/drv` workload identities plus actual run actor. Predetermine immutable drv-step jobs, fixed request locators, protected evidence/admin credential transport and all resulting grants/resources. Verify accepted prerequisite/S7/approval availability before cloud activity.
2. **Phase 1:** after separate go, capture original baseline once, create run ACR and build production image/receipt as `R:117-136` describes. Extend receipt with executable SHA-256 extracted from the exact deployed image digest and explicit platform mapping. Keep host tool hash separate. No barrier test image or mutable tag as deployed evidence.
3. **Phase 2 provision/import:** compare to original baseline plus exact imported ACR, confirm identity/body markers, create `w0/gw/drv` UAMIs/account/containers/reviewed grants through durable ledger, bind principal/client readback. Exclusive-use attestation remains an operational precondition, not C4/exclusion.
4. **Probe before any writer app:** create the admitted drv probe job first; run its own immutable template, no execution override. Use writer-equivalent resources and EmptyDir mount, direct-child `/data` image root, exact image digest. Retain exactly one successful authenticated execution's strict measurement bytes and execution provenance; failed/duplicate/stale/foreign log lines refuse. The product probe is authority-independent (`PROBE:1-38`), so no bootstrap or D9 is needed to measure.
5. **Generate capacity:** compare probe binary/platform to image receipt; apply approved capacity record/envelope and checked volume/scenario arithmetic (`R:644-680`). Retain measurement, approved record and exact capacity file before creating w0. Project capacity via admitted startup wiring. The drv probe is not a measurement of w0's later EmptyDir; w0 must verify its own running executable/platform/root/capacity at startup/use.
6. **Create remaining resources/jobs:** create w0/gw and every predictable seed/D9-produce/bootstrap drv-step job with fixed admitted commands/locators/volumes; keep w0 unrouted. Confirm exact resources/grants and no Unknown effects before checkpoint. Base w0,w1,gw,drv order (`Q:1124-1149`; `R:140-150`) is not this proposed sequence.
7. **Authentic seed genesis:** execute the accepted seed/WP-B1 path and retain authentic ABSENT intent/receipt/approval before C4 foundation/D9. Do not run same-tenant Create, manufacture enrollment or insert archive-target binding. This is not the bootstrap transfer.
8. **Checkpoint and C4 foundation:** retain full exact ledger bytes through checkpoint, historical/current principal inventory and inherited subscription/MG coverage, configuration/genesis/history/retention/continuity evidence. Independently accepted policy/producer must already exist. Under the currently planned w0/drv grants, **Inference I11:** this step must stop with a capability witness, not advance to positive D9.
9. **D9-produce drv step, only if prerequisites can actually pass:** publish canonical candidate to an already admitted fixed control locator; drv resolves it and calls the authenticated admin verb. Server independently verifies and creates/reads back acceptance. Retain exact response/acceptance/publication-verification references. A client/HTTP dispatch alone is not acceptance.
10. **Bootstrap only after current acceptance verification:** invoke the admitted reserve/bind/work flow; once actual L/T/reservation/slot/fence exists, obtain suffix-live C4 and full B C1-C6 proof on every relevant invocation. Distinguish T landed, E4 route published, claim/first head, service readiness and suffix Pending. Do not introduce a renamed successor w1 or enable readers.
11. **Decision-33 outcome:** even a qualified implementation cannot close the inaccessible old bootstrap volume. Preserve Unknown/Pending/custody and blocked second-transfer rows (`P:3478-3496`). Do not claim bootstrap suffix Complete.

Cycle rules:

- **Candidate/job/ledger:** job bodies contain fixed admitted request locators, not future C4/candidate/acceptance digests. All configuration-changing resources/jobs exist before the foundation checkpoint; publish request data afterward through the fixed authenticated retained protocol. No self-hashing job body/ledger cycle.
- **Full ledger versus later starts:** the foundation binds exact bytes through checkpoint `n`. Each live packet binds the **full current** ledger and authenticates its relationship to that prefix. Only explicitly pre-admitted starts/receipts/data publications with known jobs/identities/effects may extend it; their effects and credential/materialization consequences still need verification. No grant/identity/body/configuration change is an innocuous suffix. Unexplained or Unknown tail entries block; configuration change requires a new reviewed candidate/run. This proposed versioned transition protocol is missing implementation, not permission to omit ledger lines.
- **Prebootstrap versus suffix:** seed-stage D9 verifies producer capability/genesis without inventing future route/owner proof. Actual C3/custody is supplied later by the real operation. S7 process evidence must preexist S8; it must not depend on S8 completing an intentionally Pending suffix.
- **Stable versus live C4:** D9 retains foundation digest; publication receipt and each later invocation bind new challenge-specific live digests, exact current ledger and actual stage. A changed challenge is normal; changed foundational binding/authorization is not.

## 8. Red-first acceptance tests and named mutants

**PROPOSED; NOT EXECUTED.** The collector/B/D9 implementations do not exist as the composed feature at this base. Add focused behavioral tests in existing harness/admin/transfer suites and narrowly scoped new modules; no live credentials/network in fixtures. Record actual failing assertions before implementation, green results after, and each compiling/executable mutant's behavioral kill. Missing APIs/compile failures are not killed behavioral mutants. Positive synthetic fixtures must be labeled model-only and cannot silently omit w0/drv.

### 8.1 Harness collector/producer

| Test/oracle | Named mutant(s) |
|---|---|
| Base and dropped-w1 matrix both identify w0/drv archive DirectRead; no rd does not help. | `HC01_ExemptWriterDriver`, `HC02_ReaderRoleNameOnly` |
| Revised plan excludes w1/rd but retains historical principals and audited actual run actor; extra step jobs/storage/grants explicitly enumerated. | `HC03_RestoreW1`, `HC04_CurrentPlanOnly`, `HC05_OmitRunActor` |
| Clean RG plus subscription/MG/root/custom-role/group/PIM/Lighthouse gap blocks; direct principal lookup never substitutes for closure. | `HC06_DropAncestors`, `HC07_DirectEqualsGroupClosure`, `HC08_IgnoreEligibility` |
| Owner/Contributor/UAA/Storage Account Contributor acquisition paths detected; scope matters; container-only delegation action is not account authorization. | `HC09_DataActionsOnly`, `HC10_IgnoreScope` |
| Conditional plus unconditional union, custom wildcard role, role-local exclusion, deny exclusions/child semantics and unknown attributes handled conservatively. | `HC11_AnyConditionExcludes`, `HC12_AnyDenyWins`, `HC13_NotActionsGlobal` |
| Shared Key false/null/omitted/true, direct OAuth and UDS history; unknown secrets/old revisions/federation remain blockers without retrieval. | `HC14_SharedKeyFalseMeansNoReaders`, `HC15_MetadataNamesProveCustody` |
| Final-page grant, empty nonterminal page, loop/foreign host/filter/API/path changes, duplicate keys/IDs and boundary N/N+1; no credentialed foreign send. | `HC16_FirstPageComplete`, `HC17_FollowAnyNextLink`, `HC18_ErrorsAreEmpty` |
| Fake sender tripwire rejects POST getEntities, listSecrets/listKeys/SAS/Blob/Graph/Key Vault/exec and all writes; MG reader cannot broaden cleanup. | `HC19_BroadenWriteGuard`, `HC20_RetrieveSecretsForProof` |
| Torn/shortened/rebound ledger, unknown create, unledgered grant or same-name new principal fails even with recomputed hashes. | `HC21_LatestLedgerOnly`, `HC22_SelfAuthenticatedHistory` |
| One event trace enforces phase1 -> phase2 identities -> drv probe -> capacity -> confirmed jobs -> authentic seed -> checkpoint/C4 -> acceptance -> bootstrap. | `HP03_BootstrapBeforeAccept`, `HP04_WriterBeforeCapacity` |
| Probe own template/mount/resources; host binary cannot replace image hash; exact measurement-byte/capacity linkage and writer's own runtime check. | `HP05_ProbeTemplateOverride`, `HP07_UseHostHash`, `HP08_ReencodeMeasurement`, `HP09_SkipCapacityLink` |
| Fixed locators avoid digest cycles; full ledger tail verified, configuration drift invalidates; start receipt is not arbitrary mutation permission. | `HP12_IgnoreLedgerDrift`, `HP13_MutateJobForCandidate`, `HC23_IgnorePostCheckpointTail` |
| Acceptance timeout/readback failure stops bootstrap; Run/Image retain separate go gate; Unknown stays Pending/no readers/second transfer. | `HP14_AcceptOnHttpDispatch`, `HP15_BypassLiveGate`, `HP16_AcceptanceClosesOldVolume`, `HP17_EnableReaders` |

### 8.2 Packet B verifier and evidence format

| Test/oracle | Named mutant(s) |
|---|---|
| Realistic dropped-w1 grants refuse; only an explicitly synthetic zero-capability model produces a private call-scoped result. | `B-C4-M01-role-name-only`, `B-C4-M12-run-principal-exempt` |
| One-at-a-time RG/domain/run/directory/Vlite tenant/lineage/target/prefix case/build/object/client/incarnation/fence substitutions refuse before effects. | `B-C4-M05-scope-reuse`, `B-C4-M16-w1-still-allowed` |
| B3 empty manifest/desired-zero/current route cannot substitute for C4; every C1-C6 omission independently blocks; ABSENT never reads K2b. | `B-C4-M04-b3-authorizes`, `B1_desired_zero`, `B10_ABSENT_calls_K2b` |
| Independently require ancestor/group/eligibility/role bytes/denies/conditions; inaccessible scope/definition/403/404/429/limits remains incomplete. | `B-C4-M02-rg-only`, `B-C4-M03-principal-filter-is-group-closure`, `B-C4-M07-guid-only-definition`, `B-C4-M08-errors-are-empty` |
| Two calls mutate each live source/custody/policy/key/revocation; fresh reads/challenge required even with same acceptance. Equal endpoints across a known gap do not prove history. | `B-C4-M06-cached-pass`, `B-C4-M14-attestation-is-lock` |
| Recomputed hashes/fake signer/wrong issuer/build/revoked key/challenge replay/unknown clock/expired oldest observation refuse. | `B-C4-M10-sha-authenticates`, `BF01_ChallengeReplay`, `BF02_AgeOnlyFreshness` |
| Independent Rust/PowerShell canonical vectors, exact raw legacy bytes, framed byte lengths, digest domains and exclusions; strict duplicate/unknown/unsafe-number/Unicode/BOM tests. | `BF03_SerializerOrder`, `BF04_CharacterLength`, `BF05_NoDomain`, `BF06_PermissiveJson` |
| Foundation digest remains stable while live challenge/stage digest changes; prebootstrap cannot fabricate owner, suffix stage must contain real custody; raw and semantic digests cannot substitute. | `BF07_LiveEqualsFoundation`, `BF08_FakePrebootstrapCustody`, `BF09_DigestTypeConfusion` |
| Tampered/missing retained bytes, projection falsely labeled raw, unaccepted projection or altered matrix/history fails; protect raw-byte/retention provenance. | `BF10_TrustNormalizedFacts`, `BF11_ProjectionIsRaw`, `BF12_RequestChoosesMatrix` |
| E7 B1-B10 preservation: full operation/binding/route history, immutable readback, v1 goldens, exact drain/E4/holds; inaccessible old volume still Unknown/custody held. | `B3_SkipAncillaryHistory`, `B4_GuessedBindingRoot`, `B5_CachedOwner`, `B6_CurrentRouteOnly`, `B9_SkipReadback`, `B-C4-M15-c4-closes-old-volume` |

### 8.3 D9 admin/consumer

| Test/oracle | Named mutant(s) |
|---|---|
| Closed typed schema/domain/RG/target/build/platform/capacity/S7 fields each independently changed -> refusal; exact artifact and case membership required. | `AP04_RgPrefixMatch`, `AP05_AnyDomain`, `AP06_OmitTargetOrTenant`, `AP07_AnyPassingLog`, `AP08_CountsOnly`, `AP09_SkipPrerequisite` |
| Anonymous/open/read-only/blob role/forged acceptor/wrong campaign policy cannot publish; actual authenticated principal is retained. | `AP12_OpenModeAdmin`, `AP13_TrustRequestAcceptor`, `AP14_BlobRoleIsAdmin` |
| Same binding with changed evidence conflicts at same key; concurrent identical calls create once; exact retry returns original bytes/time after live rechecks. | `AP15_KeyIncludesCandidateHash`, `AP16_UnconditionalPut`, `AP17_RestampRetry`, `AP23_ReplaySkipsAuth` |
| Applied/unapplied/unknown create and 409/412, identical/different/missing/unreadable readback handled explicitly; no fabricated success. | `AP18_ConflictMeansSuccess`, `AP19_UnknownMeansApplied` |
| Wrong store/URL/revision, retained byte tamper or writable/deletable acceptance provenance refuses. | `AP20_DigestPresenceOnly`, `AP21_AllowRequestUrl`, `DA01_ContentAddressIsImmutability` |
| Every readiness/work/resume/takeover/retry rechecks live C4, actor policy/revocation, runtime/capacity and source versions; intervening fence change prevents effects. | `AP22_CachedQualification`, `AP24_SkipLiveC4`, `AP25_IgnoreFence`, `AP26_AgeOnlyFreshness` |
| Qualification is implementation/campaign evidence, not old-volume closure, reader enablement or K2b authority. | `AP27_QualificationImpliesClosure`, `AP28_AbsentCallsK2b` |

Existing fake transport checks are a foundation only. New protocol tests, independent canonical/signature vectors and actual accepted provider/history/retention qualification are separate requirements; no green fake result may be labeled campaign C4 success.

## 9. Executed checks, gaps and final recommendation

### 9.1 Actually executed by this merge worker

| Check | Result and limit |
|---|---|
| `git status --short`, `git rev-parse --verify 9d39abab`, `git rev-parse HEAD` | HEAD equals full pinned base; initial worktree contained the supplied untracked report directory. No source modifications were present. |
| Read all three prerequisite reports; inspect requested base PRD/code/readiness/safety; `git show` exact historical E7 sections 3.2/4.4/5; inspect probe/capacity/refusal/ledger evidence | Static evidence/citation reconciliation only; not live validation. |
| `pwsh -NoLogo -NoProfile -NonInteractive -ExecutionPolicy Bypass -File .\deploy\azure-container-apps\ha\s8-arm-transport.test.ps1` | **Exit 0; 323 checks passed.** Existing fake-ARM suite only, including principal discovery/paging, ownership/conditions/async/cleanup guards. No live sender/token acquisition. TEMP/TMP/.NET home were directed to a unique task-specific directory outside checkout and that directory was removed. |
| Strict .NET UTF-8 decode, nonempty/1-MiB size bound, balanced Markdown fences, `git diff --check`, tracked source diff against base and full untracked status | Passed delivery/scope checks. The supplied prerequisite reports remain separate inputs; only this assigned merge report was created by this worker. These checks do not validate C4/D9. |

The prerequisite reports additionally describe parser checks, plan probes, public-document retrieval and limited schema/hash fixtures (C section 8; B section 11; D section 10). These are **reported upstream results, not merge-worker executions**. C's independently reported 323-check fake suite agrees with the merge-worker rerun. B's synthetic digest/schema-reference checks are not Draft 2020-12 or real verifier validation. No upstream result demonstrates accepted C4/D9.

### 9.2 Required but not executed: INCOMPLETE

No Azure read/write/authentication, directory/ancestor permission check, real run ledger/account/workload credential inventory, SAS/key/token custody/history proof, provider-condition/propagation check, CI dispatch/S7 process run, authenticated D9 admin integration, real runtime probe/capacity/bootstrap or old-volume validation was executed. Those are prohibited or unavailable in this report-only assignment.

The merged collector/schema/sub-schemas/B verifier/admin producer/private qualification/continuity/revocation/retention integrations are proposals, so their red/green/mutation tests and cross-runtime canonical/signature vectors could not be run against implemented behavior. No source/test additions were permitted. No Rust build, full HA matrix or Windows PowerShell 5.1 rerun was undertaken for this report-only merge; the directly relevant existing offline transport suite was used. No dependencies were installed.

### 9.3 Exact residual risks and recommendation

**Inference I12:** this RG-only C4 design does **not** prove general production IAM history, absence of credentials in other RGs, global directory/delegated authority exclusion, no historical/hidden SAS or copied secrets/tokens, no already-exfiltrated archive bytes, atomic IAM exclusion, instantaneous revocation, actual in-container no-reader behavior, or future safety after an unobserved mutation. A run ledger can completely record harness effects while missing external effects. A compromised trusted signer can attest false observations. Role/ABAC/group/PIM/account mutations and eventual consistency remain relevant even within this RG.

It also does **not** prove C1-C3/C6 by itself, replace WP-B1/B3/K3, enable readers on a design-B tenant, create CR-HA-R1 bindings, authorize general ARM takeover, close inaccessible ACA EmptyDirs/construct PlatformDisposed, refund Unknown work, release custody, permit epoch restart or unblock a second seeded transfer. Decision 33 remains controlling even for a future qualified implementation.

**PROP recommendation:** accept this as a conservative static design only. First resolve the literal w0/drv capability contradiction and identify an actually accepted inception-to-use credential/authorization custody or prevention source; do not waive either with names, hashes or attestation. Then implement the amended harness/typed contracts/protected publication/B verifier and execute the red-first suites before seeking separate campaign authorization. If these prerequisites cannot be supplied, the correct persistent outcome is refusal/Pending and **C4/D9 qualification NOT PASSED**, not a nominally successful acceptance record.

## 10. Retained external contract citations

These are public sources cited by the prerequisite research; they were not Azure resource calls or independently fetched by this merge worker. They support published semantics, not deployed-state claims.

- **EXT1:** [Storage built-in roles](https://learn.microsoft.com/en-us/azure/role-based-access-control/built-in-roles/storage), including Blob Data Contributor/Reader/Delegator and Storage Account Contributor.
- **EXT2:** [Role definitions](https://learn.microsoft.com/en-us/azure/role-based-access-control/role-definitions), Actions/DataActions, wildcard and exclusion semantics.
- **EXT3:** [ABAC conditions overview](https://learn.microsoft.com/en-us/azure/role-based-access-control/conditions-overview).
- **EXT4:** [Prevent Shared Key authorization](https://learn.microsoft.com/en-us/azure/storage/common/shared-key-authorization-prevent), explicit false/null and SAS distinctions.
- **EXT5:** [SAS overview](https://learn.microsoft.com/en-us/azure/storage/common/storage-sas-overview), client-side generation and issuance-audit limits.
- **EXT6:** [Get User Delegation Key](https://learn.microsoft.com/en-us/rest/api/storageservices/get-user-delegation-key), issuance scope/action; cited, never invoked.
- **EXT7:** [Privileged built-in roles](https://learn.microsoft.com/en-us/azure/role-based-access-control/built-in-roles/privileged), Owner/Contributor/UAA definitions.
- **EXT8:** ACA `2024-03-01` official [ContainerApps](https://raw.githubusercontent.com/Azure/azure-rest-api-specs/main/specification/app/resource-manager/Microsoft.App/ContainerApps/stable/2024-03-01/ContainerApps.json), [Jobs](https://raw.githubusercontent.com/Azure/azure-rest-api-specs/main/specification/app/resource-manager/Microsoft.App/ContainerApps/stable/2024-03-01/Jobs.json), [CommonDefinitions](https://raw.githubusercontent.com/Azure/azure-rest-api-specs/main/specification/app/resource-manager/Microsoft.App/ContainerApps/stable/2024-03-01/CommonDefinitions.json), separating secret retrieval from configuration metadata.
- **EXT9:** [Deny assignments List For Scope](https://learn.microsoft.com/en-us/rest/api/authorization/deny-assignments/list-for-scope?view=rest-authorization-2022-04-01).
- **EXT10:** [Role assignments REST listing](https://learn.microsoft.com/en-us/azure/role-based-access-control/role-assignments-list-rest), principal/group filters, scope inheritance and Lighthouse visibility limits.
- **EXT11:** Role assignments [List For Scope](https://learn.microsoft.com/en-us/rest/api/authorization/role-assignments/list-for-scope?view=rest-authorization-2022-04-01), [List For Subscription](https://learn.microsoft.com/en-us/rest/api/authorization/role-assignments/list-for-subscription?view=rest-authorization-2022-04-01), and [Role Definitions Get By ID](https://learn.microsoft.com/en-us/rest/api/authorization/role-definitions/get-by-id?view=rest-authorization-2022-04-01).
- **EXT12:** [Storage Account Get Properties](https://learn.microsoft.com/en-us/rest/api/storagerp/storage-accounts/get-properties?view=rest-storagerp-2023-05-01).
- **EXT13:** PIM [eligibility schedule instances](https://learn.microsoft.com/en-us/rest/api/authorization/role-eligibility-schedule-instances/list-for-scope?view=rest-authorization-2020-10-01) and [assignment schedule instances](https://learn.microsoft.com/en-us/rest/api/authorization/role-assignment-schedule-instances/list-for-scope?view=rest-authorization-2020-10-01).
- **EXT14:** MG [List](https://learn.microsoft.com/en-us/rest/api/managementgroups/management-groups/list?view=rest-managementgroups-2020-05-01), [Get/path](https://learn.microsoft.com/en-us/rest/api/managementgroups/management-groups/get?view=rest-managementgroups-2020-05-01), [subscription association](https://learn.microsoft.com/en-us/rest/api/managementgroups/management-group-subscriptions/get-subscription?view=rest-managementgroups-2020-05-01); [Entities List](https://learn.microsoft.com/en-us/rest/api/managementgroups/entities/list?view=rest-managementgroups-2020-05-01) is POST and excluded.
- **EXT15:** [Graph service-principal transitiveMemberOf](https://learn.microsoft.com/en-us/graph/api/serviceprincipal-list-transitivememberof?view=graph-rest-1.0), a possible separately authorized directory source, outside the ARM-only collector.
- **EXT16:** [RFC 8785](https://www.rfc-editor.org/rfc/rfc8785), proposed new-record canonicalization; not a claim that base serializers implement JCS.
