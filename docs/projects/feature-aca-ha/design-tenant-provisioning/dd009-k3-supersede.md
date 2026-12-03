# DD-009 CR-E3-1: superseding a Prepared K3 plan

## Design as built

`ParentHeld::supersede(self, port, index, sets, verified)` consumes the current
Prepared capability and returns its successor. It first loads the fenced index
and requires both the indexed receipt and checkpoint digest to match the
capability, using the same check as `finish`. A stale capability, including one
whose history has reached Drained, cannot append another checkpoint.

The fresh plan must have the identical lifecycle binding, pass plan validation
and authority authentication, retain the exact inventory, and strictly increase
the route generation. All other route fields come from that fresh plan.
Re-enumerated raw pins and the recomputed closure kind must equal the existing
receipt. Kind is deterministic from the binding, inventory and pins; an
independent kind change with those inputs fixed is not a valid receipt.

Every old and replacement hold is read back before and after the new checkpoint.
Supersede calls neither `hold` nor `release`. Only the receipt's plan changes:
the existing Prepared phase, empty serving proof, initial drain proof, pins,
kind and holds are retained. The loaded Prepared receipt has already validated
those initial proof values. Hold validation and source rechecks precede the
immutable checkpoint and chained index append. The returned capability retains
the owner and names the new checkpoint.

`journal::load` now admits Prepared -> Prepared only when replacing the prior
receipt's route produces the entire new receipt and the generation strictly
increases. It advances `history.prepared` on every such transition. The existing
Prepared -> Drained transition consequently checks against the newest plan.
Multiple supersedes load normally. No change was needed to `reresolve`:
its existing `history.prepared` lookup makes
`ResolvedClosure::prepared_checkpoint()` name the newest Prepared checkpoint.

This applies to both Handoff and v2 absent-authority NoReadersRequired closures.
There are no schema, wire, port-trait, error-code or driver changes. The production
`ClosureReplayPort` adapter remains the separate E7 integration.

## Regression evidence

Tests were written before the implementation. The first test constructed a
valid route-only successor using the existing checkpoint API, then attempted to
load it. Before the transition change,
`superseding_prepared_chain_loads_the_newest_checkpoint` compiled and failed with
`Invalid("checkpoint transition")`, exit 101:

```text
test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 3542 filtered out; finished in 0.04s
```

All new tests live in `closure/supersede_tests.rs`, reusing the existing fixture
through `super::tests`. A local forwarding port counts every hold/release call
and records hold readbacks on each side of the append. Its index wrapper keeps
the original index readable when the live plan's binding changes, ensuring that
the lifecycle-binding refusal itself is exercised.

The ten tests cover the exact single-entry append and predecessor digest;
unchanged hold contents and zero hold/release calls during supersede; changed
route, checkpoint and plan digest; direct finish and restart with one and two
supersedes; the newest Prepared/plan through Closed and Closed restart; unchanged
or lower generation; changed inventory, binding and pins; stale capabilities;
Drained history; moved owner fence; and missing old or replacement holds both
before and during checkpoint publication. Forged-chain cases separately cover
inventory, holds, pins, kind, serving, drain, equal generation and lower
generation. The absent-authority case supersedes, restarts and finishes without
calling K2b enrollment.

The forged inventory and pin cases are independently valid Prepared receipts,
so they exercise cross-checkpoint equality rather than relying on receipt
decoding to reject the payload. Invalid hold, kind, serving and drain changes
are rejected by receipt validation before transition acceptance.

## Required checks

Run on Windows on 2026-12-03 with rustc 1.99.1 and cargo 1.99.1. Every Cargo
build used `CARGO_TARGET_DIR=%TEMP%\dd009-k3-585b-target`, outside the checkout.

| Command | Observed result |
|---|---|
| `cargo fmt --all -- --check` | Exit 0; no formatting differences. |
| `cargo clippy --locked --features server --lib --tests -- -D warnings` | Exit 0; no warnings or errors. |
| `cargo test --locked --features server --lib -- server::reader_apply server::failover_suffix` | Exit 0; 162 passed, 0 failed, 0 ignored, 0 measured, 3390 filtered out. |
| `cargo test --locked --features server --lib` | Exit 0; 3542 passed, 0 failed, 10 ignored, 0 measured, 0 filtered out. |
| `cargo test --locked --features server --lib -- server::reader_apply::closure::supersede_tests` | Exit 0; 10 passed, 0 failed, 0 ignored, 0 measured, 3542 filtered out. |

No required check was omitted. The full command retained the repository's ten
ignored tests: three timing/profile benchmarks, MEAS-003, the Azurite endpoint
test, a group-commit benchmark, the group-commit subprocess fixture, and three
MEAS-006 probes/document jobs. They were not separately forced with `--ignored`;
the subprocess fixture is invoked by its parent test.

## Mutation evidence

Each mutation ran alone in the explicitly authorized temporary source copy
`%TEMP%\dd009-k3-585b-mutant`, never in the checkout. Both source files were
restored from pristine in-memory copies before every mutant and after the run.
Each named test ran with:

```text
cargo test --locked --features server --lib -- server::reader_apply::closure::supersede_tests::<test> --exact
```

All eight mutants compiled, executed their named test, and exited 101. No
compilation error is counted as a kill. Test names below share the prefix
`server::reader_apply::closure::supersede_tests::`.

| Mutant | Diff | Killing test | Observed result line |
|---|---|---|---|
| M1 | In `supersede`, route generation `>` -> `>=`. | `supersede_refuses_unchanged_or_lower_generation` | `test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 3551 filtered out; finished in 0.04s` |
| M2 | In `load`, route generation `>` -> `>=`. | `forged_prepared_chains_refuse_non_route_changes` | `test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 3551 filtered out; finished in 0.22s` |
| M3 | In `supersede`, remove inventory equality from `superseding`. | `supersede_refuses_inventory_binding_and_pin_changes` | `test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 3551 filtered out; finished in 0.04s` |
| M4 | In `load`, remove whole-receipt equality, comparing only route generation. | `forged_prepared_chains_refuse_non_route_changes` | `test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 3551 filtered out; finished in 0.04s` |
| M5 | Remove the superseding transition's `history.prepared` assignment. | `superseding_prepared_chain_loads_the_newest_checkpoint` | `test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 3551 filtered out; finished in 0.04s` |
| M6 | Remove `supersede`'s stale digest/receipt check. | `supersede_refuses_stale_prepared_and_moved_owner` | `test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 3551 filtered out; finished in 0.05s` |
| M7 | Remove `supersede`'s pins/kind equality guard. | `supersede_refuses_inventory_binding_and_pin_changes` | `test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 3551 filtered out; finished in 0.15s` |
| M8 | Remove the post-checkpoint `require_held` loop. | `supersede_requires_every_hold_before_and_after_checkpoint` | `test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 3551 filtered out; finished in 0.07s` |

M7 is killed by the required early `Changed("superseding plan")` refusal:
without that guard the later source check reports `Changed("raw pins")`.
The retained receipt also prevents silently adopting changed pins.

## Needed outside scope

None for CR-E3-1. Wiring the existing driver port to this method remains E7's
production-adapter work, as specified by the freeze.
