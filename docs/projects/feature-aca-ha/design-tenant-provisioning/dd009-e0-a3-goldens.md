# DD-009 E0 A3: exact-byte journal regressions

Base: `288ad0f8e9f131fa53c13712e9831f8bd14298fb`. Tests only; no product
code changes. The existing key-set regression is unchanged.

## Coverage

The new `server::tenant_provisioning::tests::dd009_e0_goldens` module sits
immediately after `dd009_e0_a_journal_without_a_suffix_keeps_its_bytes`.
Each of its three journal goldens compares both `serde_json::to_vec` and
the fake object store's raw bytes directly against a literal JSON string.
Only the operation ID is interpolated; field order, values, omission,
whitespace and the complete fenced step are literal. No `serde_json::Value`
normalization is involved.

| Test | Fixture |
|---|---|
| `accepted_unclaimed_journal_has_exact_legacy_bytes` | Accepted, no attempt, fence zero, no steps, open; attempt/fence/suffix omitted. Acceptance creates the journal lazily, so the existing private journal CAS helper materializes the unchanged unclaimed state at generation 1. This is a real journal write, not an assertion that acceptance eagerly stores one. |
| `claimed_journal_with_fenced_step_has_exact_legacy_bytes` | Claim as `worker-a`, then `record_fenced` with `action("create_app", false)`; generation 2, fence 1, complete uncertain step and action, no `arm_operation` or suffix. |
| `sealed_journal_has_exact_legacy_bytes` | Reserve, request cancellation, release/seal using existing helpers; generation 1, closed, no steps, attempt/fence/suffix omitted. |
| `legacy_journal_refuses_suffix_as_an_unknown_field` | A literal suffix-bearing journal decodes with today's DTO but the frozen legacy DTO specifically rejects unknown field `suffix`. Uses the existing suffix test's shape. |

`LegacyJournal` is a local frozen copy of today's journal fields minus
`suffix`, with the original field order, serde omission/default attributes
and `deny_unknown_fields`. Each of the first three tests additionally
decodes the stored bytes with this DTO and re-encodes them byte for byte.
This tests serde compatibility, not execution of an old deployed binary
or Azure/disk persistence.

## Golden SHA-256

The fixture's deterministic operation ID is
`26737bc5c038d120c99d4649a9c433c5`. Hashes cover UTF-8 bytes with no BOM or
trailing newline, after substituting that ID into the checked literal.

| Golden | Bytes | SHA-256 |
|---|---|---|
| 1: accepted, unclaimed | 128 | `9f746af8664aa53b6e5b761f242c2324ef68d4bfe46c4cd3400694696fa693f5` |
| 2: claimed, one fenced step | 496 | `0568dfad50045fb2fbb5a639125bf2c8cf31ed1963648187cabca32406cd098b` |

## Mutation evidence

Each mutant changed only the `Journal` declaration in an external
temporary source copy made from `git archive HEAD` plus the new tests.
The pristine product source was restored before applying each independent
mutant and again after the last run. No product mutation was applied in
the checkout. Each compiled successfully and was killed by assertion
failures, not by a compiler failure.

All mutant runs used
`cargo test --locked --features server --lib -- dd009_e0_goldens`.
Killing-test abbreviations below refer to the full names in the coverage
table: **A** = `accepted_unclaimed_journal_has_exact_legacy_bytes`,
**C** = `claimed_journal_with_fenced_step_has_exact_legacy_bytes`,
**S** = `sealed_journal_has_exact_legacy_bytes`. All are under
`server::tenant_provisioning::tests::dd009_e0_goldens`.

| Mutant | Exact declaration diff | Killing tests | Observed result line (exit 101) |
|---|---|---|---|
| M1 | Move `steps: Vec<Step>` immediately after `closed: bool`. | A, C, S | `test result: FAILED. 1 passed; 3 failed; 0 ignored; 0 measured; 3542 filtered out; finished in 0.01s` |
| M2 | Change fence's `#[serde(default, skip_serializing_if = "is_zero")]` to `#[serde(default)]`. | A, S | `test result: FAILED. 2 passed; 2 failed; 0 ignored; 0 measured; 3542 filtered out; finished in 0.01s` |
| M3 | Change attempt's `#[serde(default, skip_serializing_if = "Option::is_none")]` to `#[serde(default)]`. | A, S | `test result: FAILED. 2 passed; 2 failed; 0 ignored; 0 measured; 3542 filtered out; finished in 0.01s` |
| M4 | Change suffix's `#[serde(default, skip_serializing_if = "Option::is_none")]` to `#[serde(default)]`. | A, C, S | `test result: FAILED. 1 passed; 3 failed; 0 ignored; 0 measured; 3542 filtered out; finished in 0.01s` |
| M5 | Swap `operation_id: String` and `generation: u64`, placing generation first. | A, C, S | `test result: FAILED. 1 passed; 3 failed; 0 ignored; 0 measured; 3542 filtered out; finished in 0.01s` |

With M1 still applied, the old test alone was also executed:
`cargo test --locked --features server --lib -- dd009_e0_a_journal_without_a_suffix_keeps_its_bytes`.
It survived: exit 0,
`test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 3545 filtered out; finished in 0.01s`.
This reproduces A3's blind spot directly.

## Required checks

Executed on Windows with Cargo 1.99.1 and rustc 1.99.1. All Cargo build
output and logs are outside the checkout under
`%TEMP%\vlite-dd009-a3-63d3caf9`; no dependency manifests were changed.

| Command | Observed result |
|---|---|
| `cargo fmt --all -- --check` | Exit 0; no formatting differences. |
| `cargo clippy --locked --features server --lib --tests -- -D warnings` | Exit 0; no warnings. |
| `cargo test --locked --features server --lib -- dd009_e0_goldens` | Exit 0; 4 passed, 0 failed, 0 ignored, 0 measured, 3542 filtered out. |
| `cargo test --locked --features server --lib -- server::tenant_provisioning` | Exit 0; 797 passed, 0 failed, 0 ignored, 0 measured, 2749 filtered out. |
| `cargo test --locked --features server --lib` | Exit 0; 3536 passed, 0 failed, 10 ignored, 0 measured, 0 filtered out. |

The full library command ran with its default ignored-test behavior; it
does not claim the 10 ignored tests ran. No required check was skipped.
