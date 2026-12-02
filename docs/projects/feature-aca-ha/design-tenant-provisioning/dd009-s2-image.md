# DD-009 S2: disposable writer image (implementation record)

Status: S2a and S2b implemented; S2c (restore and one-shot claim wiring) and S2d (S7 hook wiring) to follow. Nothing here activates production, publishes a release or contacts Azure. The interface is frozen in `dd009-s2-interface.md`; coordinator decisions 9, 11, 12b and 16 and CR-S3-1 and CR-S3-3 override it where they differ. Agent decisions are made under the user's delegation ("take your best judement in my absens for any approval") and are listed for coordinator confirmation.

Method: test-first. Each slice recorded its failing tests before the implementation, then green on Windows (default and `ha-fault-barriers` builds) and Linux (WSL Ubuntu 24.04, ext4 `/tmp`, uid 0). Every safety guard was mutated with single edits in copies outside the checkout (`/root/s2-mut-*`, `Q:\Temp\s2-mut-win`), each edited file written anew (fresh mtime) and restored byte-for-byte with a SHA-256 check; each lane first ran an unmutated baseline that passed.

## S2a: root, layout, nonce, witnesses, free-space check

Base: HA `8685657d`. Code: `src/server/writer_authority/image.rs`, `image/root.rs`, `image/witness.rs`, `image/tests.rs`; `cloud_recovery.rs` gains `SMB_SUPER_MAGIC` (0x517B) and `NFS_SUPER_MAGIC` (0x6969) beside the existing CIFS/SMB2 magics. Nothing outside the tests calls the module until S2c.

- **Root (section 5, decision 11).** `validate_root` creates an absent root with one owner-only `mkdir` (never following a link, never creating parents, syncing the parent), then on Linux opens it `O_NOFOLLOW|O_DIRECTORY|O_CLOEXEC` and checks the opened directory: owner `geteuid()`, `mode & 0o077 == 0`, and an identified file system that is not SMB/CIFS/SMB2/NFS. An existing root is never changed (no chmod). Any failure is `writer_image_root_unverified`, and the validated directory stays open for the life of the attempt. Default and release builds off Linux refuse every root before creating anything. Only `ha-fault-barriers` builds off Linux use the degraded subset and log `writer_image_root_degraded` at warn level on every start.
- **Layout (section 4).** `<root>/<fp>/e-<E:020>/intents/a-<nonce>.json` is written create_new and synced (file and directory) before `<root>/<fp>/e-<E:020>/a-<nonce>/` is created create_new, owner-only; then `image.json` at stage `intent`. `fp` is the SHA-256 hex of `installation_id \0 scope_id \0 lineage`. A failure once the directory exists quarantines the attempt. Nothing is a `TempDir`, nothing is under `.vlite-cloud-restore-`, nothing is deleted, and the layout survives `Drop`.
- **Nonce (section 4).** 16 bytes from `getrandom::fill`; an all-zero draw is redrawn. A test-only queue lets tests preselect the nonce, because barrier sites match the exact attempt.
- **Witnesses (section 7).** `vlite.writer-image-intent/1`, `vlite.writer-image/1` (stages `intent`, `restored`, `claimed`, `quarantined`), `vlite.writer-image-receipt/1` and `vlite.writer-image-quarantine/1`, all `deny_unknown_fields`, strictly validated on encode and decode, read with a 64 KiB bound. `image.json` is replaced atomically (temporary file, fsync, rename, directory fsync); the intent, `receipt.json` and `quarantine.json` are create_new. `restored` advances only from `intent`, `claimed` only from `restored` and only for its own epoch's claim, and quarantine is final.
- **Free space (section 8).** `check_space` refuses with 507 `writer_image_space_insufficient` when free space is below `restore_space_needed(database, bundle)` or cannot be measured. The injector is a static `Mutex<Vec<(PathBuf, Option<u64>)>>` compiled only under `any(test, feature = "ha-fault-barriers")`, so it reaches every thread and the real feature binary.

Agent decisions (S2a), for confirmation:

1. `writer_image_root_unverified` is 409; only `writer_image_space_insufficient` is 507 (section 10 names only that status).
2. The intent document is `vlite.writer-image-intent/1` with the attempt record and its creation time; the witness attempt record carries the authority `Target` (account, containers, prefix, endpoint, auth mode; never a key) rather than separate store and prefix fields.
3. At most 8 draws, then `internal_error`: a source returning only zeroes is broken, and the attempt never starts.
4. The shared directories (`fp/`, `e-*/`, `intents/`) accept an existing real directory and refuse anything else; only the attempt directory and the witness files are create_new.
5. The degraded subset refuses any `\\` or `//` prefix (even a verbatim path to a local drive), drives `GetDriveTypeW` reports as remote, non-drive prefixes, links and reparse points.
6. A local I/O failure is `writer_authority_unavailable` (as for a legacy base install), except `ErrorKind::StorageFull`, which is `writer_image_space_insufficient` (decision 16a).

Red (tests against a scaffold without the guards): Windows default `0 passed; 4 failed` (nonce at `tests.rs:105`, free space `unwrap_err()` on `Ok` at `:289`, default build accepting a root at `:645`, witness `zero nonce: accepted` at `:135`); Windows `ha-fault-barriers` `1 passed; 7 failed` (adds `a file: accepted` at `:662`, the missing intent at `:343`, the layout at `:379`, `claimed before restore` at `:464`); Linux `2 passed; 7 failed` (adds `a link to a valid root: accepted` at `:539`). `every_allocation_is_a_new_attempt_and_never_reuses_one` and `root_is_created_owner_only_and_never_changed` already held on the scaffold: they are regression guards whose evidence is mutants I2, R8, R9 and R10.

Green: Windows default `4 passed; 0 failed`, Windows `ha-fault-barriers` `8 passed; 0 failed`, Linux `9 passed; 0 failed` (selector `server::writer_authority::image`).

Mutants (Linux unless noted; selector `server::writer_authority::image`):

| ID | Single edit | Result |
|---|---|---|
| R1 | owner check `if metadata.uid() != euid` -> `if false` | killed (`a foreign owner`) |
| R2 | mode mask `0o077` -> `0o070` | killed (`mode 701: accepted`) |
| R3 | NFS arm never matches | killed (`NFS: accepted`) |
| R4a/b/c | CIFS, SMB2 or SMB removed from the refused magics | killed, each |
| R5 | an unidentified file system accepted | killed |
| R6a | `O_NOFOLLOW` dropped | killed (`a link to a valid root: accepted`) |
| R6b | `O_DIRECTORY` dropped | survived the first test version (its file was 0644, refused by the mode check); the test now uses an owner-only file: killed (`an owner-only file: accepted`) |
| R7 (Windows default) | the off-Linux refusal returns a root | killed (`refused`) |
| R8 | root created with `create_dir` (default mode) | killed (6 tests) |
| R9 | missing parents created (owner-only) | killed (`missing parent: accepted`) |
| R10 | an existing root chmodded to 0700 | killed (`the root is never changed`) |
| D1 (Windows feature) | the `\\`/`//` prefix check removed | survived the first test version (GetDriveTypeW also refuses every UNC path); a verbatim local-drive path case now kills it |
| N1 | `bytes != [0; 16]` -> `true` | killed |
| N2 | one draw only | killed |
| W1 | the witness all-zero nonce check removed | killed (`zero nonce: accepted`) |
| I1 | attempt directory created before the intent | killed |
| I1b | no intent written | killed |
| I2 | witnesses written without create_new | killed (2 tests) |
| I3 | an existing attempt directory adopted | survived the first test version (the occupying entry was a file); the test now occupies the name with a foreign directory: killed |
| O1 | `claimed` without the stage check | killed |
| O2 | `claimed` without the epoch check | killed |
| O3 | `restored` twice | killed |
| O4 | quarantine not final | killed |
| S1 | unmeasurable free space accepted | killed |
| S2 | `free >= needed` -> `free > needed` | killed |

Every listed mutant is killed by the final tests; the three first-version survivors are recorded above with the test change that kills them.

### S2a follow-up: the root's parent (decision 11 amendment)

HA `6aabf3fa` (merged into this branch) amends section 5: "the parent (`/data`) is checked only to be a real directory". The first S2a relied on `mkdir`, which follows a linked parent, so `validate_root` now checks the parent with `symlink_metadata` before creating or validating the root (Linux and the degraded subset) and refuses anything but a real directory with `writer_image_root_unverified`. Nothing is created through a linked parent.

- Red (tests only): Linux `root_refuses_links_files_foreign_owners_shared_modes_and_network_file_systems` panicked at `tests.rs:584` with `a linked parent: accepted` (8 passed, 1 failed); Windows `ha-fault-barriers` `degraded_root_off_linux_accepts_only_a_real_local_directory` panicked at `tests.rs:717` with `a junction parent: accepted` (7 passed, 1 failed). The Windows case uses `mklink /J`, which needs no privilege.
- Green: Linux 9 passed, Windows `ha-fault-barriers` 8 passed, Windows default 4 passed.
- Mutants: R11a (`symlink_metadata(parent)` -> `metadata(parent)`, following the link) and R11b (any parent accepted), on Linux and on the Windows `ha-fault-barriers` build: all four killed (`a linked parent: accepted`, `a junction parent: accepted`), each after a passing unmutated baseline.

## S2b: profile flags, help text and CR-S3-3

Code: `src/bin/vlite-server.rs`; tests in `tests/server_writer_authority_cli.rs` and `tests/server_cli.rs`.

- `--writer-profile legacy|disposable-v1` or `VLITE_WRITER_PROFILE`; the flag wins and the environment is read only without it. Any other value, an empty value, a missing value or a repeated flag is `invalid_arguments`, and the value is never echoed. Unset and `legacy` are unchanged.
- `disposable-v1` refuses a positional database path and `--create-if-missing`/`--create-format`, and requires `--writer-image-root` (flag only) and `--archive-policy-file`. Because the policy file is a writer authority option, the existing authority checks also give it `--authority-target-file`, `--serve-mode writer`, no `--grpc-bind` and persistent durability (`--durability none` keeps its `writer_authority_base_unverified`). `--writer-image-root` without `disposable-v1` is refused.
- CR-S3-3: `disposable-v1` refuses `VLITE_ADMIN_DIR` explicitly, ahead of the generic `--archive-policy-file` refusal, and requires `--archive-policy-file`; both are pinned in `tests/server_cli.rs`.
- Both flags are in `SERVER_FLAGS` and the frozen fragment ends the "Writer authority:" usage line. A startup failure prints the JSON error line for the new flags and for any `VLITE_WRITER_PROFILE` other than `legacy`.
- Interim: after every argument refusal (including `ServerOptions::validate`, which reads the policy file) a `disposable-v1` start answers `writer_image_unimplemented` until S2c lands.

Agent decisions (S2b), for confirmation: the path-less form rule (recorded in the interface, section 1); requiring `--archive-policy-file` (since confirmed by CR-S3-3), because `bind` refuses a disposable writer without a budget only after its claim; and the JSON error line for an environment-selected profile.

Red (unmodified binary, new tests): `help_alone_prints_usage_and_server_flags_without_opening_or_creating_anything` panicked at `tests/server_cli.rs:2300` (`--writer-profile` not listed); `writer_profile_is_validated_before_any_side_effect` panicked at `tests/server_writer_authority_cli.rs:250` with the bare usage text for a complete `disposable-v1` launch. `help_server_flags_match_the_launch_parser_exactly` held (regression guard). The first green attempt failed because `config()` validates the policy file; the test now writes a real disposable policy and target, and asserts that nothing else is created. The CR-S3-3 red is mutant P16: without the explicit check only the generic refusal fires.

Green: Linux and Windows `server_cli` 29 passed, `server_writer_authority_cli` 4 passed (the three existing legacy startup tests unchanged).

Mutants (`tests/server_writer_authority_cli.rs` unless noted), all killed:

| ID | Single edit |
|---|---|
| P1 | any profile value parses as `disposable-v1` |
| P2 | any profile value parses as `legacy` |
| P3 | `VLITE_WRITER_PROFILE` ignored |
| P4 | the environment wins over the flag |
| P5 | `--writer-image-root` accepted for legacy |
| P6 | `disposable-v1` accepts a positional path |
| P7a, P7b | `disposable-v1` accepts `--create-if-missing`, or `--create-format` alone |
| P8 | `disposable-v1` without `--writer-image-root` |
| P9 | `disposable-v1` without `--archive-policy-file` |
| P10 | `VLITE_WRITER_PROFILE` does not select the path-less form |
| P11 | a first `--writer-profile` does not select the path-less form |
| P12 | a path-less legacy start accepted |
| P13 (`server_cli`) | the frozen help fragment changed |
| P14 | no JSON error line for an environment-selected profile |
| P15 | a repeated `--writer-profile` accepted |
| P16 (`server_cli`, CR-S3-3) | the explicit `VLITE_ADMIN_DIR` refusal removed |
| P17 (`server_cli`, CR-S3-3) | `--archive-policy-file` not required |

## Validation (S2a + S2b + CR-S3-3)

- `cargo fmt --all -- --check`: clean.
- `cargo clippy --locked --workspace --all-targets --all-features -- -D warnings`: clean with stable 1.99.1 and with `+1.100.0` (CI lint toolchain). The first run flagged `type_complexity` in the witness test tables; a local type alias fixed it.
- `cargo +1.89.0 check --locked --features server,ha-fault-barriers --lib --bins --tests` (MSRV): clean.
- `cargo test --locked --features server --lib --no-fail-fast`: Windows 3075 passed, 0 failed, 10 ignored; Linux 3105 passed, 0 failed, 10 ignored.
- `python tests/api_reference.py`: OK, 952 public API items (unchanged). `vlite-server` launch flags are not an `api.html` surface: the checker's CLI keys are the `vlite-shell` commands and `vlite-memory-cli` verbs, and it skips `bin/` and `server` sources; help parity for these flags is enforced by `tests/server_cli.rs`.
- `python tests/graph_build_boundary.py`: OK.
