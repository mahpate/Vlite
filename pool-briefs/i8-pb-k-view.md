# Pool brief PB (S5, DD-009 E7 lane I, item 8): the K view, `AbsentPlanInputs` over a claimed invocation

**Base:** branch `mahpate-ha-pool-briefs-i8c`: the composition slice `mahpate-ha-s5-item8-compose` = bc6fa7bc4ee5d973c7b6a0654967df23b1fdb1c9 (S5 item 8, section 13 of `dd009-e7-scope.md`, merged with HA a7176202), plus the one commit that adds the PB, PC and PD briefs. Merge nothing else.

**Revision 1 (2026-12-04).** The first attempt (plan 2f6dd444) found that `Objects::read()` rejects the receipt and route-record mismatches this brief expected `live_route` to report as `Changed`. They are now `Unavailable`, their mutants are "enforced upstream", and `Changed` stays for documents that read as valid but differ. Only `live_route`'s behaviour (item 4), its tests (item 4) and the mutant list changed.

## Goal

K's ABSENT plan (AB1) needs four inputs that `(sets, verified, binding)` cannot give it. The trait `AbsentPlanInputs` (`src/server/tenant_provisioning/trusted_invocation.rs`) states them. Today `ClaimedInvocation::absent_plan_inputs` returns `Unwired`, which refuses every method, so K3 keeps custody.

Implement them for production over one claimed invocation, exactly as the trait's doc comments say. S5 wires your constructor into `absent_plan_inputs` afterwards, and also wires CR-I8-2's route.

## Exclusive write scope

- new `src/server/tenant_provisioning/absent_inputs.rs`;
- new `src/server/tenant_provisioning/absent_inputs_tests.rs` (`#[cfg(test)] #[path = "absent_inputs_tests.rs"] mod tests;`);
- one line in `src/server/tenant_provisioning.rs`'s module list: `mod absent_inputs;`, with a one-line comment `// DD-009 E7 lane I (item 8): K's ABSENT plan inputs over a claimed invocation.`

Nothing else. In particular, do not edit `trusted_invocation.rs`, `trusted_invocation_tests.rs`, `suffix_context.rs`, `transfer.rs`, `no_reader_sources.rs`, `control_state.rs`, `reader_apply/*`, `failover_*` or `Cargo.toml`.

The module has no production caller until S5 wires it. Start it with `#![cfg_attr(not(test), allow(dead_code))]` and the comment `// S5 wires it into ClaimedInvocation::absent_plan_inputs (item 8).`

## Interface (exactly)

```rust
/// K's ABSENT plan inputs (AB1) for one claimed invocation. `route` is the
/// successor's route, which S5 decodes and checks (CR-I8-2) before the
/// staged claim.
pub(in crate::server) fn absent_inputs(
    claimed: &ClaimedInvocation,
    route: control_state::Route,
) -> Arc<dyn AbsentPlanInputs>;
```

The struct behind it holds:
- the claimed invocation's shared state: `Arc<TrustedInvocation>` and `Arc<Held>`. B's view `NoReadersCampaign` holds the same pair, from `ClaimedInvocation::no_readers_campaign`;
- the route.

Clone neither `TransferLanded` nor `SuffixOwned`.

## Required behaviour

Every method reads afresh, with no cache across calls. Any read error or mismatch is a `ClosureError`, never a default, and keeps custody, because K3 refuses.

**Reading the control state.** Read it through the held control state, `claimed.held().objects().read()`, which gives `(snapshot, _)`. All of these are visible from your module:
- `snapshot.lifecycle(tenant)` gives the tenant's entry: `generation` and `slot`;
- `Slot::Reserved { operation_id, kind, request_digest, expected_route, cancellation_requested, receipt }`, where `receipt: Option<control_state::Receipt>` is `{operation_id, request_digest, generation, route_digest, lineage, epoch, proof_digest}`;
- `snapshot.record_for(tenant)` gives the tenant's route record;
- `control_state::route_digest(&route)`;
- `snapshot.generation()`.

**"The slot holds"** means `suffix_context::staged_transfer`'s predicate, over the held transfer: `Held::intent()` and the `target` of its `Payload::Transfer`. The tenant's entry exists, and its slot is `Slot::Reserved` with `kind` Transfer, `operation_id == intent.operation_id` and `request_digest == intent.request_digest`, and `DecimalU64::from(entry.generation) == target.lifecycle_generation`. A requested cancellation doesn't change K's inputs, so don't check it here.

1. **`roster()`** is B's `Operations::no_reader_roster(&campaign)` (`no_reader_sources.rs`). B refuses "roster uses foreign operation records" unless its `Operations` store is the invocation's operations-pair store, as the same `Arc` (`Arc::ptr_eq`). So build that `Operations` the way `Control::ops` does: `Operations::new(pair.store().clone(), root)`, where `pair` is `invocation().operations()` and `root` is the pair's scope prefix with its one trailing `/` removed. B compares the pair's prefix with `"{root}/"`. The campaign is `claimed.no_readers_campaign()`'s. Pass B's result and errors through unchanged.
2. **`target_route(startup)`** returns the route, cloned, only if `route.epoch == Some(startup.epoch)`. Otherwise it returns `ClosureError::Changed`: the successor this run observed isn't the route's epoch.
3. **`control_generation()`** reads the control state now. If the slot holds, it returns the snapshot's generation. Otherwise it returns `ClosureError::Changed`, and a failed read is `ClosureError::Unavailable`.
4. **`live_route()`** reads the control state now.
   - **What the read already enforces.** `Objects::read()` validates every slot (`control_state.rs`, `valid_slot`). A published `receipt` must:
     - have its slot's `operation_id` and `request_digest`;
     - be on a slot with no cancellation requested;
     - have a route record for the tenant whose `control_state::route_digest`, `lineage` and `epoch` are the receipt's.

     Otherwise the whole document fails to read. A read that fails, including one rejected by this validation, is `ClosureError::Unavailable`.
   - If the slot doesn't hold, or holds with no `receipt`, it returns `ClosureError::Changed`. Before the route is published there is no receipt: K3's "Changed before it is published".
   - With `receipt` `r` on a slot that holds, the read already guarantees that `r` is the transfer's and the record matches it. Still compare them as defence in depth: `r.operation_id` and `r.request_digest` against the transfer's, and the record's existence and `route_digest` against `r.route_digest`. A difference is `ClosureError::Changed`.
   - The record must have no reader (`reader` is `None` and `read_routing` is `WriterOnly`: ABSENT). Otherwise it's `ClosureError::Changed`. The read doesn't enforce this.
   - It then returns `closure::Route { generation: r.generation, sha256: r.route_digest, readers: vec![], binding_generation: record.binding_generation }`.

## Tests (red first)

Write each test first. Run it against a stub that returns `Ok` with fixed values, or the route unchecked. Record which tests fail: that is the behavioural red. A compile error is not red.

Use the existing offline worlds: the claimed-invocation setup in `trusted_invocation_tests.rs` (`World`, `claimed`, the landed fixture), and B's no-reader fixtures in `no_reader_sources_tests.rs`. Copy what you need into your test file; don't edit theirs.

1. **`roster`:**
   - with the claimed invocation's own operations pair, it gives B's roster;
   - an `Operations` over another `Arc` of an equal store is refused with B's foreign-records refusal. Show that your code never builds one, for example with a counting store.
2. **`target_route`:** the route at `startup.epoch` is returned unchanged, and one epoch above or below is `Changed`.
3. **`control_generation`:**
   - when the slot holds, the snapshot's generation;
   - `Changed` for each of: the slot released; another operation; another request digest; another L; another kind;
   - `Unavailable` on a store fault;
   - two calls with a control-state write between them return different generations (no cache).
4. **`live_route`:**
   - before the receipt: `Changed`;
   - after a receipt published through the real control-state path, the exact `closure::Route`;
   - `Changed` for each of: the slot released; another operation; another request digest; another L; another kind;
   - `Changed` for a published route record with a reader, if `Objects::read()` accepts that document. If the read rejects it, assert `Unavailable` instead and say so in your report;
   - `Unavailable` for a document the read rejects: for example, the stored receipt's `route_digest` edited so it no longer matches its record, or the record removed while the receipt stays;
   - `Unavailable` on a store fault.

## Mutants (record the killing test for each)

Each of these must be killed:
- `roster` builds its own `Operations` from a cloned store;
- `target_route` skips the epoch check;
- `control_generation` skips the slot check, or caches its first answer;
- `live_route` skips the slot check, the receipt's presence, or the no-reader check;
- `live_route` takes `binding_generation` from the route instead of the record;
- a failed read becomes `Changed` instead of `Unavailable`.

**Enforced upstream (expected to survive; record them as such).** `live_route` skipping the receipt's operation or request digest, the record's existence, or the record's digest. `Objects::read()`'s `valid_slot` rejects every document in which these differ, on a slot that holds. Run each of these mutants anyway and record its result, naming `valid_slot` as the reason. If one is killed, report the test that kills it.

Use one exact text replacement per mutant: apply it, run, restore and hash-check. List every mutant with its result.

## Validation

- `cargo test --locked --features server --lib -j 6 -- tenant_provisioning::absent_inputs` (yours) and `-- server::tenant_provisioning` (no regressions).
- `cargo fmt --all -- --check`.
- `cargo clippy --locked --workspace --all-targets --all-features -- -D warnings`. CI uses Rust 1.100.
- No new dependency, no Azure call, and no production constructor other than `absent_inputs`.

## Report

The commit SHA on your result branch, the red, the green counts for both selectors, the mutant table, and the clippy and fmt results. If the trait's doc comment and this brief disagree, or a needed accessor isn't visible, don't widen the visibility of anything outside your scope and don't weaken a check. Refuse, and report it.

## Coordinator scaffolding note (overrides the module-line item above)

The coordinator pre-registered this packet's `mod` line, with the exact comment above, in `src/server/tenant_provisioning.rs`, and committed an empty stub file for the module on this base. That keeps concurrent pool packets off a shared file, so they don't serialize. So:
- do NOT edit `src/server/tenant_provisioning.rs`; it is not in your write scope;
- replace the stub file's whole content with your module;
- everything else in this brief stands.
