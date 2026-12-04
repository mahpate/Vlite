# DD-009 WP-B1 follow-up R3T: pin the R3 local-I/O status mappings per call site

## Context

- Pool campaign b8dc2241 ran 23 R3 mutants against WP-B1's no-readers authorization, `src/server/tenant_provisioning/seed/no_readers_authorization.rs` (called **A** below). **12 survived.**
- Its report is in your checkout at `pool-briefs/dd009-wpb1-r3-report.md`. Read its "Results", "Remaining status-mapped call sites" and "Survivors: static analysis and concrete test proposals" sections, and its exact edit blocks. The coordinator's ruling is `pool-briefs/dd009-wpb1-mutants-synthesis.md`.
- **The production mappings are correct.** What's missing is coverage: the tests cannot detect a reversion at a single call site, where a retryable 503 that must stay `Pending(Unreadable)` becomes a definitive refusal.
- Your job is to make every survivor killable, and killed, **without changing production behaviour**.
- The report's line numbers refer to the campaign base. Your checkout has identical `src` for A, its tests (**T**, `no_readers_authorization_tests.rs`) and `seed.rs` (**E**), so the line numbers still hold.

## Implement

1. **A `#[cfg(test)]`-only, site-keyed fault hook in A.**
   - Define a small enum of the report's named call sites:
     - `pristine` / `present` (A:355);
     - `own_staging` / `sync_directory` (A:417);
     - `write_local` / `present` (A:424);
     - the existing-receipt read (A:426);
     - the `AlreadyExists` receipt read (A:442);
     - `write_local` / `sync_directory` (A:456);
     - the post-write readback (A:457-458);
     - the engine-receipt `present` (A:545);
     - the pre-engine receipt read (A:547);
     - the `seed(...)` call (A:550-551);
     - the post-engine receipt read (A:552-553).
   - Add a test-only way to arm exactly one site for exactly one call.
   - An armed site must observe a genuine failing result of the same type its real call returns, flowing through that site's existing error mapping unchanged:
     - for a filesystem call, a `std::io::Error` such as `PermissionDenied`;
     - for `seed(...)`, the 503 `ApiError` that E's own I/O failure path builds (`failed()`).
   - In non-test builds the hook must compile to nothing. Every production path, and its mapping, stays behaviourally identical. Do not restructure the sites beyond inserting the hook check.
2. **One test in T per survivor.** The report's proposed names may be used.
   - Each test arms its site and drives the real entry point (`run`, `pristine` or `write_local`, as the report proposes).
   - Each asserts the exact `Pending` the site's contract requires (normally `Err(AuthorizationError::Pending(Pending::Unreadable))`) and that no remote effect was made.
   - Where the report says so, also assert that a retry after the fault clears succeeds, and that retained bytes are unchanged.
3. **The helper contract:** a test that `authority_read_error(AuthorityError::Unresolved)` is `Pending(Unreadable)`. This pins R3-read-Unresolved, which is equivalent under today's callers.
4. **Optional:** `#[cfg(unix)]` real-permission fixtures (mode `000`) for the sites the report marks reachable unprivileged.
   - Only add them if they detect privilege themselves: if a mode-000 probe file is still readable, skip with a printed note.
   - Your Windows run marks them **NOT RUN**.

## Must not

- Change production behaviour, error codes, encodings or any file outside the scope below.
- Add dependencies.
- Touch `seed.rs`, `bootstrap.rs`, `authority.rs` or `writer_authority/*`.

## Mutants (required)

- Re-run all 12 survivors, using the exact edits from the report. Each runs in its own copy outside the checkout, with its own `CARGO_TARGET_DIR`. Confirm a `Compiling vlite` line before recording any result, and restore the pristine bytes between runs.
- Each survivor must now be killed **behaviourally** by a named new test. Record the command, the failing test and the assertion message for each.
- R3-read-Unresolved is killed by item 3's test.

## Validation (report every count)

- `cargo fmt --all -- --check`
- `cargo clippy --locked --workspace --all-targets --all-features -- -D warnings`
- `cargo test --locked --features server --lib -- tenant_provisioning::seed`
- the full library: `cargo test --locked --features server --lib --no-fail-fast`
- `python tests/api_reference.py`

## Doc

Append a section "R3T: per-site local-I/O mapping coverage" to `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-seed-publish.md`. It covers:
- the hook, and why it is test-only;
- the new tests;
- the mutant table: 12 rows, all killed, or an honest survivor with its argument;
- the validation counts;
- NOT RUN: the Linux fixtures, the Unix directory-sync syscall path and M13-M23.

Gates stay NOT PASSED.

## Scope (literal)

- `src/server/tenant_provisioning/seed/no_readers_authorization.rs`: only the `#[cfg(test)]` hook and its call-site checks.
- `src/server/tenant_provisioning/seed/no_readers_authorization_tests.rs`
- `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-seed-publish.md`: append only.

Commit as `DD-009 WP-B1 R3T: pin local-I/O status mappings per call site`, then stop.
