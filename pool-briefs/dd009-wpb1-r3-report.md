# DD-009 WP-B1 fix-round mutation report

**Status: INCOMPLETE pending Linux qualification.** Executed 35 isolated Windows mutants: **23 killed, 12 survived**. One survivor is unreachable through current production callers; two more affect Unix-only directory-sync failures. The remaining survivors expose unpinned local-I/O mappings. This report distinguishes execution from static equivalence arguments and proposed tests; it does not claim that the campaign passed.

## Base, scope, and evidence

- Archived base: `080d31a766aaccfa76067174a9129831f2a82db7` (campaign brief commit).
- Production fix: `3387d83350196fe3fc0ba2326931ea2fe3d6b328`; `git diff 3387d833 HEAD -- src` produced no differences.
- Original implementation used to identify R3 reversions: `61eb9eeeee493732bc0d8c1b72f9c9290b816bc7`.
- Instructions: `pool-briefs/dd009-wpb1-mutants.md`; MF1 definitions and acceptance criteria: `pool-briefs/dd009-wpb1-owner-review.md`; fix-round scope: `pool-briefs/dd009-wpb1-fix.md`.
- Host: Windows, `rustc 1.99.1 (58cf8f9c3 2026-10-13)`, `x86_64-pc-windows-msvc`; `cargo 1.99.1 (5f94df478 2026-08-27)`.
- Only this report was edited in the checkout. No commit, push, branch switch, source edit, or other report edit was performed.

Source aliases used below, all relative to the repository root at the archived base:

| Alias | Source |
|---|---|
| A | `src/server/tenant_provisioning/seed/no_readers_authorization.rs` |
| T | `src/server/tenant_provisioning/seed/no_readers_authorization_tests.rs` |
| E | `src/server/tenant_provisioning/seed.rs` |
| B | `src/server/tenant_provisioning/seed/bootstrap.rs` |
| H | `src/server/authority.rs` |

## Isolation and executed commands

The task-specific external root was `Q:\Temp\mahpate\dd009-b8dc2241-df35f2ead9454ebd9fa12326594fba70`. The baseline and every individual mutant were extracted from `git archive --format=zip 080d31a766aaccfa76067174a9129831f2a82db7` into distinct copies there. Each had its own physical `CARGO_TARGET_DIR`, outside both the checkout and its archive copy; no target directory or hard links were shared. Dependency artifacts were physically copied from the baseline target to accelerate builds, excluding every `vlite*` artifact and incremental directory. Every mutant had to emit its own `Compiling vlite v0.7.12 (<that mutant's copy>)` before its result was accepted. Its subsequent broad command used that same mutant's executable; a second recompilation was not expected without another edit.

Every runtime directory, `TEMP`, `TMP`, target directory, archive, driver, and log was kept under the external root. Cargo used the preinstalled registry offline; no dependency installation or network service was needed. At most two independent copies built concurrently.

For every mutant, its entire extracted-file SHA-256 manifest was compared with the pristine manifest before editing. After the narrow and broad runs, the edited source's original bytes were restored and the entire extracted-file manifest compared again before that copy was removed or its execution slot reused. The restored A SHA-256 was:

```text
abb0346cdd80b60e62ed7c5a01d056bacd7039ea16e0a4efc0f4f9cae45e81f6
```

The sorted 1402-file manifest, serialized as compact JSON, had SHA-256 `ce94ead193403922afc9d63098edc4062a0e665719eed089aae11e00b22ee8f3`. All 35 pre-edit and post-restoration comparisons succeeded. Narrow compile-and-test durations ranged from 185.44 to 214.06 seconds; every narrow result was backed by an actual package recompilation, not just a changed file timestamp.

Archived files used CRLF. Exact-edit strings below use logical newlines for readability; the driver preserved CRLF on disk and restored the original bytes, not a newline-normalized approximation.

Initial pristine baseline commands, with a private baseline target and default test profile:

```powershell
cargo test --locked --offline --features server --lib -- server::tenant_provisioning::seed
cargo test --locked --offline --features server --lib -- server::writer_authority::seed_publication
```

They returned respectively **164 passed, 0 failed, 0 ignored** and **3 passed, 0 failed, 0 ignored**. The first emitted `Compiling vlite` and finished the build in `4m 08s`. The second reused that pristine build.

The same broad baselines and every named killer were rerun successfully under the campaign environment:

```powershell
$env:CARGO_TARGET_DIR = '<external-root>\<copy-id>-target'
$env:CARGO_PROFILE_TEST_DEBUG = '0'
$env:CARGO_PROFILE_TEST_INCREMENTAL = 'false'
$env:CARGO_BUILD_JOBS = '2'
$env:TEMP = '<external-root>\<run-id>-runtime'
$env:TMP = $env:TEMP
cargo test --locked --offline --features server --lib -- <selector>
```

The `--offline` addition preserves the requested selectors while preventing network access. No test fixture replaced production functions: these were real Cargo library-test executions against one edited production source in each archive copy.

Let **P** mean the exact selector prefix `server::tenant_provisioning::seed::no_readers_authorization::tests::`. Narrow commands used `P` concatenated with the test name in the following table. Broad commands used `server::tenant_provisioning::seed`.

| Killer alias | Exact test-name suffix | Pristine passed/failed/ignored |
|---|---|---|
| F1a | `review_racing_legacy_seed_must_not_be_adopted_on_retry` | 1/0/0 |
| F1a+ | `fix_f1a_refused_race_preserves_legacy_bytes_and_no_authorization` | 1/0/0 |
| F1c | `fix_f1c_private_post_seed_recovery` | 1/0/0 |
| F1d | `fix_f1d_private_regular_file_is_preserved` | 1/0/0 |
| R2-history | `fix_r2_prior_archive_history_refuses_before_request` | 1/0/0 |
| R2-unknown | `fix_r2_unknown_pristine_sources_are_pending_before_any_write` | 1/0/0 |
| R3-create | `fix_r3_authority_create_unknown_is_pending_and_retryable` | 1/0/0 |
| R3-read | `fix_r3_unreadable_authority_and_status_mapping` | 1/0/0 |
| R5-input | `fix_r5_target_bound_and_reconstructed_config_precede_effects` | 1/0/0 |
| R5-receipt | `fix_r5_changed_engine_receipt_refuses_before_publication_receipts` | 1/0/0 |
| Historical | `b1_historical_publication_is_authenticated_not_just_json` | 1/0/0 |

Campaign-profile broad baselines again returned **164/0/0** (3536 filtered) and **3/0/0** (3697 filtered). Each narrow baseline had 3699 filtered tests. All reported measured counts were zero. Unix-only tests are compiled out, not counted as ignored.

After all 35 mutants, the two commands were also executed literally as written in the brief, without the `--offline` command-line addition and with `$env:CARGO_NET_OFFLINE = 'true'`:

```powershell
cargo test --locked --features server --lib -- server::tenant_provisioning::seed
cargo test --locked --features server --lib -- server::writer_authority::seed_publication
```

Final pristine counts remained **164/0/0** and **3/0/0**. The baseline's complete 1402-file manifest still matched. An evidence audit confirmed 35 unique mutants, 35 package recompilations, 35 successful restoration checks, and 70 mutant test executions with result summaries.

## Results

Counts below are **passed/failed/ignored**, first the named narrow test and then the broad seed selector. Every row below compiled successfully, emitted its own `Compiling vlite`, executed both selectors, and restored all 1402 archived files to their pristine manifest. Killed rows exited 101; surviving selectors exited 0. No compile error was counted as a kill.

| ID | File:line | Exact edit | Killer expected | Killer observed / principal evidence | Narrow; broad counts | Outcome |
|---|---|---|---|---|---|---|
| MF1-1 | A:550 | `seed(input.staging, input.seed_id, input.config, None)` -> `seed(input.staging.parent().unwrap(), input.seed_id, input.config, None)` | F1c | F1c, T:198: expected recovery success instead explicitly refused `ReceiptBinding` | 0/1/0; 145/19/0 | **killed** |
| MF1-2 | A:405 | Delete `pristine(input, request)?;` in `own_staging` | F1a | F1a, T:46: expected `LegacyOrigin`, observed success (`None` error) | 0/1/0; 161/3/0 | **killed** |
| MF1-3 | A:401 | `Ok(_) => return Err(refused(Code::LegacyOrigin)),` -> `Ok(_) => return Ok(path),` in `own_staging` | F1d | F1d, T:46: expected `Refused(LegacyOrigin)`, observed `Pending(Unreadable)` | 0/1/0; 163/1/0 | **killed**, regular-file case only |
| MF1-4 | A:405-416 | E04 below: move post-request pristine after directory creation | F1a+ | F1a+, T:46: expected `LegacyOrigin` on retry, observed success | 0/1/0; 142/22/0 | **killed**, not equivalent |
| R2-owner | A:364-371 | Delete exact E05 block below | R2-history | R2-history, T:46: expected `LegacyOrigin`, observed success | 0/1/0; 162/2/0 | **killed** |
| R2-sets-tombstones | A:372-378 | Delete exact E06 block below | R2-history | R2-history, T:46: expected `LegacyOrigin`, observed success | 0/1/0; 162/2/0 | **killed** |
| R2-reader-pins | A:380 | `for root in ["reader-pins/", "writer-attempts/"]` -> `for root in ["writer-attempts/"]` | R2-history | R2-history, T:46: expected `LegacyOrigin`, observed success | 0/1/0; 162/2/0 | **killed** |
| R2-writer-attempts | A:380 | `for root in ["reader-pins/", "writer-attempts/"]` -> `for root in ["reader-pins/"]` | R2-history | R2-history, T:46: expected `LegacyOrigin`, observed success | 0/1/0; 162/2/0 | **killed** |
| R2-other-origin | A:388-393 | Delete exact E09 block below | R2-history | R2-history, T:46: expected `LegacyOrigin`, observed success | 0/1/0; 161/3/0 | **killed** |
| R3-create-Unavailable | A:597-598 | Delete `crate::server::authority::AuthorityError::Unavailable` alternative, keeping `crate::server::authority::AuthorityError::Unresolved => {` | R3-create | R3-create, T:309: observed `Refused(LegacyOrigin)`, expected `Pending(Readback)` | 0/1/0; 163/1/0 | **killed** |
| R3-create-Unresolved | A:597-598 | Delete `Unresolved` alternative, keeping `crate::server::authority::AuthorityError::Unavailable => {` | R3-create | R3-create, T:309: observed `Refused(LegacyOrigin)`, expected `Pending(Readback)` | 0/1/0; 163/1/0 | **killed** |
| R3-read-Unavailable | A:339 | `AuthorityError::Unavailable \| AuthorityError::Unresolved => {` -> `AuthorityError::Unresolved => {` | R3-read | R3-read, T:325: observed `Refused(Store)`, expected `Pending(Unreadable)` | 0/1/0; 163/1/0 | **killed** |
| R3-read-Unresolved | A:339 | `AuthorityError::Unavailable \| AuthorityError::Unresolved => {` -> `AuthorityError::Unavailable => {` | R3-read | None | 1/0/0; 164/0/0 | **survived**, reachable-path equivalence below |
| R3-pristine-read | A:362 | `Err(error) => return Err(authority_read_error(error)),` -> `Err(_) => return Err(refused(Code::Store)),` | R3-read | R3-read, T:325: observed `Refused(Store)`, expected `Pending(Unreadable)` | 0/1/0; 163/1/0 | **killed** |
| R3-new-intent-read | A:583 | Same exact expression replacement as preceding row, at the new-intent read only | R3-read | R3-read, T:325: observed `Refused(Store)`, expected `Pending(Unreadable)` | 0/1/0; 163/1/0 | **killed** |
| R3-status-503 | A:469 | `StatusCode::SERVICE_UNAVAILABLE => AuthorizationError::Pending(Pending::Unreadable),` -> `StatusCode::SERVICE_UNAVAILABLE => refused(code),` | R3-read | R3-read, T:338: observed `Refused(Publication)`, expected `Pending(Unreadable)` | 0/1/0; 162/2/0 | **killed** |
| R3-status-502 | A:470 | `StatusCode::BAD_GATEWAY => refused(Code::Store),` -> `StatusCode::BAD_GATEWAY => refused(code),` | R3-read | R3-read, T:338: observed `Refused(Publication)`, expected `Refused(Store)` | 0/1/0; 162/2/0 | **killed** |
| R3-publication | A:476 | E18 below: restore the old error-code-based publication mapper | R3-read | R3-read, T:338: observed `Refused(Publication)`, expected `Pending(Unreadable)` | 0/1/0; 162/2/0 | **killed** |
| R3-seed | A:550-551 | `.map_err(\|error\| api_error(error, Code::ReceiptBinding))?` -> `.map_err(\|_\| refused(Code::ReceiptBinding))?`, only on `seed(...)` | R3-read | None | 1/0/0; 164/0/0 | **survived**, test gap |
| R3-owner-status | A:367 | `.map_err(\|error\| api_error(error, Code::LegacyOrigin))?` -> `.map_err(\|_\| refused(Code::LegacyOrigin))?` | R2-unknown | R2-unknown, T:913 (`owner.json`): observed `Refused(LegacyOrigin)`, expected `Pending(Unreadable)` | 0/1/0; 163/1/0 | **killed** |
| R3-list-status | A:375 | Same exact expression replacement as preceding row, only on `sets.list()` | R2-unknown | R2-unknown, T:913 (`sets/`): observed `Refused(LegacyOrigin)`, expected `Pending(Unreadable)` | 0/1/0; 163/1/0 | **killed** |
| R5-target-bound | A:484 | Delete `bounded(target_bytes)?;` in `approved_publish` only | R5-input | R5-input, T:390: `env.meta.names().is_empty()` assertion failed | 0/1/0; 163/1/0 | **killed** |
| R5-canonical-config | A:485-493 | Delete exact E23 block below | R5-input | R5-input, T:390: `env.meta.names().is_empty()` assertion failed | 0/1/0; 163/1/0 | **killed** |
| R5-receipt-digest | A:605-607 | Delete exact E24 block below | R5-receipt | R5-receipt, T:46: expected `ReceiptBinding`, observed success | 0/1/0; 163/1/0 | **killed** |

`R3-Exists` is a **definition-level no-op, not an executed kill**. At A:601 the existing fallback `_ => refused(Code::LegacyOrigin)` already handles `AuthorityError::Exists`; reverting to the old unconditional `map_err(|_| refused(Code::LegacyOrigin))` does not change the result for `Exists`. H:319-324 produces `Exists` for a create conflict or mismatching unknown-write readback. The transient alternatives were therefore mutated separately, above. No `Exists -> LegacyOrigin` site disappeared, and this is not mislabeled "not applicable."

### Remaining status-mapped call sites: separately executed

To cover "each new error mapping" rather than only testing the shared helper, the following eleven additional one-site mutants reverted the local call-site mappings and the historical-archive call site. These are included in the 35 total, not a separate uncounted campaign. Every narrow selector had its own passing pristine baseline as documented above.

Exact replacement **S** is `.map_err(|error| api_error(error, Code::Store))?` -> `.map_err(|_| refused(Code::Store))?`.

Exact replacement **R** is `.map_err(|error| api_error(error, Code::ReceiptBinding))?` -> `.map_err(|_| refused(Code::ReceiptBinding))?`.

The line and enclosing call disambiguate repeated identical expressions; only that occurrence was changed. All eleven emitted `Compiling vlite`, executed narrow then broad, and passed the same whole-copy restoration check.

| ID | File:line and call | Exact edit | Killer expected (existing candidate) | Killer observed | Narrow; broad counts | Outcome |
|---|---|---|---|---|---|---|
| R3-pristine-local-status | A:355, `pristine` / `present` | S | R3-read | None | 1/0/0; 164/0/0 | **survived**, test gap |
| R3-own-staging-sync-status | A:417, `own_staging` / `sync_directory` | S | R3-read | None | 1/0/0; 164/0/0 | **survived**, Windows-equivalent only |
| R3-write-local-present-status | A:424, `write_local` / `present` | S | R3-read | None | 1/0/0; 164/0/0 | **survived**, test gap |
| R3-write-local-sync-status | A:456, `write_local` / `sync_directory` | S | R3-read | None | 1/0/0; 164/0/0 | **survived**, Windows-equivalent only |
| R3-write-local-existing-read-status | A:426, existing receipt read | R | R3-read | None | 1/0/0; 164/0/0 | **survived**, test gap |
| R3-write-local-race-read-status | A:442, `AlreadyExists` receipt read | R | R3-read | None | 1/0/0; 164/0/0 | **survived**, test gap |
| R3-write-local-readback-status | A:458, post-write receipt readback | R | R3-read | None | 1/0/0; 164/0/0 | **survived**, test gap |
| R3-seed-path-present-status | A:545, engine receipt `present` | R | R3-read | None | 1/0/0; 164/0/0 | **survived**, test gap |
| R3-seed-preflight-read-status | A:547, pre-engine receipt read | R | R3-read | None | 1/0/0; 164/0/0 | **survived**, test gap |
| R3-seed-read-status | A:553, post-engine receipt read | R | R3-read | None | 1/0/0; 164/0/0 | **survived**, test gap |
| R3-historical-archive-status | A:887-888, `open_archive_ha_at` | E35 below | Historical | Historical, T:46: observed `Refused(Publication)`, expected `Refused(Store)` | 0/1/0; 163/1/0 | **killed** |

### Exact multiline edits

All snippets are in A at the table's pristine line numbers. `DELETE` means remove precisely the shown block, including its terminating newline. Single-expression replacements in the table change only the displayed expression; surrounding whitespace is unchanged. For the two authority-create mutants, the exact common before text was:

```rust
                crate::server::authority::AuthorityError::Unavailable
                | crate::server::authority::AuthorityError::Unresolved => {
```

The corresponding after text was respectively:

```rust
                crate::server::authority::AuthorityError::Unresolved => {
```

and:

```rust
                crate::server::authority::AuthorityError::Unavailable => {
```

**E04 (MF1-4), before:**

```rust
    pristine(input, request)?;
    match std::fs::create_dir(&path) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            match std::fs::symlink_metadata(&path) {
                Ok(meta) if meta.file_type().is_dir() => {}
                Ok(_) => return Err(refused(Code::LegacyOrigin)),
                Err(_) => return Err(AuthorizationError::Pending(Pending::Unreadable)),
            }
        }
        Err(_) => return Err(AuthorizationError::Pending(Pending::Unreadable)),
    }
```

**E04, after:**

```rust
    match std::fs::create_dir(&path) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            match std::fs::symlink_metadata(&path) {
                Ok(meta) if meta.file_type().is_dir() => {}
                Ok(_) => return Err(refused(Code::LegacyOrigin)),
                Err(_) => return Err(AuthorizationError::Pending(Pending::Unreadable)),
            }
        }
        Err(_) => return Err(AuthorizationError::Pending(Pending::Unreadable)),
    }
    pristine(input, request)?;
```

**E05 (R2-owner), before -> DELETE:**

```rust
    if input
        .sets
        .owner()
        .map_err(|error| api_error(error, Code::LegacyOrigin))?
        .is_some()
    {
        return Err(refused(Code::LegacyOrigin));
    }
```

**E06 (R2-sets-tombstones), before -> DELETE:**

```rust
    let listing = input
        .sets
        .list()
        .map_err(|error| api_error(error, Code::LegacyOrigin))?;
    if !listing.sets.is_empty() || !listing.tombstoned.is_empty() {
        return Err(refused(Code::LegacyOrigin));
    }
```

**E09 (R2-other-origin), before -> DELETE:**

```rust
    let page = store
        .list_page(&format!("{prefix}seed-origins/v1/"), None, 2)
        .map_err(store_error)?;
    if page.names.iter().any(|name| name != request) || page.next_marker.is_some() {
        return Err(refused(Code::LegacyOrigin));
    }
```

**E18 (R3-publication), before:**

```rust
    api_error(error, Code::Publication)
```

**E18, after:**

```rust
    match error.code {
        "cloud_store_unavailable" => AuthorizationError::Pending(Pending::Unreadable),
        "cloud_store_failed" => refused(Code::Store),
        _ => refused(Code::Publication),
    }
```

**E23 (R5-canonical-config), before -> DELETE:**

```rust
    let reconstructed = SeedConfig::new(
        input.config.dimensions,
        Encryption::None,
        br#"{"mode":"empty"}"#,
    )
    .map_err(|_| refused(Code::Configuration))?;
    if input.config != &reconstructed {
        return Err(refused(Code::Configuration));
    }
```

**E24 (R5-receipt-digest), before -> DELETE:**

```rust
    if published.seed_receipt_digest != seed_ref.sha256 {
        return Err(refused(Code::ReceiptBinding));
    }
```

**E35 (R3-historical-archive-status), before:**

```rust
        .open_archive_ha_at(&receipt.head)
        .map_err(publication_error)?;
```

**E35, after:**

```rust
        .open_archive_ha_at(&receipt.head)
        .map_err(|error| {
            if error.code == "cloud_store_unavailable" {
                AuthorizationError::Pending(Pending::Unreadable)
            } else {
                refused(Code::Publication)
            }
        })?;
```

### F1 and R5 interpretation

MF1-1 changes only the engine's directory argument. `input.staging` there is already S', so its parent is exactly the original staging directory, not an arbitrary external path. The publication and retention paths deliberately remain unchanged: this is the smallest single edit realizing "approved engine seed in staging, not S'." F1c's required successful retry instead explicitly returned `Refused(ReceiptBinding)` at T:198; no compile failure or infrastructure error was involved.

MF1-4 is **not equivalent** to pristine code. The unmodified pristine check itself requires S' to be absent (A:351-354); creating S' first therefore makes an ordinary fresh invocation refuse after leaving an ownership marker. More importantly, in F1a+'s race the first invocation creates S' and refuses on the legacy files, but its retry sees a real directory and takes the unconditional resume branch at A:400. The exact test then observes success where repeated `LegacyOrigin` refusal was required. The observed broad result was 142 passed / 22 failed. No self-directory exemption or other compensating mutation was added.

The R5 input mutants still eventually reported their refusal codes, but too late: both failed the explicit no-remote-effects assertion at T:390. The receipt-digest mutant succeeded despite changed local receipt bytes. This is expected because A:610 constructs `/2` from the retained `seed_ref.sha256`; omitting the cross-check discards the required disagreement detector rather than necessarily creating a self-inconsistent retained chain.

## Survivors: static analysis and concrete test proposals

**These proposals were NOT implemented or executed.** All twelve rows below actually survived the two executed selectors; none is silently promoted to a kill. The existing R3-read test (T:319-343) injects remote authority reads and directly exercises `publication_error`; it does not arrange local filesystem failures. Calling the helper with a synthetic 503 alone would not kill a mutant that bypasses the helper at one call site.

### Checked equivalence / platform qualification

**R3-read-Unresolved:** equivalent for currently reachable production calls, not for arbitrary direct calls to the helper. A:336-344 maps authority errors; both callers (A:359-362 and A:580-583) pass only `AuthorityStore::read()` failures. H:251-276 shows that `read()` delegates to `read_bytes()`, whose errors are exactly `Missing`, `Invalid`, and `Unavailable`. It cannot produce `Unresolved`. That variant is synthesized by mutation/readback operations such as H:279-280 and is relevant to `create_profiled`, whose `Unresolved` mapping mutant was independently killed. Therefore deleting only the helper's `Unresolved` alternative changes no current approved-publication execution. If future callers expand, a small `authority_read_error_unresolved_is_pending` test asserting `authority_read_error(AuthorityError::Unresolved) == Pending(Unreadable)` would pin the broader helper contract; this was not executed.

**R3-own-staging-sync-status and R3-write-local-sync-status:** equivalent on this Windows build only. E:313-315 wraps `cloud_recovery::sync_directory`; `src/server/cloud_recovery.rs:368-374` performs `File::open(dir)?.sync_all()?` under `#[cfg(unix)]` and returns unconditional `Ok(())` under `#[cfg(not(unix))]`. Neither mutated error closure can run on Windows. This is **not** a cross-platform equivalence claim: Unix directory-open/fsync failures produce the relevant 503 and require Linux qualification. Proposed killing tests appear below.

### Proposed killing fixtures for every non-globally-equivalent survivor

Unless stated otherwise, the exact assertion is `Err(AuthorizationError::Pending(Pending::Unreadable))`; the mutant instead returns the refusal shown. Use only a test-owned temporary directory, restore all permissions/handles in a guard, and verify any persisted bytes are preserved. Linux permission fixtures must run unprivileged: root may bypass mode bits. Those fixtures are proposals, not evidence that they work on this Windows machine.

| Survivor | Concrete proposed test name | Setup, entry point, and distinguishing assertion |
|---|---|---|
| R3-seed | `approved_seed_database_io_503_remains_pending` | First complete an approved publication. Leave its private engine receipt readable but make the private database unreadable (Linux file mode `000`; alternatively a Windows database handle opened with `share_mode(0)`, subject to confirming the failing read). Retry `run(&env)`: the receipt precheck succeeds, `seed()` reaches database verification and returns a 503 (`E:256-264`, `E:319-334`). Assert Pending, not `Refused(ReceiptBinding)`; after releasing the fixture, retry succeeds and retained object bytes are unchanged. This tests the engine call, not the pre-engine receipt read. |
| R3-pristine-local-status | `pristine_unsearchable_staging_is_pending` | For a fresh Env on unprivileged Linux, set the staging directory mode to `000`, then call `pristine(&env.input(), &names("seed/", TENANT)[0])`. The first child `symlink_metadata` fails with access denied (`E:243-249`). Assert Pending, not `Refused(Store)`, and no request object; restore mode before cleanup. |
| R3-write-local-present-status | `local_receipt_metadata_503_is_pending` | Directly call `write_local(&env.input(), b"{}")` with a test staging directory made unsearchable as above. Assert Pending, not `Refused(Store)`. Direct invocation isolates A:424 from earlier approved-publication checks. |
| R3-write-local-existing-read-status | `existing_local_receipt_open_503_is_pending` | Create the expected local receipt with bytes `b"{}"` in a traversable test directory, then make that file unreadable with mode `000`. `present` and `symlink_metadata` still succeed; `read_regular_within` fails on open (`E:270-285`). Direct `write_local` must return Pending, not `Refused(ReceiptBinding)`, and preserve the original bytes after permissions are restored. |
| R3-write-local-race-read-status | `raced_local_receipt_open_503_is_pending` | A deterministic test-only barrier immediately after `write_local` observes absence creates the competing receipt with bytes `b"{}"` and mode `000`. Resume: `create_new` gets `AlreadyExists`, reaching A:442; its read fails. Assert Pending, not `Refused(ReceiptBinding)`, and preservation of the competing bytes. The required barrier does not currently exist; propose one narrowly at this boundary rather than an uncontrolled timing race. |
| R3-write-local-readback-status | `new_local_receipt_readback_503_is_pending` | Add a test-only barrier after the local file is synced/closed and directory sync succeeds, immediately before A:457. The barrier makes the newly written receipt unreadable. Direct `write_local` must return Pending, not `Refused(ReceiptBinding)`; release the fixture and assert the exact written bytes remain. This distinguishes failure to read from a readable-but-wrong readback. |
| R3-seed-path-present-status | `private_seed_receipt_metadata_503_is_pending` | First complete an approved publication, then on unprivileged Linux make S' unsearchable (mode `000`) without changing its parent. On retry `own_staging` can stat the directory itself, but child receipt metadata at A:545 fails. Assert Pending, not `Refused(ReceiptBinding)`, and no changed remote bytes; restore traversal and retry successfully. |
| R3-seed-preflight-read-status | `private_seed_receipt_precheck_open_503_is_pending` | Complete approved publication; leave S' traversable but make only its engine receipt unreadable. Retry: A:545 sees a regular file, A:547 fails to open it. Assert Pending, not `Refused(ReceiptBinding)`, then restore permissions and retry successfully. |
| R3-seed-read-status | `retained_engine_receipt_open_503_is_pending` | Add a narrowly scoped test-only barrier after `seed(...)` returns and before A:552. Make the receipt unreadable only then so the engine and its precheck have both succeeded. Assert Pending, not `Refused(ReceiptBinding)`, and that no intent, `/2` receipt, or authorization was newly written. Restore permissions and ensure retry succeeds. A fixture that fails the earlier read is insufficient for this mutant. |
| R3-own-staging-sync-status | `private_directory_sync_503_is_pending` | Linux-only deterministic directory-sync failure at the call immediately after successful creation in `own_staging` (A:417). A narrow test-only sync fault must return the actual `failed()` 503 from E:104-109 through E:313-315. Run approved publication; assert Pending, not `Refused(Store)`, with durable request and real S' present but no engine database; clear the fault and retry. Windows cannot exercise the real syscall path. |
| R3-write-local-sync-status | `local_publication_directory_sync_503_is_pending` | Linux-only fault at the directory sync in `write_local` (A:456), after the local file is written and synced. Direct `write_local` must return Pending, not `Refused(Store)`, while preserving the exact local bytes; clear the one-shot fault and retry with the same bytes successfully. Do not fault the earlier private-directory sync instead. |

These are deliberately site-specific tests. A small filesystem boundary seam is a trade-off for deterministic coverage of narrow races and sync failures; adding a broad filesystem abstraction is unnecessary. Permission fixtures cover the simpler paths without new production abstractions. None of the needed seams, fixtures, or tests was added in this research-only task.

## Findings, uncertainty, and recommendations

The campaign pins all four MF1 semantics on the supported Windows cases, all five R2 admission checks, both transient authority-create variants, both authority-read call sites, the shared 503/502 status mappings, historical status mapping, and all three R5 pre-effect predicates. The R2 test is parameterized over legacy history, owner-only, sets, tombstones, reader-pins, writer-attempts, and another tenant's origin (T:259-301). Its first failing parameter terminates that mutant's test, so the results prove the grouped sets/tombstones guard is load-bearing, not that every parameter independently reached its assertion in every run.

The material residual finding is **R3 local-I/O call-site coverage**, not evidence that pristine production behavior is wrong: the inspected implementation maps these 503s correctly, but its existing tests cannot detect one-site reversions. Keep the current mappings, add the focused tests above, then rerun the twelve survivors and Linux F1d. The unreachable read variant can be documented as equivalent under today's caller graph; retain its defensive mapping for future callers.

Safety refusals alone are not the complete oracle: R3 requires retryable failures to remain Pending, and R5 requires no premature effects. MF1-3 demonstrates the former distinction: accepting a non-directory still eventually refuses, but with the wrong Pending classification instead of the required permanent `LegacyOrigin`.

## NOT RUN

- **T-F1d symlink:** `Pfix_f1d_private_symlink_is_preserved` (T:250-256), including the symlink half of MF1-3: **NOT RUN (Linux required)**. Its `#[cfg(unix)]` excludes it on this Windows host.
- `Pb1_local_symlink_receipt_is_preserved_and_refused` (T:1484-1500): **NOT RUN (Linux required)** for the same reason.
- Proposed killing tests above are designs only; no test was added to the checkout or presented as executed evidence.
- M01-M23 and R4 belong to the other assigned campaign lanes and were not run here.
- Unix-only failure paths for directory syncing: **NOT RUN (Linux required)**; the corresponding Windows mutants were executed and survived as recorded.
- `R3-Exists`: **no executable delta / NOT RUN as a separate mutant**, because the specified mapping is unchanged by reverting the pre-fix mapper; it is not included in the 35 executed mutants.
- No old-suite-only mutant campaign, full workspace suite, formatter, clippy, or documentation suite was run; this assignment required the two current-base selectors and named killers, all of which were executed. There is no claim of qualification beyond those selectors and the source inspection described here.

## Cleanup and report checks actually executed

The task-specific external root, including the pristine baseline, every archive, private target, runtime directory, driver, and log, was removed after the final integrity audit. `Test-Path` confirmed that the root no longer existed. The one tool-generated overflow-output file containing campaign output was also removed. All started Cargo/test processes had completed; no persistent service was started or left running.

`git diff --check` completed without errors. `git ls-files --others --exclude-standard` listed exactly this report, and no tracked change was present. The report was checked for nonempty strict UTF-8 and the 1 MiB delivery limit. Raw temporary logs are not retained; the commands, counts, assertion evidence, exact edits, restoration hashes, and code citations above are the persistent record.

## Verdict

**Not every mutant was killed; overall qualification is INCOMPLETE.** Of 35 recompiled, independently isolated mutants, 23 were killed and exactly these 12 survived: `R3-read-Unresolved`, `R3-seed`, `R3-pristine-local-status`, `R3-own-staging-sync-status`, `R3-write-local-present-status`, `R3-write-local-sync-status`, `R3-write-local-existing-read-status`, `R3-write-local-race-read-status`, `R3-write-local-readback-status`, `R3-seed-path-present-status`, `R3-seed-preflight-read-status`, and `R3-seed-read-status`. One is equivalent through current production callers, two are Windows-only equivalences requiring Linux error-path tests, and nine are local-I/O test gaps with concrete killing-test proposals. All requested MF1, R2, and R5 Windows mutants were killed; the T-F1d symlink case remains NOT RUN (Linux required). `Exists -> LegacyOrigin` is a separately disclosed definition-level no-op, not an additional kill.
