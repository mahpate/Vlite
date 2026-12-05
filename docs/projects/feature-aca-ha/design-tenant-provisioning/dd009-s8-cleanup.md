# DD-009 S8 cleanup and phase 1's postflight

Implements the coordinator's rehearsal rulings 5, 12 and 13, and the evidence folder of ruling 11, as
`deploy/azure-container-apps/ha/s8-cleanup.ps1`:
- **`-Mode Cleanup`** settles a stopped run from whichever ledger exists, phase 1's or phase 2's;
- **phase 1's postflight** checks the group after a stop before phase 2.

Everything comes from files and fresh ARM reads, never from a live session's memory. Protocol section 4, "Cleanup and
exact postflight", sets the rules: teardown only after the evidence is exported, the exact test processes stopped,
in-flight and Unknown operations resolved, handles closed and pins settled. Teardown never runs while a delayed setup
operation can still materialize, and postflight is an independent read-only session.

The CI child wires both into `qualify-disposable-writer.ps1` (QDW): the modes, their command-line parameters, the
live transports, the CI lists and W1a. This module edits no other file. It loads QDW when QDW isn't loaded (the pattern
of `s8-foundation.ps1`), and uses QDW's plan, ledger, baseline, transport, resolution and removal functions unchanged.

## Functions

**`Invoke-VLiteS8CleanupMode`** is cleanup. Its parameters:
- `Inputs` and `InputRoot`: the run's inputs and their directory. The schema picks the phase:
  - `s8-image-inputs` (version 1, with exactly its fields) is phase 1, through `New-VLiteS8ImagePlan`;
  - `s8-inputs` is phase 2, through `New-VLiteS8Plan`.

  As in QDW's `-Mode Postflight`, neither applies the input window or the checkout check, which hold only inside
  the input window.
- `LedgerPath` and `BaselinePath`: that phase's ledger and phase 1's baseline. Both must be outside the checkout
  (`Assert-VLiteS8ExternalPath`) and bound to the plan (`Read-VLiteS8Ledger`, `Read-VLiteS8BaselineFile`).
- `ReceiptPath`: phase 1's receipt, when it wrote one. Phase 1 only.
- `EvidenceDirectory`: the run's private evidence folder (ruling 11), where the export is or goes.
- `Transport` or `Send`, exactly one. `Send` is an ARM sender (`New-VLiteS8ArmSender`), and the transport is then
  `New-VLiteS8PlanTransport`.
- `Export`: optional, a callback `{ param($Target, $Directory) }` that runs the exporter (see "The export").
- `AttestAbsent`: optional operation IDs (see "Creates left open").
- `AttestProcessesStopped`, `AttestHandlesClosed` and `AttestPinsSettled`: the operator's attestations.
- `Clock`: optional, the time source for the allowance; UTC now by default.

It returns:
- `status`: `S8_CLEANUP_DONE` or `S8_REFUSED`;
- `qualification`: `INCOMPLETE`;
- `azureCalls`: ARM transport calls, as QDW's postflight counts them. A paged list is one call, and the exporter's Blob
  reads are not counted;
- `reasons`: empty, or the one refusal;
- `cleanup`, filled as far as cleanup got:
  - `phase` (`image` or `run`), `runId` and `planSha256`;
  - `export`: `kind` (`exporter` or `local`) and `manifestSha256`;
  - `resolved`: `confirmed`, `settledAbsent`, and `attestedAbsent` (the attested operation IDs);
  - `records` and `removed`, once it is done. `removed` is the records this cleanup took to `Absent`;
  - `allowanceSeconds`, `elapsedSeconds` and `withinAllowance`.

**`Invoke-VLiteS8ImagePostflightMode`** is phase 1's postflight. Its parameters are `Inputs` (`s8-image-inputs`
only), `InputRoot`, `Transport` or `Send`, `LedgerPath`, `BaselinePath` and an optional `ReceiptPath`, since phase 1
can stop before its receipt.
- It only reads, as QDW's `Invoke-VLiteS8PostflightMode` does: `Test-VLiteS8Postflight` on phase 1's plan, through
  `New-VLiteS8ReadOnlyTransport`.
- A receipt, when given, must bind as it does for cleanup.
- Phase 1's plan names no run actor, and its ledger holds only the registry, which binds no principal. So
  `Test-VLiteS8Postflight` reads no principal's assignments, and the baseline's zero role assignments at or under the
  group still hold.
- It returns `S8_POSTFLIGHT_CLEAN` with `postflight`, the four counts, or `S8_REFUSED`. `azureCalls` counts its
  transport calls.

**`New-VLiteS8PlanTransport -Plan -Send`** is `New-VLiteS8ArmTransport` over exactly the plan's resource and grant
IDs, with the run ID as its run token. QDW's `New-VLiteS8LiveTransport` derives phase 2's IDs from the run ID and the
run actor. Phase 1's plan has no run actor, and its only resource is the registry.

## Command lines, by stop

Each line is a new process over files. QDW's names `-Manifest`, `-Ledger` and `-Baseline` exist today. The other
names are this doc's proposal; the CI child owns them and the dispatch. `<dir>` is the run's evidence folder (ruling
11: a private directory on Q:, outside every checkout, one folder per run ID).

| Stop | Cleanup | Postflight |
|---|---|---|
| Phase 1 only: `Image` stopped, or ended before phase 2 | `-Mode Cleanup -Manifest <s8-image-inputs.json> -Ledger <phase-1 ledger> -Baseline <baseline.json> -EvidenceDirectory <dir> [-Receipt <receipt.json>] -AttestProcessesStopped -AttestHandlesClosed -AttestPinsSettled [-AttestAbsent <op>,...]` | `-Mode Postflight -Manifest <s8-image-inputs.json> -Ledger <phase-1 ledger> -Baseline <baseline.json> [-Receipt <receipt.json>]` |
| Phase 2, unplanned: `Rehearsal` or `Run` stopped early, crashed or was killed | `-Mode Cleanup -Manifest <s8-inputs.json> -Ledger <phase-2 ledger> -Baseline <baseline.json> -EvidenceDirectory <dir> -Attest... [-AttestAbsent <op>,...]`, after the exporter, or with the exporter as `-Export` | `-Mode Postflight -Manifest <s8-inputs.json> -Ledger <phase-2 ledger> -Baseline <baseline.json>` |
| Phase 2, planned: `Rehearsal` at its stop | `Rehearsal` exports and cleans up itself (rulings 2 and 3). If it can't finish, the phase-2 line above. | The phase-2 line above. |

- **Which ledger:** phase 2's, once it holds a record. Its first record is the registry's import. Before that,
  phase 1's.
  - A phase-1 cleanup after phase 2 started refuses at the inventory, with no write (`foreign cleanup resource left
    untouched`), since phase 2's resources aren't in phase 1's ledger.
  - The local exports are per phase, so such an attempt never blocks phase 2's cleanup.
- **Postflight's dispatch:** one `-Mode Postflight`, by the manifest's schema. That keeps Postflight its own mode
  (ruling 2): `s8-image-inputs` is `Invoke-VLiteS8ImagePostflightMode`, and `s8-inputs` is QDW's
  `Invoke-VLiteS8PostflightMode`.
- **A rerun:**
  - A rerun of a cleanup continues it: settled records stay settled, and an interrupted delete is reconciled (F4).
  - Give the same receipt, or none, on every rerun: the local export keeps what the first cleanup was given.
  - A rerun of the campaign takes a new run ID (ruling 13).

## The order, and what each precondition comes from

`Invoke-VLiteS8CleanupMode` goes in this order. A refusal stops it where it is:
1. the plan, by the inputs' schema;
2. the three attestations, each refused when absent;
3. the transport;
4. the evidence directory: given, an existing directory, outside the checkout, with no link on its path;
5. the ledger, read once (its bytes and its records), and `-AttestAbsent` checked against it;
6. the baseline, read once;
7. phase 1's receipt, when given;
8. the export, with no Azure call;
9. each create the run left open, resolved: the first ARM calls;
10. `Remove-VLiteS8Run`: the inventory check, then each delete by rank, reconciling an interrupted delete first (F4).

Nothing before step 8 writes a file, and nothing before step 9 calls ARM.

| `Remove-VLiteS8Run`'s precondition | Its source |
|---|---|
| `planSha256` | The plan re-derived from the inputs. |
| `evidenceExported` | `true` once step 8 passes, and never otherwise. |
| `evidenceManifestSha256` | The SHA-256 of the export's `manifest.json`, re-hashed from its bytes. |
| `processesStopped` | `-AttestProcessesStopped`. |
| `handlesClosed` | `-AttestHandlesClosed`. |
| `pinsSettled` | `-AttestPinsSettled`. |
| `operationsSettled` | The resolved ledger: every record `Confirmed` or `Absent`, none foreign (`Test-VLiteS8CleanupSettled`). |

### The attestations

Each is the protocol's trusted controller observation, never a `WriterFenceProof` or `ActuatorStopped` (readiness,
"Cleanup and postflight"). The module passes each to `Remove-VLiteS8Run` unchanged. When one is missing, it refuses
before it reads the ledger or calls ARM. What the operator checks first:
- **processes stopped:** every process of the run has exited. That is the `Image`, `Rehearsal` or `Run` process and
  any driver step it started, and no execution of the run's jobs is running.
- **handles closed:** no other process holds the run's files open: its ledger, baseline, receipt and evidence folder.
- **pins settled:** nothing outside the inventory's view still pins a run resource. The inventory check itself
  refuses any route or shared reference in the reused environment.

The first two also guarantee what the local export relies on: nothing else writes the ledger while cleanup reads and
appends to it.

## The export

Step 8 stands for `evidenceExported` and `evidenceManifestSha256`.

**The rule.** The run writes evidence only to phase 2's `s8-evidence` container, through the run actor's grant on it.
That is the container's only write grant (the grant matrix, pinned by the producer-policy test). Phase 2's first
evidence write follows its provisioning, where that grant reads back `Confirmed` and its ledger record notes how its
ownership was proved, `systemData` or `markers-only`. So:
- **Phase 2, the grant proved:** the container may hold evidence, and the CI child's exporter must have copied it:
  - an `s8-evidence-export` directory in the evidence folder is checked as a whole (below);
  - with none, `-Export` runs the exporter once, with the run's evidence target and the folder, and its directory is
    then checked;
  - with neither, cleanup refuses `export-missing`.
- **Otherwise:** phase 1 (which creates no storage), or phase 2 with that grant never proved. Nothing could have
  written the container, so a **local export** stands for it.

The grant is read before anything is resolved, and an export, once made, is reused. A later resolution that confirms
the grant never changes the answer: the run never wrote through a grant that was not read back.

**The exporter's directory** (`Export-VLiteS8Evidence` at ef815667, `vlite.s8-evidence-export/1`) is checked as a
whole, never taken on the exporter's word:
- `manifest.json` is there; a partial export is never export evidence. A partial or refused directory must be moved
  aside before the exporter runs again, since the exporter refuses an existing directory;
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

**The local export** is `<dir>\s8-local-export-<phase>\`, holding `ledger.jsonl`, `baseline.json`, `receipt.json`
(phase 1, when given) and `manifest.json`:
- The files are the bytes cleanup first read.
- The manifest is canonical `vlite.s8-local-export/1`: `{schema, phase, runId, planSha256, files: [{name,
  byte_length, sha256}]}`, in the order ledger, baseline, receipt.
- It is written create-only into a `.partial-<guid>` directory, then made whole by one rename. A crash leaves only
  the partial directory, which nothing reads.
- On Windows, a scanner can hold a file just written for a moment, and a directory holding an open file can't be
  renamed. So a rename refused for access or I/O is tried again, 50 times in all, 100 ms apart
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

Step 9 settles each create the run left `Planned`, `Dispatched` or `Unknown` before `Remove-VLiteS8Run`, which takes
only `Confirmed` and `Absent` records:
- A foreign record refuses: it is never adopted or deleted.
- A record whose delete was already started refuses: it is reconciled by hand. An interrupted delete keeps its record
  `Confirmed`, so it isn't one of these.
- Otherwise there is one exact GET, which waits out the create's saved operation first (`reconcile`, `settle`):
  - **Present:** `Resolve-VLiteS8Operation`, which must end `Confirmed`. Its readback skips the operation already
    waited out, so a create whose operation failed but whose resource is there (a Container App left Failed) is judged
    by its readback and deleted. Any other result refuses: `<op> reads <result>`, for example a resource that
    vanished between the two reads.
  - **Absent:** it settles `Absent` (with the hash of the observation) only when:
    - no PUT left the process: `Planned`, since `Dispatched` is flushed before the PUT;
    - or ARM reported the accepted create `Failed` on its saved operation;
    - or the operator attests it.

    Otherwise cleanup refuses `unresolved`.

**Why the attestation.** A `Dispatched` or `Unknown` create that reads absent may still be a delayed create. A bare
404 cannot exclude one, and protocol section 4 forbids cleanup "while a delayed setup operation can still
materialize". Settling it would leave a billed resource that the ledger calls absent. The refusal names the next step:
check ARM's activity log for the resource, and once no create of it took effect, rerun with `-AttestAbsent <op>`.
- Each name must be the operation ID of a `Dispatched` or `Unknown` create in this ledger whose delete hasn't
  started, named once. This is checked before any ARM call.
- An attested create that reads present is resolved as above, never settled by the attestation.

## The allowance

Ruling 12 gives cleanup 2 h:
- `allowanceSeconds` is phase 2's `limits.cleanupSeconds` from its inputs, in any form `New-VLiteS8Plan` admits (a
  positive finite int, long, decimal or double), and 7200 otherwise;
- `elapsedSeconds` is the whole seconds from cleanup's start to its end, by `Clock`;
- `withinAllowance` compares the exact elapsed time with the allowance, inclusive. A fraction of a second past the
  allowance is past it, even when the whole seconds are not.

The allowance is recorded, never enforced: stopping a cleanup would leave billed resources. Each ARM poll keeps the
transport's own deadline, and a cleanup that stops is rerun.

## Refusals

The module's refusals are `s8_cleanup_refused: <code> (<detail>)`:
- `inputs`:
  - `not a JSON object`;
  - `neither s8-image-inputs nor s8-inputs`;
  - `s8-image-inputs version 1 with exactly its fields`;
  - `phase 1's postflight takes s8-image-inputs; phase 2's is -Mode Postflight`.
- `attestation`:
  - `<names>: the operator attests each, after checking it`;
  - `-AttestAbsent <op> names no Dispatched or Unknown create of this ledger, once`.
- `transport`: `both -Transport and -Send`; `no Azure transport`.
- `evidence-directory`: `missing`; `inside the checkout`; `not an existing directory`; `a link on its path`.
- `receipt`:
  - `phase 2 reads its receipt from its inputs`;
  - `not the canonical bytes of an image receipt`;
  - `its <field> is not this run's`, for `schema`, `runId`, `candidateSha`, `registryId`, `phase1PlanSha256` and
    `baselineSha256`;
  - `it binds another registry create`: its registry operation, body hash or tags are not the ledger's registry
    record's.
- `export-missing`:
  - `the run actor's evidence grant read back, so s8-evidence may hold evidence: export it first
    (Export-VLiteS8Evidence, -OutputRoot the evidence directory)`;
  - `the exporter wrote no export`.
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
- `plan`: `phase 2's plan has no single run actor grant`.
- `foreign`:
  - `<op>: a foreign or conflicting operation is never adopted or deleted; reconcile it by hand`;
  - `<op>: another resource's readback`.
- `unresolved`:
  - `<op> is <result> with its delete <state>; reconcile it by hand`;
  - `<op> is <result> and reads absent, but nothing shows its create never took effect: a bare 404 cannot exclude a
    delayed create. Once ARM's activity log shows no create of it took effect, rerun with -AttestAbsent <op>`;
  - `<op> reads <result>`.

QDW's own refusals pass through unchanged. Among them:
- the plan's and the ledger's (`plan subscription/RG mismatch`, `ledger line <n> is bound to another plan`);
- the external path checks;
- `Resolve-VLiteS8Operation`'s;
- `Remove-VLiteS8Run`'s: `foreign cleanup resource left untouched`, `foreign/malformed cleanup grant left untouched`,
  the baseline and drift checks, and `cleanup routes/pins/shared references unsettled`.

## Postflight's counts

Both postflights end at the protocol's end state (section 4) and the readiness doc's:
`postflight={"managedGroups":1,"resources":7,"roleAssignments":0,"tagged":0}`. That is the seven originals, no
measurement tag, the one baseline `ME_` group and no role assignment at or under the group. Phase 1's runs over its
own plan, phase 2's over phase 2's.

## Judgment calls

- **`-Send` and `New-VLiteS8PlanTransport`.** The CI child's interface takes `-Transport`. `-Send` builds it over the
  plan's exact IDs, since QDW's live transport needs a run actor that phase 1's plan doesn't have.
- **The export rule** reads the run actor's grant from the ledger, and requires the exporter only when that grant was
  proved. A phase-1-only stop, or a phase-2 stop before that grant read back, keeps a create-only local export of the
  ledger, baseline and receipt instead. That is what the brief asked to define for a phase-1-only stop.
- **`-AttestAbsent`** settles an absent `Dispatched` or `Unknown` create only on the operator's word. The module never
  infers it from a 404 or from time.
- **A failed create that is present** is judged by its readback and deleted, never refused on its operation polled
  again.
- **The receipt** is optional for phase 1, because phase 1 can stop before writing it. When given, it must bind the
  plan, the baseline and the registry create in the ledger.
- **The allowance** is reported, never enforced (above).
- **The local export's rename is retried** on an access or I/O refusal only, a bounded number of times. One Windows
  PowerShell 5.1 run of this suite, before the retry, failed one case there: `Access to the path '...partial-...' is
  denied`. Every handle of ours was closed (`Write-VLiteS8NewFile` disposes its stream), and Microsoft Defender's
  service was running, the likely holder. On the operator's Windows machine the same refusal would only stop cleanup
  before any ARM call. The retry makes it go through, and keeps such a refusal out of the suite's results. The pause is
  a tuning value and is not mutated.
- **The evidence folder** must be outside this checkout and free of links. Its Q: location and owner-only ACL (ruling
  11) are the operator's, not checked here.

## Executed offline evidence (2026-12-05)

Pwsh 7.6.10 and Windows PowerShell 5.1.26100.9711, on `8d5e0d0d` (`mahpate-ha-ci-wip-bhw`) with this module.

**`s8-cleanup.test.ps1`** runs offline over the fake ARM (`s8-arm-fake.test-helper.ps1`) and QDW's real ledger,
transport, resolution and removal: 16 cases, 210 checks, on both shells (120 s on pwsh 7 and 191 s on 5.1, on a
loaded machine). Every case stands alone in its own fake ARM and folder. The cases:
- **Phase 1:**
  - cleanup after the registry create, a postflight at 7/0/1/0, and a rerun that reuses the export and stops at the
    inventory (1 call);
  - with its receipt;
  - three receipts that are not this run's (another baseline, another registry create, non-canonical bytes), each
    refused before Azure by both modes.
- **Refusals before any Azure call and with no file written:** each `inputs` refusal, the real `New-VLiteS8Plan` for
  other inputs, each missing attestation, an `-AttestAbsent` naming a `Confirmed` create, no transport, both
  transports, and each evidence-directory refusal. Then phase 1's postflight of phase 2's inputs, and cleanup and
  postflight over `-Send`.
- **Creates left open:**
  - `Planned` (a crash before `Dispatched` was flushed) settles `Absent` with its receipt hash;
  - `Unknown` and present (a 500 after the create applied) is confirmed and deleted;
  - `Dispatched` and absent (a crash after it was flushed) refuses `unresolved` after 1 call, refuses attestations
    that name another create or name one twice, then settles on `-AttestAbsent`;
  - a create that vanishes between its two reads refuses `reads Unknown` after 2 calls.
- **An interrupted delete:** a crash after the delete was accepted leaves it journaled `Unknown` with its operation,
  and the rerun reconciles it.
- **A foreign unledgered resource** refuses with no ARM write, and is left alone. The local export the refused run
  wrote is then checked against six changes, each refused: a baseline listed but not the one given now, a ledger
  that is not a prefix, another plan's manifest, an extra file, an unlisted change, and a non-canonical manifest. Once
  the resource is gone, the rerun keeps the first export.
- **The local export's rename.** The refusal is a real .NET one: a move whose target's parent is missing, an
  `IOException` wrapped as PowerShell wraps any failed method call.
  - Called directly, a rename refused twice goes through on its third try.
  - One refused every time stops after its tries, and one failing for another reason (a `FormatException`) stops at
    once. Each throws, and nothing moves.
  - Through cleanup, a rename refused once goes through on the second try, under the default tries. The export is
    whole, and no partial directory is left.
- **Phase 2**, on a stand-in plan (below):
  - with its 21 records provisioned, cleanup refuses `export-missing`, and a receipt for phase 2 refuses;
  - 14 changed exports, each refused: a partial export, a non-canonical manifest, another schema, an extra member,
    another run's account, an entry's extra member, a name outside the grammar, names out of order, another class, a
    content object not named by its hash, a missing blob, changed bytes, an unlisted file, and counts that don't
    match;
  - the exporter's export then cleans up all 21 over `-Send`, with the allowance 5400 and 5400 s elapsed within it;
  - phase 2's postflight reads 7/0/1/0;
  - a rerun at 5401 s is recorded past the allowance.
- **`-Export`:** an exporter that writes nothing refuses, after one call with the run's evidence target and folder.
  The exporter's own output is then taken. That world's inputs give a decimal allowance of 5400.5 s: 5400.75 s reads
  as 5400 whole seconds, and as past the allowance.
- **A create accepted and then Failed** (the account's 202, its operation `Failed`): when its resource is gone, it
  settles `Absent`; when it is left Failed, it is confirmed and deleted. Postflight is clean either way.
- **A foreign run actor grant** (a 412 on its create) refuses before any Azure call and is left alone. The run's local
  export stands, since the grant never read back as the run's.
- **Phase 1's files after phase 2 started** refuse at the inventory with no ARM write. Then phase 2's cleanup refuses
  an absent `Unknown` grant `unresolved`, and settles it on `-AttestAbsent`, keeping its first local export.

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

**Red.** The same suite against a stub module, in a copy of `ha\` outside the checkout (never committed). The stub
defines the two modes with their real parameters, each refusing `not implemented`, and nothing else.
- Pwsh 7: 16 of 16 cases fail, in 22 s, exit 1.
- Windows PowerShell 5.1: 16 of 16 fail, in 35 s, exit 1.
- On both, each case fails at its first check on the module. For example:
  - `phase 1 cleanup did not finish: not implemented`;
  - `cleanup with Inputs: expected 's8_cleanup_refused: inputs (not a JSON object)', got 'not implemented'`;
  - `phase 2 without an export: expected 's8_cleanup_refused: export-missing (...)', got 'not implemented'`;
  - the rename's case: `The term 'Move-VLiteS8LocalExport' is not recognized ...`, since the stub has no rename. The
    mutants `renameRetry` to `renameTries` show that the case checks each of the rename's rules.

**Mutants.** 53 and a comment-only control. The suite's `-Mutants` runs each alone, in its own process, and each
anchor matches the module exactly once.
- All 53 are killed on both shells, and the control survives with 210 checks. Pwsh 7 took 1907 s and Windows
  PowerShell 5.1 took 2623 s, on a loaded machine.
- 51 are killed by the same case on both shells.
- The other two, `renameRetry` and `renameTries`, take the rename's retry away. On pwsh 7, real refusals of the rename
  killed them earlier, in C8 and C9: `Access to the path '...partial-...' is denied`. C11's own checks kill them on
  5.1, and on any run without such a refusal.

The cases:
- C1: phase 1: cleanup after the registry create, its postflight, and a rerun
- C2: phase 1: with its receipt
- C3: phase 1: a receipt that is not this run's refuses before Azure
- C4: refusals before any Azure call, then cleanup and postflight over -Send
- C5: phase 1: a create left Planned settles absent
- C6: phase 1: an Unknown create present and owned is deleted
- C7: phase 1: a Dispatched create read absent waits for the operator
- C8: phase 1: a create that vanishes between its reads stays unresolved
- C9: phase 1: an interrupted delete is reconciled
- C10: phase 1: a foreign unledgered resource refuses and is left alone; the local export is kept and checked
- C11: the local export's rename is tried again while something holds its files, and only then
- C12: phase 2: the exporter's export is required once the run actor's grant read back, and checked as a whole
- C13: phase 2: -Export runs the exporter when no export exists, under a decimal allowance
- C14: phase 2: a create accepted and then Failed, its resource gone or left Failed
- C15: phase 2: a foreign run actor grant refuses before any Azure call and is left alone
- C16: phase 2: a cleanup tried under phase 1's files first, then phase 2's with an attested absence

| Mutant | What it breaks | Killed by, pwsh 7 | Killed by, 5.1 |
|---|---|---|---|
| `imageFields` | phase 1's inputs: exactly their fields, version 1 | C4 | C4 |
| `attestation` | each attestation refused when absent | C4 | C4 |
| `transportBoth` | both -Transport and -Send refuse | C4 | C4 |
| `planGrants` | the plan transport owns the plan's grants too | C12 | C12 |
| `directoryInside` | the evidence folder outside the checkout | C4 | C4 |
| `writable` | the export rule reads the run actor's grant | C12 | C12 |
| `writableProof` | only a proved readback of that grant | C15 | C15 |
| `exportMissing` | no export and no -Export refuses | C12 | C12 |
| `exporterWroteNothing` | the exporter must write its directory | C13 | C13 |
| `canonical` | manifests and the receipt are canonical bytes | C3 | C3 |
| `manifestKeys` | the exporter's manifest: its members and schema | C12 | C12 |
| `manifestTarget` | the manifest's evidence target | C12 | C12 |
| `entryKeys` | a blob entry's members | C12 | C12 |
| `blobName` | a blob name's grammar | C12 | C12 |
| `blobOrder` | entries in ordinal order, each once | C12 | C12 |
| `blobClass` | an entry's class | C12 | C12 |
| `selfHash` | a content object named by its hash | C12 | C12 |
| `blobMissing` | a listed blob is there | C12 | C12 |
| `blobBytes` | a blob's SHA-256, beyond its length | C12 | C12 |
| `unlisted` | nothing unlisted in the export | C12 | C12 |
| `counts` | the counts match the blobs | C12 | C12 |
| `partial` | no manifest.json refuses | C12 | C12 |
| `localName` | one local export per phase | C1 | C1 |
| `localTree` | the local export holds exactly its files | C10 | C10 |
| `localBinding` | its manifest's plan hash | C10 | C10 |
| `localListed` | each file its listed bytes | C10 | C10 |
| `localPrefix` | its ledger a prefix of the ledger | C10 | C10 |
| `localGiven` | its baseline and receipt the ones given now | C10 | C10 |
| `renameWired` | the local export renames through the retry | C11 | C11 |
| `renameRetry` | a refused rename is tried again | C8 | C11 |
| `renameBound` | at most Tries times | C11 | C11 |
| `renameKinds` | only access and I/O refusals are retried | C11 | C11 |
| `renameUnwrap` | PowerShell's wrapper is looked through | C11 | C11 |
| `renameTries` | the default tries | C9 | C11 |
| `receiptPhase` | phase 2 takes no receipt path | C12 | C12 |
| `receiptFields` | the receipt's fields bind this run | C3 | C3 |
| `receiptRegistry` | the receipt binds the ledger's registry create | C3 | C3 |
| `foreign` | a foreign record refuses before any GET | C15 | C15 |
| `planned` | a Planned create settles absent | C5 | C5 |
| `failed` | an accepted create whose operation Failed settles absent | C14 | C14 |
| `unresolved` | an absent Dispatched or Unknown create refuses | C7 | C7 |
| `vouched` | -AttestAbsent settles it | C7 | C7 |
| `attestNames` | -AttestAbsent names this ledger's open creates, once | C4 | C4 |
| `settleWrite` | the settlement is persisted to the ledger | C5 | C5 |
| `waitedRead` | the readback skips the operation already waited out | C14 | C14 |
| `readsUnknown` | a present create must resolve Confirmed | C8 | C8 |
| `allowancePlan` | phase 2's limits.cleanupSeconds sets the allowance | C12 | C12 |
| `allowanceTypes` | a decimal or double limit counts | C13 | C13 |
| `allowanceEdge` | the allowance is inclusive | C12 | C12 |
| `allowanceExact` | compared with the exact elapsed time | C13 | C13 |
| `postflightPhase` | phase 1's postflight takes only s8-image-inputs | C4 | C4 |
| `postflightReceipt` | phase 1's postflight checks a given receipt | C3 | C3 |
| `postflightCount` | phase 1's postflight counts its calls | C1 | C1 |

Left out, as not observable offline: the rename's pause (100 ms), a tuning value. C2, C6 and C16 kill no mutant
first. They still guard the receipt's local export, the Unknown create that is present, and the attested grant
alongside phase 1's refused files.

**The ordinal guard** (`s8-ordinal.test.ps1`) scans the module with zero exemptions: `s8-cleanup.ps1: violations=0`,
and 57 checks pass. Both files are ASCII and parse with no error on both shells.

## Not in it

- **The CI child's wiring:**
  - QDW's `-Mode Cleanup`, Postflight's dispatch by schema, and their command-line parameters;
  - the live transports (`-Send` as `New-VLiteS8ArmSender`), and the exporter as `-Export`;
  - `Format-VLiteS8Result`'s `cleanup=` line;
  - the CI lists, and W1a once QDW loads this module.
- **The exporter** (ef815667): this module checks its output's format at that commit. A cross-check case belongs
  with the exporter once it is in the line: the real exporter over a fake Blob store, its directory fed to cleanup.
- **The checks behind each attestation:** the activity log behind `-AttestAbsent`, and the processes, handles and
  pins. They are the operator's. The harness reads no Azure Monitor.
- **Ruling 11's folder:** its Q: location, ACL and 30-day retention.
