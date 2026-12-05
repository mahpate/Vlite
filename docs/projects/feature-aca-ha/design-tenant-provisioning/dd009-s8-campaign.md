# DD-009 S8 campaign: the scenario driver (design note)

**Status:** design accepted by the coordinator on 2026-12-05, with rulings on AD-C1 to AD-C6 (section 5). S2 wrote it that day on HA `c75756db`. The code follows it.

The new module is `deploy/azure-container-apps/ha/s8-campaign.ps1`. It drives the live and refusal rows of the scenario table ([`dd009-s8-readiness.md`](dd009-s8-readiness.md) section 6) after `-Mode Run`'s phase 2 ends with a CANDIDATE foundation packet.
- Every Azure effect goes through an injected seam, so `s8-campaign.test.ps1` runs offline on pwsh 7 and Windows PowerShell 5.1.
- The module touches no other file: no QDW, `ci.yml` or product edit.
- The CI child wires one call into `-Mode Run`.

## 1. Entry point

`Invoke-VLiteS8Campaign -Context <map> -Seams <map> [-Result <map>]` returns `$Result`, which it fills as it goes, as phase 2 does. So a caller that catches a stop keeps every row evaluated so far.

It checks every Context field and every seam before its first call. A missing or malformed one refuses with `s8_campaign_refused: <name>`, and nothing has been sent.

| Context field | Source |
|---|---|
| `plan` | phase 2's plan: `runId`, `tenantId`, the run IDs and `requestSteps` |
| `ledger`, `persist` | phase 2's `List[object]` and its durable writer |
| `identity` | `inputs.identity`, the run identity that the witness parser checks (`installationId`, `scopeId`, `lineage`) |
| `landed` | the prerequisites the go names as landed (`S5 slice E`, `K2b`) |
| `phase2` | `Invoke-VLiteS8PhaseTwo`'s `Result`: `seed`, the readbacks of `w0` and `gw`, `writerImageCapacity`, and `foundation`, which must be `result = CANDIDATE` with its `packet`, `digest` and `binding` |
| `notBeforeUtc` | phase 2's start, as UTC on the channel's clock: the lower bound of w0's console reads |
| `seedWindow` | `{startUtc, endUtc}`: the seed execution's `startTime` and `endTime`, from its execution readback (the transport's execution projection, which `Invoke-VLiteS8DriverStep`'s `WaitExecution` reads) |
| `candidate` | `New-VLiteS8D9Candidate`'s result, which the caller assembles |
| `bindingRef` | the campaign binding's retained ArtifactRef |
| `successor` | `{fqdn, audience}`: w0's ingress FQDN from its ledgered readback, and the plan's writer audience (CR-I8-2) |

| Seam | Wired by | Used for |
|---|---|---|
| `RequestStep` | the caller, over `Invoke-VLiteS8RequestStep` | xfer, work, stage and suffix; also `rdrs` and S8-14's step once the table names them |
| `D9Step` | the caller, over `Invoke-VLiteS8D9Step` | D9 accept |
| `CollectLive` | the caller, over `New-VLiteS8C4Live` and ReadRaw | the suffix's live packet, from the stage |
| `ReadOutput` | `Read-VLiteS8StepOutput` over the run's channel | each step's marker line |
| `ReadConsole` | the log channel's Send, with the campaign's console query | w0's refusal, witness and S3 lines, with `TimeGenerated`, `RevisionName` and `ContainerGroupName` |
| `ArmGet` | the transport's GetExact and ProbeList | the app projections and the active revision |
| `ReadReplicas` | the CI child, batch 72 | replica and container identity, and readiness |
| `Fault` | the CI child's go-gated sender, batch 72 | the revision POSTs |
| `Retain` | the C4 retention (content-addressed, create-only) | evidence bytes and the successor route |
| `StepGate`, `Clock`, `Sleep` | Run's gate; the channel's clock | before each step that starts Azure work; polling bounds |

## 2. Statuses

- Each driven row ends `PASS`, `FAIL`, `INCOMPLETE`, `PENDING` or `NOT EXECUTED`.
  - A refusal row passes only on its one exact code (section 6 of the readiness report).
  - A missing observation is `INCOMPLETE`, never an inferred pass (protocol section 5).
- Rows that aren't driven carry their table disposition:
  - `blocked` is `NOT EXECUTED` (33(d));
  - `offline`, `incomplete` and `not-passed` keep their own disposition.
- A driven row whose `requires` isn't in `landed` is `NOT EXECUTED`, with `waits for <prerequisite>`.
- The campaign never prints anything but `qualification=INCOMPLETE`.

## 3. Evaluation order, inputs, outputs and criteria

The rows are evaluated in the order below, because each needs the ones before it. They are reported in `Get-VLiteS8Scenarios`' order. Every console read is bounded by the channel's own poll bound.

w0's refusal lines are placed against the seed's execution with a margin M of 60 s each way (AD-C1). Lines inside [seed start − M, seed end + M] are recorded but not judged. `TimeGenerated` is the workspace's clock, and the seed window is ARM's.

| # | Row | Step: inputs → outputs | PASS | FAIL | INCOMPLETE |
|---|---|---|---|---|---|
| 0 | campaign-driver (opened) | none: drv executions are collected from here to step 11 | | | |
| 1 | S8-03-authority-missing | ReadConsole on w0 over [`notBeforeUtc`, seed start − M], with marker `{"code":"` | the earliest refusal line there is `{"code":"writer_authority_missing","error":"writer_authority_missing: …","status":503}` (`WriterAuthority::refusal_line`, sorted keys), and every refusal line there has that code | a refusal line there with another code or status, or a `writer_image_receipt` before T | no judgeable line before seed start − M |
| 2 | S8-03-seed-claimed | ReadConsole on w0 after seed end + M, polled for at most 15 minutes (AD-C2), before step 4 | a `writer_authority_claimed` line with status 409, and no `writer_authority_missing` after seed end + M | after seed end + M: a line with another code, or a receipt before T | no claimed line by the bound |
| 3 | S8-02 | ArmGet of w0 and gw; phase 2's capacity file; row 1's line | every volume is `EmptyDir` (w0's `vlite-data` mounted at `/data`, alone at or under it) or `Secret` mounted under `/run/vlite`; there is no `AzureFile` or `NfsAzureFile` volume and no `storageName`; each identity is only its run identity; no environment variable name or value carries a key or connection string; w0's args pass `--writer-image-capacity-file /run/vlite/writer-image-capacity.json` once; row 1 passed, which proves every capacity, root, platform and volume check passed, since each precedes the authority read (E4c's pinned order) | any rule broken | the ArmGet response, or row 1, is missing |
| 4 | D9 accept | D9Step with candidate, binding and CollectLive → the acceptance | accepted (`vlite.dd009-d9-accepted/1`) | | |
| 5 | xfer | RequestStep `xfer` with `{request}` → the operation ID | S5's contract (requested) | S5's contract | S5's contract |
| 6 | work (T) | `work` with `{operation_id}` → T landed at E=2 | S5's contract | S5's contract | S5's contract |
| 7 | stage | `stage` with `{operation_id}` → `vlite.dd009-c4-stage/1` (`ConvertFrom-VLiteS8C4StageLine`) | the line parses for this operation | S5's contract | S5's contract |
| 8 | suffix | `ConvertTo-VLiteS8SuccessorRoute` (epoch from T, `successor`, the binding's lineage) → Retain; `New-VLiteS8C4SuffixLiveStage` → CollectLive; `suffix` with all seven values | S5's contract; Pending is expected (33(b)) | | |
| 9 | S8-03 | the phase-2 seed, rows 6-8 and ReadConsole for `{"base":` | seed Succeeded, T landed at E=2, and w0 printed `writer_image_receipt` with `claim_epoch` 2 and `base.epoch` 1; the suffix's state is recorded | a receipt at another epoch, or a second receipt at E=2 | no receipt by the bound |
| 10 | S8-04 | ReadConsole for `{"admission_record":`; ReadReplicas sampled every 2 s from T until w0 is ready, each sample's time recorded | after the receipt, `writer_first_head_published`, then `writer_archive_baseline_confirmed`, each at epoch 2 with the receipt's `attempt_prefix`; a not-ready sample inside [receipt + U, confirmation − U]; no ready sample before confirmation − U; and a ready sample after confirmation + U, within the bound | a ready sample before confirmation − U, or an S3 event at another epoch or attempt | no sample inside the window, or a missing event (AD-C3) |
| 11 | S8-01 | for each of `revision-restart`, `replica-deletion`, `emptydir-loss` and `scale-zero-one` on w0, in order: ArmGet the active revision; ReadReplicas before; `Get-VLiteS8FaultActions`, then `Assert-VLiteS8FaultActionScope` over the placeholder form; then the revision substituted, and each action through Fault; ReadReplicas until a new replica; ReadConsole for its refusal | each repetition `PENDING` (33(d)), recording app, revision, the replicas and containers before and after (name, container ID, restart count, ready), the new replica's `writer_authority_claimed` line, and the suffix's Pending; nothing is inferred as disposal (33(a)); the image digest of each revision is the receipt's; gw's identity is recorded at each repetition | a receipt or ready from a post-fault replica | no new replica, or no refusal line, by the bound |
| 12 | S8-09-set-readers | none in this delivery; the RequestStep hook stays | | | `NOT EXECUTED` (AD-C6): residual R-C1 |
| 13 | S8-14 | none: w0 prints no line for its skipped scheduled collection; a drift guard pins that | | | `NOT EXECUTED` (AD-C6): residual R-C2 |
| 14 | campaign-driver (closed) | the ledger's drv records and ListExecutions on each request job | every started drv execution has exactly one execution and a terminal status (Failed is a result); the job is never faulted (F6) | two executions for one start, or an execution with no start | an Unknown start, or no terminal status |

**Stops.**
- A seam throw, D9's `s8_d9_step_stopped`, a request step's Unknown start, or a contract defect stops the campaign with `s8_campaign_stopped: <row>: <message>`. Every row not yet evaluated is then `NOT EXECUTED` with `stopped at <row>`.
- Rows 5-8 need row 4 accepted. Rows 9-11 need T landed. Row 11 needs row 9's receipt: w0 must have served before it is faulted.

**Evidence.** Each read's query and response bytes are retained create-only (the channel's retention and Retain), and so is every ArmGet, ReadReplicas and Fault body. Each row lists its ArtifactRefs.

## 4. Result

`$Result.campaign` holds `schema` (`vlite.s8-campaign/1`), `rows`, `steps` and `stop`.
- `rows`, in table order, each `{id, disposition, status, reason, observations, evidence}`.
- `steps`, in run order: d9's attempts and each request step's result.
- `stop` is null or the stop message.

`Get-VLiteS8CampaignCommands -Plan` lists the campaign's own commands for `-Mode Plan`: the console queries, the replica reads and the fault POSTs with their `<revision>` placeholder. The request steps' commands are already `Get-VLiteS8RequestStepCommands`'. Their admission stays in `Assert-VLiteS8CommandScope`.

## 5. Rulings (coordinator, 2026-12-05) and residuals

- **AD-C1, approved with M = 60 s.**
  - w0's refusal lines inside [seed start − M, seed end + M] are recorded but not judged: a restart between seed-publish's create and its claim can print `writer_image_base_missing` (S8-03-fresh-install's state).
  - If no judgeable line precedes seed start − M, row 1 is `INCOMPLETE` (the coordinator's addition).
  - The seed window is the seed execution's `startTime` and `endTime`, from its execution readback. Phase 2's step result doesn't keep them today, so the caller supplies `seedWindow`.
- **AD-C2, approved.** Row 2 waits at most 15 minutes for a claimed line before D9, because w0's restart back-off spaces its lines. Without one, row 2 is `INCOMPLETE` and the campaign goes on.
- **AD-C3, approved.** Readiness is sampled inside the window as densely as the ARM read budget allows, and each sample's time is recorded. The row is `INCOMPLETE` when no sample falls inside.
  - The window compares the harness clock with the workspace's `TimeGenerated`, so it is widened by U = 5 s each way: a not-ready sample counts only inside [receipt + U, confirmation − U]. A ready sample before confirmation − U is a `FAIL`.
  - w0's Startup and Readiness probes are `GET /ready` (`templates.ps1`), so a replica's `ready` reflects the S3 latch. The startup budget, at most 100 s, bounds the window.
  - Samples are taken every 2 s from T until w0 is ready, a parameter of the module.
- **AD-C4, approved.** S8-01's repetitions are `PENDING`, because a held bootstrap custody is never shown to be disposed (33(a) and 33(d)). A repetition is a `FAIL` only on a receipt or a ready answer from a post-fault replica.
- **AD-C5, approved.** The transfer runs xfer → work (T) → stage → suffix: `transfer-stage` refuses `transfer_not_landed` before T lands (`transfer.rs:846`).
- **AD-C6, S8-09-set-readers: `NOT EXECUTED` in this delivery** (residual R-C1).
  - Under W6, `work`'s request job carries `--authority-target-file`, and `work_with` refuses an authority for a reader change.
  - Reaching `archive_target_unbound` would need two new request steps: `rdrs`, and a `work` without an authority. They would bring W1a, foundation and plan churn on the two busiest owners.
  - It is deferred as a follow-up CR. Its offline coverage is ruling B's source-order drift guard in `s8-scenarios.test.ps1`. The RequestStep hook stays.
- **AD-C6, S8-14: `NOT EXECUTED` in this delivery** (residual R-C2). The ruling is to drive what is observable: w0's own scheduled collection refused (addendum F6), read from its console. w0 prints no line for it:
  - `run_job` computes `collection = (policy.retention_enabled && !disposable).then(…)` (`backup_policy.rs`). A disposable writer's scheduled run therefore skips the collection, and its report (`"collection": null`) goes only to the status and the audit log (`Handle::audit`), never to stderr.
  - `refuse_collection`'s 409 `cloud_backup_collection_disabled` answers only the collect route, which nothing in S8 calls.
  - Validation already refuses a disposable policy with retention on.
  - `s8-campaign.test.ps1` drift-guards that premise against `backup_policy.rs`. If the product starts printing such a line, the guard fails, and the row is re-derived as observable (and then `INCOMPLETE`, per the ruling).
  - "Unchanged archive" needs a drv listing verb or a run-actor read grant on `s8-data`; S8 has neither. That is the residual's second half. The hook stays.
- **xfer's TransferRequest.** `transfer::report` (`transfer.rs:183`) derives it from the live authority (report ID, epoch and revision), so its bytes come from live state. It waits for S5's contract answer. If it needs a pre-checkpoint driver step that runs `transfer-report`, the coordinator rules on its owner and timing before anything is built around it. No job may be added after the checkpoint.
- **Asks still open:**
  - **S5:** the contract table for xfer, work, stage and suffix, in d9-accept's form.
  - **The CI child:**
    - the batch-72 go-gated senders' shapes for Fault and ReadReplicas;
    - where the console query with `TimeGenerated` lives;
    - the seed execution's `startTime` and `endTime` kept in phase 2's step result, for `seedWindow`.
