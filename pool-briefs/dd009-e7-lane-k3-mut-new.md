# DD-009 E7 lane K round 3: mutant campaign, part 1 (new round-3 mutants)

You are running a mutation campaign. Your only writable output is the report file the pool assigns (`reports/<plan>/<task>.md`). **Do not modify, create or delete any file inside this checkout.**

**External scratch is explicitly authorized and required.** Do not do this work inside the checkout:
- Create ONE external copy of this checkout, outside the checkout directory. For example, `git worktree add --detach <TEMP>\k3-mut HEAD`, or a plain file copy.
- Use ONE external `CARGO_TARGET_DIR`, also outside the checkout.
- Apply mutants one at a time.
- After each mutant, restore the original bytes. Check each edited file's SHA-256 against its pristine value before the next mutant.
- At the end, delete the copy and the target directory.
- Use `CARGO_INCREMENTAL=0` if disk is tight.

## Code under test

This commit is lane K round 3, the ABSENT plan. Read `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-e7-k.md` § "Round 3: the ABSENT plan", especially "Mutation coverage and unexecuted runs". It names the expected killing test for each mutant. The round-3 brief is `pool-briefs/dd009-e7-lane-k3.md` (§ "Tests and mutants").

The files are:
- `src/server/reader_apply/closure/production.rs` (P);
- `src/server/reader_apply/closure/production_tests.rs`;
- `src/server/failover_suffix/closure_adapter.rs` (E);
- `src/server/reader_apply/closure.rs`;
- `src/server/cloud_backup/archive.rs`, whose `impl Sets` block holds `ha_head_objects`.

## Commands

Run these in the external copy.
- **Pristine baseline first:** `cargo test --locked --features server --lib -- reader_apply::closure closure_adapter cloud_backup::archive`. Record the counts; it must pass.
- **Each mutant:** run the same selector and record:
  - whether it compiled (`Compiling vlite` appeared);
  - the passed, failed and ignored counts;
  - each failing test's name and its first assertion or panic message.
- **If a mutant survives**, also run the selector with `--features "server ha-fault-barriers"` before declaring it survived.
- A mutant is **KILLED** only if it compiles and a test fails behaviourally.
- A compile failure is `build-failed (invalid mutant)`. Redesign that mutant once with an equivalent compiling edit and record both attempts.

## Mutants

Design one minimal, compiling source edit per row that realises the stated fault. Record the exact before and after lines, with file:line.

| ID | Fault to inject | Expected killer (lane doc) |
|---|---|---|
| KA1 | A is `control_generation()+1` even when a checkpoint exists | `absent_plan_uses_checkpoint_a` |
| KA2 | `supersede` reuses the checkpointed A instead of advancing it by one | `absent_binding_carries_exact_startup` |
| KA3 | `route.sha256` comes from `live_route()` instead of `target_route(startup)` | `absent_plan_uses_checkpoint_a` |
| KA4 | `binding_generation` is taken from L or A | `absent_plan_uses_checkpoint_a` |
| KA5 | the startup is ignored, so a changed startup within a run is accepted | `absent_inputs_fail_closed_without_startup`, `absent_binding_carries_exact_startup` |
| KA6 | base and head are swapped between `current` and `replacement` (KA6a), or one is omitted (KA6b) | `absent_plan_uses_checkpoint_a` |
| KA7 | `configuration_sha256` or `revision` does not come from `roster()` | `absent_plan_uses_checkpoint_a` |
| KA8 | `plan()` serves `ReaderEnrollment` from the absent inputs | `reader_enrollment_never_uses_absent_inputs` |
| KA9 | `closure(head)` serves `ReaderEnrollment` | `reader_enrollment_never_uses_absent_inputs` |
| KA10 | `ha_head_objects` omits the index (KA10a), or one checkpoint's bundle (KA10b) | `enumerated_archive_objects_restore_completely` |
| KA11 | an archive object's SHA-256 is not checked in `ha_head_objects` | `archive_object_digests_and_etag_read_bound` |
| KA12 | `route()` returns the target route instead of the live one | `absent_plan_uses_checkpoint_a` |
| KA13 | the read bound in `ha_head_objects` is removed (unbounded `get`) | `absent_run_reads_each_archive_payload` |
| KF1a | the pin page budget is removed | `pin_paging_accepts_empty` |
| KF1b | the repeated-marker check is removed | `pin_paging_accepts_empty` |
| KF1c | an empty page with a continuation marker is refused again | `pin_paging_accepts_empty` |
| KF2a | `supersede` or `finish` acts under the adapter's installed owner, not `held.owner()` | `held_owner_not_last_installed_owner` |

## Report

- **Table columns:** ID; file:line; the exact edit; compiled?; counts; the killing tests and their first assertion; the outcome.
- **Summary line:** `K3 part 1: X/N killed`, listing every survivor with your reasoning. Is it equivalent? If not, which test is missing?
- **Honesty:** never claim a run you did not execute; anything not executed is NOT RUN. Gates stay NOT PASSED.
