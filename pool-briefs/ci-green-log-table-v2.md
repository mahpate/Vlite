# DD-009 S8 harness: the Log Analytics table (coordinator ruling 1, 2026-12-04), v2

You are a coding worker for the HA "CI green" session of mahpate/Vlite. Do ONE bounded, offline job in
the S8 qualification harness (PowerShell, `deploy/azure-container-apps/ha/`), then commit it on your
result branch. No Azure calls, no network, no CI dispatch, no new dependencies, never weaken a check.

**v2 scope constraint.** Another worker owns most of this folder right now, so you may change ONLY these
files: `deploy/azure-container-apps/ha/s8-log-channel.ps1`, `deploy/azure-container-apps/ha/s8-log-channel.test.ps1`
and a new file `pool-results/log-table-docs.md`. Do not edit any other file, not even the docs; the S8
owner applies your doc text and retires the old witness reader when it merges your commit.

## The facts (the coordinator checked them live on 2026-12-04; all reads except one probe job)

- S8's environment is the qual env (decision 20(i)): `$script:VLiteS8EnvironmentId`
  (`.../resourceGroups/vlite-ha-test-20261126/providers/Microsoft.App/managedEnvironments/vlite-ha-qual-env-20261128`).
  Its `properties.appLogsConfiguration` is `{destination: "azure-monitor", logAnalyticsConfiguration: null}`.
- Its diagnostic setting `vlite-ha-qual-env-20261128` sends ContainerAppConsoleLogs, SystemLogs and
  HTTPLogs to the original workspace `workspace-vlitehatest202611267IQS` (customerId
  `5d93bc9b-80a1-4e84-91af-1eea107e2103`; one of the seven originals in `$script:VLiteS8Originals`).
- Those rows land in the RESOURCE-SPECIFIC table `ContainerAppConsoleLogs` (no `_CL`), whose schema is
  fixed: `TimeGenerated:datetime`, `JobName:string`, `ContainerGroupName:string`, `Log:string`,
  `_ResourceId:string`, plus `ContainerAppName`, `RevisionName`, `ContainerName` and `Stream`.
- `ContainerAppConsoleLogs_CL` in that workspace carries only the test env's app (legacy destination)
  and has no `ContainerJobName_s`. So, as built today, every driver step stays Pending until its bound,
  and the witness rows reader has the same problem (S8's apps run in the qual env too).
- Probe job `vliteha-logprobe-98745657` (busybox echoing 2 lines), run once in the qual env and deleted:
  `JobName` = the job; `ContainerGroupName` = `vliteha-logprobe-98745657-eox2s2k-9k2hg`, i.e.
  `<execution>-<pod>`; `ContainerName` = the container; `ContainerAppName` and `RevisionName` empty;
  `Stream` `stdout`; `Log` = the exact echoed line with no prefix; `_ResourceId` = the env's ARM ID,
  lowercased. TimeGenerated 08:52:48Z, ingestion_time 08:56:38Z, visible 296 s after the start.
- This query returned exactly the 2 rows; the `_CL` one returned 0:
  `ContainerAppConsoleLogs | where _ResourceId =~ '<env id>' | where JobName == '<job>' | where ContainerGroupName startswith_cs '<execution>-' | where Log startswith_cs '<marker> '`

## The ruling (verbatim, from the coordinator)

- (a) Channel: query `ContainerAppConsoleLogs` with unsuffixed columns. First filter:
  `_ResourceId =~ '<S8 env ARM ID>'`. Then JobName ==, ContainerGroupName startswith_cs '<execution>-',
  and each marker as Log startswith_cs. No column_ifexists anywhere.
- (b) Strict preflight: the schema must have those 5 columns with exactly those types. It also makes two
  read-only ARM GETs, recorded as reads: the env: `appLogsConfiguration.destination == "azure-monitor"`;
  its diagnosticSettings: exactly one setting with workspaceId = the original workspace's ARM ID
  (case-insensitive) and ContainerAppConsoleLogs enabled. Anything else stops before phase 2 with a
  pinned message. The run never writes either resource.
- (c) Witness reader: the same table and scope, using the app columns (ContainerAppName, RevisionName,
  ContainerGroupName = `<app>--<rev>-<hash>-<pod>`, Log). Its row check stays exact.
- (d) Bound: keep 60x15 s. Retain each step's measured delay, ingestion_time() - TimeGenerated.
- (e) Fakes and drift guard: the fakes use the resource-specific shape. Pin the table and columns in one
  place, and add a guard that `_CL` and `_s` appear nowhere in the channel or the witness reader.
  Write it red-first: the current channel fails against the new fake.
- (f) Readiness section 2: the diagnostic setting is a prerequisite. It is an original resource,
  read-only to the run.

## Where things are, and how v2 splits the work

- `s8-log-channel.ps1` (+ `.test.ps1`): `$script:VLiteS8LogColumns`, `Get-VLiteS8LogQuery`,
  `Find-VLiteS8LogLines`, `Read-VLiteS8StepOutput`, `Test-VLiteS8LogAccessColumns`,
  `Test-VLiteS8LogQueryAccess` and the header's "Researched facts" (update them to the facts above;
  keep every pinned bound, the strict UTF-8 and line rules, the GET-only sender and the retention of the
  query text and deciding response). It dot-sources `s8-c4-evidence.ps1`, which dot-sources
  `qualify-disposable-writer.ps1`, which dot-sources `s8-disposable-writer-evidence.ps1`, so every
  function of those modules is available to it (for example `ConvertFrom-VLiteS8WitnessLog`).
- **Witness reader (c), in your module.** Today `ConvertFrom-VLiteS8WitnessRows` in
  `s8-disposable-writer-evidence.ps1` reads `ContainerGroupName_s`, `RevisionName_s` and `Log_s`. Do not edit
  that file. Add the resource-specific reader to `s8-log-channel.ps1` (name it, for example,
  `ConvertFrom-VLiteS8WitnessConsoleRows`): the same contract as the old reader (rows from the query API's
  tables or from row objects; each row's replica and revision passed to `ConvertFrom-VLiteS8WitnessLog`
  with the run identity), on the pinned table's app columns, with ruling (c)'s exact row checks: the row's
  `ContainerAppName` is the app, `RevisionName` is a revision of that app, and `ContainerGroupName` is
  `<app>--<rev>-<hash>-<pod>` for that same revision. Provide its query text too (same `_ResourceId` scope,
  `ContainerAppName ==` the app, each witness marker as `Log startswith_cs`). Read the old reader and its
  tests in `s8-disposable-writer-evidence.test.ps1` (around lines 300-330) so nothing they check is lost,
  and test the new reader in `s8-log-channel.test.ps1`. The S8 owner retires the old reader at merge.
- **The two ARM reads (b), injected.** Do not edit the ARM transport or its allowlist. The preflight takes
  an injected read callback, `ArmGet(path) -> @{ status; bytes }` (path = the exact request path with its
  api-version, GET only), and pins the two exact requests in your module: the environment,
  `$script:VLiteS8EnvironmentId` with the Microsoft.App api-version the harness already pins (find it in
  `qualify-disposable-writer.ps1` or `s8-arm-transport.ps1`; read only), and
  `<env id>/providers/Microsoft.Insights/diagnosticSettings` with a pinned api-version (for example
  2021-05-01-preview; cite the Azure REST reference in a comment). The preflight returns, for each read,
  the exact request, its status and the response bytes' SHA-256 plus the deciding fields, so the run can
  record them as reads. The S8 owner binds the callback to an exact transport read and wires the preflight
  into phase 2 later. Do NOT wire it into `Invoke-VLiteS8PhaseTwo` or the command lists.
- Provide the whole preflight as module functions with injected transport/query callbacks and tests.

## Requirements beyond the ruling

- One pinned definition (table name, the 5 required columns with types, and the witness columns),
  used by the output query, the preflight's schema check and the witness reader.
- The output query projects `ingestion_time()` too; each found line carries its measured delay in
  seconds, and the step result retains the step's delays (per line and the maximum). A line whose delay
  is negative beyond the pinned clock skew is refused, not clamped.
- Every refusal stays one pinned message with nothing appended, as today.
- The `_CL` / `_s` guard scans the channel module's text (both the output query path and the new witness
  reader); the old reader outside your scope is exempt until the S8 owner retires it.

## Tests (red first)

Rewrite the fakes to the resource-specific shape first and show the CURRENT module failing against
them (the channel stays Pending). Then implement. Cover: the exact query text (with the `_ResourceId`
filter first); rows from another environment, job or execution refused; the schema check (each of the
5 columns missing, duplicated or retyped, plus an extra `_CL` table); each ARM read's refusal (another
destination, logAnalyticsConfiguration set, zero or two settings, another workspace, the category
disabled or absent, a non-200, malformed JSON); the case-insensitive workspace match; the delays; and
the witness reader's app/revision/replica rules.

## Mutants

Each killed on BOTH pwsh 7 and Windows PowerShell 5.1, with a comment-only control surviving: the
`_ResourceId` filter dropped; `=~` made `==`; the table back to `_CL`; one column renamed back to `_s`;
a schema type unchecked; the destination check dropped; two settings admitted; the workspace match made
case-sensitive; the category check dropped; the delay not retained; the witness revision check dropped;
the guard skipped. Run mutants in scratch copies OUTSIDE the checkout.

## Validation

- Green on both shells for `s8-log-channel.test.ps1`; then every `*.test.ps1` in the folder plus `test.ps1`
  on pwsh, and on Windows PowerShell 5.1 the eight S8 suites: `qualify-disposable-writer`,
  `s8-disposable-writer-evidence`, `s8-arm-transport`, `s8-scenarios`, `s8-c4-evidence`, `s8-capacity`,
  `s8-evidence-store`, `s8-log-channel` (each `.test.ps1`), run as
  `& <shell> -NoProfile -NonInteractive -ExecutionPolicy Bypass -File <suite>`. (qualify takes 5-15
  minutes per shell.)
- The C4 worked vectors must stay byte-identical. If anything would change a vector byte, STOP and report.
- Docs checks: `python tests/<name>.py` for `release_docs`, `agent_docs`, `content_budget`,
  `api_reference`, `compact_method_matrix`, `api_route_inventory`, `dashboard_feature_coverage`; and
  `git diff --check`.

## Rules

- Every `.ps1` stays ASCII-only and runs on pwsh 7 and Windows PowerShell 5.1.
- Scratch files, logs and mutant copies go OUTSIDE the checkout. Change only the three files named in the
  scope constraint; any other changed or untracked path in the checkout loses your result.
- `pool-results/log-table-docs.md`: the exact Markdown the S8 owner pastes into
  `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-s8-readiness.md`, each with the section and
  the sentence it replaces or follows: section 2's prerequisite rows (the diagnostic setting, and the Log
  Analytics row's text); section 4's log channel evidence bullet rewritten for the new table, its
  assumptions and the probe facts; and a new "Evidence for the Log Analytics table" bullet (change, green,
  red first, mutants) in that section's style. Also list every sentence in that folder's docs that names
  `ContainerAppConsoleLogs_CL` or `_s` columns and its replacement (grep the folder).
- One commit, message `DD-009 S8: the log channel reads the resource-specific ContainerAppConsoleLogs (coordinator ruling 1)`
  plus a body, ending with `Co-authored-by: Copilot App <223556219+Copilot@users.noreply.github.com>`.

## Report

Commit SHA; files changed; suite counts on both shells, before and after; the red evidence; the mutant
table with each killing check; the exact query, witness query and preflight texts; judgment calls. If
blocked, report your best evidence instead of guessing.
