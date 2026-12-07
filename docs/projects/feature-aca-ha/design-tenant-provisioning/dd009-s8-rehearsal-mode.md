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
6. After a planned stop only: the gate for `probes`, the ledger read, then the probes' eligibility (R2b finding 4,
   `New-VLiteS8ProbeEligibility`), issued here only, for phase 2's exact stop message and its verdict: C4's clean
   collection at the checkpoint (at least one scan, no finding), the CANDIDATE foundation at the foundation stop. Its
   refusal is a probe stop. Then the safety probes (ruling 3), under that eligibility and with the window's gate
   before each target (`probe-target-<n>`, lane 1, F6). The runner claims and spends the eligibility, and the module
   withdraws one it didn't spend (`Revoke-VLiteS8ProbeEligibility`). Each probe record is written create-only as
   `safety-probe-<nn>.json` before the probe acts on it.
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
adds `c4`, `probes`, and `probe-target-<n>` before each probe target, through S3's `TargetGate` (the registry is gated too,
though it is never sent a request).

Cleanup is never gated. Its elapsed time is recorded, and `cleanupOverrun` is true when it exceeds
`limits.cleanupSeconds`. Both limits must be numbers above 0; they are rounded down to whole seconds.

## Interface

`Invoke-VLiteS8Rehearsal -Inputs -InputRoot -LocalState -Transport -LedgerPath -BaselinePath
-AttestExclusiveResourceGroup [-Seams] [-Record]`

- `InputRoot` is the manifest's directory. It must be the run's private folder (ruling 11), admitted as its creation
  admits it: it passes `Assert-VLiteS8EvidenceFolderAdmitted` (`s8-evidence-dir.ps1`: a canonical local path, no link
  or `.git` on it or any ancestor, so outside every checkout, and the exact owner-only ACL) and is named by the run ID.
- `LedgerPath`, the one path the operator names for the rehearsal to write, must be a file directly in that folder
  (`Assert-VLiteS8EvidenceFileAdmitted`). The rehearsal then uses the admitted full path. The baseline is phase 1's,
  only read here, and phase 1 admitted it into the same folder (below).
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
7. The ledger isn't a file directly in the run folder: `s8_rehearsal_refused: the ledger is not a file directly in the
   run's private folder (ruling 11)`.
8. The validation's reasons, or a malformed validation result.
9. The go's refusal, then the plan's.
10. The baseline: missing or inside the checkout, not the file the plan binds, or without a round-trip `capturedAtUtc`.
11. `limits.activeSeconds` or `limits.cleanupSeconds` isn't a number above 0.
12. The senders lack a log or an evidence sender.

None of these writes anything into the run folder or reaches phase 2.

`-Mode Image` admits its folder the same way (`Assert-VLiteS8RunFolder`, shared with the rehearsal), after its go and
before any build, file or Azure call. It then requires each path phase 1 writes, the ledger, baseline, receipt and help,
to be a file directly in that folder (`Assert-VLiteS8RunFile`), and refuses `s8_image_refused: the manifest's directory
is not the run's private folder (…)` or `s8_image_refused: the <output> is not a file directly in the run's private
folder (ruling 11)`. The command line takes the manifest's directory from the manifest's own path, so the manifest is
in the folder too, and one folder holds both phases' files (lane 1, F4).

## Wiring

The module calls functions that other slices own:

- QDW's `Invoke-VLiteS8PhaseTwo`, with its `-StepGate`, `-AttestExclusiveResourceGroup` and `-ActorProbe`;
- R2b's `Invoke-VLiteS8SafetyProbes`, `New-VLiteS8SafetyProbeSeams` (with its required `-TargetGate`),
  `New-VLiteS8ProbeEligibility` and `Revoke-VLiteS8ProbeEligibility` (`s8-safety-probes.ps1`, which this module loads);
- S3's `Test-VLiteS8EvidenceExportRequired` and `Invoke-VLiteS8Cleanup` (`s8-cleanup.ps1`, which this module loads);
- the exporter's `Export-VLiteS8Evidence` (`s8-evidence-export.ps1`).

Before anything else after the attestation, `Assert-VLiteS8RehearsalWired` checks two things:

- every seam the caller doesn't replace finds its live functions, and so do the eligibility's two functions, which the
  rehearsal calls itself whatever seams are replaced;
- each of those functions takes the parameters the rehearsal passes it (`$script:VLiteS8RehearsalParameters`):
  phase 2 `-StepGate`, `-AttestExclusiveResourceGroup`, `-AllowNoProducerPolicy`, `-Result` and `-ActorProbe`; the
  probes' runner `-Plan`, `-Ledger`, `-Seams` and `-Eligibility`; their seams `-Transport`, `-Persist` and
  `-TargetGate`; and the eligibility `-Plan`, `-StopMessage` and `-C4`.

Otherwise it refuses `s8_rehearsal_refused: not wired: <names>`, naming each missing function, or
`<function> -<parameter>` for each missing parameter. So a rehearsal never creates what it can't then probe, export or
clean up: probes built before R2b's fix, which would refuse every probe at the planned stop, refuse here instead
(coordinator N3). At the go candidate every part is on the line, so the check passes; it still guards a checkout that
lacks one. The qualify suite removes S3's two functions to show both modes refusing this way, before any file or Azure
call.

`-Mode Image` runs the same two checks, the seam names and then the wiring, right after its attestation, and before
its inputs, its go, any file and any Azure call. Phase 1 creates the run ACR, which only a wired rehearsal or cleanup
then settles, so phase 1 runs only when the rehearsal after it can. No not-wired refusal ever comes after a create, in
either phase. `Invoke-VLiteS8Qualification` passes its `-RehearsalSeams` to both modes; the suite's phase-1 cases
stand in for S3's two functions there, and Image never calls them.

QDW loads this module after the foundation, and `-Mode Rehearsal` runs `Invoke-VLiteS8Rehearsal` through
`Invoke-VLiteS8Qualification`. The command line is:

`qualify-disposable-writer.ps1 -Mode Rehearsal -Manifest <run folder>\<s8-inputs> -Ledger <run folder>\<ledger>
-Baseline <path> -AttestExclusiveResourceGroup`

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
- the safety probes, 56 commands. The targets come from `Get-VLiteS8SafetyProbePlanTargets`, the plan-time twin of
  `Get-VLiteS8SafetyProbeTargets`, less the imported registry: the run never sends it a request, since phase 1's
  process created it and the creation's bytes are not in phase 2's (R2b; its two records read `not sent`). The targets
  come in the runner's order: the table's, with the role assignment last (the coordinator's ruling on call 4,
  `$script:VLiteS8SafetyProbeLast`). Each other target gets `IfNoneMatch`, then `IfMatch`. Each probe is the readback
  before (with an app's revisions or a job's executions), the PUT with the kind's one header, the operation polls a
  2xx would start (the conditional ignored, after which the probing stops), and the same reads after it. The PUT sends
  the bytes of the target's own create, which only the transport that confirmed it holds, so it prints as its
  description: the creation, named by its create's operation (a job's may be a retry's, as the ledger shows);
- the export, 6 commands: the storage token, the listing's first page and a later page by `<marker>`, each listed
  blob's GET by `<blob-name>`, then the listing again;
- cleanup over the whole run, as phase 2's list prints it.

Up to the stop, the rehearsal sends phase 2's run commands through the checkpoint, or through the foundation with the
approval. It never runs a request step, and postflight is its own mode.

`Assert-VLiteS8CommandScope -Rehearsal` checks this list:
- without the switch, no probe PUT passes, and neither do C4's reads without the approval;
- with it, a probe PUT goes only to its type's planned target, never the imported registry, with one of the two probe
  headers and that target's creation as its body;
- the export goes only to the run's `s8-evidence` container.

Plan prints nothing when either list fails its check. The qualify suite runs the probes as the rehearsal does (its
seams over the run's transport, the ledger read back from its file, an eligibility for the checkpoint stop and a gate
per target) on phase 2's resources in the fake ARM. It checks that they choose Plan's targets, gate each once in
order, record the registry not sent, spend the eligibility, and send exactly Plan's probe commands less the operation
polls (its fake answers each PUT 412), and that the exporter lists exactly Plan's pages.

## Executed checks

The suite is `deploy/azure-container-apps/ha/s8-rehearsal.test.ps1`. It builds a private root and one run folder per
case under the system temporary directory, and removes them. Its stubs record each seam's call order and arguments.

Results on 2026-12-05, at batch 72 (`18efc304`):

| Shell | Base suite | Mutants | Comment-only control | Always-planned stub |
| --- | --- | --- | --- | --- |
| PowerShell 7.6.10 | 232 checks passed | R01-R69 killed | R00 survived, 232 checks passed | Failed the suite |
| Windows PowerShell 5.1 | 232 checks passed | R01-R69 killed | R00 survived, 232 checks passed | Failed the suite |

Red-first for lane 1's F4: against the module before it, the suite fails at "refusal: private folder in a checkout",
which the old admission let through.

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
- the probes' eligibility at both planned stops, live when the probes get it and withdrawn after (and after a probe
  stop or a gate stop); its refusals at a planned stop (a foundation that is not CANDIDATE, a clean C4 that scanned
  nothing); none issued at any unplanned stop; a window gate per probe target, and a spent window stopping the probes
  at the next target; and the default Probes seam handing the runner the gate and the eligibility (R2b finding 4,
  lane 1's F6), shadowed and end to end through S3's real runner;
- the wiring check's parameter map for phase 2, the probes and the eligibility (coordinator N3);
- the run folder's admission: a private folder that a checkout holds, or spelled with a trailing separator, and a
  ledger outside the folder or in a folder inside it, each refused before phase 2 with nothing written (lane 1, F4);
- the plain form's conversions and bounds, and the stop classes and the gate directly.

The mutants weaken each refusal, the window's boundary and checks, the stop classes, the C4 and probe ordering,
the export decision and the run folder it is given, the controller observations, the phase-1-only test, the export
folder and manifest checks, the limits' rounding, the result and probe files, the call counter, the plain form, and the
wiring check's three parts (a replaced seam, phase 2's parameters, and the call itself). R42-R46 weaken lane 3's F1:
the `CANDIDATE` and no-finding conditions, their ordinal comparison, and the reason's result and finding list. R47-R52
weaken lane 1's F5: the persisted condition at either stop, its reason, and the success check's hashes, files and
ordinal comparison. R53-R55 unbind the senders and the run-actor probe from `Rehearsal` and the candidate. R56-R63
weaken R2b finding 4's caller and lane 1's F6: the verdict chosen for the stop, the stop message, the per-target gate,
the withdrawal, the default seam's gate and eligibility, the eligibility handed to the probes, and its record. R64-R67
weaken the wiring check (coordinator N3): the eligibility's functions, the runner's `-Eligibility`, the seams'
`-TargetGate`, and the parameter lookup itself. R68 and R69 weaken lane 1's F4: the folder admitted by its ACL alone,
as before, and the ledger not admitted.

The qualify suite covers the rest at the command line: `-Mode Cleanup` over phase 2's files in the fake ARM, and lane
2's missing, digest-only, partial and substituted exports; the C4 adapter over the real collector and evaluator (a
clean, a refusing and a pending collection); the live go's unit cases, its check, both phase-1 runners, and the
dot-sourced Image case.

## Pre-go findings: fixes and pins (batch 72)

The pre-go review's findings (plan 9970fbe1: lane 1, report 58f8d5a7; lane 2, 09df820b; lane 3, 8a84470a) and R2b's
(plan 2b84a589, report df86af61), the change that fixes each, and the checks that fail without it. "QDW" is
`qualify-disposable-writer.test.ps1`; quoted text is the assertion's message. The mutants are listed under
[Executed checks](#executed-checks).

| Finding | Fix | Pinned by |
| --- | --- | --- |
| L1-F1 (High): a dot-sourced Go seam, or a direct phase call, reaches Azure without the go | Each live sender and runner checks the real go on its first request, through `New-VLiteS8LiveGoCheck`: `Assert-VLiteS8LiveGo` reads the executing checkout (clean, its HEAD the candidate), then `Test-VLiteS8Go` for the named mode, this checkout and the real UTC clock. Nothing in it is injectable, a refusal is never kept, and a pass is not repeated. The senders and runners: the ARM sender (`-GoMode`; `-ReadDelete`, GET and DELETE only, for Postflight and Cleanup); the log and evidence senders; phase 1's image runner (the plain runner refuses az); and phase 2's run-actor probe. Phase 2 calls its defaults bare, so only the rehearsal, which binds `Rehearsal` and the candidate, gets a token. | QDW: "The live go (…) read more than it needed before refusing" (eight states); "The live go did not ask the go record for the checkout's HEAD, the mode, this checkout and the real UTC clock"; "The live check kept a refusal, or checked again after a pass"; "The plain runner ran az"; "Phase 1's runner ran az before its go …"; "Phase 1 without a runner did not take the go-checked image runner"; "Phase 2's default senders were not built for the mode and candidate given"; the coordinator's dot-sourced case, "Image with an admitting Go seam reached its live sender's token or a request"; "The live probe asked az before its go …". `s8-arm-transport`: "F1 a read-and-delete sender checked a go, or sent a request"; "F1 a sender whose go refused took its token or sent, or did not check again"; "F1 a passed go was checked again, or the sender did not send after it". `s8-log-channel`: "a refused go reached the token, or was kept as passed"; "a passed go was checked again". `s8-evidence-store`: "sender: a refused go reached the token or the network, or was kept as passed"; "sender: a passed go was checked again, or not before the first request". `s8-rehearsal`: "the senders are built for Rehearsal at the candidate"; "the bound probe asks the go for Rehearsal at the candidate, and no token"; "a rehearsal whose live sender refuses its go returns" |
| L1-F3: `-Mode Image` doesn't check the wiring | Image runs the rehearsal's wiring and seam checks before its inputs, its go and any Azure call | QDW: "Image ran with the rehearsal unwired"; "Image took an unknown rehearsal seam"; "Wired Image refused otherwise" |
| L1-F4: the evidence folder and every output path | Admission runs creation's checks again. Rehearsal and Image admit the manifest's directory through `Assert-VLiteS8RunFolder` (s8-rehearsal.ps1): S5's `Assert-VLiteS8EvidenceFolderAdmitted` (a canonical local path, no link or `.git` on it or any ancestor, the exact owner-only ACL), and named by the run ID. Each path the mode writes must be a file directly in that folder (`Assert-VLiteS8RunFile`, over S5's `Assert-VLiteS8EvidenceFileAdmitted`): the rehearsal's ledger, and Image's ledger, baseline, receipt and help. Each mode then uses the admitted full path. Image admits after its go, before any build, file or Azure call; the manifest is in the folder because the command line takes the folder from its path | `s8-rehearsal`: "refusal: private folder in a checkout" (red-first: the pre-change module admitted it); "refusal: private folder with a trailing separator"; "refusal: ledger outside the run folder"; "refusal: ledger in a folder inside the run folder"; each with "refusal before phase 2" and "nothing written"; "the run folder" (the ledger in it). QDW: "Image with an ordinary folder", "another run's private folder", "a ledger outside the folder", "a ledger in a folder inside it", "a baseline outside the folder", "a receipt outside the folder", "a help file outside the folder" and "no help file", each "did not refuse after its go and before any call or file"; "A refused Image wrote into a run folder"; "-Mode Image did not build" (in a private run folder) |
| L1-F5: a result-write refusal | The stop is unplanned: no C4 collection and no probes, but export and cleanup still run. The command line succeeds only with both persisted hashes | `s8-rehearsal`: "an unwritable result is recorded"; "an unpersisted result makes the checkpoint stop unplanned, with no C4 or probe"; "the reasons say the result is not persisted"; "an unpersisted result makes the foundation stop unplanned"; "a planned, probed, cleaned and persisted rehearsal succeeds", and each failing condition of that success |
| L1-F6: gate granularity | Gates before the quota read (`capacity`), drv's probe start (`probe`), w0's and gw's creates (`w0`, `gw`), and the seed's start after drv's grants' wait (`seed-start`); and one per probe target (`probe-target-<n>`), through S3's required `TargetGate` | QDW: "Phase 2 ran its gates otherwise"; "The <step> gate is not right before its step's first request"; "The seed gates are not either side of drv's grants' wait"; "R2c: the runner did not gate each target once, in the run order". `s8-rehearsal`: "each step and each probe target checked the window"; "a spent window stops the probes at the next target"; "each target checked the window"; "the first target's record stands, and nothing follows the gate"; "the default probes seam passes the gate and the eligibility on" |
| L2-M1: `-Mode Cleanup` is absent | `-Mode Cleanup` runs `Invoke-VLiteS8CleanupCommand`, and through it only S3's `Invoke-VLiteS8Cleanup`, over phase 1's or phase 2's files by the manifest's schema | QDW: "CLI Cleanup refused otherwise"; "CLI Cleanup without a ledger"; "-Mode Cleanup (…) did not refuse first"; "-Mode Cleanup did not settle phase 1's ACR"; "-Mode Cleanup prints otherwise"; "-Mode Cleanup did not settle the run from the export it made" |
| L2-M2: the C4 envelope | Lane 3's F1, below | — |
| L2-M3: `Remove-VLiteS8Run` takes export assertions as truth | Cleanup gets only the exporter's result from the same invocation, or the newest complete export, which S3's core reads in full; no caller or operator passes export flags | QDW: "-Mode Cleanup took …" for a missing export, a digest only, a digest and counts with no export, a partial export, a substituted digest, a substituted manifest, and a failed exporter over a substituted export, each refused before any Azure call with the ledger unchanged; "A refused -Mode Cleanup wrote a local export in place of the required one". `s8-rehearsal`: the real exporter's export, which S3's `Test-VLiteS8ExportResult` admits |
| Lane 2, lower: the export has no aggregate cap | Listed sizes totalling over 1 GiB refuse `total` before any download or write | `s8-evidence-export`: "the whole export is capped at 1 GiB, before any download or write" |
| S3's cleanup Medium (be3f48c2) | S3's core; Plan lists cleanup's re-read of every ledgered resource | S3's suite; QDW: "A planned delete is not readback, DELETE, operation polls, reads until gone, absence, then its re-read"; "R2c: the rehearsal list is not C4's scans, then 56 probe and 6 export commands, then cleanup over the run and its re-read of every ledgered resource" |
| R2b F1-F5 and the coordinator's 2xx residual (review df86af61) | S3's probe fix (`ca5e4277`, fast-forwarded to `f2f1cbd8`; [`dd009-s8-safety.md`](dd009-s8-safety.md), "R2b live-safety fixes" and "Run order"): `ProbePut` takes no bytes and resends only the creation this process's transport confirmed, to its own ID; the readback before must pass cleanup's ownership predicates; any PUT exception is recorded with an unknown outcome and passed on; a role assignment's `answer` needs a real status; any 2xx ends the probing, and the role assignment is probed last (the coordinator's ruling on call 4); the early review's N1, N2 and F1 note. Plan lists the probes as sent, in the run order: no registry, the creation as each PUT's body, a 2xx's operation polls | S3's suites (`s8-safety-probes` and `s8-arm-transport`, with their mutant tables in that section, Q01-Q03 and N01-N12 among them). QDW: "R2c: the probes on the run's resources did not all answer as the fake does" (the registry's records `not sent`, the grant's `answer` last); "R2c: the runner did not gate each target once, in the run order"; "R2c: the probes sent other requests than Plan listed" (Plan's order is the runner's); "R2c: the probes' or the export's listed commands differ"; and the scope cases for a probe of the imported registry, one naming another target's creation and one with the readback's body, each refused `probes beyond` |
| R2b F4's caller: the eligibility | The rehearsal issues the eligibility only on the planned path, for phase 2's exact stop message and its verdict (C4's clean collection, or the CANDIDATE foundation), hands it to the probes, and withdraws whatever the runner didn't spend | `s8-rehearsal`: "the checkpoint stop's eligibility"; "the eligibility is live for the probes and withdrawn after"; "the record names the eligibility's stop"; "the foundation stop's eligibility"; "no eligibility: a foundation that is not CANDIDATE"; "no eligibility: a clean C4 that scanned nothing"; "an unplanned stop issues no eligibility"; "the planned stop issues one, for its own message"; "the eligibility is withdrawn after a probe stop"; "the eligibility is withdrawn after a gate stop". QDW: "R2c: the runner left its eligibility unspent" |
| Coordinator N3: probes unwired at `ca5e4277` | The default Probes seam passes `-TargetGate` and `-Eligibility`; the wiring check requires the eligibility's functions whatever is replaced, and each function's parameters (`$script:VLiteS8RehearsalParameters`) | `s8-rehearsal`: "this module is wired"; "probes built before R2b refuse"; "a replaced Probes seam needs neither"; "the eligibility is the rehearsal's own call, checked whatever is replaced"; through the default seam and S3's real runner, "the default seam reaches the real runner, which takes the eligibility and sends nothing", "the real runner gates the target with the rehearsal's gate" and "no eligibility outlives a rehearsal" |
| L3-F1 (High): the C4 envelope | The adapter keeps `Test-VLiteS8C4`'s evaluation and iterates its findings; the stop is planned only for `CANDIDATE` with no finding; `REFUSED` and `INCOMPLETE` are recorded with their codes | QDW, with the real collector and evaluator: "F1: the clean checkpoint stop's collection is not CANDIDATE without a finding"; "F1: a job no plan admitted is not REFUSED for it alone"; "F1: a refused scan is not INCOMPLETE for it alone". `s8-rehearsal`: "a C4 finding is unplanned"; "the result and the finding codes are the reason"; "the record keeps the result and the codes" |
| L3-F2: literal credential env | S7a's allowlist (`809ef8b1`): a body's env is exactly `templates.ps1`'s for its role | S7a's QDW block |
| L3-N1 (High, batch 72b): a body admits fields and values `templates.ps1` never generates, such as an init container with a literal credential, a probe header or any other field | S7a's shape gate (`Assert-VLiteS8BodyShape`): every object level holds only `templates.ps1`'s fields for its role, every value is its derivation or a number in its bounds, and w0's and gw's args are its own, word for word ([`dd009-s8-readiness.md`](dd009-s8-readiness.md) section 1, Bodies) | QDW: "Shape case '…' refused for the wrong reason" and "… echoed the synthetic value" (107 cases); "Expected …, got …" for a field added at each path of the gate's tables, and "The walker refused the fixture's gw (or drv) body"; "Shape acceptance '…' refused"; "templates.ps1's New-VLiteHaAppTemplate (and New-VLiteHaWorkerJobTemplate) generates other fields than the gate admits"; on pwsh, "templates.ps1's <role> body, with S8's substitutions, is not the fixture's" and "Admission refused templates.ps1's own bodies"; "ValidateInputs (and Plan) admitted a body with an init container"; "Phase 2's result carries the refused init container" |
| The batch 72b review of L3-N1 (NOT CLEAR; coordinator ruling, 2026-12-07; before go-2): F1 (High), a field named like a template field plus U+00AD, U+200D, U+2060, U+FEFF, U+0000 or (pwsh) U+200B is admitted, because PowerShell's comparison operators compare by culture; F2 (Medium), an exact value in a one-element list or with an invisible payload is admitted; F3 (Low), the decimal cast's and the JSON parser's errors repeat the value | S7a, batch 73: field sets matched with `Array.IndexOf` and exact values with `String.Equals` (`Test-VLiteS8Text`); every field name and text value printable ASCII (0x20-0x7E, `Test-VLiteS8PrintableAscii`), refused with a fixed message after the top-level checks; the vCPU range checked before the cast; a fixed `bodies.<role> is not valid JSON` | QDW: "Review: bodies.<role> admitted a top-level field named location with U+…"; "Review case '…' refused for the wrong reason" and "… echoed the synthetic value", for the walker and the whole gate at every path of both tables with each character, the vCPU values, and 38 admission cases; "The gate refused the fixture's <role> body when called directly" |
| The writer witness's capacity file | S2's `55aeefd2`, in HA batch 71 | S2's drift guard and product tests |
| W1b listing (coordinator ruling, 2026-12-05) | Run's start check calls `Assert-VLiteS8CapacityListed` | QDW: "Run did not check the W1b listing"; "A mode other than Run, or invalid inputs, checked the W1b listing"; "Run checked the W1b listing otherwise"; "Run's start check lost the W1b listing's refusal" |
| Batch 72's merge of S3's run order: Plan's probe listing | `cc223e4f` wrapped `Get-VLiteS8SafetyProbePlanTargets`, which returns its list with a comma, in `@()`. One element then held all seven targets, so `-Mode Plan` and the rehearsal's command list refused valid inputs. `85261e84` takes the list as returned and orders it as the runner does | QDW: "Plan refused valid inputs" (red at `cc223e4f` on both shells, with "not an exact S8 resource ID"); "R2c: the probes sent other requests than Plan listed" (a Plan in the table's order) |
| A suite case running the real Azure CLI (found by a batch-72 mutant) | With the cleanup exporter dropped, the e3 `-Mode Cleanup` case ran the live exporter, whose `az` asked the signed-in profile for a storage token. `ad31a960` runs the whole qualify suite with an empty Azure CLI profile and no CLI telemetry | QDW: "A case ran the Azure CLI" (its last check: its own empty profile and the command line cases' are still empty, since `az` writes its profile files on any run) |

## Not done

- `-Mode Cleanup` doesn't admit its folder: S3's core checks its evidence directory (present, outside this checkout,
  no link) but not the owner-only ACL or other checkouts, and the local export inherits the folder's ACL. The fix is
  one `Assert-VLiteS8RunFolder` call in `Invoke-VLiteS8CleanupCommand`, plus moving the qualify suite's two cleanup
  fixtures into private run folders. It is outside lane 1's F4, which named Rehearsal and Image.

## Residual trust

The suite proves the orchestration, not Azure's behaviour: phase 2, C4, the probes, the exporter and cleanup are
proven by their own suites. The operator provides the private folder, the attestation, and a trustworthy clock and
transport. Nothing in this module grants `Run`, which keeps `$script:VLiteS8LiveRefusal` until the campaign's go.
