# DD-009 S6 slice C1: the writer-image capacity input and volume ledger (pool brief)

Repo mahpate/Vlite. Base: HA b417e420 plus this brief file. Test-first. The S2 owner wrote the boundary below and agreed the split; the coordinator approved it. C2 (S2 session) wires this module later. You build C1 only.

## Coordinator rulings (record them in the evidence doc)

1. The atomic replacement of `{root}/capacity-v1/ledger.json` is allowed. It is S2-owned volume capacity metadata, not an image root, a retained payload or an archive object (decision 24(j)). Conditions:
   - it is the only replacement under `capacity-v1`;
   - `volume.json` and `ledger.lock` are never replaced or removed;
   - a leftover tmp file is never deleted and counts in U;
   - nothing under `capacity-v1` is ever deleted.
2. `check_platform` enforces the binary digest and the filesystem name at startup (the wiring plan's "binary/platform drift keeps startup closed"). The S7 and S8 capacity-file generators must write the SHA-256 of the exact binary they run.
3. Only a fresh root initializes. A root that has attempts but no `capacity-v1` refuses.
4. New code `writer_image_capacity_invalid` (409) for the file. C2 adds its status mapping and runbook row; C1 only produces the error text.
5. C2's startup order is S2's (not your work).

## Write scope (exclusive; nothing else)

- NEW `src/server/writer_authority/image/capacity.rs`
- NEW `src/server/writer_authority/image/capacity/tests.rs`
- In `src/server/writer_authority/image.rs`, exactly one line: `pub(in crate::server) mod capacity;` next to `mod root;`.
- NEW `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-s6-slice-c1-capacity.md`, the evidence: the rulings above, RED output, GREEN, the mutant table and validation.

Don't add or change dependencies: serde/serde_json, sha2, getrandom, libc (optional, already used by compaction.rs:1178) and `std::fs::File::lock` (MSRV 1.89) are enough. No flag, startup wiring or `refusal_status` edit. Keep scratch files and mutant logs outside the checkout.

## Module `crate::server::writer_authority::image::capacity` (every item `pub(in crate::server)`)

### Constants
- `CAPACITY_SCHEMA = "vlite.writer-image-capacity/1"`
- `MAX_CAPACITY_FILE_BYTES: u64 = 16 * 1024`
- `CAPACITY_DIR = "capacity-v1"`, which cannot collide with S2's hex lineage fingerprints.

### Types
- `struct CapacityFile { measurement_profile_id, measurement_sha256, platform: Platform, budget_bytes, overhead_bytes, free_reserve_bytes, restore_envelope: RestoreEnvelope, file_sha256 }`. `file_sha256` is the SHA-256 of the exact bytes read.
- `struct Platform { os, architecture, filesystem, binary_sha256 }`
- `struct RestoreEnvelope { max_database_bytes, max_bundle_bytes, max_replay_segment_bytes, max_restored_bytes, additional_peak_bytes, additional_peak_inodes }`

The fields follow docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-s6-wiring.md section 4.3. The file's `writer_profile` must be exactly `disposable-v1`; it is not stored.

### CapacityFile methods
- `load(path: &Path) -> Result<Self, String>` and `parse(bytes: &[u8]) -> Result<Self, String>`.
  - Errors read `writer_image_capacity_invalid: <reason>` and never quote file content.
  - `load` reads at most MAX+1 bytes from a regular file and refuses more.
  - `parse` is strict:
    - `deny_unknown_fields` at every level, and duplicate keys refused;
    - every number is a JSON integer that fits in u64;
    - the schema is exact;
    - ids are 1-128 characters of `[A-Za-z0-9._-]`; digests are 64 lowercase hex;
    - it refuses `budget_bytes == 0`, `additional_peak_inodes == 0` and `max_restored_bytes < max_database_bytes`.
- `measurement() -> image_quarantine::MeasurementProfile { measurement_profile_id, capacity_profile_digest: file_sha256 }`.
- `check_platform(&self, root: &Root) -> Evidence<()>` returns `Unknown::Invalid` on any drift:
  - `os` and `architecture` must equal `std::env::consts::{OS, ARCH}`;
  - `filesystem` must equal the root's statfs magic name: `ext4` for 0xEF53, `xfs`, `tmpfs`, `overlay`, `btrfs`, otherwise `0x<hex>`;
  - `binary_sha256` must equal the SHA-256 of `std::env::current_exe()`.
- `restore_peak(&self, plan: &cloud_backup::archive::RestorePlan) -> Evidence<image_quarantine::Peak>`. It refuses `Unknown::Capacity` (checked arithmetic, equality admitted) if any of these holds:
  - database > max_database_bytes;
  - bundle > max_bundle_bytes;
  - segments > max_replay_segment_bytes;
  - database + segments > max_restored_bytes;
  - `plan.needed()` > additional_peak_bytes.

  Otherwise it returns `Peak { additional_bytes: additional_peak_bytes, inodes: additional_peak_inodes }`, the constant envelope P.

### Volume and Work
- `#[derive(Clone)] struct Volume`, which is Send + Sync:
  - `open(root: &Root, file: &CapacityFile) -> Evidence<Volume>`
  - `id(&self) -> &str`
  - `work(&self, owner: &str /* 32-hex attempt nonce */, work: &str /* "restore" or a spool name */) -> Work`
  - `release(&self, reservation: &str, bytes: u64, inodes: u64) -> Evidence<()>`
  - `outstanding(&self, reservation: &str) -> Evidence<Peak>`
- `#[derive(Clone)] struct Work` with `impl image_quarantine::CapacityReservation for Work` (`sample`, `reserve_atomic`). The sample is volume-wide; the reservation is recorded under its owner and work.
- In `cfg(any(test, feature = "ha-fault-barriers"))` builds only: `struct Measured { used, available_bytes, available_inodes }` and `inject_measurement(root: &Path, measured: Option<Measured>)`. The latest injection per root wins, and `None` means unmeasurable. (S2's flow tests will use this instead of `image::inject_free_bytes`.)

## The ledger, on the root

Everything lives under `{root}/capacity-v1/` (mode 0700) and is never removed:
- `volume.json`: create_new, fsynced, never rewritten. `{"schema":"vlite.writer-image-volume/1","volume":<32 hex>,"device","inode","filesystem_id","created_unix_ms"}`.
- `ledger.lock`: the cross-process lock target, never removed or replaced.
- `ledger.json`: `{"schema":"vlite.writer-image-ledger/1","volume","revision" (>= 1),"reservations":[{"id" (32 hex),"owner","work","bytes","inodes","peak_bytes","peak_inodes","sample_revision"}]}`. `bytes` and `inodes` are the outstanding amounts. R and reserved_inodes are their sums.

Every write happens under the exclusive lock, in this order:
1. write `ledger.json.<16 hex>.tmp` (create_new, 0600);
2. fsync it;
3. rename it over `ledger.json`;
4. fsync the directory;
5. read it back.

## The volume-ID rule

- First open, under the lock:
  - mkdir `capacity-v1`, create the lock file and take the lock;
  - write `volume.json` and ledger revision 1;
  - the volume ID is 16 getrandom bytes, redrawn if all zero;
  - it records the root's `(st_dev, st_ino)` from an fstat of the opened root, and the statfs `f_fsid`;
  - this is allowed only on a root holding nothing but `capacity-v1`. A root with attempts and no `capacity-v1` refuses `Unknown::Missing`, because its lifetime is unprovable;
  - a racing opener blocks on the lock, then reads;
  - `volume.json` missing after init (a crash mid-init) refuses `Missing`, failing closed.
- Every open compares the recorded device, inode and fsid with the root as it is now. A mismatch refuses `Unknown::Invalid` (a reincarnated or aliased root). The ID is never derived from the path.
- Off Linux:
  - default (non-test, non-barrier) builds refuse `Unknown::Unreadable`;
  - `cfg(any(test, feature = "ha-fault-barriers"))` builds record and check the canonical root path only, and measure only by injection.

## Measurement (Linux)

- U is an lstat walk of the whole root that never follows symlinks.
  - Each `(dev, ino)` counts once, as `st_blocks * 512`, including directories and `capacity-v1`.
  - An entry on another device refuses `Invalid`.
  - Any error refuses `Unreadable`, never 0.
  - More than 100,000 entries refuses `Unreadable`.
  - H covers the residual of deleted-but-open files.
- Available space comes from statvfs: `f_bavail * f_frsize` (checked) and `f_favail`. `f_files == 0` refuses `Unreadable`.

## Transactions

- `sample`, under the shared lock: the ledger plus a fresh measurement. `writer_profile` is `disposable-v1`, `measurement: Some(file.measurement())`, and `revision` is the ledger revision.
- `reserve_atomic`, under the exclusive lock:
  - The lock wait is a `try_lock` loop with a 10 s deadline, then `Unknown::Changed`.
  - If the revision differs from `sample.revision`, or any sample field taken from the file or the ledger differs now: `Changed`.
  - Measure fresh, then recheck `U+R+P+H <= C`, `R+P+free_reserve <= available_bytes` and `reserved_inodes+peak.inodes <= available_inodes`. The arithmetic is checked and equality is admitted; if any check fails, `Capacity`.
  - A peak of 0 bytes or 0 inodes: `Invalid`.
  - Then append the record, write revision+1 and read it back. An ambiguous write is `Persistence`, and a reservation that is visible stays charged.
  - Return `Reservation { id, sample_revision: sample.revision, peak }`.
- `release`, under the exclusive lock: an absent ID is `Missing`; more than the outstanding amount is `Invalid` and changes nothing. The write is durable and read back.
- `outstanding`: read only.

## Platform note (the pool machines are Windows)

- Keep the Linux syscalls (lstat, fstat, statvfs, statfs) as thin `cfg(target_os = "linux")` wrappers. Put the walk, accounting, ledger and identity logic in platform-neutral functions, so their tests run on Windows with injected measurement.
- Linux-only tests are `cfg(target_os = "linux")`; the coordinator runs them in WSL.
- Try `rustup target add x86_64-unknown-linux-gnu`, then `cargo clippy --locked --target x86_64-unknown-linux-gnu --features "server ha-fault-barriers" --lib --tests -- -D warnings`. If it fails for a toolchain reason (C dependencies), record that and move on.

## Tests (red-first)

Add the tests first against stubs that return errors. Run them and paste the failing output into the doc, then implement.

- The parser: every refusal listed above.
- The envelope: each limit admitted at equality and refused at +1.
- Init:
  - a first open on an empty root;
  - `Missing` on a non-empty root;
  - a reincarnated root refuses (rename the root away and recreate it; this is Linux-only for inode identity).
- A stale revision refuses (the CAS).
- Each inequality is admitted at equality and refused at +1.
- An injected unmeasurable value refuses, with nothing written.
- A child process that reserves and exits stays charged.
- An over-release refuses.
- The two real contender processes:
  - re-exec the test binary twice at a boundary where exactly one fits (as control_tests.rs re-execs itself);
  - exactly one succeeds, and the ledger then holds one reservation;
  - use real measurement on Linux and the same injected measurement elsewhere.

## Mutants (run each, restore, and record killed or survived; mark Linux-only ones "Linux: coordinator replays")

- an in-process mutex instead of `File::lock`;
- unknown usage counted as 0;
- a subtree skipped in U;
- the CAS skipped;
- no fresh measurement in `reserve_atomic`;
- an ID derived from the path, or the identity check skipped;
- an over-release clamped instead of refused;
- `<` instead of `<=`;
- `f_files == 0` accepted.

## Validate

- `cargo fmt --check`
- `cargo clippy --locked --workspace --all-targets --all-features -- -D warnings`
- `cargo test --locked --features server --lib -- server::writer_authority::image::capacity`
- `cargo test --locked --features "server ha-fault-barriers" --lib -- server::writer_authority::image::capacity`
- `cargo test --locked --features server --lib` (the whole library, once at the end)

Make one commit, "DD-009 S6 slice C1: writer-image capacity input and volume ledger (test-first)", ending with:
Co-authored-by: Copilot App <223556219+Copilot@users.noreply.github.com>
