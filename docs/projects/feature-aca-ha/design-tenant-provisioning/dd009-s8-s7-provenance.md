# DD-009 S8 S7 provenance (W2 producer)

Implements decision 41 W2's producer, `deploy/azure-container-apps/ha/s8-s7-provenance.ps1`. From one finished CI
job that W1b names, it builds and retains the `vlite.s8-s7-result/1` record (W2) that D9's `verify_s7` accepts
(P3, `src/server/tenant_provisioning/d9_readers/s7.rs`, with P3b's log grammar and P3c's media types and event). It
returns the record's reference with the `S7Evidence` (kind `s7`) or `Prerequisite` (a capability kind) that points at
it. It reaches GitHub only through T2's capture ([`dd009-s8-github-capture.md`](dd009-s8-github-capture.md)) and the
store only through the publishers it is given. B-D9 wires both; nothing here dispatches CI or calls Azure.

## Contract

- **`Get-VLiteS8S7Expectation -Policy <W1b bytes> -Kind <kind>`** reads one kind's expectation: `s7`, or a W1b
  capability kind with its protocol. It returns the repository, the workflow path, the job name, the required
  `(target, case)` pairs and their targets.
  - Every kind reads W1b's `s7.workflow_path`, `.github/workflows/<name>.yml` or `.yaml`, since a capability entry
    names none (P4 ruling 2).
  - The bytes must be C(policy): at most 64 KiB, no BOM, strict UTF-8, a JSON object re-canonicalizing byte-equal.
    Members are read by exact case, as serde does.
- **`Get-VLiteS8S7RequiredCasesSha256`** is P3's `required_cases_sha256`: the SHA-256 of C([{case, target}]).
- **`Read-VLiteS8S7Log`** reads the raw job log with P3b's grammar, line by line after the runner's timestamp (a
  fraction is optional; a CR before LF is dropped). A section is `##[group]<target>`, or `##[group]lib (<n> named
  tests)` for `lib`, closed by `##[endgroup]`. For every required target there is one section with:
  - each case `ok` and seen once, in `test <case> ... ok` lines;
  - exactly one `test result: ok.` line whose counts equal those cases, with none failed or ignored;
  - exactly one `tested-executable <target> sha256=<64 lowercase hex>` line (the coordinator's frozen format).

  Lines outside required sections are ignored, as in P3b. A BOM stays on the first line, so that line never counts.
- **`New-VLiteS8S7GitResolver -Root <checkout>`** names the workflow file's blob: `git cat-file -t <commit>:<path>`
  must say `blob`, then `git rev-parse --verify` gives its object ID.
- **`Invoke-VLiteS8S7Provenance`** takes the policy, the kind, the head commit, the run ID and attempt, T2's sender,
  two publishers (`-Publish`, and `-PublishLog` for the log), the resolver and a clock. In order, it:
  1. finds the attempt's only job of W1b's name and captures its run, job and log as raw bytes (T2);
  2. checks the raw run and job against P3's identity checks: the IDs and attempt, the head commit, a `success`
     conclusion, the workflow path, the repository and the job name. The run's `event` must be `push` or
     `workflow_dispatch` (P3c), the two that run the workflow file at the head commit, which W2 attests;
  3. checks the log, and that every required case ran `ok`;
  4. resolves the workflow blob and builds W2 within P3's 1 MiB bound and the restricted profile (printable ASCII,
     strings of at most 4096 characters);
  5. retains the run, job and W2 as `application/json` and the log as `text/plain`. Each is create-only, named
     `objects/<sha256>`, with the publisher's ETag as its `retention_revision`.

  It returns `result` (W2's bytes), `result_ref`, `sources`, and either `s7_evidence` or `prerequisite`:
  `{kind, implementation_commit, protocol, evidence: {artifact}}`. The prerequisite's evidence carries no
  `semantic_digest`, since a W2 result has no typed digest (P4 ruling 1).

Every check runs before anything is retained. Refusals throw `s8_s7_refused: <rule>`; a publisher's own
`s8_evidence_refused:` message is carried in the rule.

## The store's log path

`s8-evidence-store.ps1` takes `-Log` on its sender, state, publisher and reader. With it, an object may be up to
64 MiB and only `text/plain`; every other object keeps the 1 MiB bound and its media types. The coordinator approved
the 64 MiB cap for the log object. D9 reads it through P5's 64 MiB path, which checks `byte_length` and SHA-256,
because G's `artifact()` stays at 1 MiB.

## Executed offline evidence (2026-12-04)

Pwsh 7.6 and Windows PowerShell 5.1, on HA batch 57 with the colour fix and the s2-c slice (`2c9f7a16`):
- **`s8-s7-provenance.test.ps1`: 286 checks on both shells**, against P3c's golden vector and the committed W1b.
  - The golden vector: W2 `33798f5a…`, run `aaac0c11…`, job `437ff10a…`, log `127f2dd2…`, each `etag-1`.
  - The fakes: a GitHub sender and recording publishers. A refusal asserts nothing was published.
  - W1b: S7's and each capability's expectation equals W1b's job, workflow, protocol, cases and digest, s2-c's 131
    included.
- **Red:** against a stub module whose functions return nothing, both shells fail at `vector: required_cases_sha256
  of 3 cases`.
- **Mutants:** 57 and a comment-only control, each run in its own process by `-Mutants`. All are killed on both
  shells, and the control survives. They weaken one rule each: a policy, raw-run, raw-job or log rule, the
  workflow blob, the clock, the result profile and bound, the retention revision, the publisher count, the log's
  publisher or media type, the prerequisite's absent `semantic_digest`, and W2's `workflow.commit`.
  - The explicit BOM check on raw run and job JSON is gone: `ConvertFrom-VLiteS8Json` refuses a BOM on both shells,
    so its mutant was equivalent. The suite's `a BOM` case still pins the refusal.
- **`s8-evidence-store.test.ps1`: 358 checks on both shells** (339 before), with a log-path section.
  - Red: against the store without `-Log`, both shells fail with `s8_evidence_refused: size`.
  - Mutants E53-E59, each killed on both shells, with the control E00 surviving: they raise the log cap by a byte,
    admit the ordinary media types, return the log's limits for every object, or drop `-Log` from the sender's
    limits, the state's limits, the default sender or the publisher's state.

## Not in it

- **Wiring (B-D9):** the run actor's GitHub sender and the store's publishers, and the candidate record that carries
  the result. The three prerequisites come from W3's producer ([`dd009-s8-d9-prerequisites.md`](dd009-s8-d9-prerequisites.md)).
- **P5's 64 MiB log read** in the product, on S5's checklist.
