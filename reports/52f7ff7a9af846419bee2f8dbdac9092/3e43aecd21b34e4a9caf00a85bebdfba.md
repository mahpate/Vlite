# DD-009 S4: strict reader enrollment and routing handoff

**Status: INCOMPLETE for implementation and end-to-end validation.** This is a research/design report, not a passing implementation review or qualification. No source changes, Azure operations, encrypted-reader work, new dependencies, commits, pushes, or branch changes were made. Fleet freshness D1 must continue refusing.

**Recommendation [PROPOSED]:** add an explicitly selected strict enrollment contract for new DD-009 readers. Bind it to S3's confirmed current-claim head and S2's attempt identity; require a Serving authority and its actual head, never `base` or a newest-Published listing. Publish the successor's **writer-only, reader-free** route after S3 data admission; replace readers afterward under the same retained lifecycle reservation. Reader readiness, reader-fleet eligibility, route publication, and lifecycle release are separate proofs.

## 1. Evidence boundaries and inputs

Labels apply to the entire paragraph, table, or section bearing them:

- **[EXECUTED]** command or artifact check actually run here. Successful text inspection is not execution of the inspected Rust behavior.
- **[STATIC]** source/document inspection, including descriptions of existing tests. No runtime pass is implied.
- **[PROPOSED]** recommended implementation or test, not present or validated here.
- **UNVERIFIED** estimates, future behavior, or unqualified operational properties.

**[EXECUTED]** `git rev-parse HEAD` returned `68a4d5fc7f5e21ea67273789f0145d7261c4a7ac` (base **B**). The initial `git status --short` was empty. All three supplied commit objects already existed (`git cat-file -t` returned `commit`), so no fetch was needed. Their reports were read with `git show`, including the specific sections cited below. "CI green" is assignment context, not independently checked here.

**[STATIC] Source notation:** every `src\...:line-range` and `tests\...:line-range` reference below is at B, not at an input report's older analysis base. Immutable source root: [mahpate/Vlite at B](https://github.com/mahpate/Vlite/tree/68a4d5fc7f5e21ea67273789f0145d7261c4a7ac). Line ranges are inclusive.

| Input | Exact source and relevant material [STATIC] |
|---|---|
| Coordinator decisions **D** | `docs\projects\feature-aca-ha\design-tenant-provisioning\design-tenant-provisioning.prd.md:2489-2518`: decision 2e, new opt-in tenants only, no freshness from base, unchanged refusals and slice estimates. |
| Frozen contract **F** | Same PRD, `:2665-2693`: separate E, writer attempt/claim, publication revision, journal fence, reservation and directory A. Steps 8-10 require new-E baseline/head, then admission and successor-route CAS, then readers and quarantine. |
| Design study **I1** | Commit `0fe50f3feab2835109c2ea5126ce3705637d50ea`, `reports/9b7a926dcd0940698a4abc2ce6b2dfc4/6c1ca71c55524682acc051a1ca74d101.md`, especially lines 136-150 and S4 row at 233. Missing-authority fallback, explicit HA expectation, fail-closed restart/reseed, preserved legacy defaults, writer-only routing, and the authority/directory non-transaction limitation. |
| S5 gaps **I2** | Commit `655067afb8cac87ac47401a99c40488b689b661e`, `reports/a4554bacddcf49b3a1b470781ceb9852/7a15be1378fc406abb1900538535410a.md`, rows 8-10 at lines 55-57, G10 at 100, T11-T13 at 127-129, and handoff rows 171-174. S5 retains ownership/reservations through S4 and S6 and must not reimplement readers. |
| Accepted S3 design **I3** | Commit `3698b802659610b7353891a55098ca5ebdb7d689`, `reports/80cdbbd218fe4b159da72bc3f467a052/989786585f024aeda191dcf56cacfe8b.md`, section 3.2 at lines 176-197. Proposed `ConfirmedHead` plus coherent `CutToken`, exact selected-head verification and ownership recheck before admission. This is a design input, **not an implemented receipt API** at B. |

This slice is one continuous enrollment-to-routing trace; it was not split into independent subtasks.

## 2. Exact current code map [STATIC]

### 2.1 Enrollment, following, reseed, and serving evidence

| Seam at B | Actual behavior and significance |
|---|---|
| `src\server\reader_apply\follower.rs:23-102` | `ReaderApplyConfig` has target/key paths, local directory/capacity, timing and `isolated_pins`; it has **no required-HA, expected tenant/scope/epoch/claim/head contract**. Loading uses `deny_unknown_fields`, validates paths/bounds and requires the served path to be slot A. |
| `src\server\reader_apply\follower.rs:186-225` | Isolated pins require a usable platform replica name; pin reason is `reader-apply:<replica>`. No sanitized/ambiguous fallback is allowed for isolated mode. This is a pin-owner identity, not E or writer authority. |
| `src\server\reader_apply\follower.rs:260-319` | `enroll` connects; `enroll_clocked` anchors the monotonic clock before reading authority. Authority present selects `head.or(base)`; authority absent leaves `head=None` and selects the first Published record in the listing. Thus a previously HA-intended process has no configured way to forbid initial legacy fallback. |
| `src\server\cloud_backup.rs:1179-1187` | `Sets::read_authority` maps missing authority to `Ok(None)`, other errors propagate. This optional behavior serves legacy callers and should not be changed globally. |
| `src\server\reader_apply\follower.rs:320-367` | Enrollment releases this replica's prior pins, pins the chosen set, validates/removes only its A/B directories, creates private slots, and fetches into A. Strict identity refusal should precede these effects. |
| `src\server\reader_apply\follower.rs:367-446` | For an authority-selected baseline, fetch must have HA metadata and matching manifest hash; `HaIdentity::check_scope` is called; `follow_archive_ha` verifies/applies the selected archive. After copying/syncing B and capacity/space checks, enrollment **unconditionally calls `Progress::publish`**, even when the selection was a recovering authority's base. Epoch comes from the chosen `HeadRef`, not from the record's new E. |
| `src\server\cloud_backup.rs:650-720` | `HaIdentity` is `{writer_id, epoch, scope_id, lineage}`. `check_scope` checks installation/scope/lineage **only**. `HaManifest::check_authority` additionally requires manifest E and writer ID to equal the authority record. Scope-only checking deliberately allows old recovery base identities; it is not strict current-head enrollment. |
| `src\server\cloud_backup.rs:1980-2055`; `:815-819` | Fetch requires Published state and a live pin, verifies manifest SHA and database/bundle envelopes, enforces capacity/space and database payload hash. Manifest checking refuses encrypted content. These protections are reusable, not a head-selection substitute. |
| `src\server\cloud_backup\archive.rs:426-486` | `open_archive_ha_at` validates the exact head's set/manifest/epoch and immutable index, or the baseline-only sequence/chain hash. Published status alone is not enough. |
| `src\server\cloud_backup\archive.rs:1005-1073` | `follow_archive_ha` requires the same baseline set/manifest, validates lineage and checkpoint membership, refuses regression, applies only the selected immutable index's checkpoints, and seals at the selected head sequence. It does not choose whether a `HeadRef` came from `head` or `base`. |
| `src\server\reader_apply\follower.rs:567-674` | A step rereads authority; a previously HA follower refuses disappearance. It still selects `head.or(base)`. Changed set or sequence regression requests reseed; scope is checked. **Recovering** steps use `hold`, not `publish`, so the prior freshness anchor survives. The stamp remains the selected base's old E. |
| `src\server\reader_apply\follower.rs:675-748` | Follower swaps the advanced read-only standby, then records progress. Transient store/authority unavailability and restore-space shortages retry without refreshing. Other errors latch failure and release the pin. |
| `src\server\reader_apply.rs:67-98,139-225` | `Observation` coherently stores sequence/E/monotonic anchor/wall diagnostic; `publish` replaces all fields; `hold` changes position/E but preserves the anchor and cannot manufacture one from `None`. Unknown/backwards age is stale once a bound is set. |
| `src\server\reader_apply.rs:254-318` | Failure means restart to reseed. `Service::with_reader_apply` attaches progress. Generation swap requires read-only, unencrypted, same lineage/format/graph setting; swaps under DB lock and closes the old handle afterward. No automatic hot reseed loop exists here. |
| `src\server\reader_staleness.rs:14-48,54-108`; `src\server.rs:2581-2585` | Admission/readiness reject failed or stale followers. Authenticated response metadata uses a pre-request coherent observation, conservatively stamps its E, lineage and memory-binding generation, and ages it after the request. This is not independent fleet evidence. |
| `src\bin\vlite-server.rs:634-646,1005-1010,1247` | CLI configuration is loaded before reader startup; existing `ReaderApply::enroll(config)` is called before service attachment. S4 can consume a new optional strict contract through the existing config entry point without editing this S2-owned file. |

**Important existing-test nuance:** `src\server\reader_apply.rs:1118-1141`, `ha_reader_frozen_base_is_not_a_freshness_confirmation`, first transfers authority, **then enrolls successfully at base with wall confirmation 1,000**, and only checks that later polls retain that time. The name describes polling, not a proof that enrollment never refreshes from base. `:1091-1115` covers normal HA head following/outages; `:1144-1170` covers replaced/regressed head reseed; `:1173-1189` refuses a present authority with neither head nor base; `:1192-1223` covers non-HA/hash mismatch. These are inspected tests, not passes established by this report.

### 2.2 Publication and serving-baseline boundary

| Seam at B | Actual behavior |
|---|---|
| `src\server\authority.rs:71-105,111-124` | A Serving authority requires a writer ID and a head whose E equals record E. A Recovering authority has no head. Base must have smaller E. `Observed` retains the record and ETag; `Claim` has writer ID, E and claim revision. |
| `src\server\cloud_backup.rs:1311-1399` | `publish_ha` verifies the claimant and manifest, uploads/verifies immutable material and Published record, then advances authority with the **original observed ETag**. Returns the resulting `Observed`; it does not retry publication against a successor observation. |
| `src\server\cloud_backup.rs:1401-1431` | `resolve_ha_baseline` reads authority and resolves **only `record.head`**, never base/listing; requires exact Published record/manifest SHA and `manifest.check_authority`; opens the exact immutable index. This is the closest existing strict-serving primitive. Its independent authority read must not be mixed with a caller's unrelated observation. |
| I3 section 3.2, lines 180-193 | S3 proposes preserving that resulting observation in `ConfirmedHead`, binding it to a locked `CutToken`, then reopening data admission only after exact selected-head and ownership checks. At B, S4 cannot consume such a typed completion yet. |

### 2.3 Reader lifecycle, independent evidence, and materialization

| Seam at B | Actual behavior |
|---|---|
| `src\server\tenant_provisioning\worker\readers.rs:158-215,256-328` | `startable` refuses ended/cancelled/other-owner changes and runs only a present `SetReaders`. Worker reloads store-bound archive/approval, resolves retained inputs, checks scope, preflight, observer presence, anchor/apps, and materialization before adapter/claim. |
| `src\server\tenant_provisioning\worker\readers.rs:330-406` | Adapter capability checks refuse unproven new create/update. After claim, record materialization with `driver.fence()`, reserve exact checked plan, then `set_readers_observing`. Success means a sealed succeeded operation, not merely a ready replica. |
| `src\server\tenant_provisioning\worker\readers.rs:104-145` | `Evidence::collect` composes independent permission, fleet and serving sources; production uses `Evidence::none`. No current production caller supplies authenticated positive evidence. |
| `src\server\tenant_provisioning\aca.rs:2705-2788,2988-3050` | Reader plan anchors to latest sealed lifecycle receipt and current route, preserves writer identity and E, rejects unqualified reader-routing mode/moved endpoint, and reserves only the prechecked immutable plan. It is not a failover suffix entry point. |
| `src\server\tenant_provisioning\aca.rs:3052-3104,3110-3131` | Ordinary `set_readers` applies, seals, and **releases its own SetReaders lifecycle slot**. Calling it unchanged inside a still-reserved failover would be the wrong ownership/release model. |
| `src\server\tenant_provisioning\aca.rs:3153-3290` | Present fleet requires writer-only mode, scope/profile and current route binding. Existing app update withdraws endpoint before mutation. Observer runs only after create/update/readback; eligibility is checked; each publication attempt rechecks scope, evidence validity and age. Absent fleet unpublishes before proven stop. |
| `src\server\tenant_provisioning\aca.rs:3326-3430` | Update is journaled/reconciled, not blindly resent; desired app ownership/storage/exact readback and proven conditional-update capability are required. Unknown action stays unknown. |
| `src\server\tenant_provisioning\aca.rs:3488-3620` | Eligibility requires Serving + actual head, route lineage/E match, unique replicas at the expected active revision/set/memory-binding/E, min/max counts and bounded age. A recovered old eligibility journal step does not skip the preceding current-observation checks. |
| `src\server\tenant_provisioning\aca\evidence.rs:28-51,134-176` | `Binding` binds tenant/operation/request, actuator attempt **and full journal fence**, create target/archive/identity/app/config/delivery generation, timing, lineage, memory-binding and route E. It does not carry a complete `HeadRef`, writer-claim identity or S3 first-head receipt. |
| `src\server\tenant_provisioning\aca\evidence.rs:215-250,331-345,473-559` | Authenticated reads must match a fresh nonce, Complete/version/positive source lease. Fleet collector crosschecks independent platform and serving inventories, Serving authority/current head, exact set and route identity. Source version/lease is not derived from replica health or local elapsed time. |
| `src\server\tenant_provisioning\aca\evidence.rs:632-669` | Fleet proof is binding/subject matched and single-use; later publication checks retain source leases and age them. This is evidence bookkeeping, not a remote resource fence. |
| `src\server\tenant_provisioning\reader_inputs.rs:984-997` | Retained/generated reader config is independently parsed as `ApplyFile` with `deny_unknown_fields`; any new strict field must be represented here too or valid strict profiles will be rejected. |
| `src\server\tenant_provisioning\reader_inputs.rs:503-642` | Materialization persists generation and operation intent, including approved secret-content hashes, using create-only writes. Each write checks the held actuator fence. Unknown/conflict requires exact-byte readback; unreadable/absent readback is indeterminate. This records **intent**, not actual mounted bytes or enrollment. |
| `src\server\tenant_provisioning\aca\evidence\providers.rs:240-287` | **D1 is explicitly closed:** non-test `ArmFleet::read_fleet` sets attested lease to `None` and refuses before constructing Complete/positive lease. Configured bound minus local elapsed time may only narrow an independently attested lease, never invent one. |

### 2.4 Directory CAS and runtime routing

| Seam at B | Actual behavior |
|---|---|
| `src\server\control_state.rs:239-287` | Route includes writer/reader endpoints, audience, lineage, E, memory-binding generation and read-routing policy. Validation checks positive dedicated E, not monotonic E relative to the old route. A is the snapshot generation, not E. |
| `src\server\control_state.rs:1442-1483` | `reader_slot` requires this uncancelled **SetReaders** reservation and a dedicated, activated, positive-E, writer-only current route. It cannot consume a failover reservation directly. |
| `src\server\control_state.rs:1493-1513,1526-1570` | Withdraw only the reader endpoint; `readers_route` changes only that endpoint and optionally writes its receipt in the same next snapshot. Writer/lineage/E/binding/audience remain unchanged. This API **cannot publish the successor writer or E+1**. |
| `src\server\control_state.rs:1698-1709,1742-1776` | Store conflict rereads/reapplies via `update_guarded`; unknown write returns `control_state_indeterminate`, not guessed success. Final local guard executes after serialization, before each conditional put; remote commit time remains outside it. |
| `src\server\tenant_provisioning.rs:1531-1569,1782-1826,1833-1859` | Lifecycle wrapper reconciles errors by readback of its exact done predicate. Reader publication binds route/proof digest; withdrawal is idempotent while its reservation still holds. An observed matching endpoint alone is not a completion receipt. |
| `src\server\control_state.rs:1788-1847` | Generic directory replacement preserves restrictions for reserved tenants, but has no general same-lineage epoch monotonicity check after release. Integrator must prevent DD-009 E rollback/authority-off downgrade, not assume a higher A proves a higher E. |
| `src\server\gateway.rs:466-483,566-578` | Only opted-in reads target readers, with one writer fallback; writes target writer. Response E may be **at least** expected, not necessarily equal. Preserve this rolling-directory behavior. |
| `src\server\gateway_mode.rs:487-509,725-795,825-837` | Before streaming, compare stamp against max(dispatched E, freshest usable same-lineage directory E). Reader lineage/binding or epoch failure triggers the single permitted read fallback, whose writer stamp is checked too. This is not a per-request authority read or a test of selected-head SHA. |

## 3. Findings and consequences [STATIC]

1. **Strict enrollment is missing at the initial boundary.** Missing authority can select legacy Published data; a valid optional read is not proof that this deployment is legacy. The DD-009 profile needs an expectation supplied before this read, not inference from whether a blob exists.
2. **Base freshness is avoided by polling but not enrollment.** Restarting the process during Recovering can create a new anchor at base. The old-E stamp helps a gateway already at E+1 refuse it, but does not satisfy decision 2e, and an older directory can still expect E. Relabelling the same bytes with E+1 would make this worse.
3. **Scope verification is weaker than current-claim enrollment by design.** Strengthening `HaIdentity::check_scope` globally would break legitimate recovery-base use. Strict readers should compose a stronger head check instead.
4. **Existing lifecycle support is useful but cannot simply be called as the transfer suffix.** It operates on a separately reserved SetReaders slot, holds E constant, and seals/releases. S5 G10/T13 require a parent-held handoff without premature release.
5. **Current independent replica evidence identifies set/E, not the complete admitted head/claim receipt.** Keep the independent verifier and extend its binding; do not turn a self-reported `/ready` or materialization intent into proof.
6. **D1 blocks live positive fleet completion regardless of local reader correctness.** S4 can implement/test strict local enrollment and a handoff contract while production fleet proof, route reattachment and any required lifecycle completion remain unavailable.
7. **Authority, directory and observed fleet are separate resources.** Current rechecks/conditional writes cannot prove zero-window global consistency across a transfer racing a route put. No report-only design should silently upgrade that guarantee.

## 4. Concrete strict design [PROPOSED; UNVERIFIED]

### 4.1 Identity and receipt contract

Use the existing `ReaderApplyConfig::load/enroll` entry points. Add a default-absent, explicitly versioned strict expected-enrollment object, required by the **accepted new DD-009 profile**. An absent field remains legacy behavior only for legacy profiles; managed DD-009 profile resolution/generation must refuse omission, malformed objects or downgrade. No new CLI flag, dependency, service, authority format or encrypted apply is required.

Agree the following conceptual types with S2/S3/S5 before implementation; names are illustrative:

| Handoff | Required identity/content and authority |
|---|---|
| S3 `ConfirmedHead` | Existing accepted S3 concept: installation/tenant-to-archive binding, authority locator/scope/lineage, E, claim writer ID and claim revision, S2 startup attempt nonce, exact successful publication `Observed` including publication revision/ETag, full `HeadRef` and coherent `CutToken`. Successful exact-unknown readback is acceptable; a Published record, counter or status JSON is not. |
| S3 admission completion | Opaque completion bound to that same live attempt/claim and confirmed baseline, with the local admission-gate generation. S4 consumes this to permit route publication; it must not construct it from `phase=Serving`, guard WriteEnabled, health, or the receipt alone. |
| S4 `EnrollmentTarget` | Trusted projection of the head/claim identity needed by readers: version, archive-target binding/digest, expected installation/scope/lineage/E/writer ID, startup-attempt/receipt digest linkage, baseline set/manifest SHA, selected full `HeadRef`, and target memory-binding generation. Retain the source observation's revision/ETag for audit and final observation comparison, **not as a forever-constant authority revision**. |
| S4 local enrollment result | Actual replica identity/incarnation, config/delivery digest, target/receipt digest, selected verified head and applied sequence, plus coherent local freshness observation. This is a local result, **not a Complete fleet receipt**. |
| S4 parent handoff receipt | Operation/request + full actuator fence, transfer/admission/EnrollmentTarget digests, exact successor route receipt/digest, reader app/config/delivery/active revision and independently verified replica set/head identities. Only authenticated valid independent evidence can complete a required fleet handoff. No process-local monotonic instant is a reusable persisted freshness lease. |

The archive manifest currently has no startup nonce. Do **not** pretend it independently attests one. The trusted S3/S5 receipt connects nonce -> claim -> exact head; the reader independently checks the on-archive E/writer ID/scope/lineage/hash and configured archive binding. The projected file is trusted through the existing approved materialization/provenance boundary, which remains gated; a freely caller-authored JSON object is not new proof. Tenant-to-scope/locator mapping comes from the store-bound archive target, not a guessed equality between tenant and scope strings.

Do not compare claim revision with a later publication revision: they represent different mutations. E is also distinct from A, actuator fence, delivery generation, memory-binding generation, pin identity and reader process incarnation.

**Head movement policy:** the receipt anchors a baseline, not a permanent ban on archive progress. A new read under the same E/writer/baseline may follow a later selected head after full immutable index/chain verification and non-regression; verify the target receipt's anchor is in that validated baseline history. Same sequence alone is insufficient. A changed set/manifest, even in the same E, requires an explicitly reissued EnrollmentTarget from the trusted live-claim producer and a fresh enrollment. S3/integrator should expose a current selected-head receipt for such periodic baseline rollover; do not adopt any listed Published set or recycle the first receipt onto a new set. If an advanced target cannot be proven to extend the receipt's anchor, refuse/reissue instead of assuming ancestry.

This intentionally favors bounded fail-closed restart/replacement over hot reseed or retaining obsolete baselines indefinitely.

### 4.2 Strict enrollment algorithm

1. Validate strict config and trusted expected identity **before** releasing any old pins, deleting slots or downloading data. Sample the local monotonic anchor before authoritative reads, as today.
2. Require authority to exist. Validate exactly one coherent `Observed`: expected installation/scope/lineage/E/writer, `phase=Serving`, actual `head=Some`, and head E equal to expected E. Recovering, missing authority, no head, another claimant, or E+2 requires refusal/reissue. Never consult `base` as a substitute.
3. Resolve the exact head's Published record, HA manifest, full hashes/index and baseline identity. Reuse `resolve_ha_baseline` semantics, preferably extracting a read-only helper accepting the already validated `Observed`; avoid an unpaired second authority read. Require the stronger manifest-to-current-authority writer/E check. Preserve scope-only recovery helpers for other callers.
4. Only then manage this replica's pins and private A/B slots. Preserve isolated-pin owner checks, capacity/space ceilings, all payload/bundle hashes and unencrypted read-only database requirements. Neither writer paths nor another replica's local slots are eligible sources.
5. Fetch/apply only the selected head. Check the actual served copy's lineage, sequence and verified selected-chain position, sync both slots and complete existing verification before publishing any success.
6. Reread/revalidate current authority before exposing readiness. If authority/claim/E/baseline changed during pin/download/copy, discard this enrollment result, release its own pin as appropriate and return explicit reseed/refusal; never stamp the new E onto old bytes. Same-baseline selected-head advancement may be refollowed/revalidated within a bounded attempt or simply refused for retry. A barrier-only ETag change need not discard good bytes: validate the new coherent record, then pin the new observation for the final check. No infinite retry or fresh-ETag publication occurs here.
7. Publish the coherent freshness observation only after the actual served generation satisfies the strict contract. Retain the original monotonic anchor so slow reads/copies/final validation consume the bound. If it is already stale, enrollment must not report data readiness or fleet eligibility. Unknown/backward clock gives no fresh result.

There remains an unavoidable check-to-expose interval: a transfer can happen after the last authority read. This algorithm tightens validation; it does not create an atomic authority-and-local-readiness transaction.

### 4.3 Existing follower during transfer and replacement

An already enrolled reader may retain its **last verified old-E** generation subject to the existing bounded-staleness rules; it must not promote that stamp, reset its clock on base, or resume from base on restart. When Recovering is observed, keep the old observation/anchor or latch a stricter failure; a strict step should report waiting/retry rather than implying a new freshness confirmation. Never call `publish` with base. An initially unconfirmed reader has no observation to hold and remains unavailable.

When E+1's fresh set appears, existing changed-baseline logic fails closed and requires restart/replacement. Re-enrollment uses only the E+1 EnrollmentTarget and a new process-local confirmation, never copied predecessor progress. A fresh reader replacement/incarnation is required to bind new local evidence; do not identify a live replica solely by a reusable name or secret generation.

The old reader may still answer an in-flight call with old E, but the updated gateway directory excludes it. Preserve pre-request response observation sampling; never attach a new E to a request served from the old copy.

### 4.4 Ordering: writer admission, route CAS, and reader fleet

Maintain the frozen order, without making S3 admission depend on fleet freshness:

```text
S2 current claim
  -> S3 exact new-E baseline/head receipt
  -> S3 data-admission completion
  -> integrator CAS/reconcile successor route:
       E := authority E, writer := approved successor,
       reader := None, read_routing := WriterOnly
  -> S4 strict reader replacement under the retained parent reservation
  -> independent S4 handoff receipt, if the accepted plan requires readers
  -> S6 abandoned-attempt classification/quarantine receipt
  -> S5 terminal settlement and reservation release
```

The route CAS must start from the current snapshot, match parent operation/request/full fence, exact predecessor/allowed intermediate route and lineage/binding/audience/approved endpoint, and consume the S3 admission identity. Revalidate claim/head/admission and required restrictions in **every CAS attempt after serialization**, including conflict retries. E is monotonic for managed same-lineage routes, including after lifecycle release; reject lower-E and authority-off/epochless downgrade. Preserve current suspension/revocation/expiry restrictions and unrelated-tenant changes. A different legitimate successor is a supersession/classification case, not permission to overwrite it.

Do not call ordinary `set_readers` recursively: it would acquire a competing slot and release on its own. Extract/reuse its apply/observe/check stages behind a **parent-held handoff context**. That context has the frozen parent intent/fence/reservation/target, supports idempotent progress and returning a typed result, and has **no seal/release capability**. Existing standalone SetReaders behavior stays unchanged.

After the writer-only route CAS, keep the endpoint absent while updating/restarting the reader app. Acquire independent observation only after exact desired revision/config readback. Extend the serving evidence to bind full selected-head/baseline identity and admitted claim receipt, not just set/E. Verify all actually inventoried replicas, active revision, config/delivery, memory binding, E and freshness against the same target. Reject old revision replicas, duplicates, incomplete inventory and old-fence evidence.

If a reader endpoint is reattached, do so by guarded CAS with its exact handoff proof and keep `WriterOnly`. **S4 does not enable `ReadRouting::Readers` merely because strict local enrollment succeeds.** With D1 still refusing, production cannot manufacture Complete fleet evidence or claim successful required reader handoff. No missing reader proof may be replaced with "writer fallback works." A plan accepted with no reader requirement can have an explicit not-required disposition; it must not silently change a reader-required operation after T.

S5 retains the parent reservation while S4 proof or S6 classification is missing. This is I2 G10/T13, not an instruction to keep writer data admission closed forever after it has legitimately completed.

### 4.5 Unknown outcomes and races

| Outcome/interleaving | Required disposition |
|---|---|
| S3 first-head publication unknown | Consume only S3's exact intended-record readback success. Unreadable/ambiguous receipt leaves admission/routing closed; do not mint S4 proof from a similar current head. S3 owns recapture/republication rules. |
| Authority missing, unavailable or changed during initial strict enrollment | No legacy fallback, no fresh observation, no successful local receipt. Retry initial enrollment only through strict validation. Existing follower may retry transient outage while its earlier anchor ages. |
| Target replaced by E+2 during E+1 fetch/proof | Refuse E+1 completion; do not automatically retarget config, relabel bytes or perform another T. Parent coordinator classifies/replans under current ownership. |
| Pin create/delete or slot cleanup uncertain | Keep/log explicit cleanup debt; never claim it was released or unpin another live replica. Reconcile scoped existing pin operations; forced recovery still requires exact stopped-replica and authenticated pin-store proof. |
| Materialization create acknowledgment lost | Reuse exact-byte readback contract in `reader_inputs.rs:622-642`. Absent/unreadable result is indeterminate and keeps ownership. Matching intent proves neither actual projected content nor follower enrollment. |
| Reader app update/stop unknown | Recover the retained journal action/operation handle and exact resource readback. Leave reader endpoint absent and reservation held; do not blind redispatch or declare a replacement healthy from desired count. |
| Route put unknown-after-apply | Read back exact operation/request/route/proof receipt. A match can settle historical publication without repeating startup/T or requiring a now-expired lease to recreate the old event. New readiness/reattachment still needs current evidence. |
| Route put unknown and readback absent/unreadable/conflicting | Remain indeterminate/held, not failed-and-released. On later reconciliation, use current restrictions/ownership and exact expected target; never overwrite a later successor or retry an ambiguous tenant write. |
| Actuator fence changes while waiting | Old owner cannot record new handoff/classification or release. A historical immutable receipt can be recognized by the current owner, but not relabelled as fresh evidence under its new fence. Returning same attempt name at a later fence does not revive old proof. |
| Fleet source has no attested lease / partial inventory | Keep existing D1 refusal. Configured bounds, local clock, health, matching head receipt, or a successful ARM response cannot create Complete/positive source freshness. |

No final local recheck is a resource-side fence. Authority-vs-directory publication and platform-vs-serving inventory cannot be atomically coupled using these APIs; retain this limitation in acceptance and future S7/S8 qualification.

## 5. Failing-first specification [PROPOSED; NOT EXECUTED]

Write focused cases in existing test modules. Use `cloud_backup::fake`, `cloud_recovery::tests::setup_ha/checkpoint_ha`, manual progress clocks, store hooks/faults and existing reader-worker worlds. Mutations below are specifications only; **no source mutation was performed here**. Rows marked integrator/S5 belong to those owners, not S4's exclusive edits.

| Test name | Setup/interleaving | Required assertion | Mutation killed |
|---|---|---|---|
| `strict_enroll_missing_authority_never_uses_published_legacy` | Strict expected target; no authority, attractive valid legacy Published set and preexisting own slots/pin. | Refuses missing HA authority before new pin/download/slot cleanup; no observation; legacy config separately still enrolls as before. | Treat missing authority as `head=None` and enter listing fallback; infer strictness from blob existence. |
| `strict_enroll_base_is_never_an_initial_confirmation` | Transfer E -> E+1; base at E, no new head. Retry new strict process at several clock times, including after claim while authority remains Recovering. | Every enrollment refuses; no local ready/epoch/age receipt and no reseed freshness reset. Already enrolled old-E reader does not refresh its anchor. | `head.or(base)` in strict enrollment; unconditionally `Progress::publish` after copying base. |
| `strict_enroll_rejects_receipt_identity_substitution` | Valid E+1 selected head; vary expected locator/installation/scope/lineage/E/writer ID/receipt mapping/memory binding one field at a time; include journal fence/secret generation substituted for E. | Explicit mismatch; no fresh result. Include valid control case. | Scope-only identity check, E-only matching, trusting a forged target digest or conflating generations. |
| `strict_enroll_ignores_newest_published_orphan` | E+1 receipt points to selected baseline; later valid Published orphan has higher listing time, tempting data, possibly E's manifest. | Returned data and receipt are from selected E+1 head only. | Select newest Published; accept matching sequence/Published status without selected SHA/claim. |
| `strict_enroll_refuses_previous_epoch_and_corrupt_head_material` | Valid expected E+1 but swap old-E HA envelope, wrong selected manifest/index/database hash, or legacy envelope; keep superficial set/sequence plausible. | No fresh receipt; own resources cleaned/scoped; encrypted manifest remains refused. | Remove writer/E/head-hash/index checks; permit legacy/HA parser fallback in strict mode. |
| `strict_enroll_transfer_during_fetch_never_stamps_successor` | Pause after initial authority read or after fetch/copy; advance to E+2, remove authority, or swap claimant; resume. | No E+1 enrollment success and no E+2 stamp on E+1 bytes; no writer mutation or automatic transfer. | Omit final authority check; copy record E instead of verified served-head E. |
| `strict_enroll_allows_verified_same_baseline_progress_not_reset` | Target first head; selected head advances checkpoints in same set/E/writer; inject slow fetch/final reads with manual clock. | May follow verified descendant with exact data/sequence; original anchor includes all latency and can already be stale. Baseline rollover requires reissued target/reseed. | Require immutable authority ETag forever; accept any later set; reset anchor after copy/final read. |
| `strict_follow_recovering_keeps_old_anchor_then_requires_new_head_reseed` | Enroll at E, transfer, repeatedly poll base, then publish new E+1 set at same restored sequence. | Base polls never refresh or stamp E+1; new set causes fail/reseed and old pin release attempt; restart without E+1 target cannot escape failure. | Refresh on `Current`, compare only sequence, hot-relable base, or persist/reload a fresh progress timestamp. |
| `strict_replacement_serves_new_head_data_not_predecessor_slots` | Two epochs have same lineage/sequence but distinct valid baseline content; replace process with new target and private slots. Keep old response in flight. | New reader serves verified E+1 content; response started on old observation retains old E; no writer root is opened. | Reuse old local slots/progress by sequence; stamp response from post-request latest observation. |
| `dd009_successor_route_waits_for_admission` **integrator** | Head receipt exists; pause S3 admission completion. Try successor route, then complete admission. | No route before opaque admission completion. Route E+1 is writer-only with reader absent; do not wait for D1 to open writer admission. | Treat Serving/head/health as admission; publish readers immediately; invert frozen steps 9/10. |
| `dd009_route_cas_preserves_restrictions_and_monotonic_epoch` **integrator** | Race unrelated tenant edit, restriction, lost CAS; afterward attempt E rollback/authority-off downgrade at higher A after release. | Retry applies to latest state, preserves restrictions and unrelated edits, rechecks identities on every put, rejects rollback/downgrade. | Replace stale whole snapshot; one pre-loop check; derive E from A; guard monotonicity only while reserved. |
| `dd009_route_unknown_reconciles_exact_historical_receipt` **integrator** | Unknown-after-applied and unknown-before-applied/readback-failed variants; matching endpoint with wrong request/fence/proof; later successor appears. | Exact historical receipt settles only its event; ambiguity stays held; no repeat T/startup/tenant write and no overwrite of later owner. | Match endpoint/E alone; automatically retry ambiguous operation or release on unknown. |
| `dd009_transfer_reader_stage_never_releases_parent` **S4 + S5 contract** | Parent holds failover reservation and writer-only E+1 route; delay S4 result and S6 classification independently, supersede full actuator fence, replay old receipt. | No child reservation/seal/release; parent held until all required receipts; stale fence cannot record; no old-root reuse/deletion. | Reuse standalone `set_readers` seal/release, release after writer route, attempt-name-only fence. This is I2 T13. |
| `strict_fleet_proof_rejects_old_claim_head_or_incarnation` | Fake independent evidence after replacement; vary baseline SHA/chain/claim receipt/revision/config/delivery/replica incarnation; include stale old-E replica with same name and partial fleet. | No endpoint/handoff receipt; complete correct control fixture alone can pass offline. | Compare set/E only; infer actual projected files/replicas from desired materialization/count. |
| `strict_handoff_unknown_materialization_or_update_stays_unpublished` | Existing materialization unknown-before/after/readback-failed faults; unknown reader update/handle with exact readback mismatch. | No fresh proof/reader endpoint/release; reconcile exact existing records/handles, no blind update resend. | Treat intent as delivery proof; generate another action on unknown; release on error. |
| `dd009_head_correctness_never_manufactures_fleet_freshness` | Valid target/local enrollment and successful mock ARM inventory, but no source lease or Complete attestation; also age genuine test lease through CAS retries. | Production-shaped path refuses D1; test-only lease cannot be substituted by configured bound minus elapsed time. Expired proof never republishes. | Set Complete from HTTP success or desired count; synthesize positive lease from local configured bounds. |
| `strict_profile_omission_is_not_a_legacy_downgrade` | Accepted DD-009 profile omits strict object or tampers it after approval; ordinary old profile remains untouched. | New managed profile refuses before adapter/claim; legacy config behavior and explicit encrypted-reader refusal are preserved. | Make strict field optional for all managed inputs; update follower parser but not retained profile validation/digest binding. |

Preserve existing regression cases for frozen-base polling, isolated pins, capacity, clock aging, source failure, same-name later-fence evidence, materialization unknowns and endpoint withdrawal. The base-enrollment test should remain a **legacy behavior** case if compatibility is retained, while a separate strict test fails first; changing its name or expected number alone is not sufficient coverage.

Tests that introduce new typed APIs initially fail to compile; obtain a meaningful red stage through the existing enrollment behavior where possible (especially missing authority and frozen base), then test the new contract's behavior. Future mutation runs must show assertion failures, not just compile failures.

## 6. Exclusive write scope and integrator handoffs [PROPOSED]

### 6.1 S4-owned edits only

This is a proposal for a future implementation, not permission to edit these files in this report task.

| S4-exclusive path | Narrow responsibility |
|---|---|
| `src\server\reader_apply.rs` | Strict local identity/result/progress plumbing and focused enrollment/reseed tests; preserve coherent freshness and generation swap semantics. |
| `src\server\reader_apply\follower.rs` | Optional legacy-compatible strict config, head-only strict enrollment, final revalidation, current-claim following and restart/reseed handling. |
| `src\server\cloud_backup.rs` | Read-only strict selected-head/manifest resolution helper accepting a coherent observation, if necessary. Do **not** alter publication/CAS behavior or restore/base semantics. Coordinate helper signature with S3; S3 only consumes it. |
| `src\server\tenant_provisioning\reader_inputs.rs` | Strict object parsing/generation, accepted-input and approved-digest/materialization binding; distinguish intent from delivered runtime evidence. |
| `src\server\tenant_provisioning\worker\readers.rs` | Parent-held reader handoff entry/stage with no terminal/release authority, consuming agreed S3/S5 target context; preserve ordinary SetReaders path. |
| `src\server\tenant_provisioning\aca.rs` | Reuse/extract reader apply/observe/eligibility logic into non-releasing stage; preserve standalone reserve/seal/release and all capability refusals. |
| `src\server\tenant_provisioning\aca\evidence.rs` and `...\evidence\tests.rs` | Extend target/head/claim/incarnation binding and independent verifier checks with test-only fixtures. No production attestation shortcut. |
| `tests\server_reader_apply_cli.rs` | Focused strict-config/startup refusal and existing CLI/encryption compatibility cases through existing public entry point. |

Do not claim ownership of `aca\evidence\providers.rs`: D1 behavior stays unchanged; use its existing refusal tests as regressions. Gateway and reader-staleness modules can remain unchanged unless an actual interface need emerges; existing tests exercise their contracts. No blanket `src\server\**` ownership, new dependency or new production-provider module is proposed.

**Explicit exclusions:** S2 owns `writer_authority.rs`, `src\bin\vlite-server.rs` and every private-image file; S3 owns `writer_fence.rs`, `backup_policy.rs`, `ops.rs` and the `src\lib.rs` commit hook; S5 owns every `failover*.rs`, `auto_failover.rs` and `tenant_provisioning\guard.rs`. S4 calls their agreed interfaces and does not edit them. No deploy/private-image/configuration-script edits are included. Shared design documentation and full-system fixtures require integrator allocation, not concurrent ownership.

### 6.2 Integrator-owned files: separate handoffs, not S4 edits

| Integrator path | Required handoff |
|---|---|
| `src\server.rs` | Register/export only the agreed types if current module visibility requires it; ensure local strict reader admission/status binds the actual served generation. Wire receipt access without treating status JSON or raw ready as independent proof. Preserve response-sampling and diagnostic behavior. |
| `src\server\control_state.rs` | Exact successor writer/E route transition and receipt; parent-held reader endpoint transition; managed same-lineage E monotonicity/downgrade prevention, restrictions and idempotent CAS/readback. Existing SetReaders-only `reader_slot` must not be loosened globally. |
| `src\server\tenant_provisioning.rs` | Parent-held handoff context/receipt persistence and guarded CAS wrappers, S5 completion/release contract, exact unknown reconciliation and full-fence checks. Do not store a monotonic timestamp as a durable source lease. |
| `src\server\tenant_provisioning\admin.rs` (and `src\server\admin.rs` only if runtime exposure requires it) | Profile opt-in/strict-omission refusal, redacted receipt/status/errors and admission-receipt plumbing. Distinguish blocked/pending/indeterminate from success. No production proof constructor or automation enablement. |

Other interface owners: S2 supplies immutable attempt/claim scope; S3 supplies `ConfirmedHead`, admission completion and explicit selected-head rollover contract; S5 invokes stages while retaining reservation and full actuator fence; S6 returns quarantine/classification without deletion. The integrator merges shared-file changes serially and owns route/runtime integration tests, rather than asking multiple slices to edit the same call sites.

## 7. Effort and design trade-offs [UNVERIFIED]

**Estimate: 5-8 engineer-days for S4-exclusive offline implementation and its failing-first/regression work, plus 2-3 engineer-days of integrator/S3/S5 shared work if not already budgeted there.** This is not measured throughput or a delivery commitment. The design study's 3-5 day S4 estimate is optimistic unless current receipt APIs, parent-held stage and route-CAS integrations are already supplied.

| Work | UNVERIFIED effort |
|---|---|
| Freeze receipt/observation/rollover/parent-context interfaces and strict-config compatibility | 0.5-1 day |
| Strict enrollment/head-only verification/final-race handling and focused follower tests | 1.5-2 days |
| Reader profile/evidence/materialization binding and non-releasing handoff stage | 1.5-2.5 days |
| Fault/interleaving tests, mutation evidence, existing regressions and integration adjustments | 1.5-2.5 days |

Assumes existing Rust/Blob/fake-store helpers and familiarity with this code. Excludes resolving D1/D2, new independent evidence providers, Azure/S8 qualification, encrypted apply, production approval, source-authority/ARM fencing, existing-tenant migration and a zero-window global consistency mechanism.

Trade-offs:

- Explicit strict opt-in preserves legacy behavior, but the managed profile must enforce it; otherwise omission becomes a downgrade.
- Restart/replacement is simpler than hot reseed and avoids old-slot/history ambiguity, at the cost of data transfer and reader downtime on epoch/baseline rollover.
- Exact immutable head receipts make orphan/base rejection auditable. They require a clearly owned reissue path when legitimate same-claim baseline rollover occurs; never solve that with opportunistic listing selection.
- Writer-only route first follows frozen steps 9-10 and avoids D1 deadlocking S3 admission. It does not mean reader delivery passed; required parent completion remains blocked when proof is absent.
- Extra authoritative reads reduce mixed-observation mistakes and detect transfer races but add latency and cannot atomically fence the following local/remote action.

## 8. Executed checks, static work, and missing validation

### Executed here

- **[EXECUTED]** Base/clean-worktree inspection and input-object availability checks; `git show` of all supplied reports; direct source/PRD inspection and symbol searches as cited above. One exploratory search used a nonexistent `gateway_proxy.rs`; it made no changes, and routing was subsequently traced in the actual `gateway_mode.rs`.
- **[EXECUTED]** Toolchain discovery returned Cargo `1.99.1` and rustc `1.99.1`.
- **[EXECUTED]** Attempted `cargo test --offline --locked --features server --lib server::reader_apply::tests::ha_reader --quiet` with task-specific external `CARGO_HOME`, `CARGO_TARGET_DIR`, `TEMP` and `TMP`. Initial dependency resolution failed because the isolated cache lacked `base64`; no test ran in that attempt.
- **[EXECUTED]** As required for missing dependencies, `cargo fetch --locked` completed successfully before retrying, with the same isolated directories. The targeted HA reader command then built and passed: **8 passed, 0 failed, 0 ignored**, 2,972 filtered out.
- **[EXECUTED]** `cargo test --offline --locked --features server --lib reader --quiet`: **244 passed, 0 failed, 0 ignored**, 2,736 filtered out. This exercises current reader-related unit/fixture behavior, including the legacy base-enrollment behavior; it does not demonstrate the proposed strict mode.
- **[EXECUTED]** `cargo test --offline --locked --features server --lib server::tenant_provisioning::aca::evidence --quiet`: **36 passed, 0 failed, 0 ignored**, 2,944 filtered out. These are independent-evidence contract/mock-provider tests, not real fleet attestation. The three filters overlap; their counts must not be added as distinct coverage.
- **[EXECUTED]** `git diff --check` returned success. The report's UTF-8/size/allowed-path checks and external temporary-directory cleanup were performed at delivery; these are artifact/isolation checks, not Rust behavior qualification.

### Static inspection and proposed checks, not behavioral evidence

**[STATIC]** All code-map and finding claims above are inspections of B, not live reproductions. Existing in-memory fake-store tests are offline fixtures even when successfully executed; they cannot qualify ACA storage, source leases, independent fleet completeness, effective permissions, source clock continuity, or remote fencing.

**[PROPOSED / NOT EXECUTED]** Section 5 tests do not exist as implemented changes in this report. Their red/green/mutation stages, new receipt API integration, two-process transfer, strict reader replacement and successor-route CAS validation have not passed. No Azurite emulator or Azure was used. Full workspace/all-target/all-feature tests, clippy and fmt were not run for this report-only change; they remain implementation milestone checks. Live qualification could not be run under this worker's no-Azure constraint, and no existing Azurite service was assumed or contacted. These omissions prohibit a full validation/qualification claim despite passing current offline subsets.

### Completion boundary

Report delivery alone is not validation success. Strict readers, route/admission handoff and retained parent lifecycle completion remain **unimplemented/unverified** at B; D1 and every production refusal remain closed. The future implementation must demonstrate the specified failing-first interleavings and integration checks before claiming S4 complete.
