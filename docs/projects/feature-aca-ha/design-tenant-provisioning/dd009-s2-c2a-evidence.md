# DD-009 S2 C2a: probe implementation evidence

## Status and scope

Implemented `vlite-server writer-image-probe --writer-image-root <dir>` within
the frozen C2a write scope. There are no dependency, manifest,
`writer_authority.rs`, authority-dispatch, or environment-fallback changes.
The capacity change extracts `observe_platform`; the existing platform check
still refuses every mismatch or unobservable value with
`Invalid("capacity platform drift")`.

**Acceptance is not fully verified:** this peer runs Windows, without WSL.
Native Linux P3, P8, C1 and the Linux PM3/PM7 kills need coordinator replay.
The prescribed insertion order also conflicts with rustfmt, as detailed below.
No Linux result or all-eight-mutants-killed result is claimed.

**Update (S2, 2026-12-03):** the Linux replay at the end of this record
completes acceptance: native P3, P8, C1 and P5's 0500 case pass, and PM3 and
PM7 are killed.

Base: `bc1d1a8d2de045a15cc76ae62bcb624b73bf4018`.
Tools: `rustc 1.99.1 (58cf8f9c3 2026-10-13)`,
`cargo 1.99.1 (5f94df478 2026-08-27)`.

All build products, raw logs, the mutation runner and the isolated mutation
source copy are outside the checkout, under:

```text
C:\Users\mahpate\.copilot\session-state\00b04040-8d29-4c20-ad8f-9100ce8bbb84\files
```

In the commands below, `<OUT>` means that directory. Normal Cargo checks add
`--target-dir <OUT>\c2a-target`; mutation runs instead use
`--target-dir <OUT>\c2a-mutation-target --config profile.dev.debug=0`.
Counts below are the final, top-level harness summaries; logs also retain
the existing nested capacity-process-worker test output.

## Red first, then green

Before implementing the probe or CLI dispatch, the new unit tests compiled
against a deliberately nonfunctional command returning
`Err("probe not implemented")` and a no-op injection seam. The CLI tests ran
against the existing binary, which did not recognize the new verb.
These were behavioral failures, not compiler failures.

```text
cargo test --locked --features "server ha-fault-barriers" --lib -- server::writer_authority::image::probe
  RED: 0 passed; 7 failed; 0 ignored; 3477 filtered out; exit 101
cargo test --locked --features server --test server_cli -- writer_image_probe
  RED: 0 passed; 2 failed; 0 ignored; 33 filtered out; exit 101
```

Raw logs: `c2a-red-unit.log`, `c2a-red-cli.log`.

| ID | Binding test name | Recorded red | Final green |
|---|---|---|---|
| P1 | `the_manifest_has_exactly_the_schema_keys_and_types` | Command returned the stub error | Passed, both feature sets |
| P2 | `the_platform_is_the_running_binary_os_architecture_and_filesystem` | Command returned the stub error | Passed, both feature sets |
| P3 | `a_capacity_file_built_from_the_manifest_passes_check_platform` | Command returned the stub error, barrier build | Passed with barriers; native Linux not run |
| P4 | `an_absent_root_is_measured_through_its_parent_and_never_created` | Command returned the stub error | Passed, both feature sets |
| P5 | `the_probe_writes_nothing` | Command returned the stub error | Passed, both feature sets; Linux 0500 case not run |
| P6 | `a_file_symlink_or_missing_parent_root_is_refused` | Wrong error prefix from stub | Passed, both feature sets, including Windows directory symlinks |
| P7 | `an_unmeasurable_value_is_refused_never_zero` | Wrong error prefix from stub | Passed, both feature sets |
| P8 | `the_volume_is_statvfs_of_the_measured_directory` | Not run: Linux-only | Not run: Linux-only |
| C1 | `the_binary_prints_one_manifest_line_with_its_own_sha256` | Not run: Linux-only | Not run: Linux-only |
| C2 | `the_binary_refuses_its_arguments_and_reads_no_environment` | Binary produced the server startup error shape rather than the command error | Passed, both feature sets |
| C3 | `the_probe_is_in_release_builds` | Binary stderr was not the command's single JSON error | Passed in server-only and barrier builds |

Final explicit probe selector: **6 passed, 0 failed, 0 ignored, 3438 filtered
out** with `server` (`c2a-green-unit.log`); **7 passed, 0 failed, 0 ignored,
3477 filtered out** with `server ha-fault-barriers`
(`c2a-green-unit-barriers.log`). The barrier writer-authority regression run
also reran all seven successfully.

Final CLI probe selector with barriers: **2 passed, 0 failed, 0 ignored,
35 filtered out** (`c2a-cli-barriers.log`). The server-only full CLI suite
includes both runnable CLI acceptance tests. C3's server-only run proves the
verb is not gated behind test/fault-barrier features; this was not an
optimized `--release` build.

P2 independently hashes `current_exe()` and compares explicit OS/architecture
constants and the injected filesystem, not `observe_platform` against itself.
P5 snapshots names, lengths, modes and modification times. P8 includes an
independent `libc::statvfs` comparison and a deterministic sample with distinct
`f_bfree` and `f_bavail`, plus zero-size/inode and overflow refusals.

## Single-edit mutation experiments

Each mutation was applied alone in `<OUT>\c2a-mutants`, an extracted base
snapshot with only the implementation/test files overlaid. The two mutable
source files were restored between experiments and after the final run.
The checkout was never mutated for these experiments.

Runner: `<OUT>\c2a-mutate.py`; machine-readable results:
`<OUT>\c2a-mutants.json`; individual complete logs: `c2a-PM1.log` through
`c2a-PM8.log`. No compiler error is counted as a kill.

Every unit invocation used:

```text
cargo test --locked --features "server ha-fault-barriers" --lib -- <fully-qualified-test> --exact
```

PM6 used `--test server_cli` instead of `--lib`. Each invocation also used
the external mutation target/config described above.

| Mutant | Single edit | Named test | Observed result |
|---|---|---|---|
| PM1 | Insert `fs::create_dir(root)` in the absent-root branch | P4 `an_absent_root_is_measured_through_its_parent_and_never_created` | Killed: 0 passed, 1 failed, 3483 filtered out; exit 101 |
| PM2 | Replace root `symlink_metadata` with following `metadata` | P6 `a_file_symlink_or_missing_parent_root_is_refused` | Killed: 0 passed, 1 failed, 3483 filtered out; exit 101 |
| PM3 | Replace `f_bavail` with `f_bfree` | P8 `the_volume_is_statvfs_of_the_measured_directory` | Not exercised: 0 tests selected, 3484 filtered out; exit 0; Linux-only code/test |
| PM4 | Return an all-zero measurement for injected `None` | P7 `an_unmeasurable_value_is_refused_never_zero` | Killed: 0 passed, 1 failed, 3483 filtered out; exit 101 |
| PM5 | Replace the returned executable hash with 64 zeroes | P2 `the_platform_is_the_running_binary_os_architecture_and_filesystem` | Killed: 0 passed, 1 failed, 3483 filtered out; exit 101 |
| PM6 | Add `VLITE_WRITER_IMAGE_ROOT` fallback for the missing root flag | C2 `the_binary_refuses_its_arguments_and_reads_no_environment` | Killed: 0 passed, 1 failed, 36 filtered out; exit 101 |
| PM7 | Return `std::env::consts::FAMILY` instead of `OS` | P2 `the_platform_is_the_running_binary_os_architecture_and_filesystem` | Survived locally: 1 passed, 0 failed, 3483 filtered out; exit 0; both constants equal `windows` here |
| PM8 | Remove the filesystem comparison in `check_platform_path` | Existing C1 capacity test `injected_filesystem_drift_refuses_platform` | Killed: 0 passed, 1 failed, 3483 filtered out; exit 101 |

Thus **6 killed, 1 unexercised, 1 platform-equivalent survivor** on this
Windows peer. PM3 and PM7 require Linux replay, not an invented local kill.
P1-P8 unit selectors are prefixed
`server::writer_authority::image::probe::tests::`; C1-C3 CLI selectors are
prefixed `writer_image_probe::`. PM8's selector is
`server::writer_authority::image::capacity::tests::injected_filesystem_drift_refuses_platform`.

## Required checks

All seven explicitly requested commands were invoked. Cargo compilation
output was directed outside the checkout as described above.

| Command (external target flag elided) | Result | Raw log |
|---|---|---|
| `cargo fmt --all -- --check` | Failed, exit 1: exactly the two frozen-order conflicts below | `c2a-fmt.log` |
| `cargo clippy --locked --features server --lib --tests --bins -- -D warnings` | Passed, exit 0 | `c2a-clippy-server.log` |
| `cargo clippy --locked --features "server ha-fault-barriers" --lib --tests -- -D warnings` | Passed, exit 0 | `c2a-clippy-barriers.log` |
| `cargo test --locked --features server --lib -- server::writer_authority` | 112 passed, 0 failed, 0 ignored, 3332 filtered out; exit 0 | `c2a-authority.log` |
| `cargo test --locked --features server --test server_cli` | 35 passed, 0 failed, 0 ignored, 0 filtered out; exit 0 | `c2a-cli.log` |
| `python tests\api_reference.py` | Passed: all 952 public items documented; exit 0 | `c2a-api.log` |
| `cargo test --locked --features server --lib` | 3434 passed, 0 failed, 10 ignored, 0 filtered out; exit 0 | `c2a-full-lib.log` |

Additional barrier regression:
`cargo test --locked --features "server ha-fault-barriers" --lib -- server::writer_authority`
passed **152 tests, 0 failed, 0 ignored, 3332 filtered out**
(`c2a-authority-barriers.log`). Existing C1 capacity tests remain unchanged
and pass in both regression configurations.

### Frozen insertion order versus rustfmt

The frozen contract explicitly requires the added probe module line directly
after `mod reader` in `image.rs` and the added probe re-export directly after
the existing writer-authority re-export in `server.rs`. Those exact positions
are preserved. Rustfmt wants `probe` before `reader` and the probe re-export
before the existing grouped re-export, respectively.

The final formatting check reports only those two reorderings. Applying them
would violate the normative positions and the one-added-line scopes.
All new probe/test code is rustfmt-formatted; no configuration, suppression,
extra blank separator, or out-of-scope edit was introduced to mask the
conflict. Coordinator resolution is needed.

### What did not run

No native Linux build, Linux P3/P8/C1 execution (red or green), Linux 0500
case, or Linux PM3/PM7 kill was possible: `wsl --list --quiet` reports that
WSL is not installed. P3 did run red and green using the explicitly permitted
Windows fault-barrier root-validation path. The full library suite retained
its 10 ignored tests. The broader workspace/all-target/all-feature Clippy
matrix from the general split preamble was not run; the two feature-specific
Clippy commands explicitly requested for this task were run instead.

## Replay on the S2 branch and native Linux results (S2, 2026-12-03)

**Merge.** `27fb9ac4` (pool `a1efaac4`, plus the coordinator's commit that
applies rustfmt's order to the two frozen declarations) is merged into
`mahpate-ha-s2-disposable-image` as `4ae24efc`. That order resolves the
frozen-order conflict above.

**A batch CI failure, then the fix.** On native Linux (ubuntu-latest stable,
ubuntu-arm and the docker job), P3 failed: `validate_root` refused the
fixture's 0755 temporary directory (`writer_image_root_unverified: … has mode
755; group and other must have no access`). The refusal was correct and the
fixture was wrong; a Windows peer cannot see mode bits. `a1bc334f` sets the
root to 0700 on Unix before `validate_root` (test only).

**Linux runs** (WSL Ubuntu 24.04, rustc 1.99.1, kernel
6.18.58.1-microsoft-standard-WSL2, as root: euid 0, umask 0022):

- Tree `2ee10cbb` (this slice with the P3 fix, plus C2b and its ruling):
  - `cargo test --locked --features server --lib -- server::writer_authority::image`:
    78 passed, 1 failed. With `server ha-fault-barriers`: 78 passed, 1 failed.
    All eight probe tests pass in both builds, among them native P3, P8 and
    P5 with its 0500 case. The failure is C2b's J12, fixed in `37f4b3d2`
    (C2b evidence).
  - `cargo test --locked --features server --test server_cli -- writer_image_probe`:
    3 passed (C1, C2 and C3; C1 runs natively for the first time). With
    `server ha-fault-barriers`: 3 passed.
- Tree `d44d6c32` (the push): the image module passes 79 of 79 in both
  builds, as root and again as an unprivileged user (uid 65534, no
  capabilities). Only that user run shows that P5's 0500 case needs no write
  access: root ignores directory permission bits. The commands are listed
  with the C2b evidence's checks.

**Mutants** (Linux, single edits in copies outside the checkout,
`cargo test --locked --features server --lib -- server::writer_authority::image::probe`,
base `2ee10cbb`):

| Mutant | Single edit | Observed result |
|---|---|---|
| PM3 | `.f_bavail` replaced by `.f_bfree` in `probe.rs` | Killed by P8 `the_volume_is_statvfs_of_the_measured_directory`: 7 passed, 1 failed (`available_bytes` 678,708,187,136, outside the independent `f_bavail` window) |
| PM7 | `std::env::consts::OS` replaced by `FAMILY` in `capacity.rs` | Killed by P2 `the_platform_is_the_running_binary_os_architecture_and_filesystem`: 7 passed, 1 failed (the manifest says `unix`; the test expects `linux`) |

All eight named mutants are now killed: PM1, PM2, PM4, PM5, PM6 and PM8 on
the peer, PM3 and PM7 here.