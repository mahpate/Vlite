# DD-009 WP-B1: authentic seeded-ABSENT genesis

**Baseline:** `ee1d9ac7faeba625f84457b55ba7bbebea7a9a74` (`ee1d9ac7`).

**Owners:** S5, seed facade and verifier; S2, CLI admission and target plumbing.

**Status:** implementation-ready design proposal, pending the three owner/coordinator rulings in section 9. **INCOMPLETE for implementation and production validation. Gates stay NOT PASSED.** No source changes, implementation tests, or live qualification are claimed.

## 1. Decision and existing constraints

Implement C1 as an explicit approval captured **before a fresh seed is made**, then retain an acyclic chain from that approval through the actual generated lineage, seed receipt, publication receipt, and final authorization. Never infer approval from empty inventories, `disposable-v1`, a successful seed publication, or `desired == 0`. Never retrofit approval onto an already-created legacy seed.

Decision 32(b) expressly assigns the approval and verifier to WP-B1, requires all C1-C6, leaves C4 production IAM history unqualified, and makes enabling readers on design-B tenants unsupported (`docs/projects/feature-aca-ha/design-tenant-provisioning/design-tenant-provisioning.prd.md:3192-3218`). This brief implements **C1 only**. WP-B4 must still compose C2-C6, authenticated K1, WP-B3 evidence, immutable inventory persistence, positive drain, E4 readback, archive holds, and suffix fencing. No new dependency, HTTP status/code contract, reader-enablement path, or gate relaxation is proposed.

### Baseline evidence ledger

Every source citation in this report is against the baseline above; ranges identify the existing behavior, not proposed code.

| ID | Existing behavior and evidence |
|---|---|
| E1 | `Publish` currently has stores, policy, installation, scope, staging, seed ID and database config, but no tenant or approval; `PublishReceipt` `/1` contains only schema, seed-receipt digest, writer ID, epoch, head: `src/server/tenant_provisioning/seed/bootstrap.rs:15-34`. Thus there is no seed-publish approval intent in this input/receipt contract. |
| E2 | Current order is encryption/policy checks, seed, authority read/create with generated lineage and `DisposableV1`, identity validation, recovery/admission checks, guard, one claim, baseline, owner and ordinary HA publication, then recovery: `src/server/tenant_provisioning/seed/bootstrap.rs:56-145`. Recovery validates unchanged authority, Serving writer/epoch, scope/lineage, V5 dimensions, zero live records, one matching seed database and an unindexed head: `src/server/tenant_provisioning/seed/bootstrap.rs:225-274`. |
| E3 | The publication receipt hashes the **exact on-disk seed-receipt bytes**, is compact JSON plus LF, is created exclusively and synced; an existing publication receipt is presently adopted by parsed equality, not exact-byte equality: `src/server/tenant_provisioning/seed/bootstrap.rs:266-314`. The offline facade has no control-state, guard, routing, listener or lifecycle-journal writes: `src/server/tenant_provisioning/seed/bootstrap.rs:71-72`; its documented old remote-write set is authority/owner/ordinary HA objects: `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-seed-publish.md:75-77`. WP-B1 deliberately adds only its own coordination evidence objects to that set. |
| E4 | Seed configuration digest includes pinned database choices and the initialization-manifest digest, not a reader approval: `src/server/tenant_provisioning/seed.rs:156-184`. Engine seed receipt `/1` binds operation ID, config digest, numeric lineage and database digest; local paths use the validated seed/operation ID: `src/server/tenant_provisioning/seed.rs:187-219`. Database creation generates the lineage; existing artifacts are verified rather than overwritten, and the receipt follows database close/sync/hash: `src/server/tenant_provisioning/seed.rs:320-397`. Verification checks receipt identity/config/schema, database digest and inspected lineage: `src/server/tenant_provisioning/seed.rs:414-448`. |
| E5 | `SeedPublication` is the parent adapter over private seed types: `src/server/tenant_provisioning.rs:2956-3009`. Actual authority flag parsing and seed-publish admission are in `writer_authority.rs`, **not** the binary: `src/server/writer_authority.rs:49-59`, `114-153`, `209-285`. Admission checks policy target agreement and disposable policy before facade effects: `src/server/writer_authority.rs:253-284`. CLI lineage and writer ID are deliberately outputs: `src/server/writer_authority.rs:209-213`. |
| E6 | Shared CLI flag parser takes one value per allowed flag, refuses unknown/duplicate/missing-value flags without echoing argument contents: `src/server/gateway_mode.rs:1268-1297`. Binary delegates `authority` to `server::authority_command` on a blocking task, prints the returned JSON or error and uses normal success/failure exits: `src/bin/vlite-server.rs:1810-1852`. |
| E7 | `WriterAuthority::connect` reads target bytes, connects, re-reads for consistency, parses and retains the target, but does not retain those bytes as a field: `src/server/writer_authority.rs:394-421`. `cloud_backup::Target` has account, data/coordination containers, prefix, endpoint, auth mode and client ID, and no secret: `src/server/cloud_backup.rs:248-271`. `Sets::coordination` exposes the actual metadata store and prefix: `src/server/cloud_backup.rs:1214-1218`. |
| E8 | Object references are exactly `{name,sha256,etag}` and authority is a required union: `src/server/reader_apply/closure.rs:27-51`. K3 only checks an ABSENT object's suffix `/no-readers-authorization.json`, generic ref validity and inventory SHA shape at shape admission; this is **not** full path or record authentication: `src/server/reader_apply/closure.rs:696-698`, `763-774`. V2 golden wire has `authority.no_readers_authorization`: `src/server/reader_apply/closure/authority_tests.rs:27-45`. |
| E9 | K3 port methods default to unavailability, and require verification of tenant, lineage, seed, target and explicit administrator acceptance: `src/server/reader_apply/closure.rs:327-344`. K3 reverifies K1 and compares live epoch/writer/nonce/binding generation before authority I/O, then checks exact authorization hash/ETag, calls the verifier, and compares returned target/configuration hashes: `src/server/reader_apply/closure.rs:880-901`, `936-952`. Returned `AuthorizedAbsent` currently contains only target/configuration hashes: `src/server/reader_apply/closure.rs:153-156`. |
| E10 | **Two distinct target hashes:** K1's `EnrollmentTarget.archive_target_sha256` hashes exact archive-target input bytes, whereas `EnrollmentBinding.target_sha256` hashes serialized, claim-specific `EnrollmentTarget`: `src/server/reader_apply/enrollment.rs:193-224`, `229-257`. K1 validates Serving/disposable authority, locator, claim and first-head consistency before returning a private `VerifiedEnrollment`: `src/server/reader_apply/enrollment.rs:96-190`, `229-257`; reverify is available: `src/server/reader_apply/enrollment.rs:38-61`. A seed-time record cannot predict the later claim-specific hash. |
| E11 | `StoreError::Unknown` means the request may have applied; `Cond::Create` is If-None-Match `*`; `ObjectStore` returns bytes and actual ETags: `src/server/cloud_backup.rs:128-184`, `193-203`. WP-B3 already demonstrates create-only plus exact readback on success/conflict/unknown and returns the readback ETag: `src/server/reader_apply/no_readers.rs:612-665`. |
| E12 | WP-B3 is explicitly standalone, lacks production source accessors, and supplies no C1/C4/K1/drain capability: `src/server/reader_apply/no_readers.rs:1-4`, `294-318`, `438-442`; `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-no-readers-evidence.md:3-15`. Its route proof needs reservation history and a complete writer-only E4 chain, not a current empty route: `src/server/reader_apply/no_readers.rs:275-291`, `320-380`. Its typed refusal/pending/unsupported model is precedent for a non-HTTP verifier error: `src/server/reader_apply/no_readers.rs:18-73`. |
| E13 | Steps 6-8 remain Prepared/route/finish in order, and desired zero alone is never closure evidence: `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-s5-prefix.md:2485-2500`. K3 still refuses nonempty no-reader memberships/raw pins: `src/server/reader_apply/closure.rs:815-835`. WP-B2 promises unchanged v1 bytes and no production WP-B1 decoder or adapter: `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-k3-v2-authority.md:12-35`. |
| E14 | Existing memory-store facade fixtures cover happy path, partial seed, preexisting seed/authority, claimed-without-head recovery, and head-without-receipt recovery: `src/server/tenant_provisioning/seed/bootstrap_tests.rs:17-85`, `88-219`. Existing injected CLI fixtures use a real temporary staging dir and memory stores: `src/server/writer_authority.rs:1120-1218`. These are appropriate prior art, not validation results from this report. |
| E15 | `Sets::open_archive_ha_at(&HeadRef)` already opens an exact historical/frozen head, checks Published state and manifest hash/epoch, validates manifest metadata, and checks an unindexed baseline's sequence/chain against the database object; it exposes the authenticated manifest in `HaArchive`: `src/server/cloud_backup/archive.rs:245-252`, `443-517`. It does not need the current authority. By contrast `resolve_ha_baseline` explicitly reads the current authority/head: `src/server/cloud_backup.rs:1511-1543`. Reuse the former for historical seed verification; no new archive resolver or archive-file write scope is needed. |

## 2. CLI approval and the compatibility boundary

### Proposed syntax

Keep the existing seed-publish flags. Add a pair, valid **only** on `authority seed-publish`:

```text
--tenant-id <32 lowercase hex> --approve-no-readers absent-v1
```

Both must be present or both absent. Only exact, case-sensitive `absent-v1` is accepted. No environment variable, Boolean default, implicit approval from policy/profile, `--lineage`, or writer-ID input. Validate the pair, tenant grammar, and version before `connect`; validate store/target/policy agreement before any seed/evidence write. Use existing flag/no-echo conventions (E5-E6). An omitted pair follows the existing unapproved path; **it does not fail ordinary legacy seeding**, but that seed can never satisfy WP-B1.

S2 passes a typed `Option<AbsentSeedApproval>` at the facade boundary, where `Some` can only be constructed by a validating constructor. `None` invokes the unchanged legacy `/1` publication. The approved path additionally receives the consistent exact archive-target bytes from the connection, its parsed target, and the tenant. Do not equate tenant with installation ID, scope ID or seed ID: those are different fields, and the old facade carries no tenant (E1).

**Meaning of approval:** an authorized offline operator explicitly chooses the immutable ABSENT-only origin policy for this tenant/seed/target. It is not proof of inventory emptiness or IAM history. Do not invent an authenticated operator subject from an environment username. Authenticity is the trusted CLI admission plus retained create-only coordination-store provenance, under the same trusted-writer/storage boundary as the existing protocols; hashes are integrity/binding, not signatures. A malicious writer able to replace the entire evidence chain is outside this proof. C4 and WP-B4's authenticated tenant/target resolver remain mandatory.

### Legacy behavior

Keep the engine `SeedConfig`, its digest, engine `SeedReceipt` `/1`, and unapproved `PublishReceipt` `/1` bytes/semantics unchanged (E1, E3-E4). Add separate strict approved publication receipt `/2`; do not add defaulted fields to the `/1` structs. Engine `/1` is an input to, **not** evidence of, an ABSENT approval. The **seed publication receipt `/2`** is the receipt whose new approval field satisfies C1.

No upgrading `/1` to `/2` after a seed exists. Adding the approval flags to existing seed files, seed receipts, publication receipts, or a preexisting authority without the matching pre-seed request refuses and preserves everything. A previously approved interrupted run can resume only through its retained exact request and evidence. A subsequent unapproved invocation finding approved-origin evidence must refuse rather than downgrade its publication receipt or skip authorization finalization.

## 3. Exact records, canonical bytes, and locations

All definitions below are **new proposed wire contracts**. Names are relative to the actual coordination store returned by the connected `Sets`, not the archive data container, operation store, or a caller-provided object name (E7). Let `A` be its validated slash-terminated authority/archive prefix, `T` the validated tenant ID:

```text
R = {A}seed-origins/v1/{T}/
Rapproval-request.json
Rseed-receipt.json
Rseed-intent.json
Rseed-publish-receipt.json
Rno-readers-authorization.json
```

The final name ends with K3's required suffix (E8). A fixed tenant root makes a second seed ID conflict instead of opening a new namespace that can be selected as a replacement origin. All object names in references must equal these derived names, not merely have a matching suffix.

### Shared nested types and canonical rules

Fields listed in this section are in **exact serialization order**. Objects have no additional fields.

| Type | Exact fields, in order |
|---|---|
| `Approval` | `schema: "vlite.seed-no-readers-approval/1"`, `mode: "absent"` |
| `Locator` | `account: string`, `container: string`, `coordination_container: string`, `prefix: string`, `endpoint: string|null` |
| `Ref` | `name: string`, `sha256: string`, `etag: string` (existing K3 `ObjectRef` layout, E8) |
| `OriginIdentity` (notation, inline fields below; no flatten) | `tenant_id`, `installation_id`, `scope_id`, `seed_id`, `lineage`, `archive_target`, `archive_target_sha256` |

`Locator` is built from the **validated connected** `Target`: coordination container is the effective container (`coordination_container` or data container); endpoint is the validated explicit endpoint or `null` for the default service endpoint. Do not normalize endpoint aliases as equivalent; compare byte-exact validated strings and refuse differing representations. Auth mode/client ID are not locator identity, but the exact input target digest still binds their original serialized representation. Never include a key, bearer token, credential file path, staging path or store error detail in these objects (the existing Target itself holds no secret, E7).

`lineage` is the nonzero generated engine lineage rendered as exactly 16 lowercase hex; tenant and seed ID are exactly 32 lowercase hex; digests are exactly 64 lowercase hex; ETags are nonempty and opaque, never stripped or re-encoded. Installation/scope must pass the same existing authority validation as the old path. All records/references must stay within the connected target.

Canonical encoding is `serde_json::to_vec` of named, fixed-order structs, compact UTF-8 JSON, **no trailing LF**, no BOM, no maps, no elided optional fields; `null` is explicit. Normal JSON string escaping is serde's existing behavior; no Unicode normalization. Decoders use strict named structs with `deny_unknown_fields`, refuse duplicate fields, null/missing required fields, wrong types, unknown schemas, and after decode require exact equality to canonical re-encoding. Read/hash **exact retained bytes**, never re-serialized parsed input as a substitute.

Exception: `Rseed-receipt.json` is the original engine `/1` receipt copied **byte-for-byte, including its LF**; do not canonicalize or change that protocol (E3-E4). Verify its existing schema/fields, then compare it to the original verified local bytes before retention. All new records have a 64 KiB maximum including local approved publication receipts; bounded reads must also reject a growing/oversized payload. The approved local `/2` receipt uses the same canonical bytes as its remote counterpart, unlike the legacy `/1` writer. Existing legacy receipt limits and handling stay unchanged (E3).

### Schemas (all fields required)

**A. Pre-seed approval request** at `Rapproval-request.json`, in order:

```text
schema = "vlite.seed-absent-request/1"
tenant_id: string
installation_id: string
scope_id: string
seed_id: string
seed_configuration_digest: string
archive_target: Locator
archive_target_sha256: string
no_readers_approval: Approval
```

This is the durable **before-effect approval**. Its target digest hashes the exact consistent target-file bytes used by this connection; its config digest is the existing database `SeedConfig.digest()` (E4, E7). It cannot name a lineage before the engine generates one. This is why a request and finalized intent are separate objects, rather than fabricating a lineage input.

**B. Finalized seed intent** at `Rseed-intent.json`, in order:

```text
schema = "vlite.seed-absent-intent/1"
tenant_id, installation_id, scope_id, seed_id: string
lineage: string
archive_target: Locator
archive_target_sha256: string
seed_configuration_digest: string
database_digest: string
no_readers_approval: Approval
approval_request: Ref
seed_receipt: Ref
```

This is the new **seed intent**, not a tenant-deployment/Create intent. It fixes the actual generated lineage and database digest, and binds approval and seed receipt to the same tenant and target before an authority is created/claimed. Do not put it under `{O}/operations/`: WP-B3 deliberately authenticates and classifies every raw object there (E12).

**C. Approved seed publication receipt** at local `<seed-id>.seed-publish-receipt.json` and `Rseed-publish-receipt.json`, in order:

```text
schema = "vlite.tenant-seed-publish-receipt/2"
seed_receipt_digest: string
writer_id: string
epoch: u64
head: existing HeadRef
tenant_id, installation_id, scope_id, seed_id: string
lineage: string
archive_target: Locator
archive_target_sha256: string
no_readers_approval: Approval
seed_intent: Ref
```

The first five fields preserve the meanings of `/1`; `/2` requires all the additional fields. `seed_receipt_digest == seed_intent.seed_receipt.sha256`; validate the seed receipt's operation ID, numeric-to-hex lineage, config and database digest against the intent. The intent's approval and receipt's approval must both be explicit and identical. The initial head is the normal verified seed baseline, not a later successor head. Recovery uses the existing baseline/recovery checks before constructing this receipt (E2-E3).

**D. Final authorization** at `Rno-readers-authorization.json`, in order:

```text
schema = "vlite.seed-no-readers-authorization/1"
tenant_id, installation_id, scope_id, seed_id: string
lineage: string
archive_target: Locator
archive_target_sha256: string
seed_configuration_digest: string
no_readers_approval: Approval
approval_request: Ref
seed_intent: Ref
seed_receipt: Ref
seed_publish_receipt: Ref
```

Require equality of every repeated binding and the request/intent/receipt reference chain; no optional approval or reference. No desired-count field, reader-enrollment ref, current epoch, current writer ID, or invented inventory digest. The approval is immutable origin policy, not a claim-specific grant.

The reference graph is acyclic: request and engine receipt -> finalized intent -> publication receipt -> authorization. The authorization also directly references the earlier objects for simple bounded verification. Neither intent nor publication receipt contains the authorization's hash/ETag: that would create a cycle. The CLI reports success only after final authorization readback, even though its return value is the `/2` publication receipt.

### Persistence, conflicts, and unknown acknowledgements

Use one private WP-B1 helper for all five remote objects: `put(name, expected_bytes, Cond::Create)` then bounded exact `get(name)` **even after a successful put**. Follow WP-B3's existing pattern (E11), with these specified outcomes:

| Write/readback observation | Required result |
|---|---|
| Put success, conflict, or unknown; exact expected bytes and nonempty readback ETag | Adopt that object. Return `Ref` hashing those bytes with the actual readback ETag, not the put acknowledgement's ETag. |
| Put conflict/unknown; unequal bytes | Typed `Conflict`; preserve, never replace/delete. Semantically equivalent but noncanonical JSON is unequal. |
| Put success; unequal readback | Typed `ReadbackMismatch`; preserve and stop before the next effect. |
| Missing/unknown readback after any possibly-applied put | Typed pending persistence/readback outcome; do not claim success or blindly repeat the effect. A later explicit rerun may read and adopt the same bytes. |
| Empty ETag, oversized object, corrupt/malformed evidence, permanent store refusal | Typed refusal as section 6; no success fallback. |

Fresh put attempts never use Match/overwrite, and there is no list/latest fallback. Check reads before writes on recovery. Local `/2` creation uses exclusive creation, full write, file sync and directory sync, followed by bounded exact readback; existing different/torn/nonregular/symlink receipts refuse and remain intact, using the existing local-file safety helpers as prior art (E3-E4). `/1` keeps its old parsed-equality recovery behavior.

## 4. Ordering and crash/retry contract

Approved and unapproved paths diverge only at the explicit approval boundary. Factor the new approved path rather than silently making the old seed engine emit new receipts.

1. **Admit, no writes.** Validate flags/config, connect consistently, admit disposable policy, resolve target and `R`. If no request exists, require no local seed database/seed receipt/publication receipt for this ID and a genuinely missing authority. Unknown reads are not absence. Also require no existing intent/publication/authorization in this fixed root. An already-created seed or authority without this request is legacy/unproven and cannot be adopted. A preexisting exact request is the only approved resume entry. New-request preflight is intentionally stricter than the legacy resume path (E2, E14).
2. **Capture approval before seed.** Create/read back the request. Recheck local artifact/authority preconditions before its first effect; if they changed, refuse. The CLI invocation must still provide the same approval pair on an approved resume. Never infer a new request from files found after a crash. The request creates no authority, route, reservation, binding, or reader permission.
3. **Run unchanged engine seeding.** Generate/verify the database and engine `/1` receipt with the existing protocol. A request followed by a torn seed still refuses on rerun; it does not permit deleting or repairing the artifact (E4, E14). Retain the exact verified engine receipt at `Rseed-receipt.json`.
4. **Finalize intent before authority effects.** Build the intent from that seed and request, create/read it back. Only then enter the existing authority create/identity, guard, claim, baseline and HA publication sequence (E2). On fresh approved entry require authority creation to succeed, or prove that an adopted authority belongs to the already-finalized approved origin and satisfies the existing resume checks; do not adopt an unrelated authority merely because its strings match.
5. **Recover and retain publication.** Run the same normal baseline/head validation (E2), construct `/2` with its exact intent ref and approval, create/read back local receipt, then create/read back its remote copy. No new claim on a head-recovery run. A held writer without head remains the existing transfer-mediated refusal, not an excuse for a second claim (E14).
6. **Finalize authorization last.** Only after every prerequisite has exact retained bytes/ETags, construct and create/read back authorization. Run the same WP-B1 verifier used by WP-B4 against the retained chain in genesis mode before returning CLI success. Genesis mode checks the initial publication, without requiring the future successor K1 that cannot exist yet. Do not promise success on publication alone.

**Crash rows:** before request -> no approved origin; after request/before seed -> exact request resumes; during seed -> preserve/refuse torn artifact; after seed/before intent -> request-backed valid seed finalizes; after intent/before authority -> resume ordinary creation; after authority/before claim -> existing admission/guard rules; after claim/before head -> existing claimed refusal and managed headless-transfer recovery; after head/before local receipt -> existing verified recovery constructs `/2`; after local receipt/before remote receipt -> validate local/intent and retain exact bytes; after remote receipt/before authorization -> finalize only the existing identical chain; after authorization/before stdout -> read/reverify identical evidence, no second claim/publication.

**Important recovery limit:** after the seed head is no longer the current recoverable unextended baseline, missing genesis publication evidence cannot be reconstructed by calling it today's seed head. Return unproven, not a newly invented receipt. WP-B4 must retain and authenticate historical publication evidence, not require the current authority to remain at seed epoch forever. Original lineage/installation/scope/target remain stable; current epoch/writer belong to K1.

The request is an ordering witness in the trusted facade protocol, not an atomic lock against every other administrative tool. Any race or missing authenticated origin ownership that the owner cannot establish must refuse. This does not claim C2/C3/C4 from a read-before-write window; those remain WP-B4's live/provenance obligations (E12).

## 5. Verifier contract for WP-B4

Put the reusable implementation in a new S5-owned module `tenant_provisioning/seed/no_readers_authorization.rs`. Do not modify the K3 union or add a new production constructor for `VerifiedEnrollment` (E8-E10). The API below is **proposed**, not present at baseline.

```rust,ignore
pub(in crate::server) fn load_no_readers_authorization(
    origin: &ResolvedSeedOrigin<'_>,
) -> Result<VerifiedSeedAbsent, AuthorizationError>;

pub(in crate::server) fn verify_no_readers_authorization(
    origin: &ResolvedSeedOrigin<'_>,
    retained: RetainedAuthorization<'_>,
    verified: &VerifiedEnrollment,
    plan: &closure::Plan,
) -> Result<VerifiedSeedAbsent, AuthorizationError>;
```

`ResolvedSeedOrigin` has private fields, no Deserialize, and a constructor available only to trusted composition. It contains the connected `Sets` (for historical publication and K1 revalidation), coordination store, `A`, authenticated tenant ID, installation/scope, lineage, validated target, and consistent exact archive-target bytes. It is **not** constructed from record fields, request-selected prefixes, the authorization name, or a desired count. Its tenant association must come from the authentic Transfer/slot and genesis provenance in WP-B4, not merely CLI input. If that association is unavailable, the caller cannot make this input.

`RetainedAuthorization` is a bounded borrowed view of **the exact** `{name,bytes,etag}` K3 just loaded, with the expected `ObjectRef` from `plan.binding.authority`. `VerifiedSeedAbsent` has private fields, no Deserialize, and read-only accessors for `reference() -> &closure::ObjectRef`, `configuration_sha256() -> &str`, and the verified origin identity. No `Default`, public proof constructor, or bool-to-proof conversion.

The loader supports planning; it resolves the fixed name itself and performs all genesis-chain checks below. It does **not** grant current K1/plan authentication. The second method performs those checks too and is the authoritative per-call WP-B4 check; it returns the same final authorization `ObjectRef`, recomputed from observed bytes and actual ETag. Neither method writes or repairs records.

### Every required check

1. Validate trusted input identities, target and limits. Derive every object path from `A/T`; require the retained name and expected plan authority name equal the derived authorization path. Require `Authority::NoReadersAuthorization`; no ReaderEnrollment or missing-authority fallback.
2. Bound authorization to 64 KiB, require a nonempty ETag, check its expected SHA/ETag, strict schema `/1`, all field types/formats, canonical byte equality, and exact ABSENT approval version/mode. K3 already checks hash/ETag, but the shared verifier also checks them so its direct use cannot bypass this requirement (E9).
3. Read the request, engine receipt, intent and approved publication receipt by their **exact derived** names, each bounded to 64 KiB. Check the authorization's refs against observed name, SHA-256 and verbatim ETag. Verify the intent's two refs and publication receipt's intent ref against the same observed objects. Reject any missing, different, out-of-root or stale source; no local-staging fallback in WP-B4.
4. Strict-decode and canonical-check every new-schema object; decode engine receipt under existing `/1` rules and hash its original bytes including LF. Reject unknown schema, extra/duplicate/missing/null fields and oversized inputs; never try a legacy `/1` publication decoder as ABSENT authorization.
5. Compare tenant, installation, scope, seed ID, lineage, locator, exact archive-target input digest and database/config digests wherever present. Request lacks lineage by construction, but the finalized intent and both receipts must join it to the actual seed lineage. Validate seed receipt's nonzero numeric lineage against the exact hexadecimal origin and operation ID against seed ID. Require identical explicit approval objects in request, intent, `/2` publication and authorization. Compare `seed_receipt_digest` transitively and directly. A matching authorization with a missing/mismatched receipt or intent is not evidence.
6. Call existing `origin.sets.open_archive_ha_at(&receipt.head)` (E15), **anchored to the receipt's exact initial HeadRef**. Compare its authenticated manifest's writer/epoch, installation/scope/lineage, manifest/database metadata, seed database digest and unextended baseline as in E2; require `head.index_sha256 == None` and the single database object to equal the retained seed digest. Do not compare the historical receipt writer/epoch to the current successor writer/epoch. Do not call current-only `resolve_ha_baseline` as a substitute after transfer. This reuses the already-visible exact-head resolver and adds no archive API. Missing/corrupt historical objects refuse; transient reads are pending. Persisting remote copies is not by itself archive authentication.
7. For the per-call method, require current `verified` to reverify against the connected `Sets`; WP-B4 should supply `Sets` through the trusted origin context. Compare verified target's installation, scope, lineage, authority prefix and `archive_target_sha256` to the verified origin and exact target bytes. Compare plan epoch/writer/nonce/binding generation against current K1, keeping K3's ordering intact (E9-E10). The trusted tenant association in `ResolvedSeedOrigin` supplies the tenant not carried by the K3 Binding.
8. Establish the reader configuration digest from the verified canonical `Approval` bytes: `SHA256(compact Approval)`. This is the immutable ABSENT reader-policy configuration, **not** `SeedConfig.digest()` and **not** WP-B3's inventory revision. Require `plan.inventory.configuration_sha256` equal it. Require desired zero and empty reader-related memberships/route-reader list, without treating that as independent proof. K3 and WP-B3 still perform all their own inventory/route checks (E12-E13).
9. Return the final observed authorization `ObjectRef` only after all checks. Re-read all five retained objects before return and require unchanged bytes/ETags; changes are pending/changed, not success. This bounded double-read detects observed races, not atomic-snapshot or IAM-history proof. Do not cache a verification across producer calls; WP-B4 must reload custody and sources on each call for C5.

For `ClosurePort::no_readers_authorization(name)`, WP-B4 uses only the derived path and returns its fresh bytes/ETag. For `ClosurePort::verify_no_readers_authorization(bytes, verified, plan)`, its adapter retains the exact read envelope, refuses a byte mismatch, invokes the second API and checks that its returned ref equals the plan ref. It then constructs the existing:

```rust,ignore
closure::AuthorizedAbsent {
    target_sha256: verified.binding().target_sha256.clone(),
    configuration_sha256: verified_seed_absent.configuration_sha256().to_owned(),
}
```

This projection is valid **only after** the stable seed-origin target has been matched to the authenticated current K1 target. Never return the seed's `archive_target_sha256` as `AuthorizedAbsent.target_sha256`: these are different hash domains (E10). No K3 port signature or wire-byte change is needed. The returned object ref belongs to `VerifiedSeedAbsent`, not to `AuthorizedAbsent`, whose existing shape remains intact (E9).

## 6. Typed refusals and operational behavior

Propose a module-local, non-HTTP error, following WP-B3's separation (E12):

```rust,ignore
enum AuthorizationError {
    Refused(AuthorizationCode),
    Pending(AuthorizationPending),
    Unsupported(AuthorizationSupport),
}
```

These are internal enum variants, **not new HTTP codes** or a new REST endpoint. Preserve existing CLI JSON/error/exit conventions (E6). Map through the existing seed-artifact, seed-publication-mismatch and cloud-store error families as appropriate; never add entries to global HTTP/startup-status tables for WP-B1. WP-B4 maps unproved/unsupported C1 to its existing pending/unavailable boundary and retains custody. Refusals must remain observable without including credentials/raw store errors.

| Proposed enum variant | Trigger |
|---|---|
| `MissingAuthorization` | Final authorization absent on a read-only verification. Never manufacture it in WP-B4. |
| `Schema` | Wrong version/schema, null, malformed, missing/extra/duplicate field, invalid enum. |
| `NonCanonical` | New-schema input differs from its fixed canonical bytes. |
| `Capacity` | Any record or encoded output exceeds the fixed bound. |
| `Approval` | Missing/foreign-version/non-ABSENT approval or disagreement across objects. |
| `Tenant`, `Lineage`, `Identity`, `Target` | Respective foreign binding; `Identity` covers installation/scope/seed ID; `Target` includes exact raw digest and locator mismatch. |
| `Path` | Wrong full authorization name or any source ref escaping the derived exact paths. |
| `Digest`, `Etag` | Tampered bytes or stale/replaced source ref, including nonempty ETag enforcement. |
| `MissingIntent`, `MissingReceipt`, `MissingRequest` | Authorization lacks its authentic matching retained prerequisite; no local or legacy fallback. |
| `ReceiptBinding`, `Publication` | Broken request/intent/receipt joins, config/database mismatch, invalid historical HA seed publication, writer/epoch/head mismatch. |
| `LegacyOrigin` | Attempt to add approval to an existing unapproved seed or authority. |
| `Configuration`, `LiveBinding` | Wrong reader-policy digest or current K1/plan association. |
| `Conflict`, `ReadbackMismatch`, `Store` | Immutable unequal existing object, unequal successful-write readback, or permanent store refusal. |
| `Pending::{Readback, Unreadable, Changed}` | Possibly-applied write has no exact readback; transient unknown read; observed evidence/custody/source changes. No success-shaped default. |
| `Unsupported::TenantProvenance` | Missing trusted tenant-origin association; never infer it from self-declared record fields. |

Missing prerequisites during final verification refuse; a possibly-applied **write** without readback is pending. A listed/read source that disappears between the first and closing read is `Pending(Changed)` rather than being treated as an originally missing genesis. Recovery never replaces any disputed object.

## 7. Exclusive file ownership and integration order

Proposed coding write scopes, not files changed by this report:

| Owner | New files | Narrow hooks in existing files |
|---|---|---|
| S5 facade/verifier | `src/server/tenant_provisioning/seed/no_readers_authorization.rs`; `src/server/tenant_provisioning/seed/no_readers_authorization_tests.rs` | `seed.rs`: module declaration only, keep engine `/1` unchanged. `seed/bootstrap.rs`: approved-path composition and separate strict `/2` wire, retain legacy path. `seed/bootstrap_tests.rs`: origin ordering/crash/legacy tests. `tenant_provisioning.rs`: only `SeedPublication` constructor/field/publish plumbing around existing lines 2956-3009. |
| S2 CLI | Prefer `src/server/writer_authority/seed_publication.rs` and a dedicated tests module for the expanded parser/admission wrapper | `writer_authority.rs`: seed-only flags/usage, dispatch to extracted seed-publication helper, consistent target-byte handoff in `connect`, and affected test constructors. Capture the original consistent bytes, not a third unverified file read or reserialization. `src/bin/vlite-server.rs`: usage text only if needed; leave generic dispatch/output unchanged. |
| S5 documentation | None required | Update directly related `dd009-seed-publish.md` with approved-mode records/order/recovery, explicitly marking prior legacy-only statements. |
| S2 documentation | None required | Update existing seed-publish runbook/help (and `docs/HA-ACA.md` only where its current CLI guidance needs it), without asserting gate passage or adding HTTP contracts. |

No WP-B1 edits to `transfer.rs`, `admin.rs`, `suffix_seal.rs`, `writer_authority/image/**`, archive implementation files, WP-B2 closure code/goldens, or WP-B3 evidence code. A read-only parent re-export for WP-B4 is acceptable only inside S5's narrow agreed parent hook. Reuse the exact historical archive resolver (E15); do not introduce a parallel decoder in the CLI.

**Conflict risk:** `writer_authority.rs` is shared with ongoing disposable startup/image work; S2 should extract only its seed command and keep `WriterAuthority`'s extra target-byte field/initializers a small reviewed hunk. `tenant_provisioning.rs` is shared with transfer/admin/sealing composition; S5 owns only the existing seed-adapter block and seed-module declarations. New code belongs in new files, not those other active modules. Land S5's typed API/strict wire and tests first, then S2's parser/handoff/tests, then WP-B4 consumption; do not have both owners edit the parent adapter or `/2` receipt codec. S2 owns CLI tests, S5 owns facade/codec tests.

## 8. Test-first implementation contract

**Planned tests, not executed tests.** First add compiling stub APIs returning refusal and tests that demand real success/order. Require assertion failures (or explicit pending stubs), not compile failure, as behavioral red evidence. Then implement and retain exact golden bytes. Inject store/local failures using existing Memory/temporary-dir fixtures (E14); never use a real tenant for mutation tests.

### Red-first tests

| Test name (proposed) | Required oracle |
|---|---|
| `b1_explicit_absent_genesis_retains_exact_chain` | Fresh approved invocation yields all five remote objects and local `/2`; every hash, ETag, tenant/lineage/target/approval join matches; reader closure verifier returns the final actual ref. |
| `b1_legacy_seed_bytes_unchanged_and_not_authorized` | Unapproved seed preserves `/1` fixture bytes/behavior and fails the C1 loader. No origin object is written. |
| `b1_cli_approval_pair_is_explicit_versioned_and_seed_only` | Omission stays legacy; pair is mandatory together; wrong case/version/empty/duplicate/missing value/invalid tenant/non-UTF-8/wrong verb fails before connect; no argument value echo. |
| `b1_no_retroactive_approval_on_existing_artifacts_or_authority` | Parameterize existing database, seed receipt, publication receipt and authority with no request; adding flags never writes an approval request or mutates any existing artifact. |
| `b1_request_precedes_seed_and_intent_precedes_authority` | Record call order; request exact readback before database creation; engine receipt retained and intent exact readback before authority create/claim. Request/intent readback failure prevents later effects. |
| `b1_missing_approval_cannot_resume_approved_origin` | Approved origin cannot be continued through a legacy invocation; conflicting approval/config/target never modifies evidence. |
| `b1_new_records_have_independent_canonical_goldens` | Inline bytes and independent hashes for Approval/request/intent/receipt/authorization; zero LF for new records, engine receipt LF retained; strict schemas, nulls, duplicates, unknowns, ordering and noncanonical spellings refuse. |
| `b1_create_only_adopts_only_exact_readback` | For each of five writes: success/conflict/applied-unknown with exact bytes adopts actual readback ETag; semantically-equal different bytes refuse; put-success unequal readback refuses; no replace/delete calls. |
| `b1_unknown_without_readback_never_advances` | Before-/after-apply unknown and missing/transient readback stop the next step and return pending, never report successful authorization. Explicit rerun can adopt exact retained bytes. |
| `b1_crash_matrix_preserves_artifacts_and_one_claim` | All section 4 crash rows; claimed/no-head remains refused; already-published recovery does not claim/publish twice; damaged local receipt/seed remains untouched. |
| `b1_foreign_tenant_lineage_identity_and_target_refuse` | Change each binding independently, rebuild other hashes to stay self-consistent, and still get the specific foreign-binding refusal. Include data/coordination container, prefix and endpoint substitutions. |
| `b1_tampered_refs_and_foreign_paths_refuse` | Independently alter bytes/SHA/ETag/name at every graph edge, including a valid suffix under the wrong root; reject before any closure progress. |
| `b1_missing_intent_receipt_request_and_schema_refuse` | Final record alone is insufficient; every missing prerequisite, legacy `/1` publication, unknown schema and approval mismatch refuses; no filesystem fallback. |
| `b1_historical_publication_is_authenticated_not_just_json` | Self-consistent forged receipt graph over a wrong seed database/manifest/Published record refuses; after legitimate transfer verify original seed publication through `open_archive_ha_at` without requiring its writer/epoch to equal current K1. Missing/corrupt historical evidence never succeeds. |
| `b1_live_k1_target_hash_is_not_seed_archive_hash` | K1 successor has a different claim-specific hash but the same seed archive digest; legitimate proof works; foreign archive or unverified live binding refuses. |
| `b1_reader_policy_digest_is_not_database_or_inventory_digest` | Exact approved ABSENT policy hashes to config; substituting SeedConfig digest, manifest revision or arbitrary plan hash refuses. |
| `b1_source_change_on_reentry_is_not_cached_success` | Change/remove/re-ETag each object after a prior success and during closing reads; each producer invocation rechecks; observed changes never authorize closure. |
| `b1_limits_nonregular_files_and_store_failures_refuse` | 64 KiB boundaries, growing input, empty ETag, invalid/local symlink/nonregular/torn receipt, TooLarge, Failed and Unknown classifications; preserve artifacts and no secret-bearing details. |
| `b1_wpb4_bridge_preserves_k3_protections` | Integration fixture uses real WP-B1 verifier with current K1 and WP-B3 manifest; no K2b read; Prepared/E4/drain order and holds remain; desired zero alone or absent C4/source qualification stays pending. WP-B4 owns execution of this integration row. |

### Semantic mutant plan (all unexecuted)

Each mutant must compile in an isolated external source copy; a test assertion/observed contract failure, not a lint/compiler error, is the kill. At least these mutations are mandatory:

| Mutant | Mutation | Named test that must kill it |
|---|---|---|
| M01 | Default missing flags to ABSENT | `b1_legacy_seed_bytes_unchanged_and_not_authorized` |
| M02 | Accept `absent-v2`/wrong-case value | `b1_cli_approval_pair_is_explicit_versioned_and_seed_only` |
| M03 | Add approval to an existing legacy database | `b1_no_retroactive_approval_on_existing_artifacts_or_authority` |
| M04 | Create seed before request readback | `b1_request_precedes_seed_and_intent_precedes_authority` |
| M05 | Create/claim authority before intent readback | `b1_request_precedes_seed_and_intent_precedes_authority` |
| M06 | Treat conflict as success without exact readback | `b1_create_only_adopts_only_exact_readback` |
| M07 | Treat unknown acknowledgement with missing readback as success | `b1_unknown_without_readback_never_advances` |
| M08 | Use Match/overwrite or accept parsed equality on new evidence | `b1_create_only_adopts_only_exact_readback` |
| M09 | Return acknowledgement ETag instead of readback ETag | `b1_create_only_adopts_only_exact_readback` |
| M10 | Omit tenant comparison | `b1_foreign_tenant_lineage_identity_and_target_refuse` |
| M11 | Omit lineage comparison | `b1_foreign_tenant_lineage_identity_and_target_refuse` |
| M12 | Ignore coordination-container/prefix/endpoint target mismatch | `b1_foreign_tenant_lineage_identity_and_target_refuse` |
| M13 | Accept any name with the authorization suffix | `b1_tampered_refs_and_foreign_paths_refuse` |
| M14 | Skip a prerequisite ref's hash or ETag check | `b1_tampered_refs_and_foreign_paths_refuse` |
| M15 | Accept authorization without matched intent or `/2` receipt | `b1_missing_intent_receipt_request_and_schema_refuse` |
| M16 | Permit unknown schema/extra field or omit explicit approval | `b1_new_records_have_independent_canonical_goldens`, `b1_missing_intent_receipt_request_and_schema_refuse` |
| M17 | Hash engine receipt without its LF | `b1_new_records_have_independent_canonical_goldens` |
| M18 | Trust a self-consistent JSON receipt without authentic HA publication | `b1_historical_publication_is_authenticated_not_just_json` |
| M19 | Return seed archive hash as current K3 target hash | `b1_live_k1_target_hash_is_not_seed_archive_hash` |
| M20 | Copy arbitrary plan configuration hash into success | `b1_reader_policy_digest_is_not_database_or_inventory_digest` |
| M21 | Cache proof or skip closing source reads | `b1_source_change_on_reentry_is_not_cached_success` |
| M22 | Skip size cap or empty-ETag check | `b1_limits_nonregular_files_and_store_failures_refuse` |
| M23 | Reclaim/republish on head-recovery retry | `b1_crash_matrix_preserves_artifacts_and_one_claim` |
| M24 | Treat desired zero as sufficient / skip drain or holds | `b1_wpb4_bridge_preserves_k3_protections` |

Future coding validation, with target/cache/output paths redirected to a unique task-specific external temp directory: targeted `cargo test --locked --features server --lib -- server::tenant_provisioning::seed server::writer_authority::tests::authority_seed_publish`; then WP-B1's new CLI test module and existing `server::reader_apply::closure::authority_tests`, followed by `cargo fmt --all -- --check` and `cargo clippy --locked --features server --lib --tests -- -D warnings`. Run the barrier-feature variant if shared authority dispatch/feature-gated code changes. Run relevant binary CLI tests if binary usage changes. Archive actual commands/counts; do not borrow passes from the baseline documents. No new tooling/dependency is required.

## 9. Three concrete rulings before coding

1. **Approve retained-origin scope and anti-retrofit rule.** S5/S2: approve the fixed coordination path and pre-seed request + finalized intent + remote `/2` receipt, with legacy `/1` remaining ordinary-seed-only. This is extra evidence beyond the old facade's documented remote writes (E3), but avoids changing the engine receipt or pretending a generated lineage existed before seeding. If legacy seeded installations must qualify, that is a different genesis/provenance decision; do not backfill C1 by adding a flag later.
2. **Name the trusted tenant/provenance source.** Coordinator/S5: confirm which WP-B4 authenticated Transfer/reservation source supplies the tenant-to-origin association and which owner may construct `ResolvedSeedOrigin`. Until that source exists, return `Unsupported::TenantProvenance`; do not accept mutually-consistent JSON as authentic tenant association. Historical archive authentication itself is already available through `open_archive_ha_at` (E15), so no additional archive API or ownership ruling is required.
3. **Freeze the hash domains with S5/WP-B4.** Approve raw archive-target-byte binding (format/client-ID changes require the same retained original bytes for verification) and `SHA256(canonical Approval)` as the absent reader-policy configuration digest. Preserve current K3 target hashing as claim-specific (E10). The stricter raw-byte choice is simple and matches K1's archive hash, but operationally disallows silently substituting semantically equal target JSON. WP-B4 must retain/supply the original bytes instead of inventing a normalization or echoing the plan hash.

None of these rulings permits readers, changes C1-C6, or changes gates. In particular production C4 remains **NOT PASSED** even if WP-B1 tests become green.

## 10. Checks and limitations of this report

**Actually executed:** repository status and Git object identity inspection confirmed a clean starting tree and that HEAD is exactly the requested baseline. Source/document inspection covered the files/ranges cited above. Report-integrity checks passed: UTF-8/nonempty/size, all 42 explicit source-citation paths/ranges, all 24 mutant-to-test mappings, whitespace/code fences, allowed-path-only changes, and `git diff --check`. An initial integrity run caught an out-of-range citation endpoint; it was corrected before the successful rerun. These are report-integrity checks, not Rust behavior checks.

**Static inspection only:** existing code paths, schemas, target-hash distinction, persistence prior art, ownership hooks and compatibility analysis. Prior test counts in WP-B2/WP-B3/seed-publish documentation are historical author claims, not checks rerun here.

**Not executed:** all proposed red/green tests, mutants, Rust build/lint/test commands, live Azure/Azurite, C1-K1-WP-B3-WP-B4 integration, cross-process recovery, historical provenance, custody/route/credential/IAM-history qualification and production gate checks. This assignment permits only a design report, and the proposed APIs/adapters do not yet exist; running baseline tests could not validate this new design. No fixture-only runtime check is presented as implementation validation. No external process, build/cache directory, dependency installation or temporary source copy was needed.

**Delivery is not validation success. Gates: NOT PASSED.**
