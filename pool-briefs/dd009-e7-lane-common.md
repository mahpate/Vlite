# DD-009 E7 lanes: common pool brief

This file governs every E7 lane task (R, K, G, S, B, V). Each task's own prompt names its lane, its packet section and its literal write scope. Where this file and the task prompt differ, the task prompt wins. Where either differs from `dd009-e7-scope.md`, stop and report: do not choose.

## Sources (all at your base)

- **The design:** `pool-briefs/dd009-e7-design-report.md`, a verbatim copy of pool report `81399d40:reports/d63743b70af54e6fb28b90532fc22137/ed5b4164893249a5ac585eac5cddc88c.md`. Read sections 1-3, your lane's packet in section 4, section 5 (D9), section 6 (the ACA-first minimum) and section 7's "Validation interleaving".
- **The frozen scope:** `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-e7-scope.md` (S5's item 0). It records:
  - each lane's exclusive files and hunks;
  - the cross-lane signatures, which are refusing stubs today;
  - the D9 acceptance types.

  Implement against these signatures exactly. If you need a changed or new cross-lane signature, do not edit it. Add it to your lane doc under "Requested interface changes", with the reason, and implement only what the frozen signature allows.
- **The PRD** (`docs/projects/feature-aca-ha/design-tenant-provisioning/design-tenant-provisioning.prd.md`):
  - decision 30, D1-D10, the slice E rulings;
  - decision 32(b), C1-C6;
  - decision 33, on ACA: no closure source, the suffix stays Pending, and custody is held;
  - decision 34, E7 as adopted, including (c) the D9 acceptance interface and (d) C4 for the S8 RG only;
  - decision 35, which amends 34(d). C4 is "no *legitimate* reader-capable credential without retained materialization". The D9 wire is the 879c99a7 report's section 6.1, and C4 arrives as harness packets. The product never calls ARM.
- **The C4/D9 contract design:** `pool-briefs/dd009-c4-design-report.md`, a verbatim copy of pool report `0194c335:reports/879c99a72a8344ca92d0c1997174c889/915b18e2a2624108a82b6514ef7fabf2.md`. Where it differs from decision 35, decision 35 wins: the predicate is renamed, there is no `SignedC4`, and bypass principals are enumerated rather than refused.

## Non-negotiable rules

1. **Fail closed.** Unknown, unreadable, changed or unsupported means Pending or a refusal, never success. No dummy success component, no `rounds = []`, no fabricated receipt, enrollment, closure or qualification. Never derive closure from ARM GET/LIST, logs, replica absence, desired zero, a higher epoch or elapsed time.
2. **D2.** Every acting effect you implement linearizes takeover at that resource's own conditional head, using the version read *before* the final owner check. Your tests include the paused-after-final-owner-check interleaving at the real backend: old A pauses, B's takeover reads back, A is released, A's commit is rejected, and nothing later takes effect. A fake that only re-runs an in-memory owner check is not D2 evidence.
3. **No production enablement.** Production still constructs `Unqualified` until S5's item 8. Do not change `admin.rs` or `transfer.rs` construction, and add no flag, env var or default that qualifies anything.
4. **No new crates or dependencies,** no Azure calls, no network beyond the repository's existing Azurite-based tests, and no change to persisted v1 encodings or their goldens. Any persisted schema addition is optional and omitted for legacy records, and the legacy bytes stay byte-identical: prove it with a test.
5. **Exclusive scope.** Write only your task's literal write scopes. Build outside the checkout: set `CARGO_TARGET_DIR` to a directory outside the repository. Mutation copies live outside the checkout. Do not merge other branches. **External scratch is authorized and expected:** build targets, `git archive` copies for mutants, and temporary data live outside the checkout (under `%TEMP%` or a task-specific external root). "Work only inside this checkout" governs repository changes, not scratch; it never excuses skipping the mutant protocol.
6. **One target directory per checkout or copy.** Never share a `CARGO_TARGET_DIR` between two checkouts or copies. Cargo hashes paths relative to the workspace root, so it can silently run another copy's newer build. That has already happened once in this project. After every mutant edit and every restore, confirm that cargo actually recompiled (a `Compiling vlite` line) before you record a result.

## Process (every lane)

1. **Red first.** Item 0's refusing scaffold compiles. Write your packet's red-first tests (report section 4.x, the "Red-first tests" list) against it, and record the behavioral RED: the test names and failure messages. A compile error is not a red.
2. **Implement to green**, keeping each method's documented fail-closed behavior from the report's section 3 tables.
3. **Validate.** Run all of these and report every count:
   - `cargo fmt --all -- --check`;
   - `cargo clippy --locked --workspace --all-targets --all-features -- -D warnings`;
   - your targeted selectors with `--features server` and, where your code is under `ha-fault-barriers`, also `--features "server ha-fault-barriers"`;
   - the full library with `cargo test --locked --features server --lib --no-fail-fast`;
   - `python tests/api_reference.py`;
   - `pwsh -NoProfile -File deploy/azure-container-apps/ha/s8-scenarios.test.ps1`, which drift-guards some Rust source shapes.

   A pre-existing flaky failure (for example `gateway_checks_epoch_before_stream` under CPU load) must be shown to pass in isolation, and must be in a file you did not touch.
4. **Mutants.** Every mutant your packet names must compile and be killed behaviorally by a named test. Run each in an isolated copy outside the checkout, restoring the pristine file between runs. A survivor gets a killing test, or a written equivalence argument checked against the code.
5. **Lane doc:** `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-e7-<lane>.md`. It covers:
   - what you implemented, mapped to the report's packet;
   - the red evidence;
   - the green counts;
   - the mutant table;
   - "Requested interface changes", if any;
   - the residuals, and what you did not run.

   Mark anything not executed as NOT RUN. Gates stay NOT PASSED.
6. **Commit** as `DD-009 E7 <lane>: <summary>`, then stop.
