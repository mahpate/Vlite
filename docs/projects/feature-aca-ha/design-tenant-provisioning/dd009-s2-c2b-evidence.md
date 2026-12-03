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
