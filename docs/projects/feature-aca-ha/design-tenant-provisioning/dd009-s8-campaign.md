# DD-009 S8 campaign: the scenario driver (design note)

**Status:** design accepted by the coordinator on 2026-12-05, with rulings on AD-C1 to AD-C8 and on the transfer; on 2026-12-06 on AD-C9 to AD-C11, AD-C8's two extensions, R-C4 and X1's detail; and in the review of `d511bed0` on N1 and N2, and of `6559039a` on S8-04's sampling start (R-C6), the shell and D3; and on 2026-12-07 on S2's six readings of commit C and, in the review of `2fe27f76`, on C1 to C5 and a stopped row's FAIL (section 5). S2 wrote it on HA `c75756db`. The code follows it.
- Slice 1 (section 6) and slice 2 (section 7) are implemented: the readers, every driven row, the transfer, `Invoke-VLiteS8Campaign` and its `-Mode Plan` commands.
- The coordinator's review of slice 1 (`73b32006`) is applied, test-first, and so are the later rulings: the serving read split into S3's admitted reads, and X1, no seam throw caught (section 7).
- Commit B (`6559039a`, section 8) applies the 2026-12-06 rulings and S7a's batch-73 fields: every row's evidence, the seed window from phase 2's seed step, AD-C10's coverage rule, S8-01 `INCOMPLETE` on a stop, and the recorded shell. `bdd5bdae` merges HA `7acc113c` (batch 72) into it.
- Commit C (section 9) applies the reviews of `d511bed0` and of commit B (`6559039a`), test-first:
  - a stop at S8-01 keeps a repetition's FAIL (N1);
  - S8-03 is judged again through S8-01's final sweep, which reads from phase 2's start (N2);
  - every reference a seam hands out is in some row's evidence (N3), except a work run's readiness reads when T doesn't land, which no row listed until commit D (C3);
  - S8-04's bounds and its coverage rule are tested on both sides of each sample (N4), and the coverage rule to the tick (B5);
  - X1 holds at every S8-01 call site (N5);
  - ListExecutions' answer is taken as sent (N6; commit D replaces ListExecutions, reading 6);
  - T's epoch is checked before its journal (N7);
  - the Plan listing has the reservation claim's publish (N8);
  - each work run keeps its own readiness, and S8-04 lists every run's reads (B1);
  - a stop keeps every reference handed out before it, in the undecided rows it serves (B2), and one test checks every reference over the worlds it names (B3), to which commit D adds those where T doesn't land (C3);
  - the seed window refuses a missing start, and a caller's `seedWindow` is never read (B4);
  - S8-04 records work's end beside the receipt and the confirmation (R-C6).
- Commit C is `2fe27f76`. `ff0741d7` merges HA `45bec5b3` (batch 72b) into it, which touches none of its files.
- Commit D (section 10) applies, test-first, the coordinator's rulings of 2026-12-07 on S2's six readings of commit C and on the review of commit C (`2fe27f76`):
  - on a stop, an undecided row whose reads so far already meet one of its FAIL criteria is `FAIL`, the stop added to its reason (ruling 6, N1's principle); otherwise a row that was read for ran, so it is `INCOMPLETE` with the stop as its reason; a row with nothing read for it stays `NOT EXECUTED` (reading 4, refined);
  - row 14 reads each request job's executions listing through ArmGet's `executions` kind and judges it from its bytes, and ListExecutions leaves the seam set (reading 6);
  - `Read-VLiteS8CampaignConsole`'s holder is a named, optional last parameter, so S3's positional call reads as before (C1);
  - each of the final sweep's lines is judged by one row: S8-03 those before the first fault's window − U, S8-01 those from it on (C2);
  - S8-04 keeps a work run's readiness reads when T doesn't land, and every reference is checked in those worlds too (C3);
  - the evidence's wording (C4), and two more cases (C5).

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
| `phase2` | `Invoke-VLiteS8PhaseTwo`'s `Result`: `seed`, the seed step's result, whose `startTime` and `endTime` (its execution's, from its final readback, as ARM's ISO 8601 text with `Z` or an `±hh:mm` offset; S7a, batch 73) are rows 1 and 2's seed window; `product`, whose retained `seed_receipt` gives its `seed_receipt_digest`; `writerImageCapacity`; `report` and `transferReport` (the `report` step's line and its ArtifactRef; S7a, batch 73); and `foundation`, which must be `result = CANDIDATE` with its `packet`, `digest` and `binding` |
| `notBeforeUtc` | phase 2's start, as UTC on the channel's clock: the lower bound of w0's console reads |
| `candidate` | `New-VLiteS8D9Candidate`'s result, which the caller assembles |
| `bindingRef` | the campaign binding's retained ArtifactRef |
| `successor` | `{fqdn, audience}`: w0's ingress FQDN from its ledgered readback, and the plan's writer audience (CR-I8-2) |

| Seam | Wired by | Request → answer |
|---|---|---|
| `RequestStep` | the caller, over `Invoke-VLiteS8RequestStep` | `(step, values)` → `{step, n, job, execution, status, request}`, for xfer, work, stage and suffix; also `rdrs` and S8-14's step once the table names them |
| `D9Step` | the caller, over `Invoke-VLiteS8D9Step` | D9 accept → `{acceptance}` |
| `CollectLive` | the caller, over `New-VLiteS8C4Live` and ReadRaw | the suffix's live stage → `{Ref}`, its packet |
| `ReadOutput` | `Read-VLiteS8StepOutput` over the run's channel | `{job, execution, markers, notBeforeUtc}` → `{status, lines, query, response}`: a step's marker line |
| `ReadConsole` | S3's `New-VLiteS8CampaignSeams` over the log channel's Send; the query text is the campaign's own | `{app, query, notBeforeUtc}` for S3's three admitted w0 reads, (w0, refusal and witness), (w0, witness) and (w0, admission), or a refused step's `{job, execution, query, notBeforeUtc}` (AD-C9) → `{rows, evidence}`, each row with `TimeGenerated`, `RevisionName` and `ContainerGroupName` |
| `ArmGet` | S3's seams, over the Run transport | `{kind = app or revisions, role = w0 or gw}`, or `{kind = executions, job}` with a request job's name (reading 6) → `{status, bytes, evidence}`: the app's exact GET, its revisions list, or the job's executions list (`Get-VLiteS8ArmJobPath <id> 'executions'`) |
| `ReadReplicas` | S3's seams, over the Run transport | `{role, revision}` → `{status, bytes, evidence}`: the revision's replicas, with container identity and readiness |
| `Fault` | S3's seams, over a Run transport built with `New-VLiteS8ArmTransport -RunFaultIds` (this run's w0 and gw only). The go check is `New-VLiteS8ArmSender -GoMode 'Run'` | `{method = POST, path}` → `{StatusCode, evidence}`: a revision action |
| `Retention` | the C4 retention (`New-VLiteS8C4Retention`: content-addressed, create-only) | evidence bytes, xfer's request and the successor route |
| `StepGate`, `Clock`, `Sleep` | Run's gate; the channel's clock | before each step that starts Azure work; polling bounds |

The ArmGet, ReadReplicas, Fault and ReadConsole shapes are the CI child's answer of 2026-12-05. S3 builds them in `s8-campaign-seams.ps1` (`New-VLiteS8CampaignSeams -Transport -LogChannel -Plan -Retention`). ArmGet's `executions` kind is the coordinator's of 2026-12-07 (reading 6), in the shape S2 proposed to S3: exactly `{kind, job}`, `job` one of the plan's request jobs by its name, answered like `revisions`. ListExecutions is no longer a seam. S3 pushed the kind in that shape (`mahpate-ha-s3-campaign-seams` = `98100077`, code `98d9494f`): one GET of the job's executions path, never retried; a 404 is an answer, a body with a `nextLink` comes back as sent, and no answer returns evidence only. S3's construction is stricter than the shape: it refuses a plan whose request-step entry names a step outside `VLiteS8RequestSteps`, a name that isn't a string or appears twice, or an ID that isn't exactly the run's job of that name. Phase 2's plans pass.

S3's suite also calls the console reader by position: `Read-VLiteS8CampaignConsole $Seams $App $Markers $NotBeforeUtc $Identity`. Its holder is a named, optional last parameter (`-Holder`), so that call reads exactly as it did before commit C, and `-Holder $null` is no holder (C1).

A seam's throw is its refusal: the go, the Run POST gate, a token failure, the transport's or the seams' own refusals (S3's F1). Nothing in the campaign catches one (X1, coordinator 2026-12-06), so it stops the campaign with the seam's own message. No answer is an answer without a status: ArmGet's and ReadReplicas' are unreadable, and Fault's, with no `StatusCode`, leaves the fault's outcome unknown. ReadConsole never answers without rows: after three GETs with no answer it refuses.

## 2. Statuses

- Each driven row ends `PASS`, `FAIL`, `INCOMPLETE`, `PENDING` or `NOT EXECUTED`.
  - A refusal row passes only on its one exact code (section 6 of the readiness report).
  - A missing observation is `INCOMPLETE`, never an inferred pass (protocol section 5).
- Rows that aren't driven carry their table disposition:
  - `blocked` is `NOT EXECUTED` (33(d));
  - `offline`, `incomplete` and `not-passed` keep their own disposition.
- A driven row whose `requires` isn't in `landed` is `NOT EXECUTED`, with `waits for <prerequisite>`.
- A stop leaves each undecided row `FAIL`, `<fail>; then <stop>`, if its reads so far already meet one of its FAIL criteria (ruling 6); otherwise `INCOMPLETE`, with the stop as its reason, if anything was read for it; and `NOT EXECUTED`, `stopped at <row>`, if nothing was (reading 4, refined). Decided rows keep their status (section 3).
- A line that may hide a claim caps a row at `INCOMPLETE`, never more (AD-C7, AD-C8):
  - an unreadable witness line: a witness-marked line that is not exactly one event S2 prints (a foreign identity, a refused or unknown event, or no event), or a refusal line with a malformed body;
  - a `writer_image_quarantined` line at stage `restored`, which may be a landed claim (AD-C8).
- The campaign never prints anything but `qualification=INCOMPLETE`.

## 3. Evaluation order, inputs, outputs and criteria

The rows are evaluated in the order below, because each needs the ones before it. They are reported in `Get-VLiteS8Scenarios`' order. Every console read is bounded by the channel's own poll bound.

w0's refusal lines are placed against the seed's execution with a margin M of 60 s each way (AD-C1). Lines inside [seed start − M, seed end + M] are recorded but not judged. `TimeGenerated` is the workspace's clock, and the seed window is ARM's.

| # | Row | Step: inputs → outputs | PASS | FAIL | INCOMPLETE |
|---|---|---|---|---|---|
| 0 | campaign-driver (opened) | none: drv executions are collected from here to step 11 | | | |
| 1 | S8-03-authority-missing | ReadConsole on w0 from `notBeforeUtc`, with the markers `{"code":"` (refusals) and `{"base":` (witness lines). The refusal lines before seed start − M are judged | a `{"code":"writer_authority_missing","error":"writer_authority_missing: …","status":503}` line there (`WriterAuthority::refusal_line`, sorted keys), and every refusal line there has that code and status | a claim before T anywhere: a `writer_image_receipt`, or a `writer_image_quarantined` at stage `claimed` (AD-C7). Or a refusal line there with another code or status | no such line there; an unreadable refusal line there; or, anywhere, an unreadable witness line (AD-C7) or a quarantine at stage `restored` (AD-C8) |
| 2 | S8-03-seed-claimed | The same read before step 4, polled every 30 s for at most 15 minutes (AD-C2) while row 2 is `INCOMPLETE`. The refusal lines after seed end + M are judged, and the last read decides rows 1 and 2 | a `writer_authority_claimed` line with status 409 there, and every refusal line there has that code and status | a claim before T anywhere, or a refusal line there with another code or status (`writer_authority_missing` included) | no claimed line by the bound, or a line as in row 1 that may hide a claim |
| 3 | S8-02 | ArmGet of w0 and gw; phase 2's capacity file; the lines of rows 1 and 2 | For each app: the readback is the run's app, with one container. Its identity is `UserAssigned` with only its run identity. Every volume is `Secret` or `EmptyDir`, and none names a `storageName`. No environment variable takes a `secretRef`. Every secret is a name only, once, with no `value` or `keyVaultUrl`, and its role's secrets are projected as files (`Assert-VLiteS8SecretProjection`). w0 has its `vlite-data` EmptyDir (`Get-VLiteS8DataVolume`) and passes `--writer-image-capacity-file /run/vlite/writer-image-capacity.json` once; gw never passes that flag. Phase 2's capacity file is retained: its bytes hash to its ArtifactRef. And some w0 line shows a writer start that reached its authority read: `writer_authority_missing`, `writer_authority_claimed`, `writer_image_base_missing` or a claim. Each start checks its capacity file, root, platform and volume before that read (E4c's pinned order). Other refusal codes are recorded as `otherRefusals`, never judged: a code alone can't place them, and a wrong code before the seed already FAILs row 1 | any rule broken, each reported once | an app's readback is missing, the capacity file is not retained, or no start reached its authority read |
| 4 | D9 accept | D9Step with candidate, binding and CollectLive → the acceptance | accepted (`vlite.dd009-d9-accepted/1`) | | |
| 5 | xfer | RequestStep `xfer` with `{request}`: the TransferRequest built from `transferReport` and the plan (section 5), retained → its ArtifactRef. The operation ID is known beforehand: the first 32 hex of SHA-256(`vlite.tenant-operation/1` NUL `cli:tenant-deployment` NUL the idempotency key). Every attempt names the same retained request, so a retry accepts the same operation | accepted: exit 0, which xfer gives only after its reserve and its bind (`admin.rs` `Command::Transfer`) | a Failed execution whose `{"error"}` line (AD-C9) carries a code that says something about the product. A stale acknowledgement is refused by xfer itself, with no retry and no new job | no terminal status; no refusal line by the bound (15 minutes), or an unreadable one; or a retry-later code (`admin_dir_busy`, `drv_request_missing`, `drv_request_unavailable`) or an `_unavailable` or `_indeterminate` code on both attempts: the first takes the next n, once |
| 6 | work (T) | `work` with `{operation_id}` → the `vlite.dd009-drv-work/1` line (amendment A, section J). One-shot once it reaches its transfer; a refusal with a retry-later code before that takes the next n, once. w0's readiness is sampled from the run's end (AD-C10) | T landed at E=2: `outcome` `transferred` with `transfer.journal_recorded` true and `transfer.epoch` 2. Production's routed exit 1, `code` `qualification_missing` with `transfer.ended` false, is T's success | `outcome` `blocked`; a refusal whose code says something about the product; or T at an epoch other than 2, whatever `journal_recorded` says (N7) | `outcome` `unknown` (T may have been dispatched: read the status, never cancel); `unrecorded` (T landed at E=2, but this operation's journal doesn't record it); no line, an unreadable one, or one that contradicts the exit status or names another operation or tenant |
| 7 | stage | `stage` with `{operation_id}` → `vlite.dd009-c4-stage/1` (`ConvertFrom-VLiteS8C4StageLine`), with the same retry rule as xfer | exit 0, and the line parses for this operation and the binding: the suffix runs | none: a refusal is the suffix's recorded state (33(b)) | none: no line, an unreadable one or a retry-later code twice is the suffix's recorded state, and the suffix doesn't run |
| 8 | suffix | `ConvertTo-VLiteS8SuccessorRoute` (w0's FQDN, epoch from T, the binding's lineage) → Retention; `New-VLiteS8C4SuffixLiveStage` from the stage line → CollectLive; `suffix` with its seven values → the `vlite.dd009-drv-work/1` line | Pending is expected (33(b)): `suffix_pending` is set, custody kept. Its state is recorded, never judged | none (33(b)) | none (33(b)) |
| 9 | S8-03 | the phase-2 seed, rows 5-8, and two of S3's admitted ReadConsole reads each poll, (w0, witness) then (w0, admission), each keeping only its own marker's lines, an unreadable one included. Polled every 30 s until a receipt at E=2 and its attempt's baseline confirmation read, at most 20 minutes. Then S8-01's final sweep, the campaign's last console read, judges the row again over the sweep's lines from phase 2's start up to the first fault's window − U, the serving attempt's own lines excluded (N2); the lines from there on are S8-01's alone (C2) | seed Succeeded, T landed at E=2, and w0 printed `writer_image_receipt` with `claim_epoch` 2 and `base.epoch` 1, its only claim through the final sweep; the suffix's state is recorded | a claim at another epoch, a second attempt's claim at E=2, or a claim at E=2 without its receipt; or another attempt's claim in its span of the final sweep (N2, C2). Before T, the transfer's own FAIL (rows 5-6) | no receipt by the bound; an unreadable witness line; a quarantine at stage `restored` (AD-C8, extended to this row; confirmed 2026-12-06); either of those, from another attempt, in its span of the final sweep (N2, C2); or the transfer's own INCOMPLETE |
| 10 | S8-04 | row 9's (w0, admission) lines; ReadReplicas sampled every 2 s from work's end (AD-C10) until a ready sample at least 2U after the first ready answer, at most 15 minutes, each sample's request and response times recorded (R-C3) | after the receipt, `writer_first_head_published`, then `writer_archive_baseline_confirmed`, each at epoch 2 with the receipt's `attempt_prefix`; a not-ready sample inside [receipt + U, confirmation − U]; no ready sample before confirmation − U; and a ready sample after confirmation + U, within the bound; and readable samples requested at or before receipt + U and no more than U apart through confirmation + U (AD-C10's coverage rule). The row corroborates S3's offline latch tests and doesn't replace them (R-C3) | a ready sample before confirmation − U, or an S3 event at another epoch or attempt | samples that don't cover [receipt + U, confirmation + U]: `window not covered from <t>` (AD-C10); no not-ready sample inside the window; an unreadable S3 line; or a missing event (AD-C3). The row records work's end (`workEnded`), the receipt and the confirmation beside its samples, so a window that closed before sampling began shows as such (R-C6) |
| 11 | S8-01 | for each of `revision-restart`, `replica-deletion`, `emptydir-loss` and `scale-zero-one` on w0, in order, behind the gate: ArmGet w0's one active revision; ReadReplicas before; `Get-VLiteS8FaultActions`, then `Assert-VLiteS8FaultActionScope` over the placeholder form; then each action, the revision substituted, through Fault (scale-zero-one waits for no replicas between its deactivate and its activate). Then the window: w0's lines from the repetition's start − U, from any replica, read every 30 s, and its replicas every 10 s, until a `writer_authority_claimed` line more than U after the fault from a replica no read before the fault listed, or 600 s. Then w0's replicas once more, and gw's. After the last repetition, a sweep: one more console read, a poll later, from phase 2's start, and S8-01's last call. S8-01 judges its lines from the first fault's window − U on, and S8-03 those before it, so each line is one row's (N2, C2) | none: each repetition is `PENDING` (AD-C4, 33(d)). It records the app, the revision, the replicas and containers before and after (name, container ID, restart count, ready), the replicas listed only after the fault, the closing refusal, every console read's evidence, gw's revision and replicas, and the suffix's state. Nothing is inferred as disposal (33(a)) | a claim (AD-C7) in the window from any w0 replica, of an attempt other than S8-03's receipt's; a w0 container ready after the fault that wasn't ready, unchanged, before it; w0 or gw without exactly one active revision of the phase-1 image; the sweep reading such a claim; or a stop after a repetition FAILed, that FAIL kept (N1) | a line that may hide a claim (AD-C7, AD-C8), in the window or the sweep; no closing refusal by the bound; a container ready before the fault still ready, unchanged, at the end (AD-C11); an unreadable read, a paged list included; a fault refused with a 4xx; or a stop once a repetition began, none FAILed (X1's detail, N1) |
| 12 | S8-09-set-readers | none in this delivery; the RequestStep hook stays | | | `NOT EXECUTED` (AD-C6): residual R-C1 |
| 13 | S8-14 | none: w0 prints no line for its skipped scheduled collection; a drift guard pins that | | | `NOT EXECUTED` (AD-C6): residual R-C2 |
| 14 | campaign-driver (closed) | the ledger's drv records (the latest record per operation), and each request job's executions listing: ArmGet's `executions` kind by the job's name, once each, in plan order, judged from its bytes (reading 6). Status 200 and one JSON object whose `value` lists every execution by its string name, on one page, is the job's listing; a 404 is an absent job | every started drv execution has exactly one execution and a terminal status, `Succeeded` or `Failed` (Failed is a result); the job is never faulted (F6) | two executions for one start, or an execution on a job with no start; a started job listed without its execution included | no drv start recorded; an Unknown start, or no terminal status (`Stopped` included); a listing that can't be read: a `nextLink`, a malformed body, another status or no answer (no PASS can rule out an execution there); or a started job that still exists (its latest record not `Absent` with cleanup `Confirmed`) without its executions listing, a 404 included. The listings' IDs are read without regard to case; an ID listed in two cases refuses |

**Stops.**
- A seam throw, D9's `s8_d9_step_stopped`, a request step's Unknown start, or a contract defect stops the campaign with `s8_campaign_stopped: <row>: <message>`. Every row not yet decided then keeps what was read for it (its evidence, below), and is decided from it (coordinator, 2026-12-07: ruling 6, by N1's principle, and reading 4, refined by X1's principle). Decided rows keep their status.
  - If its reads so far already meet one of its FAIL criteria, as its own judgment decides them, the row is `FAIL`, `<fail>; then <stop>`, with that judgment's observations: no later read could undo it. Rows 1 and 2 are judged over their poll's reads so far, S8-03 over its serving reads so far, and row 14 over its listings so far. Which FAILs stand, and why the others don't, is in section 5.
  - Otherwise, if anything was read for it, it ran, so it is `INCOMPLETE` with the stop as its reason; with nothing, it is `NOT EXECUTED` with `stopped at <row>`.
  - S8-01 ran, so it is derived from its repetitions so far (X1's detail, N1). A FAIL stands, its reason `<fault>: <reason>; then <stop>`; otherwise the row is `INCOMPLETE` with the stop as its reason. Its repetitions and their evidence are kept.
  - No seam's throw is caught, at any call site (X1, N5), so the message is the seam's own, and no seam is called after it.
  - A stop before S8-01's final sweep leaves S8-03 as its serving reads judged it, and its `judged` span says so (N2).
  - Every row the stop leaves undecided keeps what was read for it before the stop, as listed under **Evidence** (B2). So does S8-01, its repetitions' reads, then the sweep's.
- So does a fault whose outcome is unknown: an answer other than 200, 202, 204 or a 4xx, one without a `StatusCode` (no answer) included. It may have applied, so no further fault is sent. S8-01 keeps every repetition so far, that one with its answer. A Fault seam's throw is its refusal: the repetition keeps the attempted action and no answer.
- Rows 5-8 need row 4 accepted. Rows 9-11 need T landed. Row 11 needs row 9's receipt: w0 must have served before it is faulted.

**Evidence.** Each read's query and response bytes are retained create-only (the channel's retention and Retention), and so is every ArmGet, ReadReplicas and Fault body. Each row lists the ArtifactRefs of the reads it was decided from, in call order and without nulls (`Add-VLiteS8CampaignEvidence`):
- rows 1 and 2: their console reads;
- S8-02: every read of rows 1 and 2's poll (it judges the last one's lines), then w0's and gw's app readbacks;
- S8-03: its request steps' reads (a refused xfer's or stage's refusal reads; work's, stage's and the suffix's output reads), then the serving reads, then the final sweep's (N2);
- S8-04: every work run's readiness reads (its revisions, then every sample), in run order (B1), then the serving reads. It judges the last run's samples. When T doesn't land, the row stays `NOT EXECUTED` and still lists every run's readiness reads (C3);
- S8-01: each repetition's ArmGet, ReadReplicas, Fault and console answers, in call order, then the sweep's;
- campaign-driver: each request job's executions listing, in plan order (reading 6).

Each read's evidence joins its holder as it arrives, before its rows are read, so a read the campaign refuses keeps its reference too (B2). Each holder exists from before its first call. The steps' records (each work run's readiness on its own) are in the result's `steps`, and S8-01's repetitions in its observations. The others are the campaign's locals: rows 1 and 2's poll, S8-02's reads, the serving poll, the sweep and row 14's listings (C4). On a stop, the catch attaches each open holder to the undecided rows it serves, in the order above.

Campaign-world cases check that every reference a seam hands out is in some row's evidence (N3, B3). They cover the happy path; a work, an xfer and a stage run that each take their next n; a refused xfer; five worlds where a work run ends but T doesn't land (T blocked, T unrecorded, work refused with a product code, a retried work run that never ended, and T at epoch 3; C3); and a stop in each holder: rows 1 and 2's poll, S8-02, a refused xfer's reads, readiness (a retried work run's second included, C5), the serving poll, the sweep (its read throwing, or refused by the campaign) and row 14's listings, plus a refused console row and a refused step row.

## 4. Result

`$Result.campaign` holds `schema` (`vlite.s8-campaign/1`), `shell`, `rows`, `steps`, `transfer` and `stop`.
- `shell` is the shell that ran the campaign, `<PSEdition> <PSVersion>`, since the JSON reader differs by shell (R-C4).
- `rows`, in table order, each `{id, disposition, status, reason, observations, evidence}`. S8-04's observations add `workEnded`, the judged work run's end as the campaign saw it, beside the receipt, the first head and the confirmation (R-C6). S8-03's observations add two (N2):
  - `judged`: the span its reads judged, `{by, from, through}` by the serving reads, then `{by, from, before}` by S8-01's final sweep, whose span ends before the first fault's window − U (C2);
  - `sweep`, `{lineCount, claims, capped}`, once the sweep judged it. S8-01's sweep records the same as `s803`, with its span's `from` and `before`.
- `steps`, in run order: d9's attempts and each request step's record. Each work run's record that ended carries its own `readiness`, `{workEnded, revision, samples, reason, evidence}` (B1).
- `transfer` is where the transfer got (rows 5-8), or null before it. Its `readiness` is the last work run's, the one S8-04 judges.
- `stop` is null or the stop message.

`Get-VLiteS8CampaignCommands -Plan` lists the campaign's own requests for `-Mode Plan`, in the CI child's admission form (`Assert-VLiteS8CommandScope -Campaign`, batch 73). Each is a `New-VLiteS8ArmCommand` or `New-VLiteS8UrlCommand` entry with phase `run`, the row it serves as its step, and no body:
- **S8-03-authority-missing and S8-02:** w0's console query; the exact GETs of w0 and gw.
- **S8-03:** each xfer and stage job's refusal-line query (AD-C9); each work, stage and suffix job's output query; the retention's three publishes (the transfer request, the successor route, and the reservation claim that the suffix-live stage republishes; N8) with their readbacks; w0's (w0, witness) query.
- **S8-04:** w0's (w0, admission) query; w0's revisions and its replicas.
- **S8-01, per fault:** the revisions of w0 and gw, w0's replicas, the fault POSTs (exactly `Get-VLiteS8FaultActions`' paths, with the `<revision>` placeholder), w0's console query, and gw's replicas.
- **campaign-driver:** each request job's executions list, ArmGet's `executions` kind (reading 6).

Only w0 and gw are read. The scope compares exact strings, so `Get-VLiteS8CampaignQueryUrls -Plan` returns the fixed set of query URL templates, by name, a pure function of the plan. w0's three console reads come first, in S3's order: `w0-console`, `w0-witness` and `w0-admission`. Each is `Get-VLiteS8LogUrl`'s, cut at `&timespan=` and given `&timespan=<timespan>`, as `Get-VLiteS8ProbeQueryUrl` builds its own; a step's query also carries `<execution>`. Run time fills in only those placeholders. The request steps' commands are already `Get-VLiteS8RequestStepCommands`', and D9's and CollectLive's are their owners'.

## 5. Rulings (coordinator, 2026-12-05 to 2026-12-07) and residuals

- **AD-C1, approved with M = 60 s.**
  - w0's refusal lines inside [seed start − M, seed end + M] are recorded but not judged: a restart between seed-publish's create and its claim can print `writer_image_base_missing` (S8-03-fresh-install's state).
  - If no judgeable line precedes seed start − M, row 1 is `INCOMPLETE` (the coordinator's addition).
  - The seed window is the seed execution's `startTime` and `endTime`, from its final execution readback. Phase 2's seed step result carries them (S7a, batch 73: `mahpate-ha-s7a-report-step` = `97114f92`), and the campaign reads them there; there is no separate `seedWindow` input.
- **AD-C2, approved.** Row 2 waits at most 15 minutes for a claimed line before D9, because w0's restart back-off spaces its lines. Without one, row 2 is `INCOMPLETE` and the campaign goes on.
- **AD-C3, approved.** Readiness is sampled inside the window as densely as the ARM read budget allows, and each sample's time is recorded. The row is `INCOMPLETE` when no sample falls inside.
  - The window compares the harness clock with the workspace's `TimeGenerated`, so it is widened by U = 5 s each way: a not-ready sample counts only inside [receipt + U, confirmation − U]. A ready sample before confirmation − U is a `FAIL`.
  - w0's Startup and Readiness probes are `GET /ready` (`templates.ps1`), so a replica's `ready` reflects the S3 latch. The startup budget, at most 100 s, bounds the window.
  - Samples are taken every 2 s from T until w0 is ready, a parameter of the module.
- **AD-C4, approved.** S8-01's repetitions are `PENDING`, because a held bootstrap custody is never shown to be disposed (33(a) and 33(d)). The review of `73b32006` widened the window that judges them (section 7, AD-C11).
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
  - **xfer's TransferRequest.** xfer copies the line's `acknowledgement` verbatim: `{expected_epoch, expected_revision, report_id}`, with `expected_epoch` decimal text (S5's amendment A). The report gives six target fields: `installation_id`, `scope_id`, `lineage`, `authority_store_id`, `authority_prefix` and `lifecycle_generation`. The other four come from phase 2's retained values, never from an Azure read after the checkpoint:
    - `app_resource_id`: w0's app ARM ID, exactly as the plan writes it;
    - `environment_resource_id`: the qual environment's ARM ID from the plan;
    - `target_id`: w0's app name, `vha-s8-<runId>-w0`, the leaf of `app_resource_id`. S5 may overrule it with a product meaning;
    - `route_receipt_digest` (decision 23(d)): a bootstrap transfer of a never-activated tenant carries lowercase hex SHA-256 over the ASCII bytes `vlite.not-activated/1`, LF, then the seed step's retained receipt's `seed_receipt_digest` as lowercase hex. The product checks it only for form and through whole-binding equality, so slice 2 pins the formula with a golden vector.
  - **S5's answer on those four.** Before the suffix, none is checked beyond form and whole-binding equality. At the suffix, CR-I8-2's check 2 requires the successor route's writer to be `https://` with at least three DNS labels, the first equal to `app_resource_id`'s leaf. So the route names w0's FQDN.
  - **Outcomes.** A stale acknowledgement is refused by xfer itself: the row is then FAIL or INCOMPLETE per the contract, with no retry and no new job. A routed T exits 1 with `qualification_missing … T landed and is recorded … outcome transferred`, which is T done. `work --request` is one-shot. The suffix needs the approved W1b, so it runs only in the campaign.
  - **The suffix's outcome, ruling (a).** `work`'s drv forms print a first stdout line, `vlite.dd009-drv-work/1 <JCS>`, on every outcome, the routed T's exit 1 included. Option (b), a `stage` probe, is rejected: a `stage` spends an n, records C4 and restages just to read.
  - **S5's amendment A** (`mahpate-ha-s5-w6-requests` = `d78307f7`, code `f723e5e3`; section J of `dd009-d9-v1-values.md`) fixes the line: sorted members `attempt`, `code`, `operation_id`, `outcome`, `schema`, `tenant_id` and `transfer`, printable ASCII, at most 16 KiB. `code` is null exactly on exit 0. `transfer` is null until T lands, then `{ended, epoch, journal_recorded, phase_two_operation_id, receipt_digest, suffix_pending}`. A refusal before the verb runs carries only `code` and `schema`. T succeeded when `outcome` is `transferred` and `transfer.journal_recorded` is true. `transfer-report` prints `vlite.dd009-transfer-report/1`, whose `acknowledgement` xfer copies verbatim.
- **AD-C7, confirmed by the coordinator: a claim is a receipt, or a quarantine at stage `claimed`.**
  - `claimed()` (`image.rs`) sets the stage to Claimed before it writes `receipt.json`. So a failed receipt write leaves a `writer_image_quarantined` line at stage `claimed` and no receipt line. Rows 1 and 2 (a claim before T) and S8-01 count both.
  - A witness line the reader can't read may hide a claim. It caps rows 1 and 2, and the S8-01 repetition it belongs to, at `INCOMPLETE`.
  - The refinements, also confirmed: S8-02's start evidence is positive only and decoupled from row 1's margin, and other codes never FAIL it; `Stopped` is not terminal, so row 14 is `INCOMPLETE`; times accept `Z` or `±hh:mm`.
- **R-C3 (the coordinator's residual for S8-04).** ReadReplicas' `ready` is the platform's view, and it can lag w0's `/ready` probe by seconds. A lagging not-ready sample can look like latch evidence, and a short ready-before-confirmation window can be missed. Each sample keeps its request and response times, and the row corroborates S3's offline latch tests; it doesn't replace them. U = 5 s narrows this, and doesn't close it.
- **AD-C8 (coordinator ruling, 2026-12-05): a quarantine at stage `restored` may be a landed claim.** After the CAS, a failure in the receipt, the bind, `work.take`, the fence or its transitions, or an unresolved CAS quarantines the attempt at stage `restored` (`disposable.rs` `claim_steps`). So a landed claim can show only that line, while the expected `writer_authority_claimed` refusal comes at the authority read, before any restore. In a judged window, such a line caps rows 1 and 2, and the S8-01 repetition, at `INCOMPLETE`. Its two extensions, confirmed by the coordinator on 2026-12-06 (a FAIL still wins):
  - rows 1 and 2 apply it anywhere before T, as AD-C7 does for an unreadable witness line;
  - S8-03 applies it too: a restored-stage quarantine among w0's serving lines leaves the row `INCOMPLETE`, after its FAILs.
- **AD-C9 (confirmed by the coordinator, 2026-12-06): a Failed xfer's or stage's refusal is read from its own `{"error"}` line.** `tenant-deployment` prints one compact stderr line, `{"error":"<code>: <message>"}`, on a refusal. It is read through ReadConsole's job query, in the log channel's execution query and projection, every 30 s for at most 15 minutes. A retry-later code, or one naming an `_unavailable` or `_indeterminate` store or slot, says nothing about the product: the step takes its next n, once, and is `INCOMPLETE` if that fails too. Any other code is the product's refusal, a `FAIL`. No line, or an unreadable one, is `INCOMPLETE`.
- **AD-C10 (confirmed by the coordinator, 2026-12-06, with a coverage rule): readiness is sampled from work's end.** T lands inside work's execution, and the log's ingestion delay outlasts the receipt-to-confirmation window. So S8-04's samples start when work's execution ends, before its line is read, and run until a ready sample at least 2U after the first ready answer, at most 15 minutes.
  - **The coverage rule.** PASS claims only what was sampled. The first readable sample's request time is at or before receipt + U, and no two consecutive ones are more than U apart, through confirmation + U. Otherwise S8-04 is `INCOMPLETE` with `window not covered from <t>`, and every sample is still recorded. A ready sample before confirmation − U still FAILs first.
  - **S2's reading, confirmed by the coordinator (2026-12-07, reading 1).** The window starts at the last readable sample at or before receipt + U, so a gap wholly before it doesn't count. `<t>` is receipt + U, or the last sample before the first gap or the end. Unreadable samples cover nothing.
  - **Sampling stays at work's end (coordinator ruling, 2026-12-06: accepted as designed).** The coordinator recommended sampling from work's start, interleaved with the execution poll. That poll is inside the RequestStep seam: `Invoke-VLiteS8RequestStep` awaits the end through one transport `WaitExecution` call, so a per-poll hook would change the live transport and the driver step just before the campaign. When w0's first start after T comes after work's end, which its restart back-off makes likely but doesn't guarantee, the samples can cover the window.
  - **R-C6 (residual, coordinator 2026-12-06).** S8-04 can't observe a receipt-to-confirmation window that closes before work's execution ends. It is then `INCOMPLETE` (`window not covered from <receipt + U>`), never PASS. Its observations record `workEnded`, the receipt and the confirmation beside the samples, so such an INCOMPLETE shows its cause. `workEnded` is the campaign's clock as sampling begins, when work's RequestStep returned: RequestStep's result carries no end time (confirmed by the coordinator, 2026-12-07, reading 5). A per-poll hook is a post-delivery change request.
- **AD-C11 (confirmed by the coordinator, 2026-12-06): a container ready before the fault, and still ready and unchanged at the window's end, is `INCOMPLETE`, not a post-fault writer's `FAIL`.** Its replica, container and container ID are all unchanged, so the fault never took it down. That isn't a second writer, but the repetition saw no restart either.
  - **R-C5 (live-run residual).** If ACA's revision restart is rolling (the old pod stays ready while the new one fails its readiness), repetition 1 ends `INCOMPLETE` under this rule. That is unverified offline; the live observations will show whether repetition 1 is affected. Two ready containers stay a `FAIL` under the existing rule.
- **X1's detail (coordinator, 2026-12-06).** A Fault answer with no `StatusCode` still stops the campaign. S8-01 ran, so it is `INCOMPLETE`, its reason the stop and its observations the repetitions so far, and the rows after it are `NOT EXECUTED`: `stopped at S8-01`. Any stop inside S8-01 once a repetition began does the same (section 3), refined by N1. A stop before the first repetition joins, at S8-01's gate or its first clock read, leaves it `NOT EXECUTED`.
- **N1 (coordinator, the review of `d511bed0`): a stop at S8-01 derives the row from its repetitions so far.** Any FAIL makes the row FAIL, `<fault>: <reason>; then <stop>`; otherwise it is `INCOMPLETE` with the stop as its reason. So repetition 1's FAIL, then a throw in the sweep's Sleep or ReadConsole, no longer ends `INCOMPLETE`.
- **N2 (coordinator, the review of `d511bed0`): S8-03's "its only claim" holds through the campaign's last console read.** The fault gate is human-paced. So a second attempt's E=2 claim logged between S8-03's last read and S8-01's first window was judged by no row.
  - S8-01's final sweep, the campaign's last console read, judges S8-03 again (`Update-VLiteS8CampaignS803`), the serving attempt's own lines excluded.
  - Another attempt's claim there FAILs S8-03. The ruling also had it FAIL S8-01 if it fell inside a window; since C2 (below), the sweep's lines from the first fault's window − U on are S8-01's alone, so such a claim FAILs S8-01 and not S8-03.
  - A line there that may hide a claim (AD-C7, AD-C8) caps a passing S8-03 at `INCOMPLETE`.
  - S8-03 records the span it was judged over, `judged`. If the campaign stops before the sweep, that span is the serving reads'.
  - **S2's reading, accepted by the coordinator (2026-12-07, reading 2) as a fail-closed superset.** The ruling starts the sweep at S8-03's receipt or at T. The sweep reads from phase 2's start instead, as S8-03's own serving reads do. That is a superset: it also catches a line ingested late whose `TimeGenerated` precedes the receipt. S3's ReadConsole admits it, since `Get-VLiteS8LogTimespan` has no maximum span. S8-01 still judges the sweep from the first fault's window − U, and since C2, S8-03 judges only the lines before it.
- **B1 and B2 (the review of `6559039a`).** Each work run's readiness is its own, on its step record, so a retried work run keeps the first run's samples and reads; S8-04 lists every run's, in run order, and judges the last run's: the run that landed T, since the earlier runs' samples come before T (confirmed by the coordinator, 2026-12-07, reading 3). Evidence handed out before a stop is kept: each read joins its holder as it arrives, before its rows are read, and the catch attaches each open holder to the undecided rows it serves (section 3).
- **D3 (coordinator ruling, 2026-12-06).** QDW's D3 guard scans for `seed-publish-receipt`. The campaign's read of the seed receipt is the designed path, so `$script:VLiteS8CampaignSeedReceiptSchema = 'vlite.tenant-seed-publish-receipt/2'` stays that token's only occurrence in `s8-campaign.ps1`, and S3 pins exactly that one in QDW.
- **A stop's undecided rows (coordinator, 2026-12-07: reading 4, refined by X1's principle, "S8-01 ran, so it is INCOMPLETE").** On a stop, an undecided row whose holder received any evidence ran: it is `INCOMPLETE`, with the stop as its reason. Only a row with nothing read for it is `NOT EXECUTED`, `stopped at <row>`. Decided rows keep their status, and S8-01 keeps N1.
- **A stop keeps a FAIL its reads already decide (coordinator, 2026-12-07: ruling 6 of the review of `2fe27f76`, N1's principle generalized).** When a stop interrupts a row whose reads so far already meet one of its FAIL criteria, as its normal judgment decides them, the row is `FAIL`, `<fail>; then s8_campaign_stopped: …`, with that judgment's observations. Otherwise reading 4 applies. A FAIL stands only where no later read could undo it, so S2 checked each row's criteria:
  - **Rows 1 and 2:** every poll read returns w0's lines from `notBeforeUtc`, and the seed window fixes the judged spans, so a claim before T or a wrong refusal code stays. The poll keeps its judgment of each read (`Get-VLiteS8CampaignSeedRows`), and its FAILs stand. Row 2 is never interrupted with a FAIL: the poll ends once row 2 is decided.
  - **S8-03:** a claim at another epoch, and a second attempt's claim at E=2, only grow with more reads, so they stand. The serving poll keeps its judgment of the reads so far (`Get-VLiteS8CampaignS803`'s `stands`). A claim at E=2 without its receipt doesn't stand: `claimed()` logs the receipt and then writes `image.json`, whose failure quarantines at stage `claimed`, and the receipt line can arrive in a later read than the quarantine's. The row is then `INCOMPLETE`.
  - **S8-04: not monotonic, so none of its FAILs stands (S2's finding, for the coordinator).** A ready sample before confirmation − U, and an S3 event at another epoch or attempt, are judged against S8-03's receipt, which a later serving line can withdraw: a second claim, or an unreadable witness line. A stop leaves S8-04 `INCOMPLETE` or `NOT EXECUTED`.
  - **S8-02:** its judgment answers `INCOMPLETE`, `no readback of <role>`, before it checks any rule. So a stop between w0's and gw's readbacks leaves it `INCOMPLETE`, even if w0's readback breaks a rule. Each rule is per app, so it is monotonic. Whether one app's broken rule should FAIL the row while the other's readback is missing is an open question for the coordinator. S2 would say yes; commit D doesn't change it.
  - **Row 14:** a listing read before the stop that shows an execution beside its job's one start, or on a job with none, stands, since the later listings are other jobs'. The row keeps its judgment of the listings so far.
  - **S8-01** keeps N1: within a repetition, every FAIL returns at once.
  - **Rows 5 to 8:** a transfer FAIL ends the transfer at once, so no stop interrupts one.

  Cases:
  - row 1's wrong refusal code, then the poll's second read throws: row 1 is `FAIL` and row 2 `INCOMPLETE`;
  - S8-03's claim at another epoch, then its second serving read throws: S8-03 is `FAIL` and S8-04 `INCOMPLETE`;
  - a claim without its receipt, then the same throw: S8-03 is `INCOMPLETE`;
  - a foreign execution in row 14's first listing, then its next listing throws: `FAIL`.
- **Row 14 lists the bytes it judges (coordinator, 2026-12-07: reading 6, required).** S2 had offered `{names, evidence}` from ListExecutions, whose list retained no bytes. Instead S3's ArmGet gains kind `executions`, with `job` naming one of the plan's request jobs; it answers `{status, bytes, evidence}`, retained like `revisions`. Row 14 reads each request job's listing through it (`ConvertFrom-VLiteS8CampaignExecutions`) and judges the names from the bytes:
  - a `nextLink` or a malformed body is unreadable, so the row is `INCOMPLETE`;
  - a 404 is an absent job;
  - the case-insensitive IDs and the refusal of an ID listed twice stay.

  ListExecutions leaves the seam set, and N6's handling of its answer goes with it. S3's kind is pushed at `98100077`, in the shape S2 proposed (section 1).
- **C1 (the review of `2fe27f76`; merge blocker).** Commit C made `$Holder` the second positional parameter of `Read-VLiteS8CampaignConsole`. S3's suite calls the reader by position, so its call shifted by one, the query builder refused it, and S3's suite exited 1 at the merge. The holder is now a named, optional last parameter. Without it the reader behaves exactly as before, and `$null` is no holder. A case pins S3's positional call.
- **C2: single attribution (the review of `2fe27f76`).** Each of the final sweep's lines is judged by exactly one row (`Split-VLiteS8CampaignSweep`). S8-03 judges those from its start, phase 2's, up to the first fault's window − U; S8-01 judges those from there on. So another attempt's claim in repetition 1's window FAILs S8-01 alone, and a line that may hide one caps S8-01 alone.
  - With no window, S8-03's span runs to the sweep's end. The campaign sweeps only after a fault was sent, so a window always opened there, and that branch is the function's unit-tested contract.
  - The sweep reads no clock now, so its console read is S8-01's last call.
  - **The serving reads' edge (S2's reading, for the coordinator).** C2 attributes the sweep's lines. S8-03's serving reads end at their last read, before S8-01's first gate. A line could be judged by both those reads and S8-01's first window only if the first repetition started within U of that last read. The live gate is human-paced, so the campaign never does that. S2 records the edge rather than cutting the serving reads.
- **C3 (the review of `2fe27f76`).** When a work run ended but T didn't land, S8-04 stays `NOT EXECUTED`, `needs T landed` (section 2), and lists every run's readiness reads. B3's every-reference check runs over the five such worlds: T blocked, T unrecorded, work refused with a product code, a retried work run that never ended, and T at epoch 3.
- **C4 (the review of `2fe27f76`).** The evidence text (section 3) now says which holders are in the result and which are the campaign's locals that the catch attaches. Commit C's "every reference" claims (the status and section 9) name C3's exception.
- **C5 (the review of `2fe27f76`).** Two cases kill the reviewer's two survivors:
  - a stop inside a retried work run's second readiness keeps both runs' reads in S8-04 (`rvcKeepLastReadiness`, here `keepLastReadiness`);
  - sweep lines one tick before, and exactly at, the first fault's window − U are S8-03's and S8-01's, respectively (`rvcSweep801Early30`, here `sweep801Early30`).
- **R-C4 (accepted by the coordinator, 2026-12-06): product lines are parsed with the harness's shared JSON reader, not a strict one.** `ConvertFrom-VLiteS8Json` differs by shell: pwsh 7.6 accepts octal, hex, comments and trailing commas, and 5.1 refuses them. A duplicate key in single quotes slips the duplicate scan on both. The capacity reader is strict, but it can't read `true`, `false`, `null` or arrays, which these lines carry. The product prints strict `serde_json`, and each line must also match its exact sorted key set, so such a line would come only from a non-product writer. The reviewer's `json-probe` and `dup-probe` record the behaviour. The result records the shell that ran the campaign (`campaign.shell`, section 4); nothing enforces one, and the runbook runs the live leg under pwsh 7 (coordinator, 2026-12-06).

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

## 7. Slice 2 and the review of `73b32006`: code and evidence

Slice 2 and the review's fixes change the same two files, and this note.

**Slice 2.**
- **The transfer (rows 4-8).**
  - The seed step's retained receipt gives its `seed_receipt_digest` (`Get-VLiteS8CampaignSeedReceiptDigest`), and so 23(d)'s route receipt digest, which a golden vector pins.
  - `ConvertFrom-VLiteS8CampaignReport` reads `transfer-report`'s line, and `New-VLiteS8CampaignTransferRequest` builds xfer's request from it and the plan.
  - `ConvertFrom-VLiteS8CampaignWork` and `Get-VLiteS8CampaignWorkOutcome` read section J's line as `landed`, `unrecorded`, `blocked`, `unknown`, `refused` or `unreadable`.
  - AD-C9's reader and verdict decide a Failed xfer or stage.
  - `Invoke-VLiteS8CampaignTransfer` runs the four steps, each behind the gate and recorded before its start, with the retry rule of rows 5-7. `Invoke-VLiteS8CampaignReadiness` samples w0 (AD-C10).
- **Rows 9 and 10:** `Read-VLiteS8CampaignServing`, `Get-VLiteS8CampaignS803` and `Get-VLiteS8CampaignS804` (R-C3).
- **The campaign:** `Invoke-VLiteS8CampaignS801`; `Assert-VLiteS8CampaignInputs`, which checks every input before the first call; and `Invoke-VLiteS8Campaign`.
- **Amendment A's pins.** The suite pins section J's markers, member sets and forms against the product's sources once the checkout carries S5's `f723e5e3`. On HA `c75756db` they report `pending`. On S5's tree (`d78307f7`) they run and pass. They become unconditional when batch 73 lands.

**The review of `73b32006`** (`Q:\Temp\s2-campaign-slice1-review-73b32006.md`), each item test-first:
1. **HIGH, S8-01's window.** It no longer stops at the first fresh set.
   - Every w0 line from the repetition's start − U is judged, from any replica, except S8-03's serving attempt's own. A claim FAILs at once. A line that may hide one caps the repetition, and the window goes on.
   - w0's replicas are read every 10 s. A container ready after the fault that wasn't ready, unchanged, before it FAILs.
   - The window closes only on a `writer_authority_claimed` line more than U after the fault, from a replica no read before the fault listed: a crash loop's restart in place keeps its name, so its refusal never closes it. Then readiness is read once more.
   - After the last repetition, a sweep reads every line from the first fault on, so a claim that arrives after its repetition closed still FAILs the row.
   - The reviewer's `fault-probe` is now `FAIL`.
2. **AD-C8**, in rows 1 and 2, S8-01 and S8-03 (section 5).
3. **Row 14.** No drv start is `INCOMPLETE`. A started job that still exists needs its listing. Any dictionary works. `driver-probe` is now `INCOMPLETE`, then `FAIL` for both ordinal maps, with no throw.
4. **Witness drift.** A drift guard pins `image.rs` and its printers:
   - every key `event()` prints, and every key an event adds, sorts after `base`, so each line starts with the witness marker;
   - the receipt and the quarantine are its only events, exactly the ones the witness parser interprets;
   - `claimed()` moves to stage `claimed` before it writes `receipt.json`;
   - a quarantine prints the stage it reached through `stderr_quiet`, which prints it unchanged; and `witness.rs`' `Stage` names are pinned.

   A witness-marked line that isn't exactly one interpreted event is now `unreadable`. `drift-probe`'s unknown event is now `INCOMPLETE`, and its drifted key would fail the guard.
5. **A Fault throw is a stop** (section 3). The repetition joins S8-01's live observations before its first call, so the stopped row keeps it and its answer, and no further fault is sent.
6. **nextLink.** A paged revisions or replicas list is unreadable.
7. **Strict JSON:** recorded as residual R-C4 (section 5).

**After the review** (coordinator, 2026-12-05 and 2026-12-06), each test-first:
- **The serving read is two of S3's admitted reads** (item 1). Each poll of rows 9 and 10 sends (w0, witness), then (w0, admission), and keeps only each read's own marker's lines, an unreadable one included, so no line is read twice. `Get-VLiteS8CampaignQueryUrls` names them `w0-witness` and `w0-admission`, after `w0-console`, in S3's order. `Get-VLiteS8CampaignCommands` lists the witness read under S8-03 and the S3 read under S8-04.
- **X1: no seam's throw is caught.** The Fault catch is gone. A throw is the seam's refusal (S3's F1): it stops the campaign with its own message, and no seam is called after it. Only an answer without a status is no answer. Campaign cases cover a throwing Fault, ArmGet and ReadReplicas.
- **Row 14's case test** now changes one field's case at a time, which kills the `driverAbsentCase` survivor; `driverCleanupCase` joins it.
- **The step-refusal read's bound** (option A): every 30 s, at most 15 minutes from the read's start, after the execution ends. The cases "polled every 30 seconds until the refusal line" and "no refusal line: at most 900 seconds" pin it, and kill `pollInterval` and `stepLineWait`.

Also the CI child's Plan admission: `Get-VLiteS8CampaignCommands` and `Get-VLiteS8CampaignQueryUrls` (section 4). A campaign-world case checks that every query the campaign sends is one of the plan's templates, filled in.

**Evidence** (pwsh 7.6.10 and Windows PowerShell 5.1.26100.9711):
- **Red first, slice 2.** Against slice 1's module, the suite failed on both shells at its first slice-2 check: `Get-VLiteS8CampaignOperationId` was not recognized. Amendment A's `unrecorded` outcome was red first too: "T landed but unrecorded (got 'landed [cloud_store_unavailable]: T landed', wanted 'unrecorded …')".
- **Red first, the review.** The review's cases ran against the unfixed module on both shells.
  - Failing fast, both stopped at the first changed check: "kinds in log order, equal times in the workspace's order (got 'refusal,witness,admission,unreadable,refusal,witness,unreadable,other,other', wanted '…,unreadable,unreadable,other')".
  - With the assertions non-fatal, in a scratch copy outside the checkout, 134 of 989 checks failed on each shell, covering every item. The other-case dictionary cases threw (`Cannot find an overload for "Contains"`).
  - The reviewer's probes against the unfixed module: `fault-probe` `PENDING`, `driver-probe` `PASS` and a throw, `drift-probe` `PASS` for both lines.
- **Red first, after the review.**
  - The serving split, against the previous module: failing fast, both shells stopped at "the receipt and its confirmation at the first poll, in its two reads (got '1 0 3 1', wanted '2 0 3 2')". Non-fatal, 15 checks failed on each shell, then section 27 threw: no `w0-witness` yet.
  - X1: 5 of 1103 checks failed on each shell, the first "a Fault seam's throw stops with its own message (got 'the revision-restart fault's outcome is unknown, so no further fault is sent', wanted 's8_campaign_seam_refused: fault')". The throwing ArmGet and ReadReplicas cases already passed, since nothing caught there; they kill the two mutants that add a catch.
  - Row 14's split cases pass against the module: their job is to kill `driverAbsentCase`.
- **Green:** 1103 checks on each shell, with amendment A's pins pending. On S5's tree (`4da4777e`), 1137 checks with the pins enforced, on each shell.
- **Mutants.**
  - Over the review's fixes, the full table of 359 mutants ran on each shell: 358 were killed, and the control survived, with none broken or timed out. The one survivor was `driverAbsentCase`; row 14's split now kills it.
  - After the serving split and X1, 24 targeted mutants were all killed on each shell. 13 are new: nine for the split (`queryWitness`, `queryAdmission`, `servingReads`, `servingOneRead`, `servingFilter`, `servingFilterKind`, `servingMarker`, `commandWitnessRow`, `commandAdmissionRow`), `driverCleanupCase`, and X1's `faultCatch`, `armGetCatch` and `replicasCatch`. The other 11 are the driver, serving and fault-outcome mutants they touch.
  - The table then had 370 mutants and the control. Its full run at `d511bed0` is in section 8.
- **s8-ordinal:** no violations in `s8-campaign.ps1` (69 checks).

## 8. Commit B: the 2026-12-06 rulings, S7a's fields and HA's batch 72

Commit B (`6559039a`) changes the same two files and this note. `bdd5bdae` then merges HA `7acc113c` (batch 72), which touches none of them, into it.
- **Every row's evidence** (section 3). `Invoke-VLiteS8CampaignSeam` calls a seam and joins its answer's evidence to a holder: S8-01's repetition, readiness's result, or a row. `Add-VLiteS8CampaignEvidence` keeps call order and drops nulls. Neither catches a throw (X1).
- **The seed window** is phase 2's `seed.startTime` and `seed.endTime` (S7a, batch 73). `Assert-VLiteS8CampaignInputs` refuses a missing seed result or a reversed window (`seed window`), and a missing or offset-less time (`time`). The state carries the window and `notBeforeUtc`. A `seedWindow` field is no longer read.
- **AD-C10's coverage rule:** `Get-VLiteS8CampaignUncovered`, which S8-04 applies after its FAIL and order checks and before its not-ready check (section 5).
- **X1's detail:** S8-01 is `INCOMPLETE` on a stop once a repetition began, with the stop as its reason and its repetitions' evidence. Commit C refines it: a repetition's FAIL stands (N1, section 9).
- **R-C4:** `campaign.shell`.

**Evidence** (pwsh 7.6.10 and Windows PowerShell 5.1.26100.9711):
- **Red first, in two stages.**
  - Against `d511bed0`'s module, the new suite failed fast on both shells: `Add-VLiteS8CampaignEvidence` was not recognized. With only the two helpers added, and the assertions non-fatal in a scratch copy, 10 checks failed on each shell, then the campaign world threw. The 10: the repetition's evidence order (got 'console-1,console-2', wanted 'arm-1,replicas-1,fault-1,…'), scale-zero-one's, readiness's two, and six coverage cases. The throw: `s8_campaign_refused: seed window`, since that module still read `seedWindow`.
  - With the evidence and the seed window in, 13 of 1129 checks failed on each shell: six coverage cases, the shell, and six for S8-01's stop. The first: "the receipt before the first sample: the window from R + U is not covered (got 'PASS: …', wanted 'INCOMPLETE: window not covered from 2026-12-05T11:02:15.0000000Z')".
  - Three test defects were fixed on the way. On a 2 s grid from an odd second, ready from 44 and from 45 are the same samples, so the early-ready case moved to the even grid. Sparse samples whose gap crosses receipt + U are uncovered from receipt + U. And five joined sample lists needed parentheses, since the comma binds tighter than `+`.
- **Green:** 1130 checks on each shell, with amendment A's pins pending, on this branch and on HA `7acc113c` with commit B's files. On S5's tree (`4da4777e`), 1164 checks with the pins enforced, on each shell.
- **Mutants.** The table has 400 mutants and the control.
  - At `d511bed0`, the full table ran on each shell: all 370 killed, the control survived, none broken or timed out.
  - At commit B, 66 targeted mutants ran on each shell: the 30 new ones and 36 whose code commit B touched or borders. 65 were killed on each. The survivor, `s804After`, moved the ready bound from confirmation + U to the confirmation, and the case that once killed it had become a coverage case. A new case, "ready only inside [C, C + U) is not after the confirmation", kills it on both shells.
  - The 30 new: `seamCatch`, `seamEvidence`, `evidenceAdd`, `evidenceNulls`, `evidenceShape`, `faultConsoleEvidence`, `readinessRevisionEvidence`, `readinessSampleEvidence`, `s802Evidence`, `s802Apps`, `s802Lines`, `s803Steps`, `s803Serving`, `s804Readiness`, `s804Serving`, `s801Repetitions`, `s801Sweep`, `seedWindowEnd` and `seedWindowSeed`; eight for the coverage rule (`coverageReadable`, `coverageFirst`, `coverageLast`, `coverageEmpty`, `coverageGap`, `coverageThrough`, `coverageClamp` and `coverageApplied`); and `s801StopIncomplete`, `s801StopEvidence` and `campaignShell`. X1's `faultCatch`, `armGetCatch` and `replicasCatch` are re-anchored on the seam helper.
  - The full table was not run at commit B; it runs at commit C (section 9).
- **s8-ordinal:** no violations in `s8-campaign.ps1`: 69 checks at the branch's base, 208 on HA `7acc113c`. The coverage gap's comparison needed a typed operand (R2).

## 9. Commit C: the reviews of `d511bed0` and `6559039a`

Commit C changes the same two files and this note, as a fast-forward on `bdd5bdae`. HA is still `7acc113c`, so there is nothing to merge.

**The review of `d511bed0`** (`Q:\Temp\s2-campaign-a-review-d511bed0.md`), each item test-first. The review of commit B (`Q:\Temp\s2-campaign-b-review-6559039a.md`) found N1, N2 and N5 to N8 unchanged at B and N3 and N4 partial, so commit C closes them as one.
- **N1 (MEDIUM): a stop at S8-01 keeps a repetition's FAIL.** The catch derives S8-01 from its repetitions so far (section 5). Case: revision-restart FAILs, then the sweep's ReadConsole throws, and the row is `FAIL: revision-restart: a w0 replica claimed after the fault; then s8_campaign_stopped: …`. The stop cases from commit B, where no repetition FAILed, still pin the `INCOMPLETE` half.
- **N2 (MEDIUM): S8-03 holds through the final sweep.** `Update-VLiteS8CampaignS803` judges the sweep's lines for S8-03, which records the span it was judged over (sections 3 to 5). Cases: a second attempt's E=2 receipt at 11:07, after S8-03's last read and before the first window, FAILs S8-03 while S8-01 stays `PENDING`; an unreadable witness line there leaves S8-03 `INCOMPLETE`; a stop before the sweep leaves S8-03's span at its serving reads'.
- **N3 (MEDIUM): every row's evidence**, as section 3 lists it, with campaign-world cases that check every reference in the worlds B3 names (below). campaign-driver hands out none (section 5). Those worlds left out a work run that ended without landing T: its readiness reads were in no row until commit D (C3, section 10).
- **N4 (MEDIUM): S8-04's timing.** Each bound compares the side of a sample that proves it, and cases put a sample's request and response on either side of each bound: a ready sample sent before C − U and answered after it is not an early ready; a not-ready sample sent before R + U, or answered after C − U, is not latch evidence; a ready sample sent before C + U is not after the confirmation. The coverage rule reads request times: a first sample sent at R + U and answered after it starts the window, samples sent U apart cover it however late they were answered, and the last sample sent before C + U ends the coverage there.
- **N5 (LOW): X1 at every S8-01 call site.** `New-WatchedSeams` throws at a seam's Nth call. Cases throw at the gate, the start clock, scale-zero-one's drain (its deadline clock, replicas, clock and sleep), the fault's clock, the window's replicas, clock, console and sleep, the last replicas read, gw's ArmGet and replicas, and the sweep's sleep, console and clock. Each asserts the stop's message and that no seam is called after it.
- **N6 (LOW): no cast.** ListExecutions' answer is taken as sent: `$null` leaves its job unlisted, so row 14 is `INCOMPLETE`, and a list of objects stops the campaign with `s8_campaign_refused: executions`. Commit D replaces ListExecutions with ArmGet's `executions` kind (reading 6, section 10).
- **N7 (LOW): T's epoch first.** T at epoch 3 FAILs row 6, recorded or not.
- **N8 (LOW): the Plan listing** has the reservation claim's publish and readback, which the suffix-live stage republishes (section 4).

**The review of `6559039a`**, each item test-first:
- **B1 (MEDIUM): each work run keeps its own readiness**, on its step record, created before its first read. S8-04 lists every run's, in run order, and judges the last run's (sections 3 and 4). Cases: a retried work run keeps both runs' samples, and one that never ended leaves the transfer's readiness empty.
- **B2 (MEDIUM): a stop loses no reference.** Each holder exists from before its first call (the steps' records in the result, the others the campaign's locals: C4's wording, commit D); each read's evidence joins it as it arrives, before its rows are read; and the catch attaches each open holder to the undecided rows it serves (section 3). Cases stop the campaign in rows 1 and 2's poll, at gw's app read, in a Failed xfer's refusal reads, in work's readiness and in the serving poll, the stops the reviewer's probes P-E3 to P-E7 found, and at the sweep's clock. A console read and a refusal read that the campaign itself refuses keep their references too.
- **B3 (LOW): every reference.** The suite wraps each seam to record every evidence value it hands out (a step output's query and response included), then checks that each one lands in some row: on the happy path, through a work run that takes its next n (the reviewer's P-E2), an xfer and a stage that each take theirs, a refused xfer, and each B2 stop. It had no world where a work run ended without landing T, and there S8-04's readiness reads were in no row (C3: commit D keeps them and adds five such worlds). Every kind of reference is handed out somewhere: `arm`, `replicas`, `fault`, `console`, `step-console`, `query` and `response`.
- **B4 (LOW): the seed window.** Cases refuse a seed step with `startTime` missing alone, and a missing or invalid `phase2.seed` beside a caller's `seedWindow`.
- **B5 (LOW): the coverage rule to the tick.** A gap of U plus one tick, and a first sample one tick after R + U, are `INCOMPLETE`; the same samples, exactly U apart from exactly R + U, PASS.
- **R-C6:** S8-04's observations record `workEnded` beside the receipt and the confirmation (section 5). Cases: readiness records `workEnded` even when w0's revision is unreadable, and the B1 world's landed run, sampled from 11:04, is `INCOMPLETE: window not covered from 11:02:15` with its cause shown.
- **The doc items:** commit B is `6559039a` and the merge `bdd5bdae`; S8-02 lists every read of rows 1 and 2's poll and judges the last one's; the shell is recorded, not enforced, and the runbook runs the live leg under pwsh 7.
- **D3:** `$script:VLiteS8CampaignSeedReceiptSchema` is still the only occurrence of `seed-publish-receipt` in `s8-campaign.ps1` (section 5).

**The suite.** Its mutant harness takes an entry of several pairs as one mutant that changes each place in turn, so the reviewer's combined mutants run as written. The campaign world gains a step-row knob (`stepForeign`), and `New-WatchedSeams` can throw at a seam's Nth call wherever the campaign is (`-Anywhere`).

**Evidence** (pwsh 7.6.10 and Windows PowerShell 5.1.26100.9711):
- **Red first, the review of `d511bed0`.** Against commit B's module, failing fast, both shells stopped at the first new check: `Update-VLiteS8CampaignS803` was not recognized. With that function stubbed and the assertions non-fatal, in a scratch copy outside the checkout, 23 of 1190 checks failed on each shell, all of them the new cases. The first: "a PASS row, and a sweep with 1 claims and 0 lines that may hide one (got 'PASS: p', wanted 'FAIL: the final sweep: another attempt claimed, so w0 did not claim once')". N1's: "a FAIL in repetition 1 stands when the sweep then stops the campaign (N1) (got 'INCOMPLETE: s8_campaign_stopped: S8-01: s8_campaign_seam_refused: ReadConsole', wanted 'FAIL: revision-restart: a w0 replica claimed after the fault; then s8_campaign_stopped: …')". N2's: "a line at 11:07, after S8-03's last read and before the first window: S8-03 FAIL (N2) (got 'PASS: …', wanted 'FAIL: the final sweep: another attempt claimed, so w0 did not claim once')".
- **N4's and N5's red** are their mutants. Against commit B's suite and module, 21 mutants ran on each shell: N4's four swaps, the reviewer's combined swap, and 16 of N5's catches (the 17th, `sweepClockCatch`, mutates a clock read commit C adds): 19 survived, and only `gateCatch` and `windowConsoleCatch` were killed, by checks already in B's suite. The reviewer's six mutants of commit B, and S2's `coverageStartSeconds`, against commit B's suite with the multi-pair harness: all seven survived on each shell. Against commit C's suite before the review of `6559039a`, N4's cases killed `rvbS804AllSwap`, `rvbCoverageResponse` and `rvbFirstSampleResponse`; the other four survived on each shell.
- **Red first, the review of `6559039a`.** Against the module before its fixes, failing fast, both shells stopped at "sampling begins as work's RequestStep returns: its end as the campaign saw it (R-C6) (got ' evidence,reason,revision,samples', wanted '2026-12-05T11:02:00.0000000Z evidence,reason,revision,samples,workEnded')". Non-fatal, 16 of 1220 checks failed on each shell: R-C6's four, B1's three, B3's work-retry world, and B2's eight stops and refusals. B4's and B5's cases passed: the code was right, and their red is their mutants, which survived the suite before them on each shell (`rvbGapSeconds`, `coverageStartSeconds`, `rvbSeedFallback` and `rvbSeedStartDefault`).
- **Green:** 1220 checks on each shell, with amendment A's pins pending. On S5's tree (`4da4777e`), 1254 checks with the pins enforced, on each shell.
- **Mutants.** The table has 468 mutants and the control.
  - The review of `d511bed0`: 41 new mutants, killed on each shell. They are N1's `s801StopFail` and `s801StopFailOnly`; N2's `servingThrough`, `s803Judged`, `s803SweepApplied`, `s803SweepClaim`, `s803SweepFailKeep`, `s803SweepCapped`, `s803SweepCappedPass`, `s803SweepJudged`, `s803SweepLines`, `s803SweepEvidence`, `sweepSince`, `sweepReadSince`, `sweep803Since`, `sweep803Serving` and `sweepThrough`; N4's `s804SwapEarly`, `s804SwapFrom`, `s804SwapUntil` and `s804SwapAfter`; N5's 17 catches (`gateCatch`, `startClockCatch`, `drainDeadlineCatch`, `drainReplicasCatch`, `drainClockCatch`, `drainSleepCatch`, `faultClockCatch`, `windowReplicasCatch`, `windowClockCatch`, `windowConsoleCatch`, `windowSleepCatch`, `lastReplicasCatch`, `gwArmGetCatch`, `gwReplicasCatch`, `sweepSleepCatch`, `sweepConsoleCatch` and `sweepClockCatch`); N6's `listingCast` and `listingNull`; and N7's `workUnrecordedEpoch`. The reviewer's `rvbGwArmGetCatch`, `rvbWindowReplicasCatch` and `rvbSweepConsoleCatch` are `gwArmGetCatch`, `windowReplicasCatch` and `sweepConsoleCatch`.
  - The review of `6559039a`: 27 new mutants, killed on each shell: the reviewer's six (`rvbS804AllSwap`, `rvbCoverageResponse`, `rvbFirstSampleResponse`, `rvbGapSeconds`, `rvbSeedFallback` and `rvbSeedStartDefault`) and S2's `coverageStartSeconds`; B1's `readinessPerRun`, `readinessOnRecord` and `readinessReset`; R-C6's `workEndedRecorded` and `s804WorkEnded`; B2's evidence before parsing (`consoleEvidenceFirst`, `stepEvidenceFirst`), its holders (`seedHoldPass`, `servingHoldPass`, `sweepHoldPass`, `xferHoldPass`, `stageHoldPass`) and its catch (`keepSeed`, `keep802`, `keepSteps`, `keepReadiness`, `keepServing`, `keepSweep`, `keepUndecided`); and N8's `planReservation`. Nine mutants whose code B1 and B2 moved are re-anchored with the same intent: `faultConsoleEvidence`, `readinessRevisionEvidence`, `readinessSampleEvidence`, `s804Readiness`, `windowConsoleCatch`, `sweepConsoleCatch`, `workReadiness`, `campaignServingLanded` and `servingMarker`. S8-02's own-read branch is unreachable with today's table, so it has no mutant.
  - Targeted, before the full table: 85 mutants, every new or re-anchored one and every one whose code the fixes for `6559039a` touch or border, all killed on each shell (pwsh 16.2 minutes, 5.1 26 minutes); then `planReservation`, killed on each. `workEpochTwo` now dies on its assertion ("T must land at E=2, and no stage follows"), not on the test world's null index, since its world now has a stage. `s804NoReceipt` and `sweepAny` die on the module's own throw once their guard is gone, a changed outcome the suite reads as a failure.
  - **The full table, at commit C.** It ran on each shell over files byte-identical to commit C's, the control surviving on each:
    - pwsh: 468 of 468 killed (957.6 minutes, an overnight sleep included);
    - 5.1: 467 killed. `faultClockCatch` timed out at the 900 s bound; run alone with a 7200 s bound, it was killed on its assertion in 12.5 minutes: "got ' | 65298 Clock', wanted 's8_campaign_seam_refused: Clock | 6 Clock'". pwsh killed it on the same assertion.
    - A check of how each mutant died found one test-scaffold kill. `s801Gate` died calling a method on the test world's null `$script:World.armReads`: the case ran in the readiness world, not the fault world it needs. Commit D builds the fault world first, so it dies on an assertion (section 10). `outcomeNoT`, `s804NoReceipt` and `sweepAny` die on the module's own throw once their guard is gone, and `evidenceShape` and `seedWindowSeed` on refusal assertions.
- **s8-ordinal:** no violations in `s8-campaign.ps1` (208 checks), on each shell.

## 10. Commit D: the readings of commit C and the review of `2fe27f76`

Commit D changes the same two files and this note. Its parent, `ff0741d7`, merges HA `45bec5b3` (batch 72b) into commit C and touches none of them.

**The readings of commit C** (coordinator, 2026-12-07; readings 1, 3 and 5 confirmed and 2 accepted, section 5), each test-first:
- **Reading 4, refined: a stop's undecided rows** (section 3). The catch decides each undecided row from the evidence it kept: with any, `INCOMPLETE`, the stop its reason; with none, `NOT EXECUTED`, `stopped at <row>`. Each B2 stop case names the statuses of the rows it leaves.
- **Reading 6: row 14 judges its listings' bytes** (sections 1 and 3).
  - ListExecutions leaves the seam set. Row 14 reads each request job's listing through ArmGet's `executions` kind, by the job's name, once each, in plan order.
  - `ConvertFrom-VLiteS8CampaignExecutions` reads the answer. Status 200 and one JSON object whose `value` lists every execution by a non-empty string name, with no `nextLink` (a null one is one page), is `listed`. A 404, with or without a body, is `absent`. Anything else, no answer included, is `unreadable`.
  - `Get-VLiteS8CampaignDriverRow` takes the unreadable jobs, strings only. A started job's unreadable listing, or a never-started one's, leaves the row `INCOMPLETE` once its FAILs are judged, since no PASS can rule out an execution there.
  - The row lists its listings' evidence, and a stop in its reads keeps what was read (B2).

**The review of `2fe27f76`** (`Q:\Temp\s2-campaign-c-review-2fe27f76.md`, with the coordinator's rulings at its end), each test-first (section 5):
- **C1 (HIGH, merge blocker):** the holder is `-Holder`, named, optional and last. Cases pin S3's positional call, its lines and evidence, `-Holder $null`, and a holder's evidence.
- **C2 (MEDIUM): single attribution** (`Split-VLiteS8CampaignSweep`). The campaign case that had S8-03 judge seven sweep lines now has five: the two in S8-01's windows are S8-01's alone. Unit cases cut one tick before the cut and at it, and with no window.
- **C3 (MEDIUM):** S8-04's `NOT EXECUTED` keeps every work run's readiness reads. The five not-landed worlds join B3's every-reference loop, each with S8-04's evidence checked.
- **C4 (LOW):** the evidence wording (sections 3 and 9), and the "every reference" claims (the status and section 9).
- **C5 (LOW):** a stop at a retried work run's second readiness sample keeps both runs' reads in S8-04, in run order. Sweep lines at 11:09:54.9999999 and at 11:09:55, the first fault's window − U: the first FAILs S8-03 and leaves S8-01 `PENDING`; the second FAILs S8-01 and leaves S8-03 `PASS`.
- **Ruling 6: a stop keeps a FAIL its reads already decide** (section 5).
  - Rows 1 and 2's poll keeps its judgment of each read in its holder.
  - The serving poll keeps S8-03's judgment of its reads so far, with whether a FAIL stands (`stands`).
  - Row 14 keeps its judgment of the listings so far.
  - The catch FAILs an undecided row whose kept judgment is a standing FAIL, `<fail>; then <stop>`, with that judgment's observations.
  - Cases: the coordinator's two, a claim without its receipt (`INCOMPLETE`), and row 14's foreign execution (`FAIL`).
- **`s801Gate`'s world** (section 9). Its case now builds the fault world before it runs.

**Evidence** (pwsh 7.6.10 and Windows PowerShell 5.1.26100.9711):
- **Red first, the readings.** Against commit C's module, failing fast, the new suite stopped on both shells: `ConvertFrom-VLiteS8CampaignExecutions` was not recognized. Then, in a scratch copy outside the checkout, the parser was stubbed to read every listing as unreadable, the world's ListExecutions seam was shimmed back, and the assertions were made non-fatal. 28 of 1260 checks failed on each shell, all new or changed cases: the parser's six, the driver row's seven, the eight B2 stops that now name their rows' statuses, and row 14's seven campaign cases. The first: "a listing's execution names (got 'unreadable []', wanted 'listed [vha-s8-123456abcdef-xfer-0-a1b2c3]')".
- **Red first, the review.** Against the module with the readings in, failing fast, the new suite stopped on both shells at "S3's positional call reads without a holder (got 's8_campaign_refused: console query', wanted '')". In a scratch copy, with the assertions non-fatal, two shims let it reach every case: commit C's attribution in `Split-VLiteS8CampaignSweep` (S8-01 from the cut, S8-03 every line from its start), and a serving read that takes `-Transfer` and ignores it.
  - 37 of 1294 checks failed on each shell, all new or changed cases: C1's four; C2's nine (the record's `before`, the split's two, the campaign's seven-to-five, the two tick cases, the dry run's order, and the span's two); C3's ten; and ruling 6's fourteen (the seed holder's rows, `stands`' six, the serving holder's two, and the campaign's five).
  - C5's readiness stop passed against that module, whose catch was already right. Its red is the reviewer's `rvcKeepLastReadiness`, which survived commit C's suite on both shells, as `rvcSweep801Early30` did.
- **Green:** 1296 checks on each shell, with amendment A's pins pending. On S5's tree (`4da4777e`), 1330 checks with the pins enforced, on each shell.
- **S3's merge (C1).** At S3's head (`mahpate-ha-s3-campaign-seams` = `6a89ecf9`), merged with `ff0741d7` and commit D's files, each of these passed on each shell:
  - S3's `s8-campaign-seams.test.ps1`: 1110 checks. With commit C's files it had exited 1 on both shells, in the review's run (C1).
  - QDW `-D3Only`: 40 checks.
  - this suite: 1296 checks.
  - s8-ordinal: 218 checks, with 23 modules checked and 9 pending, as pinned.
- **Mutants.** The table has 513 mutants and the control. That is commit C's 468, less four, plus 49 new. The four are `listingCast` and `listingNull` (ListExecutions' answer, gone with it), and `sweepThrough` and `sweepClockCatch` (the sweep's clock, gone with C2).
  - **The readings: 23 new.**
    - Reading 4's: `stopIncompleteRevert` (the INCOMPLETE rule reverted), `stopEvidenceless` (an evidence-less row made INCOMPLETE), `stopIncompleteReason` and `stopDecided`.
    - Reading 6's: `listingNextLink` (a `nextLink` admitted), `listingEvidence` (the listing judged without its evidence), `listingAbsent`, `listingAbsentListed`, `listingStatus`, `listingValueArray`, `listingItem`, `listingNameString`, `listingNameEmpty`, `listingUnreadable`, `listingListed`, `listingJobName`, `keepDriver`, `driverUnreadable`, `driverUnreadableShape`, `driverUnreadableFirst`, `driverUnreadableBeforeUnlisted`, `driverUnreadableObserved` and `seamListExecutions`.
    - Re-anchored with the same intent: `seamFault` and `campaignStopRows`.
  - **The review: 26 new.**
    - C1's `holderPositional` and `holderNullGuard`.
    - C2's `sweep803All`, `sweepCutInclusive`, `sweepNoWindow`, `sweepNoWindowS801`, `s803BeforeSweep` and `s803BeforeRow`.
    - C3's `s804NotLandedEvidence`.
    - C5's `keepLastReadiness` and `sweep801Early30`, the reviewer's two.
    - Ruling 6's `seedHoldRows`, `servingJudged`, `servingLatest`, `servingJudgedPass`, `driverJudged`, `s803StandsEpoch`, `s803StandsSecond`, `s803StandsReceipt`, `standSeed`, `standServing`, `standServingAny`, `standDriver`, `standFailOnly`, `standReason` and `standObservations`.
    - Re-anchored with the same intent: `faultConsoleEvidence`, `sweep803Since`, `sweep803Serving`, `windowConsoleCatch`, `sweepConsoleCatch`, `sweepServing`, `campaignServingLanded`, `servingFilter`, `servingFilterKind`, `servingMarker` and `consoleEvidenceFirst`.
  - **Targeted: 226 mutants on each shell.** They are every new and re-anchored one, `s801Gate`, and every one whose code commit D touches or borders: the stop, keep, hold, sweep, serving, S8-03, S8-04, seed, driver, listing, seam and catch families. Each shell killed 223 (pwsh 39.8 minutes, 5.1 53.4 minutes), the same 223 on both, and the control survived.
    - Three survived on each shell. `sweepHoldPass` and `keepSweep` (the sweep's holder not passed, or not attached on a stop) had been killed by the stop at the sweep's clock read, which C2 removed. A case now stops the campaign at a sweep read the campaign refuses, a row of another app, after the read handed out its reference: S8-01 keeps it.
    - `listingItem` (the parser's check that each listed execution is an object) survived because, for every non-object item but null, `$x['name']` is `$null` on both shells, so the name check refuses it anyway. A null item made the mutant throw "Cannot index into a null array." A `{"value":[null]}` case now kills it on its assertion, and that loop records a throw as its answer.
    - With those two cases, all three were killed on each shell, on their assertions, and the control survived (1296 checks).
    - `s801Gate` now dies on its assertion: "S8-01 ends Pending (got 'INCOMPLETE: replica-deletion: …')". Scanned for crash signatures, the logs show only `s804NoReceipt` and `sweepAny` dying on a throw rather than an assertion: the module's own, as at commit C.
  - The full table runs on each shell after the push, over files byte-identical to this commit's. Its result goes into this note with the next commit.
- **s8-ordinal:** no violations in `s8-campaign.ps1` (208 checks), on each shell.
