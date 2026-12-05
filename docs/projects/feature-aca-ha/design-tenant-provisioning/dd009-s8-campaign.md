# DD-009 S8 campaign: the scenario driver (design note)

**Status:** design accepted by the coordinator on 2026-12-05, with rulings on AD-C1 to AD-C6 and on the transfer (section 5). S2 wrote it that day on HA `c75756db`. The code follows it.
- Slice 1 is implemented (section 6): the readers, rows 1-3, S8-01's repetitions, the campaign-driver row and the rows the campaign never drives.
- Slice 2 follows: the transfer (rows 4-10) and `Invoke-VLiteS8Campaign`.
- AD-C7 (section 5) is S2's decision, awaiting the coordinator's confirmation.

The new module is `deploy/azure-container-apps/ha/s8-campaign.ps1`. It drives the live and refusal rows of the scenario table ([`dd009-s8-readiness.md`](dd009-s8-readiness.md) section 6) after `-Mode Run`'s phase 2 ends with a CANDIDATE foundation packet.
- Every Azure effect goes through an injected seam, so `s8-campaign.test.ps1` runs offline on pwsh 7 and Windows PowerShell 5.1.
- The module touches no other file: no QDW, `ci.yml` or product edit.
- The CI child wires one call into `-Mode Run`.

## 1. Entry point

`Invoke-VLiteS8Campaign -Context <map> -Seams <map> [-Result <map>]` returns `$Result`, which it fills as it goes, as phase 2 does. So a caller that catches a stop keeps every row evaluated so far.

It checks every Context field and every seam before its first call. A missing or malformed one refuses with `s8_campaign_refused: <name>`, and nothing has been sent.

| Context field | Source |
|---|---|
| `plan` | phase 2's plan: `runId`, `tenantId`, the run IDs and `requestSteps`; w0's app ARM ID and the qual environment's ARM ID (xfer's target) |
| `ledger`, `persist` | phase 2's `List[object]` and its durable writer |
| `identity` | `inputs.identity`, the run identity that the witness parser checks (`installationId`, `scopeId`, `lineage`) |
| `landed` | the prerequisites the go names as landed (`S5 slice E`, `K2b`) |
| `phase2` | `Invoke-VLiteS8PhaseTwo`'s `Result`: `seed` (its retained receipt's `seed_receipt_digest`), the readbacks of `w0` and `gw`, `writerImageCapacity`, `transferReport` (the `report` step's line, an ArtifactRef; S7a, batch 73), and `foundation`, which must be `result = CANDIDATE` with its `packet`, `digest` and `binding` |
| `notBeforeUtc` | phase 2's start, as UTC on the channel's clock: the lower bound of w0's console reads |
| `seedWindow` | `{startUtc, endUtc}`: the seed execution's `startTime` and `endTime`, which `Invoke-VLiteS8DriverStep`'s result gains from its final execution readback (S7a, batch 73). Each is ARM's ISO 8601 text, with `Z` or an `±hh:mm` offset |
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
- A line the reader can't read caps a row at `INCOMPLETE`, because it may hide a claim (AD-C7). That is a witness line with a foreign identity or a refused event, or a refusal line with a malformed body.
- The campaign never prints anything but `qualification=INCOMPLETE`.

## 3. Evaluation order, inputs, outputs and criteria

The rows are evaluated in the order below, because each needs the ones before it. They are reported in `Get-VLiteS8Scenarios`' order. Every console read is bounded by the channel's own poll bound.

w0's refusal lines are placed against the seed's execution with a margin M of 60 s each way (AD-C1). Lines inside [seed start − M, seed end + M] are recorded but not judged. `TimeGenerated` is the workspace's clock, and the seed window is ARM's.

| # | Row | Step: inputs → outputs | PASS | FAIL | INCOMPLETE |
|---|---|---|---|---|---|
| 0 | campaign-driver (opened) | none: drv executions are collected from here to step 11 | | | |
| 1 | S8-03-authority-missing | ReadConsole on w0 from `notBeforeUtc`, with the markers `{"code":"` (refusals) and `{"event":"writer_image_` (witness lines). The refusal lines before seed start − M are judged | a `{"code":"writer_authority_missing","error":"writer_authority_missing: …","status":503}` line there (`WriterAuthority::refusal_line`, sorted keys), and every refusal line there has that code and status | a claim before T anywhere: a `writer_image_receipt`, or a `writer_image_quarantined` at stage `claimed` (AD-C7). Or a refusal line there with another code or status | no such line there; an unreadable refusal line there; or an unreadable witness line anywhere (AD-C7) |
| 2 | S8-03-seed-claimed | The same read before step 4, polled every 30 s for at most 15 minutes (AD-C2) while row 2 is `INCOMPLETE`. The refusal lines after seed end + M are judged, and the last read decides rows 1 and 2 | a `writer_authority_claimed` line with status 409 there, and every refusal line there has that code and status | a claim before T anywhere, or a refusal line there with another code or status (`writer_authority_missing` included) | no claimed line by the bound, or an unreadable line as in row 1 |
| 3 | S8-02 | ArmGet of w0 and gw; phase 2's capacity file; the lines of rows 1 and 2 | For each app: the readback is the run's app, with one container. Its identity is `UserAssigned` with only its run identity. Every volume is `Secret` or `EmptyDir`, and none names a `storageName`. No environment variable takes a `secretRef`. Every secret is a name only, once, with no `value` or `keyVaultUrl`, and its role's secrets are projected as files (`Assert-VLiteS8SecretProjection`). w0 has its `vlite-data` EmptyDir (`Get-VLiteS8DataVolume`) and passes `--writer-image-capacity-file /run/vlite/writer-image-capacity.json` once; gw never passes that flag. Phase 2's capacity file is retained: its bytes hash to its ArtifactRef. And some w0 line shows a writer start that reached its authority read: `writer_authority_missing`, `writer_authority_claimed`, `writer_image_base_missing` or a claim. Each start checks its capacity file, root, platform and volume before that read (E4c's pinned order). Other refusal codes are recorded as `otherRefusals`, never judged: a code alone can't place them, and a wrong code before the seed already FAILs row 1 | any rule broken, each reported once | an app's readback is missing, the capacity file is not retained, or no start reached its authority read |
| 4 | D9 accept | D9Step with candidate, binding and CollectLive → the acceptance | accepted (`vlite.dd009-d9-accepted/1`) | | |
| 5 | xfer | RequestStep `xfer` with `{request}`: the TransferRequest built from `transferReport` and the plan (section 5), retained → its ArtifactRef. The operation ID is known beforehand: the first 32 hex of SHA-256(`vlite.tenant-operation/1` NUL `cli:tenant-deployment` NUL the idempotency key) | exit 0 with `kind` `transfer`, this tenant, `phase` `reserved` with `observed.reserved`, a `next_step` starting `run tenant-deployment work`, and that operation ID | a refusal; a stale acknowledgement is refused by xfer itself, with no retry and no new job | S5's retry-later codes, or an accepted operation whose reserve or bind did not finish |
| 6 | work (T) | `work` with `{operation_id}`, once (one-shot) → the `vlite.dd009-drv-work/1` line | T landed at E=2: exit 0, or production's routed exit 1 `qualification_missing` ending `T landed and is recorded, but the transfer did not end; operation <id>, attempt <a>, outcome transferred` | `outcome blocked`, or another refusal | `outcome unknown` (T may have been dispatched: read the status, never cancel) |
| 7 | stage | `stage` with `{operation_id}` → `vlite.dd009-c4-stage/1` (`ConvertFrom-VLiteS8C4StageLine`) | exit 0, and the line parses for this operation and tenant | a refusal | S5's retry-later codes |
| 8 | suffix | `ConvertTo-VLiteS8SuccessorRoute` (w0's FQDN, epoch from T, the binding's lineage) → Retain; `New-VLiteS8C4SuffixLiveStage` from the stage line → CollectLive; `suffix` with its seven values → the `vlite.dd009-drv-work/1` line | Pending is expected (33(b)): `suffix_pending` is set, custody kept | S5's contract | S5's contract |
| 9 | S8-03 | the phase-2 seed, rows 6-8 and ReadConsole for `{"base":` | seed Succeeded, T landed at E=2, and w0 printed `writer_image_receipt` with `claim_epoch` 2 and `base.epoch` 1; the suffix's state is recorded | a receipt at another epoch, or a second receipt at E=2 | no receipt by the bound |
| 10 | S8-04 | ReadConsole for `{"admission_record":`; ReadReplicas sampled every 2 s from T until w0 is ready, each sample's time recorded | after the receipt, `writer_first_head_published`, then `writer_archive_baseline_confirmed`, each at epoch 2 with the receipt's `attempt_prefix`; a not-ready sample inside [receipt + U, confirmation − U]; no ready sample before confirmation − U; and a ready sample after confirmation + U, within the bound | a ready sample before confirmation − U, or an S3 event at another epoch or attempt | no sample inside the window, or a missing event (AD-C3) |
| 11 | S8-01 | for each of `revision-restart`, `replica-deletion`, `emptydir-loss` and `scale-zero-one` on w0, in order: ArmGet the active revision; ReadReplicas before; `Get-VLiteS8FaultActions`, then `Assert-VLiteS8FaultActionScope` over the placeholder form; then the revision substituted, and each action through Fault; ReadReplicas until a new replica; ReadConsole for its refusal | each repetition `PENDING` (33(d)), recording app, revision, the replicas and containers before and after (name, container ID, restart count, ready), the new replica's `writer_authority_claimed` line, and the suffix's Pending; nothing is inferred as disposal (33(a)); the image digest of each revision is the receipt's; gw's identity is recorded at each repetition | a receipt or ready from a post-fault replica | no new replica, or no refusal line, by the bound |
| 12 | S8-09-set-readers | none in this delivery; the RequestStep hook stays | | | `NOT EXECUTED` (AD-C6): residual R-C1 |
| 13 | S8-14 | none: w0 prints no line for its skipped scheduled collection; a drift guard pins that | | | `NOT EXECUTED` (AD-C6): residual R-C2 |
| 14 | campaign-driver (closed) | the ledger's drv records (the latest record per operation) and ListExecutions on each request job | every started drv execution has exactly one execution and a terminal status, `Succeeded` or `Failed` (Failed is a result); the job is never faulted (F6) | two executions for one start, or an execution on a job with no start | an Unknown start, or no terminal status (`Stopped` included) |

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
- **The transfer (coordinator rulings, 2026-12-05, over S5's contract at HA `c75756db`).**
  - **The report.** S7a adds a fourth phase-2 driver step, `report` (`transfer-report`, mirroring `binding`), after `control` and before the checkpoint, in batch 73. Its line's exact bytes arrive as phase 2's result field `transferReport`, an ArtifactRef. d9-accept writes neither the authority record nor the published control snapshot, so the report is still exact at xfer.
  - **xfer's TransferRequest.** The acknowledgement is the report's `report_id`, `epoch` and `revision`. The report gives six target fields: `installation_id`, `scope_id`, `lineage`, `authority_store_id`, `authority_prefix` and `lifecycle_generation`. The other four come from phase 2's retained values, never from an Azure read after the checkpoint:
    - `app_resource_id`: w0's app ARM ID, exactly as the plan writes it;
    - `environment_resource_id`: the qual environment's ARM ID from the plan;
    - `target_id`: w0's app name, `vha-s8-<runId>-w0`, the leaf of `app_resource_id`. S5 may overrule it with a product meaning;
    - `route_receipt_digest` (decision 23(d)): a bootstrap transfer of a never-activated tenant carries lowercase hex SHA-256 over the ASCII bytes `vlite.not-activated/1`, LF, then the seed step's retained receipt's `seed_receipt_digest` as lowercase hex. The product checks it only for form and through whole-binding equality, so slice 2 pins the formula with a golden vector.
  - **S5's answer on those four.** Before the suffix, none is checked beyond form and whole-binding equality. At the suffix, CR-I8-2's check 2 requires the successor route's writer to be `https://` with at least three DNS labels, the first equal to `app_resource_id`'s leaf. So the route names w0's FQDN.
  - **Outcomes.** A stale acknowledgement is refused by xfer itself: the row is then FAIL or INCOMPLETE per the contract, with no retry and no new job. A routed T exits 1 with `qualification_missing … T landed and is recorded … outcome transferred`, which is T done. `work --request` is one-shot. The suffix needs the approved W1b, so it runs only in the campaign.
  - **The suffix's outcome, ruling (a).** `work`'s drv forms print a first stdout line, `vlite.dd009-drv-work/1 <JCS>`, on every outcome, the routed T's exit 1 included. It carries at least `outcome`, `operation_id`, `attempt` and `transfer.{epoch, phase_two_operation_id, ended, suffix_pending}`. It is S5's amendment, a new section after section I of `dd009-d9-v1-values.md`. Option (b), a `stage` probe, is rejected: a `stage` spends an n, records C4 and restages just to read. Slice 2 builds against a seam until S5's SHA lands.
- **AD-C7 (S2's decision, for the coordinator's confirmation): a claim is a receipt, or a quarantine at stage `claimed`.**
  - `claimed()` (`image.rs`) sets the stage to Claimed before it writes `receipt.json`. So a failed receipt write leaves a `writer_image_quarantined` line at stage `claimed` and no receipt line. Rows 1 and 2 (a claim before T) and S8-01 (a post-fault replica that claimed again) therefore count both.
  - A witness line the reader can't read may hide a claim. It caps rows 1 and 2, and the S8-01 repetition it belongs to, at `INCOMPLETE`.
- **Asks still open:**
  - **S5:** the `vlite.dd009-drv-work/1` amendment's SHA and its final field set.
  - **The CI child:** the batch-72 go-gated senders' shapes for Fault and ReadReplicas; where the console query with `TimeGenerated` lives, and its Plan admission. (`seedWindow` is answered: S7a, batch 73.)

## 6. Slice 1: code and evidence

Slice 1 adds two files and changes no other: `s8-campaign.ps1` and `s8-campaign.test.ps1`.

**The module.**
- **The readers.**
  - `ConvertTo-VLiteS8CampaignTime` reads ISO 8601 with `Z` or an `±hh:mm` offset, as UTC. A time without an offset is ambiguous, so it refuses.
  - The refusal line and the S3 admission line are read with exactly the keys the product prints, sorted.
  - `Get-VLiteS8CampaignConsoleQuery` is closed over the campaign's markers. The console reader refuses a row of another environment, app, revision or replica, or with a malformed time or log. It orders lines stably by `TimeGenerated`.
- **Rows 1 and 2:** `Get-VLiteS8CampaignSeedRows` and `Invoke-VLiteS8CampaignSeedRefusals` (AD-C1, AD-C2).
- **Row 3:** `Test-VLiteS8CampaignApp` and `Get-VLiteS8CampaignS802`.
- **S8-01:** the revision and replica readers, and `Invoke-VLiteS8CampaignFault` (AD-C4). They are written against assumed Fault and ReadReplicas shapes until the CI child answers.
- **Row 14:** `Get-VLiteS8CampaignDriverRow`. **The rows the campaign never drives:** `New-VLiteS8CampaignRows`.

**Drift guards.** The suite reads the product's sources, and fails if any of these changes:
- `WriterAuthority::refusal_line`'s body; `refusal_status`'s statuses for the three codes the campaign reads; and `vlite-server.rs` printing a failed start's refusal line once;
- `Cargo.toml` without `preserve_order`, so keys print sorted and a line's first key names its kind;
- the S3 latch events: `log_fields`' keys, and `archive_event` and `archive_event_because`, printed unwrapped through `log_stderr`, `logs::stderr` and `stderr_with_fields`;
- R-C2's premise in `run_job`;
- the residual rows, and the console's columns.

**Evidence** (pwsh 7.6.10 and Windows PowerShell 5.1.26100.9711):
- **Red first.** Against stubs, the suite failed on both shells, with exit 1:
  - with empty functions and no constants, at the suite's line 144: "Cannot index into a null array";
  - with the constants kept and the functions empty, at the first behaviour check: "a time prints with seven fraction digits and its Z (got '', wanted '2026-12-05T10:00:00.0000000Z')".
- **Green:** 443 checks on each shell.
- **Mutants.** The suite's table holds 98 single-edit mutants and a comment-only control. Each runs the whole suite in its own process (`-Mutation <name>`; `-Mutants` runs them all).
  - The first round killed 97 on each shell. `consoleRevision`, which drops the revision-name check, survived: each foreign-revision case also broke its replica name, so the replica check refused it first. Each of those cases now keeps a replica name that follows its revision.
  - The second round killed all 98 on each shell, and the control survived.
  - Two edits are equivalent, recorded and not run: `\d` for `[0-9]` in the time grammar (the parse's refusal subsumes it), and dropping the fault path's placeholder-once check (`Assert-VLiteS8FaultActionScope` subsumes it).
- **s8-ordinal:** no violations in `s8-campaign.ps1` (69 checks).
