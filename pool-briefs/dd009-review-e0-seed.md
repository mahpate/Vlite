# DD-009 independent correctness reviews before batch 27 (report tasks; scratch, never merged)

Repository: mahpate/Vlite. Base: this scratch commit, i.e. trial merge `88d412dc` (HA batch 26b plus S5 `4716f71c`, S2
`6988d6b7`, C1'' `1cd33b88`, S7a `ff615997`, CI `710f133f`) plus this brief and `pool-briefs/dd009-slice-e-design.md`.

These are two independent tasks. Each worker does **only the task named in its own prompt** and writes only its report.
Do not edit any repository file. You may build and run tests (Windows is fine: `cargo test --locked --features server
--lib -- <filter>`; add `ha-fault-barriers` to the features where a test needs it). You may run mutants only in a temporary
copy of the tree outside your checkout (for example `git worktree add` under the system temp directory), never in place.

For every finding give: severity (Blocker = can break a safety invariant or lose data; Major = wrong behaviour or a refusal
with the wrong code in a reachable path, or a missing test for a claimed property; Minor = clarity, naming, docs), the exact
`path:line` at this base, a concrete scenario (inputs and interleaving) that shows it, and a test that would fail today.
Also list the properties you verified as correct, with the evidence (test name or code path). State plainly what you did
not check. Do not report style issues.

## Task A: slice E0, the suffix-only journal mode (S5 commit `80565cb5`, parent `61dfa9b2`)

Code: `src/server/failover_suffix.rs`, `src/server/failover_suffix/{contract,driver,journal}.rs`,
`src/server/tenant_provisioning.rs` (`Journal.suffix` and every generic path), `src/server/failover_lifecycle.rs`,
tests in `src/server/tenant_provisioning/tests.rs` and `src/server/failover_lifecycle_tests.rs`.
Specification: `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-s5-prefix.md`, section "Slice E0"
(published signatures, around line 2276), and `pool-briefs/dd009-slice-e-design.md` (sections 3 and 7). The coordinator's
rulings on section 7 are D1 C, D2 B, D3 B, D4 B, D5 B, D6 B, D7 C, D8 A, D9 B, D10 B.

Answer at least:
1. Once `Journal.suffix` is set, can ANY path still mutate the operation journal or the reservation slot other than the
   suffix's own entrypoints? Enumerate every function that writes the journal or the slot (claim, holds, record,
   record_fenced, observe_fenced, settle, settle_fenced, the seal, request_cancel, release, cancellation sweeps, admin
   verbs, report writers, anything else you find) and show for each whether it refuses `operation_suffix_only`.
2. Entering suffix-only mode: who may set it, under which fence and CAS, is it atomic with the journal write, can it be
   set twice, cleared, or set on a non-Transfer operation or on a journal owned by another attempt?
3. Byte compatibility: a journal without a suffix must keep its exact bytes. Check serialization (field order, skip
   rules) and how older code reading a journal WITH a suffix behaves (must refuse, never silently drop the field).
4. `SuffixResult::{Pending, Complete}`: can any caller treat Pending as success (seal, release, report, status code)?
5. `operation_suffix_only`: HTTP status, the docs/HA-ACA.md runbook row and `NOT_FROM_PANEL_ROUTES` consistency.
6. Are the refusals tested against a real persisted journal (not only a mock), and which mutants would survive?

## Task B: the seed-publish path

Commits: pool `9d105054` (facade `src/server/tenant_provisioning/seed/bootstrap.rs` and `bootstrap_tests.rs`), S5
`a813042f` (`src/server/tenant_provisioning/admin/tests/transfer_verbs.rs`, docs/HA-ACA.md rows), S2 `6988d6b7` (the
`authority seed-publish` CLI in `src/server/writer_authority.rs`, the `SeedPublication` adapter in
`src/server/tenant_provisioning.rs`, a visibility-only change in `src/server/backup_policy.rs`, `src/bin/vlite-server.rs`,
`tests/server_cli.rs`, `tests/writer_authority_azurite.rs`).
Specification: `docs/projects/feature-aca-ha/design-tenant-provisioning/design-tenant-provisioning.prd.md` decision 23
(23(c)) and the "decision 23 addendum" (twin bootstrap for seeded installs); docs/HA-ACA.md section "Publish a seed to a
managed target"; `dd009-s2-image.md` (seed-publish record); `dd009-s5-prefix.md` (seed sections).
The CLI order is: flags, seed-id (32 lowercase hex), decimal dimensions, SeedConfig (unencrypted, empty manifest),
connect, read_writer_policy, check_writer_target, budget, `Admitted{policy, revision: Some(now)}.capture()`, the facade
with `Guards::of(&store)`, then print the receipt.

Answer at least:
1. Crash or failure between any two steps: what state remains (seed objects, claim, head, receipt), and does a rerun
   always converge or refuse with the documented code (`seed_publish_claimed`, `seed_publish_base_present`,
   `seed_publish_receipt_mismatch`, `authority_identity_mismatch`)? Is any state left that no documented action clears?
2. Can seed-publish succeed against a target that already has a live writer, a published head, a pending transfer, or a
   different installation/scope/lineage? Two operators at once: the loser's outcome and the rerun at E+1.
3. The printed receipt and every error message: any secret, key, SAS, token or file content? (The full writer_id in the
   receipt is intended.)
4. No environment variable is read and the seed is unencrypted by construction: confirm, and say what happens against a
   target whose policy is encrypted.
5. The `backup_policy.rs` visibility change (`pub(super)` on `Admitted`, `policy`, `revision`, `capture`): can any
   non-seed caller now bypass admission or capture a revision it should not?
6. Test gaps: which documented refusal or ordering property has no test, and which mutants would survive?
