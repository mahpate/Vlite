# DD-009 S8 cleanup and phase 1's postflight

Implements the coordinator's rehearsal rulings 5, 12 and 13, and the evidence folder of ruling 11, in
`deploy/azure-container-apps/ha/s8-cleanup.ps1`. Its core functions are what the CI child's command line and R2a's
`-Mode Rehearsal` call:
- **`Invoke-VLiteS8Cleanup`** settles a stopped run from whichever ledger exists, phase 1's or phase 2's;
- **`Test-VLiteS8EvidenceExportRequired`** tells the caller whether cleanup takes the exporter's export, so the
  caller exports exactly when cleanup requires it;
- **`Test-VLiteS8ImagePostflight`** checks the group after a stop before phase 2.

Everything comes from files and fresh ARM reads, never from a live session's memory. Protocol section 4, "Cleanup and
exact postflight", sets the rules: teardown only after the evidence is exported, the exact test processes stopped,
in-flight and Unknown operations resolved, handles closed and pins settled. Teardown never runs while a delayed setup
operation can still materialize, and postflight is an independent read-only session.

**Base and history.** The base is `fa2dd8b9` on `mahpate-ha-ci-wip-bhw`: N5 `5afd4622` plus HA `4d401639`. This
commit supersedes `db724a5e` on `mahpate-ha-s3-cleanup`. That version had mode-style functions with an exporter
callback and three operator attestations, which the CI child replaced with this core API. On
`mahpate-ha-s3-cleanup`, a merge of this commit over `db724a5e` takes this commit's files, so the branch moves forward
without a force push. None of `db724a5e`'s files is used.

**The live-safety review** of `db724a5e` (pool plan `166cd8f9`, report `b4852094`) found one MEDIUM defect, which
this commit fixes ("The live-safety review's finding").

**Who wires what.** The CI child wires the core into `qualify-disposable-writer.ps1` (QDW):
- `-Mode Cleanup`, phase 1's `-Mode Postflight` and their command-line parameters;
- the live transports, the export, and R2a's call;
- W1a, once QDW loads this module.

This commit adds the module, its suite, this doc, and the suite in ci.yml's Windows PowerShell 5.1 list. The module
loads QDW when QDW isn't loaded (the pattern of `s8-foundation.ps1`). It uses QDW's plan, ledger, baseline, transport,
resolution and removal functions unchanged.

## Functions

**`Invoke-VLiteS8Cleanup`** is cleanup. Its parameters:
- `Plan`: the plan the run's files are bound to, phase 1's (`New-VLiteS8ImagePlan`) or phase 2's
  (`New-VLiteS8Plan`).
  - It is built without the input window and the checkout check, which hold only inside the input window.
  - The phase is the plan's shape: phase 1's has `phase = 'image'` and no run actor; phase 2's has no `phase`, a run
    actor and its limits. Anything else refuses `plan`.
- `LedgerPath` and `BaselinePath`: that phase's ledger and phase 1's baseline. Both must be outside the checkout
  (`Assert-VLiteS8ExternalPath`) and bound to the plan (`Read-VLiteS8Ledger`, `Read-VLiteS8BaselineFile`).
- `Transport`: an ARM transport over the plan's exact IDs.
- `EvidenceDirectory`: the run's private evidence folder (ruling 11), the run folder. It must be an existing
  directory, outside the checkout, with no link on its path. The export is in it, or goes in it.
- `Export`: `$null`, or the exporter's result (see "The export").
- `ReceiptPath`: phase 1's receipt, when it wrote one. Phase 1 only.
- `AttestAbsent`: operation IDs (see "Creates left open").
- `ProcessesStopped` and `HandlesClosed`: switches, the caller's observations. Each refuses when absent.
- `Clock`: the time source for the allowance; UTC now by default.

It throws its refusal, or returns an ordered dictionary:
- `phase` (`image` or `run`), `runId` and `planSha256`;
- `export`: `kind` (`exporter` or `local`), `manifestPath` and `manifestSha256`;
- `preconditions`: what it gave `Remove-VLiteS8Run` (below);
- `resolved`: `confirmed`, `settledAbsent` (the `Planned` creates that read absent), and `attestedAbsent` (the
  attested operation IDs);
- `records`: the ledger's record count;
- `removed`: the resource IDs whose delete this cleanup confirmed, in the order confirmed, which is the DELETE order.
  - A delete an earlier cleanup left in flight counts once it is reconciled, with no second DELETE.
  - A create settled `Absent` and an attested absence are not deletes.
- `allowanceSeconds`, `elapsedSeconds` and `withinAllowance` (see "The allowance").

**`Test-VLiteS8EvidenceExportRequired -Plan -Ledger -EvidenceDirectory`** returns whether cleanup takes the exporter's
export (`-Export`) rather than its local export.
- `-Ledger` is the ledger's path, read as cleanup reads it, or its records (`Read-VLiteS8Ledger`).
- `-EvidenceDirectory` is the same folder cleanup gets. Without it the rule refuses `evidence-directory (missing)`;
  "The rule" below says why.

**`Test-VLiteS8ImagePostflight -Plan -LedgerPath -BaselinePath [-ReceiptPath] -Transport [-Counter]`** is phase 1's
postflight.
- It only reads, as QDW's `Invoke-VLiteS8PostflightMode` does: `Test-VLiteS8Postflight` over phase 1's plan, through
  `New-VLiteS8ReadOnlyTransport`. `-Counter` counts the reads it passes.
- A receipt is optional, since phase 1 can stop before writing it. When given, it must bind as it does for cleanup.
- Phase 1's plan names no run actor, and its ledger holds only the registry, which binds no principal. So
  `Test-VLiteS8Postflight` reads no principal's assignments, and the baseline's zero role assignments at or under the
  group still hold.
- It returns `Test-VLiteS8Postflight`'s counts (`managedGroups`, `resources`, `roleAssignments`, `tagged`) and throws
  its refusal. Phase 2's plan refuses `plan`, since phase 2's postflight is QDW's `-Mode Postflight`.

**The wrappers**, `Invoke-VLiteS8CleanupMode` and `Invoke-VLiteS8ImagePostflightMode`, call the core over the inputs
(`-Inputs`, `-InputRoot`).
- They take exactly one of an injected `-Transport` or `-Send`. `-Send` is an ARM sender, and `New-VLiteS8PlanTransport`
  builds the transport over it from the plan's exact IDs. Phase 1's plan names no run actor, so
  `New-VLiteS8LiveTransport` cannot build it.
- They return `-Mode Postflight`'s shape: `status` (`S8_CLEANUP_DONE`, `S8_POSTFLIGHT_CLEAN` or `S8_REFUSED`),
  `qualification` (`INCOMPLETE`), `azureCalls`, `reasons`, and `cleanup` or `postflight`.
- The command line calls the core directly, so they stay test-facing.

## How R2a calls it

R2a (`s8-rehearsal.ps1`) cleans up in process at a planned stop. This is the CI child's call, with the rule given the
run folder too:

```powershell
$records = Read-VLiteS8Ledger $LedgerPath $plan
$export = $null
if (Test-VLiteS8EvidenceExportRequired -Plan $plan -Ledger $records -EvidenceDirectory $runFolder) {
    $export = $exporterResult    # Export-VLiteS8Evidence into <run folder>\export-<k>, plus folder = 'export-<k>'
}
Invoke-VLiteS8Cleanup -Plan $plan -LedgerPath $LedgerPath -BaselinePath $BaselinePath -Transport $transport `
    -Export $export -EvidenceDirectory $runFolder -ProcessesStopped:$b -HandlesClosed:$b
```

- `$b` holds only once phase 2 has unwound and every ledgered `executionStatus` is null or ended
  (`$script:VLiteS8ArmExecutionEnded`). Otherwise cleanup refuses `attestation`, and the operator settles the run with
  `-Mode Cleanup`.
- R2a never passes `-AttestAbsent`: that is the operator's call.

## Command lines, by stop

Each line is a new process over files. The CI child owns the command line:
- its parameter names;
- the live transport, over the plan's owned IDs;
- the export, made exactly when `Test-VLiteS8EvidenceExportRequired` holds over the run folder: a fresh
  `Export-VLiteS8Evidence` into the next free `<run folder>\export-<k>`, or the newest complete export there once the
  run actor's grant is gone (the container list's 403, matched exactly; any other export failure refuses, with the run
  left up: T2-1, batch 73).

`<run folder>` is ruling 11's: a private directory on Q:, outside every checkout, one per run ID. `-Mode Cleanup` admits
it first (`Assert-VLiteS8RunFolder`), as Image and the rehearsal admit theirs.

| Stop | Cleanup | Postflight |
|---|---|---|
| Phase 1 only: `Image` stopped, or ended before phase 2 | `-Mode Cleanup -Manifest <s8-image-inputs.json> -Ledger <phase-1 ledger> -Baseline <baseline.json> [-Receipt <receipt.json>] -ProcessesStopped -HandlesClosed [-AttestAbsent <op>,...]`. Phase 1 never needs the exporter. | `-Mode Postflight -Manifest <s8-image-inputs.json> -Ledger <phase-1 ledger> -Baseline <baseline.json> [-Receipt <receipt.json>]`, which is `Test-VLiteS8ImagePostflight`. |
| Phase 2, planned: `Rehearsal` at its stop | R2a's in-process call above. If it refuses, the unplanned line below. | The unplanned line below. |
| Phase 2, unplanned: `Rehearsal` or `Run` stopped early, crashed or was killed | `-Mode Cleanup -Manifest <s8-inputs.json> -Ledger <phase-2 ledger> -Baseline <baseline.json> -ProcessesStopped -HandlesClosed [-AttestAbsent <op>,...]` | `-Mode Postflight -Manifest <s8-inputs.json> -Ledger <phase-2 ledger> -Baseline <baseline.json>`, which is QDW's `Invoke-VLiteS8PostflightMode`. |

- **Which ledger:** phase 2's, once it holds a record. Its first record is the registry's import. Before that,
  phase 1's.
  - A phase-1 cleanup after phase 2 started refuses at the inventory, with no ARM write (`foreign cleanup resource
    left untouched`), since phase 2's resources aren't in phase 1's ledger.
  - The local exports are per phase, so such an attempt never blocks phase 2's cleanup.
- **The observations:**
  - `-ProcessesStopped` once every process of the run has exited: the `Image`, `Rehearsal` or `Run` process and any
    driver step it started, with no execution of the run's jobs running;
  - `-HandlesClosed` once no other process holds the run's files open: its ledger, baseline, receipt and evidence
    folder.

  Together they guarantee what the local export relies on: nothing else writes the ledger while cleanup reads and
  appends to it.
- **A rerun:**
  - A rerun of a cleanup continues it: settled records stay settled, and an interrupted delete is reconciled (F4).
    Every `Absent` record is read again, so a create settled `Absent` that has appeared since refuses rather than
    passing as done.
  - Give the same receipt, or none, on every rerun: the local export keeps what the first cleanup was given.
  - A rerun of the campaign takes a new run ID (ruling 13).

## The order, and what each precondition comes from

`Invoke-VLiteS8Cleanup` goes in this order. A refusal stops it where it is:
1. the plan's phase;
2. the two observations, each refused when absent;
3. the pins, derived from the plan;
4. the transport;
5. the evidence folder: given, an existing directory, outside the checkout, with no link on its path;
6. the ledger, read once (its bytes and its records), and `-AttestAbsent` checked against it;
7. the baseline, read once;
8. phase 1's receipt, when given;
9. the export, with no Azure call;
10. each create the run left open, resolved: the first ARM calls;
11. `Remove-VLiteS8Run`: the inventory check, then each delete by rank, reconciling an interrupted delete first (F4);
12. every `Absent` record read again by one exact GET, refused if present (`Assert-VLiteS8CleanupAbsences`).

Nothing before step 9 writes a file, and nothing before step 10 calls ARM.

| `Remove-VLiteS8Run`'s precondition | Its source |
|---|---|
| `planSha256` | The plan given. |
| `evidenceExported` | `true` once step 9 passes, and never otherwise. |
| `evidenceManifestSha256` | The SHA-256 of the export's `manifest.json`, re-hashed from its bytes. |
| `processesStopped` | `-ProcessesStopped`. |
| `handlesClosed` | `-HandlesClosed`. |
| `pinsSettled` | Derived: the plan has no reader resource or grant (`Test-VLiteS8CleanupPinsSettled`). |
| `operationsSettled` | The resolved ledger: every record `Confirmed` or `Absent`, none foreign (`Test-VLiteS8CleanupSettled`). |

**Why `pinsSettled` is derived.** A pin is a reader's write: the product keeps reader pins in `s8-authority`.
- Decision 32 took the reader out of the identity and app roles and out of the grant matrix, so nothing in the run can
  hold a pin. A plan with a reader resource or grant refuses `pins`.
- A reference to the run in a retained shared store is `Remove-VLiteS8Run`'s to refuse. Its inventory check refuses
  any route or shared reference (`cleanup routes/pins/shared references unsettled`).

**The observations** are the protocol's trusted controller observations, never a `WriterFenceProof` or
`ActuatorStopped` (readiness, "Cleanup and postflight"). The module passes each to `Remove-VLiteS8Run` unchanged.

**Jobs a stop left behind** are ledgered creates like any other. That covers a driver step's job (N5's
`vha-s8-<run>-drv-control`, like the seed's and the binding's) and a request step's job.
- Each step creates, starts and deletes its own job, so only a stop mid-step leaves one.
- Cleanup resolves it if it is open, then deletes it at its rank: after the grants, before the identities.
- A job whose ledger shows an execution still running is deleted only on the caller's `-ProcessesStopped`. R2a gives
  that only once every recorded execution has ended.
- Cleanup does not capture a job create's terminal body.

## The export

Step 9 stands for `evidenceExported` and `evidenceManifestSha256`.

**The rule** (`Test-VLiteS8EvidenceExportRequired`). The run writes evidence only to phase 2's `s8-evidence`
container, through the run actor's grant on it.
- That is the container's only write grant (the grant matrix, pinned by the producer-policy test).
- Phase 2's first evidence write follows its provisioning. There, that grant reads back `Confirmed`, and its ledger
  record notes how its ownership was proved: `systemData` or `markers-only`.

So, in order:
1. Phase 1 creates no storage, so it never needs the exporter.
2. A local export of this phase already in the evidence folder decides it: no exporter.
3. Phase 2's plan must have exactly one run actor grant, or the rule refuses `plan`.
4. The exporter's export is required once the ledger's record of that grant shows a proved readback. Otherwise the
   local export stands.

**Why the rule reads the evidence folder.** Cleanup writes its local export only when the rule is false, before it
resolves anything.
- A later resolution can read that grant back proved. That doesn't make the container hold evidence: a run that
  stopped with the grant's create `Unknown` never wrote through it, since the run's evidence writes follow that
  readback.
- The local export already in the folder keeps the answer false for every rerun.
- By the ledger alone, the rerun's answer would flip to true. Cleanup, keeping its local export, would then refuse
  every rerun `export-unexpected`.

So the caller asks the rule over the same folder it gives cleanup.

**When the rule holds**, `-Export` is the exporter's own result (`Export-VLiteS8Evidence`): exactly `manifestPath`,
`manifestSha256`, `blobs`, `bytes` and `classes`. It may also name `folder`, the folder the caller had the exporter
write into, as a name under the evidence folder (`export-<k>`) or as a full path. Cleanup checks it rather than taking
the exporter's word:
- `manifestPath` is an export's `s8-evidence-export\manifest.json`, under the evidence folder or in it, never in a
  sibling folder whose name merely starts with the same characters;
- `folder`, when given, is the folder holding that `s8-evidence-export`;
- `manifest.json` is there, since a partial export is never export evidence, and there is no link on the export's
  path;
- its directory is checked as a whole (below);
- `manifestSha256` is its manifest's SHA-256, and the counts are its manifest's.

Without `-Export`, cleanup refuses `export-missing`. When the rule doesn't hold, a given `-Export` refuses
`export-unexpected`. A `$null` `-Export` counts as no export.

**The exporter's directory** (`Export-VLiteS8Evidence` at `d59fedab`, `vlite.s8-evidence-export/1`) must pass all of
these:
- the manifest is canonical JSON. C4's canonical form is QDW's plus a profile check, so the exporter's bytes read
  identically;
- it has exactly the exporter's members, and its account, container and prefix are the run's evidence target
  (`Get-VLiteS8EvidenceTarget`);
- each blob entry has exactly the exporter's members, and the entries are in ordinal order, each once;
- each name is in the exporter's grammar, and its class is the exporter's for that name;
- a content object is named by its own SHA-256;
- each listed file is under `blobs/` with its listed length and SHA-256;
- the counts match its blobs;
- nothing else is there, and nothing in it is a link.

**The local export** is `<run folder>\s8-local-export-<phase>\`. It holds `ledger.jsonl`, `baseline.json`,
`receipt.json` (phase 1, when given) and `manifest.json`:
- The files are the bytes cleanup first read.
- The manifest is canonical `vlite.s8-local-export/1`: `{schema, phase, runId, planSha256, files: [{name,
  byte_length, sha256}]}`, in the order ledger, baseline, receipt.
- It is written create-only into a `.partial-<guid>` directory, then made whole by one rename. A crash leaves only
  the partial directory, which nothing reads.
- On Windows, a scanner can hold a just-written file for a moment, and a directory holding an open file can't be
  renamed. So a rename refused for access or I/O is retried, up to 50 tries in all, 100 ms apart
  (`Move-VLiteS8LocalExport`).
  - Any other failure, or the last refusal, stops cleanup with its error, before any ARM call.
  - A rename happens whole or not at all, and a rerun writes a new partial directory.
- A rerun checks the existing export instead of writing one:
  - exactly those files and no link;
  - the manifest canonical, for this phase, run and plan;
  - each file its listed bytes;
  - the baseline and receipt the ones given now;
  - its ledger a prefix of the ledger now, which cleanup only appends to.

## Creates left open, and `-AttestAbsent`

Step 10 settles each create the run left `Planned`, `Dispatched` or `Unknown` before `Remove-VLiteS8Run`, which takes
only `Confirmed` and `Absent` records:
- A foreign record refuses: it is never adopted or deleted.
- A record whose delete was already started refuses: it is reconciled by hand. An interrupted delete keeps its record
  `Confirmed`, so it isn't one of these.
- Otherwise there is one exact GET, which waits out the create's saved operation first (`reconcile`, `settle`):
  - **Present:** `Resolve-VLiteS8Operation`, which must end `Confirmed`.
    - Its readback skips the operation already waited out. So a create whose operation failed but whose resource is
      there (a Container App left Failed) is judged by its readback and deleted.
    - Any other result refuses: `<op> reads <result>`. An example is a resource that vanished between the two reads.
  - **Absent:** it settles `Absent`, with the hash of the observation, only when:
    - no PUT left the process: `Planned`, since `Dispatched` is flushed before the PUT;
    - or the operator attests it.

    Otherwise cleanup refuses `unresolved`. The saved operation's outcome settles nothing: with `reconcile`, the
    transport reports `Failed` both for a failed operation and for any 4xx poll but 408 and 429, such as an operation
    the provider no longer knows (404 `OperationNotFound`) or a forbidden poll (403).

**Why the attestation.** A `Dispatched` or `Unknown` create that reads absent may still be a delayed create.
- Neither a bare 404 nor a failed or unanswered operation can exclude one, and protocol section 4 forbids cleanup
  "while a delayed setup operation can still materialize". Settling it would leave a billed resource that the ledger
  calls absent.
- The refusal names the next step: check ARM's activity log for the resource, and once no create of it took effect,
  rerun with `-AttestAbsent <op>`.
- Each name must be the operation ID of a `Dispatched` or `Unknown` create in this ledger whose delete hasn't
  started, named once. This is checked before any ARM call.
- An attested create that reads present is resolved as above, never settled by the attestation.

**Absent records, read again** (step 12). After `Remove-VLiteS8Run`, every `Absent` record is read by one exact GET,
whether a confirmed delete or a settled create made it `Absent`. A present one refuses `unresolved`
(`<op> was settled Absent but reads present`).
- `Remove-VLiteS8Run` skips `Absent` records, and its inventory admits any ID in the ledger. Without this read, a
  create settled `Absent` that materialized later would pass a rerun as `S8_CLEANUP_DONE` over a billed resource, and
  only the independent postflight would catch it.
- The GET waits out a create or delete still in progress (`settle`) and polls no saved operation.
- It costs one call per record: a rerun of phase 2's full cleanup makes 22 calls (the inventory and 21 reads), and
  phase 1's 2.

## The live-safety review's finding

The review of `db724a5e` found that cleanup took the transport's reconciled `Failed` as proof that a `Dispatched` or
`Unknown` create never took effect, and settled it `Absent` with no attestation.
- The transport's failure tolerance is for delete reconciliation: its `Failed` includes any 4xx poll but 408 and 429
  (`s8-arm-transport.ps1`, `Wait-VLiteS8ArmOperation`). The delete path refuses `Failed` plus absent as ambiguous
  (QDW, `Remove-VLiteS8LedgeredResource`); the create path reversed that and settled.
- So a create that could still materialize settled `Absent`, and a rerun then printed `S8_CLEANUP_DONE` over it.

The fix, in this module only:
1. An absent `Dispatched` or `Unknown` create settles only on `-AttestAbsent`, whatever its operation reported.
   `settledAbsent` counts `Planned` records only. Reconciliation stays on, so a terminal operation doesn't throw, and
   the GET decides.
2. Step 12 reads every `Absent` record again after the deletes.

Its cases are in the suite: an operation that failed, or whose poll answers 404 or 403, with the resource absent,
refuses without the attestation and settles with it; `Planned` plus absent still settles; and a resource that appears
after an attested settlement makes the rerun refuse, never done.

## The allowance

Ruling 12 gives cleanup 2 h:
- `allowanceSeconds` is phase 2's `limits.cleanupSeconds` from its inputs, in any form `New-VLiteS8Plan` admits: a
  positive finite int, long, decimal or double. Otherwise it is 7200.
- `elapsedSeconds` is the whole seconds from cleanup's start to its end, by `Clock`.
- `withinAllowance` compares the exact elapsed time with the allowance, inclusive. A fraction of a second past the
  allowance is past it, even when the whole seconds are not.

The allowance is recorded, never enforced, because stopping a cleanup would leave billed resources. Each ARM poll keeps
the transport's own deadline, and a cleanup that stops is rerun.

## Refusals

The module's refusals are `s8_cleanup_refused: <code> (<detail>)`:
- `plan`:
  - `not a plan`;
  - `neither phase 1's plan (New-VLiteS8ImagePlan) nor phase 2's (New-VLiteS8Plan)`;
  - `phase 2's plan has no single run actor grant`;
  - `phase 1's postflight takes phase 1's plan; phase 2's is -Mode Postflight`.
- `inputs` (the wrappers):
  - `not a JSON object`;
  - `neither s8-image-inputs nor s8-inputs`;
  - `s8-image-inputs version 1 with exactly its fields`.
- `attestation`:
  - `<names>: each is given only once it is checked`, naming `processesStopped`, `handlesClosed` or both;
  - `-AttestAbsent <op> names no Dispatched or Unknown create of this ledger, once`.
- `pins`: `the plan has a reader, whose pins cleanup cannot settle; decision 32 plans none`.
- `transport`:
  - `no Azure transport`;
  - `no Azure transport for phase 1's postflight`;
  - the wrappers: `both -Transport and -Send`, `neither -Transport nor -Send`.
- `evidence-directory`: `missing`; `inside the checkout`; `not an existing directory`; `a link on its path`.
- `receipt`:
  - `phase 2 reads its receipt from its inputs`;
  - `not the canonical bytes of an image receipt`;
  - `its <field> is not this run's`, for `schema`, `runId`, `candidateSha`, `registryId`, `phase1PlanSha256` and
    `baselineSha256`;
  - `it binds another registry create`: its registry operation, body hash or tags are not the ledger's registry
    record's.
- `export-missing`: `the run actor's evidence grant read back, so s8-evidence may hold evidence: export it into the
  evidence folder first (Export-VLiteS8Evidence) and pass its result as -Export`.
- `export-unexpected`: `nothing could have written s8-evidence, so the local export stands for it: -Export is passed
  only when Test-VLiteS8EvidenceExportRequired holds`.
- `export-result`:
  - `not the exporter's result: exactly manifestPath, manifestSha256, blobs, bytes and classes, and optionally
    folder`;
  - `its manifestPath is not an export's s8-evidence-export\manifest.json`;
  - `its export is outside the run's evidence folder`;
  - `its folder is not the one its export is in`;
  - `a link on its path`;
  - `its manifestSha256 is not its manifest's`;
  - `its counts are not its manifest's`.
- `export-manifest`:
  - `no manifest.json: a partial export is never export evidence`;
  - `a link in the export`;
  - `not the canonical bytes of the exporter's manifest`;
  - `not vlite.s8-evidence-export/1`;
  - `another evidence target's <account, container or prefix>`;
  - `blobs is not a list`;
  - `a blob entry is not the exporter's`;
  - `blob name <name>`;
  - `blob names are not in ordinal order, each once`;
  - `blob <name> is not class <class>`;
  - `blob <name> length or SHA-256`;
  - `content object <name> is not its own hash`;
  - `blob <name> is missing`;
  - `blob <name> is not its listed bytes`;
  - `its counts do not match its blobs`;
  - `an unlisted file <path>`.
- `local-export`:
  - `a link in the export`;
  - `not exactly <files>`;
  - `not the canonical bytes of a local export manifest`;
  - `another phase, run or plan`;
  - `its files are not the ledger, baseline and receipt`;
  - `<file> is not its listed bytes`;
  - `its ledger is not a prefix of the ledger`;
  - `its <file> is not the one given now`.
- `foreign`:
  - `<op>: a foreign or conflicting operation is never adopted or deleted; reconcile it by hand`;
  - `<op>: another resource's readback`.
- `unresolved`:
  - `<op> is <result> with its delete <state>; reconcile it by hand`;
  - `<op> is <result> and reads absent, but nothing shows its create never took effect: a bare 404 cannot exclude a
    delayed create. Once ARM's activity log shows no create of it took effect, rerun with -AttestAbsent <op>`;
  - `<op> reads <result>`;
  - `<op> was settled Absent but reads present` (step 12).

QDW's own refusals pass through unchanged. Among them:
- the plan's and the ledger's (`plan subscription/RG mismatch`, `ledger line <n> is bound to another plan`);
- the external path checks;
- `Resolve-VLiteS8Operation`'s;
- `Remove-VLiteS8Run`'s: `foreign cleanup resource left untouched`, `foreign/malformed cleanup grant left untouched`,
  the baseline and drift checks, and `cleanup routes/pins/shared references unsettled`.

## Postflight's counts

Both postflights end at the protocol's end state (section 4) and the readiness doc's:
`postflight={"managedGroups":1,"resources":7,"roleAssignments":0,"tagged":0}`. That is the seven originals, no
measurement tag, the one baseline `ME_` group, and no role assignment at or under the group. Phase 1's postflight runs
over its own plan, and phase 2's over phase 2's.

## Judgment calls

The CI child accepted the first four.
- **`-Export` is the exporter's result, checked as a whole.** Cleanup re-hashes the manifest and checks the
  directory, its counts and its evidence target. It never takes the result's hash on the exporter's word.
- **The export is required only once the run actor's grant read back proved.** Otherwise a create-only local export
  of the ledger, baseline and receipt stands for it. That is what the brief asked to define for a phase-1-only stop,
  and it also covers phase 2 stopped before that grant.
- **`processesStopped` and `handlesClosed` are the caller's observations**, as switches. `pinsSettled` is derived
  from the plan (above).
- **`-ReceiptPath` and `-AttestAbsent` stay.** The receipt is optional for phase 1, because phase 1 can stop before
  writing it, but when given it must bind the plan, the baseline and the registry create in the ledger.
  `-AttestAbsent` settles an absent `Dispatched` or `Unknown` create only on the operator's word. The module never
  infers that from a 404, from its operation's outcome, or from time.
- **The rule takes the evidence folder** ("Why the rule reads the evidence folder"). R2a's call adds
  `-EvidenceDirectory $runFolder`.
- **`-Export` may name its `folder`**, R2a's key. It is checked, never trusted: it must be where the export is.
- **A failed create that is present** is judged by its readback and deleted, never refused on its operation polled
  again.
- **The allowance** is reported, never enforced (above).
- **The local export's rename is retried** on an access or I/O refusal only, a bounded number of times.
  - Before the retry, one Windows PowerShell 5.1 run of this suite failed one case there: `Access to the path
    '...partial-...' is denied`. Every handle of ours was closed (`Write-VLiteS8NewFile` disposes its stream), and
    Microsoft Defender's service was running, the likely holder.
  - On the operator's Windows machine the same refusal would only stop cleanup before any ARM call. The retry lets
    the rename go through, and keeps such a refusal out of the suite's results.
  - The pause is a tuning value and is not mutated.
- **The evidence folder** must be outside this checkout and free of links. Its Q: location and owner-only ACL (ruling
  11) are the operator's, not checked here.

## Executed offline evidence (2026-12-05)

Pwsh 7.6.10 and Windows PowerShell 5.1.26100.9711, on `fa2dd8b9` (`mahpate-ha-ci-wip-bhw`), with this commit's module
(blob `c9c93b28`) and suite (blob `61db2e5a`).

**`s8-cleanup.test.ps1`** runs offline over the fake ARM (`s8-arm-fake.test-helper.ps1`) and QDW's real plan, ledger,
transport, resolution and removal: 20 cases and 339 checks, on both shells.
- In the worktree (CRLF), both shells at once: 298 s.
- In an export of the index (LF): 227 s on pwsh 7 and 447 s on 5.1, while the mutants ran.

Every case stands alone in its own fake ARM and folder. The cases:
- **Phase 1:**
  - cleanup after the registry create:
    - the result's fields, the local export and the preconditions;
    - one DELETE;
    - a postflight at 7/0/1/0;
    - a rerun that keeps the export, in 2 calls: the inventory, and the registry's `Absent` record read again;
  - with its receipt;
  - three receipts that are not this run's, each refused before Azure by cleanup and by postflight: another baseline,
    another registry create, and non-canonical bytes.
- **Refusals before any Azure call, with no file written:**
  - each `plan` refusal and each missing observation;
  - a reader resource or grant (`pins`);
  - no transport;
  - an `-AttestAbsent` naming a `Confirmed` create, and an `-Export` the rule doesn't require;
  - each evidence-folder refusal;
  - phase 1's postflight given phase 2's plan, or no transport.
- **The wrappers:** each `inputs` refusal, the real `New-VLiteS8Plan` for other inputs, and no transport or both, on
  both wrappers. Then both phases are cleaned over `-Send`, with the wrapper's ARM calls counted.
- **Creates left open:**
  - `Planned` (a crash before `Dispatched` was flushed) settles `Absent` with its receipt hash: `settledAbsent` 1;
  - `Unknown` and present (a 500 after the create applied) is confirmed and deleted;
  - `Dispatched` and absent (a crash after it was flushed):
    - refuses `unresolved` after 1 call;
    - refuses attestations that name another create or name one twice;
    - then settles on `-AttestAbsent`;
  - a create attested `Absent` that appears later:
    - the rerun refuses `<op> was settled Absent but reads present` after 2 calls;
    - the wrapper reports `S8_REFUSED`;
    - nothing is written or deleted;
  - a create that vanishes between its two reads refuses `reads Unknown` after 2 calls.
- **An interrupted delete:** a crash after the delete was accepted leaves it journaled `Unknown` with its operation.
  The rerun reconciles it with no second DELETE and counts it as removed.
- **A foreign unledgered resource** refuses with no ARM write, and is left alone.
  - The local export the refused run wrote is then checked against six changes, each refused: a baseline listed but
    not the one given now, a ledger that is not a prefix, another plan's manifest, an extra file, an unlisted
    change, and a non-canonical manifest.
  - Once the resource is gone, the rerun keeps the first export.
- **The local export's rename.** The refusal is a real .NET one: a move whose target's parent is missing, an
  `IOException` wrapped as PowerShell wraps any failed method call.
  - Called directly, a rename refused twice goes through on its third try.
  - One refused every time stops after its tries, and one failing for another reason (a `FormatException`) stops at
    once. Each throws, and nothing moves.
  - Through cleanup, a rename refused once goes through on the second try. The export is whole, and no partial
    directory is left.
- **Phase 2**, on a stand-in plan (below):
  - with its 21 records provisioned, cleanup refuses `export-missing`, and a receipt for phase 2 refuses;
  - 14 changed exports, each refused `export-manifest`: a partial export, a non-canonical manifest, another schema, an
    extra member, another run's account, an entry's extra member, a name outside the grammar, names out of order,
    another class, a content object not named by its hash, a missing blob, changed bytes, an unlisted file, and
    counts that don't match;
  - 13 exporter results, each refused `export-result`:
    - a string, an extra member, no `classes` and no `manifestPath`;
    - another file and another directory;
    - an export elsewhere, one in a folder whose name starts with the evidence folder's, and one through a link;
    - another hash and other counts;
    - another `folder` and a null one;
  - the exporter's export, with R2a's `folder` as a name, then cleans up all 21:
    - the 12 grants first, the account last;
    - with the allowance 5400 and 5400 s elapsed within it;
  - phase 2's postflight reads 7/0/1/0;
  - a rerun at 5401 s, with `folder` as a full path, makes 22 calls: the inventory, and the 21 `Absent` records read
    again. It is recorded past the allowance;
  - an export in the evidence folder itself, under a decimal allowance of 5400.5 s: 5400.75 s reads as 5400 whole
    seconds, and as past the allowance.
- **An accepted create whose operation failed or went unanswered** (the account's 202), in four variants:
  - its operation `Failed`, or its poll answering 404 `OperationNotFound` or 403 `AuthorizationFailed`, with the
    account absent:
    - cleanup refuses `unresolved` after 1 call and leaves the record `Unknown`;
    - then it settles on `-AttestAbsent`: `attestedAbsent` names it and `settledAbsent` is 0;
  - its operation `Failed` with the account left there: confirmed and deleted.

  Postflight is clean in every variant.
- **A foreign run actor grant** (a 412 on its create) refuses before any Azure call and is left alone. The run's local
  export stands, since the grant never read back as the run's.
- **Phase 1's files after phase 2 started** refuse at the inventory, with no ARM write. Then phase 2:
  - refuses an `-Export` it doesn't take;
  - refuses an absent `Unknown` grant `unresolved`;
  - settles that grant on `-AttestAbsent`, keeping its first local export, and removes the other 20.
- **The export rule:**
  - true for a proved run actor grant, by path and by records;
  - refused for a plan with no run actor grant, for no evidence folder (given empty or not given), and for no plan;
  - false for a present `Unknown` grant. Once a refused cleanup resolved that grant proved, a fresh folder answers
    true and the run's folder, holding the local export, false; the rerun keeps that export and removes the grant.
- **Jobs a stop left mid-step:** N5's control job (`vha-s8-<run>-drv-control`, its execution `Running`) and a request
  step's job, `Unknown` but present. The 23 deletes are the 12 grants, the two jobs, then the identities.

**The stand-in plan.** `New-VLiteS8Plan` needs the full `s8-inputs` fixture of `qualify-disposable-writer.test.ps1`.
The suite builds phase 2's plan in `New-VLiteS8Plan`'s shape instead:
- QDW's own resource and grant tables (`Get-VLiteS8PlanResources`, `Get-VLiteS8PlanGrants`);
- the run actor;
- the import of phase 1's real registry create (its operation, body hash and tags);
- its inputs' `limits.cleanupSeconds`, carried into the plan's `limits` as `New-VLiteS8Plan` does;
- `baseline` = phase 1's plan hash and the baseline's SHA-256;
- `planSha256` = the hash of the stand-in's inputs.

The suite's `New-VLiteS8Plan` returns the stand-in for those inputs and calls QDW's for any other. Cleanup's phase 2
path through the real `New-VLiteS8Plan` is QDW's, as for `-Mode Postflight`. Once the wiring lands, a case with the
real fixture would cover it.

**Red, against a stub.** The same suite against a stub module, in a copy of `ha\` outside the checkout (never
committed). The stub defines the five functions, each refusing `not implemented`, and nothing else.
- Pwsh 7: 20 of 20 cases fail, in 40 s, exit 1.
- Windows PowerShell 5.1: 20 of 20 fail, in 121 s (while the mutants ran), exit 1.
- On both, each case fails at its first check on the module, and the lines are the same but for the shells' own
  wording of an unknown command. For example:
  - `phase 1 cleanup with its receipt did not finish: not implemented`;
  - `cleanup with Plan: expected 's8_cleanup_refused: plan (not a plan)', got 'not implemented'`;
  - the new case: `cleanup with the operator's attestation did not finish: not implemented`;
  - the rename's case: `The term 'Move-VLiteS8LocalExport' is not recognized ...`, since the stub has no rename. The
    mutants `renameRetry` to `renameTries` show that the case checks each of the rename's rules.

**Red, for the live-safety review's fix.** The same suite against the module before the fix (blob `3d4692b0`, this
commit's but for the fix), in a copy of `ha\` outside the checkout: 4 of 20 cases fail on both shells, with the same
lines:
- C1: `a rerun did not reuse the export, stop at the inventory and read the absence again: 1 calls`;
- C9: `a rerun over a create settled absent that appeared: expected 's8_cleanup_refused: unresolved (create-registry
  was settled Absent but reads present)', got ''`. The rerun printed done over the registry;
- C14: `a rerun made 1 calls, not 22, or past the allowance is not recorded as past it`;
- C16, at its first variant: `cleanup of an absent create whose operation proves nothing (failed): expected
  's8_cleanup_refused: unresolved (create-account is Unknown and reads absent, ...)', got ''`.

With each variant caught and reported in turn (a scratch copy of the suite that wraps each in a try/catch, never
committed), on both shells: `failed`, `poll-404` and `poll-403` each fail the same way, `got ''`, since the module
settled each with no attestation; `failed-present` passes.

**The suite's own fix.** The first green run after the fix failed C16 at `a refused cleanup settled the account
(failed)`. That check read `Read-VLiteS8Ledger ... | Where-Object`, but `Read-VLiteS8Ledger` returns its list whole
(`return ,$ledger`): the pipe passed the whole list, and `[0]` was the ledger's first record. C19's grant check had
the same flaw and passed vacuously, since `-ceq` over every record's field matches any one. Both now enumerate the
list (`(Read-VLiteS8Ledger ...) | Where-Object`) and require exactly one record. Both shells give the same result
for both forms.

**Mutants.** 92 and a comment-only control. Each runs the whole suite alone, in its own process, stopping at its
first failed case, and each anchor matches the module exactly once.
- They ran in the LF export, five at a time per shell, through a launcher that starts the same child as the suite's
  `-Mutants` (`-File s8-cleanup.test.ps1 -Mutation <name>`) and classifies it the same way. On 5.1, a second
  launcher took the table's last 25 while the first ran the rest. The first was stopped once it had an outcome for
  each of its own, which cut off the tail mutants it had started, unreported.
- All 92 are killed on both shells, each by the same case on both, and the control survives with 339 checks on both.
  Pwsh 7 took 1439 s, and Windows PowerShell 5.1 took 1557 s from the first launcher's start to the last outcome.
- The fix's mutants:
  - `failedSettles`, which lets an operation's `Failed` outcome settle an absent create again, is killed by C16;
  - `absencesChecked`, which drops the read after the deletes, by C1's rerun: 1 call, not 2;
  - `absenceStatus`, which lets a present record pass that read, by C9.

  `planned`, which keeps a `Planned` create from settling, is killed by C6.

The cases:
- C1: phase 1: cleanup after the registry create, its result, its postflight, and a rerun
- C2: phase 1: with its receipt
- C3: phase 1: a receipt that is not this run's refuses before Azure
- C4: refusals before any Azure call: the plan, the observations, pins, the transport, -AttestAbsent, -Export and the
  folder
- C5: the wrappers over the inputs: refusals, their ARM calls, and both phases over -Send
- C6: phase 1: a create left Planned settles absent
- C7: phase 1: an Unknown create present and owned is deleted
- C8: phase 1: a Dispatched create read absent waits for the operator
- C9: phase 1: a create settled absent that appears later makes a rerun refuse, never done
- C10: phase 1: a create that vanishes between its reads stays unresolved
- C11: phase 1: an interrupted delete is reconciled, and counts as removed
- C12: phase 1: a foreign unledgered resource refuses and is left alone; the local export is kept and checked
- C13: the local export's rename is tried again while something holds its files, and only then
- C14: phase 2: the exporter's export is required once the run actor's grant read back, and checked as a whole
- C15: phase 2: an export in the evidence folder itself, under a decimal allowance
- C16: phase 2: an accepted create whose operation failed or went unanswered: absent waits for the operator, present is
  deleted
- C17: phase 2: a foreign run actor grant refuses before any Azure call and is left alone
- C18: phase 2: a cleanup tried under phase 1's files first, then phase 2's with an attested absence
- C19: Test-VLiteS8EvidenceExportRequired, and the local export that decides every rerun
- C20: phase 2: jobs a stop left mid-step, N5's control job and a request step's, go after the grants and before the
  identities

| Mutant | What it breaks | Killed by, pwsh 7 | Killed by, 5.1 |
|---|---|---|---|
| `phaseGuard` | phase 1's plan names no run actor | C4 | C4 |
| `phaseImage` | phase 1's plan is phase 1's | C1 | C1 |
| `phaseMarked` | phase 2's plan carries no phase marker | C4 | C4 |
| `phaseLimits` | phase 2's plan carries its limits | C4 | C4 |
| `imageFields` | phase 1's inputs: exactly their fields, version 1 | C5 | C5 |
| `observation` | a missing observation refuses | C4 | C4 |
| `observationHandles` | -HandlesClosed is its own observation | C4 | C4 |
| `pinsResource` | a reader resource leaves pins unsettled | C4 | C4 |
| `pinsGrant` | a reader grant leaves pins unsettled | C4 | C4 |
| `pinsRefusal` | unsettled pins refuse | C4 | C4 |
| `pinsPrecondition` | pinsSettled is the derived value | C1 | C1 |
| `transportCore` | the core refuses no transport | C4 | C4 |
| `transportNeither` | a wrapper refuses neither -Transport nor -Send | C5 | C5 |
| `transportBoth` | a wrapper refuses both | C5 | C5 |
| `planGrants` | the plan transport owns the plan's grants too | C5 | C5 |
| `wrapperCount` | the cleanup wrapper counts its ARM calls | C5 | C5 |
| `directoryMissing` | no evidence folder refuses | C4 | C4 |
| `directoryInside` | the evidence folder outside the checkout | C4 | C4 |
| `requiredImage` | phase 1 never requires the exporter | C1 | C1 |
| `requiredLocal` | a local export decides every rerun | C19 | C19 |
| `requiredFolder` | the rule checks its evidence folder | C19 | C19 |
| `requiredSingle` | phase 2's plan has one run actor grant | C19 | C19 |
| `requiredPath` | the rule reads a ledger path as cleanup does | C19 | C19 |
| `requiredGrant` | the rule reads the run actor's grant record only | C5 | C5 |
| `requiredProof` | only a proved readback of that grant | C17 | C17 |
| `requiredWired` | the core asks the rule | C5 | C5 |
| `exportMissing` | a required export missing refuses | C14 | C14 |
| `exportUnexpected` | an export not required refuses | C4 | C4 |
| `resultKeys` | -Export is exactly the exporter's result | C14 | C14 |
| `resultFolderKey` | it may name its folder | C14 | C14 |
| `resultPath` | its manifestPath is a path | C14 | C14 |
| `resultFile` | its manifestPath names manifest.json | C14 | C14 |
| `resultDirectory` | ... in an s8-evidence-export directory | C14 | C14 |
| `resultInside` | the export is inside the evidence folder | C14 | C14 |
| `resultSame` | ... or in the evidence folder itself | C15 | C15 |
| `resultSeparator` | ... never a sibling sharing its prefix | C14 | C14 |
| `folderChecked` | a named folder must be the export's | C14 | C14 |
| `folderBase` | a relative folder is under the evidence folder | C14 | C14 |
| `resultExists` | a partial export refuses | C14 | C14 |
| `resultLink` | no link on the export's path | C14 | C14 |
| `resultHash` | its manifestSha256 is its manifest's | C14 | C14 |
| `resultCounts` | its counts are its manifest's | C14 | C14 |
| `canonical` | manifests and the receipt are canonical bytes | C3 | C3 |
| `manifestKeys` | the exporter's manifest: its members and schema | C14 | C14 |
| `manifestTarget` | the manifest's evidence target | C14 | C14 |
| `entryKeys` | a blob entry's members | C14 | C14 |
| `blobName` | a blob name's grammar | C14 | C14 |
| `blobOrder` | entries in ordinal order, each once | C14 | C14 |
| `blobClass` | an entry's class | C14 | C14 |
| `selfHash` | a content object named by its hash | C14 | C14 |
| `blobMissing` | a listed blob is there | C14 | C14 |
| `blobBytes` | a blob's SHA-256, beyond its length | C14 | C14 |
| `unlisted` | nothing unlisted in the export | C14 | C14 |
| `counts` | the counts match the blobs | C14 | C14 |
| `localName` | one local export per phase | C1 | C1 |
| `localTree` | the local export holds exactly its files | C12 | C12 |
| `localBinding` | its manifest's plan hash | C12 | C12 |
| `localListed` | each file its listed bytes | C12 | C12 |
| `localPrefix` | its ledger a prefix of the ledger | C12 | C12 |
| `localGiven` | its baseline and receipt the ones given now | C12 | C12 |
| `localReuse` | a rerun keeps the first local export | C1 | C1 |
| `renameWired` | the local export renames through the retry | C13 | C13 |
| `renameRetry` | a refused rename is tried again | C13 | C13 |
| `renameBound` | at most Tries times | C13 | C13 |
| `renameKinds` | only access and I/O refusals are retried | C13 | C13 |
| `renameUnwrap` | PowerShell's wrapper is looked through | C13 | C13 |
| `renameTries` | the default tries | C13 | C13 |
| `receiptPhase` | phase 2 takes no receipt path | C14 | C14 |
| `receiptFields` | the receipt's fields bind this run | C3 | C3 |
| `receiptRegistry` | the receipt binds the ledger's registry create | C3 | C3 |
| `foreign` | a foreign record refuses before any GET | C17 | C17 |
| `planned` | a Planned create settles absent | C6 | C6 |
| `failedSettles` | an operation's Failed outcome never settles an absent create | C16 | C16 |
| `unresolved` | an absent Dispatched or Unknown create refuses | C8 | C8 |
| `vouched` | -AttestAbsent settles it | C8 | C8 |
| `attestNames` | -AttestAbsent names this ledger's open creates, once | C4 | C4 |
| `settleWrite` | the settlement is persisted to the ledger | C6 | C6 |
| `waitedRead` | the readback skips the operation already waited out | C16 | C16 |
| `readsUnknown` | a present create must resolve Confirmed | C10 | C10 |
| `removedWired` | removed is Remove-VLiteS8Run's confirmed deletes | C1 | C1 |
| `removedResolution` | a create settled absent is no delete | C6 | C6 |
| `removedState` | only a confirmed delete is removed | C1 | C1 |
| `absencesChecked` | every Absent record is read again after the deletes | C1 | C1 |
| `absenceStatus` | an Absent record that reads present refuses | C9 | C9 |
| `allowancePlan` | phase 2's limits.cleanupSeconds sets the allowance | C14 | C14 |
| `allowanceTypes` | a decimal or double limit counts | C15 | C15 |
| `allowanceEdge` | the allowance is inclusive | C14 | C14 |
| `allowanceExact` | compared with the exact elapsed time | C15 | C15 |
| `postflightPhase` | phase 1's postflight takes phase 1's plan | C4 | C4 |
| `postflightTransport` | phase 1's postflight refuses no transport | C4 | C4 |
| `postflightReceipt` | phase 1's postflight checks a given receipt | C3 | C3 |
| `postflightCount` | phase 1's postflight counts its reads | C1 | C1 |

Left out, as not observable offline: the rename's pause (100 ms), a tuning value. C2, C7, C11, C18 and C20 kill no
mutant first. They still guard the receipt's local export, the `Unknown` create that is present, the interrupted
delete's reconciliation, the attested grant beside phase 1's refused files, and the jobs' place in the delete order.

**The ordinal guard** (`s8-ordinal.test.ps1`) scans the module with zero exemptions: `s8-cleanup.ps1: violations=0`,
and 57 checks pass, on both shells. The module, the suite, ci.yml and this doc are ASCII, and both scripts parse with
no error on both shells.

**The repository checks** pass: `tests/ci_workflows.py`, `tests/release_docs.py`, `tests/agent_docs.py`,
`tests/content_budget.py` and `tests/api_reference.py`.

## Not in it

- **The CI child's wiring:**
  - QDW's `-Mode Cleanup` and phase 1's `-Mode Postflight`, with their command-line parameters;
  - the live transports;
  - the export and R2a's call;
  - `Format-VLiteS8Result`'s `cleanup=` line;
  - W1a, once QDW loads this module.
- **R1's ci.yml edit:** R1 (`636caa22`) also edits the 5.1 list's last line and its comment's count. The CI child
  resolves that when it merges both.
- **The exporter** (`d59fedab`, not in `fa2dd8b9`): this module checks its output's format at that commit. A
  cross-check case belongs with the exporter once it is in the line: the real exporter over a fake Blob store, with
  its directory fed to cleanup.
- **The checks behind each observation and attestation:** the processes, the handles, and the activity log behind
  `-AttestAbsent`. They are the caller's and the operator's. The harness reads no Azure Monitor.
- **Ruling 11's folder:** its Q: location, ACL and 30-day retention.

At the go candidate (batch 72), the first three items are in:
- the CI child's wiring: `-Mode Cleanup` calls this core through `Invoke-VLiteS8CleanupCommand` (`s8-rehearsal.ps1`)
  and phase 1's `-Mode Postflight` calls `Invoke-VLiteS8ImagePostflightMode`, both over read-and-delete live transports
  (`-ReadDelete`); `Format-VLiteS8Result` prints `cleanup=`, and W1a covers this module;
- R1's ci.yml edit, resolved in the merge;
- the exporter's cross-check: the rehearsal suite runs the real exporter over a fake `s8-evidence`, through the
  rehearsal's export step, and `Test-VLiteS8ExportResult` admits both its result and the newest complete export.
