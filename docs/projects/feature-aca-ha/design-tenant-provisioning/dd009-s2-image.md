# DD-009 S2: disposable writer image (implementation record)

Status: S2a, S2b, CR-S5-S2a/S2b, S2c, S2c2 and S2d implemented. Nothing here activates production, publishes a release or contacts Azure. The interface is frozen in `dd009-s2-interface.md`; coordinator decisions 9, 11, 12b, 16, 20c, 22, 24 (with its S6 slice B addendum), 25, 26 and 27, the S2c and S2d rulings, and CR-S3-1, CR-S3-3 and CR-S5-1 override it where they differ. Agent decisions are made under the user's delegation ("take your best judement in my absens for any approval") and are listed for coordinator confirmation.

Method: test-first. Each slice recorded its failing tests before the implementation, then green on Windows (default and `ha-fault-barriers` builds) and Linux (WSL Ubuntu 24.04, ext4 `/tmp`, uid 0). Every safety guard was mutated with single edits in copies outside the checkout (`/root/s2-mut-*`, `/root/s2d-mut`, `Q:\Temp\s2-mut-win`, `Q:\Temp\s2c-mut-*`), each edited file written anew (fresh mtime) and restored byte-for-byte with a SHA-256 check; each lane first ran an unmutated baseline that passed. S2c's mutants ran on Windows `ha-fault-barriers` builds (the flow tests run there) with build outputs on `C:`, because the WSL disk image is on the shared `Q:` drive, which ran out of space during the first S2c lanes.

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
- Interim: after every argument refusal (including `ServerOptions::validate`, which reads the policy file) a `disposable-v1` start answered `writer_image_unimplemented` until S2c, which removes it.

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

## CR-S5-S2a and CR-S5-S2b: the writer profile marker

Base: the S2 branch with CR-S5-1 commit 1 (`cb3caa4e`) merged. Commit `3a0ff73f`. Code: `src/server/writer_authority.rs` and its tests, `tests/server_cli.rs` (usage parity) and `tests/server_writer_authority_cli.rs`.

- CR-S5-S2a: `check_profile` refuses a record whose `writer_profile` is not the writer's own with `writer_profile_mismatch` (409). A legacy start (`prepare_database` and the legacy claim) refuses any marked record before any effect; a disposable start (S2c) refuses any record not marked `disposable-v1` before anything is allocated. The existing legacy writer tests are unchanged.
- CR-S5-S2b: `vlite-server authority init [--writer-profile legacy|disposable-v1]` (default `legacy`) calls `create_profiled`. Any other value, and the flag on `show`, is refused before the target is read, and is never echoed. The summary that `init` and `show` print adds `writer_profile` only for a marked record, so `authority show` names the profile (decision 25(d)).

Red (Linux, the tests before the code): lib `0 passed; 2 failed` (`legacy_writer_refuses_a_disposable_profile_record_before_any_effect` at `writer_authority.rs:757`, `authority_init_writes_the_requested_profile_and_show_names_it` at `:693`); CLI `authority_usage_lists_exactly_the_flags_each_verb_accepts` (`tests/server_cli.rs:2517`) and `authority_init_writer_profile_is_validated_before_the_target_is_read` (`tests/server_writer_authority_cli.rs:99`) failed.

Green: Linux lib 46 passed (selector `server::writer_authority::`), `server_cli` 30 and `server_writer_authority_cli` 5 passed; Windows full lib 3103 passed, 0 failed, 10 ignored; `cargo fmt`, `clippy +1.100.0 --all-features -D warnings` and `api_reference.py` (952) clean.

Mutants (Linux), each killed after passing baselines: C1 the summary never names the profile; C2 it names one for legacy too; C3 `legacy` writes the marker; C4 `disposable-v1` writes none; C5 any value is accepted (lib and CLI); C6 `init` refuses the flag; C7 `init` ignores the profile; C8 the legacy preparation skips the check; C9 the legacy claim skips it; C10 the check never refuses; C11 the usage omits the flag; C12 `show` accepts the flag.

## S2c: restore and one-shot claim

Base: `aa0a0a7c` (CR-S5 `3a0ff73f` plus the decision 16b reader `2970b860`). Code: `src/server/writer_authority/disposable.rs` (new, tests in `disposable/tests.rs`), `writer_authority/image.rs`, `writer_authority.rs`, `cloud_backup/archive.rs` (`RestorePlan`, `Sets::restore_plan`, the replay injection site), `cloud_backup/inject.rs` (new), `cloud_backup.rs` (the download injection site; `hash_file` visible to the server), `src/bin/vlite-server.rs` and `tests/server_writer_authority_cli.rs`.

- **Preparation** (`WriterAuthority::prepare_image`, interface section 9 steps 1 to 6 in decision 24's order). It is one shot. The archive policy and its disposable budget are required before anything is created (CR-S3-1's two `bind` refusals, made early). The root is validated, and created if absent. The authority is read once. A record that is not `disposable-v1`, already has a writer, has no base, or whose base is not strictly earlier than E is refused before anything is allocated: no intent, no directory, no quarantine (decision 22(f)). Then come the nonce, the metadata-only restore plan of the exact base (set record, manifest and HA index; no pin, no payload) and the free-space admission at the root against `restore_space_needed(database + segments, bundle)`, which fails closed with 507 before the intent. Only then are the intent and the attempt directory created, the attempt announced (S7), and the base restored and verified into `download/` (barrier `during-restore-replay`). The result is installed as `database.vlite` (`rename_no_replace`, directory sync, hash) and witnessed `restored`. The observation is never refreshed.
- **Claim** (steps 7 to 11, CR-S3-1, decision 9). The binary opens `database.vlite` and points the archive runtime at the attempt's `backup-state/` (decision 22(a)). `with_writer_authority` then:
  1. checks that the opened database is the restored image (lineage and sequence);
  2. reaches barrier `after-restore-before-claim`;
  3. applies the ITEM-007 lifecycle guard;
  4. claims exactly once against the same observation (an unknown outcome is resolved by readback; any refusal is final);
  5. calls `bind` and `WriterFence::disposable`, and moves the fence Claiming, Recovering, Serving;
  6. writes `receipt.json` and its event;
  7. installs the engine meter;
  8. reaches barrier `after-claim-before-first-head`.

  Startup never confirms a baseline, so data, reads and `/ready` stay latched (S3).
- **Failure.** Every failure once the attempt exists quarantines it in place with its reason code and the stage reached, and nothing is retried. A prepared image dropped before its claim is quarantined.
- **Full volume** (decisions 16a and 22). `StorageFull`, ENOSPC/EDQUOT or Windows 112/39 during the download or the replay is 507 with `quarantine.json` at stage `intent`. `cloud_backup::inject` (test and `ha-fault-barriers` builds only) fails the Nth download or replay write under one attempt directory with a real `StorageFull`, through the normal mapping; it is the seam for S2d's `inject-storage-full`.
- **Typed startup line** (decision 22(c)). Every typed refusal prints `{"error", "code", "status"}` (`WriterAuthority::refusal_line`); a refused start never binds a listener (the CLI test holds the `--bind` port).
- **Witness events** (decisions 20c and 25c, interface section 7). Exactly `event` and the attempt record without its target, plus `writer_id_prefix`, `claim_epoch`, `claim_revision` and `claimed_unix_ms` (receipt), or `reason`, `stage` and `quarantined_unix_ms` (quarantine).
- The interim `writer_image_unimplemented` refusal is removed.

Agent decisions (S2c), for confirmation:

1. Once the fence is installed, a later startup failure (for example the listener cannot bind) leaves the attempt `claimed` with its receipt and no quarantine. The process exits without serving, and the next start finds the record claimed (`writer_authority_claimed`) until explicit failover, as for a legacy writer.
2. A prepared image dropped before its claim is quarantined with reason `internal_error`.
3. A full volume is recognised by the rendered error text, because the download and replay paths report local I/O failures only as text: `StorageFull`'s own rendering and the platform's full-volume codes.
4. `during-restore-replay` is reached once per restore, just before the replay. The per-frame placement of decision 22(d) lands in S2d.
5. `refusal_status` is a hand-maintained table that lists every S2 code; a unit test checks each entry it can construct against the status its constructor assigns.
6. Only a successful `prepare_image` blocks a second call. The binary exits on the first failure, so there is never a second call.
7. An HA base naming an absent set, or an index that does not match it, is `cloud_set_corrupt` from the plan (the HA head path treats the authority as authoritative) and refuses the start as `writer_authority_base_mismatch`.
8. `--writer-image-capacity-file` is not reserved in the parser before S6 slice C (interface section 11).

Red (a scaffold with `prepare_image`, `restore_plan`, the injector, `full_volume` and `refusal_line` stubbed; Windows `ha-fault-barriers`, filters `server::writer_authority::` and `server::cloud_backup::inject`): `54 passed; 17 failed`, every new S2c test. The CLI test `writer_profile_is_validated_before_any_side_effect` failed on the untyped line (`tests/server_writer_authority_cli.rs:371`). `a_legacy_writer_refuses_a_disposable_budget_before_the_authority_read` held on the scaffold, since it exercises `prepare_database`; mutant W5 is its evidence.

Green: at the S2c commit `947659b9`, Windows default 55 passed and `ha-fault-barriers` 71 passed (same filters), and the Windows full lib 3118 passed, 0 failed, 10 ignored. At the merged head `ec4f917d` (with HA `354a7bb4`): Windows `ha-fault-barriers` 71 passed, `server_cli` 30 and `server_writer_authority_cli` 5 passed; Linux default and `ha-fault-barriers` 73 passed each, `server_cli` 30 and `server_writer_authority_cli` 5 passed.

Mutants (Windows `ha-fault-barriers`, the same filters, or the CLI test where noted), killed unless stated:

| ID | Single edit |
|---|---|
| D1 | a second `prepare_image` is not refused |
| D2, D3 | a missing policy, or a policy without a budget, is not refused up front |
| D4 | the authority is read before the root is validated |
| D5 | CR-S5-S2a disposable direction: an unmarked record is not refused |
| D6 | a claimed record is not refused before allocation |
| D7 | no base is not `writer_image_base_missing` |
| D8 | the explicit phase and base-epoch guard removed: **survived, equivalent**. `Record::validate` already refuses a base whose epoch is not below E, and `Serving` requires a writer, which is refused just before |
| D9 | no free-space admission |
| A1, A2 | the plan, or its peak, omits the archived segments |
| I1, I2 | unmeasurable free space admits; exactly the needed space is refused |
| D10 | a failed restore is not quarantined |
| D11 | a full volume during the restore is not mapped to 507 |
| I3, I4 | the kind-only `StorageFull` text, or ERROR_DISK_FULL (112; ENOSPC on Linux), is not a full volume |
| C1, A3 | download or replay writes bypass the injection seam |
| J1 to J5 | the injector ignores its occurrence, is not spent, counts writes outside its directory, accepts occurrence 0, or accepts a second injection for one phase |
| D12 | an unclaimed prepared image dropped is not quarantined |
| D13 | a failed claim is retried once |
| D14 | a failed claim is not quarantined with its reason |
| D15 | the ITEM-007 guard is ignored |
| D16 | ownership does not reach Serving at the claim |
| D17 | the engine meter is not installed |
| D18 | the opened database is not checked against the restored image |
| D19, D20, D21 | barrier `after-restore-before-claim`, `after-claim-before-first-head` or `during-restore-replay` removed |
| I5, I6, I7 | the receipt event carries the full writer ID, is renamed, or the quarantine event is not emitted |
| I8 to I12 | the events carry the storage target, omit the observed ETag or the base's manifest digest, the receipt event carries an extra field, or the quarantine event's time is not the witness's |
| W1 to W4 | space refusals are not 507; `writer_image_base_missing` has no status; the typed line omits its status or its code |
| W5 | CR-S3-1: a legacy start does not refuse a disposable budget |
| W6 | a legacy preparation after a prepared image is not refused |
| B1 (CLI) | the binary prints the untyped line |
| B2 (CLI) | the archive runtime directory is not the attempt's `backup-state/`: **survived**. No end-to-end start of the binary runs without a coordination store; S7's two-process Azurite harness covers it (B10 hashes `backup-state/`), and `image_paths()` is pinned by the flow test |

The lanes ran the S2c commit's code with 48 mutants. The event mutants (I5 to I12, after decision 25(c) reshaped the events), W5 and W6, and D5 and D13 again (the merge brought CR-S5-1 commit 2) ran on the merged head `ec4f917d`, each lane after a passing unmutated baseline. The scaffold reds (lib and CLI) are recorded above.

## Validation (CR-S5 + S2c, merged head `ec4f917d`)

- `cargo fmt --all -- --check`: clean.
- `cargo +1.100.0 clippy --locked --workspace --all-targets --all-features -- -D warnings`: clean. The first run flagged `inject::arm` and `disarm` as dead in non-test `ha-fault-barriers` builds (only tests arm an injection until S2d's control command); they carry `cfg_attr(not(test), allow(dead_code))`, as elsewhere in the crate.
- `cargo +1.89.0 check --locked --features server,ha-fault-barriers --lib --bins --tests` (MSRV): clean at the S2c code.
- `cargo test --locked --features server --lib --no-fail-fast`: Windows 3141 passed, 0 failed, 10 ignored; Linux 3183 passed, 0 failed, 10 ignored.
- `tests/server_cli.rs` 30 passed and `tests/server_writer_authority_cli.rs` 5 passed, on Windows and Linux.
- `python tests/api_reference.py`: OK, 952 public API items (unchanged).
- `python tests/graph_build_boundary.py` (in a detached worktree at `ec4f917d`): OK, 10 tests.

## S2c2: the published claim receipt, its linkage and no memory bindings (decisions 26 and 27)

Base: `a48991bf` (S2c). Commits:
- `610d8fef`: I-1, I-2 and decision 27, with their tests.
- `545fd02c`: merge of HA `63197e0f` (batch 12).
- `007951d9`: merge of S3 (d) part 2 `8bf99950`. It adapts the fence construction to the new `ClaimLinkage` in the same commit (I-4), because neither side compiles alone.
- The next commit: the I-4 test and these records.

Code: `writer_authority/disposable.rs` and `disposable/tests.rs`, `writer_authority/image.rs` and `image/tests.rs` (plus `image/reader.rs`'s one test call), `writer_authority.rs`, `src/bin/vlite-server.rs` and `tests/server_writer_authority_cli.rs`.

- **Claim receipt (I-1).**
  - `Attempt::receipt` encodes the receipt once, right after the claim.
  - `Attempt::claimed(&ClaimReceipt)` writes exactly those bytes as `receipt.json` (create_new) with its event, and refuses a second call or another attempt's receipt.
  - `claim_steps` then publishes the same bytes create-only as `{prefix}writer-attempts/v1/e-{E:020}/claim.json`, and reads them back whatever the create returned (at most the receipt's length). Equal bytes publish.
  - Another object is `writer_authority_conflict`, a refused write `writer_authority_unavailable`, and a write or readback that cannot be confirmed `writer_authority_unresolved`. Each quarantines the attempt at stage `claimed`, before the engine meter and barrier `after-claim-before-first-head`, so it never serves.
- **Names and decoder (I-2).** `image::coordination_name(prefix, epoch, leaf)`, and `image::decode_claim_receipt`, which is the strict witness decoder: an unknown field, another schema, a claim epoch other than E or a malformed writer ID refuses.
- **Marker (I-3).** CR-S5-S2a (`3a0ff73f`) already refuses an unmarked record before anything is allocated, so a published receipt always implies a marked record.
- **Claim linkage (I-4).** `WriterFence::disposable(store, claim, identity, ClaimLinkage { claim_receipt_sha256, memory_binding_generation }, budget)`. It carries the SHA-256 of the exact receipt bytes and the Service's memory-binding generation at the claim, computed before the fence is built and never again. Under decision 27 the generation is 0.
- **No memory bindings (decision 27).**
  - The binary passes `config.memory_bindings_file.is_some()`, which covers both the flag and `VLITE_MEMORY_BINDINGS_FILE`, to `WriterAuthority::set_memory_bindings` on every authority start.
  - `prepare_image`'s precheck refuses a disposable start with `writer_memory_bindings_unsupported`. The code is 409 in `refusal_status`, and the typed-status test checks it against its constructor. The check comes after the policy and budget checks and before the root.
  - `prepare_database` ignores the flag, so legacy is unchanged.

Agent decisions (S2c2), for confirmation:

1. The `claim.json` create is not retried. A write lost with an unknown outcome, whose readback finds nothing, is unresolved and final, as for the one-shot claim. `create_verified` is not reused: it retries once, skips the readback after a confirmed create, and answers cloud codes rather than the authority's.
2. The publication reuses the authority's codes and statuses (409 conflict, 503 unavailable or unresolved). Its readback reads at most the receipt's length, so a larger rival object is `TooLarge`, which is a conflict.
3. `writer_authority_claimed` is still logged right after `receipt.json`, before the publication, since the authority already names the writer. A failed publication follows it with `writer_image_quarantined`.
4. The publication precedes the engine meter, and both precede the barrier. If the meter fails after a published receipt, `claim.json` stands without a first head, and a strict reader refuses to enroll (`reader_enrollment_unproven`).
5. When the policy or budget is missing too, that refusal shows first: the bindings refusal comes after them in the precheck.

Red, recorded against compiling scaffolds before each implementation:
- I-1 and I-2 (Windows `ha-fault-barriers`, filters `server::writer_authority::` and `server::cloud_backup::inject`; stubbed `coordination_name` and `decode_claim_receipt`, no publication): `70 passed; 4 failed`. The failures were the name test, the exact-bytes publication test, the unconfirmed-receipt test (at the rival case) and the barrier test (no `claim.json` at `after-claim-before-first-head`).
- Decision 27 (Windows default; the field and setter present, no precheck, no status entry): lib `0 passed; 2 failed`. The precheck test got `writer_image_root_unverified`, and the typed-status test's line had no code or status. CLI `disposable_writers_refuse_memory_bindings_before_any_side_effect` failed on the code.
- I-4 (Windows `ha-fault-barriers`, a linkage of 64 zeros): `75 passed; 1 failed`. The first-head test published a first head whose `claim_receipt_sha256` was not `claim.json`'s.

Green: at `610d8fef`, Windows default 57 and `ha-fault-barriers` 75 passed; Linux default and `ha-fault-barriers` 77 passed each; `server_cli` 30 and `server_writer_authority_cli` 6 passed on both. At the merged head, with the I-4 test: Windows `ha-fault-barriers` 76 and Linux default and `ha-fault-barriers` 78 each. The counts differ by platform-only tests: four on Linux (root and capability-file checks, the SMB restore refusal) and two off Linux (the degraded root and capability-file subsets).

Mutants (Windows, the same filters, or the CLI test where noted), killed unless stated:

| ID | Single edit |
|---|---|
| C1 | the exact-bytes readback is skipped after a confirmed create |
| C2 | `claim.json` is published after the meter and barrier `after-claim-before-first-head` |
| C3 | a re-encoded (pretty) receipt is published instead of the exact bytes |
| C4 | the writer serves after a failed publication |
| C5 | a readback of any content is accepted |
| C6 | an unreadable or missing readback counts as published |
| C7 | a definite write refusal is read back like an unknown outcome |
| C8 | a rival receipt is reported unresolved, not a conflict |
| C9 | the receipt is published before `receipt.json` is durable |
| C10 | `claimed()` records another attempt's receipt |
| C11 | `receipt.json` is not the bytes published |
| C12 | the coordination name drops its `v1` segment |
| C13 | `decode_claim_receipt` skips the witness checks |
| C14 | `receipt()` drops its epoch check: **survived, equivalent**. `witness::encode` runs `Receipt::check`, which refuses a claim epoch other than E |
| E1 | the linkage digest is not that of the published bytes |
| E2 | the linkage generation is pinned to 0 instead of the Service's |
| D27a | the memory-bindings refusal is removed |
| D27b | the refusal comes only after the root is validated (and created) |
| D27c | the code has no status in `refusal_status` |
| D27d (CLI) | the binary never tells the authority about the bindings file |

C1 to C14 ran on `610d8fef`'s code, after baselines that passed. E1, E2, the D27 mutants, and C2 and C4 again ran on the merged head; each lane first ran an unmutated baseline that passed.

## Validation (S2c2, merged head with HA `63197e0f` and S3 `8bf99950`)

- `cargo fmt --all -- --check`: clean.
- `cargo +1.100.0 clippy --locked --workspace --all-targets --all-features -- -D warnings`: clean.
- `cargo +1.89.0 check --locked --features server,ha-fault-barriers --lib --bins --tests` (MSRV): clean.
- `cargo test --locked --features server --lib --no-fail-fast`: Windows 3193 passed, 0 failed, 10 ignored; Linux 3238 passed, 0 failed, 10 ignored.
- `tests/server_cli.rs` 30 passed and `tests/server_writer_authority_cli.rs` 6 passed, on Windows and Linux.
- `python tests/api_reference.py`: OK, 952 public API items (unchanged; `set_memory_bindings` is `#[doc(hidden)]` like the other startup methods).
- `python tests/graph_build_boundary.py` (in a detached worktree at `37084da5`): OK, 10 tests.

## S2d: fault sites, control hooks, the injection seam and `open_attempt`

Base: `62d6854b` (S2c2) with S3's `Runtime::open_attempt` merged (`b1ad2196`, S3 `bfffc7e5`; only `backup_policy.rs` and `backup_policy_s3_tests.rs` change). Commits:
- `a1412b91`: S2d, with its tests and the interface amendments.
- `01930594`: merge of HA `2fe62062` (batch 13). It changes no S2 file. It was pushed first, so the coordinator could settle the request-site split against it.
- `55f62b7f`: the group-commit leg's own tests (the ordering test and B08 also run with group commit on).
- `7240cc75`: merge of HA `f99c4ad3` (batch 16). Its one conflict was HA-ACA.md's sources sentence, where both sides are kept.
- The next commit: these records, and the interface's citation of the renamed PRD section.

Code: `src/server.rs`, `server/admin.rs`, `writer_authority.rs`, `writer_authority/request_site.rs` (new), `writer_authority/disposable.rs` and `disposable/tests.rs`, `writer_authority/image.rs`, `cloud_backup/inject.rs`, `cloud_backup/archive.rs`, `writer_fence.rs` (the approved hunk), `src/bin/vlite-server.rs` and `tests/ha_control_startup.rs` (new; Unix with `ha-fault-barriers`).

- **Replay frames** (S2d ruling). One replay frame is one archived checkpoint. `Sets::apply_segments` reaches `during-restore-replay` once per checkpoint, after its segment is downloaded and verified and before the batch holding it is applied, at the thread's archive barrier site. Only the disposable restore enters that site (`barrier_site::enter`, on its own thread, for the restore), so legacy, reader-apply and cloud-recovery restores reach nothing. S2c's single pre-replay reach, and `restore_base`'s `before_replay` parameter, are gone.
- **Request sites** (decision 22(d)). In test and `ha-fault-barriers` builds a disposable writer's REST request is a barrier site: the attempt site plus the request's generated ID (`<pid>-<counter>`, answered as `x-request-id`). `observe` scopes the request's task with it.
  - `before-new-write-admission`: an authorized mutation, before `WriterFence::admit`.
  - `after-commit-check-before-local-mutation`: after `verify_before_commit` and before the engine operation, on both legs. In `run` the site is the request task's own. On the group-commit leg (`run_mutation`) it is captured in the request's task and moved into the job, which runs on the committing thread. `request_site::commit_section` also enters the site on that thread.
  - `before-local-flush`: the approved single exception, one cfg-gated `if` in `writer_fence.rs` `Meter::admit`. After a successful reservation it releases the gate and reaches the entered request's site, once per reserved frame. Default builds are unchanged.
  - `after-final-authority-check-before-ack`: in `observe`, after the response's final verification and the ambiguous-write guard, for a successful mutation.

  Reads, refused reservations, background work and legacy writers reach none of them. The async reaches wait on the blocking pool. The coordinator confirmed the split: S2d places all four request sites, including both legs of `after-commit-check-before-local-mutation` and `before-new-write-admission`, and S3 places none of them.
- **Decisions 22(e) and 22(h).** A disposable writer's first baseline publication runs on a detached post-bind worker, `Service::spawn_initial_archive_base`, spawned once the data listener is bound; a legacy writer still awaits it before serving. S2c2's pre-bind placement of `after-claim-before-first-head` is unchanged. Its new test arms the site before the attempt continues and sees the claim parked, `claim.json` published and no service returned. After the release, the worker's own occurrence passes unarmed.
- **Decision 3's conditions.** `image::is_full` recognizes a full volume from the io error while it exists: kind `StorageFull`, or a raw code in `FULL_CODES` (`ENOSPC` and `EDQUOT` on Unix, 112 and 39 on Windows). `io_refusal` uses it. `full_volume` matches text, with the same codes, only for the download and replay errors, which cross a string boundary. The test pins each code (`EDQUOT` is 122 on Linux and 69 on macOS), and an unrecognized error still refuses, as `writer_authority_unavailable`. Review F5 (`79c63428`) supersedes the text matching: no error text is matched any more.
- **The `inject-storage-full` seam** (decision 22(b)). The disposable restore registers its attempt nonce and staging directory before its announcement, and closes the registration when the restore ends, which removes an unspent injection. `inject::arm_attempt` arms by nonce. It refuses an unregistered attempt (`storage_full_mismatch`), an ended restore (`storage_full_late`), a phase already armed (`storage_full_conflict`) and occurrence 0 (`storage_full_invalid`). A fired injection is spent and reports its consumption through a callback, outside the seam's locks. The authenticated, one-shot, journaled control command that calls it belongs to the pool-owned `barrier/control*.rs`; its snippet went to the coordinator. Reviews G6 and F4 amend the seam. G6 moves the registration and the announcement before the attempt is allocated. Under F4, a phase that was armed once cannot be armed again, even after its injection fired.
- **S7 hook items 1, 2 and 4** (`ha-fault-barriers` builds). The binary starts the control channel (`start_ha_control`) right after reading its configuration, before any authority, listener or file, and holds at `go`. The authority monitor parks at its park point before each recheck; a control failure ends the monitor with `ha_control_failed`, which the binary takes as its stop path. The decision 5 ruling amends this: the failed park fences the writer before the monitor ends. The shutdown parks before the drain; a control failure still stops the listeners, and the process exits with the error.
- **S3's `open_attempt` CR** (decision 24 addendum). `claim_steps` returns the `AttemptIdentity` its fence was built with, and the claim hands it to the service (`Service::with_writer_attempt`). `admin::configured_service` opens a disposable writer's archive runtime through `Runtime::open_attempt` on the attempt's own `backup-state`; legacy writers keep `Runtime::open`. Retained state refuses the start with `writer_archive_state_not_fresh` and is kept. The code is 409 in `refusal_status` and its cross-check test, and has an HA-ACA runbook row.

Agent decisions (S2d), for confirmation:

1. `writer_archive_state_not_fresh` comes after the claim, because the runtime is configured after `with_writer_authority`. As in S2c decision 1, it does not quarantine: the process exits before any listener binds, and the next start refuses `writer_authority_claimed` until failover. Review F1 found that the binary bound its data listener before this configuration. Since `c2462965` a disposable writer is configured before the bind (see "S2d review follow-ups" below).
2. An attempt registers with the seam once; a second registration is a conflict, even after its restore ended. A failed registration is `internal_error`, which quarantines the attempt like any restore failure.
3. Request sites use the server's generated request ID, never a client-supplied one; a harness arms the next counter value.
4. Only an authorized mutation reaches `before-new-write-admission`, and only a successful mutation response reaches `after-final-authority-check-before-ack`.
5. A failed shutdown park stops the listeners and exits nonzero with the error. A failed monitor park ends the monitor with `ha_control_failed` and leaves the fence state unchanged. The coordinator confirmed the shutdown half. The decision 5 ruling (`7c78666b`) supersedes the monitor half: a failed monitor park fences the writer first.

Findings, for the coordinator:

- A01's arming race, ruled (a) by the coordinator (interface section 11). The post-bind worker reaches `after-claim-before-first-head` as soon as it is spawned, so an arm after `LISTENING` could miss it. A01 therefore arms `@2` before `continue`; there is no worker gate.
- A pool-owned control test failed once on Linux, in the red `ha-fault-barriers` run: `barrier::control_tests::parking_timeout_fails_closed_and_drop_disarms_owned_barriers` got `ERR io "Resource temporarily unavailable (os error 11)"`. On Unix a socket read timeout surfaces as `WouldBlock`. It did not recur.
- A failing in-process request test left its barriers armed, and the parked blocking thread then held the tokio runtime's drop forever. The flow tests now disarm their arms on drop (`Disarming`), and the mutation harness bounds each run and kills its process tree.

Red, against compiling scaffolds:

- The 15 new lib tests (Windows `ha-fault-barriers`, selected by name): `4 passed; 11 failed`. The four that held guard behaviour the scaffold already had, and each is pinned by a killed mutant:
  - the full-volume code test, which held on Windows because std already maps 112 and 39 to `StorageFull`, and failed on Linux, where `EDQUOT` has another kind (F3, F1L);
  - the request-site scope test (R9);
  - the 22(h) test (H1);
  - the only-disposable replay test (P3).
- The two group-commit tests came after the group leg, which landed untested in `a1412b91`. Their red is the coordinator's group mutants G1 to G3.
- The `open_attempt` pair (Windows `ha-fault-barriers`, written once S3's API landed): `0 passed; 2 failed`. The retained-state start succeeded (`unwrap_err` on `Ok`), since the scaffold still opened the legacy runtime, and the fresh-state test found no claimed attempt on the service.
- Linux, filters `server::writer_authority::`, `server::cloud_backup::inject` and `server::archive_barrier`: default `81 passed; 14 failed` and `ha-fault-barriers` `80 passed; 15 failed` (the extra failure was the pool-owned flake above). `ha_control_startup`: `0 passed; 3 failed`.

Green, at the merged head `7240cc75`:

- Windows `ha-fault-barriers`, the same filters: `95 passed; 0 failed`. The Windows default subset runs inside the full lib below.
- Linux default and `ha-fault-barriers`, the same filters: `97 passed; 0 failed` each. On Linux the flow tests compile in both builds, so the counts match.
- `tests/ha_control_startup.rs` (Linux): `3 passed; 0 failed`.
- The counts differ by the same platform-only tests as in S2c2: four on Linux and two off Linux. S2d adds 19 tests on each platform: 17 in `a1412b91` and the two group-commit tests.
- Earlier points: at `01930594` (before the group tests), Windows 93 and Linux 95 each. Before that merge, the S2d working tree passed the same subsets (Windows `ha-fault-barriers` 93, default 63), and each main mutant lane's unmutated baseline passed on `a1412b91`'s tree.

Mutants (Windows `ha-fault-barriers` with the same filters, or Linux where noted), killed unless stated:

| ID | Single edit |
|---|---|
| R1 | `before-new-write-admission` is never reached |
| R2 | `after-commit-check-before-local-mutation` is reached before the pre-commit verification on the direct leg (B08 then answers 503, not 502) |
| R3 | `after-final-authority-check-before-ack` is reached before the final verification (B02 then answers 502) |
| R4 | the commit section enters no site, so nothing reaches `before-local-flush` |
| R5 | coordinator mutant: `before-local-flush` is reached before the reservation, so a refused frame reaches it |
| R6 | a refused frame reaches `before-local-flush` |
| R7 | the request's task carries no site into `run` |
| R8 | the request barriers use the attempt site, not the request ID |
| R9 | the commit guard never restores its thread's previous site |
| G1 | the group-commit job enters no site |
| G2 | coordinator mutant: the group job's site comes before its `verify_before_commit` |
| G3 | coordinator mutant: the site is not moved into the group job; `current()` is read on the committing thread |
| P1 | `during-restore-replay` is never reached |
| P2 | it is reached once per applied batch, not per checkpoint |
| P3 | the restore's site outlives the restore on its thread |
| P4 | S2c's single pre-replay reach is restored |
| M1 | the monitor never parks |
| M2 | the monitor parks after its check |
| M3 | a control failure does not stop the monitor |
| F1 | only the `StorageFull` kind is full: **survived on Windows, equivalent there**, since std already maps 112 and 39 to `StorageFull`. As F1L on Linux, where `EDQUOT` has another kind, it is killed |
| F2 | Windows 39 is not full (the text test) |
| F3 (Linux) | `EDQUOT` is not full |
| J1 | an ended restore still accepts an injection |
| J2 | the restore never registers |
| J3 | a fired injection stays armed |
| J4 | an unspent injection outlives its restore |
| J5 | the restore's end never closes its registration |
| J6 | the restore registers only after its announcement: **survived**. In-process tests run with no control, so the announcement does not wait at a continue gate. Activating the process-global control in lib tests would gate every concurrent restore. S7 F01, which arms at the continue gate, covers it. Since review G6, the Unix `flow::gate` tests run the real control in a child process and kill it on Linux (J6L, below) |
| O1 | a disposable runtime is opened by the legacy `open` |
| O2 | the claim does not hand its identity to the runtime |
| O3 | `writer_archive_state_not_fresh` has no status in `refusal_status` |
| E1 | the post-bind worker publishes nothing |
| E2 (Linux, binary tests) | the binary awaits a disposable writer's first baseline before binding: **survived**. No in-repo test starts a disposable binary end to end, since that needs a coordination store; S7 A01 covers it, as for S2c's B2 |
| H1 | the pre-bind placement of `after-claim-before-first-head` is removed |
| S1 (Linux) | the binary never starts the control |
| S2 (Linux) | the shutdown never parks |

The main Windows lanes (26 mutants in two lanes) ran on `a1412b91`'s tree. The follow-up lanes (G1 to G3, R9, O3 and J6) ran on the merged head `7240cc75`'s tree, with the group tests. Totals: 36 distinct single edits (F1 and F1L are one edit on two platforms), of which 34 are killed and two survive (E2 and J6, left to the S7 harness; J6 is killed in-repo since review G6, as J6L). Each lane first ran an unmutated baseline that passed, and no mutant hung past the harness's bound. On Linux, F3, S1 and S2 ran on the S2d tree before its last two edits: the test-only `Disarming` guard and the final form of the `Meter::admit` hunk. Their mutated lines and killing tests are unchanged at `a1412b91`. E2 and F1L ran on `01930594`.

## Validation (S2d, merged head `7240cc75` with HA `f99c4ad3`)

- `cargo fmt --all -- --check`: clean.
- `cargo +1.100.0 clippy --locked --workspace --all-targets --all-features -- -D warnings`: clean.
- `cargo +1.89.0 check --locked --workspace --all-targets --all-features` (MSRV, with CI's feature set): clean.
- `cargo test --locked --features server --lib --no-fail-fast`: Windows 3226 passed, 0 failed, 10 ignored; Linux 3284 passed, 0 failed, 10 ignored.
- `tests/server_cli.rs` 30 passed and `tests/server_writer_authority_cli.rs` 6 passed, on Windows and Linux. `tests/ha_control_startup.rs` 3 passed on Linux; it is Unix-only, and CI's Linux and macOS all-features runs include it.
- `python tests/api_reference.py`: OK, 952 public API items (unchanged; the binary's control hooks and `spawn_initial_archive_base` are `#[doc(hidden)]`).
- `python tests/graph_build_boundary.py` (in a detached worktree at `7240cc75`): OK, 10 tests. `ha-fault-barriers` stays test-only (D-S8-1).
- The same checks passed at `01930594`, with HA `2fe62062`: Windows full lib 3209 and Linux 3265, CLI 30 and 6, `graph_build_boundary` 10 in a detached worktree.

## S2d review follow-ups (independent review `4230861c`, gap audit `c4c34fb9`)

The coordinator ordered the work: decision 5, then F1 (a blocker), G6, F4 and F5, then the merges and one validated push. F3 needed only a confirmation from S2. Base: `795e5558` (pushed). Commits:
- `7c78666b`: decision 5, a failed monitor park fences the writer.
- `b0cd9fc5`: merge of docs `33c1633f` (decision 22 addendum). Its interface step 11 conflict takes the docs line.
- `c2462965`: F1, configure then bind.
- `e338fa7f`: merge of pool D7 `12e367e5`.
- `79c63428`: G6, F4 and F5.
- `ab495f1c`: merge of HA `d386fc1b` (batch 20).
- `c5240716`: the F3 bound test, the interface amendments and the runbook row.
- `a586f368`: merge of pool `b353d9d7`, which carries D7 plus F3 `22fdc858` and F3b: every control failure path disarms the run's owned barriers. Only the pool-owned `barrier/control*.rs` change.
- `a9f6b8aa`: merge of HA `b417e420` (batch 21: S3 (e), CI E2, docs). It changes no S2 file.
- `d8e185c8`: the gate tests' shared control-client module passes Linux clippy (`clippy::duplicate_mod`; see Validation).
- The next commit: this record.

Code: `src/server.rs`, `server/admin.rs`, `writer_authority.rs`, `writer_authority/disposable.rs` and `disposable/tests.rs`, `writer_authority/image.rs` and `image/tests.rs`, `cloud_backup.rs`, `cloud_backup/archive.rs`, `cloud_backup/inject.rs`, `src/bin/vlite-server.rs` and `tests/ha_control_startup.rs`.

- **Decision 5 ruling (the monitor park).** When the park point fails, `recheck_parked` calls `fence_on_control_failure`. It fences the writer through the detected-loss path: `State::Fenced`, so writes answer 503 `writer_authority_unavailable` and the exit code is 1. Then it logs `ha_control_failed` (task `monitor`, the writer prefix). Only then does the monitor end with the error. Test: `writer_authority::tests::the_monitor_park_point_precedes_each_recheck_and_its_failure_fences_the_writer`.
- **F1 (blocker): configured before the bind.** `server::configure_then_bind(service, options, bind)` validates the options and configures the service on the blocking pool. That configuration opens a disposable writer's runtime through `Runtime::open_attempt`, once. Only then does it run the injected bind step. A failed bind drops the router and closes the configured service, which stops its archive runtime, before the error returns.
  - The binary uses it for a disposable writer (`--writer-image-root`): claim, then configuration, then the bind (`bind_data`).
  - Every other writer and reader keeps its order.
  - So `writer_archive_state_not_fresh` now refuses with no listener bound, as S2d agent decision 1 and decision 22(c) require.
  - Tests in `disposable::tests::flow`: `a_refused_disposable_configuration_never_reaches_its_bind`, `a_disposable_start_binds_only_after_its_runtime_is_open` and `a_failed_bind_after_configuration_closes_the_service` (the service's ops are stopped and its database is closed). S7 B04 covers the real binary.
- **G6: announced before the allocation.** `prepare_image` now runs in this order:
  1. the capacity plan and admission;
  2. the nonce and the attempt's paths, derived with no filesystem effect (`image::layout`, `planned_download`);
  3. the restore's injection registration (the staging path only);
  4. the announcement and the continue gate;
  5. `Attempt::allocate`;
  6. the restore.

  `restore_image` no longer registers or announces. An intent or attempt directory that already exists at its create-new is `writer_image_attempt_exists` (409; new in `refusal_status`, its cross-check, the interface section 10 and the HA-ACA runbook). The start never opens or writes it and keeps its bytes. The registration closes as the start stops.

  Tests (Unix; each re-runs the test binary as a child holding the real control channel, since that channel is process-global):
  - `flow::gate::an_attempt_occupied_at_the_continue_gate_is_refused_and_kept`: at the gate the parent creates the attempt's directory. After `continue`, the start refuses with the typed code; the occupant's tree is unchanged, the intent is written, there are no store writes, and a later arm is `storage_full_late`.
  - With `ha-fault-barriers`, `a_download_write_injection_armed_at_the_continue_gate_is_consumed` (F01) and `a_replay_write_injection_armed_at_the_continue_gate_is_consumed` (F02): `inject-storage-full` is sent through the control client at the gate. The journal then holds exactly `storage_full_armed` followed by `storage_full_consumed` (`{phase, occurrence: 1}`, the attempt's site). The real download or replay write consumes the injection.
  - The two image tests that occupy an attempt (`attempt_registers_its_intent_before_creating_its_directory`, `every_allocation_is_a_new_attempt_and_never_reuses_one`) now expect the typed code.
- **F4: one-shot phases.** `inject::Registered` records each phase it armed. `arm_attempt` refuses a phase already armed, even after its injection fired (`storage_full_conflict`), until the restore's registration closes. Test: `cloud_backup::inject::tests::an_attempt_injection_is_armed_only_while_its_restore_is_open`, which now re-arms after consumption.
- **F5: a typed, local full volume.** Error text is never matched. The disposable restore watches its own thread with `image::LocalFull`; the download and the replay run on that thread. Each local write reports its failure while the io error is still typed (`note_local_write`, `note_engine_write`):
  - the download's outermost writer (`LocalWrites`, outside the injection seam's `DownloadWriter`), the file's creation, its buffer flush and its sync;
  - the replay's follower open, apply and close;
  - `restore_base`'s final sync.

  `image::full_volume(&watch, error)` is `writer_image_space_insufficient` only when a full volume was reported.
  - `only_a_typed_local_full_write_is_space_insufficient` covers each code and the engine's error variants. Negative cases: contextual, quoted and remote texts, `PermissionDenied`, and a report made with no watch open.
  - `a_store_error_that_only_mentions_a_full_volume_is_not_space_insufficient`: a store saying `local write failed: No space left on device` refuses `cloud_store_failed` and quarantines under that reason at stage `intent`.
- **F3: confirmation only.** The fix is the pool's (`22fdc858`, with F3b in `b353d9d7`). S2's path: a failed shutdown park sends the stop and returns the error, after which the drain, the service close and a nonzero exit follow. The bound is the control's deadline (30 s), then the drain and the close: the cloud runtime's shutdown waits at most 10 s. Test: `tests/ha_control_startup.rs` `a_failed_shutdown_park_still_stops_the_server_in_bounded_time` (Unix). It parks the shutdown, signals the server and never releases the park. The server reports `park_point_completed` with `"ok":false` and exits nonzero within 45 s of the signal.

Agent decisions (review follow-ups), for confirmation:

1. G6: no existence check before the intent. If only the directory existed, this start's own intent stays beside it, recording an attempt that never existed; it never claims. S2a's test pins intent-before-directory by occupying the directory, so a pre-check would hide that ordering.
2. G6's refusal code for S7a is `writer_image_attempt_exists` (409).
3. F4 records a phase when it is armed, which covers every spent phase. The path-level `inject::arm` and `disarm` that in-process tests use record nothing.
4. F5's watch is per thread, because the download and the replay run synchronously on the restore's thread. The flush and sync reports have no deterministic fault seam, so no mutant covers them.

Red:
- Decision 5 (Windows, the new test alone): `0 passed; 1 failed`. The fence stayed `Serving` after the failed park.
- F1 (Windows, with the binary's order and no close in the helper): `0 passed; 3 failed`.
- G6, F4 and F5 have their reds replayed as red-state mutants (ids `R-`) in the table below: each restores the pre-fix code against the new tests.

Green, at `a9f6b8aa`:
- Windows: the full lib below. The `ha-fault-barriers` filters (`server::writer_authority::`, `server::cloud_backup::inject` and `server::archive_barrier`) pass in the mutant lane's baseline: `105 passed; 0 failed`.
- Linux: the `ha-fault-barriers` filters `110 passed`, with the gate tests; the default filters `106 passed`; `barrier::control_tests` `21 passed` (three runs at `d8e185c8`; one load failure at `a9f6b8aa`, below); and `tests/ha_control_startup.rs` `4 passed`.
- Since S2d (`7240cc75`: Windows 95, Linux 97 each), the S2 filters grew by:
  - the review's own tests: decision 5's monitor test and three F1 tests on both platforms, plus the three Unix gate tests;
  - the pool's control tests from D7 and F3.

Mutants: Windows `ha-fault-barriers` lib filters, or Linux where noted. Killed unless stated.

| ID | Single edit | Killing tests |
|---|---|---|
| D5a | a failed monitor park ends the monitor without fencing or journaling | `the_monitor_park_point_precedes_each_recheck_and_its_failure_fences_the_writer` |
| D5b | the failed park journals but never fences | the same |
| D5c | the journal line comes before the fence | the same ("fenced before the journal line") |
| D5d | the failed park fences but never journals `ha_control_failed` | the same |
| R-F1 (red) | the listener binds before the router is configured | `a_disposable_start_binds_only_after_its_runtime_is_open`, `a_refused_disposable_configuration_never_reaches_its_bind` |
| F1b | a failed bind returns without closing the configured service | `a_failed_bind_after_configuration_closes_the_service` ("the scheduler still runs") |
| R-G6a (red) | an existing attempt directory refuses as `writer_authority_unavailable` | `attempt_registers_its_intent_before_creating_its_directory` |
| R-G6b (red) | an existing intent refuses as `writer_authority_unavailable` | `every_allocation_is_a_new_attempt_and_never_reuses_one` |
| R-G6c (red, Linux) | the attempt is allocated before its registration and announcement | all three `flow::gate` tests |
| J6L (Linux) | S2d's J6 on the G6 order: the restore registers only after its announcement | `flow::gate` F01 and F02, which arm at the continue gate |
| R-F4 (red) | a spent injection's phase can be armed again | `an_attempt_injection_is_armed_only_while_its_restore_is_open` |
| F4b | the armed phase is never recorded | the same |
| R-F5 (red, Linux) | `full_volume` matches full-volume text anywhere (pre-F5) | `only_a_typed_local_full_write_is_space_insufficient`, `a_store_error_that_only_mentions_a_full_volume_is_not_space_insufficient` |
| F5b (Linux) | the download's local writes report nothing | `flow::gate` F01, `storage_full_on_a_download_or_replay_write_quarantines_at_intent` |
| F5c (Linux) | the replay's apply writes report nothing | `flow::gate` F02, `storage_full_on_a_download_or_replay_write_quarantines_at_intent`, `an_attempt_injection_lives_exactly_as_long_as_its_restore` |
| F5d (Linux) | every failed local write counts as a full volume | `only_a_typed_local_full_write_is_space_insufficient` |
| F5e (Linux) | an engine error's io error is never reported | `only_a_typed_local_full_write_is_space_insufficient`, `flow::gate` F02, `storage_full_on_a_download_or_replay_write_quarantines_at_intent`, `an_attempt_injection_lives_exactly_as_long_as_its_restore` |
| F5f | the watch opens only after the restore | `storage_full_on_a_download_or_replay_write_quarantines_at_intent`, `an_attempt_injection_lives_exactly_as_long_as_its_restore` |
| F5g | the reporting writer sits inside the injection seam, not outside it | `storage_full_on_a_download_or_replay_write_quarantines_at_intent` |
| M5 (Linux, coordinator) | D7's `read_frame` no longer maps `WouldBlock` to the timeout code | `control_tests::incomplete_frame_read_timeout_has_timeout_error_code` (`ERR io "... (os error 11)"`) |
| F3m (Linux, binary) | a failed shutdown park returns without stopping the listeners | `ha_control_startup::a_failed_shutdown_park_still_stops_the_server_in_bounded_time` ("the server did not exit") |

Totals: 21 single edits, all killed. Six are red states (`R-`) that restore the pre-fix code against the new tests. J6L re-runs S2d's surviving J6 on the G6 order. M5 is the coordinator's D7 replay, and F3m pins S2's side of F3. Not mutation-checked: F5's flush and sync reports (agent decision 4).

- Trees: the Windows lane ran on `a9f6b8aa`'s tree, after its unmutated baseline passed (105 tests); F5f and F5g ran at `d8e185c8`. The Linux mutants ran on `a9f6b8aa`'s tree. The `flow::gate` lane's baseline passed 24 tests (`flow::gate` and `barrier::control_tests`). The lib lane (R-F5 to F5e) used the validation run's `ha-fault-barriers` filters (110 tests on the same tree), and F3m used its `ha_control_startup` run (4 tests). `d8e185c8` adds only a lint attribute to the gate tests' module declaration.
- An earlier, concurrent pass of these lanes ran out of memory on Windows ("rustc-LLVM ERROR: out of memory": C: was nearly full, so the page file could not grow). Its compile failures were discarded and the specs re-run one build at a time.
- Pool-owned flakes seen on the way, for the control's owner:
  - `parking_timeout_fails_closed_and_drop_disarms_owned_barriers` failed once on Linux under load. Its `Config` timeout of 20 ms also bounds the request-frame read, so `go` itself timed out (`ERR timeout "request frame deadline expired"`, control_tests.rs:715). It passed 21/21 in three reruns at `d8e185c8` and in the gate baseline.
  - `transfer_timeout_disarms_owned_barriers_without_drop` failed once on Windows, in D5c's run (its journal-order assertion at control_tests.rs:572). D5c only reorders S2's monitor fence, which that test never reaches. The test passed in the other Windows runs.

## Validation (S2d review follow-ups, merged head `a9f6b8aa` and the lint fix `d8e185c8`)

- `cargo fmt --all -- --check`: clean (Linux, `d8e185c8`).
- `cargo clippy --locked --workspace --all-targets --all-features -- -D warnings`:
  - At `a9f6b8aa`, Linux refused `clippy::duplicate_mod`: the gate tests and `barrier::control_tests` each load `tests/support/ha_control/mod.rs` as a private module.
  - `d8e185c8` allows the lint on the gate tests' declaration only.
  - Linux stable 1.99.1 and 1.100.1 are then clean. CI's lint job runs on Ubuntu. Windows never compiles the Unix-only gate module, so its clippy cannot see this lint.
- `cargo +1.89.0 check --locked --workspace --all-targets --all-features` (MSRV, Linux): clean at `a9f6b8aa`.
- `cargo test --locked --features server --lib --no-fail-fast` at `a9f6b8aa`: Windows 3273 passed, 0 failed, 10 ignored; Linux 3335 passed, 0 failed, 10 ignored.
- The S2 filters: Windows `ha-fault-barriers` 105; Linux `ha-fault-barriers` 110 and default 106.
- `barrier::control_tests` on Linux, the coordinator's command (`--features "server ha-fault-barriers" --lib -- writer_authority::barrier::control_tests`): 21 passed three times at `d8e185c8`. The single load failure at `a9f6b8aa` is recorded above. `flow::gate`: 3 passed.
- `tests/ha_control_startup.rs` (Linux): 4 passed, including the F3 bound test (30.2 s for the file).
- `tests/server_cli.rs` 30 passed and `tests/server_writer_authority_cli.rs` 6 passed: Windows at `d8e185c8`, Linux at `a9f6b8aa`.
- `python tests/api_reference.py`: OK, 952 public API items. Unchanged: `configure_then_bind` is a free function under `src/server`, which the inventory excludes.
- `python tests/graph_build_boundary.py` (in a detached worktree at `d8e185c8`): OK, 10 tests.

## Slice C split (coordinator, 2026-12-02)

Slice C (decision 24(d) and (e): the capacity file and the reservation ledger) is split so that the pool builds C1 while S2 delivers C2. The C1 boundary below is the one S2 proposed; the coordinator approved it and the five agent decisions at the end. C1 is pool plan `a91693f1`, on HA `b417e420`.

- **C1 (pool; new files only).** Module `crate::server::writer_authority::image::capacity`, in `image/capacity.rs` and `image/capacity/tests.rs`. The only edit to an existing file is the `pub(in crate::server) mod capacity;` line in `image.rs`. It adds no dependency, no flag and no startup wiring.
  - `CapacityFile::{load, parse}` parses the strict, bounded `--writer-image-capacity-file` (`vlite.writer-image-capacity/1`, the wiring plan's section 4.3 shape). Its refusals read `writer_image_capacity_invalid: <reason>`. Three more methods:
    - `measurement()` returns `MeasurementProfile { measurement_profile_id, capacity_profile_digest: SHA-256 of the file bytes }`.
    - `check_platform(&Root)` checks the OS, the architecture, the root's filesystem name and the SHA-256 of the running binary.
    - `restore_peak(&RestorePlan)` checks the plan against the envelope (equality admitted; `Capacity` outside it). It returns the constant measured peak P.
  - `Volume::open(&Root, &CapacityFile)` opens the ledger in `{root}/capacity-v1/`, which is never removed:
    - `volume.json` (create-new, never rewritten) holds a random 128-bit volume-lifetime ID with the root's device, inode and filesystem ID, all checked on every open;
    - `ledger.lock` is the cross-process lock (`std::fs::File::lock`, with a bounded wait);
    - `ledger.json` holds the revision and the reservations by owner (the attempt nonce) and work (`restore` or a spool name). It is replaced atomically under the lock, then read back.
    - Only a fresh root initializes. The ID is never derived from the path.
  - `Volume::work(owner, work)` implements `image_quarantine::CapacityReservation`. Its sample measures U (an lstat walk of the root, counting allocated blocks) and the available bytes and inodes (statvfs). `reserve_atomic` refuses any of these:
    - a changed revision (sample CAS);
    - a sample field that has since changed;
    - a fresh re-measurement that fails decision 24(d)'s arithmetic (equality admitted).
  - `Volume::release` refuses more than the reservation's outstanding liability, and `Volume::outstanding` reads it.
  - Every unmeasurable value is `Unknown`. Off Linux, default builds refuse, and `ha-fault-barriers` builds check a degraded identity and measure only by injection (`inject_measurement`, test and fault-barrier builds).
- **C2 (S2).** The `--writer-image-capacity-file` flag, `SERVER_FLAGS` and help, required for `disposable-v1` and refused for legacy. The approved startup order:
  1. the precheck: profile, policy budget, no memory bindings, `CapacityFile::load`;
  2. `validate_root`;
  3. `check_platform`;
  4. `Volume::open`;
  5. the authority read;
  6. the plan;
  7. `restore_peak`;
  8. the nonce and paths;
  9. the injection registration;
  10. announce and continue;
  11. `image_quarantine::reserve(&volume.work(nonce, "restore"), ..)`;
  12. `Attempt::allocate`;
  13. `download/`;
  14. `RestorePermit::new`;
  15. `Sets::restore_permitted`.

  C2 also covers `AttemptWork` over the ledger, the mandatory-port flip in the same batch as S3's B2, the refusal codes and runbook rows, and the inventory and process bridge. The B2 ↔ C port is S3's (`dd009-s3-admission.md`, "B2 ↔ C port", with S2's amendments A1 to A3 and C1 to C2 taken at `5c8870da`).
- **Approved agent decisions.**
  1. `ledger.json`'s atomic replacement is allowed as S2-owned volume capacity metadata (a decision 24(j) clarification), on four conditions:
     - it is the only replacement under `capacity-v1`;
     - `volume.json` and `ledger.lock` are never replaced or removed;
     - a leftover temporary file is never deleted and counts in U;
     - nothing under `capacity-v1` is ever deleted.
  2. `check_platform` enforces the binary digest and the filesystem name at startup. S7a's and the CI child's capacity-file generators write the SHA-256 of the exact binary they run.
  3. Only a fresh root initializes a ledger. A root that holds attempts but no ledger refuses, because its volume lifetime cannot be proven.
  4. `writer_image_capacity_invalid` (409) is the capacity file's refusal code.
  5. The C2 startup order above.
- **Queue.** The coordinator puts `authority seed-publish` (S5's facade, pool `9d105054`) after this push and before C2, as the S7 R02 and S8-03 critical path.

## Seed publication: `authority seed-publish` (S5 23(c) facade `9d105054`)

The coordinator queued this wiring before C2, as the S7 R02 and S8-03 critical path. Commits:
- `f8e74e68`: merge of pool `9d105054` (S5's facade, rulings R1 and R2, on HA `b417e420`).
- The next commit: the wiring, with the coordinator's ownership exception in `backup_policy.rs`.

Code: `src/server/writer_authority.rs`, `tenant_provisioning.rs`, `backup_policy.rs` (visibility only), `src/bin/vlite-server.rs`, `tests/server_cli.rs`, `tests/writer_authority_azurite.rs` and `docs/HA-ACA.md`.

- **The verb.** `vlite-server authority seed-publish --target-file <json> [--shared-key-file <path>] --installation-id <id> --scope-id <id> --archive-policy-file <json> --staging-dir <dir> --seed-id <32 lowercase hex> --dimensions <n>` sits beside `init|show` in `AUTHORITY_USAGE` and in the binary's usage line. It runs inside the existing `authority` subcommand, which prints JSON and exits, so nothing serves and no listener binds.
  - There is no `--lineage` and no writer-ID flag: both are the protocol's outputs. An encryption, profile or listener flag is "not an option of this command".
  - Everything below runs before the facade seeds or writes anything:
    1. the flags, each required;
    2. the seed ID (32 lowercase hex) and the dimensions (a decimal integer), refused as `invalid_arguments`;
    3. `tenant_provisioning::SeedPublication::new`, which builds the seed configuration: unencrypted, from the empty manifest, refusing unsupported dimensions (`seed_configuration_unsupported`);
    4. the connection: `WriterAuthority::connect` builds the authority store, the target and the sets from the one target file;
    5. the policy admission (confirmed by the coordinator): `read_writer_policy`, then `check_writer_target` against the connected target, then a required `disposable_writer` budget, else `invalid_arguments: archive_policy_invalid`;
    6. the capture: `backup_policy::Admitted { policy, revision: Some(now) }.capture()`, the writer runtime's own builder.
  - The facade then runs with `Guards::of(&store)`, the lifecycle guard beside the authority record, which a writer's claim also reads.
  - The command prints the facade's receipt. The facade also writes that receipt create-only in the staging directory.
- **The adapter.** `tenant_provisioning::SeedPublication` adapts the private seed types without widening `SeedConfig`. It always passes `Encryption::None` and the empty manifest.
- **The ownership exception (granted).** In `backup_policy.rs`: `pub(super)` on `struct Admitted`, its fields `policy` and `revision`, and `fn capture`. This is visibility only, so the seed set's policy capture comes from the same builder as a writer runtime's.
- **The injected connection.** `authority_command_with` now takes a connection that returns the whole `WriterAuthority` (store, target and sets). `init` and `show` use its store, as before.

Agent decisions, for confirmation:
1. The policy admission above (the coordinator confirmed it).
2. `NOT_FROM_PANEL_ROUTES` is unchanged. Its scan reads only `tenant_provisioning.rs`, `tenant_provisioning/admin.rs` and `control_state.rs`, and the facade raises the three seed-publish codes in `seed/bootstrap.rs`. Listing them fails the test's own check. With the facade's snippet applied in a detached worktree at `f8e74e68`, `node --test tests/admin_tools.test.cjs` failed `codes no longer raised: drop them from NOT_FROM_PANEL_ROUTES`, naming exactly the three codes. Their runbook rows, with `authority_identity_mismatch`'s, are in `docs/HA-ACA.md`.
3. The receipt is printed whole, including the claim's full `writer_id` (it is in the facade's receipt schema). `authority show` prints only `writer_present`. The same receipt is in the staging directory.
4. The CLI does not pre-validate installation and scope IDs. As for `init`, the authority record's validation refuses a malformed ID (`writer_authority_invalid`). The facade seeds before it reads the authority, so a malformed ID leaves a verified seed, which a corrected rerun reuses. (Amended for the installation ID by the S7a finding 1 ruling, below: it is now checked first, against the archive runtime's format. The scope ID is unchanged.)
5. No VLite configuration variable is read, `VLITE_ENCRYPTION_KEY` and `VLITE_CLOUD_BACKUP_SHARED_KEY_FILE` included: a shared key comes only from `--shared-key-file`. The authority commands take explicit files only, and the seed is unencrypted by construction. (Corrected in C2c; S5 flagged that this said "no environment variable is read".) `azure::connect` still reads `IDENTITY_ENDPOINT` and `IDENTITY_HEADER`, the platform's managed-identity endpoint. Only a `managed_identity` target uses them, and without them it uses the VM metadata service.

Red:
- The lib tests (Windows, `ha-fault-barriers`): `1 passed; 4 failed`. Each of the four new tests failed with `invalid_arguments: the verb must be init or show`; `authority_init_writes_the_requested_profile_and_show_names_it` passed on the new connection.
- `tests/server_cli.rs` (Windows, with the wiring stashed): `0 passed; 2 failed`, on the old usage and on `the verb must be init or show`.

Green (tests in `writer_authority::tests` unless noted):
- `authority_seed_publish_prints_the_receipt_of_one_disposable_claim`:
  - the printed receipt equals the receipt file;
  - the authority is `disposable-v1`, `serving` at E=1, its head the receipt's, with no base;
  - the seed set's capture is the admitted policy's (SHA-256 of its canonical JSON, retention fields and a revision);
  - a rerun prints the same receipt and changes no authority bytes or objects.
- `authority_seed_publish_refuses_its_arguments_before_any_effect`: each missing required flag; `--lineage`, `--writer-id`, `--writer-profile`, `--encryption-key-file`, `--secret-ref` and `--bind`; five bad seed IDs; seven non-decimal and three unsupported dimensions. The connection is never reached, the staging directory and both stores stay empty, and no value is echoed.
- `authority_seed_publish_admits_only_a_disposable_policy_of_its_own_target`: an invalid, a disabled, a budgetless, a foreign-target and a missing policy file each refuse, with the staging directory and both stores untouched.
- `authority_seed_publish_is_refused_while_the_lifecycle_guard_holds_writes`: `lifecycle_write_disabled` with no claim, head or data object; after the guard is released, the rerun publishes at E=1.
- `a_published_seed_is_the_base_a_disposable_writer_restores_after_the_transfer` (Linux, or `ha-fault-barriers`): seed publication, then `prepare_transfer` (the seed head becomes the E=2 base), then `prepare_image` restores exactly the seed: the receipt's set and sequence at base epoch 1, an empty database of 3 dimensions.
- `tests/server_cli.rs`: `authority_usage_lists_exactly_the_flags_each_verb_accepts` now checks three verbs from their `<verb> only` brackets. `authority_seed_publish_refuses_before_any_effect_and_exits_without_serving` covers the real binary: the protocol's outputs, a foreign policy and a missing target refuse before anything is seeded.
- `tests/writer_authority_azurite.rs` `seed_publish_prints_its_receipt_and_a_rerun_reconstructs_it` (ignored; CI's `ha-azurite` lane): the real binary against Azurite 3.38.0 prints the receipt; `authority show` reads `disposable-v1`, `serving`, E=1, the receipt's head and no base; a rerun prints the same receipt and `show` is unchanged.

Mutants: Windows `ha-fault-barriers` lib filters `writer_authority::tests::authority_seed_publish` and `writer_authority::tests::a_published_seed`. Each is a single edit, and all were killed.

| ID | Single edit | Killing tests |
|---|---|---|
| SP1 | a policy without a `disposable_writer` budget is admitted | `authority_seed_publish_admits_only_a_disposable_policy_of_its_own_target` |
| SP2 | a policy for another target is admitted (`check_writer_target`'s result is dropped) | the same |
| SP3 | any nonempty seed ID reaches the target | `authority_seed_publish_refuses_its_arguments_before_any_effect` ("refused arguments must not reach the target") |
| SP4 | non-decimal dimensions are not refused as arguments | the same |
| SP5 | dimensions too large for `usize` become a supported count | the same ("must not reach the target") |
| SP6 | `--lineage` is accepted (and ignored) by seed-publish | the same |
| SP7 | the adapter asks for an encrypted seed | the receipt, guard and transfer tests (`seed_configuration_unsupported: encrypted seed publication is not supported`) |
| SP8 | the capture names no admission revision | `authority_seed_publish_prints_the_receipt_of_one_disposable_claim` |
| SP9 | the lifecycle guard is read under another prefix than the authority's | `authority_seed_publish_is_refused_while_the_lifecycle_guard_holds_writes` |

The lane ran on a copy of the tree taken before the lint fix below (a test-only type alias). That tree's unmutated selection passed 6 of 6 in the green run.

## Validation (seed publication, merged head `f8e74e68` plus the wiring)

- `cargo fmt --all -- --check`: clean (Linux).
- `cargo clippy --locked --workspace --all-targets --all-features -- -D warnings` on Linux, stable 1.99.1 and 1.100.1: clean, after a test-local `type Edit = fn(&mut Value);` fixed `clippy::type_complexity` on the policy cases.
  - The first stable run printed that error while its summary line said 0: `$(rustc --version)` inside the summary's `echo` reset `$?` before it was read.
  - The runner now captures each exit code first. The same runner pattern recorded S2d's `d8e185c8` stable result, and that run's file ends in `Finished` with no diagnostics, so it stands.
- `cargo +1.89.0 check --locked --workspace --all-targets --all-features` (MSRV, Linux): clean.
- `cargo test --locked --features server --lib --no-fail-fast`: Windows 3294 passed, 0 failed, 10 ignored; Linux 3357 passed, 0 failed, 10 ignored. That is S2d's 3273 and 3335, plus the facade's 17 tests and these four (five on Linux, where the transfer test also runs).
- The seed selection (the six tests above, `authority_init_writes_the_requested_profile_and_show_names_it` included): 6 passed on Windows `ha-fault-barriers`, on Linux default and on Linux `ha-fault-barriers`.
- `tests/server_cli.rs` 31 passed and `tests/server_writer_authority_cli.rs` 6 passed (Windows).
- `tests/writer_authority_azurite.rs -- --ignored --test-threads=1` (Linux, a private Azurite 3.38.0 container): 5 passed, the new case included.
- `node --test tests/admin_tools.test.cjs`: passed (it scans the changed `tenant_provisioning.rs`).
- `python tests/api_reference.py`: OK, 952 public API items, unchanged. `vlite-server` subcommands and flags are outside its inventory.
- `python tests/graph_build_boundary.py`: OK, 10 tests.

## D7 control command (owner-applied snippet)

Coordinator, 2026-12-02: there is no live owner of `barrier/control*.rs`, so a pool worker applies this snippet as its brief; S2 does not implement it. The text below is S2d's snippet verbatim, with only its heading levels changed to fit this record. The coordinator folds in S2d's finding on the Linux `os error 11` flake in `control_tests`.

Decision 22(b), built on the S2 seam `crate::server::cloud_backup::inject` (S2d commit, see the report). The seam already:
- registers the attempt's restore (nonce, staging directory) **before** `announce_attempt`, so the command can be sent at the continue gate (F01), and closes it when the restore ends (an unspent injection is removed; later ones are late);
- `inject::arm_attempt(attempt, phase, occurrence, consumed)` refuses `storage_full_mismatch` (no registered restore of that nonce), `storage_full_late` (restore ended), `storage_full_conflict` (phase already armed) and `storage_full_invalid` (occurrence 0); it affects only writes under that attempt's own staging directory and fails exactly one with a real `io::ErrorKind::StorageFull` through the normal mapping (507 + quarantine at `intent`);
- calls `consumed` once, outside its own locks, on the restore thread.

Everything below is `#[cfg(feature = "ha-fault-barriers")]`, so an ordinary build (including the crate's own default test build) does not know the op, and `graph_build_boundary`'s release exclusion (D-S8-1) is unchanged.

### control.rs

```rust
// Command enum: a new variant.
    /// DD-009 decision 22(b): one real `StorageFull` on this attempt's own
    /// restore payload writes, in fault-barrier builds only.
    #[cfg(feature = "ha-fault-barriers")]
    InjectStorageFull {
        site: WireSite,
        phase: StorageFullPhase,
        occurrence: u64,
    },

#[cfg(feature = "ha-fault-barriers")]
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
enum StorageFullPhase {
    DownloadWrite,
    ReplayWrite,
}

// State: one injection per run.
    #[cfg(feature = "ha-fault-barriers")]
    injected: bool,

// Shared::execute: a new arm.
            #[cfg(feature = "ha-fault-barriers")]
            Command::InjectStorageFull {
                site,
                phase,
                occurrence,
            } => {
                use crate::server::cloud_backup::inject;
                let site = self.site(site)?;
                if site.request.is_some() {
                    return Err(Error::new(
                        "site_invalid",
                        "an injection names the attempt site, without a request",
                    ));
                }
                let (name, phase) = match phase {
                    StorageFullPhase::DownloadWrite => ("download-write", inject::Phase::DownloadWrite),
                    StorageFullPhase::ReplayWrite => ("replay-write", inject::Phase::ReplayWrite),
                };
                let detail = json!({"phase": name, "occurrence": occurrence});
                {
                    let mut state = self.state.lock().expect("control state poisoned");
                    if state.injected {
                        return Err(Error::new("conflict", "inject-storage-full is one-shot"));
                    }
                    let journal = Arc::downgrade(self);
                    let consumed = detail.clone();
                    inject::arm_attempt(
                        &site.attempt,
                        phase,
                        *occurrence,
                        Box::new(move || {
                            if let Some(shared) = journal.upgrade() {
                                shared.journal("storage_full_consumed", Some(id), Value::Null, consumed);
                            }
                        }),
                    )
                    .map_err(|error| {
                        let code = match error.split_once(": ").map(|(code, _)| code) {
                            Some("storage_full_mismatch") => "storage_full_mismatch",
                            Some("storage_full_late") => "storage_full_late",
                            Some("storage_full_conflict") => "storage_full_conflict",
                            Some("storage_full_invalid") => "storage_full_invalid",
                            _ => "storage_full_refused",
                        };
                        Error::new(code, error)
                    })?;
                    state.injected = true;
                }
                // `journal` takes the state lock: journal after releasing it.
                self.journal("storage_full_armed", Some(id), Value::Null, detail);
            }
```

Notes:
- Authentication is the existing request path (token, run), and `self.site` already refuses a site this server did not announce (`attempt_mismatch`) or before `go`.
- Lock order: control state, then the seam's locks. The seam never calls back while holding its locks, and the restore thread never holds the control state, so the consumption journal cannot deadlock.
- The command cannot touch authority, paths, nonce, receipts or fence state: the seam only fails one payload write under that attempt's staging directory.
- A refused arm leaves `injected` false (the one shot is spent only by an accepted injection); say so if you prefer the opposite.

### control_tests.rs

```rust
/// D-S8-1 / decision 22(b): an ordinary build does not know the op.
#[cfg(not(feature = "ha-fault-barriers"))]
#[test]
fn ordinary_builds_do_not_know_inject_storage_full() {
    let (control, site) = fixture();
    activate(&control, &site);
    let error = request(
        &control,
        json!({"op":"inject-storage-full","site":wire(&site),
            "phase":"replay-write","occurrence":1}),
    )
    .unwrap_err();
    assert!(error.contains("unknown variant"), "{error}");
}

/// Decision 22(b): attempt-scoped, one-shot, refusing mismatched, late,
/// invalid and duplicate injections; the armed write fails once with a real
/// StorageFull and the consumption is reported.
#[cfg(feature = "ha-fault-barriers")]
#[test]
fn inject_storage_full_is_one_shot_and_attempt_scoped() {
    use crate::server::cloud_backup::inject::{self, Phase};
    let (control, site) = fixture();
    activate(&control, &site);
    let op = |phase: &str, occurrence: u64| {
        json!({"op":"inject-storage-full","site":wire(&site),"phase":phase,"occurrence":occurrence})
    };
    // Not registered yet: mismatch.
    assert!(request(&control, op("replay-write", 1)).unwrap_err().contains("storage_full_mismatch"));
    let dir = tempfile::tempdir().unwrap();
    let staged = dir.path().join("download");
    inject::register(&site.attempt, &staged).unwrap();
    assert!(request(&control, op("replay-write", 0)).unwrap_err().contains("storage_full_invalid"));
    request(&control, op("replay-write", 1)).unwrap();
    assert!(request(&control, op("download-write", 1)).unwrap_err().contains("conflict"), "one-shot");
    let full = inject::write(&staged.join("database.vlite"), Phase::ReplayWrite).unwrap_err();
    assert_eq!(full.kind(), std::io::ErrorKind::StorageFull);
    inject::write(&staged.join("database.vlite"), Phase::ReplayWrite).unwrap();
    assert_eq!(inject::close(&site.attempt), 0);
    // A request-scoped site and an unannounced attempt are refused as well
    // (site_invalid, attempt_mismatch). A late arm after close needs a fresh
    // control (the op is one-shot); the seam's own test pins storage_full_late.
}
```

The fixture's attempt nonce must be unique among the crate's tests: the seam's registry is process-global and an attempt registers once.

## S7 bootstrap: `authority prepare-transfer` (coordinator ruling, 2026-12-02)

All 20 S7 rows (S7a and S3) waited on the E=1 → E=2 bootstrap after `authority seed-publish`:
- a disposable start on a seeded record refuses `writer_authority_claimed` before it announces, so no process could host the S2d control's `prepare-transfer`;
- `mod authority` is private;
- `failover execute --old-replicas 0` would be fabricated evidence.

The ruling: a bootstrap adapter that exists only in fault-barrier builds, the S7 doc section 1's "dedicated trusted bootstrap adapter exposing only that same CAS". It is pushed alone, before C2, on `32ba1249` (HA `700a5a96` merged into `6988d6b7`).

Code:
- `src/server/writer_authority/bootstrap.rs` (new; compiled only with `test` or `ha-fault-barriers`).
  - `prepare_transfer_once(store, expected, admits, step)` runs, in order:
    1. one read;
    2. `Mismatch` unless the epoch, revision and ETag all equal the expectation and the caller's `admits` accepts the observation;
    3. one `AuthorityStore::prepare_transfer` (since `143e3c3f`, `prepare_transfer_proven`: decision 3, as ruled below);
    4. one readback, which must equal the CAS's result.
  - Nothing is retried. `step` reports the observation, the CAS and the readback as each happens.
  - `command` is the CLI verb.
- `src/server/writer_authority/barrier/control.rs` (pool-owned; the coordinator's "factor one shared function that both call").
  - `transfer()` now calls `prepare_transfer_once`. Its site checks (the expected epoch is the site's epoch; the record's tenant is the site's tenant) are its `admits`. Its `transfer_observed`, `transfer_cas` and `transfer_readback` journal events are its `step`.
  - Its codes are unchanged: `authority_read`, `authority_mismatch`, `authority_cas`, `authority_readback`, `readback_changed`.
  - Its duplicate `observation()` is gone. `control_tests.rs` is untouched and passes.
- `src/server/writer_authority.rs`:
  - The verb, its flags and their usage text exist only with `test` or `ha-fault-barriers`: `AUTHORITY_USAGE` is `concat!`ed from a cfg'd macro, and the verb list in the refusal is cfg'd.
  - `init` and `show` print `etag` in every build (the coordinator's item 1): the ETag that read observed, which is not part of the record.
- `src/bin/vlite-server.rs`, barrier builds only (`cfg!`) and keyed to this verb: one compact JSON line, and exit 4 (`TRANSFER_UNRESOLVED_EXIT`) for an unknown outcome.
- `Cargo.toml`: `[[test]] authority_bootstrap_azurite` with `required-features = ["server", "ha-fault-barriers"]`, as for the S7 harness.
- CI: the `ha-azurite` job builds and runs the new target with `server,ha-fault-barriers`. `tests/ci_workflows.py` pins that.
- S8 (S8-owned; a minimal edit): `s8-disposable-writer-evidence.ps1` accepts and requires `etag` in `authority show`, checked like the witness ETag (1-256 characters, no control character), and returns it. Its test sample carries one, with three refusal cases.
- `docs/HA-ACA.md`: `init` and `show` print the ETag. No runbook row for the verb: it is a test tool.

The verb:

```text
vlite-server authority prepare-transfer --target-file <json> [--shared-key-file <path>] --expected-epoch <n> --expected-revision <32 lowercase hex> --expected-etag <etag>
```

- Explicit files only; no VLite configuration variable is read, `VLITE_ENCRYPTION_KEY` and `VLITE_CLOUD_BACKUP_SHARED_KEY_FILE` included. Like every authority command, it connects through `azure::connect`, which reads the managed-identity endpoint variables (`IDENTITY_ENDPOINT`, `IDENTITY_HEADER`); see seed-publish's decision 5.
- Every argument is checked before the target is read:
  - each of the four flags is required;
  - the epoch is a positive decimal integer: digits only, within `u64`, above 0;
  - the revision is 32 lowercase hex;
  - the ETag is 1-256 characters without a control character;
  - another verb's flag is "not an option of this command".
- S7 takes all three expectations from ONE `authority show`. A second read (a Blob HEAD) would be another observation.
- Success: exit 0 and one JSON line, `{"cas":{"record":…,"etag":…},"readback":{"record":…,"etag":…}}`, whose two halves are equal. After it, the record is at E+1, `recovering`, its head frozen as the base, with no writer and a fresh revision.
- Refusals, as `{"error":"<code>: …"}` on stderr:
  - `authority_read` (exit 1): the record could not be read. Nothing was sent.
  - `authority_mismatch` (exit 1): the record is not the expected one. Nothing was sent; the message carries the observation.
  - `authority_cas` (exit 1): the CAS was refused definitely (`Lost`, `Invalid` or `Unavailable`). The message carries the readback. Since `143e3c3f`, `Lost` means the store refused the write; an unknown outcome is never `Lost`.
  - `readback_changed` (exit 1): the CAS applied and a different record was read back.
  - `transfer_unresolved` (exit 4): the outcome is unknown. Either the CAS's answer was lost and its own record was not read back (`Unresolved`: its readback failed, or, since `143e3c3f`, it read back another record), or the CAS applied and the readback that would confirm it failed. Never retried.

Agent decisions, for confirmation. The coordinator confirmed 1, 2, 4, 5 and 6 and ruled 3 and 7 (see "S7 bootstrap: decisions 3 and 7, as ruled" below):
1. Exit 4 means `transfer_unresolved`. Exit 3 is cloud-restore's `CLEANUP_FAILED_EXIT`; 4 was unused.
2. The unknown outcomes are only a CAS `Unresolved` and a confirmed CAS whose readback failed. The ruling names both ("answer or readback lost"). The control still reports the second as `authority_readback`, unchanged.
3. A known gap, unchanged. `AuthorityStore::prepare_transfer` maps an `Unknown` put whose readback differs to `Lost`, although the request may still land. Review `69104bc4` F4 fixed this only for `transfer_exact`. The control and the CLI share the CAS, so both inherit it. Only a rival writing in between makes it observable, and R02 runs without one. Ruled: fixed in the shared CAS (`143e3c3f`).
4. `etag` is printed by `init` and `show` in every build, so legacy output gains one key; the record's bytes are unchanged. The S8 parser now requires it.
5. The binary's top-level usage line still lists `init|show|seed-publish` in every build. The verb is a test tool, not an operator verb, and only the `authority` usage of a barrier build names it. `python tests/api_reference.py` does not inventory `vlite-server` verbs, so there is no `api.html` row.
6. A new Azurite target, rather than a case in `ha_disposable_writer_azurite` (S7-owned, with its own registered-test list) or in `writer_authority_azurite` (built without barriers).
7. The control's own site checks had no control test before this change, and still have none: mutant M8 survives. `control_tests.rs` is pool-owned, so the test is offered below for its owner. It was run only in a scratch copy. Ruled: added under a test-only exception to the pool's ownership (`143e3c3f`).

Red (Windows, `server ha-fault-barriers`, the new tests written before the wiring):
- First red: `5 passed; 7 failed`.
  - `authority_init_writes_the_requested_profile_and_show_names_it` failed on the key list: no `etag`.
  - Four tests failed at `show`'s missing `etag`.
  - `authority_prepare_transfer_refuses_its_arguments_before_the_store` failed with `the verb must be init, show or seed-publish`.
- Second red, with `show`'s ETag wired and the verb not yet: `6 passed; 6 failed`. Each of the six prepare-transfer tests failed on `the verb must be init, show or seed-publish`.
- S8: `s8-disposable-writer-evidence.test.ps1` with the new sample failed on `unknown authority field: etag`.

Green (tests in `writer_authority::tests` unless noted):
- `authority_prepare_transfer_is_one_cas_from_one_show`:
  - one CAS (one authority write) from one `show`'s epoch, revision and ETag;
  - E=2, `recovering`, the base the seed head, no head, writer or claim time;
  - CAS equals readback, and equals the next read, whose `show` prints the same ETag;
  - the same expectation again is `authority_mismatch` with no write.
- `authority_prepare_transfer_refuses_a_stale_expectation_before_any_write`: a stale epoch, revision or ETag alone each refuse with no write. Only this comparison refuses a stale ETag; the CAS uses the ETag it read.
- `authority_prepare_transfer_reports_an_unknown_outcome_without_retrying`: `transfer_unresolved` with exactly one write, which applied, in two cases:
  - the CAS's answer lost and every later read refused;
  - the CAS confirmed and its readback refused.
- `authority_prepare_transfer_reports_a_lost_cas_and_a_changed_readback_once`:
  - a rival's transfer just before the CAS gives `authority_cas: Lost` (E=2, the rival's);
  - a rival's transfer between the CAS and the readback gives `readback_changed` (E=3);
  - one write each.
- `authority_prepare_transfer_refuses_its_arguments_before_the_store`: each missing flag, eight bad epochs, five bad revisions, four bad ETags, another verb's flag, a repeated flag and a missing value. A 256-character ETag reaches the store.
- `the_shared_transfer_cas_refuses_what_its_caller_does_not_admit_and_reports_each_step`:
  - an unadmitted observation is `Mismatch` with no write, and only the observation step is reported;
  - an admitted one reports the observation, the CAS and the readback, in that order.
- `a_seed_published_and_transferred_by_the_commands_is_restored_and_claimed` (Linux or `ha-fault-barriers`): `seed-publish`, `show`, `prepare-transfer`, then a disposable start restores the seed and claims E=2. `show` then reads `recovering` with a writer present; `recovering` lasts until the first head.
- `authority_init_writes_the_requested_profile_and_show_names_it`: `init` and `show` print the record's ETag, which is not in its bytes.
- `barrier::control_tests::prepare_transfer_*` (the control's transfer tests): pass unchanged on the shared function.
- `tests/server_cli.rs`, with `ha-fault-barriers`. A fake Blob endpoint serves one E=1 record and logs every request:
  - `authority_prepare_transfer_prints_one_line_of_one_cas_and_a_rerun_is_stale`: exit 0 and one line, with requests GET, PUT, GET. The rerun exits 1 with `authority_mismatch` after one more GET.
  - `authority_prepare_transfer_exits_4_on_an_unknown_outcome_and_never_retries`: the PUT and everything after it is left unanswered. The command exits 4 with `transfer_unresolved` and exactly one PUT, followed only by readback GETs. A stale ETag first exits 1 after one GET.
  - `authority_prepare_transfer_refuses_its_arguments_before_reading_the_target`: exit 1 for each refusal, then `invalid_target` for a valid argument set with no target file.
  - `authority_usage_lists_exactly_the_flags_each_verb_accepts` is build-aware: it also checks the verb's three `prepare-transfer only` flags.
- `tests/server_cli.rs`, release surface (`server` only): `a_release_build_refuses_authority_prepare_transfer_as_an_unknown_verb`. The refusal is "the verb must be init, show or seed-publish", exit 1. Neither the usage nor `--help` names the verb or an `--expected-` flag.
- `tests/authority_bootstrap_azurite.rs` `prepare_transfer_from_one_show_bootstraps_a_disposable_writer_at_e2` (ignored; the `ha-azurite` lane): the real binary against Azurite 3.38.0 runs:
  1. `seed-publish`;
  2. `show`: E=1, `serving`, the seed head;
  3. `prepare-transfer` from that `show`: exit 0, one line; the CAS equals the readback; E=2, `recovering`, the seed head as the base;
  4. `show` again: the readback's revision and ETag, no writer;
  5. a rerun with the old expectation: exit 1, `authority_mismatch`, `show` unchanged;
  6. a `--writer-profile disposable-v1` start at E=2: it listens and claims. `show` reads E=2 with a writer present and the seed as the base.
  - Its one attempt under `e-00000000000000000002` has `image.json` at `claimed`, a receipt with `claim_epoch` 2 and no quarantine.
  - The receipt's attempt observation is exactly the transfer's readback revision and ETag, and its base is the seed head.
- `s8-disposable-writer-evidence.test.ps1`: 173 checks passed.
- `python tests/ci_workflows.py`: 72 tests OK.

Offered to the owner of `control_tests.rs` (verified in a scratch copy only; see the validation below). Added verbatim, apart from rustfmt's line breaks, in `143e3c3f` under the coordinator's test-only exception:

```rust
/// The control's own site checks (its `admits`): an expectation for another
/// epoch than the site's, or a record of another tenant, is
/// `authority_mismatch` before any write, even when the record is exactly the
/// expected one.
#[test]
fn prepare_transfer_refuses_a_site_mismatch_before_any_write() {
    for case in ["epoch", "tenant"] {
        let (control, site) = fixture();
        activate(&control, &site);
        let memory = Arc::new(Memory::default());
        let store = Arc::new(AuthorityStore::new(memory.clone(), "hook-site/".into()));
        let scope = if case == "tenant" { "another-scope" } else { "scope" };
        let mut observed = store
            .create("installation", scope, "0123456789abcdef")
            .unwrap();
        if case == "epoch" {
            // The record is at E=2, as expected; the site is at E=1.
            observed = store
                .prepare_transfer(&observed, 1, &observed.record.revision)
                .unwrap();
        }
        control.attach_authority(&site, store.clone()).unwrap();
        let before = memory.raw("hook-site/authority.json");
        let error = request(
            &control,
            json!({"op":"prepare-transfer","site":wire(&site),
            "expected_epoch":observed.record.epoch,"expected_revision":observed.record.revision,
            "expected_etag":observed.etag}),
        )
        .unwrap_err();
        assert!(error.contains("authority_mismatch"), "{case}: {error}");
        assert_eq!(memory.raw("hook-site/authority.json"), before, "{case}");
    }
}
```

Mutants: single edits in a source copy outside the checkout (`Q:\Temp`), on Windows.
- Lanes:
  - the lib lane, `server ha-fault-barriers`, over the prepare-transfer, shared-CAS, init/show and control `prepare_transfer` tests;
  - `tests/server_cli.rs` with `ha-fault-barriers` (`prepare_transfer::`);
  - `tests/server_cli.rs` with `server` alone (`authority`).
- Each lane starts with an unmutated baseline (M0), which must pass.
- All three lanes are complete. The first run of the `ha-fault-barriers` CLI lane never compiled (`LNK1285`, a corrupt PDB on Windows), so it was rerun from a fresh build directory. The rerun's baseline passes, and the table holds its results.

| ID | Single edit | Result |
|---|---|---|
| M0 | none (each lane's baseline) | passes in all three lanes |
| M1a | the ETag comparison dropped | killed by `authority_prepare_transfer_refuses_a_stale_expectation_before_any_write` (the ETag-only case writes) |
| M1b | the epoch comparison dropped | killed by the same test (`authority_cas: Invalid` instead of `authority_mismatch`) |
| M1c | the revision comparison dropped | killed by the same test |
| M1d | the whole comparison dropped (a mismatch still reaches the CAS) | killed by `authority_prepare_transfer_is_one_cas_from_one_show` and `the_shared_transfer_cas_…` |
| M1e | the caller's `admits` ignored | killed by `the_shared_transfer_cas_refuses_what_its_caller_does_not_admit_and_reports_each_step` |
| M2a | a failed or unknown CAS retried once | killed by `authority_prepare_transfer_reports_an_unknown_outcome_without_retrying` and `…_a_lost_cas_and_a_changed_readback_once`; through the binary, by `prepare_transfer::authority_prepare_transfer_exits_4_on_an_unknown_outcome_and_never_retries` (a second PUT) |
| M2b | a failed readback retried once | killed by `authority_prepare_transfer_reports_an_unknown_outcome_without_retrying` (the second read succeeds and the command answers) |
| M3 | the readback equality skipped | killed by `authority_prepare_transfer_reports_a_lost_cas_and_a_changed_readback_once` and `control_tests::prepare_transfer_reports_cas_loss_and_changed_readback_without_retry` |
| M4a | a release build accepts the verb | killed by `a_release_build_refuses_authority_prepare_transfer_as_an_unknown_verb` |
| M4c | a release build's usage names the verb | killed by the same test and `authority_usage_lists_exactly_the_flags_each_verb_accepts` |
| M4d | a release build's refusal names the verb | killed by `a_release_build_refuses_authority_prepare_transfer_as_an_unknown_verb` |
| M5 | an unknown outcome exits 1 like a refusal | killed by `prepare_transfer::authority_prepare_transfer_exits_4_on_an_unknown_outcome_and_never_retries` |
| M6 | the result pretty-printed over many lines | killed by `prepare_transfer::authority_prepare_transfer_prints_one_line_of_one_cas_and_a_rerun_is_stale` |
| M7 | `show` and `init` no longer print the observed ETag | killed by six tests, among them `authority_init_writes_the_requested_profile_and_show_names_it` and `a_seed_published_and_transferred_by_the_commands_is_restored_and_claimed` |
| M8 | the control's site checks dropped (its `admits` always true) | survived the branch's tests at first (no control test). Killed in a scratch copy by the offered control test (Linux: `3 passed; 1 failed`, `prepare_transfer_refuses_a_site_mismatch_before_any_write`); the same copy passes 4 of 4 without the mutant. Since `143e3c3f`, killed on the branch by that test (see "decisions 3 and 7, as ruled"). |
| M9a | an unknown CAS outcome reported as an ordinary CAS refusal | killed by `authority_prepare_transfer_reports_an_unknown_outcome_without_retrying` |
| M9b | a lost readback after an applied CAS reported as a refusal, not unresolved | killed by the same test |
| M10a | epoch 0 accepted | killed by `authority_prepare_transfer_refuses_its_arguments_before_the_store` |
| M10b | a signed or non-decimal epoch that parses accepted | killed by the same test |
| M10c | any nonempty revision accepted | killed by the same test |
| M10d | an ETag with a control character accepted | killed by the same test |
| M10e | an ETag longer than 256 characters accepted | killed by the same test |

Totals: 22 single edits in 23 runs (M2a ran in the lib lane and through the binary). Every edit but M8 is killed. M8 survives until its owner applies the offered control test. Since `143e3c3f` it is killed too.

## Validation (S7 bootstrap, `32ba1249` plus the adapter)

- `cargo fmt --all -- --check`: clean (Windows and Linux).
- `cargo clippy --locked --workspace --all-targets --all-features -- -D warnings` on Linux, stable 1.99.1 and 1.100.1. The first run failed on `clippy::result_large_err` at `prepare_transfer_once`. Its refusals keep whole observations, so it takes the `allow` that `AuthorityStore` uses for `HeadMoved`.
- `cargo +1.89.0 check --locked --workspace --all-targets --all-features` (MSRV, Linux): clean.
- `cargo test --locked --features server --lib --no-fail-fast` (Linux): 3417 passed, 0 failed, 10 ignored.
- `server::writer_authority` (the module, control tests included), with all its tests:
  - Linux with `ha-fault-barriers`: 119 passed;
  - Linux with `server` alone: 115 passed;
  - Windows with `ha-fault-barriers`: 114 passed, before the shared-CAS test was added. That test passed in the mutant lane's baseline.
- `tests/server_cli.rs -- authority`: 5 passed with `ha-fault-barriers` and 3 with `server` alone, on Windows and on Linux.
- Azurite 3.38.0 (Linux, a private container):
  - `tests/authority_bootstrap_azurite.rs -- --ignored --test-threads=1`: 1 passed;
  - `tests/writer_authority_azurite.rs -- --ignored --test-threads=1`: 5 passed, now with the ETag in `show`.
- `python tests/ci_workflows.py`: 72 tests OK.
- `pwsh s8-disposable-writer-evidence.test.ps1`: 173 checks passed.
- `python tests/api_reference.py`: OK, 952 public API items, unchanged.
- `python tests/graph_build_boundary.py`: OK, 10 tests.
- HA moved to `43222806` during this work (batch 27: C1′ and C1″, B2 `ab4af157`, the D7 control-test deflake, E3′, S8 F1 and the S5, E1, S7a and CI child merges). It is merged at the start of C2, not into this push.

## S7 bootstrap: decisions 3 and 7, as ruled (`143e3c3f`)

The coordinator's answer to agent decisions 1–7 was sent with the adapter's acceptance into batch 29, but reached S2 only on 2026-12-04, as a replay. It confirmed 1, 2, 4, 5 and 6, and ruled:
- **3.** Fix the known gap in the shared `prepare_transfer_once`, so the CLI and the S2d control both get it, with a red-first test and a mutant.
  - The ruling's rule: "an Unknown put whose readback differs is Lost only if the readback proves your write never applied, i.e. the readback still equals the expected-before revision/ETag. Otherwise it is transfer_unresolved (exit 4)."
  - Its reason: "Misclassifying an applied-then-overwritten write as Lost is an evidence error."
- **7.** M8: add the offered site-mismatch test to the control's test file, a test-only exception to the file's pool ownership.

**Agent decision, confirmed by the coordinator on `7a84ffba`.** The ruling's "i.e." inverts review 69104bc4 F4 (`f1ded332`, which fixed `transfer_exact`): a readback unchanged from the expected-before version is `Unresolved`, because the request may yet land.
- So neither readback proves that the write never applied:
  - unchanged, the request may yet land (F4);
  - changed, the write may have applied first and been overwritten (the ruling).
- The shared CAS therefore settles an unknown outcome only on its own record read back. Anything else is `Unresolved`, and only a definite refusal (a conflict) is `Lost`.
- A record at the expected epoch under another ETag would prove `Lost` only if every writer kept epochs monotonic. The CAS does not rely on that.

Code:
- `src/server/authority.rs`:
  - `prepare_transfer`'s body becomes the private `transfer(.., unknown)`. It answers an unknown outcome not read back as its own record with `unknown`.
  - `prepare_transfer` passes `Lost`, so every other caller is unchanged. `fencing_fault_tests` and `authority::tests` pin it (PU4).
  - The new `prepare_transfer_proven` passes `Unresolved`. Like its only caller, it exists only in test and `ha-fault-barriers` builds.
- `src/server/writer_authority/bootstrap.rs`: `prepare_transfer_once` calls `prepare_transfer_proven`.
  - The CLI reports the new `Refused::Cas(Unresolved, readback)` as `transfer_unresolved` (exit 4).
  - The control journals `transfer_cas` as `{"ok":false,"error":"Unresolved"}` and answers with its own code, `authority_cas`, unchanged.
- Tests:
  - `writer_authority::tests::authority_prepare_transfer_settles_an_unknown_cas_only_on_its_own_record`, three cases with one write each:
    - sent and not applied: the record is unchanged;
    - applied, then a rival's transfer before the readback: E=3;
    - not applied, while a rival's barrier rewrote the expected record: E=1 under a new ETag.
  - `barrier::control_tests::prepare_transfer_refuses_a_site_mismatch_before_any_write`, the test offered above.

Red (Windows, `server`): all three cases read `authority_cas: Lost`, each after one write, with the expected end state:
`left: [("unchanged", "authority_cas: Lost", 1, 1, true), ("overwritten", "authority_cas: Lost", 1, 3, false), ("rewritten", "authority_cas: Lost", 1, 1, false)]`.
The site-mismatch test passes on the unmutated control. It is M8's killer, so its red is M8 below.

Green and validation:
- `cargo fmt --all -- --check`: clean.
- Windows, `server`: 47 passed over the five selectors (the prepare-transfer and shared-CAS tests, the control's `prepare_transfer` tests, `authority::tests` and `fencing_fault_tests`).
- Linux, on `f4cb0b81`, the fix merged with HA `ed42d3b7`:
  - the same selectors: 47 passed under `server`, and 47 under `server,ha-fault-barriers`;
  - `tests/server_cli.rs -- authority`: 5 passed with `ha-fault-barriers` and 3 with `server` alone, as before;
  - `cargo +1.100.1 clippy --locked --workspace --all-targets --all-features -- -D warnings`: exit 0;
  - `cargo test --locked --features server --lib --no-fail-fast`: 4371 passed, 0 failed, 17 ignored;
  - `cargo +1.89.0 check --locked --workspace --all-targets --all-features` (MSRV): exit 0.
- `python tests/api_reference.py`: OK, 952 public API items, unchanged. `python tests/graph_build_boundary.py`: OK, 10 tests.
- Not rerun: the Azurite targets (`authority_bootstrap_azurite`, `writer_authority_azurite`). The change alters only an unknown CAS outcome, which their real-store runs never produce.

Mutants: single edits in a copy outside the checkout (`Q:\Temp`), on Windows, `server`.
- The selectors are the prepare-transfer and shared-CAS tests, the control's `prepare_transfer` tests, `authority::tests` and `fencing_fault_tests`.
- Pristine: 47 passed. Eight edits, all killed.

| ID | Single edit | Killed by |
|---|---|---|
| PU1 | the shared CAS calls the legacy `prepare_transfer` | `authority_prepare_transfer_settles_an_unknown_cas_only_on_its_own_record` |
| PU2 | `prepare_transfer_proven` passes `Lost` | the same test |
| PU3 | a definite conflict is answered like an unknown outcome | `authority_prepare_transfer_reports_a_lost_cas_and_a_changed_readback_once` (`authority_cas: Lost` expected) |
| PU4 | the legacy `prepare_transfer` passes `Unresolved`, which changes every other caller | `authority::tests::authority_create_and_transfer_unknown_outcomes`, `fencing_fault_unknown_transfer_requires_exact_readback`, `fencing_fault_unknown_updates_reject_semantically_equal_nonexact_readback` |
| PU5 | an unknown outcome read back as its own record is `Unresolved` | `authority_create_and_transfer_unknown_outcomes`, `fencing_fault_unknown_transfer_requires_exact_readback`, `control_tests::prepare_transfer_uses_real_cas_and_records_readback` |
| M8 | the control's `admits` always true | `control_tests::prepare_transfer_refuses_a_site_mismatch_before_any_write` |
| M8a | the control's epoch check dropped | the same test (its `epoch` case) |
| M8b | the control's tenant check dropped | the same test (its `tenant` case) |

Offered at `7a84ffba`, then made as authorized (`50331813`): the control answered a CAS `Unresolved` with `authority_cas`, its existing code (`control.rs:628`).
- So the S7 harness ledgered it as "refused" (`definite`, `tests/support/ha_disposable_writer/control.rs:446-450` and `1164-1171`). It already did so for the store's own `Unresolved`, a failed readback.
- Mapping `Refused::Cas(AuthorityError::Unresolved, _)` to `transfer_unresolved` makes the harness ledger "unresolved".

### The control's unresolved arm (coordinator ruling on `7a84ffba`, `50331813`)

The coordinator confirmed the agent decision above ("the shared CAS settles an unknown outcome only when the readback is its own record"). It also authorized this change to `control.rs`, which is pool-owned: `Refused::Cas(AuthorityError::Unresolved, _)` becomes `transfer_unresolved`, with `fail_run()` like the timeout path, "so an unresolved outcome is never ledgered as a definite refusal".
- `control.rs`: that arm calls `fail_run()` (the owned barriers are disarmed and the gate closes) and answers `transfer_unresolved` ("CAS outcome unknown; it may still apply and is never retried").
  - Every other refusal keeps its code.
  - A lost readback after an applied CAS stays `authority_readback` (decision 2).
- `control_tests.rs`: `transfer_unknown_cas_is_unresolved_and_disarms_owned_barriers_without_drop`. It uses the timeout test's helpers:
  - a writer parked at an owned barrier is released;
  - later `arm`, `release` and `disarm` answer `not_started`;
  - in a child process, the journal has exactly one disarm, before `transfer_unresolved` is reported.
  - The CAS is sent and not applied (`Fault::Before`), so the record is unchanged after it.
- Red (Windows, `server`): the child answered `ERR authority_cas "Unresolved"`.
- Green (Windows, `server`): 68 passed over `writer_authority::barrier`, the prepare-transfer and shared-CAS tests, `authority::tests` and `fencing_fault_tests`.
- Mutants: single edits outside the checkout; Windows, `server`, selector `writer_authority::barrier`; pristine 25 passed. Three edits, all killed:
  - CU1, the arm removed, so an unknown CAS is `authority_cas` again: the new test (the child answers `ERR authority_cas "Unresolved"`).
  - CU2, the arm without `fail_run()`: the new test ("failure left its writer parked").
  - CU3, every CAS refusal answered `transfer_unresolved`: `prepare_transfer_reports_cas_loss_and_changed_readback_without_retry`, where a definite loss stays `authority_cas`.
- Linux (WSL Ubuntu, stable 1.99.1) on `50331813` (HA `6c311456` merged):
  - `server`: 68 passed, 0 failed over the same selectors;
  - `server,ha-fault-barriers`: 70 passed, 0 failed over them;
  - the full lib, `server`: 4391 passed, 0 failed, 17 ignored;
  - `cargo +1.100.1 clippy --locked --workspace --all-targets --all-features -- -D warnings`: clean;
  - `cargo +1.89.0 check --locked --workspace --all-targets --all-features` (MSRV): clean.

## Slice C2: the split (coordinator ruling, 2026-12-02)

C2 is split so the pool builds two pieces in parallel with S2's core. [dd009-s2-c2-split.md](dd009-s2-c2-split.md) freezes the pool's two slices on this branch after HA `43222806`:
- C2a: `vlite-server writer-image-probe`, the read-only measurement probe;
- C2b: the segmented work journal.

S2 keeps C2c (the register-before-work history) and C2d (the capacity and work wiring, and the integration).

## C2d, part 1: the capacity file, reserve before allocate, and the restore permit

The binary's mandatory `--writer-image-capacity-file` lands with S7a's harness change, in the same batch (coordinator sequencing). This part does not yet install C's `AttemptWork` on the runtime; part 2 does, with the mandatory-port flip.

**The flag.** `--writer-image-capacity-file <json>` is flag only, with no environment variable.
- `disposable-v1` requires it, after its root, policy and `VLITE_ADMIN_DIR` checks: `invalid_arguments: --writer-profile disposable-v1 requires --writer-image-capacity-file (its measured capacity profile)`.
- A legacy writer refuses it: `invalid_arguments: --writer-image-capacity-file needs --writer-profile disposable-v1`.
- It is in `SERVER_FLAGS` after `--writer-image-root`, and the frozen writer-authority help line now ends:

```text
[--writer-profile legacy|disposable-v1 | VLITE_WRITER_PROFILE] [--writer-image-root <dir>] [--writer-image-capacity-file <json>] (disposable-v1 only; it requires both: the capacity file is its measured capacity profile, vlite.writer-image-capacity/1, with no environment variable)
```

**The startup order**, slice C's approved 15 steps (`prepare_image`):
1. The precheck: one shot, the policy and its budget, no memory bindings, then `CapacityFile::load`. A missing or invalid file refuses 409 `writer_image_capacity_invalid` before anything is created.
2. `validate_root`.
3. `check_platform`: a file that is not this binary's measured profile on this root's filesystem refuses 409 `writer_image_capacity_invalid`, before the ledger exists.
4. `Volume::open` (C1).
5. The one authority read and its checks.
6. The exact base's restore plan, from metadata.
7. `restore_peak`: a plan outside the measured restore envelope refuses 507 `writer_image_space_insufficient`, before any nonce, reservation or payload read.
8. The nonce and the attempt's paths.
9. The injection registration (test and fault-barrier builds).
10. The announcement and its continue gate (S7).
11. The restore's measured peak is reserved on the ledger by S6's sample CAS: owner = the nonce, work = `restore`. Equality is admitted. No room, or a volume that cannot be measured, refuses 507 before any intent.
12. `Attempt::allocate`: the intent, then the directory.
13. `download/`, and S2's own free-space check there (section 8, fail closed), before any pin or payload.
14. `RestorePermit::new` (B2).
15. `Sets::restore_permitted`, under the replay barrier's site and the F5 watch, then S2's checks of the fetched base.

Then a restored attempt releases its whole reservation once, before it serves: the restored bytes are in U (S3's review of C1″, items 3 and 4). A failed release is never retried; it quarantines the attempt. A failed restore keeps its charge.

**C1's refusals at startup** (`image::capacity_refusal`):

| C1 answer | Startup refusal |
|---|---|
| `Capacity` | 507 `writer_image_space_insufficient` |
| `Unreadable` while measuring (the reservation) | 507 `writer_image_space_insufficient`: fails closed |
| `Invalid("capacity file mismatch")` | 409 `writer_image_capacity_invalid`: live charges admitted under another capacity file |
| `Missing`, `Invalid` or `Unreadable` otherwise | 409 `writer_image_root_unverified`: the volume's lifetime or ledger is unproven |
| `Changed` (after 4 samples) or `Persistence` | 503 `writer_attempt_work_unavailable` |

`refusal_status` maps `writer_image_capacity_invalid` to 409 and `writer_attempt_work_unavailable` to 503.

**Slice E ruling D7.** S6's `PreparedBinding` and `RestoreBinding` carry the exact native revision, 32 lowercase hex, compared by equality only. A malformed one refuses where the numeric field refused 0. The item evidence digests hash the attempts' Debug text, so their encodings move to `attempt-v3` and `attempt-v4`, and the S6 goldens are re-pinned ([dd009-s6-quarantine.md](dd009-s6-quarantine.md)).

**The F5 watch (S2d decision 4's condition).** Both halves are pinned:
- the restore's download and replay writes run on the watch's thread: a typed `StorageFull` on either is 507 (`storage_full_on_a_download_or_replay_write_quarantines_at_intent`);
- a full write on another thread is missed, and the restore's error stays the refusal it was, never 507 and never a success (`a_full_write_on_another_thread_is_missed_and_stays_the_refusal`, new).

**The Azurite bootstrap** (`tests/authority_bootstrap_azurite.rs`) builds its capacity file as the S8 driver does: from the real binary's `writer-image-probe` manifest (C2a).

**LR6b** (`two_starts_at_the_capacity_boundary_reserve_the_restore_once`, same file, Azurite on Linux). Two real `vlite-server` disposable starts share one image root and one capacity file. Its budget holds the overhead and one restore peak (256 MiB), but not two.
- A test-local TCP proxy in front of Azurite forwards every request at once and holds the first payload response (`GET …/objects/…`). The start requests that payload only after its reservation and its allocation. While the response is held, the test checks the state: one attempt, one intent, and one ledger charge (`restore`, owner = the attempt's nonce, peak 256 MiB).
- The second start then refuses 507 `writer_image_space_insufficient`. It leaves no intent, attempt directory, download or ledger charge.
- Released, the first start restores, releases its whole reservation (the ledger is empty again), claims E=2 and listens.
- The proxy makes the overlap deterministic without a new barrier: only `during-restore-replay` lies between a reservation and its release, and a seed has no checkpoint to replay (coordinator: accepted).

**Runbook** ([HA-ACA.md](../../../HA-ACA.md), writer refusal codes):
- a new `writer_image_capacity_invalid` row;
- a new `writer_image_root_unverified` row, with the operator path for `volume identity` and an unprovable volume lifetime;
- startup meanings added to S3's `writer_attempt_work_unavailable` and `writer_image_space_insufficient` rows. S3's never-clears causes and its decision 31(b) sizing are kept, and its "S2's capacity runbook" now names the two new rows.
- The probe section names the flag.

**Agent decisions, for confirmation:**
- 6 (sent earlier). S6's item evidence digests hash the attempt's Debug text, which carries `observed_revision`, so D7 changes a persisted projection: the encodings are versioned (`attempt-v3`, `attempt-v4`) and the goldens re-pinned, per 24(a). Records already persisted still verify: a record's digest covers its items' evidence digests as bytes.
- 7. The running binary's SHA-256 (`check_platform`, the probe) is computed once per process and kept only on success. A process starts once; a debug test binary is about 730 MB, and hashing it at every start made the disposable flow suite time out.
- 8. The restore's reservation re-samples up to 4 times, on `Changed` only: another start moved the ledger between the sample and its CAS, or the lock wait ran out. Nothing is charged before the CAS succeeds.
- 9. The refusal table above.
- 10. S2's own free-space check at `download/` stays beside B2's strict checks inside `restore_permitted`. They measure through different seams: S2's at the image root, B2's through `cloud_backup::free_bytes`.
- 11. `restore_permitted` replays the archived checkpoints before S2 checks the fetched base's scope, lineage and epoch; the legacy path checks first. Both fail closed before the claim, and nothing serves or publishes from an unchecked base. B2's permit binds the record's set and manifest to the base before the download.

### C2d part 1: follow-ups before the push

**The one release, pinned** (S3's review of C1″, item 4). A tampered ledger makes a retry fail exactly like the first release, so no test told one release from two. `release_restore` releases once, and under `cfg(test)` its answer can be reported lost (`Persistence`) after the durable write. `a_release_whose_answer_is_lost_is_never_retried`: the attempt is quarantined at `restored` with 503 `writer_attempt_work_unavailable`, and the ledger holds no charge after exactly one more revision. A retry would find the record gone and answer otherwise.

**The re-sampling, pinned** (agent decision 8). `resample` takes the reservation's sample again only on `Changed`, at most 4 samples in all; every other answer, `Capacity` included, is final at once (`a_reservation_resamples_only_a_moved_ledger_and_at_most_four_times`).

**Windows fixtures.** B2's strict space checks measure a permitted restore's `download/` natively, and `compaction::free_bytes` is `None` off Unix. So on Windows, every successful disposable start in a barrier build failed closed (16 flow tests). The test helper `measurable_restores()` sets B2's per-thread `FREE_BYTES` test override on non-Unix threads. `capacity_ready` calls it, and so does every spawned thread that starts a disposable writer. Production is unchanged: an unmeasurable volume fails closed.

**LR6b's proxy holds the response, not the request.** The first Linux run counted two held requests. While the proxy held the GET, Azurite closed the idle keep-alive upstream, the proxy closed the client side, and the client's transport retry sent the GET again. The proxy now forwards each request at once and holds the first payload response. Three runs pass (validation below).

**The mutant gaps, closed** (`4d329b4a`; the mutants are listed below):
- DM3 survived: no golden pinned the item evidence of a measured legacy attempt (`attempt-v3`) or a registered one (`attempt-v4`). `golden_v3_and_v4_item_evidence` pins both digests, captured from the correct code.
- CF1 survived: no disposable test restored a base whose HA scope is not the authority's.
  - `a_restored_base_of_another_scope_is_refused_and_quarantined` changes the record's installation or scope ID.
  - The start is refused as `writer_authority_base_mismatch` after the download. The attempt is quarantined at `intent` and keeps its charge, and nothing is installed, pinned or claimed.
  - B2's `restore_ha_head_in` already re-checks the set, manifest, HA identity and epoch against the head, so `check_fetched`'s scope check is the only one that sees the installation and the scope.

**`a_snapshot_base_reaches_no_replay_barrier`, hardened** (coordinator request; `314fa94e`).
- The cause: the test read the attempt's stage after the startup thread sent its result. That thread then dropped the writer, and an unclaimed prepared image is quarantined when it drops (`PreparedImage::drop`). A main thread descheduled between the receive and the read saw `quarantined`.
- The fix: `prepare_on_thread` hands the writer back with the outcome, and the test holds it until the stage is read. `done_unpaused` loses its unused `Debug` bound.
- Red: probe RACE, a 500 ms sleep before the read, fails on `76efb8ae` (`left: String("quarantined")`, `right: "restored"`).
- Green: the same probe on `314fa94e` passes.

**C2b's journal: reclamation per registration** (pool review `9e5b16c8` F2, coordinator ruling; `1e117903`). `a_reclaimed_name_reclaims_again_only_after_its_re_registration` runs the reviewer's sequence. A reclaimed name reclaims again only once it is reserved and settled as materialized again. Without that re-registration, a reclaim of it refuses as a call (writing nothing) and as a raw duplicate line at read.

### Mutants (C2d part 1, Linux)

Single-edit mutants on `9d566f0b` (WSL Ubuntu 24.04, stable 1.99.1), each in a fresh copy outside the checkout. DM3, CF1 and the RACE probe also ran on `314fa94e`.

| ID | Mutation | Verdict | Killed by |
|---|---|---|---|
| CM1 | the capacity file is loaded only after the root is created | killed | `the_capacity_file_is_required_and_loaded_at_the_precheck` |
| CM2 | `check_platform` ignored | killed | `flow::capacity_platform_drift_refuses_before_the_ledger_and_the_authority_read` |
| CM3 | the attempt is allocated before the reservation | killed | `flow::the_restore_reservation_precedes_the_attempt_and_admits_equality`, `flow::gate::a_volume_filled_at_the_continue_gate_refuses_the_reservation`, `flow::a_restored_attempt_releases_its_charge_and_a_failed_one_keeps_it` |
| CM4 | a restored attempt never releases its reservation | killed | `flow::a_restored_attempt_releases_its_charge_and_a_failed_one_keeps_it`, `flow::a_release_whose_answer_is_lost_is_never_retried`, `flow::a_failed_release_quarantines_the_restored_attempt`, `flow::a_disposable_writer_restores_into_a_fresh_attempt_and_claims_it_once` |
| CM5 | a failed release is retried once | killed | `flow::a_release_whose_answer_is_lost_is_never_retried` |
| CM6 | no space check at `download/` | killed | `flow::a_short_volume_at_the_download_quarantines_the_attempt_before_any_payload` |
| CM7 | `RESERVE_SAMPLES = 1` | killed | `a_reservation_resamples_only_a_moved_ledger_and_at_most_four_times` |
| CM8 | any error is re-sampled, not only `Changed` | killed | the same |
| CM9 | the reservation is not a measuring step (unmeasurable gives 409) | killed | `flow::the_restore_reservation_precedes_the_attempt_and_admits_equality` |
| CM10 | the ledger is opened after the authority read | killed | `flow::a_root_with_entries_but_no_ledger_is_refused_before_the_authority_read`, `flow::refusals_of_the_observation_register_nothing_and_write_nothing` |
| CI1 | an unmeasurable volume is never 507 | killed | `flow::the_restore_reservation_precedes_the_attempt_and_admits_equality` |
| CI2 | a capacity-file mismatch is `writer_image_root_unverified` | killed | `flow::a_restored_attempt_releases_its_charge_and_a_failed_one_keeps_it` |
| DM1 | a native revision of any non-empty length | killed | `contract_tests::a_registered_restore_binding_carries_the_exact_native_revision`, `tests::dd009_s6_prepared_binding_carries_the_exact_native_revision` |
| DM2 | uppercase hex admitted | killed | the same two |
| DM3 | the measured encoding label reverted to v2 | survived on `9d566f0b`; killed on `314fa94e` | `contract_tests::golden_v3_and_v4_item_evidence` (new) |
| DM4 | the unmeasured encoding label reverted to v1 | killed | `contract_tests::golden_v1` |
| BH1 | only the binary's first 64 KiB are hashed | killed | `capacity::tests::platform_checks_binary_filesystem_os_and_architecture`, `capacity::tests::injected_filesystem_matches_platform_and_latest_value_wins_per_root`, `probe::tests::the_platform_is_the_running_binary_os_architecture_and_filesystem` |
| CF1 | the permitted restore skips `check_fetched` | survived on `9d566f0b`; killed on `314fa94e` | `flow::a_restored_base_of_another_scope_is_refused_and_quarantined` (new) |
| CL1 | `disposable-v1` without `--writer-image-capacity-file` | killed | `server_writer_authority_cli::writer_profile_is_validated_before_any_side_effect` |
| CL2 | a legacy writer accepts `--writer-image-capacity-file` | killed | the same |
| CL3 | a repeated `--writer-image-capacity-file` is accepted | killed | the same |

The F2 journal test pins the ruling rather than a single-edit mutant. A journal that keeps its materialized record after a reclaim admits the raw duplicate, and both this test and `reclaim_cross_checks_name_path_materialized_state_and_bytes` kill that.

## Validation (C2d part 1, merged head `b6afbd85` with HA `ee1d9ac7`)

WSL Ubuntu 24.04, stable 1.99.1, as root (euid 0, umask 0022), on the committed tree extracted and touched:
- `cargo fmt --all -- --check`: 0.
- `cargo clippy --locked --workspace --all-targets --all-features -- -D warnings`: 0.
- `cargo test --locked --features server --lib --no-fail-fast`: 3694 passed, 0 failed, 10 ignored.
- `--features "server ha-fault-barriers" --lib -- server::writer_authority server::image_quarantine server::cloud_backup server::backup_policy`: 444 passed, 0 failed, 2 ignored.
- `--test server_writer_authority_cli`: 7 passed. `--test server_cli`: 36 passed, and 38 with barriers.
- `authority_bootstrap_azurite` (barriers, a private Azurite 3.38.0, `--ignored --test-threads=1`), three runs: 2 passed each (the bootstrap and LR6b).
- `ha_disposable_writer_azurite` (S7a's harness at HA `ee1d9ac7`): 63 passed, 4 failed. All 4 are the expected coupling. Their writers start without `--writer-image-capacity-file` and refuse with `invalid_arguments: --writer-profile disposable-v1 requires --writer-image-capacity-file`, because S7a's generator (tranche 2a) stays opt-in until this part lands. The four tests:
  - `control_transfer_is_conditioned_one_shot_and_read_back`;
  - `finish_kills_a_child_parked_at_an_outstanding_barrier`;
  - `r02_an_already_claimed_start_is_refused_before_it_allocates`;
  - `refusal_before_announce_surfaces_through_the_client`.
- `python tests/api_reference.py`: OK, 952 items.
- `python tests/graph_build_boundary.py`, in a clean detached worktree of `b6afbd85`: 10 tests OK.

Windows, in the same detached worktree, with `--features "server ha-fault-barriers" --lib` and the same four selectors: 430 passed, 0 failed, 2 ignored.

## C2d, part 2: the attempt's work port

The binary now installs the claimed attempt's work port on its archive runtime. With S3's flip (`dc0b9a5e`, merged here as `abf20db2`), a disposable runtime without its port refuses every archive step with 503 `writer_attempt_work_unavailable` at `attach`, before any effect. So every spool and upload of a disposable writer goes through this port.

**The port** (`src/server/writer_authority/disposable/work.rs`, `DisposableWork`). It is B2's `AttemptWork` over the image volume's capacity ledger (C1) and the attempt's own work journal (C2b) at `<attempt>/work/`. Each call makes its durable record before it answers, fails closed and is never retried:

| Call | What it records | Charges |
|---|---|---|
| `reserve_spool` | Only a spool at `{backup-state}/staging/{name}`, the attempt's own staging; another path refuses `Invalid("spool path")`. The peak (the spool's bytes and 1 inode) is reserved under owner = the nonce and work = the spool's name, re-sampling only on `Changed` (agent decision 8). `SpoolReserved` is then journaled. | A journal refusal leaves the reservation charged. |
| `settle_spool` | `SpoolSettled` with its outcome. | `Materialized`: then the whole reservation is released, once (ruling 1 on the C1″ review); the walk counts the file in U. `Unsettled`: the charge stays. |
| `register_uploads` | A fresh ticket and every object the step can create (`UploadsRegistered`), before the step's first store write. | none |
| `settle_uploads` | `UploadsSettled` with the confirmed objects and the head as `Advanced`, `NotAdvanced` or `Unknown`. Every object not confirmed under an advanced head stays as debt (ruling 2). | none |
| `reclaim_spool` | Decision 31(c): C2b's `WorkJournal::reclaim` cross-checks the name, the path (`{staging}/{name}`) and an open `Materialized` of exactly the bytes, then journals `SpoolReclaimed`. Once per registration (pool review `9e5b16c8` F2). | none: the reservation was released at `Materialized` |

**The startup.** After the restore's release and before the claim, `WorkJournal::create(<attempt>/work)` creates the journal: create-new, never reopened. A refusal quarantines the attempt at `restored`:
- `Capacity`: 507 `writer_image_space_insufficient`;
- `Changed` (a `work/` already there): 409 `writer_image_attempt_exists`, never opened or used;
- otherwise: 503 `writer_attempt_work_unavailable`.

The journal comes after the release, so a journal refusal never leaves the restore's charge on the ledger (PW7). At the claim, `claim_steps` builds the port with the fence's identity, and `Service::with_writer_attempt` holds it.

**The binary** (`admin::configured_service`, agreed with S3, option B). `Runtime::open_attempt(directory, work.attempt())?.with_attempt_work(work)` runs before `control.cloud.set`, so the runtime is never shared without its port. `directory` is the attempt's backup-state (`image_paths`), and the port's staging is that directory's `staging`, the runtime's `STAGING`. The first-head and reclamation tests prove that the two agree (PW12).

**The journal is outstanding work, not a file inventory** (pool review `9e5b16c8`). `journal::read` returns the open state. An unsettled spool leaves it at its settlement, and a reclaimed one when the reclamation is journaled, before the unlink, so either file may remain on the volume. S6's reconciliation lists the files under the attempt itself and reads the journal for the registrations and the upload debt. The C2 split doc's C2b section and `read`'s doc comment now say so.

**The merge of S3's flip** (`abf20db2`). Only `docs/HA-ACA.md` conflicted. The `writer_attempt_work_unavailable` row keeps part 2's text and takes S3's three edits:
- a runtime without a port refuses every archive step, and the data latch stays closed;
- "a runtime without its attempt's port (a startup defect)" is among the causes that never clear;
- "It cannot occur before slice C installs the port" is gone.

S3's 31(c) paragraph merged as written. The 7 flow tests S3 listed as failing on its branch alone (their runtimes had no port) pass here, because part 2's `archive_runtime` helper installs the port.

**Tests:**
- `a_claimed_attempt_accounts_its_work_on_its_volume_and_journal` (unit, through the claimed port):
  - charges and records for each call;
  - the staging refusal;
  - the three head records;
  - the reclaim cross-checks (bytes, path, an unsettled spool, once) and a reclaim that changes no charge.
- `a_planted_work_directory_quarantines_the_restored_attempt`: a `work/` planted during the restore gives `writer_image_attempt_exists` at `restored`. The planted directory is kept, and the restore's charge was already released.
- `the_first_head_worker_runs_beside_the_served_router`: the first baseline's spool and upload step go through the port (journal kinds `spool_reserved`, `spool_settled:materialized`, `uploads_registered`, `uploads_settled:advanced`), and the ledger is empty after.
- `a_later_confirmed_snapshot_reclaims_the_superseded_spool`: a second confirmed snapshot reclaims the first spool through the journal (`spool_reclaimed` after its uploads settle). The file is gone, the latest spool stays, and the ledger holds no charge.
- The Azurite bootstrap (`tests/authority_bootstrap_azurite.rs`, the real binary):
  - the disposable writer reads the fixture's shared key file, so its first baseline reaches Azurite;
  - the test waits for the first head at epoch 2 (`show`, up to 60 s), then requires an empty ledger and the four journal kinds;
  - LR6b waits for the first head before its final ledger check.

### Mutants (C2d part 2, Linux)

Single-edit mutants on `6fda11c6` (WSL Ubuntu 24.04, stable 1.99.1), each in a fresh copy outside the checkout. PW2 to PW12 ran with `--features "server ha-fault-barriers" --lib -- server::writer_authority::disposable`, and PW1 on Azurite with `--test authority_bootstrap_azurite -- --ignored --test-threads=1`. All 13 are killed.

| ID | Mutation | Killed by |
|---|---|---|
| PW1 | the binary's runtime gets no port (`.with_attempt_work(work.clone())` removed in admin.rs) | `prepare_transfer_from_one_show_bootstraps_a_disposable_writer_at_e2`: journal kinds `[]`. Its "test … FAILED" line was split by the writer's log line, so the runner first reported no failed test; the failure section names it. |
| PW2 | a materialized spool releases nothing | `flow::a_claimed_attempt_accounts_its_work_on_its_volume_and_journal`, `flow::a_later_confirmed_snapshot_reclaims_the_superseded_spool`, `flow::the_first_head_worker_runs_beside_the_served_router` |
| PW3 | an unsettled spool releases its charge | `flow::a_claimed_attempt_accounts_its_work_on_its_volume_and_journal` |
| PW4 | a spool's reservation is not journaled | the same three as PW2 |
| PW5 | an upload step is not journaled | the same three as PW2 |
| PW6 | an advanced head is journaled as not advanced | `flow::a_later_confirmed_snapshot_reclaims_the_superseded_spool`, `flow::the_first_head_worker_runs_beside_the_served_router` |
| PW6b | a head not advanced is journaled as unknown | `flow::a_claimed_attempt_accounts_its_work_on_its_volume_and_journal` |
| PW7 | the work journal is created before the restore's release | `flow::a_planted_work_directory_quarantines_the_restored_attempt` |
| PW8 | a planted `work/` is 503, not `writer_image_attempt_exists` | the same |
| PW9 | a reclamation answers Ok without a journal entry | `flow::a_claimed_attempt_accounts_its_work_on_its_volume_and_journal`, `flow::a_later_confirmed_snapshot_reclaims_the_superseded_spool` |
| PW10 | every reclamation is refused | the same two |
| PW11 | a spool outside the attempt's staging is reserved | `flow::a_claimed_attempt_accounts_its_work_on_its_volume_and_journal` |
| PW12 | the port's staging is the backup-state itself | 9 flow tests: the accounting and reclamation tests, the first-head worker, the pre-bind claim barrier, the two request-barrier write tests and the three transfer outcome tests |

### Pool review `852b99d6` of part 1: F1 and F2

The review (`a75cd023:reports/852b99d63ce14b00aa2608d0da0d6e2a/fa8c9ae9c341407ea342212cf798dae1.md`) ran on Windows only. Every finding fails closed, so part 1 landed as it was. The coordinator ruled that both are fixed with part 2, test-first (`0a78f5ce`).

**F1 (Medium): an allocation failure leaked a whole restore peak.** A start that durably reserved the restore's peak and then failed `Attempt::allocate` returned without settling. Two such starts left two charges, and the corrected restart then refused 507. Under the ruling:
- When the process itself sees the allocation fail synchronously, before any restore work could start, it releases that exact reservation once (`release_unused`) and refuses with the allocation's own code. "Before any restore work" means no download directory, no permit, and nothing else in flight for the nonce.
- A release whose answer is lost is never retried. The refusal keeps the allocation's code and appends "; the restore's reservation was released once, without a confirmed answer (…): the ledger holds what that release left".
- Metadata the allocation created (an intent, an attempt directory) stays and is measured in U.
- Crashes and ambiguous outcomes keep decision 24(j)'s conservative rule: the charge stays, and recovery is a new volume. That covers a lost reserve answer, a crash between the reserve and the allocation, and a crash or failure during the restore. The runbook now says that a start leaves no lasting charge only in the synchronous case.

Red on `abf20db2` (Windows, `ha-fault-barriers`) with the two tests added: `0 passed; 2 failed`.
- `review_allocation_failure_does_not_leak_unused_restore_reservations` is the review's regression test, asserting the fix: an obstructed layout, a volume with room for two peaks, and nonces 0x71, 0x72 and then 0x74. After the first failed start, the ledger still held 0x71's restore charge (revision 2).
- `a_failed_allocations_release_is_never_retried` (0x75, the lost-answer seam): the refusal had no release suffix (`writer_authority_unavailable: cannot create the writer image layout: … exists and is not a directory`).

Green on `0a78f5ce`:
- both tests pass, with `a_release_whose_answer_is_lost_is_never_retried` and `a_restored_attempt_releases_its_charge_and_a_failed_one_keeps_it` (4/4);
- the `server::writer_authority`, `server::backup_policy` and `server::cloud_backup` selectors pass 398/0/2 on Windows.

**F2 (Low): runbook wording**, in `docs/HA-ACA.md`:
- `writer_attempt_work_unavailable` no longer says that a failed release keeps the charge. A reservation is released at most once and never retried. An uncertain release leaves whatever its one durable operation produced, so the charge may already be gone, and a restored attempt whose release is uncertain is never served.
- `writer_image_space_insufficient` states the narrowed property. For a ledger filled by crashed or failed starts, the operator starts on a new, empty writer image volume.
- `writer_image_root_unverified`: a root refusal, or a volume refusal when the ledger is opened, comes before the authority read. A ledger found unproven at the reservation or the release comes after it.
- `writer_image_attempt_exists`: a start that finds an existing path at the allocation releases its reservation once.

`a_release_whose_answer_is_lost_is_never_retried` is unchanged.

**The permit constructor (hardening, not a finding).** `RestorePermit::new` (`src/server/cloud_backup/work.rs:344-363`) is S3's file: every commit to it is S3's. It is routed through the coordinator, not edited here. Startup's checked `CapacityFile::restore_peak` still refuses an overflowing plan before any nonce or reservation.

### Mutants (review F1, Linux)

On `0a78f5ce` (WSL Ubuntu 24.04, stable 1.99.1), with `--features "server ha-fault-barriers" --lib -- server::writer_authority::disposable`, each in a fresh copy outside the checkout. All 3 are killed:

| ID | Mutation | Killed by |
|---|---|---|
| F1a | a failed restore releases its reservation too ("release on any error") | `flow::a_restored_attempt_releases_its_charge_and_a_failed_one_keeps_it`, `flow::a_restored_base_of_another_scope_is_refused_and_quarantined`, `flow::a_short_volume_at_the_download_quarantines_the_attempt_before_any_payload` |
| F1b | a release whose answer is lost is retried (`.or_else(…release_restore…)`) | `flow::a_failed_allocations_release_is_never_retried` |
| F1c | a failed allocation releases nothing | `flow::a_failed_allocations_release_is_never_retried`, `flow::review_allocation_failure_does_not_leak_unused_restore_reservations` |

## Validation (C2d part 2)

**Final head `e850a098`.** It holds part 2 (`6fda11c6`), S3's flip (`dc0b9a5e`, merged as `abf20db2`), review F1/F2 (`0a78f5ce`) and S7a's harness pairing (`a3b40378`, merged as `e850a098`). The lane ran on WSL Ubuntu 24.04 with stable 1.99.1, as root (euid 0, umask 0022), on the committed tree extracted and touched:
- `cargo fmt --all -- --check`: 0.
- `cargo clippy --locked --workspace --all-targets --all-features -- -D warnings`: 0.
- `cargo test --locked --features server --lib --no-fail-fast`: 3700 passed, 1 failed, 10 ignored. The one failure is the known-flaky gateway_mode test `server::gateway_mode::tests::reader_response_head_timeout_falls_back_to_writer`:
  - its reader upstream had recorded no request when the fallback was checked;
  - it ran at a load average of about 17 on 16 cores, beside three mutant builds;
  - nothing here touches it;
  - rerun alone on the same tree and build, 5 times on Linux and 5 times on Windows: every run passed;
  - on `0a78f5ce` the same command passed 3701/0/10.
- `--features "server ha-fault-barriers" --lib -- server::writer_authority server::image_quarantine server::cloud_backup server::backup_policy`: 451 passed, 0 failed, 2 ignored.
- `--test server_writer_authority_cli`: 7 passed. `--test server_cli`: 36 passed, and 38 with barriers.
- `authority_bootstrap_azurite` (barriers, a private Azurite 3.38.0, `--ignored --test-threads=1`), three runs: 2 passed each.
- `ha_disposable_writer_azurite` (S7a's harness at `a3b40378`, barriers, `--ignored --test-threads=1`): 74 passed, 0 failed. Part 1's four capacity-file couplings now pass, with part 2's port under S3's flip.
- PW1 on this head (admin.rs without `.with_attempt_work`, on Azurite): killed by `prepare_transfer_from_one_show_bootstraps_a_disposable_writer_at_e2` and `two_starts_at_the_capacity_boundary_reserve_the_restore_once`.
- `python tests/api_reference.py`: OK, 952 items.
- `python tests/graph_build_boundary.py`, in a clean detached worktree of `e850a098`: 10 tests OK.

**Earlier heads:**
- `6fda11c6` (part 2 alone, Linux):
  - fmt 0 and clippy 0;
  - lib 3697/0/10, barrier selectors 447/0/2;
  - CLIs 7, 36 and 38;
  - Azurite bootstrap 2/0 in each of 3 runs;
  - S7a's harness at HA `ee1d9ac7`: 63 passed, 4 failed. The 4 failures are the expected capacity-file couplings.
  - api_reference: 952.
- `abf20db2` (with the flip):
  - Linux: fmt 0, clippy 0, lib 3699/0/10;
  - Windows (`server::writer_authority`, `server::backup_policy`, `server::cloud_backup` with barriers): 396/0/2;
  - graph_build_boundary: 10 OK.
- `0a78f5ce` (F1/F2):
  - Linux lib 3701/0/10, barrier selectors 451/0/2, the authority CLI 7;
  - Windows selectors 398/0/2;
  - F1a-F1c killed.

**Agent decisions, for confirmation:**
- 12. The port refuses a spool outside its attempt's staging (`Invalid("spool path")`, 503). The runtime always spools there, and the check makes a reclamation's path the one its registration implies.
- 13. The work journal is created after the restore's release and before the claim. A journal refusal then quarantines a restored attempt with no restore charge left. A `work/` already there is `writer_image_attempt_exists`, like any other occupied path of a fresh attempt.
- 14. The port names the runtime's spool directory, `staging`, itself, because `backup_policy`'s `STAGING` is S3's private constant. The first-head and reclamation tests keep the two in step (PW12).
- 15. The F1 refusal keeps the allocation's own code, its cause, and states an uncertain release in its message, rather than switching to `writer_attempt_work_unavailable`.

## C2c: the frozen reader interface (decision 34)

V (S6's production round adapters) codes against this interface. C2c itself lands after part 2. The module is `src/server/writer_authority/image/history.rs` (`image::history`, `pub(in crate::server)`).

```text
<root>/<fp>/e-<E:020>/history/<nonce>.json         the registration, before the intent
<root>/<fp>/e-<E:020>/history/<nonce>.claim.json   the claim request, before the claim CAS
<root>/<fp>/e-<E:020>/history-staging/             unpublished writes; never read
```

- `fn read(epoch: &Path) -> Evidence<Vec<Registered>>`:
  - `epoch` is `<root>/<fp>/e-<E:020>`, where `fp` is `image::fingerprint(installation_id, scope_id, lineage)`.
  - It returns the epoch's registered attempts in nonce order, each with its claim request when it published one before its claim CAS. The request is write-ahead: the CAS may then have been sent, and a request without a receipt is unresolved (pool review `5f67da02` F2). It writes nothing.
  - The listing is one point in time, not a closed roster: a start that runs concurrently may register after it (`5f67da02`'s consumer note).
  - `Err(Unknown::Missing("attempt history"))`: there is no `history/` (or no epoch directory, `<fp>` or root) inside a directory that resolves.
  - `Err(Unknown::Unreadable("attempt history"))`: the directory, or an entry in it, cannot be read whole (a partial scan), or the directory above an absent one cannot be resolved (on Linux, an absent `/proc`).
  - `Err(Unknown::Invalid(..))`, for any of:
    - an epoch directory not named `e-<20 digits>`;
    - a link or reparse point at the root, `<fp>`, the epoch directory or `history/`, refused before anything is listed (`"attempt history path is linked"`; pool review `5f67da02` F1);
    - an entry other than a regular file named `<nonce>.json` or `<nonce>.claim.json` (lowercase, nonzero 32-hex), or one reached through a link;
    - a record that is malformed, over `MAX_RECORD_BYTES` (64 KiB), or not this module's exact encoding;
    - a record of another nonce, epoch or lineage than its name and directory;
    - a claim request without its registration, or one that differs from it.
  - `Ok(vec![])` only for an empty `history/`.
- `struct Registered { registration: Registration, claim: Option<ClaimRequest> }`.
- `struct Registration` (schema `vlite.writer-image-history/1`, `deny_unknown_fields`):
  - `schema`;
  - `operation_id`: `start-<nonce>`;
  - `attempt: AttemptRecord`: the intent's (expected base, observed revision and ETag, E and the nonce);
  - `child`: `a-<nonce>`;
  - `context: image_quarantine::Context`: S6's, with `measurement`, and bound to the attempt;
  - `volume`: C1's 32-hex lifetime ID;
  - `reservation: journal::ReservationRecord`: `id`, `sample_revision`, `additional_bytes` and `inodes`, the restore's;
  - `replica: Option<String>`;
  - `process: Process`;
  - `binary_sha256`;
  - `registered_unix_ms`.
- `struct ClaimRequest` (schema `vlite.writer-image-claim-request/1`, `deny_unknown_fields`): `schema`, `operation_id`, `nonce`, `epoch`, `revision`, `etag` and `requested_unix_ms`.
- `enum Process`:
  - `Linux { pid: u32, start_ticks: u64, boot_id: String }`: the start time is in clock ticks after boot, from `/proc/self/stat` field 22, and the boot ID is the kernel's lowercase UUID;
  - `Unavailable`: off Linux. S6 treats it as Unknown for liveness.
- Constants: `HISTORY` (`history`), `STAGING` (`history-staging`), `MAX_RECORD_BYTES`, `REGISTRATION_SCHEMA` and `CLAIM_REQUEST_SCHEMA`.
- Retention: no record is ever rewritten or deleted on its own. The records leave with their epoch directory, under S6's terminal release.

## C2c: the attempt history (register-before-work)

Coordinator approval (2026-12-03) with amendments 1 to 7. The reader interface frozen above for decision 34 is unchanged. Code: `src/server/writer_authority/image/history.rs` (`image::history`), wired in `disposable.rs`.

**What a start writes, and when:**
1. **After the authority's checks and before the attempt's first effect** (its nonce, announcement and reservation), `Provenance::observe()` records:
   - the process: on Linux, the pid, the start time in clock ticks (`/proc/self/stat` field 22, counted after the command name's last `)`) and the boot ID; off Linux, `Unavailable` (amendment 2);
   - the replica: `CONTAINER_APP_REPLICA_NAME` verbatim when it is 1-256 bytes of `[A-Za-z0-9._-]`, otherwise null, and never decisive alone;
   - the running binary's SHA-256, the digest the capacity check already computed.

   On Linux, an unreadable or malformed identity refuses 503 `writer_authority_unavailable`, before anything of the attempt exists.
2. **After the restore's reservation and before the intent,** `History::register` publishes `history/<nonce>.json`, the registration.
3. **Immediately before the one claim CAS,** `History::request_claim` publishes `history/<nonce>.claim.json`, the claim request. The request is write-ahead: with it, the CAS may have been sent, and a request without a receipt is unresolved. It proves neither that the CAS was sent nor that it was not, so a consumer such as lane S corroborates with the authority and the attempt's receipt and never infers either (pool review `5f67da02` F2).

**Publication** (amendment 3). Each record goes through these steps:
1. It is encoded: checked, at most 64 KiB, and in this module's exact bytes.
2. It is written create-new and owner-only (0600) in `history-staging/`, and the file and its directory are synced.
3. It is renamed into `history/` without replacing (`rename_no_replace`), and `history/` is synced.
4. It is read back byte for byte: no link is followed, the file must be regular, and the read is bounded.

The refusals:
- a record or staging name already there: 409 `writer_image_attempt_exists`. The existing file is kept and never opened.
- a full volume: 507 `writer_image_space_insufficient`.
- anything else, or a record that does not read back exactly: 503 `writer_authority_unavailable`.

A registration refusal creates no intent and releases the reservation once (review F1; agent decision 17). A claim request refusal sends no CAS, and the restored attempt is quarantined at `restored`.

**Retention** (amendment 5). No record is ever rewritten or deleted on its own. The records leave with their epoch directory, under S6's terminal release. The module's doc and the runbook's `writer_image_attempt_exists` and `writer_authority_unavailable` rows say so.

**Environment reads** (amendment 7). Seed-publish's decision 5 and the prepare-transfer verb above no longer say that no environment variable is read:
- `azure::connect` reads `IDENTITY_ENDPOINT` and `IDENTITY_HEADER`, the platform's managed-identity endpoint;
- a disposable writer's start reads `CONTAINER_APP_REPLICA_NAME` for its history.

**S8-03's drift guard.** The provenance is observed after the base check, so `prepare_image`'s exits up to that check are still part 1's. S8's guard needs only part 1's re-derivation.

**Tests:**
- Unit tests (`image/history/tests.rs`, 11):
  - `a_registration_and_its_claim_request_are_published_whole_and_read_back`;
  - `a_record_is_never_replaced_or_reopened`;
  - `a_record_that_does_not_read_back_exactly_refuses`;
  - `the_reader_is_closed`: 15 invalid cases (16 on Unix, with a link), and an oversized record refused for its size;
  - `an_absent_or_unreadable_history_is_never_an_empty_roster`;
  - `a_record_is_bounded_before_it_is_written`;
  - `every_field_of_a_record_is_checked`;
  - `a_replica_name_is_recorded_verbatim_or_as_null`;
  - `the_process_identity_names_this_process_of_this_boot`;
  - `the_history_is_owner_only` (Unix);
  - `a_registration_under_a_root_is_in_its_attempts_epoch`.
- Flow tests (`disposable/tests.rs`):
  - the layout test now lists `history/<nonce>.json` and `history-staging/`, and a claim request after the enrollment;
  - `a_start_registers_its_history_after_its_reservation_and_before_its_intent`: every field, a failed restore's kept charge, and three registrations that cannot be published (one already there, a taken staging name, one that does not read back). Each creates no intent or attempt directory, and its reservation is released;
  - `the_claim_request_is_published_before_the_one_claim_cas`: the authority's Put hook reads the history at the CAS;
  - `a_claim_request_that_cannot_be_published_sends_no_claim`.

Red (Windows, `ha-fault-barriers`, on `6fda11c6` with the module and the tests but not the wiring): the 4 flow tests failed, on `Missing("attempt history")` and on NotFound for the planted claim file. The module's unit tests passed.

Green: the 4 flow tests and the module's 11 unit tests pass, with every other disposable test; the full lane is in the validation section below.

### Mutants (C2c, Linux)

Single-edit mutants on `3756cd66`, a scratch commit whose `src/` is identical to this change's (WSL Ubuntu 24.04, stable 1.99.1). Each ran in a fresh copy outside the checkout, with `--features "server ha-fault-barriers" --lib -- server::writer_authority::disposable server::writer_authority::image::history` (73 tests). All 22 are killed, including amendment 6's two: HM3 (the claim request after the CAS) and HM6 (a record not read back).

| ID | Mutation | Killed by |
|---|---|---|
| HM1 | the history is registered after the intent | `flow::a_start_registers_its_history_after_its_reservation_and_before_its_intent` |
| HM2 | no claim request is published | `flow::a_claim_request_that_cannot_be_published_sends_no_claim`, `flow::a_disposable_writer_restores_into_a_fresh_attempt_and_claims_it_once`, `flow::the_claim_request_is_published_before_the_one_claim_cas` |
| HM3 | the claim request is published after the claim CAS | `flow::a_claim_request_that_cannot_be_published_sends_no_claim`, `flow::the_claim_request_is_published_before_the_one_claim_cas` |
| HM4 | a claim request refusal is ignored (`let _ = …`) | `flow::a_claim_request_that_cannot_be_published_sends_no_claim` |
| HM5 | a record is published by a replacing rename (`std::fs::rename`) | `flow::a_claim_request_that_cannot_be_published_sends_no_claim`, `flow::a_start_registers_its_history_after_its_reservation_and_before_its_intent`, `history::tests::a_record_is_never_replaced_or_reopened` |
| HM6 | a record is not read back | `flow::a_claim_request_that_cannot_be_published_sends_no_claim`, `flow::a_start_registers_its_history_after_its_reservation_and_before_its_intent`, `history::tests::a_record_that_does_not_read_back_exactly_refuses` |
| HM7 | the staging write truncates (`std::fs::write`, not create-new and owner-only) | `flow::a_start_registers_its_history_after_its_reservation_and_before_its_intent`, `history::tests::a_record_is_never_replaced_or_reopened`, `history::tests::the_history_is_owner_only` |
| HM8 | an orphan claim request is accepted | `history::tests::the_reader_is_closed` |
| HM9 | a claim request that differs from its registration is accepted | `history::tests::the_reader_is_closed` |
| HM10 | an absent history is an empty roster | `history::tests::an_absent_or_unreadable_history_is_never_an_empty_roster` |
| HM11 | an unknown entry is skipped | `history::tests::the_reader_is_closed` |
| HM12 | a record not in this module's exact encoding is accepted | `history::tests::the_reader_is_closed` |
| HM13a | a record of another epoch is accepted | `history::tests::an_absent_or_unreadable_history_is_never_an_empty_roster`, `history::tests::the_reader_is_closed` |
| HM13b | a record of another lineage's directory is accepted | `history::tests::the_reader_is_closed` |
| HM14 | the replica name is recorded unvalidated | `history::tests::a_replica_name_is_recorded_verbatim_or_as_null` |
| HM15 | the stat line's pid is not cross-checked | `history::tests::the_process_identity_names_this_process_of_this_boot` |
| HM16 | the context's incarnation is not bound to the attempt | `history::tests::every_field_of_a_record_is_checked` |
| HM17 | the reader has no size bound | `history::tests::the_reader_is_closed` |
| HM17b | the writer has no size bound | `history::tests::a_record_is_bounded_before_it_is_written`, `history::tests::a_registration_under_a_root_is_in_its_attempts_epoch` |
| HM18 | a record is read through a link (`metadata`, not `symlink_metadata`) | `history::tests::the_reader_is_closed` |
| HM19 | an unreadable `/proc` identity on Linux is `Unavailable` | `history::tests::the_process_identity_names_this_process_of_this_boot` |
| HM20 | a failed registration keeps its reservation (no F1 release) | `flow::a_start_registers_its_history_after_its_reservation_and_before_its_intent` |

**Agent decisions, for confirmation:**
- 16. Each record is versioned by its schema string (`vlite.writer-image-history/1`, `vlite.writer-image-claim-request/1`), not by a separate `v: 1` field.
- 17. A registration that fails is the same synchronous, pre-work case as F1's failed allocation, so it releases the reservation once.
- 18. Each record is published through `history-staging/` with a rename that never replaces, so `history/` never holds a torn record and its listing is the roster.
- 19. On Linux, a `/proc` identity that cannot be read refuses the start (503). It is never recorded as `Unavailable`, which is reserved for platforms without one.
- 20. The provenance is observed after the base check, not before the authority read, so S8-03's guarded exits stay part 1's.
- 21. `child` (`a-<nonce>`) is fixed before the allocation, so it is in the registration, not the claim request. `operation_id` is `start-<nonce>`, derived from the nonce, with no new flag or input (amendment 1).

## Validation (C2c, merged head `c3efa273` with HA `8c422bb1`)

The lane ran on WSL Ubuntu 24.04 with stable 1.99.1, as root (euid 0, umask 0022), on the committed tree, extracted and touched:
- `cargo fmt --all -- --check`: 0.
- `cargo clippy --locked --workspace --all-targets --all-features -- -D warnings`: 0.
- `cargo test --locked --features server --lib --no-fail-fast`: 3756 passed, 0 failed, 10 ignored.
- `--features "server ha-fault-barriers" --lib -- server::writer_authority server::image_quarantine server::cloud_backup server::backup_policy`: 465 passed, 0 failed, 2 ignored. This includes the C2c flow tests and the module's 11 unit tests.
- `--test server_writer_authority_cli`: 7 passed. `--test server_cli`: 36 passed, and 38 with barriers.
- `authority_bootstrap_azurite` (barriers, a private Azurite 3.38.0, `--ignored --test-threads=1`), three runs: 2 passed each.
- `ha_disposable_writer_azurite` (S7a's harness, barriers, `--ignored --test-threads=1`): 74 passed, 0 failed. Every start in it that claims went through the binary's history registration and claim request on Linux, including the `/proc` identity.
- `python tests/api_reference.py`: OK, 952 items.
- `python tests/graph_build_boundary.py`, in a clean detached worktree of `c3efa273`: 10 tests OK.
- S8-03's guard, `deploy/azure-container-apps/ha/s8-scenarios.test.ps1`: 584 checks pass on pwsh 7.6.10 and on Windows PowerShell 5.1.

The mutants above ran on `3756cd66`, whose `src/` is identical to `03c34349`'s and `c3efa273`'s.

## C2c review `5f67da02`: F1 to F3 (fix forward)

Pool review `5f67da02` of `2bd4c4ea`. Coordinator ruling (2026-12-03): fix forward, test-first, in one commit on the S2 line. The commit is on HA `86ce6582` (batch 38), which contains `2bd4c4ea`.

**F1 (Medium, reproduced): the reader followed directory links.** `read()` listed `epoch.join("history")` by path, so a link at `history/`, or at a directory above it, was followed. The review put a junction at `history/` that targets an empty directory, and `read` returned `Ok([])` while the registration was still retained. On Linux `read_dir` follows a symlink the same way. `read_record`'s `O_NOFOLLOW` guards only a record's own name.
- Before anything is listed, the reader now walks from the root above `<fp>` through `<fp>`, the epoch directory and `history/`. A link or reparse point at any of them is `Invalid("attempt history path is linked")`. The root's own ancestors are trusted, as the root's validation trusts them (decision 11).
- On Linux the walk is handle-relative. Each directory is opened `O_NOFOLLOW | O_DIRECTORY | O_CLOEXEC` through `/proc/self/fd/<the directory above>/<name>`, which is the seed custody's pattern, so no name is resolved again after its check. `history/` is then listed, and its records opened, through its own handle (`/proc/self/fd/<history>`). There is no new `unsafe`.
- Off Linux, where only test builds validate a root (decision 11), each directory's own metadata is checked with `symlink_metadata` and `reader::linked` before the history is listed by path. `reader::linked` is now `pub(super)`: it is the `0x400` reparse attribute on Windows, and a symlink everywhere. The race between that check and the listing is accepted there.
- An absent directory is `Missing` only inside a directory that resolves. Otherwise it is `Unreadable`, so on Linux an absent `/proc` never reads as an absent history.

**F2 (Low, wording): the claim request is write-ahead.** With a request, the CAS may have been sent. A request without a receipt is unresolved: it proves neither that the CAS was sent nor that it was not, so a consumer such as lane S corroborates with the authority and the attempt's receipt and never infers. This is reworded in history.rs (the module doc, `Registered`, `request_claim` and `read`), in disposable.rs's comment at the call, and in this document's frozen reader and C2c step 3.

**F3 (Low, runbook).** HA-ACA.md's `writer_authority_unavailable` row now separates the two failures:
- a registration failure comes before the intent;
- an allocation failure comes before any restore work, but may leave the intent or a quarantined attempt directory, because `Attempt::allocate` writes the intent before the directory (section 9, steps 3 and 4).

Either releases the restore reservation once.

**Consumer note for lane V** (the review's "Consumer fit"). `read(epoch)` is one point-in-time listing of one accessible epoch. It is not a closed roster: a concurrent start may register after it, and an inaccessible volume's history cannot be read at all. The frozen reader now says so. Closure is producer 1's job, in the design note to the coordinator.

**Tests** (`image/history/tests.rs`, now 12):
- New: `a_linked_history_epoch_or_fingerprint_directory_is_never_read`. It uses symlinks on Unix and junctions on Windows, which need no privilege. Its cases:
  - `history/` linked to an empty directory (the review's repro);
  - `history/` linked to the retained records;
  - the epoch directory, `<fp>` and the root, each moved aside and linked back under its own name.

  After each link is removed, the same history reads whole again.
- `an_absent_or_unreadable_history_is_never_an_empty_roster` gains the `Missing`/`Unreadable` rule: a root absent inside a directory that exists is `Missing`, and a root inside an absent directory is `Unreadable`.

Red: the unfixed reader, with the new test, on Windows (junction) and on Linux (symlink):

```text
assertion `left == right` failed: a linked empty history
  left: Ok([])
 right: Err(Invalid("attempt history path is linked"))
```

Green: the history module's tests pass (10 on Windows, 12 on Linux).

### Mutants (review `5f67da02` F1)

Single-edit mutants of `history.rs`, each in a fresh copy outside the checkout, selector `--features server --lib -- server::writer_authority::image::history`. The Linux ones ran on WSL Ubuntu 24.04 with stable 1.99.1. The Windows ones exercise the non-Linux walk. All 6 are killed, and every log shows the copy being compiled.

| ID | Platform | Mutation | Killed by |
|---|---|---|---|
| MF1-1 | Linux | the walk follows links: `O_NOFOLLOW` is dropped from the component open | `a_linked_history_epoch_or_fingerprint_directory_is_never_read`: "a linked empty history", `left: Ok([])`, the review's repro |
| MF1-2 | Linux | the root is opened through a link (`File::open`) | `a_linked_history_epoch_or_fingerprint_directory_is_never_read` (the linked root) and `an_absent_or_unreadable_history_is_never_an_empty_roster` |
| MF1-4 | Windows | the component check is dropped: the coordinator's "drop the component check", off Linux | `a_linked_history_epoch_or_fingerprint_directory_is_never_read` ("a linked empty history") and `an_absent_or_unreadable_history_is_never_an_empty_roster` |
| MF1-5 | Windows | off Linux, `reader::linked` is not consulted | `a_linked_history_epoch_or_fingerprint_directory_is_never_read`, by classification only: the junction is then refused as `Unreadable`, because `is_dir` is false for it |
| MF1-6 | Linux | an absent directory is `Missing` even where the directory above cannot be resolved | `an_absent_or_unreadable_history_is_never_an_empty_roster`: `Missing` for a root inside an absent directory |
| MF1-6w | Windows | the same, off Linux | the same |

**Agent decisions, for confirmation:**
- 22. The walk starts at the root, so a linked root is refused too. This matches the root's own `O_NOFOLLOW` validation (decision 11).
- 23. An absent directory is `Missing` only inside a directory that resolves. Otherwise it is `Unreadable`, so a NotFound from an unresolvable `/proc` is never evidence of an absent history.
- 24. Off Linux, the walk checks and then lists by path, accepting the residual race there. Only test builds validate a root off Linux (decision 11).

## The installation ID's early refusal (S7a finding 1, coordinator ruling)

S7a found that only the archive runtime enforced its installation-ID format, and only late. `Runtime::seed_installation` refuses an ID that is not exactly 16 lowercase hexadecimal characters (409 `archive_policy_invalid`), but a disposable writer reaches it only after its claim. `authority init` and `seed-publish` accepted any ID the authority record allows. So a disposable record or seed could be created that no archive-backed writer could ever start.

Under the ruling:
- **One predicate.** `backup_policy::valid_installation` is now `pub(super)`, and its refusal text is the const `INVALID_INSTALLATION`, which `seed_installation` itself uses (`d69e4da6`, no behaviour change). Nothing copies either.
- **`authority init --writer-profile disposable-v1`** refuses any other ID before it reads the target: `invalid_arguments: installation-id must be 16 lowercase hexadecimal characters; usage: …`. The value is never echoed. Legacy `init`, with or without `--writer-profile legacy`, keeps the general ID rule.
- **A disposable writer's start** refuses a record that holds such an ID inside `check_profile`, for `DisposableV1` only.
  - The refusal is `archive_policy_invalid: installation-id must be 16 lowercase hexadecimal characters`, the runtime's own code and text (409).
  - The check runs after the one authority read and before the attempt's first effect, so nothing of the attempt is created and nothing is claimed.
  - It sits in an existing pinned `?` exit of `prepare_image`, so S8-03's guard is unchanged: `s8-scenarios.test.ps1` on `d764bd59` passes 584 checks on pwsh and on Windows PowerShell 5.1.
  - A legacy writer's `check_profile(record, None)` is unchanged (`d764bd59`).
- **`seed-publish`** refuses such an ID before its approval is read or anything is connected or written. It lands on the WP-B1 branch, where the command now lives (`seed_publication.rs`): `5d2a0e7b`, on `3f1b6c29` (the same predicate change) and WP-B1's landing commit `60f0956b`.
- **No claim CLI exists.** `prepare-transfer` (test and fault-barrier builds only) moves an existing record to its next epoch and claims nothing.

Not changed:
- `tenant_provisioning::establish_authority` also creates profiled records, but it has no production caller today. That file is not S2's.
- The S8 evidence parsers' `installation-1` fixtures are parser-only and never reach a binary.

Tests (red first):

| Test | Red, before the checks (Windows) | Green |
|---|---|---|
| `server_writer_authority_cli::a_disposable_init_refuses_an_installation_id_its_archive_cannot_seed`: seven non-conforming IDs (including `""` and a never-echoed secret) refuse with the exact text; a conforming ID, and `installation` on legacy (default and explicit), reach the target | the disposable init reached the target: `"do-not-echo-this-secret": invalid_target: the authority target could not be read consistently` (7 passed, 1 failed) | 8/8 |
| `flow::refusals_of_the_observation_register_nothing_and_write_nothing`, new case: a record with `installation` refuses `archive_policy_invalid`, after one authority read, with nothing written or reserved, and its text equals `Runtime::seed_installation`'s own refusal | the start went on to the restore: "a refused writer read the base set" | passes |
| `seed_publication::tests::an_installation_id_no_archive_runtime_can_seed_refuses_before_connect` (WP-B1 branch): the same seven IDs, with and without the approval pair, refuse before the target is connected | the publication reached the target (10 passed, 1 failed) | passes; with `tenant_provisioning::seed`, 175/0 |

Fixtures that gave a disposable record or seed a non-conforming ID now use `fedcba9876543210`:
- `authority_init_writes_the_requested_profile_and_show_names_it`'s disposable init;
- `a_restored_base_of_another_scope_is_refused_and_quarantined`'s other installation, so that start still reaches the restore;
- the `Seeding` fixture of the seed-publish and seed→transfer→start tests, with the same edit on both branches;
- the fresh-install base-missing case;
- the CR-S5-S2b binary test's init;
- `server_cli`'s seed-publish refusals (WP-B1 branch).

Their legacy cases keep `installation`.

Green on Windows (`server ha-fault-barriers`): the `server::writer_authority`, `tenant_provisioning`, `backup_policy`, `cloud_backup`, `image_quarantine`, `writer_admission` and `failover` selectors pass 1487/0/2.

The commits were first written as `06da758b` and `68e02948` on the C2c head `2bd4c4ea`, and as `50247b04` on the earlier WP-B1 review head. They were rebased unchanged:
- `d764bd59`'s code and test files are byte-identical to `68e02948`'s;
- `5d2a0e7b`'s `seed_publication.rs`, its tests and `backup_policy.rs` are byte-identical to `50247b04`'s.

The mutants and the Windows runs above ran on those pre-rebase trees.

### Mutants (installation-ID refusal, Windows)

Single-edit mutants, each in a fresh copy outside the checkout. Every log shows the copy being rebuilt. IM1, IM2 and IM4 to IM7 ran on `d29f448f`, whose `src/` is identical to `68e02948`'s. IM3 ran on `5e2b0b14`, whose `src/` equals `50247b04`'s except one `server_cli` fixture. All 7 are killed.

| ID | Site | Mutation | Killed by |
|---|---|---|---|
| IM1 | `authority init` | the check is bypassed | `a_disposable_init_refuses_an_installation_id_its_archive_cannot_seed` (7 passed, 1 failed) |
| IM4 | `authority init` | the check refuses legacy targets too | the same |
| IM7 | `authority init` | the refusal has another text | the same |
| IM2 | the start (`check_profile`) | the check is bypassed | `flow::refusals_of_the_observation_register_nothing_and_write_nothing` |
| IM5 | the start (`check_profile`) | the check refuses legacy writers too | ten legacy writer authority tests, among them `fresh_authority_is_claimed_once_and_output_redacts_writer` and `claim_cas_conflict_does_not_retry` |
| IM6 | the start (`check_profile`) | the refusal has another code | `flow::refusals_of_the_observation_register_nothing_and_write_nothing` |
| IM3 | `seed-publish` | the check is bypassed | `seed_publication::tests::an_installation_id_no_archive_runtime_can_seed_refuses_before_connect` |

## Validation (installation-ID refusal)

The pre-rebase lane on `68e02948` ran on WSL Ubuntu 24.04 with stable 1.99.1, as root (euid 0, umask 0022):
- `cargo fmt --all -- --check`: 0.
- `cargo clippy --locked --workspace --all-targets --all-features -- -D warnings`: 0.
- `cargo test --locked --features server --lib --no-fail-fast`: 3756 passed, 0 failed, 10 ignored.
- With `ha-fault-barriers`, the `writer_authority`, `image_quarantine`, `cloud_backup` and `backup_policy` selectors: 465 passed, 0 failed, 2 ignored.
- `server_writer_authority_cli` 8/0; `server_cli` 36/0, and 38/0 with `ha-fault-barriers`.
- On a private Azurite: `authority_bootstrap_azurite` 2/0; `ha_disposable_writer_azurite` 74/0.
- `python tests/api_reference.py`: OK, 952 public API items.

**The landing line.** HA moved to batch 42 (`d1245302`), which contains C2c F1–F3 (`4aeeb805`) and WP-B1's landing commit (`60f0956b`). The two halves are now one linear line on `d1245302`:
- `91f13a75`: the shared predicate, first `d69e4da6`. The WP-B1 half's `3f1b6c29` had the same patch ID and is dropped.
- `93a0cf25`: the `authority init` and start refusals, first `d764bd59`.
- `ec70f5d7`: the record above, first `1e006735`.
- `e5442081`: the seed-publish refusal, first `5d2a0e7b`, minus the `Seeding` fixture hunk that `93a0cf25` already carries.

Every commit's patch ID equals its original's, except `e5442081`'s, as described. `e5442081`'s tree equals HA `d1245302` merged with `1e006735` and `5d2a0e7b`. Decision 25 still holds for where the code lives: the seed-publish refusal is in WP-B1's `seed_publication.rs`.

Validation on WSL Ubuntu 24.04, stable 1.99.1, as root (umask 0022), with every file of the extracted tree touched:

| Check | `1e006735` (the S2 half on `4aeeb805`) | `e5442081` (both halves on `d1245302`) |
|---|---|---|
| `cargo fmt --all -- --check` | 0 | 0 |
| `cargo clippy --locked --workspace --all-targets --all-features -- -D warnings` | 0 | 0 |
| `--features server --lib` | 3777 passed, 0 failed, 10 ignored | 3893 passed, 0 failed, 13 ignored |
| `--features "server ha-fault-barriers" --lib` | 468/0/2 (the `writer_authority`, `image_quarantine`, `cloud_backup` and `backup_policy` selectors) | 3897/0/13 (the whole library) |
| `server_writer_authority_cli` | 8/0 | 8/0 |
| `server_cli`, then with `ha-fault-barriers` | 36/0, 38/0 | 36/0, 38/0 |
| `authority_bootstrap_azurite` (private Azurite 3.38.0) | 2/0 | 2/0 |
| `ha_disposable_writer_azurite` (S7a's harness) | 77/0 | 80/0 |
| `python tests/api_reference.py` | OK, 952 items | OK, 952 items |
| `python tests/graph_build_boundary.py`, in a clean detached worktree on Windows | OK (and OK on `5d2a0e7b`) | OK |
| S8-03's guard, on pwsh and Windows PowerShell 5.1 | 584 checks (on `d764bd59`) | 584 checks |

On `e5442081`, the barrier run covers the whole library. So every test that batch 42 added (lanes R, K2 and V, and the membership scaffold) runs against the start-side refusal, and none of them builds a disposable record with a non-conforming ID. A lane on `5d2a0e7b` alone was stopped at its start, because `e5442081`'s lane supersedes it.

Agent decisions, for confirmation:
- 25. The ruling's seed-publish site is implemented on the WP-B1 branch, not on the pre-WP-B1 command. This avoids a conflict between the two branches. Both carry the same `backup_policy.rs` change, which merges cleanly.
- 26. Fixtures whose disposable records or inits used non-conforming IDs now use 16-hex IDs. Their legacy cases keep `installation`, which proves the legacy rule unchanged.

## C1″ F3, F10 and F11: orphaned charges and the operator path

The coordinator's C1 status for C2 (2026-12-03) left C2 three operational items from the C1″ review (`dd009-s6-slice-c1-capacity.md`, "Operational requirements and open items"). C2 carries them in `docs/HA-ACA.md`'s refusal rows, and records them here.

- **F3 (coordinator ruling R8): strict volume identity.**
  - The identity (`st_dev`, `st_ino`, `f_fsid`) is strict across remounts and reboots.
  - Once it changes, every volume operation refuses `Invalid("volume identity")`, and no retry clears it.
  - The operator path is a new, empty writer image volume. On ACA that means a new replica, and so a new EmptyDir.
  - Nothing under `capacity-v1` is edited or re-created to get past the refusal.
  - The `writer_image_root_unverified` and `writer_attempt_work_unavailable` rows carry this.
- **F10 (coordinator ruling): a generator requirement under 24(d).**
  - The capacity file's overhead H covers the ledger plus one temporary copy: at most 2 × `MAX_LEDGER_BYTES` = 2 MiB.
  - The coordinator routed it to the CI child's generator.
  - The `writer_image_space_insufficient` row's sizing names the 2 MiB.
- **F11 (left to C2): orphaned charges and leftover temporary files.**
  - Most of it is already decided. Decision 24(j)'s conservative rule applies, as the coordinator's ruling on review F1 put it (section "Pool review `852b99d6` of part 1"): crashes and ambiguous outcomes keep the charge, and recovery is a new volume.
  - **Only two cases return a charge, each exactly once:**
    - a start whose own history registration or allocation fails releases its reservation, before any restore work (review F1 for the allocation, agent decision 17 for the registration);
    - a restored attempt releases its whole reservation before it serves.
  - **Every other failure keeps its charge under its nonce:** a crash, a reservation whose answer was lost, and a failed or interrupted restore. A later start reserves beside that charge and never reclaims it.
  - **Leftover temporary files stay.** Each interrupted ledger write can leave a `ledger.json.<16 hex>.tmp` of at most `MAX_LEDGER_BYTES`. It is never deleted, and it counts in U (approved decision 1 of the slice C split). Nothing under `capacity-v1` is deleted.
  - **Tests:**
    - C2: `a_restored_attempt_releases_its_charge_and_a_failed_one_keeps_it`, `review_allocation_failure_does_not_leak_unused_restore_reservations`, `a_short_volume_at_the_download_quarantines_the_attempt_before_any_payload` and `a_restored_base_of_another_scope_is_refused_and_quarantined`;
    - C1: `walk_includes_subtrees_temporary_files_and_deduplicates_hardlinks`, where temporary files count in U.
  - The question still open was whether C2 reclaims a dead attempt's charge by its owner nonce once the attempt is proven dead. Agent decision 27 closes it.
- **LM6 (C1′'s Linux survivor): killed by C1″, so C2 adds no test for it.** It was replayed on Linux at HA `a3e5861c` (WSL, rustc 1.99.1):
  - the capacity module passes 36 pristine, including its five Linux-only tests;
  - with a native walk error counted as zero usage, it fails exactly `native_walk_errors_are_never_counted_as_zero`.
  - C2's half is already covered: an unmeasurable volume refuses 507 with no write (the "unmeasurable" case of `the_restore_reservation_precedes_the_attempt_and_admits_equality`).

**Agent decisions, for confirmation:**
- 27. C2 builds no reclamation of a dead attempt's charge in this delivery. 24(j)'s rule stands: the charge stays, and the operator replaces the volume.
  - **Why: nothing on the volume proves an attempt dead.** An attempt holds no lock on the volume for its life: `ledger.lock` is held only for each ledger operation. So an attempt that will never run again looks the same as one whose process is hung. Freeing a charge on a wrong proof would let a live restore exceed C, which is the overcommit 24(d) forbids. Keeping the charge costs only availability, and the remedy is clear.
  - **The consequence, accepted: a crash loop fills the volume.** ACA keeps a replica's EmptyDir when a container restarts ("If a container in a replica restarts, the files in the volume remain", Azure Container Apps storage mounts). So a crash loop in one replica keeps every dead attempt's charge, until starts refuse 507 `writer_image_space_insufficient`. The operator then replaces the replica, which brings a new EmptyDir. The rows already say so:
    - the 507 row, the `writer_image_capacity_invalid` row and the `writer_attempt_work_unavailable` row;
    - the spool paragraph, which says a dead attempt's files are never touched.
  - **Later design:** reclaiming by owner nonce needs a liveness proof, for example a lock held for the attempt's life. That comes after S8, beside producer 4's classification of dead attempts.

## C1″ review ruling 6: a full capacity ledger is 503, not 507

S3's review of C1″, ruling 6 (coordinator, 2026-12-03), was assigned to C2: a ledger write over `MAX_LEDGER_BYTES` refuses `Invalid("capacity ledger full")`, which maps to 503, instead of `Capacity` (507). The PRD and `dd009-s3-admission.md` already recorded the ruling, but it never landed in code.

What happened before this fix:
- C1's `write_ledger` still answered `Capacity`.
- So a start whose reservation would pass the bound refused 507 `writer_image_space_insufficient` ("no reservable space").
- That code's runbook action is to grow or free the volume, which cannot clear a full ledger.

The fix:
- **C1** (`capacity.rs`, `write_ledger`): the over-bound write refuses `Invalid("capacity ledger full")` before any file is written. The constant is unchanged (1 MiB).
- **Startup** (`image::capacity_refusal`): an explicit arm maps it to 503 `writer_attempt_work_unavailable`. Without that arm, the generic `Invalid` arm would answer 409 `writer_image_root_unverified` ("the ledger is unproven"), which is not the cause.
- **The work port** (`cloud_backup::work::refusal`) already maps every answer but `Capacity` to 503, so it needs no change.
- **Runbook:** `docs/HA-ACA.md`'s 503 row now names a full ledger at a start as a cause that no retry clears. Its remedy for such causes, a new volume, applies.

Tests:
- `oversized_ledger_write_is_refused_before_any_file_is_written` (C1) now expects `Invalid("capacity ledger full")`.
- `a_full_capacity_ledger_refuses_the_reservation_with_503` (new, nonces 0xd8 and 0xd9):
  - a failed restore leaves one real charge;
  - copies of it, of one byte and one inode each, fill the ledger until one more charge would pass the bound;
  - the next start refuses 503 before its attempt, and nothing under the root changes.
- `a_release_that_finds_its_record_gone_quarantines_the_restored_attempt` (new, nonce 0xda): agent decision 28, below.

**Red,** on `9649e679` (the two tests alone; Linux, WSL, rustc 1.99.1): `0 passed; 2 failed`. C1's test got `Err(Capacity)`. The start refused `writer_image_space_insufficient: the image volume has no reservable space to reserve the restore's peak`.

**Green,** on `b6a85143`: the two tests pass 2/0, and the capacity and disposable modules pass 97/0.

**Mutants** (Linux; each compiled from the pristine tree, then restored). All are killed:

| Mutant | Edit | Killed by |
|---|---|---|
| FL1 | `write_ledger` answers `Capacity` again (the red state) | both tests |
| FL2 | the startup arm never matches, so the generic `Invalid` arm answers 409 | the start test |
| FL3 | the startup arm answers 507 | the start test |
| FL4 | a restore release that finds its record gone counts as done | the release test |

**Validation,** on the merged head `54417705` (HA `8c38424b`, batch 50, plus this branch):
- Linux (WSL, rustc 1.99.1):
  - `cargo fmt --all -- --check`: clean;
  - the whole library with `server ha-fault-barriers`: 4077 passed, 0 failed, 13 ignored;
  - the whole library with `server`: 4073 passed, 0 failed, 13 ignored;
  - `cargo clippy --locked --workspace --all-targets --all-features -- -D warnings`: clean.
- Windows, in a detached worktree of `54417705`:
  - S8-03's guard: 597 checks pass on pwsh and on Windows PowerShell 5.1;
  - `python tests/api_reference.py`: OK, 952 items;
  - `python tests/graph_build_boundary.py`: OK.

**Agent decisions, for confirmation:**
- 28. At a start, a restore release that finds its record gone (`Missing`) answers 409 `writer_image_root_unverified`, and the attempt is quarantined at `restored`. It does not answer 503.
  - Ruling 5 makes it an error, never success (`dd009-s3-admission.md`), though the coordinator's ruling message also said 503.
  - This start created the record, and nothing in C2 removes it except this one release. So its absence means the ledger was changed outside C2: the ledger is unproven, and 503's "start again" would never clear it.
  - On a running writer's port, a settle that finds its record gone is a failed settle. It is logged (`writer_attempt_work_unsettled`), and the spool is never offered for reclamation (`backup_policy.rs`).

## C1″ LR6b: the identity check after the ledger lock

The coordinator's Linux run of C1″ (2026-12-03) found mutant LR6b surviving. It replaces `Volume::locked`'s second identity check, the one after `check_lock_path`, with `if false {`, and all 36 capacity tests still passed. That check is not redundant:
1. A reserve passes the first identity check and waits in `lock()`.
2. The root path is made to name another directory that holds the same `capacity-v1` directory. The lock file is the same inode, so `check_lock_path` (LR6a's guard) passes.
3. Without the second check the reserve proceeds: `read_ledger` still finds its volume ID, and `write_ledger` writes into the moved ledger.

The identity both checks compare is the root directory's (device, inode, `f_fsid`), taken by `Volume::open_path`. `volume.json` is read only by `open_path`, so rewriting it reaches neither check. The test therefore replaces the root directory itself.

**Test** (Linux, `capacity/tests.rs`): `a_root_replaced_while_a_reserve_waits_for_the_lock_is_refused_after_locking`.
- The test holds the ledger lock and starts a reserve on another thread.
- Once that thread waits for the lock, the test swaps the root as above and releases the lock.
- The reserve must refuse `Invalid("volume identity")`, and the ledger's bytes must be unchanged.

**Seam:** in its wait branch, `lock()` calls `tests::waiting_for_lock()`, under `#[cfg(test)]` only, which records the waiting thread. The swap happens only after the reserve is recorded as waiting, so no sleep decides the outcome. Default and `ha-fault-barriers` builds are unchanged.

**Evidence** on `fb0dd51e` (Linux, WSL, rustc 1.99.1):
- the capacity module: 37 passed, 0 failed with `server`, and 37/0 with `server ha-fault-barriers`;
- the new test alone, 30 runs: 30 passed;
- **LR6b, KILLED.** The edit is the coordinator's (`c1pp-wsl.py`'s pattern), applied at `capacity.rs:570`. Result: 36 passed, 1 failed, and only the new test fails. The reserve returned `Ok(Reservation { .. })` where `Err(Invalid("volume identity"))` was required. The source was restored and compared with `cmp`.
- `cargo clippy --locked --workspace --all-targets --all-features -- -D warnings`: clean; `cargo fmt --all -- --check`: clean;
- the whole library with `server`: 4074 passed, 0 failed, 13 ignored;
- Windows: clippy with all features and all targets is clean; the capacity module passes 30/0 (the new test is Linux-only).

**The name.** `dd009-s2-c2-split.md` listed an "LR6b" under C2d as an agent reading, because no document defined it then. That reading became the two-start boundary test `two_starts_at_the_capacity_boundary_reserve_the_restore_once`, which stays as boundary coverage. The C1″ message that defines LR6b as this mutant arrived later.
