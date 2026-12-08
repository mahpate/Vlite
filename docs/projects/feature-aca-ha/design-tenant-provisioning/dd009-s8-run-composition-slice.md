# DD-009 S8 -Mode Run's composition: S3's slice (batch 74)

S3, 2026-12-07. This builds S3's half of the design note, `dd009-s8-run-composition.md`, as the coordinator ruled it.
The rulings are in that note's section 9, and the Q13 budget in its section 10. It is on `mahpate-ha-s3-run-composition`:
the note (`312b7f14`), then batch 73's head `fb77f974` merged (`fa24fea7`), then this slice. A bare file name is in
`deploy/azure-container-apps/ha/`.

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
