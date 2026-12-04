# DD-009 E7 lane K, round 3: the ABSENT plan (`Backend::with_absent`) and the round-1 fixes

Read `pool-briefs/dd009-e7-lane-common.md` first and follow it exactly. Then read `pool-briefs/dd009-e7-k-r1-review.md`, S5's owner review of round 1 (AB1-AB4, KF1-KF4).

Your base already contains:
- lane K rounds 1 and 2: `src/server/reader_apply/closure/production.rs`, `production_tests.rs`, `src/server/failover_suffix/closure_adapter.rs`, and `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-e7-k.md` with its round 1 and round 2 sections;
- S5's item-0 amendment 3: `src/server/tenant_provisioning/trusted_invocation.rs`, which defines `AbsentPlanInputs` and `AbsentRoster`.

These are binding, and each later item wins over earlier ones:
1. `dd009-e7-scope.md` section 3, "The B->K seam";
2. section 4, "Item 0 amendment 3": its **K (AB1)** bullet, and "The coordinator's rulings on lane K round 1";
3. this prompt.

## Implement, in K's files only

1. **`Backend::with_absent(self, inputs: Arc<dyn AbsentPlanInputs>) -> Self`**, exactly as frozen.
   - Read every input afresh on every call.
   - An input's error passes through unchanged: K3 refuses, and custody stays held.
2. **ABSENT `plan()`.** This applies only when the binding's authority is `NoReadersAuthorization`. `ReaderEnrollment` keeps `Unavailable(SOURCES)`.
   - **A.**
     - If K's ledger has a checkpointed plan, use its A: resume and `check_sources` require that exact plan.
     - Otherwise, A is `control_generation()? + 1`.
     - Only inside the adapter's `supersede` is A planned afresh, as `control_generation()? + 1`. It must be strictly greater than the checkpointed A.
   - **Route.**
     - `sha256` is `control_state::route_digest(&inputs.target_route(startup)?)`, for the `startup` that the adapter received in `ClosureReplayPort::binding(identity, startup)`.
     - The adapter carries that startup into every `Backend` it builds for the run:
       - before `binding()` has supplied one, `plan()` is `Changed`;
       - a later `binding()` with a different startup is `Changed`.
     - `readers` is empty.
     - `binding_generation` is the binding's: never L and never A.
   - **Inventory.**
     - It holds exactly the closures that K3's `authenticate` and `kind()` require for ABSENT, per amendment 3: the base in `current`, and the head (K1's anchor) in `replacement`.
     - If `authenticate` in fact requires a different set, do not change K3. Stop, and record it under "Requested interface changes".
     - `desired` is 0. `old`, `successors`, `inflight`, `restores` and `writer_roots` are empty.
   - **Digests.** `configuration_sha256` is `roster()?.configuration_sha256()`, and the inventory's `revision` is `roster()?.revision()`.
   - **Checks.** Then run `validate_plan` and `kind(binding, &inventory, &[])`, as round 1's test `Sources` did.
3. **ABSENT `closure(head)` (AB4).** Promote the test seam's `archive_reference` to production, for `NoReadersAuthorization` only. `ReaderEnrollment` keeps `Unavailable("complete archive object references")`.
   - **Scope grant.** `Sets` does not expose its data store, so add exactly one new `impl Sets` block at the **end** of `src/server/cloud_backup/archive.rs`. It holds one method and one small struct, for example:
     - `pub(in crate::server) fn ha_head_objects(&self, head: &HeadRef) -> Result<Vec<HaObject>, ApiError>`;
     - `HaObject { name, sha256, etag }`.
   - **What it returns.** In a deterministic order, exactly the objects named by amendment 3's completeness statement for H:
     - `manifest.json`;
     - `objects/{d}` for every manifest object;
     - each checkpoint's segment and bundle;
     - the index.

     Read each from the data store and check its SHA-256. Its doc comment cites the statement.
   - Make no other edit to `archive.rs` or to any other `cloud_backup` file.
   - **Bounded reads.** `ObjectStore` has no metadata-only read, so learning an ETag takes a whole `get`.
     - Bound every read with a named constant; document its value and the reason for it.
     - Refuse with `Unavailable` above the bound. Never use `get(.., u64::MAX)`.
     - Record residual **RK1** in the doc: a metadata read is needed before baselines of production size. That means an `ObjectStore` properties method with an Azure HEAD override. Also record the per-run read cost: `closure()` calls per run multiplied by bytes, given that the adapter builds a `Backend` per port call.
   - **The executable completeness check, as tests.**
     - Copy only the enumerated objects into an empty in-memory data store, keeping the coordination store as it is. The `cfg(test)` helper `cloud_backup::tests::reader_view(meta, data, prefix)` builds `Sets` from `Memory` stores.
     - Open it at H and restore H completely through the existing restore path (`Sets::restore_ha_head`), and compare the result with the source.
     - Then, for each enumerated object, a copy without it must fail to open or to restore.
     - If an object turns out not to be needed, keep it in the closure, since holding more is safe, and record it.
4. **ABSENT `route()`** is `inputs.live_route()`, and K3's `check_route` reads it there. `ReaderEnrollment` keeps `Unavailable`.
5. **Holds (AB2).**
   - For ABSENT only, the existing ledger-only `hold()`, `held()` and release run on the new plan and closure.
   - For `ReaderEnrollment`, `hold()` stays `Unavailable`; pin that with a test.
6. **The test seam.** The ABSENT path must no longer use the `#[cfg(test)]` `sources` seam.
   - ABSENT tests go through `with_absent` and a fake `AbsentPlanInputs`. Port the round 1 and round 2 ABSENT tests to it.
   - The seam may remain only for `ReaderEnrollment`-domain tests, or it may be deleted.
7. **AB3: one grant across K3's repeated authorizations.** K3 calls `verify_no_readers_authorization` several times per run: `begin`'s `authenticate`, each `check_sources`, `drain`, and more on resume and finish.
   - Add a fake authorizer that implements the frozen AB3 rule exactly:
     - single use is keyed by an invocation ID bound to one stage;
     - re-verifying within the same grant (the same ID and identical stage bytes) adopts the existing use;
     - anything else refuses;
     - freshness is re-checked on every call.
   - Show that a full ABSENT run passes under one grant: `begin`, then `check_sources`, then `drain` and `finish`. So does a resume after a restart within the grant.
   - Show that a second grant (a new stage) without a new packet refuses.
   - The real authorizer is lane B's; its integration test belongs to item 8.
8. **KF1.** `pin_names` accepts an empty page that carries a continuation marker. It stays bounded by a page budget, a named constant, and by the existing repeated-marker check. Tests:
   - a two-page listing whose first page is empty and carries a marker;
   - a marker cycle refuses;
   - exceeding the budget refuses.
9. **KF2.** Add the narrow K3 accessor `ParentHeld::owner()` in `closure.rs` (a narrow export, as in round 1).
   - The adapter's `supersede` and `finish` act under the held's own owner, never under the adapter's last-installed owner.
   - Test: a held from owner X, with the adapter installed as owner Y. Every effect is attributed to X or refused, and none is attributed to Y.
10. **KF3.** Record it as residual **RK2**: each `Hold` embeds the full `Plan` and each `Entry` the full `Binding`, so a large inventory reaches `MAX_BYTES` and stalls, fail-closed.

## Must not

- Edit any of these:
  - `trusted_invocation.rs`, `no_readers_seam.rs`, `no_reader_sources*.rs` or `campaign_binding.rs`;
  - `control_state*.rs` or `route_adapter*`;
  - any other lane's files;
  - any `cloud_backup` file, except for the one appended block above.
- Construct a real `AbsentPlanInputs` or authorizer. Tests use fakes; the production wiring is item 8.
- Change K3's semantics in `closure.rs`, beyond the narrow exports.
- Derive anything from `desired == 0`, or take `target_sha256` from anything but K1.

## Tests and mutants

- Write red-first tests for items 1-9.
- Kill each mutant below behaviorally. For each, record the command, the failing test and the reason.
  - KA1: A is `control_generation()+1` even when a checkpoint exists.
  - KA2: `supersede` reuses the checkpointed A.
  - KA3: `route.sha256` comes from `live_route()` instead of `target_route(startup)`.
  - KA4: `binding_generation` is taken from L or A.
  - KA5: the startup is ignored, so a changed startup within a run is accepted.
  - KA6: base and head are swapped between `current` and `replacement`, or one of them is omitted.
  - KA7: `configuration_sha256` or `revision` does not come from `roster()`.
  - KA8: `plan()` serves `ReaderEnrollment` from the absent inputs.
  - KA9: `closure(head)` serves `ReaderEnrollment`.
  - KA10: `ha_head_objects` omits the index, or one checkpoint's bundle.
  - KA11: an archive object's SHA-256 is not checked.
  - KA12: `route()` returns the target route instead of the live one.
  - KA13: the read bound is removed.
  - KF1a: the page budget is removed.
  - KF1b: the repeated-marker check is removed.
  - KF1c: an empty page with a marker is refused again.
  - KF2a: `supersede` or `finish` acts under the adapter's installed owner.
- Re-run KS1-KS7 and K1-K10 against the final code, and record the results.

## Scope (literal; everything else is forbidden)

- `src/server/reader_apply/closure/production.rs`
- `src/server/reader_apply/closure/production_tests.rs`
- `src/server/failover_suffix/closure_adapter.rs`
- `src/server/reader_apply/closure.rs`: narrow exports only, including `ParentHeld::owner()`.
- `src/server/cloud_backup/archive.rs`: only the one `impl Sets` block appended at the end.
- `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-e7-k.md`: append a "Round 3: the ABSENT plan" section.
