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

**Base.** `mahpate-ha-s3-campaign-seams` starts at `9a463bca`:
- the CI child's batch-72 line `ea1f5d02`;
- S3's probe fix `f2f1cbd8`, merged as `eab2eca7`;
- S2's campaign slice 1 `73b32006`, whose seam contract this implements.

HA is `c75756db` (batch 71), already in that base. When batch 72 lands, the branch takes it by merge, never by force.

**Who wires what.** The CI child does all of this in batch 73's composition commit, as agreed:
- **QDW** loads `s8-campaign-seams.ps1` and `s8-campaign.ps1`.
- **`'Run'` joins `LiveGoModes`**, with LG14 re-pinned.
- **`New-VLiteS8LiveTransport`** passes `-RunFaultIds @($ids.apps.w0, $ids.apps.gw)` exactly when `-GoMode 'Run'`.
- **`New-VLiteS8ArmSender`** refuses a revision-action POST unless it was built for Run. The refusal comes before the go
  check and the token, so it is a second layer under this transport's.
- **`Assert-VLiteS8CommandScope -Campaign`** and `-Mode Plan`'s `campaign = Get-VLiteS8CampaignCommands $plan`.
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
| `ReadReplicas` | `@{ role; revision }` | `@{ status; bytes; evidence }` | GET `<app ID>/revisions/<revision>/replicas?api-version=2024-03-01` (transport `ReadReplicas`) |
| `Fault` | `@{ method = 'POST'; path }` | `@{ StatusCode; evidence }` | POST `<app ID>/revisions/<revision>/{restart\|deactivate\|activate}?api-version=2024-03-01` (transport `RevisionAction`) |
| `ReadConsole` | `@{ app; query; notBeforeUtc }` | `@{ rows; evidence }` | GET of the read's plan-form URL, only its timespan filled in, through the channel's Send |
| `Clock` | none | the channel's UTC clock, as a `DateTimeOffset` | nothing |
| `Sleep` | whole seconds, 1 to 3600 | nothing | the channel's Sleep |

`Get-VLiteS8CampaignConsoleQueryUrls $Plan` gives the console reads' plan-form URLs, in order. It is one pure function
of the plan, for `-Mode Plan` and the command scope.

**Construction.** It checks every input before any seam exists, and sends and retains nothing. In order:
1. the transport is not null;
2. the channel passes `Assert-VLiteS8LogChannel`;
3. the retention has a `Publish` scriptblock;
4. the plan gives the console reads: a string `runId` that `Get-VLiteS8RunIds` takes, and a workspace GUID that
   `Get-VLiteS8LogUrl` takes;
5. the channel's workspace is the plan's;
6. the transport's `RunFaultTargets` names exactly this run's w0 and gw, ordinally sorted.

So a Rehearsal, Image or ReadDelete transport is never used. Neither is one built for another run, or one that answers
anything else. Each refusal is `s8_campaign_seam_refused: transport|channel|retention|plan`.

**`ArmGet`** reads one of this run's two apps. `kind = 'revisions'` is the app's revisions list, which S2's
`Get-VLiteS8CampaignRevision` reads. `kind = 'app'` is the app itself, for S8-02's app projections (its table's row
3). S2's slice 1 doesn't call it yet; it is within the coordinator's invariant 3 ("the run's own app IDs").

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
- **Refusals.** The sender's own refusals (a message starting `s8_`: its URL gate, the go) refuse at once, as does any
  other status. Three GETs without an answer refuse `console unanswered`; no rows are ever invented.
- **The rows.** A 200 body must be `Get-VLiteS8LogTable`'s one table with exactly S2's projected columns, in order:
  `TimeGenerated` a `datetime`, the other five `string`s. Each row must be an array of six cells. Each row comes back
  as an ordinal dictionary of column to cell, as the workspace sent it; S2's reader checks the cells. An empty table
  is an empty array, and one row is still an array.

S2 must use these three pairs. A new console read in S2's slice 2 extends `$script:VLiteS8CampaignConsoleReads`, and
so the Plan listing, in the same change.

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
- **Faults**, POST: exactly `Get-VLiteS8FaultActions`' paths for every platform fault on w0 and gw, with
  `$script:VLiteS8RevisionPlaceholder`. The seam admits gw's too, because decision 21 does; S2's S8-01 drives w0.
- **Console**, GET: `Get-VLiteS8CampaignConsoleQueryUrls $Plan`, three URLs, only `<timespan>` filled in at run time.

## Evidence

Every exchange's bytes are retained create-only through the C4 retention (`New-VLiteS8C4Artifact`). Each result's
`evidence` lists the ArtifactRefs in order:
- **An ARM read or fault:**
  - the request, canonical `{method, path}` (`application/json`), retained before it is sent;
  - then the response's exact bytes (`application/json`).

  A retention that refuses stops the seam before the request goes out (`s8_campaign_seam_refused: retention`). A lost
  answer keeps the request's ref alone.
- **A console read:** the query text (`text/plain`) before the first GET, then the deciding 200's exact bytes.

Identical bytes reuse their first reference, as C4 does.

**No answer is never an answer:**
- **Transport exceptions.** A transport exception, or an answer without an int status and `byte[]` bytes, returns the
  request's evidence and no `status`. `Fault` returns no `StatusCode` either. Nothing fabricates a code.
- **Further pages.** A list whose JSON names a non-null `nextLink` also returns no `status` (both refs kept). The seams
  read one page, and S2 reads a missing status as unreadable.
- **How S2 reads it.** S2 maps a missing `status` to an unreadable read (INCOMPLETE). It maps a missing `StatusCode` to
  "the fault's outcome is unknown" (INCOMPLETE) and sends no further action in that repetition.

## Refusals

Every refusal is a fixed `s8_campaign_seam_refused: <name>` and echoes no input:
- `transport`, `channel`, `retention`, `plan` (construction);
- `request` (fields: exactly the seam's, by ordinal name, in an `IDictionary`);
- `role`, `kind`, `revision`, `fault`;
- `console app`, `console query`, `console not-before`, `console clock`, `console sender`, `console response`,
  `console status`, `console unanswered`;
- `clock`, `sleep`.

The transport's are listed above.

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
   `s8-arm-transport.test.ps1` don't conflict.

## Executed offline evidence (2026-12-05)

Pwsh 7.6.10 and Windows PowerShell 5.1.26100.9711, in `Q:\…\s3-seams` on `9a463bca`. The final blobs:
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
- **E5:** the row's `-isnot [array]` dropped. A scalar's Count is 1, never 6.
- **E6:** RevisionAction's verb string check dropped. `[Array]::IndexOf` finds no non-string among the three verbs.
- **E7:** `-RunFaultIds`' `-not $match.Success` dropped. A failed match's group is `''`, and a run token is at least 8
  characters.
- **Write-ahead ordering:** no single-line mutant swaps two statements. The three retention-refusal cases pin it: a
  refusing retention sends nothing, for ArmGet, Fault and ReadConsole.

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

- **R1, no fault latch.** An unknown fault outcome isn't latched by the seams. S2 ends that repetition INCOMPLETE and
  sends nothing more in it, but the seams don't know repetition boundaries. A later repetition may act on the same app.
- **R2, partial console retention.** ReadConsole retains the query and the deciding response only, not the transient
  answers before it.
- **R3, broad ReadRaw admission.** `ReadRaw` admits the revisions list of any container app in the group (its existing
  admission). The seams build only w0's and gw's paths, and the command scope narrows the live set.
- **R4, ordering pins.** The write-ahead ordering is pinned by cases, not a mutant (above).

## Not in it

- **The CI child's batch-73 work:** the sender, QDW's wiring, `-Mode Run`, the Plan listing and the command scope.
- **S2's slice 2:** S8-02's app read through `kind = 'app'`, rows 9 and 10.
- **Ruling 6 phase 2:** R6 and the pending modules' conversions.
