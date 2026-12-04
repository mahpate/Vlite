# DD-009 S8 Log Analytics table: owner handoff

Only `s8-log-channel.ps1`, `s8-log-channel.test.ps1` and this handoff were changed.
No commit or push was made, as the peer instructions prohibit both.
The owner must bind the injected ARM GET callback, record its two returned reads, wire
`Test-VLiteS8LogPreflight` before phase 2, replace calls to the old witness reader with
`ConvertFrom-VLiteS8WitnessConsoleRows $Result $Identity $AppName`, and retire the old reader.
This change does not modify the ARM transport, its allowlist, or phase-two command lists.

## Exact readiness Markdown

### Section 2: replace the Log Analytics prerequisite row

Replace the row beginning
`| The run actor's read access to the environment's Log Analytics workspace`
with these two rows (the diagnostic-setting row is new):

```markdown
| The qual environment's diagnostic setting `vlite-ha-qual-env-20261128`, an original resource read-only to the run (coordinator ruling 1, 2026-12-04) | Phase 2, every driver output and every app witness | `Test-VLiteS8LogPreflight` reads the qual environment with Microsoft.App 2024-03-01 and its diagnosticSettings with Microsoft.Insights 2021-05-01-preview. The environment must use `azure-monitor` with null `logAnalyticsConfiguration`; exactly one setting must target the original workspace's ARM ID (case-insensitive) with `ContainerAppConsoleLogs` enabled. Neither resource is written. Every refusal is the pinned preflight message |
| The run actor's read access to the original workspace `workspace-vlitehatest202611267IQS`, customerId `5d93bc9b-80a1-4e84-91af-1eea107e2103` (no grant is ever created for it) | Phase 2, every driver output and every app witness | `Test-VLiteS8LogQueryAccess` (`s8-log-channel.ps1`) reads `ContainerAppConsoleLogs \| take 0` using GET and checks `TimeGenerated:datetime`, `JobName:string`, `ContainerGroupName:string`, `Log:string` and `_ResourceId:string`, each exactly once. `Test-VLiteS8LogPreflight` combines that schema check with the two recorded ARM reads. A failure stops phase 2 with the pinned message, never a grant. Binding the injected ARM callback and wiring the preflight before phase 2's first write remain the S8 owner's work |
```

### Section 4: replace the entire Log Analytics output-channel evidence bullet

Replace the bullet beginning
`- **Evidence for the Log Analytics output channel**`
(through its last child bullet, before `Evidence for H1`) with:

```markdown
- **Evidence for the Log Analytics output channel** (decision 36 amendment 1 item 7; coordinator ruling 1, 2026-12-04), under the same conditions:
  - change: `s8-log-channel.ps1`, not yet wired. `Read-VLiteS8StepOutput` reads the resource-specific `ContainerAppConsoleLogs` table using GET only: `_ResourceId =~ '<qual environment ARM ID>'` is the first filter, followed by exact `JobName`, case-sensitive `ContainerGroupName startswith_cs '<execution>-'`, and a case-sensitive `Log startswith_cs '<marker> '` for each marker. It retains the exact query and deciding response, every observed marker's measured `ingestion_time() - TimeGenerated` delay in seconds and the maximum. It still polls at most 60 times 15 seconds apart, refuses duplicate, malformed and foreign rows, and returns `Pending` without partial lines at the bound. `ConvertFrom-VLiteS8WitnessConsoleRows` reads the same environment and table with app columns, validates the exact app/revision/replica relationship and delegates exact event and run-identity checks to the existing witness parser;
  - preflight: `Test-VLiteS8LogPreflight` takes an injected GET-only ARM reader, verifies destination `azure-monitor`, null `logAnalyticsConfiguration`, exactly one diagnostic setting for the original workspace (case-insensitive ARM ID) and enabled `ContainerAppConsoleLogs`, and runs `ContainerAppConsoleLogs | take 0` for the five exact required column names and types. Each ARM read returns its exact request, HTTP status, response-byte SHA-256 and deciding fields. The schema query retains its text and deciding response. Every failure keeps the pinned message `s8_log_refused: the run actor cannot query the environment's Log Analytics workspace; phase 2 does not start (no grant is ever created for it)`. The schema query retries only transient failures, at most three GETs. No resource or grant is created by the preflight;
  - probe facts, observed by the coordinator on 2026-12-04: the qual environment's diagnostic setting targets original workspace `workspace-vlitehatest202611267IQS` (customerId `5d93bc9b-80a1-4e84-91af-1eea107e2103`). The deleted one-off job `vliteha-logprobe-98745657` produced exactly two matching resource-specific rows: `JobName` was the job, `ContainerGroupName` was `<execution>-<pod>`, `_ResourceId` was the lowercased environment ARM ID and `Log` held the exact echoed line, with no prefix. Its app/revision fields were empty and stream was stdout. TimeGenerated was 08:52:48Z, ingestion 08:56:38Z, visible 296 seconds after start. The legacy query returned zero rows;
  - assumptions still pinned: execution suffixes of 1-16 lowercase alphanumeric characters, app replicas named `<app>--<revision suffix>-<hash>-<pod>`, GET URLs of at most 2048 characters, `take 0` listing the table's columns, ingestion within the existing 60-poll bound, a line of at most 16384 printable ASCII characters arriving whole, and clock skew of at most 300 seconds. A negative measured ingestion delay within that skew is retained unchanged; a more-negative delay refuses;
  - residual: the live log sender's existing response-body timeout limitation is unchanged. No live Azure request or token path was exercised by this offline change.
```

### Section 4: insert after that replacement bullet

```markdown
- **Evidence for the Log Analytics table** (coordinator ruling 1, 2026-12-04), under the same conditions:
  - change: the single pinned definition names `ContainerAppConsoleLogs`, its five required column names and types and its app-witness columns. Both query builders put the qual environment's case-insensitive `_ResourceId` filter first. The whole injected preflight checks the environment and its one diagnostic setting read-only, before the schema query; the app reader validates the app, its revision and the full replica name. A source drift guard covers the output channel and the new witness reader, including comments;
  - green: `s8-log-channel.test.ps1` passes 494 checks on pwsh 7 and Windows PowerShell 5.1, against resource-specific query and injected ARM fakes. All 18 HA `*.test.ps1` suites plus `test.ps1` pass on pwsh, and all eight required S8 suites pass on Windows PowerShell 5.1. The seven documentation checks and `git diff --check` pass. The C4 suite passes its 534 checks and its worked vectors remain byte-identical;
  - red first, the same on both shells: the existing channel suite passed 349 checks before the change; after only the new resource-specific fake was added, the unchanged channel failed with `resource-specific fake: expected Found in 1, got Pending in 60`;
  - mutants: 58 behavior changes (L01-L34, P01-P13, T01-T11) are killed on both shells, with the comment-only control L00 surviving. These include dropping the environment filter or its case-insensitivity, restoring the legacy table or a suffixed column, ignoring schema types, skipping destination or category checks, admitting two settings, comparing workspace IDs case-sensitively, losing measured delays, dropping the witness revision check and skipping the source drift guard. Every copy ran outside the checkout;
  - not exercised: live Azure, network, token acquisition or CI dispatch, all prohibited for this offline task. ARM callback binding, phase-two wiring and retiring the old out-of-scope witness reader remain the S8 owner's work.
```

## Legacy-name documentation inventory

A recursive search of `docs/projects/feature-aca-ha/design-tenant-provisioning`
found exactly three lines naming the legacy table or suffixed Log Analytics columns,
all in `dd009-s8-readiness.md`. Other `_s` matches are journal-bound variable `B_s`,
not Log Analytics columns, and must not change.

1. Section 2, line 250, exact old sentence:
   `` `Test-VLiteS8LogQueryAccess` (`s8-log-channel.ps1`) reads `ContainerAppConsoleLogs_CL \| take 0` with GETs and checks the columns the output query reads. ``
   Replace it with:
   `` `Test-VLiteS8LogQueryAccess` (`s8-log-channel.ps1`) reads `ContainerAppConsoleLogs \| take 0` using GET and checks `TimeGenerated:datetime`, `JobName:string`, `ContainerGroupName:string`, `Log:string` and `_ResourceId:string`, each exactly once. ``
   The full row replacement above also updates the wiring sentence to name the whole preflight.
2. Section 4, line 418, exact old sentence:
   `` `Read-VLiteS8StepOutput` reads one driver step execution's marker lines from `ContainerAppConsoleLogs_CL` with the query API's GET form only, polls at most 60 times 15 seconds apart, refuses a duplicated, malformed or foreign line, and returns `Pending` with no lines when the bound is spent; the query text and the deciding response are retained create-only. ``
   Replace it with the first replacement bullet's `Read-VLiteS8StepOutput` sentences above, through
   `returns Pending without partial lines at the bound.`
   The same line's exact old preflight clause is:
   `` `Test-VLiteS8LogQueryAccess` is ruling 1's preflight: `ContainerAppConsoleLogs_CL | take 0`, at most three GETs after a transient failure, the required columns by exact name and type, and the pinned refusal `s8_log_refused: the run actor cannot query the environment's Log Analytics workspace; phase 2 does not start (no grant is ever created for it)`; ``
   Replace it with the entire `preflight:` child bullet above, preserving the pinned refusal.
3. Section 4, line 421, exact old assumptions clause:
   `` assumptions the first rehearsal must confirm, each pinned as a named constant or rule in the module: an execution suffix of 1-16 characters of `[a-z0-9]`, replicas named `<execution>-<suffix>`, `ContainerJobName_s` present once any job has logged to the workspace (so a workspace no job has logged to fails the preflight), a GET URL of up to 2048 characters, `take 0` listing every column, ingestion within 60 polls, a line of up to 16384 printable characters arriving whole, and clock skew of at most 300 seconds; ``
   is replaced by the entire `assumptions still pinned:` child bullet above.
   The supposed job-column availability is no longer an assumption: the coordinator confirmed the
   resource-specific schema and the preflight checks it explicitly.

## Exact requests, query templates and contracts

Environment ID:

```text
/subscriptions/82506e98-9fdb-41f5-ab67-031005041a26/resourceGroups/vlite-ha-test-20261126/providers/Microsoft.App/managedEnvironments/vlite-ha-qual-env-20261128
```

For `<env>` equal to that ID, the output query is exactly:

```kusto
ContainerAppConsoleLogs | where _ResourceId =~ '<env>' | where JobName == '<job>' | where ContainerGroupName startswith_cs '<execution>-' | where Log startswith_cs '<marker> ' | project TimeGenerated, JobName, ContainerGroupName, Log, _ResourceId, IngestedTime = ingestion_time() | order by TimeGenerated asc, ContainerGroupName asc, Log asc
```

For multiple markers, the marker predicates are joined with ` or ` in requested order.
The query has no newline. `delaySeconds` is an ordered marker-to-seconds map on the step result;
`maxDelaySeconds` is its maximum, or null with no observations. Pending retains observed delays
without exposing partial marker lines.

The default witness query is exactly:

```kusto
ContainerAppConsoleLogs | where _ResourceId =~ '<env>' | where ContainerAppName == '<app>' | where Log startswith_cs '{"base":' | project ContainerAppName, RevisionName, ContainerGroupName, Log, _ResourceId
```

Judgment call: server witness JSON has sorted keys and both receipt and quarantine lines begin
`{"base":`, not an event-name prefix. The default therefore selects that actual common prefix;
the existing parser still checks exact event names, fields and run identity. A caller can pass
explicit narrower marker prefixes as the second query-builder argument. Every supplied prefix
gets its own `Log startswith_cs` predicate; KQL quotes and backslashes are escaped.
The reader takes the expected app explicitly as its third argument and verifies the row's
environment as well as app, revision and complete replica name.

Preflight requests (GET only), in order:

```text
<env>?api-version=2024-03-01
<env>/providers/Microsoft.Insights/diagnosticSettings?api-version=2021-05-01-preview
```

`ArmGet(path)` must return `@{ status = <int>; bytes = <byte[]> }`. The complete preflight returns
`@{ reads = @(<environment read>, <diagnostic read>); queryAccess = <existing retained query read> }`.
Each ARM read is `@{ method = 'GET'; request; status; responseSha256; decidingFields }`.
Environment deciding fields are `destination` and `logAnalyticsConfiguration`; diagnostic fields
are `name`, `workspaceId`, `category`, `enabled` and `settingCount`.
Schema query text: `ContainerAppConsoleLogs | take 0`; timespan: `PT1H`.
The pinned refusal is exactly:

```text
s8_log_refused: the run actor cannot query the environment's Log Analytics workspace; phase 2 does not start (no grant is ever created for it)
```

The environment API version matches the harness's Microsoft.App pin. The diagnostic version's
reference is cited inline in the module; no network access was used for this task.

## Validation evidence

Before: `s8-log-channel.test.ps1` passed 349 checks on both pwsh 7 and Windows PowerShell 5.1.
Red first: after adding only the resource-specific fake, the unchanged channel failed on both:
`resource-specific fake: expected Found in 1, got Pending in 60`.
After implementation: the channel suite passed 494 checks on both shells (145 more).
An intermediate run passed 473 before adding 21 checks for the witness prefix and table shape.
The before-run count applies only to the channel suite; a full pre-change suite run was not performed.

All 19 requested pwsh runs passed: 18 `*.test.ps1` suites plus `test.ps1`.
All eight requested Windows PowerShell 5.1 S8 suites passed.
Their check counts (pwsh / Windows PowerShell 5.1):

| Suite | After |
|---|---:|
| qualify-disposable-writer | 2340 / 2340 |
| s8-disposable-writer-evidence | 178 / 178 |
| s8-arm-transport | 469 / 469 |
| s8-scenarios | 597 / 597 |
| s8-c4-evidence | 534 / 534 |
| s8-capacity | 631 / 631 |
| s8-evidence-store | 325 / 325 |
| s8-log-channel | 494 / 494 |

`release_docs`, `agent_docs`, `content_budget`, `api_reference`, `compact_method_matrix`,
`api_route_inventory` and `dashboard_feature_coverage` all passed with `python tests\<name>.py`.
`git diff --check` passed. No dependencies were installed.
The C4 module and test file have no diff; their worked-vector checks pass unchanged.

### Mutation results and killing checks

Every row below ran on both pwsh 7 and Windows PowerShell 5.1 in unique temporary copies outside
the checkout. All 58 non-control mutants were behaviorally killed, without counting parser failures.
The initial batch completed L01-L34 and P01-P07, then stopped because P08's old text selector also
matched the newly added witness schema check. Its selector was narrowed, and P08-P13, T01-T11 and
the control were run successfully in a second batch. The control appends only an ASCII comment.

| ID | Change | Killing check on both shells |
|---|---|---|
| L00 | Comment-only control | Survives all 494 checks |
| L01 | Skip execution-prefix response validation | Foreign replica refusal |
| L02 | Drop execution-prefix query predicate | Exact campaign-binding KQL |
| L03 | Admit duplicate marker rows | Duplicate marker refusal |
| L04 | Accept a partial marker set as Found | Four-poll complete-set result |
| L05 | Fill missing markers with empty strings | Four-poll complete-set result, with no default lines |
| L06 | Poll 61 times | Exactly 60 GETs |
| L07 | Poll 59 times | Exactly 60 GETs |
| L08 | Ignore maximum line length | Oversized marker-line refusal |
| L09 | Ignore required marker-space separator | Malformed claimed-line refusal |
| L10 | Retain the first rather than deciding response | Fourth-response exact bytes |
| L11 | Decode malformed UTF-8 permissively | Strict UTF-8 response refusal |
| L12 | Lowercase URL percent escapes | Canonical URL gate |
| L13 | Accept empty marker payload | Empty-payload line refusal |
| L14 | Accept nonprintable marker lines | ASCII line refusal |
| L15 | Ignore response job identity | Foreign job refusal |
| L16 | Case-insensitive marker query predicate | Exact campaign-binding KQL |
| L17 | Drop query-window clock skew | Exact first GET URL |
| L18 | Skip sender URL validation | Invalid URL never reaches token runner |
| L19 | Admit HTTP 204 as an output response | Exact HTTP 204 refusal |
| L20 | Allow extra JSON envelope members | Malformed response refusal |
| L21 | Ignore projected column names | Renamed-column response refusal |
| L22 | Ignore response-size limit | Oversized response refusal |
| L23 | Refuse a body exactly at the byte limit as oversized | Exact-limit body is malformed, not oversized |
| L24 | Weaken marker grammar | Invalid marker refusal |
| L25 | Permit nine markers | Nine-marker refusal |
| L26 | Wait before the first poll | No wait when lines already exist |
| L27 | Return partial lines when Pending | Pending has no lines |
| L28 | Confuse marker version 12 with version 1 | Adjacent-version marker is ignored |
| L29 | Admit hyphens in execution suffix | Invalid execution refusal |
| L30 | Admit an overlong job name | Job grammar refusal |
| L31 | Ignore a tampered channel polling bound | Channel refusal before a request |
| L32 | Ignore maximum GET URL length | Oversized URL never reaches token runner |
| L33 | Admit a replica with no pod suffix | Foreign replica refusal |
| L34 | Ignore canonical percent encoding | Invalid URL never reaches token runner |
| P01 | Skip required schema columns and types | Missing/retyped column refusal |
| P02 | Retry forbidden HTTP 403 | HTTP 403 refuses on first GET |
| P03 | Permit four schema-query attempts | Transient bound is exactly three |
| P04 | Permit only two schema-query attempts | Exactly three GETs and two waits |
| P05 | Propagate transport failure instead of retrying | Transport failure then schema success |
| P06 | Accept rows from take 0 | Nonempty schema query refuses |
| P07 | Ignore required schema types | Retyped column refusal for each of five columns |
| P08 | Admit duplicate required schema columns | Duplicate column refusal for each of five columns |
| P09 | Change the pinned refusal | Exact preflight refusal text |
| P10 | Retry only some 5xx statuses | HTTP 599 then schema success |
| P11 | Admit HTTP 204 with valid schema bytes | HTTP 204 schema refusal |
| P12 | Wait before the first schema GET | One GET, no wait |
| P13 | Retry the sender's own pinned refusals | Sender token/URL/size refusal is immediate |
| T01 | Drop both queries' first environment predicate | Resource-specific fake must be Found in one GET |
| T02 | Replace both environment predicates' =~ with == | Resource-specific fake and exact case-insensitive KQL |
| T03 | Restore the legacy table | Resource-specific fake's six-column response contract |
| T04 | Restore a suffixed job column | Resource-specific fake's exact projected column contract |
| T05 | Drop the destination check | Wrong destination refuses before diagnostic/schema reads |
| T06 | Admit two diagnostic settings | Two settings refuse before schema query |
| T07 | Compare workspace ARM IDs case-sensitively | Uppercase original workspace ID passes |
| T08 | Drop diagnostic category validation | Disabled, absent and wrong category refuse |
| T09 | Discard per-line measured delays | 230-second per-line and maximum delay retained |
| T10 | Drop the app-revision ownership check | Matching wrong-app revision and replica refuse |
| T11 | Skip source drift matching | Each injected legacy table/column token is detected |

### Checks deliberately not run

No Azure reads or writes, network operations, CI dispatch, token acquisition or dependency installation
were performed. These were prohibited or unnecessary, not inferred green.
No commit SHA exists for this worker: the peer will collect the three working-tree files.
