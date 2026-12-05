# Pool brief PD (S5, DD-009 E7 lane I, item 8): the slice-2 review's Lows 2-4 (tests only)

**Base:** branch `mahpate-ha-pool-briefs-i8d`: batch 58 = b16c099ff3cda39937a4d2baf5bfa066aa213c5a (HA 7009b00d plus S5's item 8 line through 4383e663: CR-I8-2 wiring, PB and PC wired into the claimed invocation), plus the one commit that adds this brief. Merge nothing else. (Re-based by the coordinator on 2026-12-04 from the original 30de11ad base; the three gaps and the scope are unchanged. S5 has since edited `trusted_invocation.rs` and `trusted_invocation_tests.rs`, so read them at this base.)

## Goal

The independent review of slice 2 (`connect`; ACCEPT WITH FINDINGS) left three test gaps in `src/server/tenant_provisioning/trusted_invocation.rs`. Each lets a mutant survive. Close them with tests only. **No production code changes.** If a test can't be written without one, stop and report it.

Low 1 (the binding's tenant) is already covered by the composition's `item8_a_staged_run_checks_its_transfer_before_b`, row "another tenant's binding". Don't redo it.

## Exclusive write scope

- new `src/server/tenant_provisioning/trusted_invocation_connect_tests.rs`;
- one line, appended at the very end of `src/server/tenant_provisioning/trusted_invocation.rs` after the existing `mod tests;`:

  ```rust
  #[cfg(test)]
  #[path = "trusted_invocation_connect_tests.rs"]
  mod connect_tests;
  ```

Nothing else. Don't edit `trusted_invocation_tests.rs`. Copy any helper you need from it into your file. Don't change any visibility.

## The three gaps

1. **The production clock is never tested.** `connect` gives the invocation the wall clock, and G's final `now >= expires_unix_ms` re-check depends on it. Two mutants survive: replacing that clock with `Arc::new(|| Ok(0))`, and a clock frozen at connect time.

   **Test:** connect through the production path's clock (the recording-connector world, as `item8_connect_connects_the_authority_its_archive_and_the_evidence` does). Then assert that:
   - `invocation.now_unix_ms()` is at least a wall-clock reading taken after `connect_with` returns;
   - a second call, after a short sleep of about 5 ms, is strictly greater than the first.
2. **The single-container authority (`Sets` `shared`) is never tested.** The mutant `coordination_container.is_none()` → `false` survives.

   **Test:** add a success row whose authority target has no `coordination_container`, so the data container is also the coordination store. Assert that `connect` succeeds, that the sets read the one container, and that the authority's set record isn't counted as a data object. Follow `connect`'s own handling of that case.
3. **"Never an ambient key" is never actually tested.** A fallback to `VLITE_CLOUD_BACKUP_SHARED_KEY_FILE` survives, because the variable is never set in tests.

   **Test:** run the evidence-connection row in a child process with that variable set to a valid key file. Use the standard libtest pattern: the test re-runs `std::env::current_exe()` with `--exact <its own name> --nocapture` and the variable set, and the child branch is chosen by a second marker variable. Assert in the child that the evidence connection still gets no key and refuses as the existing row does. The parent asserts that the child succeeded.

## Red, as mutants (these are tests of existing behaviour)

Show each mutant survives the base's tests and is killed by your new test:
- M1: the clock → `Arc::new(|| Ok(0))`;
- M2: a clock frozen at connect time;
- M3: `coordination_container.is_none()` → `false`;
- M4: an ambient-key fallback (read `VLITE_CLOUD_BACKUP_SHARED_KEY_FILE` when no key file is given).

Use one exact text replacement per mutant: apply it, run, restore and hash-check. Record which tests fail.

## Validation

- `cargo test --locked --features server --lib -j 6 -- tenant_provisioning::trusted_invocation` (no regressions; yours included).
- `cargo fmt --all -- --check`.
- `cargo clippy --locked --workspace --all-targets --all-features -- -D warnings`. CI uses Rust 1.100.

## Report

The commit SHA on your result branch, the mutant table with each mutant's survival on the base and its killing test, and the clippy and fmt results.
