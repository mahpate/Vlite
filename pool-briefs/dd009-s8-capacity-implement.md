# DD-009 S8 capacity-file module (pure core) - pool brief

One task, kind=code. Base: this brief's commit (HA batch-34 candidate `58f630041a56bac9cd0e6bfb6df23267247ede37` plus this file).

## Why

`docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-s8-readiness.md` section 8 designs the generator for the writer-image capacity file. Every disposable-v1 writer start will soon require it (`--writer-image-capacity-file`, schema `vlite.writer-image-capacity/1`). Wiring it into the S8 harness belongs to the S8 owner, and another lane is changing those harness files now. The wiring covers the phase-1 and phase-2 steps, the inputs, `templates.ps1`'s secret, body admission and the scenario rows. This task builds only the pure, offline core, in NEW files, so the owner can wire it later.

Read first:
- readiness sections 2 and 8 (lines 216-242 and 565-684);
- `src/server/writer_authority/image/capacity.rs`: `CapacityFile::parse` and its `Input`, `Platform`, `RestoreEnvelope`, `CAPACITY_SCHEMA`, `MAX_CAPACITY_FILE_BYTES`, `MAX_LEDGER_BYTES`, and `filesystem` for the spellings;
- `src/server/writer_authority/image/probe.rs`: the `vlite.writer-image-measurement/1` manifest;
- `src/server/writer_authority/image/journal.rs`: the journal constants and rotation;
- `src/server/cloud_backup.rs:67`: `RESTORE_SPACE_MARGIN`;
- `src/server/cloud_backup/work.rs`: the work port, that is, which calls a snapshot and a checkpoint journal;
- `tests/support/ha_disposable_writer/capacity.rs`: S7a's Rust generator for the Azurite harness. It produces the same file, with a more conservative J. It is a reference, not the spec;
- `deploy/azure-container-apps/ha/s8-disposable-writer-evidence.ps1`: `ConvertFrom-VLiteS8Json` and `Get-VLiteS8Sha256`. You may dot-source this file; it has no side effects.

## What to build: `deploy/azure-container-apps/ha/s8-capacity.ps1`

General rules:
- The file starts with `#Requires -Version 5.1`. It defines functions only: dot-sourcing it has no side effects.
- No Azure call, no network, and no new module or dependency.
- It gives identical results on pwsh 7 and Windows PowerShell 5.1. Use no PS7-only syntax: no ternary, no `??`, no `&&`, no `-AsHashtable`.
- Every function name carries the `VLiteS8` prefix.
- Every refusal throws a fixed message that starts `s8_capacity_refused: ` and names the rule. It carries no input bytes beyond the offending field's name.

1. **Numbers.**
   - Every byte or inode count is an exact u64: an integer JSON token with no sign, fraction, exponent or leading zero, at most 18446744073709551615.
   - All arithmetic is checked: any intermediate value above the u64 maximum refuses.
   - Never use `[double]`. Use `[System.Numerics.BigInteger]` (on 5.1, `Add-Type -AssemblyName System.Numerics`) or `[decimal]`, with explicit range checks.
2. **The binary hash** (readiness section 8, "The binary hash").
   - (a) A function that returns the one-step ACR task text.
     - The step runs `<registry>.azurecr.io/<repository>@sha256:<64 lowercase hex>` with `entryPoint: sh`.
     - Its script prints one line: `VLITE_S8_BINARY_SHA256=` followed by the `sha256sum` of `/usr/local/bin/vlite-server`.
     - The script assembles the marker at run time, so the literal marker never appears in the text.
     - Validate the registry, repository and digest grammars.
   - (b) A parser of the run's status and log.
     - The status must be `Succeeded`, and the log must hold exactly one marker line, whose value is 64 lowercase hex characters.
     - It refuses zero markers, two, a malformed one, upper-case hex, a short value, or any other status.
3. **The platform table.** `linux/amd64` maps to os `linux` and architecture `x86_64`. Anything else refuses.
4. **The probe manifest.** Parse it from the execution's console log text.
   - The log has exactly one non-empty line, the manifest.
   - Parse it strictly: schema `vlite.writer-image-measurement/1` and exactly the keys `probe.rs` emits.
     - `platform` has the capacity file's four keys.
     - `volume` has `measured`, which is `root` or `parent`, plus `total_bytes`, `available_bytes`, `total_inodes` and `available_inodes`.
     - A missing, unknown or duplicate key refuses.
   - Q1: the manifest's `binary_sha256`, `os` and `architecture` must equal phase 1's, that is, the binary-hash result and the platform table's values.
   - `filesystem` is copied as observed, but it must use the product's spelling (`ext4`, `xfs`, `tmpfs`, `overlay`, `btrfs`, or `0x` plus lowercase hex). Verify that list against `capacity.rs`.
   - The SHA-256 of the manifest line's bytes is `measurement_sha256`.
5. **The capacity record**, the approved input. Define schema `vlite.s8-capacity-record/1` with exactly these fields: `schema`, `measurement_profile_id`, `budget_bytes` (C), `overhead_bytes` (H), `free_reserve_bytes`, `largest_spool_bytes` (L), and `restore_envelope` with the parser's six fields. Parse the bytes strictly. It refuses:
   - a SHA-256 that differs from the approved hash passed in;
   - a missing, extra or duplicate field;
   - a `measurement_profile_id` that is not 1-128 characters of `A-Za-z0-9._-`;
   - a `measurement_profile_id` starting, case-insensitively, with `s7-harness-fixture` (S7a's fixture ID at `tests/support/ha_disposable_writer/capacity.rs:35`, drift-guarded) or with `s8-fixture`;
   - C = 0, or `additional_peak_inodes` = 0;
   - `max_restored_bytes` below `max_database_bytes`;
   - H below 2 × `MAX_LEDGER_BYTES`;
   - `additional_peak_bytes` below 2(D + S_seg) + B + M (readiness section 8).

   Test records use `s8-fixture-...` IDs. The live path must not be able to encode a file from a record that failed validation. The golden test may call the encoder directly.
6. **J.** N = 5·snapshots + 2·checkpoints. With F planned failed appends:

   J = (N + F)·`MAX_LINE_BYTES` + (max(0, ⌈N/16⌉ − 1) + F)·`SUMMARY_MAX_BYTES`

   Before implementing it, verify two things:
   - from `journal.rs`, that a segment always holds at least 16 maximum-size lines (no header or trailer bytes count against `SEGMENT_MAX_BYTES`);
   - from `work.rs`, that a snapshot journals at most 5 entries and a checkpoint at most 2.

   If the code contradicts either, implement no J. Report the exact lines and the formula the code implies in the doc, and stop that item.
7. **The budget check per writer row.**
   - Each input row carries `id`, `apps`, `retainedSpools` (S), `snapshots`, `checkpoints` and `failedAppends`.
   - For every row whose apps include `w0` or `w1`: C ≥ U₀ + E + (S+1)·L + H + J, where U₀ is `max_restored_bytes` and E is `additional_peak_bytes`.
   - Equality is admitted. One byte short refuses, and so does an overflow.
   - A writer row missing S or any count refuses. Rows without w0 or w1 are ignored.
   - It returns each row's requirement and the binding row, the one with the largest requirement.
8. **The volume fit.** All three must hold:
   - C + `free_reserve_bytes` ≤ min(the manifest's `available_bytes`, the allotment for the writers' CPU);
   - E + `free_reserve_bytes` ≤ `available_bytes`;
   - `additional_peak_inodes` ≤ `available_inodes`.

   The allotment by the writers' CPU, which is a string (coordinator ruling): CPU ≤ 0.25 gives 1 GiB, ≤ 0.5 gives 2 GiB, ≤ 1 gives 4 GiB, and above 1 gives 8 GiB. Parse the CPU exactly, never as `[double]`. Refuse a CPU that is not a positive decimal with at most two fractional digits and at most 4.
9. **The encoder.**
   - Input: the validated record, the checked manifest with its `measurement_sha256`, and the platform. `writer_profile` is `disposable-v1`.
   - Output: compact JSON with the keys in the declaration order of `Input` (`schema`, `writer_profile`, `measurement_profile_id`, `measurement_sha256`, `platform`, `budget_bytes`, `overhead_bytes`, `free_reserve_bytes`, `restore_envelope`). `platform` follows `Platform`'s order and `restore_envelope` follows `RestoreEnvelope`'s.
   - Bytes: UTF-8 without a BOM, with exactly one trailing LF, and at most `MAX_CAPACITY_FILE_BYTES`. It returns the bytes and their SHA-256.
   - The bytes must satisfy every rule of `CapacityFile::parse`.
10. **The image-root predicate.** `--writer-image-root` must be exactly one segment below `/data`: `/data/<name>`, where the name is `A-Za-z0-9._-` and neither `.` nor `..`. `/data` itself, or anything deeper, refuses.
11. **The drift guards**, in the suite. They read the source text through `$PSScriptRoot`'s checkout, and a changed source constant or field must fail the suite:
    - the module's pinned constants equal `MAX_LEDGER_BYTES`, `RESTORE_SPACE_MARGIN`, `ENTRIES_PER_SEGMENT`, `SEGMENT_MAX_BYTES`, `MAX_LINE_BYTES`, `SUMMARY_MAX_BYTES`, `MAX_CAPACITY_FILE_BYTES` and both schema strings;
    - the encoder's field lists and order equal those of `Input`, `Platform` and `RestoreEnvelope`;
    - the manifest's key lists equal the `json!` keys in `probe.rs`;
    - S7a's fixture profile ID.

## Tests: `deploy/azure-container-apps/ha/s8-capacity.test.ps1`

Write it in the style of the other `*.test.ps1` suites: it takes the checkout from `$PSScriptRoot`, counts its checks, exits non-zero on any failure, and prints the count.

Cover every item of readiness section 8's "Tests when it is implemented" that applies to the pure core:
- the golden bytes and their SHA-256 for a fixed input;
- each parser rule refusing offline;
- the marker cases and the platform table;
- the record refusals, and the manifest refusals including Q1;
- J at N = 0, 16 and 17, and per failed append;
- each term of 31(b) at equality, one byte short and on overflow;
- the binding row;
- the volume checks at equality and one byte over, against the available bytes and each allotment size;
- the root predicate;
- the drift guards.

## Exclusive write scope

- `deploy/azure-container-apps/ha/s8-capacity.ps1` (new)
- `deploy/azure-container-apps/ha/s8-capacity.test.ps1` (new)
- `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-s8-capacity.md` (new)
- Forbidden: every other path, including:
  - every existing `ha/*.ps1`, notably `qualify-disposable-writer.ps1`, the other `s8-*.ps1` and `templates.ps1`;
  - `.github/**`, `src/**`, `tests/**`, `pool-briefs/**`, `dd009-s8-readiness.md` and the PRD.
- Do not dot-source `qualify-disposable-writer.ps1`. Mutation copies live outside the checkout.

## Process

1. **Red first.** Write the suite against a skeleton whose functions throw `not implemented`. Record how many checks fail or throw on each shell.
2. **Green.** Run the suite on both shells:
   - `pwsh -NoProfile -NonInteractive -ExecutionPolicy Bypass -File deploy/azure-container-apps/ha/s8-capacity.test.ps1`;
   - the same command with `powershell.exe`.

   Then run:
   - every `deploy/azure-container-apps/ha/*.test.ps1` and `ha/test.ps1` once on pwsh, all unchanged;
   - `python tests/agent_docs.py`, `python tests/release_docs.py`, `python tests/content_budget.py` and `python tests/ci_workflows.py`;
   - `git diff --check`.

   Report each count and exit code.
3. **Mutants.** Run each in an isolated copy outside the checkout. Each must be killed by a named check:
   - K1: J without the failed-append rotation.
   - K2: ⌈N/16⌉ without the −1.
   - K3: no max(0, ...).
   - K4: 4 entries per snapshot.
   - K5: 1 entry per checkpoint.
   - K6: S·L instead of (S+1)·L.
   - K7: equality refused.
   - K8: a `[double]` sum.
   - K9: U₀ taken as `max_database_bytes`.
   - K10: an H floor of 1 MiB.
   - K11: the envelope need without M.
   - K12: the envelope need without the ×2.
   - K13: the volume fit ignores the allotment.
   - K14: the volume fit ignores the available bytes.
   - K15: the 0.5 tier set to 4 GiB.
   - K16: the E + reserve check dropped.
   - K17: the inode check dropped.
   - K18: upper-case marker hex accepted.
   - K19: the first of two markers taken.
   - K20: the run status ignored.
   - K21: `linux/arm64` admitted, or `amd64` emitted as the architecture.
   - K22: Q1's binary check dropped.
   - K23: an unknown manifest key accepted.
   - K24: the approved-hash check dropped.
   - K25: the fixture-prefix check dropped.
   - K26: two encoder keys swapped.
   - K27: a BOM added, or the trailing LF dropped.
   - K28: `/data` admitted as the root.
   - K29: `/data/a/b` admitted as the root.
   - K30: `MAX_LINE_BYTES` pinned at 32 KiB.
   - K00: a comment-only control, which must survive.

   A survivor gets a killing check or a written equivalence argument.
4. **Doc: `dd009-s8-capacity.md`.** It covers:
   - the API: each function, with its inputs, outputs and refusals;
   - each rule with its source (file:line at the base);
   - the red and green counts on both shells;
   - the mutant table;
   - item 6's verification result.

   Then a list, "Wiring left to the S8 owner":
   - the phase-1 step, image receipt v3, `-Mode Plan`'s printing and `Assert-VLiteS8CommandScope`'s admission;
   - the phase-2 probe execution and its readout;
   - the inputs version bump, with the record pinned in approvals, replacing `configurations.capacity`;
   - `templates.ps1`'s secret `writer-image-capacity-g1` and the allowlist;
   - body admission of the flag and path for w0 and w1, and its refusal for gw and drv;
   - each scenario row's S and counts;
   - the evidence fields;
   - adding the suite to `ci.yml`'s Windows PowerShell 5.1 list.

   Last, a list, "Live verification still required": the ACR run and its marker, the allotment table, and `statvfs` on an `EmptyDir`.
5. **Commit** as `DD-009 S8 capacity: ...`. Do not merge other branches.
