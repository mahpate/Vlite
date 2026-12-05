# P5 brief: G's live S7 reader (`trusted_invocation_live_s7.rs`)

You implement one reader in the VLite repository (Rust, `--features server`). This brief stands alone. Read it fully before you start.

## Context

DD-009 decision 41's packet P5 wires G's live readers. G is the D9 qualification gate, `src/server/failover_suffix/qualification.rs`, and its `LiveBindings` trait is at about line 395. Lane I (S5) owns `src/server/tenant_provisioning/trusted_invocation.rs`, whose `impl LiveBindings for TrustedInvocation` delegates `verify_s7` to your file. The contract is section 17 of `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-e7-scope.md`.

Your file today, `src/server/tenant_provisioning/trusted_invocation_live_s7.rs`, holds a stub:

```rust
pub(super) fn verify_s7(_: &TrustedInvocation, _: &CampaignBinding, _: &S7Evidence) -> Result<(), ApiError>
```

It refuses `qualification_missing` ("immutable S7 CI provenance").

## Your task

Make `verify_s7(invocation, binding, s7)` call P3's verifier, `src/server/tenant_provisioning/d9_readers/s7.rs`:

```rust
verify_s7_result(binding, s7, &expected, &|artifact, max| invocation.read_evidence(artifact, max))
```

- **`expected`** is an `S7Expectation` built from the compiled acceptor policy W1b, `super::acceptor_policy()?` (P1's `AcceptorPolicy`, `d9_readers/policy.rs`):
  - `repository`: `policy.repository`;
  - `workflow_path`: `policy.s7.workflow_path`;
  - `job_name`: `policy.s7.job_name`;
  - `required`: `policy.s7.required_cases`, as `(target, case)` pairs in the policy's order.
  W1b's `status` is not your check (`authorize` checks it), so build the expectation whether it is `draft` or `approved`.
- **The read** is `invocation.read_evidence(artifact, max)`, lane I's evidence reader. It applies G's `artifact()` checks (content address `objects/<raw SHA-256>`, retention revision = ETag, length and SHA-256) at P3's bound: 1 MiB for the W2 result and the raw run and job, and 64 MiB for the raw log, which is `text/plain`. Never read through `drv_request::read_artifact`; it is JSON-only.
- **Refusals.** Every refusal stays G's 409 `qualification_missing`. P3's own messages and the reader's errors pass through unchanged. Don't remap them.
- **Call points.** The reader is the same at both of G's call points (`invocation.call_point()`), so ignore it.

## Files: exclusive write scope

Write only these:
- `src/server/tenant_provisioning/trusted_invocation_live_s7.rs`: your implementation. Keep its module doc, and update it to say the reader is wired.
- `src/server/tenant_provisioning/trusted_invocation_live_s7_tests.rs` (new): your tests, mounted from your file with
  ```rust
  #[cfg(test)]
  #[path = "trusted_invocation_live_s7_tests.rs"]
  mod tests;
  ```
- `pool-results/p5-live-s7.md` (new): your evidence report.

Change nothing else: no other source, test, doc, `Cargo.toml` or `Cargo.lock`. If you need a change elsewhere, stop and describe it in the report.

## Fixture

Lane I's test module offers P5's owner fixture. From your tests it is `super::super::tests::`:
- `World::new()`, and `world.invoked(binding(|b| { ... }))`, an invocation over the world;
- `world.retain(bytes, media_type) -> ArtifactRef`, which retains bytes create-only in the invocation's evidence store under its prefix;
- `world.evidence`, `world.authority` and `world.archive` (`Arc<dyn ObjectStore>`);
- `binding(edit)`, G's fixture campaign binding with `edit` applied to its JSON;
- `NOW`.

G's candidate fixture is `crate::server::failover::operations::phase_two::lifecycle::suffix::qualification::tests::candidate()`, as JSON. Its `s7` member is an `S7Evidence`.

To build a passing W2 graph for the compiled W1b's `ha-azurite` job (121 required cases), follow P4's `d9_readers/prerequisite_tests.rs`. Its fixture builds a complete retained W2 graph for a W1b entry: the canonical W2 result, the raw run, job and `text/plain` log (one section per target, with P3b's `tested-executable` lines), every required case `ok`, at the binding's `candidate_commit`. Reuse its approach for W1b's `s7` section, with the objects retained through `world.retain`. P3's own golden vector (`d9_readers/s7_vectors.json`) has three cases, so it does not match W1b; don't use it for the positive case.

## Tests (red first)

Write the tests first, and run them against the stub: they must fail on an assertion, not a compile error. Then implement. Cover at least:
1. **Positive.** A complete retained W2 graph for W1b's `s7` job at the binding's `candidate_commit` passes, and every read goes through the evidence store with P3's exact bounds.
2. **Expectation from W1b.** A W2 for another job name or workflow path, or one missing one of W1b's required cases, refuses `qualification_missing`.
3. **Read path.**
   - A log over 1 MiB but within 64 MiB passes, which shows the 64 MiB read.
   - An object at another retention revision, or missing from the evidence store, refuses `qualification_missing`.
4. **Binding.** A W2 whose `head_sha` is not the binding's `candidate_commit` refuses.

## Mutants

After green, run at least four guard mutants. Each is one exact textual replacement in your file, run against your tests, then restored. In the report, record each one's patch and the tests that fail. Include:
- read through `artifact()` (G's 1 MiB) instead of `read_evidence`;
- the expectation's `job_name` from a constant;
- `required` empty, or truncated;
- the stub restored.

## Validation

All of these must pass:
- `cargo fmt --all -- --check`;
- `cargo +1.100.0 clippy --locked --workspace --all-targets --all-features -- -D warnings` (CI lint is Rust 1.100.0; if that toolchain is missing, use stable and say so);
- `cargo test --locked --features server --lib -- server::tenant_provisioning::trusted_invocation server::tenant_provisioning::d9_readers`;
- the full lib, `cargo test --locked --features server --lib --no-fail-fast`.

Paste each command's summary line into the report.

## Report (`pool-results/p5-live-s7.md`)

- What you implemented, with file:line references.
- The red: the command, and the failing tests with their assertion messages.
- The green: the test list and the counts.
- The mutant table: id, exact patch, and the tests that fail.
- The validation output summaries.
- Anything you could not do, and why.

Commit on your result branch with a message that names P5's `live_s7`, and end it with this trailer:

`Co-authored-by: Copilot App <223556219+Copilot@users.noreply.github.com>`
