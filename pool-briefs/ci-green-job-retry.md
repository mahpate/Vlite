# DD-009 S8 harness: job creation in the qual env (coordinator ruling 2, 2026-12-04)

You are a coding worker for the HA "CI green" session of mahpate/Vlite. Do ONE bounded, offline job in
the S8 qualification harness (PowerShell, `deploy/azure-container-apps/ha/`), then commit it on your
result branch. No Azure calls, no network, no CI dispatch, no new dependencies, never weaken a check.

## The facts (from the coordinator's live probes, 2026-12-04)

S8 reuses the qual environment `vlite-ha-qual-env-20261128` (decision 20(i)). The coordinator made 5
job creates there with api-version 2024-03-01 and the same spec shape:
- the first two (08:33Z, 08:45Z) ended `Failed`; a GET afterwards returned a skeleton: `triggerType`
  `Schedule`, `manualTriggerConfig` null, `replicaTimeout` 0, no `template`;
- the 08:49Z and 08:52Z creates succeeded, after 75 s and 5 s. The cause is unknown.

## The ruling (verbatim, from the coordinator)

- The async operation's terminal status decides; retain its body.
- On Succeeded, the job's exact readback must equal the PUT.
- On Failed: DELETE by exact ID, confirm 404, then re-create under the same name, at most twice.
  Retain each failed operation and GET body.
- If it is still Failed, stop with normal cleanup. A Failed job is never started.
- Add mutants for each of these.

## Scope

Every `Microsoft.App/jobs` create the harness makes: the driver job `vha-s8-<run>-drv` (slice D3,
`Invoke-VLiteS8ProvisionApps` in `qualify-disposable-writer.ps1`) and every driver step job
`vha-s8-<run>-drv-<step>` (`Invoke-VLiteS8DriverStep` in `s8-driver-steps.ps1`, item 5 / F2g). App
creates (`Microsoft.App/containerApps`) keep today's behaviour. Read first:
- `qualify-disposable-writer.ps1`: `Invoke-VLiteS8Create`, `Add-VLiteS8LedgerIntent`,
  `Resolve-VLiteS8Operation`, `Invoke-VLiteS8ProvisionApps`, the ledger writer/reader
  (`New-VLiteS8LedgerWriter`, `Read-VLiteS8Ledger`) and cleanup's ledgered deletes
  (`Remove-VLiteS8LedgeredResource` and friends). Today a create that provisions anything but
  `Succeeded` throws "provisioned X; the run stops and cleanup deletes it by exact ID".
- `s8-arm-transport.ps1`: `CreateExact`/`DeleteExact`, the Azure-AsyncOperation and Location polling
  (owner review S1), the `If-None-Match: *` create and `If-Match` delete.
- `s8-driver-steps.ps1`: `Invoke-VLiteS8DriverStep`, `Assert-VLiteS8StepJob`, `Get-VLiteS8JobProjection`
  (a step job's readback must already equal its admitted body).
- `s8-plan-commands.ps1`: the printed exact command lists, which must list every request the run may
  send (`Get-VLiteS8CreateCommands`, the phase-2 and step lists).
- `s8-arm-fake.test-helper.ps1`: the suites' fake ARM.
- `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-s8-safety.md` and
  `dd009-s8-readiness.md` (sections 1, 4 and 8): the existing create, ledger and never-replay rules.

## Requirements

1. Only a KNOWN terminal `Failed` takes the retry path: the async operation (Azure-AsyncOperation status,
   or the Location/resource outcome the transport already resolves) reported `Failed`. Any unknown
   outcome stays `Unknown` and is never replayed, exactly as today.
2. Each attempt is its own ledgered operation with a deterministic, distinct operation ID (for example
   the existing ID plus `-retry1`, `-retry2`). Planned (after the exact-absence GET) and Dispatched are
   flushed before every PUT, as today. The failed job's DELETE is ledgered like cleanup's (exact ID,
   `If-Match` its ETag, operation polling), then a GET must return 404 before the re-create. If the
   404 is not observed, stop: no re-create.
3. A resumed process never replays a create, delete or re-create: define and test what a crash at each
   point leaves, and how the existing reconcile/cleanup paths handle it. Document it.
4. Retain, for every failed attempt: the operation's terminal status body and the failed job's GET body,
   with their SHA-256, where the harness already keeps durable run evidence (the ledger record is
   acceptable). A job GET body carries secret names only; assert nothing retained carries a secret value.
5. On `Succeeded`, the job's exact readback must equal the PUT, for the drv job and every step job (reuse
   the projection comparison). A mismatch stops the run; cleanup deletes it.
6. A Failed job is never started: `StartJob` must refuse unless the job's latest ledgered create is
   Confirmed, provisioned `Succeeded`, and its readback matched.
7. Still `Failed` after two re-creates (three creates in all): stop with one pinned message; normal
   cleanup deletes whatever exists.
8. The command lists name the possible retry requests (the DELETE, the 404 GET, the re-create PUT and
   their polling), as they name every other request.

## Tests (red first)

Write the tests first, in `qualify-disposable-writer.test.ps1` beside the D3 and F2g job tests, and show
them failing against your base before you change any module. Cover at least:
- the drv job Failed once, then Succeeded: the delete, the 404, the re-create, both retained bodies;
- a step job Failed twice, then Succeeded on the third create;
- Failed three times: the pinned stop, no `StartJob`, and cleanup deleting it;
- `Succeeded` with a readback that differs from the PUT: stop, no start;
- an unknown outcome: `Unknown`, no retry, no replay on resume;
- the delete's 404 not observed: stop, no re-create;
- a crash after each flushed record: a resumed run replays nothing;
- an app whose create fails: unchanged behaviour, no retry.
Extend the fake ARM so a job create can end `Failed` with the skeleton GET body N times, then succeed.

## Mutants

Each must be killed on BOTH pwsh 7 and Windows PowerShell 5.1, and a comment-only control must survive:
three re-creates allowed; no 404 check before the re-create; re-create without the delete; a Failed
job started; the failed operation body not retained; the failed GET body not retained; the readback
equality skipped on Succeeded; Unknown treated as Failed (a replay); the retry applied to an app. Add
more if your design has other gates. Run each mutant in a scratch copy OUTSIDE the checkout and restore
nothing in the checkout.

## Validation

- Green on both shells for every suite you touch, then a final run of every `*.test.ps1` in
  `deploy/azure-container-apps/ha` plus `test.ps1` on pwsh, and these eight on Windows PowerShell 5.1:
  `qualify-disposable-writer`, `s8-disposable-writer-evidence`, `s8-arm-transport`, `s8-scenarios`,
  `s8-c4-evidence`, `s8-capacity`, `s8-evidence-store`, `s8-log-channel` (each `.test.ps1`). Run each as
  `& <shell> -NoProfile -NonInteractive -ExecutionPolicy Bypass -File <suite>`.
- The C4 worked vectors must stay byte-identical (`s8-c4-evidence.test.ps1` checks them). If your change
  would alter any vector byte, STOP and report instead of changing them.
- Docs checks: `python tests/<name>.py` for each of `release_docs`, `agent_docs`, `content_budget`,
  `api_reference`, `compact_method_matrix`, `api_route_inventory` and `dashboard_feature_coverage`, plus
  `git diff --check`.

## Rules

- Every `.ps1` stays ASCII-only and runs on pwsh 7 and Windows PowerShell 5.1.
- Write scratch files, logs and mutant copies outside the checkout. Change only the files in your write
  scopes.
- Docs: `dd009-s8-readiness.md` section 1 (the job create rules) and section 4 (exact new suite counts
  and an "Evidence for the job-create retry" bullet in the existing style: change, green, red first,
  mutants), and `dd009-s8-safety.md` where it states the create rules.
- One commit, message `DD-009 S8: job creation retries a Failed create (coordinator ruling 2)` plus a
  body, ending with the trailer `Co-authored-by: Copilot App <223556219+Copilot@users.noreply.github.com>`.

## Report

Commit SHA; files changed; suite counts on both shells, before and after; the red evidence; the mutant
table with each killing check; the ledger and resume design; any judgment call. If blocked, report your
best evidence instead of guessing.
