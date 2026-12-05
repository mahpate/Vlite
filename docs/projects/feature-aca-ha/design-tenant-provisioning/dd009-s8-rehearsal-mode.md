# DD-009 S8 rehearsal mode (slice R2a)

## Mechanism

`deploy/azure-container-apps/ha/s8-rehearsal.ps1` holds the work of `-Mode Rehearsal`: `Invoke-VLiteS8Rehearsal`.
It implements the coordinator's rulings of 2026-12-05 in section 8 of the rehearsal plan,
[dd009-s8-rehearsal.md](dd009-s8-rehearsal.md): rulings 1 to 7 and 10 to 13. It also carries the fixes from the
pre-go review: lane 1's F1, F5 and F6, lane 2's export findings, and lane 3's F1.
One process runs phase 2 to its stop, then the GET-only C4 collection, the safety probes, the export and cleanup.
Every live part is a seam, so the suite runs all of it offline.

In order:

1. The refusals below, before any seam is called.
2. The inputs' validation, the go for `Rehearsal` at the candidate commit (`s8-go.ps1`), the plan,
   and the active window's start.
3. Phase 2 (`Invoke-VLiteS8PhaseTwo`). It receives the step gate, `AllowNoProducerPolicy` exactly when the inputs
   carry no producer policy approval, the exclusive resource group attestation, and its senders and run-actor probe,
   each bound to `Rehearsal` and the candidate ([The live go](#the-live-go)). Its stop message is caught.
4. Phase 2's result, written create-only as `phase2-result.json`. Its SHA-256 is the outcome's `phase2Result`
   (ruling 7). A result that can't be written makes the stop unplanned (lane 1, F5): no C4 collection or probe
   follows, though the export and cleanup do, and the reasons say why.
5. After D4's checkpoint stop, without an approval only: the gate for `c4`, then the GET-only C4 collection
   over the ledger the checkpoint retained, and its evaluation (ruling 10). The adapter returns the scan count, the
   evaluation's `result` and the codes of its `findings` (lane 3, F1).
6. After a planned stop only: the gate for `probes`, then the safety probes (ruling 3).
   Each probe record is written create-only as `safety-probe-<nn>.json` before the probe acts on it.
7. If phase 2 left no ledger, cleanup is `phase-1-only`: the operator settles phase 1's ACR with `-Mode Cleanup`,
   under phase 1's manifest, ledger and baseline.
8. Otherwise the ledger is read. Cleanup's predicate (`Test-VLiteS8EvidenceExportRequired`), given that ledger and the
   run folder, decides whether the export runs, into the run folder's next free `export-<k>` (ruling 4). Once cleanup
   has stood on its own local export in that folder, the local export decides every rerun. Then the controller
   observations are taken, and S3's `Invoke-VLiteS8Cleanup` runs (ruling 5) with the exporter's result from this same
   run, which it checks in full.
9. `rehearsal.json`, whatever happened after the refusals.

## The planned stop

The planned stop is exactly one of two, chosen by the approval:

- Without `producerPolicyApproval`: phase 2's D4 message, `no producer policy approval: the foundation is not produced`,
  then a C4 collection whose evaluation is `CANDIDATE` with no finding at all.
- With it: the stop after a CANDIDATE foundation packet, `$script:VLiteS8AfterFoundation`.

Every other stop is unplanned: either message under the other approval state, any refusal, phase 2 returning,
a spent window, a result that isn't persisted, and a C4 refusal, a `REFUSED` or `INCOMPLETE` evaluation, or any
finding. Messages compare exactly and ordinally. The reasons record C4's result and its finding codes.
No probe runs after an unplanned stop, and the export and cleanup still follow.
A probe stop is recorded, and the export and cleanup follow it too.

## The live go

The Go seam is not the only check (lane 1, F1). No Image or Rehearsal request reaches Azure unless the real go has
passed in the same process, against the executing checkout:

- `Assert-VLiteS8LiveGo` (`qualify-disposable-writer.ps1`) refuses a dirty or unverified checkout, then a HEAD that is
  not the candidate. It then calls `Test-VLiteS8Go` with the mode, that HEAD and `[DateTime]::UtcNow`. Nothing in it
  can be injected.
- `New-VLiteS8LiveGoCheck` wraps it for one sender. It is built only for `Image` or `Rehearsal` and a 40-hex candidate.
  It never keeps a refusal, and once it has passed it doesn't check again.
- Each live sender runs its check before its first token or request: the ARM sender (`New-VLiteS8ArmSender -GoMode
  -CandidateSha`), the log sender and the evidence sender. Phase 2's run-actor probe runs it before `az`, and phase 1's
  runner (`New-VLiteS8ImageRunner`) before its first `az` command. The plain build runner refuses `az` outright.
- Postflight and Cleanup need no go, because cleanup must work after the go expires. Their ARM sender is built
  `-ReadDelete` and sends only GET and DELETE. The exporter's GETs are ungated for the same reason.

So a dot-sourced caller that replaces the Go seam, or calls the phase functions with a live sender, still sends nothing
unless the real go passes. The sender suites put a recording stand-in for `Assert-VLiteS8LiveGo` and prove it runs
before the first token or request. The qualify suite's dot-sourced Image case and this suite's live-sender case run
the real check, which refuses before any request.

## The active window

Ruling 12's window opens at phase 1's baseline capture: the `capturedAtUtc` of the baseline file whose SHA-256 the plan
binds, which must be a round-trip time. Before each step, phase 2's and this module's, the gate reads the clock, which
must return a UTC time. It records `{step, atUtc, elapsedSeconds, admitted}`. A step is admitted while the whole
seconds since the window opened are below `limits.activeSeconds`. Otherwise the gate throws
`s8_rehearsal_stop: the active window is spent ...` before the step starts.

Phase 2's gates (`$script:VLiteS8PhaseTwoGates`, lane 1, F6) come before each step that starts new Azure work:
`start`, `preflight`, `capacity`, `provision`, `apps` (drv's job), `probe` (its capacity probe's start), `w0`, `gw`,
`evidence`, `seed` (before drv's grants' floor), `seed-start` (after that wait, which can last 600 seconds),
`binding`, `control`, `report` (batch 73), `requestJobs`, `checkpoint` and, with the approval, `foundation`. This module
adds `c4` and `probes`.

Cleanup is never gated. Its elapsed time is recorded, and `cleanupOverrun` is true when it exceeds
`limits.cleanupSeconds`. Both limits must be numbers above 0; they are rounded down to whole seconds.

## Interface

`Invoke-VLiteS8Rehearsal -Inputs -InputRoot -LocalState -Transport -LedgerPath -BaselinePath
-AttestExclusiveResourceGroup [-Seams] [-Record]`

- `InputRoot` is the manifest's directory. It must be the run's private folder (ruling 11): it passes
  `Test-VLiteS8EvidenceDirectory` (`s8-evidence-dir.ps1`) and is named by the run ID.
- `Seams` replaces any of Validate, Plan, Go, Clock, Sleep, Senders, PhaseTwo, C4, Probes, ReadLedger, ExportRequired,
  Exporter and Cleanup with a script block. Each default calls the live function. Any other name refuses. `Senders`
  is called with `Rehearsal` and the candidate; its default builds the live log and evidence senders for them.
- `Record` is filled as the rehearsal goes, for a caller that catches. `rehearsal.json` holds the same content.
- `Transport` is wrapped once: `azureCalls` counts the ARM transport's requests, as Postflight's does.
  The log and evidence senders' requests are not counted.

The outcome has `status` `S8_REHEARSAL_STOPPED`, `qualification` `INCOMPLETE`, `azureCalls`, `reasons`,
`exclusiveResourceGroup` (true), and these:

- `stop`: `planned` or `unplanned`;
- `probes`: `done`, `stopped` or `not run`;
- `cleanup`: `done`, `refused`, `phase-1-only` or `not run`;
- `phase2Result` and `rehearsal`: the files' SHA-256.

`reasons` starts with phase 2's stop message.

The cleanup call passes the exporter's own result, plus its `folder`, or none when no export is required.
It also passes the run folder for cleanup's local export, and the two controller observations, `ProcessesStopped` and
`HandlesClosed`. Both are true only when every ledgered `executionStatus` is null or has ended (`Succeeded`,
`Failed` or `Stopped`). Otherwise cleanup refuses, and the operator settles the run with `-Mode Cleanup`.
The rehearsal never attests an absence; that is the operator's call.

Both files are canonical JSON. Values are first reduced to maps, arrays, text, numbers and booleans:

- lists become arrays, and custom objects become maps;
- times are written in their round-trip form, and enums and GUIDs as text;
- raw bytes become `{base64, length, sha256}`.

Anything else refuses at once, as does more than 64 levels or 1,000,000 values. This matters because
`ConvertTo-VLiteS8Canonical` hands other objects to `ConvertTo-Json`, whose walk of a script block never ends.
A result that can't be written is recorded as `phase2ResultError`, and the rehearsal goes on to cleanup.

## Refusals in order

1. An unknown seam name, or a seam that isn't a script block.
2. `exclusive resource group write-use attestation required` (ruling 6).
3. The wiring: `s8_rehearsal_refused: not wired: <names>` (see [Wiring](#wiring)).
4. The folder: the inputs aren't a map, or the manifest's directory isn't the run's private folder named by its run ID.
5. The rerun: the folder already holds `phase2-result.json` or `rehearsal.json`. A rerun takes a new run ID (ruling 13).
6. The ledger path is empty or already exists. Phase 2 never replaces a ledger, and cleanup never takes another run's.
7. The validation's reasons, or a malformed validation result.
8. The go's refusal, then the plan's.
9. The baseline: missing or inside the checkout, not the file the plan binds, or without a round-trip `capturedAtUtc`.
10. `limits.activeSeconds` or `limits.cleanupSeconds` isn't a number above 0.
11. The senders lack a log or an evidence sender.

None of these writes anything into the run folder or reaches phase 2.

## Wiring

The module calls functions that other slices own:

- QDW's `Invoke-VLiteS8PhaseTwo`, with its `-StepGate`, `-AttestExclusiveResourceGroup` and `-ActorProbe`;
- R2b's `Invoke-VLiteS8SafetyProbes` and `New-VLiteS8SafetyProbeSeams` (`s8-safety-probes.ps1`, which this module
  loads);
- S3's `Test-VLiteS8EvidenceExportRequired` and `Invoke-VLiteS8Cleanup` (`s8-cleanup.ps1`, which this module loads);
- the exporter's `Export-VLiteS8Evidence` (`s8-evidence-export.ps1`).

Before anything else after the attestation, `Assert-VLiteS8RehearsalWired` checks two things:

- every seam the caller doesn't replace finds its live functions;
- phase 2 takes `-StepGate`, `-AttestExclusiveResourceGroup`, `-AllowNoProducerPolicy`, `-Result` and `-ActorProbe`.

Otherwise it refuses `s8_rehearsal_refused: not wired: <names>`, naming each missing function. So a rehearsal never
creates what it can't then probe, export or clean up. At the go candidate every part is on the line, so the check
passes; it still guards a checkout that lacks one. The qualify suite removes S3's two functions to show both modes
refusing this way, before any file or Azure call.

`-Mode Image` runs the same two checks, the seam names and then the wiring, right after its attestation, and before
its inputs, its go, any file and any Azure call. Phase 1 creates the run ACR, which only a wired rehearsal or cleanup
then settles, so phase 1 runs only when the rehearsal after it can. No not-wired refusal ever comes after a create, in
either phase. `Invoke-VLiteS8Qualification` passes its `-RehearsalSeams` to both modes; the suite's phase-1 cases
stand in for S3's two functions there, and Image never calls them.

QDW loads this module after the foundation, and `-Mode Rehearsal` runs `Invoke-VLiteS8Rehearsal` through
`Invoke-VLiteS8Qualification`. The command line is:

`qualify-disposable-writer.ps1 -Mode Rehearsal -Manifest <run folder>\<s8-inputs> -Ledger <path> -Baseline <path>
-AttestExclusiveResourceGroup`

- The CLI builds the live ARM transport over the run's exact IDs (`New-VLiteS8LiveTransport -GoMode Rehearsal
  -CandidateSha`). It checks the go, then takes the Azure CLI token, at its first request.
- A refusal before phase 2 prints `S8_REFUSED` with `azureCalls=0`, and exits 1.
- Otherwise the CLI prints the outcome, then its `stop`, `probes`, `cleanup`, `phase2Result` and `rehearsal` lines.
  It exits 0 only for a planned stop whose probes and cleanup are both `done`, with both files' SHA-256 persisted
  (lane 1, F5).

### -Mode Cleanup

`qualify-disposable-writer.ps1 -Mode Cleanup -Manifest <run folder>\<inputs> -Ledger <path> -Baseline <path>
[-Receipt <path>] [-ProcessesStopped] [-HandlesClosed] [-AttestAbsent <op>,...]`

It settles a stopped run from its files, phase 1's (given `s8-image-inputs`) or phase 2's, from a new process, through
`Invoke-VLiteS8CleanupCommand` (ruling 5). That calls S3's `Invoke-VLiteS8Cleanup` only, never `Remove-VLiteS8Run`
(lane 2). The operator's observations and attestations pass through unchanged. The export's assertions come only from
the export cleanup checks itself, never from the operator:

- Cleanup first runs with no export, so each of its checks before the export refuses before any export or Azure call.
- Exactly when it then refuses `export-missing`, the command exports `s8-evidence` into the run folder's next free
  `export-<k>`, and runs cleanup again with the exporter's result.
- If that export fails, as it will once the run actor's grant is gone, it takes the newest complete export in the run
  folder instead (`Get-VLiteS8RehearsalLatestExport`), which cleanup checks in full. With none, it refuses `export`
  with the exporter's reason, such as the 1 GiB total cap's.
- A missing, digest-only, partial or substituted export refuses before any DELETE, and leaves the ledger as it was.

Its ARM transport is built `-ReadDelete`, so it needs no go. It prints `S8_CLEANUP_DONE` with a `cleanup=` line, or
`S8_REFUSED` with the reasons and as much of `cleanup=` as it reached. Phase 1's `-Mode Postflight` is S3's
`Invoke-VLiteS8ImagePostflightMode`, over the same kind of transport.

### What Plan lists for the rehearsal (R2c)

With phase 2's manifest, `-Mode Plan` also prints `rehearsal=` after `scenarios=`: what `-Mode Rehearsal` sends after
phase 2's planned stop, in order (`Get-VLiteS8RehearsalCommands`):

- without `producerPolicyApproval`, C4's GET-only collection (ruling 10): the foundation's scans, each request and
  response published around its GET, without the foundation's ledger and packet. That is 225 commands. With the
  approval, the foundation ran them before the stop, so the list starts with the probes;
- the safety probes, 50 commands. The targets come from `Get-VLiteS8SafetyProbePlanTargets`, the plan-time twin of
  `Get-VLiteS8SafetyProbeTargets`. Each target gets `IfNoneMatch`, then `IfMatch`. Each probe is the readback before
  (with an app's revisions or a job's executions), the PUT with the kind's one header, and the same reads after it.
  The PUT's body exists only at run time, so it prints as its description: the readback before, less the members
  `Get-VLiteS8SafetyProbeBody` drops;
- the export, 6 commands: the storage token, the listing's first page and a later page by `<marker>`, each listed
  blob's GET by `<blob-name>`, then the listing again;
- cleanup over the whole run, as phase 2's list prints it.

Up to the stop, the rehearsal sends phase 2's run commands through the checkpoint, or through the foundation with the
approval. It never runs a request step, and postflight is its own mode.

`Assert-VLiteS8CommandScope -Rehearsal` checks this list:
- without the switch, no probe PUT passes, and neither do C4's reads without the approval;
- with it, a probe PUT goes only to its type's planned target, the imported registry included, with one of the two
  probe headers and that body;
- the export goes only to the run's `s8-evidence` container.

Plan prints nothing when either list fails its check. The qualify suite runs the probes as the rehearsal does (its
seams over the run's transport, the ledger read back from its file) on phase 2's resources in the fake ARM. It checks
that they choose Plan's targets and send exactly Plan's probe commands, and that the exporter lists exactly Plan's
pages.

## Executed checks

The suite is `deploy/azure-container-apps/ha/s8-rehearsal.test.ps1`. It builds a private root and one run folder per
case under the system temporary directory, and removes them. Its stubs record each seam's call order and arguments.

Results on 2026-12-05:

| Shell | Base suite | Mutants | Comment-only control | Always-planned stub |
| --- | --- | --- | --- | --- |
| PowerShell 7.6.10 | 153 checks passed | R01-R41 killed | R00 survived, 153 checks passed | Failed the suite |
| Windows PowerShell 5.1 | 153 checks passed | R01-R41 killed | R00 survived, 153 checks passed | Failed the suite |

Run the file normally for the base suite. Add `-Mutants` for the in-file find-and-replace mutants, and `-RedFirst` for
the always-planned stub. Each changed module is parsed, then run in a fresh process of the same shell. A mutant must
fail a suite assertion; a crash or setup failure doesn't count as a kill. The ordinal guard (`s8-ordinal.test.ps1`)
reports no violation in the module.

The suite covers:

- every refusal, and that none reaches phase 2 or writes a file;
- the planned stop in both approval states, every unplanned class, and C4's results, findings and refusals;
- a probe stop;
- the window one second short of and at `activeSeconds`, before phase 2, the collection and the probes, with a
  fractional limit;
- cleanup's overrun at and above its allowance;
- no export before the grant, executions that haven't ended, and the phase-1-only stop;
- a cleanup refusal, a malformed export, and the next free and latest complete export folders;
- the real exporter's export over a fake `s8-evidence`, which S3's `Test-VLiteS8ExportResult` admits, as it does the
  newest complete export;
- an unwritable result in both approval states (lane 1, F5), and each condition of the command line's success;
- the senders and the run-actor probe bound to `Rehearsal` and the candidate, and a live sender whose real go check
  refuses before any request (lane 1, F1);
- the plain form's conversions and bounds, and the stop classes and the gate directly.

The mutants weaken each refusal, the window's boundary and checks, the stop classes, the C4 and probe ordering,
the export decision and the run folder it is given, the controller observations, the phase-1-only test, the export
folder and manifest checks, the limits' rounding, the result and probe files, the call counter, the plain form, and the
wiring check's three parts (a replaced seam, phase 2's parameters, and the call itself). R42-R46 weaken lane 3's F1:
the `CANDIDATE` and no-finding conditions, their ordinal comparison, and the reason's result and finding list. R47-R52
weaken lane 1's F5: the persisted condition at either stop, its reason, and the success check's hashes, files and
ordinal comparison. R53-R55 unbind the senders and the run-actor probe from `Rehearsal` and the candidate.

The qualify suite covers the rest at the command line: `-Mode Cleanup` over phase 2's files in the fake ARM, and lane
2's missing, digest-only, partial and substituted exports; the C4 adapter over the real collector and evaluator (a
clean, a refusing and a pending collection); the live go's unit cases, its check, both phase-1 runners, and the
dot-sourced Image case.

## Not done

- S3's cleanup and phase 1's postflight, with `-Mode Cleanup` (ruling 5), aren't on the line yet; see
  [Wiring](#wiring).
- `-Mode Image` doesn't check the wiring yet, so phase 1 could create what cleanup can't yet remove. It can't run
  without a go record, and none exists; the check comes with S3's cleanup.

## Residual trust

The suite proves the orchestration, not Azure's behaviour: phase 2, C4, the probes, the exporter and cleanup are
proven by their own suites. The operator provides the private folder, the attestation, and a trustworthy clock and
transport. Nothing in this module grants `Run`, which keeps `$script:VLiteS8LiveRefusal` until the campaign's go.
