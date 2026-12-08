# DD-009 S8 -Mode Run's composition: S3's slice (batch 74)

S3, 2026-12-07. This builds S3's half of the design note, `dd009-s8-run-composition.md`, as the coordinator ruled it.
The rulings are in that note's section 9, and the Q13 budget in its section 10. It is on `mahpate-ha-s3-run-composition`:
the note (`312b7f14`), then batch 73's head `fb77f974` merged (`fa24fea7`), then this slice. A bare file name is in
`deploy/azure-container-apps/ha/`.

There are two deliveries. Delivery A (`6b93849f`), the composition and the replay, runs from "What it adds" to
"Residuals and handoffs". Delivery B, Run mode, the d9 reads and the six review fixes, is the last section, "Delivery B".
Where B moved a piece from the CI child to S3, B's text supersedes A's.

## What it adds

- **`s8-github-replay.ps1`** (new). The capture document `vlite.s8-github-capture/1`, the memoizing recorder, the
  replay sender, the producers' runner, `-Mode Capture`'s core (`Invoke-VLiteS8GitHubCaptureRun`) and R6's pre-check
  (`Test-VLiteS8RunCiEvidence`). This is the note's sections 2.3 to 2.5, and its section 9.1 for the interface.
- **`s8-run-composition.ps1`** (new). C0 to C6 (`Invoke-VLiteS8RunComposition`), the wiring check
  (`Assert-VLiteS8RunCompositionWired`), the gate names (`$script:VLiteS8RunCompositionGates`) and the Plan list
  (`Get-VLiteS8RunCompositionCommands`). This is the note's sections 4.2 and 5.
- **Their suites**, `s8-github-replay.test.ps1` and `s8-run-composition.test.ps1` (new).
- **`s8-ordinal.test.ps1`.** Both modules join `$scanned`, which now holds 25 names, each with 0 violations.
  `$pending` keeps its nine, and `$pendingFrozen` is unchanged.
- **The note's amendment.** The rulings as built (section 9), the Q13 budget (section 10), sections 2.4, 2.5, 4.2, 4.3
  and 5.4 brought into line, and two residuals.

No existing module changes, and nothing calls the new modules yet. QDW's load list, Run's sequence, the Capture CLI,
v9's admission, `ci.yml`'s lists, W1a and `Get-VLiteS8D9QueryUrls` are the CI child's (the note's section 7).
Until `Get-VLiteS8D9QueryUrls` lands, `Assert-VLiteS8RunCompositionWired` names it, so Run's R1 refuses.

## The suites

### `s8-github-replay.test.ps1`: 156 checks

The suite runs offline. It uses `s8-d9-prerequisites.test.ps1`'s fake GitHub, with W2's own s7 job, and the real
producers, W3 then W2. Its run folder is a private evidence directory under the temp directory, removed in a `finally`.
1. **The capture.** The producers' own requests are answered once each: 14 exchanges in first-request order, kept as 11
   distinct body files and the canonical document. A second capture into the same folder refuses
   `s8_evidence_dir_refused: exists`.
2. **Read back and replayed.** The producers judge the same bytes, at the capture's time, and produce the same records.
3. **The replay sender.** It answers exactly the capture's requests, by URL, step and anonymity, compared ordinally.
   A URL with U+00AD, U+200B or a trailing space refuses; so does the URL or the step in another case, another step,
   or the other anonymity. Another `MaxBytes` refuses, and each answer is a copy. A replay that served 2 of 14 exchanges
   refuses `unused exchange`.
4. **The recorder.** The first live answer to each request is kept, with its bytes and its two headers.
5. **The document's rules, each refused alone:**
   - the schema;
   - its members: extra, missing, or in another case;
   - the run attempt: another repository, run or attempt, or the run as text;
   - the commit, the capture time, no exchanges, and a request twice;
   - each exchange's:
     - step and anonymity, both ways;
     - URL: http, user information or a fragment;
     - status;
     - Content-Type: none, or two;
     - Location: none, http, or not a list;
     - bound: 0, or over 64 MiB;
     - body: named for other bytes, over its bound, or an uppercase SHA-256;
   - the canonical form: whitespace, a trailing LF, U+00AD in a step, a BOM, or bytes that aren't UTF-8.
6. **Reading the pin:**
   - `ciEvidence`: without its capture, an extra member, the attempt as text, a run past 2^53-1, a repository with `..`
     or U+00AD, or a member in another case;
   - a `Record` that isn't `ciEvidence.capture`, or a capture pinned by another SHA-256;
   - another candidate;
   - each body file: replaced by bytes of its length, missing, or with its length misstated.
7. **The replay used.** Each case has R6's pre-check over an edited capture:
   - a capture missing its last log refuses with the producer's message and the replay's rule;
   - an exchange no producer asks for refuses `unused exchange`;
   - a log edited past the pin meets W2's own check;
   - another commit, or another repository than W1b's, refuses.

   W2's `captured_unix_ms` is the capture's time.
8. **The capture run refuses before writing.** It refuses a candidate in capitals, inputs that carry a capture or aren't
   a map, W1b of another repository, a local or missing clock, no sender, and a producer's refusal. None of them
   writes anything.
9. **The pins.** The constants the note and the CI child rely on.

### `s8-run-composition.test.ps1`: 251 checks

The suite runs offline. Each collaborator is a stub that records its calls in one log; the D9 candidate assembler, C4's
retention and the archive-target projection are the real ones:
1. **Wiring (R1).** Every function both modules call is in the table, with its named parameters, as derived from both
   modules' syntax trees. A missing function or parameter is named.
2. **The happy path.** C0 to C6 run in order. The Context's eight fields and the eleven seams with `Retention` are each
   from their sources. `RequestStep` uses the fixed-name publisher and no reader. D9's arguments include the gated
   request step. The suffix's collection reads the ledger file as it is then.
3. **C3's candidate,** as `New-VLiteS8D9Candidate` builds it. The window is Q7's. WP-B1's digest is computed over the
   product's `APPROVAL` bytes, read from `wp_b1_tests.rs`. C4, the retained archive target and W1b, the capacity
   references, and S7 are all checked.
4. **C0's refusals,** with nothing gated or sent:
   - each of the four senders, the gate, the clock or the sleep missing;
   - an empty W1b, or no W1a;
   - phase 2's shape, or a BLOCKED foundation, or `CANDIDATE` with U+00AD;
   - a binding the expectation would not rebuild;
   - an inputs scope with U+200B;
   - a capture of another commit, or with U+00AD;
   - the window's limits;
   - a missing ledger or record.
5. **C1 to C4's refusals and stops,** each keeping what was reached:
   - a spent window at each of the four gates;
   - a producer's refusal, with the replay's record kept;
   - Q6's w0 projection and trailing LF;
   - Q12's digest, result and missing ledger.
6. **Q7's window at its bounds.** A span of exactly 36,300 s is admitted, and 1 s more refuses. An expiry equal to now
   refuses, and 1 s later is admitted.
7. **C4, the successor:**
   - no answer, 408, 429 or 503 is read again, 15 s apart, three GETs in all;
   - three without an answer refuse `successor unanswered`, and a 404 refuses at once;
   - `FQDN`, `fqdn` with U+00AD, an empty FQDN, no FQDN, a number, or a body that isn't JSON refuses;
   - a `backend-trust` without an audience refuses.
8. **C6.** The campaign's stop passes through, and the record keeps it with the campaign's result. One D9 attempt
   takes the gate once.
9. **Plan.** 32 commands for the producers, 9 for the composition, 16 for d9 and 6 for the suffix. The C4 scans are
   listed once per caller, the d9 output reads are `Get-VLiteS8D9QueryUrls`'s, and the successor read is w0's exact
   GET.

The CI child's `Get-VLiteS8D9QueryUrls` doesn't exist yet. The suite defines a labelled stand-in only while it is
absent (`:118-125`) and then prints `NOTE: Get-VLiteS8D9QueryUrls is the suite's stand-in until the CI child's lands`.
Once the real one loads, section 9 checks the list against it.

## Executed offline evidence

Both suites ran on pwsh 7.6.10 and Windows PowerShell 5.1.26100.9711, in this branch's worktree on `fa24fea7` with this
slice. The final blobs:
- the replay module `fc556969`, and its suite `a25c0590`;
- the composition module `2634fa48`, and its suite `e86ceb59`;
- `s8-ordinal.test.ps1` `bee9d0f8`.

### Red first

Each suite was run against a stub of its module. The stub is generated from the module's syntax tree: every statement
is kept, and every function body is replaced. Each module was restored from its backup afterwards, and its SHA-256
checked.

| Run | Stub | Result, on pwsh and 5.1 alike |
|---|---|---|
| replay | every function loads and returns nothing | exit 1, at section 1's first check: `the capture returns its record, with its document written` |
| composition | every function loads and returns nothing | exit 1, at section 1: `a missing function is named (got '', wanted 's8_run_refused: not wired: Get-VLiteS8TargetValue')` |
| `s8-ordinal` | the suite as at `fa24fea7`, with both modules present | exit 1: `the modules found are not s8-ordinal.test.ps1's pinned lists: unlisted: s8-github-replay.ps1; unlisted: s8-run-composition.ps1` |
| green | the modules | replay 156, composition 251, `s8-ordinal` 230 (25 checked, 9 pending) |

The replay suite's first check was added for its red. Against the stub, its first comparison had failed inside the
suite's own helper (`s8_c4_refused: canonical-profile` on `$null`), not on an assertion. An earlier red, against a
stub whose functions throw `not implemented`, stopped each suite at its first case on that throw.

Both suites stop at their first failure, so a red run shows only the first failing case. The per-check evidence is the
mutant tables: each mutant dies on its named check.

### Mutants

Run with `-Mutants`. Each mutant reruns the whole suite in a new process of the same shell, against one exact text
replacement in the module. The control changes only a comment.

**The runners now enforce the kill rule.** Under `-Mutation`, a script-level `trap` prints one `DECIDING` line from
the error's first stack frame:
- `assertion`: the suite's `Assert`;
- `refusal (<function>)`: an `s8_*_refused:` or `s8_*_stopped:` error thrown outside the suite file;
- `other`: anything else.

The runner fails a mutant killed by `other` as `SCAFFOLD`, and one that fails to load as `BROKEN`. This found three
malformed composition mutants, which the first table's last-line check had passed:
- `bindingCheck` and `foundationDigest` were left as `[string]::Equals(x, $true)`. One died on PowerShell's overload
  error, and the other turned into "always refuses".
- `ledgerFresh` died on a conversion error.

Each now replaces the whole check, or reads the ledger from the readback, and dies on its own assertion. In the replay
suite's first pwsh run, `bodyHash` survived: its case's tampered body changed the length, so the length check caught
it first. The case now flips one byte and keeps the length.

**Final: replay 24 killed and composition 27 killed, both controls surviving, on pwsh and on 5.1.** Each mutant dies on
the same deciding check on both shells, and the two shells' outputs are identical line for line.

| Replay mutant | What changes | Killed by |
|---|---|---|
| `keyAnonymity` | the replay key drops anonymity | `the jobs page asked anonymously refuses` |
| `keyStep` | the replay key drops the step | `the URL under another step refuses` |
| `replayOrdinal` | the index compares with `InvariantCulture` | `a URL with U+00AD refuses` |
| `replayListed` | an unlisted request is answered | `a URL with a trailing space refuses` |
| `replayMaxBytes` | another `MaxBytes` is answered | `another bound refuses` |
| `answerCopy` | the answer shares the capture's bytes | `a caller that edits an answer changes nothing kept` |
| `unusedCheck` | no unused-exchange check | `a replay that served 2 of 14 exchanges refuses` |
| `recorderMemo` | the recorder sends a repeated request again | the module's refusal, `s8_github_replay_refused: capture has a repeated request`: the capture's own reader refuses what the recorder kept |
| `membersOrdinal` | members compared case-insensitively | `a member named in another case refuses` |
| `canonical` | no canonical-form check | `a document with whitespace refuses` |
| `anonymousRule` | no anonymity rule | `an anonymous jobs page refuses` |
| `jsonType` | no Content-Type rule | `a JSON answer without a Content-Type refuses` |
| `location` | no Location rule | `a redirect without a Location refuses` |
| `repeated` | no repeated-key check | `a request twice refuses` |
| `runMatch` | no run ID check | `another run refuses` |
| `headMatch` | no commit check | `another commit refuses` |
| `bodyName` | no body name check | `a body named for other bytes refuses` |
| `bodyHash` | no body SHA-256 check | `a body file replaced by bytes of its length refuses` |
| `bodyLength` | no body length check | `a body's length misstated refuses` |
| `pinnedRecord` | `Record` not checked against `ciEvidence.capture` | `a Record that is not ciEvidence's capture refuses` |
| `policyRepository` | W1b's repository not checked | `W1b of another repository` |
| `precheckHead` | the pre-check's commit not checked | `a capture of another commit` |
| `precheckHint` | the replay's rule not appended | `a capture missing the last log: the producer's refusal, with the replay's rule` |
| `replayClock` | the replay's clock is not the capture's time | `the replay's prerequisites are the live run's` |

| Composition mutant | What changes | Killed by |
|---|---|---|
| `gateProducers`, `gateSuccessor`, `gateCampaign`, `gateAttempt` | each gate call removed | `C0 to C6 in order: ...`, the call log |
| `nullSender` | a missing `-EvidenceLogSend` admitted | `no EvidenceLogSend refuses` |
| `bindingCheck` | the expectation's binding not compared | `a binding phase 2's expectation would not rebuild` |
| `identityCheck` | the scope ID not compared | `an inputs scope with U+200B refuses` |
| `captureHead` | the capture's commit not compared | `a capture of another commit refuses` |
| `archiveRole` | w0's client ID projected | the module's refusal, `s8_run_composition_refused: archive target`, on the happy path |
| `archiveDigest` | the digest not checked | `Q6: a binding that names w0's projection` |
| `skew` | no 300 s skew | `Q7: valid from now - 300 s, expiring at the window's end + replicaTimeout + 300 s` |
| `spanBound` | the bound 100 s longer | `a span 1 s longer refuses` |
| `replicaTerm` | `replicaTimeout` dropped from `Expires` | the Q7 check above |
| `approval` | the approval's members reordered | `WP-B1: the seed authorization with the approval's digest over its exact bytes` |
| `foundationDigest` | the packet's digest not compared | `Q12: a packet whose digest is not phase 2's` |
| `foundationResult` | the packet's result not checked | `Q12: a packet read back that is not CANDIDATE` |
| `successor408`, `successorReads`, `successorSleep` | a 408 not retried; 2 GETs; 1 s apart | `no answer, then a 408, then the app: three GETs, 15 s apart` |
| `memberOrdinal` | members looked up case-insensitively | `the FQDN named FQDN` |
| `ledgerFresh` | the collector's ledger bytes from the readback, not the file | `C0 to C6 in order: ...` (the log records each collection's ledger length) |
| `fixedPublisher` | `RequestStep` publishes through the retention publisher | `the request step publishes through the fixed-name publisher, onto phase 2's ledger` |
| `d9Result` | D9's `Result` is a new map | `the D9 step's result is the record's, attempts included` |
| `d9Shape` | D9's collector returns the packet | `d9 attempt 1: CollectLive returns exactly one byte[]` |
| `campaignResult` | the campaign's `Result` is a new map | `the campaign's Result is the record, and the composition returns it` |
| `stopKept` | the record keeps no stop | `no Transport: the record keeps the refusal` |
| `wiredParameter` | missing named parameters not reported | `a function without a parameter passed by name is named` |

### The other suites, both shells

At the final tree. The composition suite printed its stand-in `NOTE` on both shells.

| Suite | pwsh | 5.1 |
|---|---|---|
| `s8-github-replay.test.ps1` | 156 | 156 |
| `s8-run-composition.test.ps1` | 251 | 251 |
| `s8-ordinal.test.ps1` | 230 (25 checked, 9 pending) | 230 |
| `s8-github-capture.test.ps1` | 291 | 291 |
| `s8-s7-provenance.test.ps1` | 290 | 290 |
| `s8-d9-prerequisites.test.ps1` | 201 | 201 |
| `s8-d9-candidate.test.ps1` | 160 | 160 |
| `s8-d9-step.test.ps1` | 794 | 794 |
| `s8-campaign-seams.test.ps1` | 1116 | 1116 |
| `s8-producer-policy.test.ps1` | 275 | 275 |
| `qualify-disposable-writer.test.ps1 -D3Only` | 98 | 98 |

The full QDW suite and S2's `s8-campaign.test.ps1` weren't run, since neither file changed. W1a is unchanged: QDW loads
neither new module yet.

### Static checks

- Both modules parse on both shells and are ASCII.
- `s8-ordinal` finds 0 violations in either.
- The composition's wiring table equals the calls derived from both modules' syntax trees (section 1 of its suite, on
  each run).
- QDW's D3 guard (`qualify-disposable-writer.test.ps1 -D3Only`) passes with both modules present.

### The fix the suite found

The composition suite caught one bug in the module, in the Plan list. `Get-VLiteS8D9QueryUrls` returns its `string[]`
with a leading comma, so `@(Get-VLiteS8D9QueryUrls $Plan)` was a one-item array that held the whole list. The module now
casts the result instead: `[string[]](Get-VLiteS8D9QueryUrls $Plan)`.

## Residuals and handoffs

- **The CI child.** `Get-VLiteS8D9QueryUrls`, QDW's two dot-sources, Run's sequence (R0 to R14), the Capture CLI and
  `s8-capture-inputs` v1, v9's `ciEvidence` admission, `ci.yml`'s two new suites on both shells, and W1a's regeneration
  once QDW loads the modules. Run passes R4's W1b bytes as `-AcceptorPolicy` and R3's W1a bytes as `-ProducerPolicy`.
- **The note's residuals:** the signed redirect URL, unreferenced objects, the mutable CI run, Run's unprobed grants
  (Q11), and the window as a gate rather than a guarantee (Q13).

## Delivery B: Run mode, the d9 reads and the six review fixes

S3, 2026-12-07. Both reviews of `6b93849f` came back. The coordinator's code review was CLEAR, with no Critical, High or
Medium finding, and S2's cross-review against the campaign contract found that it HOLDS. The coordinator routed six
fixes from them. It also moved two pieces from the CI child to S3: Run's sequence, R0 to R14 (the note's sections 4.2
and 4.3), and the d9 reads in Plan and scope (sections 5.3 and 5.4). Then it added one check to R2: a run folder too
long for the export refuses. Last came its R5 constraint: R5 passes the go map's `landed` on as it is, pinned through
the real go v2, for which this branch merges S7a's `7f0eb0f5` (a true merge, at the coordinator's ruling), then S7a's
`fce05560`, its fix for a load failure this delivery's regression found. This delivery is on
`mahpate-ha-s3-run-composition` after `6b93849f`, with batch 73's head `9f0014d8` and S7a's `fce05560` merged.

### What it adds

- **`s8-run-mode.ps1`** (new). `Invoke-VLiteS8RunMode` (`:309`) is R0 to R14 and section 4.3's outcomes, in the
  rehearsal's shape (`Invoke-VLiteS8Rehearsal`, `s8-rehearsal.ps1:443-602`). Every live part is one of 17 named seams
  (`:81`) or an existing function, so QDW's `-Mode Run` only calls it and prints what it returns. Its other functions:
  - `Assert-VLiteS8RunModeWired` (`:111`), R1. It checks each function a default seam calls and each one Run calls
    itself, with the parameters Run passes it by name (`:86-109`), then the composition's own check. Every missing name
    is in one refusal.
  - `Get-VLiteS8RunModeSeams` (`:139`): the seams by their exact names. An unknown name, or a seam that isn't a script
    block, refuses.
  - `Get-VLiteS8RunEvidenceNames` (`:216`) and `Get-VLiteS8RunExportPathLength` (`:236`): R2's bound for the export's
    paths, the coordinator's addition (below).
  - `Assert-VLiteS8RunModeLanded` (`:252`): R5's check of the go's landed list, which returns nothing (below).
  - `Get-VLiteS8RunModeRows` (`:263`): section 4.3's `rows=`, the campaign's rows counted per status.
  - `Get-VLiteS8RunModeExitCode` (`:284`): Q9's exit code, the one place the CLI's exit comes from.
- **`s8-plan-commands.ps1`.** `Get-VLiteS8D9QueryUrls` (`:797`) builds d9's four read templates: for each job of d9's
  pool in plan order, the accepted marker's read, then the refused marker's. The plan's d9 jobs must be exactly that
  pool, numbered from 0 (`$script:VLiteS8D9QueryRefusal`, `:795`).
  - The template rules move out of `Get-VLiteS8CampaignScopeQueryUrls` into `Get-VLiteS8ScopeQueryTemplate` (`:739`),
    which both builders call.
  - `Get-VLiteS8CampaignScopeQueryUrls` keeps its 18 templates (`:757`). `Assert-VLiteS8CommandScope -Campaign` admits
    d9's four after them (`:915`), and the composition's Plan list takes them from the same function.
  - The module stays in `s8-ordinal.test.ps1`'s frozen `$pending`, so the ordinal scan skips it. The new code compares
    ordinally, and the suite pins that (`stepOrdinal` and `stepCase` below).
- **The composition** (`s8-run-composition.ps1`), with the review fixes below:
  - C0 admits `-Landed` and `-NotBeforeUtc` (`:273-274`);
  - the foundation readback keeps the refusal it used to relabel (`:193-221`);
  - the header says which checks are C0's, and that the campaign's own input check runs at C6.
- **The suites.** `s8-run-mode.test.ps1` and `s8-plan-commands.test.ps1` are new, and `s8-run-composition.test.ps1`
  grows from 251 checks to 310. Its stand-in for `Get-VLiteS8D9QueryUrls` is gone: the real one now loads with QDW.
- **`s8-ordinal.test.ps1`.** `s8-run-mode.ps1` joins `$scanned`, which now holds 26 names, each with 0 violations.
  `$pending` keeps its nine, and `$pendingFrozen` is unchanged.
- **The note.** Sections 4.2 and 4.3 as built, R5 as the coordinator constrained it, section 5.4's d9 reads, section 7's
  write scope as the coordinator moved it, the cites in sections 9 and 9.1 (QDW's after S7a's merge), and section 10's
  budget with S2's commit G.

At this delivery's head, nothing called `Invoke-VLiteS8RunMode` yet, and QDW's Run still refused at `VLiteS8LiveRefusal`
until S7a wired it (the handoffs below; the coordinator's re-split 3 moved the CI child's batch-74 QDW hooks to S7a). As
of batch 74's hooks (S7a's `f3a0e8df`, on `mahpate-ha-s7a-b74-hooks`), QDW loads `s8-run-mode.ps1` and its Run
dispatches to `Invoke-VLiteS8RunMode` (`qualify-disposable-writer.ps1:3727` and `:3604` there).

### The review fixes

| Fix | What changed | Pinned by | Mutants |
|---|---|---|---|
| F1 (S2, Medium): pin the contract offline | The suite's stub campaign calls S2's real `Assert-VLiteS8CampaignInputs`, then the real `New-VLiteS8CampaignRows`, over the composed Context and seams. The fixture's phase 2 gains what that check reads: the seed step's window, transfer-report's line and its retained reference, and the seed receipt at E=1, all under the binding's lineage. The plan gains `environmentId`, and the successor's FQDN starts with w0's app name, as CR-I8-2 requires. | `the composed Context passes the campaign's real input check (Assert-VLiteS8CampaignInputs) and its rows`. Then five pins of what the real check derived (the lineage, w0's app and the bootstrap's key; notBeforeUtc; the seed window; the route receipt's digest; transfer-report's lineage and report ID), and one row per scenario. | `lineageFromInputs`, `notBeforeWrong`, `otherAudience` |
| F2 (S2): admit at C0 | C0 runs the campaign's own checks on `-Landed` (`New-VLiteS8CampaignRows`) and `-NotBeforeUtc` (`ConvertTo-VLiteS8CampaignTime`) before anything is gated or sent. Their refusals are the campaign's (`landed`, `time`); nothing is forked. Run's R5 passes the go map's own `landed` list on: none is `@()`, and one name is a one-element array (R5's subsection below). | Seven C0 cases (no list; an unknown name; U+00AD; U+200B; no time; a time without an offset; a local time), each refusing at C0 with nothing else reached. An empty list with R8's UTC time is admitted and reaches the campaign as an empty `string[]`. Run mode's section 8 pins R5. | `landedAtC0`, `notBeforeAtC0`; Run mode's R5 mutants (below) |
| F3 (S2): keep the inner message | `Read-VLiteS8RunCompositionFoundation` refuses `foundation readback: <what refused>`. Its own refusals name their rule, and the store's refusal is kept as it is. No token can reach it: the store's request (`Invoke-VLiteS8EvidenceRequest`, `s8-evidence-store.ps1:354-359`) drops every sender exception unread and throws only its own fixed text. | Six Q12 cases, each with its whole message. The store's real reader over a sender whose refusal carries a token: the message is the store's own `readback`, and neither it nor the record holds the token. | `readbackInner`, `readbackOwn` |
| F4 (S2): document and pin | No module change. A stop at gate `d9-attempt` leaves `composition.d9.attempts[i]` with outcome `started` and `n` and `job` null, and `composition.stop` names the gate. D9's real step records each attempt as started before its gated request step runs (`s8-d9-step.ps1:306-317`). By then its candidate is retained, and no request step has run. | A case through D9's real step, swapped in for its stub. | None: it pins behaviour that already held, so it isn't failing-first. `gateAttempt` still dies on the call log. |
| Low 1: Q6 before retention | No module change: C2 already refused before retaining anything. | In both Q6 cases, `composition.retained` is `$null` and the log shows no publish. | `q6AfterRetain`, the reviewer's |
| Low 2: the `-Log` publisher | No module change. | `producers.PublishLog` is the same object as the `-Log` publisher, and never the JSON publisher. | `logPublisher`, the reviewer's |

### R2's export bound (the coordinator's addition)

**Why.** The export at R13 writes each blob it lists to `<OutputRoot>\s8-evidence-export\blobs\<the name's segments>`
(`s8-evidence-export.ps1:276`, `:280`). It refuses any local path over 240 characters (`:235`), a MAX_PATH guard. Run's
`OutputRoot` is the run folder's next free `export-<k>` (`Invoke-VLiteS8RehearsalExport`, `s8-rehearsal.ps1:342-353`).
So a run folder that is too long would refuse only at the export, after hours of live work. S7a found this with a long
pool TEMP.

**The bound, from code.** R2 refuses, before any Azure call, a run folder under which the longest export path would pass
240 (`s8-run-mode.ps1:328-329`). `Get-VLiteS8RunExportPathLength` (`:236`) builds that path as the exporter does, with
`[IO.Path]::Combine` and each name's segments:
- **The export folder** is the last one the run can take, `export-99`: `New-VLiteS8RehearsalExportFolder` takes the
  next free index up to `$script:VLiteS8RehearsalExportLimit`, 99 (`s8-rehearsal.ps1:50`, `:311-322`). That costs one
  character against `export-1`.
- **The names** come from `Get-VLiteS8RunEvidenceNames` (`s8-run-mode.ps1:216`), every form the store writes the run's
  container under, each at its longest, under the run's prefix `s8/` (`QDW:2104-2110`):
  - an object, `s8/objects/<64 hex>`, as the readiness probe's reserved name (`s8-evidence-store.ps1:90`): 75
    characters;
  - each request of the request-step table and the two fixed names, through the store's own
    `Get-VLiteS8EvidenceFixedNames` (`:336-352`): at most 33;
  - a revocation marker, `s8/control/v1/revoked/<64 hex>.json`, built and checked against the store's
    `$script:VLiteS8EvidenceRevokedPattern` (`:98`): 91, the longest.

  The product's consumed markers, `s8/requests/v1/consumed/<step>/<n>.json` (`drv_request.rs:392`), are at most 37.
  The function refuses `s8_run_refused: evidence names` if the prefix, the reserved name or the pattern isn't loaded as
  a non-empty string, or if the pattern no longer admits its marker.
- **The arithmetic.** After the run folder come `\export-99` (10), `\s8-evidence-export` (19), `\blobs` (6) and
  `\s8\control\v1\revoked\<64 hex>.json` (92): 127 characters. A run folder of up to 113 characters fits, and 114 or
  more refuses.
- **The margin.** A run folder like `Q:\vlite-s8-runs\<run ID>`, go-1b's shape, is 29 characters, 84 under the bound.
  The suite's own run folders sit under `<TEMP>\vlite-s8-rm-<12 hex>\runs\<run ID>`, 43 characters after TEMP. Its
  113-character fixture folder needs a root name of at least 5 characters, so the suite needs a TEMP of at most 69
  characters; a longer one fails that fixture's own check, by name.

**Pinned against the exporter itself.** Under a 113-character folder's `export-99`, the real
`Assert-VLiteS8EvidenceExportNames` admits all 18 names, with its longest path exactly 240, and the real
`Get-VLiteS8EvidenceExportClass` classes each one as the run's. Under a 114-character folder's, it refuses `name`. So if
the exporter's bound changes, or its layout's length does, the suite fails.

**The refusal** is `s8_run_refused: the run folder is too long for the evidence export: its longest export path would be
<n> characters, and the export refuses one over 240 (s8-evidence-export.ps1)`.

### R5's landed chain (the coordinator's constraint)

**Why.** S2's landed-chain probe, which the coordinator verified at `7f0eb0f5`, found that QDW's live gate
(`Assert-VLiteS8LiveGo`) calls `Test-VLiteS8Go` and discards its map, so Run's live gate never sees go v2's `landed`. The
coordinator's constraint:
- R5 reads the go through its own Go seam, of the Image and Rehearsal shape, at the candidate;
- it keeps the returned map;
- it passes `$go['landed']` straight to the composition's `-Landed`. Through a function's return an empty list would
  become `$null`, which the campaign refuses, and one name a bare string.

**What held, and what changed.**
- R5 already had its own seam, the exact shape the coordinator gave (`s8-run-mode.ps1:149`). It calls it at
  `candidateSha`, which R3's `Test-VLiteS8Inputs` ties to the executing checkout's HEAD, the HEAD the live gate checks.
- But `landed` went through `Get-VLiteS8RunModeLanded`'s return. The return kept the list intact (`return ,$landed`,
  pinned for none and one name), but it was a copy through a function's return, against the constraint. Now
  `Assert-VLiteS8RunModeLanded` (`:252`) only checks:
  - the list must be the `string[]` that `Test-VLiteS8Go` returns, so an `object[]` refuses where the copy used to
    admit it;
  - each name is admitted by the campaign's own check.

  It returns nothing. Run takes the map's own list (`:352`) to `run.json` (`:384`) and to the composition's `-Landed`
  (`:433`).

**Pinned through the real go v2.** At the coordinator's ruling, this branch merges S7a's `7f0eb0f5` (a true merge, no
cherry-picks), so the suite runs R5's default Go seam through the real `Test-VLiteS8Go` on both shells:
- the scratch repository holds a reviewed commit and four record-only children, each a go record built by the real
  `New-VLiteS8GoRecord`, committed half an hour before the suite's clock;
- three name only Run, attesting `[]`, `[K2b]` and `[K2b, S5 slice E]`, and each run ends done. The composition and
  `run.json` get exactly that `string[]`, the go map's own object, and `run.json` on disk records the names;
- the fourth names only Image and Rehearsal, and Run refuses with the go's own `s8_go_refused: mode-not-named`.

**R3, with S7a's admission merged.** R3's refusal without `ciEvidence` is pinned to v9's admission text, QDW's
`$script:VLiteS8NoCiEvidence`, now that both are in the tree.

### The suites

#### `s8-run-mode.test.ps1`: 667 checks

The suite runs offline, over recording seams, in an admitted private run folder under the temp directory that a
`finally` removes. Its scratch folder's name is short (`vlite-s8-rm-` and 12 hex), so every run folder in it stays well
under R2's export bound. The inputs have s8-inputs version 9's shape, with `ciEvidence`. The `Validate` seam stands in
for `Test-VLiteS8Inputs`, so R3's cases stay exact; S7a's v9 admission is merged here.
1. **R0.** Without the attestation, Run refuses first, says the group isn't attested, and writes nothing. No transport
   refuses.
2. **The seams.** The 17 names, in order. An unknown name refuses: `Bogus`, `validate`, and `Validate` with U+00AD or
   U+200B. So does a seam that isn't a script block. The `Senders` seam is phase 2's own, and it refuses without them.
3. **The default seams.** Each calls its live function with Run's arguments and nothing else. `Test-VLiteS8Go` is
   called with `-Mode Run`, `New-VLiteS8EvidenceSender` with `-Log`, and cleanup with the two observations. The default
   clock is UTC.
4. **R1.** This checkout is wired. R1's table is derived from the module's syntax tree: exactly the functions it calls
   from elsewhere, each once, and exactly the parameters it passes each one by name. Only phase 2 and the composition
   take splatted arguments, and their keys are checked against the real functions' parameters. A missing function or
   parameter is named, all in one refusal, with the composition's missing names joined in, and a replaced seam needs
   nothing. At the run, with every seam replaced, a missing function Run calls itself still refuses.
5. **R2.** Fourteen refusals:
   - an ordinary folder, one named by the run, a misnamed folder, inputs that aren't a map, and a private folder in a
     checkout;
   - a rerun after a phase-2 result, a campaign, a run or a rehearsal, or over a `run.json` folder;
   - an existing or empty ledger path, a ledger outside the run folder, or one in a folder inside it.

   A refused rerun writes nothing. Then the export bound (the coordinator's addition, below):
   - a run folder of 113 characters, whose longest export path is exactly 240, is admitted and runs to the end;
   - one of 114 refuses before anything else, with nothing written;
   - the names are exactly the 18 the store's tables give (an object, the 14 requests of the step table, the two fixed
     names and a revocation marker), and the export classes each one as the run's;
   - under a 113-character folder's `export-99`, the exporter's own name check (`Assert-VLiteS8EvidenceExportNames`)
     admits all of them, with its longest path exactly 240. Under a 114-character folder's, it refuses `name`;
   - the names refuse when the evidence prefix, the reserved object name or the revocation pattern isn't loaded as
     expected.
6. **R3.** Invalid inputs with their reasons, a malformed validation, and one without a verdict. No approval, or the
   approval's name with U+00AD. No `ciEvidence`, or its name with U+200B, with U+00AD or in another case. W1a refused,
   as text, or empty. W1a is read at the approval the inputs name. Run's refusal without `ciEvidence` is v9's admission
   text (QDW's `$script:VLiteS8NoCiEvidence`).
7. **R4.** A draft W1b (`Assert-VLiteS8CapacityListed`'s refusal), or W1b empty or as text. The listing is asked for
   the candidate and the capacity record's SHA-256. The real reader returns W1b's blob at a commit byte for byte. It
   refuses a malformed commit, a commit without W1b, one in capitals, and one with U+00AD.
8. **R5.**
   - Refused: a go refusal; a go result without `landed` or with `Landed`; `landed` as text, as an empty `object[]` or
     an `object[]` of a known name, with a number or a null; and no go result.
   - A landed name the campaign doesn't know, one with U+00AD or U+200B, an empty name, or a null in the `string[]`,
     refuses with the campaign's refusal.
   - The go is asked for the candidate, at the clock's time.
   - Nothing landed reaches the composition and `run.json` as an empty `string[]`, and one name as a one-element
     `string[]`. Two names arrive in order, and the composition and `run.json` hold the go map's own list.
   - Through the real `Test-VLiteS8Go` and R5's default Go seam, over record-only go commits in a scratch repository:
     `[]`, `[K2b]` and `[K2b, S5 slice E]` each end done, with that `string[]`, the go map's own, at the composition and
     in `run.json`, and `run.json` is written and records the names on disk. A record that doesn't name Run refuses
     with `s8_go_refused: mode-not-named`.
9. **R6.** A capture's refusal, a capture that isn't a map, and a producer's refusal. The capture is read from the run
   folder, as `ciEvidence` pins it, for the candidate. The producers replay that capture against W1b.
10. **R7 and R8.** A baseline mismatch, active seconds of zero or as text, no cleanup seconds, malformed senders, no
    log evidence sender, no run-actor probe, and a clock without UTC.
11. **The whole run.** It ends done and planned, with the campaign done and cleanup done, and exits 0.
    - The rows are counted in the campaign's order. R0 to R13 run in order, and `azureCalls` counts all six ARM
      requests.
    - The folder holds the three files, the export and the ledger. The result names each file by its SHA-256.
    - Phase 2 and the composition each take exactly R1's arguments, never `-AllowNoProducerPolicy`. Their senders and
      probe are built for Run and the candidate, and they share the window's one gate.
    - `campaign.json` is the composition's record.
    - `run.json` keeps the go, the landed names, the capture by its hash and none of its URLs, the window, the stop,
      the files, the export, the observations, the cleanup time and the outcome.
12. **Every other outcome.**
    - FAIL rows exit 2. An unknown status exits 1. The campaign's stop exits 1, with its rows kept.
    - The campaign's, the composition's and a producer's refusals are `refused`, and so is a stop spelled with U+00AD.
      So is a window spent at the composition's first gate.
    - Five unplanned stops, none of which runs the composition: the checkpoint's stop, another stop, phase 2 returning,
      the foundation's stop with U+200B, and a window spent in phase 2.
    - An unpersisted phase-2 result. No ledger, which leaves phase 1's cleanup. Cleanup refused, and an unreadable
      ledger. No export unless cleanup requires one, and a running execution observed.
    - An unforeseen failure after phase 2 is a reason under `unexpected`, never a throw, and `run.json` is still
      written. A caller's null record is replaced.
    - A cleanup over its allowance is recorded, and one of exactly 7200 s is no overrun.
13. **The exit code and the rows.** Twenty results, each changing one thing in the done run, and two results that aren't
    maps. The rows are counted in the campaign's status order, then any other status as first seen.

#### `s8-plan-commands.test.ps1`: 82 checks

The suite runs offline, over a phase-2 plan built from the run's own tables as `New-VLiteS8Plan` builds them, with the
approval Run requires:
1. **The builder.** `Get-VLiteS8D9QueryUrls` exists, and its two markers are S5's d9-accept contract's
   (`$script:VLiteS8D9StepContract`), the accepted one first.
2. **The templates.** There are four: d9-0's, then d9-1's, each the accepted marker's, then the refused one's. Each
   reads its job and its one marker only, names its execution once, and ends with its timespan.
3. **What the D9 step sends.** Each template, filled in, is the URL `New-VLiteS8D9StepReader` sends for that job after
   that final status: its one GET, with the execution and the timespan in place.
4. **The pool.** Refused: a plan without d9-1, with no d9 job, with a third, with d9's jobs out of order, with one
   numbered as text, or with one without its name. An entry whose step is `D9`, or `d9` with U+00AD, U+200B or a
   trailing space, isn't d9's, so the pool stands.
5. **The template rules.** A d9 query naming its execution twice, or not at all, refuses, and so does a d9 URL with a
   placeholder of its own.
6. **The scope.**
   - The composition's commands pass `Assert-VLiteS8CommandScope` under `-Campaign`, alone and with the campaign's own.
     Without `-Campaign`, or under `-Rehearsal`, they refuse at d9's first read.
   - `Get-VLiteS8CampaignScopeQueryUrls` still returns its 18.
   - Eight d9 reads refuse under `-Campaign`: one read for both markers, d9's line on work's job, every line of d9's
     execution, another workspace, a fixed timespan, the job as a placeholder too, and U+00AD or U+200B in the URL.

#### `s8-run-composition.test.ps1`: 310 checks

251 before. The new checks are the review fixes' pins above: section 2's happy path now passes the campaign's real input
check, section 4 gains F2's cases, section 5 gains F3's, L1's and the token case, and section 8 gains F4's.

### Red first (B)

Each suite stops at its first failure, so a red run shows only the first failing case; the mutants are the per-check
evidence.

| Run | Against | Result, on pwsh and 5.1 alike |
|---|---|---|
| Run mode | a stub of the module's five entry points, each doing nothing, through the suite's `-ModulePath` | exit 1 at section 1's first check: `R0: without the attestation, Run refuses (got '', wanted 'S8_REFUSED')` |
| `s8-plan-commands` | the new suite, against the module at `6b93849f` in a detached worktree | exit 1 at section 1: `Get-VLiteS8D9QueryUrls is defined (s8-plan-commands.ps1)` |
| composition, F2 | the new suite, against the module at `6b93849f` with the new `s8-plan-commands.ps1` | exit 1 at the first F2 case: `no landed list: reached (got 'C0,C1,C2,C3,C4,C5,C6', wanted 'C0')` |
| composition, F1 | the real input check in the stub campaign, before the fixture had phase 2's seed, report and receipt | exit 1 at section 2's first check: `the composed Context passes the campaign's real input check (Assert-VLiteS8CampaignInputs) and its rows (got 's8_campaign_refused: seed window', wanted '')` |
| L1 and L2 | the reviewer's `q6AfterRetain` and `logPublisher`, against the suite at `6b93849f` | both SURVIVE on both shells (`s8-run-composition: 251 checks passed`); the new suite kills both |
| `s8-ordinal` | the suite at `6b93849f`, with `s8-run-mode.ps1` present | exit 1: `the modules found are not s8-ordinal.test.ps1's pinned lists: unlisted: s8-run-mode.ps1` |
| R2's export bound | the suite with the export cases, against the module at `930a4a93` (before the check) | exit 1, after the 113-character case passed: `R2 a run folder one character too long for the export: refused (got 'S8_RUN_DONE', wanted 'S8_REFUSED')` |
| R5, the stricter check | the suite with R5's new cases, against the module at `b449140a` (before R5's change) | exit 1: `R5 landed as an empty object[]: refused (got 'S8_RUN_DONE', wanted 'S8_REFUSED')`. The copy admitted the `object[]` |
| R5, the real go v2 | a probe copy of that suite with section 8's stub cases removed, so the real go v2's cases come first, against the same module | exit 1: `R5 through the real go v2, landed nothing: the composition's list is the go map's own`. The copy delivered a new list, not the map's |

F3 has no separate red, since the composition suite stopped at F2's case first. Its mutant `readbackInner` restores the
old text and dies on its assertion. F4 pins behaviour that already held.

**The fix the guard found (B).** The first green run of `s8-ordinal.test.ps1` after the export bound refused one
violation, on both shells: `s8-run-mode.ps1:329: R2: $exportPath -gt $script:VLiteS8RunExportPathMax`. A plain variable
could hold text, and `-gt` would then compare by culture. Both operands are now cast to `[long]`, as R13's overrun check
already did, and the guard passes.

### Mutants (B)

Run with `-Mutants`, as in delivery A: each mutant reruns the whole suite in a new process of the same shell, against
one exact text replacement in the module, applied in memory. A mutant counts only when its deciding failure is the
suite's `Assert` or the module's own `s8_*` refusal; anything else fails the runner. The tables below are generated
from both shells' outputs, which name the same deciding check for every mutant. A character outside ASCII is written
`<U+XXXX>`, and the commit `acceptorCommit`'s check names, the checkout's HEAD, is written `<HEAD>`.

Where they ran: Run mode's at `a19d7cb6`, the merge of `fce05560`, so over the code this delivery pushes. The
composition's and plan-commands' ran over their modules and suites as committed in `9a168bb1`, which nothing has changed
since.

Two Run-mode mutants, `stopApproval` and `doneStatus`, die on the suite's first whole run (section 3). That check is a
`Same` on Run's own returned status, but it was labelled `fixture: the whole run with every seam replaced`, which reads
as scaffolding. It is now `the whole run with every seam replaced ends done`, and both shells' full runs were repeated
after the change. One export-bound mutant, `exportRequests`, which drops the requests and the fixed names, dies on the
names pin rather than the 114-character case: the revocation marker it keeps still sets the bound.

R5's mutants model the coordinator's constraint directly:
- `landedStraight` and `recordLanded` hand the composition and `run.json` a copy, which holds the same names. They die
  only on the identity pins, the go map's own list;
- `landedUnroll` passes the list through a script block's output, the hazard the constraint names: none becomes
  `$null` and one name a bare string;
- `landedType` admits any array, so an `object[]` passes;
- `goHead` asks the go at the run ID instead of the candidate.

`landedText` and `landedCopy` are gone with the function they mutated.

The first full run after R5's change found one scaffold kill, on both shells. `runWrite`, which writes no `run.json`,
died on the real-go subsection's read of `run.json` (`Could not find file`), and the runner refused it as `SCAFFOLD`.
Before R5 it died on the whole run's exit code. The subsection now asserts that `run.json` is written before reading
it (`fd76adde`), and `runWrite` dies on that assertion. The full runs on both shells were then repeated at
`a19d7cb6`.

**Run mode** (96 mutants; pwsh: `s8-run-mode mutants: 96 killed, the control survives`; 5.1: `s8-run-mode mutants: 96 killed, the control survives`)

| Mutant | What changes | Killed by, on both shells |
|---|---|---|
| `attest` | no attestation check | `R0: without the attestation, Run refuses` |
| `transport` | no transport check | `R0 transport: refused` |
| `wired` | R1 not called | `R1 at the run, every seam replaced: refused` |
| `wiredSkip` | a replaced seam's functions still required | `R1: a replaced Go seam needs no Test-VLiteS8Go` |
| `wiredParameter` | missing parameters not reported | `R1: a function without a parameter Run passes is named` |
| `compositionWired` | the composition's wiring never checked | `R1: the composition's missing function joins Run's` |
| `compositionSkip` | the composition's wiring checked with the Composition seam replaced | `R1: a replaced Composition seam takes no composition check` |
| `seamOrdinal` | seam names compared with `-cnotcontains` | `an unknown seam refuses: Validate<U+00AD>` |
| `seamsAll` | no check that every seam is a script block | `a seam must be a script block` |
| `folder` | the run folder not admitted (the call kept in a dead branch) | `R2 ordinary folder: its reason` |
| `rerun` | no rerun check | `R2 rerun after a phase-2 result: refused` |
| `rerunDirectory` | a directory named like a run file not refused | `R2 rerun over a run.json folder: refused` |
| `rerunRehearsal` | `rehearsal.json` not among the run files | `R2 rerun after a rehearsal: refused` |
| `ledgerExists` | an existing ledger not refused | `R2 existing ledger: refused` |
| `ledgerFolder` | the ledger's folder not checked (the call kept in a dead branch) | `R2 ledger outside the run folder: refused` |
| `exportPathCheck` | R2's export bound removed | `R2 a run folder one character too long for the export: refused` |
| `exportPathBound` | the bound refuses at exactly 240 (`-ge`) | `R2: a run folder of 113 characters, whose longest export path is 240, is admitted` |
| `exportFolderIndex` | the bound measured under `export-1`, not `export-99` | `R2 a run folder one character too long for the export: refused` |
| `exportRevoked` | no revocation marker among the names | `R2 a run folder one character too long for the export: refused` |
| `exportPrefix` | the revocation marker without `s8/` | `R2 a run folder one character too long for the export: refused` |
| `exportRequests` | no request or fixed names (the call kept in a dead branch) | `the export's names: an object, each request of the step table, the two fixed names and a revocation marker` |
| `exportNamesGuard` | no check that the store's names are loaded | `the export's names refuse with $VLiteS8EvidencePrefix as ''` |
| `exportPattern` | no check of the marker against the store's pattern | `the export's names refuse with $VLiteS8EvidenceRevokedPattern as '\Acontrol/v2/revoked/[0-9a-f]{64}\.json\z'` |
| `validationShape` | a malformed validation admitted | `R3 malformed validation: its reason` |
| `validationReasons` | invalid inputs admitted | `R3 invalid inputs: refused` |
| `approval` | no approval check | `R3 no approval: refused` |
| `ciEvidence` | no `ciEvidence` check | `R3 no ciEvidence: refused` |
| `ciEvidenceText` | Run's ciEvidence refusal differs from v9's admission text | `R3: no ciEvidence refuses with v9's admission text (QDW $VLiteS8NoCiEvidence)` |
| `memberCase` | member names matched ignoring case | `R3 CiEvidence: refused` |
| `memberCulture` | member names compared with `-ceq` | `R3 the approval with a soft hyphen: refused` |
| `producerBytes` | W1a's bytes not checked | `R3 W1a as text: refused` |
| `listingCapacity` | the listing asked without the capacity record's SHA-256 | `default seam call 2` |
| `acceptorBytes` | W1b's bytes not checked | `R4 W1b empty: refused` |
| `capacityArgument` | the capacity SHA-256 never read from the inputs | `R4: the listing is asked for the candidate and the capacity record's SHA-256` |
| `acceptorCommit` | W1b read at a malformed commit | `R4: no W1b at <HEAD>` |
| `goMode` | the go asked for Rehearsal | `default seam call 4` |
| `goHead` | the go asked at the run ID, not the candidate | `R5: the go is asked for the candidate, at the clock's time` |
| `landedCheck` | R5's landed check never called (the call kept in a dead branch) | `R5 a go record without landed: refused` |
| `landedMember` | landed found without the exact-name check | `R5 a go record with Landed: refused` |
| `landedArray` | landed's type not checked | `R5 landed as text: refused` |
| `landedType` | landed admitted as any array, not only the string[] Test-VLiteS8Go returns | `R5 landed as an empty object[]: refused` |
| `landedCampaign` | the campaign's check on the names skipped (the call kept in a dead branch) | `R5 landed with an unknown name: refused` |
| `landedRead` | a fixed landed list | `R5: nothing landed reaches the composition as an empty list` |
| `landedUnroll` | the list passed through a script block's output, which unrolls it | `R5: nothing landed reaches the composition as an empty list` |
| `landedStraight` | the composition and run.json take a copy, not the go map's own list | `R5: the composition takes the go's own list, straight from its map` |
| `recordLanded` | run.json's landed a copy, not the go map's own list | `R5: run.json's landed is the go's own list` |
| `compositionLanded` | the composition takes the list as `object[]` | `R5: nothing landed reaches the composition as an empty list` |
| `captureShape` | a capture that isn't a map admitted | `R6 no capture: refused` |
| `ciCheck` | the producers' dry replay skipped | `R6 a producer refusal: refused` |
| `ciPolicy` | the replay checked against W1a, not W1b | `R6: the producers check against W1b` |
| `captureCandidate` | the capture read for the run ID, not the candidate | `R6: the capture is the candidate's` |
| `sendersMode` | phase 2's senders built for Rehearsal | `R7: the three senders are built for Run and the candidate` |
| `sendersShape` | senders without an evidence sender admitted | `R7 malformed senders: refused` |
| `evidenceLogMode` | the log evidence sender built for Rehearsal | `R7: the three senders are built for Run and the candidate` |
| `evidenceLogShape` | no check of the log evidence sender | `R7 no log evidence sender: refused` |
| `evidenceLogSwitch` | the third sender built without `-Log` | `default seam call 8` |
| `probeMode` | the run-actor probe built for Rehearsal | `R7: the run-actor probe is built for Run and the candidate` |
| `probeCheck` | no run-actor probe check | `R7 no run-actor probe: refused` |
| `notBeforeUtc` | a notBeforeUtc that isn't UTC admitted | `R7 a clock without UTC: refused` |
| `notBeforeRead` | notBeforeUtc is the window's start | `R7 a clock without UTC: refused` |
| `attestPhaseTwo` | phase 2 not attested | `R9: phase 2 is attested` |
| `phaseTwoGate` | phase 2 runs ungated | `R9 and R11: phase 2 and the composition take the window's one gate` |
| `stopApproval` | the stop classified as without the approval | `the whole run with every seam replaced ends done` |
| `plannedKind` | any persisted stop is planned | `unplanned: the checkpoint's stop, with the approval` |
| `persistedFirst` | the result counted as persisted before it is written | `an unpersisted result: unplanned` |
| `noReturn` | phase 2 returning is taken as the foundation's stop | `unplanned: phase 2 returning` |
| `resultWrite` | `phase2-result.json` not written | `the run folder: the three files, the export and the ledger` |
| `onlyPlanned` | the composition runs after any stop | `unplanned: the checkpoint's stop, with the approval` |
| `campaignStopped` | the campaign's stop recorded as refused | `the campaign's stop: stopped, its rows kept` |
| `stoppedCulture` | the stop's prefix compared by culture | `a stop spelled with a soft hyphen: refused` |
| `doneStatus` | a done campaign leaves the run STOPPED | `the whole run with every seam replaced ends done` |
| `rowsRead` | no rows | `the rows counted per status, in the campaign's order` |
| `campaignWrite` | `campaign.json` not written | `the run exits 0 with no FAIL row` |
| `campaignMessage` | the campaign's message not kept | `run.json keeps the campaign's stop` |
| `compositionRecord` | the composition writes into a throwaway record | `the rows counted per status, in the campaign's order` |
| `phaseOneOnly` | a missing ledger file not seen | `no ledger: phase 1's cleanup` |
| `exportRequired` | an export always | `R0 to R13 in order` |
| `executionsEnded` | the executions taken as ended (the call kept in a dead branch) | `cleanup takes no export, and the running execution` |
| `counted` | ARM requests not counted | `azureCalls counts every ARM request: phase 2's, the composition's and cleanup's` |
| `cleanupDone` | cleanup never marked done | `the run: done, planned, the campaign done, cleaned up` |
| `overrun` | an overrun at exactly the allowance | `a cleanup of exactly its allowance is no overrun` |
| `runWrite` | `run.json` not written | `R5 through the real go v2, landed nothing: run.json is written` |
| `azureCalls` | `azureCalls` not reported | `azureCalls counts every ARM request: phase 2's, the composition's and cleanup's` |
| `unexpected` | an unforeseen failure not recorded | `run.json keeps the unforeseen failure under its own name` |
| `neverThrow` | an unforeseen failure rethrown | `an unforeseen failure after phase 2 is a reason, never a throw` |
| `exitCleanup` | exit 0 or 2 without cleanup done | `cleanup refused: exit 1` |
| `exitExact` | the outcome compared with `-cne` | `exit: done with a soft hyphen` |
| `exitFiles` | `run.json` not required | `exit: no run.json` |
| `exitHash` | a file's SHA-256 not checked | `exit: run.json named in capitals` |
| `exitRows` | empty rows admitted | `exit: empty rows` |
| `exitKnown` | an unknown status admitted | `a row without one of the campaign's statuses: exit 1` |
| `exitCount` | a count not checked | `exit: a zero count` |
| `exitFail` | FAIL rows exit 0 | `FAIL rows: done, exit 2` |
| `rowsNone` | a row without a status counted as NOT EXECUTED | `a row without one of the campaign's statuses: exit 1` |
| `rowsOrder` | the campaign's status order dropped | `rows: the campaign's statuses in its order, then others as first seen` |
| `rowsCase` | statuses counted ignoring case | `rows: the campaign's statuses in its order, then others as first seen` |

**plan-commands** (16 mutants; pwsh: `s8-plan-commands mutants: 16 killed, the control survives`; 5.1: `s8-plan-commands mutants: 16 killed, the control survives`)

| Mutant | What changes | Killed by, on both shells |
|---|---|---|
| `stepOrdinal` | d9's step compared with `-ceq` | `an entry whose step is d9 with a soft hyphen is not d9's, so the pool stands` |
| `stepCase` | d9's step compared ignoring case | `an entry whose step is D9 is not d9's, so the pool stands` |
| `poolStep` | the pool looked up under xfer | `the plan's d9 reads build` |
| `poolCount` | the job count not checked against the pool | `refused: a plan without d9-1` |
| `numbered` | the jobs' numbering not checked | `refused: d9's jobs out of order` |
| `numberType` | a number as text admitted | `refused: a d9 job numbered as text` |
| `markerOrder` | the markers swapped | `d9's markers are the contract's, the accepted one first` |
| `markerText` | the accepted marker misspelled | `d9's markers are the contract's, the accepted one first` |
| `oneMarker` | each read asks for both markers | `template 0 reads no other marker` |
| `noExecution` | the execution not templated | `template 0 names its execution once` |
| `scopeD9` | the scope doesn't admit d9's reads | `the composition's commands pass the scope under -Campaign` |
| `scopeAlways` | the scope admits them without `-Campaign` | `the composition's commands refuse without -Campaign, at d9's first read` |
| `templateAngle` | a URL with its own placeholder admitted | `a d9 URL with a placeholder of its own refuses` |
| `templateOnce` | an execution named twice admitted | `a d9 query naming its execution twice refuses` |
| `templateTimespan` | a fixed timespan | `template 0 ends with its timespan` |
| `refusalText` | the pool refusal's text cut | `the pool refusal` |

**composition** (36 mutants; pwsh: `s8-run-composition mutants: 36 killed, the control survives`; 5.1: `s8-run-composition mutants: 36 killed, the control survives`)

| Mutant | What changes | Killed by, on both shells |
|---|---|---|
| `gateProducers` | the `producers` gate call removed | `C0 to C6 in order: the gates, the retained objects, the readbacks, the successor, the campaign and its seams` |
| `gateSuccessor` | the `successor` gate call removed | `C0 to C6 in order: the gates, the retained objects, the readbacks, the successor, the campaign and its seams` |
| `gateCampaign` | the `campaign` gate call removed | `C0 to C6 in order: the gates, the retained objects, the readbacks, the successor, the campaign and its seams` |
| `gateAttempt` | the `d9-attempt` gate call removed | `C0 to C6 in order: the gates, the retained objects, the readbacks, the successor, the campaign and its seams` |
| `nullSender` | a missing `-EvidenceLogSend` admitted | `no EvidenceLogSend refuses` |
| `bindingCheck` | the expectation's binding not compared | `a binding phase 2's expectation would not rebuild` |
| `identityCheck` | the scope ID not compared | `an inputs scope with U+200B refuses` |
| `captureHead` | the capture's commit not compared | `a capture of another commit refuses` |
| `archiveRole` | w0's client ID projected | `the composed Context passes the campaign's real input check (Assert-VLiteS8CampaignInputs) and its rows` |
| `archiveDigest` | the digest not checked | `Q6: a binding that names w0's projection` |
| `skew` | no 300 s skew | `Q7: valid from now - 300 s, expiring at the window's end + replicaTimeout + 300 s` |
| `spanBound` | the bound 100 s longer | `a span 1 s longer refuses` |
| `replicaTerm` | `replicaTimeout` dropped from `Expires` | `Q7: valid from now - 300 s, expiring at the window's end + replicaTimeout + 300 s` |
| `approval` | the approval's members reordered | `WP-B1: the seed authorization with the approval's digest over its exact bytes` |
| `foundationDigest` | the packet's digest not compared | `Q12: a packet whose digest is not phase 2's` |
| `foundationResult` | the packet's result not checked | `Q12: a packet read back that is not CANDIDATE` |
| `successor408` | a 408 not retried | `no answer, then a 408, then the app: three GETs, 15 s apart` |
| `successorReads` | 2 GETs | `no answer, then a 408, then the app: three GETs, 15 s apart` |
| `successorSleep` | 1 s apart | `no answer, then a 408, then the app: three GETs, 15 s apart` |
| `memberOrdinal` | members looked up case-insensitively | `the FQDN named FQDN` |
| `ledgerFresh` | the collector's ledger bytes from the readback, not the file | `C0 to C6 in order: the gates, the retained objects, the readbacks, the successor, the campaign and its seams` |
| `fixedPublisher` | `RequestStep` publishes through the retention publisher | `the request step publishes through the fixed-name publisher, onto phase 2's ledger` |
| `d9Result` | D9's `Result` is a new map | `the D9 step's result is the record's, attempts included` |
| `d9Shape` | D9's collector returns the packet | `the composed Context passes the campaign's real input check (Assert-VLiteS8CampaignInputs) and its rows` |
| `campaignResult` | the campaign's `Result` is a new map | `the campaign's Result is the record, and the composition returns it` |
| `stopKept` | the record keeps no stop | `no Transport: the record keeps the refusal` |
| `wiredParameter` | missing named parameters not reported | `a function without a parameter passed by name is named` |
| `lineageFromInputs` | F1: the identity's lineage from the inputs, not the binding | `the composed Context passes the campaign's real input check (Assert-VLiteS8CampaignInputs) and its rows` |
| `notBeforeWrong` | F1: notBeforeUtc is the window's start | `notBeforeUtc and landed are the caller's` |
| `otherAudience` | F1: the audience made from the FQDN, not backend-trust's | `the successor: w0's FQDN and backend-trust's audience` |
| `landedAtC0` | F2: C0 doesn't check the landed list (the call kept in a dead branch) | `no landed list: reached` |
| `notBeforeAtC0` | F2: C0 doesn't check notBeforeUtc (the call kept in a dead branch) | `no notBeforeUtc: reached` |
| `readbackInner` | F3: the old relabel, `foundation readback` alone | `Q12: a packet whose digest is not phase 2's` |
| `readbackOwn` | F3: the readback's own refusals wrapped again | `Q12: a packet whose ledger reference is malformed` |
| `q6AfterRetain` | Low 1: W1b retained before Q6's check | `Q6, w0's projection: refused before anything is retained or published (the review's Low 1)` |
| `logPublisher` | Low 2: the producers' logs through the JSON publisher | `the producers' raw logs go through the -Log publisher (the review's Low 2)` |

### The other suites, both shells (B)

The whole HA PowerShell set, as `ci.yml`'s ha-powershell legs run it: each suite in its own process, every one even
after a failure. pwsh runs every `*.test.ps1`, then `test.ps1` (`ci.yml:595-597`). 5.1 runs `ci.yml`'s list
(`:599-606`) plus this delivery's four suites. The tree is `a19d7cb6`, with W1a regenerated locally for
`s8-plan-commands.ps1` (`ca5ceffd`, never pushed), so the producer-policy suite and QDW's run in full. A count is the
suite's own last line; "passed" marks a suite that prints none, and "-" a suite that shell doesn't run.

| Suite | pwsh | 5.1 |
|---|---|---|
| `disposable-writer-template.test.ps1` | passed (175 refusals) | - |
| `measure-gateway.test.ps1` | passed | - |
| `measure.test.ps1` | passed | - |
| `qualification-protocol.test.ps1` | passed | - |
| `qualify-disposable-writer.test.ps1` | 5762 | 5758 |
| `route-inventory-collection.test.ps1` | passed | - |
| `runtime-capability-help.test.ps1` | passed | - |
| `s8-acceptor-policy.test.ps1` | 90 | 90 |
| `s8-arm-transport.test.ps1` | 1053 | 1053 |
| `s8-az-guard.test.ps1` | 69 | 69 |
| `s8-c4-evidence.test.ps1` | 553 | 553 |
| `s8-campaign-seams.test.ps1` | 1116 | 1116 |
| `s8-campaign.test.ps1` | 1407 | 1407 |
| `s8-capacity.test.ps1` | 657 | 657 |
| `s8-cleanup.test.ps1` | 339 | 339 |
| `s8-d9-candidate.test.ps1` | 160 | 160 |
| `s8-d9-prerequisites.test.ps1` | 201 | 201 |
| `s8-d9-step.test.ps1` | 794 | 794 |
| `s8-disposable-writer-evidence.test.ps1` | 184 | 184 |
| `s8-evidence-dir.test.ps1` | 95 | 95 |
| `s8-evidence-export.test.ps1` | 31159 | 31159 |
| `s8-evidence-store.test.ps1` | 497 | 497 |
| `s8-foundation.test.ps1` | 130 | 130 |
| `s8-github-capture.test.ps1` | 291 | 291 |
| `s8-github-replay.test.ps1` | 156 | 156 |
| `s8-go.test.ps1` | 339 | 339 |
| `s8-image-help.test.ps1` | 111 | 111 |
| `s8-log-channel.test.ps1` | 632 | 632 |
| `s8-ordinal.test.ps1` | 232 | 232 |
| `s8-plan-commands.test.ps1` | 82 | 82 |
| `s8-producer-policy.test.ps1` | 275 | 275 |
| `s8-rehearsal.test.ps1` | 254 | 254 |
| `s8-run-composition.test.ps1` | 310 | 310 |
| `s8-run-mode.test.ps1` | 667 | 667 |
| `s8-s7-provenance.test.ps1` | 290 | 290 |
| `s8-safety-probes.test.ps1` | 3753 | 3753 |
| `s8-scenarios.test.ps1` | 649 | 649 |
| `s8-successor-route.test.ps1` | 102 | 102 |
| `secret-materialization.test.ps1` | passed | - |
| `secret-observation.test.ps1` | passed | - |
| `secret-projection-collection.test.ps1` | passed | - |
| `secret-projection.test.ps1` | passed | - |
| `test.ps1` | passed | - |

Both shells pass every suite: pwsh 43, and 5.1 32. QDW's suite runs `templates.ps1` itself on pwsh 7.2 or later, which 5.1
can't run (`qualify-disposable-writer.test.ps1:2286-2291`), hence its four extra checks on pwsh.

Without the local regeneration, two suites refuse at this head, as expected until assembly: `s8-producer-policy`, whose
W1a is stale for `s8-plan-commands.ps1`, and QDW's, which stops at its W1a check. Before `fce05560` was merged,
`s8-capacity` also stopped at load on both shells. Handoffs (B) below has both.

### Static checks (B)

- The changed modules and suites parse on both shells, are ASCII with no tabs, and `git diff --check` is clean over
  `6b93849f..a19d7cb6` and the docs.
- `s8-ordinal` finds 0 violations in `s8-run-mode.ps1`, now in `$scanned`.
- R1's two tables equal what the module's syntax tree derives, checked by the suite on each run.
- QDW's D3 guard (`qualify-disposable-writer.test.ps1 -D3Only`) passes, 99 checks on both shells.

## Handoffs (B)

- **S7a (QDW's batch-74 hooks and batch 74's assembly).** The coordinator's re-split 3 moved these from the CI child to
  S7a, and S3 sent S7a the interface below.
  - Load `s8-run-mode.ps1` with a guarded dot-source, as the others are; `s8-producer-policy.ps1` stays last.
  - Run calls `Invoke-VLiteS8RunMode -Inputs -InputRoot -LocalState -Transport -LedgerPath -BaselinePath
    -AttestExclusiveResourceGroup`, in place of today's `VLiteS8LiveRefusal` path, with Run's transport (`-RunFaultIds`).
  - `Format-VLiteS8Result` prints its result: status, qualification, stop, campaign, rows, cleanup, `azureCalls`,
    reasons, and the SHA-256s of `phase2-result.json`, `campaign.json` and `run.json`.
  - The process exits with `Get-VLiteS8RunModeExitCode`.
  - Plan's `composition=` lists `Get-VLiteS8RunCompositionCommands`, checked with `Assert-VLiteS8CommandScope -Campaign`,
    only when the plan carries `producerPolicyApproval` (S7a's hook as built, recorded in B2).
  - `ci.yml`'s pwsh legs already run every `*.test.ps1` (`ci.yml:595`). Its 5.1 list (`ci.yml:599-606`) gains
    `s8-github-replay.test.ps1`, `s8-run-composition.test.ps1`, `s8-run-mode.test.ps1` and `s8-plan-commands.test.ps1`.
  - R2 has one new refusal, before any Azure call: `s8_run_refused: the run folder is too long for the evidence export:
    ...` (above). It reaches `Format-VLiteS8Result` as a reason like R2's others, and needs no QDW change.
  - R5 needs no QDW change either. Its own Go seam reads the go map that QDW's live gate discards.
  - W1a is regenerated last, once QDW loads the new modules and its closure grows. At this delivery's head,
    `s8-producer-policy.test.ps1` refuses on both shells, as expected: `the committed producer policy is stale
    (s8_producer_policy_refused: producer: not the approved blob: deploy/azure-container-apps/ha/s8-plan-commands.ps1)`.
    S7a's `7f0eb0f5` regenerated W1a for batch 73's three files, and `fce05560` for `s8-go.ps1`'s fix, so only this
    delivery's is left. Until then QDW's suite stops at its W1a check (`qualify-disposable-writer.test.ps1:2789`). A
    local regeneration, never pushed, changes only that file's blob (`d574a9c0` to `9ead8243`) and keeps 26 scripts;
    the regression below ran over it.
  - **A load failure in `s8-go.ps1`, S7a's, found by this delivery's regression and now fixed.** At `7f0eb0f5`,
    `s8-capacity.test.ps1` stopped at load on both shells. The suite sets `Set-StrictMode -Version Latest`, and
    `s8-capacity.ps1:6` loads `s8-go.ps1`, whose line 15 read `$script:VLiteS8ScenarioPrerequisites` before it was set
    (`VariableIsUndefined`). `s8-go.test.ps1` still passed. S3 sent S7a the evidence and a trial fix, which reads the
    variable through `Get-Variable -ErrorAction Ignore`. S7a fixed it in `075c3241` (`fce05560`, with a strict-mode load
    case and W1a regenerated for `s8-go.ps1`), and this branch merges `fce05560` at the coordinator's direction
    (`a19d7cb6`). The regression below runs at that merge.
- **S2.** S2 re-checks R5's hop on both shells now that it is pushed, as the coordinator asked.
- **Superseded from delivery A's handoffs.** `Get-VLiteS8D9QueryUrls` and Run's sequence are now S3's, built here.
  v9's `ciEvidence` admission is S7a's, merged here and pinned in R3. Delivery A asked for its two suites in `ci.yml` "on
  both shells"; only the 5.1 list needs them, as above.

## Delivery B2: the review of `20c4020c`

S3, 2026-12-08. The coordinator's review of `20c4020c` was NOT CLEAR, with one Medium finding, and S2's review of R5's
landed chain HOLDS, with no findings. The coordinator routed three items, test-first, and added a fourth from batch 73's
final review (its Low 1): pin the `when` that Plan prints. B2 is on `mahpate-ha-s3-run-composition` after `20c4020c`,
and merges nothing. Batch 73's final head, `08fce338`, stays unmerged here, at the coordinator's ruling. Its
`dd009-s8-safety.md:924`, which calls the probe text only a comment, is corrected at S7a's assembly, which names the
emitted `when` given below.

**Line numbers.** This section's cites are at B2's head, and so are the note's, which B2 moves with its code: B2 shifts
lines in `s8-run-mode.ps1`, `s8-run-composition.ps1` and `s8-plan-commands.ps1`. The earlier deliveries' sections keep
their own heads' numbers. The note also had six cites that were already off at `20c4020c`, now corrected:
- section 9.1's four, to `Assert-VLiteS8RunModeWired`, `Get-VLiteS8RunModeSeams`, `Get-VLiteS8RunExportPathLength` and
  `Get-VLiteS8RunEvidenceNames`;
- section 5.4's `Get-VLiteS8FoundationScanList`;
- section 10's successor constants.

Section 5.3 cites Plan's lists as the note found them, before batch 74, and is unchanged.

### The fixes (B2)

1. **Medium: a non-integer `limits.activeSeconds` was refused only after phase 2.**
   - Before: R3 (`QDW:1399`) admits a `[double]` or a `[decimal]`, and R7 (`ConvertTo-VLiteS8RehearsalSeconds`) floors
     it. But C0 read the inputs' raw value again and refused it as `window`, at R11, after phase 2 had run live. JSON's
     `28800.0` is a `[double]` on pwsh and a `[decimal]` on 5.1.
   - Now, the coordinator's preferred fix: R7's floor is the one value.
     - Run passes it to the composition as a new parameter, `-ActiveSeconds`, listed in R1's table
       (`s8-run-mode.ps1:105`, `:439`).
     - C0 refuses `window` unless it is an `[int]` or `[long]` from 1 to 28800 (`s8-run-composition.ps1:307-310`, with
       `$script:VLiteS8RunCompositionActiveMax` at `:58`).
     - The window uses it (`:349`).
     - C0 never reads the inputs' value and never casts, since a `[long]` cast rounds half to even: 1800.5 becomes 1800,
       but 1801.5 becomes 1802.
   - R7 also refuses a floor outside 1 to 28800 with `s8_run_refused: limits.activeSeconds`, before any Azure call
     (`s8-run-mode.ps1:362-365`), so Run's own range is C0's whatever its Validate seam admits. Real R3 refuses 0 and
     anything over 28800 already (`QDW:1399-1403`, `:1422`). A positive value under 1, such as 0.5, floors to 0, which the
     gate refused before as `s8_rehearsal_refused: window`.
2. **Low: a real Record through Run's writer.** The composition suite's new section 10 (`s8-run-composition.test.ps1:680`)
   is S2's landed-chain probe made into a case.
   - It runs `Invoke-VLiteS8RunMode` over the suite's world with Run's own Composition seam, so the real composition takes
     Run's own arguments.
   - The real campaign, kept before the suite's stub, runs over the composed Context, with every one of its seams
     throwing at its first call. The campaign stops there, having sent nothing.
   - Its record, with the real rows from the real `New-VLiteS8CampaignRows`, then goes with the composition's through Run's
     R12 writer, `Write-VLiteS8RehearsalJson`.
   - There are two variants, the inputs' window as `[decimal]28800` and as `[double]1800.5`. Each pins:
     - Run's planned stop, the campaign `stopped` at a seam's first call (`s8_campaign_stopped: ...`), and cleanup done;
     - the Context's `landed`, which is the go map's own list;
     - `campaign.json`: it exists, its SHA-256 is Run's `campaignRecord`, and it holds `composition.reached` C0 to C6
       and one campaign row per scenario (30), every one of which Run counts;
     - `run.json`'s `activeSeconds`, which is the floor (28800 or 1800);
     - the candidate's `expiresUnixMs`: the window's start + the floor + `replicaTimeout` + 300 s.
3. **The probe text in `s8-plan-commands.ps1`, restated per the shape probe's M6, as amended in batch 73:** the comment
   (`:630-638`) and the poll's `when` (`:666`).
   - A 2xx whose reads after differ from those before only in the provider's stamps is recorded `ignored`, and the
     probing goes on.
   - A change beyond the stamps, or an unknown outcome, stops the run.
   - The grant is probed last.
   - The probe path still waits out a 2xx's `Location` (residual R-PROBE-LOCATION).
   - The `when` keeps its prefix "(the conditional ignored)", as `dd009-s8-rehearsal-mode.md:271` has it at `08fce338`.

   The suite's new section 7 pins it exactly:
   - the 12 polls' `when` from `Get-VLiteS8SafetyProbeCommands`;
   - the grant's two probes last (`puts[10]` and `puts[11]`), and nowhere before;
   - the comment, once, in the module's text;
   - neither "any 2xx, stops the probing" nor "and the probing stops" anywhere.
4. **The emitted text (batch 73's final review, Low 1).** Plan prints the rehearsal's list through QDW's own
   `Format-VLiteS8Result` as its `rehearsal=` line (`QDW:3573`), the list the coordinator approves. Section 7 builds that
   line through the real printer and pins the `when` there, once per poll (12 times). This is the exact emitted string,
   for S7a's `dd009-s8-safety.md:924`:

   ```
   "when":"only after a 2xx naming an operation (the conditional ignored): Azure-AsyncOperation by status, else Location, waited out with GETs only (residual R-PROBE-LOCATION); then the reads after. A 2xx whose reads after differ from those before only in the provider's stamps is recorded ignored, and the probing goes on; a change beyond the stamps, or an unknown outcome, stops the run"
   ```

   `ConvertTo-VLiteS8JsonString` escapes only `\`, `"` and control characters, so the apostrophe prints as itself on both
   shells. S7a checked that no QDW suite pins the safety probes' `when`: QDW's `when` pins are phase 2's
   (`qualify-disposable-writer.test.ps1:7325-7343`), and its rehearsal list is compared with the function's own output
   (`:6292`). So the text needs no QDW change.

### The suites (B2)

- **`s8-run-mode.test.ps1`: 686 checks** (667 at B).
  - Delivery B's own suite passes against B2's module with 668: R1's table gains `ActiveSeconds`, and the suite checks
    each parameter (`:518`).
  - Section 10 gains two R7 refusals in its table: `[double]0.5`, which floors to 0, and 28801.
  - It also gains the two floors passed on, `[decimal]28800` and `[double]1800.5`. Each run completes, the composition
    takes a `System.Int64` equal to the floor, and `run.json` takes the same.
- **`s8-run-composition.test.ps1`: 354 checks** (310 at B).
  - Section 4's two window cases, which went through the inputs, become six `-ActiveSeconds` refusals: 28801, 0, `$null`,
    text, `[double]1800.5` and `[decimal]28800`.
  - Section 4 also gains one admission: inputs carrying `[double]1801.5` with `-ActiveSeconds 1801` give an expiry from
    1801 s, where a cast would give 1802.
  - Section 6's window cases pass `-ActiveSeconds`.
  - Section 10 is new (above). The suite now also loads `s8-run-mode.ps1`, after the composition or its mutant.
- **`s8-plan-commands.test.ps1`: 103 checks** (82 at B). Section 7 is new (above).

### Red first (B2)

Each run is the new suite against the modules at `20c4020c`, in a detached worktree. Each suite stops at its first
failure; the mutants are the per-check evidence.

| Run | Against | Result, on pwsh and 5.1 alike |
|---|---|---|
| Run mode | the new suite | exit 1 at section 10's first new case: `R7 half a second, floored to 0: its reason (got 's8_rehearsal_refused: window', wanted 's8_run_refused: limits.activeSeconds')` |
| Run mode, the floor passed on | a probe copy without the two new refusals | exit 1: `R7 activeSeconds [decimal] 28800: the composition takes R7's floor, a [long] (got '<none> ', wanted 'System.Int64 28800')` |
| composition | the new suite | exit 1 at section 4's first new case: `an active window over 28800 s refuses (got '', wanted 's8_run_composition_refused: window')`. The old composition is a simple function, so `-ActiveSeconds` went to `$args`, and its window still came from the inputs |
| composition, end to end | a probe copy of section 10 alone (sections 2 to 9 removed) | exit 1, the review's Medium in one piece: `Run, the composition and the real campaign, activeSeconds [decimal] 28800: phase 2's planned stop, then the real campaign, stopped at its first seam (reasons: the foundation packet is CANDIDATE and retained; ... &#124;&#124; s8_run_composition_refused: window) (got 'S8_RUN_STOPPED stop=planned campaign=refused cleanup=done', wanted 'S8_RUN_STOPPED stop=planned campaign=stopped cleanup=done')` |
| plan-commands | the new suite | exit 1 at section 7: `the IfNoneMatch poll says an ignored 2xx stops nothing, and what still stops the run (got 'only after a 2xx naming an operation (the conditional ignored): Azure-AsyncOperation by status, else Location, waited out with GETs only; then the reads after, and the probing stops', wanted ...)` |

Item 4's pin comes after the per-poll pins, so it has no red of its own. Its mutant `rehearsalProbes`, which drops the
probes from the rehearsal's list, dies only on it.

### Mutants (B2)

Run with `-Mutants`, as before, over the code and suites this delivery pushes.

Two launch problems came first, both fixed before the runs below:
- The first 5.1 launch went through `Start-Process` from pwsh, which hands Windows PowerShell pwsh 7's `PSModulePath`.
  `Set-Acl` then failed in `New-VLiteS8EvidencePrivate`, and every Run-mode mutant, the control included, died on
  `s8_evidence_dir_refused: acl`. The runner refused that run, since the control did not survive. It was repeated
  through `&`, as the suites' other runs and `ci.yml` launch it, and so was the 5.1 composition run that started the same
  way.
- `compositionRecord`'s anchor named the composition splat's old last line. B2 wraps that line, so its anchor is now
  `Record = $campaignRecord }`, still exactly once.

The tables are generated from both shells' outputs, which name the same deciding check for every mutant. Every
mutant delivery B ran still dies on the same check as at B, on both shells, so only B2's own are listed. B2's
`activeEdge` mutants die where 28800 itself must pass: Run mode's on the suite's first whole run, and the composition's
on its happy path.

**Run mode** (101 mutants; pwsh: `s8-run-mode mutants: 101 killed, the control survives`; 5.1: `s8-run-mode mutants: 101 killed, the control survives`)

| Mutant | What changes | Killed by, on both shells |
|---|---|---|
| `activeRange` | R7's range check removed (kept in a dead branch) | `R7 half a second, floored to 0: its reason` |
| `activeLow` | a floor of 0 admitted | `R7 half a second, floored to 0: its reason` |
| `activeHigh` | a floor over 28800 admitted | `R7 28801 active seconds: refused` |
| `activeEdge` | 28800 itself refused (`-ge`) | `the whole run with every seam replaced ends done` |
| `activePassed` | the composition takes the inputs' raw value, not R7's floor | `R7 activeSeconds [decimal] 28800: the composition takes R7's floor, a [long]` |

**plan-commands** (19 mutants; pwsh: `s8-plan-commands mutants: 19 killed, the control survives`; 5.1: `s8-plan-commands mutants: 19 killed, the control survives`)

| Mutant | What changes | Killed by, on both shells |
|---|---|---|
| `probeWhen` | the poll's text before M6, exactly 20c4020c's | `the IfNoneMatch poll says an ignored 2xx stops nothing, and what still stops the run` |
| `rehearsalProbes` | the rehearsal's list without the probes | `the rehearsal= line carries each poll's when exactly` |
| `grantLast` | the probes in the table's order, the grant not moved last | `the grant is probed last, both kinds` |

**composition** (42 mutants; pwsh: `s8-run-composition mutants: 42 killed, the control survives`; 5.1: `s8-run-composition mutants: 42 killed, the control survives`)

| Mutant | What changes | Killed by, on both shells |
|---|---|---|
| `activeFromInputs` | the window from the inputs' limits.activeSeconds, cast to `[long]` | `the candidate expires at the window's start + Run's floor + replicaTimeout + 300 s` |
| `activeType` | a `[double]` admitted | `an active window that is not a whole-second floor, never rounded here refuses` |
| `activeLow` | an active window of 0 admitted | `an active window of 0 s refuses` |
| `activeEdge` | 28800 itself refused (`-ge`) | `the composed Context passes the campaign's real input check (Assert-VLiteS8CampaignInputs) and its rows` |
| `activeMax` | the bound 28801 | `an active window over 28800 s refuses` |
| `recordSerializable` | a script block in the record | `Run, the composition and the real campaign, activeSeconds [decimal] 28800: the campaign's own stop at a seam's first call` |

### The other suites, both shells (B2)

The whole HA PowerShell set again, as at B: every suite in its own process, as `ci.yml`'s ha-powershell legs run it,
pwsh's every `*.test.ps1` and `test.ps1`, and 5.1's list plus S3's four suites. The tree is `20c4020c` plus B2's code
and suites (`775dd9a7`), with W1a regenerated locally (`4b2cee02`; neither is pushed). The regeneration changes only
`s8-plan-commands.ps1`'s blob, to B2's `c89c5810`, and keeps 26 scripts.

- **pwsh: all 43 suites pass.** Each count equals delivery B's table (above), except S3's three: `s8-run-mode` 686,
  `s8-run-composition` 354 and `s8-plan-commands` 103. QDW's suite passes its 5762 checks.
- **5.1: all 31 suites before QDW's pass**, with the same counts as B's, except the same three. QDW's own suite on 5.1,
  the list's last and longest, was still running when B2 was pushed; its result is in B2's report to the coordinator.

### Static checks (B2)

- The changed modules, suites and both docs are ASCII with no tabs, and `git diff --check` is clean over `20c4020c..`
  this head.
- `s8-ordinal` (232 checks) finds 0 violations in `s8-run-mode.ps1` and `s8-run-composition.ps1`. Every new numeric
  comparison casts its variables to `[long]`.
- QDW's D3 guard (`qualify-disposable-writer.test.ps1 -D3Only`) passes, 99 checks on both shells, and
  `s8-github-replay` 156.

## Handoffs (B2)

- **S7a (assembly).** S7a merges B2's head, this branch's final head, at assembly.
  - B2 must be in the assembly before go-3's Run. With S7a's hooks (`f3a0e8df`), QDW's Run reaches R7 and C0, so the
    review's Medium, a non-integer `limits.activeSeconds` refused only at C0 after phase 2, is reachable from the
    command line until B2 lands.
  - W1a is regenerated last, as before. B2 changes `s8-plan-commands.ps1`'s blob again (to `c89c5810` here). Once QDW
    loads them, `s8-run-mode.ps1` and `s8-run-composition.ps1` join W1a's closure at their B2 blobs.
  - `Invoke-VLiteS8RunComposition` gains `-ActiveSeconds`, which Run passes itself. QDW calls only Run, so it needs no
    change.
  - R7's new refusal, `s8_run_refused: limits.activeSeconds`, reaches `Format-VLiteS8Result` as a reason, like R7's
    others.
  - Plan's `composition=` prints only with `producerPolicyApproval`, as S7a built it. The note's section 5.4 and Handoffs
    (B) now say so.
  - `dd009-s8-safety.md:924` (at `08fce338`): name the emitted `when` above as well as the probe comment.
