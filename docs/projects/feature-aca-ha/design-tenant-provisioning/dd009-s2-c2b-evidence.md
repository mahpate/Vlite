# DD-009 S2 C2b evidence

## Result and frozen-contract limitation

Implemented the journal, strict records, upload-debt fold, serialized durable
appends, create-new summary-before-segment rotation, read-only inventory, and
reclaim cross-checks. No callers, dependencies, manifests, or other repository
paths were changed. Nothing was committed, pushed, or switched.

**The frozen summary-size guarantee is not satisfiable for every permitted
string.** The field bounds allow control characters. JSON represents U+0001
using six bytes, `\u0001`. An independently run Rust probe constructed 4,096
one-object debt tickets, with every bounded string at its permitted maximum,
and `validate_state` accepted the state. Its actual checksummed summary was
**41,803,981 bytes**, exceeding the frozen **16,777,216-byte** maximum. Each
corresponding registration line is only 8,403 bytes, below 65,536. These are not
oversized individual entries.

The implementation preserves the frozen constants and field bounds and refuses
an oversized summary before creating any file, with
`Invalid("work entry too large")`. Consequently it cannot guarantee successful
rotation for every field-valid B_s state. That refusal is an explicit limitation,
not a claim of exact compliance with the frozen summary guarantee or error table.
J14 exercises maximum-length non-escaping strings and passes; it does not prove
the stronger, impossible universal guarantee. Resolving this requires a normative
change to the permitted strings, summary size, or format, outside this slice.

**Update (S2, 2026-12-03):** coordinator ruling 31(c)-C2b makes that normative
change: persisted strings are JSON-inert printable ASCII, so the guarantee now
holds by construction. See the end of this record.

## Environment and artifacts

- Windows, `x86_64-pc-windows-msvc`.
- `rustc 1.99.1 (58cf8f9c3 2026-10-13)`;
  `cargo 1.99.1 (5f94df478 2026-08-27)`.
- All build products, logs, mutation patches, scripts, and the diagnostic probe
  are outside the checkout at
  `C:\Users\mahpate\AppData\Local\Temp\vlite-c2b-evidence-ae7d9137`.
- Required checks used `CARGO_TARGET_DIR=<artifacts>\target`.
- Mutations used a separate repository copy, `<artifacts>\mutation-copy`,
  and `CARGO_TARGET_DIR=<artifacts>\mutation-target`, with
  `CARGO_PROFILE_TEST_DEBUG=0` and `CARGO_PROFILE_DEV_DEBUG=0`.
  No mutation was applied to the working checkout.
- J16, `the_journal_is_owner_only`, is present behind `cfg(unix)` but could
  **not be run on this Windows machine**. No Unix permission result is claimed.

## Red first

Before implementing the operations, compiled the final public record shapes
with behavioral stubs returning `Unknown::Persistence`, then ran:

```text
cargo test --locked --features server --lib -- server::writer_authority::image::journal::tests
```

`red.log`: exit **101**; **0 passed, 15 failed, 0 ignored, 0 measured,
3,438 filtered out**. Every Windows-applicable binding test J1-J15 failed:
J1-J10 and J12-J15 could not create the journal; J11 observed `Persistence`
instead of the required `Changed`. These were executed behavioral failures,
not compilation errors. J16 was not compiled on Windows.

Subsequent testing exposed two additional problems before correction:

- The initial J2 fixture hit the byte ceiling before B_e. Shorter valid
  reservation IDs and unsettled reasons isolate the entry-count boundary;
  the independently exercised byte-bound test remains J3.
- J12 caught serde accepting extra fields on internally tagged unit variants,
  despite `deny_unknown_fields`. Strict empty-struct wire variants now decode
  `UploadKindRecord` and `HeadRecord`, preserving their frozen public variants.

The final isolated unmutated baseline (`mutation-baseline.log`) passed:
**15 passed, 0 failed, 0 ignored, 0 measured, 3,438 filtered out**.

## Named mutation results

Each mutation was a single source edit in the external copy, starting from the
unmutated implementation. The executable command for each row was:

```text
cargo test --locked --features server --lib -- server::writer_authority::image::journal::tests::<binding-name> --exact
```

Every final row exited **101** with **0 passed, 1 failed, 0 ignored,
0 measured, 3,452 filtered out**. Compilation failures were not counted as kills.
`JM<n>.patch`, `JM<n>.log`, and `mutants.json` retain the edits and outcomes.

| Mutant | Single edit | Killing binding test |
|---|---|---|
| JM1 | Rotate only when entries are greater than B_e | J2 `rotation_happens_after_exactly_b_e_entries` |
| JM2 | Disable the byte-bound rotation condition | J3 `rotation_happens_before_a_line_would_pass_the_segment_bytes` |
| JM3 | Disable B_s enforcement | J4 `the_open_state_admits_b_s_items_and_refuses_the_next_opening_entry` |
| JM4 | Refuse closing entries when already at B_s | J4 `the_open_state_admits_b_s_items_and_refuses_the_next_opening_entry` |
| JM5 | Disable checksum comparison | J5 `a_torn_final_line_is_not_written_and_anywhere_else_is_corrupt` |
| JM6 | Stop folding successfully on a malformed complete line | J5 `a_torn_final_line_is_not_written_and_anywhere_else_is_corrupt` |
| JM7 | Apply live state before the append sync/fault point | J6 `a_failed_append_changes_nothing_and_the_next_append_rotates` |
| JM8 | Ignore the forced-rotation flag | J6 `a_failed_append_changes_nothing_and_the_next_append_rotates` |
| JM9 | Map StorageFull to Persistence | J6 `a_failed_append_changes_nothing_and_the_next_append_rotates` |
| JM10 | Omit the reclaim-byte cross-check | J9 `reclaim_cross_checks_name_path_materialized_state_and_bytes` |
| JM11 | Omit the recomputed-path comparison | J9 `reclaim_cross_checks_name_path_materialized_state_and_bytes` |
| JM12 | Admit a reclaimed entry without an open materialized spool during replay | J9 `reclaim_cross_checks_name_path_materialized_state_and_bytes` |
| JM13 | Create the segment before its summary | J15 `a_rotation_cut_after_its_summary_reads_as_that_summary` |
| JM14 | Truncate/rewrite the summary name instead of create-new | J10 `nothing_is_replaced_renamed_or_deleted` |
| JM15 | Never retain settled upload debt | J13 `upload_debt_survives_settlement_and_rotation` |
| JM16 | Drop debt from serialized rotation summaries | J13 `upload_debt_survives_settlement_and_rotation` |
| JM17 | Check reservation existence but not its ID | J8 `transitions_refuse_what_the_open_state_does_not_hold` |
| JM18 | Ignore segments above the newest valid summary | J7 `a_torn_summary_is_ignored_and_a_segment_above_the_newest_summary_is_corrupt` |

JM5 initially survived: the first corruption fixture damaged JSON syntax, so
JSON parsing independently refused it. J5 was strengthened to alter only a
checksum digit, leaving valid JSON and sequencing intact. JM5 was then rerun
and killed; `JM5-initial-survivor.log` preserves the earlier result. The other
17 kills preceded this test-only strengthening. A stale-timestamp baseline
rerun was discarded; the final external baseline recopied files with fresh
timestamps and passed all 15 tests.

**Final total: 18/18 named mutants killed by the binding tests.**

## Required checks

These are the final executions after the checksum-fixture strengthening.

| Command | Result | Exact main-process counts / log |
|---|---|---|
| `cargo fmt --all -- --check` | exit 0 | No formatting differences; `fmt-final.log` |
| `cargo clippy --locked --features server --lib --tests -- -D warnings` | exit 0 | No warnings/errors; `clippy-server-final.log` |
| `cargo clippy --locked --features "server ha-fault-barriers" --lib --tests -- -D warnings` | exit 0 | No warnings/errors; `clippy-barriers-final.log` |
| `cargo test --locked --features server --lib -- server::writer_authority` | exit 0 | **121 passed, 0 failed, 0 ignored, 0 measured, 3,332 filtered out**; `writer-authority-final.log` |
| `cargo test --locked --features server --lib` | exit 0 | **3,443 passed, 0 failed, 10 ignored, 0 measured, 0 filtered out**; `full-lib-final.log` |

The existing ten ignored library tests were not forced to run. All five
requested commands ran; only Unix-only J16 was unavailable on this host.

The additional external-copy diagnostic, `summary_escape_bound_probe`, ran
against the actual Rust serializer and validator: **1 passed, 0 failed,
0 ignored, 0 measured, 3,453 filtered out**. It confirms the counterexample
and the write-nothing oversized-summary refusal, rather than asserting the
frozen bound holds. Its source and output are `escape_probe.rs` and
`summary-escape-rust.log`; it was never added to the checkout.

## Ruling 31(c)-C2b and the Linux replay (S2, 2026-12-03)

**Merge.** `b8fdcbfa` is merged into `mahpate-ha-s2-disposable-image` as
`2401801c`.

**The ruling** (coordinator, after this run): every string the journal
persists is JSON-inert printable ASCII, 0x20 to 0x7E without `"` and `\`.
`2ee10cbb` implements it:

- `inert()` is required by `bounded()`, so it covers every bounded field: a
  reservation ID, an `Unsettled` reason, a set ID, an object's name and role,
  a confirmed name, a head's set ID and a revision.
- It is checked on append (`validate_entry`, `Invalid("work entry invalid")`,
  nothing written) and on read. A checksummed line goes through
  `validate_entry`, and a summary's state through `validate_state`; a
  violation either way is `Invalid("work journal corrupt")`.
- **The one exception is a reclaim's `etag`.** Azure ETags are quoted
  (`"0x8D…"`), so an `etag` is printable ASCII of 1 to 256 bytes, with `"`
  and `\` admitted. Only a `spool_reclaimed` line carries one. A reclaim
  closes its spool, so no summary ever holds an ETag, and the line stays far
  below `MAX_LINE_BYTES`. The coordinator confirmed the exception on
  2026-12-03; the split doc records it beside the ruling.
- No persisted field carries arbitrary text, so no field had to be capped or
  kept out of the summary.

**The bounds now hold by construction.** Both size refusals stay as
fail-closed guards that no valid state reaches.

- Summary: an item costs at most 2,206 bytes: a one-object debt ticket with
  an advanced head, every field at its maximum. At B_s items, J14 pins the
  worst-case summary at exactly 9,036,016 bytes, under the 16,777,216-byte
  `SUMMARY_MAX_BYTES`, and a rotation at that state succeeds. The figure was
  computed independently from the field maxima and the compact JSON form,
  then pinned.
- Line: the largest valid line is 39,367 bytes, under the 65,536-byte
  `MAX_LINE_BYTES`. It is an `uploads_registered` of 32 objects with every
  field at its maximum and sequence `u64::MAX`. J12 pins it. The other kinds
  peak at 33,665 bytes (`uploads_settled`), 2,747 (`spool_reclaimed`, its
  ETag fully escaped), 760 (`spool_settled`) and 611 (`spool_reserved`).

**J12 under the ruling (a Linux finding).** J12's "too large" case built
object names of U+0001, which JSON escapes six-fold. Under the ruling such a
name is invalid, so the append now refuses earlier, with
`Invalid("work entry invalid")`, and the first Linux run of `2ee10cbb` failed
J12. `37f4b3d2` updates J12 (test only): the escaping name refuses as invalid
and writes nothing, the maximal entry is valid, and its line is pinned at
39,367 bytes.

**A lint finding.** All-features clippy refused J17's two function-pointer
table types (`clippy::type_complexity`). `d44d6c32` names them (test only).

**Red first** (Linux, the new tests against the pre-ruling `journal.rs` of
`b8fdcbfa`, `cargo test --locked --features server --lib -- server::writer_authority::image::journal`):
16 passed, 1 failed. The failure is J17
`persisted_strings_are_json_inert_printable_ascii`.

**J16 on Unix.** `the_journal_is_owner_only` passes natively on Linux, both as
root and as an unprivileged user (below).

**Mutants** (Linux, single edits in copies outside the checkout, the same
command and selector, base `2ee10cbb`):

| Mutant | Single edit | Observed result |
|---|---|---|
| JM19 | `bounded()` without `inert(s)` | Killed by J17: 16 passed, 1 failed |
| JM20 | `etag()` held to `inert(s)`, so a quoted ETag refuses | Killed by J17: 15 passed, 2 failed. The other failure is J12, which also fails on unmutated `2ee10cbb` (above), so it is not counted. |

All 20 named mutants are killed: JM1 to JM18 on the peer, JM19 and JM20 here.

**Checks on the pushed tree `d44d6c32`** (C2a and C2b together; WSL Ubuntu
24.04, rustc 1.99.1, as root unless stated):

- `cargo fmt --all -- --check`: clean.
- `cargo clippy --locked --workspace --all-targets --all-features -- -D warnings`:
  exit 0. Its first run, on `37f4b3d2`, refused J17's table types (above).
- `cargo test --locked --features server --lib -- server::writer_authority::image`:
  79 passed, 0 failed. With `server ha-fault-barriers`: 79 passed, 0 failed.
- The same two test binaries rerun as an unprivileged user, uid and gid 65534
  with no capabilities (`setpriv --reuid=65534 --regid=65534 --clear-groups
  --inh-caps=-all --bounding-set=-all`; `CapPrm` and `CapEff` 0): 79 passed,
  0 failed, each. Root ignores directory permission bits, so only this run
  shows that the probe measures a 0500 directory without write access (P5),
  and that the owner checks hold for a non-root owner (P3, J16).
- `cargo test --locked --features server --lib --no-fail-fast` on
  `37f4b3d2`: 3523 passed, 0 failed, 10 ignored. `d44d6c32` changes only
  J17's types.
- `cargo test --locked --features server --test server_cli -- writer_image_probe`
  on `2ee10cbb`: 3 passed; with `server ha-fault-barriers`: 3 passed. Since
  then only `#[cfg(test)]` code has changed, so the binary is the same.
- `python tests/api_reference.py`: OK, 952 public API items, unchanged.
- `python tests/graph_build_boundary.py`: OK, 10 tests, in a clean detached
  worktree of `d44d6c32`. The lane's `git archive` extraction has no `.git`,
  so its `git grep` test cannot run there.

## Byte bounds at their boundaries (J18 to J20) (S2, 2026-12-04)

**Why.** Decision 31(b)'s journal term J charges at most `MAX_LINE_BYTES`
per line and `SUMMARY_MAX_BYTES` per summary. The coordinator asked for each
byte bound to be tested at the bound and at one byte over. In code, B_e and
B_s are the count bounds (`ENTRIES_PER_SEGMENT` and `MAX_OPEN_ITEMS`); J2
and J4 already test those. So J18 to J20 test the byte bounds, on the read
side. The write-side guards cannot be reached: the largest valid line is
39,367 bytes (J12) and the largest summary 9,036,016 bytes (J14). The
runbook's J formula is unchanged.

**How.** Each test pads a valid checksummed record with insignificant JSON
whitespace after its opening brace, which reads the same, to an exact size.
The checksum covers the padded bytes, as `encode` would.

- J18: a line of exactly `MAX_LINE_BYTES` is read; one of `MAX_LINE_BYTES` + 1
  is corrupt. The same line cut before its newline (`MAX_LINE_BYTES` − 1
  bytes) is a torn tail, so not written; an unterminated tail of
  `MAX_LINE_BYTES` is corrupt.
- J19: a `summary-2` of exactly `SUMMARY_MAX_BYTES`, with no `journal-2`
  (J15's cut rotation), is read; one byte more is corrupt.
- J20: a segment of exactly `SEGMENT_MAX_BYTES`, 16 lines of
  `MAX_LINE_BYTES`, is read; one byte more is corrupt.

**Red.** The bounds already existed, so J18 to J20 pass on the unchanged
`journal.rs`. Their red is the mutants below: each read-side mutant fails at
least one of them, and no mutant fails J1 to J17.

**Mutants** (Windows, rustc 1.99.1; single edits in copies outside the
checkout, base `87030e65`; `cargo test --locked --features server --lib --
server::writer_authority::image::journal::tests`; pristine: 20 passed, 0
failed):

| Mutant | Single edit in `journal.rs` | Result | Killed by |
|---|---|---|---|
| JB1 | torn tail: `>= MAX_LINE_BYTES` to `>` | Killed, 19 passed, 1 failed | J18 |
| JB2 | torn tail: `len + 1 >= MAX_LINE_BYTES` | Killed, 19 passed, 1 failed | J18 |
| JB3 | torn-tail bound removed | Killed, 19 passed, 1 failed | J18 |
| JB4 | complete line: `> MAX_LINE_BYTES` to `>=` | Killed, 18 passed, 2 failed | J18, J20 |
| JB5 | complete-line bound removed | Killed, 19 passed, 1 failed | J18 |
| JB6 | summary read at `SUMMARY_MAX_BYTES + 1` | Killed, 19 passed, 1 failed | J19 |
| JB7 | summary read at `SUMMARY_MAX_BYTES - 1` | Killed, 19 passed, 1 failed | J19 |
| JB8 | segment read at `SEGMENT_MAX_BYTES + 1` | Killed, 19 passed, 1 failed | J20 |
| JB9 | segment read at `SEGMENT_MAX_BYTES - 1` | Killed, 19 passed, 1 failed | J20 |
| JB10 | `read_bounded` takes `limit`, not `limit + 1` | Killed, 18 passed, 2 failed | J19, J20 |
| JB11 | `read_bounded` refuses at `>= limit` | Killed, 18 passed, 2 failed | J19, J20 |
| JW1 | append: `> MAX_LINE_BYTES` to `>=` | Survived, 20 passed | equivalent |
| JW2 | append line guard removed | Survived, 20 passed | equivalent |
| JW3 | rotation: `> SUMMARY_MAX_BYTES` to `>=` | Survived, 20 passed | equivalent |
| JW4 | rotation summary guard removed | Survived, 20 passed | equivalent |

JW1 to JW4 are equivalent: no valid entry reaches 65,536 bytes (J12 pins
the largest at 39,367), and no valid state reaches 16,777,216 bytes (J14 pins
the largest at 9,036,016). The guards stay as fail-closed defence.

**Checks on `87030e65`** (WSL Ubuntu 24.04, rustc 1.99.1, as root, from a
`git archive` of the commit):

- `cargo test --locked --features server,ha-fault-barriers --lib
  --no-fail-fast -- server::writer_authority::image::journal::tests`: 21
  passed, 0 failed (J16 included).
- `cargo test --locked --features server --lib --no-fail-fast`: 4223 passed,
  0 failed, 13 ignored.
- `cargo +1.100.1 clippy --locked --workspace --all-targets --all-features
  -- -D warnings`: exit 0.
- `cargo +1.89.0 check --locked --workspace --all-targets --all-features`
  (MSRV): exit 0.
- Windows: `cargo fmt --all -- --check` is clean, and the journal tests pass
  (20 passed; J16 is Unix-only).