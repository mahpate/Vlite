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
- **Decision 3's conditions.** `image::is_full` recognizes a full volume from the io error while it exists: kind `StorageFull`, or a raw code in `FULL_CODES` (`ENOSPC` and `EDQUOT` on Unix, 112 and 39 on Windows). `io_refusal` uses it. `full_volume` matches text, with the same codes, only for the download and replay errors, which cross a string boundary. The test pins each code (`EDQUOT` is 122 on Linux and 69 on macOS), and an unrecognized error still refuses, as `writer_authority_unavailable`.
- **The `inject-storage-full` seam** (decision 22(b)). The disposable restore registers its attempt nonce and staging directory before its announcement, and closes the registration when the restore ends, which removes an unspent injection. `inject::arm_attempt` arms by nonce. It refuses an unregistered attempt (`storage_full_mismatch`), an ended restore (`storage_full_late`), a phase already armed (`storage_full_conflict`) and occurrence 0 (`storage_full_invalid`). A fired injection is spent and reports its consumption through a callback, outside the seam's locks. The authenticated, one-shot, journaled control command that calls it belongs to the pool-owned `barrier/control*.rs`; its snippet went to the coordinator.
- **S7 hook items 1, 2 and 4** (`ha-fault-barriers` builds). The binary starts the control channel (`start_ha_control`) right after reading its configuration, before any authority, listener or file, and holds at `go`. The authority monitor parks at its park point before each recheck; a control failure ends the monitor with `ha_control_failed`, which the binary takes as its stop path. The shutdown parks before the drain; a control failure still stops the listeners, and the process exits with the error.
- **S3's `open_attempt` CR** (decision 24 addendum). `claim_steps` returns the `AttemptIdentity` its fence was built with, and the claim hands it to the service (`Service::with_writer_attempt`). `admin::configured_service` opens a disposable writer's archive runtime through `Runtime::open_attempt` on the attempt's own `backup-state`; legacy writers keep `Runtime::open`. Retained state refuses the start with `writer_archive_state_not_fresh` and is kept. The code is 409 in `refusal_status` and its cross-check test, and has an HA-ACA runbook row.

Agent decisions (S2d), for confirmation:

1. `writer_archive_state_not_fresh` comes after the claim, because the runtime is configured after `with_writer_authority`. As in S2c decision 1, it does not quarantine: the process exits before any listener binds, and the next start refuses `writer_authority_claimed` until failover.
2. An attempt registers with the seam once; a second registration is a conflict, even after its restore ended. A failed registration is `internal_error`, which quarantines the attempt like any restore failure.
3. Request sites use the server's generated request ID, never a client-supplied one; a harness arms the next counter value.
4. Only an authorized mutation reaches `before-new-write-admission`, and only a successful mutation response reaches `after-final-authority-check-before-ack`.
5. A failed shutdown park stops the listeners and exits nonzero with the error. A failed monitor park ends the monitor with `ha_control_failed` and leaves the fence state unchanged.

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
| J6 | the restore registers only after its announcement: **survived**. In-process tests run with no control, so the announcement does not wait at a continue gate. Activating the process-global control in lib tests would gate every concurrent restore. S7 F01, which arms at the continue gate, covers it |
| O1 | a disposable runtime is opened by the legacy `open` |
| O2 | the claim does not hand its identity to the runtime |
| O3 | `writer_archive_state_not_fresh` has no status in `refusal_status` |
| E1 | the post-bind worker publishes nothing |
| E2 (Linux, binary tests) | the binary awaits a disposable writer's first baseline before binding: **survived**. No in-repo test starts a disposable binary end to end, since that needs a coordination store; S7 A01 covers it, as for S2c's B2 |
| H1 | the pre-bind placement of `after-claim-before-first-head` is removed |
| S1 (Linux) | the binary never starts the control |
| S2 (Linux) | the shutdown never parks |

The main Windows lanes (26 mutants in two lanes) ran on `a1412b91`'s tree. The follow-up lanes (G1 to G3, R9, O3 and J6) ran on the merged head `7240cc75`'s tree, with the group tests. Totals: 36 distinct single edits (F1 and F1L are one edit on two platforms), of which 34 are killed and two survive (E2 and J6, left to the S7 harness). Each lane first ran an unmutated baseline that passed, and no mutant hung past the harness's bound. On Linux, F3, S1 and S2 ran on the S2d tree before its last two edits: the test-only `Disarming` guard and the final form of the `Meter::admit` hunk. Their mutated lines and killing tests are unchanged at `a1412b91`. E2 and F1L ran on `01930594`.

## Validation (S2d, merged head `7240cc75` with HA `f99c4ad3`)

- `cargo fmt --all -- --check`: clean.
- `cargo +1.100.0 clippy --locked --workspace --all-targets --all-features -- -D warnings`: clean.
- `cargo +1.89.0 check --locked --workspace --all-targets --all-features` (MSRV, with CI's feature set): clean.
- `cargo test --locked --features server --lib --no-fail-fast`: Windows 3226 passed, 0 failed, 10 ignored; Linux 3284 passed, 0 failed, 10 ignored.
- `tests/server_cli.rs` 30 passed and `tests/server_writer_authority_cli.rs` 6 passed, on Windows and Linux. `tests/ha_control_startup.rs` 3 passed on Linux; it is Unix-only, and CI's Linux and macOS all-features runs include it.
- `python tests/api_reference.py`: OK, 952 public API items (unchanged; the binary's control hooks and `spawn_initial_archive_base` are `#[doc(hidden)]`).
- `python tests/graph_build_boundary.py` (in a detached worktree at `7240cc75`): OK, 10 tests. `ha-fault-barriers` stays test-only (D-S8-1).
- The same checks passed at `01930594`, with HA `2fe62062`: Windows full lib 3209 and Linux 3265, CLI 30 and 6, `graph_build_boundary` 10 in a detached worktree.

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
