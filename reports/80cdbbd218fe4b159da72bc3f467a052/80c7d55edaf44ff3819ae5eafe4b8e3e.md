# DD-009 S1: M2 mutation evidence

## Metadata

- Status: **COMPLETE for the assigned M2 experiment; mutant rejected.** This is not a passing production test run, an unmodified-base validation, or HA qualification.
- Repository: `mahpate/Vlite`.
- Assigned base / temporary clone HEAD: `340b9641a6452edebeaf34d3ecea99f6e63c73a0`.
- Compiler, from executed `rustc -V`: `rustc 1.99.1 (58cf8f9c3 2026-10-13)`.
- OS, from executed `.NET RuntimeInformation.OSDescription`: `Microsoft Windows 10.0.26200`.
- Run 1 start: `2026-12-02T01:47:45.3069056Z`; finish: `2026-12-02T01:52:31.0765627Z`.
- Scope: only M2, applied to a local temporary clone of the assigned, initially clean base. No other mutation, source change, commit, push, branch switch, shared configuration change, or Azure operation.
- Design reference: `docs/projects/feature-aca-ha/design-tenant-provisioning/design-tenant-provisioning.prd.md:2629-2663`, particularly property P at lines 2632-2637 and the historical M2 row at line 2652.

## M2: drop selected head, retain previous base

The sole temporary source edit replaces the promotion of the selected head into `base` with clearing `head`. The old `base` is left untouched. Epoch increment, validation, writer clearing, recovering phase, revision refresh, claim timestamp clearing, exact-ETag CAS, and error handling are unchanged.

### Verbatim captured diff

Captured with `git diff -- src/server/authority.rs` before executing Cargo:

```diff
diff --git a/src/server/authority.rs b/src/server/authority.rs
index eaf17289..4636c894 100644
--- a/src/server/authority.rs
+++ b/src/server/authority.rs
@@ -413,7 +413,7 @@ impl AuthorityStore {
         }
         let mut record = current.record.clone();
         record.epoch = record.epoch.checked_add(1).ok_or(AuthorityError::Invalid)?;
-        record.base = record.head.take().or(record.base);
+        record.head = None;
         record.writer_id = None;
         record.phase = Phase::Recovering;
         record.revision = Self::fresh_id()?;
```

### Executed test: Run 1

Exactly one invocation of:

```text
cargo test --locked --features server --lib -- server::authority:: server::cloud_backup::
```

Working directory:

```text
C:\Users\mahpate\AppData\Local\Temp\vlite-m2-80c7d55e-4fa6a0d0118b4c1ba02c102aa9296403\repo
```

The invocation compiled successfully. Cargo reported build time `4m 33s`; the test harness reported:

```text
running 105 tests
test result: FAILED. 96 passed; 8 failed; 1 ignored; 0 measured; 2875 filtered out; finished in 7.33s

error: test failed, to rerun pass `--lib`
```

Process exit status: **101**. Passed: **96**. Failed: **8**. Ignored: **1**. There were no compilation errors.

Full sorted list of failing test names, preserving the complete printed module paths:

```text
server::authority::tests::head_committed_before_transfer_cas_is_frozen_into_base
server::authority::tests::head_epoch_bump_invalidates_old_etag
server::cloud_backup::archive::tests::ha_epoch_bump_during_bundle_preparation_does_not_publish
server::cloud_backup::archive::tests::head_epoch_bump_invalidates_old_etag
server::cloud_backup::tests::delayed_old_publication_after_transfer_is_never_selected
server::cloud_backup::tests::head_cannot_escape_through_new_baseline
server::cloud_backup::tests::retention_protects_authority_head_and_base_and_fails_closed
server::cloud_backup::tests::transfer_at_every_publication_step_freezes_last_committed_head
```

Ignored test, as printed:

```text
test server::cloud_backup::azure::tests::azurite_object_boundaries_and_literal_names ... ignored, needs a local Azurite Blob endpoint in VLITE_AZURITE_BLOB_ENDPOINT
```

### Failure evidence

These are observed runtime failures, not predicted failures from static inspection. Source locations below preserve the paths printed by the Windows test harness.

| Full failing test name | Printed panic location | Observed failure |
|---|---|---|
| `server::authority::tests::head_committed_before_transfer_cas_is_frozen_into_base` | `src\server\authority.rs:995:9` | Equality assertion: actual `None`, expected `Some(HeadRef)` with epoch 1 and sequence 11. |
| `server::authority::tests::head_epoch_bump_invalidates_old_etag` | `src\server\authority.rs:688:9` | Equality assertion: actual `None`, expected `Some(HeadRef)` with epoch 1 and sequence 10. |
| `server::cloud_backup::archive::tests::ha_epoch_bump_during_bundle_preparation_does_not_publish` | `src\server\cloud_backup\archive.rs:1697:9` | Equality assertion: actual `None`, expected `Some(HeadRef)` with epoch 1 and sequence 1. |
| `server::cloud_backup::archive::tests::head_epoch_bump_invalidates_old_etag` | `src\server\cloud_backup\archive.rs:1653:9` | Equality assertion: actual `None`, expected `Some(HeadRef)` with epoch 1 and sequence 1. |
| `server::cloud_backup::tests::delayed_old_publication_after_transfer_is_never_selected` | `src\server\cloud_backup.rs:3295:9` | Equality assertion: actual `None`, expected `Some(HeadRef)` with epoch 1 and sequence 5. |
| `server::cloud_backup::tests::head_cannot_escape_through_new_baseline` | `src\server\cloud_backup.rs:3128:44` | Called `Option::unwrap()` on a `None` value. |
| `server::cloud_backup::tests::retention_protects_authority_head_and_base_and_fails_closed` | `src\server\cloud_backup.rs:3003:9` | `assertion failed: out.skipped.contains(&base.manifest.set_id)` |
| `server::cloud_backup::tests::transfer_at_every_publication_step_freezes_last_committed_head` | `src\server\cloud_backup.rs:3241:13` | Equality assertion at `step 0`: actual `None`, expected `Some(HeadRef)` with epoch 1 and sequence 5. |

No failure appeared environmental: all eight are missing-base assertions, a missing-base unwrap, or the consequent retention-protection assertion. The captured log contained no `Access is denied`, `PermissionDenied`, or `cloud_recovery` failure. The exact requested filters do not select the sibling `server::cloud_recovery::` module. **No second invocation was performed**, because the conditional environmental-rerun trigger was not met.

## Findings and static evidence

1. **The three documented new S1 detectors all rejected M2.** The failures include the PRD's cases (a), (b), and (c): exhaustive-publication-step transfer, a head committed before transfer CAS, and delayed old publication. Static inspection confirms their base-equality assertions in `src/server/cloud_backup.rs:3184-3248`, `src/server/authority.rs:974-1001`, and `src/server/cloud_backup.rs:3257-3305`. The exhaustive family aborts on its first failed assertion at step 0 under this mutation; this mutant run does not demonstrate completion of all interleavings.
2. **The observed failure total is eight, not the historical five.** The PRD M2 row at line 2652 records five failures and abbreviates existing test names. This assigned base additionally reports two fully qualified `cloud_backup::archive::tests` failures and the retention test. Both `server::authority::tests::head_epoch_bump_invalidates_old_etag` and `server::cloud_backup::archive::tests::head_epoch_bump_invalidates_old_etag` fail; they must not be collapsed into one short name.
3. **The mutation exposes retention coupling as well as successor-base selection.** Static inspection of `src/server/cloud_backup.rs:3003-3006` shows the test expects the authority base to be skipped by collection and remain published. The runtime fails precisely at that skipped-base assertion. Archive tests independently assert the preserved base at `src/server/cloud_backup/archive.rs:1653` and `:1697`. This supports retaining these detectors in the evidence, rather than reporting only the three S1 tests.
4. **The result is confined to model/fixture behavior.** The PRD at lines 2637 and 2656-2657 distinguishes S1's base-selection and compliant-writer fencing model from private-image restoration, raw-credential fencing, and deployment qualification. Nothing in this run establishes those deferred properties.

## Executed isolation, restoration, and cleanup checks

- Initial assigned-checkout `git status --short` produced no entries; `git rev-parse HEAD` returned the base above. The temporary clone's HEAD matched it, and its initial `git diff --exit-code` returned 0.
- Used `git clone --local --no-hardlinks --quiet -- . <temporary-repo>`; all mutation source editing and Cargo execution occurred outside the assigned checkout.
- Set process-local `CARGO_HOME` to `<task-root>\cargo-home`, `CARGO_TARGET_DIR` to `<task-root>\target`, `TEMP`, `TMP`, and `TMPDIR` to `<task-root>\runtime`, and `XDG_CACHE_HOME` to `<task-root>\cache`. Set `RUSTUP_AUTO_INSTALL=0`. Existing compiler/toolchain installation was read, not changed. Dependency downloads, build output, test fixtures, and generated runtime data were confined to task-specific temporary storage. No shared configuration was edited.
- Captured the mutation diff and full combined Cargo output in temporary files. SHA-256 fingerprints of those captured files were:
  - Diff: `B6A4744B9FC02656EF5BD80689045A7710065F2A99BDAEE4E9457CF1EBD109E1`
  - Run 1 log: `CF59FF4DC869CF32E77D1C6B4ED8F2ED26EA18CAAA85A273946B07D0819AE807`
- Restored only the one temporary source edit. Executed `git diff --exit-code` in the temporary clone: **exit 0, no diff**. Also executed `git diff --cached --exit-code`: **exit 0**, and `git status --porcelain=v1`: **empty**. No generated/untracked repository files remained.
- Rechecked assigned-checkout `git diff --exit-code` before report creation: **exit 0**; `git status --short` remained empty. Checkout source was never edited.
- Deleted the specifically named task temporary directory after restoration verification; `Test-Path` returned **False**. No processes were stopped. Temporary raw logs and caches were intentionally removed; the diff, exact result, full failure-name list, failure locations, and fingerprints are retained here.

## Uncertainties, checks not run, and recommendations

- The Azurite test was ignored by its existing test annotation because it requires a local endpoint. Its behavior was **not validated**. It was not required to execute under the exact assigned command.
- No unmodified-base Cargo run, full suite, `cloud_recovery` suite, formatter, Clippy, other mutation, Azure integration check, or deployment validation was executed: those were outside this bounded, exactly-once M2 assignment. Consequently this report does not independently establish a green baseline or certify that every failure is absent without M2.
- No required check was blocked. The conditional rerun was unnecessary, not omitted after an environmental failure.
- Recommend updating the historical M2 evidence to identify this base, exact filters, eight full failure paths, and the ignored test; do not silently replace the older five-failure observation without its historical context.
- Preserve the unmodified head-to-base promotion. Clearing the head while retaining the older base avoids neither data-selection regression nor loss of base retention protection. The small mutation isolates this trade-off without changing the existing epoch/CAS fence.
- Keep S1 mutation detection separate from HA activation gates; successful rejection of this mutant supplies no private-image, credential-revocation, or live-platform qualification.

## Summary

| Mutation | Passed | Failed | Failing tests |
|---|---:|---:|---|
| M2, Run 1 | 96 | 8 | Full sorted, fully qualified eight-test list in the M2 section above; 1 ignored. |
