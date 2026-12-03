# DD-009 seed-publish review fixes B1-B3 (pool brief)

Code work on VLite at this brief's base (batch 31). Read `pool-briefs/rev27-seed-report.md` first. It is an
independent review of the seed-publish facade, `src/server/tenant_provisioning/seed/bootstrap.rs`. It found three
Major defects, B1-B3, each with a failing fixture under "Reproducing the failing fixtures". Its line numbers predate
later commits, so locate code by symbol. Fix all three, add the regressions and record the evidence. The
coordinator's rulings below are frozen.

## Rulings (frozen)

- **B1: refusal precedence.** In `publish`, the `Serving`-with-head-and-no-base recovery branch stays first. After it,
  check `record.base.is_some() || record.head.is_some()` (refuse `seed_publish_base_present`) BEFORE
  `record.writer_id.is_some()` (refuse `seed_publish_claimed`).
  - That swap is the whole change. Afterwards `seed_publish_claimed` means exactly a claimed, headless, base-free
    record, which is what both runbook rows in `docs/HA-ACA.md` already say.
  - Do not edit HA-ACA.md.
- **B2: exact seed binding on recovery.** In `recover`, add these conditions to the refusal predicate (refuse
  `seed_publish_receipt_mismatch`). Use authenticated metadata only; download no payloads.
  1. The HA manifest's `objects` entry with role `ROLE_DATABASE` has `sha256 == seed.database_digest`. The
     upload-time check in `baseline` is the reference.
  2. The head is the unextended seed baseline, as `Sets::publish_ha` builds it:
     - `head.index_sha256.is_none()`;
     - `head.chain_sha256 == seed.database_digest`;
     - `head.sequence == manifest.database.commits`.
  Two flows must still pass unchanged:
  - same-head missing-receipt recovery;
  - publication at E+1 after a headless transfer (`crash_after_claim_requires_headless_transfer_then_resumes_at_next_epoch`
    and `dd009_a_stopped_seed_publish_is_cleared_by_a_headless_transfer_and_published_again`).
- **B3: oversized Published record.** In `src/server/cloud_backup.rs`, change ONLY `Sets::resolve_ha_baseline`, and
  within it only the bounded read of the head's Published record (`self.meta.get(&key, META_MAX)`).
  - Map `StoreError::TooLarge` to `corrupt(..)` (code `cloud_set_corrupt`). The facade's `recovery_error` already
    turns that code into `seed_publish_receipt_mismatch`.
  - Every other `StoreError` keeps its current mapping.
  - Do not change `impl From<StoreError> for ApiError`, `corrupt`, `open_archive_ha_at` or any other function.
  - In the evidence doc, note that `backup_policy.rs`'s two callers now see `cloud_set_corrupt` here, and that their
    existing `cloud_set_corrupt` handling marks the archive `archive_head_unusable`. Do not edit backup_policy.rs.
  - If `open_archive_ha_at`'s manifest read has the same TooLarge misclassification, record it with file:line under
    "Findings outside scope". Do not fix it.

## Exclusive write scope

- `src/server/tenant_provisioning/seed/bootstrap.rs`: only the two refusal checks in `publish` (B1), the predicate in
  `recover` (B2), and any private helper they need.
- `src/server/cloud_backup.rs`: only the body of `resolve_ha_baseline` (B3).
- `src/server/tenant_provisioning/seed/bootstrap_tests.rs`: new tests appended at the end. Do not modify existing
  tests.
- `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-seed-publish.md`: only the admission-order sentence
  (it currently says a writer refuses `seed_publish_claimed` and a base or head `seed_publish_base_present`). Make it
  state the new precedence.
- `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-seed-review-fixes.md` (NEW): your evidence.

Nothing else is in scope. In particular, do not touch:
- `docs/HA-ACA.md`;
- `dd009-s5-prefix.md` (its owner updates its two precedence sentences);
- `backup_policy.rs`;
- any test file other than `bootstrap_tests.rs`.

No dependency, no new error code, no API change.

## Tests (write them first; record a behavioural red, not a compile error)

- **The report's three fixtures.** You may drop the `review_b_` prefix. Each must fail before the fix with the
  report's observed result and pass after it:
  - B1: a live successor with a base refuses `seed_publish_base_present`.
  - B2: recovery rejects a different, valid, empty baseline with `seed_publish_receipt_mismatch`, and no receipt file
    is written.
  - B3: an oversized Published record (1,048,577 bytes) refuses `seed_publish_receipt_mismatch`.
- **B1 companions:**
  - a claimed record with a head, no base and not `Serving` refuses `seed_publish_base_present`;
  - a claimed, headless, base-free record still refuses `seed_publish_claimed`.
- **B2 companions:**
  - an extended head (the same seed database, with `index_sha256` set) is a mismatch;
  - a head whose `sequence` differs from the manifest's commits is a mismatch;
  - legitimate same-head missing-receipt recovery returns a receipt byte-identical to the original.
- **B3 companions:**
  - a Published record within the limit but undecodable stays `seed_publish_receipt_mismatch`;
  - an injected `StoreError::Failed` or `Unknown` on the same read still propagates as `cloud_store_failed` or
    `cloud_store_unavailable`, never as a mismatch.
  - Use the fake store's existing fault hooks. If none can inject on that read, record it.
- **The report's "static predictions"** (the table under "Test gaps and mutant expectations"):
  - Rows 1-2: add each regression if the existing fakes can inject the race without product changes. Otherwise record
    why under "Needed outside scope".
  - Row 3 (fsync ordering) is out of scope.

## Mutants (each in a temporary source copy OUTSIDE the checkout; explicitly authorized and required)

Each mutant must compile and be killed by a named test (exit 101, `test result: FAILED`). A compile error is not a
kill. Restore the pristine copy between mutants.

- M1: the old order (writer check before base/head).
- M2: drop the database-object digest equality from `recover`.
- M3: drop `head.index_sha256.is_none()`.
- M4: drop `head.chain_sha256 == seed.database_digest`.
- M5: drop the sequence equality.
- M6: in `resolve_ha_baseline`, map `TooLarge` back through `ApiError::from`.
- M7: map every `StoreError` on that read to `corrupt`. The Failed/Unknown companion must kill it.
- M8 and M9: the two predicted mutants (remove `record != &expected.record`; replace the `Exists` readback branch with
  an immediate error), only if you added their regressions.
- Re-run the existing SEED-M2 (remove the `writer_id.is_some()` refusal) and show it is still killed.

Put a table in the evidence doc: mutant, diff, killing test, observed result line.

## Required checks (all must actually run; build output outside the checkout)

- `cargo fmt --all -- --check`
- `cargo clippy --locked --features server --lib --tests -- -D warnings`
- `cargo clippy --locked --features "server ha-fault-barriers" --lib --tests -- -D warnings`
- `cargo test --locked --features "server ha-fault-barriers" --lib -- seed bootstrap_tests server::cloud_backup`
- `cargo test --locked --features server --test server_cli`
- `cargo test --locked --features server --lib`

Record the exact counts. Report honestly anything not run. Do not commit, push or switch branches.
