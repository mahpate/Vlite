# Pool brief PC (S5, DD-009 E7 lane I, item 8): the V view, `SuffixCustody` over a claimed invocation

**Base:** branch `mahpate-ha-pool-briefs-i8c`: the composition slice `mahpate-ha-s5-item8-compose` = bc6fa7bc4ee5d973c7b6a0654967df23b1fdb1c9 (S5 item 8, section 13 of `dd009-e7-scope.md`, merged with HA a7176202), plus the one commit that adds the PB, PC and PD briefs. Merge nothing else.

## Goal

Implement lane V's request 2 for production: a `SuffixCustody` over one claimed invocation. Today `ClaimedInvocation::suffix_custody` returns `Unwired` (`trusted_invocation.rs`, `UNWIRED_CUSTODY`). The trait's contract is its doc comment (`trusted_invocation.rs`, `pub(in crate::server) trait SuffixCustody`); implement exactly that, nothing more.

## Exclusive write scope

- new `src/server/tenant_provisioning/suffix_custody.rs`;
- new `src/server/tenant_provisioning/suffix_custody_tests.rs` (`#[cfg(test)] #[path = "suffix_custody_tests.rs"] mod tests;`);
- one line in `src/server/tenant_provisioning.rs`'s module list: `mod suffix_custody;`, with a one-line comment `// DD-009 E7 lane I (item 8): V's custody view over a claimed invocation.`.

Start the module with `#![cfg_attr(not(test), allow(dead_code))]` and the comment `// S5 wires it into ClaimedInvocation::suffix_custody (item 8).`

Nothing else. In particular, do not edit `trusted_invocation.rs`, `trusted_invocation_tests.rs`, `suffix_context.rs`, `qualification.rs`, `transfer.rs`, `admin.rs`, any `failover_*`, `image_quarantine*` or `writer_authority*` file, or `Cargo.toml`. S5 changes `ClaimedInvocation::suffix_custody` to call your constructor.

## The interface to provide

```rust
/// V's custody of one claimed invocation, for the startup `observed` this run.
pub(in crate::server) fn held_custody(
    claimed: &ClaimedInvocation,
    observed: contract::StartupBinding,
) -> Arc<dyn SuffixCustody>;
```

The struct behind it holds the claimed invocation's shared state (`Arc<TrustedInvocation>`, `Arc<Held>`; add no `Clone` of `TransferLanded` or `SuffixOwned`), the observed startup, and a per-invocation record of every `Lifecycle` that `expected_lifecycle` returned (behind a `Mutex`).

## Required behaviour (the trait's doc comment, made exact)

`expected_lifecycle(identity, round, readers)` returns `image_quarantine::Lifecycle`, reading live custody afresh on every call. Any read error, or any mismatch, is an `Err(Unknown::..)` (Pending): never a default, never a cached value.
- `context`: the binding's installation (as `incarnation`), scope and lineage, the disposable-v1 profile, the authority prefix, and `identity.measurement_profile` (see `image_quarantine::Context`).
- `operation`, `generation` (L), `owner`, `fence`, `transfer_digest` (T): the held grant's (`Held::owned`, `Held::landed`). `identity` must name each of them, else refuse.
- `reservation`, `reservation_generation`: the retained reservation, resolved now (`resolve_suffix_reservation` over the operation records' journal, as `transfer::suffix_stage` does). `identity` must name them, else refuse.
- `successor`, `successor_head`: the successor's claim and first head as the authority pair reads them now. They must equal `observed` (its `claim`, `epoch`, `writer`, `nonce` and `first_head`), else refuse.
- `reader`: `readers`' requirement (`Handoff` or `NoReadersRequired`, with its digest).
- `round`: `round.round`.
- Record the returned `Lifecycle` before returning it.

`RecordOwnership::check(lifecycle)` accepts only a lifecycle equal, field for field, to one `expected_lifecycle` returned in this invocation, and only while, read now:
- the held grant still owns the suffix: `Operations::suffix_holds(owned)` (`failover_suffix/journal.rs`);
- the tenant's slot is still the transfer's at L: `Reserved`, kind `Transfer`, the same operation and request digest, at generation L (the same predicate as `suffix_context::staged_transfer`);
- the reservation is still retained (resolved again).

`MembershipOwnership::check(seal)` accepts exactly a `Seal` whose `operation_id`, `lifecycle_generation` (L), `fence` and `transfer_digest` (T) are the held grant's, and whose `successor_epoch` is T's landed epoch (E+1), under the same three live checks. `sealed_unix_ms` is not an ownership fact and is not checked.

Optional (S2's V3 review N1, defence in depth): `observed.writer` and `observed.nonce` equal the claim the authority pair reads now.

## Tests (red first: each new test must fail against a stub that returns `Ok` / the requested values unchecked)

In `suffix_custody_tests.rs`, over the existing offline fixtures (the `Landed` fixture, `trusted_invocation_tests.rs`'s worlds, `cloud_backup::fake::Memory`):
1. A lifecycle built from a matching identity, round and readers has every field from its named source.
2. Each identity field that must match (operation, L, owner, fence, T, reservation, reservation generation) mismatched: refused, nothing recorded.
3. The successor's claim or first head differing from `observed`: refused.
4. `check` of a lifecycle never returned, or of a returned one with any one field changed: refused.
5. Liveness, each between `expected_lifecycle` and `check`: the slot released or re-reserved; the grant fenced out (another staged claim at a higher fence); cancellation requested; a newer reservation generation. Each: refused.
6. `MembershipOwnership::check`: the exact seal accepted; each of its five ownership fields changed: refused; `sealed_unix_ms` changed: accepted.
7. Store faults (`Memory::fault`) on each live read: `Err`, never `Ok`.

Mutation (record in the report): for each check above, revert it (e.g. accept any lifecycle; skip `suffix_holds`; skip the slot; skip the reservation; compare `successor_epoch` with E instead of E+1) and name the test that fails.

## Validation

- `cargo test --locked --features server --lib -j 6 -- tenant_provisioning::suffix_custody` (your tests) and `-- server::tenant_provisioning` (no regressions).
- `cargo fmt --check`; `cargo clippy --locked --workspace --all-targets --all-features -- -D warnings` (CI uses Rust 1.100).
- No new dependency, no Azure call, no production constructor other than `held_custody`.

## Report

The commit SHA, the selectors and counts, the mutants with their killing tests, and any place the trait's doc comment was ambiguous (do not resolve ambiguity by weakening a check: refuse, and report it).

## Coordinator scaffolding note (overrides the module-line item above)

The coordinator pre-registered this packet's `mod` line, with the exact comment above, in `src/server/tenant_provisioning.rs`, and committed an empty stub file for the module on this base. That keeps concurrent pool packets off a shared file, so they don't serialize. So:
- do NOT edit `src/server/tenant_provisioning.rs`; it is not in your write scope;
- replace the stub file's whole content with your module;
- everything else in this brief stands.
