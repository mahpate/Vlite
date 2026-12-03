# DD-009 CR-E3-1: K3 supersede of a Prepared plan (pool brief)

Code work on VLite at this brief's base (batch 31, which includes WP-B2's K3 v2 authority union). Read first:

- `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-s5-prefix.md`, the E5 freeze. Search for "CR-E3-1",
  "G2" and "refuses `control_state_generation_mismatch`".
- `src/server/reader_apply/closure.rs` (K3):
  - `begin`;
  - `ParentHeld::{route, checkpoint, plan_digest, finish}`;
  - `reresolve`;
  - `ResolvedClosure::prepared_checkpoint`.
- `closure/journal.rs`: the chained index and the checkpoint transitions in `load`.
- `closure/replay.rs`: `resume` and `finish_drained`.
- `src/server/failover_suffix/driver.rs`: `ClosureReplayPort::supersede(held) -> ParentHeld`.
  - The driver calls it when route publication refuses `control_state_generation_mismatch`, meaning route generation A
    moved after K3 planned.
  - Only test fakes implement it today; E7 builds the production adapter.
  - Do not touch driver.rs.

Today K3 allows only None → Prepared → Drained → Closed. CR-E3-1 adds a superseding Prepared checkpoint: a new
checkpoint for the same binding and owner, chained after the old one, with every hold kept. It is never an in-place
edit.

## Design (frozen)

**New method** in closure.rs, with the same parameters as `finish`:
`impl ParentHeld { pub(in crate::server) fn supersede(self, port, index, sets, verified) -> Result<ParentHeld> }`.

1. Call `journal::load`. Refuse `Changed("prepared checkpoint")` unless `history.digest == self.checkpoint` and
   `history.receipt == *self.receipt`. This is exactly `finish`'s check, so neither a stale or already-superseded
   `ParentHeld` nor anything after Drained can supersede.
2. Read the fresh plan with `let plan = port.plan()?`.
   - Refuse `Changed("lifecycle binding")` unless `plan.binding == self.receipt.plan.binding`.
   - Then run `validate_plan(&plan)?` and `authenticate(port, sets, verified, &plan)?`.
3. Only the route may change. Refuse `Changed("superseding plan")` unless:
   - `plan.inventory == self.receipt.plan.inventory`, and
   - `plan.route.generation > self.receipt.plan.route.generation` (strictly).
   The other fields of the new route are taken from the fresh plan.
4. Re-read the pins (`raw_pins`) and recompute `kind`. Refuse `Changed("superseding plan")` unless both equal the old
   receipt's.
5. Keep every hold: call neither `hold` nor `release`. Call `require_held` on each old and replacement hold, both
   before and after the checkpoint.
6. Build the new receipt: the old receipt with `plan` replaced by the fresh plan, `phase` Prepared, `serving` empty and
   `drain` the initial value exactly as `begin` builds it (a Prepared receipt already holds those values). Run
   `validate_holds` and `check_sources`, then `journal::checkpoint` with the loaded `history.entries`.
7. Return a `ParentHeld` with the new receipt, the same owner and the new checkpoint digest.

**`journal::load`** accepts `Prepared → Prepared` exactly when:
- the new receipt equals the prior one except `plan.route`, and
- `plan.route.generation` strictly increases.

Anything else is refused with the error the neighbouring arms use. In addition:
- `history.prepared` moves to the newest Prepared digest;
- a Drained after a superseding Prepared is checked against the newest Prepared (the existing arm, unchanged);
- chains of several supersedes must load.

**Prepared checkpoint.** `ResolvedClosure::prepared_checkpoint` then names the newest Prepared, through `reresolve`'s
existing use of `history.prepared`. Verify that; change it only if it does not.

**Scope.** This must work for both closure kinds: `Handoff` and `NoReadersRequired` (WP-B2's absent-authority
binding). Make no schema, wire or error-code change, and no change to driver.rs, tenant_provisioning or any port
trait. If the design cannot be met without one, stop and record it under "Needed outside scope".

## Exclusive write scope

- `src/server/reader_apply/closure.rs`:
  - the new method and any private helper;
  - after the `authority_tests` declaration at the end of the file, exactly:
    `#[cfg(test)]` / `#[path = "closure/supersede_tests.rs"]` / `mod supersede_tests;`.
- `src/server/reader_apply/closure/journal.rs`: only the transition arms in `load`.
- `src/server/reader_apply/closure/supersede_tests.rs` (NEW): all new tests. Reuse helpers from `closure_tests.rs` or
  `replay_tests.rs` through `super::` paths; if a helper is private, copy what you need locally.
- `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-k3-supersede.md` (NEW): the design as built, plus
  your evidence.

## Tests (write them first; record a behavioural red, not a compile error)

- **Supersede after A advances.**
  - Exactly one new index entry, chained after the old one (`previous` is the digest of the old last entry).
  - `checkpoint()` and `plan_digest()` change, and `route().generation` is the new A.
  - Every hold is still held; none is created or released. Count the port calls.
- **Finish after supersede.** `finish` from the superseded `ParentHeld` reaches Closed.
  `ResolvedClosure::prepared_checkpoint()` is the superseding Prepared's digest, and `plan_digest()` equals the
  superseding `ParentHeld::plan_digest()`.
- **Restart.** After a supersede, `resume` returns `Prepared` with the newest checkpoint, and `finish` from it reaches
  Closed. Two consecutive supersedes load and finish.
- **Refusals.** Each leaves the index unchanged and every hold held:
  - A unchanged;
  - A lower;
  - inventory changed;
  - binding changed;
  - pins or kind changed;
  - a stale `ParentHeld` (two supersedes from the same original);
  - after Drained;
  - owner fence moved.
- **Forged chains.** `load` refuses a Prepared → Prepared that changes the inventory, holds, pins, kind, serving or
  drain, or whose generation does not increase.
- **No readers.** The same supersede and finish with `NoReadersRequired`.

## Mutants (each in a temporary source copy OUTSIDE the checkout; explicitly authorized and required)

Each mutant must compile and be killed by a named test (exit 101, `test result: FAILED`). A compile error is not a
kill. Restore the pristine copy between mutants.

- M1: `>` to `>=` on the generation in `supersede`.
- M2: the same change in `load`.
- M3: drop the inventory equality in `supersede`.
- M4: in `load`, compare only the route generation.
- M5: a superseding Prepared does not move `history.prepared`.
- M6: drop the stale-checkpoint check of step 1.
- M7: drop the pins/kind equality.
- M8: drop the `require_held` after the checkpoint.

Put a table in the evidence doc: mutant, diff, killing test, observed result line.

## Required checks (all must actually run; build output outside the checkout)

- `cargo fmt --all -- --check`
- `cargo clippy --locked --features server --lib --tests -- -D warnings`
- `cargo test --locked --features server --lib -- server::reader_apply server::failover_suffix`
- `cargo test --locked --features server --lib`

Record the exact counts. Report honestly anything not run. Do not commit, push or switch branches.
