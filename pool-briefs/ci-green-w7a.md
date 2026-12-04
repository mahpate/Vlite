# Pool brief: W7a, image receipt v3 in phase 1 and phase 2 (DD-009 decision 41 W7; CI child)

You implement one bounded, offline, test-first slice of the DD-009 S8 harness (PowerShell, `deploy/azure-container-apps/ha/`)
for the CI child of mahpate/Vlite. You do NOT push, open PRs, call Azure, dispatch CI or add dependencies.

## Setup (pool worker)

- You run in a fresh clone of mahpate/Vlite at the plan base: a scratch commit carrying this brief and two helper files in
  `pool-briefs/`. Work in that clone only. Do NOT commit, push or switch branches: the pool commits your working-tree
  changes to your result branch. Change only the paths in your write scopes (listed at the end); anything else, even an
  untracked copy, fails the task.
- Run every suite with `-NoProfile -NonInteractive -ExecutionPolicy Bypass -File`, on BOTH pwsh 7 and Windows PowerShell 5.1
  (`powershell.exe`). Fixture git repositories go under `[IO.Path]::GetTempPath()`; that is fine on your machine.
- Never use `git stash`. Stop processes only with `Stop-Process -Id <literal PID>`.
- Public repository: synthetic IDs only in fixtures; never a real principal object ID.
- New code must compare exact text ordinally (decision 41 ruling 6): `[string]::Equals(a, b, [StringComparison]::Ordinal)`
  rather than `-ceq`/`-cne` (PowerShell's `-ceq` is culture-aware: it ignores U+FEFF and, on pwsh, U+200B and U+001C-1F).
  `-cmatch` regexes are ordinal and fine. Do not rewrite existing compares you don't otherwise touch (a later sweep does).
- Golden files: `pool-briefs/w7-receipt-v3-golden.json` holds the exact 1183 golden bytes (no LF), and
  `pool-briefs/gen-w7.ps1` is the generator that produced them (run it from the clone root:
  `pwsh -File pool-briefs/gen-w7.ps1 <out-path>`; it prints the field count, bytes and SHA-256).
## What is frozen (do not change it)

Decision 41 (`docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-d9-v1.md`, section 2, W7) and the CI child's
agreement with S2 (the product reader's owner):
- **Schema** `vlite.s8-image-receipt/3`: v2's 19 camelCase fields, unchanged, plus exactly two new fields, named exactly
  `binary_sha256` (64 lowercase hex: the SHA-256 of `/usr/local/bin/vlite-server` inside the image, computed against the
  image DIGEST, never a tag) and `binary_run_id` (the ACR run ID of the hash run, `[A-Za-z0-9]{1,32}`). 21 fields. There is
  NO `runtime_platform` and NO task-file hash field: `platform` stays `"linux/amd64"`.
- **Bytes:** C(x) in G's restricted profile: keys sorted ordinally, no whitespace, printable-ASCII strings of at most 4096
  bytes, arrays and objects only (no booleans, nulls, floats); no BOM and NO trailing LF. (v2's file ended in LF; v3 must not.)
- **Golden vector** (S2 commits it byte-identical as the product reader's test vector): 1183 bytes, SHA-256
  `c334a61f7621d7fc5adfe685a678628de291f48ee89a1f15258762a26e1c050e`. Its exact bytes are in
  `pool-briefs/w7-receipt-v3-golden.json`, and its generator is `pool-briefs/gen-w7.ps1` (fixture: runId `5e7a1c0d9b2f`, candidate `c4f1d00d` x5, digest `sha256:` + `d1` x32, buildRunId
  `cb1`, builtAt `2026-12-04T12:00:00.0000000+00:00`, phase1PlanSha256 `a1` x32, registryBodySha256 `e2` x32,
  baselineSha256 `f3` x32, binary_sha256 `b7` x32, binary_run_id `cb2`, registryTags vliteMeasurement=runId,
  vliteMeasurementOwner=ha-harness, vliteMeasurementExpires=`2026-12-05T12:00:00Z`). The harness's existing
  `ConvertTo-VLiteS8Canonical` (qualify-disposable-writer.ps1) produces exactly these bytes for this document on both shells
  (checked), so phase 1 and phase 2 may use it; but the writer must REFUSE a receipt outside the restricted profile (any
  string with a character outside 0x20-0x7E or longer than 4096 bytes, any non-string scalar) rather than trust it.
- The hash run (design in `dd009-s8-readiness.md`, "The binary hash", ~line 911-930):
  1. `az acr run --registry <registryName> --subscription <S8 subscription> --platform linux/amd64 --timeout 600 --no-logs
     --output json --file <task> /dev/null`, where `<task>` is `Get-VLiteS8BinaryHashTask -Registry <registryName>
     -Repository <repository> -Digest <digest>` (s8-capacity.ps1:190) written create-new, UTF-8 without BOM, in a private
     temporary directory (reuse the candidate build directory from `Get-VLiteS8CandidateBuildDirectory`, so its cleanup
     covers it); the digest is the one `az acr repository show` read back, never the tag.
  2. `az acr task logs --registry <registryName> --run-id <run ID> --subscription <S8 subscription>`; the run's `status` from
     step 1's JSON and this log go to `Read-VLiteS8BinaryHash -Status -Log` (s8-capacity.ps1:204), which requires
     `Succeeded` and exactly one marker line.
  - The run JSON's `runId` must match `[A-Za-z0-9]{1,32}` and differ from the build's `buildRunId`; anything else refuses.
  - Both commands run through the injected runner, as `az acr build` does (`Invoke-VLiteS8BuildStep`), so the suites stay
    offline.
  - `-Mode Plan` prints both commands (s8-plan-commands.ps1 ~256, beside `image-build`), and `Assert-VLiteS8CommandScope`
    (s8-plan-commands.ps1:302) admits them for the run ACR and the S8 subscription only, in the image phase only (follow
    how it admits `acr repository show` at ~365). Add refusals for another registry, a missing subscription and phase 2.

## Deliverables

1. **Wiring.** `qualify-disposable-writer.ps1` dot-sources `s8-capacity.ps1` (`. (Join-Path $PSScriptRoot 's8-capacity.ps1')`,
   in the existing dot-source block, ~line 105-112), so phase 1 can call the two helpers. Check s8-capacity.ps1 loads nothing
   itself (no recursion). This adds it to the producer closure.
2. **Phase 1 (`s8-image.ps1`).** Schema constant to `/3`; the hash run after the digest readback (inside the build's
   try/finally so cleanup still runs, or as a separate function called right after it, your choice; justify it in the commit);
   `New-VLiteS8ImageReceipt` adds `binary_sha256` and `binary_run_id`; the receipt file is the canonical bytes with NO
   trailing LF (today `Invoke-VLiteS8ImagePhase` appends "`n"); the restricted-profile refusal above. Update the header
   comment (it says v2).
3. **Phase 2 (`qualify-disposable-writer.ps1`, `Test-VLiteS8ImageReceipt` ~388).** v3 only (a v2 receipt refuses: it has no
   binary hash), the 21 fields, the two new grammars, `binary_run_id` != `buildRunId`. Where phase 2 reads the receipt file
   (`New-VLiteS8Plan` ~805 and the inputs check ~621, via `Read-VLiteS8RecordJson`), additionally require that the file's
   exact text equals the canonical re-encoding of the parsed receipt (ordinal), so a BOM, an LF, whitespace or another key
   order refuses. These are the bytes decision 41 later retains as W7.
4. **Docs.** `dd009-s8-readiness.md`: the receipt (~line 144, "Receipt `vlite.s8-image-receipt/2`") becomes v3 with the
   two fields; in "The binary hash", replace "The image receipt (then version 3) records the run ID, the hash and the task
   file's SHA-256" with what v3 actually records (`binary_run_id`, `binary_sha256`; the task file is derived from the digest,
   so its hash adds nothing, as agreed with S2 under decision 41). Also `qualify-disposable-writer.ps1`'s header (~line 32
   says v2). Keep the edits minimal and in the document's existing style (short sentences, bullets).
5. **W1a.** Any change to a closure script changes the producer policy: after your last code edit, run
   `pwsh -NoProfile -File deploy/azure-container-apps/ha/s8-producer-policy.test.ps1 -WritePolicy`, and update that suite's
   exact closure pin (the "real harness" test, ~line 336) to include `s8-capacity.ps1`. Commit the regenerated
   `src/server/tenant_provisioning/d9_readers/s8-producer-policy.json` in the same commit. Never hand-edit it.

## Tests (red first)

- Extend the phase-1 tests in `qualify-disposable-writer.test.ps1` (E2/E3, ~2560-2800; the fake runner answers command
  lines by pattern, e.g. ~2567) and the plan/scope tests (~2930-2950). Add at least:
  - the golden vector: `New-VLiteS8ImageReceipt` from the golden fixture, encoded as phase 1 writes it, equals the 1183
    golden bytes exactly (SHA-256 above), and phase 1's written file has no trailing LF;
  - the happy path's full command sequence (build, show, hash run, task logs) and the task text pinned to the DIGEST;
  - refusals: hash run status not `Succeeded`; a log with no marker, two markers, a prefixed marker, uppercase hex; a run
    ID outside the grammar or equal to the build's; the hash run or the logs command failing (non-zero exit); each refusal
    leaves no receipt file and still cleans up the worktree;
  - phase 2: v2 refuses; each new field missing, extra field, uppercase `binary_sha256`, bad `binary_run_id`; the file with
    a trailing LF, with a BOM, with whitespace, with keys out of order each refuse;
  - scope: the two new commands admitted only for the run ACR and subscription in the image phase.
- Red run: run the extended suite against the base code (your new tests in place, production code not yet changed) and
  record that the new checks fail. Then implement until green on both shells.
- Run every suite you touch on both shells, plus `s8-producer-policy.test.ps1` and `s8-capacity.test.ps1`.

## Mutants

Write at least 8 behavioural mutants of the new code (e.g. hash against the tag instead of the digest; skip the status
check; accept two markers; keep the trailing LF; drop the canonical re-encode check; accept v2; drop `binary_run_id` !=
`buildRunId`; drop the profile refusal; admit the hash run in phase 2) plus a comment-only control. Run each in a scratch
copy (never mutate your worktree in place; or restore byte for byte and verify with `git status`). Each must be killed on
BOTH shells by a behavioural failure (not a parse error); the control must survive. Record the table.

## Report

Leave your changes in the working tree (the pool commits them). Write `pool-results/w7a.md`: what you changed and why, each
suite's check count on both shells, the red-run evidence (which new checks failed against the base code), the mutant table
(ID, target, change, killed on pwsh, killed on 5.1), the new W1a byte length and SHA-256, and anything you could not do.

## Write scopes (change nothing else)

- `deploy/azure-container-apps/ha/s8-image.ps1`
- `deploy/azure-container-apps/ha/qualify-disposable-writer.ps1`
- `deploy/azure-container-apps/ha/qualify-disposable-writer.test.ps1`
- `deploy/azure-container-apps/ha/s8-plan-commands.ps1`
- `deploy/azure-container-apps/ha/s8-producer-policy.test.ps1`
- `src/server/tenant_provisioning/d9_readers/s8-producer-policy.json`
- `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-s8-readiness.md`
- `pool-results/w7a.md`