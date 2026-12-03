# DD-009 C1'': capacity module review fixes (code task)

Repository mahpate/Vlite. The base is this snapshot: C1' at bd1b126f, plus this brief and the C1 boundary.
- C1' = C1 c9fd5b6e plus the Linux test fix and the test-only `inject_filesystem` seam.
- The boundary is `pool-briefs/dd009-c1-capacity.md`.

Read the boundary first. It still binds, except where a ruling below amends it.

The module is `src/server/writer_authority/image/capacity.rs`, with its tests in `capacity/tests.rs`. A review of C1 found the items below, and the coordinator has ruled on each one. Implement exactly these rulings. Finding numbers (F1-F15) are the review's.

## Exclusive write scope

You may write only these three files:
- `src/server/writer_authority/image/capacity.rs`
- `src/server/writer_authority/image/capacity/tests.rs`
- `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-s6-slice-c1-capacity.md` (the C1 evidence doc)

Rules:
- Touch no other file.
- Add no dependency and do not change Cargo.toml.
- Keep the signatures other modules use unchanged:
  - `CapacityFile::{load, parse, measurement, check_platform, restore_peak}`;
  - `Volume::{open, id, work, release, outstanding}`;
  - the `image_quarantine::CapacityReservation` impl for `Work`;
  - `inject_measurement` and `inject_filesystem`.
  - The one addition allowed is R5's test/barrier-only `inject_walk_cap`.
- The on-disk formats are unreleased. Change `ledger.json` in place, with no migration, and keep the schema strings.
- Put every scratch file, mutant copy and log outside the checkout. Leave no new file in it.

## Rulings

### R1. Bind the capacity file in the ledger (F1)

`ledger.json` gains `"file_sha256"`, 64 lowercase hex. It is the digest of the capacity file under which the outstanding charges were admitted.
- Initialization writes the opening process's `CapacityFile::file_sha256`.
- `read_ledger` validates the field.

In `sample` and `reserve_atomic`, a ledger bound to a different digest than the process's own file:
- refuses `Invalid("capacity file mismatch")` and writes nothing, while any reservation has `bytes > 0` or `inodes > 0`;
- otherwise (no outstanding charge):
  - `sample` proceeds;
  - `reserve_atomic` rebinds. The same durable write that appends the new record sets `file_sha256` to its own digest, and the revision increments as now. So a sample taken before a rebind refuses `Changed` through the revision CAS.

`release` and `outstanding` do not check the binding.

Tests are platform-neutral, with injected measurement. Use two `Volume` handles on one root, opened with two capacity files that differ only in `budget_bytes`:
- (a) A reserves. B's `sample` and `reserve_atomic` refuse `Invalid`, and the ledger stays byte-identical.
- (b) A releases fully. B reserves, and the ledger is now bound to B's digest.
- (c) A's `sample` refuses `Invalid` while B's charge is outstanding.
- (d) A samples while the ledger is drained. B then rebinds by reserving. A's `reserve_atomic` with its old sample refuses `Changed`.

### R2. Cross-process admission evidence (F2)

Today, with `admit` forced to `Ok`, `two_real_processes_cannot_oversubscribe_and_exit_stays_charged` still passes, because the CAS alone refuses the second child.

Change it as follows:
- Each child, on `Changed`, takes a fresh sample and retries once.
- With the budget at which exactly one reservation fits, require the outcomes to be exactly {Ok, Capacity}.
- Add a control run with the budget raised by one reservation's peak. There both children succeed, and the ledger then holds two charges.
- Keep `assert!(!bypassed)`.

### R3. Bounded ledger reads, bounded growth (F4)

1. Read `ledger.json` and `volume.json` with a bounded read into a buffer: `take(LIMIT + 1)`, then `serde_json::from_slice`. Never `from_reader` on a raw `File`.
   - Above the limit refuses `Invalid`.
   - Add the constants `MAX_LEDGER_BYTES` and `MAX_VOLUME_BYTES`. Choose their values and justify them in the evidence doc (suggested: 1 MiB and 4 KiB).
2. Compaction (this amends the boundary). When `release` brings a reservation's `bytes` and `inodes` both to zero, that same write removes the record.
   - `outstanding` and `release` then refuse `Missing` for that ID, as for any absent ID.
   - The ledger therefore holds only outstanding charges.
3. A ledger write whose serialized size would exceed `MAX_LEDGER_BYTES` refuses `Capacity` before writing anything.

Tests:
- A ledger exactly at the limit reads; one byte over refuses `Invalid`.
- A full release removes the record: `outstanding` then refuses `Missing`, and the revision still increments.
- A partial release keeps the record.
- A write that would exceed the limit refuses, and the ledger stays byte-identical.

### R4. The volume ID never depends on the path (F5)

Test:
1. Initialize a root.
2. Remove the whole root.
3. Create an empty root at the same path.
4. Open it: the new `id()` differs.

On Linux, also assert that the old `Volume` handle refuses its next operation, because the identity changed. Off Linux, test builds use the canonical path as identity, so assert only that the ID differs.

### R5. Make the vacuous tests real (F6, F7)

- **Size bound.** Pad a valid capacity document with trailing whitespace:
  - to exactly `MAX_CAPACITY_FILE_BYTES`: accepted by both `parse` and `load`;
  - to MAX + 1: refused by both.
- **u64 overflow.** Set `budget_bytes` to 18446744073709551616 inside an otherwise valid document: refused.
- **Walk cap.** Make the entry cap a parameter of the walk function; production passes a constant 100_000.
  - Test the cap logic with a small cap: exactly `cap` entries (root included) are accepted, and `cap + 1` refuses `Unreadable`.
  - Pin the production constant at 100_000, which the boundary requires.
- **Native walk errors are never counted as zero** (Linux mutant LM6).
  - Add a test/barrier-only seam, `#[cfg(any(test, feature = "ha-fault-barriers"))] pub(in crate::server) fn inject_walk_cap(root: &Path, cap: Option<usize>)`. Mirror `inject_measurement`: the latest value per root wins, and `None` clears it.
  - The native measurement path uses the injected cap for that root instead of 100_000. Default builds are unchanged.
  - Add a `cfg(target_os = "linux")` test: a root holding three entries, with an injected cap of 2, makes the native measurement (`sample` or `measure`) refuse `Unreadable`. That kills the mutant `let used = walk(..).unwrap_or(0);` in the native path.
  - This test cannot run on the pool; say so. The coordinator runs it on Linux.

### R6. Lock and identity hardening (F8, F9)

- `Volume::locked` must check the root identity after the lock is acquired. It may also check before.
- On Linux, after locking `ledger.lock`, compare the locked file's (dev, ino) from fstat with `symlink_metadata` of the path. A mismatch refuses `Invalid("capacity lock replaced")`.

### R7. Small correctness fixes (F12-F15)

- `CapacityFile::load` on Linux: open with `O_NOFOLLOW | O_NONBLOCK` through `std::os::unix::fs::OpenOptionsExt::custom_flags` (libc constants). Keep the fstat regular-file check.
- Open metadata files read-only for pure reads. Use read-write only where a lock or a write needs it.
- An overflow while summing a ledger refuses `Invalid("capacity ledger")` from `read_ledger`, not `Capacity`.
- `release(id, 0, 0)` refuses `Invalid("empty release")` and changes nothing: no revision increment.
- Linux statfs magic: convert with `as u32 as u64`, so 32-bit targets do not sign-extend.
- The test/barrier injection tables for measurement and filesystem: key and look up by the canonicalized root path, falling back to the given path when canonicalization fails.

### R8. Documentation only (F3, F10, F11), in the evidence doc

- **F3.** The identity (st_dev, st_ino, f_fsid) is strict.
  - After a remount or reboot that changes it, every operation refuses `Invalid("volume identity")`: fail closed.
  - Recovery is an operator action: replace the volume. On ACA the writer image root is the replica's EmptyDir, which a new replica replaces.
  - C2's runbook (the S2 owner) records the operator path.
- **F10.** The overhead H in the capacity file must cover the ledger plus one temporary copy, that is, at most 2 x MAX_LEDGER_BYTES. Record this as a requirement on the capacity-file generator (decision 24(d)).
- **F11.** These stay charged by design:
  - a crashed attempt's outstanding remainder;
  - leftover `ledger.json.*.tmp` files.

  Reclaiming them is C2's decision (S2). Record it as an open item.
- Add a table: finding, ruling, change, test, mutant result.

## Red first

For R1, R2, R3, R4, R5, and R7's overflow and empty-release items:
1. Add the test first.
2. Run it against the current code and record the failing test names in the commit message.
3. Then fix.

## Mutants

Run these on Windows. Apply one at a time to a copy outside the checkout, run the capacity tests, then restore. Each must be killed; report the killing tests.
- M1: no size bound (`parse`'s size check becomes `if false`, and `load` uses `take(u64::MAX)`): R5.
- M2: the volume ID is the first 32 hex of SHA-256 of the root path: R4.
- M3: `admit` always returns Ok. It must now also be killed by the two-process test (R2).
- M4: walk cap 100_001: R5.
- M7: the binding check is removed: R1.
- M8: compaction is removed: R3.
- M9: the ledger read bound is removed: R3.
- LM6 (Linux only; the coordinator runs it): the native walk error is counted as 0. It must be killed by R5's Linux walk-cap test.

## Checks on Windows

Report each result in the final commit message.
- `cargo fmt --all -- --check`
- `cargo clippy --locked --features server --lib --tests -- -D warnings`, and the same with `--features "server ha-fault-barriers"`
- `cargo test --locked --features server --lib -- server::writer_authority::image::capacity`, and the same with `--features "server ha-fault-barriers"`
- `cargo test --locked --features server --lib -- server::image_quarantine`

Linux-only code cannot be compiled on the pool, because there is no Linux C cross toolchain.
- Keep `cfg(target_os = "linux")` code small.
- Say explicitly that it was not compiled. The coordinator compiles and runs it on Linux.

## Commits

Make small commits on the base, one per group: R1, R2, R3, R4 with R5, R6 with R7, then R8 (docs). Each message states:
- what changed;
- the red run;
- the green run.

Do not claim results you did not observe.
