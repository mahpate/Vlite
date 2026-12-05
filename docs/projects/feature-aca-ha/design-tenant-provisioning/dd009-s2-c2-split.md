# DD-009 S2 slice C2: the split (pool C2a and C2b; S2 C2c and C2d)

**Status (2026-12-02): frozen for the pool.** This follows the coordinator's ruling on critical-path acceleration: C2 splits, so the pool builds two pieces in parallel with S2's core. For each pool slice, this document freezes:
- its exact new files, which are its exclusive write scope;
- its public signatures and types;
- its error codes and statuses;
- its acceptance tests and named mutants.

The coordinator replays the pool results onto `mahpate-ha-s2-disposable-image`, where S2's C2d integrates them.

**Base for both pool slices:** the commit that adds this document on `mahpate-ha-s2-disposable-image`. It contains:
- HA `43222806` (batch 27), with C1″ `1cd33b88` (`image/capacity.rs`) and B2 `ab4af157` (`cloud_backup/work.rs`, the port);
- the `authority prepare-transfer` adapter `449725ac`.

**Rules for both pool slices:**
- Work test-first: record each red before the code, then the green.
- Run single-edit mutants in a copy outside the checkout, and report each as killed or survived. Leave no scratch file in the checkout.
- Add no new dependency. `libc`, `sha2`, `serde`, `serde_json` and `getrandom` already exist.
- Nothing outside the slice's write scope changes. A change needed outside it is a question for the coordinator.
- Validate before handing back:
  - `cargo fmt --all -- --check`;
  - `cargo clippy --locked --workspace --all-targets --all-features -- -D warnings`;
  - `cargo test --locked --features server --lib --no-fail-fast`;
  - the slice's own selectors, with and without `ha-fault-barriers`;
  - the Linux-only tests on Linux. The coordinator replays them in WSL when the pool machine is Windows.
- Neither slice needs a `site/api.html` row. `tests/api_reference.py` excludes the `src/server` tree and inventories no `vlite-server` verb.

## C2a (pool): `vlite-server writer-image-probe`, the read-only measurement probe

The S8 driver runs the probe as a run-owned job execution, with the writers' image and volume spec. Its generator builds the capacity file (`vlite.writer-image-capacity/1`, C1) from the probe's manifest. It refuses a manifest whose binary, OS or architecture differs from phase 1's.

**Name (agent decision, for confirmation):** the verb is the top-level `vlite-server writer-image-probe`, not `authority capacity-probe`.
- It reads no authority, so it does not belong among the authority-record verbs.
- Its whole dispatch stays in the binary, so it needs no edit to `writer_authority.rs`'s `authority` dispatch, which C2d changes.
- The S8 generator uses this name.

**Exclusive write scope:**
- new `src/server/writer_authority/image/probe.rs`;
- new `src/server/writer_authority/image/probe/tests.rs`;
- `src/server/writer_authority/image.rs`: exactly one added line, `pub(in crate::server) mod probe;`, directly after `pub(in crate::server) mod reader;`;
- `src/server/writer_authority/image/capacity.rs`: one behaviour-preserving refactor and nothing else.
  - A new `pub(in crate::server) fn observe_platform(root: &Path) -> Evidence<Platform>` returns the four observed values: `std::env::consts::OS`, `std::env::consts::ARCH`, `filesystem(root)`, and the lowercase-hex SHA-256 of `std::env::current_exe()`'s bytes.
  - `check_platform_path` compares the file's `platform` with it, so the probe and the startup check cannot drift.
  - Its only error stays `Invalid("capacity platform drift")`, for any mismatch or unobservable value.
  - C1″'s tests pass unchanged.
- `src/server.rs`: one line, `pub use writer_authority::image::probe::command as writer_image_probe;`, directly after `pub use writer_authority::{WriterAuthority, authority_command};`;
- `src/bin/vlite-server.rs`, these lines only:
  - `"writer-image-probe"` added to `main`'s `gateway_tool` command pattern;
  - its arm in `gateway_tool`'s match, and the command added to `compact`, so the output is one line;
  - one new `USAGE` line, directly after the `vlite-server authority …` line. Like `gateway-measure`'s, it ends with "(read-only; a database named writer-image-probe needs a ./ prefix)";
- `tests/server_cli.rs`: one new `mod writer_image_probe` at the end of the file, plus only those assertions of existing tests that pin `USAGE` text and must change with it;
- `docs/HA-ACA.md`: one subsection, "Measure a disposable writer's image volume (DD-009, read-only)", directly before `## Planned or unplanned writer failover`.

**Interface:**

```rust
/// `vlite-server writer-image-probe --writer-image-root <dir>`.
pub fn command(args: &[std::ffi::OsString]) -> Result<serde_json::Value, String>;

/// Test and fault-barrier builds only: replaces the statvfs of `dir`
/// (keyed as C1 keys its injections, by `fs::canonicalize`); `None` makes it
/// unmeasurable.
#[cfg(any(test, feature = "ha-fault-barriers"))]
pub(in crate::server) fn inject_volume(dir: &Path, volume: Option<VolumeMeasurement>);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::server) struct VolumeMeasurement {
    pub total_bytes: u64,
    pub available_bytes: u64,
    pub total_inodes: u64,
    pub available_inodes: u64,
}
```

- **Flags.** Exactly one flag, `--writer-image-root <dir>`: required, given once, parsed with `gateway_mode::flags`.
  - Anything else is `invalid_arguments: …; usage: vlite-server writer-image-probe --writer-image-root <dir>`. The error never echoes a value.
  - No VLite configuration variable is read: neither `VLITE_WRITER_PROFILE` nor any other `VLITE_*`. The probe connects to no store, so it reads no managed-identity endpoint either.
- **The measured directory:**
  - An existing root must be a directory and not a symlink (`symlink_metadata`). It is measured itself: `"measured": "root"`.
  - For an absent root, its parent must exist, as a directory that is not a symlink, and is measured: `"measured": "parent"`. The root is never created.
  - Anything else is `writer_image_root_unverified`.
  - Nothing is created, opened for writing, locked, renamed or changed anywhere.
- **Platform:** `capacity::observe_platform(measured)`. Any `Unknown` is `writer_image_measurement_unavailable`.
- **Volume** (Linux): `fstatvfs` of the measured directory, opened `O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC`.
  - `total_bytes = f_blocks × f_frsize`;
  - `available_bytes = f_bavail × f_frsize`;
  - `total_inodes = f_files`;
  - `available_inodes = f_favail`.
  - An overflow, `f_frsize == 0` or `f_files == 0` is `writer_image_measurement_unavailable`.
  - Off Linux, a default build refuses `writer_image_measurement_unavailable` ("Linux statvfs required"). Windows tests use `inject_volume` and C1's `inject_filesystem`.
- **Output:** one compact JSON line on stdout, exit 0, with these keys and no others.
  - `platform`'s keys are exactly the capacity file's `platform` keys, so the generator copies them.
  - `available_*` are statvfs's unprivileged availability, the values C1's ledger measures.

```json
{"schema":"vlite.writer-image-measurement/1","platform":{"os":"linux","architecture":"x86_64","filesystem":"ext4","binary_sha256":"<64 lowercase hex>"},"volume":{"measured":"root","total_bytes":0,"available_bytes":0,"total_inodes":0,"available_inodes":0}}
```

**Errors.** The CLI prints `{"error":"<code>: <message>"}` on stderr and exits 1.

| Code | When | HTTP status, if ever mapped |
|---|---|---|
| `invalid_arguments` | a missing, repeated or unknown flag, or a missing value | 400 |
| `writer_image_root_unverified` | an existing root that is not a real directory; or an absent root whose parent is not a real directory | 409 (existing code) |
| `writer_image_measurement_unavailable` (new) | any platform or volume value that cannot be measured | 503 |

**Acceptance tests.** Each is red first. The names are binding; the bodies are the pool's.
- `probe.rs` unit tests:
  - P1 `the_manifest_has_exactly_the_schema_keys_and_types`.
  - P2 `the_platform_is_the_running_binary_os_architecture_and_filesystem`. It compares against explicit values, not `observe_platform` again: `std::env::consts::OS` and `ARCH`, and the test's own SHA-256 of `current_exe()`.
  - P3 `a_capacity_file_built_from_the_manifest_passes_check_platform`: the generator's round trip on the same root, wherever `validate_root` admits one (Linux, and barrier builds).
  - P4 `an_absent_root_is_measured_through_its_parent_and_never_created`.
  - P5 `the_probe_writes_nothing`. A fixture tree's names, lengths, modes and modification times are unchanged. On Linux, a read-only (0500) parent also works.
  - P6 `a_file_symlink_or_missing_parent_root_is_refused`.
  - P7 `an_unmeasurable_value_is_refused_never_zero`: an injected `None` volume, an injected `None` filesystem, and a default non-Linux build.
  - P8 (Linux) `the_volume_is_statvfs_of_the_measured_directory`: compared with the test's own `libc::statvfs`, so `f_bavail`, not `f_bfree`.
- `tests/server_cli.rs` `mod writer_image_probe`:
  - C1 (Linux) `the_binary_prints_one_manifest_line_with_its_own_sha256`: the SHA-256 of `env!("CARGO_BIN_EXE_vlite-server")`'s bytes.
  - C2 `the_binary_refuses_its_arguments_and_reads_no_environment`: `VLITE_*` variables set to garbage change nothing.
  - C3 `the_probe_is_in_release_builds`: in a `server`-only build, it is a known verb that answers its own usage.

**Named mutants.** Each is a single edit, and each must be killed.
- PM1: an absent root is created (`create_dir`).
- PM2: a symlinked root is followed.
- PM3: `f_bfree` instead of `f_bavail`.
- PM4: an unmeasurable value is reported as 0.
- PM5: the binary hash is skipped, or taken of another file.
- PM6: an environment fallback for the root.
- PM7: `observe_platform` reports `std::env::consts::FAMILY` as the OS.
- PM8: `check_platform_path` stops comparing the filesystem. C1's own tests kill it.

## C2b (pool): the segmented work journal

This is the durable journal behind C's `AttemptWork`: B2's port, plus S3's decision 31(c) `reclaim_spool`.
- One journal belongs to one attempt. C2d creates it at `<attempt>/work/` before the attempt's first work, and never reopens it: no resume.
- The module takes the directory as an argument, so this slice does not depend on the attempt layout.
- S6 reads a dead attempt's outstanding work with `read`. Its open state is not an inventory of the attempt's retained files (pool review `9e5b16c8`). An unsettled spool leaves it at its settlement, and a reclaimed one when the reclamation is journaled, before the unlink, so either file may remain. S6 lists the files under the attempt itself.

**Exclusive write scope:**
- new `src/server/writer_authority/image/journal.rs`;
- new `src/server/writer_authority/image/journal/tests.rs`;
- `src/server/writer_authority/image.rs`: exactly one added line, `pub(in crate::server) mod journal;`, directly after `pub(in crate::server) mod capacity;`. `image.rs`'s existing `#![cfg_attr(…, allow(dead_code))]` covers the module until C2d uses it.

**Constants (frozen):**

```rust
/// B_e: entries per segment. Rotation happens before entry B_e + 1.
pub(in crate::server) const ENTRIES_PER_SEGMENT: u64 = 4096;
/// A segment never passes this; rotation happens before an append would.
pub(in crate::server) const SEGMENT_MAX_BYTES: u64 = 1024 * 1024;
/// One line, checksum and newline included.
pub(in crate::server) const MAX_LINE_BYTES: u64 = 64 * 1024;
/// B_s: open items (below) that the live state, and so every summary, may hold.
pub(in crate::server) const MAX_OPEN_ITEMS: usize = 4096;
/// Objects in one upload registration.
pub(in crate::server) const MAX_OBJECTS_PER_TICKET: usize = 32;
/// One summary file. J14 proves that B_s items at every field's maximum fit.
pub(in crate::server) const SUMMARY_MAX_BYTES: u64 = 16 * 1024 * 1024;
pub(in crate::server) const SUMMARY_SCHEMA: &str = "vlite.writer-attempt-work-summary/1";
```

**Types (frozen).** All are strict: unknown fields and unknown kinds are refused. Enums are internally tagged with `"kind"`, in snake_case.

```rust
use crate::server::authority::HeadRef;
use crate::server::image_quarantine::{Evidence, Unknown};

pub(in crate::server) struct ReservationRecord {
    pub id: String, pub sample_revision: u64, pub additional_bytes: u64, pub inodes: u64 }
pub(in crate::server) enum SpoolSettle { Materialized { bytes: u64 }, Unsettled { reason: String } }
pub(in crate::server) enum UploadKindRecord { Baseline, Checkpoint }
pub(in crate::server) struct UploadObject {
    pub name: String, pub role: String, pub sha256: String, pub bytes: u64 }
pub(in crate::server) enum HeadRecord { Advanced { head: HeadRef }, NotAdvanced, Unknown }
pub(in crate::server) struct SupersedingRecord {
    pub set_id: String, pub head: HeadRef, pub revision: String, pub etag: String }
pub(in crate::server) struct ReclaimRecord {
    pub spool: String, pub bytes: u64, pub set_id: String, pub head: HeadRef,
    pub superseded_by: SupersedingRecord }

/// One journal entry: exactly one per port call.
pub(in crate::server) enum Entry {
    SpoolReserved { spool: String, source_bytes: u64, reservation: ReservationRecord },
    SpoolSettled { spool: String, reservation_id: String, outcome: SpoolSettle },
    UploadsRegistered { ticket: String, set_id: String, upload: UploadKindRecord,
        objects: Vec<UploadObject> },
    UploadsSettled { ticket: String, confirmed: Vec<String>, head: HeadRecord },
    SpoolReclaimed { record: ReclaimRecord },
}

pub(in crate::server) struct ReservedSpool { pub source_bytes: u64, pub reservation: ReservationRecord }
pub(in crate::server) struct OpenTicket {
    pub set_id: String, pub upload: UploadKindRecord, pub objects: Vec<UploadObject> }
pub(in crate::server) struct DebtObject { pub object: UploadObject, pub confirmed: bool }
pub(in crate::server) struct DebtTicket {
    pub set_id: String, pub upload: UploadKindRecord, pub head: HeadRecord,
    pub objects: Vec<DebtObject> }

/// What is still open after every entry folded so far.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(in crate::server) struct OpenState {
    pub reserved: BTreeMap<String, ReservedSpool>, // reserved, not yet settled
    pub materialized: BTreeMap<String, u64>,       // settled Materialized (bytes), not yet reclaimed
    pub tickets: BTreeMap<String, OpenTicket>,     // registered, not yet settled
    pub debt: BTreeMap<String, DebtTicket>,        // settled, with remote debt (below)
    pub last_seq: u64,
}
impl OpenState {
    /// reserved + materialized + the objects of every open and debt ticket.
    pub(in crate::server) fn items(&self) -> usize;
}

pub(in crate::server) struct WorkJournal { /* private */ } // Send + Sync
impl WorkJournal {
    /// Creates `dir` (create-new; its parent must exist; 0700 on Unix), then
    /// `journal-…1.log`, and syncs the segment, `dir` and the parent. An
    /// existing `dir` is `Changed`.
    pub(in crate::server) fn create(dir: &Path) -> Evidence<Self>;
    /// Checks the field bounds and `entry`'s transition, rotates first when
    /// due, then appends one line and syncs it. `SpoolReclaimed` is refused
    /// here; it goes through `reclaim` only.
    pub(in crate::server) fn append(&self, entry: &Entry) -> Evidence<()>;
    /// S3's cross-check, then one `SpoolReclaimed`.
    pub(in crate::server) fn reclaim(&self, staging: &Path, path: &Path, record: &ReclaimRecord)
        -> Evidence<()>;
    /// The live open state.
    pub(in crate::server) fn state(&self) -> OpenState;
}
/// Reads a journal directory without writing anything (for S6's inventory and tests).
pub(in crate::server) fn read(dir: &Path) -> Evidence<OpenState>;
```

**Field bounds.** A violation is `Invalid("work entry invalid")` and writes nothing.
- A spool is `snapshot-<32 lowercase hex>.vlite`.
- A ticket is 32 lowercase hex: C2d mints it with B2's `work_id()`.
- `set_id`, a reservation id and an `Unsettled` reason are each 1 to 256 bytes.
- An object `name` is 1 to 1024 bytes, `role` 1 to 64 bytes, and `sha256` 64 lowercase hex.
- A registration holds 1 to `MAX_OBJECTS_PER_TICKET` objects with distinct names.
- `confirmed` names are distinct.
- `revision` and `etag` are 1 to 256 bytes.
- A `HeadRef`'s `set_id` is 1 to 256 bytes, and its hashes are 64 lowercase hex.
- A line over `MAX_LINE_BYTES` is `Invalid("work entry too large")`. Under ruling 31(c)-C2b below, no valid entry reaches that bound. The largest valid line is 39,367 bytes: an `uploads_registered` of 32 objects with every field at its maximum and the largest sequence. The largest `uploads_settled` line is 33,665 bytes, and every other kind is under 3 KiB. J12 pins 39,367; the check stays as a fail-closed guard.
- **Coordinator ruling 31(c)-C2b (after the pool run):** every string the journal persists is JSON-inert printable ASCII, 0x20 to 0x7E without `"` and `\`, checked on append and on read (a read-side violation is `Invalid("work journal corrupt")`).
- **The one exception (confirmed by the coordinator, 2026-12-03): `ReclaimRecord.superseded_by.etag`.** Azure ETags are quoted (`"0x8D…"`), so this field is printable ASCII 0x20 to 0x7E of 1 to 256 bytes, with `"` and `\` admitted. It is validated on append and on read like every other field. Only a reclaim line carries it, and a reclaim closes its spool, so no summary holds an ETag. Escaping at most doubles its 256 bytes: the worst reclaim line is 2,747 bytes.
- So an item costs at most 2,206 bytes of summary: a one-object debt ticket with an advanced head at every maximum. B_s items fit in `SUMMARY_MAX_BYTES`: J14 pins the worst case at 9,036,016 bytes.

**Upload debt.** This is the C1″ review ruling: never compact while objects are unconfirmed or a ticket is unsettled. Late uploads are remote cleanup debt that S6 reads.
- `UploadsSettled` closes a ticket entirely only if its head is `Advanced` and every registered object is confirmed.
- Otherwise the ticket moves to `debt`, keeping:
  - for a head that is not `Advanced`: every registered object, each marked `confirmed` or not;
  - for an `Advanced` head: only its unconfirmed objects.
- Nothing closes debt during the attempt's life, so debt is carried in every later summary.
- Debt counts in B_s. Under a long store outage, each failed step leaves its 3 objects as debt (B2's baselines and checkpoints register 3 each). About 1,365 failed steps fill B_s. That is about 23 hours of failed checkpoints at the policy's 60 s minimum. After that, new archive work answers 503 until a new attempt (ruling 2). See agent decision 2.

**Files.** Inside `dir` there are only `journal-<n:020>.log` and `summary-<n:020>.json`. Any other name is `Invalid("work journal corrupt")` on read.
- `create` makes `journal-1`, with no summary.
- A rotation to number n first creates `summary-n`, which holds the open state before `journal-n`. Summary numbers therefore start at 2, and numbers may skip after a failed rotation.
- **A line** is `<json>\t<sha256 of <json>'s exact bytes, 64 lowercase hex>\n`, where `<json>` is compact `{"seq":N,"entry":{…}}`. `seq` starts at 1 and rises by one per line, across segments.
- **A summary** is one such line as the whole file, over `{"schema":SUMMARY_SCHEMA,"number":n,"last_seq":N,"state":{"reserved":…,"materialized":…,"tickets":…,"debt":…}}`.
- **Durability:**
  - every segment and summary is created create-new (`O_CREAT | O_EXCL`; 0600 on Unix), synced, and then its directory is synced;
  - each append is one `write_all` of the whole line on an append handle, then `sync_data`;
  - directory syncs use the existing `cloud_recovery::sync_directory`.
- **Nothing is ever replaced, renamed, truncated or deleted.** An append is the only change to an existing file.

**Transitions.** An entry that does not apply is `Invalid("work journal transition")` and writes nothing.
- `SpoolReserved`: the spool is in no map, and the items stay ≤ B_s after it.
- `SpoolSettled`: the spool is reserved under exactly `reservation_id`.
  - `Materialized { bytes }` moves it to `materialized`.
  - `Unsettled` closes it. Its reservation stays charged in C1's ledger (ruling 1), which is where S6 finds it.
- `UploadsRegistered`: the ticket is neither open nor in debt, and the items stay ≤ B_s after it.
- `UploadsSettled`: the ticket is open, and `confirmed` ⊆ its registered names. It closes or moves to `debt` (above).
- `SpoolReclaimed`: only through `reclaim`. It closes the spool.
- An opening entry over B_s is `Invalid("work journal full")`, which is ruling 2's 503. Closing entries never add items, and are always admitted.

**`reclaim` cross-check (S3's amendment 1).** Each failure is `Invalid` with the reason below, and writes nothing.
- `"reclaim: spool name"`: `record.spool` is not a spool name.
- `"reclaim: path differs"`: `path != staging.join(&record.spool)`, compared component-wise and never canonicalized.
- `"reclaim: not an open materialized spool"`: the spool is reserved, unsettled, already reclaimed or unknown.
- `"reclaim: bytes differ"`: the materialized bytes are not `record.bytes`.

**Rotation (B_e).**
- When: before an append, if the live segment holds `ENTRIES_PER_SEGMENT` lines, or the new line would take it past `SEGMENT_MAX_BYTES`, or any earlier append failed (below).
- How, with n = one more than the highest number present in `dir`:
  1. create `summary-n` from the live state, then sync it and `dir`;
  2. create `journal-n`, then sync it and `dir`;
  3. switch to `journal-n`.
- A failure at either step is that call's error. The live segment is unchanged and still due, and the next attempt uses a fresh, higher n. A summary is never overwritten.

**A failed append:**
- `Err` means the entry may or may not be on disk. The live state excludes it.
- The callers dispatch nothing after an `Err`: no spool copy, no upload, no unlink. So excluding it is always the safe reading.
- The next append rotates first. The new summary records the live state, so a torn or unacknowledged line never precedes a later line in its segment.
- An `Invalid` refusal writes nothing and forces no rotation.

**Reading (`read`)**, bounded by one summary plus one segment:
1. List `dir`. A missing `dir` is `Missing("work journal")`. An empty `dir` reads as the empty state, because its `create` never returned `Ok`.
2. Let s be the highest-numbered valid summary:
   - its line is complete and checksummed;
   - its schema is right, its `number` is s, and its state is within B_s and the field bounds.
3. If no summary is valid, s is 1, with the empty state and `last_seq` 0.
4. A summary numbered above s may exist only if it is torn: empty, or without its final newline. It is ignored. A complete summary that fails validation is corrupt.
5. Any `journal-m` with m above s is `Invalid("work journal corrupt")`.
6. If `journal-s` is missing, the state is `summary-s`'s: its rotation stopped after the summary. For s = 1, `dir` must then be empty.
7. Otherwise fold `journal-s`:
   - lines start at `last_seq + 1` and are consecutive;
   - every complete line must be checksummed and a valid transition;
   - only the final line may be torn, and then it is not written;
   - anything else is corrupt.
8. Every read is bounded by the byte bounds that J (decision 31(b)) charges. A summary over `SUMMARY_MAX_BYTES`, a segment over `SEGMENT_MAX_BYTES` and a complete line over `MAX_LINE_BYTES` are corrupt. An append leaves at most `MAX_LINE_BYTES` − 1 bytes of a torn line, so an unterminated final line of `MAX_LINE_BYTES` or more is corrupt too.

**Errors (frozen).**

| `Unknown` | When | C2d's status (B2's `refusal`) |
|---|---|---|
| `Capacity` | `ErrorKind::StorageFull` while creating, writing or syncing | 507 `writer_image_space_insufficient` |
| `Persistence` | any other IO error while creating, writing or syncing | 503 `writer_attempt_work_unavailable` |
| `Changed` | `create` on an existing `dir`, or a name collision at rotation | 503 |
| `Invalid("work journal full")` | an opening entry over B_s | 503 |
| `Invalid("work entry invalid")`, `Invalid("work entry too large")` | the field bounds | 503 |
| `Invalid("work journal transition")` | an entry that does not apply, or `SpoolReclaimed` through `append` | 503 |
| `Invalid("work journal corrupt")` | any read-side violation above | 503 |
| `Invalid("reclaim: …")` | the four cross-check failures | 503 |
| `Unreadable("work journal")` | a read IO error | 503 |
| `Missing("work journal")` | `read` of a missing directory | 503 |

**Acceptance tests.** Each is red first; the names are binding. J6's fault seam is `cfg(test)` only, inside `journal.rs`.
- J1 `a_created_journal_reads_back_every_acknowledged_entry`.
- J2 `rotation_happens_after_exactly_b_e_entries`, at B_e − 1, B_e and B_e + 1 entries.
- J3 `rotation_happens_before_a_line_would_pass_the_segment_bytes`.
- J4 `the_open_state_admits_b_s_items_and_refuses_the_next_opening_entry`. Closing entries still pass at the bound.
- J5 `a_torn_final_line_is_not_written_and_anywhere_else_is_corrupt`, truncated at every byte of the last line.
- J6 `a_failed_append_changes_nothing_and_the_next_append_rotates`. `StorageFull` is `Capacity`, and another error is `Persistence`.
- J7 `a_torn_summary_is_ignored_and_a_segment_above_the_newest_summary_is_corrupt`.
- J8 `transitions_refuse_what_the_open_state_does_not_hold`, including a settle under another reservation id.
- J9 `reclaim_cross_checks_name_path_materialized_state_and_bytes`:
  - each refusal writes nothing;
  - one success writes one line and closes the spool;
  - a second reclaim refuses.
- J10 `nothing_is_replaced_renamed_or_deleted`: after rotations, every file ever created still exists, and its bytes extend its earlier bytes.
- J11 `create_refuses_an_existing_directory`.
- J12 `entries_and_summaries_round_trip_strictly`: golden lines per variant; unknown fields and kinds are refused. Under ruling 31(c)-C2b, an escaping object name that once overflowed the line bound now refuses as `Invalid("work entry invalid")` and writes nothing, and the largest valid line is pinned at 39,367 bytes.
- J13 `upload_debt_survives_settlement_and_rotation`:
  - unconfirmed objects, and every object of a head that did not advance or is unknown, stay in `debt` and in every later summary;
  - a fully confirmed advanced step closes.
- J14 `the_largest_open_state_fits_one_summary`: B_s items at every field's maximum fit in `SUMMARY_MAX_BYTES`, and a rotation at that state succeeds.
- J15 `a_rotation_cut_after_its_summary_reads_as_that_summary`: a valid `summary-n` with no `journal-n` reads as `summary-n`, and the next rotation uses n + 1.
- J16 (Unix) `the_journal_is_owner_only`: `dir` is 0700, and every file is 0600.
- J17 (ruling 31(c)-C2b) `persisted_strings_are_json_inert_printable_ascii`: a quote, a backslash, a control character, DEL or a non-ASCII character in any persisted string refuses and writes nothing, and a checksummed line or summary carrying one is corrupt; a quoted `etag` is admitted.
- J18 to J20 (S2, 2026-12-04; the coordinator's 31(b) journal-term addition) test each byte bound at the bound and one byte over, on the read side. No compact line or summary reaches these bounds (J12, J14). So each test pads a valid checksummed record with insignificant JSON whitespace, which reads the same.
  - J18 `a_line_is_read_up_to_its_byte_bound_and_refused_above_it`: a line of `MAX_LINE_BYTES` is read, and one of `MAX_LINE_BYTES` + 1 is corrupt. The same line cut before its newline (`MAX_LINE_BYTES` − 1 bytes) is torn, so not written, and an unterminated tail of `MAX_LINE_BYTES` is corrupt.
  - J19 `a_summary_is_read_up_to_its_byte_bound_and_refused_above_it`: a summary of `SUMMARY_MAX_BYTES` is read, and one of `SUMMARY_MAX_BYTES` + 1 is corrupt.
  - J20 `a_segment_is_read_up_to_its_byte_bound_and_refused_above_it`: a segment of `SEGMENT_MAX_BYTES`, 16 lines of `MAX_LINE_BYTES`, is read, and one byte more is corrupt.
  - The write-side refusals (a line over `MAX_LINE_BYTES` on append, a summary over `SUMMARY_MAX_BYTES` at rotation) stay fail-closed guards that no valid entry or state reaches.

**Named mutants.** Each is a single edit, and each must be killed.
- JM1: rotation after B_e + 1 entries.
- JM2: no byte-bound rotation.
- JM3: B_s not enforced.
- JM4: closing entries refused at the bound.
- JM5: checksums not verified on read.
- JM6: a torn line tolerated before the final position.
- JM7: the live state updated before the line is synced.
- JM8: no forced rotation after a failed append.
- JM9: `StorageFull` mapped to `Persistence`.
- JM10: the reclaim bytes not compared.
- JM11: the reclaim path not recomputed.
- JM12: reclaiming a reserved, unsettled or already reclaimed spool admitted.
- JM13: the segment created before its summary.
- JM14: a summary written by truncating and rewriting an existing name instead of create-new.
- JM15: a settled ticket always closes (debt dropped).
- JM16: debt kept live but left out of summaries.
- JM17: `SpoolSettled` admitted under another reservation id.
- JM18: a segment above the newest valid summary tolerated.
- JM19 (ruling 31(c)-C2b): the JSON-inert check dropped from the bounded strings.
- JM20 (ruling 31(c)-C2b): the `etag` held to the JSON-inert rule, so a quoted ETag refuses.
- JB1 to JB11 (J18 to J20): each read-side byte bound moved by one byte, inverted or removed. All are killed.
- JW1 to JW4: the write-side guards inverted or removed. They are the exception to the rule above: they are equivalent, so they survive, because no valid entry or state reaches those guards (J12, J14). See the C2b evidence record, "Byte bounds at their boundaries (J18 to J20)".

## C2c and C2d (S2)

- **C2c: durable register-before-work history.**
  - The attempt's history (S6 wiring's register-before-work event) is registered before any allocation: attempt, volume (C1's lifetime ID) and process identity.
  - Then every stage and claim outcome is recorded, including a claim that was requested but is unresolved.
  - No resume: an attempt is never reopened, and the same E with a new nonce is distinct.
  - The native-revision-safe projection: S6's `observed_revision` carries the exact 32-hex authority revision, with equality checks only (ruling D7).
- **C2d: capacity and work wiring.**
  - `--writer-image-capacity-file` is required for `disposable-v1`. The approved startup order follows: `check_platform`, `Volume::open`, then the restore peak reserved before the intent (reserve before allocate).
  - A real `RestorePermit`, then `restore_permitted`. The restore reservation is fully released once the restore succeeds, before serving.
  - `AttemptWork` over C1's ledger and C2b's journal at `<attempt>/work/`, including `reclaim_spool` and the mandatory-port flip (503 `writer_attempt_work_unavailable`), in the same batch.
  - The F5 one-thread pin.
  - **LR6b** (agent reading: no document defines it). Two real `vlite-server` disposable starts on Linux share one image root and one capacity file, at that volume's capacity boundary. Exactly one reserves and proceeds. The other refuses 507 `writer_image_space_insufficient` before any intent, attempt directory or download.
    - Superseded as a definition: the coordinator's later C1″ message defines LR6b as the mutant that skips `Volume::locked`'s identity check after the lock. Its killer is recorded in `dd009-s2-image.md`, "C1″ LR6b". The two-start test stays as boundary coverage.
  - Integration of C2a and C2b, and their runbook rows.
- To keep the replay conflict-free, C2d adds nothing at the end of `tests/server_cli.rs`, and nothing next to the new lines in `image.rs`, `server.rs`, `vlite-server.rs`'s `USAGE` and command pattern, or `HA-ACA.md`. It does not touch `capacity.rs`'s platform functions.

## Agent decisions, for confirmation

1. The probe is the top-level verb `vlite-server writer-image-probe` (above). It is in release builds: it is an operator tool, and it writes nothing.
2. Upload debt stays in the journal's open state and counts in B_s (above). This follows the C1″ review ruling, which is stricter than 31(c) item 2's description of the open state. A store outage of about a day then closes archive work until a new attempt. B_s could be raised instead, with a matching `SUMMARY_MAX_BYTES` at about 2.5 KiB per item.
3. `Unsettled` spools leave the open state, and their charge stays in C1's ledger, as ruling 1 has it.
4. A journal is only ever created, never reopened for writing: no resume.
5. LR6b is read as stated under C2d. (Superseded: the C1″ message later defined LR6b; see C2d.)
