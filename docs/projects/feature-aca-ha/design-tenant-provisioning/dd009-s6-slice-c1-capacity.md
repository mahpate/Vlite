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

## C1'' review fixes (DD-009 C1 fix2)

This section records this revision; the results above are historical C1
evidence, not new runs. Only the capacity module, its tests and this document
change. Schema strings and external method signatures are unchanged; the
unreleased ledger format gains a required lowercase 64-hex `file_sha256`.

The ledger is bound to the exact capacity input that admitted its outstanding
charges. A different input cannot sample or admit against live charges.
Once drained, sampling is allowed and the next successful admission rebinds
in the same durable revision-incrementing write. A stale revision takes
precedence over the binding refusal in `reserve_atomic`, so an older sample
cannot cross a rebind (R1(d)); a current-revision request against a live
foreign binding refuses `Invalid("capacity file mismatch")`. Release and
outstanding lookup deliberately do not enforce the capacity-file binding.

Metadata reads use `take(limit + 1)` and parse the bounded buffer, never a raw
file reader. `MAX_LEDGER_BYTES` is 1 MiB: it bounds memory, parsing and durable
rewrite work while allowing thousands of concurrent outstanding records.
`MAX_VOLUME_BYTES` is 4 KiB: ample space for the fixed identity record,
including the test-only canonical path, with a small allocation ceiling.
Both limits include all whitespace; exactly the limit is accepted.
Oversized serialized ledger writes refuse `Capacity` before creating even a
temporary file. A full release removes its record in the same durable write;
partial byte-only or inode-only remainders stay charged. Removed IDs refuse
`Missing` on lookup and nonempty release. An empty release refuses
`Invalid("empty release")` without changing the revision.

### Operational requirements and open items

- **F3 / strict identity:** `(st_dev, st_ino, f_fsid)` is strict, including across
  remounts and reboots. If it changes, every volume operation fails closed with
  `Invalid("volume identity")`. Recovery is an operator action: replace the
  volume, not edit identity metadata or reset the ledger. On ACA the writer
  image root is the replica's EmptyDir; creating a new replica replaces it.
  C2's runbook (S2 owner) must record this operator path.
- **F10 / generator requirement, decision 24(d):** capacity-file overhead H
  must cover the ledger plus one temporary copy, at most
  `2 * MAX_LEDGER_BYTES = 2 MiB`, in addition to its other required allowances.
  This is a requirement on the capacity-file generator, not an automatic
  adjustment of the supplied budget.
- **F11 / decided (S2 agent decision 27):** a crashed attempt's outstanding remainder and leftover `ledger.json.*.tmp` files stay charged; temporary files remain in U and are never deleted. C2 reclaims none of them (24(j)); the operator replaces the volume, on ACA a new replica. See `dd009-s2-image.md`, 'C1″ F3, F10 and F11'.

### Red-first evidence

The discoverable regression suite was run before implementing the fixes:

```text
cargo test --locked --features server --lib -- server::writer_authority::image::capacity
test result: FAILED. 22 passed; 7 failed
```

The failing test names (all in `capacity::tests`) were:

```text
capacity_file_binding_refuses_live_charges_and_rebinds_only_when_drained
empty_release_changes_nothing
full_release_compacts_but_partial_release_keeps_the_charge
ledger_and_volume_reads_are_bounded_at_the_exact_limit
ledger_sum_overflow_is_invalid_not_capacity
oversized_ledger_write_is_refused_before_any_file_is_written
walk_cap_accepts_exactly_the_cap_including_root
```

The walk signature/production constant were first extracted without changing
the old hardcoded walk behavior; the small-cap test then failed behaviorally.
The R2 process test, R4 random-ID test and R5 valid-document size/u64 tests
already passed against the existing correct behaviors; their corresponding
mutations, rather than an artificial baseline failure, are the negative
controls. An earlier run exposed accidentally nested tests; those were made
top-level before the 22/7 red run above. The first green attempt exposed an
undersized synthetic ledger fixture (5,000 records fit); it now uses 6,000
valid records and proves the serialized size exceeds the limit before checking
the refusal.

### Windows validation (this revision)

| Command | Observed result |
| --- | --- |
| `cargo fmt --all -- --check` | Passed |
| `cargo clippy --locked --features server --lib --tests -- -D warnings` | Passed |
| `cargo clippy --locked --features "server ha-fault-barriers" --lib --tests -- -D warnings` | Passed |
| `cargo test --locked --features server --lib -- server::writer_authority::image::capacity` | Passed: 30 tests, including both two-process budgets |
| `cargo test --locked --features "server ha-fault-barriers" --lib -- server::writer_authority::image::capacity` | Passed: 30 tests, including both two-process budgets |
| `cargo test --locked --features server --lib -- server::image_quarantine` | Passed: 36 tests |

Linux-only code **was not compiled or run** on this Windows pool machine:
there is no Linux C cross toolchain. The coordinator must compile and run
Linux capacity tests, including `native_walk_errors_are_never_counted_as_zero`,
`replaced_lock_file_refuses_after_locking`, reincarnation, native filesystem
and platform checks. LM6 (native `walk` errors replaced by zero usage) is
Linux-only and not run on the pool; replayed by S2 on Linux at HA a3e5861c and killed; the three-entry root with injected cap 2 must
kill it in `native_walk_errors_are_never_counted_as_zero`. Default builds do
not include the cap injection table or seam.

### Findings, rulings and mutation results

| Finding | Ruling | Change | Test / evidence | Mutant result |
| --- | --- | --- | --- | --- |
| F1 | R1 | Validate/persist capacity-file digest; refuse foreign live charges; durable drained rebind | `capacity_file_binding_refuses_live_charges_and_rebinds_only_when_drained`; `drained_ledger_rebind_invalidates_an_older_sample` | M7 killed |
| F2 | R2 | Children retry `Changed` once; require exactly Ok/Capacity, then a two-Ok control; retain `assert!(!bypassed)` | `two_real_processes_cannot_oversubscribe_and_exit_stays_charged` | M3 killed by this process test: two successes instead of one |
| F3 | R8 | Strict identity; operator replaces volume/ACA replica; C2 runbook responsibility | Operational requirement above; existing identity tests | Documentation only |
| F4 | R3 | Bounded ledger/volume reads, pre-write size refusal, compact fully released charges | `ledger_and_volume_reads_are_bounded_at_the_exact_limit`; `oversized_ledger_write_is_refused_before_any_file_is_written`; `full_release_compacts_but_partial_release_keeps_the_charge` | M8 and M9 killed |
| F5 | R4 | Retain random ID generation; prove path reuse creates a new ID | `a_new_volume_at_the_same_path_has_a_new_random_id`; Linux additionally checks old handle refusal | M2 killed on Windows |
| F6 | R5 | Valid capacity JSON padded to exactly 16 KiB and +1; u64 overflow in an otherwise valid document | `load_bounds_and_hashes_the_exact_regular_file`; `parser_rejects_unknown_duplicate_and_oversized_documents` | M1 killed |
| F7 | R5 | Parameterized walk cap, pinned production 100,000, test/barrier native-path cap injection | `walk_cap_accepts_exactly_the_cap_including_root`; Linux `native_walk_errors_are_never_counted_as_zero` | M4 killed; LM6 killed on Linux (HA a3e5861c: 36/0 pristine, 35/1 under LM6, only `native_walk_errors_are_never_counted_as_zero`) |
| F8 | R6 | Recheck root identity after acquiring lock, including opening/initialization | Identity/reincarnation tests; Linux post-lock identity code not compiled here | No additional requested Windows mutant |
| F9 | R6 | Compare locked fd's device/inode with lock pathname after locking | Linux `replaced_lock_file_refuses_after_locking` (not run here) | Linux validation deferred |
| F10 | R8 | H covers ledger plus one temporary copy (2 MiB maximum); generator obligation under 24(d) | Operational requirement above | Documentation only |
| F11 | R8 | Crashed remainders and leftover tmp files remain charged; reclamation belongs to C2/S2 | Open item above; existing native retained-temp test | Documentation only |
| F12-F15 | R7 | Linux no-follow/nonblocking capacity open; read-only metadata reads; invalid ledger sum overflow; reject empty release; unsigned statfs magic; canonical injection keys | `ledger_sum_overflow_is_invalid_not_capacity`; `empty_release_changes_nothing`; `injections_use_canonical_roots_and_latest_values`; parser/platform tests | Windows suite passes; Linux-only branches not compiled here |

Each Windows mutant was applied **alone** to an external source copy, compiled
and tested with the full 30-test `server` capacity suite, then restored before
the next mutant. There were no runtime mutation selectors. Each run exited
101 with an observed failed behavioral assertion (not a compilation failure).
The checkout's source was never mutated.

| Mutant | Exact change | Observed killing test |
| --- | --- | --- |
| M1 | Disable parse size check and make load's read unbounded | `load_bounds_and_hashes_the_exact_regular_file` |
| M2 | Volume ID = first 32 hex characters of SHA-256(root path) | `a_new_volume_at_the_same_path_has_a_new_random_id` |
| M3 | `admit` always returns Ok | `two_real_processes_cannot_oversubscribe_and_exit_stays_charged` (2 successes, expected 1); four existing admission tests also failed |
| M4 | Production walk cap = 100,001 | `walk_cap_accepts_exactly_the_cap_including_root` |
| M7 | Remove binding checks from sample and reservation | `capacity_file_binding_refuses_live_charges_and_rebinds_only_when_drained` |
| M8 | Remove fully released record compaction | `full_release_compacts_but_partial_release_keeps_the_charge` |
| M9 | Remove bounded metadata read and size refusal | `ledger_and_volume_reads_are_bounded_at_the_exact_limit` |

The shared external Cargo target initially reused the last mutant binary when
switching source roots. That extra attempted restored run failed the M9 test;
it was not counted as a checkout regression. Package artifacts were then
explicitly cleared with `cargo clean --package vlite` before rebuilding the
unmodified checkout. That clean rebuild passed: **30 passed, 0 failed**.
SHA-256 comparison also confirmed the external source copy was restored
byte-for-byte to the checkout's capacity module. No commit, push or branch
change is made; peer collection
supersedes the brief's commit/message instructions. This document supplies
the red/green, checks and mutation evidence instead.
