# R2b: wire the rehearsal's safety probes (R1) to the S8 ARM transport

You are a pool worker for the VLite HA S8 harness (`deploy/azure-container-apps/ha`, PowerShell that must run on both
pwsh 7 and Windows PowerShell 5.1, on Windows). This is offline work: never call Azure, never dispatch CI, never add a
dependency, never touch any original Azure resource. Work only inside your write scopes (below).

## Base

This commit is the CI child's B-HW line (`8d5e0d0d`) plus R1, the safety-probe module, cherry-picked as `636caa22`.
R1's suite passes here (`s8-safety-probes.test.ps1`: 1925 checks, 25 cases), but nothing calls the module, and the
ordinal guard (`s8-ordinal.test.ps1`) refuses 50 sites in it because R1 predates the guard.

## Read first

- `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-s8-safety.md`, section "The rehearsal's safety probes
  (slice R1)", and `dd009-s8-ordinal.md`.
- `deploy/azure-container-apps/ha/s8-safety-probes.ps1` and its suite. Its seams contract is in its header:
  `ArmGet(path) -> @{ status; bytes }`, `ArmList(path) -> items`,
  `ArmProbePut(id, headerName, headerValue, bodyBytes) -> @{ status; bytes; errorCode }` and `Persist(record)`.
- `deploy/azure-container-apps/ha/s8-arm-transport.ps1` (`New-VLiteS8ArmTransport`, its actions, `ReadRaw` and
  `Assert-VLiteS8ArmReadPath`), its suite `s8-arm-transport.test.ps1`, and `s8-arm-fake.test-helper.ps1`.
- `Invoke-VLiteS8Transport` in `qualify-disposable-writer.ps1`, which is how phase 2 reaches the transport
  (read it; do not edit that file).

## The coordinator's rulings that bind this work

- Ruling 3: "The probes run after the planned stop and before cleanup. After an unplanned stop no probe runs: the run
  goes straight to the export, cleanup and postflight. This supersedes R1's line in `dd009-s8-safety.md`."
- Ruling 14: Azure is used only in the pinned subscription and resource group (`$script:VLiteS8Subscription`,
  `$script:VLiteS8Group`). Every request the transport sends carries the pins.
- The rehearsal's caller (R2a, the CI child) calls one function of yours after its planned stop, and passes a
  `Persist` that writes each record create-only into the run's private evidence directory.

## Work items

1. **Ordinal guard.** Convert `s8-safety-probes.ps1` so `s8-ordinal.test.ps1` reports `violations=0` for it, with
   behaviour identical. The guard refuses `-ceq -cne -cin -cnotin -clike -ccontains -like -match -ieq -iin` and the
   rest of the comparison family; it refuses `-eq -ne -lt -le -gt -ge` unless an operand is a value-type constant,
   `$null`/`$true`/`$false`/`$LASTEXITCODE`, a numeric cast or `.Count`/`.Length`; and it refuses `StartsWith`,
   `EndsWith`, `IndexOf`, `LastIndexOf` and `CompareTo` without `[StringComparison]::Ordinal`, and `ToLower`/`ToUpper`.
   Use `[string]::Equals(a, b, [StringComparison]::Ordinal)` (or `OrdinalIgnoreCase` where R1 compares without case,
   e.g. ARM type names and IDs), `-cmatch`/`-cnotmatch`, `[Array]::IndexOf`, ordinal `HashSet`s and numeric casts.
   Re-anchor R1's 98 mutants in lockstep; all must still be killed and the comment-only control S00 must survive.
2. **Transport.** Add to `s8-arm-transport.ps1` exactly what the four seams need, admitted as narrowly as possible:
   - a probe PUT action: method PUT; the target is an exact ID the transport owns, of one of the seven types in
     `$script:VLiteS8SafetyProbeTypes`, never an original (`$script:VLiteS8Originals`) and never a driver step job
     (`vha-s8-<run>-drv-<step>-<n>`); exactly one conditional header, either `If-None-Match: *` or
     `If-Match: "vlite-s8-probe-mismatch"` (`$script:VLiteS8SafetyProbeHeaders`), nothing else conditional; the type's
     pinned api-version; a JSON body of the caller's bytes. It returns the response's exact octets under the sender's
     byte cap and deadline, its status and ARM's `error.code` when present. It is never retried and never follows an
     async-operation or Location header. It is the transport's only PUT on an existing resource.
   - exact GETs of those targets returning exact octets (reuse `ReadRaw` if its admission already covers each type's
     exact path; otherwise extend `Assert-VLiteS8ArmReadPath` by exactly those paths);
   - GET lists of `<owned app ID>/revisions` and `<owned job ID>/executions` at the pinned api-version, following only
     next links on the same path, returning the items.
   Each new admission gets refusal tests (another ID, an original, a step job, a foreign subscription or group, another
   header, value or method) and mutants in the transport suite, killed on both shells, with its control surviving.
3. **Seams and runner**, in `s8-safety-probes.ps1`:
   - `New-VLiteS8SafetyProbeSeams -Transport <scriptblock> -Persist <scriptblock>` returns the four seams over the
     transport, exactly to R1's seams contract;
   - `Invoke-VLiteS8SafetyProbes -Plan -Ledger -Seams` probes each target of `Get-VLiteS8SafetyProbeTargets`, in the
     table's order, with `IfNoneMatch` then `IfMatch`, and returns the records in order. `s8_probe_stop` and every
     `s8_probe_refused` propagate at once (after the stopping probe's own record is persisted); no later probe runs.
4. **Tests**: cases for the seams over a fake transport (reuse `s8-arm-fake.test-helper.ps1` if it can serve the probe
   answers, else the suite's own fake ARM) and for the runner's order and stops. Record a red-first run (the new
   functions stubbed) and mutants for every new rule, killed on both shells, with the controls surviving.
5. **Docs**: in `dd009-s8-safety.md`, replace "The rehearsal runs phase 1 and phase 2 up to the evidence readiness
   probe, never a driver step" (and the module header's same sentence) with ruling 3's placement, and add a short
   "Wiring (R2b)" part naming the transport actions and the runner. In `dd009-s8-readiness.md` section 4, update the
   rows of every suite whose count changed, on both shells, and the last line of R1's evidence bullet.
6. **W1a last**: the transport is in W1a's closure, so run
   `pwsh -File deploy/azure-container-apps/ha/s8-producer-policy.test.ps1 -WritePolicy`, then that suite on both shells.

## Verification (record every command and count in your report)

On pwsh 7 and Windows PowerShell 5.1: `s8-safety-probes.test.ps1` (and `-Mutants`), `s8-arm-transport.test.ps1` (and
its mutants), `s8-ordinal.test.ps1`, `s8-producer-policy.test.ps1`. On pwsh: `qualify-disposable-writer.test.ps1`
once at the end (it is long), since phase 2 uses the transport. If you start Windows PowerShell from pwsh with
`Start-Process`, set `$env:PSModulePath` to the machine value first, or 5.1 cannot load `Get-FileHash` or `Set-Acl`.

## Write scopes (exclusive)

- `deploy/azure-container-apps/ha/s8-safety-probes.ps1`, `deploy/azure-container-apps/ha/s8-safety-probes.test.ps1`
- `deploy/azure-container-apps/ha/s8-arm-transport.ps1`, `deploy/azure-container-apps/ha/s8-arm-transport.test.ps1`
- `deploy/azure-container-apps/ha/s8-arm-fake.test-helper.ps1`
- `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-s8-safety.md`,
  `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-s8-readiness.md`
- `src/server/tenant_provisioning/d9_readers/s8-producer-policy.json` (W1a, regenerated only)
- `pool-results/r2b-probes.md` (your report)

Do not edit `qualify-disposable-writer.ps1`, `ci.yml` (it already lists the probes suite on 5.1) or anything else; if
you find you must, stop and say why in the report. Commit with a message that lists the changes and evidence, ending
with `Co-authored-by: Copilot App <223556219+Copilot@users.noreply.github.com>`.
