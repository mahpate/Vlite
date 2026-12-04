# DD-009 E7 lane K round 3: mutant campaign, part 2 (regression re-runs)

You are running a mutation campaign. Your only writable output is the report file the pool assigns (`reports/<plan>/<task>.md`). **Do not modify, create or delete any file inside this checkout.**

**External scratch is explicitly authorized and required.** Do not do this work inside the checkout:
- Create ONE external copy of this checkout, outside the checkout directory. For example, `git worktree add --detach <TEMP>\k3-reg HEAD`, or a plain file copy.
- Use ONE external `CARGO_TARGET_DIR`, also outside the checkout.
- Apply mutants one at a time.
- After each mutant, restore the original bytes. Check each edited file's SHA-256 against its pristine value before the next mutant.
- At the end, delete the copy and the target directory.
- Use `CARGO_INCREMENTAL=0` if disk is tight.

## Code under test

This commit is lane K round 3, the ABSENT plan, in `src/server/reader_apply/closure/production.rs`, `src/server/failover_suffix/closure_adapter.rs` and related files. Rounds 1 and 2 killed the mutants below on earlier code. Round 3 changed that code, so they must be re-run against this final code.

Their exact transformations are in `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-e7-k.md`:
- **K1–K10:** § "Mutants" → "Exact mutation transformations";
- **KS1–KS7:** § "Round 2: the B-to-K seam" → "Round 2 mutation transformations".

Both tables name the expected killers. Apply each transformation to its equivalent site in the current code. If the original site moved or was rewritten, adapt the edit so it injects the same fault, and record the exact before and after lines with file:line. If a fault is no longer expressible, because its code was deleted or the behaviour no longer exists, record `retired`, with the reason and evidence.

## Commands

Run these in the external copy.
- **Pristine baseline first:** `cargo test --locked --features server --lib -- reader_apply::closure closure_adapter`. Record the counts; it must pass.
- **Each mutant:** run the same selector and record:
  - whether it compiled;
  - the passed, failed and ignored counts;
  - each failing test's name and its first assertion or panic message.
- **If a mutant survives**, also run the selector with `--features "server ha-fault-barriers"` before declaring it survived.
- A mutant is **KILLED** only if it compiles and a test fails behaviourally.
- A compile failure is `build-failed (invalid mutant)`. Redesign it once and record both attempts.

## Mutants

KS1, KS2, KS3, KS4, KS5, KS6, KS7, K1, K2, K3, K4, K5, K6, K7, K8, K9 and K10: 17 rows, defined by the lane doc tables named above.

## Report

- **Table columns:** ID; file:line; the exact edit; compiled?; counts; the killing tests and their first assertion; the outcome (`killed`, `survived` or `retired`).
- **Summary line:** `K3 part 2: X/17 killed, R retired, S survived`. For each survivor, give your reasoning.
- **Honesty:** never claim a run you did not execute; anything not executed is NOT RUN. Gates stay NOT PASSED.
