# DD-009 slice E5 v2: the ordered suffix driver (pool code task, ONE task; scratch brief, never merged)

Repository: mahpate/Vlite. Base: this scratch commit, which is S5 `5ed51f9e` (the E5 v2 freeze) plus this brief.

S5 `5ed51f9e` holds:
- E0;
- E1 `e881bc10`;
- E2;
- E4 `5c2e2672` (`Snapshot::transfer_route`);
- K3 E3/E3';
- the frozen E5 contract.

## What is normative

Implement exactly the frozen E5 contract in `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-s5-prefix.md`, section "Slice E0". Two blocks there are normative:

- the block "**E5 (pool)**": identifiers, parameter lists, the step/event table, the route rules, the no-reader rules (decision 32), the cancellation rules (D5) and the additive edits;
- the bullet "**E5 v2: the owner's amendments after pool run `c94b24c3` stopped on three gaps (frozen)**", covering G1 `RouteTarget`/`RoutePort::target`, G2 `ResolvedClosure::{route, plan_digest, prepared_checkpoint}` with `History.prepared`, G3 `landed_fixture`, F1 single-flight appends, and the write scope.

**Where they differ, E5 v2 wins.**

Also read:
- E1's evidence `dd009-e1-suffix-journal.md`, its "Decisions for S5" section (which `SuffixEvent`s are settling and which are acting);
- `src/server/failover_suffix/{journal,contract}.rs`;
- `src/server/reader_apply/closure.rs` and `closure/{journal,replay_tests}.rs`;
- `src/server/control_state.rs` (`transfer_route`);
- `src/server/tenant_provisioning/transfer.rs` (`TransferLanded`);
- E1's `failover_suffix/journal_tests.rs` (`Lab::build`, lines 31-114, which the fixture reuses).

## Step 0: replay the additive edits FIRST

1. Fetch and cherry-pick `31800ef0040ca71cf20c92ec7c26d9e2ee6ad758`. It is on branch `copilot/peer/devboxpool/expose-the-frozen-suffix-identity-and-pr-19d135a96e6f454aafb806850af446ac-a1`; use `git fetch origin <that branch>`, then `git cherry-pick -n 31800ef0040ca71cf20c92ec7c26d9e2ee6ad758`.
2. It adds three edits:
   - the `SuffixOwned` re-export in `tenant_provisioning.rs`;
   - `SuffixOwned::identity` in `failover_suffix/journal.rs`;
   - `ParentHeld::{route, checkpoint, plan_digest}` in `reader_apply/closure.rs`.
3. It does NOT compile alone: `driver::IdentityContext` exists only in the doc (E0425 at `journal.rs:77`), and the re-export is an unused import.
4. So declare `IdentityContext` in `driver.rs` exactly as frozen, in the same change. The driver must use every replayed item, because clippy runs with `-D warnings`.

## Exclusive write scope

Every other path is forbidden; a change elsewhere fails the task, and so do untracked files in the checkout.

1. `src/server/failover_suffix/driver.rs`: the implementation (today a declaration stub).
2. `src/server/failover_suffix/driver_tests.rs` (NEW): all E5 tests. Declare it from `driver.rs` with `#[cfg(test)] #[path = "driver_tests.rs"] mod tests;`.
3. `src/server/failover_suffix/journal.rs`: only `SuffixOwned::identity` from the replay, plus private helpers it needs.
4. `src/server/reader_apply/closure.rs`: the replayed `ParentHeld` accessors, plus G2's `ResolvedClosure` fields, accessors and `reresolve` changes.
5. `src/server/reader_apply/closure/journal.rs`: G2's `History.prepared` (set on the `None -> Prepared` transition).
6. `src/server/reader_apply/closure/replay_tests.rs`: G2's test.
7. `src/server/tenant_provisioning.rs`: only the replayed re-export line, plus G3's two lines (`#[cfg(test)]` and `pub(in crate::server) mod landed_fixture;`) on the line after `pub(in crate::server) use transfer::TransferLanded;`.
8. `src/server/tenant_provisioning/landed_fixture.rs` (NEW): G3's fixture, exactly the frozen surface. No `TransferLanded` or `SuffixOwned` constructor of any kind.
9. `src/server/failover_suffix/journal_tests.rs` (optional): only to reuse the fixture.
10. `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-e5-suffix-driver.md` (NEW): your evidence.

Forbidden:
- CR-E3-1 (K3 supersede). Your fakes model both a supersede that answers `PortError::Pending(Changed, "route plan superseded")` and one that returns a fresh chained plan.
- Any production constructor of any port, and any production caller of `run_suffix` or `resolve_completion` (D9).
- New dependencies, `Cargo.toml` edits and new error codes.
- Build output inside the checkout.

## Required behaviour

Tests must prove each item, with all ports faked and recording an effect log.

- **Step order.** Steps 1-11 run in the frozen order (D3):
  - K3 Prepared (step 6) comes strictly before any route publication (step 7);
  - serving, drain and `Closed` (step 8) come after the route;
  - S6 runs per closed round, in roster order (step 9);
  - completion (step 10) is built only from fresh reads compared with their events.
- **G1 (route target).** `RoutePort::target(landed, startup, planned)` is checked in the frozen order before the plan is built:
  1. digest == `planned.sha256`;
  2. tenant;
  3. `epoch == Some(startup.epoch)`;
  4. `binding_generation`.

  Any failure is `Pending(Changed, "route target differs from the reader plan")`: nothing is published and holds are kept. `proof_digest` is the SHA-256 of `serde_json::to_vec(&(startup, admission, prepared))`, exactly as frozen.
- **G2 (restart).** A restart past step 8 rebuilds the same `RoutePlan` from `ResolvedClosure`. It re-verifies `ReaderPlanPrepared` (digest == `prepared_checkpoint`) and `RouteObserved` (A, the route digest and the plan digest) against K3's fresh evidence.
- **F1 (single-flight).** At most one append is in flight. After any append error, the next store operation is `read_suffix_events`:
  - adopt only if the tail is exactly that event under the current identity;
  - otherwise stop with `Unresolved`.

  Never search history for an equal event. Write tests (a) `Fault::After` and (b) `Fault::Before` exactly as frozen.
- **Restart and idempotency.**
  - An event committed under the current identity is re-verified, never appended twice.
  - An event committed under an earlier owner is history; it is re-resolved and appended under the current identity.
  - An effect is never repeated: each step first reads its resource and adopts an applied outcome.
  - Crash at every step boundary and rerun.
- **Pending and errors.** `PortError::Pending` before step 9 returns `SuffixResult::Pending` with nothing appended. `Unresolved` and `Refused` stop the run with no further effect.
- **Publish conflicts.** `control_state_generation_mismatch` from `publish` is never retried at another A: call `supersede`, then publish again. With the Pending supersede fake, the run stays Pending and holds are kept.
- **`RouteBinding`** names the slot's receipt exactly: locator, digest, revision (A in decimal), generation (A), `route_digest`.
- **No readers (decision 32).** Steps 6-8 still run, and `NoReadersRequired` reaches S6. Cover both closure kinds end to end.
- **Cancellation (D5).** Only settling steps run: no handoff, no K3 begin or supersede, no route publication, no S6 commit and no completion. The result is Pending with the slot held.
- **Holds (D2).** Every acting step calls `suffix_holds` and re-reads its resource version just before its final owner check. K3's `Owner` is the SHA-256 of `(operation_id, attempt)` with `owned.fence_generation()`.
- **Completion.** `resolve_completion` is the only maker of `ResolvedSuffixCompletion`. Its digest is the SHA-256 of `serde_json::to_vec(&completion)`. One round and one quarantine per volume. Leave the log in the shape E6 requires: the last `CompletionResolved` is this completion, under the grant's attempt and fence, followed only by `SealPrepared`.

## Evidence required in your doc

Fabricated results are forbidden.

1. **Red first.** Write a compiling, refusal-only scaffold and record the behavioural failures, not compile errors.
2. **Mutants.** Run each in a copy OUTSIDE the checkout, one at a time; each must be killed by a named test:
   - D-M1: Complete on a Pending port;
   - D-M2: an event appended before its effect's readback;
   - D-M3: the route published before K3 is Prepared;
   - D-M4: publish retried at a new A;
   - D-M5: steps 6-8 skipped when desired == 0;
   - D-M6: an acting step under cancellation;
   - D-M7: a current-identity event re-appended;
   - D-M8: an Unresolved effect repeated;
   - D-M9: a completion read trusted from its event;
   - D-M10: the completion omits a volume;
   - D-M11: the digest computed over other bytes;
   - D-M12: `identity` accepts a foreign landed transfer;
   - D-M13: K3's owner is not the current grant's;
   - D-M14: the route target digest check skipped;
   - D-M15: the target epoch check skipped;
   - G2-M1: `plan_digest` computed over another value;
   - G2-M2: `prepared` taken from the newest checkpoint of any phase;
   - F1-M1: the next append made without the re-read;
   - F1-M2: adoption without comparing the tail;
   - F1-M3: stopping even when the tail is the event.
3. **Checks**, all actually run, with build output outside the checkout:
   - `cargo fmt --all -- --check`;
   - `cargo clippy --locked --features server --lib --tests -- -D warnings`;
   - `cargo clippy --locked --features "server ha-fault-barriers" --lib --tests -- -D warnings`;
   - `cargo test --locked --features server --lib -- server::failover server::tenant_provisioning server::reader_apply server::control_state`;
   - the full `cargo test --locked --features server --lib`.

   Report exact counts, and state anything you did not run.
