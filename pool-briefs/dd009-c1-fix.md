# DD-009 C1 follow-up: a Linux test fix and a test-only filesystem seam

Repository mahpate/Vlite. The base is this snapshot: C1 at c9fd5b6e on HA b417e420.

Read the C1 boundary in pool-briefs/dd009-c1-capacity.md first. The module is `src/server/writer_authority/image/capacity.rs`, with its tests in `capacity/tests.rs`.

## Exclusive write scope

You may write only these two files:
- `src/server/writer_authority/image/capacity.rs`
- `src/server/writer_authority/image/capacity/tests.rs`

Rules:
- Touch no other file.
- Add no dependency and do not change Cargo.toml.
- Leave no new file in the checkout; put scratch files outside the repository.

## 1. Linux-only test bug (red on Linux, green on Windows)

`fresh_volume_is_durable_and_incomplete_or_nonempty_roots_refuse` (tests.rs about lines 246-252) creates the incomplete `capacity-v1` with `fs::create_dir`. Under umask 022 that gives mode 0755.

On Linux, `open_path` correctly refuses `Invalid("capacity directory permissions")` (capacity.rs about lines 368-370). It does so before reaching the "volume.json missing" path, so the test's `Missing` assertion fails. This was verified on Ubuntu 24.04 with rust 1.100.1.

Production behaviour is correct. Fix the test only:
- On unix, create that directory with `std::fs::DirBuilder` and `std::os::unix::fs::DirBuilderExt::mode(0o700)`. Elsewhere keep `fs::create_dir`. The assertion stays `Missing`.
- Add an explicit unix-only case. Create a `capacity-v1` and a lock file, set the directory to mode 0o755 with `fs::set_permissions` (this defeats the umask), and check:
  - `open_path` refuses `Invalid(_)`;
  - nothing is written: no volume.json and no ledger.json.

## 2. Test-only filesystem seam, so C2's startup tests can run off Linux

Today `filesystem()` refuses off Linux in every build. So `CapacityFile::check_platform` can never pass on Windows or macOS, even in test or `ha-fault-barriers` builds. Identity and measurement already have test and barrier paths there.

Add the following, mirroring `inject_measurement` exactly:
- The function: `#[cfg(any(test, feature = "ha-fault-barriers"))] pub(in crate::server) fn inject_filesystem(root: &Path, name: Option<&str>)`.
  - The latest injection per root wins.
  - `None` means unreadable.
- In those builds, `filesystem(root)` consults the injection table first, on every OS:
  - `Some(name)` returns `Ok(name)`;
  - `None` returns `Err(Unknown::Unreadable(..))`.
- With no injection for the root, `filesystem(root)` falls back to native: Linux statfs, and the existing refusal elsewhere.
- Default builds (neither test nor ha-fault-barriers) keep exactly the same behaviour.

Tests (each must pass on both Windows and Linux):
- The test fills in the file's `platform` fields: os, architecture, the SHA-256 of `std::env::current_exe()`, and an injected filesystem name equal to `platform.filesystem`. `check_platform` returns Ok.
- An injected name that differs refuses `Invalid`.
- An injected `None` refuses `Invalid`.
- On Linux without injection, the native statfs name still decides; the existing platform test keeps passing.

## Red-first evidence

Commit the tests first and show them failing.
- On Windows, the seam tests are the red ones.
- The Linux fix cannot run on Windows; say so explicitly.

Then add the code. One commit is fine if the commit message records the red run.

## Checks to run on Windows (report each result in the commit message)

- `cargo fmt --all -- --check`
- `cargo clippy --locked --features server --lib -- -D warnings`, and the same with `--features server,ha-fault-barriers`
- `cargo test --locked --features server --lib -- server::writer_authority::image::capacity`, and the same with `--features server,ha-fault-barriers`
- Three mutants. Apply one at a time, run the capacity tests, then restore. All three must be killed.
  - M1: `filesystem` ignores the injection table.
  - M2: a `None` injection is treated as `Ok("ext4")`.
  - M3: the filesystem drift comparison in `check_platform` is skipped.

Do not claim any Linux result you did not run.
