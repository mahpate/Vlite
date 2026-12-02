# DD-009 CR-S4-1 design: trusted managed reader dispatch and authenticated strict enrollment

**Provenance:** coordinator-commissioned design report (local agent 61143efb), read-only at base 354a7bb4; the pool attempt 4b853ddd failed on worker disk space. Source: `Q:\Temp\ha-review\cr-s4-1-design.md` (279 lines; SHA-256 `50aee84e36fc0a012c4395605257e5a51342724b2067c7d5f8311f9ffb2abd2d`). Apart from this provenance paragraph and the one-sentence coordinator cross-references in the section 5 K2 row and the section 6 Q4 row, the report is copied verbatim. Coordinator decision 26 in [the design PRD](design-tenant-provisioning.prd.md) adopts its recommendations and settles section 6's questions. The report's observations and command results remain historical evidence at its stated base, not current implementation or qualification.

**STATIC. Status: design only; nothing in the repository changed.**
- Baseline: `354a7bb4ffc205b1315ea2fb1e6a3b8c337a5fe2`, in the read-only checkout `Q:\Temp\ha-verify-b9`.
- Scope: CR-S4-1 (`dd009-s4-strict-reader.md:228,379-380`), built together with S6 slice D / H-S4.
  - Coordinator decision 24, as stated in the brief, puts them together. The PRD at this commit records only decisions 3-21 (`design-tenant-provisioning.prd.md:2702-2800`).
- S2c and S3 (d) are not at this commit. This report designs against their documented contracts and lists the items they must add (§3.2).

**Reading convention.**
- Each heading's label applies to every paragraph, bullet and table row beneath it.
- STATIC: read from this checkout or the cited documents. Under STATIC headings, `proposed` marks a design, not an existing API.
- EXECUTED: commands this worker actually ran; §0 only.
- No cargo build, check or test was run (Q: is low on space). The test results quoted in §1 come from the coordinator's existing log.

## EXECUTED - 0. Commands run (all read-only)

- `git log -1` returns `354a7bb4… Merge HA docs a20c0b0b (decision 20 record) into integration`. `git status --short` is empty.
- `git grep` for callers of `reader_inputs::resolve(` finds two non-test sites: `worker/readers.rs:269` and `aca/evidence.rs:85`.
  - The other hits, `readers.rs:805,1298,2814`, are inside `mod tests`, which starts at `:461`.
  - `resolve_dd009(` and `generate_dd009(` are called only from `reader_inputs.rs` tests (the test module starts at `:1847`).
- `git grep AuthorityProfiles` outside `failover.rs` finds only `auto_failover.rs:32,867` plus tests.
  - `git grep "create_profiled("` finds no production caller except `create` (`authority.rs:291`).
- `git grep` for nonce widths:
  - `strict.rs:116` requires `hex(&self.startup_attempt_nonce, 64)`;
  - `writer_attempt.rs:20` defines `AttemptNonce([u8; 16])`;
  - `witness.rs:126` requires `hex(&self.nonce, 32)`.
- ripgrep searches:
  - `writer_profiles|mark_writer_profile` has no hits in `src`, so the CR-S5-L5 twin is absent.
  - `writer_profile|WriterProfile` has no hits under `src/server/reader_apply*`.
  - `writer_authority/image.rs` has no `pub use`, so `mod witness` (`image.rs:43`) is private to `image`.

## STATIC - 1. Baseline findings

| # | Finding | Evidence |
|---|---|---|
| F1 | The refusal is total and pinned by tests. `generate_dd009` calls `require_enrollment`, then returns `Err(enrollment_unproven())`. `files(dd009)` binds the target's digest and prefix and runs `validate_bytes`. It then returns `reader_enrollment_unproven` before the trust, key and control-target checks. The coordinator's log at this head (read here, not run here) shows `3124 passed; 0 failed; 10 ignored` (`Q:\Temp\ha-review\b9b-lib.log:3149`), including both forged-linkage tests (`:2494,2504`). | `reader_inputs.rs:965-973,991-997,1399-1414,2319-2364` |
| F2 | There is no trusted dispatch. `run` uses ordinary `resolve` (`resolve_profile(.., false)`) after `startable` and `for_reader`, and before preflight, the adapter and the claim. `resolve_dd009`'s own doc requires a persisted opt-in, dispatched before the adapter and claim, and says `Archive` holds no discriminator. Today only the profile's shape separates the two paths. | `worker/readers.rs:158-209,256-278,287,319,380-387`; `reader_inputs.rs:196-203,459-474,1358-1364`; `aca/evidence.rs:74-95` (an offline collector, `:1-16`) |
| F3 | The linkage is a trusted projection that nothing reads. `serving` and `resolve` check the ids, E, the writer, Serving, the baseline and head, the manifest claim and the Published record. `claim_revision`, `startup_attempt_nonce`, `receipt_sha256`, `source_*` and `memory_binding_generation` get syntax checks only. The fixture enrolls with nonce `"b"*64` and `receipt_sha256` `"c"*64`. | `strict.rs:29-57,99-140,142-213`; `reader_apply.rs:371-405` |
| F4 | v1 can never carry an authentic S2 nonce: it needs 64 hex characters, and S2 nonces are 16 bytes (32 hex). | §0; `writer_attempt.rs:19-28` |
| F5 | Nothing remote exists to verify against. `receipt.json` lives in the attempt directory on the writer's EmptyDir and is presented only offline and through logs. S3's `SnapshotReceipt` is in memory. The HA manifest names the writer, E, scope and lineage, but no nonce or claim revision. The first head CAS overwrites the claim revision. | `dd009-s2-interface.md:49,89-91,112`; PRD `:2753,2770`; `witness.rs:88-97`; `archive_admission.rs:172-180,344-383`; `cloud_backup.rs:647-664,666-716`; `authority.rs:345,401` |
| F6 | Classifier facts. `writer_profile` is written only at creation, cloned by claim, head, barrier and transfer, and absent means legacy (`null` is refused). `AuthorityProfiles` maps one read to Legacy, Managed, Missing, Invalid or Unreadable; only the failover shortcuts use it. The worker reads the control state and the operations store, never a tenant authority store. That is why CR-S5-L5 designs a permanent control-state twin, set in the managed create's reservation CAS; the twin is absent here. | `authority.rs:52-92,296-327,329-364,380-421,425-443,445-475`; `failover.rs:145,255-279`; `readers.rs:171`; `dd009-s5-prefix.md:1137,1139-1145` |
| F7 | Reader runtime. An absent `enrollment_target` means legacy, and the config comment says "trusted materialization must prevent omission/downgrade". Enrollment reads the authority once, then: strict resolve; for legacy only, a listing; pin release and pin; then slot removal. Legacy may enroll from `base` or from the listing. | `follower.rs:42-45,313-345,365-387,405-410` |
| F8 | v1 strict enrollment is scoped to one baseline set (`head.set_id == baseline_set_id`), and every new snapshot set forces a reseed. Since the HA runtime publishes new baselines during an epoch, a v1 config dies at the next snapshot. | `strict.rs:163-172`; `follower.rs:713-718`; `backup_policy.rs:5000,5285` |
| F9 | Binding generation. The target field holds the writer's memory-binding digest (0 for an empty set). A reader is eligible only if it stamps the route's value. | `strict.rs:55-56`; `reserved.rs:177-185,205-207`; `server.rs:441-442`; `control_state.rs:288-292`; `gateway_mode.rs:834-846` |
| F10 | Namespaces. Set listing and collection walk `{prefix}sets/`; reader pins live under `{prefix}reader-pins/`; `reader_pins()` skips undecodable pins. | `cloud_backup.rs:1213-1219,1544-1556,1896-1918` |
| F11 | Downstream ports. `TransferReceipt` exists, and `Suffix` returns unit. S6 checks only that the reader digest is non-empty. | `failover_lifecycle.rs:276-315`; `image_quarantine.rs:474-497` |

## STATIC - 2. Dispatch (proposed)

### 2.1 Where the classifier is consulted

1. **`worker/readers.rs` `run`.**
   - `startable` already makes the attempt's single control-state read (`:171`). It also returns `ReaderClass`, computed from that same snapshot, so there is no second read.
   - `run` branches before `:269`.
   - The managed branch finishes classification agreement and proof verification (§3.3) before `scope.check_reader`, preflight (`:287`), the adapter (`:319`) and the claim (`:380-381`).
2. **`aca/evidence.rs:85`.** `Binding::for_reader` uses the same `reader_inputs::dispatch` helper. Otherwise it is a latent downgrade path.
3. **Generation.** `generate_dd009(spec, &VerifiedEnrollment)` replaces `Option<&EnrollmentTarget>`, and only a managed classification can obtain that argument. Legacy `generate` (`reader_inputs.rs:798-963`) is untouched.
4. **Reader-process backstop.**
   - After the authority read at `follower.rs:313`, a record marked `disposable-v1` with no `enrollment_target` refuses `reader_enrollment_required`. This happens before any listing, pin or slot I/O.
   - It catches a target marked only in its authority record and without the twin, for example one made by `authority init --writer-profile disposable-v1` (PRD `:2775`).

### 2.2 Classification and routing

```text
classify(startable's snapshot, tenant) -> ReaderClass   // only the classifier makes one
  twin absent         => Legacy    // L5 writes the twin in the managed create's reservation CAS; it is permanent
  twin disposable-v1  => Managed
  snapshot unreadable or invalid => the existing startable refusal (nothing claimed)

Managed:
  Evidence.coordination is absent => reader_enrollment_unproven
    // The trusted caller opens the tenant's coordination store for for_reader's Archive
    // with its own credential. Production Evidence::none() has none, so it still refuses as today.
  enrollment::verify (§3.3), with its single authority read:
    no marker                               => reader_profile_mismatch (409)
    Missing / Invalid / Unavailable         => the existing authority codes (authority.rs:166-205)
  then resolve_dd009(loaded, writer_apps, archive, approval, &verified)

Legacy:
  reader_inputs::resolve(.., ReaderClass::Legacy), with its body byte-identical
```

**Downgrade prevention.** Once a tenant is managed, there is no legacy fallback:
- (a) Typed tokens:
  - `resolve` requires the Legacy token;
  - `resolve_dd009` and `generate_dd009` require `&VerifiedEnrollment`;
  - no match arm, retry or error path maps Managed to `resolve`.
- (b) Fixed inputs. The twin is permanent, and the marker is create-only and cloned by every transition (`dd009-s5-prefix.md:1143,1213-1216`). So one read per attempt is sound, as it is for `AuthorityProfiles`.
- (c) A missing, unreadable or invalid authority on a managed tenant refuses; there is no fallback.
- (d) The existing shape guards stay (`reader_inputs.rs:1358-1364`).
- (e) The reader backstop above (§2.1 item 4).
- (f) Old binaries refuse marked records (`dd009-s5-prefix.md:1118`).

**Same-commit rule** (mirrors CR-S5-1 acceptance 4, PRD `:2732`).
- The production classifier lands in the same commit that makes DD-009 creation reachable, alongside the L5 twin.
- Outside `cfg(test)` there is no interim adapter that answers "every tenant is Legacy".

### 2.3 Legacy stays byte-for-byte unchanged

- **Worker.** The legacy path keeps the same single control-state read and the same `resolve` body. Materialization still writes its two objects (`reader_inputs.rs:622-631`). There is no new store call, record, field, event or code, and `Evidence::none()` behaves as before (`readers.rs:137-142`).
- **Reader.** The backstop inspects a field of the observation it already read. Legacy records carry no such key (`authority.rs:85-92`), and legacy configs and events are unchanged.
- **Proof.** Differential tests compare outcome, error code and message, and the full store-call log, against a test-only always-Legacy classifier. This is the S5 pattern (`dd009-s5-prefix.md:1233-1238`).

## STATIC - 3. Enrollment proof: producer and verifier (proposed)

### 3.1 What is bound

All sources below are read at verification time, never from a cache.

| Linkage | Authentic source | Verifier check |
|---|---|---|
| E, writer W, installation/scope/lineage, marker, Serving head | the live authority record, one read | the existing `serving` checks, plus `writer_profile = disposable-v1` |
| Claim revision, nonce, source revision and ETag, frozen base, writer target | S2c `claim.json`: the exact `receipt.json` bytes | SHA-256 and ETag; `claim_epoch = attempt.epoch = E`; `writer_id = W`; ids equal the record's; `attempt.base` equals `record.base` (kept until T: `authority.rs:397-401,457`); the attempt target's locator (account, containers, prefix) equals the reader archive target's locator |
| First new-E head, binding generation | S3 (d) `first-head.json` | Nonce, W and E equal the claim's. `claim_receipt_sha256` = SHA-256 of the claim bytes. It is a snapshot head (`index_sha256` = None). `head.sequence = attempt.base.sequence`, because no frame precedes the first baseline (`archive_admission.rs:216-252,269-288`; `witness.rs:165`). |
| Current head content | HA manifest reached through the head digest; Published record | the existing `resolve` checks (`strict.rs:178-213`); current head ≥ anchor (§3.3) |
| Lifecycle T (inside the S5 suffix only) | `TransferReceipt::record()`, passed as plain data | E equals T's epoch; `attempt.revision` and `attempt.base` equal T's (`dd009-s5-prefix.md:1080`) |
| Route binding generation | the control-state route from the dispatch snapshot | equals the first-head value |

Names always come from the live authority's E, never from the profile or the config.
- A forged expectation can only make verification refuse; it cannot make it accept.
- Readers already read this container (authority and set records) and write pins there. Writers already create objects in it. So no role changes (decision 20(f), PRD `:2773`).

### 3.2 Interface items S2c and S3 (d) must expose

The namespace is `{prefix}writer-attempts/v1/e-{E:020}/`. It sits outside `sets/` and `reader-pins/`, so collection never sees it (F10).

**CR-S4-1a (S2c).**
- **I-1. Publish the claim receipt.**
  - When: after a confirmed claim, before the barrier `after-claim-before-first-head` (S2 section 9, steps 10-11; `dd009-s2-interface.md:112-113`).
  - What: create-only `claim.json` holding exactly the `receipt.json` bytes (`vlite.writer-image-receipt/1`, `witness.rs:88-97,175-189`), confirmed by exact-bytes readback.
  - On conflict or an unresolved write: write `quarantine.json` and never serve.
  - Section 7 and decision 16b are amended: this is an authority-store object, not a network route.
- **I-2. Expose a server-visible decoder and the names.**
  - `image` re-exports `decode_claim_receipt(&[u8]) -> Result<Receipt, String>` (today `witness` is private, `image.rs:43`).
  - It also exports `coordination_name(prefix, epoch, leaf)`.
- **I-3. Marker refusal lands first.** CR-S5-S2a (`dd009-s5-prefix.md:1135`), under which a disposable writer refuses an unmarked record, lands no later than I-1. A published receipt then always implies a marked record.
- **I-4. Hand two values to S3.** S2c passes the claim receipt's SHA-256 and the writer's `Bindings::binding_generation()` (`reserved.rs:205-207`) to the S3 runtime beside `AttemptIdentity` (`writer_attempt.rs:40-55`). `AttemptIdentity` itself does not change.

**CR-S4-1b (S3 (d)).**
- **I-5. A new receipt type.**
  - Schema `vlite.writer-first-head/1`, `deny_unknown_fields`.
  - Fields: `epoch`, `writer_id`, `attempt_nonce` (32 hex), `claim_receipt_sha256`, `head: HeadRef`, `head_revision` and `head_etag` (taken from `SnapshotReceipt.observed`), and `memory_binding_generation`.
  - No timestamps, so a retry writes identical bytes.
- **I-6. Publish it before the latch opens.**
  - Create-only `first-head.json`, built from the first `SnapshotReceipt` the latch would accept, confirmed by exact-bytes readback.
  - Split `confirm_snapshot` (`writer_fence.rs:278-304`) into check (no state change), publish, and open, with `verify_then` revalidating ownership around the open.
  - Retries reuse the same bytes. If the write is unknown or conflicts, the latch stays closed (Q3).
- **I-7. Expose the invariants under test.** The first cut is at C0, and `head.sequence == attempt.base.sequence`. S3 (d) also exports `first_head_name` and a strict decoder.

### 3.3 Verifier and the v2 target

New module `reader_apply/enrollment.rs`:

```text
verify(store, prefix, archive_target_bytes, expect) -> Result<VerifiedEnrollment, ApiError>
```

1. Read the authority once. Require the marker, Serving at E, writer W and a head.
2. GET `claim.json` (64 KiB bound) as bytes plus ETag. Decode it strictly and apply the §3.1 checks.
3. GET `first-head.json`. Decode it and check the digest chain, the nonce, the sequence and the binding generation.
4. Take the anchor from the first-head head and the current head from the authority.
   - Same set as the anchor: require `check_extension` (`strict.rs:215-235`).
   - A later set of the same claim: require a Published record, a manifest naming W and E, and `sequence ≥ anchor` (Q5). The authority refuses sequence regressions (`authority.rs:387-396`).
5. Apply the `expect` checks: lifecycle T and the route binding generation.
6. Derive the v2 target.
7. Recheck that the authority head has not moved (the pattern of `strict.rs:237-245`).

`VerifiedEnrollment` has private fields, no `Deserialize`, and only these methods: `target()`, `binding()` and `reverify(&port)`. `reverify` requires the same object digests and ETags, and still E, W and the marker. S5 and K3 reuse it as `reresolve`.

**Target v2 (`vlite.reader-enrollment/2`).** Every field derives deterministically from authentic records and stays stable for the whole epoch:
- `startup_attempt_nonce` is 32 hex (F4).
- New fields: `receipt_etag`, `first_head_sha256` and `first_head_etag`.
- `source_revision` and `source_etag` are the claim receipt's `attempt.revision` and `attempt.etag`.
- `baseline_set_id`, `baseline_manifest_sha256` and `selected_head` are the first-head anchor.
- `memory_binding_generation` is the first-head value.
- v1 is refused as unsupported: it can never be authentic.

### 3.4 What is persisted

- **Coordination store.** `claim.json` (S2c) and `first-head.json` (S3 (d)), both immutable. S6 must protect them as evidence; S6 never deletes them.
- **Operations store** (managed path only, K2).
  - Create-only `{ops}/reader-materializations/{tenant}/{app}/g{N}/enrollment.json`, schema `vlite.reader-enrollment-binding/1`.
  - Contents: the operation, E, W, both object references (name, SHA-256 and ETag), the authority revision and ETag at verification, and the target's SHA-256.
  - It is written after the claim with the fence held, beside `Materialization::record` (`reader_inputs.rs:650-668`).
- **Retained profile.** It carries the v2 target as approved bytes.
- **Reader.** Nothing new in any store. The strict `reader_apply_enrolled` event gains E and an 8-character nonce prefix; the legacy event is unchanged.

### 3.5 Refusals

| Input | Controller (K2) | Reader (K1) |
|---|---|---|
| Syntactically valid forged nonce, claim revision, receipt digest or ETag, or binding generation | `reader_enrollment_unproven` | `reader_apply_reseed_required`, with pins and slots preserved |
| Target from E-1 after T | derivation at E differs: `reader_enrollment_unproven` | `serving` refuses (`strict.rs:142-173`) |
| Another tenant's or a losing attempt's receipt | prefix, ids or nonce chain differ: refused | same |
| Receipt missing (S2c or S3 (d) absent, or a crash before publication) | `reader_enrollment_unproven`; no fallback | refused; no fallback |
| Object rewritten (same bytes, new ETag) | `reverify`: `reader_enrollment_stale` | ETag mismatch: refused |
| Unmarked authority while the twin says managed | `reader_profile_mismatch` | v2 requires the marker |
| Authority, head or set moved between verify and claim | `reader_enrollment_stale`, nothing claimed | the existing `recheck` |

### 3.6 Exactly when `reader_enrollment_unproven` is lifted

**Generation.**
- `generate_dd009(spec, &verified)` emits `generate`'s profile plus `verified.target()`.
- It refuses unless the spec's archive locator equals the verified attempt's locator and the emitted archive-target bytes hash to `archive_target_sha256`.

**Resolution.** In one worker attempt, all of these must hold, in this order:
1. The twin says Managed in `startable`'s read.
2. A trusted coordination port is present.
3. `verify` returns Ok.
4. The retained target equals `verified.target()` field for field, and the archive-target bytes' digest matches.
   - Only then does `files()` continue through the trust, key, control-target and delivery checks, instead of returning at `:1414`.
5. `reverify` passes immediately before `Driver::new` (`readers.rs:380`). Otherwise it refuses `reader_enrollment_stale`, and nothing is claimed.
6. After the claim, `enrollment.json` is recorded with the fence held, before any reservation or ARM effect.

**Reader process.**
- It authenticates both objects (name derived from E, SHA-256 and ETag) before `pin_reader` (`follower.rs:386`) and before slot removal (`:405-410`). This happens at enrollment only; follow steps keep their per-step checks (`:671-686,805,832`).
- If the reader's own Service binding generation differs from the target's, readiness fails permanently, through `with_reader_apply` (`reader_apply.rs:266`).

## STATIC - 4. Call order with S6 slice D (H-S4) and the S5 suffix (H-S5)

This follows the accepted S4 order (`dd009-s4-strict-reader.md:24-26`) and S6 plan section 5.1, steps 4-5 (`s6-wiring-plan.md:196-201`).

1. **S5 steps 1-6** produce the `TransferReceipt`: E+1, frozen base, revision R_T (`failover_lifecycle.rs:276-305`).
2. **S2c** uses a single observation equal to T's record (`dd009-s5-prefix.md:1080`), then restores, claims, writes `receipt.json`, and publishes I-1 `claim.json`.
3. **S3 (d)** installs the meter at C0, takes the first cut, runs `publish_ha`, checks the receipt, publishes I-6 `first-head.json`, opens the latch and reports `/ready`. The successor route stays writer-only with the writer's binding generation (G9 keeps it monotonic).
4. **K3 begins.** It closes the roster of old readers (generation M) and puts parent-held pins (reason `lifecycle:<op>`) on the current reference closure: head and base sets, manifests, segments and index.
5. **K1 `verify`** runs with `expect` set to T plus the route binding generation and returns a `VerifiedEnrollment`. K3 then pins the replacement closure: the anchor set and the current head set.
6. **K2 generates and submits.** `generate_dd009(spec_{M+1}, &verified)` produces the profile for generation M+1. That profile goes through approval (Q6), then a `set_readers` operation.
7. **The K2 worker** runs, in order:
   1. classify;
   2. `for_reader`;
   3. `verify`;
   4. `resolve_dd009`;
   5. preflight, scope and observer checks;
   6. the adapter;
   7. `reverify`;
   8. the claim;
   9. record Materialization and `enrollment.json`;
   10. reserve;
   11. `set_readers_observing`.
8. **Generation M+1 readers** run K1's strict enrollment (§3.6).
9. **K3 finishes.**
   - It reads back the successor readers serving (E+1, W, head ≥ anchor, binding generation) and reads back the route.
   - It drains in-flight work on the old readers and only then releases the old parent-held pins.
   - It journals a `ReaderReferenceClosureReceipt` through the S6 slice A backend. The receipt binds:
     - the lifecycle operation and generation, E+1, W and the nonce;
     - the `enrollment.json` digest;
     - both rosters and both closures;
     - the route generation and digest;
     - proof that old work drained.
   - If no readers are needed, it journals a typed no-reader proof instead, checked against the old-reader and restore inventories.
10. **S6 round.** `Lifecycle.reader = Handoff(digest)` is set only after the K3 record resolves (today S6 checks non-emptiness only, `image_quarantine.rs:474-497`).
11. **S5 slice E (H-S5)** re-resolves three things: the K3 receipt; `enrollment.json` via `reresolve` (same objects and ETags; still E+1, Serving, W, marked); and the `QuarantineReceipt`.
    - If all hold, it seals, then releases. Any drift leaves the operation Pending with the slot held.
    - Until K1-K3 are trusted, the production suffix stays blocked (decision 24; `s6-wiring-plan.md:242`).

## STATIC - 5. Code tasks (proposed exclusive scopes)

| Task | Write scope | Dependencies | Red-first tests | Named mutants |
|---|---|---|---|---|
| **K1: strict reader v2 and shared verifier** | `src/server/reader_apply.rs` (its tests, `mod enrollment;`, and an empty `mod closure;` stub handed to K3); `reader_apply/follower.rs`; `reader_apply/strict.rs`; new `reader_apply/enrollment.rs`; `tests/server_reader_apply_cli.rs`; S4 doc | **Needs S2c** (I-1, I-2, I-4) **and S3 (d)** (I-5 to I-7) types. Until they land, red tests use a scaffold encoder of the §3.2 schema; GREEN uses the real encoders. Not S6 A. The first commit is a facade (types and a `verify` that refuses) so K2 can start. | `enrollment_verify_derives_the_v2_target_from_authentic_records`; `enrollment_verify_refuses_forged_replayed_stale_or_missing_linkage` (every §3.5 row, plus T and route mismatches); `strict_enroll_authenticates_both_objects_before_pins_or_slots`; `strict_marked_authority_refuses_a_legacy_config_before_listing_pins_or_slots` (legacy unmarked unchanged); `strict_v1_target_is_refused_and_v2_nonce_is_32_hex`; `strict_reenrollment_accepts_only_a_later_baseline_of_the_same_claim`; `strict_reader_binding_generation_must_match_its_service`; CLI strict cases moved to v2, plus `reader_apply_legacy_config_on_marked_authority_refuses` | K1-M1 skip the claim SHA-256 compare (trusts the JSON digest alone); M2 skip the ETag compare; M3 skip first-head nonce equality; M4 skip the `claim_receipt_sha256` chain; M5 skip the marker check; M6 nonce width 64; M7 authenticate after `pin_reader`; M8 delete the reader backstop; M9 accept a later set without the W/E manifest check; M10 drop `head.sequence = base.sequence`; M11 drop the Service binding-generation check |
| **K2: controller dispatch and lift** | `src/server/tenant_provisioning/reader_inputs.rs`, `tenant_provisioning/worker/readers.rs`, `tenant_provisioning/aca/evidence.rs` (with their in-file tests) | K1 facade; the **CR-S5-L5 twin** (S5 child) for the production classifier, under the same-commit rule; **S2c and S3 (d)** for any positive production path. Not S6 A. Coordinator decision 26 addendum 2 splits K2: K2a (dispatch and refusal; M1-M4, M10) starts now, and K2b (verification and the lift; M5-M9) follows K1b (design PRD). | `dd009_managed_change_never_reaches_ordinary_resolve_the_adapter_or_a_claim` (a spy on `resolve`, an adapter-factory count of 0 and an unclaimed journal, for a legacy-shaped profile and for a missing port); `dd009_profile_disagreement_or_bad_authority_refuses_without_fallback`; `dd009_verified_enrollment_lifts_generation_and_resolution_for_the_derived_target_only` (the existing forged table stays unproven); `dd009_strict_resolution_still_runs_every_later_file_check`; `dd009_authority_moving_before_the_claim_is_stale_and_claims_nothing`; `dd009_enrollment_binding_is_recorded_fence_held_after_the_claim`; `dd009_legacy_reader_change_is_byte_for_byte_unchanged` (differential store-call log); `dd009_evidence_binding_dispatches_like_the_worker` | K2-M1 twin `disposable-v1` → Legacy; M2 a managed refusal falls back to `resolve`; M3 classify after `adapter(&bodies)`; M4 a second `objects.read()`; M5 `files()` returns Ok right after equality; M6 equality on digests only; M7 drop `reverify`; M8 write `enrollment.json` for legacy too; M9 accept an unmarked authority while the twin is set; M10 `evidence.rs` keeps `resolve` |
| **K3: reader reference closure (S6 slice D, H-S4)** | `reader_apply/closure.rs` and `closure_tests.rs` (declared from `closure.rs`); slice D doc sections; handoff snippets for S6 slice E (seal) and for `Lifecycle.reader` | **Needs S6 slice A** (record backend and receipt facade); K1 `reresolve` and K2 `enrollment.json`; **S2c** for the authentic nonce and claim. S6 slice E consumes it. The pure protocol can start with fakes once A's facade exists. | From `s6-wiring-plan.md:222`: `closure_receipt_binds_enrollment_rosters_closures_and_route`; `malformed_or_unreadable_pin_object_blocks_closure`; `predecessor_pins_and_inflight_responses_survive_until_readback_and_drain`; `zero_desired_readers_is_not_a_no_reader_proof_with_old_reader_or_restore_pending`; `replacement_closure_names_manifest_segments_and_index`; `same_sequence_different_content_successor_cannot_close`; `reader_slot_cannot_alias_a_writer_image_root`; `closure_for_another_epoch_nonce_or_generation_fails_reresolve` | K3-M1 trust the closure JSON digest alone; M2 list only decoded pins (`reader_pins()`, `cloud_backup.rs:1896-1918`); M3 omit a replacement, manifest or segment reference; M4 release an old pin before readback and drain; M5 treat a zero desired count as a no-reader proof; M6 allow slot/writer-root overlap; M7 omit the `enrollment.json` digest; M8 accept another lifecycle generation |

Every task records a behavioural RED against a compiling scaffold, then GREEN, then a run of each named mutant. Each must keep fmt, strict clippy, the full server lib, `tests/api_reference.py`, the existing 15-test reader CLI suite and every legacy reader test passing.

## STATIC - 6. Open questions for the coordinator

| # | Question | Recommended answer |
|---|---|---|
| Q1 | What does the worker dispatch on? | The L5 control-state twin (no new legacy I/O), plus agreement with the authority marker on the managed path, plus the reader backstop. Reject the alternative of reading every tenant's authority: it adds legacy I/O and new failure modes. Apply the same-commit rule. |
| Q2 | May S2c publish `claim.json` to the coordination store (amending S2 interface section 7 and decision 16b)? | Yes. It is an authority-store object, not a network route. It is also the exact S2 startup-claim receipt that CR-S5-L4 needs (`dd009-s5-prefix.md:1083`). A failed publication quarantines the attempt before its first head. |
| Q3 | Should S3 (d) publish `first-head.json` before the latch opens? | Yes: check, then publish, then open, so `/ready` implies a reader can enroll. Publishing after the latch opens, and treating a failure as non-fatal, would leave ready writers that no strict reader can enroll on. |
| Q4 | Where does the binding generation come from? | The writer's memory-binding digest, which S2c hands to S3 (d) and S3 (d) writes into `first-head.json`. It must equal the route value and the reader Service's own value. If disposable-v1 never loads bindings, the value is 0 and is still checked. Coordinator decision 27 adopts this fallback: a disposable-v1 writer refuses memory bindings (design PRD). Its addendum 1 makes a strict-enrollment reader refuse a configured bindings file too. |
| Q5 | Should the v2 target be claim-scoped? Its anchor is the first new-E head, and enrollment would accept later baseline sets of the same claim (sequence ≥ anchor). In-process follow across sets would still reseed. This amends S4's same-baseline rule for enrollment only. | Yes. Otherwise every snapshot set kills every strict config and forces a new profile and approval (F8). |
| Q6 | Is admin approval needed per epoch? The target sits inside the approved delivery digests (`reader_inputs.rs:57-77`). | Keep approval of exact bytes for CR-S4-1: provenance comes from the verifier, integrity from the approval. The S5 reader stage stays Pending until approval. Decide "derived-field approval" separately, before automated takeover. |
| Q7 | The reader backstop contradicts decision 20(f)'s interim "any reader uses the legacy profile" on marked tenants. | Land the backstop with CR-S4-1 and amend 20(f): after CR-S4-1, readers on disposable-v1 tenants are strict or absent (decision 2e, PRD `:2501`). |
| Q8 | Which refusal codes? | Keep `reader_enrollment_unproven` for every missing or forged-linkage case. Add only `reader_enrollment_stale` and `reader_profile_mismatch` (409). The reader reuses `reader_enrollment_required`. Add runbook rows, and hand the DEPLOY_HINTS and tour recapture work (decision 8, PRD `:2735`) to the dashboard owner, since S5 edits no dashboard source (`dd009-s5-prefix.md:1100`). |
| Q9 | Residual risk: under the built-in role in 20(f), reader principals can write the coordination container, so they could pre-create `writer-attempts/` objects. | That is outside property P (decision 2a, PRD `:2497`), and it fails closed: the writer quarantines and readers refuse. Record it as a residual risk, add no custom roles, and revisit with a separate receipts container when permissions are hardened. |
