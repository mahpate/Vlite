# DD-009 slice E, commit E3: durable journal and replay for the K3 reader closure (pool brief)

Repo mahpate/Vlite. Base: HA b417e420 plus the two pool-briefs files. Test-first. Fake ports only; no production adapter.

## Why

The K3 protocol (S6 slice D) is in `src/server/reader_apply/closure.rs`:
- `begin` takes the parent holds and persists Prepared;
- `ParentHeld::finish` persists Drained, releases the old holds one by one, persists Closed and calls `reresolve`.

`ParentHeld` lives only in memory, and `ReaderReferenceClosureReceipt::decode` accepts only Closed. Hold IDs are chosen by the port, so a restart would allocate fresh untracked holds. A crash mid-release cannot be replayed, because `finish` requires every hold to be present. K3's doc hands durable replay to slice E (`docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-s6-slice-d-closure.md`, "Production gaps").

Coordinator ruling D6 (on the slice E design report `pool-briefs/dd009-slice-e-design-report.md`, section 7) chose option B: a durable phase index plus phase-specific replay on fixed hold IDs and an exact release history. The pool builds it now as E3. The production `ClosurePort` adapter comes later, under CR-S4-1.

Read first:
- the K3 doc, in full;
- `closure.rs` and `closure_tests.rs`;
- the report's sections 2.2 (the closure row), 3.5 (the closure crash rows) and 5.2 (the `closure_replay_tests` row), plus D6.

## Requirements

1. **Fixed hold IDs.**
   - A hold's ID is the SHA-256 (hex) of a domain-separated encoding of: the K3 `Binding`, its role (`old` or `replacement`), the exact `ReferenceClosure` and the reason.
   - Change the port contract narrowly: `hold(id, closure, reason)` is create-only at that ID. An existing hold with the same ID and identical content is adopted; different content refuses.
   - A restart never holds under a new ID. Update the K3 fake port in `closure_tests.rs` to match, and keep its 8 tests green and unchanged in meaning.
2. **The phase index.** Add a new port trait, for example `ClosureIndex`, that the fakes implement.
   - It is an ordered, append-only chain per K3 `Binding` plus a caller-supplied owner envelope `{ owner_digest: String, fence: u64 }`.
   - An append is a CAS on the expected previous entry and the current fence. A stale fence refuses. An ambiguous append is settled only by exact readback.
   - A checkpoint's bytes are written first through the existing content-addressed `ClosurePort::journal`, then indexed. A payload that is not reachable from the index is not a checkpoint.
3. **The release history.**
   - Before each old-hold release, append a release intent (hold ID plus Drained checkpoint digest). After the port release, read back `held(id) == None`, then append a release-settled entry.
   - Replay settles each intent by exact readback:
     - hold absent and intent present: settled;
     - hold present and intent present: release again, for the same plan only;
     - hold absent with no intent: refuse (unexplained; Pending, keeping every protection).
   - Replacement holds and reader-owned pins are never released by any path here.
4. **A checkpoint decoder for Prepared and Drained**, separate from the Closed-only `decode`. It is strict and bounded like it. Prepared and Drained never decode as Closed, and Closed never decodes as Prepared.
5. **`resume(port, index, sets, verified, expected_binding, owner) -> Result<Resumed>`**:
   - `NotStarted`: no indexed checkpoint. `begin` may run and adopts existing deterministic holds of this plan instead of duplicating them.
   - `Prepared(ParentHeld)`: verify every hold is still held, and take no new hold.
   - `Drained`: continue the exact releases per the history, then persist Closed and `reresolve`.
   - `Closed(ResolvedClosure)`: through `reresolve` only.

   A corrupt, unsupported or foreign-binding checkpoint, or an owner mismatch, refuses and keeps all holds.
6. Make `begin` and `finish` use the index and release history, so that a fresh run and a resumed run take the same path. Keep the K3 semantics: no `Drop` release, and errors retain protection.

## Write scope (exclusive; nothing else)

- `src/server/reader_apply/closure.rs`: the narrow contract and API changes above, plus child-module declarations.
- `src/server/reader_apply/closure_tests.rs`: fake-port updates only.
- NEW `src/server/reader_apply/closure/journal.rs`, `closure/replay.rs` and `closure/replay_tests.rs`. Use child modules so the replay can reconstruct `ParentHeld` without widening visibility.
- NEW `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-s6-slice-e3-closure-replay.md`, the evidence doc: design choices, RED output, GREEN, a mutant table and validation.

Don't change dependencies, Cargo.toml or any other file. Don't touch S5's files (`failover_*`, `tenant_provisioning*`, `control_state.rs`). Keep logs outside the checkout.

## Tests (red-first: add them against stubs, run them, paste the failing output into the doc, then implement)

- A crash before the Prepared index entry: a restart adopts the deterministic holds, with no duplicates.
- Prepared recovered: no new holds; a hold missing at replay refuses.
- Route applied versus lost, at replay of finish (through `port.route()`).
- Drained with the first, a middle or the last old hold already released: each settles exactly.
- A release of unknown outcome: settled by readback only.
- Closed: re-resolves.
- Unsupported or corrupt checkpoints refuse.
- A stale owner fence can neither append nor release.
- Replacement holds and reader-owned pins survive every path.
- K3's existing 8 tests still pass.

## Mutants (run each, restore, record killed or survived)

- a fresh hold ID on restart;
- an unindexed payload accepted as a checkpoint;
- the release proof skipped (an absent hold without an intent accepted);
- a replacement hold released or dropped;
- the Closed decoder accepting Prepared;
- a stale fence accepted.

## Validate

- `cargo fmt --check`
- `cargo clippy --locked --workspace --all-targets --all-features -- -D warnings`
- `cargo test --locked --features server --lib -- server::reader_apply`
- `cargo test --locked --features server --lib` (the whole library, once at the end)

Make one commit, "DD-009 slice E3: durable journal and replay for the K3 reader closure (test-first)", ending with:
Co-authored-by: Copilot App <223556219+Copilot@users.noreply.github.com>
