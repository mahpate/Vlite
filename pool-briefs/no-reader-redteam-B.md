# Adversarial review: seeded ABSENT K3 producer B versus admission-ledger design A

**Verdict: sound with the conditions below, not sound merely from repeated observations (a)-(e).** B can avoid A's general reader-admission ledger if it proves that this particular tenant/target has never had an enabled reader-producing domain and cannot acquire one during the suffix. The missing-binding fact is a useful structural exclusion, but the transfer slot does not itself freeze that binding. Reader runtime and raw-pin primitives also do not consult it.

**Validation: INCOMPLETE for implementation/production enablement.** This is a source-based design review, not a successful behavioral qualification of B. The attempted Rust regression command did not reach compilation because the isolated offline Cargo cache lacked a dependency. No B implementation, adversarial runtime fixture, Azure permission inventory, or end-to-end suffix was executed.

Inspected checkout: `1bfd6b4549b378b8bc8f9adfe22ff4544d0ac15e`. A's supplied report was read at `reports/ccdc3a60bf9c49139e9dc74cb0ad012f/80600ea7fe5448a28a9fc58d636b3417.md`. Its recorded source base differs; the product citations below were inspected in this checkout. Repository citations use `/`; actual Windows tool paths used `\`.

## 1. What B must prove

B is a restricted *unreachability proof*, not a smaller implementation of general reader shutdown:

1. The accepted seed authorization identifies exactly this tenant, installation, scope, lineage, canonical archive/control locations, and explicit ABSENT choice. No approval is inferred from zero replicas, no profile, a missing route, or omission.
2. No authentic create intent can still create an archive-target binding for this tenant. It is not enough that the binding happens to be missing now.
3. There has never been a reader materialization, issued reader-capable identity, reader restore, reader selection, or unsettled reader effect in this authorization's domain. In particular, historical writer-only *receipts* are not automatically a history of all directory publications.
4. The transfer retains its actual lifecycle slot/current suffix ownership through Prepared, E4 route readback, positive drain, Closed, and fresh resolution. There is no reader enablement or binding migration at slot release; adding readers later requires A or an equivalent fully qualified admission design.
5. All source errors, incomplete scans, unsupported histories and unknown acknowledgements block. A content hash binds immutable evidence, but is not independent authorization or a lock.

With these invariants, an empty materialization/pin scan is a cross-check on a domain that has no possible legitimate reader producer, rather than a claim that two Blob listings form an atomic snapshot. Without these invariants, A's register-before-effect protocol is doing essential work that B has omitted.

## 2. Product-path inventory

“Bypasses (a)” means the function does not read the create-bound archive-target location. It does **not** by itself establish an in-scope attack: ordinary trusted callers, available credentials, and reachable dispatch must also be shown.

| Product path | Inspected evidence and effect while (a) holds |
|---|---|
| REST SetReaders submission | `src/server/tenant_provisioning/admin.rs:1332-1395,1406-1422` authenticates the REST actor and accepts a SetReaders intent. Acceptance is not reader creation. A queued accepted operation may exist while unbound. |
| CLI `tenant-deployment readers`, `work`, resume/cancel actions | CLI dispatch maps `readers` to SetReaders at `src/server/tenant_provisioning/admin.rs:2148-2165`; submission uses the shared acceptance/reservation flow at `:1963-1998`. Production work dispatches SetReaders to the reader composition at `src/server/tenant_provisioning/worker.rs:225-253`. There is no alternate production reader constructor in this dispatch. Resume/cancel does not turn an absent binding into reader evidence; cancellation is withdrawal or lifecycle cancellation at `src/server/tenant_provisioning.rs:1766-1808`. |
| `worker/readers` with production or injected evidence | `src/server/tenant_provisioning/worker/readers.rs:174-234` checks startability and refuses non-present fleets. Every normal attempt calls `archive_target::for_reader` before dispatch/resolution at `:279-290`. `for_reader` calls `binding` first, `src/server/tenant_provisioning/archive_target.rs:787-790`; `binding` refuses no newest binding at `:569-571`. Thus actual unbound storage blocks before materialization, adapter or ARM even if other evidence eventually becomes available. Current production additionally has `Evidence::none`, `src/server/tenant_provisioning/worker/readers.rs:137-150`, but this incidental lack of qualification is not the structural proof. |
| Present managed and legacy reader-input variants | Both are selected by `dispatch`, `src/server/tenant_provisioning/reader_inputs.rs:42-114`, **after** the worker has loaded the store-bound archive. Managed verifies K1 and resolves DD-009 inputs; legacy uses the retained archive/approval. `resolve_profile` rejects non-present fleets and non-writer-only routing at `:354-380`, then checks archive identity at `:399-415`. No public zero-reader generation path follows from this. |
| Low-level SetReaders variants | `Driver::reserve_readers`, `reserve_readers_checked`, `set_readers`, `set_readers_observing`, and shared apply logic are at `src/server/tenant_provisioning/aca.rs:2996-3148`. They do not independently reload (a). Present apply checks scope/profile/ownership and lifecycle holding, then creates or updates the reader app at `:3166-3232`; absent apply unpublishes and stops apps at `:3273-3285`. These internal primitives are not independent production admin endpoints. The production worker is the binding-checking composition; directly invoking these with fabricated/internal proof capabilities is not an ordinary REST bypass. |
| Generation, including `generate_dd009` | `src/server/tenant_provisioning/reader_inputs.rs:975-1020` validates a supplied spec; `:1098-1128` builds files, including isolated-pin reader config and gateway trust. `generate_dd009` at `:1144-1169` calls that generator and attaches the supplied verified K1 target. It does **not** check the operation-store binding or write a materialization. Search found its callers in tests, not a production CLI/API call. It is a generator, not identity issuance or ARM dispatch. Exporting it as a new provisioning entrypoint would invalidate the reachability argument. |
| Materialization and enrollment records | `src/server/tenant_provisioning/reader_inputs.rs:717-759` derives the tenant/app/generation root. `record` at `:790-805` and `record_enrollment` at `:807-843` check the operation fence and write create-only; neither checks (a) or the lifecycle slot. The production worker reaches them only after the binding gate, at `src/server/tenant_provisioning/worker/readers.rs:426-442`. **Important:** these records precede `reserve_readers_checked`; a slot cannot substitute for proving the binding gate remains closed. |
| `approve-readers`, `archive-target` CLI | `src/server/tenant_provisioning/admin.rs:2048-2072` calls the archive/approval producers, not a reader constructor. `approve_readers` reloads the deployment link and binding at `src/server/tenant_provisioning/archive_target.rs:700-728`; it cannot approve an unbound tenant. It stores approval only and grants nothing. `archive-target` renders the already linked target, not a bind-to-existing-tenant command. |
| Reader server enrollment and restore | Public `ReaderApply::enroll` connects directly to the target, `src/server/reader_apply/follower.rs:275-282`. The server calls it on `--reader-apply-file` at `src/bin/vlite-server.rs:1133-1148`. For disposable-v1, missing strict enrollment is rejected, `src/server/reader_apply/follower.rs:316-332`; strict authentication verifies K1/target data, `src/server/reader_apply/strict.rs:65-118`. Neither reads (a), the tenant's materialization root, nor the ABSENT authorization. With adequate externally supplied credentials/configuration, this is a genuine runtime bypass of (a). |
| Raw pins and `pin_reader` callers | The only non-test direct caller found is reader enrollment, `src/server/reader_apply/follower.rs:403-406`. `Sets::pin_reader`, `src/server/cloud_backup.rs:1893-1958`, checks published state/capacity and issues `Cond::Create`; there is no lifecycle, ABSENT or binding check. Remaining direct callers found by source search are tests. The ordinary non-isolated branch writes a set-record operation pin instead, `src/server/reader_apply/follower.rs:403-406`. |
| Reader download/local copies/continued application | After pinning, enrollment fetches at `src/server/reader_apply/follower.rs:433-435`, follows the archive at `:450-459`, and creates the second local database copy at `:480-505`. `ReaderApply::step/start/stop` are at `:584-616`. None depends on a new SetReaders acceptance. Already running readers cannot be dismissed by looking only for future SetReaders dispatch. |
| Gateway reader selection | `src/server/gateway.rs:457-485` uses authenticated tenant routing. Only a read with `read_routing == Readers` and a reader endpoint selects a reader; writer-only always selects the writer. Real forwarding takes a feed snapshot and calls routing at `src/server/gateway_mode.rs:653-691`. It does not check (a), materialization or seed approval. A historical cached/read-in-progress snapshot matters unless there has never been a reader-selecting route. |
| General directory CLI/admin control edits | `src/server/gateway_mode.rs:1402-1429,1510-1537` permits initial publication and directory replacement. The update uses `Objects::apply`, whose guards are `src/server/control_state.rs:2033-2070,2088-2132`. A reserved or permanently managed tenant cannot have its route replaced by these legacy edits; an **unmarked, unreserved** tenant can. Route validity permits dedicated reader routing without an archive-target lookup, `src/server/control_state.rs:318-345`. |
| Generic restore, admin pins and drills | Offline `cloud_restore` takes a **set-record** pin at `src/server/cloud_recovery.rs:751-755`; supported restore is rekey-only, seed/identity-preserving mode refuses at `:304-311`. This is not a same-lineage reader restore or reader selection. Admin restore/drill uses `Sets::pin`, `src/server/backup_policy.rs:1383-1401`; explicit operator pin does likewise at `:2714-2725`, exposed by the handler at `:3036-3046`. Admin restore explicitly refuses disposable writers at `:3022-3025`. These paths can create non-reader archive holds while (a) holds; scanning only raw reader pins must not erase or release them. |
| Plain read-only server/local database copy | The binary's documented `--serve-mode reader` can serve an existing file without reader-apply (`src/bin/vlite-server.rs:22`, and optional apply handling at `:1133-1153`). Serving an administrator-supplied copied file does not create an operation-store materialization or raw pin. This requires possession of the file and serving credentials outside the proposed product issuance contract; it must be covered by the same explicit bypass/admin boundary, not claimed impossible by (a). |

Two distinctions are essential:

- **Writer-only is not reader-free.** SetReaders deliberately installs a reader endpoint while retaining writer-only routing (`src/server/control_state.rs:1735-1786`); a reader can exist without any gateway reader selection. B needs (b), credential provenance, and historical restrictions in addition to (d).
- **K1 is not a materialization permit.** `src/server/reader_apply/enrollment.rs:80-163` authenticates Serving disposable authority, claim/first-head/target evidence. Runtime `EnrollmentTarget::authenticate` consumes that proof, not an accepted reader-materialization record. A legitimate writer claim can exist while no reader has ever been authorized.

## 3. Can the missing binding change during the suffix?

**Yes, in general. No, for a strictly qualified seed-only tenant with no possible pending create. The transfer slot is not the binding freeze.**

The archive binding location is a **root across generations**, `{O}/archive-targets/{tenant}/`, not just `g1.json`. Names derive at `src/server/tenant_provisioning/archive_target.rs:158-160,217-219`; reader resolution chooses the newest generation by listing at `:432-449,569-575`. B must prove that entire root absent with its strict scanner; a missing expected generation or any `archive_target_unbound`-shaped error is not enough.

`archive_target::bind` at `src/server/tenant_provisioning/archive_target.rs:366-383` accepts only a Create intent with a target (`expected`, `:222-238`) and writes create-only. It **does not read the lifecycle slot**. It is called from acceptance/retry/reconciliation at `src/server/tenant_provisioning.rs:879-895,948-963`; retry may complete a previously missing binding. Those effects precede managed reservation.

New Create requests cannot choose an existing tenant ID: acceptance generates a random 128-bit tenant ID for Create at `src/server/tenant_provisioning.rs:925-932`. No supported “attach archive target to an arbitrary seeded tenant” mutation was found. Consequently a seed-only tenant with no pre-existing Create intent has no ordinary future same-tenant binder, under the repository's normal random-ID noncollision assumption. A tenant merely *seeded into an authority* is not automatically proven to have that operation-store provenance.

The actual slot has narrower, valuable guarantees:

- Transfer reserve CAS holds the slot and permanently marks disposable-v1 at `src/server/tenant_provisioning/transfer.rs:276-319`. `Snapshot::reserve` rejects competing lifecycle holders and migrations at `src/server/control_state.rs:1313-1340`.
- Legacy directory edits are constrained while reserved (`src/server/control_state.rs:2110-2132`) and remain constrained by the permanent writer-profile mark thereafter (`:1199-1230,2088-2104`).
- Lifecycle ownership checks reload the slot/target/cancellation at `src/server/failover_lifecycle.rs:208-242`. Suffix claim checks exact Transfer slot, operation, request and lifecycle generation at `src/server/failover_suffix/journal.rs:190-219`.
- Slot release requires a sealed outcome at `src/server/control_state.rs:1801-1859`; routed transfers cannot use the unrouted `Transferred` shortcut (`:1833-1845`). Suffix close verifies current journal ownership and no uncertain actions at `src/server/failover_suffix/journal.rs:440-483`.

These are not a Blob prefix lease and do not revoke an already dispatched materialization/pin/restore. The B adapter must check the actual current slot in addition to journal ownership on each external call; a cached `SuffixOwned` is not a live slot read.

## 4. Attacks and comparison with A

Comparisons assume A's proposed mandatory admission enforcement actually exists from authenticated genesis. A's design report is not evidence that today's runtime primitives enforce that protocol.

### Attack 1: delayed create binding defeats a claimed lifecycle freeze

**Interleaving:** C accepts a Create for tenant T with archive target, persists `intent.json`, then pauses before `archive_target::bind` (`src/server/tenant_provisioning.rs:948-949`). An independently seeded authority is associated with T; transfer reserves T. B observes no binding/materializations/pins and makes its inventory. C resumes, or acceptance is retried, and creates the binding without reading the slot (`archive_target.rs:366-383`; retry `tenant_provisioning.rs:879-891`). The suffix's claimed permanent exclusion (a) is now false.

**Comparison:** B's listed structural observations admit this history unless “seeded” additionally proves no accepted Create can bind T. A's correctly closed producer domain does not turn a late permitted effect into an unregistered reader: admission must be accounted for before dispatch. A could allow a harmless declaration-only binding, but then still blocks reader effects; the meaningful distinction is B's loss of its substitute for admission control, not a claim that A forbids every binding write.

A concrete late *reader dispatch* is not established in today's production: its worker also lacks qualification/coordination evidence. With an enabled reader worker, however, materialization precedes reader slot reservation (`worker/readers.rs:426-442`), so “the transfer owns the slot” is not a proof that no late materialization can appear. Enforce condition C2 below, rather than rely on today's unrelated production refusals.

### Attack 2: legitimate reader runtime delays its raw pin beyond the last scan

**Interleaving:** a configured runtime authenticates K1 and passes the published-set checks, then pauses before `Sets::pin_reader`'s PUT (`src/server/reader_apply/follower.rs:316-343,403-404`; `src/server/cloud_backup.rs:1899-1931`). B completes its empty scans and persists drain/readback. The runtime resumes its PUT, downloads and creates local copies. Neither the PUT nor runtime consulted (a).

**Comparison, carefully scoped:** if B's premise is true that **no product-issued usable reader identity/configuration exists without retained materialization**, this runtime cannot be an in-scope legitimate producer while (b) holds. Obtaining an independently granted pin-writer, using a writer/admin identity as a reader, or supplying bypass credentials is **outside both A and B's stated boundary**. A cannot defeat an unrestricted writer that ignores its protocol.

If existing “ordinary” deployment credentials permit this invocation without prior materialization, that is **B-admitted/A-excluded**, not an administrator excuse: A requires the legitimate producer to register before the PUT and holds freeze pending until it settles. B must qualify credential provenance including inherited grants and alternate binaries; the code alone does not enforce the claimed implication. Repeated scans, an extra before-PUT GET, or a stale-owner check cannot retire the already admitted PUT.

### Attack 3: reader selection happened before managed marking, with no lifecycle receipt

**Interleaving:** while T is unmarked/unreserved, an administrator uses normal `control-state update --directory-file` to publish a dedicated `Readers` route (`src/server/gateway_mode.rs:1510-1537`; validity `src/server/control_state.rs:333-336`). A gateway reads it and selects that endpoint (`src/server/gateway_mode.rs:653-691`; `src/server/gateway.rs:472-485`). A subsequent ordinary directory edit restores writer-only. Transfer now marks T, and all lifecycle receipts B can find are writer-only. A gateway request or its response may still be outstanding.

**Comparison:** this is a **B-observation gap that A's from-genesis selection admission excludes**. Normal directory publication is a product admin operation, not an out-of-band Blob writer. The selected endpoint need not even have been provisioned by SetReaders for a selection to occur. If “writer-only routes” is stipulated as an authenticated *entire-history* condition, this history is outside B; current route plus all lifecycle receipts alone does not prove that condition. A also cannot retrospectively qualify an untracked pre-genesis selection; it must refuse that migration.

Minimal answer: qualify fresh seed genesis before any selectable route, or supply an authenticated complete route-publication history and settle all old selections. Do not equate “no lifecycle receipt for a reader route” with “no reader route ever published.” There is no need to build a general gateway ticket ledger for genuinely never-selectable genesis.

### Attack 4: a normal SetReaders/approval/resume races a qualified suffix

**Interleaving:** B holds the slot and has proven no possible binder. A client submits present SetReaders, approves readers, resumes work, or tries an absent-removal variant. Submission can leave an accepted operation, but approval/binding resolution refuses. The reader worker cannot get past `for_reader`; a new lifecycle reservation also loses to transfer.

**Comparison:** **neither admits a reader effect** under these conditions. Evidence: worker `src/server/tenant_provisioning/worker/readers.rs:279-290`, approval `src/server/tenant_provisioning/archive_target.rs:700-728`, slot `src/server/control_state.rs:1325-1340`. Accepted intent is not materialization or reader identity issuance. An absent removal is not a constructor (`src/server/tenant_provisioning/aca.rs:3273-3285`). This is the strongest argument for B's narrow exemption.

### Attack 5: paginated emptiness, malformed names, and a late insert

**Interleaving:** scanner sees an empty intermediate page with continuation, stops early, or ignores a malformed old-generation raw pin. Alternatively an active producer inserts a name lexically before a continuation cursor after that cursor has passed.

**Comparison:** B's specified terminal-marker/strict-order/no-repeat/budget rules reject the first cases, as should A. The final case remains **B-admitted/A-excluded if a legitimate producer exists**, because ordering validates a traversal, not snapshot isolation. With C2-C4's closed producer domain, that insert requires a bypass writer and is shared out-of-bound behavior. Native paging is available at `src/server/cloud_backup/azure.rs:745-790`; do not use the lossy decoded-reader-pin helper (`src/server/cloud_backup.rs:2005-2026`). Apply strict completeness to binding and operation-history scans too, not only materialization/pin scans.

### Attack 6: stale owner or transplant of immutable success evidence

**Interleaving:** owner X scans; takeover Y advances the suffix fence; X writes a settlement, or a later invocation reuses an old drain object for another route/tenant/target. A SHA-256 revision and create-only PUT alone do not reject either.

**Comparison:** B as proposed binds owner/inventory/E4 receipt, so it rejects simple transplantation if these are actually checked on every load. It still needs live slot/fence checks and a rule that a late immutable object from X cannot authorize Y. A also requires this current-owner fencing; this is **a shared implementation obligation**, not evidence that A's ledger magically fences arbitrary stores. The adapter must independently authenticate the full envelope and readback. Relevant existing owners: `src/server/failover_suffix/journal.rs:190-219,288-292`; K3 compares its current owner/history around transitions at `src/server/reader_apply/closure.rs:238-245,312-318`.

### Attack 7: “no readers” becomes “no archive obligations,” or reader enablement resumes after Closed

**Interleaving:** B returns empty archive-reference closures together with its empty reader inventory, releases non-reader pins, or releases lifecycle custody on a receipt that was never positively re-resolved. Alternatively a later change attaches storage/enables readers because design A is only documented as future work.

**Comparison:** **B-admitted/A-excluded if implemented that way**, but avoidable without a general reader ledger. K3's no-reader predicate only empties readers/work/restores/raw pins (`src/server/reader_apply/closure.rs:594-610`); authentication still demands anchor, current base and current head closures (`:704-738`). Prepared creates/verifies holds before route permission, and finish performs drain/source/readback (`:252-296,319-337`). B must retain that machinery and replacement protection. Future reader enablement must be an enforceable unsupported transition, not a scheduling intention. Under C2's no-binder invariant, today's normal SetReaders already stays unbound; new migration/generator/deployment entrypoints must not silently bypass that invariant.

### Attack 8: privileged storage mutation or manual reader launched from copied data

**Interleaving:** an unrestricted storage administrator writes a raw pin or deletes materialization history after inventory, forges history, grants a new identity, or starts a reader on a copied database using separately provisioned credentials.

**Comparison:** **both admit the physical possibility; shared stated trust exclusion**. A's Blob ledger is not protection against administrators able to bypass or rewrite its enforcement. This is different from ordinary supported admin APIs in attacks 1 and 3. Explicit qualification must define which operations/principals are trusted protocol participants and which are bypass administrators; it must not relabel an unmodified ordinary reader path “out of band” merely because it exposes a gap.

## 5. Minimal additional conditions/gates

These are the smallest defensible restrictions for this delivery. They deliberately prefer rejecting questionable historical tenants to implementing A piecemeal.

| ID | Required condition or gate | Evidence motivating it |
|---|---|---|
| C1 | **Authentic seed ABSENT genesis, not just a local boolean.** Require the explicit field before seed side effects; retain accepted intent and receipt in protected durable storage, bound to tenant/lineage/target and a versioned schema. Re-derive it on every producer entrypoint after K1. Reject missing/legacy approvals; do not upgrade old receipts by default. | Today's seed CLI accepts installation/scope/seed ID/dimensions but no tenant or reader approval, `src/server/writer_authority.rs:103-117,177-214`. `SeedPublication` similarly lacks tenant/approval, `src/server/tenant_provisioning.rs:2926-2956`. Seed receipt fields at `src/server/tenant_provisioning/seed/bootstrap.rs:27-34,242-250` are not such authorization. The current CLI uses possession of configured storage credentials, not a demonstrated separate admin-principal authentication flow (`writer_authority.rs:76-84,216-243`); qualify the administrator credential boundary explicitly. |
| C2 | **No possible same-tenant binder.** Strictly enumerate all generations of the authoritative binding root and authentic retained operation intents; reject any Create for T that could complete a bind, including unknown/corrupt relevant history. Restrict B to a seed-only identity not allocated by such a create. Future Creates allocate fresh IDs; no attach/rebind/migration path may enter this mode. If this provenance cannot be proved, B refuses; use A or an atomic, properly settled binding-admission protocol instead. | `src/server/tenant_provisioning/archive_target.rs:222-238,366-383,432-449`; `src/server/tenant_provisioning.rs:879-891,925-958`. Operations are global under the operation prefix, not partitioned by tenant (`src/server/tenant_provisioning.rs:780-785,967-1000`). The transfer slot does not cover this write. |
| C3 | **Never-selectable route genesis.** Establish the initial authorized control-state provenance before any reader-selectable publication, preferably while unrouted and before releasing any bootstrap custody. Keep the permanent managed mark and complete authenticated writer-only route chain. Reject legacy/adopted directory histories not demonstrably complete. A routed seed may qualify only with that evidence, not just its latest route/receipt. | `src/server/control_state.rs:318-345,1215-1253,2088-2132`; `src/server/gateway_mode.rs:1510-1537`; gateway selection `src/server/gateway.rs:472-485`. |
| C4 | **No legitimate reader-capable credential/configuration without retained materialization, from inception.** Qualification must cover raw-pin identities, writer identity misuse, inherited role assignments, older binaries and manual runtime configuration. Product deployment must persist materialization before issuing usable reader access. No reader effect may already be dispatched. Missing proof blocks B; do not infer this property from an empty prefix. | Runtime directly connects and authenticates K1, `src/server/reader_apply/follower.rs:275-282,316-343`; raw-pin PUT has no binding gate, `src/server/cloud_backup.rs:1899-1931`; normal worker records materialization before dispatch, `src/server/tenant_provisioning/worker/readers.rs:426-442`. The repository does not prove external IAM history. |
| C5 | **Custody, exact source checks and no reopening.** On each `plan`, `pin_names`, `drain`, `read_drain`, reload current Transfer slot, lifecycle generation, exact operation/request/target, current owner fence, authorization, K1, and all structural facts. Keep the slot/guard through seal/resolution. Cancellation/unknown/stale history never releases protections. A later feature enabling readers must explicitly retire this mode and require A; no default path through the v2 union. | `src/server/failover_lifecycle.rs:208-242`; `src/server/failover_suffix/journal.rs:190-219,440-483`; `src/server/control_state.rs:1801-1859`. Current `Binding` alone omits full target identity (`src/server/reader_apply/closure.rs:34-43`); full suffix identity is declared in `src/server/failover_suffix/contract.rs:14-32`. |
| C6 | **Preserve all K3 protections and exact positive evidence.** Introduce explicit v2 authority bytes while preserving v1 bytes/goldens; K1 stays first. Inventory revision hashes the full immutable manifest including source/scanning evidence. Drain is exact create/readback evidence bound to current owner, inventory and real E4 route receipt; old-owner or different-route settlement is not adoptable success. Retain parent-held current/replacement archive closures and unrelated operator/restore holds. Never manufacture K2b enrollment. | `src/server/reader_apply/closure.rs:34-43,230-337,594-610,655-738`; materialization enrollment `src/server/tenant_provisioning/reader_inputs.rs:807-843`; operator pins `src/server/backup_policy.rs:2714-2725`. |

No new per-request gateway ledger, live-reader stop protocol, general restore roster or reader identity broker is needed **if C1-C4 truly leave zero possible legitimate reader producers**. If satisfying C4 requires revoking existing readers or settling unknown dispatched work, the tenant is outside B; the scope reduction has failed and A's effort/requirements return.

## 6. Implementation estimate and exact write scope

**Estimate for qualified B: 36-52 engineering hours**, including the conditions above and focused regression/adversarial tests. This is not a 4-8 hour “empty-list adapter.” Confidence is medium-low until C2-C4 provenance and shared hold-store contracts are agreed.

| Work | Hours |
|---|---:|
| Versioned seed ABSENT input, authentic retained approval/provenance and receipt/retry handling | 6-8 |
| K3 v2 authority union, strict decoder/replay propagation and unchanged-v1 golden coverage | 6-8 |
| Strict producer scans, no-binder/route-genesis qualification, immutable inventory and current-custody checks | 8-12 |
| Positive drain/E4 readback, real archive-reference holds and suffix integration | 6-8 |
| Fault/race tests, wire compatibility, targeted build/test/lint and integration repair | 10-16 |
| **Total** | **36-52** |

This includes implementation of the B-specific qualification/refusal gates, not historical IAM remediation, building general reader enablement, unrelated E4/E5/E7 work, or waiting for authorized Azure qualification. It assumes common K3 hold/index contracts can be reused rather than inventing new resource-side fencing. If a safe production archive-hold backend must also be built outside those contracts, re-estimate rather than declaring the ledger savings achieved. Compared with A's 40-60 h, savings are modest because authority/wire compatibility, custody, archive protection and evidence tests remain; the avoided part is the general register-before-reader-effect domain.

### Actual write scope of this research delivery

Only:

`reports/098ab4b050054bd1a56e1e1942e4f2a4/2f85875ff63741b38465a94a64d16b24.md`

No source changes, commits, branch changes or pushes are part of this delivery.

### Proposed bounded source allowlist for a later B implementation

This is a proposed allocation, not permission exercised by this review:

- Existing seed inputs/facade: `src/server/writer_authority.rs`, `src/server/tenant_provisioning.rs`, `src/server/tenant_provisioning/seed/bootstrap.rs`, `src/server/tenant_provisioning/seed/bootstrap_tests.rs`.
- New trusted authorization/seed-only provenance module: `src/server/tenant_provisioning/no_reader_authorization.rs`, `src/server/tenant_provisioning/no_reader_authorization_tests.rs`.
- Existing K3 wire/replay and test files: `src/server/reader_apply/closure.rs`, `src/server/reader_apply/closure/journal.rs`, `src/server/reader_apply/closure/replay.rs`, `src/server/reader_apply/closure_tests.rs`, `src/server/reader_apply/closure/replay_tests.rs`.
- New B producer and its fixtures: `src/server/reader_apply/closure/no_readers.rs`, `src/server/reader_apply/closure/no_readers_tests.rs`.
- Shared suffix composition only: `src/server/failover_suffix/driver.rs`. Coordinate its ownership; do not implement unrelated suffix stages there.

No edits to reader runtime, `pin_reader`, gateway routing, SetReaders drivers or control-state semantics are necessary for the **reject-unqualified-genesis** variant recommended here. If implementation instead wants to admit historical readers, add new binding entrypoints, or enforce new shared resource/admission semantics, stop calling it this bounded B and explicitly enlarge the design/write scope.

### Proposed runtime writes, separately from code paths

Use the already authenticated canonical coordination prefix `A` (trailing slash), operation-store prefix `O` (no trailing slash), and an installation/scope/tenant/lineage/target domain hash `I`. Keep A's proposed evidence naming where possible:

| Store/location | Permitted B effects |
|---|---|
| `{A}reader-closure/v1/{I}/authorizations/{D}.json` | Create-only versioned no-reader authorization containing/referring to the authentic accepted seed intent/receipt. `D` hashes its exact bytes. |
| `{A}reader-closure/v1/{I}/inventories/{D}.json` | Create-only full inventory manifest; revision equals exact bytes' SHA-256. |
| `{A}reader-closure/v1/{I}/drains/{B}.json` | Create-only exact settlement bound to closure binding `B`, owner, inventory revision and E4 receipt. |
| Existing agreed K3 journal/index/checkpoint and archive-reference hold namespaces | Only normal fenced Prepared/Drained/Closed checkpoints and logical hold membership/release required by K3. Exact names must come from the shared implementation, not a second ad hoc B ledger. |
| Explicit protected seed-approval object, proposed `{O}/seed-absent-authorizations/{tenant}/{seed-id}.json`, plus local seed receipts | Create-only accepted seed intent/provenance; bind its exact reference into the authorization. Version changed local receipts. This namespace is proposed, not present today. |

B does **not** write archive-target bindings, materialization/enrollment records, reader pins, reader profile secrets, ARM resources, local reader roots, or reader permissions. It never deletes scan evidence or unrelated holds. Existing writer seed publication/archive operations and E4 route publication remain their owners' normal effects, not privileges added to the no-reader producer. No new reader-admission `Open/FreezeRequested/Frozen` head or per-reader ticket subtrees are in B's scope.

## 7. Checks executed, not executed, and remaining uncertainty

**Actually executed:** initial read-only `git status --short` (clean), `git rev-parse HEAD`, scoped source/call-site searches and bounded reads, and PowerShell source-file/evidence-presence checks (five exact source strings plus one file-read check). These are static evidence checks, not behavioral tests. Delivery checks succeeded: strict UTF-8 decoding, nonempty report under 1 MiB, no trailing whitespace, 79 explicit source citation file/range bounds, and `git status --short --untracked-files=all` showing only the assigned report. `git diff --check` also returned success; the explicit whitespace check covers this untracked report, which ordinary Git diff does not include. Citation bounds checking is not a substitute for the manual source inspection above.

**Attempted but could not execute tests:** `cargo test --offline --locked --features server --lib server::tenant_provisioning::archive_target::tests`, using a unique temporary directory outside the checkout for `CARGO_HOME`, `CARGO_TARGET_DIR`, `TEMP` and `TMP`. Cargo exited **101** during dependency resolution: no matching `base64` package in the configured replacement registry's isolated offline index, required through workspace member `vlite-ffi`. No test binary was built or run. The temporary directory was removed. Dependencies were not fetched into shared configuration/caches.

**Not executed:** B-specific fixtures (no implementation exists here), Rust build/lint, golden compatibility tests, cross-process delayed-PUT tests, live Blob pagination/permission qualification, IAM/deployment history inventory, or an end-to-end suffix. Static analysis cannot verify that a real tenant has never received bypass-capable credentials, that its route history is complete, or that its storage principal is sufficiently restricted. Those remain explicit enablement prerequisites.

Recommended kill tests for implementation: paused Create acceptance before bind; delayed raw-pin PUT after inventory; unmarked directory Readers-to-WriterOnly history without lifecycle receipt; historical materialization under another app/generation; nonterminal empty list page and cyclic marker; stale owner writing a late immutable settlement; wrong tenant/target/route authorization transplant; and v1 byte-for-byte compatibility. Correct B must refuse the first three unless the scenario is demonstrably outside its authenticated genesis, not merely pass the final empty scan.

**Bottom line:** B is defensible for a proven never-enabled, never-selectable, no-possible-binder seed domain. No in-scope reader-effect path was found that can pass the supported worker's missing-binding gate under that domain. Several lower-level/runtime paths bypass (a), so the conclusion depends on qualified provenance and the explicitly shared bypass-administrator boundary. Without those conditions, do not enable B or claim that A's concurrency protection has been replaced.
