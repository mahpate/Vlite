# DD-009 E7 lane K round 4: the ABSENT plan is WP-B1's approved-empty inventory (decision 40, amendment 1)

## Read first

- `pool-briefs/dd009-decision-40a.md`: decision 40, amendment 1. It is AUTHORITATIVE for this round.
- `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-e7-k.md` § "Round 3: the ABSENT plan", which is what you are correcting.
- `pool-briefs/dd009-decisions-39-40.md`, for context only. Decision 40's K3-F1 descent rule is WITHDRAWN. K3-F2 (cache) and K3-F3 (corruption) are DEFERRED to a later Handoff round: do not implement them.
- `pool-briefs/dd009-e7-lane-k3-mut-new.md` and `pool-briefs/dd009-e7-lane-k3-mut-regress.md`: the round-3 mutant definitions, used in section 6.

**Your base** is the K3 replay 0e5676b3 merged onto batch 43. It contains WP-B1's real verifier: `src/server/tenant_provisioning/seed/no_readers_authorization.rs`, `verify_no_readers_authorization`, lines ~944-997.

## The defect (verified by the coordinator and S5)

- **WP-B1** (`no_readers_authorization.rs` ~984-995) refuses `Code::Configuration` unless all of these hold:
  - the plan's `inventory.configuration_sha256` equals WP-B1's approval digest;
  - `desired == 0`;
  - `old`, `successors`, `current`, `replacement`, `inflight` and `restores` are all empty;
  - `route.readers` is empty.
- **B's production authorizer calls that verifier with K's plan on every K3 call.**
- **Round 3's ABSENT `plan()`** (`reader_apply/closure/production.rs` ~398-418) puts the authority base in `current` and the head in `replacement`.
- **`authenticate`** (`reader_apply/closure.rs` ~989-1018) requires K1's anchor and the current head in `replacement`, and the base in `current`.
- **The consequence:** no ABSENT plan can ever authenticate, so `begin` never reaches Prepared and the route is never published.
- **Why round 3's tests passed:** their fake authorizer skipped WP-B1's inventory predicate.

## 1. ABSENT `plan()` returns the approved-empty inventory

| Field | Value |
|---|---|
| `binding` | unchanged |
| `inventory.revision`, `inventory.configuration_sha256` | from `AbsentPlanInputs::roster()` |
| `desired` | 0 |
| `old`, `successors`, `current`, `replacement`, `inflight`, `restores`, `writer_roots` | empty |
| `route` | `{ generation, sha256: control_state::route_digest(&target_route(startup)), readers: [], binding_generation }` |

- The `generation` rule is unchanged from round 3: the checkpoint's generation unless replanning; otherwise `control_generation() + 1`, strictly above the checkpoint's.
- ABSENT `plan()` performs **no** `read_authority()` and **no** `closure()` call.
- `validate_plan` and `kind()` still run.

## 2. `authenticate` (`reader_apply/closure.rs`)

- **Unchanged:**
  - the K1 binding check before the `match`;
  - the `ReaderEnrollment` arm;
  - the ABSENT digest and ETag check;
  - `verify_no_readers_authorization`;
  - the `target_sha256` and `configuration_sha256` comparisons.
- **Restructure:** the anchor, base, current-head and successors tail runs **only** for `ReaderEnrollment`.
- **ABSENT:** after its existing checks, require `inventory.current` and `inventory.replacement` to be empty, and refuse `Invalid` otherwise. You may also require the other lists and `route.readers` to be empty; this is K's own defence, independent of WP-B1.

## 3. ABSENT `hold()` and `closure()` refuse

- Both refuse with `Invalid("an ABSENT plan names no closure")`.
- With an empty inventory, every ABSENT path that used to take, read or release a hold or closure must become a no-op, never an error. These paths include `begin`, `finish`, `resume`, `supersede`, `check_sources` and `failover_suffix/closure_adapter.rs`.
- List each changed call site in the doc with file:line.
- The closure adapter's ABSENT result keeps its type, and states that there are no readers.
- `ha_head_objects` and `src/server/cloud_backup/archive.rs` stay untouched.

## 4. K3-F1 resolved by construction: tests

- **Red first, on this base.** The section 5 composition test fails. Record the exact error (WP-B1 `Configuration`, or `Invalid("missing anchor closure")`).
- **The authority head advances between `begin` and `finish`** (the successor appends):
  - `finish` reaches Closed;
  - the plan stays byte-identical;
  - `resume` works after appends;
  - `supersede` after appends strictly increases A and keeps the inventory empty.
- **A write between K1 and `begin`** no longer yields "missing anchor closure".

## 5. Positive composition through WP-B1's REAL verifier

- **Where the test lives.** Create `src/server/tenant_provisioning/seed/no_readers_authorization_k4_tests.rs`. Mount it as a child of WP-B1's test module by appending exactly these two lines at the END of `src/server/tenant_provisioning/seed/no_readers_authorization_tests.rs`, and change nothing else in that file:

  ```rust
  #[path = "no_readers_authorization_k4_tests.rs"]
  mod k4_composition;
  ```

  A concurrent lane owns that file.
- **What the child module can reach.** It sees its ancestors' private items, via `super::` and `super::super::`:
  - `Env`;
  - `run`;
  - `load`;
  - `successor`;
  - `absent_plan`;
  - `read`;
  - `RetainedAuthorization`;
  - `ResolvedSeedOrigin::for_test`.
- **The test authorizer.** It implements `NoReadersAuthorizer`. On each call it runs WP-B1's `verify_no_readers_authorization(origin, retained, verified, plan)` on **K's actual plan**, and on success returns `VerifiedNoReaders::for_test(..)`. The C4 half is lane B's; B round 3 composes the real C4.
- **What it drives.** K's production `Backend` (`with_no_readers`) over the env's sets, with a test `AbsentPlanInputs` whose `roster()` returns `AbsentRoster::new(<WP-B1's approval digest>, <revision>)`.
  - It runs `begin` → Prepared → `finish` → Closed.
  - Assert that WP-B1 accepted on every call.
  - Assert that the plan it saw is byte-identical across calls.
- **Visibility.** If a K entry point the test needs is not reachable from `tenant_provisioning`, widen it to `pub(in crate::server)`. Make no other export change.
- **Negative.** The round-3 plan shape (base in `current`, or head in `replacement`) is refused with WP-B1's `Code::Configuration` through this authorizer.

## 6. Mutants: execute all of them

External scratch is explicitly authorized: use ONE external copy and ONE external `CARGO_TARGET_DIR`, both outside the checkout. Restore and SHA-check after each mutant.

**Selector:**

```
cargo test --locked --features server --lib -- reader_apply::closure closure_adapter cloud_backup::archive no_readers_authorization
```

If a mutant survives, also run it with `--features "server ha-fault-barriers"`.

| ID | Fault |
|---|---|
| K4-1 | ABSENT `plan()` puts the base closure back in `current` |
| K4-2 | ABSENT `plan()` puts the head closure back in `replacement` |
| K4-3 | the anchor check is re-applied to ABSENT |
| K4-4 | `authenticate`'s ABSENT empty-lists check is dropped |
| K4-5 | ABSENT `hold()` returns Ok |
| K4-6 | ABSENT `closure()` returns a closure |
| K4-7 | ABSENT `plan()` reads the authority again and fails when the head moved |
| re-run | every mutant in the two k3-mut briefs whose target code still exists after your change |

- **K4-4** must be killed by a K-side test whose authorizer accepts any plan and that feeds a non-empty ABSENT plan, for example a journaled or checkpointed one, expecting `Invalid`. The section 5 negative separately shows that WP-B1 refuses the same plan.
- **Re-run row:** mark every mutant whose target was removed N/A, citing the removed code's file:line.

Record for each mutant: the exact edit, whether it compiled, the counts, and the killing test with its first assertion. A survivor needs a reason or a new killing test.

## Scope (literal: no other file may change, not even untracked copies inside the checkout)

- `src/server/reader_apply/closure.rs`
- `src/server/reader_apply/closure/production.rs`
- `src/server/reader_apply/closure/production_tests.rs`
- `src/server/reader_apply/closure/authority_tests.rs`, `supersede_tests.rs`, `replay_tests.rs`, `src/server/reader_apply/closure_tests.rs`: only to move ABSENT expectations to decision 40a.
- `src/server/failover_suffix/closure_adapter.rs`
- `src/server/tenant_provisioning/seed/no_readers_authorization_k4_tests.rs` (new)
- `src/server/tenant_provisioning/seed/no_readers_authorization_tests.rs`: append-only, exactly the two lines above.
- `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-e7-k.md`: append "Round 4".

Do not touch WP-B1's production code, `archive.rs`, lane B, any CI file or `dd009-e7-scope.md`. S5 updates amendment 3's text.

## Checks

- `cargo fmt --all -- --check`;
- `cargo clippy --workspace --all-targets --all-features -- -D warnings`;
- the section 6 selector under both `server` and `server ha-fault-barriers`;
- the full `--features server --lib`;
- `python tests/api_reference.py`.

Anything not run is NOT RUN. Gates stay NOT PASSED.
