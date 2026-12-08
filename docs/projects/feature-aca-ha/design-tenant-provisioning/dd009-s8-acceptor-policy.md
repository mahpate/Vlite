# DD-009 S8 acceptor policy, v1

**Status:** approved. The CI child drafted it, as decision 41 ruling 4 assigns, with P1's placeholders for the run actor and the capacity record, so the draft couldn't authorize anything. The coordinator approved it on the user's behalf in HA batch 73 by landing `approved` bytes on HA: that landing is the approval ("The approval", under Executed evidence). The approval passes no gate: production C4 and D9 stay NOT PASSED.

[`s8-acceptor-policy.json`](../../../../src/server/tenant_provisioning/d9_readers/s8-acceptor-policy.json) is D9's acceptor policy, W1b `vlite.s8-acceptor-policy/1` ([`dd009-d9-v1.md`](dd009-d9-v1.md), section 2). `vlite-server` compiles it in and parses it (P1, `d9_readers/policy.rs`). D9 requires the candidate's retained `acceptor_policy` to equal the compiled bytes exactly, and only an `approved` policy authorizes. `deploy/azure-container-apps/ha/s8-acceptor-policy.ps1` derives it from the checkout, and its suite holds the committed bytes to that derivation.

## Bytes

The file is `C(policy)` in the restricted profile ([`dd009-s8-c4-evidence.md`](dd009-s8-c4-evidence.md), "Canonical bytes and types"): printable ASCII, keys sorted ordinally, no whitespace, no BOM and no line ending at all, at most 64 KiB. These are also the bytes P1's parser requires: `serde_json`'s sorted output. The approved policy is 39,659 bytes, with SHA-256 `f68743c36ec87ef59088c2d977a10c1250c0fb0a10f1ff20e7ec766f7d2bff94`; the draft before it was 39,656 bytes (`a61e985a…`).

## Fields

| Field | Source |
|---|---|
| `schema`, `domain`, `repository`, `acceptor`, `controls`, `locators` | Decision 41's frozen values, which P1's parser requires exactly. `controls` and `locators` are relative to the evidence prefix, which is empty for S8. |
| `resource_group_id` | The harness's S8 resource group, in P1's form: `/subscriptions/<lowercase GUID>/resourcegroups/<lowercase name>`. |
| `run_actor` | An approval input. `directory_id` is the run actor's Entra directory. `object_id_sha256` is the SHA-256 of the lowercase object ID's ASCII (decision 41, option (b)), so the object ID itself is never committed. A draft carries the all-zero GUID and hash. |
| `capacity.approved_records` | An approval input: the approved capacity records' SHA-256s, sorted and unique. A draft carries one all-zero hash. |
| `s7` | The `ha-azurite` job of `.github/workflows/ci.yml`, and S7a's required cases (decision 41 section 1.7): 117 at HA batch 52, and 121 since E7 item 9 added its four D2 lib tests (`dd009-e7-integrated.md` §2). They come from four sources: <ul><li>the `EXPECTED_TESTS` registries of `ha_disposable_writer_azurite` (97) and `ha_disposable_writer_admission` (15);</li><li>the `#[test]` functions of `authority_bootstrap_azurite` (2), which has no registry;</li><li>ci.yml's `HA_AZURITE_LIB_TESTS`, as target `lib` (7).</li></ul> Each of the three targets must be in `HA_AZURITE_TARGETS`. |
| `capabilities` | In decision 41's order. <ul><li>`s2-c` (S2): S2's 134 named cases ([`dd009-s2-d9-readers.md`](dd009-s2-d9-readers.md), appendix, and J18-J20 of [`dd009-s2-c2-split.md`](dd009-s2-c2-split.md) since HA batch 59), 133 `lib` cases and `server_writer_authority_cli`'s capacity-file precheck, each checked against a `#[test]` function in source, with S2's five residuals. 13 `lib` cases are behind `cfg` gates (`unix`, `target_os = "linux"`, `any(unix, windows)`, `any(target_os = "linux", feature = "ha-fault-barriers")`) that hold on `ha-s2-c`'s runner; the capability's `cfgs` allowlist names each gate's exact line.</li><li>`s3-b2` (S3): every `#[test]` function of the two test modules that `backup_policy.rs` mounts (32), with S3's two residuals.</li><li>`cr-s4-1` (S5): S5's 21 named cases, each checked against a `#[test]` function in source, with S5's five residuals.</li></ul> Their jobs, `ha-s2-c`, `ha-s3-b2` and `ha-cr-s4-1`, are B-CI's. Each residual starts with the identifier S3's `prerequisite` reader names it by. |

Every case list is sorted ordinally by target, then case. P1's parser requires that strictly ascending order.

## How it is held

- **In CI.** `s8-acceptor-policy.test.ps1` regenerates the policy from the checkout, with the committed file's own status and approval inputs, and requires the committed bytes exactly. So a change to a source list regenerates the policy in the same commit: a registry, the bootstrap target's tests, ci.yml's named lib tests or a mounted `s3-b2` module.
  - The suite also pins the lists' SHA-256s to the owners': S7a's `d54c85a3…` (121 cases), S2's `a4ba1c59…` (134), S3's `2a7d5d05…` (32) and S5's `138afb87…` (21). So no list changes silently. S7a's pin was `b3bf02db…` (117) until E7 item 9's commit grew it to 121, deliberately, by the coordinator's ruling. S2's was `9da2b95b…` (131) until S2's journal bound tests J18-J20 joined it at HA batch 59, by the coordinator's ruling; that regeneration carries S7a's 121 too.
  - Run `pwsh -File deploy/azure-container-apps/ha/s8-acceptor-policy.test.ps1 -WritePolicy`. It writes `Get-VLiteS8AcceptorPolicyRewrite`'s bytes: every derived section from the checkout, with the committed file's own status and approval inputs, so a regeneration never turns the approved policy back into a draft, and a draft stays the draft. It refuses an unreadable committed file instead of writing a fresh draft over it. CI runs the suite under pwsh and Windows PowerShell 5.1.
- **Approval.** `New-VLiteS8AcceptorPolicy -Status approved -RunActor (ConvertTo-VLiteS8AcceptorRunActor <directory ID> <object ID>) -CapacityRecords <hashes>` refuses a placeholder run actor, record or case, and a job that isn't in ci.yml.
- **In the product.** P1's parser refuses everything else: an unknown or duplicate field, non-canonical bytes, an unordered list, and a constant that differs.

## What the derivation refuses

- a registry whose declared length isn't its entry count, or a second registry in the file;
- in a target's file or a mounted module, a `#[test]` that is gated by `cfg` or isn't a top-level plain function's: nested in a module, on the function's line, or separated from its `fn` by a comment;
- a target missing from `HA_AZURITE_TARGETS`, or a missing or malformed `HA_AZURITE_LIB_TESTS`;
- a duplicate case;
- a test module that isn't mounted exactly once as `#[cfg(test)] #[path = "<file>"] mod <name>;`, or that has no test;
- a named case with no plain `#[test]` function in its module's files that is ungated, or gated only by lines its capability's `cfgs` allowlist names exactly. Only a `lib` case may be gated: a target's file is scanned strictly;
- an allowlist entry that isn't a single `#[cfg(...)]` line, or an allowlist on a capability whose cases aren't named;
- a source that is missing or isn't UTF-8.

## The required-case jobs (B-CI)

`ha-s2-c`, `ha-s3-b2` and `ha-cr-s4-1` in `.github/workflows/ci.yml` each run `deploy/azure-container-apps/ha/s8-required-cases.py --kind <kind>`, which takes the kind's cases from this file.
- **One cargo invocation per target, with libtest, never Nextest.** It is `cargo test --locked --color never --features <features> --lib` for `lib` and `--test <target>` otherwise, each with `-- --exact` and the target's cases in ordinal order. The features are `server`, and `server,ha-fault-barriers` for `s2-c`: S2 runs its start tests in fault-barrier builds, and one set serves both its targets. It runs inside the log section W2 reads, `::group::lib (<n> named tests)` or `::group::<target>`, closed by `::endgroup::`.
- **A target passes only if:**
  - cargo exits 0;
  - its single `test result:` line is `ok` with exactly n passed and none failed or ignored;
  - its `test <case> ... ok` lines are exactly the required cases, each once;
  - exactly one test executable ran.

  A path that matches nothing runs nothing, so a renamed, moved or ignored case fails the job.
- **Stderr is kept apart.** Cargo's stdout and stderr have pipes of their own. Stdout, libtest's, is echoed inside the section as it arrives. Stderr follows the section in a group of its own, `<section> (stderr)`, with workflow commands stopped under a fresh token, so nothing in it can open, close or forge a section. The executable is read from stderr, where cargo names it, and the outcomes and the result only from stdout.
  - Why: with `--test-threads=1`, libtest prints `test <case> ... ` before the case runs. A test that writes straight to stderr meanwhile lands inside that line, before its `ok`. Examples are the server's JSON events (`src/server/logs.rs:142`) and the S7 fixture's and guard's notes.
  - Batch 55's ha-azurite log (job 145415219767) has 5 of S7's 117 required cases corrupted that way, so W2 would have refused it.
- **Stderr is uncoloured.** The executable is read from cargo's plain `Running` line only. The toolchain action exports `CARGO_TERM_COLOR=always` when it is unset, so the runner passes `--color never`, as `ha-azurite`'s two cargo runs do.
  - Why: in batch 57's run (47454456182, cargo 1.100.1), `ha-s3-b2` and `ha-cr-s4-1` passed every case but found no executable in `<ESC>[1m<ESC>[92m     Running<ESC>[0m unittests src/lib.rs (target/debug/build/vlite/<hash>/out/vlite-<hash>)`.
  - A coloured line still names no executable, so the target fails rather than passing unhashed.
- **Provenance.** Inside the section it prints `tested-executable <target> sha256=<hex>`, the hash of the executable cargo ran. It writes a summary, `vlite.s8-required-cases-run/1`: the policy's SHA-256, each target's cases, outcomes and executable hashes, and the result. A successful run uploads it as `<job>-result`.
- **It refuses before running anything** (exit 2):
  - a kind outside decision 41's three, or a kind without exactly one entry;
  - no job or no cases;
  - a case that isn't exactly `{target, case}`, or is outside the grammar;
  - a repeated case, or the draft placeholder;
  - duplicate keys, a BOM, non-UTF-8 bytes, or more than 64 KiB.
- **Held by `tests/ci_workflows.py`.** Every kind whose cases aren't the placeholder must have exactly one job, named as here and listed in `CI required`. That job:
  - runs on ubuntu-24.04 with full-matrix routing and has no `name:`, so its name is W1b's;
  - runs the runner for its kind only, with no other cargo step and no Nextest;
  - shares the `ha-prerequisites` dependency cache;
  - retains its summary only on success.

  The jobs run on Linux because s3-b2's I/O spies watch with inotify and s2-c's capacity tests are Linux's (statvfs, Unix modes).
- **`ha-azurite` (S7).**
  - **Hash lines.** Each target's section ends with `tested-executable <target> sha256=<64 lowercase hex>`, written by `s8-required-cases.py --tested-executable <target> --log <target>.stderr`. That call hashes the one executable cargo's stderr names. This is W2's frozen line, and the verifier cross-checks it (the coordinator's ruling), so the log is the hashes' only source.
  - **Stderr.** Each cargo run, with `--color never`, sends its stderr to `<target>.stderr` (`lib.stderr` for the named lib tests), never into the `tee`'d stdout, and `print_stderr` prints it after the section in its own commands-stopped group.
  - **Record step.** After a successful run, `--kind s7 --logs <dir>` reads each S7 target's `<target>.log` (stdout) and `<target>.stderr`. It requires every W1b S7 case to be `ok`, and nothing failed or ignored. Other cases may run, as W2 allows.
  - **No second section.** The record step prints no section, because a second one would make W2 refuse the log.
  - **Upload.** The job uploads the summary as `ha-azurite-result`.
  - **Pins.** `tests/ci_workflows.py` holds:
    - the two hash calls, each reading its stderr file just before its `::endgroup::`;
    - `print_stderr` just after each `::endgroup::`;
    - no `2>&1 | tee`;
    - `--color never` on both cargo runs;
    - the record step and its upload, between the run step and the failure-only sanitizer.
- **W2's sources.** The run attempt, the job and its raw log are read from GitHub exactly as returned, by `s8-github-capture.ps1` ([`dd009-s8-github-capture.md`](dd009-s8-github-capture.md)). It isn't wired yet: the W2 producer composes it with the evidence store.

## Not in it

- **The cases' run-time proof.** B-CI's jobs run the required cases (above), and W2 (P3) checks each one is `ok` in the retained raw log. A named case's full module path is proved by its job's exact count: `--exact` with a path that matches nothing runs nothing.

## Executed evidence

The draft (pwsh 7.6 and Windows PowerShell 5.1, at HA batch 52 with decision 41's documents):
- **green:** 66 checks on both shells. The generator reproduces S7a's 117 cases byte for byte (12,071 bytes, `b3bf02db…`), S3's 32 and S5's 21, and all 21 of S5's cases resolve in source.
- **red first:** against a stub module whose functions throw, the suite fails on both shells.
- **mutants:** 26, W01-W26, each run in its own process on both shells by the suite's `-Mutants` mode: all are killed, and the comment-only control W00 survives. They:
  - drop a registry's length check or its uniqueness;
  - stop refusing a gated test, or an irregular one in a target's file;
  - drop the targets check or the lib-path grammar;
  - sort by culture instead of ordinally;
  - admit a duplicate case, a module mounted twice or a module with no test;
  - drop the named-case lookup, or the rule that a lib case is a server module's;
  - hash the object ID without lowercasing it;
  - drop approval's placeholder checks for the run actor, a case or a capacity record, or its job check;
  - leave the records unsorted or admit duplicates;
  - drop the 64 KiB bound or the committed-bytes comparison;
  - keep the RG ID's `resourceGroups` spelling;
  - read CRLF sources unnormalized;
  - drop the bootstrap target's tests or the named lib tests;
  - read job names from outside `jobs:`.

`s2-c`'s cases (pwsh 7.6 and Windows PowerShell 5.1, on HA batch 57 with the colour fix, `7009b00d`):
- **green:** 76 checks on both shells. The generator resolves all 131 of S2's cases in source, 13 of them through the `cfgs` allowlist. Their SHA-256, `9da2b95b…`, equals one computed independently in Python from S2's appendix. W1b grows to 38,720 bytes.
- **mutants:** W01-W32, each killed on both shells; the control W00 survives. W27-W32 admit any gate, drop the allowlist's grammar or its named-only rule, scan a target's file through the allowlist, compare gate lines untrimmed, or miss `cfg_attr`. W03 now makes the strict scan skip a gated test instead of refusing it.
- **the pending path:** with no real capability pending, a fixture capability keeps approval's placeholder refusal (W15) covered.

J18-J20 (HA batch 59, `85ac50c8`, 2026-12-04; pwsh 7.6 and Windows PowerShell 5.1). The coordinator ruled that S2's three journal tests join `s2-c`'s list. They are `a_line_is_read_up_to_its_byte_bound_and_refused_above_it`, `a_summary_is_read_up_to_its_byte_bound_and_refused_above_it` and `a_segment_is_read_up_to_its_byte_bound_and_refused_above_it`, in `server::writer_authority::image::journal::tests`.
- **green:** the generator resolves all 134 of S2's cases in source (133 `lib`), and their SHA-256 is `a4ba1c59b1478f9b5961c60b5e50d3f9355381fffc8647b4bf3d8f3ca42d46f7`. S2 confirmed the digest independently in Python: from its appendix plus J18-J20, sorted ordinally by target and case. The regeneration carries S7a's 121 (`d54c85a3…`). W1b is 39,656 bytes, with SHA-256 `a61e985aec779b9bc3d6f89c1390358c63934e7a81b49dbed48474c658aea3e5`, and it is still `draft`. The suite passes 78 checks on both shells, and `s8-required-cases.test.py`'s 19 tests pass with s2-c's count at 134. The `ha-s2-c` job reads W1b, so it runs the three new cases with no change to `ci.yml`.

`-WritePolicy` keeps the approval (the coordinator, 2026-12-05, on HA `c75756db`; pwsh 7.6 and Windows PowerShell 5.1). Before this change, `-WritePolicy` wrote `Get-VLiteS8AcceptorPolicyBytes` with its defaults, so a regeneration after approval silently turned W1b back into a draft. The committed-bytes check then passed, because a draft is its own derivation. The W1b approval impact analysis (pool report `d255a38f`) found the hazard. `-WritePolicy` now writes `Get-VLiteS8AcceptorPolicyRewrite`, which reads the committed file's status, `run_actor` and `capacity.approved_records` as `Assert-VLiteS8AcceptorPolicyFile` does.
- **red first:** against a stub that keeps the draft-only regeneration, the suite fails with "a regeneration reverted the approved policy".
- **green:** 90 checks on both shells (81 before). The rewrite reproduces a fixture's approved bytes exactly and keeps the draft byte-exact. It writes the draft when there is no committed file. With a new required case, it regenerates the derived sections while keeping the approval inputs. It refuses an unreadable committed file (truncated JSON, `{}`, `[]`, or a leading BOM) instead of writing a fresh draft over it.
- **mutants:** W33 (the draft-only regeneration) and W34 (an object without `run_actor` and `capacity` admitted) are killed by the new checks on both shells, and the control W00 survives. On pwsh, W01-W32 are still killed.

The approval (the coordinator, on the user's behalf, 2026-12-07, HA batch 73). The approval inputs are the ones ruled on 2026-12-05:
- **Run actor:** the user's `az login`, directory `72f988bf-86f1-41af-91ab-2d7cd011db47`, object-ID hash `43d2fae145f58379652f00795df7672bb74e2c5ed36e0b46d14effe6656fc6d6` (`ConvertTo-VLiteS8AcceptorRunActor`).
- **Capacity record:** the approved record `vlite-s8-aca-0p5cpu.1`, SHA-256 `91b7fc83d5ad2aee9971c7afeb4b8d6fc2a49cdcb812276f01666942c94e3103`. It is the only entry in `capacity.approved_records`.
- **Bytes:** `Get-VLiteS8AcceptorPolicyBytes -Status approved` with those inputs wrote them over the draft. Nothing else changed: the required cases, jobs, protocols, residuals, locators and controls are the draft's. The result is 39,659 bytes, SHA-256 `f68743c3…`, and `Assert-VLiteS8AcceptorPolicyFile` admits it.
- **green:** this suite passes 90 checks on pwsh 7.6 and Windows PowerShell 5.1.
- **Tests that pinned the draft:** the approval impact analysis (pool report `d255a38f`) found five Rust tests that treated the committed policy as the draft. They were made status-aware before the approval, in batch 72 (S7a, `bdf1e480`) and batch 73 (S5, `ae6250b9`). `qualify-disposable-writer.test.ps1` and `s8-capacity.test.ps1` read the committed W1b's status from git and expect the listing that status decides.
- **What it does not do:** the approval removes only the draft's refusal of every candidate at `authorize`. It passes no gate: production C4 and D9 stay NOT PASSED, and `-Mode Run` still refuses the live campaign in batch 73.

The prerequisite jobs and their runner (Python 3.15 on Windows, and real cargo 1.99 on Windows and on Linux under WSL; the three Python files parse under the Python 3.11 grammar CI uses):
- **offline:** `s8-required-cases.test.py` has 19 tests, run with a fake cargo and, for the streams, a real child process, and is green. Against a stub module it is red: 73 failures and 8 errors. Against batch 57's runner (no `--color never`) the argv test fails.
- **mutants:** 68, P01-P68, each run in its own process. All are killed, and the comment-only control P00 survives. Each mutant drops one guard, so every check fails a scenario of its own:
  - the exact-path flag, `--color never`, the kind's features (s2-c without the barriers, a fixed `server`, s3-b2 with the barriers, another kind's set), the section label or its markers, or the hash's place inside the section;
  - the exit-code, result-line, count, outcome-set, outcome, run-twice or one-executable check;
  - the placeholder, repeat, field-set, grammar, kind, single-entry, job, case, top-level-object or missing-file refusal;
  - the size bound, strict UTF-8, the BOM refusal or the duplicate-key hook;
  - the ordinal sorts, the path join, the hash-failure refusal, the summary's result, or the refusal exit code;
  - S7 mode: the required-case check, the all-outcomes check, the executed count, the no-section rule, the no-cargo rule, the missing-entry refusal and the unreadable-log and unreadable-stderr problems;
  - `--tested-executable`: the target grammar, the one-executable rule, the refusal of an unreadable log or executable, and the path join;
  - each mode's argument rules.
- **the streams kept apart** (P51-P61, each killed): merge stderr back into stdout; take the executable from stdout, or outcomes and results from stderr; read the two pipes one after the other (a MiB of stderr then stalls both processes until the child's watchdog); echo stderr inside the section; print it before the section closes, or not at all; drop the stopped commands, reuse a fixed token, or leave a last line without its newline. Two of the suite's tests run a real child process on two pipes: one interleaves `test a ... `, a stderr event and `ok`, the other writes a MiB of stderr before any stdout.
- **uncoloured stderr** (P62-P64, each killed): drop `--color never`, or strip colour codes before matching `Running` in the run and S7 modes or in `--tested-executable`. Batch 57's exact coloured line names no executable in every mode, and its build-dir executable is hashed under `--root`.
- **the workflow guard:** `tests/ci_workflows.py` (75 tests) is green. 33 ci.yml mutants, C01-C33, are each killed:
  - the prerequisite jobs: rename a job, drop it from `CI required`, run another kind, retain a failed run, add `name:`, key the cache by job, ignore a missing summary, move the job to Windows, drop its routing, or add a Nextest step;
  - ha-azurite: drop or misplace a hash call, hash the wrong target or from stdout, record on failure or the wrong kind, upload on failure, or rename the result;
  - ha-azurite's stderr: merge it back into either `tee` (targets or lib), print it inside the section or not at all for lib, drop the stopped commands, use a fixed token, or drop the newline guard;
  - ha-azurite's colour: drop `--color never` from either cargo run, or ask for `--color always`;
  - `ha-s2-c`: drop it from `CI required`, run another kind, retain a failed run, move it to Windows, or delete it.

  The comment-only control C00 survives.
- **real cargo:** a scratch crate with a `server` feature, nested lib tests and an integration target.
  - **Run mode, 8 scenarios on both OSes.** The passing run printed the real executables' SHA-256s, confirmed with `sha256sum` and `Get-FileHash`. `--exact` left a longer sibling of a named case unrun. A renamed case, a bare module path (0 tests run), an ignored case (with and without a reason), a failing case and an unknown target each failed the job.
  - **S7 and hash modes, on Linux.** This mirrored ha-azurite: bash `tee`'d logs, cargo's runner wrapper set, and the hash call inside each section. The hashes equal `sha256sum`'s. The record step passed with an extra, non-required case, and failed on a missing required case and on a failing non-required one.
  - **Stderr, on Linux.** A second scratch crate's tests write straight to stderr, as `logs.rs` and the S7 fixture do. With `--test-threads=1`:
    - the old `2>&1 | tee` fragment logged `test …::noisy_ignored ... {"event":"ignored"}` and `test noisy_target_case ... S7 fixture …`, and its S7 record failed;
    - the new fragment logged whole `... ok` lines, read each hash from its stderr file (equal to `sha256sum`'s), printed stderr after each section between `::stop-commands::<token>` and `::<token>::`, and its record passed;
    - under `RUST_TEST_THREADS=1`, the old runner failed on the same corruption and the new one passed.
  - **Colour, on Linux, in CI's shape** (cargo 1.100.1 with `CARGO_TERM_COLOR=always` exported, as the toolchain action does):
    - batch 57's runner reproduced CI's failure: every case `ok`, then `0 test executables ran, not one`;
    - the fixed runner passed, and its hash equals `sha256sum` of the executable cargo named in its build-dir layout, `target/debug/build/<package>/<hash>/out/<name>-<hash>`;
    - ha-azurite's fragment without `--color never` is refused by `--tested-executable` and the S7 record; with it, both pass, with no rebuild after the coloured build step and no escape byte in stderr.
- **the real kinds, on Linux under WSL** (at `e8371a93`, cargo 1.99.1, the runner as the jobs call it):
  - `--kind s3-b2` passed its 32 lib cases in one section, with 4058 filtered out. Its I/O spies, which watch with inotify, passed under libtest;
  - `--kind cr-s4-1` passed its 19 lib cases and its 2 `server_reader_apply_cli` cases, each target in its own section;
  - each section's hash line named the executable cargo ran: the lib test binary `03a0b707…` in both kinds, and `server_reader_apply_cli` `5d944b22…`.
