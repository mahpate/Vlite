# DD-009 S6 slice C1: capacity input and volume ledger

## Boundary and coordinator rulings

C1 supplies the capacity-file parser, restore envelope, platform check and
volume-wide durable reservation adapter. C2 owns startup wiring, the HTTP
status mapping and the runbook row. No startup or flag behavior changes here.

1. Atomic replacement of `{root}/capacity-v1/ledger.json` is authorized by
   decision 24(j): this is S2-owned volume capacity metadata, not an image root,
   retained payload or archive object. It is the only replacement under
   `capacity-v1`. `volume.json` and `ledger.lock` are never replaced or removed.
   Leftover temporary files are never deleted and count in U. C1 deletes nothing.
2. `check_platform` enforces the running binary SHA-256 and filesystem name,
   as well as OS and architecture. S7 and S8 capacity-file generators must hash
   the exact binary they run. Binary/platform drift keeps startup closed.
3. Only a fresh root initializes. Existing attempts without `capacity-v1`
   refuse `Missing`; their volume lifetime cannot be proved.
4. Invalid capacity input produces `writer_image_capacity_invalid: <reason>`
   without echoing file content. C2 adds the 409 mapping and runbook row.
5. Startup ordering remains S2's responsibility, implemented by C2.

The immutable random volume ID is bound to the opened root's device, inode and
filesystem ID on Linux. Off Linux, test/barrier builds bind the canonical path
and require measurement injection; normal builds refuse. Each operation opens
its own lock handle, so clones and independent processes share the same OS lock.
Reservations remain charged after a process exits and after a volume is reopened.

## RED

The initial parser tests were run against an error-returning `parse` stub with:

```text
cargo test --locked --features server --lib -- server::writer_authority::image::capacity

running 2 tests
test ...::parser_accepts_exact_bytes ... FAILED
test ...::parser_refuses_invalid_inputs_without_echoing_content ... ok

called `Result::unwrap()` on an `Err` value: "writer_image_capacity_invalid: stub"
test result: FAILED. 1 passed; 1 failed; 0 ignored; 3278 filtered out
```

The parser then passed both cases. The expanded contract suite covers bounded
regular-file loading, exact-byte hashing, strict nested documents and integer
fields, restore limits and overflow, fresh/incomplete roots, CAS and sample
bindings, all three capacity inequalities, fresh/unknown measurement, partial
release and over-release, corruption, and two real contender processes.
Linux-only tests additionally cover reincarnation, native allocated-block
accounting, hardlink/symlink behavior, retained temporary files and platform drift.

## GREEN and validation

The restored `server` capacity suite passes:

```text
test result: ok. 17 passed; 0 failed; 0 ignored; 3278 filtered out
```

The two child test processes also exit successfully. Their independent
reservations are serialized against a parent-held exclusive OS lock; exactly
one then reserves at the boundary, and reopening the volume after both exit
still shows its full charge.

| Command | Result |
| --- | --- |
| `cargo fmt --check` | Passed |
| `cargo clippy --locked --workspace --all-targets --all-features -- -D warnings` | Passed, including final restored-source rerun |
| `cargo test --locked --features server --lib -- server::writer_authority::image::capacity` | Passed: 17 tests |
| `cargo test --locked --features "server ha-fault-barriers" --lib -- server::writer_authority::image::capacity` | Passed: 17 tests |
| `cargo test --locked --features server --lib` | Passed: 3285 passed, 0 failed, 10 ignored |
| `rustup target add x86_64-unknown-linux-gnu` | Passed |
| `cargo clippy --locked --target x86_64-unknown-linux-gnu --features "server ha-fault-barriers" --lib --tests -- -D warnings` | Blocked in `ring`'s build script: `ToolNotFound: failed to find tool "x86_64-linux-gnu-gcc"` |

Linux-native tests cannot run on this Windows worker. The coordinator must
replay the native allocated-block walk, filesystem/binary platform checks and
inode-reincarnation tests on Linux. Accounting, availability interpretation,
ledger transactions and process contention are tested on Windows.

## Mutation evidence

For efficiency the nine temporary mutations were compiled together behind a
test-process environment selector, then activated **one at a time** by re-executing
the test binary with the indicated exact test. An unselected baseline first
passed all 17 tests. Every selected run failed its behavioral assertion with
exit code 101. All selectors, mutation branches and the temporary process-local
mutex were then removed; the restored source is tested again above.

| Mutation | Killing test / observed failure |
| --- | --- |
| In-process mutex instead of OS file locking | **Killed**: `two_real_processes_cannot_oversubscribe_and_exit_stays_charged`: `child bypassed cross-process lock` |
| Unknown usage counted as zero | **Killed**: `unknown_and_fresh_measurements_fail_without_writes`: sample no longer returned `Unreadable` |
| Skip a subtree in U | **Killed**, platform-neutral walk: `walk_accounting_is_platform_neutral_and_fail_closed`, `Ok(3072)` instead of `Ok(7168)`. **Linux: coordinator replays** the native walk |
| Skip revision/sample CAS | **Killed**: `reservations_cas_and_partial_release_preserve_charge`: stale sample returned `Ok(Reservation)` instead of `Changed` |
| Reuse the old measurement in `reserve_atomic` | **Killed**: `unknown_and_fresh_measurements_fail_without_writes`: reservation ignored the fresh unmeasurable value |
| Skip root identity comparison | **Killed**, shared identity logic: `corrupted_ledger_and_replaced_volume_identity_fail_closed`: changed filesystem ID was accepted. **Linux: coordinator replays** inode reincarnation |
| Clamp an over-release | **Killed**: `reservations_cas_and_partial_release_preserve_charge`: over-release no longer returned `Invalid` |
| Reject equality (`<` instead of `<=`) | **Killed**: `each_capacity_inequality_allows_equality_and_refuses_one_over`: equality returned `Capacity` |
| Accept `f_files == 0` | **Killed**: `zero_peaks_invalid_owners_and_arithmetic_overflow_refuse`: zero-file availability no longer returned `Unreadable`. **Linux: coordinator replays** syscall-backed measurement |

No commit or push is made: the peer collection instructions supersede the
brief's commit request.
