# P5 live_s7 evidence

## Implementation

- `src/server/tenant_provisioning/trusted_invocation_live_s7.rs:29-50` now delegates to P3's `verify_s7_result`. Lines 34-46 derive the repository, workflow path, job name and ordered `(target, case)` pairs from the compiled W1b without checking draft/approved status. Lines 47-49 pass `invocation.read_evidence(artifact, max)` directly; neither verifier nor reader errors are remapped.
- The module doc now describes the wired reader, and lines 52-54 mount the new tests.
- `src/server/tenant_provisioning/trusted_invocation_live_s7_tests.rs:65-187` builds canonical retained W2/run/job/log graphs through lane I's `World::retain`, with all 121 compiled S7 cases and tested-executable lines. Lines 24-34 observe the actual evidence-store `get` names and bounds.
- Lines 202-225 verify identical behavior at work and publication, with exactly four evidence reads: W2/run/job at 1,048,576 bytes and the text/plain log at 67,108,864 bytes. Lines 228-316 cover a log above 1 MiB, W1b job/workflow expectations, a missing required case, retention revision, missing evidence despite archive/authority copies, and candidate-commit binding. All negative cases assert 409 `qualification_missing` and exact propagated messages.

## Red first

Before implementing the reader, mounted the tests on the unchanged fail-closed stub and ran:

```text
cargo test --locked --features server --lib -- server::tenant_provisioning::trusted_invocation::live_s7::tests
test result: FAILED. 0 passed; 7 failed; 0 ignored; 0 measured; 4310 filtered out; finished in 0.04s
```

Compilation succeeded. Every failure was an assertion:

| Test (under `server::tenant_provisioning::trusted_invocation::live_s7::tests::`) | Assertion message |
| --- | --- |
| `complete_w1b_graph_uses_evidence_store_and_exact_bounds` | `complete W1b S7 must pass` |
| `log_above_one_mib_passes_at_sixty_four_mib` | `large text/plain S7 log must pass` |
| `expectation_pins_w1b_job_and_workflow` | `refusal must pass through unchanged` |
| `expectation_requires_every_w1b_case` | `refusal must pass through unchanged` |
| `raw_log_retention_revision_is_enforced` | `refusal must pass through unchanged` |
| `raw_log_missing_from_evidence_refuses_even_when_in_archive` | `refusal must pass through unchanged` |
| `w2_head_sha_must_match_candidate_commit` | `refusal must pass through unchanged` |

The negative assertions received the stub's exact message:

```text
DD-009 E7 lane I: no authentic immutable S7 CI provenance exists yet, so no invocation qualifies a suffix: the slot, the reservation and the guard stay held
```

The initial compile captured two provisional reader-message expectations; these were corrected to lane I's actual `unretained` prefix after reading that helper. The later restored-stub mutant independently failed all seven final tests on assertions.

## Green

The same seven tests listed above passed after implementation. After all mutants were restored, reran the same command:

```text
Finished `test` profile [unoptimized + debuginfo] target(s) in 0.57s
test result: ok. 7 passed; 0 failed; 0 ignored; 0 measured; 4310 filtered out; finished in 0.08s
```

## Guard mutants

Each mutant changed only `trusted_invocation_live_s7.rs`, ran the same seven-test command, and was restored. M1 and M4 emitted unused-variable/import warnings but compiled successfully; all mutant failures were test assertions, not compile errors.

For the table, A = `complete_w1b_graph_uses_evidence_store_and_exact_bounds`, B = `log_above_one_mib_passes_at_sixty_four_mib`, C = `expectation_pins_w1b_job_and_workflow`, D = `expectation_requires_every_w1b_case`, E = `raw_log_retention_revision_is_enforced`, F = `raw_log_missing_from_evidence_refuses_even_when_in_archive`, G = `w2_head_sha_must_match_candidate_commit`.

| ID | Exact textual replacement | Failing tests | Summary |
| --- | --- | --- | --- |
| M1 | `invocation.read_evidence(artifact, max)` -> `crate::server::failover::operations::phase_two::lifecycle::suffix::qualification::LiveBindings::artifact(invocation, artifact)` | A, B | `test result: FAILED. 5 passed; 2 failed; 0 ignored; 0 measured; 4310 filtered out; finished in 0.08s` |
| M2 | `job_name: &policy.s7.job_name,` -> `job_name: "another-job",` | A, B, C, D, E, F | `test result: FAILED. 1 passed; 6 failed; 0 ignored; 0 measured; 4310 filtered out; finished in 0.06s` |
| M3 | `required: &required,` -> `required: &required[..0],` | A, B, D, E, F | `test result: FAILED. 2 passed; 5 failed; 0 ignored; 0 measured; 4310 filtered out; finished in 0.08s` |
| M4 | Replace the whole function body with `Err(super::unauthentic("immutable S7 CI provenance"))` (exact body replacement below) | A, B, C, D, E, F, G | `test result: FAILED. 0 passed; 7 failed; 0 ignored; 0 measured; 4310 filtered out; finished in 0.04s` |

M1's small-log assertion observed 1,048,576 instead of 67,108,864 for the log, while the large-log positive refused. M2 changed the positive identity and changed the other-job negative's refusal to `raw job identity differs`. M3 produced `required cases must be nonempty, printable and strictly sorted` instead of the expected later checks. M4 reproduced the stub message.

M4's exact single body replacement, expressed relative to the restored implementation:

```diff
-    let policy = super::acceptor_policy()?;
-    let required: Vec<_> = policy
-        .s7
-        .required_cases
-        .iter()
-        .map(|case| (case.target.as_str(), case.case.as_str()))
-        .collect();
-    let expected = S7Expectation {
-        repository: &policy.repository,
-        workflow_path: &policy.s7.workflow_path,
-        job_name: &policy.s7.job_name,
-        required: &required,
-    };
-    verify_s7_result(binding, s7, &expected, &|artifact, max| {
-        invocation.read_evidence(artifact, max)
-    })
+    Err(super::unauthentic("immutable S7 CI provenance"))
```

## Required validation

| Command | Output summary |
| --- | --- |
| `cargo fmt --all -- --check` | Exit 0, no output. |
| `cargo +stable clippy --locked --workspace --all-targets --all-features -- -D warnings` | `Finished dev profile [unoptimized + debuginfo] target(s) in 4m 49s`; exit 0, no lint diagnostics. |
| `cargo test --locked --features server --lib -- server::tenant_provisioning::trusted_invocation server::tenant_provisioning::d9_readers` | `test result: FAILED. 138 passed; 1 failed; 0 ignored; 0 measured; 4178 filtered out; finished in 1.58s` |
| `cargo test --locked --features server --lib --no-fail-fast` | `test result: FAILED. 4299 passed; 1 failed; 17 ignored; 0 measured; 0 filtered out; finished in 106.85s`; `error: 1 target failed`. |
| `git diff --check` | Exit 0, no output. |

## Blocked integration and limitations

Both required test suites have exactly one failure: `server::tenant_provisioning::trusted_invocation::tests::item8_g_refuses_every_reader_without_an_authentic_input`, at `src/server/tenant_provisioning/trusted_invocation_tests.rs:1587`. That pre-existing shared test asserts every reader's message contains `no authentic`, which was true for the S7 stub. The wired S7 reader correctly refuses its missing retained W2 as:

```text
verify_s7: DD-009 E7 lane I: the retained artifact could not be read: NotFound
```

Its status and code assertions still pass. Lane I needs to update that out-of-scope test's S7 message expectation to the evidence-reader error (or assert the stable 409/code contract separately). Changing the implementation to satisfy the old message assertion would violate this brief's requirement to preserve reader errors unchanged. Did not modify the shared test or any other out-of-scope file.

Rust 1.100.0 is not installed (`rustup toolchain list` lists only stable); used the explicitly permitted stable fallback, `rustc 1.99.1 (58cf8f9c3 2026-10-13)`. The exact `cargo +1.100.0 clippy ...` command therefore was not run. All other requested checks were run, but the two suites cannot pass until the shared test is updated. The full lib runner also reports 17 existing ignored tests.

No commit, push or branch switch was performed: the peer's explicit collection instructions override the brief's commit request. Only the three authorized paths were changed.
