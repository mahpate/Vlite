# DD-009 slice E: production seeded ABSENT-reader closure

**Design recommendation:** introduce an explicitly versioned no-reader authorization, retain K1's authentic claim/first-head verification, and implement a Blob-backed closed-admission ledger plus strict complete listings. Do not manufacture `enrollment.json`, generate a reader profile, or treat `desired == 0` as evidence. Run Prepared/holds, route publication, positive empty-roster drain, and Closed/re-resolution normally.

**Validation status: INCOMPLETE for production enablement.** This is a completed design report, not implementation or production validation. No production producer, concurrency tests, Azure inventory, permission qualification, or end-to-end suffix run was executed. Decision 24(k)'s refusal remains. Decision 32 is the supplied coordinator ruling; it was not independently recovered from the PRD.

## 1. Base and inspected evidence

Base: `17569a8ba7ea7a7ad39d95d81c246bfe652d08a6`, obtained with `git rev-parse HEAD`. All references below are at this base, including references in the following aliases; historical reports' inherited line numbers are not used as current evidence.

| Alias | Repository-relative path |
|---|---|
| C | `src/server/reader_apply/closure.rs` |
| J | `src/server/reader_apply/closure/journal.rs` |
| R | `src/server/reader_apply/closure/replay.rs` |
| K1 | `src/server/reader_apply/enrollment.rs` |
| RI | `src/server/tenant_provisioning/reader_inputs.rs` |
| TP | `src/server/tenant_provisioning.rs` |
| CB | `src/server/cloud_backup.rs` |
| AZ | `src/server/cloud_backup/azure.rs` |
| CS | `src/server/control_state.rs` |
| SC | `src/server/failover_suffix/contract.rs` |
| P | `docs/projects/feature-aca-ha/design-tenant-provisioning/design-tenant-provisioning.prd.md` |
| E | `pool-briefs/dd009-slice-e-design.md` |

Forward slashes in this report denote repository citations or actual Blob names, not Windows filesystem commands.

Verified facts:

- K3 consumes, rather than produces, inventories and drain evidence (`C:80-124,193-222`). Its inspected fake implements all of these using mutable test data (`src/server/reader_apply/closure_tests.rs:1-165`).
- No-reader kind still requires empty old readers, successors, in-flight work, restores, and raw pins (`C:595-610`). Archive protection is **not empty**: authentication requires the first-head anchor, current authority head, and any current base in reference closures (`C:700-747`).
- Prepared precedes permission to route; finish checks sources, holds, serving, route, drain, source reread, and readback (`C:230-340`). Replay persists release intentions/settlements before Closed and freshly re-resolves it (`R:57-151`; `C:403-452`).
- K3's current `Binding` requires an enrollment object and validation demands a `/enrollment.json` suffix (`C:34-43,535-552`). `begin`, finish, replay, and re-resolution take `VerifiedEnrollment` (`C:230-237,303-311,403-412`; `R:10-18`).
- The coordinator's identified gap is accurately described in `reports/879e3018794c41eb9f2a8ffb2c3e61ff/a4286333b3814225b4e7ca5bb793b044.md:97-112`.
- Decision 24 requires versioning changed shapes, unknown-volume retention, qualified process evidence, zero-delete, a trusted K3 producer, and no success on unknown reads (`P:2840-2872`). This proposal changes none of those obligations.

## 2. Authority: do not reuse a present-generation enrollment as zero-reader approval

### 2.1 Existing contract does not supply a legitimate zero-reader record

K1 itself is reusable without a reader. `enrollment::verify` reads Serving disposable-v1 authority, authentic claim and first-head objects, archive locator, expected lifecycle and route binding, then resolves/rechecks the archive target; it neither starts a reader nor requires reader capacity (`K1:79-252`). Its opaque `VerifiedEnrollment` is an authentic writer-to-archive proof, despite its name.

However, that is not approval of ABSENT readers. The actual K2b record is written by `Materialization::record_enrollment`, using a materialization root derived from `Resolved`, alongside generation and operation intent (`RI:644-668,710-760,807-843`). Generation and resolution both reject `min_replicas == 0` (`RI:460-464,1002-1006`). `generate_dd009` calls this present-profile generator before attaching K1's target (`RI:1142-1165`). The record contains no absent-fleet approval or empty-roster assertion. K3's current validator can mechanically accept matching record bytes independently of a fleet count (`C:659-704`), but mechanical acceptance is not legitimate approval.

**Conclusion:** no supported production zero-reader enrollment creation contract was found. Do not call `record_enrollment` on an invented materialization, fake a present `Resolved`, relax the minimum to zero, or give a new object an `enrollment.json` name to satisfy a suffix check.

### 2.2 Minimal new binding

Add a strict, bounded, create-only `vlite.no-reader-authorization/1` object. Authenticate it through the existing trusted control/operation-store boundary, not a self-reported approval flag or a hash supplied by the suffix caller. No new signing dependency is needed: protected store access, accepted immutable intents, exact-byte derivation, ETags, and current lifecycle CAS are the existing trust model. A digest alone confers no authority.

The authorizing input must explicitly approve `Fleet::Absent {}` for this tenant/lineage and archive target generation. `Fleet::Absent` exists separately from `Present` in `TP:122-136`. Use an actual accepted, retained ABSENT operation plus its settled receipt when available. For seeded bootstrap without such a record, add a narrowly scoped **administrator-authenticated seed ABSENT approval** before acquiring the transfer slot. Store its accepted intent and retained configuration using the operation-store conventions, and bind it to the actual seeded tenant/create and archive target. A seed's lack of a reader profile, a missing route, or omission of `fleet` is not that approval. A suffix worker cannot approve its own record. Do not enqueue a competing SetReaders operation while the transfer holds the slot.

Recommended authorization fields:

- Schema; tenant, installation, scope, lineage; exact account/endpoint, data container, coordination container, normalized authority prefix, archive-target generation and binding object reference.
- Authorizing accepted operation/approval reference: locator, bytes SHA-256, ETag; request digest; explicit `fleet = absent`; create/seed binding reference. Reload and rederive these, including tenant ownership. Archive target selection follows the create-time binding, never request-selected coordinates (`src/server/tenant_provisioning/archive_target.rs:1-38`).
- Configuration SHA-256 over a canonical, versioned ABSENT configuration containing those references and target identity. It is not the digest of the word "absent".
- Exact K1 binding: claim and first-head name/digest/ETag, target digest and authentic authority observation. Preserve K1 verification rather than deserializing a purported `VerifiedEnrollment`.
- Full suffix identity reference/digest and explicit E/W/nonce/binding generation; expected predecessor route or explicit unrouted bootstrap; planned writer-only route generation/digest; lifecycle generation, reservation generation, owner fence; frozen inventory generation/revision reference.

The full suffix identity includes fields missing from K3's short binding: target/store identity, request, phase-two identity, reservation and transfer receipt (`SC:14-32`). Keep these in the trusted adapter envelope and compare every field on re-resolution. The authorization is derived only after K1 succeeds and the reader-admission freeze settles; its authorizing approval predates that freeze. It is not a new transferable capability for another operation.

**Wire/API change:** add a v2 K3 receipt/binding shape with a tagged authority union `ReaderEnrollment(ObjectRef)` versus `NoReadersAuthorization(ObjectRef)`. Keep existing v1 records and bytes unchanged; explicitly decode v1/v2 and fail on unknown schemas/tags. Do not make enrollment optional with a default meaning "no readers". Replace only the K2b-record authentication branch for v2 ABSENT. All paths still require an opaque K1 proof; `begin` can continue accepting `VerifiedEnrollment` as that proof. Reverify K1 before accepting the no-reader object, then compare the record to the full live envelope and approval. Thread the authority union through replay and re-resolution with golden compatibility tests.

Do not bind authorization to a future Closed receipt or final route receipt: that creates a digest cycle. Bind the planned route and source evidence first; the eventual route receipt, drain, and Closed receipt reference that plan. A changed owner on authorized suffix takeover is recorded in the ledger/index; immutable authorization remains tied to the original lifecycle/plan, while each effect independently requires the **current** owner fence. Never edit old evidence to relabel its original owner.

## 3. Empty inventory: listing plus a closed producer domain

### 3.1 Required foundation and limitation

**Blob listing is not a multi-object transaction.** A list's terminal marker has no ETag that locks a prefix, and two empty lists cannot exclude a late write or an insertion behind a continuation marker. `ObjectPage` exposes only names and an opaque marker (`CB:186-190`). Current `pin_reader` writes a raw pin directly with `Cond::Create`, with no K3 admission fence (`CB:1893-1958`). A lifecycle slot or a before/after gate GET does not revoke a previously admitted Blob PUT.

Therefore production enabling depends on a **mandatory register-before-effect admission protocol**, initialized before any possible reader effect on the seeded tenant. A list adapter alone cannot solve this task. If previously issued reader credentials, old unfenced binaries, manually granted pin writers, or unregistered dispatched operations cannot be excluded/settled, return Pending/refusal, not an empty inventory. Treat the trusted-administrator/storage boundary explicitly; no design can prove completeness against an unrestricted administrator forging history.

Introduce one versioned coordination ledger for the tenant/installation/lineage. All approved producer registrations, freeze state, current closure owner, closure-index head, and active parent-held reference membership commit through the same conditional head. This avoids claiming atomicity between unrelated Blob ETags:

- `Open(g)` admits a ticket by CAS **before** dispatching any reader creation/materialization, selection/response work, reader restore, or raw pin PUT. Tickets are never reused; include operation, generation, exact effect object/action and owner. Persist exact effect intent and terminal settlement; retained history is not deleted.
- `FreezeRequested(g, closure_binding)` rejects new admissions. Already admitted effects must be positively settled, including delayed requests and unknown acknowledgements. A generation advance alone does not retire them.
- `Frozen(g, snapshot)` is reachable only when every admitted effect is settled and no old producer can still dispatch a registered effect. Freeze and ticket admission CAS the same head; either admission wins and must settle, or freeze wins and the stale producer is rejected before dispatch.
- This delivery only supports **never-materialized, explicitly ABSENT seeded domains**. Any actual reader, reader work, restore, or raw pin found is outside this producer's success case; retain it and block. Do not quietly implement removal of a formerly present fleet.

The enforcement qualification is essential: settle-on-404, marking a ticket cancelled while its PUT is in flight, or merely fencing the final registration is unsafe. Resource dispatchers must prevent further submissions after positive retirement and reconcile every admitted unknown effect. For this never-open-to-readers case, there should be zero historical reader-effect tickets; proving that from authenticated genesis and complete history avoids needing to stop a live reader. A pre-existing target with no such genesis is unsupported until an independent complete-history/retirement proof exists.

Gate every production reader-producing entry point, including direct raw-pin helpers for this disposable-v1 mode, not just E5. Present/legacy paths keep their existing semantics and gates. A reader identity currently needs only pin writes (`CB:1893-1898`); do **not** broaden it to arbitrary ledger/index writes to implement this protocol. For the seeded ABSENT case issue no reader identity/materialization credentials. If existing credentials could bypass the gate, remain blocked; integrating a future present-reader broker is separate work, not an assumed feature.

### 3.2 Exact Blob scopes

Notation: `A` is the canonical authority prefix returned by the trusted `Sets::coordination()`; it already ends in `/`. `O` is `Operations.prefix` without a trailing slash. `I` is the lowercase SHA-256 of a canonical tuple `(installation_id, scope_id, lineage, tenant, account, coordination_container, A)`; no raw tenant string is interpolated into the new root. `G` is a non-reused inventory generation, `D` a SHA-256, and `B` the authorization/binding digest. New names below are **proposed namespaces**, not existing inventories.

| Inventory/evidence | Exact listing scope and semantics |
|---|---|
| Existing raw pins | Coordination store, **`{A}reader-pins/`**, across every set and every depth, not just current set IDs or decodable names. Existing root is `CB:1254-1259`; K3 strictly validates names/bytes/ETags (`C:612-650`). Any name blocks empty success, even malformed or unreadable. |
| New reader roster | Coordination store, `{A}reader-closure/v1/{I}/readers/`, all generations, current and retired records. Preserve registration before any resource effect. Any membership or unexplained historical record refuses this never-materialized producer. |
| New selection/response roster | Coordination store, `{A}reader-closure/v1/{I}/inflight/`, all generations and retained tickets, not a local count or only currently routable readers. |
| New reader restore roster | Coordination store, `{A}reader-closure/v1/{I}/restores/`, all generations, including queued/unknown work. Writer startup restore is not a reader restore; its head/reference and work obligations remain under S2/S6/B2. If a reader restore can reference it, that dependency must be registered here or closure blocks. |
| Ledger and evidence | Coordination store, `{A}reader-closure/v1/{I}/head.json`; immutable `{...}/commits/{D}.json`; snapshots `{...}/inventories/{D}.json`; authorizations `{...}/authorizations/{B}.json`; drain `{...}/drains/{B}.json`; checkpoints `{...}/checkpoints/{D}.json`. List the whole `{A}reader-closure/v1/{I}/` root as a structural cross-check: unknown member subtrees are not ignored. |
| Existing materialization cross-check | Operation store, **`{O}/reader-materializations/{tenant}/`**, all app hashes and `gN` directories. Existing names are `{O}/reader-materializations/{tenant}/{appHash}/g{N}/generation.json`, `{operation}.json`, and `enrollment.json` (`RI:644-668,751-760,807-826`). Do not check only the current app/generation. |
| Existing retained operations | Operation store, **`{O}/operations/`**, exhaustively enumerate raw objects and GET authentic intents/journals to select this tenant, plus any referenced retained inputs at `{O}/contents/{digest}`. Operation names are not tenant-partitioned (`TP:780-785,967-1000,1010-1058`). A paged admin API returning one page of IDs is insufficient. Unknown/corrupt records that could hide membership block completeness. |

For the seed-only mode require no materialization record for this tenant, no present-reader accepted operation with unresolved effects, and no historical grant permitting an unregistered reader. An explicit accepted ABSENT approval and unrelated writer/create/transfer records do not make a reader roster nonempty. The adapter is responsible for authentic typed classification, not dropping anything it cannot decode. If tenant namespaces overlap, or multiple tenants share one raw-pin root, conservatively block on every raw pin in that root; never filter by caller-declared ownership.

New empty prefixes only become evidence when the authoritative ledger's authenticated genesis states this is the complete mandatory registration domain from before first dispatch, and cross-checks show no legacy producer path/history. Adding empty directories to an old target is not migration evidence.

### 3.3 Complete scan and revision algorithm

1. Authenticate stores using the create-bound archive/control targets, real `ObjectStore` Azure backend and existing credential handling. Do not accept endpoint/store identity from scan output. Read current operation/lifecycle slot, target guard/reservation, K1 claim/head, explicit ABSENT approval, and producer-ledger head.
2. Obtain `Frozen(G)` by exact head CAS after ticket settlement. Keep it frozen throughout Prepared, route, drain, Closed and the suffix's evidence resolution/seal boundary. No thaw on timeout, cancellation, process exit, or a stale owner. A later authorized reader change requires its own lifecycle slot and a new generation after this suffix's custody release.
3. Perform each raw listing from marker `None` to explicit terminal `None`. Use `ObjectStore::list_page`, page size 5000; carry opaque markers unchanged only for the same store/container/prefix. An empty page with a continuation marker is **not complete**. Validate prefix, strict ascending non-overlapping names, no duplicate names, no repeated/cyclic markers, complete parser response, and bounded byte/page/object budgets. Exceeding any budget blocks; never truncate into success.
4. Azure already implements native pages and rejects malformed/oversize responses (`AZ:745-791`); its XML parser requires a complete listing and NextMarker (`AZ:493-545`), and whole-list implementation refuses repeats/overflow (`AZ:794-847`). Reuse these primitives. Add adapter checks across pages and the fixed scope. Do not use `Sets::reader_pins`, which deliberately skips missing/undecodable objects (`CB:2005-2026`). For nonempty evidence, GET each raw name with a bound and retain its exact bytes SHA-256/ETag or fail; never silently skip a listed-then-missing object.
5. GET source bindings again. The producer's **freeze generation** and closed roster must be unchanged. Own checkpoint/hold commits may legitimately change the ledger head's commit ETag: distinguish commit sequence/ETag from frozen inventory generation; reject any semantic mutation of producer membership or authorization. Existing operation/materialization state may change for unrelated tenants; compare the relevant immutable records and this tenant's slot/operation membership, not require the entire global prefix to have an imaginary ETag.
6. Persist a bounded immutable inventory manifest: schema, exact scope identities/prefixes, `G`, closed-gate commit reference/ETag, sorted per-object references, per-prefix page transcript/digest and terminal completion, source binding references, and the empty memberships. Include authenticated genesis and all relevant cross-check records. `Inventory.revision` is SHA-256 of this immutable manifest, not `G.to_string()` or a constant. `configuration_sha256` is the authorization's ABSENT configuration digest. Exact-byte create/readback before use; no synthetic ETag for an empty prefix.
7. Fresh `plan()`/`pin_names()`/`read_drain()` reads must validate the current fence and Frozen generation and redo complete scans or validate a genuinely immutable closed domain with fresh raw-pin and source cross-checks. For this minimal producer choose re-scanning: simpler correctness, higher list cost. Never return only cached `Plan` fields. `C:760-791` already rereads plan and raw pins around verification; the adapter must make those reads authentic.

ETags bind actual objects and CAS heads, not absence itself. The proof of absence is the complete authenticated listing **inside a producer domain that cannot grow**, with durable source bindings. A compromised/misbehaving backend that silently lies with a well-formed terminal page cannot be detected from `ObjectPage` alone; backend authenticity/completeness is an explicit trust assumption, not a claim that comparing two scans proves it.

### 3.4 Required race outcomes

- **Pin inserted mid-list:** a registered in-flight pin prevents Frozen; alternatively a bypassed late pin observed by either scan is a closure mismatch. An insertion lexicographically behind an already-read marker is still excluded by the mandatory admission freeze, not by pagination magic. Any unresolved admitted PUT keeps Pending even if both scans are empty.
- **Reader registration after binding:** ticket CAS with the old gate ETag fails. If its admission won before freeze, freeze cannot settle and no authorization/Prepared is emitted. A directly injected record means the proof domain was violated; invalidate the scan/revision and refuse progress.
- **Create dispatched earlier, record delayed:** register-before-dispatch and mandatory settlement ensure a durable outstanding ticket exists. No trusted genesis or no ticket discipline means unsupported, not EMPTY.
- **ABA/generation rollback:** monotonic non-reused inventory generation and immutable chained commits preserve history even if visible names return to empty; stale generations/authorization cannot be adopted. Two equal snapshots without this chain are insufficient.

## 4. Positive closed-roster settlement for zero members

`DrainProof { inventory_revision, settled: [], outstanding: [] }` is the correct **projection**, not the proof's source. K3 requires exact revision and settled IDs equal to the closed in-flight roster (`C:877-904`). Empty vectors fabricated by the adapter do not establish this.

`drain()` must authenticate the immutable inventory and current Frozen generation, reread the actual E4-published writer-only route and its receipt (exact route generation/digest, binding generation, no readers), then CAS-commit a versioned settlement in the same fenced ledger. The settlement records full binding/owner, authorization and inventory references, closed old-reader/inflight/restore/raw-pin roster digests, explicit zero counts, complete-listing evidence, and actual route receipt. Revalidate source closure before committing. Its positive assertion is: **this exact closed admission domain contains zero old selections and zero admitted/unsettled response or restore operations; no producer can add one under this generation, and this route selects no reader**.

The drain object is create-only at its deterministic name, adopted only on identical bytes, with exact readback; unknown outcome remains pending until resolved. `read_drain()` must read that committed object and current head/index/source bindings and repeat raw inventory/source validation. Before `drain()` has committed, `read_drain()` reports missing evidence, not default empty vectors. A retry/takeover may read the original settled object after verifying its original commit and current owner authorization; it may not rewrite its owner fields.

E5 ordering remains: K1/first-head/admission -> no-reader authorization and closed inventory -> **Prepared with parent-held archive protections -> suffix step 6 route publication/readback -> step 7 positive drain -> step 8 Closed/re-resolution**. Existing K3 stores Drained before releasing old holds and retains replacement holds (`C:303-340`; `R:76-151`). Empty reader membership skips only per-reader serving RPCs (there are no successors), not these lifecycle stages. S6 classification, inaccessible-volume rules, qualified process evidence, seal, guard release and slot release remain independent requirements.

## 5. Production adapter and failure policy

### 5.1 Proposed implementation boundary

Add `src/server/reader_apply/closure/no_readers.rs` with `NoReaderClosurePort` implementing `ClosurePort` and its fenced `ClosureIndex` companion; add `src/server/reader_apply/closure/no_readers_tests.rs`. Keep storage/enforcement shared code in new `src/server/reader_reference_store.rs`, with focused tests in `src/server/reader_reference_store/tests.rs`. Add `src/server/tenant_provisioning/no_reader_authorization.rs` for authentic approval resolution and full suffix-envelope construction. These are proposed modules, not modules found at the base.

Use the existing:

- `Sets::coordination()` for the **actual coordination** `Arc<dyn ObjectStore>` and prefix (`CB:1216-1221`); `ObjectStore::{get,list_page,put}` and `Cond::{Create,Match}` (`CB:170-234`). Existing Azure credentials/TLS/response validation remain in `cloud_backup/azure.rs`; no new SDK or dependency.
- `Operations` for authentic retained intents/content/approval bytes and claim/journal checks (`TP:967-1000,1159,1262`); add only bounded internal accessors needed by the producer. `Objects::read`/`read_published` for control route and lifecycle evidence (`CS:1925-1935`). Use archive-target resolver, never request-selected credentials.
- E4/E5 route receipt/readback port for actual published route. No ARM call, reader app construction, local reader directory, mounted reader slot, HTTP serving probe, or container exec is needed in this ABSENT case.
- Existing archive manifest/head/index verification paths behind `Sets`; add a narrow metadata-only reference-closure resolver in `cloud_backup/archive.rs` if existing return types do not expose every exact immutable object name/ETag. K3 requires complete baseline database/bundles and immutable segments (`C:45-53,507-526,748-758`); do not infer closure membership from a head hash alone or fetch reader payloads to obtain it.

Method mapping:

| Port methods | Producer |
|---|---|
| `plan` | Fresh authorization/K1/envelope checks, Frozen generation and complete cross-store scans; immutable inventory manifest -> Plan. `desired=0` is output of authenticated ABSENT input, not a gate. `old/successors/inflight/restores=[]`; current/replacement archive closures remain complete. |
| `enrollment` | Rename/split this method to authority-object loading in the v2 API; route by explicit authority variant. Never pretend the new object is enrollment or return one for an arbitrary name. v1 implementation retains old semantics. |
| `pin_names`, `pin_object` | Strict full raw prefix listing and bounded actual GET preserving bytes/ETag. Any nonempty pin inventory prevents this mode; malformed names must still be observed. |
| `closure`, `hold`, `held`, `release` | Metadata closure reconstruction and exact typed parent-held reference membership committed in the common ledger. Deterministic hold IDs and exact-content adoption follow `C:794-854`. Release is a **logical fenced ledger transition**, not unconditional Blob delete. |
| `serving` | No valid call in this mode. If invoked, return explicit Invalid/unsupported; never return a dummy reader witness. |
| `route` | E4 receipt plus fresh control-state readback, not desired route from Plan. |
| `drain`, `read_drain` | Committed positive settlement in section 4, not a local counter. |
| `journal`, `read_journal`, ClosureIndex | Immutable hash-addressed payloads with exact readback; index chain published by CAS on current owner and exact predecessor. Validate whole bounded chain and current fence on each proof resolution. |

The common head transaction must atomically validate owner and publish index/hold membership/release. `J:31-35` explicitly requires retirement of old admitted CASes; `ClosurePort::release` requires the same fence as ClosureIndex (`C:207-211`). A check-owner GET followed by unconditional delete or a write to an unrelated per-hold ETag is insufficient. An old immutable payload PUT may finish late but is an unreferenced retained orphan; it cannot change the active hold/index chain. Do not delete it to simulate rollback.

Parent holds belong to a **separate ledger protection namespace**, not `{A}reader-pins/`: otherwise `begin` would create raw pins after proving that inventory empty and immediately invalidate itself. Every relevant protection consumer must load active committed holds: in this delivery S6's production protection/dependency resolver, and any archive-destructive path if later allowed. Decision 24's current disposable no-delete boundary is retained. Old hold release removes only logical membership after indexed intent and positive drain; immutable metadata and archive/image payloads are not deleted, renamed, or reused. Replacement holds survive Closed and later classification/seal as required.

### 5.2 Pending versus refusal

The three existing error variants are `Invalid`, `Changed`, `Unavailable` (`C:19-24`); they do not themselves define retry/ownership policy. Keep a typed adapter reason alongside them for E5 logging/journaling, without embedding secrets.

| Condition | Mapping and lifecycle behavior |
|---|---|
| Timeout, throttling, transport error, incomplete page, unknown PUT/CAS acknowledgement, missing required evidence, outstanding registered ticket, unproven retirement | `Unavailable` or typed unsettled evidence -> durable Pending; same operation retains slot/guard/reservation and all holds. Retry only exact settlement/readback. Never interpret 404 as an empty list. |
| ETag conflict due to benign same-owner ledger progress | Reload and compare exact admitted outcome with bounded retries; if unresolved -> Pending. No new generation/nonce or approval substitution. |
| Changed membership, source/head/route/configuration generation, revision mismatch | `Changed` -> stop this proof; keep custody and protections. Pending evidence may be re-collected only under the current authorized envelope; cannot rewrite an indexed Prepared plan or claim its old digest is valid. |
| Stale owner/fence, foreign lifecycle/target/lineage, wrong approval, no mandatory genesis, surviving bypass credentials | Explicit refusal for this invocation; never loop as if it still owns the effect. Custody remains with the true owner; absent sufficient authority, do no effect. |
| Unsupported schema, malformed authorization/record/pin, oversized evidence, conflicting create-only content | `Invalid` -> explicit refusal/block with diagnostic evidence. No fallback to legacy enrollment, no-reader kind, or readable-only filtering. |
| 401/403 or positively refused store access | Explicit authentication/authorization refusal, not "empty" or automatically transient. Unknown availability may be Pending, but no success-shaped fallback. |
| Nonempty authentic reader/work/restore/raw-pin inventory | Refuse this specialized no-reader producer; retain evidence. Do not silently run Handoff or delete the offending object to make it empty. |

Before any effect, refusal is a clean precondition failure. After holds, Prepared, or an unknown effect, the same refusal **does not authorize cleanup or release**. Persist the blocked/Pending reason through the E5 journal under its existing supported categories (`SC:71-105`) and follow authorized replay only.

## 6. Required tests and killed mutants

These are implementation acceptance requirements, **not tests executed for this report**. Use existing Rust unit/fake ObjectStore facilities; add no dependencies. Fake-store tests must execute the real adapter over paginated names/GET/CAS fault injection, not hand a prebuilt empty Plan to K3.

| Test group | Essential cases and mutants that must fail |
|---|---|
| Authority | Genuine admin-accepted ABSENT seed approval + real K1 fixture succeeds without profile/ARM/materialization/reader-root calls. Wrong tenant/lineage/target/operation/request/L/reservation/fence/route/K1 nonce rejected independently. v1 golden round-trip unchanged, v2 explicit schema/tag, missing/unknown authorization rejected. Kill: desired-zero grants approval; fake enrollment name; deserialize a K1 capability; default missing tag to ABSENT; skip first-head/claim reverify. |
| Complete listings | Empty terminal page succeeds only with Frozen genesis. Empty intermediate page with marker must fetch next page. Multi-page pin under another set or old generation blocks. Duplicate/out-of-prefix/unordered names, cyclic markers, missing NextMarker, truncated XML, next-page failure, budget exhaustion and listed-then-404 all block. Kill: stop at first/empty page, ignore continuation, skip unreadable/malformed objects, use readable pins helper, limit to current set/app/generation, truncate to a success. |
| Pin mid-list | Pause page 1; admit pin before freeze and delay PUT -> freeze remains Pending; let PUT appear lexically before prior cursor -> still blocked by ticket. Attempt admission after freeze -> CAS denied before PUT. Inject bypass pin between first and second scan -> mismatch/refusal. Kill: check gate only after PUT, settle unknown on absence, two-lists-only proof, assume marker is snapshot. |
| Incomplete page | Return empty names + nonterminal marker, then pin; return empty names + transport failure; raw Azure fixture missing/truncated NextMarker. None produces revision/Prepared/drain. A malicious backend hiding names with a valid terminal marker remains a declared backend trust limitation, not a purported detectable fixture. |
| Stale generation/ABA | Build authorization for G, advance freeze/owner/config, return identical empty names; stale plan/drain/index/re-resolution fails. Admit and retire a ticket between reads then return empty names; chain/generation change prevents evidence reuse. Kill: revision constant; compare only names, not G/approval/source ETags; reuse names after ABA. |
| Reader after binding | A registration CAS using prebinding ETag loses; a previously admitted creation prevents binding until retired; injected materialization under a different app or gN is found by cross-check. Test both sides of freeze/admission race. Kill: rely only on lifecycle-slot read, current route/ARM absence, or current app listing. |
| Positive empty drain | `read_drain` before commit fails. Missing route receipt, wrong digest/generation/binding, missing settlement, wrong inventory revision, or unknown commit cannot reach Closed. Lost drain acknowledgement adopts only exact committed bytes. Kill: return default empty vectors, skip route/drain because zero readers, trust desired route, accept empty local response count. |
| Holds and replay | NoReadersRequired still reconstructs base/anchor/current-head closures and creates deterministic nonempty parent holds as required. Pause at Prepared, route, Drained, release intent/effect/settlement, Closed; replay resolves only exact indexed state. Lost acknowledgements preserve holds/unknowns. Replacement holds remain. Kill: no holds for empty roster, raw-pin namespace for parent holds, release before drain, omit index, digest-only closure proof. |
| Resource fencing | Take over between old owner's GET and CAS; delayed old checkpoint/hold/release cannot publish after new owner. Old payload blob can finish but remains unreferenced. Kill: GET-then-delete, independent index/hold fences, accept same attempt with stale fence, rewrite old evidence owner. |
| Cross-boundary/IO | Wire real adapter -> E5 fakes for startup/admission/route/classification with authentic storage fixture; assert steps 6-8 execute. Missing S6/process/capacity inputs still prevent seal/release. IO spies assert zero ARM/exec/reader-profile/materialization calls and no delete/rename/reuse. Kill: no-reader bypass to suffix completion, fabricated process evidence, reader restore confused with writer restore, relaxing decision 24 or changing S8-09. |

Acceptance commands should use the existing crate's targeted unit-test runner selectors for `reader_apply::closure`, `reader_reference_store`, and the new authorization module, plus existing enrollment/provisioning regression tests, Rust formatting/lint/type checks configured by the repository. E7 must then run the qualified cross-process/Azurite and suffix interleavings appropriate to the final integration. Fake-store success alone cannot lift decision 24(k), establish effective permission exclusivity, or qualify S7 process evidence.

## 7. Implementation assignment, exact ownership and estimate

**One coherent CR-S4-1 producer task, with explicit E7 prerequisites; do not assign two editors to shared parents.** No source change is made by this report. Estimated engineering effort: **40-60 hours**, including adversarial tests and integration repair, excluding waiting for platform/store qualification or unrelated E5/E7 work. A 4-8 hour "list empty vectors" adapter is not a safe production producer.

| Work package | Exact proposed write scope | Dependencies | Hours |
|---|---|---|---|
| Producer/authority owner | New `src/server/reader_apply/closure/no_readers.rs`, `src/server/reader_apply/closure/no_readers_tests.rs`; existing `src/server/reader_apply/closure.rs`, `src/server/reader_apply/closure/journal.rs`, `src/server/reader_apply/closure/replay.rs`, `src/server/reader_apply/closure_tests.rs`, `src/server/reader_apply/closure/replay_tests.rs`; new `src/server/tenant_provisioning/no_reader_authorization.rs` | Agreed v2 authority schema and source of authenticated explicit seed ABSENT approval; E1/E3 stable replay contracts | 12-18 |
| Shared coordination-store owner | New `src/server/reader_reference_store.rs`, `src/server/reader_reference_store/tests.rs`; existing `src/server/cloud_backup.rs`, `src/server/cloud_backup/archive.rs` | Mandatory genesis/admission/retirement semantics; metadata closure resolver; no bypass pin producers; existing Azure transport reused | 16-22 |
| S5/E7 integration owner only | Existing `src/server.rs` (new shared module declaration), `src/server/tenant_provisioning.rs` (module/accessors/approval integration), `src/server/tenant_provisioning/worker/readers.rs`, `src/server/control_state.rs`, `src/server/failover_suffix/driver.rs`, and `src/server/image_quarantine.rs` (production protection/dependency adapter hook) | E4 route publication; E5 typed sequencing; E7 resource fences, admitted effect retirement and full envelope; approval input path must authenticate admin identity | 6-10 |
| Tests/qualification owner, coordinated with those file owners | Tests in the above owned files plus `src/server/tenant_provisioning/tests.rs`; no extra source scope by default | Real adapter over fake store first; then E7's authorized Azurite/cross-process lane and existing repository checks | 6-10 |

The two middle owners must serialize edits to `cloud_backup.rs` and provisioning/control parents with their existing S3/S5 owners. If S6 protection wiring lives in a dedicated E7 adapter file when implementation starts, transfer that exact ownership explicitly rather than giving this task a wildcard scope. No manifest/dependency, deploy script, S8 scenario, or S8-09 write scope is requested.

E5 can land and test its pure driver against the typed producer contract before this implementation. E5 must not construct empty DTOs as a temporary production implementation. The producer can land with production refusal until E7 supplies all mandatory gate enforcement and current-owner resource semantics. E7 must compose authentic archive/approval/store identity, complete registration history, active parent holds into S6 dependencies, E4 route readback, and suffix journal resolution. The E5 placeholder currently promises refusal until production ports exist (`src/server/failover_suffix/driver.rs:1-4`); maintain that boundary. Existing ownership/dependency assignments are `E:274-287`; D9 explicitly keeps production blocked on trusted producer and other inputs (`E:306`).

**Open decisions/risks:** identify the exact administrator-authenticated seed ABSENT acceptance entrypoint; qualify the producer domain's inception and absence of bypass credentials; settle resource-side retirement of any historical admitted request; agree the v2 wire schema and shared ledger ownership. These are implementation prerequisites, not reasons to fabricate evidence. More frequent full scans cost Blob requests and may conservatively block on unrelated malformed operation history; prefer this cost over an unproven incremental index. An optimized immutable membership index is future work only after equivalent completeness and race proofs.

## 8. Checks actually performed and limitations

**Executed:** read-only `git status --short` (initially clean), `git rev-parse HEAD`, scoped source/document searches and bounded reads supporting the citations. Delivery checks passed: strict UTF-8 decoding, nonempty report below 1 MiB, exact changed/untracked-file scope containing only the assigned report, and no trailing whitespace. `git diff --check` also returned zero; the explicit report whitespace check covers the untracked report that Git's ordinary diff does not include.

**Static inspection only:** enrollment admissibility, namespace derivation, port contracts, pagination/parser failure behavior, decision/ownership constraints, and the race analysis above. No fake-store fixture or behavioral test was executed.

**Not executed:** Rust build/tests/lints, adversarial fake-store tests proposed here, Azurite/cross-process tests, live Azure listing/credential/permission checks, deployment or any exec-based inspection. This report-only assignment implements no producer to run those behavioral acceptance checks against and makes no live access claim. No source was changed, no dependency restored, and no process/server was started. No test result from the prior report is inherited. Production validation therefore remains **INCOMPLETE**, not passed.

S8-09 is untouched. No-reader closure provides no reader reseed qualification and no substitute for inaccessible-volume, capacity, work-registry or positive-process obligations. Success of this design's future K3 producer would close only its own evidence gap.
