# DD-009 S8: `-Mode Run`'s composition (batch 74 design note)

S3, 2026-12-07. The coordinator's assignment: "batch 74's DESIGN NOTE for -Mode Run's campaign composition (docs only
first, no code yet)". The coordinator ruled on its thirteen questions the same day. Section 9 records the rulings as
built, and section 10 is Q13's duration budget. S3's half is built on this branch: `s8-github-replay.ps1` and
`s8-run-composition.ps1` with their suites, then, under the coordinator's second batch-74 assignment, Run's sequence
itself (`s8-run-mode.ps1`, section 4.2) and the D9 reads in Plan and scope (`s8-plan-commands.ps1`, section 5.4), with
their suites. `dd009-s8-run-composition-slice.md` records both.

**Base and citations.** Batch 82 (2026-12-10) re-based this note's cites: every `file:line` now resolves at `25367ee5`
(HA after batch 81), matched by content to the text it cited (batch 82's table of 333 cites), except 33 that stay at a
named commit: section 0's account of batch 73 (its first two paragraphs, at `206d789d`) and of batch 74's hooks (at
S7a's `f3a0e8df`, "there"); the replay's bounds (section 2.4) and section 5.4's list of S3's code, at `991640cf`;
section 10.1's S8-01 waits, at S2's commit G (`ed64cca4`); and six cites whose content no longer exists, each marked
with the commit where it holds. Before that, S3 wrote this note on `mahpate-ha-s3-run-composition`, which starts at
`mahpate-ha-ci-b73-72c` = `206d789d` (batch 73 on 72c `d35f0b83`, with S3's `9f48d682`, S2's `750c2554` and B-POLICY
`0634fc2a`) and whose head, `991640cf`, landed with batch 74. Sections 0 to 8 cited `206d789d`, except the as-built
cites of the branch's own code (`s8-run-mode.ps1`, `s8-run-composition.ps1`, `s8-github-replay.ps1` and
`s8-plan-commands.ps1`'s batch-74 functions), which cited its head. Sections 9 and 10 cited its head, which merges batch
73's head `fb77f974`, then `9f0014d8`, then S7a's `7f0eb0f5` (go v2 and v9's admission; the coordinator ruled a true
merge), then S7a's `fce05560` (`s8-go.ps1`'s strict-mode load fix); QDW changed between `206d789d` and `fb77f974`, and
again in `7f0eb0f5`, and sections 9 and 10 cited it after both. The one exception was section 10's S8-01 waits, which
cited S2's commit G (`mahpate-ha-s2-campaign` = `ed64cca4`, accepted for batch 74): G adds S8-01's settle wait, and it
wasn't merged there. A bare file name is in `deploy/azure-container-apps/ha/`; QDW is `qualify-disposable-writer.ps1`.

## 0. Where Run stands, and the proposal in brief

Batch 73 takes Run up to its refusal:
- Run is in the go's modes and in QDW's live modes (`s8-go.ps1:9`, `QDW:373`);
- the CLI builds Run's transport with this run's w0 and gw as its fault apps (`QDW:3257-3272`, `:3525`);
- `-Mode Plan` lists the campaign's own requests and checks them with `-Campaign` (`QDW:3445-3446`).

Run still refuses with `$script:VLiteS8LiveRefusal` (`QDW:3246`, `:3418`, `:3538`), because nothing calls
`Invoke-VLiteS8Campaign` (`s8-campaign.ps1:1674`). QDW's dot-sources end at `QDW:3489-3502` and load none of
`s8-d9-step.ps1`, `s8-d9-candidate.ps1`, `s8-d9-prerequisites.ps1`, `s8-s7-provenance.ps1` or `s8-github-capture.ps1`.
The readiness report lists them as not yet wired (`dd009-s8-readiness.md:434-441`).

That was Run before batch 74. As of batch 74's hooks (S7a's `f3a0e8df`), QDW loads `s8-run-mode.ps1` and its Run
dispatches to `Invoke-VLiteS8RunMode`, section 4.2's sequence (`qualify-disposable-writer.ps1:3727` and `:3604` there).

The proposal:
1. **One blocker to the coordinator's preference.** W2's and W3's records can't exist before Run: each embeds the ETags
   of objects in the run's own evidence container, which phase 2 creates (section 2.1). The proposal keeps the
   preference's intent. The go SHA's CI run is captured beforehand, as raw GitHub bytes, and pinned in s8-inputs v9 by
   path and SHA-256. Inside Run, the unchanged W2 and W3 producers run over a replay of those bytes. Run sends no
   GitHub request.
2. **WpB1 is in-run.** Its artifact is the seed authorization that phase 2's checkpoint already retains (section 2.6).
3. **Six values have no producer today:** `bindingRef`, `successor`, `landed`, the archive target's retained bytes,
   the acceptor policy's retained copy, and the candidate's validity window. Section 1 proposes each one.
4. **s8-inputs v9 adds one optional field, `ciEvidence`, which Run requires** (section 3).
5. **Run mirrors `Invoke-VLiteS8Rehearsal`** (`s8-rehearsal.ps1:443-602`). It refuses before any Azure call, runs
   phase 2 to its planned foundation stop, and then runs the composition and the campaign. After that it writes
   `campaign.json`, runs the export and cleanup, and always writes `run.json` (section 4).
6. **`-Mode Plan` has two gaps.** d9's output reads are neither listed nor admitted, and nothing lists what `D9Step`
   and `CollectLive` send (section 5).
7. **The split.** S3 writes two new modules and their suites. The CI child owns QDW, v9's admission, Plan and scope,
   `ci.yml`, W1a and the QDW suite's pins (section 7). The coordinator later moved Run's sequence (`s8-run-mode.ps1`)
   and the d9 reads in Plan and scope to S3, and v9's admission to S7a (section 7).

## 1. Every input and its source

### 1.1 `Invoke-VLiteS8Campaign`'s Context

`Assert-VLiteS8CampaignInputs` (`s8-campaign.ps1:1772-1817`) checks every field before the campaign's first call, and
`New-VLiteS8CampaignRows` (`:874-902`, called at `:1832`) reads `landed`. The code reads exactly the eight fields
below. The doc's Context table (`dd009-s8-campaign.md:47-57` at `206d789d`) also names `candidate` and `persist`, which
no code reads: the candidate lives in `D9Step`'s closure and `persist` in `RequestStep`'s.

| Field | The campaign's check | Source |
|---|---|---|
| `plan` | `runId` 12 hex, `tenantId` 32 hex, `image.reference` a string (`:1782-1785`) | phase 2's `Result.plan` (`QDW:2505`) |
| `ledger` | a `List[object]` (`:1786`) | phase 2's `Result.ledger` (`QDW:2543`), the same list: each request step appends to it |
| `identity` | `Assert-VLiteS8RunIdentity` (`:1787`): `installationId` 16 hex, `scopeId`, `lineage` 16 hex (`s8-disposable-writer-evidence.ps1:342-351`) | `installationId` and `scopeId` from `inputs.identity`; `lineage` from `phase2.product.scope.lineage`, the binding step's product half (`QDW:2591`). `inputs.identity.lineage` is retired (`QDW:1362-1363`) |
| `notBeforeUtc` | a time (`:1788`); the lower bound of w0's console reads (`:377`, `:1506`) | the Run clock, read once just before phase 2 starts |
| `bindingRef` | an IDictionary (`:1789`); the suffix's `campaign_binding` (`:1462`) | **None today.** Proposed: the composition retains `Get-VLiteS8C4CanonicalBytes $phase2.foundation.binding` as `application/json` (section 1.3) |
| `phase2` | the foundation is CANDIDATE with `packet` and `binding` (`:1790-1794`); `seed.startTime`/`endTime` (`:1797-1802`); the report line and `transferReport` (`:1753-1770`, `:1810`); `product`'s seed receipt (`:1811`); `writerImageCapacity` (`:1886`) | phase 2's `Result` itself, caught at its planned stop |
| `successor` | `{fqdn, audience}`, CR-I8-2's route at epoch 2 (`:1805-1809`), sent by the suffix (`:1440`) | **None today.** Proposed in section 1.3 |
| `landed` | each item a known prerequisite (`:879-881`): `S5 slice E`, `K2b` (`s8-scenarios.ps1:62`) | **None today.** Proposed in section 1.3 |

### 1.2 The eleven seams

`$script:VLiteS8CampaignSeams` (`s8-campaign.ps1:948-949`) lists eleven seams, and `Assert-VLiteS8CampaignInputs`
also requires `Retention` (`:1778-1780`).

| Seam | Built by | Shape the campaign uses |
|---|---|---|
| `ArmGet`, `ReadReplicas`, `Fault`, `ReadConsole`, `Clock`, `Sleep` | `New-VLiteS8CampaignSeams -Transport -LogChannel -Plan -Retention` (`s8-campaign-seams.ps1:469-528`), unchanged | as batch 73 built them |
| `RequestStep` | the composition: `Invoke-VLiteS8RequestStep -Plan -Ledger -Step -Values -Binding -Publish -Transport -Persist` (`s8-driver-steps.ps1:745-801`) with no `-ReadOutput`. `-Publish` is `New-VLiteS8EvidenceFixedPublisher $target $plan.requestSteps $evidenceSend $sleep` (`s8-evidence-store.ps1:467-479`), `-Binding` is the foundation's binding, `-Persist` is `New-VLiteS8LedgerWriter $ledgerPath` (`QDW:1930-1939`) | `& $Seams.RequestStep $Step $Values` (`s8-campaign.ps1:1284`); the campaign gates each step itself (`:1278`) |
| `ReadOutput` | the composition: `Read-VLiteS8StepOutput $channel $job $execution $markers $notBeforeUtc $retention` (`s8-log-channel.ps1:406`) | `@{job; execution; markers; notBeforeUtc}` (`s8-campaign.ps1:1298`) |
| `D9Step` | the composition: a closure over `Invoke-VLiteS8D9Step` (`s8-d9-step.ps1:254-372`; section 5.1) | `& $Seams.D9Step` with no argument, returning a map with an `acceptance` map (`s8-campaign.ps1:1907-1910`) |
| `CollectLive` | the composition: a closure over `New-VLiteS8C4Live` (`s8-c4-evidence.ps1:1002-1039`; section 5.2) | the suffix's live stage in, a packet result with `Bytes` and `Ref` out, `Ref` naming exactly those bytes (`s8-campaign.ps1:1445-1449`; batch 80: the suffix's guard reads the packet's window from its bytes, `dd009-s8-campaign.md` section 15) |
| `StepGate` | Run's gate: `New-VLiteS8RehearsalGate` over Run's window (`s8-rehearsal.ps1:191-209`), the gate phase 2 also takes | any name: `d9`, each request step, each fault |
| `Retention` | `New-VLiteS8C4Retention (New-VLiteS8EvidencePublisher $target $evidenceSend $sleep) $RetentionCache` (`s8-c4-evidence.ps1:80-88`, `s8-evidence-store.ps1:458-465`), one instance for the whole composition, over Run's one refs cache (batch 80) | `{Publish, refs, artifacts, Cache}` |

The composition builds its own log channel, `New-VLiteS8LogChannel $plan.logWorkspaceCustomerId $senders.Log $clock
$sleep` (`s8-log-channel.ps1:292`). Phase 2's channel, retention and ledger writer are local to `Invoke-VLiteS8PhaseTwo`
(`QDW:2536`, `:2570`, `:2544`), and none of them holds state the composition needs. A second ledger writer over the
same file is safe, because each write is one append and flush (`QDW:1930-1939`). A second retention republishes
identical bytes through the store's 409 readback. Since batch 80 (coordinator ruling 1), Run makes one refs cache
(`New-VLiteS8C4RefsCache`) and passes it to `Invoke-VLiteS8PhaseTwo` and to the composition as `-RetentionCache`, so
the composition's retention, its live packets' collections included, finds what phase 2 retained, the foundation's
collection among it, as the first exact reference, with no store call (`dd009-s8-c4-evidence.md`, batch 80). Without
`-RetentionCache` a retention keeps its own, as before.

### 1.3 The values with no producer today

**`bindingRef`.** The composition retains the canonical bytes of the foundation's binding,
`Get-VLiteS8C4CanonicalBytes $phase2.foundation.binding`, as `application/json`, through the composition's retention.
- Those are the bytes whose C4 tagged digest every request's envelope already carries (`s8-driver-steps.ps1:770`).
- drv parses the artifact as a `CampaignBinding` (`src/server/tenant_provisioning/trusted_invocation.rs:493-496`).

**`successor`.**
- **`fqdn`** is `properties.configuration.ingress.fqdn` of one `ArmGet @{kind='app'; role='w0'}`
  (`s8-campaign-seams.ps1:287-291`), read before the campaign. The read retains its intent and response, so the
  value's source is evidence.
- The campaign doc says the FQDN comes "from its ledgered readback" (`dd009-s8-campaign.md:57` at `206d789d`), but the
  ledger keeps no app readback, and ACA assigns the FQDN after the admitted body.
- The read is retried like a console read: three GETs, 15 seconds apart, while there is no answer, a 408, a 429 or a
  5xx. A 200 without a string FQDN refuses `s8_run_composition_refused: successor`, as does running out of reads.
- **`audience`** is `plan.documents['backend-trust'].json.audience`, the one writer audience in the documents (the QDW
  suite's manifest, `qualify-disposable-writer.test.ps1:1465`).
- The campaign then applies CR-I8-2's two checks itself (`s8-campaign.ps1:1808`, `s8-successor-route.ps1:22-43`).
- S5 should confirm both sources (Q5).

**`landed`.** The go record names what has landed. Today its schema `vlite.s8-go/1` holds only `modes`, `reviewed`
and `schema` (`s8-go.ps1:22-36` at `206d789d`). Proposed:
- go v2 adds `landed`: a sorted, unique subset of `$script:VLiteS8ScenarioPrerequisites`, admitted only in a record
  that names Run;
- `Test-VLiteS8Go` returns it, and Run passes it on;
- so the coordinator, who reviews the go, attests it.

It matters. Without `S5 slice E`, seven of the nine driven rows are NOT EXECUTED: campaign-driver, S8-01, S8-03,
S8-03-seed-claimed, S8-04, S8-09-set-readers and S8-14 (`s8-scenarios.ps1`, the rows' `requires`). The alternative is a
v9 field `landed`, which the operator would attest instead (Q4).

**The archive target's retained bytes** (the candidate's `ArchiveTarget`). The bytes are drv's projected
`archive-target-g1`: `[Text.UTF8Encoding]::new($false, $true).GetBytes((Get-VLiteS8TargetValue
$plan.documents['archive-target'].json $binding.principals.drv.client_id))` (`s8-secrets.ps1:451-455`; drv's
secret set, `:63`). They are retained as `application/json`.
- **Why drv's bytes:** d9-accept runs in drv's request job. G compares the retained bytes with the target file this
  invocation connected with (`verify_target`, `trusted_invocation.rs:1293-1302`), and `connect` requires the binding's
  `archive_target_digest` to be that file's live digest (`:557-564`).
- **The check:** the composition checks, before retaining, that the bytes' SHA-256 is
  `binding.archive_target_digest.value`, the check `New-VLiteS8D9Candidate` makes again (`s8-d9-candidate.ps1:141-144`).
  w0's copy, which has w0's client ID, or bytes with a trailing LF, refuse `s8_run_composition_refused: archive target`.
  So a wrong derivation fails closed before D9 (Q6).

**The acceptor policy's retained copy** (`AcceptorPolicy`, `AcceptorPolicyBytes`). W1b's bytes are read with
`git cat-file blob <candidateSha>:src/server/tenant_provisioning/d9_readers/s8-acceptor-policy.json`, as Run's W1b
listing check reads them (`s8-capacity.ps1:555-571`), and retained as `application/json`.
- The candidate requires the reference to name exactly those bytes (`s8-d9-candidate.ps1:196`, `:87-94`). G compares
  them with the W1b compiled into the image, which is built from the same commit.
- The producers read the same bytes (section 2).
- G refuses a draft W1b before any other check ("acceptor policy is a draft",
  `src/server/tenant_provisioning/d9_readers/authorize_tests.rs:71-91`). Run therefore refuses a draft W1b at its
  pre-check, before phase 2, instead of spending a run to reach G's refusal (Q10). Today's committed W1b is a draft.

**The validity window** (`ValidFrom`, `Expires`, in ms). G checks `valid_from <= now < expires` at D9
(`src/server/failover_suffix/qualification.rs:974-976`). It checks it again at the suffix's qualification: the
acceptance time inside the window (`:735-736`), and `now < expires` after its live reads (`:1103`). Proposed:
- `ValidFrom` = the composition's clock minus 300 s, the go's skew allowance (`s8-go.ps1:8`), so a harness clock ahead
  of drv's doesn't make the candidate not yet valid;
- `Expires` = the window's end (phase 1's baseline `capturedAtUtc` plus `limits.activeSeconds` in whole seconds, as
  Run's R7 floors it once (section 4.2), the rehearsal's ruling 12, `s8-rehearsal.ps1:171-189`) plus drv's
  `replicaTimeout` (at most 6900 s, `s8-driver-steps.ps1:765-766`)
  plus 300 s. A suffix that starts just before the window closes is then still inside `expires` at its
  qualification;
- the composition refuses a window whose end has passed;
- `New-VLiteS8D9Candidate` checks the window against its own clock (`s8-d9-candidate.ps1:197-202`).

G sets no maximum length (Q7).

### 1.4 `New-VLiteS8D9Candidate`'s inputs

`New-VLiteS8D9Candidate` (`s8-d9-candidate.ps1:124-213`) reads and retains nothing (its header, `:12-13`). Every
`ArtifactRef` must name an object in the run's own `s8-evidence` container at its exact ETag. G reads each through
`read_evidence`, which checks the name `objects/<sha>`, the ETag, the length and the SHA-256
(`trusted_invocation.rs:756-780`).

| Input | Source |
|---|---|
| `Binding` | `phase2.foundation.binding` (`s8-foundation.ps1:117`); it must equal `New-VLiteS8FoundationExpected`'s binding (`:82-101`), which the composition checks |
| `ArchiveTarget` | the retained drv target bytes (section 1.3) |
| `Capacity` | `phase2.writerImageCapacity`'s `{file, measurement, approved_record}` references, published in phase 2 (`QDW:2573-2574`, `Publish-VLiteS8CapacityEvidence` `:2381`) |
| `S7` | W2's `s7_evidence` for kind `s7` (`s8-s7-provenance.ps1:443-446`), produced in-run (section 2) |
| `Prerequisites` | W3's `prerequisites`, s2-c, s3-b2 and cr-s4-1 in G's order (`s8-d9-prerequisites.ps1:111-128`), produced in-run (section 2) |
| `WpB1` | in-run from phase 2's checkpoint (section 2.6) |
| `C4` | `{foundation = phase2.foundation.packet, foundation_digest = phase2.foundation.digest, binding_digest = Get-VLiteS8C4Tagged 'vlite.s8-c4-binding/1' (Get-VLiteS8C4CanonicalBytes $binding), producer_policy_approval = phase2.checkpoint.policyApproval}`; the candidate checks each (`s8-d9-candidate.ps1:187-195`) |
| `AcceptorPolicy`, `AcceptorPolicyBytes` | W1b at the candidate, retained (section 1.3) |
| `ProducerPolicyBytes` | `Read-VLiteS8ProducerPolicy $inputs.producerPolicyApproval` (`QDW:376`), the bytes B-POLICY has already checked against the running producer (`QDW:1294`) |
| `ValidFrom`, `Expires` | section 1.3 |
| `Clock` | Run's clock, in Unix ms |

## 2. W2, W3 and WpB1

### 2.1 Why the records can't be pinned beforehand

- **W2's sources are references into the run's container.** W2 publishes the raw run, job and log, then a result
  whose `sources.{run,job,log}` are those objects' `ArtifactRef`s. Each carries its `retention_revision`, the ETag the
  create-only PUT returned (`s8-s7-provenance.ps1:362-369`, `:384-402`, `:436-440`). The `s7_evidence.retained_result`
  and each prerequisite's `evidence.artifact` are references too (`:441-452`).
- **G reads every one of them from this run's container at that ETag.** It reads the W2 result (`d9_readers/s7.rs:197`)
  and then its run, job and log (`:289`, `:302`, `:312`), through `read_evidence` over the invocation's evidence store
  (`trusted_invocation.rs:756-780`).
- **That container exists only once phase 2 creates it.** The run actor writes it only after its grant takes effect
  (`QDW:2564-2570`). The store assigns an ETag at PUT time, so no ETag can be known beforehand.

So W2's and W3's records, and the candidate fields built from them, can only be made inside Run, after phase 2's
foundation. What can be fixed beforehand is their input: the CI run's exact GitHub bytes.

### 2.2 The design

1. **Before Run, the capture.** The operator captures the go SHA's CI run once. The producers themselves drive the
   capture, through a recorder and with dry publishers, so the capture holds exactly the requests they make, and their
   checks have passed over exactly those bytes (section 2.3).
2. **Pinned.** s8-inputs v9's `ciEvidence` names the run, its attempt, and the capture by path and SHA-256 (section 3).
   The capture document pins each response body by SHA-256.
3. **In Run, before any Azure call,** a pre-check runs W3 and W2 over a replay of the capture with dry publishers, so a
   bad capture refuses before phase 2 spends anything (section 2.5).
4. **In Run, after the CANDIDATE foundation,** the same producers run again over the replay, with the run actor's live
   publishers, and their outputs become the candidate's `S7` and `Prerequisites`.

The replay has no network path. It answers only the pinned exchanges, so Run contacts no GitHub host and holds no
GitHub token. The producers are unchanged and still make every check they make today, so the capture adds no trust:
- the run's and job's identities, the head commit, success, the event (push or `workflow_dispatch`), the workflow
  path, the job name (P3);
- each required case in the log (P3b);
- the workflow blob at the head commit, read from git.

`captured_unix_ms` is the capture's time, which the capture document records, because Run's producers take a clock that
returns it. G only checks its format (`d9_readers/s7.rs:101`; `s7_tests.rs:771-773`).

The pinned capture is also bound into the binding: v9's canonical bytes are phase 2's plan (`QDW:2509`), which the
checkpoint retains as the binding's `phase2_plan` (C3).

### 2.3 The capture (before Run)

- **Who and when.** The operator runs it after the go SHA's CI run has finished, with the four W1b jobs successful in
  one attempt: `ha-azurite` for `s7`, and `ha-s2-c`, `ha-s3-b2` and `ha-cr-s4-1` for the capabilities
  (`src/server/tenant_provisioning/d9_readers/s8-acceptor-policy.json`, `s7` and `capabilities`). It runs before
  s8-inputs v9 is written, within the go's 72 hours (`s8-go.ps1:7`).
  - W2 admits only a push or `workflow_dispatch` run (`s8-s7-provenance.ps1:19-21`, `:40`), and `ci.yml` runs on push
    only for `main` (`.github/workflows/ci.yml:3-7`). So an HA go's run is a `workflow_dispatch` on the go's ref, never
    a pull request's run.
  - `scripts/ci_policy.py` routes a `workflow_dispatch` run as full CI (`:115-133`), so the HA jobs run.
- **Identity.** The operator's GitHub identity, through `gh auth token --hostname github.com`. That is the GitHub
  sender's live default (`s8-github-capture.ps1:57-63`), built only under the command line's live switch (`:50-56`,
  `QDW:418`). It needs read access to the repository's actions. The token goes only to `api.github.com`; the log body
  is fetched anonymously from the signed redirect (`s8-github-capture.ps1:231-232`). No Azure call is made.
- **What it reads.** Exactly what W3 and then W2 (kind `s7`) request, over `ciEvidence`'s run and attempt:
  - the jobs pages, at most 10 (`:177-205`);
  - the run (`:213-216`);
  - per kind, its job (`:217-221`), its log redirect, a 302 with one `Location` (`:222-230`), and its log (`:232`).

  A request repeated with the same URL, step and anonymity is answered from its first answer, so each such key has one
  answer. Each kind asks for the jobs pages and the run again.
- **What it writes.** Create-only, into the run's private folder (rehearsal ruling 11; `Write-VLiteS8EvidenceFile`):
  - `github-capture.json`, canonical, schema `vlite.s8-github-capture/1`: `{schema, repository, runId, attempt, headSha,
    capturedUnixMs, exchanges}`. Each exchange is `{url, step, anonymous, maxBytes, status, contentType, location,
    body: {path, sha256, length}}`, in first-request order;
  - one `github-capture-<sha256>.bin` per distinct body.

  It prints the document's path and SHA-256 for `ciEvidence.capture`. A producer's refusal writes nothing. The
  redirect's `Location` is a signed URL that GitHub expires within minutes. It stays in the owner-only run folder and is
  never published to `s8-evidence`.
- **Its own go check (Q3).** The capture first checks the go for Run at the candidate (`Test-VLiteS8Go -Mode Run`), so
  only a go-approved commit's CI run is captured.
- **Inputs.** A small manifest, `s8-capture-inputs` version 1 in the run folder: `{schema, version, runId,
  candidateSha, ciEvidence: {repository, runId, attempt}}`. The CLI shape is the CI child's (`-Mode Capture`).

### 2.4 The replay sender

`New-VLiteS8GitHubReplaySender` takes a verified capture and returns
`@{ Send; Served; Refusals; Total }`. As built, `Total` is the capture's exchange count, which the unused-exchange
check compares with `Served`.
- **`Send`** has the live sender's signature, `param([string]$Url, [long]$MaxBytes, [string]$Step, [bool]$Anonymous)`
  (`s8-github-capture.ps1:67`).
  - It answers a request whose URL, step and anonymity equal one exchange's, all compared ordinally, and only if
    `MaxBytes` equals the bound that exchange recorded. As built, this is stricter than "at least the body's length":
    the producers ask each step with a fixed bound (1 MiB, and 64 MiB for the log; `s8-github-capture.ps1:183-229` at
    `991640cf`), so the same commit's producers ask the replay with the capture's bounds. Any other bound
    refuses `max bytes`.
  - The answer is a new `[hashtable]`, as `Invoke-VLiteS8GitHubCapture` requires (`:148-151`):
    `@{ StatusCode; Body = <a copy of the bytes>; Headers = @{ 'Content-Type' = [string[]]; 'Location' = [string[]] } }`
    These are the only two headers the producers read (`:157`, `:223`).
- **Any other request throws** a fixed text that never echoes the URL. `Invoke-VLiteS8GitHubCapture` reports it as
  `s8_github_capture_refused: <step> sender` (`:137-147`). The replay records its own rule in `Refusals`, for
  `run.json`.
- **After the producers,** every exchange must have been served, or the replay refuses
  `s8_github_replay_refused: unused exchange`. So the capture holds nothing the producers didn't ask for.
- **Reading the capture** (`Read-VLiteS8GitHubCapture`) checks:
  - the schema and its exact members;
  - unique `(url, step, anonymous)` keys;
  - a 302 with exactly one https `Location`, and a JSON answer with a content type;
  - each body file is directly in the run folder, has no link, and has its SHA-256 and length;
  - `repository`, `runId` and `attempt` equal `ciEvidence`'s, and `headSha` equals `candidateSha`.

  Every text comparison is ordinal (`String.Equals` with `StringComparison.Ordinal`; s8-ordinal's rule).

### 2.5 In Run: the pre-check and the producers

- **Pre-check, before phase 2** (step R6 in section 4.2; `Test-VLiteS8RunCiEvidence`). R4 has already refused a draft
  W1b (Q10, section 9), so the pre-check doesn't read W1b's status again. It runs `Invoke-VLiteS8D9Prerequisites` and
  `Invoke-VLiteS8S7Provenance -Kind 's7'` over one replay, then checks that every exchange was served. The publishers
  are dry and answer `'"dry"'`, which W2's reference check admits (`s8-s7-provenance.ps1:364`).
  - The resolver is `New-VLiteS8S7GitResolver` over the candidate checkout (`:311`).
  - The clock returns `capturedUnixMs`.
  - Nothing is retained.
  - A refusal is `s8_run_refused: ci evidence: <the producer's or the replay's message>`. When a producer's refusal
    follows one of the replay's own, ` (replay: <the replay's first rule>)` is appended.
- **Producers, after the foundation** (gate `producers`, step C1). They are the same two calls over a fresh replay, with
  `-Publish` the composition's evidence publisher and `-PublishLog`
  `New-VLiteS8EvidencePublisher $target $evidenceLogSend $sleep -Log` (`s8-evidence-store.ps1:458-465`). The log path
  needs an evidence sender built with `-Log` (64 MiB, `text/plain`; `:78-79`, `:297-310`): a third sender beside phase
  2's two (section 4.2).
  - Each kind publishes its run, job, log and result. The run's bytes are the same for all four kinds, and their
    republish reuses the object.
  - A later kind's refusal leaves the earlier kinds' objects retained but unreferenced
    (`s8-d9-prerequisites.ps1:17-19`).

### 2.6 WpB1

- **`artifact`** is `phase2.checkpoint.seedAuthorization`, the seed authorization the checkpoint retained. G requires it
  to equal the C4 foundation's `seed_authorization` exactly (`qualification.rs:1010`), and the foundation was taken
  with that same reference (`s8-foundation.ps1:113`). It must also be WP-B1's proof object by raw SHA-256
  (`dd009-s3-d9-p4.md:24-25`).
- **`semantic_digest`** is `{protocol = 'vlite.wp-b1-approval/1', value = SHA-256 of the exact ASCII bytes
  {"schema":"vlite.seed-no-readers-approval/1","mode":"absent"}}` (`dd009-s3-d9-p4.md:26`). Those bytes are the
  product's `APPROVAL` constant (`src/server/tenant_provisioning/d9_readers/wp_b1_tests.rs:27`).

No CI input, no producer run and no live read: the composition builds it from phase 2's result.

### 2.7 Refusals

| Where | Refusal |
|---|---|
| The capture, the GitHub sender | `s8_github_capture_refused: <step> <request,token,body,oversized,deadline,sender,...>` (`s8-github-capture.ps1:12-14`, `:136-154`) |
| W2 | `s8_s7_refused: <rule>`; a publisher's refusal as `<rule> publish (s8_evidence_refused: ...)` (`s8-s7-provenance.ps1:27`, `:371-382`) |
| W3 | `s8_prerequisites_refused: <rule>`, or `<kind>: <W2's message>` (`s8-d9-prerequisites.ps1:19-20`, `:122`) |
| The replay (new) | `s8_github_replay_refused: <rule>`, for the capture's integrity and unused exchanges |
| Run's pre-check (new) | `s8_run_refused: ci evidence: <message>`, before any Azure call |
| The composition (new) | `s8_run_composition_refused: <rule>` (archive target, binding, successor, foundation readback, ...), before the campaign's first call |
| The candidate | `s8_d9_candidate_refused: <rule>` (`s8-d9-candidate.ps1:22-24`) |
| D9 | `s8_d9_step_refused: <rule>` before a write, or `s8_d9_step_stopped: ...` (`s8-d9-step.ps1:61-63`, `:364-371`) |
| The campaign | `s8_campaign_refused: <name>` before its first call, or `s8_campaign_stopped: <at>: <message>` (`s8-campaign.ps1:1776-1817`, `:1983-2032`) |

## 3. s8-inputs version 9

The delta from version 8:
- **`version` 9.** `Test-VLiteS8Inputs` requires 9 (`QDW:1135-1137` reads 8 at `206d789d`), and the suites' golden
  manifests change with it.
- **One new optional top-level field, `ciEvidence`.** It joins the admitted fields the way `producerPolicyApproval` does
  (`QDW:1253-1257`).
  - It has exactly the members `repository`, `runId`, `attempt` and `capture`, admitted ordinally. QDW is still in
    s8-ordinal's pending list, so the new code compares with `String.Equals` and `Ordinal`, not `-cnotin`.
  - `repository` matches `\A[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+\z`, without a `.` or `..` segment
    (`Get-VLiteS8GitHubRoot`, `s8-github-capture.ps1:36-44`).
  - `runId` and `attempt` are JSON integers from 1 to 2^53-1: no string, float or boolean
    (`ConvertTo-VLiteS8GitHubNumber`, `:16-28`).
  - `capture` has exactly `{path, sha256}`. It is read with `Read-VLiteS8RecordBytes` relative to the run folder, and
    its SHA-256 is over the capture document's exact bytes (`QDW:463-472`).
- **Run requires `ciEvidence`.** Without it, Run names the reason (`s8_run_refused: ciEvidence is required for Run`), as
  it names the missing approval (`QDW:3421-3423` at `206d789d`). Plan, Rehearsal, Postflight and Cleanup admit a
  manifest with or without it, and Plan checks its record hash.
- **The binding.** `planSha256` hashes the canonical inputs, so it binds `ciEvidence` and the capture's hash. So does
  the checkpoint's `phase2_plan`, and with it the campaign binding.
- **Postflight** re-hashes the manifest's records, the capture document among them. The bodies are pinned inside the
  capture document.
- **`landed`** stays out of v9 if go v2 carries it (Q4). Otherwise it would be a v9 field: a sorted, unique array of
  `$script:VLiteS8ScenarioPrerequisites` names.

## 4. QDW's load list, Run's sequence and its outcomes

### 4.1 The load list

QDW adds two dot-sources after `s8-campaign-seams.ps1` (`QDW:3757`), in the literal form W1a's closure admits
(`s8-producer-policy.ps1:86-104`):
- `s8-run-composition.ps1` (new, S3). It loads `s8-d9-step.ps1`, which loads `s8-d9-candidate.ps1`, then
  `s8-d9-prerequisites.ps1`, then `s8-s7-provenance.ps1`, then `s8-github-capture.ps1`;
- `s8-github-replay.ps1` (new, S3).

This changes three other things:
- **W1a's producer closure grows** by these seven modules, beyond batch 73's own additions, so W1a is regenerated in
  the same batch. The approval's commit must then be at or after it (B-POLICY, `QDW:1291-1294`).
- **Both new modules join s8-ordinal's `$scanned` list in the same commit, never `$pending`.** They must pass the
  ordinal scan, under the coordinator's rule that `$pending` only shrinks (`dd009-s8-ordinal.md`).
- **D3 still applies.** Neither new module names the seed's staging receipt in code
  (`qualify-disposable-writer.test.ps1:469-482`).

### 4.2 Run's sequence

As built: `Invoke-VLiteS8RunMode` in `s8-run-mode.ps1` (S3; the coordinator moved it from the CI child to S3 on
2026-12-07), modelled on `Invoke-VLiteS8Rehearsal` (`s8-rehearsal.ps1:443-602`). Every live part is one of 17 seams
(`$script:VLiteS8RunSeamNames`, `s8-run-mode.ps1:87`) or an existing function, so QDW's `-Mode Run` only calls it and
prints its result. The cites below to `s8-run-mode.ps1` are at `25367ee5`, as the header says.

**Before any Azure call.** A refusal here returns `S8_REFUSED` with `azureCalls=0`, writes nothing, and exits 1.
- **R0.** `-AttestExclusiveResourceGroup` is required (`s8-rehearsal.ps1:450`), and so is an ARM transport.
- **R1. Run's wiring check** (`Assert-VLiteS8RunModeWired`, `:117`), as `Assert-VLiteS8RehearsalWired` checks the
  rehearsal's (`s8-rehearsal.ps1:79-94`). `$script:VLiteS8RunNeeds` (`:92`) lists, per seam, the functions its default calls, and under
  `Run` those Run calls itself; `$script:VLiteS8RunParameters` (`:103`) lists the parameters Run passes each by name,
  phase 2's and the composition's through their splatted arguments' keys. A replaced seam needs nothing. Unless the
  Composition seam is replaced, the composition's own wiring (`Assert-VLiteS8RunCompositionWired`) joins it, every
  missing name in one refusal. The suite derives both tables from the module's syntax tree and pins them.
- **R2. The run folder** is admitted (`Assert-VLiteS8RunFolder`, `s8-rehearsal.ps1:136-145`), and the ledger is a new
  file directly in it (`Assert-VLiteS8RunFile`, `s8-rehearsal.ps1:147-154`).
  - The run refuses a rerun when `phase2-result.json`, `campaign.json`, `run.json` or `rehearsal.json` exists there,
    as a file or a folder (ruling 13). A Run takes its own run ID.
  - The coordinator's addition: the folder must be short enough for the export at R13, which refuses a local path over
    240 characters (`s8-evidence-export.ps1:235`), only after the campaign. `Get-VLiteS8RunExportPathLength`
    (`s8-run-mode.ps1:242`) builds the longest path the export could write, as the exporter builds it: the last export
    folder the run can take (`export-99`, `s8-rehearsal.ps1:50`, `:311-322`), `s8-evidence-export`, `blobs`, then the
    longest name the evidence container is written under (`Get-VLiteS8RunEvidenceNames`, `s8-run-mode.ps1:222`). That
    name is a revocation marker, `s8/control/v1/revoked/<64 hex>.json` (`s8-evidence-store.ps1:95-98`), so 127
    characters follow the folder. A folder of up to 113 characters fits, and a longer one refuses
    (`s8-run-mode.ps1:354-355`). A folder like `Q:\vlite-s8-runs\<run ID>` is 29.
- **R3. `Test-VLiteS8Inputs`** (v9's admission is S7a's, merged here from `7f0eb0f5`), then the approval and
  `ciEvidence`, each by its exact name (`Test-VLiteS8RunModeMember`, ordinal), then W1a's bytes at the approval's
  commit (`Read-VLiteS8ProducerPolicy`). The refusals are `$script:VLiteS8NoPolicyStart` and S7a's text,
  `s8_run_refused: ciEvidence is required for Run`, which the suite pins to QDW's `$script:VLiteS8NoCiEvidence`.
- **R4. W1b's listing** (`Assert-VLiteS8CapacityListed`). It refuses a draft W1b, Q10's one status check (section 9).
  Then W1b's exact bytes from the same blob (`Read-VLiteS8RunAcceptorPolicy`, `:201`, `git cat-file blob` at
  `<candidate>:<the acceptor policy's path>`), since the listing returns nothing.
- **R5. The go for Run** at the candidate, through Run's own Go seam (`:155`): `Test-VLiteS8Go -Mode 'Run'` at
  `candidateSha`, the HEAD that R3's `Test-VLiteS8Inputs` and the live gate both check. QDW's live gate
  (`Assert-VLiteS8LiveGo`) discards `Test-VLiteS8Go`'s map, so R5 can't take `landed` from it (the coordinator's R5
  constraint, from S2's landed-chain probe).
  - `landed` is go v2's (Q4; S7a's `d4bdc4dc`), a `[string[]]` in the map. `Assert-VLiteS8RunModeLanded` (`:258`)
    refuses anything else, then admits each name by the campaign's own check (`New-VLiteS8CampaignRows`), the check the
    composition repeats at C0. Order and uniqueness are the go record's.
  - The check returns nothing. Run takes the map's own list (`:378`) to `run.json` (`:415`) and the composition's
    `-Landed` (`:464`), never through a function's return, where none would become `$null` (which the campaign refuses)
    and one name a bare string. The suite pins `[]`, `[K2b]` and `[K2b, S5 slice E]` through the real `Test-VLiteS8Go`
    on both shells.
- **R6. The CI evidence pre-check** (section 2.5): `Read-VLiteS8GitHubCapture` over v9's `ciEvidence`, then
  `Test-VLiteS8RunCiEvidence` over W1b. Run passes no resolver: W2's default reads the executing checkout, which every
  live sender's go check holds at the candidate.
- **R7. The plan and the window.**
  - The plan, the window's start (`Get-VLiteS8RehearsalWindowStart`, `s8-rehearsal.ps1:171-189`), `limits.activeSeconds`
    and `cleanupSeconds`, and the gate (`New-VLiteS8RehearsalGate`, `s8-rehearsal.ps1:191-209`).
  - `limits.activeSeconds` is floored once (`ConvertTo-VLiteS8RehearsalSeconds`), and a floor outside 1 to 28800 s,
    the composition's C0 range (`$script:VLiteS8RunCompositionActiveMax`), refuses `s8_run_refused: limits.activeSeconds`
    here, before any Azure call (`s8-run-mode.ps1:386-389`). The gate, the composition's `-ActiveSeconds` and `run.json`
    take that one `[long]`. This is B2's fix for the coordinator's review of `20c4020c` (Medium). JSON's `28800.0` reads
    as a `[double]` on pwsh and a `[decimal]` on 5.1, and R3 admits either. Before B2, the composition read the raw value
    again and refused it as `window`, after phase 2 had run live.
  - The senders for Run: phase 2's log and evidence pair from `$script:VLiteS8PhaseTwoSenders`, whose keys the suite
    pins (`qualify-disposable-writer.test.ps1:5950`). The third, the `-Log` evidence sender, comes from its own Run
    seam (`EvidenceLogSender`), so that pin is unchanged.
  - The run-actor probe for Run (`QDW:2120-2128`).
- **R8.** `notBeforeUtc` is read from the clock and must be a UTC `DateTime`. It sends nothing, so it sits before the
  first Azure call, and a clock without UTC refuses `s8_run_refused: clock` with `azureCalls=0`.

**Azure from here.** Nothing after R8 throws to the caller, and `run.json` is written in a `finally`, as the rehearsal
writes `rehearsal.json` (`:596-601`). An unforeseen failure is a reason, and `run.json` keeps it as `unexpected`.
- **R9. Phase 2** runs without `-AllowNoProducerPolicy`, with the gate, the attestation and the probe.
  - Its planned stop is exactly `$script:VLiteS8AfterFoundation` (`s8-foundation.ps1:39`), thrown after
    `Assert-VLiteS8FoundationCandidate` (`QDW:2625-2626`).
  - `Get-VLiteS8RehearsalStopKind` names it `foundation` when there is an approval (`s8-rehearsal.ps1:211-221`).
  - Any other stop is unplanned, and so is phase 2 returning without one.
- **R10. `phase2-result.json`**, written as the rehearsal writes it (`:513`). Unless it is persisted, the stop is
  unplanned.
- **R11. Only after a planned stop: the composition** (S3's `Invoke-VLiteS8RunComposition`, section 5), with the run
  folder as its `-InputRoot` (batch 81). Its steps are:
  - **C1.** gate `producers`, then W3 and W2 over the replay (section 2.5);
  - **C2.** retain `AcceptorPolicy`, `ArchiveTarget` and `bindingRef`, then publish W7, phase 1's receipt as C0 read it,
    create-only at `receipts/v1/image.json` through the fixed-name publisher (batch 81);
  - **C3.** read the foundation back (section 5.2), and build the validity window, WpB1 and the candidate;
  - **C4.** gate `successor`, then read the successor;
  - **C5.** build the eleven seams, `Retention` and the Context;
  - **C6.** gate `campaign`, then `Invoke-VLiteS8Campaign`.

  The composition fills a record as it goes, so a refusal or a stop keeps what it reached. Each gate is a direct
  `& $Gate '<name>'` call, and `$script:VLiteS8RunCompositionGates` pins the names, so the CI child's suite can pin Run's
  whole gate sequence. A throw starting `s8_campaign_stopped: ` (compared ordinally) is the campaign `stopped`; any
  other throw, the composition's refusals and gate stops among them, is `refused`; a return is `done`.
- **R12. `campaign.json`**, written whenever R11 started. It holds the composition's record and `Result.campaign` (rows,
  steps, transfer, `d9At`, stop), which the campaign fills as it goes (`s8-campaign.ps1:1831-1836`).
- **R13. The export and cleanup** always follow once phase 2 has started.
  - A stop that left no phase-2 ledger, or no plan in phase 2's result, leaves only phase 1's ACR: `cleanup` is
    `phase-1-only`, and `run.json` names `-Mode Cleanup` with phase 1's files.
  - Otherwise the export runs when `Test-VLiteS8EvidenceExportRequired` requires it (`s8-cleanup.ps1:381`).
  - The executions-ended observation follows (`s8-rehearsal.ps1:583`), then `Invoke-VLiteS8Cleanup`
    (`s8-cleanup.ps1:574`). Cleanup is not gated: it must run after the window closes. Its time against its own
    allowance is recorded (`cleanupElapsedSeconds`, `cleanupOverrun`), never enforced.
  - If cleanup refuses, for example because an execution has not ended, the run stays up for `-Mode Cleanup`.
- **R14. `run.json`**, `vlite.s8-run/1`: the go and `landed`, the capture by its SHA-256 and run attempt (never an
  exchange or a URL), the window and its gate log, the stop, each file's SHA-256, the export, the observations, cleanup
  and the outcome. Postflight stays its own mode.

Run's safety probes: none (Q11), on condition that the same go's rehearsal, with the same candidate and resource group,
ran its probes clean before Run. The residual is recorded below.

### 4.3 Outcomes

Every result prints `qualification=INCOMPLETE` (`QDW:3686`). The rows are evidence for review, not a verdict the
harness prints.

| Where Run ends | Files | Export and cleanup | Status | Exit |
|---|---|---|---|---|
| A refusal at R0-R8 | none | none: nothing exists | `S8_REFUSED`, `azureCalls=0` | 1 |
| Phase 2 stops before its foundation, or its foundation is not CANDIDATE (`s8-foundation.ps1:38`, `:120-127`) | `phase2-result.json`, `run.json` | yes, or phase-1-only (`s8-rehearsal.ps1:567-572`) | `S8_RUN_STOPPED`, `stop=unplanned` | 1 |
| `phase2-result.json` was not persisted | `run.json` | yes | `S8_RUN_STOPPED`, `stop=unplanned` | 1 |
| The composition refuses (C1-C5) | all three | yes | `S8_RUN_STOPPED`, `campaign=refused` | 1 |
| The campaign refuses (`s8_campaign_refused`) | all three | yes | `S8_RUN_STOPPED`, `campaign=refused` | 1 |
| The campaign stops (`s8_campaign_stopped`; D9's stop is one) | all three, with its rows decided by the stop rule (`s8-campaign.ps1:1983-2032`) | yes | `S8_RUN_STOPPED`, `campaign=stopped` | 1 |
| The campaign returns | all three | yes | `S8_RUN_DONE`, `campaign=done`, `rows=<count per status>` | with cleanup done and all three files persisted: 0 with no FAIL row, 2 with one or more (Q9); otherwise 1 |
| Cleanup refuses, after any of the above | as above | `cleanup=refused` | as above | 1 |

As built, `Invoke-VLiteS8RunMode` returns a map the CI child's `Format-VLiteS8Result` prints:
- **Always:** `status`, `qualification` (always `INCOMPLETE`), `azureCalls` (the ARM transport's requests; the log and
  evidence senders' aren't counted, as in the rehearsal), `reasons` and `exclusiveResourceGroup`.
- **After R8:**
  - `stop`: `planned` or `unplanned`;
  - `campaign`: `not run`, `refused`, `stopped` or `done`;
  - `rows`: the campaign's rows counted per status, in the campaign's status order, then any other status in first-seen
    order, with `(none)` for a row without a status; `$null` when the campaign kept no rows;
  - `cleanup`: `not run`, `done`, `refused` or `phase-1-only`;
  - the SHA-256 of each file persisted: `phase2Result`, `campaignRecord` and `run`.

**The exit code.** One function computes it: `Get-VLiteS8RunModeExitCode` (`s8-run-mode.ps1:310`).
- It is 0 or 2 only when all of these hold:
  - the status is `S8_RUN_DONE`, the stop `planned`, the campaign `done` and cleanup `done`, each compared ordinally;
  - all three SHA-256s are 64 lowercase hex;
  - the rows are non-empty, and each is one of the campaign's statuses (`s8-campaign.ps1:54`) with a count of at least 1.
- Then it is 2 when a FAIL row is counted, and 0 otherwise.
- Anything else is 1.

## 5. The D9 step's live seams, and Plan and scope

### 5.1 The D9 step

`D9Step` is `{ Invoke-VLiteS8D9Step` followed by its arguments `}`, with `-Result` a map the composition holds, so a
stop keeps its attempts (`s8-d9-step.ps1:270-272`):
- `-Plan`, `-Ledger`, and `-Candidate`, which is `New-VLiteS8D9Candidate`'s result;
- `-Binding` (the foundation's) and `-Retention`;
- `-CollectLive` (section 5.2);
- `-Publish` (the fixed-name publisher), `-Transport` and `-Persist`;
- `-Channel` (the composition's), with no `-ReadOutput`, so each attempt reads from just before its start (`:342-343`);
- `-RequestStep`, a wrapper that runs the gate as `d9-attempt` and then calls `Invoke-VLiteS8RequestStep` with the same
  named arguments (`:346-347`).

The campaign gates only before `D9Step` (`s8-campaign.ps1:1906`), but D9 starts up to its pool's two jobs
(`s8-driver-steps.ps1:126`), so each attempt takes its own gate (Q8).

The D9 step's sends, per attempt:
- the candidate, retained once;
- the seed-preflight stage's two republishes;
- the live C4 collection;
- the live packet, retained (and republished);
- the request step's nine commands;
- d9's marker read: `vlite.dd009-d9-accepted/1` after a Succeeded execution, `vlite.dd009-d9-refused/1` otherwise
  (`s8-d9-step.ps1:36-39`, `:154-173`).

### 5.2 `CollectLive`'s two shapes

| Caller | Call | Must return |
|---|---|---|
| the campaign's suffix | `& $Seams.CollectLive $stage`, the stage already built and republished by `New-VLiteS8C4SuffixLiveStage` (`s8-campaign.ps1:1445`; `s8-c4-evidence.ps1:884-894`) | an IDictionary with `Bytes` and `Ref`, `Ref` naming exactly those bytes: `New-VLiteS8C4Live`'s packet result (`s8-c4-evidence.ps1:928-937`) |
| D9 | `& $CollectLive` with no argument (`s8-d9-step.ps1:321-324`) | exactly one `byte[]` of 1 byte to 1 MiB, fresh each time: the composition builds `New-VLiteS8C4SeedPreflightStage $phase2.product $retention` (`s8-c4-evidence.ps1:872-882`), collects, and returns the packet's `Bytes` |

Since batch 80 each caller checks the packet's window on its clock before its request step and collects again while
it is stale, at most twice (`dd009-s8-d9-step.md`; `dd009-s8-campaign.md` section 15); the collector itself is
unchanged.

Both shapes wrap one collector, which calls
`New-VLiteS8C4Live $state $expected $records $ledgerBytes $foundation $stage` (`s8-c4-evidence.ps1:1002`), as the
rehearsal builds its C4 collection (`s8-rehearsal.ps1:223-252`):
- **`$state`** is
  `@{ Send = New-VLiteS8FoundationSend (New-VLiteS8RawReader $Transport); Publish = $retention.Publish; Cache = $retention.Cache }`
  (`s8-foundation.ps1:59-71`, `QDW:2139-2144`; `Cache` since batch 80).
- **`$expected`** is `New-VLiteS8FoundationExpected $plan $inputs $phase2` (`s8-foundation.ps1:82-101`), built once. Its
  binding must equal `phase2.foundation.binding` canonically, or the composition refuses `binding`.
- **`$records` and `$ledgerBytes`** are read from the ledger file at each collection: `Get-VLiteS8LatestByResource
  (Read-VLiteS8Ledger ...)` and the file's bytes. That is the pair `Measure-VLiteS8C4Ledger` requires.
- **`$foundation`** is `@{ Bytes; Artifacts = @{ <ledger raw_sha256> = <ledger bytes> } }` (`s8-c4-evidence.ps1:1004`,
  `:1013-1024`). Phase 2's result keeps only the packet's reference and digest (`s8-foundation.ps1:117`), so the
  composition reads both back once:
  - the packet, with `Read-VLiteS8EvidenceObject $target $phase2.foundation.packet $evidenceSend`
    (`s8-evidence-store.ps1:481-504`, which checks the exact name, length, SHA-256, ETag and content type);
  - then the packet's `ledger` reference, in the same way, after the packet's tagged digest is checked against
    `phase2.foundation.digest`.

  The alternative is for phase 2 to keep the bytes in memory, which is a QDW change (Q12).

### 5.3 What Run sends after phase 2, against today's lists

| Requests | Listed by Plan today | Admitted by scope today |
|---|---|---|
| The request steps' commands (d9, xfer, work, stage and suffix, per (step, n)) | yes, in phase 2's list (`s8-plan-commands.ps1:541-567`, `:608`) | yes |
| The campaign's own (ArmGet, ReadReplicas, Fault, ReadConsole, ReadOutput for work, stage and suffix, its three publishes) | yes, `campaign=` (`s8-campaign.ps1:2074-2138`) | yes, `-Campaign` (`s8-plan-commands.ps1:908-922`) |
| **d9's marker reads**, two markers on each d9 job | **no** | **no**: `Get-VLiteS8CampaignScopeQueryUrls` (`:760-792`) has no d9 template |
| Each live C4 collection: the foundation's reads, its scan objects, the live ledger and packet; up to 2 for D9 and up to 3 for the suffix | no: the campaign's list defers them to "their owners' listed commands" (`s8-campaign.ps1:2078-2079`) | the reads yes with the approval (`s8-plan-commands.ps1:889-893`); the objects yes (`:879`) |
| D9's publishes (the candidate, the stages' republishes, the live packets) | no | yes (objects) |
| The producers' publishes: per kind its run, job, log (`text/plain`) and result | no | yes (objects) |
| The composition's publishes (W1b, the archive target, the binding) and readbacks (the foundation packet and its ledger) | no | yes (objects) |
| W7, phase 1's receipt: its create-only PUT at `receipts/v1/image.json` and its readback (batch 81) | yes, `composition=` (`s8-run-composition.ps1:503-509`) | yes, `-Campaign` only (`s8-plan-commands.ps1:921`) |
| The successor read (w0's exact GET) | no | yes (an owned resource) |

### 5.4 The changes

- **S3:** `Get-VLiteS8RunCompositionCommands $Plan`, a pure function of the plan, in the module's style. It lists every
  row marked "no" above:
  - each live collection through `Get-VLiteS8FoundationScanList` (`s8-plan-commands.ps1:423`);
  - each publish through `Get-VLiteS8PublishCommands` (`:268-279`);
  - the d9 reads, through `Get-VLiteS8D9QueryUrls $Plan` (S3's, below), so the list and the scope share one builder
    (as built, at the CI child's request);
  - each with `step` set to `composition`, `producers`, `d9` or `suffix-live`, and with `when`.
- **The CI child:**
  - QDW's Plan prints it as `composition=` after `campaign=` and checks it with `Assert-VLiteS8CommandScope -Campaign`.
    It prints the line only when the plan carries `producerPolicyApproval` (S7a's batch-74 hook): `-Campaign` admits the
    foundation's C4 scans only with the approval (`s8-plan-commands.ps1:892-894`), and Run refuses without one at R3, so
    a plan without it has nothing to list, and Plan prints what it printed before batch 74.
  - `Format-VLiteS8Result` prints the new line (`QDW:3684-3727`).
- **S3, as built (the coordinator's second batch-74 assignment), in `s8-plan-commands.ps1` at `991640cf`:**
  - `Get-VLiteS8D9QueryUrls $Plan` (`:799`) returns d9's four templates: for each plan resource whose `requestStep` is
    exactly `d9` (ordinal), in plan order (d9-0, then d9-1), the accepted marker's read, then the refused marker's.
    Each is built as work's are, `Get-VLiteS8LogQuery $job "$job-0" @($marker)` with the execution and timespan
    placeholders, through one builder, `Get-VLiteS8ScopeQueryTemplate` (`:741`), which the campaign's templates use
    too. It refuses unless the d9 jobs are exactly d9's pool (`$script:VLiteS8RequestSteps`), numbered 0 and 1 as
    integers in plan order.
  - The markers are `$script:VLiteS8D9QueryMarkers` (`:796`), held here because the C73 lane loads this file without
    `s8-d9-step.ps1`; the suite pins them to `$script:VLiteS8D9StepContract`.
  - `Get-VLiteS8CampaignScopeQueryUrls` keeps its 18 templates, which QDW's C73 case pins with its equality to S2's set
    (`qualify-disposable-writer.test.ps1:829-831`). `Assert-VLiteS8CommandScope -Campaign` admits d9's four as their own set
    (`:917`), so the composition's commands pass under `-Campaign`, and refuse without it or under `-Rehearsal`, at d9's
    first read. This replaces the earlier "gains d9's two marker templates per d9 job": the result is the same set of
    admitted reads, with no QDW change.

## 6. Test plan

The plan as proposed. What was built, with its red and green runs and both shells' mutant tables, is in
`dd009-s8-run-composition-slice.md`.

The rule throughout, as in batch 73:
- **Red first.** Each case is written first and run against a stub that loads but answers wrongly, so the red output is
  the case's own assertion and not a missing function. Cases that pass before the change are listed as such and don't
  count as failing first.
- **Mutants.** Each must die on an assertion, or on the module's own throw, on pwsh 7 and on Windows PowerShell 5.1.
  A death from the suite's scaffolding doesn't count.
- **Ordinal fixtures.** A text check has cases with U+00AD and U+200B appended (the latter matters on pwsh only).

**`s8-github-replay.test.ps1`** (new, S3):
- **The capture document round trip, and its refusals:** an unknown member, the schema, a body's SHA-256 or length, a
  body path outside the folder, through a link or not directly in it, a duplicate key, no exchanges, a 302 without one
  https `Location`, a JSON answer without a content type, and `headSha`, `runId` or `repository` not `ciEvidence`'s.
- **The recorder:** one inner request per key, and exactly the producers' requests in order.
- **The replay:**
  - exact bytes and headers; a copy each time, so mutating an answer changes nothing;
  - refusals of an unlisted URL, the wrong step, the wrong anonymity and a `MaxBytes` below the body;
  - the unused-exchange refusal;
  - the result is a `[hashtable]`.
- **End to end with the real producers** over the s8-s7-provenance suite's fake GitHub API and the committed W1b:
  - capture with dry publishers, then replay with a fake store;
  - the W2 records equal the capture pass's, except their revisions, and every exchange is used;
  - a capture whose log body is edited and re-hashed refuses in W2's own check, not the replay's.
- **Mutants:** drop the anonymity key; drop the step key; drop the unused check; serve the first exchange for any URL;
  drop the body hash check; compare with `-ceq`; return an ordered dictionary.

**`s8-run-composition.test.ps1`** (new, S3):
- **The archive target:**
  - the derived bytes hash to the binding's digest and are retained as `application/json`;
  - w0's client ID refuses, and so does a trailing LF.
- **WpB1:**
  - the digest equals the pinned hex of the literal, and the literal is the product's `APPROVAL` line (a source pin on
    `wp_b1_tests.rs:27`, exact and once);
  - the artifact is `checkpoint.seedAuthorization`, all five members.
- **The validity window:**
  - the two formulas;
  - the window must not have passed;
  - `ValidFrom < Expires`, in whole ms.
- **C4 and the candidate:**
  - the binding digest is G's over the foundation binding;
  - the producer policy is `checkpoint.policyApproval`;
  - a full candidate over the committed W1b passes the real `New-VLiteS8D9Candidate`, and a draft W1b refuses at the
    pre-check.
- **The Context:**
  - each field from its source in section 1.1, accepted by the real `Assert-VLiteS8CampaignInputs`;
  - mutants that take the lineage from inputs, the wrong `notBeforeUtc`, or another audience.
- **The seams:**
  - `RequestStep` calls `Invoke-VLiteS8RequestStep` with the fixed publisher, the foundation binding, the ledger
    writer and no `-ReadOutput`;
  - D9's wrapper gates each attempt;
  - `ReadOutput` maps exactly its four keys;
  - the suffix's `CollectLive` returns the packet's `Bytes` and `Ref` (batch 80), and D9's returns one fresh `byte[]`;
  - a foundation readback whose ETag or bytes differ refuses.
- **The record through a fake campaign:** a refusal at each of C1 to C5 makes no campaign call; a stop and a return
  keep the composition's record.
- **Plan:** `Get-VLiteS8RunCompositionCommands` passes `Assert-VLiteS8CommandScope -Campaign` once the d9 templates are
  admitted. It is red until the CI child's scope change, so this case lives in the QDW suite (the CI child's).

**The CI child's suites:**
- the QDW suite: Run's sequence and the section 4.3 table over stubs, as the rehearsal's suite does (232 checks today);
- v9's admission, with its golden manifests;
- the post-seed lineage pin, which gains `s8-run-composition.ps1` and its one lineage reader
  (`qualify-disposable-writer.test.ps1:2915-2929`), since the composition reads `product.scope.lineage` after the seed
  step (decision 35(h) ruling 3);
- the CLI's refusals for Run and Capture;
- the new suites in `ci.yml`'s `ha-powershell` job: its pwsh legs already run every `*.test.ps1`
  (`.github/workflows/ci.yml:595`), so only its 5.1 list (`:600-608`) gains them.

## 7. Write scope

As the note proposed it, then as the coordinator moved Run's sequence and the D9 reads to S3 on 2026-12-07 (batch 74's
second assignment). Later that day the coordinator's re-split 3 moved the CI child's batch-74 QDW hooks, and the
batch-74 assembly, to S7a. Where this note names the CI child for QDW's Run or Capture hooks, read S7a.

| Owner | Files |
|---|---|
| S3 | new `s8-run-composition.ps1`; new `s8-github-replay.ps1` (the capture document, the recorder, the replay, and the capture's core with its dry producers); their two suites; their two lines in `s8-ordinal.test.ps1`'s `$scanned`; a slice doc. Then, moved to S3: new `s8-run-mode.ps1` (`Invoke-VLiteS8RunMode`, R0 to R14, its wiring check and seams, and the exit code) and its suite, with its `$scanned` line; `s8-plan-commands.ps1` (the d9 templates and their scope) and its new suite |
| The CI child | QDW: the load list, Run's CLI calling `Invoke-VLiteS8RunMode`, the Capture CLI, Plan's `composition=`, `Format-VLiteS8Result` printing Run's result. Also the QDW suite (v9 golden manifests, the lineage pin, Run's cases), `ci.yml`, W1a's regeneration and the readiness report |
| S7a | `s8-go.ps1` v2 with `landed` (Q4), and v9's `ciEvidence` admission in QDW (`mahpate-ha-s7a-run-inputs`) |
| S2 | optional, doc only: `dd009-s8-campaign.md`'s Context table, which names `candidate` and `persist` and says the FQDN is ledgered |
| S5 | confirmations only: Q5 to Q7 |

## 8. Open questions for the coordinator

All thirteen are ruled; section 9 records the rulings as built.

1. **The blocker (section 2.1).** Do you accept that the CI run's bytes are captured and pinned beforehand, and the
   producers run in Run over a replay? Records pinned beforehand are impossible, because each embeds the run
   container's ETags.
2. **The capture's form.** Is it a QDW `-Mode Capture` over an `s8-capture-inputs` v1 manifest, with the run folder's
   create-only files? Or another entry point of the CI child's choice?
3. **The capture's go.** Should it require the go for Run at the candidate (proposed), or capture any commit's run? W2
   checks the head commit itself.
4. **`landed`.** Go v2, which the coordinator attests (proposed), or a v9 field, which the operator attests?
5. **`successor` (S5).** Is the FQDN w0's `properties.configuration.ingress.fqdn` from a retained read before the
   campaign, and is the audience `documents['backend-trust'].audience`?
6. **The archive target (S5).** Is it drv's projected `archive-target-g1` bytes, with the binding's digest checked
   before D9?
7. **The validity window (S5).** `ValidFrom` = now - 300 s, and `Expires` = the window's end + drv's `replicaTimeout`
   + 300 s?
8. **D9's gate.** Should a `d9-attempt` gate run before each attempt (proposed), or only the campaign's `d9` gate?
9. **Run's exit code.** 0 only when the procedure completed (the campaign returned, all three files persisted, cleanup
   done), with FAIL rows left to review (proposed)? Or nonzero on a FAIL row too, for example 2?
10. **W1b as a draft.** Should Run refuse it at its pre-check (proposed), or run to G's own refusal at D9? G refuses a
    draft at D9, so a draft Run would spend phase 2 and stop at D9.
11. **The safety probes in Run.** None (proposed)? The rehearsal keeps them (ruling 3).
12. **The foundation's bytes.** Read back from `s8-evidence` (proposed: two exact GETs, no QDW change), or kept in
    memory by phase 2?
13. **The window's size.** Run's window opens at phase 1's baseline capture, as the rehearsal's does. Phase 2 and the
    whole campaign must fit within `limits.activeSeconds`, at most 28800 s (`QDW:1456-1457`, `s8-scenarios.ps1:70`).
    The campaign's own waits are up to 900 s for a step's line, 900 s for readiness and 1200 s for the receipt
    (`s8-campaign.ps1:943-945`). S8-01's four faults add their windows to those. Should Run's window open at phase 2's
    start instead, or does the rehearsal's rule stand?

## 9. The coordinator's rulings, as built

The coordinator ruled on section 8 on 2026-12-07. Each ruling and where it is built, cited at `25367ee5` as the header
says; "replay" is `s8-github-replay.ps1` and "composition" is `s8-run-composition.ps1`.

| Q | Ruling | As built |
|---|---|---|
| 1 | Accepted: capture beforehand, pin in v9's `ciEvidence`, replay inside Run with no network path and no GitHub token; the producers unchanged. Keep the unused-exchange refusal, the bodies pinned by SHA-256, and the signed redirect URL only in the owner-only run folder, never published | Replay: `New-VLiteS8GitHubReplaySender` (`:288-322`) answers only the pinned exchanges, `Assert-VLiteS8GitHubReplayUsed` (`:324-331`) refuses `unused exchange`, and `Read-VLiteS8GitHubCapture` (`:252-286`) checks each body file's SHA-256 and length. The producers publish only the run, job and log bodies and their results (`s8-github-capture.ps1:233`), and the composition's record keeps only the replay's counts and rules (`composition.replay`), so no URL leaves the run folder |
| 2 | Capture is QDW `-Mode Capture` over `s8-capture-inputs` v1 (the CI child's CLI). No Azure call; the token only to api.github.com; create-only writes; a producer's refusal writes nothing | Replay: `Invoke-VLiteS8GitHubCaptureRun` (`:345-393`) is the core. It runs W3 then W2 over a recorder with dry publishers, checks the document with its own reader, then writes each distinct body (in SHA-256 order) and the document through `Write-VLiteS8EvidenceFile`; a refusal before that writes nothing. The CI child builds the live sender, which sends the token only to api.github.com (`s8-github-capture.ps1:231-232`) |
| 3 | Capture requires the go for Run at the candidate (`Test-VLiteS8Go -Mode Run`) | The CI child's, before the core runs |
| 4 | `landed` goes in go v2, which the coordinator attests, admitted only in a record naming Run | Run's R5 reads the go through its own Go seam, since QDW's live gate discards `Test-VLiteS8Go`'s map. It takes go v2's `landed`, which S7a's `Test-VLiteS8Go` returns as a `[string[]]`, refuses anything else, and admits each name by the campaign's own check, `New-VLiteS8CampaignRows` (`s8-campaign.ps1:879-881`). The map's own list then goes to `run.json` and the composition, never through a function's return (the coordinator's R5 constraint), pinned through the real go v2 for `[]`, `[K2b]` and `[K2b, S5 slice E]`. The composition repeats the name check at C0, before anything is sent (S2's cross-review F2), and passes `-Landed` into the Context unchanged: none is `@()`, never `$null` |
| 5 | Ruled for S5: the FQDN is w0's `properties.configuration.ingress.fqdn` from a retained ArmGet before the campaign (3 GETs, 15 s apart); the audience is `documents['backend-trust'].json.audience`. The campaign's CR-I8-2 checks fail closed before any write | Composition C4, gate `successor`: `Read-VLiteS8RunCompositionSuccessor` (`:280-306`) reads w0 through the campaign's own `ArmGet`, so the read is retained. No answer, a 408, a 429 or a 5xx is read again 15 s later, three GETs in all, then refuses `successor unanswered`. Any other status, or a 200 without an FQDN of 1 to 253 printable characters at the exact-case members, refuses `successor`. The campaign builds the route at epoch 2 in its input check, before its first call (`s8-campaign.ps1:1805-1809`); the suite runs that real check over the composed Context |
| 6 | The archive target is drv's projected archive-target-g1 bytes, whose SHA-256 must equal `binding.archive_target_digest.value` before they are retained. w0's copy, or a trailing LF, refuses | Composition C2: `Get-VLiteS8RunCompositionArchiveTarget` (`:180-192`) projects with drv's client ID through `Get-VLiteS8TargetValue`, encodes strict UTF-8, and refuses `archive target` before `New-VLiteS8C4Artifact` retains anything; the suite pins that nothing is retained or published |
| 7 | `ValidFrom` = now - 300 s; `Expires` = the window's end + drv's `replicaTimeout` + 300 s. Added: refuse if `Expires - ValidFrom` > 28800 + 6900 + 600 s | Composition C3: `Get-VLiteS8RunCompositionWindow` (`:232-241`), in whole milliseconds, over Run's R7 floor (`-ActiveSeconds`, B2). A span of exactly 36,300,000 ms is admitted and one 1 ms longer refuses. It also refuses an `Expires` at or before now, and a negative `ValidFrom`. `New-VLiteS8D9Candidate` gets a clock that returns the same now |
| 8 | A `d9-attempt` gate before each D9 attempt | Composition C5: D9's `-RequestStep` is a wrapper that calls `& $Gate 'd9-attempt'`, then `Invoke-VLiteS8RequestStep` with the same named arguments |
| 9 | Exit 0 = completed with no FAIL row; 2 = completed (the campaign returned, all three files persisted, cleanup done) with one or more FAIL rows; 1 = anything else. `qualification=INCOMPLETE` always | `Get-VLiteS8RunModeExitCode` (`s8-run-mode.ps1:310`), the one function the CI child calls (section 4.3) |
| 10 | Refuse a draft W1b at the pre-check (R4). The W1b approval is the coordinator's, in batch 74 | Already code: R4's `Assert-VLiteS8CapacityListed` (`QDW:3531` at `991640cf`, now `s8-run-mode.ps1:152`) refuses a draft before any Azure call, with `s8_capacity_refused: listing: W1b at candidateSha is not approved` (`s8-capacity.ps1:586`). R6 doesn't read W1b's status again |
| 11 | No safety probes in Run, on condition that the same go's rehearsal (same candidate, same resource group) ran its probes clean before Run. Record the residual | Not S3's code: the condition is the go's and the CI child's. The residual is below |
| 12 | Read the foundation back from s8-evidence, two exact GETs; no QDW change | Composition C3: `Read-VLiteS8RunCompositionFoundation` (`:250-278`) reads the packet with `Read-VLiteS8EvidenceObject` (its exact name, length, SHA-256, ETag and media type). Its tagged digest must be phase 2's, and `ConvertFrom-VLiteS8C4Packet` must give `vlite.s8-c4-foundation/1` and `CANDIDATE`. Then the packet's ledger is read the same way. A failure refuses `foundation readback: <what refused>`, keeping the store's own message (S2's cross-review F3); the store drops its sender's refusal unread (`s8-evidence-store.ps1:372-377`), so no token or URL reaches it |
| 13 | The rehearsal's rule stands: Run's window opens at its own phase-1 baseline. Add a worst-case duration budget | Section 10 |

### 9.1 The interface (agreed with the CI child)

R1, Run's wiring check, checks these parameter names, so they are stable:
- **`Invoke-VLiteS8RunMode`** (`s8-run-mode.ps1:335`) takes `-Inputs -InputRoot -LocalState -Transport -LedgerPath
  -BaselinePath -AttestExclusiveResourceGroup`, and optionally `-Seams` (a test's) and `-Record` (a caller's map that
  receives `run.json`'s content). It returns the result of section 4.3, and never throws after R8.
  - **`Get-VLiteS8RunModeExitCode $Result`** (`:310`) is Q9's exit code; **`Get-VLiteS8RunModeRows $CampaignRecord`**
    (`:269`) the `rows=` counts.
  - **`Assert-VLiteS8RunModeWired $Seams`** (`:117`) is R1, and **`Get-VLiteS8RunModeSeams $Seams`** (`:145`) the live
    parts; an unknown seam name or a non-script-block refuses `s8_run_refused: seam <name>`.
  - **`Get-VLiteS8RunExportPathLength $Folder`** (`:242`) is R2's export bound, over `Get-VLiteS8RunEvidenceNames`
    (`:222`).
- **`Invoke-VLiteS8RunComposition`** (`s8-run-composition.ps1:308`) takes `-Inputs -Phase2 -LedgerPath -Transport
  -LogSend -EvidenceSend -EvidenceLogSend -Capture -AcceptorPolicy -ProducerPolicy -Landed -NotBeforeUtc -WindowStartUtc
  -ActiveSeconds -Gate -Clock -Sleep -Record`, and optionally `-Resolver`, `-RetentionCache` (batch 80) and
  `-InputRoot` (batch 81).
  - It returns the campaign's result, which is `Record`.
  - `Record.composition` is
    `{reached, replay, producers, retained, imageReceipt, foundation, candidate, successor, d9, stop}`, where
    `imageReceipt` is W7's `{name, rawSha256, etag}` (batch 81), and `Record.campaign` is the campaign's own.
  - Changes from the CI child's proposal: there is no `-Plan`, since the plan is phase 2's. Batch 81 adds `-InputRoot`,
    Run's run folder, for the one run-folder file the composition reads: phase 1's `receipt.json` (W7).
    `-AcceptorPolicy` and `-ProducerPolicy` (the W1b and W1a bytes that R4 and R3 read), `-WindowStartUtc` (Q7) and
    `-Resolver` (W2's git resolver, `New-VLiteS8S7GitResolver`) are added. B2 adds `-ActiveSeconds`, R7's floor
    (section 4.2).
- **`Assert-VLiteS8RunCompositionWired`** (`:139-150`) throws `s8_run_refused: not wired: <names>`. Its table,
  `$script:VLiteS8RunCompositionNeeds` (`:82-133`), lists every function either module calls from another module, with
  the parameters passed by name; the suite derives the table from both syntax trees and pins it.
- **`$script:VLiteS8RunCompositionGates`** (`:63`) is `producers`, `successor`, `campaign` and `d9-attempt`.
- **`Get-VLiteS8RunCompositionCommands $Plan`** (`:487-542`) lists section 5.3's "no" rows with steps `producers`,
  `composition`, `d9` and `suffix-live`; its d9 reads are `Get-VLiteS8D9QueryUrls`'s (`s8-plan-commands.ps1:800`), the
  scope's own builder (section 5.4).
- **`Read-VLiteS8GitHubCapture -InputRoot -Record -CiEvidence -CandidateSha`** (`s8-github-replay.ps1:252`).
  `CiEvidence` is v9's four members, and `Record`, when given, must canonically equal `CiEvidence.capture`.
- **`Test-VLiteS8RunCiEvidence -Capture -Policy -CandidateSha`**, optionally `-Resolver` (`:408-426`), is R6's
  pre-check (section 2.5).
- **`Invoke-VLiteS8GitHubCaptureRun -Inputs -InputRoot -Policy -Send -Clock`**, optionally `-Resolver` (`:345`).
  `Inputs` is `{candidateSha, ciEvidence: {repository, runId, attempt}}`, the clock returns a UTC `DateTime`, and it
  returns the document's `{path, sha256}` for `ciEvidence.capture`.

C0 refuses `seams` when any of the four senders, the gate, the clock or the sleep is missing: a missing sender would be
built as a live one (`New-VLiteS8EvidencePublisher`, `New-VLiteS8LogChannel`). C0 also runs the campaign's own checks
of `-Landed` (`New-VLiteS8CampaignRows`) and `-NotBeforeUtc` (`ConvertTo-VLiteS8CampaignTime`), whose refusals pass
through as the campaign's. The campaign's input check over phase 2's seed window, transfer report and seed receipt, and
CR-I8-2's route, runs at C6 (`Assert-VLiteS8CampaignInputs`); the suite runs it, the real one, over the composed
Context.

C0 refuses `window` unless `-ActiveSeconds` is an `[int]` or `[long]` from 1 to 28800, drv's `replicaTimeout` an
integer from 1 to 6900, and `-WindowStartUtc` a UTC `DateTime` (`s8-run-composition.ps1:362-365`). It never reads the
inputs' `limits.activeSeconds` and never rounds: a `[long]` cast would round 1800.5 half to even, to 1800 but 1801.5 to
1802, past the gate's floor. So the gate, the composition's window and the campaign seams' window
(`Get-VLiteS8CampaignSeamWindow`, which floors the same limit) agree.

C0 also reads the run's own phase-1 receipt (batch 81, run D's finding; `Read-VLiteS8RunCompositionImageReceipt`,
`s8-run-composition.ps1:194-230`, called at `:368`): the inputs' `image.receipt` record under `-InputRoot`, by its
SHA-256. Its exact bytes must be canonical v3, as `ConvertTo-VLiteS8ImageReceiptBytes` writes them (no BOM, no trailing
LF), and carry the product's schema and the binding's run, candidate, image digest and binary for `linux/amd64`, each
member read under its exact name and compared ordinally. Else it refuses `image receipt`, `image receipt: not canonical`
or `image receipt: <member>`, before anything is sent. C2 publishes those bytes as W7 (`:395-397`). An answer without a
well-formed ETag refuses `image receipt etag`.

## 10. Q13: the duration budget

**The rule.** Run's window opens at its own phase-1 baseline (`Get-VLiteS8RehearsalWindowStart`,
`s8-rehearsal.ps1:171-189`). `New-VLiteS8RehearsalGate` admits a step while `Floor(elapsed) < limits.activeSeconds`, at
most 28800 s (`:191-209`). It checks only when a named step starts, so a step admitted before the limit runs to its own
end. Cleanup is outside the window, with its own 7200 s (`s8-cleanup.ps1:42`, ruling 12).

**R.** R is drv's `replicaTimeout`. The inputs admit 300 to 14400 s (`QDW:1050`), and phase 2's probe and the request
steps admit at most 6900 (`QDW:2306`, `s8-driver-steps.ps1:766`); `templates.ps1:925` defaults it to 1800. An
execution's end is awaited for R + 300 s (`QDW:2330`, `s8-driver-steps.ps1:688`, `:791`). A log read makes 60 queries
15 s apart, so it waits at most 885 s (`s8-log-channel.ps1:104-105`, `:418-419`, `:475-476`).

### 10.1 Every wait at its cap

| Part | Wait | Cap (s) |
|---|---|---|
| Phase 2 | five executions: the probe, seed, binding, control and report (`QDW:2553-2604`) | 5(R + 300) |
| | three log reads: the probe's line (`QDW:2344`), and the binding's and the report's outputs | 2655 |
| | drv's grants' floor (`QDW:2163`, `:2402-2428`) | 600 |
| | the evidence container's readiness: 40 polls, 15 s apart (`s8-evidence-store.ps1:91-92`) | 585 |
| | the preflight's log access: 3 attempts, 15 s apart (`s8-log-channel.ps1:132-133`) | 30 |
| Composition | the successor: 3 GETs, 15 s apart (`s8-run-composition.ps1:72-73`) | 30 |
| Campaign | rows 1 and 2's poll: 900 s, then one more 30 s poll (`s8-campaign.ps1:375-387`) | 930 |
| | D9's start, 2U after their last read (`:1897`) | 11 |
| | D9: 2 attempts (pool 2, `s8-driver-steps.ps1:126`), each its execution and its marker read | 2(R + 300) + 1770 |
| | xfer: 2 attempts (`s8-campaign.ps1:941`), each its execution and, after a Failed one, its refusal line (900 s and a poll, `:1230-1251`) | 2(R + 300) + 1860 |
| | work: 2 attempts, each its execution, w0's readiness (900 s and a 2 s sample, `:1304-1337`) and its output | 2(R + 300) + 3574 |
| | stage: 2 attempts, each its execution, then its refusal line or its output | 2(R + 300) + 1860 |
| | suffix: 1 attempt, its execution and its output | (R + 300) + 885 |
| | S8-03's serving poll: 1200 s and a poll (`:1500-1531`) | 1230 |
| | S8-01, at `ed64cca4`: the first repetition's 2U wait (`:1602`, `:1609`); commit G's settle reads before the first fault, 10 s apart for at most 600 s from the repetition's start, so 61 reads and 60 sleeps (`:63-64`, `:664-676`; the first repetition only, `:1606-1611`); three restarts' windows, each 600 s and a 10 s poll (`:709-736`); scale-zero-one's deactivate wait (`:699-707`) and window; the sweep's poll (`:1621`) | 3691 |
| Export | requests only, each within its 60 s timeout (`s8-evidence-export.ps1:119-120`); ungated, after the campaign (R13) | - |

The sum is B(R) = (5R + 5370) + 30 + (9R + 18511) = 14R + 23911 s. That excludes the ARM operations, each awaited up
to the transport's 1800 s (`s8-arm-transport.ps1:1278`, `:705-725`), and every request's own time:
- R = 300: 28,111 s, 689 s inside 28,800;
- R = 1800: 49,111 s, 20,311 s over;
- R = 6900: 120,511 s.

B(R) fits only for R up to 349 s, and then with no time left for requests. **The caps can't all be met inside the
window, so the gate, not the caps, bounds Run** (section 10.3).

**Commit G's 600 s (coordinator, batch 74).** S2's commit G added S8-01's settle reads, which raised the S8-01 row from
3091 s, the campaign's sum from 9R + 17911, and B(R) from 14R + 23311 s, where the largest R that fit was 392 s. G's
10 s sleeps start only before its bound, each at least 10 s after the last, so at most 60 start: 600 s. The windows' rows
count a 10 s poll past their own 600 s bound, as the accepted table did. That overcounts, since their sleeps can't pass
600 s either, and is kept as a margin.

### 10.2 The expected path

The expected path makes one attempt per step, and each wait ends when its event arrives. The parameters are E, an
execution's time until the platform reports its end; L, a log line's time until it can be read; P, the ARM
operations' total; and D, the time scale-zero-one's replicas take to leave. These are parameters, not measurements:
- executions: 5 in phase 2, and d9, xfer, work, stage and suffix in the campaign: 10E;
- log waits: 3 in phase 2; then rows 1 and 2's poll, D9's marker, work's, stage's and suffix's outputs, the serving
  poll, and S8-01's four windows, each closed by its restarted writer's line: 13L;
- fixed, at most: the grants' floor (600, less what provisioning already took), the evidence readiness (585), the
  preflight (30), the successor (30), the two 2U waits (22), the sweep (30), and work's readiness after its first ready
  sample (10): 1307;
- P and D.

So the run takes about 10E + 13L + P + D + 1307 s, and fits while 10E + 13L + P + D <= 27,493 s, before requests. For
example, E = L = 600 s, P = 1800 s and D = 120 s give 17,027 s, leaving 11,773 s. The same go's rehearsal measures
phase 2's share first: its gate log records the elapsed seconds at each of phase 2's gates (`s8-rehearsal.ps1:203-206`).
Commit G's settle reads add nothing to this estimate. They end at the first read that finds w0 settled, which it takes to
be the first, since S8-03's poll has just seen w0's writer serve. Each further read adds 10 s, up to 600 s.

**Before phase 2 (a correction to the estimate above, at the merge of batch 73's `9f0014d8`).** The window opens at
phase 1's baseline capture, "just before the run's first create" (`s8-rehearsal.ps1:172-173`). So the time before
Run's phase 2 starts also counts: phase 1's own work after its baseline (the run ACR and the image build), the image
help capture, and the handoff until Run starts. The estimate above leaves that time out, so the margin is what remains
after it.
- The image build's hash log and the help capture's log are each read until complete (`s8-image.ps1:240`,
  `s8-image-help.ps1:92`). Batch 73's go-1b ruling widened each read to at most 12 reads, 15 s apart
  (`s8-image.ps1:151-152`): up to 165 s of waits each, where it was 50 s.
- Nothing before phase 2 is gated. Run's first gate is phase 2's `start`, which refuses if that time alone has spent the
  window, so section 10.3's bounds are unchanged.

### 10.3 Where the gate cuts

Run's gates, in order:
- phase 2's seventeen: start, preflight, capacity, provision, apps, probe, w0, gw, evidence, seed, seed-start, binding,
  control, report, requestJobs, checkpoint and foundation (`QDW:2189-2190`);
- the composition's `producers`, `successor` and `campaign`;
- in the campaign: `d9` (`s8-campaign.ps1:1906`), `d9-attempt` before each D9 attempt, each request step's attempt
  (`xfer`, `work`, `stage` and `suffix`; `:1278`), and each S8-01 fault (`:1714`).

These run ungated:
- the composition's C2 and C3, between `producers` and `successor`;
- rows 1 and 2's poll and S8-02, between `campaign` and `d9`;
- each step's reads after its execution;
- the serving poll;
- the sweep and campaign-driver's listings;
- the export and cleanup.

A spent window refuses the next gate with `s8_rehearsal_stop: the active window is spent ...` (`s8-rehearsal.ps1:53`):
- **At a phase-2 gate,** phase 2 stops unplanned, with no composition (section 4.3's second row).
- **At `producers`, `successor` or `campaign`,** the composition stops with the gate's message, which
  `Record.composition.stop` keeps (`campaign=refused`).
- **At a campaign gate,** the campaign stops as `s8_campaign_stopped: <at>: s8_rehearsal_stop: ...`
  (`s8-campaign.ps1:1984`). This holds for `d9-attempt` too: the D9 step doesn't catch its request step's throw
  (`s8-d9-step.ps1:346`). The stop rule decides the rows: a FAIL stands, a row with evidence is INCOMPLETE, and a row
  with none is NOT EXECUTED.

In every case the export and cleanup follow (R13), and the exit is 1 (Q9).

**How far past the window.** At most the longest ungated stretch after the last admitted gate. At the caps:
- **`suffix` to the first fault:** the suffix's execution and output, then the serving poll: R + 2415 s;
- **a `work` attempt:** R + 2087 s;
- **an `xfer` or `stage` attempt:** R + 1230 s;
- **a D9 attempt:** R + 1185 s;
- **the last fault to the campaign's end:** 1250 s, plus the listings;
- **the first fault to the second (`revision-restart` to `replica-deletion`):** the 2U wait, commit G's settle reads and
  the fault's window, 11 + 600 + 610 = 1221 s (it was 621 s before G);
- **in phase 2:**
  - an execution with its read: R + 1185 s;
  - each ARM stretch (provision, apps, w0, gw and requestJobs): a series of ARM operations, each up to 1800 s.

At R = 1800, the campaign can pass the window by up to 4,215 s, before cleanup's 7,200 s. Commit G leaves that bound
unchanged: its stretch, 1221 s, is under `suffix` to the first fault at every admitted R, since R + 2415 s is at least
2,715 s (R = 300).

## Residuals

- **Signed redirect URL.** The capture keeps the log redirect's signed URL in the owner-only run folder. It expires
  within minutes, and it is never published.
- **Unreferenced objects.** A producer refusal after some publishes leaves create-only, unreferenced objects in
  `s8-evidence`. They are exported and deleted with the run.
- **The captured CI run stays mutable on GitHub.** A rerun there doesn't change the pinned bytes, which name their run
  attempt.
- **Run's grants aren't probed (Q11).** "Run's own grants aren't probed; the same go's rehearsal probed identical
  grants."
- **The window is a gate, not a guarantee (Q13).** Its caps can't all be met inside 28800 s for R above 349 s, so an
  admitted step can carry Run past the window: in the campaign by up to R + 2415 s at the caps, and further while ARM
  operations wait (section 10.3). Cleanup's own allowance follows.
