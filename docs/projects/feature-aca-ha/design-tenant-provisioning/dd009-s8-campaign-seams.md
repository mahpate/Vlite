# DD-009 S8 campaign seams (batch 73)

Implements the coordinator's batch-73 assignment: the live seams that S2's scenario driver (`s8-campaign.ps1`,
`dd009-s8-campaign.md`) calls in `-Mode Run`. It adds:
- **`deploy/azure-container-apps/ha/s8-campaign-seams.ps1`**, the six seams;
- **its suite**, `s8-campaign-seams.test.ps1`;
- **the transport's three campaign actions** in `s8-arm-transport.ps1`: `-RunFaultIds`, `RevisionAction`,
  `ReadReplicas` and `RunFaultTargets`, and `Invoke-VLiteS8Arm`'s revision-POST gate;
- **W1a**, regenerated with `-WritePolicy`, since the transport is in its closure;
- this note.

Nothing here builds a sender. The CLI builds Run's go-gated transport and log channel, and passes them in with the
plan and the C4 retention.

**The second delivery** (`3d2231a7`) fast-forwards `429b05ff`, the first delivery. It:
- merges HA `7acc113c` (batch 72) as `309b58cc`. Only W1a conflicted, and it was regenerated with `-WritePolicy`;
- merges S2's campaign slice 2 `d511bed0` as `38666618`, for option A's step-refusal query;
- fixes the review of `429b05ff` (F1, F2, F3; [below](#the-review-of-429b05ff));
- adds option A's step-refusal reads to `ReadConsole` (the coordinator's ruling;
  [below](#readconsoles-step-refusal-reads-option-a)).

**The third delivery** (`88cefd4e`) fast-forwards `3d2231a7` with the coordinator's D3 ruling: QDW's D3 guard keeps its
pattern and admits exactly one pinned exception, S2's schema string in `s8-campaign.ps1`
([below](#the-d3-fix-third-delivery-2026-12-06)).

**The fourth delivery** (`98100077`) fast-forwards `88cefd4e` ([below](#the-fourth-delivery-2026-12-06)):
- `318ea85b`: F1's tightening (a file or an assembly that didn't load refuses), and S8-01's console references selected
  by content (the CI child's `:888` gap);
- `808263e4`: S2's campaign commit B (`bdd5bdae`), merged so that the CI child takes S2 and S3 in one step;
- `733ddab6`: the review of `3d2231a7` (S1-S4). An oversized answer is no answer. A fault whose answered POST's
  response isn't retained stops, saying the POST was sent. The deadline's text is compared ordinally, and the
  step-refusal window's edges are pinned with a clock between seconds;
- `57471974`: HA `45bec5b3` (batch 72b), merged first as the coordinator asked. Only W1a conflicted, and it was
  regenerated with `-WritePolicy`;
- `ArmGet`'s executions kind (the coordinator's ruling): row 14 judges each request job's executions list, so the seam
  reads it and keeps the bytes;
- doc D, with the full QDW at `88cefd4e` on pwsh.

**This delivery** fast-forwards `98100077` ([below](#the-fifth-delivery-2026-12-07)):
- `6a89ecf9`: T2-3, `s8-ordinal.test.ps1` pins its scanned and pending modules (`dd009-s8-ordinal.md`);
- the review of `98100077` and `6a89ecf9`:
  - D1: R5's consequence corrected for console reads;
  - D2: the ordinal job lookups pinned, by cases and the mutants J01-J05;
  - D3: "`$pending` only shrinks", enforced (`dd009-s8-ordinal.md`), whose pending count now says nine;
- the full QDW at `98d9494f`, on both shells.

**Base (first delivery).** `mahpate-ha-s3-campaign-seams` started at `9a463bca`:
- the CI child's batch-72 line `ea1f5d02`;
- S3's probe fix `f2f1cbd8`, merged as `eab2eca7`;
- S2's campaign slice 1 `73b32006`, whose seam contract this implements.

HA was `c75756db` (batch 71), already in that base. Batch 72 came in by merge, never by force.

**Who wires what.** The CI child does all of this in batch 73's composition commit, as agreed:
- **QDW** loads `s8-campaign-seams.ps1` and `s8-campaign.ps1`.
- **`'Run'` joins `LiveGoModes`**, with LG14 re-pinned.
- **`New-VLiteS8LiveTransport`** passes `-RunFaultIds @($ids.apps.w0, $ids.apps.gw)` exactly when `-GoMode 'Run'`.
- **`New-VLiteS8ArmSender`** refuses a revision-action POST unless it was built for Run. The refusal comes before the go
  check and the token, so it is a second layer under this transport's.
- **`Assert-VLiteS8CommandScope -Campaign`** and `-Mode Plan`'s `campaign = Get-VLiteS8CampaignCommands $plan`.
- **No `ListExecutions` seam.** S2's commit D drops it, and row 14 reads through `ArmGet`'s executions kind; the CI
  child's Run wiring binds none.
- **`s8-campaign-seams.test.ps1` and `s8-campaign.test.ps1`** join ci.yml's 5.1 list.
- **W1a** is regenerated last. The seams module joins W1a's closure only when QDW loads it.

The transport tests live in this module's suite, not `s8-arm-transport.test.ps1`. The CI child edits that suite
(`New-VLiteS8ArmSender`) in the same batch, so neither change touches the other's file.

## The seams

`New-VLiteS8CampaignSeams -Transport <Run's transport> -LogChannel <the run's log channel> -Plan <phase 2's plan>
-Retention <C4 retention>` returns exactly these six scriptblocks. The retention is the run's C4 retention, as phase 2
builds it (`New-VLiteS8C4Retention` over `New-VLiteS8EvidencePublisher`, QDW :2118).

| Seam | Request | Answer | What it sends |
|---|---|---|---|
| `ArmGet` | `@{ kind = 'revisions'; role = 'w0' \| 'gw' }` | `@{ status; bytes; evidence }` | GET `<app ID>/revisions?api-version=2024-03-01` (transport `ReadRaw`) |
| `ArmGet` | `@{ kind = 'app'; role }` | `@{ status; bytes; evidence }` | GET `<app ID>?api-version=2024-03-01` (`ReadRaw`, the explicit pinned GET) |
| `ArmGet` | `@{ kind = 'executions'; job }` | `@{ status; bytes; evidence }` | GET `<job ID>/executions?api-version=2024-03-01` (`ReadRaw`), one of the plan's request jobs |
| `ReadReplicas` | `@{ role; revision }` | `@{ status; bytes; evidence }` | GET `<app ID>/revisions/<revision>/replicas?api-version=2024-03-01` (transport `ReadReplicas`) |
| `Fault` | `@{ method = 'POST'; path }` | `@{ StatusCode; evidence }` | POST `<app ID>/revisions/<revision>/{restart\|deactivate\|activate}?api-version=2024-03-01` (transport `RevisionAction`) |
| `ReadConsole` | `@{ app; query; notBeforeUtc }` | `@{ rows; evidence }` | GET of the read's plan-form URL, only its timespan filled in, through the channel's Send |
| `ReadConsole` | `@{ job; execution; query; notBeforeUtc }` | `@{ rows; evidence }` | GET of the job's step-refusal plan-form URL, only its execution and timespan filled in (option A) |
| `Clock` | none | the channel's UTC clock, as a `DateTimeOffset` | nothing |
| `Sleep` | whole seconds, 1 to 3600 | nothing | the channel's Sleep |

`Get-VLiteS8CampaignConsoleQueryUrls $Plan` gives the console reads' plan-form URLs, in order: w0's three fixed reads,
then the step-refusal read of each of the plan's xfer and stage request jobs, in plan order (nine for a full plan). It
is one pure function of the plan, for `-Mode Plan` and the command scope. The nine equal S2's own listing
(`Get-VLiteS8CampaignQueryUrls`): its `w0-console`, `w0-witness` and `w0-admission`, then its six `<job>-refusal`
entries, in order.

**Construction.** It checks every input before any seam exists, and sends and retains nothing. In order:
1. the transport is not null;
2. the channel passes `Assert-VLiteS8LogChannel`;
3. the retention has a `Publish` scriptblock;
4. the plan gives the console reads: a string `runId` that `Get-VLiteS8RunIds` takes, and a workspace GUID that
   `Get-VLiteS8LogUrl` takes;
5. the plan gives the step-refusal reads: `resources` is a list, and each xfer or stage request job in it has a
   string name, named once, that S2's refusal query takes;
6. the plan gives the request jobs, for `ArmGet`'s executions kind: each entry of `resources` with a request step
   has one of the request steps' names (`$script:VLiteS8RequestSteps`), a string name, named once, and an ID that is
   exactly the run's job of that name, which `Get-VLiteS8ArmJobPath` takes;
7. the plan gives the run's window: `limits.activeSeconds`, a number from 1 to 28800 (below);
8. the channel's workspace is the plan's;
9. the transport's `RunFaultTargets` names exactly this run's w0 and gw, ordinally sorted.

So a Rehearsal, Image or ReadDelete transport is never used. Neither is one built for another run, or one that answers
anything else. Each refusal is `s8_campaign_seam_refused: transport|channel|retention|plan`.

**`ArmGet`** reads one of this run's two apps. `kind = 'revisions'` is the app's revisions list, which S2's
`Get-VLiteS8CampaignRevision` reads. `kind = 'app'` is the app itself, for S8-02's app projections (its table's row
3). S2's slice 1 doesn't call it yet; it is within the coordinator's invariant 3 ("the run's own app IDs").

**`ArmGet`'s executions kind** (the coordinator's ruling, fourth delivery) reads one request job's executions list.
Row 14 (campaign-driver) judges its names, so the bytes it judges are kept.
- **The request** is exactly `@{ kind = 'executions'; job }`. A request that names a `job` field is this kind's; one
  that names a `role` is the app's. Any other kind refuses `kind`, and other fields refuse `request`.
- **The job** is the name of one of the plan's request jobs (construction step 6): 14 for a full plan, d9's 2, then
  three each of xfer, work, stage and suffix, in plan order. They come from the plan's resources, never a name
  pattern. Any other job refuses `job`, before anything is sent or retained: the driver job, a driver step's job,
  another run's, a fourth work job, w0, capitals, a padded name, the job's ID, empty, none, an array or a number.
- **The GET** is `Get-VLiteS8ArmJobPath(<that entry's ID>, 'executions')`, through the transport's `ReadRaw`. That
  is S2's `Get-VLiteS8CampaignCommands` entry for row 14, byte for byte.
- **The answer** is retained and classified as the revisions list is: the intent before the transport is called, then
  the response's exact bytes, F1's allowlist and load check, and every refusal kind. Any status is an answer, a 404
  too. Unlike the revisions list, a list that names a further page comes back as it came, with its status and bytes:
  no other page is read, and S2 reads it as unreadable (row 14 INCOMPLETE).

**Observed revisions.** The seams keep, per role, the revisions that role's latest revisions list named:
- names from a 200 that parses to one JSON object with `value`;
- each name a string of at most 128 characters, matching `<app name>--[a-z0-9]+(?:-[a-z0-9]+)*`, the grammar S2's
  reader uses.

Each revisions read replaces the set. Any other answer empties it: no answer, a non-200, a body that isn't one JSON
object, no `value`, or a list that names a further page. `Fault` and `ReadReplicas` take only an observed revision.
So "that app's revision" (invariant 1) and "that revision's replicas" (invariant 3) come from ARM's own answer, not
the caller's string.

**`ReadReplicas`** takes a role and an observed revision of that role. It is one GET through the transport's
`ReadReplicas`.

**`Fault`** admits a path only when all of these hold:
- it is under w0's or gw's exact ID, `/revisions/`, then a non-empty revision segment;
- the revision is observed for that app;
- with `<revision>` put back, the path is one of `Get-VLiteS8FaultActions`' paths for some platform fault on that app,
  a set built at construction;
- that placeholder form passes `Assert-VLiteS8FaultActionScope` (decision 21).

It then retains the request and sends one `RevisionAction` (`id`, `revision`, `verb`). The transport rebuilds the
identical path from them. Anything else refuses `fault` or `revision` before any request.

**`ReadConsole`** takes only one of the campaign's fixed reads (`$script:VLiteS8CampaignConsoleReads`). Each is
(role, marker names) of S2's markers, with S2's own query text (`Get-VLiteS8CampaignConsoleQuery`):

| # | App | Markers | S2's use |
|---|---|---|---|
| 1 | w0 | refusal, witness | rows 1 and 2 (AD-C1, AD-C2) and each S8-01 repetition (AD-C4) |
| 2 | w0 | witness | S8-03, row 9 (the receipt) |
| 3 | w0 | admission | S8-04, row 10 (S3's latch events) |

- **App and query.** The app must be a fixed read's app, and the query must be that same read's text, ordinally. Any
  other pair refuses before any GET: another order of markers, a subset, all three, the log channel's witness query,
  an extended query, or gw's query under w0.
- **The window.** `notBeforeUtc` is UTC: a `DateTimeOffset` with offset zero (as `Read-VLiteS8CampaignConsole` passes
  it) or a UTC `DateTime`. Each GET's timespan is `Get-VLiteS8LogTimespan(notBefore, the channel's clock)`, so it ends
  at that GET's own clock.
- **The URL.** It is the plan-form URL with `<timespan>` replaced by the encoded timespan. That is byte for byte
  `Get-VLiteS8LogUrl(workspace, query, timespan)`.
- **Retries.** No answer, a 408, a 429 or a 5xx is tried again 15 seconds later, three GETs in all. That is the log
  channel's access-probe bound (`VLiteS8LogAccessAttempts`, `VLiteS8LogAccessIntervalSeconds`).
- **Refusals.** Only a genuine no-answer failure is tried again (F1, [below](#the-review-of-429b05ff)). Any other
  failure below the seam refuses `console sender` at once: the channel's URL gate, its token, an oversized body, the
  go, any other error. So does any other status. Three GETs without an answer refuse `console unanswered`; no rows
  are ever invented.
- **The rows.** A 200 body must be `Get-VLiteS8LogTable`'s one table with exactly S2's projected columns, in order:
  `TimeGenerated` a `datetime`, the other five `string`s. Each row must be an array of six cells; a row that is a JSON
  object refuses (F2). Each row comes back as an ordinal dictionary of column to cell, as the workspace sent it; S2's
  reader checks the cells. An empty table is an empty array, and one row is still an array.

S2 uses exactly these three pairs. A new w0 console read extends `$script:VLiteS8CampaignConsoleReads`, and so the
Plan listing, in the same change.

### ReadConsole's step-refusal reads (option A)

The coordinator's ruling (option A): S2's driver reads a Failed xfer's or stage's refusal line (AD-C9), so that a
product refusal is a FAIL and `admin_dir_busy` gets its one retry, rather than either becoming INCOMPLETE. S2's
`Read-VLiteS8CampaignStepRefusal` sends `@{ job = <name>; execution; query; notBeforeUtc = <DateTimeOffset at offset
0> }`. The seam takes the job form when the request's own keys name `job` (ordinally); otherwise it takes w0's form,
unchanged. Each check refuses before anything is sent or retained, in this order:
1. **Fields:** exactly `job`, `execution`, `query`, `notBeforeUtc`, by the dictionary's own keys (`request`).
2. **The job** is one of the plan's step-refusal jobs: an entry of `$Plan.resources` whose `requestStep` is `xfer` or
   `stage`, by the plan's own resources and in its order, never by a name pattern. For a full plan that is
   `vha-s8-<run>-drv-{xfer,stage}-{0,1,2}`, six. A string, ordinally (`console job`).
3. **The execution** passes `Assert-VLiteS8LogExecution job execution`: `<job>-` and 1 to 16 of `[a-z0-9]`
   (`console execution`).
4. **The query** is ordinally S2's `Get-VLiteS8CampaignStepRefusalQuery job execution`: the log channel's execution
   query plus `| where Log startswith_cs '{"error":'` (`console query`).
5. **The not-before** is a UTC instant, as for w0's form (`console not-before`).
6. **The clock** is the channel's, a UTC `DateTime` (`console clock`).
7. **The window.** The not-before is never past the clock, and never more than the run's window W before it:
   `now - W <= notBefore <= now`, to the tick. W is the plan's `limits.activeSeconds`, the run's whole active window,
   which phase 2 admits above 0 and up to `VLiteS8CapacityActiveSeconds` (8 h). It is taken in whole seconds, rounded
   down, and must be at least 1 second. A missing, non-numeric, NaN, infinite or out-of-range value refuses `plan` at
   construction; a not-before outside the window refuses `console not-before`.
8. **The URL.** The job's plan-form URL is `Get-VLiteS8LogUrl` of S2's query for the execution `<job>-0`, with
   `<job>-0-` (the replicas' prefix) replaced by `<execution>-` and the timespan by `<timespan>`. The seam fills in the
   execution, and the result plus a timespan must be byte for byte `Get-VLiteS8LogUrl` of the request's query
   (`console query`). So a query whose text named the execution anywhere else could not be sent through its plan form.

Then it is one read, as w0's: the query text retained first, then up to three GETs, 15 seconds apart, each timespan
from the not-before to that GET's clock. The rows are the log channel's execution projection and its ingestion time:
`TimeGenerated`, `JobName`, `ContainerGroupName`, `Log`, `_ResourceId` and `IngestedTime`, with `TimeGenerated` and
`IngestedTime` as `datetime`s and the rest `string`s (`VLiteS8LogSchema`). S2's reader checks each row's environment,
job and execution prefix, and parses `{"error":"<code>: ..."}`. Polling (every 30 s, at most 15 minutes after the
execution ends) is S2's; the seam reads once per call and never replays a deciding answer.

## The transport's campaign actions

`New-VLiteS8ArmTransport -RunFaultIds <ids>` is given to Run's transport only.
- **The IDs.** Each must be the run's own w0 or gw app:
  `<root>/providers/Microsoft.App/containerApps/vha-s8-<12 hex>-(w0|gw)`, exactly, among the transport's owned IDs,
  with its 12 hex digits one of the transport's run tokens, and named once. Otherwise
  `run fault IDs must be the run's own w0 and gw apps`. Without the parameter, or with `$null` or none, no revision
  action is admitted.
- **`RevisionAction`** takes exactly `{action, id, revision, verb}`:
  - a transport without fault apps refuses `s8_arm_refused: revision action: not a Run transport`;
  - the ID must be a string that is one of the fault apps (`…: target`);
  - the verb must be `restart`, `activate` or `deactivate`, ordinally (`…: verb`);
  - the revision must be a string of at most 128 characters in the app's revision grammar
    (`s8_arm_refused: revision`).

  Then one POST of `<id>/revisions/<revision>/<verb>?api-version=2024-03-01`, with no body or header: one exchange,
  never replayed. A lost answer propagates. Any answer, a 500 included, comes back once as
  `@{ status; bytes; headers; errorCode }` (`ConvertTo-VLiteS8ArmRawReply`).
- **`ReadReplicas`** takes exactly `{action, id, revision}`. The ID must be a string, owned, and of type
  `Microsoft.App/containerApps` (`s8_arm_refused: replicas: target`). The revision must be in that app's grammar. Then
  one GET of `<id>/revisions/<revision>/replicas?api-version=2024-03-01`, on any transport.
- **`RunFaultTargets`** takes exactly `{action}`. It answers the fault apps, ordinally sorted and item by item, locally,
  with no request.
- **`Invoke-VLiteS8Arm`'s gate.** A POST that is not a job start must match a fault app's own revision action, exactly
  as `RevisionAction` writes it: the app's ID, `/revisions/<app name>--<suffix>/`, one of the three verbs, and the
  pinned API version, at most 1024 characters. Otherwise it refuses `unsupported ARM method: a POST only starts a job
  or takes a Run fault app's revision action`, before anything is sent. A state without fault apps (every existing
  transport, and the guard tests' bare states) admits no revision POST.

So the revision POST has four layers:
1. the seam's planned set and decision 21's scope;
2. the transport's target, verb and revision checks;
3. `Invoke-VLiteS8Arm`'s path gate;
4. the CI child's sender, which takes it only when built for Run.

## Plan listing, for the CI child

`Get-VLiteS8CampaignCommands` lists, with `New-VLiteS8ArmCommand` or `New-VLiteS8UrlCommand` (phase `run`, step = the
row), no body:
- **Reads**, GET, for w0 and gw:
  - `<app id>/revisions?api-version=2024-03-01`;
  - `<app id>/revisions/<revision>/replicas?api-version=2024-03-01`;
  - `<app id>?api-version=2024-03-01`. This is the third form, `kind = 'app'`, which the earlier reply didn't
    list; it needs listing.
- **Executions**, GET, for each of the plan's request jobs: `Get-VLiteS8ArmJobPath(<job id>, 'executions')`, which
  S2's `Get-VLiteS8CampaignCommands` already lists for row 14 (`campaign-driver`, purpose `executions`). Section 17
  checks that the seam sends exactly those 14, in plan order.
- **Faults**, POST: exactly `Get-VLiteS8FaultActions`' paths for every platform fault on w0 and gw, with
  `$script:VLiteS8RevisionPlaceholder`. The seam admits gw's too, because decision 21 does; S2's S8-01 drives w0.
- **Console**, GET: `Get-VLiteS8CampaignConsoleQueryUrls $Plan`, nine URLs for a full plan. w0's three have only
  `<timespan>` filled in at run time; each step-refusal read has `<execution>` and `<timespan>` filled in, as
  `Get-VLiteS8ProbeQueryUrl`'s pattern does. The command scope must derive its set from the plan through this function,
  not from the list it checks.

## Evidence

Every exchange's bytes are retained create-only through the C4 retention (`New-VLiteS8C4Artifact`). Each result's
`evidence` lists the ArtifactRefs in order:
- **An ARM read or fault:**
  - the exchange's intent, canonical `{"intent":{"method":...,"path":...}}` (`application/json`), retained before the
    transport is called. It records what the seam was about to send, never that it was sent: a refusal below the seam
    may stop it first (F1);
  - then the response's exact bytes (`application/json`).

  A retention that refuses stops the seam before the request goes out (`s8_campaign_seam_refused: retention`), for
  every seam: all three `ArmGet` kinds, `ReadReplicas`, `Fault` and both `ReadConsole` forms. A lost answer keeps the
  intent's ref alone.
- **A console read:** the query text (`text/plain`) before the first GET, then the deciding 200's exact bytes.

Identical bytes reuse their first reference, as C4 does.

**No answer is never an answer:**
- **No-answer failures.** A genuine no-answer failure (F1's allowlist, below), or an answer without an int status and
  `byte[]` bytes, returns the intent's evidence and no `status`. `Fault` returns no `StatusCode` either. Nothing
  fabricates a code. Any other failure below the seam refuses (`arm sender`).
- **Further pages.** A revisions or replicas list whose JSON names a non-null `nextLink` also returns no `status`
  (both refs kept). The seams read one page, and S2 reads a missing status as unreadable. An executions list comes back
  as it came, with its status: S2's row-14 reader judges its `nextLink` as unreadable itself.
- **How S2 reads it** (`d511bed0`, X1). A missing `status` is an unreadable read. A missing `StatusCode` is an unknown
  fault outcome, which stops the campaign. A seam's throw is never caught: it stops the campaign with the seam's
  message.

## Refusals

Every refusal is a fixed `s8_campaign_seam_refused: <name>` and echoes no input:
- `transport`, `channel`, `retention`, `plan` (construction);
- `request` (fields: exactly the seam's, by ordinal name, in an `IDictionary`, by its own keys);
- `role`, `kind`, `job`, `revision`, `fault`;
- `arm sender` (F1: a failure below an ARM seam that is not a lost answer);
- `console app`, `console job`, `console execution`, `console query`, `console not-before`, `console clock`,
  `console sender`, `console response`, `console status`, `console unanswered`;
- `clock`, `sleep`.

The one stop after a sent request is `Fault`'s, when its POST was answered but the answer can't be retained:
`s8_campaign_seam_stopped: the POST was sent and answered <status>, but its response was not retained` (S1). It names
only the transport's int status, so the restart is known to have been accepted or not.

The transport's are listed above.

## The review of 429b05ff

The coordinator's review found F1 (MEDIUM), F2 and F3 (LOW). All eight contracts held, and no attempt got a revision
POST past the gates.

**F1, fail closed with an allowlist (the coordinator's ruling).** `429b05ff` turned every transport exception into no
answer, including refusals raised before anything was sent: a fault refused by the go returned only its evidence, with
no POST sent, and S2 carried on. Now `Test-VLiteS8CampaignSeamNoAnswer` decides, for all three ARM seams (one
`Complete-VLiteS8CampaignSeamExchange` for `ArmGet` and `ReadReplicas`, and `Fault`'s own call) and both `ReadConsole`
forms:

The table is the model as of the fourth delivery: S1, S3 and F1's tightening (the reviews of `88cefd4e` and `3d2231a7`)
moved an oversized answer to no answer and a load failure to refusal, and made every text match ordinal.

| Failure below the seam | Class | ARM seam | ReadConsole |
|---|---|---|---|
| a body past its deadline: exactly `response body not read before its deadline`, compared ordinally by the seams (S3) | no answer | no status (no `StatusCode`), the intent's ref | tried again |
| sent and answered, but the answer is unusable: exactly `malformed ARM response` (`Invoke-VLiteS8Arm`, after its send), `ARM response is not valid UTF-8` (the raw readers and the live sender's decode), `oversized ARM response` or `s8_log_refused: oversized` (the live ARM and log senders' body reads, past their caps; S1) | no answer | the same | tried again |
| `HttpRequestException`, `IOException` or `OperationCanceledException`, or a type derived from one (`TaskCanceledException` for a timeout, `EndOfStreamException`), thrown as itself or as a .NET call's inner error (`MethodInvocationException` only), but not a load failure | no answer | the same | tried again |
| anything else: the go (`s8_go_refused: ...`), a sender's gate (`s8_arm_refused: ...`, `s8_log_refused: ...`), `Invoke-VLiteS8Arm`'s POST gate (`unsupported ARM method: ...`), the token (`no ARM token ...`), a file or an assembly that didn't load (`FileNotFoundException`, `FileLoadException` or a derived type, whatever its text), any other error or .NET error, an `AggregateException` (never unwrapped), a message that names a no-answer type, any text above in another case or with an ignorable character appended | refusal | `s8_campaign_seam_refused: arm sender`; the intent alone kept | `console sender` at once, not tried again |
| `Fault` only: its POST was sent and answered, but the answer's bytes can't be retained (S1) | stop | `s8_campaign_seam_stopped: the POST was sent and answered <status>, but its response was not retained` | (reads refuse `retention`) |

Types are matched by full name along the base-type chain (a load failure by `-is`, so a derived type too), and texts
ordinally. A `Fault` that a layer refuses keeps only its intent, which never says the POST was sent.

**F2.** A console row that is a JSON object, not an array, refuses `console response` in both forms. At `429b05ff`,
deleting the `-isnot [array]` guard survived the suite: a six-member object parses to a dictionary whose Count is 6,
and became a row of six `$null`s. E5's equivalence argument was false, and is struck below. Write-ahead is now pinned
for every seam: refusing-retention cases for `ArmGet kind='app'` and `ReadReplicas` join those for the revisions read,
`Fault` and `ReadConsole`, and mutants W01-W05 make each seam's write-ahead tolerant.

**F3.** On a dictionary, `$Request.Count` and `.Keys` return the values of entries named `Count` and `Keys`. The exact
field checks now read the dictionary's own keys (`@($Request.PSBase.Keys)`, and their count) in
`Assert-VLiteS8CampaignSeamRequest`, `Assert-VLiteS8ArmCampaignRequest` and `Assert-VLiteS8ArmProbeRequest`. The seams'
form choice reads them too (`Test-VLiteS8CampaignSeamField`).

**X1** went to S2: `s8-campaign.ps1` catches no seam throw (`d511bed0`).

## Judgment calls

1. **The seams' fault binding.** The seams bind the fault apps through `RunFaultTargets`, a local answer, so building
   them sends nothing. A transport that names more, fewer or other apps, or names them unsorted, is refused.
2. **Observed revisions.** They come from the latest list, as above. The alternative, any revision in the app's
   grammar, would let a stale or caller-made name reach a POST.
3. **One page.** A paged revisions or replicas list has no status rather than a partial answer. A single-revision
   app's list is one page.
4. **ReadConsole's retries** use the log channel's access-probe bound (three GETs, 15 s), not its 60-attempt step
   bound. S2's own polling (30 s, within its AD-C bounds) sits above each read.
5. **`kind = 'app'`** is added for S8-02 (above).
6. **Sleep** takes 1 to 3600 whole seconds (`int` or `long`) and gives the channel an `int`. S2 sleeps 10 or 30.
7. **Clock** answers the channel's clock (a UTC `DateTime`) as a `DateTimeOffset`; any other clock value refuses.
8. **The transport tests are in this suite** (sections 1-7), so the CI child's batch-73 edits to
   `s8-arm-transport.test.ps1` don't conflict. F3's probe-request case is the exception: it sits in that suite's
   `Test-ProbeBinding`, away from `New-VLiteS8ArmSender`.
9. **ReadConsole joins F1's allowlist.** At `429b05ff` it refused only a message starting `s8_` and tried any other
   failure again. Now any failure that isn't a lost answer refuses `console sender` at once, as the ruling requires of
   the ARM seams. A generic error is no longer retried.
10. **A malformed, undecodable or oversized answer is no answer.** Each is thrown only after its request was sent, so
    the request may have taken effect: `Fault` gives no `StatusCode` (S2: unknown outcome, the campaign stops) and a
    read gives no status (unreadable). Neither may claim a refusal before sending. An oversized answer joined in the
    fourth delivery (S1); at `3d2231a7` it refused.
11. **Only `MethodInvocationException` is unwrapped.** It is how PowerShell wraps a .NET call's own error. An
    `AggregateException` is not unwrapped: it can carry several errors, and a refusal among them must not read as a lost
    answer.
12. **The step-refusal window** is the plan's whole active window, not the step's start: a bound the seam can check
    from its own inputs. W0's form keeps its earlier check (a UTC instant, no window).
13. **The step-refusal jobs come from the plan's resources.** A resource that isn't a dictionary is skipped, which can
    only shrink the set. A job named twice, or a name that isn't a string or that S2's query refuses, refuses the
    plan.
14. **The step-refusal URL is cross-checked** against `Get-VLiteS8LogUrl` of the exact query, after the execution is
    filled in. A drift in S2's query text that its plan form can't carry refuses `console query` rather than sending a
    URL the plan didn't list.
15. **A load failure is decided first, by type, whatever its text** (F1's tightening). A `FileNotFoundException` that
    carries a malformed answer's text, or a `FileLoadException` that carries the deadline's, still refuses (L05, L06).
16. **S8-01's console references are selected by content, not counted.** Other evidence in S2's row (commit B's ARM
    exchanges, commit C's stop paths) can't break the case, and a dropped or reordered console reference still does.
17. **`-Mutants` takes `-Sections`**, so a later section can be shown to kill a mutant alone (K01, K02). The full
    table still runs every section.
18. **`Fault`'s stop names only the transport's int status.** It is ARM's answer, not the caller's input, so F1's
    "echo no input" holds. Reads keep `retention`: a GET has no effect to misstate.
19. **The deadline's ordinal comparison lives in the seams**, not in the transport's `Test-VLiteS8ArmNoResponse`, which
    the transport's own polls use. Those are outside this slice (R7).
20. **A request job's step must be one of the request steps (`$script:VLiteS8RequestSteps`), or the plan refuses.** S2's
    row 14 asks for every resource with a non-null `requestStep`. A step outside that table is no plan that phase 2
    builds, so the seams refuse to be built rather than skip a job that S2 would then ask for. For a phase-2 plan the
    two sets are the same 14 jobs.
21. **The executions kind is keyed by the job's name**, as S2 proposed and as option A's job is. The seam maps the name
    to that entry's ID through the plan, so a caller never names a path or an ID.

## The D3 fix, third delivery (2026-12-06)

**Withdrawn by batch 78 (coordinator, 2026-12-08, after run B).** Go-4's run B (`2ab6c08d5013`) refused at the campaign's
input check, `s8_campaign_refused: seed receipt`. Campaign-binding's product half carries `seed-receipt.json`, WP-B1's
retained engine receipt, `vlite.tenant-seed-receipt/1` (`seed.rs`; `dd009-seed-publish.md`, WP-B1's object 2), not a /2
receipt. `vlite.tenant-seed-publish-receipt/2` is the publication receipt's schema, the staging file's own bytes (WP-B1's
object 4). So this ruling's premise was wrong. Batch 78's campaign reads the /1 receipt and holds no `seed-publish-receipt`
token, and QDW's D3 is strict again: zero occurrences, in every module, with no exception (`dd009-s8-campaign.md`,
sections 5 and 14). What follows is the record of the 2026-12-06 delivery.

The coordinator's ruling on D3, a fast-forward on `3d2231a7`, before T2-3. `3d2231a7`'s full QDW stopped at D3 on S2's
line (`s8-campaign.ps1:761`; [above](#executed-offline-evidence-second-delivery-3d2231a7-2026-12-06)).

**The ruling.**
- **The pattern stays:** any token that isn't a comment and matches `seed-publish-receipt|seed_publish_receipt`, in every
  HA module that isn't a test or a test helper, fails D3.
- **One pinned exception:** `s8-campaign.ps1` may hold the string token `vlite.tenant-seed-publish-receipt/2`, exactly once.
  That is S2's `$script:VLiteS8CampaignSeedReceiptSchema` (`d511bed0`:761), read then as the schema of `seed-receipt.json`,
  which it is not (batch 78, above). Campaign-binding's
  product half carries that receipt and the campaign reads it: the binding step's own check, which is D3's designed path
  ("the binding step is its check"). Nothing reads the staging file `<seed-id>.seed-publish-receipt.json`.
- **Everything else still fails D3:** any other module (a module whose name differs only by case included), any other
  token (another string, a bare word, a variable, the schema in other case), and a second occurrence.

**"Exactly once"** is read as a bound on admission. No occurrence passes, since D3 never required S2's read. Two or more
fail, and then every occurrence is listed, so neither one counts as the admitted one.

**How** (`qualify-disposable-writer.test.ps1` only; no module changes):
- `Get-StagingReceiptHits` takes `(name, text)` modules and returns each `module:line` that fails D3. It tokenizes with
  `PSParser`, skips comments, and admits a matching token only when the module name is ordinally `s8-campaign.ps1`, the
  token is a `String`, and its content is ordinally the schema.
- `Test-StagingReceiptBehaviour` runs it over the real tree (still asserting that `qualify-disposable-writer.ps1` is
  scanned), then over eleven fixtures, each with its exact expected hits.
- D3 moved from the h-wiring body (old :5682-5691, now a one-line pointer) to just after W7, so that `-D3Only` runs it
  alone and `-D3Mutants` runs its mutants. In a full run it now fails early, before the long body. W7's behaviour test
  runs first, as it does for every switch.
- The new switches `-D3Only` and `-D3Mutants` go on line 1. With the D3 section and the pointer, those are the only hunks,
  for the CI child's composition.

| Fixture | Hits |
|---|---|
| the schema once in `s8-campaign.ps1` | none |
| a comment naming the staging file | none |
| another module naming the staging file | `s8-cleanup.ps1:2` |
| the schema in another module | `s8-campaign-seams.ps1:1` |
| the schema twice in `s8-campaign.ps1` | both lines |
| the staging file beside the schema in `s8-campaign.ps1` | the staging file's line only |
| another receipt string (`…/3`) in `s8-campaign.ps1` | its line |
| the schema in capitals | its line |
| the schema as a bare word (a `CommandArgument`) | its line |
| a snake-case variable | its line |
| the schema in a module named `S8-Campaign.ps1` | its line |

**Red first.** Both shells, the tip's modules (HA `7acc113c` plus `d511bed0`):

| Run | pwsh | 5.1 |
|---|---|---|
| `3d2231a7`'s full QDW | stops: `D3: an HA module reads the seed's staging receipt: s8-campaign.ps1:761`, 1659 s | the same, 3128 s |
| `3d2231a7`'s D3 block alone (:5682-5691, verbatim, `$PSScriptRoot` → the tip's `ha`) | exit 1, the same message | exit 1, the same message |
| Green: `-D3Only` | 40 checks, 11 s | 40 checks, 10 s |

The 40 are W7's 27 and D3's 13: the two real-tree checks and the eleven fixtures.

**Mutants** (`-D3Mutants`): each one runs `-D3Only` in a fresh process, in a scratch clone holding this checkout's
scripts. Killed means a nonzero exit, a `D3: ` message and no parse error. The deciding check was identical on both
shells (pwsh 106 s, 5.1 107 s; 51 checks each):

| Mutant | Change | Deciding check |
|---|---|---|
| D00 (control) | a comment naming the staging file, appended to `s8-campaign-seams.ps1` | survived |
| D01 | `s8-campaign-seams.ps1` names `'<seed-id>.seed-publish-receipt.json'` | real scan: `s8-campaign-seams.ps1:462` |
| D02 | the schema moved: `s8-campaign.ps1`'s string split into two tokens with the same value, the token assigned in `s8-campaign-seams.ps1` | real scan: `s8-campaign-seams.ps1:462` |
| D03 | a second occurrence in `s8-campaign.ps1` | real scan: `s8-campaign.ps1:761, s8-campaign.ps1:1613` |
| D04 | the exception widened to the whole module | the staging file beside the schema gives both lines |
| D05 | the exception removed (D3 before the ruling) | real scan: `s8-campaign.ps1:761` |
| D06 | the exactly-once rule removed | the schema twice gives no hits |
| D07 | the token compared `OrdinalIgnoreCase` | the schema in capitals gives no hits |
| D08 | the `String` type check removed | the schema as a bare word gives no hits |
| D09 | the module name compared `OrdinalIgnoreCase` | `S8-Campaign.ps1` gives no hits |
| D10 | the pattern narrowed to `seed-publish-receipt` | the snake-case variable gives no hits |

The module mutants stay inert when loaded: no edit reads a variable, and D02 keeps `s8-campaign.ps1`'s value. So they
still die only by D3 once the CI child's composition makes QDW load both campaign modules. The test-file mutants are
written with `{D}` for a dollar sign, so that no anchor matches its own table entry.

**The full QDW**, with the committed guard, ran on both shells after the push:
[its counts](#the-full-qdw) are in the fourth delivery.

## The fourth delivery (2026-12-06)

A fast-forward on `88cefd4e`: `318ea85b`, `808263e4` (the merge of S2's `bdd5bdae`), `733ddab6` (S1-S4), `57471974`
(the merge of HA `45bec5b3`), then `ArmGet`'s executions kind and this note. Pwsh 7.6.10 and Windows PowerShell
5.1.26100.9711.

### F1's tightening (the coordinator's approval)

A file or an assembly that didn't load (`FileNotFoundException`, `FileLoadException` or a type derived from one, thrown
as itself or as a .NET call's inner error) refuses as the seam's fixed refusal (`arm sender`, `console sender`),
whatever its text. Both derive from `IOException`, but neither can be a lost answer: a load fails before anything is
sent. `Test-VLiteS8CampaignSeamLoadFailure` unwraps a `MethodInvocationException` and tests `-is`, so a derived type is
caught too. It runs first in the classifier, so no deadline or malformed text makes a load failure no answer.

The live case is a .NET call that loads an absent assembly. `[Reflection.Assembly]::Load` surfaces
`FileNotFoundException` inside a `MethodInvocationException`; the classifier unwrapped it to an `IOException`, so it
read as no answer. `Add-Type -AssemblyName` of an absent assembly already refused on both shells (5.1 throws
`System.Exception`, pwsh `ItemNotFoundException`). It is pinned as a refusal kind.

The classifier, before (`88cefd4e`'s module) and after, identical on both shells:

| Failure | Before | After |
|---|---|---|
| `FileNotFoundException`; `FileLoadException`; `Assembly.Load` of an absent assembly (a .NET call); a type derived from each; `FileNotFoundException` with a malformed answer's text; `FileLoadException` with the deadline's text | no answer | refuses |
| `Add-Type -AssemblyName` of an absent assembly | refuses | refuses |
| controls: `IOException`, `EndOfStreamException` | no answer | no answer |

**Cases:** the eight kinds above join the refusal kinds, each run against the four ARM seams and both `ReadConsole`
forms. **Red, both shells:** the new suite's review section on `88cefd4e`'s module fails `ArmGet's revisions read
when a file that is not found (got '', wanted 's8_campaign_seam_refused: arm sender')`, and the same for
`ReadConsole`'s w0 form with `console sender`. **Mutants** L01-L07 ([below](#the-mutant-table-at-the-final-code)).

### S8-01's console references (the CI child's `:888` gap; the coordinator's ruling)

`s8-campaign-seams.test.ps1:888` pinned the S8-01 row's total evidence, 4. S2's commit B adds the ARM exchanges'
references to the row, so the total is 24, and commit C adds more on its stop paths. The case now selects the console
reads' references by content: each read's `text/plain` query, then its deciding answer's bytes (empty, then the refusal
line), in order, from the row's evidence. Together with the two URLs and the 10,10,10 sleeps, that keeps the exact
console expectation without pinning the row's total.

- **Red, both shells.** `88cefd4e`'s suite on `88cefd4e` plus `bdd5bdae` (a scratch merge) fails `revision-restart
  keeps both console reads' queries and responses, 30 seconds apart (got '24 2 10,10,10', wanted '4 2 10,10,10')`.
- **Green, both shells.** 872 at `318ea85b`, with and without `bdd5bdae`.
- **Mutants.** K01 drops a read's query reference and K02 its response reference. Both are killed on both shells by the
  full suite, whose first failure is `Test-SeamsConsole`'s "its query, then its response's exact bytes". `-Mutants`
  now takes `-Sections`, and `-Mutants -MutantIds K01,K02 -Sections Test-SeamsCampaign` shows the campaign case kills
  each alone: `revision-restart keeps both console reads' queries and responses, 30 seconds apart (got ...)`.

### S2's commit B (`808263e4`)

`bdd5bdae` (commit B `6559039a`, with HA `7acc113c` merged) merges cleanly and touches only S2's files:
`s8-campaign.ps1`, its suite and `dd009-s8-campaign.md`. In a fresh worktree of `808263e4`, on both shells:

| Suite | pwsh | 5.1 |
|---|---|---|
| `s8-campaign-seams.test.ps1` | 872 | 872 |
| `s8-arm-transport.test.ps1` | 1016 | 1016 |
| `s8-campaign.test.ps1` (commit B) | 1130 | 1130 |
| `s8-producer-policy.test.ps1` | 271 | 271 |
| `s8-ordinal.test.ps1` | 210; 23 modules, `violations=0` | 210; the same |
| `qualify-disposable-writer.test.ps1 -D3Only` | 40 | 40 |

D3's 40 show commit B keeps S2's schema string once. The full mutant table at `808263e4`, 195 entries, ran in 4 shards
per shell: 193 killed and both controls (S00, T00) survived on each shell, with an identical deciding check per mutant
(10 minutes).

### The review of `3d2231a7` (S1-S4; the coordinator's rulings)

The independent review found every ruling implemented, and W1a byte-exact (`4c6df3b4`). It asked for these four:

- **S1: an unusable answer to a sent request is no answer, never a refusal.**
  - `oversized ARM response` and `s8_log_refused: oversized` join the texts of answers that came but can't be used.
    Both are thrown only after `SendAsync` returned headers, so the request reached Azure.
  - The suite injects them as no-answer kinds, after the request is recorded (`World.Throw`), and asserts it was
    recorded. A case variant (`Oversized ARM response`) and the oversized ARM text with a soft hyphen are refusal kinds.
    The second keeps R06 (any message starting with the oversized text is no answer) killed.
  - A `Fault` whose POST was sent and answered, but whose response the retention then refuses, stops with
    `s8_campaign_seam_stopped: the POST was sent and answered 202, but its response was not retained`, never a bare
    refusal. The case's fake ARM makes the retention refuse from the POST's answer on. It asserts one POST was sent and
    only its intent was kept.
  - The reviewer's X4 (both oversized texts made no answer) is now the model. N13 and N14, which each drop one of them,
    pin it.
- **S2: R5 reworded** ([below](#residuals)). The classification is unchanged.
- **S3: the deadline's text is compared ordinally in the seams' classifier.** `Test-VLiteS8ArmNoResponse` used `-ceq`.
  The new refusal kinds append U+00AD, U+FEFF, U+0000 or U+200B to the deadline's text, and U+00AD to the malformed and
  both oversized texts. N15 (`-ceq`) and N16 (`OrdinalIgnoreCase`) pin the deadline's comparison, and N17 (`-ceq`) the
  texts' comparison. The transport's own polls keep their check (R7).
- **S4: the step-refusal window's edges at a clock between seconds.** Each edge now runs at 10:00:30 and at 10:00:30.5:
  the clock itself and the window's start are read, and a tick past the clock or before the window's start refuses. The
  reviewer's X6 and X7 are B01 (the upper bound rounded up to the clock's second) and B02 (the lower bound measured from
  the clock rounded down).

The classifier, before (`808263e4`'s module) and after, on each shell:

| Message | Before, pwsh | Before, 5.1 | After, both |
|---|---|---|---|
| `oversized ARM response`; `s8_log_refused: oversized` | refuses | refuses | no answer |
| the deadline's text + U+00AD, + U+FEFF or + U+0000 | no answer | no answer | refuses |
| the deadline's text + U+200B | no answer | refuses | refuses |
| controls: the deadline's text; `malformed ARM response` + U+00AD; `Oversized ARM response` | no answer; refuses; refuses | the same | the same |

**Red first, both shells, identical:**
- **S1 and S3.** The new suite's sections 15-16 on `808263e4`'s module fail 4 of 10 review cases:
  - `ArmGet's revisions read when the deadline's text with a soft hyphen (got '', wanted '...: arm sender')`;
  - the lost-answer case throws `s8_campaign_seam_refused: arm sender` at the first oversized kind;
  - S1's case, `got 's8_campaign_seam_refused: retention'`;
  - `a w0 read when the deadline's text with a soft hyphen (got '', wanted '...: console sender')`.

  `Test-SeamsStepRefusal` passes: the window was right, but unpinned.
- **S4.** `808263e4`'s own suite with B01 and B02 added to its table: `s8-campaign-seams mutants wrong: B01 survived;
  B02 survived`.

**Green.** `s8-campaign-seams.test.ps1` 976 on both shells (872, plus 7 net new refusal kinds and 2 no-answer kinds
across the seams, S1's case, and S4's five edges). `s8-arm-transport.test.ps1` 1016 on both shells (unchanged
transport).

### HA `45bec5b3` (`57471974`)

The coordinator's instruction: merge HA `45bec5b3` (batch 72b: S7a's body allowlist and the W1b membership test) first,
so that the CI child's assembly stays clean. It touches QDW, its suite, W1a, docs and a Rust test; none of the seams'
files. Only W1a conflicted, because both lines had regenerated it (this line `4c6df3b4`, HA `0ba340b8`). It is
regenerated on the merged sources with `s8-producer-policy.test.ps1 -WritePolicy`: blob `47dab393`, 271 checks
without the switch on both shells. The seams module and `s8-campaign.ps1` are not in its closure; the transport is.

### `ArmGet`'s executions kind (the coordinator's ruling)

Row 14 (campaign-driver) judges each request job's executions list, so the seam reads it and keeps the bytes it judges.
S2 drops its `ListExecutions` seam in its commit D. S2 proposed this exact shape, and it is what is built
([above](#the-seams)): `ArmGet @{ kind = 'executions'; job = <name> }` → `{ status; bytes; evidence }`.

- **The module.**
  - `Get-VLiteS8CampaignRequestJobs` derives the plan's request jobs at construction, from its resources, after option
    A's reads: name → `Get-VLiteS8ArmJobPath(id, 'executions')`.
  - `ArmGet` dispatches on the `job` field. Its three kinds share one `kind` refusal, so S30 keeps its one anchor.
  - `Invoke-VLiteS8CampaignListExecutions` retains the intent, then sends one `ReadRaw` through the shared exchange,
    without `-List`.
- **The suite.**
  - Section 15 runs the executions read as a fifth ARM call: every refusal and no-answer kind, the real transport's
    malformed and undecodable answers, F2's write-ahead and F3's `Count` and `Keys` fields.
  - A new section 17 (`Test-SeamsExecutions`, 6 cases):
    - the read itself;
    - all 14 jobs against S2's listing, each answered 404;
    - a further page returned as it came;
    - 23 refused requests;
    - a lost answer;
    - the plan's own jobs: a plan without suffix-2, a further work job read by the plan rather than a name pattern,
      and 10 malformed plans that refuse `plan`.

**Red first, both shells, identical.** The new suite on `733ddab6`'s module (S1-S4, no executions kind), all 11
sections named:
- Sections 1-14 and 16 pass. In all, 2 sections failed and 983 checks passed.
- **Section 15** fails 4 of 10 cases. Each executions call refuses `request`, since that module's `ArmGet` takes only
  `kind` and `role`:
  - `ArmGet's executions read when the go (got 's8_campaign_seam_refused: request', wanted '...: arm sender')`;
  - the lost-answer case and the real transport's answers, at `s8_campaign_seam_refused: request`;
  - `ArmGet's executions read whose retention refuses (got '...: request', wanted '...: retention')`.
- **Section 17** fails 6 of 6. For example, `an executions read with the driver job (got '...: request', wanted
  '...: job')` and `a plan without suffix-2: its read refuses (got '...: request', wanted '...: job')`.

**Already passing at red, so not failing-first:**
- the six `request` refusals in section 17's refused-requests case: a role as well, no kind field, a field's case, the
  job field's case, a path, and a collection that is not a dictionary;
- `a role, not a job`, which refused `kind` already;
- section 15's F3 executions form, which refused `request` already.

A probe of each request against `733ddab6`'s module printed these verdicts, the same on both shells.

**Green, both shells, at the merged tree:**

| Suite | pwsh | 5.1 |
|---|---|---|
| `s8-campaign-seams.test.ps1` | 1110 | 1110 |
| `s8-ordinal.test.ps1` | 210; `s8-campaign-seams.ps1: violations=0` | 210; the same |
| `s8-arm-transport.test.ps1` | 1016 | 1016 |
| `s8-campaign.test.ps1` (S2's commit B, with HA `45bec5b3`) | 1130 | 1130 |
| `s8-producer-policy.test.ps1` (W1a `47dab393`) | 271 | 271 |

The seams suite grows from 976 by 134:
- section 15, 71: 27 refusal kinds × 2, 11 no-answer kinds, 2 real-transport answers, F2 and F3, 2 each;
- section 17, 63.

### The mutant table at the final code

`s8-campaign-seams.test.ps1 -Mutants`: 218 mutants and the 2 comment-only controls (S00, T00), in 4 round-robin shards
per shell. pwsh took 11 minutes. On 5.1, shards 1-3 took 13 minutes; shard 0 was killed at 43 of 55 by the app
restart at 08:53 on 2026-12-07, and was run again whole, in 10 minutes. **Final: 218 killed and both controls
survived, on pwsh and on 5.1, each mutant by the same deciding check on both shells.**

The table, from `808263e4`'s 195 entries, for S1-S4 (`733ddab6`, 203 entries):
- **Added (9):** N13-N17, Z01, Z02, B01 and B02.
- **Re-anchored, the same mutation:**
  - N04 and N05, on the unusable texts' list;
  - N06, N09, and R01-R10 and R12, on the deadline's ordinal line;
  - L06, on the list's new name.
- **Retired (1): R11.**
  - It made the transport's `Test-VLiteS8ArmNoResponse` case-insensitive.
  - The seams no longer call it (S3), so it can't change their verdicts. In the 204-entry run it was the only survivor,
    on both shells (201 killed; both controls survived).
  - N16 now pins the same property in the seams' own comparison. The transport's check is R7.
- **At `733ddab6`:** 201 killed and both controls survived, on each shell, by identical deciding checks (11 minutes).

Then the executions kind added X01-X17 (220 entries). Its first full run killed all 218 on both shells. But X15 died
through a .NET null-argument error, whose text differs between .NET (`Value cannot be null. (Parameter 'bytes')`)
and .NET Framework (`Array cannot be null.`). The paged case now asserts the answer's keys first, so X15's deciding
check is the suite's own on both shells, and the whole table ran again on the final suite.

| Mutants | What | Killed by, on both shells |
|---|---|---|
| L01, L02 | `FileNotFoundException`; `FileLoadException`, dropped from the load check | `ArmGet's revisions read when a file that is not found`; `... an assembly that does not load` |
| L03 | the exact types only (`GetType() -eq`) | `... a type derived from FileNotFoundException` |
| L04 | no unwrap of a `MethodInvocationException` | `... an absent assembly loaded by a .NET call` |
| L05, L06 | a load failure with the deadline's text; with an unusable text, made no answer | `... an assembly that does not load, with the deadline's text`; `... a file that is not found, with a malformed answer's text` |
| L07 | the load check deleted | `... a file that is not found` |
| K01, K02 | `ReadConsole` drops its query ref; its response ref | `Test-SeamsConsole`'s `its query, then its response's exact bytes` ([above](#s8-01s-console-references-the-ci-childs-888-gap-the-coordinators-ruling)) |
| N13, N14 | `oversized ARM response`; `s8_log_refused: oversized`, dropped from the unusable texts | F1's lost-answer case: that kind refuses `arm sender` |
| N15, N16 | the deadline compared with `-ceq`; with `OrdinalIgnoreCase` | `... the deadline's text with a soft hyphen`; `... the deadline's text in another case` |
| N17 | the unusable texts compared with `-ceq` | `... a malformed answer's text with a soft hyphen` |
| R06 | any message starting with the oversized text is no answer | `... an oversized ARM answer's text with a soft hyphen` |
| Z01 | the sent fault's stop made the bare `retention` refusal | S1's `the stop names the sent POST and its status (got 's8_campaign_seam_refused: retention', ...)` |
| Z02 | the stop without its status | the same check (`got '...: the POST was sent and answered, but ...'`) |
| B01 | the upper bound rounded up to the clock's next second | `a tick past the clock refuses before anything is sent or retained, at 10:00:30.5000000` |
| B02 | the lower bound measured from the clock rounded down to its second | `a tick before the window refuses ..., at 10:00:30.5000000` |
| X01 | a step that is no request step's admitted | `a plan with a step that is no request step's (got '', wanted '...: plan')` |
| X02 | the step compared with `-eq` | `a plan with a step in capitals` |
| X03 | a name that is not text admitted | `a plan with a job named as an array` |
| X04 | the exact-ID check deleted | `a plan with a job whose ID is another job's` |
| X05 | the duplicate check deleted | `a plan with a work job named twice` |
| X06, X07 | the path built without `Get-VLiteS8ArmJobPath`; a job with no path admitted | `a plan with a job outside the job grammar` |
| X08 | every resource taken as a request job | the first construction refuses `plan` |
| X09 | the job map compared with `OrdinalIgnoreCase` | `an executions read with the job in capitals (got '', wanted '...: job')` |
| X10, X11 | the kind unchecked for a job; compared with `OrdinalIgnoreCase` | `... with the revisions kind`; `... with Executions` (`got '', wanted '...: kind'`) |
| X12 | the job taken as `[string]` | `... with a job array` |
| X13 | an unknown job not refused | `... with the driver job (got '...: arm sender', wanted '...: job')` |
| X14 | the executions read's write-ahead made tolerant | F2's `ArmGet's executions read sent nothing (got '1', wanted '0')` |
| X15 | `-List`: a further page made no status | `a paged list keeps its status and bytes (got 'evidence', wanted 'bytes,evidence,status')` |
| X16 | no request jobs at construction | F1's `ArmGet's executions read when the go (got '...: job', wanted '...: arm sender')` |
| X17 | the job's start path, not its executions list | F1's `... when the go: nothing sent, its intent alone kept`: another intent was kept |

W04 (the POST's write-ahead made tolerant) is unchanged; its deciding check now names the stop: `a fault whose retention
refuses (got 's8_campaign_seam_stopped: the POST was sent and answered 404, ...', wanted '...: retention')`.

### The full QDW

- **At `88cefd4e`, pwsh: 4037 checks passed** (2664 s, under load), with the committed D3 guard.
- **At `88cefd4e`, 5.1: no count.**
  - The first run took 56943 s, because the machine was suspended overnight. It stopped at C3's overlay case with
    `s8-inputs createdAt stale/future (one hour age, five minute skew)`. The case's manifest is refreshed at `:5901`
    (`Update-HwCreatedAt`), but by then more than an hour of wall-clock time had passed, so phase 2 refused the
    manifest before reaching the overlay check. The suspension caused it, not the code.
  - The rerun was killed by the app restart at 08:53 on 2026-12-07.
- **At `98d9494f`, both shells: pwsh 4342 checks passed (3621 s), 5.1 4338 (4887 s).** The two ran at once, under
  load, in a detached worktree of `98d9494f`.
  - pwsh runs 4 checks more. QDW's own pwsh-only block (`qualify-disposable-writer.test.ps1:1485`, pwsh 7.2 or later)
    runs `templates.ps1` itself: one comparison per body (w0, gw, drv) and one admission. Windows PowerShell 5.1 can't
    run `templates.ps1`, so there the fixture stands for it.
  - The 305 checks more than `88cefd4e`'s 4037 are HA `45bec5b3`'s (batch 72b). Its merge, `57471974`, is the only
    first-parent commit between them that touches QDW or its suite. QDW's module at `98d9494f` is byte-identical to
    HA's, and its suite is HA's plus the D3 guard.
  - The counts hold at `98100077` and at the fifth delivery's tip. Neither changes QDW, and the two suites the fifth
    delivery changes are `*.test.ps1` files, which QDW's scan skips (`:211`) and nothing else in QDW reads.

## The fifth delivery (2026-12-07)

A fast-forward on `98100077`: T2-3 (`6a89ecf9`, recorded in `dd009-s8-ordinal.md`), then the review of `98100077` and
`6a89ecf9`'s three Lows (D1-D3) and the full QDW at `98d9494f` ([above](#the-full-qdw)). Pwsh 7.6.10 and Windows
PowerShell 5.1.26100.9711.

The review verified the four rulings, the executions kind, every count and W1a's regeneration (byte-identical, blob
`47dab393`). An AST inventory found no culture-aware site in the seams module. Its findings:
- **D1 (docs).** R5 said only a `Fault` stops the campaign. A console read that gets no answer on all three GETs refuses
  `console unanswered`, which S2 never catches, so it stops the campaign too. [R5](#residuals) is corrected.
- **D2 (test).** The job lookups were ordinal but unpinned ([below](#d2-the-ordinal-job-lookups-pinned)).
- **D3 (test).** `$pending` could grow. It is fixed in `dd009-s8-ordinal.md`, whose pending count now says nine.

### D2: the ordinal job lookups pinned

`Invoke-VLiteS8CampaignListExecutions` (`:305`) and option A's `Invoke-VLiteS8CampaignReadStepRefusal` (`:422`) look a
job up in an ordinal map. No case sent a job that a culture comparison takes for a plan job. So the reviewer's D01 (the
executions job found by `-ceq`), D02 (`-ccontains`), D03 (an `InvariantCulture` map) and D09 (option A's job found by
`-ceq`) survived the whole suite on both shells. With any of them, a plan job with a soft hyphen appended reads as that
job; the GET still goes to the plan job's own path.

**The cases.** Section 17's refused requests, and option A's `console job` cases, each gain a plan job with U+00AD,
U+200B or U+FEFF appended. The coordinator asked for the first two; U+FEFF is ignorable on both shells too. Option A's
carry xfer0's own execution, so a lookup that took the job would read on. Each must refuse (`job`; `console job`) and
send and retain nothing. The module is unchanged, and already ordinal, so the cases pass on it: they aren't red against
the code. Their red is the mutants'.

Five mutants join the table:

| Mutant | Change | The reviewer's |
|---|---|---|
| J01 | the executions job found by `-ceq` over the plan's jobs | D01 |
| J02 | the same, by `-ccontains`, with its path built from the name | D02 |
| J03 | the request jobs' map with `InvariantCulture` | D03 |
| J04 | option A's job found by `-ceq` | D09 |
| J05 | option A's map with `InvariantCulture` | (new) |

J02 builds its path from the name, because a `-ccontains` check followed by the map's own index would be equivalent:
on both shells a missing key indexes to `$null`, which refuses.

**Red first, identical on both shells.** J01-J05, added to `6a89ecf9`'s table without the cases, all survived:
`s8-campaign-seams mutants wrong: J01 survived; J02 survived; J03 survived; J04 survived; J05 survived`.

**Green, both shells: 1116 checks**: the 1110, plus 3 in section 17 and 3 in option A's. J01-J05 were killed on both
shells, each by the soft-hyphen case, by the same deciding check on both:

| Mutant | Killed by |
|---|---|
| J01, J03 | `an executions read with the job with a soft hyphen (got '', wanted 's8_campaign_seam_refused: job')`: the read went out |
| J02 | the same case, `got 'not an exact S8 resource ID'`: the name-built path refuses, but not as `job` |
| J04, J05 | `a read of the job with a soft hyphen (got 's8_campaign_seam_refused: console unanswered', wanted '...: console job')`: the GETs went out |

**The whole table again, on the final suite:** 225 entries, 223 mutants and the controls S00 and T00, in 4 shards per
shell (13 minutes). **223 killed and both controls survived, on pwsh and on 5.1, each mutant by the same deciding check
on both shells.** The 218 mutants before J01-J05 die by the same checks as in the fourth delivery's run.

## Executed offline evidence, second delivery (3d2231a7, 2026-12-06)

Pwsh 7.6.10 and Windows PowerShell 5.1.26100.9711, in `Q:\…\s3-seams` on `38666618` plus `3d2231a7`. The final blobs:
- module `e98531e4`;
- suite `342bf9b0`;
- transport `992e27a9`;
- transport suite `8319cc56`;
- W1a `4c6df3b4`.

**The suite: 776 checks on pwsh and on 5.1** (38 s each, under load). Changes to sections 1-14:
- **8 (construction):**
  - the URL list is nine, equal to S2's listing: its three w0 reads, then its six `-refusal` entries, which S2 lists
    in this order and no other;
  - each bad plan now differs from the valid plan in one field, plus a workspace array. The new step-refusal and
    window checks had masked S06.
- **9 (`ArmGet`):** each exchange's record is its intent. A `NameValueCollection` request (not a dictionary, but its
  own `Keys` are exactly the fields) refuses `request`. F3's `PSBase.Keys` had made the PSCustomObject case refuse at
  the field count, masking S04.
- **10 (`ReadReplicas`):** S2's `d511bed0` reader (`Get-VLiteS8CampaignReplicas`) takes the list. A lost list is an
  `IOException`, since a bare string now refuses (F1).
- **11 (`Fault`) and 12 (`ReadConsole`):** intents. The two-app drift fixture counts ten URLs with gw's read on the
  list, and nine without.
- **14 (end to end), S2's `d511bed0` S8-01:** replicas every 10 s, the console every 30 s. The refusal line arrives at
  its `TimeGenerated` (10:00:50), so each fault keeps four refs, makes two console GETs and sleeps 10,10,10.

Two new sections:
- **15. The review of `429b05ff` (9 cases).**
  - **F1, ARM refusals.** Each of 12 refusal kinds, thrown below each ARM call (both `ArmGet` kinds, `ReadReplicas`,
    `Fault`), throws `arm sender`, sends nothing and keeps the intent alone. The kinds:
    - the go, a read-and-delete sender's gate, `Invoke-VLiteS8Arm`'s POST gate, the token, the log channel's URL
      gate;
    - an oversized answer, another error, a .NET call refusing its URI, an HTTP failure inside an
      `AggregateException`;
    - a message naming a no-answer type, and the deadline's and the malformed answer's texts in another case.
  - **F1, ARM no-answers.** Each of 9 no-answer kinds gives no status after one request, with the intent's ref:
    - a body past its deadline;
    - an HTTP failure, as itself and from a .NET call;
    - an I/O failure from a .NET call, and an `EndOfStreamException`;
    - a timeout (a cancelled `Task.Delay`) and a cancellation;
    - a malformed answer and an undecodable one.
  - **F1, the real transport's answers.** Its malformed and undecodable answers, for each ARM call, are no answer.
  - **F1, a refused fault.** A fault the go refuses sends no POST and keeps one record,
    `{"intent":{"method":"POST","path":...}}`.
  - **F1, `ReadConsole`, both forms.** Each refusal kind refuses `console sender` after one GET, with no sleep. Each
    no-answer kind is tried again: two GETs, one 15 s sleep.
  - **F2.** A six-member object row refuses `console response` in both forms, after one GET. A refusing retention for
    `ArmGet kind='app'` and for `ReadReplicas` refuses `retention` and sends nothing.
  - **F3.** Each seam refuses a request whose `Count` and `Keys` entries stand in for its fields, retaining nothing:
    `Fault`, `ArmGet`, `ReadReplicas` and both `ReadConsole` forms. The transport's `RevisionAction`, `ReadReplicas`
    and `RunFaultTargets` refuse them as `campaign request fields`, with no request.
- **16. Option A's step-refusal reads (15 cases).**
  - **S2's reader through the seam.** `Read-VLiteS8CampaignStepRefusal` finds `transfer_request_stale` with one GET:
    the plan URL with the execution and timespan filled in, equal to `Get-VLiteS8LogUrl`. Its evidence is the query,
    then the response. Its rows are the six columns, as sent.
  - **The jobs.**
    - Each of the six jobs is read by its own URL.
    - 13 other jobs refuse `console job`: the driver, work, d9, suffix, a fourth xfer, another run's, w0, capitals,
      padded, the job's ID, none, an array and a number.
    - A plan without stage-2, or with xfer-1 as a work job, lists eight URLs and refuses that job.
    - A plan refuses `plan`, both for the URLs and the seams, when a job is named twice, is outside the job grammar or
      has no name, or when resources are missing, not a list, or text.
  - **The request.** 10 executions refuse `console execution`, 9 queries refuse `console query`, and 5 field sets
    refuse `request`.
  - **The not-before window.** The edges: the clock, a tick past it, 8 h back, and a tick before that; also a UTC
    `DateTime`, and 5 not-before types.
  - **The window's value.** It is rounded down: in a 100.9 s window, 100 s back is read and a tick further refuses. Six
    values are admitted, and 12 plans refuse: 0, 0.5, -1, 28801, 28800.5, text, null, NaN, infinity, no active
    window, text limits, and no limits.
  - **The clock.** 4 non-UTC clocks refuse `console clock`, with nothing retained.
  - **The answers.**
    - A drifted query refuses `console query`.
    - 4 other tables refuse `console response` after one GET.
    - A lost answer is tried again, with the execution filled in.
    - The query is retained before the first GET.

### Red first

| Run | State | Result, on pwsh and 5.1 alike |
|---|---|---|
| Red, seams | the new suite against `38666618`'s module and transport, which are `429b05ff`'s blobs (`0a6146c8`, `1fffc95e`), all 10 sections named (`-Sections`) | 7 of 10 sections failed, 282 checks passed |
| Red, transport | the new transport suite against `429b05ff`'s transport, `-ProbeOnly` | 1 of 8 binding cases failed: F3 |
| F2 at `429b05ff` | `429b05ff`'s own suite against three `429b05ff` module mutants: the row guard deleted (E5), and the app read's and replicas' write-ahead each made tolerant | all three survive, 414 checks passed each |
| Green | `3d2231a7` | 776 (seams) and 1016 (transport) |

The first red failure of each finding, as printed:
- **F1, ARM:** `ArmGet's revisions read when the go (got '', wanted 's8_campaign_seam_refused: arm sender')`; `a fault
  the go refuses (got '', wanted 's8_campaign_seam_refused: arm sender')`.
- **F1, console:** `a w0 read when Invoke-VLiteS8Arm's POST gate (got '', wanted 's8_campaign_seam_refused: console
  sender')`.
- **F1, the intent:** `ArmGet's revisions read when a body past its deadline (got 'evidence application/json
  e8d959d7… 209 1', wanted 'evidence application/json 7f9aa38f… 220 1')`: the old record was `{method, path}`.
  Sections 9-11 fail the same way.
- **F2:** `a step-refusal read: a row of six members (got 's8_campaign_seam_refused: request', wanted
  's8_campaign_seam_refused: console response')`. W0's form already refused that row at `429b05ff`, so F2's red is
  the run against `429b05ff`'s own suite above.
- **F3:** `Fault with Count and Keys entries (got '', wanted 's8_campaign_seam_refused: request')`; `RevisionAction
  with Count and Keys entries (got '', wanted 's8_arm_refused: campaign request fields')`; and the transport suite's
  `Expected \As8_probe_refused: request fields\z, got ''`.
- **Option A:** section 8's URL list (three, not nine); `a read of the driver job (got 's8_campaign_seam_refused:
  request', wanted 's8_campaign_seam_refused: console job')`; `a plan with no stage-2 job lists eight URLs (got '3',
  wanted '8')`. 14 of section 16's 15 cases failed.

**Already passing at red, so not failing-first:**
- F2's write-ahead case for the app read and replicas: `429b05ff` already retained first.
- Option A's exact-fields case: `429b05ff` refused every job-form request as `request`.

Only the second delivery's suite kills their mutants (W01, W02).

### Mutants

`s8-campaign-seams.test.ps1 -Mutants`: 184 mutants and 2 comment-only controls (S00, T00). Each runs the whole suite,
as before. They ran in five round-robin shards per shell (`-MutantIds`), each shard checking that the sources and the
suite were unchanged. The runner now also clears a refusing retention before each mutant.

**Final: 184 killed and both controls survived, on pwsh and on 5.1, each mutant by the same deciding check on both
shells.** The first full pwsh run left S04 and S06 alive (masked, as above). The two cases were added, and the whole
table ran again on both shells.

| Mutants | What | Killed by |
|---|---|---|
| N01-N05 | each allowlist entry dropped: HTTP, I/O, cancellation, the malformed text, the undecodable text | that no-answer kind reads as a refusal (sections 10 and 15) |
| N06 | the deadline check dropped | section 9's lost answer |
| N07, N10 | no unwrap; unwrap every inner error | an HTTP failure from a .NET call; the one inside an `AggregateException` |
| N08, N12 | the exact type only; the walk starting at the base type | section 15's `EndOfStreamException` and timeout; section 10's lost list (an `IOException`) |
| N09, N11 | the malformed texts case-insensitive; types by short name | `Malformed ARM response` reads as no answer; every typed kind refuses |
| R01-R10, R12 | one refusal class each made no answer: the go, `s8_arm_refused`, the POST gate, the token, `s8_log_refused`, oversized, another error, a refused URI, an `AggregateException`, a message naming a type, `Malformed` | that refusal kind, at the first ARM call or console read |
| R11 (transport) | `Test-VLiteS8ArmNoResponse` case-insensitive | the deadline's text in another case |
| C01-C06 | each catch site made all no answer (C01 reads, C02 `Fault`, C03 console) or all refusal (C04 console, C05 reads, C06 `Fault`) | the refusal kinds; the lost answers in sections 9-12 |
| C07 | `Fault`'s no-answer evidence dropped | a string status |
| I01 | the record `{method, path}`, not its intent | the intent's bytes (section 9) |
| W01-W05 | each seam's write-ahead made tolerant: the app read, replicas, the revisions list, the POST, the console query | a refusing retention lets one request through |
| P01, P02 (transport) | `PSBase.Keys` reverted to `.Keys` in the seams' and the transport's campaign checks | F3's `Count` and `Keys` cases |
| S51 | the row guard deleted (was E5) | F2's six-member row |
| S02, S04, S06, S08, S09, S46-S50, S55-S58, S62 | the same mutants on renamed or rewritten lines | as before; S04 by the `NameValueCollection` request, S06 by the run ID array |
| A01-A33 | option A, below | section 15's step-refusal form, section 16's cases, and section 8's URL list (A02, A15, A16, A21) |

The option-A mutants, by what each changes:
- **the plan-derived set:** A01 (a name pattern), A02 (the steps), A17 (a duplicate), A18 (resources), A20
  (construction), A21 (the URL list), A26 (the comparer), A27 (the job's type), A28 and A29 (a refused name), A31 (an
  unknown job);
- **the execution:** A03;
- **the exact query:** A04;
- **the window:** A05-A08 (the bounds and their edges), A09 (rounding), A10-A12 and A32-A33 (the plan's value), A22
  (units);
- **the URL:** A13 (the cross-check), A14 (the fill), A15 and A16 (the placeholders), A30 (the template);
- **the projection:** A23, A24;
- **the form:** A19;
- **the clock:** A25.

**The transport suite's `-Mutants` (probes): 62 killed and P00 survived, on both shells.**
- P01's and P02's anchors now match once each. At `429b05ff` they matched twice, because
  `Assert-VLiteS8ArmCampaignRequest` repeated the probe check's lines, so that suite's `-Mutants` refused to run.
- P25 reverts `PSBase.Keys` in `Assert-VLiteS8ArmProbeRequest`; F3's probe case kills it.

**Method note.** `Start-Process powershell.exe` from pwsh passes on pwsh's `PSModulePath`, where 5.1 can't load its own
`Get-FileHash`. A 5.1 shard needs the machine's `PSModulePath`; a direct `& powershell.exe` call already gets it.

**Equivalent, not run.** E1-E4, E6 and E7 stand (first delivery), and E5 is struck. New:
- **E8:** `Test-VLiteS8CampaignSeamField` reading `.Keys` instead of `.PSBase.Keys`. They differ only for a request with
  an entry named `Keys`, which neither form's fields admit, so either form refuses `request` before anything is sent or
  retained.

### The other suites, both shells

| Suite | pwsh | 5.1 |
|---|---|---|
| `s8-campaign.test.ps1` (S2's `d511bed0`) | 1103 | 1103 |
| `s8-arm-transport.test.ps1` | 1016 | 1016 |
| `s8-safety-probes.test.ps1` | 3753 (50 cases) | 3753 (50 cases) |
| `s8-producer-policy.test.ps1` | 271 | 271 |
| `s8-ordinal.test.ps1` | 210; `s8-campaign-seams.ps1: violations=0` | 210; 0 |
| `s8-cleanup.test.ps1` | 339 (20 cases) | 339 (20 cases) |
| `s8-rehearsal.test.ps1` | 232 | 232 |
| `qualify-disposable-writer.test.ps1` | stops at D3 (below), 1659 s | stops at D3, 3128 s |

**QDW stops at its D3 guard, on S2's line, not the second delivery's.** `D3: an HA module reads the seed's staging receipt:
s8-campaign.ps1:761`. D3 refuses any non-comment token in an HA module that matches `seed-publish-receipt`, to keep
the seed's staging receipt file (`<seed-id>.seed-publish-receipt.json`) unread. S2's `d511bed0` added
`$script:VLiteS8CampaignSeedReceiptSchema = 'vlite.tenant-seed-publish-receipt/2'`, read then as the schema of the
`seed-receipt.json` that campaign-binding's product half carries. Run B (`2ab6c08d5013`) showed that receipt is the
engine's `vlite.tenant-seed-receipt/1`, and batch 78 withdrew the D3 fix's exception. Any tree with both HA `7acc113c`'s D3 and
`d511bed0` stops there: the second delivery changes neither file. The coordinator ruled on it the same day:
[the D3 fix](#the-d3-fix-third-delivery-2026-12-06) admits exactly that one string. R2c, earlier in the same
straight-line body (line 4838, D3 at 5691), now passes: the batch-72 merge closed `429b05ff`'s base gap.

**W1a** was regenerated twice:
- at the batch-72 merge (`309b58cc`), whose one conflict it was;
- in `3d2231a7`. The one change is the transport's blob, `1fffc95e` → `992e27a9` (W1a `8c44b93d` → `4c6df3b4`).

The seams module isn't in W1a's closure until QDW loads it.

## Executed offline evidence, first delivery (429b05ff, 2026-12-05)

This records `429b05ff` as delivered; [the second delivery's evidence](#executed-offline-evidence-second-delivery-3d2231a7-2026-12-06)
is above it. Pwsh 7.6.10 and Windows PowerShell 5.1.26100.9711, in `Q:\…\s3-seams` on `9a463bca`. The final blobs:
- module `0a6146c8`;
- suite `57ceeff8`;
- transport `1fffc95e`;
- W1a `de81f707`.

**The suite** runs offline:
- Run's real transport, over a fake ARM `Send` that records each request;
- a real log channel (`New-VLiteS8LogChannel`) over a fake Send, clock and sleep;
- a real C4 retention over a fake publisher.

Its sections:
1. **`-RunFaultIds` refusals:** a repeated app; another run's w0, not owned; an owned account; the job; w0 in
   capitals; an empty ID; the original app; an owned app of another role; w0 under another token or none. Building a
   transport sends nothing.
2. **A transport without `-RunFaultIds`:** refuses `RevisionAction`, names no fault app, and its bare state refuses a
   revision POST.
3. **Run's transport:**
   - the sorted targets, sending nothing;
   - three verbs on w0 and gw's restart: one POST each, with no body or header, and the answer's exact bytes.
4. **One exchange:** a lost answer propagates and isn't replayed; a 500 is answered once.
5. **`RevisionAction` refusals** before any request: fields, target, verb and revision (26 cases, 144 characters
   included).
6. **`ReadReplicas`:** on both transports; 10 refusals: another run's w0, an owned account under its own name's
   grammar, the original, no or array ID, gw's revision, a further segment, 144 characters, an array revision, an
   extra field.
7. **`Invoke-VLiteS8Arm`'s gate:**
   - admitted: the three actions and a job start;
   - 13 POSTs refused, among them gw on a w0-only state, `stop`, `Restart`, another API version, an extra query, a
     revision without the app's name, the replicas path, trailing space, and a 900-character revision.
8. **Construction:** the six seams, nothing sent or retained; 17 refusals, and the URL function's own; the console
   URLs equal to independently built plan-form URLs.
9. **`ArmGet`:**
   - both kinds, with exact bytes and evidence order;
   - S2's reader takes the list;
   - 16 refusals, including an array, a string and a dictionary-shaped `PSCustomObject`;
   - a lost answer, a 404, paged and null `nextLink`;
   - write-ahead (a refusing retention sends nothing);
   - another transport's malformed answers (string or `long` status, string bytes, text, nothing, a list): no status
     to a read and no `StatusCode` to a fault.
10. **`ReadReplicas`:**
    - observed binding per role, and the latest list wins;
    - seven names the latest list doesn't make observed, w0's earlier revision among them;
    - six answers that empty the set: lost, 500, not JSON, no `value`, an array-wrapped list, paged;
    - 15 refusals;
    - a paged replicas list, and a lost answer.
11. **`Fault`:**
    - all ten planned actions on both apps;
    - 409 and 500 passed through once, and a lost answer;
    - 33 refusals, among them a secret-looking path, refused with the fixed text;
    - write-ahead;
    - two drift fixtures: a table entry whose action leaves decision 21 (`stop`) refused by the scope check, and an
      action no fault lists (`deactivate`, table without `scale-zero-one`) refused by the planned set. Both restore
      the table.
12. **`ReadConsole`:**
    - the positive read, with key order, cells, the URL equal to `Get-VLiteS8LogUrl` and the plan form, evidence, and
      S2's reader;
    - each fixed read as its plan URL;
    - 20 refusals, and a UTC `DateTime`;
    - retries `[no answer, 429, 200]`, with sleeps 15,15 and per-GET windows;
    - `[408, 500, none]` unanswered, with no fourth GET;
    - 599 then 200;
    - 400/403/404/499/600 after one GET, and two sender refusals after one GET;
    - 11 malformed responses after one GET;
    - two clock refusals sending nothing, and write-ahead;
    - a two-app drift fixture: gw's query under w0 is refused.
13. **`Clock` and `Sleep`:** the channel's clock; four sleeps; eight refused sleeps; five refused clock values.
14. **End to end:** S2's `Invoke-VLiteS8CampaignFault` for `revision-restart` and `scale-zero-one` through the real
    seams and transport. Each:
    - ends PENDING, POSTing exactly its actions;
    - records 202s, the refusal from the post-fault replica, and gw;
    - keeps the console read's two refs;
    - reads only revisions and replicas lists, and its console GETs are the plan's first URL.

### Red first

| Run | State | First failure (both shells) |
|---|---|---|
| Red 1 | suite against the base transport and a stub seams module (both functions throw) | `-RunFaultIds with a repeated app (got 'A parameter cannot be found that matches parameter name 'RunFaultIds'.', wanted 'run fault IDs must be the run's own w0 and gw apps')` |
| Red 2 | the transport changed, the seams still the stub | sections 1-7 pass; the first seam build throws `not implemented` |
| Green | the module in | 411 checks on both shells |

The first full mutant run left S04 alive on both shells: S03's key check already refuses a plain array. A
dictionary-shaped `PSCustomObject` case kills it. The explicit null-transport check, first recorded as equivalent,
became S78, with a case that gives no transport and no channel. A gate case (a revision without the app's name) was
added last. **The final suite: 414 checks on pwsh and on 5.1.**

### Mutants

`s8-campaign-seams.test.ps1 -Mutants` runs every mutant in memory over both sources: 83 seams mutants (S01-S87) and
31 transport mutants (T01-T32), with two comment-only controls (S00, T00). Each reloads both originals, applies one
exact single-line replacement (an anchor that must match exactly once), and runs all 14 sections. The finally block
reloads the originals, and the source and suite hashes are checked unchanged.

**Final: 114 killed and 2 controls survived, on pwsh (221 s) and on 5.1 (398 s, under load), with the same deciding
check for each mutant on both shells.** The deciding checks, by area:

| Mutants | Killed by |
|---|---|
| S01-S05 (request text, fields, dictionary, role) | ArmGet's request, kind and role refusals |
| S06-S09 (plan, URL form, string array) | construction's plan refusals; the three URLs; the string-array check |
| S10-S12, S44, S45, S57, S71 (retention and refs) | write-ahead; request/response and query/response refs; a lost answer's ref |
| S14, S16-S22, S24-S28 (documents, pages, observed set) | the array-wrapped list; paged and null `nextLink`; malformed transport answers; list names never observed; 500; the revisions read |
| S29, S30 (app GET, kind) | the exact app read; the kind refusal |
| S31-S33 (replicas) | before any list; array revision; the paged replicas list |
| S34-S43 (fault) | method, null path, capitals, empty revision, before any list, both drift fixtures, the ten POST paths, a lost answer, 409 |
| S46-S50 (table shape) | seventh column, typed TimeGenerated, columns out of order, five-cell row |
| S52-S56 (console request) | gw, gw's query under w0, a query array, an offset time, a local time |
| S58-S70, S72, S73 (window, retries, status, rows) | the URL and window; no fourth GET; per-GET windows; local clock; sender refusals; unanswered; 600; 400; two rows |
| S74-S78 (clock, sleep, construction) | local clock; sleep 3601, '10', 0; no transport and no channel |
| S79-S87 (construction) | bound, retention, workspace, gw's planned paths, each fixed read, third app, another run, sort, no RunFaultTargets |
| T01-T07 (`Invoke-VLiteS8Arm`'s gate) | the gate's admitted and refused lists |
| T08-T13, T15-T19 (RevisionAction) | no verb, field case, not Run, gw on w0-only, ID array, `stop`, revision array, 144 characters, capitals, gw's revision, w0's restart |
| T20-T24 (ReadReplicas) | ID array, another run, owned account, the replicas reads |
| T25, T26, T31 (RunFaultTargets) | an extra field; sorted targets |
| T27-T30 (`-RunFaultIds`) | another role, not owned, another token, a repeat |
| T32 (dispatch) | a revision action on a plain transport |

**Equivalent, not run (each argued):**
- **E1:** the document decoder made lenient. The transport hands only bytes it strictly encoded.
- **E2:** the one-dictionary check after the `{` check dropped. A text that opens an object parses to one dictionary
  or throws.
- **E3:** the response bytes' `.Clone()` dropped. Nothing reuses the transport's array.
- **E4:** the update's `value` check dropped. A missing `value` reads as `$null`, which names nothing.
- ~~**E5:** the row's `-isnot [array]` dropped. A scalar's Count is 1, never 6.~~ **Struck (the review's F2): false.**
  A JSON object row parses to a dictionary whose Count is its member count; at six members it passed and became a row
  of six `$null`s. This delivery kills it as S51.
- **E6:** RevisionAction's verb string check dropped. `[Array]::IndexOf` finds no non-string among the three verbs.
- **E7:** `-RunFaultIds`' `-not $match.Success` dropped. A failed match's group is `''`, and a run token is at least 8
  characters.
- **Write-ahead ordering:** no single-line mutant swaps two statements. The three retention-refusal cases pin it: a
  refusing retention sends nothing, for ArmGet, Fault and ReadConsole. (This delivery adds the app read and replicas
  cases, and W01-W05.)

### The other suites, both shells

| Suite | pwsh | 5.1 |
|---|---|---|
| `s8-campaign.test.ps1` (S2's) | 443 | 443 |
| `s8-arm-transport.test.ps1` | 1013 | 1013 |
| `s8-arm-transport.test.ps1 -ProbeOnly` | 326 | 326 |
| `s8-safety-probes.test.ps1` | 3753 (50 cases) | 3753 (50 cases) |
| `s8-producer-policy.test.ps1` | 271 | 271 |
| `s8-ordinal.test.ps1` | 73; `s8-campaign-seams.ps1: violations=0` | 73; 0 |

**W1a.** Before `-WritePolicy`, the producer-policy suite refused:
`the committed producer policy is stale (s8_producer_policy_refused: producer: not the approved blob:
deploy/azure-container-apps/ha/s8-arm-transport.ps1)`. The one change is that script's blob, `23464cb6` → `1fffc95e`.
Whoever merges regenerates it again; it is never edited by hand.

## Residuals

- **R1, no fault latch.** An unknown fault outcome isn't latched by the seams, which don't know repetition boundaries.
  Since `d511bed0` (X1), S2 stops the whole campaign on an unknown outcome, so no later repetition acts on the app.
- **R2, partial console retention.** ReadConsole retains the query and the deciding response only, not the transient
  answers before it.
- **R3, broad ReadRaw admission.** `ReadRaw` admits the revisions list of any container app in the group, and the
  executions list of any job in it (its existing admission). The seams build only w0's and gw's revisions paths and
  the plan's request jobs' executions paths, and the command scope narrows the live set.
- **R4, ordering pins.** Closed in the second delivery (`3d2231a7`): every seam's write-ahead has a refusing-retention case and a mutant
  that makes it tolerant (W01-W05).
- **R5, an allowlisted type thrown before sending (F1; reworded for S2, the review of `3d2231a7`).** Only the go, the
  gates and the tokens are guaranteed to throw strings, which refuse. HttpClient's own failures before anything left
  the client are inside the allowlist and read as no answer:
  - a refused connection (`MethodInvocationException` over `HttpRequestException`);
  - a cut TLS handshake (`HttpRequestException` on pwsh, `TaskCanceledException` on 5.1);
  - a connect timeout or an unanswered handshake (`TaskCanceledException`);
  - DNS and a proxy tunnel's failures.

  The reviewer reproduced each on loopback, on both shells.
  - **The consequence** (corrected after the review of `98100077`, D1). A `Fault` whose POST never left reports no
    `StatusCode`, which S2 reads as an unknown outcome and stops the campaign. An ARM read (`ArmGet`, `ReadReplicas`)
    gives no status: S2 marks that row unreadable (INCOMPLETE), and the campaign continues. A console read
    (`ReadConsole`) makes three GETs, 15 seconds apart, then refuses `console unanswered`
    ([above](#the-seams)). That is a seam's throw, which S2 never catches, so it stops the campaign, as a `Fault`'s
    unknown outcome does. The reviewer reproduced it on both shells, with a failure before sending on all three GETs.
  - **Why it stays.** This errs on the safe side: an unknown outcome is never a claim that nothing happened. The
    classification is unchanged.

  The CI child's 5.1 caveat is closed. Windows PowerShell 5.1's `Add-Type -AssemblyName System.Net.Http` throws
  `System.Exception` for an absent assembly (pwsh throws `ItemNotFoundException`), which refuses. A .NET call's own
  load failure (`FileNotFoundException`, `FileLoadException`) refuses since F1's tightening.
- **R6, the step-refusal window.** A step-refusal read's not-before may be up to the plan's whole active window (8 h)
  before the clock, not just since the step started. The seam has no step start to check; S2 derives the not-before
  from its own step.
- **R7, the transport's own deadline check (S3).** `Test-VLiteS8ArmNoResponse` (`s8-arm-transport.ps1`) still compares
  with `-ceq`, so the deadline's text with an ignorable character appended reads as its no-answer signal in its own
  polls (U+200B on pwsh only). The seams no longer call it: they compare the text ordinally themselves. Nothing throws
  such a text today, and the transport's polls are outside this slice.

## Not in it

- **The CI child's batch-73 work:** the sender, QDW's wiring, `-Mode Run`, the Plan listing and the command scope
  (`Assert-VLiteS8CommandScope -Campaign`, deriving its admitted set from `Get-VLiteS8CampaignConsoleQueryUrls`).
- **S2's commit C:** a fast-forward on `bdd5bdae` (more evidence on S8-01's stop paths, B1 and B2). It merges on top of
  this branch; the S8-01 case selects its console references by content, so the row's other evidence doesn't break it.
- **S2's commit D:** row 14 reads each request job's executions list through `ArmGet`'s executions kind, and its
  `ListExecutions` seam goes. Until it lands, S2's campaign still names `ListExecutions`, which these seams never
  provided.
- **Ruling 6 phase 2:** its R6 conversions of the pending modules, after the campaign. T2-3's pinned module list and
  D3's frozen pending list are in this delivery.
