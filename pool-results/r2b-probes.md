# R2b safety-probe wiring

Offline, checkout-only implementation; no Azure requests, CI dispatch, dependency installation,
commit, push or branch switch. The peer collection instruction overrides the brief's commit request.
Only the nine permitted paths are eligible for collection.

## Implementation

- R1's probe module now uses ordinal text equality, ordinal membership and explicitly numeric counts;
  ARM type/ID readback comparisons remain OrdinalIgnoreCase. All 98 original mutation anchors moved
  with their expressions. The ordinal guard reports zero violations for this module.
- `New-VLiteS8SafetyProbeSeams -Transport -Persist` uses pinned `ReadRaw`, `ProbeList` and
  `ProbePut` requests and preserves the four seam contracts.
- `Invoke-VLiteS8SafetyProbes -Plan -Ledger -Seams` selects the seven targets in table order,
  runs IfNoneMatch then IfMatch, and returns the records in order. An effect persists its own
  record before the pinned stop; a PUT refusal persists an inconclusive record, then propagates.
  Target/readback refusals and persistence failures stop immediately without later probes.
- Tests cover the seam request/answer shapes, both pins, body-byte identity, ordered fourteen-probe
  execution, effects, refusals, persistence, real transport integration over fake ARM, and ordinal
  ignorable-character refusals with ARM case aliases retained. W01-W23 add 23 wiring mutants.
- The safety documentation applies ruling 3: probes after planned stop, before cleanup; none after
  an unplanned stop. No rehearsal caller or live authorization gate was changed.

## Commands and evidence

Commands run from the checkout root. `HA` below means `deploy\azure-container-apps\ha`.
Windows PowerShell runs use `-NoProfile -ExecutionPolicy Bypass`; pwsh runs use `-NoProfile`.
Before launching 5.1 from pwsh, PSModulePath was reset to its machine value.
Engine versions: pwsh 7.6.10 and Windows PowerShell 5.1.26100.9711.

| Command | pwsh 7 | Windows PowerShell 5.1 |
|---|---|---|
| `-File HA\s8-safety-probes.test.ps1`, ordinal-only rewrite | 1925 checks, 25 cases, exit 0 | covered by later full run |
| `-File HA\s8-safety-probes.test.ps1`, new seams/runner stubbed | 1927 checks reached, 4/29 cases fail, exit 1 | same |
| `-File HA\s8-safety-probes.test.ps1`, initial green wiring | 1995 checks, 29 cases, exit 0 | covered by later full run |
| `-File HA\s8-safety-probes.test.ps1 -Mutants -Scratch "$env:TEMP\vlite-r2b-probe-7"` (5.1 root ends `-51`) | initial 1998/30 green, S00 and T01-T05 complete; stopped for final integration edits | initial 1998/30 green, S00 and T01-T02 complete; stopped for final integration edits |
| `-File HA\s8-safety-probes.test.ps1`, final integration and ordinal cases | 2066 checks, 32 cases, exit 0 | 2066 checks, 32 cases, exit 0 |
| `-File HA\s8-ordinal.test.ps1` | 57 checks, exit 0, probe violations=0 | 57 checks, exit 0, probe violations=0 |
| `-File HA\s8-arm-transport.test.ps1 -ProbeOnly`, base source before new actions | exit 1, unsupported transport request; no aggregate emitted | same |
| `-File HA\s8-arm-transport.test.ps1 -ProbeOnly`, final source | 240 checks, exit 0 | 240 checks, exit 0 |
| `-File HA\s8-arm-transport.test.ps1` | 908 checks, exit 0 | 908 checks, exit 0 |
| `-File HA\s8-arm-transport.test.ps1 -Mutants` | 4138 aggregate assertions, 45 mutants killed, P00 control survives, exit 0 | same |
| `-File HA\s8-producer-policy.test.ps1 -WritePolicy` | 264 checks, exit 0; W1a regenerated after final source edits | not required |
| `-File HA\s8-producer-policy.test.ps1` | 264 checks, exit 0 | 264 checks, exit 0 |
| `git diff --check` | exit 0 | shell-independent |
| Mutation-table anchor inspection | 121 mutants, every module anchor matches exactly once | shell-independent |
| `-File HA\qualify-disposable-writer.test.ps1`, through the C: checkout alias | exit 1 at pre-existing checkout-root equality guard; no aggregate emitted | not required |
| `-File HA\qualify-disposable-writer.test.ps1`, canonical Q: spelling of this checkout | 3434 checks, exit 0 | not required |

The qualification guard compares Git's canonical Q: checkout root with the harness's script-root
spelling. The supplied C: working-directory alias names the same checkout but fails that comparison.
The required qualification run was therefore retried from the supplied canonical
`Q:\CopilotPool\worker-work-cpc-mahpa-z9s8k\8d060158a96c46099fbcae2269c6bcdb-a1\checkout`,
without changing the suite or using a different checkout.

W1a was regenerated only by the requested `-WritePolicy` command, after the transport source
became stable, then checked without that switch on both shells. It is 10324 bytes, SHA-256
`6df3aa5836a1a3f152b241918dd0cba23f5f928b714875b5c890e945963512f8`.

The initial four R2b red cases were seams, runner ordering, persisted effect stop and runner
readback/persistence refusals, with both new functions stubbed in the checked-out allowed module.
Later in-memory attempts to replay the final red suite were not usable evidence: a fully encoded
suite exceeded Windows' command-line limit, then a dynamic script block lost PSScriptRoot, and
replacing that path caused existing fake-closure script-scope failures. Those attempts exited 1;
they are not claimed as behavioral red runs. The original on-disk stub red is the red-first evidence.

The final probe mutation command is `-File HA\s8-safety-probes.test.ps1 -Mutants -MutantIds <lane>
-Scratch "$env:TEMP\vlite-r2b-final-<engine>-<index>"`, on each engine with index 0, 1 and 2.
The IDs are S00 followed by the 121 table IDs, distributed by ordinal index modulo 3:
41 entries (including S00), 41 mutants and 40 mutants. Each lane runs the full 2066-check suite
before mutation, then the full suite for each selected mutant, and hashes the checkout's HA
scripts and safety document to verify that mutation did not edit them.
All six final lanes exited 0. On **each shell**, all **121** probe mutants were behaviorally
killed (the original 98 and W01-W23), **S00 survived**, and the checkout hashes stayed unchanged.
The lane totals were 40 killed/1 control, 41 killed and 40 killed; no parser failures, missing
anchors, survivors or equivalence waivers. W17 is killed by the persisted-effect stop case;
W18 by persisted PUT-refusal propagation; W16 by runner ordering; the other wiring mutants
by the exact seam request/answer and persistence assertions.

Transport tests cover the seven targets and both headers, all refusal filters, exact octets
(including a response BOM), provider error-code preservation, 202/429/5xx non-replay and operation
header non-following, bounded/deadline-failing response bodies through a fake HttpClient handler,
only owned app/job lists, pinned same-endpoint pagination and malformed/foreign continuations.
All 45 transport mutants were killed on both engines, with P00 surviving and source hashes unchanged.
The 4138 transport mutation assertion count was read by dot-sourcing the suite and inspecting
`$script:Checks`; its regular mutant output reports the killed/control totals.

The final canonical-path qualification run passed 3434 checks. No required check remains
unrun or blocked. Live Azure/ARM requests, CI dispatch and dependency installation were
prohibited and not attempted; qualification on 5.1 and unrelated Rust/Python suites were not
requested. Existing live authorization refusals remain unchanged.

Final `git diff --check` passed. `git status --porcelain --untracked-files=all`, checked against
the explicit allowed-path list, contains exactly nine permitted files and no other changes.
All named probe scratch roots and the unused snapshot were removed; completed lanes had already
removed their individual mutant copies. No commit, push or branch switch was made.
