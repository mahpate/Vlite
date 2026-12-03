# DD-009 slice E1: suffix-only claim and the suffix event journal (code task)

Repository mahpate/Vlite. The base is this snapshot: S5's branch at 4716f71c, plus this brief and a copy of the slice E design report. 4716f71c contains slice E0, which declared every module you write and published the signatures you must implement.

Read these first, in this order:
1. `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-s5-prefix.md`, section "Slice E0: the suffix facade, suffix-only ownership and the published signatures" (near line 2276). Its E1 signatures and "Required behaviour" bullets are binding. Identifiers are fixed. A parameter list may gain a context argument (`&Objects`, a clock); if so, record it in your evidence doc.
2. `pool-briefs/dd009-slice-e-design.md`:
   - section 2 (post-T resume and the two-resumer race);
   - section 3.2 (durable Pending);
   - section 5.1 (the rows and mutants cited below);
   - section 7 (decisions).
3. The E0 code:
   - `src/server/failover_suffix.rs` (the facade: `SuffixResult`, `SuffixPending`, `ResolvedSuffixCompletion`);
   - `src/server/failover_suffix/contract.rs` and `driver.rs` (stubs);
   - `src/server/failover_suffix/journal.rs` (`SuffixState`; the module is `tenant_provisioning::suffix_journal`);
   - the `Journal::suffix` field and the `operation_suffix_only` refusals in `src/server/tenant_provisioning.rs`, and their tests `dd009_e0_*` in `tenant_provisioning/tests.rs`.

Coordinator rulings already in force:
- **D1 C:** a typed landed proof, a persistent suffix-only mode, an expected-predecessor CAS, and resource fences.
- **D2 B:** every effect re-reads ownership and its resource version before its final owner check.
- **D5 B:** a transfer cancelled after T may settle and persist Pending only; the slot stays held.
- **D9 B:** nothing in production calls the suffix yet. Add no production caller and no production port constructor.

## Exclusive write scope

You may write only these files:
- `src/server/failover_suffix.rs` (the facade). Additions only, for example an accessor such as `ResolvedSuffixCompletion::digest()` for `close_transfer_suffix`, or a `#[cfg(test)]` constructor for your tests. Keep `SuffixResult`, `SuffixPending` and the privacy of `ResolvedSuffixCompletion`'s fields.
- `src/server/failover_suffix/contract.rs`
- `src/server/failover_suffix/journal.rs`
- New test files under `src/server/failover_suffix/`. Use exactly these names and no others: `journal_tests.rs` and `contract_tests.rs`. Declare each `#[cfg(test)]` with an explicit `#[path]` from the file that owns it. E0 explains the `#[path]` rule: from `journal.rs`, which already sits in `failover_suffix/`, use a plain `"journal_tests.rs"`. The pool rejects the whole result if any file outside this list changes, including an untracked file left in the checkout.
- New: `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-e1-suffix-journal.md` (your evidence doc).

Forbidden:
- Every other file, in particular S5's in-flight files: `tenant_provisioning.rs`, `tenant_provisioning/*`, `failover_lifecycle.rs`, `failover_phase_two.rs`, `transfer.rs`, `control_state.rs`, `guard.rs`, `admin.rs`, `failover_suffix/driver.rs` (E5) and `dd009-s5-prefix.md`.
- Cargo.toml changes and new dependencies.

If you need a change in a forbidden file, do not make it. Write it under "Requests to S5" in your evidence doc, with the exact reason, and work around it in your own files if you can do so honestly.

`suffix_journal` is a child of `tenant_provisioning`, so it may call the journal's private helpers, as E0 intended: `update_journal_at`, `read_journal_at`, `read_mark`, `raise_mark`, `current`. Build `claim_suffix` and the event chain on them; there is no second owner store. Your test modules may duplicate fixture code from `tenant_provisioning/tests.rs` or `tenant_provisioning/admin/tests/transfer_verbs.rs`, the setup that drives a real transfer to a landed T. A `TransferLanded` comes only from `transfer::landed`; never fabricate one.

Put every scratch file, mutant copy and target directory outside the checkout.

## What to build

Implement the E1 signatures exactly as published:
- `SuffixPredecessor`;
- `SuffixOwned` and its accessors;
- `Operations::{suffix_predecessor, claim_suffix, suffix_holds, append_suffix_event, read_suffix_events, close_transfer_suffix}`;
- in `contract.rs`: `SuffixIdentity`, `SuffixEvent` (all 13 variants listed in the E0 section), `EventRef`, `SuffixLog`, `ReceiptRef`, `StartupBinding`, `RouteBinding`, `VolumeRoundRef`, `SuffixCompletion`.

Follow every "Required behaviour" bullet. In particular:

1. **Claim.** `claim_suffix` admits only:
   - a `Transfer` intent whose `TransferLanded` names this operation;
   - whose tenant slot holds it (kind `Transfer`) at L;
   - where decision 28's headless end does not apply.

   The journal's attempt and fence must still equal `expected`'s; otherwise refuse `actuator_fence_stale`, and never take over the winner. It sets attempt and fence + 1 by compare-and-swap. The first claim sets `suffix`; a later claim keeps it byte-equal; a different receipt, L or phase-two ID refuses; nothing clears it. Raise the high-water mark and read the journal back before returning `SuffixOwned`.
2. **Cancellation.** A cancellation flag does not refuse the claim. `SuffixOwned` records it, and every acting method refuses it.
   - Under D5 B, recording settling evidence and a Pending classification stays allowed.
   - Wherever the published contract leaves unclear whether an E1 method is "acting", choose the fail-closed reading. List each such choice under "Decisions for S5" in the evidence doc and test it.
3. **Events** are immutable, bounded payload objects under the operation's namespace.
   - Their digest, sequence number and parent digest enter the journal's fenced compare-and-swap, through optional new `SuffixState` fields. A state written with only E0's four fields must still read.
   - A payload that the committed journal does not index is not an event.
   - `read_suffix_events` verifies the whole chain: indexes, digests, sequence and parents.
   - Bounds refuse; they never truncate.
4. **Pending decoding.** The Pending decoder is independent of S6's, with strict owned-string categories: `Missing`, `Unreadable`, `Invalid`, `Changed`, `Persistence`, `Capacity`. Never persist `image_quarantine::Unknown`.
5. **Close.** `close_transfer_suffix` closes the journal by compare-and-swap and records the completion's digest in `SuffixState` for the seal to read back. A closed suffix refuses further events and claims.
6. **Ownership.** The suffix methods check their own ownership: attempt, fence, `suffix` present, not closed. Generic `owned()` keeps refusing them (E0).

## Tests (red first)

For each group:
1. Write the test.
2. Run it against the code before your fix, and record the behavioural failure (not a compile error) in the commit message.
3. Then implement.

Required groups, named after the design's section 5.1 rows:
- **(a) `two_concurrent_resumers_have_one_acting_winner`.**
  - Two resumers read the same predecessor. Exactly one claim wins.
  - The loser refuses `actuator_fence_stale` and cannot steal on retry.
  - A claim whose compare-and-swap outcome is unknown (an injected ambiguous write) is resolved by retrying with the same attempt, never by a second winner.
  - A counter proves one grant.
- **(b) `suffix_claim_requires_exact_landed_transfer`.** Each of these refuses, and the journal stays byte-identical:
  - a non-Transfer intent;
  - a landed proof for another operation;
  - a slot that does not hold the operation at L, or holds it with another kind;
  - a headless T of an unrouted tenant;
  - a re-claim with another receipt, L or phase-two ID.

  A valid first claim sets `suffix`; a valid re-claim keeps it byte-equal.
- **(c) `pending_classification_survives_restart_and_holds_exact_custody`.**
  - A Pending event appended, then read back through a fresh `Operations` over the same objects, keeps its reasons and references.
  - A lost write, before and after the payload but before the journal index, is not an event.
  - Invalid and oversize payloads and categories refuse.
- **(d) `cancelled_suffix_settles_but_never_acts`.**
  - The claim succeeds under the flag.
  - Settling and Pending events append.
  - Each acting path refuses.
- **(e) `closed_suffix_refuses_further_events_and_claims`.** `close_transfer_suffix` records the digest; a second close and any later append refuse.
- **(f) Pre-E0 bytes.** A journal holding E0's four-field `SuffixState` still reads after your schema additions.

## Mutants

Apply one at a time to a copy outside the checkout, run your tests and the selectors below, then restore. Each must be killed; report the test that kills it.
- E1-M1 (R-M7): `claim_suffix` replaces the owner unconditionally.
- E1-M2 (R-M8): no expected-fence comparison.
- E1-M3 (R-M9): the grant is returned before the high-water raise or the readback.
- E1-M4 (E-M2): Pending lives only in memory; the event chain is not persisted.
- E1-M5 (E-M3): `read_suffix_events` accepts a payload the journal does not index.
- E1-M6: a re-claim overwrites `suffix` with another receipt, L or phase-two ID.
- E1-M7: a landed proof for another operation is admitted.
- E1-M8: an oversize payload is truncated instead of refused.
- E1-M9: a cancellation flag refuses the claim.
- E1-M10: a closed suffix accepts another event.

## Checks on Windows

Report each result in the final commit message.
- `cargo fmt --all -- --check`
- `cargo clippy --locked --features server --lib --tests -- -D warnings`
- `cargo test --locked --features server --lib -- server::tenant_provisioning server::failover` (E0's baseline: 931 passed)
- `cargo test --locked --features server --lib` (full library), once at the end

## Commits

Make small commits on the base:
1. contract types and decoders;
2. claim and predecessor;
3. event chain;
4. close;
5. the evidence doc, with a table: requirement, test, mutant, result.

Each message states what changed, the red run and the green run. Do not claim results you did not observe.
