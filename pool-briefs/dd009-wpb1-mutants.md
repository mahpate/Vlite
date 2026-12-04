# DD-009 WP-B1 mutant campaign on the fix round (report tasks)

## Base and sources (all at your base)

Your base is the WP-B1 fix round, `3387d83350196fe3fc0ba2326931ea2fe3d6b328` (parent `61eb9eee`), plus this brief commit. The code under test is:

- `src/server/tenant_provisioning/seed/no_readers_authorization.rs` and `..._tests.rs`;
- `src/server/tenant_provisioning/seed/bootstrap.rs` and `bootstrap_tests.rs`;
- `src/server/tenant_provisioning.rs` (its seed facade);
- `src/server/writer_authority/seed_publication.rs` and `seed_publication_tests.rs` (the CLI).

Mutant definitions:

- **M01-M23:** the table in `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-seed-publish.md`, section "WP-B1 implementation evidence". Each row names its mutation and the test expected to kill it. M19's boundary qualification is in the text below that table.
- **MF1-1..MF1-4:** `pool-briefs/dd009-wpb1-owner-review.md`, around line 75.
- **R2, R3, R4, R5:** `pool-briefs/dd009-wpb1-fix.md`, section "Red, green, mutants". In summary:
  - **R2:** drop each new pristine check, one at a time: the owner marker, sets and tombstones, reader-pins, writer-attempts, and other origin objects.
  - **R3:** revert each new error mapping, one at a time:
    - `Exists` to `LegacyOrigin`;
    - `Unavailable`/`Unresolved` to `Pending`;
    - status-mapped errors.
  - **R4:** delete each per-call verifier comparison, one at a time (15 in all):
    - the binding's `writer`, `nonce`, `binding_generation` and `route.binding_generation`;
    - origin versus K1: installation, scope, lineage and archive-target digest;
    - the inventory's `desired != 0`, `old`, `successors`, `current`, `replacement`, `inflight` and `restores`.
  - **R5:** drop each pre-write predicate check, one at a time: the target bound, the canonical empty config, and `seed_receipt_digest == seed_ref`.

The fix-round evidence and its stated gaps are in `dd009-seed-publish.md`, sections "WP-B1 owner-review fix evidence (F1, R2-R6)" and "Deviations and remaining qualification".

## Procedure (every task)

1. **Isolated copy.** `git archive` the base into a temporary directory outside the checkout. Set `CARGO_TARGET_DIR` to a directory outside the checkout, used by that copy only: never share a target directory between two checkouts or copies, because cargo can silently run another copy's newer build. Never edit the checkout except for your report.
2. **Pristine baseline.** In the copy, run every selector your mutants use, and record the exact commands and the pass, fail and ignored counts:
   - `cargo test --locked --features server --lib -- server::tenant_provisioning::seed`
   - `cargo test --locked --features server --lib -- server::writer_authority::seed_publication`
   - any narrower named test used below.
3. **One mutant at a time:**
   - Apply the smallest edit that realizes the row's semantics against the *current* code (the code changed in the fix round; locate each site afresh).
   - Record the file, the line and the exact before/after text.
   - Build it and run the expected killer, then the broad selector. Confirm that cargo recompiled (a `Compiling vlite` line) before you record a result.
   - Classify it:
     - **killed**: a named test fails by assertion or explicit refusal, not by a compile error;
     - **survived**;
     - **not applicable**: the site no longer exists, which needs a code-cited explanation.
   - Restore the pristine bytes, and confirm them with a hash comparison, before the next mutant.
4. **Survivors.** For each survivor, give either:
   - a concrete killing test (name, setup and assertion; do not add it to the code); or
   - an equivalence argument checked against the cited code.
5. **No fabrication.** Anything not executed is marked NOT RUN, with the reason. Unix-only (`#[cfg(unix)]`) tests cannot run on Windows: list them as NOT RUN (Linux required).
6. **Clean up.** Remove the temporary copies. Your report is the only file that changes.

## Report format

- The base SHA.
- The baseline commands and counts.
- A table: ID, file:line, edit (before -> after), killer expected, killer observed, outcome, and notes.
- The survivors, each with its killing-test proposal or equivalence argument.
- NOT RUN items.
- A one-paragraph verdict: every mutant killed, or exactly which are not.
