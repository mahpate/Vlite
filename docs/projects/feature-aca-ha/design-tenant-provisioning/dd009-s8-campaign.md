# DD-009 S8 campaign: the scenario driver (design note)

**Status:** design for review. S2 wrote it on 2026-12-05 for the coordinator's assignment of that day, on HA `c75756db`. No code yet. The coordinator and the CI child read it before any code is written.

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
| `phase2` | `Invoke-VLiteS8PhaseTwo`'s `Result`: `seed` (its execution's start and end), the readbacks of `w0` and `gw`, `writerImageCapacity`, and `foundation`, which must be `result = CANDIDATE` with its `packet`, `digest` and `binding` |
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

The rows are evaluated in the order below, because each needs the ones before it. They are reported in `Get-VLiteS8Scenarios`' order. Every console read is bounded by the channel's own poll bound. Agent decision AD-C1 sets a margin M of 60 s around the seed's execution, because cross-host times need widening (protocol section 6). Lines inside that window are recorded but not judged.

| # | Row | Step: inputs → outputs | PASS | FAIL | INCOMPLETE |
|---|---|---|---|---|---|
| 0 | campaign-driver (opened) | none: drv executions are collected from here to step 11 | | | |
| 1 | S8-03-authority-missing | ReadConsole on w0 over [w0's create, seed start − M], marker `{"code":"writer_` | w0's earliest refusal line is `{"code":"writer_authority_missing",…,"status":503}` (`WriterAuthority::refusal_line`) | an earlier line with another code, or any `writer_image_receipt` | no line by the bound |
| 2 | S8-03-seed-claimed | ReadConsole on w0 after seed end + M, polled for at most 15 minutes (AD-C2) before step 4 | a `writer_authority_claimed` line, status 409, and no `writer_authority_missing` after the seed's end | a receipt, or a line with another code, before T | no line by the bound |
| 3 | S8-02 | ArmGet of w0 and gw; phase 2's capacity file; row 1's line | every volume is `EmptyDir` (w0's `vlite-data` mounted at `/data`, alone at or under it) or `Secret` mounted under `/run/vlite`; there is no `AzureFile` or `NfsAzureFile` volume and no `storageName`; each identity is only its run identity; no environment variable name or value carries a key or connection string; w0's args pass `--writer-image-capacity-file /run/vlite/writer-image-capacity.json` once; row 1 passed, which proves every capacity, root, platform and volume check passed, since each precedes the authority read (E4c's pinned order) | any rule broken | the ArmGet response, or row 1, is missing |
| 4 | D9 accept | D9Step with candidate, binding and CollectLive → the acceptance | accepted (`vlite.dd009-d9-accepted/1`) | | |
| 5 | xfer | RequestStep `xfer` with `{request}` → the operation ID | S5's contract (requested) | S5's contract | S5's contract |
| 6 | work (T) | `work` with `{operation_id}` → T landed at E=2 | S5's contract | S5's contract | S5's contract |
| 7 | stage | `stage` with `{operation_id}` → `vlite.dd009-c4-stage/1` (`ConvertFrom-VLiteS8C4StageLine`) | the line parses for this operation | S5's contract | S5's contract |
| 8 | suffix | `ConvertTo-VLiteS8SuccessorRoute` (epoch from T, `successor`, the binding's lineage) → Retain; `New-VLiteS8C4SuffixLiveStage` → CollectLive; `suffix` with all seven values | S5's contract; Pending is expected (33(b)) | | |
| 9 | S8-03 | the phase-2 seed, rows 6-8 and ReadConsole for `{"base":` | seed Succeeded, T landed at E=2, and w0 printed `writer_image_receipt` with `claim_epoch` 2 and `base.epoch` 1; the suffix's state is recorded | a receipt at another epoch, or a second receipt at E=2 | no receipt by the bound |
| 10 | S8-04 | ReadConsole for `{"admission_record":`; ReadReplicas sampled from the receipt until the confirmation | after the receipt, `writer_first_head_published`, then `writer_archive_baseline_confirmed`, each at epoch 2 with the receipt's `attempt_prefix`; every readiness sample between the receipt and the confirmation is not ready, and w0 is ready after it, within the bound | ready before the confirmation, or an S3 event at another epoch or attempt | no readiness sample inside the window (AD-C3) |
| 11 | S8-01 | for each of `revision-restart`, `replica-deletion`, `emptydir-loss` and `scale-zero-one` on w0, in order: ArmGet the active revision; ReadReplicas before; `Get-VLiteS8FaultActions`, then `Assert-VLiteS8FaultActionScope` over the placeholder form; then the revision substituted, and each action through Fault; ReadReplicas until a new replica; ReadConsole for its refusal | each repetition `PENDING` (33(d)), recording app, revision, the replicas and containers before and after (name, container ID, restart count, ready), the new replica's `writer_authority_claimed` line, and the suffix's Pending; nothing is inferred as disposal (33(a)); the image digest of each revision is the receipt's; gw's identity is recorded at each repetition | a receipt or ready from a post-fault replica | no new replica, or no refusal line, by the bound |
| 12 | S8-09-set-readers | `rdrs` through RequestStep, if the table names it | the execution Failed with the refused code `archive_target_unbound`, nothing claimed, reserved or dispatched | another code, or success | `NOT EXECUTED`: the table has no `rdrs` (addendum F4) |
| 13 | S8-14 | S8-14's listing step before row 5 and after row 11, if the table names it | every object in the first listing is in the second, unchanged (name, ETag and length), and no collection ran | an object deleted or changed | `NOT EXECUTED`: no listing step (addendum F6); the run actor has no `s8-data` grant |
| 14 | campaign-driver (closed) | the ledger's drv records and ListExecutions on each request job | every started drv execution has exactly one execution and a terminal status (Failed is a result); the job is never faulted (F6) | two executions for one start, or an execution with no start | an Unknown start, or no terminal status |

**Stops.**
- A seam throw, D9's `s8_d9_step_stopped`, a request step's Unknown start, or a contract defect stops the campaign with `s8_campaign_stopped: <row>: <message>`. Every row not yet evaluated is then `NOT EXECUTED` with `stopped at <row>`.
- Rows 5-8 need row 4 accepted. Rows 9-12 need T landed. Row 11 needs row 9's receipt: w0 must have served before it is faulted.

**Evidence.** Each read's query and response bytes are retained create-only (the channel's retention and Retain), and so is every ArmGet, ReadReplicas and Fault body. Each row lists its ArtifactRefs.

## 4. Result

`$Result.campaign` holds `schema` (`vlite.s8-campaign/1`), `rows`, `steps` and `stop`.
- `rows`, in table order, each `{id, disposition, status, reason, observations, evidence}`.
- `steps`, in run order: d9's attempts and each request step's result.
- `stop` is null or the stop message.

`Get-VLiteS8CampaignCommands -Plan` lists the campaign's own commands for `-Mode Plan`: the console queries, the replica reads and the fault POSTs with their `<revision>` placeholder. The request steps' commands are already `Get-VLiteS8RequestStepCommands`'. Their admission stays in `Assert-VLiteS8CommandScope`.

## 5. Open points (agent decisions for confirmation, and asks)

- **AD-C1.** Margin M is 60 s around the seed's execution. A line inside that window is recorded but not judged: a restart between seed-publish's create and its claim can print `writer_image_base_missing` (S8-03-fresh-install's state).
- **AD-C2.** Row 2 waits at most 15 minutes for a claimed line before D9, because w0's restart back-off spaces its lines. Without one, row 2 is `INCOMPLETE` and the campaign goes on.
- **AD-C3.** In S8-04, if no readiness sample falls between the receipt and the confirmation, the row is `INCOMPLETE`, not `PASS`.
- **AD-C4.** S8-01's repetitions are `PENDING`, not `PASS`, because a held bootstrap custody is never shown to be disposed (33(a) and 33(d)).
- **AD-C5.** The transfer runs xfer → work → stage → suffix, the product's order: `transfer-stage` needs T landed (`transfer_not_landed`, addendum A).
- **AD-C6.** S8-09-set-readers and S8-14 stay `NOT EXECUTED` until the request-step table names their steps: addendum F4's `rdrs`, and F6's listing verb. The `work` request job passes `--authority-target-file`, and `work_with` refuses an authority for a reader change, so the `work` step can't stand in for `rdrs`.
- **Ask S5** (sent 2026-12-05): the contract table for xfer, work, stage and suffix, in d9-accept's form. Also the source of xfer's TransferRequest bytes: today `transfer-report` produces them, and no request step runs `transfer-report` after the checkpoint.
- **Ask the CI child:** the batch-72 go-gated senders' shapes for Fault and ReadReplicas, and whether the console query with `TimeGenerated` belongs in `s8-log-channel.ps1` or here.
