# DD-009 E0 review A3: exact-byte journal goldens (pool brief)

Tests-only work on VLite at this brief's base (batch 31). Read `pool-briefs/rev27-e0-report.md`: finding A3 and the
section "Byte compatibility and old consumers".

The E0 regression test `dd009_e0_a_journal_without_a_suffix_keeps_its_bytes`
(`src/server/tenant_provisioning/tests.rs`, lines 1779-1821 at this base) compares only the sorted key set of a
written journal, so it cannot see a field-order change. The reviewer moved `steps` after `closed` in `Journal`
(`src/server/tenant_provisioning.rs`), and all 931 provisioning and failover tests still passed. Add exact-byte
regressions. Do not change any product code.

## Exclusive write scope

- `src/server/tenant_provisioning/tests.rs`: insert new tests immediately after the closing brace of
  `dd009_e0_a_journal_without_a_suffix_keeps_its_bytes`. Change nothing else in the file, and do not modify that
  test or any other.
- `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-e0-a3-goldens.md` (NEW): your evidence.

## Required tests (each passes on the current code)

- Compare bytes directly with literal goldens: both `serde_json::to_vec` output and the stored bytes
  (`w.memory.raw(&journal_name)`). Never normalize through `serde_json::Value`.
- Where a value is generated at runtime (operation ID, attempt, timestamps), splice the actual value into an
  otherwise literal golden with `format!`. Never mask structure.

1. **An accepted, unclaimed journal:** no `attempt`, fence 0, no steps, not closed. The golden must equal today's
   output exactly: `attempt`, `fence` and `suffix` absent, and the field order as declared.
2. **A claimed journal with one fenced step:** the existing test's
   `record_fenced(.., action("create_app", false))`. The golden holds the exact bytes, including `attempt`, `fence`
   and the whole step object.
3. **A sealed (closed) journal without a suffix,** if the existing helpers can produce one.

**A frozen legacy DTO.** In the test code, write a local copy of the pre-E0 `Journal`: today's fields minus `suffix`,
in the same order, with the same serde attributes and `deny_unknown_fields`. Assert:
- (a) for journals 1-3, the legacy DTO decodes today's bytes and re-encodes them byte for byte;
- (b) the legacy DTO refuses a journal that has a suffix, as an unknown field. Use the suffix shape the existing test
  builds, or a real suffix-owned journal if a helper exists.

Put the SHA-256 of goldens 1 and 2 in the evidence doc, not in code.

## Mutants (each in a temporary source copy OUTSIDE the checkout; explicitly authorized and required)

Each mutant must compile and be killed by a named new test (exit 101, `test result: FAILED`). A compile error is not a
kill. Restore the pristine copy between mutants. Also show that the OLD test alone does not kill M1, as the reviewer
demonstrated.

- M1: move `closed` before `steps` in `Journal`.
- M2: remove `skip_serializing_if = "is_zero"` from `fence`.
- M3: remove `skip_serializing_if = "Option::is_none"` from `attempt`.
- M4: remove `skip_serializing_if = "Option::is_none"` from `suffix`.
- M5: move `generation` before `operation_id`.

Put a table in the evidence doc: mutant, diff, killing tests, observed result line.

## Required checks (all must actually run; build output outside the checkout)

- `cargo fmt --all -- --check`
- `cargo clippy --locked --features server --lib --tests -- -D warnings`
- `cargo test --locked --features server --lib -- server::tenant_provisioning`
- `cargo test --locked --features server --lib`

Record the exact counts. Report honestly anything not run. Do not commit, push or switch branches.
