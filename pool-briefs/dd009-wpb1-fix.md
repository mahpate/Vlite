# DD-009 WP-B1 fix round: F1 plus R2-R6 (pool brief)

This is one task of kind=code. Its base is this brief's commit: `mahpate-ha-wpb1` = `61eb9eeeee493732bc0d8c1b72f9c9290b816bc7` (WP-B1, replayed onto HA `8c422bb1`) plus files under `pool-briefs/`. Do not modify anything under `pool-briefs/`.

## Why

WP-B1 is the C1 seed ABSENT approval of PRD decision 32(b). It is implemented at the base but cannot land yet.
- Pool review 28357fb0 found F1, rated High.
- The facade owner (S5) confirmed F1, found a second vector, and specified the fix plus four more required changes.

**The owner review is the binding specification:** `pool-briefs/dd009-wpb1-owner-review.md`. Implement it exactly, as written.

Read first:
- `pool-briefs/dd009-wpb1-owner-review.md`, all of it:
  - D-F1 items 1-4;
  - R2, R3, R4, R5 and R6;
  - "Process and evidence";
  - notes N2 and N4.
- `pool-briefs/dd009-wpb1-review-28357fb0.md`: F1, plus its reproduction test `review_racing_legacy_seed_must_not_be_adopted_on_retry` (section "F1 test"), which T-F1a must contain verbatim. **F2 is not yours:** S2 fixes it in `seed_publication.rs`.
- `pool-briefs/dd009-wpb1-implement.md` (including Amendment 1) and `pool-briefs/dd009-wpb1-design.md`: the original WP-B1 brief and design.
- Code at your base:
  - `src/server/tenant_provisioning/seed/no_readers_authorization.rs` and its `_tests.rs`;
  - `seed/bootstrap.rs` and `seed/bootstrap_tests.rs`;
  - the `SeedPublication` block in `src/server/tenant_provisioning.rs`;
  - read only: the engine `seed()` in `seed.rs`, and `Sets::owner`, `Sets::list` and `list_page` in `cloud_backup.rs`.

## What to change

These are exactly the owner review's required changes:
1. **D-F1.**
   - The private approved namespace `S' = {staging}/{seed_id}.seed-absent-v1/`, used for the engine database, the engine receipt and the local `/2` receipt.
   - The ownership step on every invocation, with its symlink and non-directory refusals and the `create_dir` + `sync_directory` order.
   - Fresh admission requires `S'` absent.
   - The shared pristine check.
2. **R2.** Pristine also requires:
   - no owner;
   - no sets or tombstones;
   - nothing under `{A}reader-pins/` or `{A}writer-attempts/`;
   - no origin object other than this tenant's exact request.
   - Unknown is Pending; anything present is `LegacyOrigin`, decided before any write.
3. **R3.** The error mapping, as specified.
4. **R4.** One parameterized test over every per-call verifier comparison, asserting the exact codes.
5. **R5.** The three checks before the first write; build the `/2` receipt from `seed_ref.sha256`.
6. **R6.** Move the re-export above the doc comment. An oversized local engine receipt reports `Capacity`.
7. **Docs.**
   - In `dd009-seed-publish.md`:
     - the approved local layout (`S'`);
     - the crash table (resume when `S'` is present, otherwise a post-request pristine check);
     - the F1 race analysis;
     - the R2 precondition;
     - N2 (an orphan request permanently blocks legacy publication on that prefix, with no in-product cleanup);
     - N4 (harnesses must read the CLI's stdout receipt or `S'`, not the top-level local receipt);
     - the new evidence.
   - In `docs/HA-ACA.md`, only the WP-B1 paragraph that begins "For a **fresh** seed only": add one or two sentences on N2 and on the `S'` local layout.

**Frozen.** Do not change any of the following:
- the verifier API that WP-B4 consumes: `ResolvedSeedOrigin`, `RetainedAuthorization`, `VerifiedSeedAbsent`, `load_no_readers_authorization`, `verify_no_readers_authorization`, the visibility of `ResolvedSeedOrigin::from_transfer`, and `unavailable_origin`;
- the hash domains and the wire;
- the legacy `/1` receipt bytes and goldens;
- the engine `seed.rs`;
- the CLI files (`seed_publication.rs`, `writer_authority.rs`).

## Red, green, mutants

- **Red first.** On the unchanged base, add T-F1a, T-F1b, T-F1c, T-F1d, T-R2 (parameterized as the review specifies), T-R3 and T-R5.
  - T-F1d covers the regular-file case on every platform and the symlink case under `#[cfg(unix)]`.
  - Each new test must compile and fail **by assertion**. Commit the tests alone first and record the failing output.
  - Then commit the fix (green).
- **R4** is mutant-qualified: its test passes on the base, and its mutants prove it is load-bearing.
- **Mutants.** Each runs in an isolated copy outside the checkout; record the killing test for each. Argue any equivalent mutant.
  - MF1-1..MF1-4, as the review defines them.
  - R4: one mutant per deleted comparison:
    - binding `writer`, `nonce`, `binding_generation` and `route.binding_generation`;
    - origin-vs-K1 installation, scope, lineage and archive-target digest;
    - inventory `desired != 0`, `old`, `successors`, `current`, `replacement`, `inflight` and `restores`.
  - R2: drop each new pristine check, one at a time (owner, sets/tombstones, reader-pins, writer-attempts, other origin objects).
  - R3: revert each new mapping.
  - R5: drop each pre-write check.
- **Do not re-run M01-M23.** A separate follow-up task replays them on your result.

## Validation (record exact commands and counts in the doc)

Set `CARGO_TARGET_DIR` to a directory outside the checkout. Run:
- `cargo fmt --all -- --check`
- `cargo clippy --locked --workspace --all-targets --all-features -- -D warnings`
- `cargo test --locked --features server --lib -- server::tenant_provisioning::seed`
- `cargo test --locked --features server --lib --no-fail-fast` (the base is 3627 passed)
- `python tests/api_reference.py`, `python tests/release_docs.py`, `python tests/agent_docs.py`, `python tests/content_budget.py`, and `git diff --check`

On a Windows worker, `#[cfg(unix)]` tests are compiled out. Say so; the coordinator runs them on Linux.

## Write scope (exclusive; everything else is forbidden)

- `src/server/tenant_provisioning/seed/no_readers_authorization.rs`
- `src/server/tenant_provisioning/seed/no_readers_authorization_tests.rs`
- `src/server/tenant_provisioning/seed/bootstrap.rs`
- `src/server/tenant_provisioning/seed/bootstrap_tests.rs`
- `src/server/tenant_provisioning.rs`: the `SeedPublication` block and the R6 re-export only
- `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-seed-publish.md`
- `docs/HA-ACA.md`: the one WP-B1 paragraph only

No new dependencies, no Azure or network calls, and no changes to other files' behaviour. If the review's design cannot be implemented as written, do the closest fail-closed thing and record it under a "Deviations" heading in `dd009-seed-publish.md`.
